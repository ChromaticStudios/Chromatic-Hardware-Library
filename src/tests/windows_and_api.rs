//! Dedicated `MonitorLoop`, throttling alert, and API tests for `v0.9.0-beta.4`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use crate::config::{AlertThresholds, MonitorConfig};
use crate::error::ChlError;
use crate::monitor::{SharedMonitor, collect_hardware_alerts_with_gpu};
use crate::providers::{
    CpuProvider, GpuProvider, MemoryProvider, NetworkProvider, ProviderSet, StorageProvider,
    SystemProvider, ThermalProvider,
};
use crate::types::hardware::enums::decode_nvml_throttle_reasons;
use crate::types::{
    AdapterId, AlertEvidence, AlertSeverity, CpuSnapshot, DataSource, GpuAdapterInfo, GpuSnapshot,
    HardwareCategory, HardwareSnapshot, MemorySnapshot, NetworkSnapshot, ProcessInfo,
    ReadingStatus, SensorId, SensorReading, SensorUnit, SensorValue, StorageSnapshot,
    SystemSnapshot, ThermalSnapshot, ThrottleReason,
};

struct LoopCpu;
impl CpuProvider for LoopCpu {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        Ok(CpuSnapshot {
            total_utilization_percent: Some(15.0),
            ..CpuSnapshot::default()
        })
    }
}
struct LoopMem;
impl MemoryProvider for LoopMem {
    fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
        Ok(MemorySnapshot::default())
    }
}
struct LoopGpu {
    thermal_throttle: bool,
}
impl GpuProvider for LoopGpu {
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        let reasons = if self.thermal_throttle {
            vec![ThrottleReason::Thermal]
        } else {
            Vec::new()
        };
        Ok(GpuSnapshot {
            adapters: vec![GpuAdapterInfo {
                index: 0,
                name: "Test GPU".to_owned(),
                id: AdapterId::WindowsLuid(1),
                is_software: false,
                throttle_reasons: reasons,
                ..GpuAdapterInfo::default()
            }],
            sensors: Vec::new(),
        })
    }
}
struct LoopStorage;
impl StorageProvider for LoopStorage {
    fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
        Ok(StorageSnapshot::default())
    }
}
struct LoopNet;
impl NetworkProvider for LoopNet {
    fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
        Ok(NetworkSnapshot::default())
    }
}
struct LoopSys;
impl SystemProvider for LoopSys {
    fn read(&mut self, _: bool) -> Result<SystemSnapshot, ChlError> {
        Ok(SystemSnapshot::default())
    }
    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        Ok(Vec::new())
    }
}
struct LoopThermal;
impl ThermalProvider for LoopThermal {
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
        Ok(ThermalSnapshot::default())
    }
}

#[test]
fn v090_beta4_monitor_loop_subscribe_alert_and_clean_stop() {
    let set = ProviderSet::builder()
        .cpu(LoopCpu)
        .memory(LoopMem)
        .gpu(LoopGpu {
            thermal_throttle: true,
        })
        .storage(LoopStorage)
        .network(LoopNet)
        .system(LoopSys)
        .thermal(LoopThermal)
        .build()
        .expect("valid provider set");

    let shared = Arc::new(
        SharedMonitor::with_providers(MonitorConfig::default(), set).expect("valid monitor"),
    );
    let monitor_loop = shared
        .spawn_loop(Duration::from_millis(15))
        .expect("spawn monitor loop");
    let sub = monitor_loop.subscribe(4);
    let alert_hits = Arc::new(AtomicUsize::new(0));
    let alert_hits_cb = Arc::clone(&alert_hits);
    monitor_loop.on_alert(move |alert| {
        if alert.source_id.contains("throttle.thermal") {
            alert_hits_cb.fetch_add(1, Ordering::SeqCst);
        }
    });

    let snap = sub
        .recv_timeout(Duration::from_secs(2))
        .expect("should receive snapshot from MonitorLoop");
    assert_eq!(snap.cpu.total_utilization_percent, Some(15.0));
    assert!(
        snap.alerts
            .iter()
            .any(|a| a.source_id == "gpu.0.throttle.thermal")
    );
    monitor_loop.stop();
}

#[test]
fn v090_beta4_gpu_thermal_throttle_alert_confirmed() {
    let gpu = GpuSnapshot {
        adapters: vec![GpuAdapterInfo {
            index: 0,
            name: "RTX 4090".to_owned(),
            is_software: false,
            throttle_reasons: vec![ThrottleReason::Thermal, ThrottleReason::PowerCap],
            ..GpuAdapterInfo::default()
        }],
        sensors: Vec::new(),
    };
    let alerts = collect_hardware_alerts_with_gpu(
        &MemorySnapshot::default(),
        &StorageSnapshot::default(),
        Some(&gpu),
        &AlertThresholds::default(),
    );
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].severity, AlertSeverity::Warning);
    assert_eq!(alerts[0].evidence, AlertEvidence::Confirmed);
    assert_eq!(alerts[0].source_id, "gpu.0.throttle.thermal");
}

#[test]
fn v090_beta4_throttle_reason_display() {
    assert_eq!(ThrottleReason::Thermal.to_string(), "Thermal");
    assert_eq!(
        ThrottleReason::HardwareSlowdown.to_string(),
        "Hardware Slowdown"
    );
    assert_eq!(ThrottleReason::PowerCap.to_string(), "Power Cap");
    assert_eq!(ThrottleReason::CurrentLimit.to_string(), "Current Limit");
}

#[test]
fn v090_beta5_decode_nvml_throttle_reasons_distinguishes_hw_slowdown() {
    assert_eq!(
        decode_nvml_throttle_reasons(0x08 | 0x40),
        vec![ThrottleReason::HardwareSlowdown, ThrottleReason::Thermal]
    );
    assert_eq!(
        decode_nvml_throttle_reasons(0x02),
        vec![ThrottleReason::Unknown]
    );
    assert!(decode_nvml_throttle_reasons(0).is_empty());
}

#[test]
fn v090_beta5_monitor_loop_isolates_panicking_callback_and_reentrant_registration() {
    let set = ProviderSet::builder()
        .cpu(LoopCpu)
        .memory(LoopMem)
        .gpu(LoopGpu {
            thermal_throttle: true,
        })
        .storage(LoopStorage)
        .network(LoopNet)
        .system(LoopSys)
        .thermal(LoopThermal)
        .build()
        .expect("valid provider set");

    let shared = Arc::new(
        SharedMonitor::with_providers(MonitorConfig::default(), set).expect("valid monitor"),
    );
    let monitor_loop = shared
        .spawn_loop(Duration::from_millis(15))
        .expect("spawn monitor loop");
    let sub = monitor_loop.subscribe(4);
    let survived_hits = Arc::new(AtomicUsize::new(0));
    let survived_cb = Arc::clone(&survived_hits);
    let error_hits = Arc::new(AtomicUsize::new(0));
    let error_cb = Arc::clone(&error_hits);

    monitor_loop.on_error(move |_| {
        error_cb.fetch_add(1, Ordering::SeqCst);
    });
    monitor_loop.on_alert(|_| {
        panic!("simulated user callback panic");
    });
    monitor_loop.on_alert(move |alert| {
        if alert.source_id == "gpu.0.throttle.thermal" {
            survived_cb.fetch_add(1, Ordering::SeqCst);
        }
    });

    // Wait for at least two ticks so both the panicking and surviving callbacks run.
    let _ = sub
        .recv_timeout(Duration::from_secs(2))
        .expect("first snapshot");
    let _ = sub
        .recv_timeout(Duration::from_secs(2))
        .expect("second snapshot");
    monitor_loop.stop();

    assert!(
        survived_hits.load(Ordering::SeqCst) >= 1,
        "surviving alert callback must still fire after sibling panic"
    );
    assert_eq!(monitor_loop.poll_error_count(), 0);
    assert_eq!(error_hits.load(Ordering::SeqCst), 0);
}

#[test]
fn v090_beta5_thermal_fans_and_voltages_in_sensor_lookup_and_error_scan() {
    let fan_id = SensorId::new("thermal.hwmon0.fan1");
    let volt_id = SensorId::new("thermal.hwmon0.in0");
    let mut fan = SensorReading::unavailable(
        fan_id.clone(),
        "Chassis Fan 1",
        HardwareCategory::Thermal,
        SensorUnit::Rpm,
        DataSource::SysFs,
    );
    fan.status = ReadingStatus::IoFault("simulated io error".to_owned());
    let volt = SensorReading::unavailable(
        volt_id.clone(),
        "Vcore",
        HardwareCategory::Thermal,
        SensorUnit::Volts,
        DataSource::SysFs,
    );
    let snap = HardwareSnapshot {
        thermal: ThermalSnapshot {
            fans: vec![fan],
            voltages: vec![volt],
            ..ThermalSnapshot::default()
        },
        ..HardwareSnapshot::default()
    };

    assert!(snap.sensor(fan_id.as_ref()).is_some());
    assert!(snap.sensor(volt_id.as_ref()).is_some());
    assert!(snap.has_sensor_errors());

    let healthy = HardwareSnapshot {
        thermal: ThermalSnapshot {
            fans: vec![SensorReading::ok(
                fan_id.clone(),
                "Chassis Fan 1",
                HardwareCategory::Thermal,
                SensorValue::Unsigned(1200),
                SensorUnit::Rpm,
                DataSource::SysFs,
            )],
            voltages: vec![SensorReading::ok(
                volt_id.clone(),
                "Vcore",
                HardwareCategory::Thermal,
                SensorValue::Float(1.25),
                SensorUnit::Volts,
                DataSource::SysFs,
            )],
            ..ThermalSnapshot::default()
        },
        ..HardwareSnapshot::default()
    };
    assert!(healthy.sensor(fan_id.as_ref()).is_some());
    assert!(healthy.sensor(volt_id.as_ref()).is_some());
    assert!(!healthy.has_sensor_errors());
}

#[test]
fn v090_beta6_monitor_loop_stop_unblocks_subscription_recv() {
    let set = ProviderSet::builder()
        .cpu(LoopCpu)
        .memory(LoopMem)
        .gpu(LoopGpu {
            thermal_throttle: false,
        })
        .storage(LoopStorage)
        .network(LoopNet)
        .system(LoopSys)
        .thermal(LoopThermal)
        .build()
        .expect("valid provider set");

    let shared = Arc::new(
        SharedMonitor::with_providers(MonitorConfig::default(), set).expect("valid monitor"),
    );
    let monitor_loop = shared
        .spawn_loop(Duration::from_millis(50))
        .expect("spawn monitor loop");
    let sub = monitor_loop.subscribe(4);

    // Keep `monitor_loop` alive in scope after `stop()` to prove `subscribers` was cleared.
    monitor_loop.stop();
    loop {
        match sub.recv_timeout(Duration::from_millis(500)) {
            Ok(_) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                panic!("subscription recv blocked after MonitorLoop::stop()");
            }
        }
    }
    let post_stop_sub = monitor_loop.subscribe(1);
    assert_eq!(
        post_stop_sub.recv_timeout(Duration::from_millis(100)),
        Err(RecvTimeoutError::Disconnected)
    );
    drop(monitor_loop);
}
