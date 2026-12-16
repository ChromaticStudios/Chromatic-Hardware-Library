//! Platform-independent sensor and hardware snapshot data types.

pub mod hardware;
pub mod sensor;

pub use hardware::{
    AlertEvidence, AlertSeverity, BatteryInfo, CacheInfo, CacheType, CpuInfo, CpuSnapshot,
    DiskHealthInfo, GpuAdapterInfo, GpuEngineUtilization, GpuProcessMemory, GpuSnapshot,
    HardwareAlert, HardwareIdentity, HardwareSnapshot, LogicalVolumeInfo, MemorySnapshot,
    NetworkInterfaceInfo, NetworkSnapshot, NvmeHealthInfo, OsInfo, PhysicalDiskInfo, ProcessInfo,
    QuickSummary, StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};
pub use sensor::{
    Availability, DataFreshness, DataSource, HardwareCategory, ReadingStatus, SensorId,
    SensorReading, SensorUnit, SensorValue,
};
