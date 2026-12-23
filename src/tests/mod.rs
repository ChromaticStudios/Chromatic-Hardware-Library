//! Hardware-independent unit tests for CHL core types, parsers, error handling, and mock providers.

mod linux;
mod windows_and_api;

use std::time::Duration;

use crate::config::MonitorConfig;
use crate::error::ChlError;
use crate::history::{MetricHistory, RingBuffer};
use crate::monitor::{HardwareMonitor, collect_hardware_alerts};
use crate::providers::{
    CpuProvider, GpuProvider, MemoryProvider, NetworkProvider, ProviderSet, StorageProvider,
    SystemProvider, ThermalProvider,
};
use crate::sensors::gpu as gpu_sensors;
use crate::types::{
    AdapterId, AlertEvidence, AlertSeverity, Availability, BatteryChargeState, BatteryInfo,
    BusType, CpuInfo, CpuSnapshot, DataFreshness, DataSource, DiskHealthInfo, GpuSnapshot,
    HardwareCategory, HardwareIdentity, MemorySnapshot, NetworkSnapshot, NvmeHealthInfo, OsInfo,
    PhysicalDiskInfo, ProcessInfo, ReadingStatus, SensorReading, SensorUnit, SensorValue,
    StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};

#[test]
fn sensor_reading_constructors_never_fabricate_on_failure() {
    let ok = SensorReading::ok(
        "cpu.utilization.total",
        "CPU Total",
        HardwareCategory::Cpu,
        SensorValue::Float(42.5),
        SensorUnit::Percent,
        DataSource::Win32Api,
    );
    assert_eq!(ok.availability, Availability::Available);
    assert_eq!(ok.status, ReadingStatus::Ok);
    assert_eq!(ok.value.as_ref().and_then(SensorValue::as_f64), Some(42.5));

    let unavail = SensorReading::unavailable(
        "thermal.acpi.zone",
        "ACPI Zone",
        HardwareCategory::Thermal,
        SensorUnit::Celsius,
        DataSource::Pdh,
    );
    assert_eq!(unavail.availability, Availability::Unavailable);
    assert_eq!(unavail.status, ReadingStatus::Unavailable);
    assert!(unavail.value.is_none());

    let unsup = SensorReading::unsupported(
        "cpu.temperature.package",
        "CPU Temp",
        HardwareCategory::Cpu,
        SensorUnit::Celsius,
        DataSource::Win32Api,
    );
    assert_eq!(unsup.availability, Availability::Unsupported);
    assert_eq!(unsup.status, ReadingStatus::Unsupported);
    assert!(unsup.value.is_none());

    let denied = SensorReading::access_denied(
        "storage.disk.0.smart.predict_failure",
        "SMART",
        HardwareCategory::Storage,
        SensorUnit::Unitless,
        DataSource::StorageIoctl,
    );
    assert_eq!(denied.availability, Availability::Unavailable);
    assert_eq!(denied.status, ReadingStatus::AccessDenied);
    assert!(denied.value.is_none());

    let hw_unsup = SensorReading::hardware_not_supported(
        "storage.disk.0.temperature",
        "Disk Temp",
        HardwareCategory::Storage,
        SensorUnit::Celsius,
        DataSource::StorageIoctl,
    );
    assert_eq!(hw_unsup.availability, Availability::Unsupported);
    assert_eq!(hw_unsup.status, ReadingStatus::HardwareNotSupported);
    assert!(hw_unsup.value.is_none());

    let failed = SensorReading::query_failed(
        "gpu.0.utilization",
        "GPU Util",
        HardwareCategory::Gpu,
        SensorUnit::Percent,
        DataSource::Pdh,
        "counter missing",
    );
    assert_eq!(failed.availability, Availability::Unavailable);
    assert_eq!(
        failed.status,
        ReadingStatus::QueryFailed("counter missing".to_owned())
    );
    assert!(failed.value.is_none());
}

#[test]
fn monitor_config_builder_and_error_display() {
    let cfg = MonitorConfig::new()
        .with_min_refresh_interval(Some(Duration::from_millis(250)))
        .with_include_processes(true)
        .with_include_software_gpus(true)
        .with_smart_probe(false)
        .with_thermal_probe(false);

    assert_eq!(cfg.min_refresh_interval, Some(Duration::from_millis(250)));
    assert!(cfg.include_processes);
    assert!(cfg.include_software_gpus);
    assert!(!cfg.enable_smart_probe);
    assert!(!cfg.enable_thermal_probe);

    let err = ChlError::ProviderFailed {
        provider: "cpu",
        message: "boom".to_owned(),
    };
    assert!(err.to_string().contains("cpu"));
    assert!(err.to_string().contains("boom"));
}

struct FailingCpuProvider;
impl CpuProvider for FailingCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        Err(ChlError::ProviderFailed {
            provider: "cpu",
            message: "simulated CPU query error".to_owned(),
        })
    }
}

use std::cell::Cell;
use std::rc::Rc;

struct CountingMemoryProvider {
    calls: Rc<Cell<u32>>,
}
impl MemoryProvider for CountingMemoryProvider {
    fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
        self.calls.set(self.calls.get() + 1);
        let total = 16 * 1024 * 1024 * 1024u64;
        let avail = 8 * 1024 * 1024 * 1024u64;
        let used = total - avail;
        Ok(MemorySnapshot {
            total_physical_bytes: total,
            available_physical_bytes: avail,
            used_physical_bytes: used,
            utilization_percent: 50.0,
            swap_total_bytes: None,
            swap_available_bytes: None,
            process_virtual_total_bytes: Some(total),
            process_virtual_available_bytes: Some(avail),
            commit_total_bytes: Some(used),
            commit_limit_bytes: Some(total),
            kernel_paged_bytes: Some(256 * 1024 * 1024),
            kernel_nonpaged_bytes: Some(512 * 1024 * 1024),
            kernel_total_bytes: Some(768 * 1024 * 1024),
            system_cache_bytes: Some(1024 * 1024 * 1024),
            handle_count: Some(50_000),
            thread_count: Some(2_000),
            sensors: vec![SensorReading::ok(
                "memory.physical.utilization",
                "Physical RAM Utilization",
                HardwareCategory::Memory,
                SensorValue::Float(50.0),
                SensorUnit::Percent,
                DataSource::Win32Api,
            )],
        })
    }
}
// SAFETY: CountingMemoryProvider is only used on single-threaded unit test monitors.
unsafe impl Send for CountingMemoryProvider {}

struct MockGpuProvider;
impl GpuProvider for MockGpuProvider {
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        Ok(GpuSnapshot {
            adapters: Vec::new(),
            sensors: vec![SensorReading::unsupported(
                "gpu.0.temperature",
                "GPU 0 Temperature",
                HardwareCategory::Gpu,
                SensorUnit::Celsius,
                DataSource::Dxgi,
            )],
        })
    }
}

struct MockStorageProvider;
impl StorageProvider for MockStorageProvider {
    fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
        Ok(StorageSnapshot {
            physical_disks: Vec::new(),
            volumes: Vec::new(),
            sensors: vec![SensorReading::access_denied(
                "storage.disk.0.smart.predict_failure",
                "Disk 0 SMART",
                HardwareCategory::Storage,
                SensorUnit::Unitless,
                DataSource::StorageIoctl,
            )],
        })
    }
}

struct MockSystemProvider;
impl SystemProvider for MockSystemProvider {
    fn read(&mut self, include_processes: bool) -> Result<SystemSnapshot, ChlError> {
        Ok(SystemSnapshot {
            os: OsInfo {
                name: "Windows 11 Pro".to_owned(),
                display_version: Some("24H2".to_owned()),
                build: "26100.1".to_owned(),
                architecture: "x86_64".to_owned(),
                hostname: "TEST-PC".to_owned(),
            },
            hardware: HardwareIdentity {
                system_manufacturer: Some("Chromatic".to_owned()),
                system_product: Some("TestBench".to_owned()),
                baseboard_manufacturer: None,
                baseboard_product: None,
                bios_vendor: None,
                bios_version: None,
            },
            uptime_seconds: Some(120),
            battery: BatteryInfo {
                has_battery: Some(false),
                ac_online: Some(true),
                charge_percent: None,
                charge_state: BatteryChargeState::Unknown,
                remaining_seconds: None,
                power_watts: None,
                voltage_volts: None,
                cycle_count: None,
                health_percent: None,
            },
            container_limits: None,
            process_count: Some(1),
            processes: include_processes.then(|| {
                vec![ProcessInfo {
                    pid: 42,
                    parent_pid: 1,
                    name: "test.exe".to_owned(),
                    thread_count: 2,
                    memory_bytes: Some(1024),
                }]
            }),
            sensors: vec![SensorReading::ok(
                "system.uptime",
                "System Uptime",
                HardwareCategory::System,
                SensorValue::Unsigned(120),
                SensorUnit::Seconds,
                DataSource::Win32Api,
            )],
        })
    }

    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        Ok(vec![ProcessInfo {
            pid: 42,
            parent_pid: 1,
            name: "test.exe".to_owned(),
            thread_count: 2,
            memory_bytes: Some(1024),
        }])
    }
}

struct MockNetworkProvider;
impl NetworkProvider for MockNetworkProvider {
    fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
        Ok(NetworkSnapshot {
            interfaces: Vec::new(),
            total_download_bytes_per_sec: None,
            total_upload_bytes_per_sec: None,
            sensors: vec![SensorReading::unavailable(
                "network.total.download_bps",
                "Network Total Download",
                HardwareCategory::Network,
                SensorUnit::BytesPerSecond,
                DataSource::IpHelper,
            )],
        })
    }
}

struct MockThermalProvider;
impl ThermalProvider for MockThermalProvider {
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
        Ok(ThermalSnapshot {
            sensors: vec![SensorReading::unavailable(
                "thermal.acpi.zone",
                "ACPI Thermal Zone",
                HardwareCategory::Thermal,
                SensorUnit::Celsius,
                DataSource::Pdh,
            )],
            fans: Vec::new(),
            voltages: Vec::new(),
        })
    }
}

struct OkCpuProvider;
impl CpuProvider for OkCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        Ok(CpuSnapshot {
            info: CpuInfo {
                name: "Mock CPU".to_owned(),
                vendor: "MockVendor".to_owned(),
                physical_cores: 4,
                logical_processors: 8,
                packages: 1,
                topology_available: true,
                caches: Vec::new(),
                efficiency_classes: vec![0],
            },
            total_utilization_percent: Some(25.0),
            per_core_utilization_percent: vec![Some(25.0); 8],
            current_frequency_mhz: Some(3600),
            max_frequency_mhz: Some(4200),
            per_core_frequency_mhz: vec![Some(3600); 8],
            package_temperature_celsius: None,
            package_power_watts: None,
            thermal_throttle_count: None,
            sensors: Vec::new(),
        })
    }
}

#[test]
fn partial_provider_failure_does_not_abort_other_providers() {
    let providers = ProviderSet {
        cpu: Box::new(FailingCpuProvider),
        memory: Box::new(CountingMemoryProvider {
            calls: Rc::new(Cell::new(0)),
        }),
        gpu: Box::new(MockGpuProvider),
        storage: Box::new(MockStorageProvider),
        network: Box::new(MockNetworkProvider),
        system: Box::new(MockSystemProvider),
        thermal: Box::new(MockThermalProvider),
    };

    let mut monitor = HardwareMonitor::with_providers(MonitorConfig::default(), providers)
        .expect("valid providers");
    let snap = monitor
        .read_all()
        .expect("read_all isolates failed provider");

    assert_eq!(snap.freshness, DataFreshness::Fresh);
    assert_eq!(snap.cpu.sensors.len(), 1);
    assert!(matches!(
        snap.cpu.sensors[0].status,
        ReadingStatus::QueryFailed(_)
    ));
    assert!(snap.cpu.sensors[0].value.is_none());

    // Other providers still succeeded cleanly.
    assert_eq!(snap.memory.total_physical_bytes, 16 * 1024 * 1024 * 1024);
    assert_eq!(snap.system.os.hostname, "TEST-PC");
    assert_eq!(snap.gpu.sensors[0].status, ReadingStatus::Unsupported);
    assert_eq!(snap.storage.sensors[0].status, ReadingStatus::AccessDenied);
    assert_eq!(snap.thermal.sensors[0].status, ReadingStatus::Unavailable);
}

#[test]
fn min_refresh_interval_returns_cached_snapshot() {
    let providers = ProviderSet {
        cpu: Box::new(OkCpuProvider),
        memory: Box::new(CountingMemoryProvider {
            calls: Rc::new(Cell::new(0)),
        }),
        gpu: Box::new(MockGpuProvider),
        storage: Box::new(MockStorageProvider),
        network: Box::new(MockNetworkProvider),
        system: Box::new(MockSystemProvider),
        thermal: Box::new(MockThermalProvider),
    };

    let cfg = MonitorConfig::new().with_min_refresh_interval(Some(Duration::from_secs(60)));
    let mut monitor = HardwareMonitor::with_providers(cfg, providers).expect("valid providers");

    let first = monitor.read_all().unwrap();
    let second = monitor.read_all().unwrap();

    // Cached snapshot preserves exact timestamp without re-polling and exposes DataFreshness::Cached.
    assert_eq!(first.freshness, DataFreshness::Fresh);
    assert_eq!(second.freshness, DataFreshness::Cached);
    assert_eq!(first.timestamp, second.timestamp);
    assert_eq!(monitor.metrics().read_all.cache_misses, 1);
    assert_eq!(monitor.metrics().read_all.cache_hits, 1);
}

#[test]
fn disk_health_and_gpu_sensor_ids_preserve_independent_statuses() {
    let health = DiskHealthInfo {
        predict_failure: None,
        temperature_celsius: Some(55.0),
        nvme_health: None,
        predict_failure_status: ReadingStatus::HardwareNotSupported,
        temperature_status: ReadingStatus::Ok,
        status: ReadingStatus::HardwareNotSupported,
    };
    assert_ne!(health.status, ReadingStatus::Ok);
    assert_eq!(health.temperature_status, ReadingStatus::Ok);

    assert_ne!(
        gpu_sensors::vram_used_id(0),
        gpu_sensors::process_vram_used_id(0)
    );
    assert_ne!(
        gpu_sensors::shared_used_id(0),
        gpu_sensors::process_shared_used_id(0)
    );
}

#[cfg(windows)]
#[test]
fn windows_parsers_handle_valid_and_malformed_inputs() {
    use crate::providers::windows::{
        cpu::parse_pdh_core_instance,
        gpu::{parse_pdh_gpu_engine_instance, parse_pdh_luid},
        storage::parse_storage_device_descriptor,
        system::parse_smbios_rsmb,
    };

    // CPU PDH instance parsing
    assert_eq!(parse_pdh_core_instance("0,3"), Some((0, 3)));
    assert_eq!(parse_pdh_core_instance("5"), Some((0, 5)));
    assert_eq!(parse_pdh_core_instance("_Total"), None);
    assert_eq!(parse_pdh_core_instance("0,_Total"), None);

    // GPU PDH LUID & Engine parsing
    let inst = "pid_1234_luid_0x00000000_0x00010D4F_phys_0_eng_0_engtype_3D";
    assert_eq!(parse_pdh_luid(inst), Some(0x0001_0D4F));
    assert_eq!(
        parse_pdh_gpu_engine_instance(inst),
        Some((0x0001_0D4F, "3D".to_owned()))
    );
    assert_eq!(parse_pdh_luid("invalid_instance"), None);

    // SMBIOS RSMB synthetic buffer with Type 0, Type 1, Type 2
    let mut rsmb = vec![0u8; 8];
    let mut table = Vec::new();
    // Type 0: BIOS (len 6, vendor=1, version=2)
    table.extend_from_slice(&[0, 6, 0, 0, 1, 2]);
    table.extend_from_slice(b"American Megatrends\0F10\0\0");
    // Type 1: System (len 6, mfg=1, product=2)
    table.extend_from_slice(&[1, 6, 1, 0, 1, 2]);
    table.extend_from_slice(b"Gigabyte\0B660M\0\0");
    // Type 2: Baseboard (len 6, mfg=1, product=2)
    table.extend_from_slice(&[2, 6, 2, 0, 1, 2]);
    table.extend_from_slice(b"Gigabyte Technology\0B660M DS3H\0\0");

    let len_bytes = (table.len() as u32).to_le_bytes();
    rsmb[4..8].copy_from_slice(&len_bytes);
    rsmb.extend_from_slice(&table);

    let hw = parse_smbios_rsmb(&rsmb);
    assert_eq!(hw.bios_vendor.as_deref(), Some("American Megatrends"));
    assert_eq!(hw.bios_version.as_deref(), Some("F10"));
    assert_eq!(hw.system_manufacturer.as_deref(), Some("Gigabyte"));
    assert_eq!(hw.system_product.as_deref(), Some("B660M"));
    assert_eq!(
        hw.baseboard_manufacturer.as_deref(),
        Some("Gigabyte Technology")
    );
    assert_eq!(hw.baseboard_product.as_deref(), Some("B660M DS3H"));

    // Malformed / truncated SMBIOS buffer must not panic
    let truncated = parse_smbios_rsmb(&[0, 3, 0, 0, 255, 0, 0, 0, 1, 2]);
    assert!(truncated.system_manufacturer.is_none());

    // Storage device descriptor truncated buffer must return None cleanly
    assert!(parse_storage_device_descriptor(&[0u8; 8]).is_none());
}

#[cfg(windows)]
#[test]
fn phase2_vendor_conversions_matching_and_safe_loader() {
    use crate::providers::windows::vendor::amd::adl::{
        AdlOdnPerformanceStatus, millidegrees_to_celsius, od_clock_10khz_to_mhz, q8_to_watts,
    };
    use crate::providers::windows::vendor::loader::SafeDll;
    use crate::providers::windows::vendor::nvidia::nvml::{
        NVML_FAN_SPEED_INFO_V1, NvmlFanSpeedInfo, milliwatts_to_watts, sanitize_nvml_temp,
        split_nvml_pci_id,
    };
    use crate::providers::windows::vendor::{
        VendorGpuBackend, VendorGpuTelemetry, parse_pci_device_id, take_matching_vendor_telemetry,
    };
    use std::path::Path;

    // Unit conversions
    assert_eq!(millidegrees_to_celsius(44_000), Some(44.0));
    assert_eq!(millidegrees_to_celsius(999_000), None);
    assert_eq!(od_clock_10khz_to_mhz(124_400), 1244);
    assert_eq!(od_clock_10khz_to_mhz(-5), 0);
    assert!((q8_to_watts(1229) - 4.8).abs() < 0.02);
    assert!((milliwatts_to_watts(145_250) - 145.25).abs() < 0.001);
    assert_eq!(sanitize_nvml_temp(62), Some(62.0));
    assert_eq!(sanitize_nvml_temp(250), None);
    assert_eq!(size_of::<AdlOdnPerformanceStatus>(), 72);
    assert_eq!(size_of::<NvmlFanSpeedInfo>(), 12);
    assert_eq!(NVML_FAN_SPEED_INFO_V1, 0x0100_000C);

    // PCI ID extraction
    assert_eq!(
        parse_pci_device_id(r"PCI\VEN_1002&DEV_67DF&SUBSYS_23101458&REV_EF"),
        Some(0x67DF)
    );
    assert_eq!(split_nvml_pci_id(0x2684_10DE), (0x10DE, 0x2684));

    // Safe DLL loader rejects path traversal, relative paths, and missing DLLs gracefully
    assert!(SafeDll::load_system32("..\\bad.dll").is_err());
    assert!(SafeDll::load_system32("nonexistent_chl_probe_xyz.dll").is_err());
    assert!(SafeDll::load_absolute(Path::new("relative\\nvml.dll")).is_err());

    // 1:1 adapter matching prevents duplicate/virtual adapters from claiming hardware telemetry
    let mut mock_entries = vec![VendorGpuTelemetry {
        vendor_id: 0x10DE,
        device_id: Some(0x2684),
        name: "NVIDIA GeForce RTX 4090".to_owned(),
        source: DataSource::NvidiaNvml,
        temperature_celsius: Some(52.0),
        temperature_status: ReadingStatus::Ok,
        hotspot_temperature_celsius: None,
        hotspot_temperature_status: ReadingStatus::Unsupported,
        memory_temperature_celsius: None,
        memory_temperature_status: ReadingStatus::Unsupported,
        fan_speed_rpm: None,
        fan_speed_rpm_status: ReadingStatus::Unsupported,
        fan_speed_percent: Some(35.0),
        fan_speed_percent_status: ReadingStatus::Ok,
        core_clock_mhz: Some(2520),
        core_clock_status: ReadingStatus::Ok,
        memory_clock_mhz: Some(1313),
        memory_clock_status: ReadingStatus::Ok,
        power_watts: Some(120.5),
        power_status: ReadingStatus::Ok,
        utilization_percent: Some(40.0),
        vram_type: None,
        vram_bandwidth_mbps: None,
        throttle_reasons: Vec::new(),
    }];

    struct MockVendorBackend(Result<Vec<VendorGpuTelemetry>, ReadingStatus>);
    impl VendorGpuBackend for MockVendorBackend {
        fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus> {
            self.0.clone()
        }
    }

    let mut backend = MockVendorBackend(Ok(mock_entries.clone()));
    assert_eq!(backend.read_adapters().unwrap().len(), 1);

    let first_match = take_matching_vendor_telemetry(
        &mut mock_entries,
        0x10DE,
        0x2684,
        "NVIDIA GeForce RTX 4090",
    );
    assert!(first_match.is_some());
    // Second virtual clone with same ID does not double-consume telemetry
    let second_match = take_matching_vendor_telemetry(
        &mut mock_entries,
        0x10DE,
        0x2684,
        "NVIDIA GeForce RTX 4090 (Clone)",
    );
    assert!(second_match.is_none());

    let mut failing_backend = MockVendorBackend(Err(ReadingStatus::Unavailable));
    assert_eq!(
        failing_backend.read_adapters().unwrap_err(),
        ReadingStatus::Unavailable
    );
}

#[cfg(all(windows, feature = "experimental-pawnio"))]
#[test]
fn pawnio_intel_msr_decoders_and_graceful_fallback() {
    use crate::providers::windows::vendor::pawnio::{
        PawnIoAmdFamily17, PawnIoCpuSession, PawnIoIntelMsr, compute_rapl_watts,
        decode_amd_f17h_tctl_temp, decode_intel_core_temp, decode_intel_package_temp,
        decode_intel_tjmax, decode_rapl_energy_unit,
    };
    use std::path::Path;

    // TjMax = 100 °C in bits 23:16 -> 0x64 << 16
    assert_eq!(decode_intel_tjmax(100u64 << 16), Some(100));
    // Valid bit (31) set, readout = 55 -> 100 - 55 = 45.0 °C
    let msr_1b1 = (1u64 << 31) | (55u64 << 16);
    assert_eq!(decode_intel_package_temp(100, msr_1b1), Some(45.0));
    assert_eq!(
        decode_intel_core_temp(100, (1u64 << 31) | (52u64 << 16)),
        Some(48.0)
    );
    // Valid bit unset -> None
    assert_eq!(decode_intel_package_temp(100, 55u64 << 16), None);

    // AMD Family 17h+ SMN Tctl/Tdie: 440 * 0.125 = 55.0 °C (offset bit 19 clear)
    assert_eq!(decode_amd_f17h_tctl_temp(440u32 << 21), Some(55.0));
    // With -49 °C offset bit 19 set: 832 * 0.125 - 49.0 = 104.0 - 49.0 = 55.0 °C
    assert_eq!(
        decode_amd_f17h_tctl_temp((832u32 << 21) | (1u32 << 19)),
        Some(55.0)
    );

    // ESU = 14 -> 0.5^14 J/tick (~61.035 uJ)
    let unit = decode_rapl_energy_unit(14u64 << 8).expect("valid ESU");
    let watts = compute_rapl_watts(100_000, 100_000 + 327_680, unit, 1.0).expect("valid watts");
    assert!((watts - 20.0).abs() < 0.05);

    // Missing IntelMSR.bin and AMDFamily17.bin degrade cleanly to Unavailable
    let intel_res = PawnIoIntelMsr::open(Some(Path::new(r"C:\nonexistent\IntelMSR.bin")));
    assert!(matches!(intel_res, Err(ReadingStatus::Unavailable)));
    let amd_res = PawnIoAmdFamily17::open(Some(Path::new(r"C:\nonexistent\AMDFamily17.bin")));
    assert!(matches!(amd_res, Err(ReadingStatus::Unavailable)));
    let unknown = PawnIoCpuSession::open("UnknownVendor", &MonitorConfig::default());
    assert!(matches!(unknown, Err(ReadingStatus::Unsupported)));
}

#[test]
fn ring_buffer_and_metric_history_work_without_growing() {
    let mut rb = RingBuffer::with_capacity(3);
    rb.push(10);
    rb.push(20);
    rb.push(30);
    rb.push(40);
    assert_eq!(rb.len(), 3);
    assert_eq!(rb.capacity(), 3);
    assert_eq!(rb.latest(), Some(&40));
    let collected: Vec<i32> = rb.iter().copied().collect();
    assert_eq!(collected, vec![20, 30, 40]);

    let mut hist = MetricHistory::with_capacity(3);
    hist.push(10.0);
    hist.push(f64::NAN);
    hist.push(30.0);
    hist.push(20.0);
    assert_eq!(hist.min(), Some(10.0));
    assert_eq!(hist.max(), Some(30.0));
    assert_eq!(hist.avg(), Some(20.0));
    assert_eq!(hist.latest(), Some(20.0));
}

#[test]
fn category_micro_cache_coalesces_back_to_back_calls() {
    let calls = Rc::new(Cell::new(0));
    let providers = ProviderSet {
        cpu: Box::new(OkCpuProvider),
        memory: Box::new(CountingMemoryProvider {
            calls: Rc::clone(&calls),
        }),
        gpu: Box::new(MockGpuProvider),
        storage: Box::new(MockStorageProvider),
        network: Box::new(MockNetworkProvider),
        system: Box::new(MockSystemProvider),
        thermal: Box::new(MockThermalProvider),
    };
    let cfg = MonitorConfig::new().with_category_cache_ttl(Some(Duration::from_secs(10)));
    let mut monitor = HardwareMonitor::with_providers(cfg, providers).expect("valid providers");

    let _ = monitor.memory();
    let _ = monitor.memory();
    let _ = monitor.memory();
    assert_eq!(calls.get(), 1);
    assert_eq!(monitor.metrics().memory.cache_misses, 1);
    assert_eq!(monitor.metrics().memory.cache_hits, 2);
}

#[test]
fn hardware_alerts_detect_nonpaged_leak_and_sata_faults() {
    let mem = MemorySnapshot {
        total_physical_bytes: 16 * 1024 * 1024 * 1024,
        available_physical_bytes: 1024 * 1024 * 1024,
        used_physical_bytes: 15 * 1024 * 1024 * 1024,
        utilization_percent: 93.75,
        swap_total_bytes: None,
        swap_available_bytes: None,
        process_virtual_total_bytes: Some(16 * 1024 * 1024 * 1024),
        process_virtual_available_bytes: Some(1024 * 1024 * 1024),
        commit_total_bytes: None,
        commit_limit_bytes: None,
        kernel_paged_bytes: Some(400 * 1024 * 1024),
        kernel_nonpaged_bytes: Some(5 * 1024 * 1024 * 1024),
        kernel_total_bytes: None,
        system_cache_bytes: None,
        handle_count: None,
        thread_count: None,
        sensors: Vec::new(),
    };
    let storage = StorageSnapshot {
        physical_disks: vec![PhysicalDiskInfo {
            index: 1,
            device_path: r"\\.\PhysicalDrive1".to_owned(),
            model: "ST1000DM010".to_owned(),
            vendor: None,
            serial: None,
            firmware: None,
            bus_type: BusType::Sata,
            capacity_bytes: Some(1_000_000_000_000),
            read_bytes_per_sec: None,
            write_bytes_per_sec: None,
            read_iops: None,
            write_iops: None,
            avg_latency_ms: None,
            queue_length: None,
            health: DiskHealthInfo {
                predict_failure: Some(true),
                temperature_celsius: Some(82.0),
                nvme_health: Some(NvmeHealthInfo {
                    critical_warning: 0x01,
                    temperature_celsius: Some(45.0),
                    available_spare_percent: 5,
                    available_spare_threshold_percent: 10,
                    percentage_used: 95,
                    media_errors: 3,
                }),
                predict_failure_status: ReadingStatus::Ok,
                temperature_status: ReadingStatus::IoFault(
                    "Win32 error 23 — check SATA/power cable or controller".to_owned(),
                ),
                status: ReadingStatus::Ok,
            },
        }],
        volumes: Vec::new(),
        sensors: Vec::new(),
    };

    let alerts = collect_hardware_alerts(&mem, &storage, &crate::AlertThresholds::default());
    assert!(alerts.iter().any(|a| {
        a.severity == AlertSeverity::Critical
            && a.evidence == AlertEvidence::StrongIndicator
            && a.source_id == "memory.kernel.nonpaged"
    }));
    assert!(alerts.iter().any(|a| {
        a.severity == AlertSeverity::Critical
            && a.evidence == AlertEvidence::Confirmed
            && a.message.contains("imminent hardware failure")
    }));
    assert!(alerts.iter().any(|a| {
        a.severity == AlertSeverity::Critical
            && a.evidence == AlertEvidence::Confirmed
            && a.source_id.ends_with(".nvme.critical_warning")
    }));
    assert!(alerts.iter().any(|a| {
        a.severity == AlertSeverity::Warning
            && a.evidence == AlertEvidence::StrongIndicator
            && a.source_id.ends_with(".nvme.media_errors")
    }));
    assert!(alerts.iter().any(|a| {
        a.severity == AlertSeverity::Critical
            && a.evidence == AlertEvidence::PossibleCause
            && a.message.contains("I/O fault")
    }));
    assert!(
        alerts
            .iter()
            .any(|a| { a.severity == AlertSeverity::Critical && a.message.contains("82.0 °C") })
    );

    // Zero spare/threshold values must not trigger a false spare-threshold critical alert
    let zero_thresh_storage = StorageSnapshot {
        physical_disks: vec![PhysicalDiskInfo {
            index: 2,
            device_path: r"\\.\PhysicalDrive2".to_owned(),
            model: "TestNVMe".to_owned(),
            vendor: None,
            serial: None,
            firmware: None,
            bus_type: BusType::Nvme,
            capacity_bytes: None,
            read_bytes_per_sec: None,
            write_bytes_per_sec: None,
            read_iops: None,
            write_iops: None,
            avg_latency_ms: None,
            queue_length: None,
            health: DiskHealthInfo {
                predict_failure: None,
                temperature_celsius: None,
                nvme_health: Some(NvmeHealthInfo {
                    critical_warning: 0,
                    temperature_celsius: None,
                    available_spare_percent: 0,
                    available_spare_threshold_percent: 0,
                    percentage_used: 0,
                    media_errors: 0,
                }),
                predict_failure_status: ReadingStatus::HardwareNotSupported,
                temperature_status: ReadingStatus::HardwareNotSupported,
                status: ReadingStatus::HardwareNotSupported,
            },
        }],
        volumes: Vec::new(),
        sensors: Vec::new(),
    };
    let clean_alerts = collect_hardware_alerts(
        &MemorySnapshot {
            total_physical_bytes: 16,
            available_physical_bytes: 8,
            used_physical_bytes: 8,
            utilization_percent: 50.0,
            swap_total_bytes: None,
            swap_available_bytes: None,
            process_virtual_total_bytes: Some(16),
            process_virtual_available_bytes: Some(8),
            commit_total_bytes: None,
            commit_limit_bytes: None,
            kernel_paged_bytes: None,
            kernel_nonpaged_bytes: Some(500 * 1024 * 1024),
            kernel_total_bytes: None,
            system_cache_bytes: None,
            handle_count: None,
            thread_count: None,
            sensors: Vec::new(),
        },
        &zero_thresh_storage,
        &crate::AlertThresholds::default(),
    );
    assert!(
        !clean_alerts
            .iter()
            .any(|a| a.source_id.ends_with(".nvme.spare"))
    );
}

#[test]
fn read_all_marks_cached_when_any_category_hit_micro_cache() {
    let providers = ProviderSet {
        cpu: Box::new(OkCpuProvider),
        memory: Box::new(CountingMemoryProvider {
            calls: Rc::new(Cell::new(0)),
        }),
        gpu: Box::new(MockGpuProvider),
        storage: Box::new(MockStorageProvider),
        network: Box::new(MockNetworkProvider),
        system: Box::new(MockSystemProvider),
        thermal: Box::new(MockThermalProvider),
    };
    let cfg = MonitorConfig::new().with_category_cache_ttl(Some(Duration::from_secs(10)));
    let mut monitor = HardwareMonitor::with_providers(cfg, providers).expect("valid providers");

    let _ = monitor.memory();
    let snap = monitor.read_all().unwrap();
    assert_eq!(snap.freshness, DataFreshness::Cached);
    assert!(snap.sensor("memory.physical.utilization").is_some());
}

#[test]
fn linux_parsers_cpu_memory_uptime_and_os_release() {
    use crate::providers::linux::parsers::{
        CpuTimes, compute_cpu_utilization, parse_os_release, parse_proc_cpuinfo,
        parse_proc_meminfo, parse_proc_stat, parse_proc_uptime,
    };

    let stat = "cpu  100 0 50 850 0 0 0 0\ncpu0 50 0 25 425 0 0 0 0\ncpu2 50 0 25 425 0 0 0 0\n";
    let (total1, cores1) = parse_proc_stat(stat);
    assert_eq!(
        total1,
        Some(CpuTimes {
            total: 1000,
            idle: 850
        })
    );
    assert_eq!(cores1.len(), 2);
    assert_eq!(cores1[0].0, 0);
    assert_eq!(cores1[1].0, 2);

    // Huge jiffy counts must saturate instead of panicking in debug builds
    let huge_stat = format!("cpu  {} {} 0 100\n", u64::MAX, 100);
    let (huge_tot, _) = parse_proc_stat(&huge_stat);
    assert_eq!(huge_tot.map(|t| t.total), Some(u64::MAX));

    let stat2 = "cpu  200 0 100 1700 0 0 0 0\ncpu0 100 0 50 850 0 0 0 0\n";
    let (total2, _) = parse_proc_stat(stat2);
    let util = compute_cpu_utilization(total1.unwrap(), total2.unwrap()).unwrap();
    assert!((util - 15.0).abs() < 0.01);

    let cpuinfo = "\
processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel Core Test\nphysical id\t: 0\ncore id\t\t: 0\ncpu MHz\t\t: 3600.5\n\n\
processor\t: 1\nvendor_id\t: GenuineIntel\nmodel name\t: Intel Core Test\nphysical id\t: 0\ncore id\t\t: 0\ncpu MHz\t\t: 3600.5\n\n\
processor\t: 2\nvendor_id\t: GenuineIntel\nmodel name\t: Intel Core Test\nphysical id\t: 0\ncore id\t\t: 1\ncpu MHz\t\t: 3700.0\n";
    let info = parse_proc_cpuinfo(cpuinfo);
    assert_eq!(info.name, "Intel Core Test");
    assert_eq!(info.vendor, "GenuineIntel");
    assert_eq!(info.physical_cores, 2);
    assert_eq!(info.logical_processors, 3);
    assert_eq!(info.packages, 1);
    assert_eq!(info.per_core_mhz, vec![3601, 3601, 3700]);

    let meminfo = "\
MemTotal:       16384000 kB\nMemFree:         2048000 kB\nMemAvailable:    8192000 kB\n\
Buffers:          512000 kB\nCached:          4096000 kB\nSwapTotal:       4096000 kB\nSwapFree:        4096000 kB\n\
Slab:             524288 kB\nSReclaimable:     393216 kB\nSUnreclaim:       131072 kB\n\
CommitLimit:    12288000 kB\nCommitted_AS:    6000000 kB\n";
    let mem = parse_proc_meminfo(meminfo);
    assert_eq!(mem.mem_total_bytes, 16_384_000 * 1024);
    assert_eq!(mem.mem_available_bytes, Some(8_192_000 * 1024));
    assert_eq!(mem.s_reclaimable_bytes, Some(393_216 * 1024));
    assert_eq!(mem.s_unreclaim_bytes, Some(131_072 * 1024));

    assert_eq!(parse_proc_uptime("12345.67 45678.90\n"), Some(12345));
    let os_rel = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\n";
    assert_eq!(
        parse_os_release(os_rel),
        ("Ubuntu 24.04.1 LTS".to_owned(), Some("24.04".to_owned()))
    );
}

#[test]
fn linux_parsers_diskstats_net_dev_hwmon_and_battery() {
    use crate::providers::linux::parsers::{
        compute_rate_delta, parse_battery_info, parse_hwmon_millidegrees, parse_proc_diskstats,
        parse_proc_net_dev,
    };

    let diskstats = " 259 0 nvme0n1 100 0 4096 50 200 0 8192 80 3 120 130 0 0 0 0\n";
    let disks = parse_proc_diskstats(diskstats);
    assert_eq!(disks.len(), 1);
    assert_eq!(disks[0].name, "nvme0n1");
    assert_eq!(disks[0].sectors_read, 4096);
    assert_eq!(disks[0].sectors_written, 8192);
    assert_eq!(disks[0].io_in_progress, 3);

    let netdev = "\
Inter-|   Receive                                                |  Transmit\n\
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
  eth0: 1048576 1000 1 0 0 0 0 0 524288 800 2 0 0 0 0 0\n";
    let devs = parse_proc_net_dev(netdev);
    assert_eq!(devs.len(), 1);
    assert_eq!(devs[0].name, "eth0");
    assert_eq!(devs[0].rx_bytes, 1_048_576);
    assert_eq!(devs[0].tx_bytes, 524_288);
    assert_eq!(devs[0].rx_errs, 1);
    assert_eq!(devs[0].tx_errs, 2);

    assert_eq!(compute_rate_delta(1000, 3000, 2.0), Some(1000));
    assert_eq!(compute_rate_delta(5000, 1000, 2.0), None);
    assert_eq!(parse_hwmon_millidegrees("45250\n"), Some(45.25));
    assert_eq!(parse_hwmon_millidegrees("999000\n"), None);

    let bat = parse_battery_info(Some(true), Some(true), Some(85), Some("Charging\n"));
    assert_eq!(bat.has_battery, Some(true));
    assert_eq!(bat.ac_online, Some(true));
    assert_eq!(bat.charge_percent, Some(85));
    assert!(bat.is_charging());
}

#[test]
fn linux_providers_graceful_fallback_without_proc_sys() {
    let mut providers = crate::providers::linux::create_provider_set(&MonitorConfig::default())
        .expect("linux provider set initializes cleanly");
    if std::path::Path::new("/proc/stat").exists() {
        assert!(providers.cpu.read().is_ok());
    } else {
        assert!(matches!(
            providers.cpu.read(),
            Err(ChlError::ProviderFailed {
                provider: "cpu",
                ..
            })
        ));
    }
    assert!(providers.gpu.read().is_ok());
    assert!(providers.storage.read().is_ok());
    if std::path::Path::new("/proc/net/dev").exists() {
        assert!(providers.network.read().is_ok());
    } else {
        assert!(matches!(
            providers.network.read(),
            Err(ChlError::ProviderFailed {
                provider: "network",
                ..
            })
        ));
    }
    assert!(providers.system.read(false).is_ok());
    if std::path::Path::new("/proc").exists() {
        assert!(providers.system.read_processes().is_ok());
    } else {
        assert!(matches!(
            providers.system.read_processes(),
            Err(ChlError::ProviderFailed {
                provider: "system",
                ..
            })
        ));
    }
    assert!(providers.thermal.read().is_ok());
}

#[test]
fn metric_history_percentiles_compute_p50_p95_p99() {
    let mut hist = MetricHistory::with_capacity(100);
    for v in 1..=100 {
        hist.push(f64::from(v));
    }
    assert_eq!(hist.p50(), Some(50.0));
    assert_eq!(hist.p95(), Some(95.0));
    assert_eq!(hist.p99(), Some(99.0));
    assert_eq!(hist.percentile(0.0), Some(1.0));
}

#[cfg(windows)]
#[test]
fn windows_pdh_disk_and_pid_parsers() {
    use crate::providers::windows::{
        gpu::parse_pdh_pid,
        network::compute_throughput_delta,
        storage::{parse_nvme_smart_log, parse_pdh_disk_index},
    };

    assert_eq!(parse_pdh_disk_index("0 C: D:"), Some(0));
    assert_eq!(parse_pdh_disk_index("2"), Some(2));
    assert_eq!(parse_pdh_disk_index("_Total"), None);
    assert_eq!(
        parse_pdh_pid("pid_4812_luid_0x00000000_0x00034156_phys_0"),
        Some(4812)
    );
    assert_eq!(parse_pdh_pid("luid_0x00000000_0x00034156"), None);

    // Network throughput delta helper
    assert_eq!(compute_throughput_delta(1000, 3000, 2.0), Some(1000));
    assert_eq!(compute_throughput_delta(5000, 1000, 1.0), None);
    assert_eq!(compute_throughput_delta(0, 1000, 0.0), None);

    // Synthetic NVMe SMART/Health Log page (512 bytes)
    let mut log = [0u8; 512];
    log[0] = 0x02; // Critical warning
    let kelvin = (315u16).to_le_bytes(); // 41.85 °C
    log[1] = kelvin[0];
    log[2] = kelvin[1];
    log[3] = 98; // spare %
    log[4] = 10; // threshold %
    log[5] = 4; // percentage used
    log[160..176].copy_from_slice(&7u128.to_le_bytes());

    let parsed = parse_nvme_smart_log(&log).expect("512B log parses");
    assert_eq!(parsed.critical_warning, 0x02);
    assert!((parsed.temperature_celsius.unwrap() - 41.85).abs() < 0.01);
    assert_eq!(parsed.available_spare_percent, 98);
    assert_eq!(parsed.available_spare_threshold_percent, 10);
    assert_eq!(parsed.percentage_used, 4);
    assert_eq!(parsed.media_errors, 7);

    // Reject out-of-range spare percentage (> 100%)
    let mut bad_log = log;
    bad_log[3] = 150;
    assert!(parse_nvme_smart_log(&bad_log).is_none());
}

#[test]
fn metric_history_rate_of_change_and_csv_export() {
    let mut hist = MetricHistory::with_capacity(4);
    assert_eq!(hist.rate_of_change(), None);
    hist.push(10.0);
    assert_eq!(hist.rate_of_change(), None);
    hist.push(15.5);
    hist.push(12.5);
    assert_eq!(hist.rate_of_change(), Some(-3.0));
    assert_eq!(hist.samples(), vec![10.0, 15.5, 12.5]);
    assert_eq!(hist.to_csv(), "index,value\n0,10\n1,15.5\n2,12.5\n");
}

#[test]
fn adversarial_binary_and_text_parsers_never_panic() {
    use crate::providers::linux::parsers::{
        parse_proc_cpuinfo, parse_proc_diskstats, parse_proc_meminfo, parse_proc_net_dev,
        parse_proc_stat,
    };
    #[cfg(windows)]
    use crate::providers::windows::{
        storage::{parse_nvme_smart_log, parse_storage_device_descriptor},
        system::parse_smbios_rsmb,
    };

    let mut state: u64 = 0x5DEE_CE66_D1A4_F87D;
    let mut next_u8 = || -> u8 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 32) as u8
    };

    for len in [0usize, 1, 7, 8, 36, 175, 176, 512, 600] {
        for pat in [0u8, 0xFF, 0xAA] {
            let buf = if pat == 0xAA {
                (0..len).map(|_| next_u8()).collect::<Vec<u8>>()
            } else {
                vec![pat; len]
            };

            #[cfg(windows)]
            {
                let _ = parse_smbios_rsmb(&buf);
                let _ = parse_storage_device_descriptor(&buf);
                let _ = parse_nvme_smart_log(&buf);
            }

            let text: String = buf
                .iter()
                .map(|&b| {
                    let ascii = b % 96 + 32;
                    if ascii % 19 == 0 {
                        '\n'
                    } else if ascii % 13 == 0 {
                        ':'
                    } else {
                        ascii as char
                    }
                })
                .collect();
            let _ = parse_proc_stat(&text);
            let _ = parse_proc_cpuinfo(&text);
            let _ = parse_proc_meminfo(&text);
            let _ = parse_proc_diskstats(&text);
            let _ = parse_proc_net_dev(&text);
        }
    }
}

#[test]
fn metric_history_large_percentile_and_wrapped_rollups() {
    let mut large = MetricHistory::with_capacity(200);
    for i in 1..=200 {
        large.push(i as f64);
    }
    assert_eq!(large.len(), 200);
    assert_eq!(large.percentile(50.0), Some(100.0));
    assert_eq!(large.percentile(95.0), Some(190.0));
    assert_eq!(large.percentile(99.0), Some(198.0));

    let mut wrapped = MetricHistory::with_capacity(3);
    for v in [10.0, 20.0, 30.0, 45.0] {
        wrapped.push(v);
    }
    assert_eq!(wrapped.rate_of_change(), Some(15.0));
    assert_eq!(wrapped.samples(), vec![20.0, 30.0, 45.0]);
    assert_eq!(wrapped.to_csv(), "index,value\n0,20\n1,30\n2,45\n");
}

#[test]
fn linux_cpuinfo_without_core_id_caps_physical_cores() {
    use crate::providers::linux::parsers::parse_proc_cpuinfo;

    let sample = "\
processor\t: 0
vendor_id\t: AuthenticAMD
model name\t: AMD Test CPU
physical id\t: 0
cpu cores\t: 64

processor\t: 1
vendor_id\t: AuthenticAMD
model name\t: AMD Test CPU
physical id\t: 0
cpu cores\t: 64
";
    let parsed = parse_proc_cpuinfo(sample);
    assert_eq!(parsed.logical_processors, 2);
    assert_eq!(parsed.physical_cores, 2);
    assert_eq!(parsed.packages, 1);
}

#[cfg(windows)]
#[test]
fn windows_storage_ioctl_error_mapping_and_non_bool_descriptor() {
    use crate::providers::windows::storage::{
        map_ioctl_error_to_status, parse_storage_device_descriptor_full,
    };
    use windows::Win32::System::Ioctl::STORAGE_DEVICE_DESCRIPTOR;

    assert_eq!(map_ioctl_error_to_status(21), ReadingStatus::Unavailable);
    assert_eq!(
        map_ioctl_error_to_status(31),
        ReadingStatus::HardwareNotSupported
    );
    for code in [23, 1117] {
        match map_ioctl_error_to_status(code) {
            ReadingStatus::IoFault(msg) => assert!(msg.contains("SATA/power cable")),
            other => panic!("expected IoFault, got {other:?}"),
        }
    }

    let mut buf = vec![0u8; std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() + 16];
    buf[core::mem::offset_of!(STORAGE_DEVICE_DESCRIPTOR, RemovableMedia)] = 0xAA;
    buf[core::mem::offset_of!(STORAGE_DEVICE_DESCRIPTOR, CommandQueueing)] = 0xFF;
    let (_, _, _, _, _, removable) =
        parse_storage_device_descriptor_full(&buf).expect("descriptor should parse cleanly");
    assert!(removable);
}

#[cfg(windows)]
#[test]
fn windows_pdh_gpu_instance_parsing_is_case_insensitive() {
    use crate::providers::windows::gpu::{
        parse_pdh_gpu_engine_instance, parse_pdh_luid, parse_pdh_pid,
    };

    let inst = "PID_1234_LUID_0X00000000_0X00010D4F_PHYS_0_ENG_0_ENGTYPE_3D";
    assert_eq!(parse_pdh_pid(inst), Some(1234));
    assert_eq!(parse_pdh_luid(inst), Some(0x0001_0D4F));
    assert_eq!(
        parse_pdh_gpu_engine_instance(inst),
        Some((0x0001_0D4F, "3D".to_owned()))
    );
}

#[cfg(windows)]
#[test]
fn windows_gpu_engine_accumulation_and_deterministic_sort() {
    use crate::providers::windows::gpu::accumulate_gpu_engine;

    let mut engines = Vec::new();
    accumulate_gpu_engine(&mut engines, "VideoDecode", 12.5);
    accumulate_gpu_engine(&mut engines, "3D", 20.0);
    accumulate_gpu_engine(&mut engines, "VideoDecode", 7.5);
    accumulate_gpu_engine(&mut engines, "Copy", 5.0);

    engines.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        engines,
        vec![
            ("3D".to_owned(), 20.0),
            ("Copy".to_owned(), 5.0),
            ("VideoDecode".to_owned(), 20.0),
        ]
    );
}

#[test]
fn edge_case_igpu_only_and_no_gpu_degrade_cleanly() {
    use crate::providers::linux::gpu::LinuxGpuProvider;
    use crate::types::GpuAdapterInfo;

    struct IntelIgpuOnlyProvider;
    impl GpuProvider for IntelIgpuOnlyProvider {
        fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
            Ok(GpuSnapshot {
                adapters: vec![GpuAdapterInfo {
                    index: 0,
                    name: "Intel(R) UHD Graphics 770".to_owned(),
                    vendor_id: Some(0x8086),
                    device_id: Some(0x4690),
                    id: AdapterId::WindowsLuid(0x1001),
                    is_software: false,
                    dedicated_vram_total_bytes: Some(128 * 1024 * 1024),
                    dedicated_vram_used_bytes: Some(64 * 1024 * 1024),
                    shared_memory_total_bytes: Some(8 * 1024 * 1024 * 1024),
                    shared_memory_used_bytes: Some(512 * 1024 * 1024),
                    process_dedicated_vram_used_bytes: Some(0),
                    process_shared_memory_used_bytes: Some(0),
                    utilization_percent: Some(5.0),
                    engines: Vec::new(),
                    temperature_celsius: None,
                    hotspot_temperature_celsius: None,
                    memory_temperature_celsius: None,
                    fan_speed_rpm: None,
                    fan_speed_percent: None,
                    core_clock_mhz: None,
                    memory_clock_mhz: None,
                    power_watts: None,
                    subsys_id: None,
                    revision: None,
                    vram_type: None,
                    vram_bandwidth_mbps: None,
                    throttle_reasons: Vec::new(),
                }],
                sensors: vec![SensorReading::unsupported(
                    gpu_sensors::temperature_id(0),
                    "GPU 0 Temperature",
                    HardwareCategory::Gpu,
                    SensorUnit::Celsius,
                    DataSource::Dxgi,
                )],
            })
        }
    }

    let mut headless = HardwareMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");
    let headless_snap = headless
        .read_all()
        .expect("headless read_all should succeed");
    assert!(headless_snap.gpu.adapters.is_empty());
    assert!(
        headless_snap
            .sensors
            .iter()
            .filter(|s| s.category == HardwareCategory::Gpu)
            .all(|s| s.value.is_none() && s.status == ReadingStatus::Unsupported)
    );

    let mut igpu = HardwareMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(IntelIgpuOnlyProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");
    let igpu_snap = igpu.read_all().expect("iGPU read_all should succeed");
    assert_eq!(igpu_snap.gpu.adapters.len(), 1);
    assert_eq!(igpu_snap.gpu.adapters[0].vendor_id, Some(0x8086));
    assert!(igpu_snap.gpu.adapters[0].temperature_celsius.is_none());
    assert!(igpu_snap.gpu.adapters[0].fan_speed_rpm.is_none());
    assert!(igpu_snap.gpu.adapters[0].power_watts.is_none());

    // Linux DRM provider on systems without /sys/class/drm degrades without panic.
    let mut linux_gpu = LinuxGpuProvider::new();
    let _ = linux_gpu.read().expect("linux gpu read should never panic");
}

#[test]
fn edge_case_low_core_non_hybrid_cpu_and_battery_states() {
    use crate::providers::linux::parsers::{parse_battery_info, parse_proc_cpuinfo};

    struct PentiumGoldCpuProvider;
    impl CpuProvider for PentiumGoldCpuProvider {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            Ok(CpuSnapshot {
                info: CpuInfo {
                    name: "Intel(R) Pentium(R) Gold G6400 CPU @ 4.00GHz".to_owned(),
                    vendor: "GenuineIntel".to_owned(),
                    physical_cores: 2,
                    logical_processors: 2,
                    packages: 1,
                    topology_available: true,
                    caches: Vec::new(),
                    efficiency_classes: Vec::new(),
                },
                total_utilization_percent: Some(12.5),
                per_core_utilization_percent: vec![Some(10.0), Some(15.0)],
                current_frequency_mhz: Some(4000),
                max_frequency_mhz: Some(4000),
                per_core_frequency_mhz: vec![Some(4000), Some(4000)],
                package_temperature_celsius: None,
                package_power_watts: None,
                thermal_throttle_count: None,
                sensors: vec![SensorReading::unsupported(
                    "cpu.temperature.package",
                    "CPU Package Temperature",
                    HardwareCategory::Cpu,
                    SensorUnit::Celsius,
                    DataSource::Win32Api,
                )],
            })
        }
    }

    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet {
            cpu: Box::new(PentiumGoldCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");
    let snap = monitor.read_all().expect("2C/2T read_all should succeed");
    assert_eq!(snap.cpu.info.physical_cores, 2);
    assert_eq!(snap.cpu.info.logical_processors, 2);
    assert!(snap.cpu.info.efficiency_classes.is_empty());
    assert!(snap.cpu.package_temperature_celsius.is_none());

    let linux_pentium = "\
processor\t: 0
vendor_id\t: GenuineIntel
model name\t: Intel(R) Pentium(R) Gold G6400
cpu MHz\t\t: 4000.000

processor\t: 1
vendor_id\t: GenuineIntel
model name\t: Intel(R) Pentium(R) Gold G6400
cpu MHz\t\t: 4000.000
";
    let parsed = parse_proc_cpuinfo(linux_pentium);
    assert_eq!(parsed.physical_cores, 2);
    assert_eq!(parsed.logical_processors, 2);

    let desktop = parse_battery_info(Some(false), Some(true), None, None);
    assert_eq!(desktop.has_battery, Some(false));
    assert!(!desktop.is_charging());

    let discharging = parse_battery_info(Some(true), Some(false), Some(64), Some("Discharging"));
    assert_eq!(discharging.has_battery, Some(true));
    assert_eq!(discharging.charge_percent, Some(64));
    assert!(!discharging.is_charging());

    let charging = parse_battery_info(Some(true), Some(true), Some(90), Some("Charging"));
    assert_eq!(charging.has_battery, Some(true));
    assert_eq!(charging.charge_percent, Some(90));
    assert!(charging.is_charging());
}

#[test]
fn edge_case_access_denied_provider_isolates_error_without_panic() {
    struct AccessDeniedStorageProvider;
    impl StorageProvider for AccessDeniedStorageProvider {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            Err(ChlError::AccessDenied(
                "administrator privilege required".to_owned(),
            ))
        }
    }

    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(AccessDeniedStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let snap = monitor
        .read_all()
        .expect("AccessDenied on one provider must not fail read_all()");
    assert!(snap.cpu.total_utilization_percent.is_some());
    assert!(snap.memory.total_physical_bytes > 0);
    let storage_err = snap
        .sensor("storage.provider.status")
        .expect("storage status sensor must record AccessDenied");
    assert_eq!(storage_err.status, ReadingStatus::AccessDenied);
    assert!(storage_err.value.is_none());
}

#[test]
fn read_all_shared_reuses_arc_with_zero_clones_and_marks_cached() {
    let calls = Rc::new(Cell::new(0));
    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::new()
            .with_min_refresh_interval(Some(Duration::from_secs(10)))
            .with_category_cache_ttl(Some(Duration::from_secs(10))),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::clone(&calls),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let first = monitor.read_all_shared().expect("1st shared read ok");
    assert_eq!(first.freshness, DataFreshness::Fresh);
    assert_eq!(calls.get(), 1);

    let second = monitor.read_all_shared().expect("2nd shared read ok");
    assert_eq!(second.freshness, DataFreshness::Cached);
    assert_eq!(calls.get(), 1);

    let third = monitor.read_all_shared().expect("3rd shared read ok");
    assert_eq!(third.freshness, DataFreshness::Cached);
    assert!(std::sync::Arc::ptr_eq(&second, &third));
    assert_eq!(calls.get(), 1);
}

#[test]
fn shared_monitor_coalesces_concurrent_threads_single_flight() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct AtomicCpuProvider(Arc<AtomicUsize>);
    impl CpuProvider for AtomicCpuProvider {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            OkCpuProvider.read()
        }
    }
    struct AtomicMemoryProvider;
    impl MemoryProvider for AtomicMemoryProvider {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }
            .read()
        }
    }

    let cpu_calls = Arc::new(AtomicUsize::new(0));
    let shared = Arc::new(
        crate::SharedMonitor::with_providers(
            MonitorConfig::new().with_min_refresh_interval(Some(Duration::from_secs(10))),
            ProviderSet {
                cpu: Box::new(AtomicCpuProvider(Arc::clone(&cpu_calls))),
                memory: Box::new(AtomicMemoryProvider),
                gpu: Box::new(MockGpuProvider),
                storage: Box::new(MockStorageProvider),
                network: Box::new(MockNetworkProvider),
                system: Box::new(MockSystemProvider),
                thermal: Box::new(MockThermalProvider),
            },
        )
        .expect("valid providers"),
    );

    // Prime one poll, then blast from 4 worker threads concurrently.
    let first = shared.read_all().expect("primed shared read ok");
    assert_eq!(first.freshness, DataFreshness::Fresh);

    let mut handles = Vec::new();
    for _ in 0..4 {
        let m = Arc::clone(&shared);
        handles.push(std::thread::spawn(move || {
            m.read_all().expect("thread read ok")
        }));
    }
    let snaps: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().expect("worker joined"))
        .collect();

    assert_eq!(cpu_calls.load(Ordering::SeqCst), 1);
    for snap in &snaps {
        assert_eq!(snap.freshness, DataFreshness::Cached);
        assert!(Arc::ptr_eq(&snaps[0], snap));
    }
}

#[test]
fn read_selected_polls_only_requested_categories() {
    let mem_calls = Rc::new(Cell::new(0));
    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::clone(&mem_calls),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let cpu_only = monitor
        .read_selected(&[HardwareCategory::Cpu])
        .expect("read_selected Cpu ok");
    assert_eq!(mem_calls.get(), 0);
    assert_eq!(cpu_only.cpu.info.name, "Mock CPU");
    assert!(
        cpu_only
            .sensors
            .iter()
            .all(|s| s.category == HardwareCategory::Cpu)
    );
    assert_eq!(cpu_only.memory.total_physical_bytes, 0);

    let mem_too = monitor
        .read_selected(&[HardwareCategory::Memory])
        .expect("read_selected Memory ok");
    assert_eq!(mem_calls.get(), 1);
    assert!(mem_too.memory.total_physical_bytes > 0);
    assert!(
        !mem_too.sensors.is_empty()
            && mem_too
                .sensors
                .iter()
                .all(|s| s.category == HardwareCategory::Memory)
    );
}

#[test]
fn category_cache_ttls_smart_defaults_and_overrides() {
    use crate::config::CategoryCacheTtls;

    let smart = MonitorConfig::new().with_smart_cache_defaults();
    assert_eq!(
        smart.effective_category_ttl(HardwareCategory::System),
        Some(Duration::from_secs(30))
    );
    assert_eq!(
        smart.effective_category_ttl(HardwareCategory::Storage),
        Some(Duration::from_secs(2))
    );
    assert_eq!(
        smart.effective_category_ttl(HardwareCategory::Cpu),
        Some(Duration::from_millis(100))
    );

    let custom = MonitorConfig::new()
        .with_category_cache_ttl(Some(Duration::from_millis(5)))
        .with_category_ttls(CategoryCacheTtls::new().with_gpu(Some(Duration::from_millis(400))));
    assert_eq!(
        custom.effective_category_ttl(HardwareCategory::Gpu),
        Some(Duration::from_millis(400))
    );
    assert_eq!(
        custom.effective_category_ttl(HardwareCategory::Memory),
        Some(Duration::from_millis(5))
    );
}

#[test]
fn mock_multi_gpu_rtx4070_optimus_laptop_and_intel_arc() {
    use crate::types::GpuAdapterInfo;

    struct MultiVendorGpuMock;
    impl GpuProvider for MultiVendorGpuMock {
        fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
            Ok(GpuSnapshot {
                adapters: vec![
                    // Adapter 0: Intel iGPU (Optimus / Arc-class 0x8086)
                    GpuAdapterInfo {
                        index: 0,
                        name: "Intel(R) Arc(TM) A770 / UHD Graphics".to_owned(),
                        vendor_id: Some(0x8086),
                        device_id: Some(0x56A0),
                        id: AdapterId::WindowsLuid(0x0001_1001),
                        is_software: false,
                        dedicated_vram_total_bytes: Some(128 * 1024 * 1024),
                        dedicated_vram_used_bytes: Some(48 * 1024 * 1024),
                        shared_memory_total_bytes: Some(8 * 1024 * 1024 * 1024),
                        shared_memory_used_bytes: Some(256 * 1024 * 1024),
                        process_dedicated_vram_used_bytes: Some(0),
                        process_shared_memory_used_bytes: Some(0),
                        utilization_percent: Some(6.0),
                        engines: Vec::new(),
                        temperature_celsius: None,
                        hotspot_temperature_celsius: None,
                        memory_temperature_celsius: None,
                        fan_speed_rpm: None,
                        fan_speed_percent: None,
                        core_clock_mhz: None,
                        memory_clock_mhz: None,
                        power_watts: None,
                        subsys_id: None,
                        revision: None,
                        vram_type: None,
                        vram_bandwidth_mbps: None,
                        throttle_reasons: Vec::new(),
                    },
                    // Adapter 1: NVIDIA RTX 4070 active / or Optimus sleeping dGPU (0x10DE)
                    GpuAdapterInfo {
                        index: 1,
                        name: "NVIDIA GeForce RTX 4070".to_owned(),
                        vendor_id: Some(0x10DE),
                        device_id: Some(0x2786),
                        id: AdapterId::WindowsLuid(0x0001_2002),
                        is_software: false,
                        dedicated_vram_total_bytes: Some(12 * 1024 * 1024 * 1024),
                        dedicated_vram_used_bytes: Some(2 * 1024 * 1024 * 1024),
                        shared_memory_total_bytes: Some(8 * 1024 * 1024 * 1024),
                        shared_memory_used_bytes: Some(0),
                        process_dedicated_vram_used_bytes: Some(0),
                        process_shared_memory_used_bytes: Some(0),
                        utilization_percent: Some(58.0),
                        engines: Vec::new(),
                        temperature_celsius: Some(61.0),
                        hotspot_temperature_celsius: None,
                        memory_temperature_celsius: None,
                        fan_speed_rpm: Some(1420),
                        fan_speed_percent: Some(42.0),
                        core_clock_mhz: Some(2520),
                        memory_clock_mhz: Some(10501),
                        power_watts: Some(184.5),
                        subsys_id: Some(0x1462_5111),
                        revision: Some(0xA1),
                        vram_type: Some("GDDR6X".to_owned()),
                        vram_bandwidth_mbps: Some(504_000),
                        throttle_reasons: Vec::new(),
                    },
                ],
                sensors: vec![
                    SensorReading::unsupported(
                        gpu_sensors::temperature_id(0),
                        "GPU 0 Temperature",
                        HardwareCategory::Gpu,
                        SensorUnit::Celsius,
                        DataSource::Dxgi,
                    ),
                    SensorReading::ok(
                        gpu_sensors::power_id(1),
                        "GPU 1 Power Draw",
                        HardwareCategory::Gpu,
                        SensorValue::Float(184.5),
                        SensorUnit::Watts,
                        DataSource::NvidiaNvml,
                    ),
                ],
            })
        }
    }

    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::default(),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MultiVendorGpuMock),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let snap = monitor.read_all().expect("multi-gpu mock read ok");
    assert_eq!(snap.gpu.adapters.len(), 2);
    assert_eq!(snap.gpu.adapters[0].vendor_id, Some(0x8086));
    assert_eq!(snap.gpu.adapters[1].vendor_id, Some(0x10DE));
    assert_ne!(snap.gpu.adapters[0].id, snap.gpu.adapters[1].id);
    assert_eq!(snap.gpu.adapters[1].power_watts, Some(184.5));
    assert!(snap.gpu.adapters[0].temperature_celsius.is_none());
}

#[cfg(all(windows, feature = "experimental-pawnio"))]
#[test]
fn pawnio_amd_ryzen_zen_smn_and_rapl_math() {
    use crate::providers::windows::vendor::pawnio::{
        compute_rapl_watts, decode_amd_f17h_tctl_temp, decode_rapl_energy_unit,
    };

    // Standard positive encoding: 52.5 C -> bits 31:21 = 420 (420 * 0.125 = 52.5)
    assert_eq!(decode_amd_f17h_tctl_temp(420 << 21), Some(52.5));
    // Tctl -49C offset bit 19 set (e.g., X-suffix Ryzen): 900 * 0.125 - 49.0 = 63.5 C
    assert_eq!(
        decode_amd_f17h_tctl_temp((900 << 21) | (1 << 19)),
        Some(63.5)
    );
    // Out-of-bounds temperature safely rejected (> 125C)
    assert_eq!(decode_amd_f17h_tctl_temp(1500 << 21), None);

    // AMD RAPL ESU=16 -> 0.5^16 ~= 15.2588 uJ/tick; 4_250_000 ticks in 1.0s ~= 64.85 W
    let unit = decode_rapl_energy_unit(16 << 8).expect("valid ESU");
    let watts = compute_rapl_watts(u32::MAX - 999_999, 3_250_000, unit, 1.0)
        .expect("wrap-around RAPL power ok");
    assert!((watts - 64.85).abs() < 0.05);
}

#[cfg(windows)]
#[test]
fn adl_memory_info_abi_size_matches_amd_sdk() {
    use crate::providers::windows::vendor::amd::adl::AdlMemoryInfo;
    assert_eq!(std::mem::size_of::<AdlMemoryInfo>(), 272);
}

#[test]
fn flatten_sensors_disabled_skips_cloning_but_keeps_typed_snapshots() {
    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::new().with_flatten_sensors(false),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let snap = monitor.read_all_shared().expect("read_all_shared ok");
    assert!(snap.sensors.is_empty());
    assert_eq!(snap.cpu.info.name, "Mock CPU");
    assert!(snap.memory.total_physical_bytes > 0);

    let sel = monitor
        .read_selected(&[HardwareCategory::Memory])
        .expect("read_selected ok");
    assert!(sel.sensors.is_empty());
    assert!(sel.memory.total_physical_bytes > 0);
}

#[test]
fn ultra_lean_config_and_linux_provider_constructors() {
    use crate::providers::linux::{cpu::LinuxCpuProvider, gpu::LinuxGpuProvider};

    let cfg = MonitorConfig::new()
        .with_flatten_sensors(false)
        .with_gpu_engine_pdh(false);
    assert!(!cfg.flatten_sensors);
    assert!(!cfg.enable_gpu_engine_pdh);

    let mut l_cpu = LinuxCpuProvider::new();
    let mut l_gpu = LinuxGpuProvider::new();
    if std::path::Path::new("/proc/stat").exists() {
        assert!(l_cpu.read().is_ok());
    } else {
        assert!(matches!(
            l_cpu.read(),
            Err(ChlError::ProviderFailed {
                provider: "cpu",
                ..
            })
        ));
    }
    assert!(l_gpu.read().is_ok());
}

#[test]
fn low_memory_profile_and_trim_memory_clear_caches() {
    let calls = Rc::new(Cell::new(0));
    let low = MonitorConfig::low_memory_profile();
    assert!(!low.flatten_sensors);
    assert!(!low.enable_gpu_engine_pdh);
    assert!(!low.enable_thermal_probe);
    assert_eq!(low.min_refresh_interval, Some(Duration::from_millis(100)));

    let mut monitor = HardwareMonitor::with_providers(
        low,
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::clone(&calls),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let first = monitor.read_all_shared().expect("1st poll ok");
    assert_eq!(first.freshness, DataFreshness::Fresh);
    assert_eq!(calls.get(), 1);

    let cached = monitor.read_all_shared().expect("2nd poll cached");
    assert_eq!(cached.freshness, DataFreshness::Cached);
    assert_eq!(calls.get(), 1);

    monitor.trim_memory();
    let after_trim = monitor.read_all_shared().expect("post-trim poll fresh");
    assert_eq!(after_trim.freshness, DataFreshness::Fresh);
    assert_eq!(calls.get(), 2);
}

#[test]
fn monitor_lifecycle_states_inactive_and_active() {
    use crate::{MonitorState, SharedMonitor};

    let cfg = MonitorConfig::new()
        .with_initial_state(MonitorState::Inactive)
        .with_min_refresh_interval(Some(Duration::from_secs(10)));
    assert_eq!(cfg.initial_state, MonitorState::Inactive);

    let mut inactive = HardwareMonitor::with_config(cfg).expect("inactive monitor creates");
    assert_eq!(inactive.state(), MonitorState::Inactive);

    // Calling set_state(Active) warms up providers.
    inactive
        .set_state(MonitorState::Active)
        .expect("transition to Active ok");
    assert_eq!(inactive.state(), MonitorState::Active);

    // Issuing a query while Active succeeds.
    let _snap = inactive.read_all_shared().expect("read from Active ok");
    assert_eq!(inactive.state(), MonitorState::Active);

    // Returning to Inactive tears down caches & returns state to Inactive, then lazy wake works.
    inactive
        .set_state(MonitorState::Inactive)
        .expect("back to Inactive ok");
    assert_eq!(inactive.state(), MonitorState::Inactive);

    let woke = inactive.memory();
    assert!(woke.total_physical_bytes > 0);
    assert_eq!(inactive.state(), MonitorState::Active);

    let shared = SharedMonitor::new_inactive().expect("shared inactive creates");
    assert_eq!(shared.state(), MonitorState::Inactive);
    let shared_snap = shared.read_all().expect("shared lazy wake ok");
    assert!(shared_snap.memory.total_physical_bytes > 0);
    assert_eq!(shared.state(), MonitorState::Active);
    shared.clear_caches();
    assert_eq!(shared.state(), MonitorState::Active);
}

#[test]
fn clear_caches_preserves_providers_and_custom_rejects_inactive() {
    use crate::MonitorState;

    let calls = Rc::new(Cell::new(0));
    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::new().with_min_refresh_interval(Some(Duration::from_secs(30))),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::clone(&calls),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    assert_eq!(monitor.state(), MonitorState::Active);
    assert_eq!(
        monitor.read_all_shared().unwrap().freshness,
        DataFreshness::Fresh
    );
    assert_eq!(calls.get(), 1);
    assert_eq!(
        monitor.read_all_shared().unwrap().freshness,
        DataFreshness::Cached
    );
    assert_eq!(calls.get(), 1);

    // Custom-provider monitors reject Inactive transitions cleanly.
    assert!(matches!(
        monitor.set_state(MonitorState::Inactive),
        Err(ChlError::InvalidConfig(_))
    ));
    assert_eq!(monitor.state(), MonitorState::Active);

    // clear_caches() clears snapshot cache so the next poll queries fresh without cold-init overhead.
    monitor.clear_caches();
    assert_eq!(monitor.state(), MonitorState::Active);

    let next = monitor.read_all_shared().expect("post-clear poll ok");
    assert_eq!(next.freshness, DataFreshness::Fresh);
    assert_eq!(monitor.state(), MonitorState::Active);
    assert_eq!(calls.get(), 2);
}

#[test]
fn snapshot_and_monitor_ergonomic_one_liners_work() {
    use crate::SharedMonitor;
    use crate::types::GpuAdapterInfo;

    struct OneLinerMemoryProvider;
    impl MemoryProvider for OneLinerMemoryProvider {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            let total = 16 * 1024 * 1024 * 1024u64;
            let avail = 8 * 1024 * 1024 * 1024u64;
            Ok(MemorySnapshot {
                total_physical_bytes: total,
                available_physical_bytes: avail,
                used_physical_bytes: total - avail,
                utilization_percent: 50.0,
                swap_total_bytes: None,
                swap_available_bytes: None,
                process_virtual_total_bytes: Some(total),
                process_virtual_available_bytes: Some(avail),
                commit_total_bytes: None,
                commit_limit_bytes: None,
                kernel_paged_bytes: None,
                kernel_nonpaged_bytes: None,
                kernel_total_bytes: None,
                system_cache_bytes: None,
                handle_count: None,
                thread_count: None,
                sensors: Vec::new(),
            })
        }
    }

    struct PowerCpuProvider;
    impl CpuProvider for PowerCpuProvider {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            Ok(CpuSnapshot {
                info: CpuInfo {
                    name: "Mock CPU".into(),
                    vendor: "GenuineIntel".into(),
                    physical_cores: 4,
                    logical_processors: 8,
                    packages: 1,
                    topology_available: true,
                    caches: Vec::new(),
                    efficiency_classes: Vec::new(),
                },
                total_utilization_percent: Some(33.5),
                per_core_utilization_percent: Vec::new(),
                current_frequency_mhz: None,
                max_frequency_mhz: None,
                per_core_frequency_mhz: Vec::new(),
                package_temperature_celsius: Some(61.0),
                package_power_watts: Some(42.5),
                thermal_throttle_count: None,
                sensors: Vec::new(),
            })
        }
    }

    struct MultiPowerGpuProvider;
    impl GpuProvider for MultiPowerGpuProvider {
        fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
            Ok(GpuSnapshot {
                adapters: vec![
                    GpuAdapterInfo {
                        index: 0,
                        name: "Microsoft Basic Render Driver".into(),
                        vendor_id: Some(0x1414),
                        device_id: Some(0x8C),
                        id: AdapterId::WindowsLuid(1),
                        is_software: true,
                        dedicated_vram_total_bytes: None,
                        dedicated_vram_used_bytes: None,
                        shared_memory_total_bytes: Some(0),
                        shared_memory_used_bytes: None,
                        process_dedicated_vram_used_bytes: None,
                        process_shared_memory_used_bytes: None,
                        utilization_percent: Some(0.0),
                        engines: Vec::new(),
                        temperature_celsius: None,
                        hotspot_temperature_celsius: None,
                        memory_temperature_celsius: None,
                        fan_speed_rpm: None,
                        fan_speed_percent: None,
                        core_clock_mhz: None,
                        memory_clock_mhz: None,
                        power_watts: Some(999.0),
                        subsys_id: None,
                        revision: None,
                        vram_type: None,
                        vram_bandwidth_mbps: None,
                        throttle_reasons: Vec::new(),
                    },
                    GpuAdapterInfo {
                        index: 1,
                        name: "Primary Physical GPU".into(),
                        vendor_id: Some(0x1002),
                        device_id: Some(0x67DF),
                        id: AdapterId::WindowsLuid(2),
                        is_software: false,
                        dedicated_vram_total_bytes: Some(8_000_000_000),
                        dedicated_vram_used_bytes: None,
                        shared_memory_total_bytes: Some(8_000_000_000),
                        shared_memory_used_bytes: None,
                        process_dedicated_vram_used_bytes: None,
                        process_shared_memory_used_bytes: None,
                        utilization_percent: Some(72.0),
                        engines: Vec::new(),
                        temperature_celsius: Some(64.0),
                        hotspot_temperature_celsius: None,
                        memory_temperature_celsius: None,
                        fan_speed_rpm: None,
                        fan_speed_percent: None,
                        core_clock_mhz: None,
                        memory_clock_mhz: None,
                        power_watts: Some(110.5),
                        subsys_id: None,
                        revision: None,
                        vram_type: Some("GDDR5".into()),
                        vram_bandwidth_mbps: None,
                        throttle_reasons: Vec::new(),
                    },
                ],
                sensors: Vec::new(),
            })
        }

        fn read_gpu_processes(&mut self) -> Result<Vec<crate::GpuProcessMemory>, ChlError> {
            Ok(Vec::new())
        }
    }

    let make_providers = || ProviderSet {
        cpu: Box::new(PowerCpuProvider),
        memory: Box::new(OneLinerMemoryProvider),
        gpu: Box::new(MultiPowerGpuProvider),
        storage: Box::new(MockStorageProvider),
        network: Box::new(MockNetworkProvider),
        system: Box::new(MockSystemProvider),
        thermal: Box::new(MockThermalProvider),
    };

    let mut mon = HardwareMonitor::with_providers(MonitorConfig::new(), make_providers())
        .expect("valid providers");
    assert_eq!(mon.cpu_usage_percent(), Some(33.5));
    assert_eq!(mon.cpu_temp_celsius(), Some(61.0));
    assert_eq!(mon.cpu_power_watts(), Some(42.5));
    // Primary skips software adapter and excludes its 999.0 W from total_power_watts.
    assert_eq!(mon.gpu_power_watts(), Some(110.5));
    assert_eq!(mon.total_gpu_power_watts(), Some(110.5));
    assert_eq!(mon.gpu_temp_celsius(), Some(64.0));
    assert_eq!(mon.gpu_usage_percent(), Some(72.0));
    assert_eq!(mon.measured_power_watts(), Some(153.0));
    assert!((mon.memory_usage_percent().expect("mem ok") - 50.0).abs() < f64::EPSILON);

    let snap = mon.read_all_shared().expect("read_all_shared ok");
    assert_eq!(snap.cpu_usage_percent(), Some(33.5));
    assert_eq!(snap.cpu_temp_celsius(), Some(61.0));
    assert_eq!(snap.cpu_power_watts(), Some(42.5));
    assert_eq!(snap.gpu_power_watts(), Some(110.5));
    assert_eq!(snap.total_gpu_power_watts(), Some(110.5));
    assert_eq!(snap.gpu_temp_celsius(), Some(64.0));
    assert_eq!(snap.gpu_usage_percent(), Some(72.0));
    assert_eq!(snap.measured_power_watts(), Some(153.0));
    assert!((snap.memory_used_gib().expect("gib ok") - 8.0).abs() < 0.01);
    assert!((snap.memory_total_gib().expect("total ok") - 16.0).abs() < 0.01);
    assert_eq!(snap.battery_percent(), None);
    assert_eq!(snap.download_mbps(), None);
    assert_eq!(snap.upload_mbps(), None);

    let shared = SharedMonitor::with_providers(MonitorConfig::new(), make_providers())
        .expect("valid providers");
    assert_eq!(shared.gpu_power_watts(), Some(110.5));
    assert_eq!(shared.measured_power_watts(), Some(153.0));

    // Empty physical GPUs never fabricate 0.0 W.
    let empty_gpu = GpuSnapshot {
        adapters: Vec::new(),
        sensors: Vec::new(),
    };
    assert_eq!(empty_gpu.power_watts(), None);
    assert_eq!(empty_gpu.total_power_watts(), None);
}

#[test]
fn failed_provider_never_fabricates_zero_percent_or_hides_status() {
    struct FailingMemoryProvider;
    impl MemoryProvider for FailingMemoryProvider {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            Err(ChlError::AccessDenied("blocked".into()))
        }
    }

    let mut mon = HardwareMonitor::with_providers(
        MonitorConfig::new().with_category_cache_ttl(None),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(FailingMemoryProvider),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let mem = mon.memory();
    assert!(!mem.is_ok());
    assert_eq!(mem.provider_status(), ReadingStatus::AccessDenied);
    assert_eq!(mon.memory_usage_percent(), None);

    let snap = mon.read_all_shared().expect("read_all isolates error");
    assert!(snap.is_degraded());
    assert!(!snap.memory.is_ok());
    assert!(snap.cpu.is_ok());
    assert_eq!(snap.memory_usage_percent(), None);
    assert_eq!(snap.memory_used_gib(), None);
    assert_eq!(snap.memory_total_gib(), None);
}

#[test]
fn provider_breaker_trips_after_three_failures_and_quick_summary_skips_unrelated() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::prelude::*;

    struct CountingFailingStorage {
        calls: Arc<AtomicUsize>,
    }
    impl StorageProvider for CountingFailingStorage {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Err(ChlError::ProviderFailed {
                provider: "storage",
                message: "simulated ioctl stall".into(),
            })
        }
    }

    let storage_calls = Arc::new(AtomicUsize::new(0));
    let mut mon = HardwareMonitor::with_providers(
        MonitorConfig::new()
            .with_category_cache_ttl(None)
            .with_provider_failure_backoff(Some(Duration::from_secs(30)))
            .with_alerts(false),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(CountingFailingStorage {
                calls: Arc::clone(&storage_calls),
            }),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    // QuickSummary polls ONLY CPU + Memory + GPU — never touches storage/network/system/thermal.
    let summary: QuickSummary = mon.quick_summary();
    assert_eq!(summary.memory_usage_percent, Some(50.0));
    assert_eq!(storage_calls.load(Ordering::Relaxed), 0);

    // 3 consecutive storage failures trip the breaker; 4th & 5th calls short-circuit without calling read().
    for _ in 0..5 {
        let st = mon.storage();
        assert!(!st.is_ok());
    }
    assert_eq!(storage_calls.load(Ordering::Relaxed), 3);
}

#[test]
fn configurable_alert_thresholds_respect_disabled_and_custom_limits() {
    use crate::AlertThresholds;

    let mem = MemorySnapshot {
        total_physical_bytes: 16 * 1024 * 1024 * 1024,
        available_physical_bytes: 8 * 1024 * 1024 * 1024,
        used_physical_bytes: 8 * 1024 * 1024 * 1024,
        utilization_percent: 50.0,
        swap_total_bytes: None,
        swap_available_bytes: None,
        process_virtual_total_bytes: Some(16 * 1024 * 1024 * 1024),
        process_virtual_available_bytes: Some(8 * 1024 * 1024 * 1024),
        commit_total_bytes: None,
        commit_limit_bytes: None,
        kernel_paged_bytes: None,
        kernel_nonpaged_bytes: Some(3 * 1024 * 1024 * 1024),
        kernel_total_bytes: None,
        system_cache_bytes: None,
        handle_count: None,
        thread_count: None,
        sensors: Vec::new(),
    };
    let storage = StorageSnapshot {
        physical_disks: Vec::new(),
        volumes: Vec::new(),
        sensors: Vec::new(),
    };

    assert!(collect_hardware_alerts(&mem, &storage, &AlertThresholds::disabled()).is_empty());
    let custom = AlertThresholds::new().with_nonpaged_pool_gib(4, 8);
    assert!(collect_hardware_alerts(&mem, &storage, &custom).is_empty());
    let strict = AlertThresholds::new().with_nonpaged_pool_gib(1, 2);
    let alerts = collect_hardware_alerts(&mem, &storage, &strict);
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].severity, AlertSeverity::Critical);
}

#[cfg(feature = "prometheus")]
#[test]
fn prometheus_export_renders_available_metrics_and_omits_missing() {
    let summary = crate::QuickSummary {
        cpu_usage_percent: Some(42.5),
        cpu_temp_celsius: None,
        cpu_power_watts: None,
        memory_usage_percent: Some(61.0),
        memory_used_gib: Some(9.75),
        gpu_usage_percent: Some(15.0),
        gpu_temp_celsius: Some(48.0),
        gpu_power_watts: Some(32.5),
        measured_power_watts: Some(32.5),
    };
    let prom = summary.to_prometheus();
    assert!(prom.contains("chl_cpu_utilization_percent 42.5"));
    assert!(prom.contains("chl_gpu_power_watts 32.5"));
    assert!(prom.contains("chl_measured_power_watts 32.5"));
    // Unavailable values must never be fabricated as 0.
    assert!(!prom.contains("chl_cpu_temperature_celsius"));
    assert!(!prom.contains("chl_cpu_power_watts"));

    struct FailingMem;
    impl MemoryProvider for FailingMem {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            Err(ChlError::AccessDenied("blocked".into()))
        }
    }
    let mut degraded_mon = HardwareMonitor::with_providers(
        MonitorConfig::new().with_category_cache_ttl(None),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(FailingMem),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");
    let snap = degraded_mon.read_all_shared().expect("degraded read ok");
    let snap_prom = snap.to_prometheus();
    assert!(snap_prom.contains("chl_snapshot_degraded 1"));
    assert!(snap_prom.contains("chl_provider_ok{category=\"memory\"} 0"));
    assert!(snap_prom.contains("chl_provider_ok{category=\"cpu\"} 1"));
    assert!(!snap_prom.contains("chl_memory_utilization_percent"));
}

#[test]
fn snapshot_granularity_distinguishes_providers_ok_from_sensor_errors() {
    struct SensorIoFaultStorage;
    impl StorageProvider for SensorIoFaultStorage {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            Ok(StorageSnapshot {
                physical_disks: Vec::new(),
                volumes: Vec::new(),
                sensors: vec![SensorReading::io_fault(
                    "storage.disk.0.temperature",
                    "Disk 0 Temp",
                    HardwareCategory::Storage,
                    SensorUnit::Celsius,
                    DataSource::StorageIoctl,
                    "CRC fault",
                )],
            })
        }
    }

    let mut mon = HardwareMonitor::with_providers(
        MonitorConfig::new()
            .with_flatten_sensors(false)
            .with_category_cache_ttl(None),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(SensorIoFaultStorage),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let snap = mon.read_all_shared().expect("read ok");
    assert!(snap.sensors.is_empty());
    // Provider itself returned Ok, but an individual sensor had IoFault!
    assert!(snap.providers_ok());
    assert!(snap.has_sensor_errors());
    assert!(snap.is_degraded());
}

#[test]
fn alert_thresholds_validate_rejects_inconsistent_bounds() {
    use crate::AlertThresholds;

    assert!(AlertThresholds::default().validate().is_ok());
    assert!(
        AlertThresholds::new()
            .with_disk_temp_celsius(85, 65)
            .validate()
            .is_err()
    );
    assert!(
        AlertThresholds::new()
            .with_nonpaged_pool_gib(6, 2)
            .validate()
            .is_err()
    );
    assert!(
        AlertThresholds::new()
            .with_nvme_wear_percent(101)
            .validate()
            .is_err()
    );

    let bad_cfg = MonitorConfig::new()
        .with_alert_thresholds(AlertThresholds::new().with_disk_temp_celsius(85, 65));
    let res = HardwareMonitor::with_config(bad_cfg);
    assert!(matches!(res, Err(ChlError::InvalidConfig(_))));

    let bad_try_providers = MonitorConfig::new()
        .with_alert_thresholds(AlertThresholds::new().with_nvme_wear_percent(120));
    let try_res = HardwareMonitor::with_providers(
        bad_try_providers,
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    );
    assert!(matches!(try_res, Err(ChlError::InvalidConfig(_))));
}

#[test]
fn clear_caches_preserves_open_circuit_breaker_and_sensor_lookup_works_unflattened() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    assert!(ReadingStatus::IoFault("crc".into()).is_error());
    assert!(ReadingStatus::QueryFailed("err".into()).is_error());
    assert!(ReadingStatus::InitializationFailed("init".into()).is_error());
    assert!(!ReadingStatus::Ok.is_error());
    assert!(!ReadingStatus::Unavailable.is_error());
    assert!(!ReadingStatus::Unsupported.is_error());
    assert!(!ReadingStatus::AccessDenied.is_error());
    assert!(!ReadingStatus::HardwareNotSupported.is_error());

    struct CountingFailStorage(Arc<AtomicUsize>);
    impl StorageProvider for CountingFailStorage {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Err(ChlError::ProviderFailed {
                provider: "storage",
                message: "boom".into(),
            })
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let mut mon = HardwareMonitor::with_providers(
        MonitorConfig::new()
            .with_flatten_sensors(false)
            .with_category_cache_ttl(None)
            .with_provider_failure_backoff(Some(Duration::from_secs(60))),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(CountingMemoryProvider {
                calls: Rc::new(Cell::new(0)),
            }),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(CountingFailStorage(Arc::clone(&calls))),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    // Trip storage breaker (3 failures).
    for _ in 0..3 {
        assert!(!mon.storage().is_ok());
    }
    assert_eq!(calls.load(Ordering::Relaxed), 3);

    // clear_caches() clears caches without resetting the open breaker.
    mon.clear_caches();
    assert!(!mon.storage().is_ok());
    assert_eq!(calls.load(Ordering::Relaxed), 3);

    // HardwareSnapshot::sensor() still finds category sensors when flatten_sensors == false.
    let snap = mon.read_all_shared().expect("read ok");
    assert!(snap.sensors.is_empty());
    assert!(snap.sensor("gpu.0.temperature").is_some());
    assert!(snap.sensor("thermal.acpi.zone").is_some());
    assert!(snap.sensor("storage.provider.status").is_some());
    assert!(snap.sensor("does.not.exist").is_none());
}

#[test]
fn shared_monitor_latest_snapshot_fast_path_and_linux_rapl_math() {
    use std::sync::Arc;

    use crate::SharedMonitor;
    use crate::providers::linux::parsers::{compute_rapl_power_watts, parse_rapl_energy_uj};

    // Linux RAPL microjoule parsing & wraparound delta math
    assert_eq!(parse_rapl_energy_uj("123456789\n"), Some(123_456_789));
    assert_eq!(parse_rapl_energy_uj("not_a_number"), None);
    // 50 Joules over 2 seconds = 25.0 W
    assert_eq!(
        compute_rapl_power_watts(100_000_000, 150_000_000, Some(200_000_000), 2.0),
        Some(25.0)
    );
    // Wraparound across max_energy_range_uj = 200 J: (200 - 180) + 30 = 50 J / 2s = 25.0 W
    assert_eq!(
        compute_rapl_power_watts(180_000_000, 30_000_000, Some(200_000_000), 2.0),
        Some(25.0)
    );
    // Counter drop without max range returns None (never fabricates negative/zero power)
    assert_eq!(compute_rapl_power_watts(180, 30, None, 1.0), None);
    assert_eq!(compute_rapl_power_watts(100, 200, None, 0.0), None);
    // Exact boundary wraparound: max_range == prev_uj -> delta = curr_uj
    assert_eq!(
        compute_rapl_power_watts(200_000_000, 50_000_000, Some(200_000_000), 2.0),
        Some(25.0)
    );
    // Zero delta on short poll does not fabricate 0.0 W
    assert_eq!(
        compute_rapl_power_watts(100_000_000, 100_000_000, Some(200_000_000), 0.001),
        None
    );
    // Discontinuity / multi-wrap guard (> max safe elapsed ceiling)
    assert_eq!(
        compute_rapl_power_watts(100_000_000, 200_000_000, Some(300_000_000), 4000.0),
        None
    );
    // Small 32-bit counter (65 kJ): dynamic ceiling (~130s at 500 W) rejects 150s gap
    assert_eq!(
        compute_rapl_power_watts(10_000_000, 20_000_000, Some(65_000_000_000), 150.0),
        None
    );
    // Unknown max_range_uj uses conservative 120s ceiling (rejects 200s gap)
    assert_eq!(
        compute_rapl_power_watts(10_000_000, 20_000_000, None, 200.0),
        None
    );
    // Unrounded value preserved for multi-socket summing (no double rounding)
    let raw_w = compute_rapl_power_watts(0, 1_004, Some(1_000_000_000), 1.0).unwrap();
    assert!((raw_w - 0.001004).abs() < 1e-9);

    // Non-blocking SharedMonitor::latest_snapshot()
    struct SendMemoryProvider;
    impl MemoryProvider for SendMemoryProvider {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            let total = 16 * 1024 * 1024 * 1024u64;
            let avail = 8 * 1024 * 1024 * 1024u64;
            Ok(MemorySnapshot {
                total_physical_bytes: total,
                available_physical_bytes: avail,
                used_physical_bytes: total - avail,
                utilization_percent: 50.0,
                swap_total_bytes: None,
                swap_available_bytes: None,
                process_virtual_total_bytes: Some(total),
                process_virtual_available_bytes: Some(avail),
                commit_total_bytes: None,
                commit_limit_bytes: None,
                kernel_paged_bytes: None,
                kernel_nonpaged_bytes: None,
                kernel_total_bytes: None,
                system_cache_bytes: None,
                handle_count: None,
                thread_count: None,
                sensors: Vec::new(),
            })
        }
    }

    let shared = SharedMonitor::with_providers(
        MonitorConfig::new().with_min_refresh_interval(Some(Duration::from_secs(30))),
        ProviderSet {
            cpu: Box::new(OkCpuProvider),
            memory: Box::new(SendMemoryProvider),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    assert!(shared.latest_snapshot().is_none());
    let first = shared.read_all().expect("1st poll ok");
    assert_eq!(first.freshness, DataFreshness::Fresh);
    let latest = shared.latest_snapshot().expect("latest snapshot populated");
    assert!(Arc::ptr_eq(&first, &latest));
    // Cached RwLock fast-path marks Cached and reuses the exact same Arc across hits.
    let second = shared.read_all().expect("2nd fast-path read ok");
    let third = shared.read_all().expect("3rd fast-path read ok");
    assert_eq!(second.freshness, DataFreshness::Cached);
    assert!(Arc::ptr_eq(&second, &third));

    shared.clear_caches();
    assert!(shared.latest_snapshot().is_none());
}

#[test]
fn linux_rapl_discovery_subzones_multi_socket_and_hwmon_priority() {
    use std::fs;
    use std::time::{Duration, Instant, SystemTime};

    use crate::providers::linux::cpu::{
        RaplDomainState, discover_rapl_domains_in, read_cpu_package_temp_hwmon_in,
        sample_rapl_watts_with_clock,
    };
    use crate::providers::linux::gpu::is_virtual_pci_vendor;

    // 0. Virtual GPU PCI vendors (including Hyper-V 0x1414 from Codespaces, VirtualBox, QXL).
    assert!(is_virtual_pci_vendor(0x1414));
    assert!(is_virtual_pci_vendor(0x1234));
    assert!(is_virtual_pci_vendor(0x80EE));
    assert!(is_virtual_pci_vendor(0x1B36));
    assert!(!is_virtual_pci_vendor(0x1002));
    assert!(!is_virtual_pci_vendor(0x10DE));

    let base = std::env::temp_dir().join(format!(
        "chl_rapl_test_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();

    // 1. hwmon priority: acpitz listed first, coretemp/k10temp listed after, numeric order
    // (hwmon2 before hwmon10), and `Tdie` preferred over `Tctl`.
    let hwmon = base.join("hwmon");
    let h0 = hwmon.join("hwmon0");
    let h2 = hwmon.join("hwmon2");
    let h10 = hwmon.join("hwmon10");
    fs::create_dir_all(&h0).unwrap();
    fs::create_dir_all(&h2).unwrap();
    fs::create_dir_all(&h10).unwrap();
    fs::write(h0.join("name"), "acpitz\n").unwrap();
    fs::write(h0.join("temp1_input"), "27800\n").unwrap();
    fs::write(h10.join("name"), "coretemp\n").unwrap();
    fs::write(h10.join("temp1_input"), "75000\n").unwrap();
    fs::write(h2.join("name"), "k10temp\n").unwrap();
    fs::write(h2.join("temp1_label"), "Tctl\n").unwrap();
    fs::write(h2.join("temp1_input"), "72000\n").unwrap();
    fs::write(h2.join("temp2_label"), "Tdie\n").unwrap();
    fs::write(h2.join("temp2_input"), "62000\n").unwrap();
    assert_eq!(read_cpu_package_temp_hwmon_in(&hwmon), Some(62.0));

    // 2. RAPL discovery skips disabled, psys, and subzones, keeps package-0.
    // Windows NTFS forbids `:` in folder names, so Linux CI exercises real colon-delimited names.
    let rapl_root = base.join("intel-rapl");
    #[cfg(unix)]
    let (pkg0, sub_core, psys, disabled) = (
        rapl_root.join("intel-rapl:0"),
        rapl_root.join("intel-rapl:0:0"),
        rapl_root.join("intel-rapl:1"),
        rapl_root.join("intel-rapl:2"),
    );
    #[cfg(not(unix))]
    let (pkg0, sub_core, psys, disabled) = (
        rapl_root.join("intel-rapl-0"),
        rapl_root.join("intel-rapl-0-0"),
        rapl_root.join("intel-rapl-1"),
        rapl_root.join("intel-rapl-2"),
    );
    for d in [&pkg0, &sub_core, &psys, &disabled] {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join("energy_uj"), "1000000\n").unwrap();
        fs::write(d.join("max_energy_range_uj"), "1000000000\n").unwrap();
    }
    fs::write(pkg0.join("name"), "package-0\n").unwrap();
    fs::write(pkg0.join("enabled"), "1\n").unwrap();
    fs::write(sub_core.join("name"), "core\n").unwrap();
    fs::write(psys.join("name"), "psys\n").unwrap();
    fs::write(disabled.join("name"), "package-1\n").unwrap();
    fs::write(disabled.join("enabled"), "0\n").unwrap();

    let found = discover_rapl_domains_in(&[rapl_root.as_path()]);
    assert_eq!(found.len(), 1);
    assert!(found[0].energy_path.starts_with(&pkg0));

    // 3. Multi-socket atomic baseline: if socket 1 fails to read, must NOT return partial watts
    // and must NOT advance socket 0's `prev` baseline out of sync with socket 1.
    let s0 = base.join("sock0");
    let s1 = base.join("sock1");
    fs::create_dir_all(&s0).unwrap();
    fs::create_dir_all(&s1).unwrap();
    fs::write(s0.join("energy_uj"), "50000000\n").unwrap();
    fs::write(s0.join("max_energy_range_uj"), "10000000000\n").unwrap();
    let now_mono = Instant::now();
    let mut domains = vec![
        RaplDomainState {
            energy_path: s0.join("energy_uj"),
            max_range_path: s0.join("max_energy_range_uj"),
            max_range_uj: Some(10_000_000_000),
            prev: Some((0, now_mono - Duration::from_secs(1), Some(100.0))),
        },
        RaplDomainState {
            energy_path: s1.join("energy_uj"), // missing -> partial failure
            max_range_path: s1.join("max_energy_range_uj"),
            max_range_uj: Some(10_000_000_000),
            prev: Some((0, now_mono - Duration::from_secs(1), Some(100.0))),
        },
    ];
    assert_eq!(
        sample_rapl_watts_with_clock(&mut domains, now_mono, Some(101.0)).watts,
        None
    );
    assert_eq!(domains[0].prev.unwrap().0, 0);

    // 4. Tiny delta rounding to 0.00 must return None (never Some(0.0)).
    fs::write(s0.join("energy_uj"), "1000\n").unwrap();
    let mut single = vec![RaplDomainState {
        energy_path: s0.join("energy_uj"),
        max_range_path: s0.join("max_energy_range_uj"),
        max_range_uj: Some(10_000_000_000),
        prev: Some((0, now_mono - Duration::from_secs(1), Some(100.0))),
    }];
    assert_eq!(
        sample_rapl_watts_with_clock(&mut single, now_mono, Some(101.0)).watts,
        None
    );

    // 5. Short S3 suspend (CLOCK_BOOTTIME jumped 3s ahead of CLOCK_MONOTONIC) invalidates baseline.
    fs::write(s0.join("energy_uj"), "50000000\n").unwrap();
    let mut suspended = vec![RaplDomainState {
        energy_path: s0.join("energy_uj"),
        max_range_path: s0.join("max_energy_range_uj"),
        max_range_uj: Some(10_000_000_000),
        prev: Some((0, now_mono - Duration::from_secs(1), Some(100.0))),
    }];
    assert_eq!(
        sample_rapl_watts_with_clock(&mut suspended, now_mono, Some(104.0)).watts,
        None
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn breaker_open_does_not_inflate_latency_and_preserves_initialization_failed() {
    struct InitFailCpu;
    impl CpuProvider for InitFailCpu {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            Err(ChlError::InitializationFailed("dxgi missing".to_owned()))
        }
    }
    struct DefaultMem;
    impl MemoryProvider for DefaultMem {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            Ok(MemorySnapshot::default())
        }
    }

    let mut monitor = HardwareMonitor::with_providers(
        MonitorConfig::new()
            .with_category_cache_ttl(Some(Duration::from_secs(30)))
            .with_provider_failure_backoff(Some(Duration::from_secs(30))),
        ProviderSet {
            cpu: Box::new(InitFailCpu),
            memory: Box::new(DefaultMem),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");

    let snap = monitor.cpu();
    assert!(matches!(
        snap.sensors[0].status,
        ReadingStatus::InitializationFailed(ref msg) if msg.contains("dxgi missing")
    ));

    // Expire category cache by clearing caches (preserves breaker state).
    let mut m_no_ttl = HardwareMonitor::with_providers(
        MonitorConfig::new()
            .with_category_cache_ttl(None)
            .with_provider_failure_backoff(Some(Duration::from_secs(30))),
        ProviderSet {
            cpu: Box::new(InitFailCpu),
            memory: Box::new(DefaultMem),
            gpu: Box::new(MockGpuProvider),
            storage: Box::new(MockStorageProvider),
            network: Box::new(MockNetworkProvider),
            system: Box::new(MockSystemProvider),
            thermal: Box::new(MockThermalProvider),
        },
    )
    .expect("valid providers");
    // 3 failures trip breaker; 4th call hits BreakerOpen and must NOT record a 4th miss/error.
    for _ in 0..4 {
        let _ = m_no_ttl.cpu();
    }
    assert_eq!(m_no_ttl.metrics().cpu.cache_misses, 3);
    assert_eq!(m_no_ttl.metrics().cpu.errors, 3);
}

#[test]
fn linux_dual_battery_and_missing_uptime_never_fabricates_zero() {
    use std::fs;
    use std::time::SystemTime;

    use crate::providers::linux::system::{read_linux_battery_in, read_uptime_from};

    let base = std::env::temp_dir().join(format!(
        "chl_sys_test_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&base);
    let ac = base.join("AC");
    let bat0 = base.join("BAT0");
    let bat1 = base.join("BAT1");
    let mouse = base.join("hidpp_battery_0");
    fs::create_dir_all(&ac).unwrap();
    fs::create_dir_all(&bat0).unwrap();
    fs::create_dir_all(&bat1).unwrap();
    fs::create_dir_all(&mouse).unwrap();

    fs::write(ac.join("type"), "Mains\n").unwrap();
    fs::write(ac.join("online"), "1\n").unwrap();
    // Weighted dual battery: 20 Wh @ 80% (16 Wh) + 80 Wh @ 40% (32 Wh) = 48 / 100 = 48% (not 60%).
    fs::write(bat0.join("type"), "Battery\n").unwrap();
    fs::write(bat0.join("capacity"), "80\n").unwrap();
    fs::write(bat0.join("energy_full"), "20000000\n").unwrap();
    fs::write(bat0.join("energy_now"), "16000000\n").unwrap();
    fs::write(bat0.join("status"), "Discharging\n").unwrap();
    fs::write(bat1.join("type"), "Battery\n").unwrap();
    fs::write(bat1.join("capacity"), "40\n").unwrap();
    fs::write(bat1.join("energy_full"), "80000000\n").unwrap();
    fs::write(bat1.join("energy_now"), "32000000\n").unwrap();
    fs::write(bat1.join("status"), "Charging\n").unwrap();
    // Peripheral battery (`scope = Device`) must be ignored completely.
    fs::write(mouse.join("type"), "Battery\n").unwrap();
    fs::write(mouse.join("scope"), "Device\n").unwrap();
    fs::write(mouse.join("capacity"), "5\n").unwrap();
    fs::write(mouse.join("status"), "Discharging\n").unwrap();

    let info = read_linux_battery_in(&base);
    assert_eq!(info.has_battery, Some(true));
    assert_eq!(info.ac_online, Some(true));
    assert_eq!(info.charge_percent, Some(48));
    assert!(info.is_charging());

    // Desktop with only a peripheral battery must report `has_battery: false`.
    let desk = base.join("desk");
    let desk_mouse = desk.join("hidpp_battery_0");
    fs::create_dir_all(&desk_mouse).unwrap();
    fs::write(desk_mouse.join("type"), "Battery\n").unwrap();
    fs::write(desk_mouse.join("scope"), "Device\n").unwrap();
    fs::write(desk_mouse.join("capacity"), "50\n").unwrap();
    assert_eq!(read_linux_battery_in(&desk).has_battery, Some(false));

    // Cross-platform uptime helper test (zero unused imports on Linux or Windows).
    assert_eq!(read_uptime_from(&base.join("missing_uptime")), None);
    let uptime_file = base.join("uptime");
    fs::write(&uptime_file, "12345.67 98765.43\n").unwrap();
    assert_eq!(read_uptime_from(&uptime_file), Some(12345));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn unescape_proc_mount_path_decodes_octal_escapes() {
    use crate::providers::linux::storage::unescape_proc_mount_path;

    assert_eq!(
        unescape_proc_mount_path("/mnt/my\\040drive"),
        "/mnt/my drive"
    );
    assert_eq!(unescape_proc_mount_path("/mnt/a\\011b"), "/mnt/a\tb");
    assert_eq!(unescape_proc_mount_path("/mnt/a\\134b"), "/mnt/a\\b");
    assert_eq!(unescape_proc_mount_path("/"), "/");
    assert_eq!(unescape_proc_mount_path("/home/user"), "/home/user");
}

#[cfg(windows)]
#[test]
fn ambiguous_identical_physical_gpus_do_not_cross_assign_vendor_telemetry() {
    use crate::providers::windows::vendor::{VendorGpuTelemetry, match_vendor_telemetry_batch};

    let mut entry = VendorGpuTelemetry::empty(
        0x1002,
        Some(0x67DF),
        "RX 570".to_owned(),
        DataSource::AmdAdl,
    );
    entry.temperature_celsius = Some(62.0);
    entry.temperature_status = ReadingStatus::Ok;
    let mut entries = vec![entry];

    // Two identical physical GPUs sharing (0x1002, 0x67DF) must NOT receive ambiguous telemetry.
    let adapters = [
        (0x1002, 0x67DF, "Radeon RX 570", false, true),
        (0x1002, 0x67DF, "Radeon RX 570", false, true),
    ];
    let matched = match_vendor_telemetry_batch(&adapters, &mut entries);
    assert!(matched[0].is_none());
    assert!(matched[1].is_none());
    assert_eq!(entries.len(), 1);

    // One physical GPU (has_pdh=true) + one non-software virtual display clone (has_pdh=false)
    // sharing the same (vendor_id, device_id): physical GPU MUST match and clone stays None.
    let mut clone_entries = entries.clone();
    let phys_plus_clone = [
        (0x1002, 0x67DF, "Radeon RX 570", false, true),
        (0x1002, 0x67DF, "Virtual Display Clone", false, false),
    ];
    let matched_clone = match_vendor_telemetry_batch(&phys_plus_clone, &mut clone_entries);
    assert_eq!(
        matched_clone[0]
            .as_ref()
            .and_then(|v| v.temperature_celsius),
        Some(62.0)
    );
    assert!(matched_clone[1].is_none());

    // Two non-PDH non-software duplicates sharing (vendor_id, device_id) stay blocked.
    let mut dup_no_pdh_entries = entries.clone();
    let dup_no_pdh = [
        (0x1002, 0x67DF, "Radeon RX 570", false, false),
        (0x1002, 0x67DF, "Radeon RX 570", false, false),
    ];
    let matched_dup_no_pdh = match_vendor_telemetry_batch(&dup_no_pdh, &mut dup_no_pdh_entries);
    assert!(matched_dup_no_pdh[0].is_none());
    assert!(matched_dup_no_pdh[1].is_none());

    // One physical GPU + one software clone: physical GPU gets the telemetry.
    let single = [
        (0x1002, 0x67DF, "Radeon RX 570", false, true),
        (0x1002, 0x67DF, "Virtual Adapter", true, false),
    ];
    let matched_single = match_vendor_telemetry_batch(&single, &mut entries);
    assert_eq!(
        matched_single[0]
            .as_ref()
            .and_then(|v| v.temperature_celsius),
        Some(62.0)
    );
    assert!(matched_single[1].is_none());
}

#[test]
fn hardware_snapshot_partial_eq_ignores_queried_mask() {
    use crate::HardwareSnapshot;

    let mut a = HardwareSnapshot {
        freshness: DataFreshness::Fresh,
        queried_mask: crate::types::hardware::ALL_CATEGORIES_MASK,
        ..HardwareSnapshot::default()
    };
    let mut b = a.clone();
    // Simulate `serde` round-trip resetting `#[serde(skip)] queried_mask` to 0.
    b.queried_mask = 0;
    assert_eq!(a, b);

    a.freshness = DataFreshness::Cached;
    assert_ne!(a, b);
}

#[test]
fn linux_v080_storage_filtering_bus_sort_and_latency() {
    use crate::providers::linux::parsers::{
        compute_avg_latency_ms, natural_cmp, parse_proc_diskstats,
    };
    use crate::providers::linux::storage::{classify_linux_bus_type, filter_proc_mount_entries};

    let mounts = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0\n\
/dev/nvme0n1p2 /var/lib/bind ext4 rw,relatime 0 0\n\
/dev/loop0 /snap/core22/1 squashfs ro,nodev 0 0\n\
/dev/sda1 /mnt/my\\040disk ext4 rw 0 0\n\
tmpfs /run tmpfs rw 0 0\n";
    let filtered = filter_proc_mount_entries(mounts);
    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].1, "/");
    assert_eq!(filtered[1].1, "/mnt/my disk");

    let mut names = ["nvme10n1", "nvme2n1", "sda", "nvme0n1"];
    names.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(names, ["nvme0n1", "nvme2n1", "nvme10n1", "sda"]);

    assert_eq!(
        classify_linux_bus_type("nvme0n1", None, None),
        BusType::Nvme
    );
    assert_eq!(classify_linux_bus_type("mmcblk0", None, None), BusType::Mmc);
    assert_eq!(classify_linux_bus_type("vda", None, None), BusType::Virtio);
    assert_eq!(
        classify_linux_bus_type("sda", Some("sata"), None),
        BusType::Sata
    );
    assert_eq!(
        classify_linux_bus_type("sdb", None, Some("../../devices/pci0/usb1/host")),
        BusType::Usb
    );

    let s1 = "259 0 nvme0n1 100 0 1000 500 50 0 500 250 0 400 750";
    let s2 = "259 0 nvme0n1 110 0 1200 540 60 0 600 270 0 450 810";
    let p1 = &parse_proc_diskstats(s1)[0];
    let p2 = &parse_proc_diskstats(s2)[0];
    // (40 + 20) ms / (10 + 10) IOs = 3.0 ms
    assert_eq!(compute_avg_latency_ms(p1, p2), Some(3.0));
}

#[test]
fn linux_v080_dual_mains_usbc_pd_keeps_ac_online_true() {
    use crate::providers::linux::system::read_linux_battery_in;
    use std::fs;
    use std::time::SystemTime;

    let base = std::env::temp_dir().join(format!(
        "chl_v080_usbc_pd_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&base);
    let ac0 = base.join("AC");
    let usbc1 = base.join("ucsi-source-psy-USBC000-001");
    fs::create_dir_all(&ac0).unwrap();
    fs::create_dir_all(&usbc1).unwrap();
    fs::write(ac0.join("type"), "Mains\n").unwrap();
    fs::write(ac0.join("online"), "1\n").unwrap();
    fs::write(usbc1.join("type"), "Mains\n").unwrap();
    fs::write(usbc1.join("online"), "0\n").unwrap();

    let bat = read_linux_battery_in(&base);
    assert_eq!(bat.ac_online, Some(true));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn linux_v080_amdgpu_hwmon_bdf_and_fdinfo_parsers() {
    use crate::providers::linux::gpu::{parse_drm_fdinfo_vram, parse_pci_bdf_luid, read_gpu_hwmon};
    use std::fs;
    use std::time::SystemTime;

    let base = std::env::temp_dir().join(format!(
        "chl_v080_amdgpu_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&base);
    let hw = base.join("hwmon0");
    fs::create_dir_all(&hw).unwrap();
    fs::write(hw.join("temp1_input"), "48000\n").unwrap();
    fs::write(hw.join("temp2_input"), "61000\n").unwrap();
    fs::write(hw.join("temp3_input"), "54000\n").unwrap();
    fs::write(hw.join("fan1_input"), "1250\n").unwrap();
    fs::write(hw.join("pwm1"), "128\n").unwrap();
    fs::write(hw.join("pwm1_max"), "255\n").unwrap();
    fs::write(hw.join("power1_average"), "75500000\n").unwrap();
    fs::write(hw.join("freq1_input"), "1800000000\n").unwrap();
    fs::write(hw.join("freq2_input"), "1000000000\n").unwrap();

    let r = read_gpu_hwmon(&base);
    assert_eq!(r.temp_edge, Some(48.0));
    assert_eq!(r.temp_hotspot, Some(61.0));
    assert_eq!(r.temp_mem, Some(54.0));
    assert_eq!(r.fan_rpm, Some(1250));
    assert!(r.fan_percent.is_some_and(|p| (p - 50.196).abs() < 0.05));
    assert_eq!(r.power_w, Some(75.5));
    assert_eq!(r.core_clock_mhz, Some(1800));
    assert_eq!(r.mem_clock_mhz, Some(1000));
    let _ = fs::remove_dir_all(&base);

    let bdf = parse_pci_bdf_luid("../../../0000:03:00.0").expect("bdf");
    assert_eq!(bdf, 0x0003_0000);
    let bdf_fn1 = parse_pci_bdf_luid("0000:01:00.1").expect("bdf func 1");
    assert_eq!(bdf_fn1, 0x0001_0001);

    let fdinfo =
        "pos:\t0\ndrm-pdev:\t0000:03:00.0\ndrm-client-id:\t42\ndrm-memory-vram:\t512 MiB\n";
    let parsed = parse_drm_fdinfo_vram(fdinfo).expect("fdinfo");
    assert_eq!(parsed, (0x0003_0000, Some(42), 512 * 1024 * 1024));

    // Two dup()'ed FDs sharing client 42 must NOT double-count; client 43 adds separately.
    let aggregated = crate::providers::linux::gpu::aggregate_drm_fdinfo_vram([
        (100, 0x0003_0000, Some(42), 512),
        (100, 0x0003_0000, Some(42), 512),
        (100, 0x0003_0000, Some(43), 256),
        (200, 0x0003_0000, Some(7), 1024),
    ]);
    assert_eq!(aggregated.len(), 2);
    assert_eq!(aggregated[0].pid, 200);
    assert_eq!(aggregated[0].dedicated_vram_bytes, 1024);
    assert_eq!(aggregated[1].pid, 100);
    assert_eq!(aggregated[1].dedicated_vram_bytes, 768);
}

#[test]
fn linux_v080_memory_cache_and_network_classifiers() {
    use crate::providers::linux::network::classify_linux_interface_type;
    use crate::providers::linux::parsers::{
        parse_cache_size_bytes, parse_proc_file_nr, parse_proc_loadavg_threads,
    };

    assert_eq!(
        parse_proc_file_nr("4096\t0\t9223372036854775807\n"),
        Some(4096)
    );
    assert_eq!(
        parse_proc_loadavg_threads("0.25 0.18 0.10 2/741 12345\n"),
        Some(741)
    );
    assert_eq!(parse_cache_size_bytes("32K"), Some(32 * 1024));
    assert_eq!(parse_cache_size_bytes("18M"), Some(18 * 1024 * 1024));

    assert_eq!(
        classify_linux_interface_type(true, false, false, false, None, true),
        "Wi-Fi"
    );
    assert_eq!(
        classify_linux_interface_type(false, true, false, false, None, false),
        "Bridge"
    );
    assert_eq!(
        classify_linux_interface_type(false, false, true, false, None, false),
        "Bond"
    );
    assert_eq!(
        classify_linux_interface_type(false, false, false, false, Some(65534), false),
        "Tunnel"
    );
    assert_eq!(
        classify_linux_interface_type(false, false, false, true, None, false),
        "Tunnel"
    );
    assert_eq!(
        classify_linux_interface_type(false, false, false, false, Some(1), false),
        "Virtual"
    );
    assert_eq!(
        classify_linux_interface_type(false, false, false, false, Some(1), true),
        "Ethernet"
    );
}

#[test]
fn v090_beta2_enums_and_adapter_id_display() {
    use crate::{DriveType, NetworkInterfaceType};

    assert_eq!(AdapterId::WindowsLuid(0x1A).as_raw_u64(), Some(0x1A));
    assert_eq!(AdapterId::PciBdf(0x2B).as_raw_u64(), Some(0x2B));
    assert_eq!(AdapterId::InterfaceIndex(7).as_raw_u64(), Some(7));
    assert_eq!(AdapterId::LocalIndex(3).as_raw_u64(), Some(3));
    assert_eq!(AdapterId::Unknown.as_raw_u64(), None);

    assert_eq!(AdapterId::InterfaceIndex(7).to_string(), "ifindex:7");
    assert_eq!(BusType::Nvme, BusType::Nvme);
    assert_eq!(BusType::Virtio, BusType::Virtio);
    assert_eq!(BusType::Unknown, BusType::Unknown);
    assert_eq!(BusType::Nvme.to_string(), "NVMe");
    assert_eq!(DriveType::Fixed.to_string(), "Fixed");
    assert_eq!(NetworkInterfaceType::WiFi.to_string(), "Wi-Fi");
    assert_eq!(BatteryChargeState::Full.to_string(), "Full");
    assert_eq!(BatteryChargeState::NotCharging.to_string(), "Not Charging");
}

#[test]
fn v090_beta2_primary_adapter_prefers_dgpu_on_optimus() {
    use crate::GpuAdapterInfo;

    let igpu = GpuAdapterInfo {
        index: 0,
        name: "Intel UHD".to_owned(),
        vendor_id: Some(0x8086),
        device_id: Some(0x9A60),
        id: AdapterId::WindowsLuid(1),
        is_software: false,
        dedicated_vram_total_bytes: Some(128 * 1024 * 1024),
        ..GpuAdapterInfo::default()
    };
    let dgpu = GpuAdapterInfo {
        index: 1,
        name: "NVIDIA RTX 4070".to_owned(),
        vendor_id: Some(0x10DE),
        device_id: Some(0x2786),
        id: AdapterId::WindowsLuid(2),
        is_software: false,
        dedicated_vram_total_bytes: Some(12 * 1024 * 1024 * 1024),
        ..GpuAdapterInfo::default()
    };
    let warp = GpuAdapterInfo {
        index: 2,
        name: "Microsoft Basic Render Driver".to_owned(),
        is_software: true,
        dedicated_vram_total_bytes: Some(64 * 1024 * 1024 * 1024),
        ..GpuAdapterInfo::default()
    };
    let snap = crate::GpuSnapshot {
        adapters: vec![igpu, dgpu, warp],
        sensors: Vec::new(),
    };
    assert_eq!(snap.primary_adapter().map(|a| a.index), Some(1));
}

#[test]
fn v090_beta2_provider_set_builder_and_capabilities() {
    use crate::ProviderSet;

    struct C;
    impl CpuProvider for C {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            Ok(CpuSnapshot {
                total_utilization_percent: Some(25.0),
                ..CpuSnapshot::default()
            })
        }
    }
    struct M;
    impl MemoryProvider for M {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            Ok(MemorySnapshot::default())
        }
    }
    struct G;
    impl GpuProvider for G {
        fn read(&mut self) -> Result<crate::GpuSnapshot, ChlError> {
            Ok(crate::GpuSnapshot::default())
        }
    }
    struct S;
    impl StorageProvider for S {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            Ok(StorageSnapshot::default())
        }
    }
    struct N;
    impl NetworkProvider for N {
        fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
            Ok(NetworkSnapshot::default())
        }
    }
    struct Sys;
    impl SystemProvider for Sys {
        fn read(&mut self, _: bool) -> Result<SystemSnapshot, ChlError> {
            Ok(SystemSnapshot::default())
        }
        fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
            Ok(Vec::new())
        }
    }
    struct T;
    impl ThermalProvider for T {
        fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
            Ok(ThermalSnapshot::default())
        }
    }

    let missing = ProviderSet::builder().build();
    assert!(matches!(missing, Err(ChlError::InvalidConfig(_))));

    let set = ProviderSet::builder()
        .cpu(C)
        .memory(M)
        .gpu(G)
        .storage(S)
        .network(N)
        .system(Sys)
        .thermal(T)
        .build()
        .expect("builder should succeed when all 7 providers are set");

    let mon =
        HardwareMonitor::with_providers(MonitorConfig::default(), set).expect("valid providers");
    let caps = mon.capabilities();
    assert_eq!(caps.os, std::env::consts::OS);
    assert_eq!(caps.arch, std::env::consts::ARCH);
    assert_eq!(caps.pawnio_compiled, cfg!(feature = "experimental-pawnio"));
    assert_eq!(caps.prometheus_enabled, cfg!(feature = "prometheus"));
}

#[test]
fn v090_beta2_nvme_health_new_and_sensor_id_as_ref() {
    let h = NvmeHealthInfo::try_new(0, Some(38.0), 99, 10, 2, 0).expect("valid nvme health");
    assert_eq!(h.available_spare_percent, 99);
    assert_eq!(h.percentage_used, 2);

    let id = crate::SensorId::new("cpu.utilization.total");
    let s: &str = id.as_ref();
    assert_eq!(s, "cpu.utilization.total");
}

#[cfg(feature = "prometheus")]
#[test]
fn v090_beta2_to_prometheus_into_matches_to_prometheus() {
    let mut snap = crate::HardwareSnapshot::default();
    snap.cpu.total_utilization_percent = Some(33.5);
    snap.memory.total_physical_bytes = 16 * 1024 * 1024 * 1024;
    snap.memory.used_physical_bytes = 8 * 1024 * 1024 * 1024;
    snap.memory.utilization_percent = 50.0;

    let expected = snap.to_prometheus();
    let mut buf = String::new();
    snap.to_prometheus_into(&mut buf);
    assert_eq!(buf, expected);
}

#[test]
fn v090_beta2_shared_monitor_quick_summary_counts_fast_path_hits() {
    use crate::{ProviderSet, SharedMonitor};

    struct C;
    impl CpuProvider for C {
        fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
            Ok(CpuSnapshot {
                total_utilization_percent: Some(42.0),
                ..CpuSnapshot::default()
            })
        }
    }
    struct M;
    impl MemoryProvider for M {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            Ok(MemorySnapshot::default())
        }
    }
    struct G;
    impl GpuProvider for G {
        fn read(&mut self) -> Result<crate::GpuSnapshot, ChlError> {
            Ok(crate::GpuSnapshot::default())
        }
    }
    struct S;
    impl StorageProvider for S {
        fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
            Ok(StorageSnapshot::default())
        }
    }
    struct N;
    impl NetworkProvider for N {
        fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
            Ok(NetworkSnapshot::default())
        }
    }
    struct Sys;
    impl SystemProvider for Sys {
        fn read(&mut self, _: bool) -> Result<SystemSnapshot, ChlError> {
            Ok(SystemSnapshot::default())
        }
        fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
            Ok(Vec::new())
        }
    }
    struct T;
    impl ThermalProvider for T {
        fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
            Ok(ThermalSnapshot::default())
        }
    }

    let set = ProviderSet::builder()
        .cpu(C)
        .memory(M)
        .gpu(G)
        .storage(S)
        .network(N)
        .system(Sys)
        .thermal(T)
        .build()
        .expect("complete builder");
    let cfg = MonitorConfig::default()
        .with_min_refresh_interval(Some(std::time::Duration::from_secs(60)));
    let shared = SharedMonitor::with_providers(cfg, set).expect("valid providers");
    let _ = shared.quick_summary();
    let _ = shared.quick_summary();
    assert_eq!(shared.metrics().read_all.cache_hits, 0);
}

#[test]
fn v090_beta3_nvme_health_try_new_validates_inputs() {
    assert!(NvmeHealthInfo::try_new(0, Some(40.0), 100, 10, 5, 0).is_ok());
    assert!(NvmeHealthInfo::try_new(0, None, 0, 0, 255, 0).is_ok());
    assert!(NvmeHealthInfo::try_new(0, Some(40.0), 101, 10, 5, 0).is_err());
    assert!(NvmeHealthInfo::try_new(0, Some(40.0), 50, 101, 5, 0).is_err());
    assert!(NvmeHealthInfo::try_new(0, Some(f64::NAN), 50, 10, 5, 0).is_err());
    assert!(NvmeHealthInfo::try_new(0, Some(f64::INFINITY), 50, 10, 5, 0).is_err());
}

#[cfg(feature = "prometheus")]
#[test]
fn v090_beta3_quick_summary_to_prometheus_into_matches() {
    let summary = crate::QuickSummary {
        cpu_usage_percent: Some(12.5),
        gpu_power_watts: Some(145.0),
        measured_power_watts: Some(210.0),
        ..crate::QuickSummary::default()
    };
    let expected = summary.to_prometheus();
    let mut buf = String::new();
    summary.to_prometheus_into(&mut buf);
    assert_eq!(buf, expected);
}

#[test]
fn v090_beta3_sensor_id_borrow_str_lookup_in_hashmap() {
    use std::collections::HashMap;
    let mut map = HashMap::new();
    map.insert(crate::SensorId::new("cpu.utilization.total"), 42u32);
    assert_eq!(map.get("cpu.utilization.total"), Some(&42));
}

#[test]
fn v090_beta3_new_bus_and_interface_variants_and_capabilities_config() {
    use crate::{DriveType, NetworkInterfaceType};
    assert_eq!(BusType::Spaces.to_string(), "Spaces");
    assert_eq!(BusType::Ufs.to_string(), "UFS");
    assert_eq!(DriveType::RamDisk.to_string(), "RAM Disk");
    assert_eq!(NetworkInterfaceType::Ppp.to_string(), "PPP");
    assert_eq!(NetworkInterfaceType::Bond.to_string(), "Bond");

    struct DummyMem;
    impl MemoryProvider for DummyMem {
        fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
            Ok(MemorySnapshot::default())
        }
    }
    let cfg = MonitorConfig::default()
        .with_vendor_telemetry(false)
        .with_smart_probe(false);
    let set = crate::ProviderSet::builder()
        .cpu(OkCpuProvider)
        .memory(DummyMem)
        .gpu(MockGpuProvider)
        .storage(MockStorageProvider)
        .network(MockNetworkProvider)
        .system(MockSystemProvider)
        .thermal(MockThermalProvider)
        .build()
        .expect("valid provider set");
    let mon = HardwareMonitor::with_providers(cfg, set).expect("valid monitor");
    let caps = mon.capabilities();
    assert!(!caps.gpu_vendor_telemetry);
    assert!(!caps.nvme_smart_health);
}

#[test]
fn v090_beta3_linux_meminfo_omitted_swap_returns_none() {
    use crate::providers::linux::parsers::parse_proc_meminfo;
    let parsed = parse_proc_meminfo("MemTotal: 16384000 kB\nMemAvailable: 8192000 kB\n");
    assert_eq!(parsed.mem_total_bytes, 16_384_000 * 1024);
    assert_eq!(parsed.swap_total_bytes, None);
    assert_eq!(parsed.swap_free_bytes, None);
}
