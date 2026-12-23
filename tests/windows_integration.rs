//! Hardware-independent Windows integration tests for CHL Phase 1.

#![cfg(windows)]

use std::thread;
use std::time::Duration;

use chromatic_hardware::{HardwareMonitor, MonitorConfig, ReadingStatus};

#[test]
fn monitor_initializes_and_reads_live_hardware_without_admin() {
    let mut monitor =
        HardwareMonitor::new().expect("HardwareMonitor::new should succeed on Windows");

    let first = monitor.read_all().expect("initial read_all should succeed");

    // Memory invariants
    assert!(first.memory.total_physical_bytes > 0);
    assert!(first.memory.used_physical_bytes <= first.memory.total_physical_bytes);
    assert!((0.0..=100.0).contains(&first.memory.utilization_percent));

    // CPU topology invariants
    assert!(!first.cpu.info.name.is_empty());
    assert!(first.cpu.info.physical_cores >= 1);
    assert!(first.cpu.info.logical_processors >= first.cpu.info.physical_cores);

    // System invariants
    assert!(first.system.uptime_seconds.is_some_and(|s| s > 0));
    assert!(!first.system.os.build.is_empty());
    assert!(!first.system.os.hostname.is_empty());

    // Logical volumes invariant (Windows always has at least the system volume)
    assert!(!first.storage.volumes.is_empty());

    // Wait briefly so delta-based rate counters (CPU total utilization) have two samples.
    thread::sleep(Duration::from_millis(250));
    let second = monitor.read_all().expect("second read_all should succeed");

    let cpu_util = second
        .cpu
        .total_utilization_percent
        .expect("CPU utilization should be available on 2nd sample");
    assert!((0.0..=100.0).contains(&cpu_util));

    // Metrics tracking must record fresh polls accurately.
    assert!(monitor.metrics().read_all.cache_misses >= 2);

    // Never fabricate values on non-Ok sensors, and never report SMART OK when predict_failure is None
    for disk in &second.storage.physical_disks {
        if disk.health.predict_failure.is_none() {
            assert_ne!(
                disk.health.status,
                ReadingStatus::Ok,
                "disk {} reported SMART status OK without predict_failure value",
                disk.index
            );
        }
    }

    for sensor in &second.sensors {
        if sensor.status == ReadingStatus::Ok {
            assert!(
                sensor.value.is_some(),
                "sensor {} has ReadingStatus::Ok but value is None",
                sensor.id
            );
        } else {
            assert!(
                sensor.value.is_none(),
                "sensor {} has status {} but fabricated a value {:?}",
                sensor.id,
                sensor.status,
                sensor.value
            );
        }
    }
}

#[test]
fn process_enumeration_includes_current_process() {
    let mut monitor =
        HardwareMonitor::with_config(MonitorConfig::new().with_include_processes(false))
            .expect("monitor init should succeed");
    let procs = monitor.processes().expect("processes() should succeed");
    assert!(!procs.is_empty());

    let current_pid = std::process::id();
    assert!(
        procs.iter().any(|p| p.pid == current_pid),
        "current process PID {current_pid} should appear in process list"
    );
}

#[test]
fn repeated_polling_and_reinit_does_not_leak_memory() {
    let pid = std::process::id();
    let get_rss = |m: &mut HardwareMonitor| -> u64 {
        m.processes()
            .expect("processes() should succeed")
            .into_iter()
            .find(|p| p.pid == pid)
            .and_then(|p| p.memory_bytes)
            .expect("current process memory should be readable")
    };

    for _ in 0..3 {
        let mut monitor = HardwareMonitor::new().expect("monitor init should succeed");
        let _ = monitor.read_all().expect("warmup poll should succeed");
        let before_rss = get_rss(&mut monitor);
        for _ in 0..20 {
            let _ = monitor.read_all().expect("poll should succeed");
        }
        let after_rss = get_rss(&mut monitor);
        let growth = after_rss.saturating_sub(before_rss);
        assert!(
            growth < 32 * 1024 * 1024,
            "unexpected working-set growth across 20 polls: {growth} bytes"
        );
    }
}

#[test]
fn concurrent_monitors_poll_safely_across_threads() {
    let mut handles = Vec::new();
    for _ in 0..3 {
        handles.push(thread::spawn(|| {
            let mut monitor = HardwareMonitor::new().expect("threaded monitor init should succeed");
            for _ in 0..5 {
                let snap = monitor
                    .read_all()
                    .expect("threaded read_all should succeed");
                assert!(snap.memory.total_physical_bytes > 0);
                assert!(!snap.cpu.info.name.is_empty());
            }
        }));
    }
    for h in handles {
        h.join().expect("monitor worker thread must not panic");
    }
}

#[test]
fn network_fast_path_preserves_interfaces_across_polls() {
    let mut monitor = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(None),
    )
    .expect("monitor init should succeed");

    // 1st poll triggers full GetIfTable2 topology scan; 2nd poll uses GetIfEntry2 fast path.
    let first = monitor.network();
    thread::sleep(Duration::from_millis(20));
    let second = monitor.network();

    assert_eq!(first.interfaces.len(), second.interfaces.len());
    for iface2 in &second.interfaces {
        let iface1 = first
            .interfaces
            .iter()
            .find(|i| i.luid == iface2.luid)
            .expect("interface LUID from 2nd poll must match 1st poll");
        assert_eq!(iface1.alias, iface2.alias);
        assert_eq!(iface1.is_physical, iface2.is_physical);
    }
}
