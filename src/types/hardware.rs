//! Strongly typed hardware snapshots returned by [`crate::HardwareMonitor`].

use std::fmt;
#[cfg(feature = "prometheus")]
use std::fmt::Write as _;
use std::time::SystemTime;

use super::sensor::{DataFreshness, HardwareCategory, ReadingStatus, SensorReading};

/// Platform-reported identifier for a GPU or network adapter.
///
/// Stability and persistence depend on the variant: [`Self::WindowsLuid`] is stable for the current
/// boot session, [`Self::PciBdf`] reflects PCI topology, and [`Self::InterfaceIndex`] /
/// [`Self::LocalIndex`] may change across adapter re-enumeration or reboot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AdapterId {
    /// Windows LUID (`DXGI` adapter LUID or `NET_LUID`) packed into `u64`.
    WindowsLuid(u64),
    /// PCI domain/bus/device/function packed into `u64`.
    PciBdf(u64),
    /// OS network interface index (`ifindex`).
    InterfaceIndex(u32),
    /// Zero-based local enumeration index when no persistent OS ID is exposed.
    LocalIndex(u32),
    /// Adapter identifier unavailable or unspecified.
    #[default]
    Unknown,
}

impl AdapterId {
    /// Returns the raw packed `u64` value if this variant carries a numeric identifier.
    ///
    /// Note: raw numeric values are **not** unique across distinct variants (e.g.
    /// `InterfaceIndex(1)` and `LocalIndex(1)` both return `Some(1)`). Prefer matching
    /// on the enum variant when identity matters.
    #[must_use]
    pub fn as_raw_u64(&self) -> Option<u64> {
        match *self {
            Self::WindowsLuid(v) | Self::PciBdf(v) => Some(v),
            Self::InterfaceIndex(v) | Self::LocalIndex(v) => Some(u64::from(v)),
            Self::Unknown => None,
        }
    }
}

impl fmt::Display for AdapterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::WindowsLuid(v) => write!(f, "luid:0x{v:016x}"),
            Self::PciBdf(v) => write!(f, "pci:0x{v:016x}"),
            Self::InterfaceIndex(v) => write!(f, "ifindex:{v}"),
            Self::LocalIndex(v) => write!(f, "idx:{v}"),
            Self::Unknown => f.write_str("unknown"),
        }
    }
}

/// Physical storage interconnect bus classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BusType {
    Nvme,
    Sata,
    Sas,
    Scsi,
    Usb,
    Sd,
    Mmc,
    Raid,
    Virtual,
    FileBackedVirtual,
    Spaces,
    Ufs,
    Virtio,
    Ata,
    #[default]
    Unknown,
}

impl fmt::Display for BusType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Nvme => "NVMe",
            Self::Sata => "SATA",
            Self::Sas => "SAS",
            Self::Scsi => "SCSI",
            Self::Usb => "USB",
            Self::Sd => "SD",
            Self::Mmc => "MMC",
            Self::Raid => "RAID",
            Self::Virtual => "Virtual",
            Self::FileBackedVirtual => "FileBackedVirtual",
            Self::Spaces => "Spaces",
            Self::Ufs => "UFS",
            Self::Virtio => "VirtIO",
            Self::Ata => "ATA",
            Self::Unknown => "Unknown",
        };
        f.write_str(label)
    }
}

/// Logical volume / drive classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DriveType {
    Fixed,
    Removable,
    Network,
    CdRom,
    RamDisk,
    #[default]
    Unknown,
}

impl fmt::Display for DriveType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Fixed => "Fixed",
            Self::Removable => "Removable",
            Self::Network => "Network",
            Self::CdRom => "CD-ROM",
            Self::RamDisk => "RAM Disk",
            Self::Unknown => "Unknown",
        };
        f.write_str(label)
    }
}

/// Network interface media/type classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NetworkInterfaceType {
    Ethernet,
    WiFi,
    Loopback,
    Tunnel,
    Bridge,
    Bond,
    Ppp,
    Virtual,
    Cellular,
    Bluetooth,
    #[default]
    Unknown,
}

impl fmt::Display for NetworkInterfaceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Ethernet => "Ethernet",
            Self::WiFi => "Wi-Fi",
            Self::Loopback => "Loopback",
            Self::Tunnel => "Tunnel",
            Self::Bridge => "Bridge",
            Self::Bond => "Bond",
            Self::Ppp => "PPP",
            Self::Virtual => "Virtual",
            Self::Cellular => "Cellular",
            Self::Bluetooth => "Bluetooth",
            Self::Unknown => "Unknown",
        };
        f.write_str(label)
    }
}

/// Battery charge state reported by the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BatteryChargeState {
    #[default]
    Unknown,
    Charging,
    Discharging,
    NotCharging,
    Full,
}

impl fmt::Display for BatteryChargeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Unknown => "Unknown",
            Self::Charging => "Charging",
            Self::Discharging => "Discharging",
            Self::NotCharging => "Not Charging",
            Self::Full => "Full",
        };
        f.write_str(label)
    }
}

/// Summary of platform and build-time telemetry capabilities exposed by a monitor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HardwareCapabilities {
    /// Target operating system (`std::env::consts::OS`).
    pub os: String,
    /// Target CPU architecture (`std::env::consts::ARCH`).
    pub arch: String,
    /// Whether native CPU package temperature reporting is supported on this build/OS.
    pub cpu_temperature: bool,
    /// Whether native CPU package power reporting (RAPL) is supported on this build/OS.
    pub cpu_power_watts: bool,
    /// Whether vendor GPU telemetry (NVML/ADL2/DRM hwmon) is supported on this build/OS.
    pub gpu_vendor_telemetry: bool,
    /// Whether per-process GPU VRAM enumeration is supported on this build/OS.
    pub gpu_process_memory: bool,
    /// Whether NVMe SMART / health log probing is supported on this build/OS.
    pub nvme_smart_health: bool,
    /// Whether battery telemetry is supported on this build/OS.
    pub battery_telemetry: bool,
    /// Whether the opt-in `experimental-pawnio` feature is compiled in.
    pub pawnio_compiled: bool,
    /// Whether the `prometheus` exporter feature is compiled in.
    pub prometheus_enabled: bool,
}

/// Type of processor cache reported by the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CacheType {
    Unified,
    Instruction,
    Data,
    Trace,
    #[default]
    Unknown,
}

/// CPU cache level metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CacheInfo {
    /// Cache level (1, 2, 3, etc.).
    pub level: u8,
    /// Cache size in bytes.
    pub size_bytes: u64,
    /// Cache kind.
    pub cache_type: CacheType,
    /// Number of instances at this level/type across the system.
    pub count: u32,
}

/// Static processor identification and topology metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CpuInfo {
    /// Processor brand string (e.g., `"12th Gen Intel(R) Core(TM) i5-12600KF"`).
    pub name: String,
    /// Processor vendor ID (e.g., `"GenuineIntel"`, `"AuthenticAMD"`).
    pub vendor: String,
    /// Total physical cores across all packages.
    pub physical_cores: u32,
    /// Total logical processors (hardware threads).
    pub logical_processors: u32,
    /// Physical processor packages (sockets).
    pub packages: u32,
    /// True if OS topology queries (`physical_cores`, `logical_processors`, `packages`) succeeded.
    ///
    /// When `false`, core/package counts could not be queried and must not be treated as measured.
    pub topology_available: bool,
    /// Aggregated cache hierarchy information.
    pub caches: Vec<CacheInfo>,
    /// Distinct core efficiency classes (useful on hybrid architectures such as P-core/E-core CPUs).
    pub efficiency_classes: Vec<u8>,
}

/// CPU telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CpuSnapshot {
    /// Static identification and topology.
    pub info: CpuInfo,
    /// Total CPU utilization percentage (`0.0..=100.0`), `None` on initial sample before delta.
    pub total_utilization_percent: Option<f64>,
    /// Per-logical-processor utilization percentages when available.
    pub per_core_utilization_percent: Vec<Option<f64>>,
    /// Current OS-reported CPU frequency in MHz (average across logical processors).
    ///
    /// Note: Windows `CallNtPowerInformation(ProcessorInformation)` often reports nominal/base
    /// frequency under hardware-managed P-states (HWP) rather than live per-core turbo clocks.
    pub current_frequency_mhz: Option<u32>,
    /// Nominal maximum frequency in MHz reported by OS power tables.
    pub max_frequency_mhz: Option<u32>,
    /// Per-logical-processor OS-reported frequency in MHz (`None` when unavailable for that core).
    pub per_core_frequency_mhz: Vec<Option<u32>>,
    /// CPU package temperature in Celsius (Linux `hwmon`, or Windows `experimental-pawnio` + PawnIO).
    pub package_temperature_celsius: Option<f64>,
    /// CPU package power draw in Watts (Linux `powercap` RAPL, or Windows `experimental-pawnio` + PawnIO).
    pub package_power_watts: Option<f64>,
    /// Individual sensor readings for this CPU snapshot.
    pub sensors: Vec<SensorReading>,
}

/// System physical and virtual memory snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MemorySnapshot {
    /// Total installed physical RAM in bytes.
    pub total_physical_bytes: u64,
    /// Available physical RAM in bytes.
    pub available_physical_bytes: u64,
    /// Used physical RAM in bytes (`total - available`).
    pub used_physical_bytes: u64,
    /// Physical RAM utilization percentage (`0.0..=100.0`).
    pub utilization_percent: f64,
    /// Total swap space in bytes (e.g., Linux `SwapTotal`), when reported separately by the OS.
    pub swap_total_bytes: Option<u64>,
    /// Available swap space in bytes (e.g., Linux `SwapFree`), when reported separately by the OS.
    pub swap_available_bytes: Option<u64>,
    /// Total virtual address space of the current process in bytes (e.g., Windows `ullTotalVirtual`), if available.
    pub process_virtual_total_bytes: Option<u64>,
    /// Available virtual address space of the current process in bytes (e.g., Windows `ullAvailVirtual`), if available.
    pub process_virtual_available_bytes: Option<u64>,
    /// System commit total in bytes (Windows `CommitTotal` / Linux `Committed_AS`), if available.
    pub commit_total_bytes: Option<u64>,
    /// System commit limit in bytes (Windows `CommitLimit` / Linux `CommitLimit`), if available.
    pub commit_limit_bytes: Option<u64>,
    /// Kernel paged pool size in bytes, if exposed by the OS.
    pub kernel_paged_bytes: Option<u64>,
    /// Kernel nonpaged pool / slab unreclaimable size in bytes, if exposed by the OS.
    pub kernel_nonpaged_bytes: Option<u64>,
    /// Total kernel memory in bytes, if exposed by the OS.
    pub kernel_total_bytes: Option<u64>,
    /// OS page/file cache size in bytes, if exposed by the OS.
    pub system_cache_bytes: Option<u64>,
    /// System-wide open handle count (`HandleCount`).
    pub handle_count: Option<u32>,
    /// System-wide active OS thread count (`ThreadCount`).
    pub thread_count: Option<u32>,
    /// Individual memory sensor readings.
    pub sensors: Vec<SensorReading>,
}

/// Per-engine utilization breakdown for a GPU adapter (e.g., `3D`, `Copy`, `VideoDecode`).
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GpuEngineUtilization {
    /// Engine name parsed from the OS counter instance (e.g., `"3D"`, `"Copy"`, `"VideoDecode"`).
    pub engine_name: String,
    /// Utilization percentage (`0.0..=100.0`).
    pub utilization_percent: f64,
}

/// Telemetry for a single detected GPU adapter.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GpuAdapterInfo {
    /// Zero-based adapter index within the snapshot.
    pub index: u32,
    /// Adapter description/name.
    pub name: String,
    /// PCI vendor ID, if reported (`None` on non-PCI SoC/ARM adapters).
    pub vendor_id: Option<u32>,
    /// PCI device ID, if reported (`None` on non-PCI SoC/ARM adapters).
    pub device_id: Option<u32>,
    /// Platform-reported adapter identifier; stability and persistence depend on the variant.
    pub id: AdapterId,
    /// True if the adapter is a software/virtual renderer.
    pub is_software: bool,
    /// Total dedicated video memory in bytes, if reported by the OS/driver.
    pub dedicated_vram_total_bytes: Option<u64>,
    /// Global dedicated video memory used across all processes in bytes, if available.
    pub dedicated_vram_used_bytes: Option<u64>,
    /// Total shared system GPU memory in bytes, if reported by the OS/driver.
    pub shared_memory_total_bytes: Option<u64>,
    /// Global shared system GPU memory used across all processes in bytes, if available.
    pub shared_memory_used_bytes: Option<u64>,
    /// Current-process dedicated video memory usage in bytes, if available.
    pub process_dedicated_vram_used_bytes: Option<u64>,
    /// Current-process shared system GPU memory usage in bytes, if available.
    pub process_shared_memory_used_bytes: Option<u64>,
    /// Aggregate adapter utilization percentage (max across active engines), if available.
    pub utilization_percent: Option<f64>,
    /// Per-engine utilization breakdown.
    pub engines: Vec<GpuEngineUtilization>,
    /// GPU core/edge temperature in Celsius (Phase 2 vendor telemetry).
    pub temperature_celsius: Option<f64>,
    /// GPU hotspot/junction temperature in Celsius when supported.
    pub hotspot_temperature_celsius: Option<f64>,
    /// GPU VRAM/memory temperature in Celsius when supported.
    pub memory_temperature_celsius: Option<f64>,
    /// GPU fan speed in RPM when supported.
    pub fan_speed_rpm: Option<u32>,
    /// GPU fan speed as a percentage (`0.0..=100.0`) when supported.
    pub fan_speed_percent: Option<f64>,
    /// Current GPU graphics/core clock in MHz when supported.
    pub core_clock_mhz: Option<u32>,
    /// Current GPU memory clock in MHz when supported.
    pub memory_clock_mhz: Option<u32>,
    /// Current GPU power draw in Watts when supported.
    pub power_watts: Option<f64>,
    /// PCI Subsystem Vendor/Device ID (`SubSysId`) when exposed by DXGI (helps distinguish board revisions).
    pub subsys_id: Option<u32>,
    /// Silicon stepping/revision identifier (`Revision`) when exposed by DXGI.
    pub revision: Option<u32>,
    /// VRAM memory type (e.g., `"GDDR5"`, `"GDDR6"`) when exposed by vendor telemetry.
    pub vram_type: Option<String>,
    /// VRAM memory bandwidth in MB/s when exposed by vendor telemetry.
    pub vram_bandwidth_mbps: Option<u64>,
}

/// GPU telemetry snapshot across all detected adapters.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GpuSnapshot {
    /// Detected GPU adapters.
    pub adapters: Vec<GpuAdapterInfo>,
    /// Individual GPU sensor readings.
    pub sensors: Vec<SensorReading>,
}

impl GpuSnapshot {
    /// Returns the primary physical GPU adapter, preferring discrete/high-VRAM physical GPUs
    /// over integrated GPUs on hybrid systems (e.g., Optimus), falling back to the first
    /// non-software adapter and then the first adapter overall.
    #[must_use]
    pub fn primary_adapter(&self) -> Option<&GpuAdapterInfo> {
        self.adapters
            .iter()
            .filter(|a| !a.is_software && a.dedicated_vram_total_bytes.unwrap_or(0) > 0)
            .max_by_key(|a| a.dedicated_vram_total_bytes.unwrap_or(0))
            .or_else(|| self.adapters.iter().find(|a| !a.is_software))
            .or_else(|| self.adapters.first())
    }

    /// Returns the primary GPU adapter's power draw in Watts, if available.
    #[must_use]
    pub fn power_watts(&self) -> Option<f64> {
        self.primary_adapter().and_then(|g| g.power_watts)
    }

    /// Sums available power draw in Watts across all physical (non-software) GPU adapters.
    ///
    /// Returns `None` if no physical adapter reported power (never fabricates `0.0`).
    #[must_use]
    pub fn total_power_watts(&self) -> Option<f64> {
        let mut total = 0.0;
        let mut any = false;
        for adapter in self.adapters.iter().filter(|a| !a.is_software) {
            if let Some(w) = adapter.power_watts {
                total += w;
                any = true;
            }
        }
        any.then_some(total)
    }

    /// Returns the primary GPU adapter's core/edge temperature in Celsius, if available.
    #[must_use]
    pub fn temperature_celsius(&self) -> Option<f64> {
        self.primary_adapter().and_then(|g| g.temperature_celsius)
    }

    /// Returns the primary GPU adapter's utilization percentage, if available.
    #[must_use]
    pub fn utilization_percent(&self) -> Option<f64> {
        self.primary_adapter().and_then(|g| g.utilization_percent)
    }
}

/// NVMe SMART / Health Log telemetry.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NvmeHealthInfo {
    /// Controller critical warning bitmask (`0` = healthy).
    pub critical_warning: u8,
    /// Composite NVMe controller temperature in Celsius.
    pub temperature_celsius: Option<f64>,
    /// Remaining normalized spare capacity percentage (`0..=100`).
    pub available_spare_percent: u8,
    /// Vendor-defined threshold below which available spare triggers a warning (`0..=100`).
    pub available_spare_threshold_percent: u8,
    /// Estimated percentage of NVM life used (`0..=255`, may exceed `100`).
    pub percentage_used: u8,
    /// Total unrecovered data integrity / media errors recorded by controller.
    pub media_errors: u128,
}

impl NvmeHealthInfo {
    /// Constructs a validated [`NvmeHealthInfo`] log record.
    ///
    /// Returns [`crate::error::ChlError::InvalidConfig`] if spare percentages exceed `100` or
    /// `temperature_celsius` is non-finite (`NaN`/`inf`).
    pub fn try_new(
        critical_warning: u8,
        temperature_celsius: Option<f64>,
        available_spare_percent: u8,
        available_spare_threshold_percent: u8,
        percentage_used: u8,
        media_errors: u128,
    ) -> Result<Self, crate::error::ChlError> {
        if available_spare_percent > 100 {
            return Err(crate::error::ChlError::InvalidConfig(format!(
                "available_spare_percent ({available_spare_percent}) exceeds 100"
            )));
        }
        if available_spare_threshold_percent > 100 {
            return Err(crate::error::ChlError::InvalidConfig(format!(
                "available_spare_threshold_percent ({available_spare_threshold_percent}) exceeds 100"
            )));
        }
        if let Some(temp) = temperature_celsius
            && !temp.is_finite()
        {
            return Err(crate::error::ChlError::InvalidConfig(
                "NVMe temperature_celsius must be finite".to_owned(),
            ));
        }
        Ok(Self {
            critical_warning,
            temperature_celsius,
            available_spare_percent,
            available_spare_threshold_percent,
            percentage_used,
            media_errors,
        })
    }
}

/// SMART failure-prediction and storage temperature summary for a physical disk.
///
/// Note: Queries Windows `IOCTL_STORAGE_PREDICT_FAILURE` (failure prediction flag only),
/// `StorageDeviceTemperatureProperty`, and (for NVMe drives) NVMe Health Log independently.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DiskHealthInfo {
    /// `Some(true)` if storage driver predicts imminent failure, `Some(false)` if no failure predicted,
    /// `None` if unsupported or inaccessible.
    pub predict_failure: Option<bool>,
    /// Drive temperature in Celsius if exposed via `StorageDeviceTemperatureProperty` or NVMe health log.
    pub temperature_celsius: Option<f64>,
    /// Detailed NVMe SMART/Health log when queried on an NVMe adapter.
    pub nvme_health: Option<NvmeHealthInfo>,
    /// Status of the SMART failure-prediction query (`IOCTL_STORAGE_PREDICT_FAILURE`).
    pub predict_failure_status: ReadingStatus,
    /// Status of the storage temperature query (`StorageDeviceTemperatureProperty` / NVMe log).
    pub temperature_status: ReadingStatus,
    /// Mirrors [`Self::predict_failure_status`] (never `Ok` unless `predict_failure` succeeded).
    pub status: ReadingStatus,
}

impl Default for DiskHealthInfo {
    fn default() -> Self {
        Self {
            predict_failure: None,
            temperature_celsius: None,
            nvme_health: None,
            predict_failure_status: ReadingStatus::Unavailable,
            temperature_status: ReadingStatus::Unavailable,
            status: ReadingStatus::Unavailable,
        }
    }
}

/// Physical storage device information.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PhysicalDiskInfo {
    /// Physical drive number (e.g., `0` for `\\.\PhysicalDrive0`).
    pub index: u32,
    /// OS device path.
    pub device_path: String,
    /// Model / product ID string.
    pub model: String,
    /// Vendor string, if reported.
    pub vendor: Option<String>,
    /// Serial number, if reported.
    pub serial: Option<String>,
    /// Firmware revision string, if reported.
    pub firmware: Option<String>,
    /// Storage bus interconnect classification.
    pub bus_type: BusType,
    /// Disk capacity in bytes, if accessible.
    pub capacity_bytes: Option<u64>,
    /// Live read throughput in bytes/sec (from PDH `\PhysicalDisk(*)\Disk Read Bytes/sec`).
    pub read_bytes_per_sec: Option<u64>,
    /// Live write throughput in bytes/sec (from PDH `\PhysicalDisk(*)\Disk Write Bytes/sec`).
    pub write_bytes_per_sec: Option<u64>,
    /// Live read operations per second (from PDH `\PhysicalDisk(*)\Disk Reads/sec`).
    pub read_iops: Option<f64>,
    /// Live write operations per second (from PDH `\PhysicalDisk(*)\Disk Writes/sec`).
    pub write_iops: Option<f64>,
    /// Average transfer latency in milliseconds (from PDH `\PhysicalDisk(*)\Avg. Disk sec/Transfer`).
    pub avg_latency_ms: Option<f64>,
    /// Current I/O request queue depth (from PDH `\PhysicalDisk(*)\Current Disk Queue Length`).
    pub queue_length: Option<f64>,
    /// Best-effort health and SMART probe results.
    pub health: DiskHealthInfo,
}

/// Logical mounted volume/partition information.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LogicalVolumeInfo {
    /// Mount point (e.g., `"C:\\"`).
    pub mount_point: String,
    /// Volume label.
    pub label: String,
    /// Filesystem name (e.g., `"NTFS"`, `"FAT32"`, `"exFAT"`).
    pub filesystem: String,
    /// Logical drive classification.
    pub drive_type: DriveType,
    /// Total volume capacity in bytes.
    pub total_bytes: u64,
    /// Free bytes available to the caller.
    pub free_bytes: u64,
    /// Used bytes (`total - free`).
    pub used_bytes: u64,
    /// Space utilization percentage (`0.0..=100.0`).
    pub utilization_percent: f64,
}

/// Storage telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StorageSnapshot {
    /// Physical disks discovered via documented storage interfaces.
    pub physical_disks: Vec<PhysicalDiskInfo>,
    /// Mounted logical volumes.
    pub volumes: Vec<LogicalVolumeInfo>,
    /// Individual storage sensor readings.
    pub sensors: Vec<SensorReading>,
}

/// Operating system identification.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OsInfo {
    /// Normalized OS product name (e.g., `"Windows 11 Pro"`).
    pub name: String,
    /// OS display version (e.g., `"24H2"`), if available.
    pub display_version: Option<String>,
    /// OS build number (e.g., `"26100"` or `"26100.2314"`).
    pub build: String,
    /// CPU architecture string (e.g., `"x86_64"`, `"aarch64"`).
    pub architecture: String,
    /// Machine hostname.
    pub hostname: String,
}

/// System hardware / firmware identity from SMBIOS.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HardwareIdentity {
    /// System manufacturer (SMBIOS Type 1), if exposed.
    pub system_manufacturer: Option<String>,
    /// System product/model name (SMBIOS Type 1), if exposed.
    pub system_product: Option<String>,
    /// Motherboard manufacturer (SMBIOS Type 2), if exposed.
    pub baseboard_manufacturer: Option<String>,
    /// Motherboard product name (SMBIOS Type 2), if exposed.
    pub baseboard_product: Option<String>,
    /// BIOS vendor (SMBIOS Type 0), if exposed.
    pub bios_vendor: Option<String>,
    /// BIOS version (SMBIOS Type 0), if exposed.
    pub bios_version: Option<String>,
}

/// Summary of an active OS process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ProcessInfo {
    /// Process identifier (PID).
    pub pid: u32,
    /// Parent process identifier.
    pub parent_pid: u32,
    /// Executable name.
    pub name: String,
    /// Thread count.
    pub thread_count: u32,
    /// Working set memory in bytes if accessible without elevation.
    pub memory_bytes: Option<u64>,
}

/// Per-process dedicated GPU memory usage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GpuProcessMemory {
    /// Process ID (`PID`).
    pub pid: u32,
    /// Platform-specific identifier of the GPU adapter.
    pub adapter_id: AdapterId,
    /// Dedicated GPU video memory used by this process in bytes.
    pub dedicated_vram_bytes: u64,
}

/// System battery and AC power summary.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BatteryInfo {
    /// `Some(true)` if a battery is installed, `Some(false)` if absent, `None` if unknown/query failed.
    pub has_battery: Option<bool>,
    /// `Some(true)` when connected to AC mains, `Some(false)` on battery, `None` if unknown.
    pub ac_online: Option<bool>,
    /// Battery charge percentage (`0..=100`), if present.
    pub charge_percent: Option<u8>,
    /// Current battery charge state.
    pub charge_state: BatteryChargeState,
    /// Estimated remaining battery runtime in seconds, if reported by the OS.
    pub remaining_seconds: Option<u32>,
}

impl BatteryInfo {
    /// Returns `true` when the battery is actively charging.
    #[must_use]
    pub fn is_charging(&self) -> bool {
        self.charge_state == BatteryChargeState::Charging
    }
}

/// General system snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SystemSnapshot {
    /// Operating system metadata.
    pub os: OsInfo,
    /// Firmware and board identification.
    pub hardware: HardwareIdentity,
    /// Seconds elapsed since last boot, if available.
    pub uptime_seconds: Option<u64>,
    /// Battery and AC power status.
    pub battery: BatteryInfo,
    /// Number of active processes, if enumerated.
    pub process_count: Option<u32>,
    /// Detailed process list when [`crate::MonitorConfig::include_processes`] is enabled.
    pub processes: Option<Vec<ProcessInfo>>,
    /// Individual system sensor readings.
    pub sensors: Vec<SensorReading>,
}

/// Active network interface metadata, byte/packet counters, and live throughput.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NetworkInterfaceInfo {
    /// Platform-reported interface identifier; stability and persistence depend on the variant.
    pub id: AdapterId,
    /// Friendly OS interface alias (e.g., `"Ethernet"`, `"Wi-Fi"`).
    pub alias: String,
    /// Hardware adapter description.
    pub description: String,
    /// Interface media/type classification.
    pub interface_type: NetworkInterfaceType,
    /// Whether the operational link state is Up.
    pub is_up: bool,
    /// True when backed by a physical hardware adapter (excludes virtual/software adapters).
    pub is_physical: bool,
    /// Negotiated transmit link speed in bits/sec, if reported.
    pub transmit_link_speed_bps: Option<u64>,
    /// Negotiated receive link speed in bits/sec, if reported.
    pub receive_link_speed_bps: Option<u64>,
    /// Cumulative received bytes.
    pub bytes_received: u64,
    /// Cumulative transmitted bytes.
    pub bytes_sent: u64,
    /// Cumulative received packets (unicast + non-unicast).
    pub packets_received: u64,
    /// Cumulative transmitted packets (unicast + non-unicast).
    pub packets_sent: u64,
    /// Cumulative receive error count.
    pub in_errors: u64,
    /// Cumulative transmit error count.
    pub out_errors: u64,
    /// Computed live download rate in bytes/sec (`None` on first sample).
    pub download_bytes_per_sec: Option<u64>,
    /// Computed live upload rate in bytes/sec (`None` on first sample).
    pub upload_bytes_per_sec: Option<u64>,
}

/// Network subsystem telemetry snapshot across active physical/virtual adapters.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NetworkSnapshot {
    /// Enumerated non-loopback network interfaces.
    pub interfaces: Vec<NetworkInterfaceInfo>,
    /// Aggregate live download throughput across interfaces in bytes/sec (`None` until delta exists).
    pub total_download_bytes_per_sec: Option<u64>,
    /// Aggregate live upload throughput across interfaces in bytes/sec (`None` until delta exists).
    pub total_upload_bytes_per_sec: Option<u64>,
    /// Individual network sensor readings.
    pub sensors: Vec<SensorReading>,
}

/// Severity level for automated diagnostic hardware/kernel alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

/// Confidence / evidence grade attached to a [`HardwareAlert`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AlertEvidence {
    /// Hardware/firmware explicitly reported a verified fault flag (e.g., SMART predict failure or NVMe CriticalWarning).
    Confirmed,
    /// Strong quantitative indicator (e.g., high Nonpaged Pool, elevated NVMe wear, or controller media errors).
    StrongIndicator,
    /// Indirect OS symptom (e.g., controller/device disappearance or I/O error status; cannot isolate physical cable vs controller).
    PossibleCause,
    /// Anomaly detected without sufficient telemetry to classify root cause.
    InsufficientEvidence,
}

/// Diagnostic hardware or system anomaly detected during polling (e.g., SMART failure, I/O fault, pool leak).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HardwareAlert {
    /// Alert severity.
    pub severity: AlertSeverity,
    /// Confidence grade backing this alert.
    pub evidence: AlertEvidence,
    /// Affected hardware domain.
    pub category: HardwareCategory,
    /// Associated sensor or device identifier.
    pub source_id: String,
    /// Human-readable diagnostic explanation.
    pub message: String,
}

impl Default for HardwareAlert {
    fn default() -> Self {
        Self {
            severity: AlertSeverity::Info,
            evidence: AlertEvidence::InsufficientEvidence,
            category: HardwareCategory::System,
            source_id: String::new(),
            message: String::new(),
        }
    }
}

/// Thermal telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ThermalSnapshot {
    /// Thermal readings (ACPI thermal zones when exposed, or explicit unavailability records).
    pub sensors: Vec<SensorReading>,
}

/// Complete snapshot across all hardware monitoring categories.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HardwareSnapshot {
    /// Snapshot capture timestamp.
    pub timestamp: SystemTime,
    /// Whether this snapshot is freshly measured, cached, or stale.
    pub freshness: DataFreshness,
    /// CPU telemetry.
    pub cpu: CpuSnapshot,
    /// Physical and virtual memory telemetry.
    pub memory: MemorySnapshot,
    /// GPU telemetry.
    pub gpu: GpuSnapshot,
    /// Storage device and volume telemetry.
    pub storage: StorageSnapshot,
    /// Network interface telemetry.
    pub network: NetworkSnapshot,
    /// System and OS telemetry.
    pub system: SystemSnapshot,
    /// Thermal telemetry.
    pub thermal: ThermalSnapshot,
    /// Automated diagnostic hardware/system alerts (e.g., Nonpaged Pool spikes, disk I/O or SMART faults).
    pub alerts: Vec<HardwareAlert>,
    /// Flattened list of all sensor readings across every category.
    pub sensors: Vec<SensorReading>,
    /// Bitmask of categories actually queried (`cpu=1<<0 .. thermal=1<<6`; `0` = unspecified).
    #[cfg_attr(feature = "serde", serde(skip))]
    #[cfg_attr(not(feature = "prometheus"), allow(dead_code))]
    pub(crate) queried_mask: u8,
}

pub(crate) const ALL_CATEGORIES_MASK: u8 = 0x7F;

impl PartialEq for HardwareSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.timestamp == other.timestamp
            && self.freshness == other.freshness
            && self.cpu == other.cpu
            && self.memory == other.memory
            && self.gpu == other.gpu
            && self.storage == other.storage
            && self.network == other.network
            && self.system == other.system
            && self.thermal == other.thermal
            && self.alerts == other.alerts
            && self.sensors == other.sensors
    }
}

impl Default for HardwareSnapshot {
    fn default() -> Self {
        Self {
            timestamp: SystemTime::UNIX_EPOCH,
            freshness: DataFreshness::Stale,
            cpu: CpuSnapshot::default(),
            memory: MemorySnapshot::default(),
            gpu: GpuSnapshot::default(),
            storage: StorageSnapshot::default(),
            network: NetworkSnapshot::default(),
            system: SystemSnapshot::default(),
            thermal: ThermalSnapshot::default(),
            alerts: Vec::new(),
            sensors: Vec::new(),
            queried_mask: 0,
        }
    }
}

/// Minimal flat summary tailored for lightweight overlays, status bars, and HUDs.
///
/// # Example
/// ```no_run
/// use chromatic_hardware::prelude::*;
///
/// let mut monitor = HardwareMonitor::new()?;
/// let summary = monitor.quick_summary();
/// println!("GPU W: {:?}", summary.gpu_power_watts);
/// # Ok::<(), ChlError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct QuickSummary {
    pub cpu_usage_percent: Option<f64>,
    pub cpu_temp_celsius: Option<f64>,
    pub cpu_power_watts: Option<f64>,
    pub memory_usage_percent: Option<f64>,
    pub memory_used_gib: Option<f64>,
    pub gpu_usage_percent: Option<f64>,
    pub gpu_temp_celsius: Option<f64>,
    pub gpu_power_watts: Option<f64>,
    pub measured_power_watts: Option<f64>,
}

impl QuickSummary {
    pub(crate) fn has_any_value(&self) -> bool {
        self.cpu_usage_percent.is_some()
            || self.cpu_temp_celsius.is_some()
            || self.cpu_power_watts.is_some()
            || self.memory_usage_percent.is_some()
            || self.memory_used_gib.is_some()
            || self.gpu_usage_percent.is_some()
            || self.gpu_temp_celsius.is_some()
            || self.gpu_power_watts.is_some()
            || self.measured_power_watts.is_some()
    }

    /// Formats available summary metrics in Prometheus text exposition format (`0.0.4`),
    /// appending into `out` so callers can reuse an existing buffer.
    ///
    /// Unavailable (`None`) metrics are omitted cleanly instead of emitting fabricated zeros.
    #[cfg(feature = "prometheus")]
    pub fn to_prometheus_into(&self, out: &mut String) {
        push_prom_opt(
            out,
            "chl_cpu_utilization_percent",
            "Total CPU utilization percentage.",
            self.cpu_usage_percent,
        );
        push_prom_opt(
            out,
            "chl_cpu_temperature_celsius",
            "CPU package temperature in Celsius.",
            self.cpu_temp_celsius,
        );
        push_prom_opt(
            out,
            "chl_cpu_power_watts",
            "CPU package power draw in Watts.",
            self.cpu_power_watts,
        );
        push_prom_opt(
            out,
            "chl_memory_utilization_percent",
            "Physical RAM utilization percentage.",
            self.memory_usage_percent,
        );
        push_prom_opt(
            out,
            "chl_memory_used_gib",
            "Used physical RAM in GiB.",
            self.memory_used_gib,
        );
        push_prom_opt(
            out,
            "chl_gpu_utilization_percent",
            "Primary physical GPU utilization percentage.",
            self.gpu_usage_percent,
        );
        push_prom_opt(
            out,
            "chl_gpu_temperature_celsius",
            "Primary physical GPU temperature in Celsius.",
            self.gpu_temp_celsius,
        );
        push_prom_opt(
            out,
            "chl_gpu_power_watts",
            "Primary physical GPU power draw in Watts.",
            self.gpu_power_watts,
        );
        push_prom_opt(
            out,
            "chl_measured_power_watts",
            "Combined directly measured CPU + GPU power draw in Watts.",
            self.measured_power_watts,
        );
    }

    /// Formats available summary metrics in Prometheus text exposition format (`0.0.4`).
    ///
    /// Unavailable (`None`) metrics are omitted cleanly instead of emitting fabricated zeros.
    #[cfg(feature = "prometheus")]
    #[must_use]
    pub fn to_prometheus(&self) -> String {
        let mut out = String::with_capacity(512);
        self.to_prometheus_into(&mut out);
        out
    }
}

fn snapshot_provider_status(sensors: &[SensorReading]) -> ReadingStatus {
    sensors
        .iter()
        .find(|s| s.id.as_str().ends_with(".provider.status") && !s.status.is_ok())
        .map_or(ReadingStatus::Ok, |s| s.status.clone())
}

macro_rules! impl_snapshot_status {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl $ty {
                /// Returns [`ReadingStatus::Ok`] when this subsystem queried cleanly, or the
                /// provider-level failure status (`AccessDenied`, `QueryFailed`, `IoFault`, etc.).
                #[must_use]
                pub fn provider_status(&self) -> ReadingStatus {
                    snapshot_provider_status(&self.sensors)
                }

                /// Returns `true` when no provider-level failure is recorded on this snapshot.
                #[must_use]
                pub fn is_ok(&self) -> bool {
                    self.provider_status().is_ok()
                }
            }
        )+
    };
}

impl_snapshot_status!(
    CpuSnapshot,
    MemorySnapshot,
    GpuSnapshot,
    StorageSnapshot,
    NetworkSnapshot,
    SystemSnapshot,
    ThermalSnapshot,
);

impl HardwareSnapshot {
    /// Looks up a sensor reading by its stable dot-separated identifier (e.g., `"cpu.utilization.total"`).
    ///
    /// Searches the flattened `sensors` list when populated, and falls back to scanning each
    /// typed category snapshot when `MonitorConfig::flatten_sensors` is `false`.
    #[must_use]
    pub fn sensor(&self, id: &str) -> Option<&SensorReading> {
        if !self.sensors.is_empty() {
            return self.sensors.iter().find(|s| s.id.as_str() == id);
        }
        [
            self.cpu.sensors.as_slice(),
            self.memory.sensors.as_slice(),
            self.gpu.sensors.as_slice(),
            self.storage.sensors.as_slice(),
            self.network.sensors.as_slice(),
            self.system.sensors.as_slice(),
            self.thermal.sensors.as_slice(),
        ]
        .into_iter()
        .flatten()
        .find(|s| s.id.as_str() == id)
    }

    /// Returns `true` when all seven subsystem providers responded without provider-level errors.
    #[must_use]
    pub fn providers_ok(&self) -> bool {
        self.cpu.is_ok()
            && self.memory.is_ok()
            && self.gpu.is_ok()
            && self.storage.is_ok()
            && self.network.is_ok()
            && self.system.is_ok()
            && self.thermal.is_ok()
    }

    /// Returns `true` if any individual sensor reported an operational error
    /// ([`ReadingStatus::is_error`]), regardless of `flatten_sensors`.
    #[must_use]
    pub fn has_sensor_errors(&self) -> bool {
        let any_err = |sensors: &[SensorReading]| sensors.iter().any(|s| s.status.is_error());
        any_err(&self.cpu.sensors)
            || any_err(&self.memory.sensors)
            || any_err(&self.gpu.sensors)
            || any_err(&self.storage.sensors)
            || any_err(&self.network.sensors)
            || any_err(&self.system.sensors)
            || any_err(&self.thermal.sensors)
    }

    /// Returns `true` if any hardware provider failed OR any individual sensor recorded an error.
    #[must_use]
    pub fn is_degraded(&self) -> bool {
        !self.providers_ok() || self.has_sensor_errors()
    }

    /// Returns total CPU utilization percentage (`0.0..=100.0`), if available.
    #[must_use]
    pub fn cpu_usage_percent(&self) -> Option<f64> {
        self.cpu.total_utilization_percent
    }

    /// Returns CPU package temperature in Celsius (Linux `hwmon`, or Windows `experimental-pawnio` + PawnIO), if available.
    #[must_use]
    pub fn cpu_temp_celsius(&self) -> Option<f64> {
        self.cpu.package_temperature_celsius
    }

    /// Returns CPU package power draw in Watts (Linux `powercap` RAPL, or Windows `experimental-pawnio` + PawnIO), if available.
    #[must_use]
    pub fn cpu_power_watts(&self) -> Option<f64> {
        self.cpu.package_power_watts
    }

    /// Returns physical RAM utilization percentage (`0.0..=100.0`), or `None` if memory telemetry failed.
    #[must_use]
    pub fn memory_usage_percent(&self) -> Option<f64> {
        (self.memory.is_ok() && self.memory.total_physical_bytes > 0)
            .then_some(self.memory.utilization_percent)
    }

    /// Returns used physical RAM in GiB (`1024^3` bytes), or `None` if memory telemetry failed.
    #[must_use]
    pub fn memory_used_gib(&self) -> Option<f64> {
        (self.memory.is_ok() && self.memory.total_physical_bytes > 0)
            .then_some(self.memory.used_physical_bytes as f64 / 1_073_741_824.0)
    }

    /// Returns total physical RAM in GiB (`1024^3` bytes), or `None` if memory telemetry failed.
    #[must_use]
    pub fn memory_total_gib(&self) -> Option<f64> {
        (self.memory.is_ok() && self.memory.total_physical_bytes > 0)
            .then_some(self.memory.total_physical_bytes as f64 / 1_073_741_824.0)
    }

    /// Returns the primary GPU adapter's core/edge temperature in Celsius, if available.
    #[must_use]
    pub fn gpu_temp_celsius(&self) -> Option<f64> {
        self.gpu.temperature_celsius()
    }

    /// Returns the primary GPU adapter's power draw in Watts, if available.
    #[must_use]
    pub fn gpu_power_watts(&self) -> Option<f64> {
        self.gpu.power_watts()
    }

    /// Sums available power draw in Watts across all physical GPU adapters.
    #[must_use]
    pub fn total_gpu_power_watts(&self) -> Option<f64> {
        self.gpu.total_power_watts()
    }

    /// Returns the primary GPU adapter's utilization percentage, if available.
    #[must_use]
    pub fn gpu_usage_percent(&self) -> Option<f64> {
        self.gpu.utilization_percent()
    }

    /// Sums currently available hardware power draw in Watts (`cpu_power_watts() + total_gpu_power_watts()`).
    ///
    /// Represents only directly measured CPU/GPU component power (excludes motherboard, drives, fans,
    /// and PSU efficiency losses), and returns `None` when neither subsystem reports power.
    #[must_use]
    pub fn measured_power_watts(&self) -> Option<f64> {
        sum_opt_watts(self.cpu_power_watts(), self.total_gpu_power_watts())
    }

    /// Returns battery charge percentage (`0..=100`), if a battery is present.
    #[must_use]
    pub fn battery_percent(&self) -> Option<u8> {
        self.system.battery.charge_percent
    }

    /// Returns aggregate network download throughput in decimal Mbps (`bytes/s * 8 / 1e6`), if available.
    #[must_use]
    pub fn download_mbps(&self) -> Option<f64> {
        self.network
            .total_download_bytes_per_sec
            .map(|b| (b as f64 * 8.0) / 1_000_000.0)
    }

    /// Returns aggregate network upload throughput in decimal Mbps (`bytes/s * 8 / 1e6`), if available.
    #[must_use]
    pub fn upload_mbps(&self) -> Option<f64> {
        self.network
            .total_upload_bytes_per_sec
            .map(|b| (b as f64 * 8.0) / 1_000_000.0)
    }

    /// Builds a flat [`QuickSummary`] from this snapshot with zero additional OS queries.
    #[must_use]
    pub fn quick_summary(&self) -> QuickSummary {
        QuickSummary {
            cpu_usage_percent: self.cpu_usage_percent(),
            cpu_temp_celsius: self.cpu_temp_celsius(),
            cpu_power_watts: self.cpu_power_watts(),
            memory_usage_percent: self.memory_usage_percent(),
            memory_used_gib: self.memory_used_gib(),
            gpu_usage_percent: self.gpu_usage_percent(),
            gpu_temp_celsius: self.gpu_temp_celsius(),
            gpu_power_watts: self.gpu_power_watts(),
            measured_power_watts: self.measured_power_watts(),
        }
    }

    /// Formats snapshot health, provider status, and available telemetry in Prometheus exposition
    /// format, appending into `out` so callers can reuse an existing buffer.
    ///
    /// Unavailable metrics are omitted instead of emitting fabricated zero values.
    #[cfg(feature = "prometheus")]
    pub fn to_prometheus_into(&self, out: &mut String) {
        let degraded = u8::from(self.is_degraded());
        let _ = writeln!(
            out,
            "# HELP chl_snapshot_degraded Whether any hardware provider failed or any sensor reported an operational error (1 = degraded, 0 = healthy).\n# TYPE chl_snapshot_degraded gauge\nchl_snapshot_degraded {degraded}"
        );
        let _ = writeln!(
            out,
            "# HELP chl_alerts_active Number of active hardware diagnostic alerts.\n# TYPE chl_alerts_active gauge\nchl_alerts_active {}",
            self.alerts.len()
        );
        let mask = self.queried_mask;
        let categories = [
            (0u8, "cpu", self.cpu.is_ok(), !self.cpu.sensors.is_empty()),
            (
                1u8,
                "memory",
                self.memory.is_ok(),
                !self.memory.sensors.is_empty(),
            ),
            (2u8, "gpu", self.gpu.is_ok(), !self.gpu.sensors.is_empty()),
            (
                3u8,
                "storage",
                self.storage.is_ok(),
                !self.storage.sensors.is_empty(),
            ),
            (
                4u8,
                "network",
                self.network.is_ok(),
                !self.network.sensors.is_empty(),
            ),
            (
                5u8,
                "system",
                self.system.is_ok(),
                !self.system.sensors.is_empty(),
            ),
            (
                6u8,
                "thermal",
                self.thermal.is_ok(),
                !self.thermal.sensors.is_empty(),
            ),
        ];
        let mut header_written = false;
        for (bit, cat, ok, has_sensors) in categories {
            let include = if mask != 0 {
                (mask & (1 << bit)) != 0
            } else {
                has_sensors
            };
            if include {
                if !header_written {
                    let _ = writeln!(
                        out,
                        "# HELP chl_provider_ok Per-category provider health status (1 = ok, 0 = failed).\n# TYPE chl_provider_ok gauge"
                    );
                    header_written = true;
                }
                let _ = writeln!(
                    out,
                    "chl_provider_ok{{category=\"{cat}\"}} {}",
                    u8::from(ok)
                );
            }
        }

        push_prom_opt(
            out,
            "chl_cpu_utilization_percent",
            "Total CPU utilization percentage.",
            self.cpu_usage_percent(),
        );
        push_prom_opt(
            out,
            "chl_cpu_temperature_celsius",
            "CPU package temperature in Celsius.",
            self.cpu_temp_celsius(),
        );
        push_prom_opt(
            out,
            "chl_cpu_power_watts",
            "CPU package power draw in Watts.",
            self.cpu_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_memory_utilization_percent",
            "Physical RAM utilization percentage.",
            self.memory_usage_percent(),
        );
        if self.memory.is_ok() && self.memory.total_physical_bytes > 0 {
            push_prom_opt(
                out,
                "chl_memory_used_bytes",
                "Used physical RAM in bytes.",
                Some(self.memory.used_physical_bytes as f64),
            );
            push_prom_opt(
                out,
                "chl_memory_total_bytes",
                "Total installed physical RAM in bytes.",
                Some(self.memory.total_physical_bytes as f64),
            );
        }
        push_prom_opt(
            out,
            "chl_memory_kernel_nonpaged_bytes",
            "Kernel nonpaged pool size in bytes.",
            self.memory.kernel_nonpaged_bytes.map(|v| v as f64),
        );
        push_prom_opt(
            out,
            "chl_gpu_utilization_percent",
            "Primary physical GPU utilization percentage.",
            self.gpu_usage_percent(),
        );
        push_prom_opt(
            out,
            "chl_gpu_temperature_celsius",
            "Primary physical GPU temperature in Celsius.",
            self.gpu_temp_celsius(),
        );
        push_prom_opt(
            out,
            "chl_gpu_power_watts",
            "Primary physical GPU power draw in Watts.",
            self.gpu_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_gpu_total_power_watts",
            "Combined power draw across physical GPUs in Watts.",
            self.total_gpu_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_measured_power_watts",
            "Combined directly measured CPU + GPU power draw in Watts.",
            self.measured_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_network_download_bytes_per_sec",
            "Aggregate network download throughput in bytes/sec.",
            self.network.total_download_bytes_per_sec.map(|v| v as f64),
        );
        push_prom_opt(
            out,
            "chl_network_upload_bytes_per_sec",
            "Aggregate network upload throughput in bytes/sec.",
            self.network.total_upload_bytes_per_sec.map(|v| v as f64),
        );
    }

    /// Formats snapshot health, provider status, and available telemetry in Prometheus exposition format.
    ///
    /// Unavailable metrics are omitted instead of emitting fabricated zero values.
    #[cfg(feature = "prometheus")]
    #[must_use]
    pub fn to_prometheus(&self) -> String {
        let mut out = String::with_capacity(1024);
        self.to_prometheus_into(&mut out);
        out
    }
}

#[cfg(feature = "prometheus")]
fn push_prom_opt(out: &mut String, metric: &str, help: &str, val: Option<f64>) {
    if let Some(v) = val
        && v.is_finite()
    {
        let _ = writeln!(
            out,
            "# HELP {metric} {help}\n# TYPE {metric} gauge\n{metric} {v}"
        );
    }
}

#[must_use]
pub(crate) fn sum_opt_watts(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}
