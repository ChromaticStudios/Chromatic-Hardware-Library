//! Thread-safe `SharedMonitor` wrapper with lock-free fast path.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use crate::config::{MonitorConfig, MonitorState};
use crate::error::ChlError;
use crate::metrics::MonitorMetrics;
use crate::providers::ProviderSet;
use crate::types::{
    CpuSnapshot, DataFreshness, GpuSnapshot, HardwareCapabilities, HardwareCategory,
    HardwareSnapshot, MemorySnapshot, NetworkSnapshot, QuickSummary, StorageSnapshot,
    SystemSnapshot, ThermalSnapshot,
};

use super::{HardwareMonitor, MonitorLoop};

struct PublishedSnapshot {
    captured_at: Instant,
    latest: Arc<HardwareSnapshot>,
    cached: OnceLock<Arc<HardwareSnapshot>>,
}

impl PublishedSnapshot {
    fn new(captured_at: Instant, latest: Arc<HardwareSnapshot>) -> Self {
        Self {
            captured_at,
            latest,
            cached: OnceLock::new(),
        }
    }

    fn cached_arc(&self) -> Arc<HardwareSnapshot> {
        if self.latest.freshness == DataFreshness::Cached {
            return Arc::clone(&self.latest);
        }
        Arc::clone(self.cached.get_or_init(|| {
            let mut c = (*self.latest).clone();
            c.freshness = DataFreshness::Cached;
            Arc::new(c)
        }))
    }
}

/// Thread-safe, single-flight wrapper around [`HardwareMonitor`].
///
/// Multiple worker or UI threads can hold `&SharedMonitor` (or `Arc<SharedMonitor>`) and poll
/// concurrently; with `min_refresh_interval` or `category_cache_ttl` enabled, simultaneous bursts
/// coalesce cleanly onto a shared [`Arc<HardwareSnapshot>`] with zero snapshot cloning.
///
/// # Example
/// ```no_run
/// use std::sync::Arc;
/// use chromatic_hardware::SharedMonitor;
///
/// let monitor = Arc::new(SharedMonitor::new()?);
/// let snap = monitor.read_all()?;
/// println!("GPU W: {:?}", snap.gpu_power_watts());
/// # Ok::<(), chromatic_hardware::ChlError>(())
/// ```
pub struct SharedMonitor {
    inner: Mutex<HardwareMonitor>,
    latest_snapshot: RwLock<Option<PublishedSnapshot>>,
    latest_summary: RwLock<Option<(Instant, QuickSummary)>>,
    min_refresh_interval: Option<Duration>,
    capabilities: HardwareCapabilities,
    fast_path_hits: AtomicU64,
}

impl SharedMonitor {
    fn from_monitor(monitor: HardwareMonitor) -> Self {
        let min_refresh_interval = monitor.config().min_refresh_interval;
        let capabilities = monitor.capabilities();
        Self {
            inner: Mutex::new(monitor),
            latest_snapshot: RwLock::new(None),
            latest_summary: RwLock::new(None),
            min_refresh_interval,
            capabilities,
            fast_path_hits: AtomicU64::new(0),
        }
    }

    /// Initializes a [`SharedMonitor`] with [`MonitorConfig::default()`].
    pub fn new() -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::new()?))
    }

    /// Creates a dormant [`SharedMonitor`] in [`MonitorState::Inactive`] with near-`0 B` overhead.
    pub fn new_inactive() -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::new_inactive()?))
    }

    /// Initializes a [`SharedMonitor`] with custom config and explicit initial [`MonitorState`].
    pub fn with_state(config: MonitorConfig, state: MonitorState) -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::with_state(
            config, state,
        )?))
    }

    /// Initializes a [`SharedMonitor`] with custom [`MonitorConfig`].
    pub fn with_config(config: MonitorConfig) -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::with_config(config)?))
    }

    /// Creates a validated [`SharedMonitor`] from an explicit [`ProviderSet`].
    pub fn with_providers(config: MonitorConfig, providers: ProviderSet) -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::with_providers(
            config, providers,
        )?))
    }

    /// Returns platform, build-time, and config-gated telemetry capabilities without locking.
    #[must_use]
    pub fn capabilities(&self) -> HardwareCapabilities {
        self.capabilities.clone()
    }

    fn lock(&self) -> MutexGuard<'_, HardwareMonitor> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => {
                // Recover from a panicking thread by resetting both internal and published caches
                // so stale/partial state cannot leak into subsequent polls or fast-path readers.
                let mut guard = poisoned.into_inner();
                guard.clear_caches();
                let old = self.clear_published_caches();
                drop(old);
                guard
            }
        }
    }

    fn read_latest(&self) -> RwLockReadGuard<'_, Option<PublishedSnapshot>> {
        self.latest_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn write_latest(&self) -> RwLockWriteGuard<'_, Option<PublishedSnapshot>> {
        self.latest_snapshot
            .write()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Returns the most recently published [`Arc<HardwareSnapshot>`] without blocking active polls.
    ///
    /// Ideal for high-FPS overlays, UI render loops, or concurrent readers that must never stall
    /// behind an in-flight storage/GPU poll. Returns `None` before the first [`Self::read_all`] or
    /// after caches are cleared via `clear_caches()`, `trim_memory()`, or `set_state(Inactive)`.
    #[must_use]
    pub fn latest_snapshot(&self) -> Option<Arc<HardwareSnapshot>> {
        self.read_latest()
            .as_ref()
            .map(|pub_snap| Arc::clone(&pub_snap.latest))
    }

    /// Polls all subsystems, returning a zero-clone shared [`Arc<HardwareSnapshot>`].
    ///
    /// When `min_refresh_interval` is configured and the cached snapshot is still fresh,
    /// readers take only a non-blocking `RwLock::read()` and never contend on the polling `Mutex`,
    /// always returning [`DataFreshness::Cached`].
    pub fn read_all(&self) -> Result<Arc<HardwareSnapshot>, ChlError> {
        let active_interval = self.min_refresh_interval.filter(|i| !i.is_zero());
        if let Some(interval) = active_interval {
            let latest = self.read_latest();
            if let Some(pub_snap) = latest.as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(pub_snap.cached_arc());
            }
        }

        // Strict lock order: always acquire `inner` before `latest_snapshot` so concurrent
        // `read_all()`, `clear_caches()`, `set_state()`, and `trim_memory()` cannot resurrect
        // stale snapshots or invert publication order.
        let mut inner = self.lock();

        // Double-checked locking: coalesce burst waiters onto the snapshot just published by
        // the winning thread without entering `read_all_shared()`, cloning twice, taking
        // `write_latest()`, or degrading `latest_snapshot().freshness` from Fresh to Cached.
        if let Some(interval) = active_interval {
            let latest = self.read_latest();
            if let Some(pub_snap) = latest.as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                drop(inner);
                return Ok(pub_snap.cached_arc());
            }
        }

        let misses_before = inner.metrics().read_all.cache_misses;
        let snap = inner.read_all_shared()?;
        // Only skip republishing when `read_all_shared()` served a whole-interval
        // `min_refresh_interval` cache hit; partial polls where some categories hit
        // `category_cache_ttl` MUST still advance `latest_snapshot()` and `captured_at`.
        if inner.metrics().read_all.cache_misses == misses_before && self.read_latest().is_some() {
            return Ok(snap);
        }

        let captured_at = Instant::now();
        let old = {
            let mut guard = self.write_latest();
            guard.replace(PublishedSnapshot::new(captured_at, Arc::clone(&snap)))
        };
        drop(inner);
        drop(old);
        Ok(snap)
    }

    /// Polls only the requested hardware categories.
    pub fn read_selected(
        &self,
        categories: &[HardwareCategory],
    ) -> Result<HardwareSnapshot, ChlError> {
        self.lock().read_selected(categories)
    }

    /// Queries CPU telemetry.
    #[must_use]
    pub fn cpu(&self) -> CpuSnapshot {
        self.lock().cpu()
    }

    /// Queries memory telemetry.
    #[must_use]
    pub fn memory(&self) -> MemorySnapshot {
        self.lock().memory()
    }

    /// Queries GPU telemetry.
    #[must_use]
    pub fn gpu(&self) -> GpuSnapshot {
        self.lock().gpu()
    }

    /// Queries storage telemetry.
    #[must_use]
    pub fn storage(&self) -> StorageSnapshot {
        self.lock().storage()
    }

    /// Queries network telemetry.
    #[must_use]
    pub fn network(&self) -> NetworkSnapshot {
        self.lock().network()
    }

    /// Queries system telemetry.
    #[must_use]
    pub fn system(&self) -> SystemSnapshot {
        self.lock().system()
    }

    /// Queries thermal telemetry.
    #[must_use]
    pub fn thermal(&self) -> ThermalSnapshot {
        self.lock().thermal()
    }

    /// Returns a snapshot of internal latency and cache hit/miss counters, including
    /// non-blocking [`SharedMonitor::read_all`] fast-path hits.
    #[must_use]
    pub fn metrics(&self) -> MonitorMetrics {
        let inner = self.lock();
        let mut metrics = inner.metrics().clone();
        let fast_hits = self.fast_path_hits.load(Ordering::Acquire);
        metrics.read_all.calls = metrics.read_all.calls.saturating_add(fast_hits);
        metrics.read_all.cache_hits = metrics.read_all.cache_hits.saturating_add(fast_hits);
        metrics
    }

    /// Resets accumulated instrumentation counters.
    pub fn reset_metrics(&self) {
        let mut inner = self.lock();
        inner.reset_metrics();
        self.fast_path_hits.swap(0, Ordering::AcqRel);
    }

    /// Consistently clears published snapshot and summary caches under a single lock order
    /// (`latest_snapshot` -> `latest_summary`).
    fn clear_published_caches(&self) -> Option<PublishedSnapshot> {
        let old = self.write_latest().take();
        *self
            .latest_summary
            .write()
            .unwrap_or_else(|e| e.into_inner()) = None;
        old
    }

    /// Clears internal snapshot caches and published `latest_snapshot()` while keeping providers
    /// initialized and open circuit breakers intact. Does **not** call `EmptyWorkingSet`.
    pub fn clear_caches(&self) {
        let mut inner = self.lock();
        inner.clear_caches();
        let old = self.clear_published_caches();
        drop(inner);
        drop(old);
    }

    /// Clears internal snapshot caches and manually asks Windows to trim cold pages via
    /// `EmptyWorkingSet(GetCurrentProcess())`.
    ///
    /// # Warning
    /// On Windows, `EmptyWorkingSet` trims working-set pages across the **entire host process**
    /// (not just CHL buffers), which can induce hard/soft page-fault micro-stutters on latency-sensitive
    /// render loops or games. Prefer calling this explicitly only in background tray apps when idle;
    /// [`Self::clear_caches`] and [`MonitorState::Inactive`] do **not** call `EmptyWorkingSet`.
    pub fn trim_memory(&self) {
        let mut inner = self.lock();
        inner.trim_memory();
        let old = self.clear_published_caches();
        drop(inner);
        drop(old);
    }

    /// Returns the current lifecycle operating mode (`Inactive` or `Active`).
    #[must_use]
    pub fn state(&self) -> MonitorState {
        self.lock().state()
    }

    /// Transitions the monitor between [`MonitorState::Inactive`] and [`MonitorState::Active`].
    pub fn set_state(&self, state: MonitorState) -> Result<(), ChlError> {
        let mut inner = self.lock();
        let res = inner.set_state(state);
        let old = if res.is_ok() && matches!(state, MonitorState::Inactive) {
            self.clear_published_caches()
        } else {
            None
        };
        drop(inner);
        drop(old);
        res
    }

    /// 1-liner: queries only GPU telemetry and returns primary GPU power draw in Watts.
    #[must_use]
    pub fn gpu_power_watts(&self) -> Option<f64> {
        self.lock().gpu_power_watts()
    }

    /// 1-liner: queries only GPU telemetry and sums available Watts across physical GPUs.
    #[must_use]
    pub fn total_gpu_power_watts(&self) -> Option<f64> {
        self.lock().total_gpu_power_watts()
    }

    /// 1-liner: queries only GPU telemetry and returns primary GPU temperature in Celsius.
    #[must_use]
    pub fn gpu_temp_celsius(&self) -> Option<f64> {
        self.lock().gpu_temp_celsius()
    }

    /// 1-liner: queries only GPU telemetry and returns primary GPU utilization percentage.
    #[must_use]
    pub fn gpu_usage_percent(&self) -> Option<f64> {
        self.lock().gpu_usage_percent()
    }

    /// 1-liner: queries only CPU telemetry and returns CPU package power draw in Watts
    /// (Linux `powercap` RAPL, or Windows `experimental-pawnio` when available).
    #[must_use]
    pub fn cpu_power_watts(&self) -> Option<f64> {
        self.lock().cpu_power_watts()
    }

    /// 1-liner: queries only CPU telemetry and returns CPU package temperature in Celsius
    /// (Linux `hwmon`, or Windows `experimental-pawnio` when available).
    #[must_use]
    pub fn cpu_temp_celsius(&self) -> Option<f64> {
        self.lock().cpu_temp_celsius()
    }

    /// 1-liner: queries only CPU telemetry and returns total CPU utilization percentage.
    #[must_use]
    pub fn cpu_usage_percent(&self) -> Option<f64> {
        self.lock().cpu_usage_percent()
    }

    /// 1-liner: queries only memory and returns physical RAM utilization percentage (`0.0..=100.0`),
    /// or `None` if memory telemetry failed.
    #[must_use]
    pub fn memory_usage_percent(&self) -> Option<f64> {
        self.lock().memory_usage_percent()
    }

    /// 1-liner: queries only CPU + GPU and sums directly measured power draw in Watts.
    #[must_use]
    pub fn measured_power_watts(&self) -> Option<f64> {
        self.lock().measured_power_watts()
    }

    /// Polls **only** CPU, memory, and GPU and returns a minimal flat [`QuickSummary`] for overlays/HUDs.
    ///
    /// When `min_refresh_interval` is active and a fresh published snapshot exists, this serves the
    /// summary non-blocking from `latest_snapshot` without acquiring the polling `Mutex`.
    #[must_use]
    pub fn quick_summary(&self) -> QuickSummary {
        let active_interval = self.min_refresh_interval.filter(|i| !i.is_zero());
        if let Some(interval) = active_interval {
            if let Some(pub_snap) = self.read_latest().as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                return pub_snap.latest.quick_summary();
            }
            if let Some((captured_at, summary)) = self
                .latest_summary
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                && captured_at.elapsed() < interval
            {
                return summary.clone();
            }
        }
        let mut inner = self.lock();
        if let Some(interval) = active_interval {
            if let Some(pub_snap) = self.read_latest().as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                return pub_snap.latest.quick_summary();
            }
            if let Some((captured_at, summary)) = self
                .latest_summary
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                && captured_at.elapsed() < interval
            {
                return summary.clone();
            }
        }
        let summary = inner.quick_summary();
        if active_interval.is_some() && summary.has_any_value() {
            *self
                .latest_summary
                .write()
                .unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), summary.clone()));
        }
        summary
    }
}

impl SharedMonitor {
    /// Spawns a managed background polling loop driving this `SharedMonitor`.
    pub fn spawn_loop(self: &Arc<Self>, interval: Duration) -> Result<MonitorLoop, ChlError> {
        MonitorLoop::spawn(Arc::clone(self), interval)
    }
}
