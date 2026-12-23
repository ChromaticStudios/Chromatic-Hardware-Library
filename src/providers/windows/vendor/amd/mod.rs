//! AMD vendor GPU telemetry provider (ADL2 telemetry).

pub mod adl;

use crate::providers::windows::vendor::{VendorGpuBackend, VendorGpuTelemetry};
use crate::types::ReadingStatus;

/// Provides an initialized AMD ADL2 session for read-only GPU telemetry.
pub(crate) struct AmdVendorProvider {
    adl: Result<adl::AdlSession, ReadingStatus>,
}

impl AmdVendorProvider {
    pub(crate) fn new() -> Self {
        Self {
            adl: adl::AdlSession::open(),
        }
    }
}

impl VendorGpuBackend for AmdVendorProvider {
    fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus> {
        match self.adl.as_mut() {
            Ok(session) => session.read_adapters(),
            Err(status) => Err(status.clone()),
        }
    }

    fn refresh(&mut self) {
        if let Ok(session) = self.adl.as_mut() {
            session.invalidate_adapter_cache();
        }
    }
}
