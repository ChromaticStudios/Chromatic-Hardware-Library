//! Hardware provider traits and OS-specific implementations.

use crate::error::ChlError;
use crate::types::{
    CpuSnapshot, GpuProcessMemory, GpuSnapshot, MemorySnapshot, NetworkSnapshot, ProcessInfo,
    StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};

#[cfg(windows)]
pub(crate) mod windows;

#[cfg(any(target_os = "linux", test))]
pub(crate) mod linux;

/// Provider for CPU identification, topology, utilization, and frequency.
pub trait CpuProvider: Send {
    /// Captures a CPU telemetry snapshot.
    fn read(&mut self) -> Result<CpuSnapshot, ChlError>;

    /// Clears internal provider caches without dropping OS handles.
    fn clear_caches(&mut self) {}
}

/// Provider for physical and virtual memory metrics.
pub trait MemoryProvider: Send {
    /// Captures a memory telemetry snapshot.
    fn read(&mut self) -> Result<MemorySnapshot, ChlError>;

    /// Clears internal provider caches without dropping OS handles.
    fn clear_caches(&mut self) {}
}

/// Provider for GPU adapter identification, memory, and engine utilization.
pub trait GpuProvider: Send {
    /// Captures a GPU telemetry snapshot.
    fn read(&mut self) -> Result<GpuSnapshot, ChlError>;

    /// Queries per-process dedicated GPU VRAM usage on demand (sorted descending by VRAM).
    fn read_gpu_processes(&mut self) -> Vec<GpuProcessMemory> {
        Vec::new()
    }

    /// Clears internal provider caches and refreshes adapter state.
    fn clear_caches(&mut self) {}
}

/// Provider for physical disks, logical volumes, and SMART health probes.
pub trait StorageProvider: Send {
    /// Captures a storage telemetry snapshot.
    fn read(&mut self) -> Result<StorageSnapshot, ChlError>;

    /// Clears internal provider caches (topology, health, volume metadata).
    fn clear_caches(&mut self) {}
}

/// Provider for network interface statistics and throughput rates.
pub trait NetworkProvider: Send {
    /// Captures a network telemetry snapshot.
    fn read(&mut self) -> Result<NetworkSnapshot, ChlError>;

    /// Clears internal provider caches (topology and interface metadata).
    fn clear_caches(&mut self) {}
}

/// Provider for OS metadata, firmware identity, uptime, and process listings.
pub trait SystemProvider: Send {
    /// Captures a general system telemetry snapshot.
    fn read(&mut self, include_processes: bool) -> Result<SystemSnapshot, ChlError>;

    /// Enumerates active OS processes on demand.
    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError>;

    /// Clears internal provider caches.
    fn clear_caches(&mut self) {}
}

/// Provider for user-mode thermal sensors (e.g., ACPI thermal zones).
pub trait ThermalProvider: Send {
    /// Captures a thermal telemetry snapshot.
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError>;

    /// Clears internal provider caches.
    fn clear_caches(&mut self) {}
}

/// Collection of hardware providers backing a [`crate::HardwareMonitor`].
///
/// Custom or mock providers can be injected via [`crate::HardwareMonitor::with_providers`]
/// for testing or future platform extensions.
#[non_exhaustive]
pub struct ProviderSet {
    pub cpu: Box<dyn CpuProvider>,
    pub memory: Box<dyn MemoryProvider>,
    pub gpu: Box<dyn GpuProvider>,
    pub storage: Box<dyn StorageProvider>,
    pub network: Box<dyn NetworkProvider>,
    pub system: Box<dyn SystemProvider>,
    pub thermal: Box<dyn ThermalProvider>,
}

impl ProviderSet {
    /// Constructs a [`ProviderSet`] from all seven domain providers.
    #[must_use]
    pub fn new(
        cpu: Box<dyn CpuProvider>,
        memory: Box<dyn MemoryProvider>,
        gpu: Box<dyn GpuProvider>,
        storage: Box<dyn StorageProvider>,
        network: Box<dyn NetworkProvider>,
        system: Box<dyn SystemProvider>,
        thermal: Box<dyn ThermalProvider>,
    ) -> Self {
        Self {
            cpu,
            memory,
            gpu,
            storage,
            network,
            system,
            thermal,
        }
    }
}
