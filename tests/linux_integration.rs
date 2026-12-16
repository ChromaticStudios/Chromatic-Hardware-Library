//! Live Linux integration tests for CHL (`/proc`, `/sys`, `hwmon`, `DRM`).

#![cfg(target_os = "linux")]

use chromatic_hardware::{HardwareMonitor, MonitorConfig, ReadingStatus};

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
