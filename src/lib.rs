//! # CHL — Chromatic Hardware Library
//!
//! Pure-Rust, user-mode hardware monitoring library for Windows 10/11 and Linux created by Chromatic Studios.
//!
//! ## Design Principles
//! - **100% Pure Rust**: Uses documented OS user-mode interfaces (`windows` crate on Windows; `/proc`, `/sys`, `hwmon`, `DRM`, and `libc` on Linux).
//! - **Pure user-mode by default (`default = ["prometheus"]`)**: Zero custom drivers, kernel access, or external executables. *(An opt-in `experimental-pawnio` feature exists solely for users who separately install the signed PawnIO driver for CPU MSR telemetry).*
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
pub mod easy;
pub mod error;
pub mod history;
pub mod metrics;
pub mod monitor;
pub mod providers;
pub mod sensors;
pub mod types;

#[cfg(test)]
mod tests;

pub use config::{AlertThresholds, CategoryCacheTtls, MonitorConfig, MonitorState};
pub use easy::{cpu, gpu, memory, network, quick, snapshot, storage, system, thermal, watch};
pub use error::ChlError;
pub use history::{MetricHistory, RingBuffer};
pub use metrics::{MonitorMetrics, ProviderMetrics};
pub use monitor::{HardwareMonitor, MonitorLoop, MonitorSubscription, SharedMonitor};
pub use providers::{
    CpuProvider, GpuProvider, MemoryProvider, NetworkProvider, ProviderSet, ProviderSetBuilder,
    StorageProvider, SystemProvider, ThermalProvider,
};
pub use types::{
    AdapterId, AlertEvidence, AlertSeverity, Availability, BatteryChargeState, BatteryInfo,
    BusType, CacheInfo, CacheType, ContainerLimits, CoolingDeviceInfo, CoolingDeviceType, CpuInfo,
    CpuSnapshot, DataFreshness, DataSource, DiskHealthInfo, DriveType, GpuAdapterInfo,
    GpuEngineUtilization, GpuProcessMemory, GpuSnapshot, HardwareAlert, HardwareCapabilities,
    HardwareCategory, HardwareIdentity, HardwareSnapshot, LogicalVolumeInfo, MemoryModuleInfo,
    MemorySnapshot, MemoryType, NetworkInterfaceInfo, NetworkInterfaceType, NetworkSnapshot,
    NvmeHealthInfo, OsInfo, PhysicalDiskInfo, PowerSupplyInfo, ProcessInfo, QuickSummary,
    ReadingStatus, SensorId, SensorReading, SensorUnit, SensorValue, StorageSnapshot,
    SystemSnapshot, ThermalSnapshot, ThrottleReason,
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
    pub use crate::config::{AlertThresholds, CategoryCacheTtls, MonitorConfig, MonitorState};
    pub use crate::easy::{
        cpu, gpu, memory, network, quick, snapshot, storage, system, thermal, watch,
    };
    pub use crate::error::ChlError;
    pub use crate::monitor::{HardwareMonitor, MonitorLoop, MonitorSubscription, SharedMonitor};
    pub use crate::types::{
        CoolingDeviceType, DataFreshness, HardwareCategory, HardwareSnapshot, MemoryType,
        QuickSummary, ReadingStatus, ThrottleReason,
    };
}
