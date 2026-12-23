//! Core monitoring engine and snapshot orchestration.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant, SystemTime};

use crate::config::{AlertThresholds, MonitorConfig, MonitorState};
use crate::error::ChlError;
use crate::metrics::MonitorMetrics;
use crate::providers::ProviderSet;
use crate::types::hardware::{ALL_CATEGORIES_MASK, sum_opt_watts};
use crate::types::{
    AlertEvidence, AlertSeverity, CpuSnapshot, DataFreshness, DataSource, GpuProcessMemory,
    GpuSnapshot, HardwareAlert, HardwareCapabilities, HardwareCategory, HardwareSnapshot,
    MemorySnapshot, NetworkSnapshot, ProcessInfo, QuickSummary, ReadingStatus, SensorReading,
    SensorUnit, StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};

/// Main entry point for querying hardware telemetry in CHL.
///
/// # Example
/// ```no_run
/// use chromatic_hardware::HardwareMonitor;
///
/// fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let mut monitor = HardwareMonitor::new()?;
///     let snapshot = monitor.read_all()?;
///     println!("RAM used: {} / {} bytes", snapshot.memory.used_physical_bytes, snapshot.memory.total_physical_bytes);
///     Ok(())
/// }
/// ```
pub struct HardwareMonitor {
    config: MonitorConfig,
    providers: Option<ProviderSet>,
    native_providers: bool,
    state: MonitorState,
    last_poll: Option<Instant>,
    last_fresh_snapshot: Option<Arc<HardwareSnapshot>>,
    cached_hit_snapshot: Option<Arc<HardwareSnapshot>>,
    cpu_cache: Option<(Instant, CpuSnapshot)>,
    memory_cache: Option<(Instant, MemorySnapshot)>,
    gpu_cache: Option<(Instant, GpuSnapshot)>,
    storage_cache: Option<(Instant, StorageSnapshot)>,
    network_cache: Option<(Instant, NetworkSnapshot)>,
    system_cache: Option<(Instant, SystemSnapshot)>,
    thermal_cache: Option<(Instant, ThermalSnapshot)>,
    breakers: [ProviderBreaker; 7],
    metrics: MonitorMetrics,
}

impl HardwareMonitor {
    /// Initializes a [`HardwareMonitor`] with [`MonitorConfig::default()`] and native OS providers
    /// in [`MonitorState::Active`].
    pub fn new() -> Result<Self, ChlError> {
        Self::with_config(MonitorConfig::default())
    }

    /// Creates a dormant [`HardwareMonitor`] in [`MonitorState::Inactive`] with near-`0 B` overhead.
    ///
    /// No OS handles, PDH queries, DXGI adapters, or vendor DLLs are opened until a query arrives
    /// or [`HardwareMonitor::set_state`] moves it to [`MonitorState::Active`].
    /// Calling a query directly from `Inactive` lazily wakes it up and pays cold-init latency on that call.
    pub fn new_inactive() -> Result<Self, ChlError> {
        Self::with_state(MonitorConfig::default(), MonitorState::Inactive)
    }

    /// Initializes a [`HardwareMonitor`] with custom config and an explicit initial [`MonitorState`].
    pub fn with_state(mut config: MonitorConfig, state: MonitorState) -> Result<Self, ChlError> {
        config.initial_state = state;
        Self::with_config(config)
    }

    /// Initializes a [`HardwareMonitor`] with the given [`MonitorConfig`] and native OS providers.
    pub fn with_config(config: MonitorConfig) -> Result<Self, ChlError> {
        config.alert_thresholds.validate()?;
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = config;
            return Err(ChlError::UnsupportedPlatform);
        }
        #[cfg(any(windows, target_os = "linux"))]
        match config.initial_state {
            MonitorState::Inactive => Ok(Self::new_dormant(config)),
            MonitorState::Active => {
                let providers = create_native_providers(&config)?;
                Ok(Self::with_providers_internal(
                    config,
                    providers,
                    true,
                    MonitorState::Active,
                ))
            }
        }
    }

    fn new_dormant(config: MonitorConfig) -> Self {
        Self {
            config,
            providers: None,
            native_providers: true,
            state: MonitorState::Inactive,
            last_poll: None,
            last_fresh_snapshot: None,
            cached_hit_snapshot: None,
            cpu_cache: None,
            memory_cache: None,
            gpu_cache: None,
            storage_cache: None,
            network_cache: None,
            system_cache: None,
            thermal_cache: None,
            breakers: std::array::from_fn(|_| ProviderBreaker::new()),
            metrics: MonitorMetrics::new(),
        }
    }

    /// Creates a validated [`HardwareMonitor`] from an explicit [`ProviderSet`].
    ///
    /// Useful for dependency injection, custom providers, and deterministic unit tests.
    /// Returns [`ChlError::InvalidConfig`] if `alert_thresholds` are invalid or if
    /// `config.initial_state` is [`MonitorState::Inactive`].
    pub fn with_providers(config: MonitorConfig, providers: ProviderSet) -> Result<Self, ChlError> {
        config.alert_thresholds.validate()?;
        if config.initial_state == MonitorState::Inactive {
            return Err(ChlError::InvalidConfig(
                "cannot initialize a custom-provider monitor in Inactive state".to_owned(),
            ));
        }
        Ok(Self::with_providers_internal(
            config,
            providers,
            false,
            MonitorState::Active,
        ))
    }

    /// Returns static platform and build-time telemetry capabilities for this monitor.
    #[must_use]
    pub fn capabilities(&self) -> HardwareCapabilities {
        let is_win = cfg!(windows);
        let is_linux = cfg!(target_os = "linux");
        let pawnio = cfg!(feature = "experimental-pawnio");
        HardwareCapabilities {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            cpu_temperature: is_linux || (is_win && pawnio),
            cpu_power_watts: is_linux || (is_win && pawnio),
            gpu_vendor_telemetry: is_win || is_linux,
            gpu_process_memory: is_win || is_linux,
            nvme_smart_health: is_win,
            battery_telemetry: is_win || is_linux,
            pawnio_compiled: pawnio,
            prometheus_enabled: cfg!(feature = "prometheus"),
        }
    }

    fn with_providers_internal(
        config: MonitorConfig,
        providers: ProviderSet,
        native_providers: bool,
        state: MonitorState,
    ) -> Self {
        Self {
            config,
            providers: Some(providers),
            native_providers,
            state,
            last_poll: None,
            last_fresh_snapshot: None,
            cached_hit_snapshot: None,
            cpu_cache: None,
            memory_cache: None,
            gpu_cache: None,
            storage_cache: None,
            network_cache: None,
            system_cache: None,
            thermal_cache: None,
            breakers: std::array::from_fn(|_| ProviderBreaker::new()),
            metrics: MonitorMetrics::new(),
        }
    }

    /// Returns the current lifecycle operating state (`Inactive` or `Active`).
    #[must_use]
    pub fn state(&self) -> MonitorState {
        self.state
    }

    /// Transitions the monitor between [`MonitorState::Inactive`] and [`MonitorState::Active`].
    ///
    /// - Transitioning to [`MonitorState::Inactive`] clears internal caches and drops native
    ///   providers/OS handles without touching the host process working set (`EmptyWorkingSet`).
    ///   Returns [`ChlError::InvalidConfig`] on monitors constructed via `with_providers()`,
    ///   since custom providers cannot be reconstructed on wake; call [`Self::clear_caches`] instead.
    /// - Transitioning to [`MonitorState::Active`] ensures providers are initialized and ready.
    pub fn set_state(&mut self, state: MonitorState) -> Result<(), ChlError> {
        match state {
            MonitorState::Inactive => {
                if !self.native_providers {
                    return Err(ChlError::InvalidConfig(
                        "cannot transition a custom-provider monitor to Inactive; call clear_caches() instead".to_owned(),
                    ));
                }
                self.providers = None;
                for b in &mut self.breakers {
                    b.reset();
                }
                self.clear_caches();
                self.state = MonitorState::Inactive;
                Ok(())
            }
            MonitorState::Active => {
                if self.providers.is_none() {
                    self.providers = Some(create_native_providers(&self.config)?);
                }
                self.state = MonitorState::Active;
                Ok(())
            }
        }
    }

    fn ensure_providers_ready(&mut self) -> Result<&mut ProviderSet, ChlError> {
        if self.providers.is_none() {
            self.providers = Some(create_native_providers(&self.config)?);
        }
        self.state = MonitorState::Active;
        Ok(self
            .providers
            .as_mut()
            .expect("providers initialized above"))
    }

    fn poll_with_breaker<T>(
        &mut self,
        category: HardwareCategory,
        op: impl FnOnce(&mut ProviderSet, bool) -> Result<T, ChlError>,
    ) -> PollOutcome<T> {
        let idx = breaker_index(category);
        let backoff = self.config.provider_failure_backoff;
        if let Some(cached_err) = self.breakers[idx].check_open(backoff) {
            return PollOutcome::BreakerOpen(cached_err);
        }
        if self.providers.is_none() {
            match create_native_providers(&self.config) {
                Ok(providers) => self.providers = Some(providers),
                Err(err) => return PollOutcome::Failed(err),
            }
        }
        self.state = MonitorState::Active;
        let include_processes = self.config.include_processes;
        let res = {
            let providers = self
                .providers
                .as_mut()
                .expect("providers initialized above");
            op(providers, include_processes)
        };
        match res {
            Ok(val) => {
                self.breakers[idx].record_success();
                PollOutcome::Ok(val)
            }
            Err(err) => {
                self.breakers[idx].record_failure(&err, backoff);
                PollOutcome::Failed(err)
            }
        }
    }

    /// Returns internal latency and cache hit/miss instrumentation across all providers.
    #[must_use]
    pub fn metrics(&self) -> &MonitorMetrics {
        &self.metrics
    }

    /// Resets accumulated performance instrumentation counters and latency windows.
    pub fn reset_metrics(&mut self) {
        self.metrics.reset();
    }

    /// Clears internal snapshot caches while keeping providers initialized and open circuit breakers intact.
    ///
    /// Does **not** touch the host process working set (`EmptyWorkingSet`).
    pub fn clear_caches(&mut self) {
        self.last_poll = None;
        self.last_fresh_snapshot = None;
        self.cached_hit_snapshot = None;
        self.cpu_cache = None;
        self.memory_cache = None;
        self.gpu_cache = None;
        self.storage_cache = None;
        self.network_cache = None;
        self.system_cache = None;
        self.thermal_cache = None;
        if let Some(providers) = self.providers.as_mut() {
            providers.cpu.clear_caches();
            providers.memory.clear_caches();
            providers.gpu.clear_caches();
            providers.storage.clear_caches();
            providers.network.clear_caches();
            providers.system.clear_caches();
            providers.thermal.clear_caches();
        }
    }

    /// Clears internal snapshot caches and manually asks Windows to trim cold pages via
    /// `EmptyWorkingSet(GetCurrentProcess())`.
    ///
    /// # Warning
    /// On Windows, `EmptyWorkingSet` trims working-set pages across the **entire host process**
    /// (not just CHL buffers), which can induce hard/soft page-fault micro-stutters on latency-sensitive
    /// render loops or games. Prefer calling this explicitly only in background tray apps when idle;
    /// [`Self::clear_caches`] and [`MonitorState::Inactive`] do **not** call `EmptyWorkingSet`.
    pub fn trim_memory(&mut self) {
        self.clear_caches();

        #[cfg(windows)]
        {
            use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
            use windows::Win32::System::Threading::GetCurrentProcess;
            // SAFETY: `GetCurrentProcess()` returns the pseudo-handle for this process.
            let _ = unsafe { EmptyWorkingSet(GetCurrentProcess()) };
        }
    }

    /// Returns a reference to the active configuration.
    #[must_use]
    pub fn config(&self) -> &MonitorConfig {
        &self.config
    }

    /// Polls all hardware categories and returns a shared, zero-clone `Arc<HardwareSnapshot>`.
    ///
    /// When [`MonitorConfig::min_refresh_interval`] is set and still active, consecutive calls
    /// reuse the same [`Arc`] allocation with [`DataFreshness::Cached`] and zero heap copies.
    pub fn read_all_shared(&mut self) -> Result<Arc<HardwareSnapshot>, ChlError> {
        let _ = self.ensure_providers_ready()?;
        if let (Some(min_interval), Some(last)) = (self.config.min_refresh_interval, self.last_poll)
            && last.elapsed() < min_interval
        {
            if let Some(hit) = &self.cached_hit_snapshot {
                self.metrics.read_all.record_hit();
                return Ok(Arc::clone(hit));
            }
            if let Some(fresh) = &self.last_fresh_snapshot {
                let mut cached_snap = (**fresh).clone();
                cached_snap.freshness = DataFreshness::Cached;
                let hit = Arc::new(cached_snap);
                self.cached_hit_snapshot = Some(Arc::clone(&hit));
                self.metrics.read_all.record_hit();
                return Ok(hit);
            }
        }

        let t0 = Instant::now();
        let (cpu, cpu_cached) = self.cpu_inner();
        let (memory, mem_cached) = self.memory_inner();
        let (gpu, gpu_cached) = self.gpu_inner();
        let (storage, storage_cached) = self.storage_inner();
        let (network, net_cached) = self.network_inner();
        let (system, sys_cached) = self.system_inner();
        let (thermal, therm_cached) = self.thermal_inner();
        let any_cached = cpu_cached
            || mem_cached
            || gpu_cached
            || storage_cached
            || net_cached
            || sys_cached
            || therm_cached;

        let sensors = if self.config.flatten_sensors {
            flatten_category_sensors(&cpu, &memory, &gpu, &storage, &network, &system, &thermal)
        } else {
            Vec::new()
        };

        let alerts = collect_hardware_alerts(&memory, &storage, &self.config.alert_thresholds);

        let arc = Arc::new(HardwareSnapshot {
            timestamp: SystemTime::now(),
            freshness: if any_cached {
                DataFreshness::Cached
            } else {
                DataFreshness::Fresh
            },
            cpu,
            memory,
            gpu,
            storage,
            network,
            system,
            thermal,
            alerts,
            sensors,
            queried_mask: ALL_CATEGORIES_MASK,
        });

        if self
            .config
            .min_refresh_interval
            .is_some_and(|i| !i.is_zero())
        {
            self.last_poll = Some(Instant::now());
            self.cached_hit_snapshot =
                (arc.freshness == DataFreshness::Cached).then(|| Arc::clone(&arc));
            self.last_fresh_snapshot = Some(Arc::clone(&arc));
        } else {
            self.last_poll = None;
            self.last_fresh_snapshot = None;
            self.cached_hit_snapshot = None;
        }
        self.metrics
            .read_all
            .record_miss(t0.elapsed().as_micros() as u64, false);

        Ok(arc)
    }

    /// Polls only the requested `categories`, avoiding OS queries for unselected subsystems.
    ///
    /// Unselected categories in the returned [`HardwareSnapshot`] carry empty default values and
    /// are excluded from `sensors`.
    pub fn read_selected(
        &mut self,
        categories: &[HardwareCategory],
    ) -> Result<HardwareSnapshot, ChlError> {
        let _ = self.ensure_providers_ready()?;
        let want = |cat: HardwareCategory| categories.contains(&cat);
        let want_cpu = want(HardwareCategory::Cpu);
        let want_mem = want(HardwareCategory::Memory);
        let want_gpu = want(HardwareCategory::Gpu);
        let want_storage = want(HardwareCategory::Storage);
        let want_net = want(HardwareCategory::Network);
        let want_sys = want(HardwareCategory::System);
        let want_therm = want(HardwareCategory::Thermal);

        let (cpu, cpu_c) = if want_cpu {
            self.cpu_inner()
        } else {
            (CpuSnapshot::default(), false)
        };
        let (memory, mem_c) = if want_mem {
            self.memory_inner()
        } else {
            (MemorySnapshot::default(), false)
        };
        let (gpu, gpu_c) = if want_gpu {
            self.gpu_inner()
        } else {
            (GpuSnapshot::default(), false)
        };
        let (storage, stor_c) = if want_storage {
            self.storage_inner()
        } else {
            (StorageSnapshot::default(), false)
        };
        let (network, net_c) = if want_net {
            self.network_inner()
        } else {
            (NetworkSnapshot::default(), false)
        };
        let (system, sys_c) = if want_sys {
            self.system_inner()
        } else {
            (SystemSnapshot::default(), false)
        };
        let (thermal, therm_c) = if want_therm {
            self.thermal_inner()
        } else {
            (ThermalSnapshot::default(), false)
        };

        let any_cached = cpu_c || mem_c || gpu_c || stor_c || net_c || sys_c || therm_c;
        let sensors = if self.config.flatten_sensors {
            flatten_category_sensors(&cpu, &memory, &gpu, &storage, &network, &system, &thermal)
        } else {
            Vec::new()
        };

        let alerts = if want_mem || want_storage {
            collect_hardware_alerts(&memory, &storage, &self.config.alert_thresholds)
        } else {
            Vec::new()
        };

        let queried_mask = (u8::from(want_cpu))
            | (u8::from(want_mem) << 1)
            | (u8::from(want_gpu) << 2)
            | (u8::from(want_storage) << 3)
            | (u8::from(want_net) << 4)
            | (u8::from(want_sys) << 5)
            | (u8::from(want_therm) << 6);

        Ok(HardwareSnapshot {
            timestamp: SystemTime::now(),
            freshness: if any_cached {
                DataFreshness::Cached
            } else {
                DataFreshness::Fresh
            },
            cpu,
            memory,
            gpu,
            storage,
            network,
            system,
            thermal,
            alerts,
            sensors,
            queried_mask,
        })
    }

    /// Polls all hardware categories and returns a unified [`HardwareSnapshot`].
    ///
    /// If [`MonitorConfig::min_refresh_interval`] is set and has not yet elapsed since the
    /// previous `read_all()` call, the cached snapshot is returned without re-querying OS APIs.
    ///
    /// Individual provider errors are isolated into degraded snapshots with
    /// [`crate::ReadingStatus::QueryFailed`] / [`crate::ReadingStatus::AccessDenied`] readings
    /// so one failing subsystem never prevents other sensors from being read.
    pub fn read_all(&mut self) -> Result<HardwareSnapshot, ChlError> {
        self.read_all_shared()
            .map(|arc| Arc::try_unwrap(arc).unwrap_or_else(|shared| (*shared).clone()))
    }

    /// Queries only CPU identification, utilization, and frequency.
    pub fn cpu(&mut self) -> CpuSnapshot {
        self.cpu_inner().0
    }

    fn cpu_inner(&mut self) -> (CpuSnapshot, bool) {
        let ttl = self.config.effective_category_ttl(HardwareCategory::Cpu);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.cpu_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.cpu.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) =
            match self.poll_with_breaker(HardwareCategory::Cpu, |p, _| p.cpu.read()) {
                PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
                PollOutcome::Failed(err) => {
                    let mut empty = CpuSnapshot::default();
                    empty.sensors.push(provider_error_reading(
                        "cpu.provider.status",
                        "CPU Provider",
                        HardwareCategory::Cpu,
                        &err,
                    ));
                    (empty, true, true, false)
                }
                PollOutcome::BreakerOpen(err) => {
                    let mut empty = CpuSnapshot::default();
                    empty.sensors.push(provider_error_reading(
                        "cpu.provider.status",
                        "CPU Provider",
                        HardwareCategory::Cpu,
                        &err,
                    ));
                    (empty, false, true, false)
                }
            };
        if record_miss {
            self.metrics
                .cpu
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.cpu_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Queries only physical and virtual memory metrics.
    pub fn memory(&mut self) -> MemorySnapshot {
        self.memory_inner().0
    }

    fn memory_inner(&mut self) -> (MemorySnapshot, bool) {
        let ttl = self.config.effective_category_ttl(HardwareCategory::Memory);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.memory_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.memory.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) =
            match self.poll_with_breaker(HardwareCategory::Memory, |p, _| p.memory.read()) {
                PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
                PollOutcome::Failed(err) => {
                    let mut empty = MemorySnapshot::default();
                    empty.sensors.push(provider_error_reading(
                        "memory.provider.status",
                        "Memory Provider",
                        HardwareCategory::Memory,
                        &err,
                    ));
                    (empty, true, true, false)
                }
                PollOutcome::BreakerOpen(err) => {
                    let mut empty = MemorySnapshot::default();
                    empty.sensors.push(provider_error_reading(
                        "memory.provider.status",
                        "Memory Provider",
                        HardwareCategory::Memory,
                        &err,
                    ));
                    (empty, false, true, false)
                }
            };
        if record_miss {
            self.metrics
                .memory
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.memory_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Queries only GPU adapter information, memory usage, and engine utilization.
    pub fn gpu(&mut self) -> GpuSnapshot {
        self.gpu_inner().0
    }

    fn gpu_inner(&mut self) -> (GpuSnapshot, bool) {
        let ttl = self.config.effective_category_ttl(HardwareCategory::Gpu);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.gpu_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.gpu.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) =
            match self.poll_with_breaker(HardwareCategory::Gpu, |p, _| p.gpu.read()) {
                PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
                PollOutcome::Failed(err) => (
                    GpuSnapshot {
                        adapters: Vec::new(),
                        sensors: vec![provider_error_reading(
                            "gpu.provider.status",
                            "GPU Provider",
                            HardwareCategory::Gpu,
                            &err,
                        )],
                    },
                    true,
                    true,
                    false,
                ),
                PollOutcome::BreakerOpen(err) => (
                    GpuSnapshot {
                        adapters: Vec::new(),
                        sensors: vec![provider_error_reading(
                            "gpu.provider.status",
                            "GPU Provider",
                            HardwareCategory::Gpu,
                            &err,
                        )],
                    },
                    false,
                    true,
                    false,
                ),
            };
        if record_miss {
            self.metrics
                .gpu
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.gpu_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Queries only physical disks, logical volumes, and accessible SMART/NVMe probes.
    pub fn storage(&mut self) -> StorageSnapshot {
        self.storage_inner().0
    }

    fn storage_inner(&mut self) -> (StorageSnapshot, bool) {
        let ttl = self
            .config
            .effective_category_ttl(HardwareCategory::Storage);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.storage_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.storage.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) =
            match self.poll_with_breaker(HardwareCategory::Storage, |p, _| p.storage.read()) {
                PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
                PollOutcome::Failed(err) => (
                    StorageSnapshot {
                        physical_disks: Vec::new(),
                        volumes: Vec::new(),
                        sensors: vec![provider_error_reading(
                            "storage.provider.status",
                            "Storage Provider",
                            HardwareCategory::Storage,
                            &err,
                        )],
                    },
                    true,
                    true,
                    false,
                ),
                PollOutcome::BreakerOpen(err) => (
                    StorageSnapshot {
                        physical_disks: Vec::new(),
                        volumes: Vec::new(),
                        sensors: vec![provider_error_reading(
                            "storage.provider.status",
                            "Storage Provider",
                            HardwareCategory::Storage,
                            &err,
                        )],
                    },
                    false,
                    true,
                    false,
                ),
            };
        if record_miss {
            self.metrics
                .storage
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.storage_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Queries network interface statistics, link speeds, and live throughput.
    pub fn network(&mut self) -> NetworkSnapshot {
        self.network_inner().0
    }

    fn network_inner(&mut self) -> (NetworkSnapshot, bool) {
        let ttl = self
            .config
            .effective_category_ttl(HardwareCategory::Network);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.network_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.network.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) =
            match self.poll_with_breaker(HardwareCategory::Network, |p, _| p.network.read()) {
                PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
                PollOutcome::Failed(err) => (
                    NetworkSnapshot {
                        interfaces: Vec::new(),
                        total_download_bytes_per_sec: None,
                        total_upload_bytes_per_sec: None,
                        sensors: vec![provider_error_reading(
                            "network.provider.status",
                            "Network Provider",
                            HardwareCategory::Network,
                            &err,
                        )],
                    },
                    true,
                    true,
                    false,
                ),
                PollOutcome::BreakerOpen(err) => (
                    NetworkSnapshot {
                        interfaces: Vec::new(),
                        total_download_bytes_per_sec: None,
                        total_upload_bytes_per_sec: None,
                        sensors: vec![provider_error_reading(
                            "network.provider.status",
                            "Network Provider",
                            HardwareCategory::Network,
                            &err,
                        )],
                    },
                    false,
                    true,
                    false,
                ),
            };
        if record_miss {
            self.metrics
                .network
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.network_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Queries general system information, OS metadata, SMBIOS identity, and uptime.
    pub fn system(&mut self) -> SystemSnapshot {
        self.system_inner().0
    }

    fn system_inner(&mut self) -> (SystemSnapshot, bool) {
        let ttl = self.config.effective_category_ttl(HardwareCategory::System);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.system_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.system.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) = match self
            .poll_with_breaker(HardwareCategory::System, |p, include_proc| {
                p.system.read(include_proc)
            }) {
            PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
            PollOutcome::Failed(err) => {
                let mut empty = SystemSnapshot::default();
                empty.sensors.push(provider_error_reading(
                    "system.provider.status",
                    "System Provider",
                    HardwareCategory::System,
                    &err,
                ));
                (empty, true, true, false)
            }
            PollOutcome::BreakerOpen(err) => {
                let mut empty = SystemSnapshot::default();
                empty.sensors.push(provider_error_reading(
                    "system.provider.status",
                    "System Provider",
                    HardwareCategory::System,
                    &err,
                ));
                (empty, false, true, false)
            }
        };
        if record_miss {
            self.metrics
                .system
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.system_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Queries documented user-mode thermal interfaces (such as ACPI thermal zones).
    pub fn thermal(&mut self) -> ThermalSnapshot {
        self.thermal_inner().0
    }

    fn thermal_inner(&mut self) -> (ThermalSnapshot, bool) {
        let ttl = self
            .config
            .effective_category_ttl(HardwareCategory::Thermal);
        if let (Some(ttl), Some((ts, cached))) = (ttl, &self.thermal_cache)
            && ts.elapsed() < ttl
        {
            self.metrics.thermal.record_hit();
            return (cached.clone(), true);
        }
        let t0 = Instant::now();
        let (snap, record_miss, is_err, cacheable) =
            match self.poll_with_breaker(HardwareCategory::Thermal, |p, _| p.thermal.read()) {
                PollOutcome::Ok(snapshot) => (snapshot, true, false, true),
                PollOutcome::Failed(err) => (
                    ThermalSnapshot {
                        sensors: vec![provider_error_reading(
                            "thermal.provider.status",
                            "Thermal Provider",
                            HardwareCategory::Thermal,
                            &err,
                        )],
                    },
                    true,
                    true,
                    false,
                ),
                PollOutcome::BreakerOpen(err) => (
                    ThermalSnapshot {
                        sensors: vec![provider_error_reading(
                            "thermal.provider.status",
                            "Thermal Provider",
                            HardwareCategory::Thermal,
                            &err,
                        )],
                    },
                    false,
                    true,
                    false,
                ),
            };
        if record_miss {
            self.metrics
                .thermal
                .record_miss(t0.elapsed().as_micros() as u64, is_err);
        }
        if cacheable && ttl.is_some() {
            self.thermal_cache = Some((Instant::now(), snap.clone()));
        }
        (snap, false)
    }

    /// Enumerates active OS processes on demand.
    pub fn processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        self.ensure_providers_ready()?.system.read_processes()
    }

    /// Returns the top `limit` processes sorted by working set memory usage descending.
    pub fn top_processes_by_memory(&mut self, limit: usize) -> Result<Vec<ProcessInfo>, ChlError> {
        let mut procs = self.processes()?;
        procs.sort_by_key(|a| std::cmp::Reverse(a.memory_bytes.unwrap_or(0)));
        procs.truncate(limit);
        Ok(procs)
    }

    /// Returns the top `limit` processes sorted by dedicated GPU VRAM usage descending (on demand).
    pub fn top_gpu_processes(&mut self, limit: usize) -> Result<Vec<GpuProcessMemory>, ChlError> {
        let providers = self.ensure_providers_ready()?;
        let mut list = providers.gpu.read_gpu_processes()?;
        list.truncate(limit);
        Ok(list)
    }

    /// 1-liner: queries only the GPU subsystem and returns primary GPU power draw in Watts.
    #[must_use]
    pub fn gpu_power_watts(&mut self) -> Option<f64> {
        self.gpu().power_watts()
    }

    /// 1-liner: queries only the GPU subsystem and sums available Watts across physical GPUs.
    #[must_use]
    pub fn total_gpu_power_watts(&mut self) -> Option<f64> {
        self.gpu().total_power_watts()
    }

    /// 1-liner: queries only the GPU subsystem and returns primary GPU temperature in Celsius.
    #[must_use]
    pub fn gpu_temp_celsius(&mut self) -> Option<f64> {
        self.gpu().temperature_celsius()
    }

    /// 1-liner: queries only the GPU subsystem and returns primary GPU utilization percentage.
    #[must_use]
    pub fn gpu_usage_percent(&mut self) -> Option<f64> {
        self.gpu().utilization_percent()
    }

    /// 1-liner: queries only the CPU subsystem and returns CPU package power draw in Watts
    /// (Linux `powercap` RAPL, or Windows `experimental-pawnio` when available).
    #[must_use]
    pub fn cpu_power_watts(&mut self) -> Option<f64> {
        self.cpu().package_power_watts
    }

    /// 1-liner: queries only the CPU subsystem and returns CPU package temperature in Celsius
    /// (Linux `hwmon`, or Windows `experimental-pawnio` when available).
    #[must_use]
    pub fn cpu_temp_celsius(&mut self) -> Option<f64> {
        self.cpu().package_temperature_celsius
    }

    /// 1-liner: queries only the CPU subsystem and returns total CPU utilization percentage.
    #[must_use]
    pub fn cpu_usage_percent(&mut self) -> Option<f64> {
        self.cpu().total_utilization_percent
    }

    /// 1-liner: queries only memory and returns physical RAM utilization percentage (`0.0..=100.0`),
    /// or `None` if memory telemetry failed (never returns a fabricated `0.0`).
    #[must_use]
    pub fn memory_usage_percent(&mut self) -> Option<f64> {
        let mem = self.memory();
        (mem.is_ok() && mem.total_physical_bytes > 0).then_some(mem.utilization_percent)
    }

    /// 1-liner: queries only CPU + GPU and sums directly measured power draw in Watts (`cpu + gpu`).
    ///
    /// Returns `None` when neither subsystem reports power; excludes unmeasured system rails.
    #[must_use]
    pub fn measured_power_watts(&mut self) -> Option<f64> {
        sum_opt_watts(self.cpu_power_watts(), self.total_gpu_power_watts())
    }

    /// Polls **only** CPU, memory, and GPU and returns a minimal flat [`QuickSummary`] for overlays/HUDs.
    ///
    /// Skips storage, network, SMBIOS/system, and ACPI thermal queries completely.
    #[must_use]
    pub fn quick_summary(&mut self) -> QuickSummary {
        let cpu = self.cpu();
        let mem = self.memory();
        let gpu = self.gpu();

        let mem_ok = mem.is_ok() && mem.total_physical_bytes > 0;
        let cpu_watts = cpu.package_power_watts;
        let gpu_watts = gpu.power_watts();
        let total_gpu_watts = gpu.total_power_watts();

        QuickSummary {
            cpu_usage_percent: cpu.total_utilization_percent,
            cpu_temp_celsius: cpu.package_temperature_celsius,
            cpu_power_watts: cpu_watts,
            memory_usage_percent: mem_ok.then_some(mem.utilization_percent),
            memory_used_gib: mem_ok.then_some(mem.used_physical_bytes as f64 / 1_073_741_824.0),
            gpu_usage_percent: gpu.utilization_percent(),
            gpu_temp_celsius: gpu.temperature_celsius(),
            gpu_power_watts: gpu_watts,
            measured_power_watts: sum_opt_watts(cpu_watts, total_gpu_watts),
        }
    }
}

struct PublishedSnapshot {
    captured_at: Instant,
    latest: Arc<HardwareSnapshot>,
    cached: OnceLock<Arc<HardwareSnapshot>>,
}

impl PublishedSnapshot {
    fn new(captured_at: Instant, latest: Arc<HardwareSnapshot>) -> Self {
        Self {
            captured_at,
            latest,
            cached: OnceLock::new(),
        }
    }

    fn cached_arc(&self) -> Arc<HardwareSnapshot> {
        if self.latest.freshness == DataFreshness::Cached {
            return Arc::clone(&self.latest);
        }
        Arc::clone(self.cached.get_or_init(|| {
            let mut c = (*self.latest).clone();
            c.freshness = DataFreshness::Cached;
            Arc::new(c)
        }))
    }
}

/// Thread-safe, single-flight wrapper around [`HardwareMonitor`].
///
/// Multiple worker or UI threads can hold `&SharedMonitor` (or `Arc<SharedMonitor>`) and poll
/// concurrently; with `min_refresh_interval` or `category_cache_ttl` enabled, simultaneous bursts
/// coalesce cleanly onto a shared [`Arc<HardwareSnapshot>`] with zero snapshot cloning.
///
/// # Example
/// ```no_run
/// use std::sync::Arc;
/// use chromatic_hardware::SharedMonitor;
///
/// let monitor = Arc::new(SharedMonitor::new()?);
/// let snap = monitor.read_all()?;
/// println!("GPU W: {:?}", snap.gpu_power_watts());
/// # Ok::<(), chromatic_hardware::ChlError>(())
/// ```
pub struct SharedMonitor {
    inner: Mutex<HardwareMonitor>,
    latest_snapshot: RwLock<Option<PublishedSnapshot>>,
    latest_summary: RwLock<Option<(Instant, QuickSummary)>>,
    min_refresh_interval: Option<Duration>,
    fast_path_hits: AtomicU64,
}

impl SharedMonitor {
    fn from_monitor(monitor: HardwareMonitor) -> Self {
        let min_refresh_interval = monitor.config().min_refresh_interval;
        Self {
            inner: Mutex::new(monitor),
            latest_snapshot: RwLock::new(None),
            latest_summary: RwLock::new(None),
            min_refresh_interval,
            fast_path_hits: AtomicU64::new(0),
        }
    }

    /// Initializes a [`SharedMonitor`] with [`MonitorConfig::default()`].
    pub fn new() -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::new()?))
    }

    /// Creates a dormant [`SharedMonitor`] in [`MonitorState::Inactive`] with near-`0 B` overhead.
    pub fn new_inactive() -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::new_inactive()?))
    }

    /// Initializes a [`SharedMonitor`] with custom config and explicit initial [`MonitorState`].
    pub fn with_state(config: MonitorConfig, state: MonitorState) -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::with_state(
            config, state,
        )?))
    }

    /// Initializes a [`SharedMonitor`] with custom [`MonitorConfig`].
    pub fn with_config(config: MonitorConfig) -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::with_config(config)?))
    }

    /// Creates a validated [`SharedMonitor`] from an explicit [`ProviderSet`].
    pub fn with_providers(config: MonitorConfig, providers: ProviderSet) -> Result<Self, ChlError> {
        Ok(Self::from_monitor(HardwareMonitor::with_providers(
            config, providers,
        )?))
    }

    /// Returns static platform and build-time telemetry capabilities for this monitor.
    #[must_use]
    pub fn capabilities(&self) -> HardwareCapabilities {
        self.lock().capabilities()
    }

    fn lock(&self) -> MutexGuard<'_, HardwareMonitor> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read_latest(&self) -> RwLockReadGuard<'_, Option<PublishedSnapshot>> {
        self.latest_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
    }

    fn write_latest(&self) -> RwLockWriteGuard<'_, Option<PublishedSnapshot>> {
        self.latest_snapshot
            .write()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Returns the most recently published [`Arc<HardwareSnapshot>`] without blocking active polls.
    ///
    /// Ideal for high-FPS overlays, UI render loops, or concurrent readers that must never stall
    /// behind an in-flight storage/GPU poll. Returns `None` before the first [`Self::read_all`] or
    /// after caches are cleared via `clear_caches()`, `trim_memory()`, or `set_state(Inactive)`.
    #[must_use]
    pub fn latest_snapshot(&self) -> Option<Arc<HardwareSnapshot>> {
        self.read_latest()
            .as_ref()
            .map(|pub_snap| Arc::clone(&pub_snap.latest))
    }

    /// Polls all subsystems, returning a zero-clone shared [`Arc<HardwareSnapshot>`].
    ///
    /// When `min_refresh_interval` is configured and the cached snapshot is still fresh,
    /// readers take only a non-blocking `RwLock::read()` and never contend on the polling `Mutex`,
    /// always returning [`DataFreshness::Cached`].
    pub fn read_all(&self) -> Result<Arc<HardwareSnapshot>, ChlError> {
        let active_interval = self.min_refresh_interval.filter(|i| !i.is_zero());
        if let Some(interval) = active_interval {
            let latest = self.read_latest();
            if let Some(pub_snap) = latest.as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(pub_snap.cached_arc());
            }
        }

        // Strict lock order: always acquire `inner` before `latest_snapshot` so concurrent
        // `read_all()`, `clear_caches()`, `set_state()`, and `trim_memory()` cannot resurrect
        // stale snapshots or invert publication order.
        let mut inner = self.lock();

        // Double-checked locking: coalesce burst waiters onto the snapshot just published by
        // the winning thread without entering `read_all_shared()`, cloning twice, taking
        // `write_latest()`, or degrading `latest_snapshot().freshness` from Fresh to Cached.
        if let Some(interval) = active_interval {
            let latest = self.read_latest();
            if let Some(pub_snap) = latest.as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                drop(inner);
                return Ok(pub_snap.cached_arc());
            }
        }

        let misses_before = inner.metrics().read_all.cache_misses;
        let snap = inner.read_all_shared()?;
        // Only skip republishing when `read_all_shared()` served a whole-interval
        // `min_refresh_interval` cache hit; partial polls where some categories hit
        // `category_cache_ttl` MUST still advance `latest_snapshot()` and `captured_at`.
        if inner.metrics().read_all.cache_misses == misses_before && self.read_latest().is_some() {
            return Ok(snap);
        }

        let captured_at = Instant::now();
        let old = {
            let mut guard = self.write_latest();
            guard.replace(PublishedSnapshot::new(captured_at, Arc::clone(&snap)))
        };
        drop(inner);
        drop(old);
        Ok(snap)
    }

    /// Polls only the requested hardware categories.
    pub fn read_selected(
        &self,
        categories: &[HardwareCategory],
    ) -> Result<HardwareSnapshot, ChlError> {
        self.lock().read_selected(categories)
    }

    /// Queries CPU telemetry.
    #[must_use]
    pub fn cpu(&self) -> CpuSnapshot {
        self.lock().cpu()
    }

    /// Queries memory telemetry.
    #[must_use]
    pub fn memory(&self) -> MemorySnapshot {
        self.lock().memory()
    }

    /// Queries GPU telemetry.
    #[must_use]
    pub fn gpu(&self) -> GpuSnapshot {
        self.lock().gpu()
    }

    /// Queries storage telemetry.
    #[must_use]
    pub fn storage(&self) -> StorageSnapshot {
        self.lock().storage()
    }

    /// Queries network telemetry.
    #[must_use]
    pub fn network(&self) -> NetworkSnapshot {
        self.lock().network()
    }

    /// Queries system telemetry.
    #[must_use]
    pub fn system(&self) -> SystemSnapshot {
        self.lock().system()
    }

    /// Queries thermal telemetry.
    #[must_use]
    pub fn thermal(&self) -> ThermalSnapshot {
        self.lock().thermal()
    }

    /// Returns a snapshot of internal latency and cache hit/miss counters, including
    /// non-blocking [`SharedMonitor::read_all`] fast-path hits.
    #[must_use]
    pub fn metrics(&self) -> MonitorMetrics {
        let inner = self.lock();
        let mut metrics = inner.metrics().clone();
        let fast_hits = self.fast_path_hits.load(Ordering::Acquire);
        metrics.read_all.calls = metrics.read_all.calls.saturating_add(fast_hits);
        metrics.read_all.cache_hits = metrics.read_all.cache_hits.saturating_add(fast_hits);
        metrics
    }

    /// Resets accumulated instrumentation counters.
    pub fn reset_metrics(&self) {
        let mut inner = self.lock();
        inner.reset_metrics();
        self.fast_path_hits.swap(0, Ordering::AcqRel);
    }

    /// Consistently clears published snapshot and summary caches under a single lock order
    /// (`latest_snapshot` -> `latest_summary`).
    fn clear_published_caches(&self) -> Option<PublishedSnapshot> {
        let old = self.write_latest().take();
        *self
            .latest_summary
            .write()
            .unwrap_or_else(|e| e.into_inner()) = None;
        old
    }

    /// Clears internal snapshot caches and published `latest_snapshot()` while keeping providers
    /// initialized and open circuit breakers intact. Does **not** call `EmptyWorkingSet`.
    pub fn clear_caches(&self) {
        let mut inner = self.lock();
        inner.clear_caches();
        let old = self.clear_published_caches();
        drop(inner);
        drop(old);
    }

    /// Clears internal snapshot caches and manually asks Windows to trim cold pages via
    /// `EmptyWorkingSet(GetCurrentProcess())`.
    ///
    /// # Warning
    /// On Windows, `EmptyWorkingSet` trims working-set pages across the **entire host process**
    /// (not just CHL buffers), which can induce hard/soft page-fault micro-stutters on latency-sensitive
    /// render loops or games. Prefer calling this explicitly only in background tray apps when idle;
    /// [`Self::clear_caches`] and [`MonitorState::Inactive`] do **not** call `EmptyWorkingSet`.
    pub fn trim_memory(&self) {
        let mut inner = self.lock();
        inner.trim_memory();
        let old = self.clear_published_caches();
        drop(inner);
        drop(old);
    }

    /// Returns the current lifecycle operating mode (`Inactive` or `Active`).
    #[must_use]
    pub fn state(&self) -> MonitorState {
        self.lock().state()
    }

    /// Transitions the monitor between [`MonitorState::Inactive`] and [`MonitorState::Active`].
    pub fn set_state(&self, state: MonitorState) -> Result<(), ChlError> {
        let mut inner = self.lock();
        let res = inner.set_state(state);
        let old = if res.is_ok() && matches!(state, MonitorState::Inactive) {
            self.clear_published_caches()
        } else {
            None
        };
        drop(inner);
        drop(old);
        res
    }

    /// 1-liner: queries only GPU telemetry and returns primary GPU power draw in Watts.
    #[must_use]
    pub fn gpu_power_watts(&self) -> Option<f64> {
        self.lock().gpu_power_watts()
    }

    /// 1-liner: queries only GPU telemetry and sums available Watts across physical GPUs.
    #[must_use]
    pub fn total_gpu_power_watts(&self) -> Option<f64> {
        self.lock().total_gpu_power_watts()
    }

    /// 1-liner: queries only GPU telemetry and returns primary GPU temperature in Celsius.
    #[must_use]
    pub fn gpu_temp_celsius(&self) -> Option<f64> {
        self.lock().gpu_temp_celsius()
    }

    /// 1-liner: queries only GPU telemetry and returns primary GPU utilization percentage.
    #[must_use]
    pub fn gpu_usage_percent(&self) -> Option<f64> {
        self.lock().gpu_usage_percent()
    }

    /// 1-liner: queries only CPU telemetry and returns CPU package power draw in Watts
    /// (Linux `powercap` RAPL, or Windows `experimental-pawnio` when available).
    #[must_use]
    pub fn cpu_power_watts(&self) -> Option<f64> {
        self.lock().cpu_power_watts()
    }

    /// 1-liner: queries only CPU telemetry and returns CPU package temperature in Celsius
    /// (Linux `hwmon`, or Windows `experimental-pawnio` when available).
    #[must_use]
    pub fn cpu_temp_celsius(&self) -> Option<f64> {
        self.lock().cpu_temp_celsius()
    }

    /// 1-liner: queries only CPU telemetry and returns total CPU utilization percentage.
    #[must_use]
    pub fn cpu_usage_percent(&self) -> Option<f64> {
        self.lock().cpu_usage_percent()
    }

    /// 1-liner: queries only memory and returns physical RAM utilization percentage (`0.0..=100.0`),
    /// or `None` if memory telemetry failed.
    #[must_use]
    pub fn memory_usage_percent(&self) -> Option<f64> {
        self.lock().memory_usage_percent()
    }

    /// 1-liner: queries only CPU + GPU and sums directly measured power draw in Watts.
    #[must_use]
    pub fn measured_power_watts(&self) -> Option<f64> {
        self.lock().measured_power_watts()
    }

    /// Polls **only** CPU, memory, and GPU and returns a minimal flat [`QuickSummary`] for overlays/HUDs.
    ///
    /// When `min_refresh_interval` is active and a fresh published snapshot exists, this serves the
    /// summary non-blocking from `latest_snapshot` without acquiring the polling `Mutex`.
    #[must_use]
    pub fn quick_summary(&self) -> QuickSummary {
        let active_interval = self.min_refresh_interval.filter(|i| !i.is_zero());
        if let Some(interval) = active_interval {
            if let Some(pub_snap) = self.read_latest().as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                return pub_snap.latest.quick_summary();
            }
            if let Some((captured_at, summary)) = self
                .latest_summary
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                && captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                return summary.clone();
            }
        }
        let mut inner = self.lock();
        if let Some(interval) = active_interval {
            if let Some(pub_snap) = self.read_latest().as_ref()
                && pub_snap.captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                return pub_snap.latest.quick_summary();
            }
            if let Some((captured_at, summary)) = self
                .latest_summary
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                && captured_at.elapsed() < interval
            {
                self.fast_path_hits.fetch_add(1, Ordering::Relaxed);
                return summary.clone();
            }
        }
        let summary = inner.quick_summary();
        if active_interval.is_some() && summary.has_any_value() {
            *self
                .latest_summary
                .write()
                .unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), summary.clone()));
        }
        summary
    }
}

fn flatten_category_sensors(
    cpu: &CpuSnapshot,
    memory: &MemorySnapshot,
    gpu: &GpuSnapshot,
    storage: &StorageSnapshot,
    network: &NetworkSnapshot,
    system: &SystemSnapshot,
    thermal: &ThermalSnapshot,
) -> Vec<SensorReading> {
    let total_sensors = cpu.sensors.len()
        + memory.sensors.len()
        + gpu.sensors.len()
        + storage.sensors.len()
        + network.sensors.len()
        + system.sensors.len()
        + thermal.sensors.len();
    let mut list = Vec::with_capacity(total_sensors);
    list.extend(cpu.sensors.iter().cloned());
    list.extend(memory.sensors.iter().cloned());
    list.extend(gpu.sensors.iter().cloned());
    list.extend(storage.sensors.iter().cloned());
    list.extend(network.sensors.iter().cloned());
    list.extend(system.sensors.iter().cloned());
    list.extend(thermal.sensors.iter().cloned());
    list
}

fn create_native_providers(config: &MonitorConfig) -> Result<ProviderSet, ChlError> {
    #[cfg(windows)]
    {
        crate::providers::windows::create_provider_set(config)
    }
    #[cfg(target_os = "linux")]
    {
        crate::providers::linux::create_provider_set(config)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = config;
        Err(ChlError::UnsupportedPlatform)
    }
}

enum PollOutcome<T> {
    Ok(T),
    Failed(ChlError),
    BreakerOpen(ChlError),
}

const fn breaker_index(cat: HardwareCategory) -> usize {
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
struct ProviderBreaker {
    consecutive_failures: u8,
    open_until: Option<Instant>,
    last_error: Option<CachedErrorKind>,
}

impl ProviderBreaker {
    const FAILURE_TRIP_THRESHOLD: u8 = 3;

    const fn new() -> Self {
        Self {
            consecutive_failures: 0,
            open_until: None,
            last_error: None,
        }
    }

    fn reset(&mut self) {
        self.consecutive_failures = 0;
        self.open_until = None;
        self.last_error = None;
    }

    fn check_open(&mut self, backoff: Option<Duration>) -> Option<ChlError> {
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

    fn record_success(&mut self) {
        if self.consecutive_failures > 0 {
            self.reset();
        }
    }

    fn record_failure(&mut self, err: &ChlError, backoff: Option<Duration>) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        if let Some(cooldown) = backoff
            && self.consecutive_failures >= Self::FAILURE_TRIP_THRESHOLD
        {
            self.last_error = Some(CachedErrorKind::from_error(err));
            self.open_until = Some(Instant::now() + cooldown);
        }
    }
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
                    "Kernel Nonpaged Pool is critically high ({:.2} GiB) — possible kernel driver memory leak",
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
                    "Kernel Nonpaged Pool is elevated ({:.2} GiB)",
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

fn provider_error_reading(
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
