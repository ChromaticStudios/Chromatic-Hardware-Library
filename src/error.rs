//! Error types for the Chromatic Hardware Library (CHL).

use std::fmt;

/// Errors returned by [`crate::HardwareMonitor`] initialization or explicit queries.
#[derive(Debug)]
#[non_exhaustive]
pub enum ChlError {
    /// Failed to initialize a monitoring subsystem or provider.
    InitializationFailed(String),
    /// The current operating system is not supported by this version of CHL.
    UnsupportedPlatform,
    /// Invalid configuration supplied via [`crate::MonitorConfig`].
    InvalidConfig(String),
    /// A hardware provider failed at the subsystem level.
    ProviderFailed {
        /// Name of the provider that failed (e.g., `"cpu"`, `"gpu"`).
        provider: &'static str,
        /// Human-readable error details.
        message: String,
    },
    /// Access was denied by the operating system for an operation requiring higher privileges.
    AccessDenied(String),
    /// An underlying I/O operation failed.
    Io(std::io::Error),
}

impl fmt::Display for ChlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InitializationFailed(msg) => write!(f, "initialization failed: {msg}"),
            Self::UnsupportedPlatform => {
                write!(
                    f,
                    "unsupported platform (CHL targets Windows 10/11 and Linux)"
                )
            }
            Self::InvalidConfig(msg) => write!(f, "invalid configuration: {msg}"),
            Self::ProviderFailed { provider, message } => {
                write!(f, "provider '{provider}' failed: {message}")
            }
            Self::AccessDenied(msg) => write!(f, "access denied: {msg}"),
            Self::Io(err) => write!(f, "I/O error: {err}"),
        }
    }
}

impl std::error::Error for ChlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ChlError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
