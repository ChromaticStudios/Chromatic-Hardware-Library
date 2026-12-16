//! Platform-independent sensor and hardware snapshot data types.

pub mod hardware;
pub mod sensor;

pub use hardware::{
    AlertSeverity, BatteryInfo, CacheInfo, CacheType, CpuInfo, CpuSnapshot, DiskHealthInfo,
    GpuAdapterInfo, GpuEngineUtilization, GpuProcessMemory, GpuSnapshot, HardwareAlert,
    HardwareIdentity, HardwareSnapshot, LogicalVolumeInfo, MemorySnapshot, OsInfo,
    PhysicalDiskInfo, ProcessInfo, StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};
pub use sensor::{
    Availability, DataSource, HardwareCategory, ReadingStatus, SensorId, SensorReading, SensorUnit,
    SensorValue,
};
