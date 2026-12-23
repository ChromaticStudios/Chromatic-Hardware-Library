//! Managed background polling loop with bounded subscriptions and alert/error callbacks.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvError, RecvTimeoutError, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::error::ChlError;
use crate::types::{HardwareAlert, HardwareSnapshot};

use super::SharedMonitor;

type AlertCallback = Arc<dyn Fn(&HardwareAlert) + Send + Sync + 'static>;
type ErrorCallback = Arc<dyn Fn(&ChlError) + Send + Sync + 'static>;

/// Receiving end of a bounded snapshot subscription from a [`MonitorLoop`].
///
/// Slow consumers never cause unbounded memory growth: new snapshots are dropped via `try_send`
/// when the channel buffer is full.
pub struct MonitorSubscription {
    rx: Receiver<Arc<HardwareSnapshot>>,
}

impl MonitorSubscription {
    /// Blocks until the next snapshot arrives or the [`MonitorLoop`] stops.
    pub fn recv(&self) -> Result<Arc<HardwareSnapshot>, RecvError> {
        self.rx.recv()
    }

    /// Attempts to receive a queued snapshot without blocking.
    pub fn try_recv(&self) -> Result<Arc<HardwareSnapshot>, TryRecvError> {
        self.rx.try_recv()
    }

    /// Waits up to `timeout` for the next snapshot.
    pub fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> Result<Arc<HardwareSnapshot>, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }
}

struct LoopShared {
    subscribers: Mutex<Vec<SyncSender<Arc<HardwareSnapshot>>>>,
    alert_callbacks: Mutex<Vec<AlertCallback>>,
    error_callbacks: Mutex<Vec<ErrorCallback>>,
    poll_errors: AtomicU64,
    stop_state: (Mutex<bool>, Condvar),
}

/// Managed background polling thread driving a [`SharedMonitor`].
///
/// Automatically wakes and joins cleanly on [`MonitorLoop::stop`] or [`Drop`].
pub struct MonitorLoop {
    shared: Arc<LoopShared>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl MonitorLoop {
    /// Spawns a background polling loop that calls `monitor.read_all()` every `interval`.
    ///
    /// Returns [`ChlError::InitializationFailed`] if the OS refuses to create the worker thread
    /// (preventing callers from blocking forever on a dead [`MonitorSubscription`]).
    pub fn spawn(monitor: Arc<SharedMonitor>, interval: Duration) -> Result<Self, ChlError> {
        let shared = Arc::new(LoopShared {
            subscribers: Mutex::new(Vec::new()),
            alert_callbacks: Mutex::new(Vec::new()),
            error_callbacks: Mutex::new(Vec::new()),
            poll_errors: AtomicU64::new(0),
            stop_state: (Mutex::new(false), Condvar::new()),
        });
        let worker_shared = Arc::clone(&shared);
        let sleep_interval = if interval.is_zero() {
            Duration::from_millis(1)
        } else {
            interval
        };

        let handle = thread::Builder::new()
            .name("chl-monitor-loop".to_owned())
            .spawn(move || {
                loop {
                    if *worker_shared
                        .stop_state
                        .0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                    {
                        break;
                    }

                    match monitor.read_all() {
                        Ok(snap) => {
                            {
                                let mut subs = worker_shared
                                    .subscribers
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                subs.retain(|tx| match tx.try_send(Arc::clone(&snap)) {
                                    Ok(()) | Err(mpsc::TrySendError::Full(_)) => true,
                                    Err(mpsc::TrySendError::Disconnected(_)) => false,
                                });
                            }

                            if !snap.alerts.is_empty() {
                                // Clone callbacks and drop the mutex before invoking them so
                                // reentrant `on_alert` / `stop` calls cannot deadlock.
                                let callbacks: Vec<AlertCallback> = worker_shared
                                    .alert_callbacks
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .clone();
                                for alert in &snap.alerts {
                                    for cb in &callbacks {
                                        let _ = catch_unwind(AssertUnwindSafe(|| cb(alert)));
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            worker_shared.poll_errors.fetch_add(1, Ordering::Relaxed);
                            let callbacks: Vec<ErrorCallback> = worker_shared
                                .error_callbacks
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .clone();
                            for cb in &callbacks {
                                let _ = catch_unwind(AssertUnwindSafe(|| cb(&err)));
                            }
                        }
                    }

                    let (lock, cvar) = &worker_shared.stop_state;
                    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if *guard {
                        break;
                    }
                    let (guard, _) = cvar
                        .wait_timeout(guard, sleep_interval)
                        .unwrap_or_else(|e| e.into_inner());
                    if *guard {
                        break;
                    }
                }
            })
            .map_err(|e| {
                ChlError::InitializationFailed(format!("failed to spawn monitor loop thread: {e}"))
            })?;

        Ok(Self {
            shared,
            handle: Mutex::new(Some(handle)),
        })
    }

    /// Creates a bounded [`MonitorSubscription`] that receives newly polled snapshots.
    ///
    /// If [`Self::stop`] has already been called, the returned subscription is immediately
    /// disconnected so [`MonitorSubscription::recv`] will not block.
    #[must_use]
    pub fn subscribe(&self, capacity: usize) -> MonitorSubscription {
        let (tx, rx) = mpsc::sync_channel(capacity.max(1));
        let mut subscribers = self
            .shared
            .subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let stopped = *self
            .shared
            .stop_state
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !stopped {
            subscribers.push(tx);
        }
        MonitorSubscription { rx }
    }

    /// Registers a callback invoked for each [`HardwareAlert`] emitted on a polling cycle.
    ///
    /// Callbacks run outside internal locks (safe for reentrant registration or [`Self::stop`]).
    /// Callbacks should not panic; panics are caught with `catch_unwind` as a safety net so
    /// subsequent alerts keep firing, but aborts or UB in user code cannot be contained.
    pub fn on_alert(&self, callback: impl Fn(&HardwareAlert) + Send + Sync + 'static) {
        self.shared
            .alert_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::new(callback));
    }

    /// Registers a callback invoked whenever `monitor.read_all()` returns an error.
    ///
    /// Callbacks run outside internal locks. Callbacks should not panic; panics are caught with
    /// `catch_unwind` as a safety net.
    pub fn on_error(&self, callback: impl Fn(&ChlError) + Send + Sync + 'static) {
        self.shared
            .error_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Arc::new(callback));
    }

    /// Returns the total number of failed `monitor.read_all()` calls observed by this loop.
    #[must_use]
    pub fn poll_error_count(&self) -> u64 {
        self.shared.poll_errors.load(Ordering::Relaxed)
    }

    /// Signals the background thread to stop immediately, clears all subscriber channels (so
    /// [`MonitorSubscription::recv`] unblocks with `Disconnected`), and joins the worker thread.
    ///
    /// When invoked from inside a callback running on the worker thread, this signals termination
    /// and clears subscribers without self-joining; a subsequent `stop()` or [`Drop`] from another
    /// thread will still join the worker handle.
    pub fn stop(&self) {
        let (lock, cvar) = &self.shared.stop_state;
        {
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            cvar.notify_all();
        }
        let handle_to_join = {
            let mut slot = self.handle.lock().unwrap_or_else(|e| e.into_inner());
            if slot
                .as_ref()
                .is_some_and(|h| h.thread().id() != thread::current().id())
            {
                slot.take()
            } else {
                None
            }
        };
        if let Some(handle) = handle_to_join {
            let _ = handle.join();
        }
        self.shared
            .subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl Drop for MonitorLoop {
    fn drop(&mut self) {
        self.stop();
    }
}
