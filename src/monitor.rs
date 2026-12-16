//! Core monitoring engine and snapshot orchestration.

use std::time::{Instant, SystemTime};

use crate::config::MonitorConfig;
use crate::error::ChlError;
use crate::providers::ProviderSet;
use crate::types::{
    CpuInfo, CpuSnapshot, DataSource, GpuSnapshot, HardwareCategory, HardwareIdentity,
    HardwareSnapshot, MemorySnapshot, OsInfo, ProcessInfo, SensorReading, SensorUnit,
    StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};

/// Main entry point for querying hardware telemetry in CHL.
///
/// # Example
/// ```no_run
/// use chromatic_hardware::HardwareMonitor;
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let mut monitor = HardwareMonitor::new()?;
///     let snapshot = monitor.read_all()?;
///     println!("RAM used: {} / {} bytes", snapshot.memory.used_physical_bytes, snapshot.memory.total_physical_bytes);
///     Ok(())
/// }
/// ```
pub struct HardwareMonitor {
    config: MonitorConfig,
    providers: ProviderSet,
    last_poll: Option<Instant>,
    cached_snapshot: Option<HardwareSnapshot>,
}

impl HardwareMonitor {
    /// Initializes a [`HardwareMonitor`] with [`MonitorConfig::default()`] and native OS providers.
    pub fn new() -> Result<Self, ChlError> {
        Self::with_config(MonitorConfig::default())
    }

    /// Initializes a [`HardwareMonitor`] with the given [`MonitorConfig`] and native OS providers.
    pub fn with_config(config: MonitorConfig) -> Result<Self, ChlError> {
        #[cfg(windows)]
        {
            let providers = crate::providers::windows::create_provider_set(&config)?;
            Ok(Self::with_providers(config, providers))
        }
        #[cfg(not(windows))]
        {
            let _ = config;
            Err(ChlError::UnsupportedPlatform)
        }
    }

    /// Creates a [`HardwareMonitor`] from an explicit [`ProviderSet`].
    ///
    /// Useful for dependency injection, custom providers, and deterministic unit tests.
    #[must_use]
    pub fn with_providers(config: MonitorConfig, providers: ProviderSet) -> Self {
        Self {
            config,
            providers,
            last_poll: None,
            cached_snapshot: None,
        }
    }

    /// Returns a reference to the active configuration.
    #[must_use]
    pub fn config(&self) -> &MonitorConfig {
        &self.config
    }

    /// Polls all hardware categories and returns a unified [`HardwareSnapshot`].
    ///
    /// If [`MonitorConfig::min_refresh_interval`] is set and has not yet elapsed since the
    /// previous `read_all()` call, the cached snapshot is returned without re-querying OS APIs.
    ///
    /// Individual provider errors are isolated into degraded snapshots with
    /// [`crate::ReadingStatus::QueryFailed`] / [`crate::ReadingStatus::AccessDenied`] readings
    /// so one failing subsystem never prevents other sensors from being read.
    pub fn read_all(&mut self) -> Result<HardwareSnapshot, ChlError> {
        if let (Some(min_interval), Some(last), Some(cached)) = (
            self.config.min_refresh_interval,
            self.last_poll,
            &self.cached_snapshot,
        ) && last.elapsed() < min_interval
        {
            return Ok(cached.clone());
        }

        let cpu = self.cpu();
        let memory = self.memory();
        let gpu = self.gpu();
        let storage = self.storage();
        let system = self.system();
        let thermal = self.thermal();

        let total_sensors = cpu.sensors.len()
            + memory.sensors.len()
            + gpu.sensors.len()
            + storage.sensors.len()
            + system.sensors.len()
            + thermal.sensors.len();
        let mut sensors = Vec::with_capacity(total_sensors);
        sensors.extend(cpu.sensors.iter().cloned());
        sensors.extend(memory.sensors.iter().cloned());
        sensors.extend(gpu.sensors.iter().cloned());
        sensors.extend(storage.sensors.iter().cloned());
        sensors.extend(system.sensors.iter().cloned());
        sensors.extend(thermal.sensors.iter().cloned());

        let snapshot = HardwareSnapshot {
            timestamp: SystemTime::now(),
            cpu,
            memory,
            gpu,
            storage,
            system,
            thermal,
            sensors,
        };

        self.last_poll = Some(Instant::now());
        self.cached_snapshot = Some(snapshot.clone());

        Ok(snapshot)
    }

    /// Queries only CPU identification, utilization, and frequency.
    pub fn cpu(&mut self) -> CpuSnapshot {
        match self.providers.cpu.read() {
            Ok(snapshot) => snapshot,
            Err(err) => CpuSnapshot {
                info: CpuInfo {
                    name: String::new(),
                    vendor: String::new(),
                    physical_cores: 0,
                    logical_processors: 0,
                    packages: 0,
                    caches: Vec::new(),
                    efficiency_classes: Vec::new(),
                },
                total_utilization_percent: None,
                per_core_utilization_percent: Vec::new(),
                current_frequency_mhz: None,
                max_frequency_mhz: None,
                per_core_frequency_mhz: Vec::new(),
                package_temperature_celsius: None,
                package_power_watts: None,
                sensors: vec![provider_error_reading(
                    "cpu.provider.status",
                    "CPU Provider",
                    HardwareCategory::Cpu,
                    &err,
                )],
            },
        }
    }

    /// Queries only physical and virtual memory metrics.
    pub fn memory(&mut self) -> MemorySnapshot {
        match self.providers.memory.read() {
            Ok(snapshot) => snapshot,
            Err(err) => MemorySnapshot {
                total_physical_bytes: 0,
                available_physical_bytes: 0,
                used_physical_bytes: 0,
                utilization_percent: 0.0,
                total_pagefile_bytes: 0,
                available_pagefile_bytes: 0,
                total_virtual_bytes: 0,
                available_virtual_bytes: 0,
                commit_total_bytes: None,
                commit_limit_bytes: None,
                sensors: vec![provider_error_reading(
                    "memory.provider.status",
                    "Memory Provider",
                    HardwareCategory::Memory,
                    &err,
                )],
            },
        }
    }

    /// Queries only GPU adapter information, memory usage, and engine utilization.
    pub fn gpu(&mut self) -> GpuSnapshot {
        match self.providers.gpu.read() {
            Ok(snapshot) => snapshot,
            Err(err) => GpuSnapshot {
                adapters: Vec::new(),
                sensors: vec![provider_error_reading(
                    "gpu.provider.status",
                    "GPU Provider",
                    HardwareCategory::Gpu,
                    &err,
                )],
            },
        }
    }

    /// Queries only physical disks, logical volumes, and accessible SMART probes.
    pub fn storage(&mut self) -> StorageSnapshot {
        match self.providers.storage.read() {
            Ok(snapshot) => snapshot,
            Err(err) => StorageSnapshot {
                physical_disks: Vec::new(),
                volumes: Vec::new(),
                sensors: vec![provider_error_reading(
                    "storage.provider.status",
                    "Storage Provider",
                    HardwareCategory::Storage,
                    &err,
                )],
            },
        }
    }

    /// Queries general system information, OS metadata, SMBIOS identity, and uptime.
    pub fn system(&mut self) -> SystemSnapshot {
        match self.providers.system.read(self.config.include_processes) {
            Ok(snapshot) => snapshot,
            Err(err) => SystemSnapshot {
                os: OsInfo {
                    name: String::new(),
                    display_version: None,
                    build: String::new(),
                    architecture: String::new(),
                    hostname: String::new(),
                },
                hardware: HardwareIdentity {
                    system_manufacturer: None,
                    system_product: None,
                    baseboard_manufacturer: None,
                    baseboard_product: None,
                    bios_vendor: None,
                    bios_version: None,
                },
                uptime_seconds: 0,
                process_count: None,
                processes: None,
                sensors: vec![provider_error_reading(
                    "system.provider.status",
                    "System Provider",
                    HardwareCategory::System,
                    &err,
                )],
            },
        }
    }

    /// Queries documented user-mode thermal interfaces (such as ACPI thermal zones).
    pub fn thermal(&mut self) -> ThermalSnapshot {
        match self.providers.thermal.read() {
            Ok(snapshot) => snapshot,
            Err(err) => ThermalSnapshot {
                sensors: vec![provider_error_reading(
                    "thermal.provider.status",
                    "Thermal Provider",
                    HardwareCategory::Thermal,
                    &err,
                )],
            },
        }
    }

    /// Enumerates active OS processes on demand.
    pub fn processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        self.providers.system.read_processes()
    }
}

fn provider_error_reading(
    id: &'static str,
    name: &'static str,
    category: HardwareCategory,
    err: &ChlError,
) -> SensorReading {
    match err {
        ChlError::AccessDenied(_) => {
            SensorReading::access_denied(id, name, category, SensorUnit::Unitless, DataSource::Unknown)
        }
        ChlError::UnsupportedPlatform => SensorReading::unsupported(
            id,
            name,
            category,
            SensorUnit::Unitless,
            DataSource::Unknown,
        ),
        other => SensorReading::query_failed(
            id,
            name,
            category,
            SensorUnit::Unitless,
            DataSource::Unknown,
            other.to_string(),
        ),
    }
}
