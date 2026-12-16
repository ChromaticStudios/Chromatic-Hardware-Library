//! AMD vendor GPU telemetry provider (ADLX detection + ADL2 telemetry).

pub mod adl;
pub mod adlx;

use crate::providers::windows::vendor::{VendorGpuBackend, VendorGpuTelemetry};
use crate::types::ReadingStatus;

/// Combines ADLX runtime availability detection with an initialized ADL2 session.
pub(crate) struct AmdVendorProvider {
    #[allow(dead_code)]
    adlx_runtime: Option<adlx::AdlxRuntimeInfo>,
    adl: Result<adl::AdlSession, ReadingStatus>,
}

impl AmdVendorProvider {
    pub(crate) fn new() -> Self {
        let adlx_runtime = adlx::probe_adlx_runtime();
        let adl = adl::AdlSession::open();
        Self { adlx_runtime, adl }
    }
}

impl VendorGpuBackend for AmdVendorProvider {
    fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus> {
        match self.adl.as_mut() {
            Ok(session) => session.read_adapters(),
            Err(status) => Err(status.clone()),
        }
    }
}
