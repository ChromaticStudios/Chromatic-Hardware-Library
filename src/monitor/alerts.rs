//! Circuit breaker tracking and automated hardware alert evaluation.

use std::time::{Duration, Instant};

use crate::config::AlertThresholds;
use crate::error::ChlError;
use crate::types::{
    AlertEvidence, AlertSeverity, DataSource, GpuSnapshot, HardwareAlert, HardwareCategory,
    MemorySnapshot, ReadingStatus, SensorReading, SensorUnit, StorageSnapshot, ThrottleReason,
};

pub(super) enum PollOutcome<T> {
    Ok(T),
    Failed(ChlError),
    BreakerOpen(ChlError),
}

pub(super) const fn breaker_index(cat: HardwareCategory) -> usize {
    match cat {
        HardwareCategory::Cpu => 0,
        HardwareCategory::Memory => 1,
        HardwareCategory::Gpu => 2,
        HardwareCategory::Storage => 3,
        HardwareCategory::Network => 4,
        HardwareCategory::System => 5,
        HardwareCategory::Thermal => 6,
    }
}

#[derive(Debug, Clone)]
enum CachedErrorKind {
    AccessDenied(String),
    UnsupportedPlatform,
    InitializationFailed(String),
    ProviderFailed(&'static str, String),
}

impl CachedErrorKind {
    fn from_error(err: &ChlError) -> Self {
        match err {
            ChlError::AccessDenied(msg) => Self::AccessDenied(msg.clone()),
            ChlError::UnsupportedPlatform => Self::UnsupportedPlatform,
            ChlError::InitializationFailed(msg) => Self::InitializationFailed(msg.clone()),
            ChlError::ProviderFailed { provider, message } => {
                Self::ProviderFailed(provider, message.clone())
            }
            ChlError::InvalidConfig(msg) => Self::ProviderFailed("config", msg.clone()),
            ChlError::Io(e) => Self::ProviderFailed("io", e.to_string()),
        }
    }

    fn to_error(&self) -> ChlError {
        match self {
            Self::AccessDenied(msg) => ChlError::AccessDenied(msg.clone()),
            Self::UnsupportedPlatform => ChlError::UnsupportedPlatform,
            Self::InitializationFailed(msg) => ChlError::InitializationFailed(msg.clone()),
            Self::ProviderFailed(provider, message) => ChlError::ProviderFailed {
                provider,
                message: message.clone(),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ProviderBreaker {
    consecutive_failures: u8,
    open_until: Option<Instant>,
    last_error: Option<CachedErrorKind>,
}

impl ProviderBreaker {
    const FAILURE_TRIP_THRESHOLD: u8 = 3;

    pub(super) const fn new() -> Self {
        Self {
            consecutive_failures: 0,
            open_until: None,
            last_error: None,
        }
    }

    pub(super) fn reset(&mut self) {
        self.consecutive_failures = 0;
        self.open_until = None;
        self.last_error = None;
    }

    pub(super) fn check_open(&mut self, backoff: Option<Duration>) -> Option<ChlError> {
        let _ = backoff?;
        if let Some(until) = self.open_until {
            if Instant::now() < until {
                return self.last_error.as_ref().map(CachedErrorKind::to_error);
            }
            // Cooldown expired: allow one retry attempt.
            self.open_until = None;
        }
        None
    }

    pub(super) fn record_success(&mut self) {
        if self.consecutive_failures > 0 {
            self.reset();
        }
    }

    pub(super) fn record_failure(&mut self, err: &ChlError, backoff: Option<Duration>) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if let Some(cooldown) = backoff
            && self.consecutive_failures >= Self::FAILURE_TRIP_THRESHOLD
        {
            self.last_error = Some(CachedErrorKind::from_error(err));
            self.open_until = Some(Instant::now() + cooldown);
        }
    }
}

/// Evaluates memory, storage, and optional GPU telemetry for critical hardware or kernel anomalies.
pub(crate) fn collect_hardware_alerts_with_gpu(
    memory: &MemorySnapshot,
    storage: &StorageSnapshot,
    gpu: Option<&GpuSnapshot>,
    thresholds: &AlertThresholds,
) -> Vec<HardwareAlert> {
    if !thresholds.enabled {
        return Vec::new();
    }
    let mut alerts = collect_hardware_alerts(memory, storage, thresholds);
    if let Some(gpu_snap) = gpu {
        for adapter in gpu_snap.adapters.iter().filter(|a| !a.is_software) {
            if adapter.throttle_reasons.contains(&ThrottleReason::Thermal) {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Warning,
                    evidence: AlertEvidence::Confirmed,
                    category: HardwareCategory::Gpu,
                    source_id: format!("gpu.{}.throttle.thermal", adapter.index),
                    message: format!(
                        "GPU {} ({}) is actively thermal throttling",
                        adapter.index, adapter.name
                    ),
                });
            }
        }
    }
    alerts
}

/// Evaluates memory & storage telemetry for critical hardware or kernel anomalies.
pub(crate) fn collect_hardware_alerts(
    memory: &MemorySnapshot,
    storage: &StorageSnapshot,
    thresholds: &AlertThresholds,
) -> Vec<HardwareAlert> {
    if !thresholds.enabled {
        return Vec::new();
    }
    let mut alerts = Vec::new();
    const GIB: u64 = 1024 * 1024 * 1024;

    if let Some(nonpaged) = memory.kernel_nonpaged_bytes {
        if nonpaged >= thresholds.nonpaged_pool_critical_bytes {
            alerts.push(HardwareAlert {
                severity: AlertSeverity::Critical,
                evidence: AlertEvidence::StrongIndicator,
                category: HardwareCategory::Memory,
                source_id: "memory.kernel.nonpaged".to_owned(),
                message: format!(
                    "Kernel nonpaged / unreclaimable slab memory is critically high ({:.2} GiB) — possible kernel or driver memory leak",
                    nonpaged as f64 / GIB as f64
                ),
            });
        } else if nonpaged >= thresholds.nonpaged_pool_warn_bytes {
            alerts.push(HardwareAlert {
                severity: AlertSeverity::Warning,
                evidence: AlertEvidence::StrongIndicator,
                category: HardwareCategory::Memory,
                source_id: "memory.kernel.nonpaged".to_owned(),
                message: format!(
                    "Kernel nonpaged / unreclaimable slab memory is elevated ({:.2} GiB)",
                    nonpaged as f64 / GIB as f64
                ),
            });
        }
    }

    for disk in &storage.physical_disks {
        if disk.health.predict_failure == Some(true) {
            alerts.push(HardwareAlert {
                severity: AlertSeverity::Critical,
                evidence: AlertEvidence::Confirmed,
                category: HardwareCategory::Storage,
                source_id: format!("storage.disk.{}.smart.predict_failure", disk.index),
                message: format!(
                    "Disk {} ({}) predicts imminent hardware failure (SMART)",
                    disk.index, disk.model
                ),
            });
        }
        if let Some(nvme) = &disk.health.nvme_health {
            if nvme.critical_warning != 0 {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Critical,
                    evidence: AlertEvidence::Confirmed,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.nvme.critical_warning", disk.index),
                    message: format!(
                        "NVMe disk {} ({}) reported CriticalWarning flags: 0x{:02X}",
                        disk.index, disk.model, nvme.critical_warning
                    ),
                });
            }
            if nvme.available_spare_threshold_percent > 0
                && nvme.available_spare_percent <= nvme.available_spare_threshold_percent
            {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Critical,
                    evidence: AlertEvidence::Confirmed,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.nvme.spare", disk.index),
                    message: format!(
                        "NVMe disk {} ({}) available spare ({}%) fell to/below threshold ({}%)",
                        disk.index,
                        disk.model,
                        nvme.available_spare_percent,
                        nvme.available_spare_threshold_percent
                    ),
                });
            }
            if nvme.percentage_used >= thresholds.nvme_wear_warn_percent {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Warning,
                    evidence: AlertEvidence::StrongIndicator,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.nvme.percentage_used", disk.index),
                    message: format!(
                        "NVMe disk {} ({}) endurance used is high: {}%",
                        disk.index, disk.model, nvme.percentage_used
                    ),
                });
            }
            if nvme.media_errors > 0 {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Warning,
                    evidence: AlertEvidence::StrongIndicator,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.nvme.media_errors", disk.index),
                    message: format!(
                        "NVMe disk {} ({}) recorded {} media/data integrity error(s)",
                        disk.index, disk.model, nvme.media_errors
                    ),
                });
            }
        }
        for (field, st) in [
            ("smart.predict_failure", &disk.health.predict_failure_status),
            ("temperature", &disk.health.temperature_status),
        ] {
            if let ReadingStatus::IoFault(msg) = st {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Critical,
                    evidence: AlertEvidence::PossibleCause,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.{field}", disk.index),
                    message: format!(
                        "Disk {} ({}, {}) reported a link/controller I/O fault: {msg}",
                        disk.index, disk.model, disk.bus_type
                    ),
                });
            }
        }
        if let Some(temp) = disk.health.temperature_celsius {
            if temp >= f64::from(thresholds.disk_temp_critical_celsius) {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Critical,
                    evidence: AlertEvidence::StrongIndicator,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.temperature", disk.index),
                    message: format!(
                        "Disk {} ({}) temperature critical: {temp:.1} °C",
                        disk.index, disk.model
                    ),
                });
            } else if temp >= f64::from(thresholds.disk_temp_warn_celsius) {
                alerts.push(HardwareAlert {
                    severity: AlertSeverity::Warning,
                    evidence: AlertEvidence::StrongIndicator,
                    category: HardwareCategory::Storage,
                    source_id: format!("storage.disk.{}.temperature", disk.index),
                    message: format!(
                        "Disk {} ({}) temperature high: {temp:.1} °C",
                        disk.index, disk.model
                    ),
                });
            }
        }
    }

    for s in &storage.sensors {
        if s.id.as_str().ends_with(".link")
            && let ReadingStatus::QueryFailed(msg) = &s.status
        {
            alerts.push(HardwareAlert {
                severity: AlertSeverity::Critical,
                evidence: AlertEvidence::PossibleCause,
                category: HardwareCategory::Storage,
                source_id: s.id.as_str().to_owned(),
                message: msg.clone(),
            });
        }
    }

    alerts
}

pub(crate) fn provider_error_reading(
    id: &'static str,
    name: &'static str,
    category: HardwareCategory,
    err: &ChlError,
) -> SensorReading {
    match err {
        ChlError::AccessDenied(_) => SensorReading::access_denied(
            id,
            name,
            category,
            SensorUnit::Unitless,
            DataSource::Unknown,
        ),
        ChlError::UnsupportedPlatform => SensorReading::unsupported(
            id,
            name,
            category,
            SensorUnit::Unitless,
            DataSource::Unknown,
        ),
        ChlError::InitializationFailed(msg) => SensorReading::initialization_failed(
            id,
            name,
            category,
            SensorUnit::Unitless,
            DataSource::Unknown,
            msg.clone(),
        ),
        other => SensorReading::query_failed(
            id,
            name,
            category,
            SensorUnit::Unitless,
            DataSource::Unknown,
            other.to_string(),
        ),
    }
}
