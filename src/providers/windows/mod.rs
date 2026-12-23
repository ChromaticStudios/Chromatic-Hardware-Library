//! Windows 10/11 native user-mode hardware providers.

pub mod cpu;
pub mod gpu;
pub mod memory;
pub mod network;
pub(crate) mod pdh;
pub mod storage;
pub mod system;
pub mod thermal;
pub(crate) mod vendor;

use std::ops::Deref;

use windows::Win32::Foundation::{CloseHandle, HANDLE};

use crate::config::MonitorConfig;
use crate::error::ChlError;
use crate::providers::{CpuProvider, GpuProvider, ProviderSet};
use crate::types::{CpuSnapshot, GpuProcessMemory, GpuSnapshot};

struct FailingCpuProvider(String);

impl CpuProvider for FailingCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        Err(ChlError::InitializationFailed(self.0.clone()))
    }
}

struct FailingGpuProvider(String);

impl GpuProvider for FailingGpuProvider {
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        Err(ChlError::InitializationFailed(self.0.clone()))
    }

    fn read_gpu_processes(&mut self) -> Result<Vec<GpuProcessMemory>, ChlError> {
        Err(ChlError::InitializationFailed(self.0.clone()))
    }
}

/// Creates the Windows [`ProviderSet`] for [`crate::HardwareMonitor`].
///
/// Parallelizes the independent CPU and GPU initialization paths via `std::thread::scope`
/// so cold startup / waking from `MonitorState::Inactive` finishes faster with zero
/// persistent threads or extra RAM. If CPU or GPU initialization fails (e.g. headless VM
/// without DXGI), a degraded fallback provider isolates the error so RAM, storage, network,
/// and system telemetry still succeed.
pub fn create_provider_set(config: &MonitorConfig) -> Result<ProviderSet, ChlError> {
    std::thread::scope(|s| {
        let cpu_handle = s.spawn(|| cpu::WindowsCpuProvider::new(config));
        let gpu_handle = s.spawn(|| {
            gpu::WindowsGpuProvider::new(
                config.include_software_gpus,
                config.enable_vendor_telemetry,
                config.gpu_engine_refresh_interval,
                config.enable_gpu_engine_pdh,
            )
        });

        let memory = Box::new(memory::WindowsMemoryProvider::new());
        let storage = Box::new(storage::WindowsStorageProvider::new(
            config.enable_smart_probe,
            config.storage_topology_refresh_interval,
            config.storage_health_refresh_interval,
        ));
        let network = Box::new(network::WindowsNetworkProvider::new(config.enable_network));
        let system = Box::new(system::WindowsSystemProvider::new());
        let thermal = Box::new(thermal::WindowsThermalProvider::new(
            config.enable_thermal_probe,
        ));

        let cpu: Box<dyn CpuProvider> = match cpu_handle.join() {
            Ok(Ok(p)) => Box::new(p),
            Ok(Err(e)) => Box::new(FailingCpuProvider(e.to_string())),
            Err(_) => Box::new(FailingCpuProvider("CPU init thread panicked".to_owned())),
        };
        let gpu: Box<dyn GpuProvider> = match gpu_handle.join() {
            Ok(Ok(p)) => Box::new(p),
            Ok(Err(e)) => Box::new(FailingGpuProvider(e.to_string())),
            Err(_) => Box::new(FailingGpuProvider("GPU init thread panicked".to_owned())),
        };

        Ok(ProviderSet {
            cpu,
            memory,
            gpu,
            storage,
            network,
            system,
            thermal,
        })
    })
}

/// RAII wrapper around a Win32 `HANDLE` that closes it on drop.
pub(crate) struct OwnedWinHandle(pub(crate) HANDLE);

impl OwnedWinHandle {
    pub(crate) fn new(handle: HANDLE) -> Option<Self> {
        if handle.is_invalid() || handle.0.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }
}

impl Deref for OwnedWinHandle {
    type Target = HANDLE;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for OwnedWinHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: `self.0` is a valid non-null, non-invalid Win32 handle owned exclusively by this wrapper.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Converts a NUL-terminated UTF-16 buffer slice to a trimmed Rust `String`.
pub(crate) fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_owned()
}
