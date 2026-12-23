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

#[test]
fn v100_rc1_easy_one_line_api_smoke() {
    let q = crate::quick().expect("quick()");
    let snap = crate::snapshot().expect("snapshot()");
    assert!(q.memory_usage_percent.is_some() || !snap.memory.is_ok());
    assert!(snap.providers_ok() || snap.is_degraded());
}

#[test]
fn v100_rc1_thermal_power_sensors_in_lookup_and_error_scan() {
    let id = SensorId::new("thermal.hwmon.hwmon3.power1");
    let mut reading = SensorReading::unavailable(
        id.clone(),
        "corsair-psu (power total)",
        HardwareCategory::Thermal,
        SensorUnit::Watts,
        DataSource::Hwmon,
    );
    reading.status = ReadingStatus::IoFault("simulated power fault".to_owned());

    let snap = HardwareSnapshot {
        thermal: ThermalSnapshot {
            power_sensors: vec![reading],
            ..ThermalSnapshot::default()
        },
        ..HardwareSnapshot::default()
    };
    assert!(snap.sensor(id.as_ref()).is_some());
    assert!(snap.has_sensor_errors());
}

#[cfg(windows)]
#[test]
fn v100_rc1_smbios_type_17_27_39_parsing() {
    // RawSMBIOSData header (8 bytes)
    let mut buf = vec![0u8, 3, 2, 0, 0, 0, 0, 0];

    // Type 17: Memory Device (formatted_len = 0x22 = 34)
    let mut t17 = vec![0u8; 0x22];
    t17[0] = 17;
    t17[1] = 0x22;
    // size_raw at 0x0C..0x0E = 16384 MiB (16 GiB)
    t17[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
    t17[0x10] = 1; // locator
    t17[0x12] = 0x22; // DDR5
    t17[0x15..0x17].copy_from_slice(&4800u16.to_le_bytes()); // rated
    t17[0x17] = 2; // manufacturer
    t17[0x1A] = 3; // part_number
    t17[0x20..0x22].copy_from_slice(&6000u16.to_le_bytes()); // configured (preferred)
    buf.extend_from_slice(&t17);
    buf.extend_from_slice(b"DIMM_A1\0Corsair\0CMK32GX5M2\0\0");

    // Type 27: Cooling Device (formatted_len = 0x0F = 15)
    let mut t27 = vec![0u8; 0x0F];
    t27[0] = 27;
    t27[1] = 0x0F;
    t27[0x06] = 0x03; // Fan
    t27[0x0C..0x0E].copy_from_slice(&1800u16.to_le_bytes());
    t27[0x0E] = 1; // description
    buf.extend_from_slice(&t27);
    buf.extend_from_slice(b"CPU Cooler Fan\0\0");

    // Type 39: System Power Supply (formatted_len = 0x10 = 16)
    let mut t39 = vec![0u8; 0x10];
    t39[0] = 39;
    t39[1] = 0x10;
    t39[0x06] = 1; // name
    t39[0x07] = 2; // manufacturer
    t39[0x0A] = 3; // model_part_number
    t39[0x0C..0x0E].copy_from_slice(&850u16.to_le_bytes());
    buf.extend_from_slice(&t39);
    buf.extend_from_slice(b"RM850x\0Corsair\0CP-9020200\0\0");

    // End of table (Type 127)
    buf.extend_from_slice(&[127, 4, 0, 0, 0, 0]);

    let table_len = (buf.len() - 8) as u32;
    buf[4..8].copy_from_slice(&table_len.to_le_bytes());

    let parsed = crate::providers::windows::system::parse_smbios_rsmb(&buf);
    assert_eq!(parsed.memory_modules.len(), 1);
    let dimm = &parsed.memory_modules[0];
    assert_eq!(dimm.locator.as_deref(), Some("DIMM_A1"));
    assert_eq!(dimm.size_bytes, Some(16 * 1024 * 1024 * 1024));
    assert_eq!(dimm.memory_type, crate::types::MemoryType::Ddr5);
    assert_eq!(dimm.speed_mts, Some(6000));
    assert_eq!(dimm.manufacturer.as_deref(), Some("Corsair"));
    assert_eq!(dimm.part_number.as_deref(), Some("CMK32GX5M2"));

    assert_eq!(parsed.cooling_devices.len(), 1);
    let cool = &parsed.cooling_devices[0];
    assert_eq!(cool.device_type, crate::types::CoolingDeviceType::Fan);
    assert_eq!(cool.nominal_rpm, Some(1800));
    assert_eq!(cool.description.as_deref(), Some("CPU Cooler Fan"));

    assert_eq!(parsed.power_supplies.len(), 1);
    let psu = &parsed.power_supplies[0];
    assert_eq!(psu.name.as_deref(), Some("RM850x"));
    assert_eq!(psu.manufacturer.as_deref(), Some("Corsair"));
    assert_eq!(psu.model_part_number.as_deref(), Some("CP-9020200"));
    assert_eq!(psu.max_power_watts, Some(850));
}

#[cfg(windows)]
#[test]
fn v100_rc2_smbios_edge_cases_extended_size_and_empty_psu_stub() {
    let mut buf = vec![0u8, 3, 2, 0, 0, 0, 0, 0];

    // Type 17 truncated (`formatted_len = 0x15 < 0x20`) with `size_raw = 0x7FFF` -> `size_bytes = None`.
    let mut t17_trunc = vec![0u8; 0x15];
    t17_trunc[0] = 17;
    t17_trunc[1] = 0x15;
    t17_trunc[0x0C..0x0E].copy_from_slice(&0x7FFFu16.to_le_bytes());
    buf.extend_from_slice(&t17_trunc);
    buf.extend_from_slice(&[0, 0]);

    // Type 17 with Extended Size bit 31 reserved bit set (`0x8000_8000` -> 32768 MiB).
    let mut t17_ext = vec![0u8; 0x22];
    t17_ext[0] = 17;
    t17_ext[1] = 0x22;
    t17_ext[0x0C..0x0E].copy_from_slice(&0x7FFFu16.to_le_bytes());
    t17_ext[0x1C..0x20].copy_from_slice(&0x8000_8000u32.to_le_bytes());
    t17_ext[0x12] = 0x1A; // DDR4
    buf.extend_from_slice(&t17_ext);
    buf.extend_from_slice(&[0, 0]);

    // Type 39 empty stub (all fields None / 0x8000) -> must be skipped.
    let mut t39_stub = vec![0u8; 0x10];
    t39_stub[0] = 39;
    t39_stub[1] = 0x10;
    t39_stub[0x0C..0x0E].copy_from_slice(&0x8000u16.to_le_bytes());
    buf.extend_from_slice(&t39_stub);
    buf.extend_from_slice(&[0, 0]);

    buf.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
    let table_len = (buf.len() - 8) as u32;
    buf[4..8].copy_from_slice(&table_len.to_le_bytes());

    let parsed = crate::providers::windows::system::parse_smbios_rsmb(&buf);
    assert_eq!(parsed.memory_modules.len(), 2);
    assert_eq!(parsed.memory_modules[0].size_bytes, None);
    assert_eq!(
        parsed.memory_modules[1].size_bytes,
        Some(32_768u64 * 1024 * 1024)
    );
    assert_eq!(
        parsed.memory_modules[1].memory_type,
        crate::types::MemoryType::Ddr4
    );
    assert!(parsed.power_supplies.is_empty());
}

#[test]
fn v101_beta1_easy_category_functions_and_display_formatting() {
    let cpu = crate::cpu().expect("cpu()");
    let mem = crate::memory().expect("memory()");
    let gpu = crate::gpu().expect("gpu()");
    let storage = crate::storage().expect("storage()");
    let net = crate::network().expect("network()");
    let sys = crate::system().expect("system()");
    let therm = crate::thermal().expect("thermal()");

    // Display formatting must never panic on live or default/empty snapshots.
    assert!(!format!("{cpu}").is_empty());
    assert!(!format!("{mem}").is_empty());
    assert!(!format!("{gpu}").is_empty());
    assert!(!format!("{storage}").is_empty());
    assert!(!format!("{net}").is_empty());
    assert!(!format!("{sys}").is_empty());
    assert!(!format!("{therm}").is_empty());
    assert!(!format!("{}", crate::types::CpuSnapshot::default()).is_empty());
    assert!(!format!("{}", crate::types::GpuSnapshot::default()).is_empty());
    assert!(!format!("{}", crate::types::ThermalSnapshot::default()).is_empty());
    assert!(!format!("{}", crate::types::QuickSummary::default()).is_empty());
    assert!(!format!("{}", HardwareSnapshot::default()).is_empty());

    // Populated snapshot Display checks.
    let populated = HardwareSnapshot {
        cpu: CpuSnapshot {
            info: crate::types::CpuInfo {
                name: "Ryzen 9 9950X".to_owned(),
                vendor: "AuthenticAMD".to_owned(),
                physical_cores: 16,
                logical_processors: 32,
                packages: 1,
                topology_available: true,
                ..crate::types::CpuInfo::default()
            },
            total_utilization_percent: Some(42.5),
            package_temperature_celsius: Some(67.2),
            package_power_watts: Some(128.4),
            ..CpuSnapshot::default()
        },
        memory: MemorySnapshot {
            total_physical_bytes: 32 * 1_073_741_824,
            used_physical_bytes: 16 * 1_073_741_824,
            available_physical_bytes: 16 * 1_073_741_824,
            utilization_percent: 50.0,
            ..MemorySnapshot::default()
        },
        system: SystemSnapshot {
            hardware: crate::types::HardwareIdentity {
                memory_modules: vec![crate::types::MemoryModuleInfo {
                    locator: Some("DIMM_A1".to_owned()),
                    size_bytes: Some(16 * 1_073_741_824),
                    memory_type: crate::types::MemoryType::Ddr5,
                    speed_mts: Some(6000),
                    manufacturer: Some("Corsair".to_owned()),
                    part_number: None,
                }],
                power_supplies: vec![crate::types::PowerSupplyInfo {
                    name: Some("RM850x".to_owned()),
                    manufacturer: Some("Corsair".to_owned()),
                    model_part_number: None,
                    max_power_watts: Some(850),
                }],
                ..crate::types::HardwareIdentity::default()
            },
            ..SystemSnapshot::default()
        },
        ..HardwareSnapshot::default()
    };

    let full = format!("{populated}");
    assert!(full.contains("Ryzen 9 9950X"));
    assert!(full.contains("67.2 °C"));
    assert!(full.contains("128.40 W"));
    assert!(full.contains("16.00 / 32.00 GiB"));
    assert!(full.contains("DIMM_A1"));
    assert!(full.contains("DDR5"));
    assert!(full.contains("RM850x"));
    assert!(full.contains("850 W"));
}
