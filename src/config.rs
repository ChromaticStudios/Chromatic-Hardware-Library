//! Configuration options for [`crate::HardwareMonitor`].

use std::path::PathBuf;
use std::time::Duration;

use crate::types::HardwareCategory;

/// Configurable thresholds and enable toggle for automated diagnostic [`crate::HardwareAlert`]s.
///
/// # Example
/// ```
/// use chromatic_hardware::AlertThresholds;
///
/// let custom = AlertThresholds::new()
///     .with_nonpaged_pool_gib(3, 6)
///     .with_disk_temp_celsius(65, 75);
/// assert_eq!(custom.disk_temp_warn_celsius, 65);
///
/// let off = AlertThresholds::disabled();
/// assert!(!off.enabled);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AlertThresholds {
    /// Whether `HardwareMonitor` evaluates alerts on `read_all()` / `read_selected()`. Defaults to `true`.
    pub enabled: bool,
    /// Kernel Nonpaged Pool warning threshold in bytes (default `2 GiB`).
    pub nonpaged_pool_warn_bytes: u64,
    /// Kernel Nonpaged Pool critical threshold in bytes (default `4 GiB`).
    pub nonpaged_pool_critical_bytes: u64,
    /// Physical disk warning temperature threshold in Celsius (default `70 °C`).
    pub disk_temp_warn_celsius: i16,
    /// Physical disk critical temperature threshold in Celsius (default `80 °C`).
    pub disk_temp_critical_celsius: i16,
    /// NVMe percentage-used endurance warning threshold (`0..=100`, default `90`).
    pub nvme_wear_warn_percent: u8,
}

impl Default for AlertThresholds {
    fn default() -> Self {
        const GIB: u64 = 1024 * 1024 * 1024;
        Self {
            enabled: true,
            nonpaged_pool_warn_bytes: 2 * GIB,
            nonpaged_pool_critical_bytes: 4 * GIB,
            disk_temp_warn_celsius: 70,
            disk_temp_critical_celsius: 80,
            nvme_wear_warn_percent: 90,
        }
    }
}

impl AlertThresholds {
    /// Creates [`AlertThresholds`] with default safety/diagnostic thresholds.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Disables automated hardware alert evaluation so only raw sensor telemetry is collected.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::default()
        }
    }

    /// Sets custom kernel Nonpaged Pool warning/critical thresholds in GiB.
    #[must_use]
    pub const fn with_nonpaged_pool_gib(mut self, warn_gib: u64, critical_gib: u64) -> Self {
        const GIB: u64 = 1024 * 1024 * 1024;
        self.nonpaged_pool_warn_bytes = warn_gib.saturating_mul(GIB);
        self.nonpaged_pool_critical_bytes = critical_gib.saturating_mul(GIB);
        self
    }

    /// Sets custom disk temperature warning/critical thresholds in Celsius.
    #[must_use]
    pub const fn with_disk_temp_celsius(mut self, warn_c: i16, critical_c: i16) -> Self {
        self.disk_temp_warn_celsius = warn_c;
        self.disk_temp_critical_celsius = critical_c;
        self
    }

    /// Sets custom NVMe endurance percentage-used warning threshold (`0..=100`).
    #[must_use]
    pub const fn with_nvme_wear_percent(mut self, warn_percent: u8) -> Self {
        self.nvme_wear_warn_percent = warn_percent;
        self
    }

    /// Validates threshold relational consistency (`warn <= critical` and `nvme_wear_warn_percent <= 100`),
    /// even when `enabled` is `false`. Does not impose arbitrary physical bounds on temperatures.
    pub fn validate(&self) -> Result<(), crate::ChlError> {
        if self.nonpaged_pool_warn_bytes > self.nonpaged_pool_critical_bytes {
            return Err(crate::ChlError::InvalidConfig(
                "nonpaged_pool_warn_bytes cannot exceed nonpaged_pool_critical_bytes".to_owned(),
            ));
        }
        if self.disk_temp_warn_celsius > self.disk_temp_critical_celsius {
            return Err(crate::ChlError::InvalidConfig(
                "disk_temp_warn_celsius cannot exceed disk_temp_critical_celsius".to_owned(),
            ));
        }
        if self.nvme_wear_warn_percent > 100 {
            return Err(crate::ChlError::InvalidConfig(
                "nvme_wear_warn_percent cannot exceed 100".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Lifecycle operating mode for [`crate::HardwareMonitor`] and [`crate::SharedMonitor`].
///
/// Choose the mode that fits how frequently your application polls hardware:
/// - [`MonitorState::Inactive`]: Dormant/uninitialized mode (`providers = None`, zero OS handles
///   or vendor DLLs retained, near-`0 B` footprint). Sending a query while `Inactive` lazily wakes
///   the monitor into `Active`, incurring cold initialization latency on that wake-up request.
/// - [`MonitorState::Waiting`]: Armed standby mode with providers initialized for immediate polling
///   and snapshot caches cleared cleanly (does not touch the host process working set).
/// - [`MonitorState::Active`]: Full active mode servicing fast cached and fresh sensor requests.
///
/// # Example
/// ```no_run
/// use chromatic_hardware::prelude::*;
///
/// let mut mon = HardwareMonitor::new_inactive()?;
/// assert_eq!(mon.state(), MonitorState::Inactive);
/// mon.set_state(MonitorState::Waiting)?;
/// let _ = mon.quick_summary();
/// assert_eq!(mon.state(), MonitorState::Active);
/// # Ok::<(), ChlError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MonitorState {
    /// Dormant / near-`0 B` footprint (OS handles, caches, and vendor DLLs released).
    ///
    /// Calling a query while `Inactive` automatically transitions to `Active` on demand;
    /// that wake-up call takes longer than calling from `Waiting` or `Active`.
    Inactive,
    /// Armed standby: providers ready for instant reads, snapshot caches cleared (no host working-set trim).
    Waiting,
    /// Active monitoring state servicing fast queries (default).
    #[default]
    Active,
}

/// Controls how CHL samples hardware thermal sensors (CPU/GPU temperature).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ThermalSamplingMode {
    /// Single instantaneous read per poll (`< 0.1 ms` extra overhead).
    #[default]
    Standard,
    /// Two-sample thermal averaging (`1 ms` apart) for steadier package/GPU temperature readings.
    Exact2,
}

/// Averages two thermal readings taken ~1 ms apart (falling back cleanly if one failed).
#[must_use]
pub(crate) fn average_exact2(first: Option<f64>, second: Option<f64>) -> Option<f64> {
    match (first, second) {
        (Some(a), Some(b)) => Some((((a + b) * 0.5) * 100.0).round() / 100.0),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    }
}

/// Per-category cache TTL overrides for [`MonitorConfig`].
///
/// When a category field is `Some(duration)`, that category overrides the fallback
/// [`MonitorConfig::category_cache_ttl`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CategoryCacheTtls {
    pub cpu: Option<Duration>,
    pub memory: Option<Duration>,
    pub gpu: Option<Duration>,
    pub storage: Option<Duration>,
    pub network: Option<Duration>,
    pub system: Option<Duration>,
    pub thermal: Option<Duration>,
}

impl CategoryCacheTtls {
    /// Creates an empty [`CategoryCacheTtls`] with no per-category overrides.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cpu: None,
            memory: None,
            gpu: None,
            storage: None,
            network: None,
            system: None,
            thermal: None,
        }
    }

    /// Preset with adaptive TTLs matched to each subsystem's volatility:
    /// `cpu`/`memory`/`gpu`/`network` at `100 ms`, `thermal` at `500 ms`, `storage` at `2 s`, `system` at `30 s`.
    #[must_use]
    pub const fn smart_defaults() -> Self {
        Self {
            cpu: Some(Duration::from_millis(100)),
            memory: Some(Duration::from_millis(100)),
            gpu: Some(Duration::from_millis(100)),
            storage: Some(Duration::from_secs(2)),
            network: Some(Duration::from_millis(100)),
            system: Some(Duration::from_secs(30)),
            thermal: Some(Duration::from_millis(500)),
        }
    }

    /// Sets CPU cache TTL override.
    #[must_use]
    pub const fn with_cpu(mut self, ttl: Option<Duration>) -> Self {
        self.cpu = ttl;
        self
    }

    /// Sets memory cache TTL override.
    #[must_use]
    pub const fn with_memory(mut self, ttl: Option<Duration>) -> Self {
        self.memory = ttl;
        self
    }

    /// Sets GPU cache TTL override.
    #[must_use]
    pub const fn with_gpu(mut self, ttl: Option<Duration>) -> Self {
        self.gpu = ttl;
        self
    }

    /// Sets storage cache TTL override.
    #[must_use]
    pub const fn with_storage(mut self, ttl: Option<Duration>) -> Self {
        self.storage = ttl;
        self
    }

    /// Sets network cache TTL override.
    #[must_use]
    pub const fn with_network(mut self, ttl: Option<Duration>) -> Self {
        self.network = ttl;
        self
    }

    /// Sets system cache TTL override.
    #[must_use]
    pub const fn with_system(mut self, ttl: Option<Duration>) -> Self {
        self.system = ttl;
        self
    }

    /// Sets thermal cache TTL override.
    #[must_use]
    pub const fn with_thermal(mut self, ttl: Option<Duration>) -> Self {
        self.thermal = ttl;
        self
    }

    /// Returns the override configured for `category`, if any.
    #[must_use]
    pub const fn get(&self, category: HardwareCategory) -> Option<Duration> {
        match category {
            HardwareCategory::Cpu => self.cpu,
            HardwareCategory::Memory => self.memory,
            HardwareCategory::Gpu => self.gpu,
            HardwareCategory::Storage => self.storage,
            HardwareCategory::Network => self.network,
            HardwareCategory::System => self.system,
            HardwareCategory::Thermal => self.thermal,
        }
    }
}

/// Controls polling behavior and optional hardware probes in [`crate::HardwareMonitor`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MonitorConfig {
    /// Minimum time between consecutive full polls in [`crate::HardwareMonitor::read_all`].
    ///
    /// When `Some(interval)` is configured and less than `interval` has elapsed since the
    /// last `read_all()` call, `read_all()` returns the cached snapshot without re-polling OS APIs.
    /// Defaults to `None` (every call polls live hardware).
    pub min_refresh_interval: Option<Duration>,
    /// Whether [`crate::HardwareMonitor::read_all`] and [`crate::HardwareMonitor::system`]
    /// should enumerate the full running process list.
    ///
    /// Process counts are still collected when available; setting this to `true` populates
    /// `SystemSnapshot::processes`. Defaults to `false` to minimize overhead.
    pub include_processes: bool,
    /// Whether to include software/virtual GPU adapters (e.g., Microsoft Basic Render Driver).
    ///
    /// Defaults to `false`.
    pub include_software_gpus: bool,
    /// Whether to attempt best-effort SMART failure prediction and drive temperature probes.
    ///
    /// Note that some storage drivers require elevated privileges for `IOCTL_STORAGE_PREDICT_FAILURE`
    /// and will report [`crate::ReadingStatus::AccessDenied`] when running unprivileged.
    /// Defaults to `true`.
    pub enable_smart_probe: bool,
    /// Whether to probe documented user-mode thermal interfaces (ACPI Thermal Zones).
    ///
    /// Defaults to `true`.
    pub enable_thermal_probe: bool,
    /// Whether to load installed GPU vendor telemetry DLLs (AMD ADL/ADLX, NVIDIA NVML).
    ///
    /// Never installs or downloads drivers; gracefully degrades when absent. Defaults to `true`.
    pub enable_vendor_telemetry: bool,
    /// Optional path to a signed PawnIO `IntelMSR.bin` module (used only with `experimental-pawnio`).
    ///
    /// When `None`, CHL checks only the Admin-protected `C:\Program Files\PawnIO\modules\IntelMSR.bin`. Defaults to `None`.
    pub pawnio_intel_msr_module: Option<PathBuf>,
    /// Optional path to a signed PawnIO `AMDFamily17.bin` module (used only with `experimental-pawnio`).
    ///
    /// When `None`, CHL checks only the Admin-protected `C:\Program Files\PawnIO\modules\AMDFamily17.bin`. Defaults to `None`.
    pub pawnio_amd_module: Option<PathBuf>,
    /// Minimum interval between re-scanning physical drive topology (`\\.\PhysicalDrive0..15`).
    ///
    /// Defaults to `Some(Duration::from_secs(30))`. Set to `None` to re-scan on every `storage()` call.
    pub storage_topology_refresh_interval: Option<Duration>,
    /// Minimum interval between re-probing SMART failure prediction and physical disk temperatures.
    ///
    /// Defaults to `Some(Duration::from_secs(5))`. Set to `None` to re-probe on every `storage()` call.
    pub storage_health_refresh_interval: Option<Duration>,
    /// Coalescing micro-cache TTL for individual category queries (`cpu()`, `memory()`, `gpu()`, etc.).
    ///
    /// When two calls hit the same category within `category_cache_ttl` (default `1 ms`), CHL
    /// returns the cached snapshot without sending duplicate syscalls to the OS/kernel.
    pub category_cache_ttl: Option<Duration>,
    /// Whether to collect network interface counters and link throughput.
    ///
    /// When `false`, network querying adds zero overhead. Defaults to `true`.
    pub enable_network: bool,
    /// Optional per-category cache TTL overrides (takes precedence over `category_cache_ttl`).
    pub category_cache_ttls: CategoryCacheTtls,
    /// Minimum interval between polling Windows PDH `\GPU Engine(*)\Utilization Percentage` counters.
    ///
    /// Defaults to `Some(Duration::from_millis(250))`. Set to `None` to poll engine counters every `gpu()` call.
    pub gpu_engine_refresh_interval: Option<Duration>,
    /// Thermal sampling strategy (`Standard` single-read or `Exact2` 1 ms two-sample average).
    pub thermal_sampling: ThermalSamplingMode,
    /// Whether `read_all()` / `read_selected()` also clones every reading into `HardwareSnapshot::sensors`.
    ///
    /// Set to `false` for zero-duplicate-allocation polling when reading typed category fields directly.
    /// Defaults to `true`.
    pub flatten_sensors: bool,
    /// Whether to open Windows PDH `\GPU Engine(*)\Utilization Percentage` counters.
    ///
    /// Set to `false` when vendor utilization (ADL2/NVML) suffices or for minimum RAM/CPU overhead.
    /// Defaults to `true`.
    pub enable_gpu_engine_pdh: bool,
    /// Initial lifecycle operating mode (`Inactive`, `Waiting`, or `Active`).
    ///
    /// Defaults to [`MonitorState::Active`]. Set to [`MonitorState::Inactive`] when embedding
    /// CHL lazily in applications that may only read hardware later or conditionally.
    pub initial_state: MonitorState,
    /// Configurable thresholds and enable flag for diagnostic [`crate::HardwareAlert`]s.
    pub alert_thresholds: AlertThresholds,
    /// Backoff cooldown applied to a failing provider after 3 consecutive errors.
    ///
    /// Defaults to `Some(Duration::from_secs(5))`. Set to `None` to retry failing OS/driver calls on every tick.
    pub provider_failure_backoff: Option<Duration>,
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            min_refresh_interval: None,
            include_processes: false,
            include_software_gpus: false,
            enable_smart_probe: true,
            enable_thermal_probe: true,
            enable_vendor_telemetry: true,
            pawnio_intel_msr_module: None,
            pawnio_amd_module: None,
            storage_topology_refresh_interval: Some(Duration::from_secs(30)),
            storage_health_refresh_interval: Some(Duration::from_secs(5)),
            category_cache_ttl: Some(Duration::from_millis(1)),
            enable_network: true,
            category_cache_ttls: CategoryCacheTtls::new(),
            gpu_engine_refresh_interval: Some(Duration::from_millis(250)),
            thermal_sampling: ThermalSamplingMode::Standard,
            flatten_sensors: true,
            enable_gpu_engine_pdh: true,
            initial_state: MonitorState::Active,
            alert_thresholds: AlertThresholds::default(),
            provider_failure_backoff: Some(Duration::from_secs(5)),
        }
    }
}

impl MonitorConfig {
    /// Creates a new [`MonitorConfig`] with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Low-memory preset for tray apps and background daemons: enables smart per-category caching,
    /// disables redundant `HardwareSnapshot::sensors` flattening, disables heavy `\GPU Engine` PDH
    /// wildcard enumeration, and disables ACPI thermal probing (still keeps typed CPU/RAM/GPU/disk/net).
    #[must_use]
    pub fn low_memory_profile() -> Self {
        Self::new()
            .with_smart_cache_defaults()
            .with_min_refresh_interval(Some(Duration::from_millis(100)))
            .with_flatten_sensors(false)
            .with_gpu_engine_pdh(false)
            .with_thermal_probe(false)
    }

    /// Sets the minimum refresh interval for cached `read_all()` snapshots.
    #[must_use]
    pub fn with_min_refresh_interval(mut self, interval: Option<Duration>) -> Self {
        self.min_refresh_interval = interval;
        self
    }

    /// Configures whether full process enumeration is included in system snapshots.
    #[must_use]
    pub fn with_include_processes(mut self, include: bool) -> Self {
        self.include_processes = include;
        self
    }

    /// Configures whether software/virtual GPU adapters are included.
    #[must_use]
    pub fn with_include_software_gpus(mut self, include: bool) -> Self {
        self.include_software_gpus = include;
        self
    }

    /// Configures whether SMART health and storage temperature probes are attempted.
    #[must_use]
    pub fn with_smart_probe(mut self, enable: bool) -> Self {
        self.enable_smart_probe = enable;
        self
    }

    /// Configures whether ACPI thermal zone probing is attempted.
    #[must_use]
    pub fn with_thermal_probe(mut self, enable: bool) -> Self {
        self.enable_thermal_probe = enable;
        self
    }

    /// Configures whether installed GPU vendor telemetry interfaces (AMD ADL/ADLX, NVIDIA NVML) are probed.
    #[must_use]
    pub fn with_vendor_telemetry(mut self, enable: bool) -> Self {
        self.enable_vendor_telemetry = enable;
        self
    }

    /// Sets an explicit path to the PawnIO `IntelMSR.bin` module (for `experimental-pawnio`).
    #[must_use]
    pub fn with_pawnio_intel_msr_module(mut self, path: Option<PathBuf>) -> Self {
        self.pawnio_intel_msr_module = path;
        self
    }

    /// Sets an explicit path to the PawnIO `AMDFamily17.bin` module (for `experimental-pawnio` on AMD Ryzen).
    #[must_use]
    pub fn with_pawnio_amd_module(mut self, path: Option<PathBuf>) -> Self {
        self.pawnio_amd_module = path;
        self
    }

    /// Sets the refresh interval for physical drive topology discovery (`\\.\PhysicalDrive0..15`).
    #[must_use]
    pub fn with_storage_topology_refresh_interval(mut self, interval: Option<Duration>) -> Self {
        self.storage_topology_refresh_interval = interval;
        self
    }

    /// Sets the refresh interval for SMART failure-prediction and drive temperature IOCTL probes.
    #[must_use]
    pub fn with_storage_health_refresh_interval(mut self, interval: Option<Duration>) -> Self {
        self.storage_health_refresh_interval = interval;
        self
    }

    /// Sets the per-category micro-cache TTL to coalesce duplicate calls within milliseconds.
    #[must_use]
    pub fn with_category_cache_ttl(mut self, ttl: Option<Duration>) -> Self {
        self.category_cache_ttl = ttl;
        self
    }

    /// Configures whether native network interface monitoring is enabled.
    #[must_use]
    pub fn with_network(mut self, enable: bool) -> Self {
        self.enable_network = enable;
        self
    }

    /// Sets custom per-category cache TTL overrides.
    #[must_use]
    pub fn with_category_ttls(mut self, ttls: CategoryCacheTtls) -> Self {
        self.category_cache_ttls = ttls;
        self
    }

    /// Enables adaptive per-category cache TTLs ([`CategoryCacheTtls::smart_defaults`]).
    #[must_use]
    pub fn with_smart_cache_defaults(mut self) -> Self {
        self.category_cache_ttls = CategoryCacheTtls::smart_defaults();
        self
    }

    /// Sets the refresh interval for Windows PDH `\GPU Engine(*)\Utilization Percentage` polling.
    #[must_use]
    pub fn with_gpu_engine_refresh_interval(mut self, interval: Option<Duration>) -> Self {
        self.gpu_engine_refresh_interval = interval;
        self
    }

    /// Configures thermal sampling mode (`Standard` or `Exact2`).
    #[must_use]
    pub fn with_thermal_sampling(mut self, mode: ThermalSamplingMode) -> Self {
        self.thermal_sampling = mode;
        self
    }

    /// Convenience toggle for `EXACT2` two-sample thermal averaging (`1 ms` apart).
    #[must_use]
    pub fn with_exact2_thermal(mut self, enable: bool) -> Self {
        self.thermal_sampling = if enable {
            ThermalSamplingMode::Exact2
        } else {
            ThermalSamplingMode::Standard
        };
        self
    }

    /// Controls whether `HardwareSnapshot::sensors` is populated by cloning category sensors.
    #[must_use]
    pub fn with_flatten_sensors(mut self, flatten: bool) -> Self {
        self.flatten_sensors = flatten;
        self
    }

    /// Enables or disables Windows PDH `\GPU Engine(*)\Utilization Percentage` counter tracking.
    #[must_use]
    pub fn with_gpu_engine_pdh(mut self, enable: bool) -> Self {
        self.enable_gpu_engine_pdh = enable;
        self
    }

    /// Sets the initial lifecycle operating mode (`Inactive`, `Waiting`, or `Active`).
    #[must_use]
    pub fn with_initial_state(mut self, state: MonitorState) -> Self {
        self.initial_state = state;
        self
    }

    /// Configures diagnostic [`crate::HardwareAlert`] thresholds.
    #[must_use]
    pub fn with_alert_thresholds(mut self, thresholds: AlertThresholds) -> Self {
        self.alert_thresholds = thresholds;
        self
    }

    /// Enables or disables diagnostic [`crate::HardwareAlert`] evaluation.
    #[must_use]
    pub fn with_alerts(mut self, enabled: bool) -> Self {
        self.alert_thresholds.enabled = enabled;
        self
    }

    /// Sets the per-provider circuit-breaker cooldown after 3 consecutive failures (`None` disables backoff).
    #[must_use]
    pub fn with_provider_failure_backoff(mut self, backoff: Option<Duration>) -> Self {
        self.provider_failure_backoff = backoff;
        self
    }

    /// Returns the effective cache TTL for `category` (category override or `category_cache_ttl`).
    #[must_use]
    pub const fn effective_category_ttl(&self, category: HardwareCategory) -> Option<Duration> {
        match self.category_cache_ttls.get(category) {
            Some(ttl) => Some(ttl),
            None => self.category_cache_ttl,
        }
    }
}
