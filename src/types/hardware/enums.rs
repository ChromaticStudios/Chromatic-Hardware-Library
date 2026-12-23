//! Strongly typed, `#[non_exhaustive]` classification and alert enums.

use std::fmt;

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

/// Severity level for automated diagnostic hardware/kernel alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

/// Confidence / evidence grade attached to a [`super::HardwareAlert`].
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

/// Hardware-reported clock/power throttling reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ThrottleReason {
    /// Thermal throttling (software or hardware temperature limit).
    Thermal,
    /// Generic hardware slowdown (`nvmlClocksThrottleReasonHwSlowdown`, may accompany thermal or power brake).
    HardwareSlowdown,
    /// Dedicated hardware power-cap flag (distinct from generic [`Self::HardwareSlowdown`]).
    PowerCap,
    /// Current / power brake limit.
    CurrentLimit,
    /// Software power cap.
    SoftwarePowerCap,
    /// Low-power / idle clocks.
    Idle,
    /// Unclassified throttling reason.
    #[default]
    Unknown,
}

impl fmt::Display for ThrottleReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Thermal => "Thermal",
            Self::HardwareSlowdown => "Hardware Slowdown",
            Self::PowerCap => "Power Cap",
            Self::CurrentLimit => "Current Limit",
            Self::SoftwarePowerCap => "Software Power Cap",
            Self::Idle => "Idle",
            Self::Unknown => "Unknown",
        };
        f.write_str(label)
    }
}

/// Shared NVML `nvmlDeviceGetCurrentClocksThrottleReasons` bitmask decoder for Windows and Linux.
#[cfg_attr(not(any(windows, target_os = "linux", test)), allow(dead_code))]
pub(crate) fn decode_nvml_throttle_reasons(bits: u64) -> Vec<ThrottleReason> {
    let mut out = Vec::new();
    if bits & 0x01 != 0 {
        out.push(ThrottleReason::Idle);
    }
    if bits & 0x04 != 0 {
        out.push(ThrottleReason::SoftwarePowerCap);
    }
    if bits & 0x08 != 0 {
        // `nvmlClocksThrottleReasonHwSlowdown` is a generic hardware slowdown flag that fires
        // alongside `HwThermalSlowdown` (0x40) or `HwPowerBrakeSlowdown` (0x80), NOT `PowerCap`.
        out.push(ThrottleReason::HardwareSlowdown);
    }
    if bits & (0x20 | 0x40) != 0 {
        out.push(ThrottleReason::Thermal);
    }
    if bits & 0x80 != 0 {
        out.push(ThrottleReason::CurrentLimit);
    }
    if bits != 0 && out.is_empty() {
        out.push(ThrottleReason::Unknown);
    }
    out
}

/// Memory technology classification from SMBIOS Type 17.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MemoryType {
    Ddr,
    Ddr2,
    Ddr3,
    Ddr4,
    Ddr5,
    Lpddr,
    Lpddr2,
    Lpddr3,
    Lpddr4,
    Lpddr5,
    #[default]
    Unknown,
}

impl fmt::Display for MemoryType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Ddr => "DDR",
            Self::Ddr2 => "DDR2",
            Self::Ddr3 => "DDR3",
            Self::Ddr4 => "DDR4",
            Self::Ddr5 => "DDR5",
            Self::Lpddr => "LPDDR",
            Self::Lpddr2 => "LPDDR2",
            Self::Lpddr3 => "LPDDR3",
            Self::Lpddr4 => "LPDDR4",
            Self::Lpddr5 => "LPDDR5",
            Self::Unknown => "Unknown",
        };
        f.write_str(label)
    }
}

/// Cooling device classification from SMBIOS Type 27.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CoolingDeviceType {
    Fan,
    CentrifugalBlower,
    ChipFan,
    CabinetFan,
    PowerSupplyFan,
    HeatPipe,
    IntegratedRefrigeration,
    ActiveCooling,
    PassiveCooling,
    #[default]
    Other,
}

impl fmt::Display for CoolingDeviceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Fan => "Fan",
            Self::CentrifugalBlower => "Centrifugal Blower",
            Self::ChipFan => "Chip Fan",
            Self::CabinetFan => "Cabinet Fan",
            Self::PowerSupplyFan => "Power Supply Fan",
            Self::HeatPipe => "Heat Pipe",
            Self::IntegratedRefrigeration => "Integrated Refrigeration",
            Self::ActiveCooling => "Active Cooling",
            Self::PassiveCooling => "Passive Cooling",
            Self::Other => "Other",
        };
        f.write_str(label)
    }
}
