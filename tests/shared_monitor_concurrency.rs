//! External-crate integration tests for `SharedMonitor` concurrency, fast-path metrics,
//! and constructing `#[non_exhaustive]` snapshot types via `Default` inside custom providers.

use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use chromatic_hardware::{
    ChlError, CpuProvider, CpuSnapshot, DataFreshness, GpuProvider, GpuSnapshot, MemoryProvider,
    MemorySnapshot, MonitorConfig, MonitorState, NetworkProvider, NetworkSnapshot, ProcessInfo,
    ProviderSet, SharedMonitor, StorageProvider, StorageSnapshot, SystemProvider, SystemSnapshot,
    ThermalProvider, ThermalSnapshot,
};

struct DefaultCpuProvider;
impl CpuProvider for DefaultCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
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

fn default_provider_set() -> ProviderSet {
    ProviderSet {
        cpu: Box::new(DefaultCpuProvider),
        memory: Box::new(DefaultMemoryProvider),
        gpu: Box::new(DefaultGpuProvider),
        storage: Box::new(DefaultStorageProvider),
        network: Box::new(DefaultNetworkProvider),
        system: Box::new(DefaultSystemProvider),
        thermal: Box::new(DefaultThermalProvider),
    }
}

#[test]
fn external_custom_providers_compile_with_default_snapshots() {
    let monitor = SharedMonitor::with_providers(MonitorConfig::default(), default_provider_set());
    let snap = monitor.read_all().expect("read_all should succeed");
    assert_eq!(snap.freshness, DataFreshness::Fresh);
    assert!(monitor.latest_snapshot().is_some());
}

#[test]
fn shared_monitor_fast_path_hits_are_counted_and_reset() {
    let config = MonitorConfig::default().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = SharedMonitor::with_providers(config, default_provider_set());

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
fn shared_monitor_concurrent_read_and_invalidation_preserve_lock_order() {
    let config = MonitorConfig::default().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let monitor = Arc::new(SharedMonitor::with_providers(
        config,
        default_provider_set(),
    ));
    let _ = monitor.read_all().expect("initial poll");

    let threads = 4;
    let barrier = Arc::new(Barrier::new(threads + 1));
    let mut handles = Vec::with_capacity(threads);

    for _ in 0..threads {
        let m = Arc::clone(&monitor);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            for _ in 0..50 {
                let _ = m.read_all();
                let _ = m.latest_snapshot();
            }
        }));
    }

    barrier.wait();
    for _ in 0..10 {
        let _ = monitor.set_state(MonitorState::Waiting);
        monitor.trim_memory();
        let _ = monitor.set_state(MonitorState::Active);
    }

    for h in handles {
        h.join().expect("worker thread must not panic");
    }

    // After all racing polls finish, invalidating leaves `latest_snapshot()` as None.
    monitor
        .set_state(MonitorState::Inactive)
        .expect("set_state Inactive");
    assert!(monitor.latest_snapshot().is_none());
}
