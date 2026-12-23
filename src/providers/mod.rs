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
    fn read_gpu_processes(&mut self) -> Result<Vec<GpuProcessMemory>, ChlError> {
        Ok(Vec::new())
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
    /// Returns a builder for constructing a [`ProviderSet`] without positional arguments.
    #[must_use]
    pub fn builder() -> ProviderSetBuilder {
        ProviderSetBuilder::default()
    }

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

/// Fluent builder for constructing a [`ProviderSet`].
#[derive(Default)]
pub struct ProviderSetBuilder {
    cpu: Option<Box<dyn CpuProvider>>,
    memory: Option<Box<dyn MemoryProvider>>,
    gpu: Option<Box<dyn GpuProvider>>,
    storage: Option<Box<dyn StorageProvider>>,
    network: Option<Box<dyn NetworkProvider>>,
    system: Option<Box<dyn SystemProvider>>,
    thermal: Option<Box<dyn ThermalProvider>>,
}

impl ProviderSetBuilder {
    /// Sets the CPU provider.
    #[must_use]
    pub fn cpu(mut self, provider: Box<dyn CpuProvider>) -> Self {
        self.cpu = Some(provider);
        self
    }

    /// Sets the memory provider.
    #[must_use]
    pub fn memory(mut self, provider: Box<dyn MemoryProvider>) -> Self {
        self.memory = Some(provider);
        self
    }

    /// Sets the GPU provider.
    #[must_use]
    pub fn gpu(mut self, provider: Box<dyn GpuProvider>) -> Self {
        self.gpu = Some(provider);
        self
    }

    /// Sets the storage provider.
    #[must_use]
    pub fn storage(mut self, provider: Box<dyn StorageProvider>) -> Self {
        self.storage = Some(provider);
        self
    }

    /// Sets the network provider.
    #[must_use]
    pub fn network(mut self, provider: Box<dyn NetworkProvider>) -> Self {
        self.network = Some(provider);
        self
    }

    /// Sets the system provider.
    #[must_use]
    pub fn system(mut self, provider: Box<dyn SystemProvider>) -> Self {
        self.system = Some(provider);
        self
    }

    /// Sets the thermal provider.
    #[must_use]
    pub fn thermal(mut self, provider: Box<dyn ThermalProvider>) -> Self {
        self.thermal = Some(provider);
        self
    }

    /// Builds a [`ProviderSet`], returning [`ChlError::InvalidConfig`] if any provider is missing.
    pub fn build(self) -> Result<ProviderSet, ChlError> {
        let missing = |name: &str| {
            ChlError::InvalidConfig(format!(
                "ProviderSetBuilder missing required {name} provider"
            ))
        };
        Ok(ProviderSet {
            cpu: self.cpu.ok_or_else(|| missing("cpu"))?,
            memory: self.memory.ok_or_else(|| missing("memory"))?,
            gpu: self.gpu.ok_or_else(|| missing("gpu"))?,
            storage: self.storage.ok_or_else(|| missing("storage"))?,
            network: self.network.ok_or_else(|| missing("network"))?,
            system: self.system.ok_or_else(|| missing("system"))?,
            thermal: self.thermal.ok_or_else(|| missing("thermal"))?,
        })
    }
}
