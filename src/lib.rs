//! # CHL — Chromatic Hardware Library
//!
//! Pure-Rust, user-mode hardware monitoring library for Windows 10/11 and Linux created by Chromatic Studios.
//!
//! ## Design Principles
//! - **100% Pure Rust**: Uses documented OS user-mode interfaces (`windows` crate on Windows; `/proc`, `/sys`, `hwmon`, `DRM`, and `libc` on Linux).
//! - **Pure user-mode by default (`default = []`)**: Zero custom drivers, kernel access, or external executables. *(An opt-in `experimental-pawnio` feature exists solely for users who separately install the signed PawnIO driver for CPU MSR telemetry).*
//! - **No fabricated metrics**: Unavailable or unsupported sensors report `value: None` with an explicit
//!   [`ReadingStatus`].
//! - **Partial failure isolation**: A failure in one sensor or provider never blocks reading other hardware.
//!
//! ## Quick Start
//! ```no_run
//! use chromatic_hardware::HardwareMonitor;
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut monitor = HardwareMonitor::new()?;
//!     let snapshot = monitor.read_all()?;
//!
//!     for sensor in &snapshot.sensors {
//!         println!("[{}] {}: {:?} ({})", sensor.category, sensor.name, sensor.value, sensor.status);
//!     }
//!
//!     Ok(())
//! }
//! ```

pub mod config;
pub mod error;
pub mod history;
pub mod metrics;
pub mod monitor;
pub mod providers;
pub mod sensors;
pub mod types;

#[cfg(test)]
mod tests;

pub use config::{
    AlertThresholds, CategoryCacheTtls, MonitorConfig, MonitorState, ThermalSamplingMode,
};
pub use error::ChlError;
pub use history::{MetricHistory, RingBuffer};
pub use metrics::{MonitorMetrics, ProviderMetrics};
pub use monitor::{HardwareMonitor, SharedMonitor};
pub use providers::{
    CpuProvider, GpuProvider, MemoryProvider, NetworkProvider, ProviderSet, StorageProvider,
    SystemProvider, ThermalProvider,
};
pub use types::{
    AlertEvidence, AlertSeverity, Availability, BatteryInfo, CacheInfo, CacheType, CpuInfo,
    CpuSnapshot, DataFreshness, DataSource, DiskHealthInfo, GpuAdapterInfo, GpuEngineUtilization,
    GpuProcessMemory, GpuSnapshot, HardwareAlert, HardwareCategory, HardwareIdentity,
    HardwareSnapshot, LogicalVolumeInfo, MemorySnapshot, NetworkInterfaceInfo, NetworkSnapshot,
    NvmeHealthInfo, OsInfo, PhysicalDiskInfo, ProcessInfo, QuickSummary, ReadingStatus, SensorId,
    SensorReading, SensorUnit, SensorValue, StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};

/// Ergonomic 1-line import prelude for common CHL types.
///
/// # Example
/// ```no_run
/// use chromatic_hardware::prelude::*;
///
/// let mut mon = HardwareMonitor::new()?;
/// println!("Measured watts: {:?}", mon.measured_power_watts());
/// # Ok::<(), ChlError>(())
/// ```
pub mod prelude {
    pub use crate::config::{
        AlertThresholds, CategoryCacheTtls, MonitorConfig, MonitorState, ThermalSamplingMode,
    };
    pub use crate::error::ChlError;
    pub use crate::monitor::{HardwareMonitor, SharedMonitor};
    pub use crate::types::{
        DataFreshness, HardwareCategory, HardwareSnapshot, QuickSummary, ReadingStatus,
    };
}
