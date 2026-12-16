//! NVIDIA vendor GPU telemetry provider (NVML).

pub mod nvml;

use crate::providers::windows::vendor::{VendorGpuBackend, VendorGpuTelemetry};
use crate::types::ReadingStatus;

/// Wraps an initialized [`nvml::NvmlSession`] or its initialization/absence status.
pub(crate) struct NvidiaVendorProvider {
    session: Result<nvml::NvmlSession, ReadingStatus>,
}

impl NvidiaVendorProvider {
    pub(crate) fn new() -> Self {
        Self {
            session: nvml::NvmlSession::open(),
        }
    }
}

impl VendorGpuBackend for NvidiaVendorProvider {
    fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus> {
        match self.session.as_mut() {
            Ok(session) => session.read_adapters(),
            Err(status) => Err(status.clone()),
        }
    }
}
