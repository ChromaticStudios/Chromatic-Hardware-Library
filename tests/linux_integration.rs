//! Live Linux integration tests for CHL (`/proc`, `/sys`, `hwmon`, `DRM`).

#![cfg(target_os = "linux")]

use chromatic_hardware::{HardwareMonitor, MonitorConfig, ReadingStatus, SharedMonitor};

#[test]
fn linux_monitor_initializes_and_reads_live_hardware() {
    let mut monitor = HardwareMonitor::new().expect("HardwareMonitor::new should succeed on Linux");
    let snap = monitor
        .read_all()
        .expect("read_all should succeed on Linux");

    assert!(snap.memory.total_physical_bytes > 0);
    assert!(snap.memory.used_physical_bytes <= snap.memory.total_physical_bytes);
    assert!((0.0..=100.0).contains(&snap.memory.utilization_percent));

    assert!(!snap.cpu.info.name.is_empty());
    assert!(snap.cpu.info.physical_cores >= 1);
    assert!(snap.cpu.info.logical_processors >= snap.cpu.info.physical_cores);

    assert!(!snap.system.os.name.is_empty());
    assert!(!snap.system.os.hostname.is_empty());

    for sensor in &snap.sensors {
        if sensor.status == ReadingStatus::Ok {
            assert!(
                sensor.value.is_some(),
                "sensor {} reported Ok without a value",
                sensor.id
            );
        } else {
            assert!(
                sensor.value.is_none(),
                "sensor {} reported {} with fabricated value {:?}",
                sensor.id,
                sensor.status,
                sensor.value
            );
        }
    }
}

#[test]
fn linux_process_enumeration_includes_current_process() {
    let mut monitor =
        HardwareMonitor::with_config(MonitorConfig::new().with_include_processes(false))
            .expect("monitor init should succeed");
    let procs = monitor.processes().expect("processes() should succeed");
    let current_pid = std::process::id();
    assert!(
        procs.iter().any(|p| p.pid == current_pid),
        "current PID {current_pid} should appear in /proc listing"
    );
}

#[test]
fn linux_shared_monitor_read_all_and_quick_summary() {
    let monitor = SharedMonitor::new().expect("SharedMonitor::new should succeed on Linux");
    let snap = monitor
        .read_all()
        .expect("SharedMonitor::read_all should succeed");
    assert!(snap.memory.total_physical_bytes > 0);

    let summary = monitor.quick_summary();
    assert!(summary.memory_usage_percent.is_some());
    assert!(summary.memory_used_gib.is_some());
}

#[cfg(feature = "prometheus")]
#[test]
fn linux_read_selected_cpu_only_and_prometheus_filtering() {
    use chromatic_hardware::HardwareCategory;

    let mut monitor = HardwareMonitor::new().expect("HardwareMonitor::new should succeed on Linux");
    let snap = monitor
        .read_selected(&[HardwareCategory::Cpu])
        .expect("read_selected(Cpu) should succeed");
    let prom = snap.to_prometheus();
    assert!(prom.contains("chl_provider_ok{category=\"cpu\"}"));
    assert!(!prom.contains("category=\"storage\""));
    assert!(!prom.contains("category=\"network\""));
}

#[test]
fn linux_clear_caches_and_repeated_polling_succeed() {
    let mut monitor = HardwareMonitor::new().expect("HardwareMonitor::new should succeed on Linux");
    for _ in 0..3 {
        let snap = monitor.read_all().expect("read_all should succeed");
        assert!(snap.providers_ok());
        monitor.clear_caches();
    }
}

#[test]
fn linux_uptime_and_memory_counters_are_sane() {
    let mut monitor = HardwareMonitor::new().expect("HardwareMonitor::new should succeed on Linux");
    let snap = monitor.read_all().expect("read_all should succeed");
    assert!(snap.system.uptime_seconds.is_some_and(|s| s > 0));
    assert!(snap.memory.handle_count.is_some_and(|h| h > 0));
    assert!(snap.memory.thread_count.is_some_and(|t| t > 0));
}
