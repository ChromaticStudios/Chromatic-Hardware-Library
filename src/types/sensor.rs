//! Core sensor types and reading metadata.

use std::borrow::Cow;
use std::fmt;
use std::time::SystemTime;

/// Stable dot-separated identifier for a sensor (e.g., `cpu.utilization.total`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SensorId(Cow<'static, str>);

impl SensorId {
    /// Creates a new [`SensorId`] without allocating when given a `'static` string slice.
    #[must_use]
    pub fn new(id: impl Into<Cow<'static, str>>) -> Self {
        Self(id.into())
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl AsRef<str> for SensorId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::borrow::Borrow<str> for SensorId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for SensorId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&'static str> for SensorId {
    fn from(value: &'static str) -> Self {
        Self(Cow::Borrowed(value))
    }
}

impl From<String> for SensorId {
    fn from(value: String) -> Self {
        Self(Cow::Owned(value))
    }
}

impl From<Cow<'static, str>> for SensorId {
    fn from(value: Cow<'static, str>) -> Self {
        Self(value)
    }
}

/// Hardware domain a sensor belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HardwareCategory {
    Cpu,
    Memory,
    Gpu,
    Storage,
    Network,
    System,
    Thermal,
}

impl fmt::Display for HardwareCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Gpu => "GPU",
            Self::Storage => "Storage",
            Self::Network => "Network",
            Self::System => "System",
            Self::Thermal => "Thermal",
        };
        f.write_str(label)
    }
}

/// Physical or logical measurement unit for a sensor reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SensorUnit {
    Percent,
    Bytes,
    BytesPerSecond,
    BitsPerSecond,
    Megahertz,
    Celsius,
    Watts,
    Volts,
    Rpm,
    Seconds,
    Milliseconds,
    Iops,
    Count,
    Unitless,
}

impl fmt::Display for SensorUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let symbol = match self {
            Self::Percent => "%",
            Self::Bytes => "B",
            Self::BytesPerSecond => "B/s",
            Self::BitsPerSecond => "bps",
            Self::Megahertz => "MHz",
            Self::Celsius => "°C",
            Self::Watts => "W",
            Self::Volts => "V",
            Self::Rpm => "RPM",
            Self::Seconds => "s",
            Self::Milliseconds => "ms",
            Self::Iops => "IOPS",
            Self::Count => "count",
            Self::Unitless => "",
        };
        f.write_str(symbol)
    }
}

/// Strongly typed value carried by a successful [`SensorReading`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SensorValue {
    Float(f64),
    Unsigned(u64),
    Signed(i64),
    Text(String),
    Bool(bool),
}

impl SensorValue {
    /// Returns the value as `f64` if it is numeric (`Float`, `Unsigned`, or `Signed`).
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(v) => Some(*v),
            Self::Unsigned(v) => Some(*v as f64),
            Self::Signed(v) => Some(*v as f64),
            Self::Text(_) | Self::Bool(_) => None,
        }
    }

    /// Returns the value as `u64` if it is [`SensorValue::Unsigned`].
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Unsigned(v) => Some(*v),
            _ => None,
        }
    }
}

impl fmt::Display for SensorValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Float(v) => write!(f, "{v:.2}"),
            Self::Unsigned(v) => write!(f, "{v}"),
            Self::Signed(v) => write!(f, "{v}"),
            Self::Text(s) => f.write_str(s),
            Self::Bool(b) => write!(f, "{b}"),
        }
    }
}

/// Documented interface that supplied the sensor reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DataSource {
    Win32Api,
    Pdh,
    Dxgi,
    StorageIoctl,
    IpHelper,
    Smbios,
    Cpuid,
    WindowsRegistry,
    AmdAdl,
    NvidiaNvml,
    PawnIo,
    ProcFs,
    SysFs,
    Hwmon,
    Drm,
    Unknown,
}

impl fmt::Display for DataSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Win32Api => "Win32 API",
            Self::Pdh => "PDH",
            Self::Dxgi => "DXGI",
            Self::StorageIoctl => "Storage IOCTL",
            Self::IpHelper => "IP Helper API",
            Self::Smbios => "SMBIOS",
            Self::Cpuid => "CPUID",
            Self::WindowsRegistry => "Windows Registry",
            Self::AmdAdl => "AMD ADL",
            Self::NvidiaNvml => "NVIDIA NVML",
            Self::PawnIo => "PawnIO",
            Self::ProcFs => "/proc",
            Self::SysFs => "/sys",
            Self::Hwmon => "Linux hwmon",
            Self::Drm => "Linux DRM",
            Self::Unknown => "Unknown",
        };
        f.write_str(label)
    }
}

/// High-level availability classification of a sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Availability {
    /// Sensor is supported and produced a valid reading.
    Available,
    /// Sensor may exist or require a second sample/privilege, so no value is available now.
    Unavailable,
    /// Sensor is not supported by the current OS interface or Phase 1 feature set.
    Unsupported,
}

/// Freshness state of a returned snapshot so callers never mistake cached data for newly measured readings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DataFreshness {
    /// Newly measured from hardware/OS providers during this call.
    Fresh,
    /// Returned from a valid, non-expired cache (`min_refresh_interval` or `category_cache_ttl`).
    Cached,
    /// Returned from cache after a refresh failure or expiration fallback.
    Stale,
}

/// Exact outcome of attempting to read an individual sensor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ReadingStatus {
    /// Reading succeeded and `SensorReading::value` is `Some(...)`.
    Ok,
    /// Sensor has no value yet (e.g., first sample of a rate counter or no ACPI thermal zone exposed).
    Unavailable,
    /// Sensor is not exposed through documented user-mode APIs in the current phase.
    Unsupported,
    /// The OS denied access without elevated privileges or policy permissions.
    AccessDenied,
    /// The detected hardware or driver does not support this metric.
    HardwareNotSupported,
    /// Vendor or subsystem runtime library failed to initialize.
    InitializationFailed(String),
    /// Querying the underlying OS interface failed with an error.
    QueryFailed(String),
    /// Hardware controller or link reported a media/communication I/O fault (e.g., CRC/device I/O).
    IoFault(String),
}

impl ReadingStatus {
    /// Returns `true` when the reading succeeded.
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }

    /// Returns `true` when the reading represents an operational failure
    /// (`IoFault`, `QueryFailed`, or `InitializationFailed`), excluding expected
    /// unavailability/permission states (`Unavailable`, `Unsupported`, `AccessDenied`, `HardwareNotSupported`).
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(
            self,
            Self::IoFault(_) | Self::QueryFailed(_) | Self::InitializationFailed(_)
        )
    }
}

impl fmt::Display for ReadingStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ok => f.write_str("OK"),
            Self::Unavailable => f.write_str("Unavailable"),
            Self::Unsupported => f.write_str("Unsupported"),
            Self::AccessDenied => f.write_str("AccessDenied"),
            Self::HardwareNotSupported => f.write_str("HardwareNotSupported"),
            Self::InitializationFailed(msg) => write!(f, "InitializationFailed({msg})"),
            Self::QueryFailed(msg) => write!(f, "QueryFailed({msg})"),
            Self::IoFault(msg) => write!(f, "IoFault({msg})"),
        }
    }
}

/// A single self-describing hardware sensor reading.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SensorReading {
    /// Stable sensor identifier.
    pub id: SensorId,
    /// Human-readable sensor name.
    pub name: String,
    /// Hardware category.
    pub category: HardwareCategory,
    /// Reading value; always `None` when [`Self::status`] is not [`ReadingStatus::Ok`].
    pub value: Option<SensorValue>,
    /// Measurement unit.
    pub unit: SensorUnit,
    /// Underlying data source.
    pub source: DataSource,
    /// Availability state.
    pub availability: Availability,
    /// Timestamp when the reading was recorded.
    pub timestamp: SystemTime,
    /// Detailed status of the reading attempt.
    pub status: ReadingStatus,
}

impl Default for SensorReading {
    fn default() -> Self {
        Self {
            id: SensorId::new(""),
            name: String::new(),
            category: HardwareCategory::System,
            value: None,
            unit: SensorUnit::Unitless,
            source: DataSource::Unknown,
            availability: Availability::Unavailable,
            timestamp: SystemTime::UNIX_EPOCH,
            status: ReadingStatus::Unavailable,
        }
    }
}

impl SensorReading {
    /// Constructs a successful sensor reading.
    #[must_use]
    pub fn ok(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        value: SensorValue,
        unit: SensorUnit,
        source: DataSource,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: Some(value),
            unit,
            source,
            availability: Availability::Available,
            timestamp: SystemTime::now(),
            status: ReadingStatus::Ok,
        }
    }

    /// Constructs a reading whose value is currently unavailable (never fabricated).
    #[must_use]
    pub fn unavailable(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unavailable,
            timestamp: SystemTime::now(),
            status: ReadingStatus::Unavailable,
        }
    }

    /// Constructs a reading for a sensor not supported by documented user-mode APIs in Phase 1.
    #[must_use]
    pub fn unsupported(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unsupported,
            timestamp: SystemTime::now(),
            status: ReadingStatus::Unsupported,
        }
    }

    /// Constructs a reading that failed due to insufficient OS permissions.
    #[must_use]
    pub fn access_denied(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unavailable,
            timestamp: SystemTime::now(),
            status: ReadingStatus::AccessDenied,
        }
    }

    /// Constructs a reading for hardware/driver combinations that do not support the query.
    #[must_use]
    pub fn hardware_not_supported(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unsupported,
            timestamp: SystemTime::now(),
            status: ReadingStatus::HardwareNotSupported,
        }
    }

    /// Constructs a reading whose provider/runtime initialization failed.
    #[must_use]
    pub fn initialization_failed(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
        message: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unavailable,
            timestamp: SystemTime::now(),
            status: ReadingStatus::InitializationFailed(message.into()),
        }
    }

    /// Constructs a reading whose underlying OS query returned an unexpected failure.
    #[must_use]
    pub fn query_failed(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
        message: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unavailable,
            timestamp: SystemTime::now(),
            status: ReadingStatus::QueryFailed(message.into()),
        }
    }

    /// Constructs a reading whose hardware bus/controller reported a media or link I/O fault.
    #[must_use]
    pub fn io_fault(
        id: impl Into<SensorId>,
        name: impl Into<String>,
        category: HardwareCategory,
        unit: SensorUnit,
        source: DataSource,
        message: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            category,
            value: None,
            unit,
            source,
            availability: Availability::Unavailable,
            timestamp: SystemTime::now(),
            status: ReadingStatus::IoFault(message.into()),
        }
    }
}
