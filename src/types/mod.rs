//! Platform-independent sensor and hardware snapshot data types.

pub mod hardware;
pub mod sensor;

pub use hardware::{
    AdapterId, AlertEvidence, AlertSeverity, BatteryChargeState, BatteryInfo, BusType, CacheInfo,
    CacheType, ContainerLimits, CoolingDeviceInfo, CoolingDeviceType, CpuInfo, CpuSnapshot,
    DiskHealthInfo, DriveType, GpuAdapterInfo, GpuEngineUtilization, GpuProcessMemory, GpuSnapshot,
    HardwareAlert, HardwareCapabilities, HardwareIdentity, HardwareSnapshot, LogicalVolumeInfo,
    MemoryModuleInfo, MemorySnapshot, MemoryType, NetworkInterfaceInfo, NetworkInterfaceType,
    NetworkSnapshot, NvmeHealthInfo, OsInfo, PhysicalDiskInfo, PowerSupplyInfo, ProcessInfo,
    QuickSummary, StorageSnapshot, SystemSnapshot, ThermalSnapshot, ThrottleReason,
};
pub use sensor::{
    Availability, DataFreshness, DataSource, HardwareCategory, ReadingStatus, SensorId,
    SensorReading, SensorUnit, SensorValue,
};
