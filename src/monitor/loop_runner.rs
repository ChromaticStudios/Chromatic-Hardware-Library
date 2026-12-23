//! Managed background polling loop with bounded subscriptions and alert callbacks.

use std::sync::mpsc::{self, Receiver, RecvError, RecvTimeoutError, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::types::{HardwareAlert, HardwareSnapshot};

use super::SharedMonitor;

type AlertCallback = Box<dyn Fn(&HardwareAlert) + Send + Sync + 'static>;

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
    #[must_use]
    pub fn spawn(monitor: Arc<SharedMonitor>, interval: Duration) -> Self {
        let shared = Arc::new(LoopShared {
            subscribers: Mutex::new(Vec::new()),
            alert_callbacks: Mutex::new(Vec::new()),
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

                    if let Ok(snap) = monitor.read_all() {
                        // Broadcast to bounded subscribers, pruning disconnected receivers.
                        if let Ok(mut subs) = worker_shared.subscribers.lock() {
                            subs.retain(|tx| match tx.try_send(Arc::clone(&snap)) {
                                Ok(()) | Err(mpsc::TrySendError::Full(_)) => true,
                                Err(mpsc::TrySendError::Disconnected(_)) => false,
                            });
                        }

                        if !snap.alerts.is_empty()
                            && let Ok(callbacks) = worker_shared.alert_callbacks.lock()
                        {
                            for alert in &snap.alerts {
                                for cb in callbacks.iter() {
                                    cb(alert);
                                }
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
            });

        Self {
            shared,
            handle: Mutex::new(handle.ok()),
        }
    }

    /// Creates a bounded [`MonitorSubscription`] that receives newly polled snapshots.
    #[must_use]
    pub fn subscribe(&self, capacity: usize) -> MonitorSubscription {
        let (tx, rx) = mpsc::sync_channel(capacity.max(1));
        self.shared
            .subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(tx);
        MonitorSubscription { rx }
    }

    /// Registers a callback invoked for each [`HardwareAlert`] emitted on a polling cycle.
    pub fn on_alert(&self, callback: impl Fn(&HardwareAlert) + Send + Sync + 'static) {
        self.shared
            .alert_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Box::new(callback));
    }

    /// Signals the background thread to stop immediately and joins it.
    pub fn stop(&self) {
        let (lock, cvar) = &self.shared.stop_state;
        {
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MonitorLoop {
    fn drop(&mut self) {
        self.stop();
    }
}
