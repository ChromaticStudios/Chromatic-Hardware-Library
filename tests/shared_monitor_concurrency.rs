//! External-crate integration tests for `SharedMonitor` concurrency, double-checked locking,
//! fast-path metrics, and constructing `#[non_exhaustive]` snapshot types via `Default`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use chromatic_hardware::{
    ChlError, CpuProvider, CpuSnapshot, DataFreshness, GpuProvider, GpuSnapshot, HardwareMonitor,
    HardwareSnapshot, MemoryProvider, MemorySnapshot, MonitorConfig, MonitorState, NetworkProvider,
    NetworkSnapshot, ProcessInfo, ProviderSet, QuickSummary, SensorReading, SharedMonitor,
    StorageProvider, StorageSnapshot, SystemProvider, SystemSnapshot, ThermalProvider,
    ThermalSnapshot,
};

struct DefaultCpuProvider {
    calls: Option<Arc<AtomicUsize>>,
    delay: Duration,
}
impl CpuProvider for DefaultCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        if let Some(calls) = &self.calls {
            calls.fetch_add(1, Ordering::SeqCst);
        }
        if !self.delay.is_zero() {
            thread::sleep(self.delay);
        }
        Ok(CpuSnapshot::default())
    }
}

struct DefaultMemoryProvider;
impl MemoryProvider for DefaultMemoryProvider {
    fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
        Ok(MemorySnapshot::default())
    }
}

struct DefaultGpuProvider;
impl GpuProvider for DefaultGpuProvider {
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        Ok(GpuSnapshot::default())
    }
}

struct DefaultStorageProvider;
impl StorageProvider for DefaultStorageProvider {
    fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
        Ok(StorageSnapshot::default())
    }
}

struct DefaultNetworkProvider;
impl NetworkProvider for DefaultNetworkProvider {
    fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
        Ok(NetworkSnapshot::default())
    }
}

struct DefaultSystemProvider;
impl SystemProvider for DefaultSystemProvider {
    fn read(&mut self, _include_processes: bool) -> Result<SystemSnapshot, ChlError> {
        Ok(SystemSnapshot::default())
    }

    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        Ok(Vec::new())
    }
}

struct DefaultThermalProvider;
impl ThermalProvider for DefaultThermalProvider {
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
        Ok(ThermalSnapshot::default())
    }
}

fn provider_set(calls: Option<Arc<AtomicUsize>>, delay: Duration) -> ProviderSet {
    ProviderSet::builder()
        .cpu(DefaultCpuProvider { calls, delay })
        .memory(DefaultMemoryProvider)
        .gpu(DefaultGpuProvider)
        .storage(DefaultStorageProvider)
        .network(DefaultNetworkProvider)
        .system(DefaultSystemProvider)
        .thermal(DefaultThermalProvider)
        .build()
        .expect("valid provider set")
}

#[test]
fn external_custom_providers_and_quick_summary_default_compile() {
    let summary = QuickSummary::default();
    assert!(summary.cpu_usage_percent.is_none());

    let default_snap = HardwareSnapshot::default();
    assert_eq!(default_snap.freshness, DataFreshness::Stale);
    let default_reading = SensorReading::default();
    assert!(default_reading.value.is_none());

    let monitor =
        SharedMonitor::with_providers(MonitorConfig::default(), provider_set(None, Duration::ZERO))
            .expect("valid providers");
    let snap = monitor.read_all().expect("read_all should succeed");
    assert_eq!(snap.freshness, DataFreshness::Fresh);
    assert!(monitor.latest_snapshot().is_some());
}

#[test]
fn shared_monitor_fast_path_hits_are_counted_and_reset() {
    let config = MonitorConfig::default().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = SharedMonitor::with_providers(config, provider_set(None, Duration::ZERO))
        .expect("valid providers");

    let first = monitor.read_all().expect("first poll");
    assert_eq!(first.freshness, DataFreshness::Fresh);

    for _ in 0..5 {
        let hit = monitor.read_all().expect("fast path hit");
        assert_eq!(hit.freshness, DataFreshness::Cached);
    }

    let metrics = monitor.metrics();
    assert_eq!(metrics.read_all.calls, 6);
    assert_eq!(metrics.read_all.cache_misses, 1);
    assert_eq!(metrics.read_all.cache_hits, 5);

    monitor.reset_metrics();
    let after_reset = monitor.metrics();
    assert_eq!(after_reset.read_all.calls, 0);
    assert_eq!(after_reset.read_all.cache_hits, 0);
    assert_eq!(after_reset.read_all.cache_misses, 0);
}

#[test]
fn shared_monitor_double_checked_locking_coalesces_slow_cold_burst() {
    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = Arc::new(
        SharedMonitor::with_providers(
            config,
            provider_set(Some(Arc::clone(&calls)), Duration::from_millis(25)),
        )
        .expect("valid providers"),
    );

    let threads = 8;
    let barrier = Arc::new(Barrier::new(threads));
    let mut handles = Vec::with_capacity(threads);

    for _ in 0..threads {
        let m = Arc::clone(&monitor);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            m.read_all().expect("burst read_all")
        }));
    }

    let results: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().expect("worker must not panic"))
        .collect();

    // Only one live provider poll should have executed across all 8 concurrent callers.
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let fresh_count = results
        .iter()
        .filter(|s| s.freshness == DataFreshness::Fresh)
        .count();
    let cached_snaps: Vec<_> = results
        .iter()
        .filter(|s| s.freshness == DataFreshness::Cached)
        .collect();
    assert_eq!(fresh_count, 1);
    assert_eq!(cached_snaps.len(), threads - 1);

    // Every coalesced waiter shares the exact same cached Arc allocation.
    for s in &cached_snaps[1..] {
        assert!(Arc::ptr_eq(cached_snaps[0], s));
    }

    // `latest_snapshot()` must retain Fresh (never degraded to Cached by waiters).
    let latest = monitor.latest_snapshot().expect("latest_snapshot present");
    assert_eq!(latest.freshness, DataFreshness::Fresh);

    let metrics = monitor.metrics();
    assert_eq!(metrics.read_all.calls, threads as u64);
    assert_eq!(metrics.read_all.cache_misses, 1);
    assert_eq!(metrics.read_all.cache_hits, (threads - 1) as u64);
}

#[test]
fn shared_monitor_concurrent_read_and_state_invalidation() {
    let config = MonitorConfig::default().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = Arc::new(
        SharedMonitor::with_providers(config, provider_set(None, Duration::from_millis(2)))
            .expect("valid providers"),
    );
    let _ = monitor.read_all().expect("initial poll");

    let threads = 4;
    let barrier = Arc::new(Barrier::new(threads + 1));
    let mut handles = Vec::with_capacity(threads);

    for _ in 0..threads {
        let m = Arc::clone(&monitor);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            for _ in 0..20 {
                let _ = m.read_all();
                let _ = m.latest_snapshot();
                let _ = m.metrics();
            }
        }));
    }

    barrier.wait();
    for _ in 0..10 {
        monitor.clear_caches();
        assert_eq!(monitor.state(), MonitorState::Active);
    }

    for h in handles {
        h.join().expect("worker thread must not panic");
    }

    // Custom-provider monitors reject Inactive transitions; clear_caches() empties latest_snapshot.
    assert!(matches!(
        monitor.set_state(MonitorState::Inactive),
        Err(ChlError::InvalidConfig(_))
    ));
    monitor.clear_caches();
    assert!(monitor.latest_snapshot().is_none());
}

#[test]
fn shared_monitor_quick_summary_uses_non_blocking_latest_snapshot() {
    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = SharedMonitor::with_providers(
        config,
        provider_set(Some(Arc::clone(&calls)), Duration::ZERO),
    )
    .expect("valid providers");

    let _ = monitor.read_all().expect("initial poll");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Calling quick_summary() within min_refresh_interval serves from latest_snapshot without polling CPU.
    let _summary = monitor.quick_summary();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    monitor.clear_caches();
    assert!(monitor.latest_snapshot().is_none());
}

#[test]
fn shared_monitor_smart_defaults_advances_latest_snapshot_and_keeps_fast_path() {
    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default()
        .with_category_ttls(chromatic_hardware::CategoryCacheTtls::smart_defaults())
        .with_min_refresh_interval(Some(Duration::from_millis(20)));
    let monitor = SharedMonitor::with_providers(
        config,
        provider_set(Some(Arc::clone(&calls)), Duration::ZERO),
    )
    .expect("valid providers");

    let snap1 = monitor.read_all().expect("first poll");
    assert_eq!(snap1.freshness, DataFreshness::Fresh);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Wait past `min_refresh_interval` (20 ms) and `cpu` TTL (100 ms) while `storage` (2 s)
    // and `system` (30 s) stay cached.
    thread::sleep(Duration::from_millis(120));

    let snap2 = monitor.read_all().expect("second poll");
    assert_eq!(snap2.freshness, DataFreshness::Cached);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // `latest_snapshot()` MUST advance to `snap2`, NOT stay frozen on `snap1` for 30 s.
    let latest = monitor.latest_snapshot().expect("latest_snapshot");
    assert!(Arc::ptr_eq(&latest, &snap2));

    // Subsequent call within 20 ms MUST hit the non-blocking fast path (no 3rd CPU poll).
    let snap3 = monitor.read_all().expect("fast-path hit");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(snap3.freshness, DataFreshness::Cached);
}

#[test]
fn shared_monitor_open_breaker_keeps_fresh_categories_updating() {
    struct AlwaysFailStorage;
    impl StorageProvider for AlwaysFailStorage {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            Err(ChlError::ProviderFailed {
                provider: "storage",
                message: "simulated fault".to_owned(),
            })
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default()
        .with_category_cache_ttl(None)
        .with_min_refresh_interval(Some(Duration::from_millis(15)))
        .with_provider_failure_backoff(Some(Duration::from_secs(30)));
    let monitor = SharedMonitor::with_providers(
        config,
        ProviderSet::builder()
            .cpu(DefaultCpuProvider {
                calls: Some(Arc::clone(&calls)),
                delay: Duration::ZERO,
            })
            .memory(DefaultMemoryProvider)
            .gpu(DefaultGpuProvider)
            .storage(AlwaysFailStorage)
            .network(DefaultNetworkProvider)
            .system(DefaultSystemProvider)
            .thermal(DefaultThermalProvider)
            .build()
            .expect("valid provider set"),
    )
    .expect("valid providers");

    // Trip storage breaker (3 consecutive live failures).
    for _ in 0..3 {
        let _ = monitor.storage();
    }

    let snap1 = monitor.read_all().expect("poll with open breaker");
    assert_eq!(snap1.freshness, DataFreshness::Fresh);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    thread::sleep(Duration::from_millis(25));

    let snap2 = monitor.read_all().expect("second poll with open breaker");
    assert_eq!(snap2.freshness, DataFreshness::Fresh);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let latest = monitor.latest_snapshot().expect("latest_snapshot");
    assert!(Arc::ptr_eq(&latest, &snap2));
}

#[cfg(feature = "prometheus")]
#[test]
fn read_selected_to_prometheus_omits_unqueried_providers() {
    let monitor =
        SharedMonitor::with_providers(MonitorConfig::default(), provider_set(None, Duration::ZERO))
            .expect("valid providers");
    let snap = monitor
        .read_selected(&[chromatic_hardware::HardwareCategory::Cpu])
        .expect("read_selected cpu");
    let prom = snap.to_prometheus();
    assert!(prom.contains("chl_provider_ok{category=\"cpu\"} 1"));
    assert!(!prom.contains("category=\"memory\""));
    assert!(!prom.contains("category=\"gpu\""));
    assert!(!prom.contains("category=\"storage\""));
    assert!(!prom.contains("category=\"network\""));
    assert!(!prom.contains("category=\"system\""));
    assert!(!prom.contains("category=\"thermal\""));
}

#[test]
fn shared_monitor_quick_summary_caches_within_interval_without_read_all() {
    struct ValidCpuProvider {
        calls: Arc<AtomicUsize>,
    }
    impl CpuProvider for ValidCpuProvider {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut snap = CpuSnapshot::default();
            snap.total_utilization_percent = Some(42.0);
            Ok(snap)
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default()
        .with_category_cache_ttl(None)
        .with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = SharedMonitor::with_providers(
        config,
        ProviderSet::builder()
            .cpu(ValidCpuProvider {
                calls: Arc::clone(&calls),
            })
            .memory(DefaultMemoryProvider)
            .gpu(DefaultGpuProvider)
            .storage(DefaultStorageProvider)
            .network(DefaultNetworkProvider)
            .system(DefaultSystemProvider)
            .thermal(DefaultThermalProvider)
            .build()
            .expect("valid provider set"),
    )
    .expect("valid providers");

    let s1 = monitor.quick_summary();
    assert_eq!(s1.cpu_usage_percent, Some(42.0));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let s2 = monitor.quick_summary();
    assert_eq!(s2.cpu_usage_percent, Some(42.0));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    monitor.clear_caches();
    let _ = monitor.quick_summary();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn with_providers_rejects_inactive_initial_state() {
    let config = MonitorConfig::default().with_initial_state(MonitorState::Inactive);
    let res = HardwareMonitor::with_providers(config, provider_set(None, Duration::ZERO));
    assert!(matches!(res, Err(ChlError::InvalidConfig(_))));
}

#[test]
fn failed_provider_snapshot_is_not_pinned_in_category_cache() {
    struct FailOnceThenOkCpu {
        calls: Arc<AtomicUsize>,
    }
    impl CpuProvider for FailOnceThenOkCpu {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err(ChlError::ProviderFailed {
                    provider: "cpu",
                    message: "transient error".to_owned(),
                })
            } else {
                Ok(CpuSnapshot::default())
            }
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default()
        .with_category_cache_ttl(Some(Duration::from_secs(60)))
        .with_provider_failure_backoff(None);
    let mut monitor = HardwareMonitor::with_providers(
        config,
        ProviderSet::builder()
            .cpu(FailOnceThenOkCpu {
                calls: Arc::clone(&calls),
            })
            .memory(DefaultMemoryProvider)
            .gpu(DefaultGpuProvider)
            .storage(DefaultStorageProvider)
            .network(DefaultNetworkProvider)
            .system(DefaultSystemProvider)
            .thermal(DefaultThermalProvider)
            .build()
            .expect("valid provider set"),
    )
    .expect("valid providers");

    assert!(!monitor.cpu().is_ok());
    assert!(monitor.cpu().is_ok());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn clear_caches_propagates_to_providers() {
    struct TrackingCpuProvider {
        clears: Arc<AtomicUsize>,
    }
    impl CpuProvider for TrackingCpuProvider {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            Ok(CpuSnapshot::default())
        }
        fn clear_caches(&mut self) {
            self.clears.fetch_add(1, Ordering::SeqCst);
        }
    }

    let clears = Arc::new(AtomicUsize::new(0));
    let monitor = SharedMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet::builder()
            .cpu(TrackingCpuProvider {
                clears: Arc::clone(&clears),
            })
            .memory(DefaultMemoryProvider)
            .gpu(DefaultGpuProvider)
            .storage(DefaultStorageProvider)
            .network(DefaultNetworkProvider)
            .system(DefaultSystemProvider)
            .thermal(DefaultThermalProvider)
            .build()
            .expect("valid provider set"),
    )
    .expect("valid providers");

    monitor.clear_caches();
    assert_eq!(clears.load(Ordering::SeqCst), 1);
}

#[test]
fn shared_monitor_quick_summary_does_not_cache_all_none_failure() {
    let calls = Arc::new(AtomicUsize::new(0));
    let config = MonitorConfig::default()
        .with_category_cache_ttl(None)
        .with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = SharedMonitor::with_providers(
        config,
        provider_set(Some(Arc::clone(&calls)), Duration::ZERO),
    )
    .expect("valid providers");

    // Default mock providers yield an all-None QuickSummary; it must NOT be cached across polls.
    let s1 = monitor.quick_summary();
    assert!(s1.cpu_usage_percent.is_none());
    assert!(s1.memory_usage_percent.is_none());
    assert!(s1.gpu_usage_percent.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let _ = monitor.quick_summary();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
