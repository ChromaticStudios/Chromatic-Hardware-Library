//! Linux native user-mode hardware providers (`/proc`, `/sys`, `hwmon`, `DRM`).

pub mod cpu;
pub mod gpu;
pub mod memory;
pub mod network;
pub(crate) mod parsers;
pub mod storage;
pub mod system;
pub mod thermal;

use std::path::Path;

use crate::config::MonitorConfig;
use crate::error::ChlError;
use crate::providers::ProviderSet;

/// Creates the Linux [`ProviderSet`] for [`crate::HardwareMonitor`].
pub fn create_provider_set(config: &MonitorConfig) -> Result<ProviderSet, ChlError> {
    Ok(ProviderSet {
        cpu: Box::new(cpu::LinuxCpuProvider::with_thermal_sampling(
            config.thermal_sampling,
        )),
        memory: Box::new(memory::LinuxMemoryProvider::new()),
        gpu: Box::new(gpu::LinuxGpuProvider::with_thermal_sampling(
            config.thermal_sampling,
        )),
        storage: Box::new(storage::LinuxStorageProvider::new(
            config.enable_smart_probe,
        )),
        network: Box::new(network::LinuxNetworkProvider::new(config.enable_network)),
        system: Box::new(system::LinuxSystemProvider::new()),
        thermal: Box::new(thermal::LinuxThermalProvider::new(
            config.enable_thermal_probe,
        )),
    })
}

/// Reads a small sysfs/procfs text file and trims trailing whitespace/newlines.
pub(crate) fn read_trimmed(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}
