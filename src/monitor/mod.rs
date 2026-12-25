//! Core monitoring engine and snapshot orchestration.

use std::sync::Arc;
use std::time::{Instant, SystemTime};

mod alerts;
mod loop_runner;
mod shared;

#[cfg(not(test))]
use alerts::collect_hardware_alerts_with_gpu;
use alerts::{PollOutcome, ProviderBreaker, breaker_index, provider_error_reading};
#[cfg(test)]
pub(crate) use alerts::{collect_hardware_alerts, collect_hardware_alerts_with_gpu};
pub use loop_runner::{MonitorLoop, MonitorSubscription};
pub use shared::SharedMonitor;

use crate::config::{MonitorConfig, MonitorState};
use crate::error::ChlError;
use crate::metrics::MonitorMetrics;
use crate::providers::ProviderSet;
use crate::types::hardware::{ALL_CATEGORIES_MASK, sum_opt_watts};
use crate::types::{
    CpuSnapshot, DataFreshness, GpuProcessMemory, GpuSnapshot, HardwareCapabilities,
    HardwareCategory, HardwareSnapshot, MemorySnapshot, NetworkSnapshot, ProcessInfo, QuickSummary,
    SensorReading, StorageSnapshot, SystemSnapshot, ThermalSnapshot,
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

struct AllCategoriesPoll {
    cpu: (CpuSnapshot, bool),
    memory: (MemorySnapshot, bool),
    gpu: (GpuSnapshot, bool),
    storage: (StorageSnapshot, bool),
    network: (NetworkSnapshot, bool),
    system: (SystemSnapshot, bool),
    thermal: (ThermalSnapshot, bool),
}

fn empty_gpu_err(err: &ChlError) -> GpuSnapshot {
    GpuSnapshot {
        adapters: Vec::new(),
        sensors: vec![provider_error_reading(
            "gpu.provider.status",
            "GPU Provider",
            HardwareCategory::Gpu,
            err,
        )],
    }
}

fn empty_storage_err(err: &ChlError) -> StorageSnapshot {
    StorageSnapshot {
        physical_disks: Vec::new(),
        volumes: Vec::new(),
        sensors: vec![provider_error_reading(
            "storage.provider.status",
            "Storage Provider",
            HardwareCategory::Storage,
            err,
        )],
    }
}

fn empty_network_err(err: &ChlError) -> NetworkSnapshot {
    NetworkSnapshot {
        interfaces: Vec::new(),
        total_download_bytes_per_sec: None,
        total_upload_bytes_per_sec: None,
        sensors: vec![provider_error_reading(
            "network.provider.status",
            "Network Provider",
            HardwareCategory::Network,
            err,
        )],
    }
}

fn finish_category<T>(
    outcome: PollOutcome<T>,
    make_err: impl FnOnce(&ChlError) -> T,
) -> (T, bool, bool, bool) {
    match outcome {
        PollOutcome::Ok(snap) => (snap, true, false, true),
        PollOutcome::Failed(err) => (make_err(&err), true, true, false),
        PollOutcome::BreakerOpen(err) => (make_err(&err), false, true, false),
    }
}

fn finalize_category_metrics<T: Clone>(
    (snap, record_miss, is_err, cacheable): (T, bool, bool, bool),
    elapsed_us: u64,
    ttl: Option<std::time::Duration>,
    cache: &mut Option<(Instant, T)>,
    metrics: &mut crate::metrics::ProviderMetrics,
) -> (T, bool) {
    if record_miss {
        metrics.record_miss(elapsed_us, is_err);
    }
    if cacheable && ttl.is_some() {
        *cache = Some((Instant::now(), snap.clone()));
    }
    (snap, false)
}

fn unwrap_poll_result<T>(
    res: Result<T, ChlError>,
    breaker: &mut ProviderBreaker,
    backoff: Option<std::time::Duration>,
) -> PollOutcome<T> {
    match res {
        Ok(val) => {
            breaker.record_success();
            PollOutcome::Ok(val)
        }
        Err(err) => {
            breaker.record_failure(&err, backoff);
            PollOutcome::Failed(err)
        }
    }
}

fn unwrap_join<T>(
    joined: std::thread::Result<(Result<T, ChlError>, u64)>,
    label: &'static str,
) -> (Result<T, ChlError>, u64) {
    joined.unwrap_or_else(|_| {
        (
            Err(ChlError::ProviderFailed {
                provider: label,
                message: "thread panicked".to_owned(),
            }),
            0,
        )
    })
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

    /// Returns platform, build-time, and config-gated telemetry capabilities for this monitor.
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
            gpu_vendor_telemetry: (is_win || is_linux) && self.config.enable_vendor_telemetry,
            gpu_process_memory: is_win || is_linux,
            nvme_smart_health: is_win && self.config.enable_smart_probe,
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
        self.providers
            .as_mut()
            .ok_or_else(|| ChlError::InitializationFailed("providers unavailable".to_owned()))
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
        let res = match self.providers.as_mut() {
            Some(providers) => op(providers, include_processes),
            None => Err(ChlError::InitializationFailed(
                "providers unavailable".to_owned(),
            )),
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

    fn poll_all_categories(&mut self) -> AllCategoriesPoll {
        let backoff = self.config.provider_failure_backoff;
        let gpu_ttl = self.config.effective_category_ttl(HardwareCategory::Gpu);
        let stor_ttl = self
            .config
            .effective_category_ttl(HardwareCategory::Storage);
        let net_ttl = self
            .config
            .effective_category_ttl(HardwareCategory::Network);

        let gpu_cached = gpu_ttl
            .zip(self.gpu_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());
        let stor_cached = stor_ttl
            .zip(self.storage_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());
        let net_cached = net_ttl
            .zip(self.network_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());

        let gpu_open = gpu_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::Gpu)].check_open(backoff))
            .flatten();
        let stor_open = stor_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::Storage)].check_open(backoff))
            .flatten();
        let net_open = net_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::Network)].check_open(backoff))
            .flatten();

        let gpu_needs_poll = gpu_cached.is_none() && gpu_open.is_none();
        let stor_needs_poll = stor_cached.is_none() && stor_open.is_none();

        if !(gpu_needs_poll && (stor_needs_poll || (net_cached.is_none() && net_open.is_none()))) {
            return AllCategoriesPoll {
                cpu: self.cpu_inner(),
                memory: self.memory_inner(),
                gpu: self.gpu_inner(),
                storage: self.storage_inner(),
                network: self.network_inner(),
                system: self.system_inner(),
                thermal: self.thermal_inner(),
            };
        }

        let cpu_ttl = self.config.effective_category_ttl(HardwareCategory::Cpu);
        let mem_ttl = self.config.effective_category_ttl(HardwareCategory::Memory);
        let sys_ttl = self.config.effective_category_ttl(HardwareCategory::System);
        let therm_ttl = self
            .config
            .effective_category_ttl(HardwareCategory::Thermal);

        let cpu_cached = cpu_ttl
            .zip(self.cpu_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());
        let mem_cached = mem_ttl
            .zip(self.memory_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());
        let sys_cached = sys_ttl
            .zip(self.system_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());
        let therm_cached = therm_ttl
            .zip(self.thermal_cache.as_ref())
            .filter(|(ttl, (ts, _))| ts.elapsed() < *ttl)
            .map(|(_, (_, snap))| snap.clone());

        let cpu_open = cpu_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::Cpu)].check_open(backoff))
            .flatten();
        let mem_open = mem_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::Memory)].check_open(backoff))
            .flatten();
        let sys_open = sys_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::System)].check_open(backoff))
            .flatten();
        let therm_open = therm_cached
            .is_none()
            .then(|| self.breakers[breaker_index(HardwareCategory::Thermal)].check_open(backoff))
            .flatten();

        let cpu_needs_poll = cpu_cached.is_none() && cpu_open.is_none();
        let mem_needs_poll = mem_cached.is_none() && mem_open.is_none();
        let sys_needs_poll = sys_cached.is_none() && sys_open.is_none();
        let therm_needs_poll = therm_cached.is_none() && therm_open.is_none();

        let (gpu_poll, stor_poll, cpu, memory, network, system, thermal) =
            if let Some(providers) = self.providers.as_mut() {
                let net_needs_poll = net_cached.is_none() && net_open.is_none();
                let (gpu_res, stor_res, cpu_res, mem_res, net_res, sys_res, therm_res) =
                    std::thread::scope(|s| {
                        let gpu_prov = &mut providers.gpu;
                        let gpu_handle = s.spawn(move || {
                            let t0 = Instant::now();
                            let r = gpu_prov.read();
                            (r, t0.elapsed().as_micros() as u64)
                        });

                        // Storage (~0.14ms), network (~0.13ms), and cpu/mem/sys/thermal (~0.12ms)
                        // total ~0.40ms on the calling thread, well under GPU latency (~1.16ms),
                        // avoiding a second redundant OS thread spawn/join on every poll.
                        let stor_res = stor_needs_poll.then(|| {
                            let t0 = Instant::now();
                            let r = providers.storage.read();
                            (r, t0.elapsed().as_micros() as u64)
                        });

                        let t_net = Instant::now();
                        let net_res = net_needs_poll.then(|| {
                            let r = providers.network.read();
                            (r, t_net.elapsed().as_micros() as u64)
                        });

                        let cpu_res = cpu_needs_poll.then(|| {
                            let t0 = Instant::now();
                            let r = providers.cpu.read();
                            (r, t0.elapsed().as_micros() as u64)
                        });
                        let mem_res = mem_needs_poll.then(|| {
                            let t0 = Instant::now();
                            let r = providers.memory.read();
                            (r, t0.elapsed().as_micros() as u64)
                        });
                        let sys_res = sys_needs_poll.then(|| {
                            let t0 = Instant::now();
                            let r = providers.system.read(self.config.include_processes);
                            (r, t0.elapsed().as_micros() as u64)
                        });
                        let therm_res = therm_needs_poll.then(|| {
                            let t0 = Instant::now();
                            let r = providers.thermal.read();
                            (r, t0.elapsed().as_micros() as u64)
                        });

                        let gpu_res = unwrap_join(gpu_handle.join(), "GPU poll thread");
                        (
                            gpu_res, stor_res, cpu_res, mem_res, net_res, sys_res, therm_res,
                        )
                    });

                let gpu_out = unwrap_poll_result(
                    gpu_res.0,
                    &mut self.breakers[breaker_index(HardwareCategory::Gpu)],
                    backoff,
                );
                let gpu_done = finalize_category_metrics(
                    finish_category(gpu_out, empty_gpu_err),
                    gpu_res.1,
                    gpu_ttl,
                    &mut self.gpu_cache,
                    &mut self.metrics.gpu,
                );

                let stor_done = if let Some(cached) = stor_cached {
                    self.metrics.storage.record_hit();
                    (cached, true)
                } else if let Some(err) = stor_open {
                    (empty_storage_err(&err), false)
                } else if let Some(sr) = stor_res {
                    let out = unwrap_poll_result(
                        sr.0,
                        &mut self.breakers[breaker_index(HardwareCategory::Storage)],
                        backoff,
                    );
                    finalize_category_metrics(
                        finish_category(out, empty_storage_err),
                        sr.1,
                        stor_ttl,
                        &mut self.storage_cache,
                        &mut self.metrics.storage,
                    )
                } else {
                    (StorageSnapshot::default(), false)
                };

                let net_done = if let Some(cached) = net_cached {
                    self.metrics.network.record_hit();
                    (cached, true)
                } else if let Some(err) = net_open {
                    (empty_network_err(&err), false)
                } else if let Some(nr) = net_res {
                    let out = unwrap_poll_result(
                        nr.0,
                        &mut self.breakers[breaker_index(HardwareCategory::Network)],
                        backoff,
                    );
                    finalize_category_metrics(
                        finish_category(out, empty_network_err),
                        nr.1,
                        net_ttl,
                        &mut self.network_cache,
                        &mut self.metrics.network,
                    )
                } else {
                    (NetworkSnapshot::default(), false)
                };

                let cpu_done = if let Some(cached) = cpu_cached {
                    self.metrics.cpu.record_hit();
                    (cached, true)
                } else if let Some(err) = cpu_open {
                    (
                        CpuSnapshot {
                            sensors: vec![provider_error_reading(
                                "cpu.provider.status",
                                "CPU Provider",
                                HardwareCategory::Cpu,
                                &err,
                            )],
                            ..CpuSnapshot::default()
                        },
                        false,
                    )
                } else if let Some(cr) = cpu_res {
                    let out = unwrap_poll_result(
                        cr.0,
                        &mut self.breakers[breaker_index(HardwareCategory::Cpu)],
                        backoff,
                    );
                    finalize_category_metrics(
                        finish_category(out, |e| CpuSnapshot {
                            sensors: vec![provider_error_reading(
                                "cpu.provider.status",
                                "CPU Provider",
                                HardwareCategory::Cpu,
                                e,
                            )],
                            ..CpuSnapshot::default()
                        }),
                        cr.1,
                        cpu_ttl,
                        &mut self.cpu_cache,
                        &mut self.metrics.cpu,
                    )
                } else {
                    (CpuSnapshot::default(), false)
                };

                let mem_done = if let Some(cached) = mem_cached {
                    self.metrics.memory.record_hit();
                    (cached, true)
                } else if let Some(err) = mem_open {
                    (
                        MemorySnapshot {
                            sensors: vec![provider_error_reading(
                                "memory.provider.status",
                                "Memory Provider",
                                HardwareCategory::Memory,
                                &err,
                            )],
                            ..MemorySnapshot::default()
                        },
                        false,
                    )
                } else if let Some(mr) = mem_res {
                    let out = unwrap_poll_result(
                        mr.0,
                        &mut self.breakers[breaker_index(HardwareCategory::Memory)],
                        backoff,
                    );
                    finalize_category_metrics(
                        finish_category(out, |e| MemorySnapshot {
                            sensors: vec![provider_error_reading(
                                "memory.provider.status",
                                "Memory Provider",
                                HardwareCategory::Memory,
                                e,
                            )],
                            ..MemorySnapshot::default()
                        }),
                        mr.1,
                        mem_ttl,
                        &mut self.memory_cache,
                        &mut self.metrics.memory,
                    )
                } else {
                    (MemorySnapshot::default(), false)
                };

                let sys_done = if let Some(cached) = sys_cached {
                    self.metrics.system.record_hit();
                    (cached, true)
                } else if let Some(err) = sys_open {
                    (
                        SystemSnapshot {
                            sensors: vec![provider_error_reading(
                                "system.provider.status",
                                "System Provider",
                                HardwareCategory::System,
                                &err,
                            )],
                            ..SystemSnapshot::default()
                        },
                        false,
                    )
                } else if let Some(sr) = sys_res {
                    let out = unwrap_poll_result(
                        sr.0,
                        &mut self.breakers[breaker_index(HardwareCategory::System)],
                        backoff,
                    );
                    finalize_category_metrics(
                        finish_category(out, |e| SystemSnapshot {
                            sensors: vec![provider_error_reading(
                                "system.provider.status",
                                "System Provider",
                                HardwareCategory::System,
                                e,
                            )],
                            ..SystemSnapshot::default()
                        }),
                        sr.1,
                        sys_ttl,
                        &mut self.system_cache,
                        &mut self.metrics.system,
                    )
                } else {
                    (SystemSnapshot::default(), false)
                };

                let therm_done = if let Some(cached) = therm_cached {
                    self.metrics.thermal.record_hit();
                    (cached, true)
                } else if let Some(err) = therm_open {
                    (
                        ThermalSnapshot {
                            sensors: vec![provider_error_reading(
                                "thermal.provider.status",
                                "Thermal Provider",
                                HardwareCategory::Thermal,
                                &err,
                            )],
                            ..ThermalSnapshot::default()
                        },
                        false,
                    )
                } else if let Some(tr) = therm_res {
                    let out = unwrap_poll_result(
                        tr.0,
                        &mut self.breakers[breaker_index(HardwareCategory::Thermal)],
                        backoff,
                    );
                    finalize_category_metrics(
                        finish_category(out, |e| ThermalSnapshot {
                            sensors: vec![provider_error_reading(
                                "thermal.provider.status",
                                "Thermal Provider",
                                HardwareCategory::Thermal,
                                e,
                            )],
                            ..ThermalSnapshot::default()
                        }),
                        tr.1,
                        therm_ttl,
                        &mut self.thermal_cache,
                        &mut self.metrics.thermal,
                    )
                } else {
                    (ThermalSnapshot::default(), false)
                };

                (
                    gpu_done, stor_done, cpu_done, mem_done, net_done, sys_done, therm_done,
                )
            } else {
                return AllCategoriesPoll {
                    cpu: self.cpu_inner(),
                    memory: self.memory_inner(),
                    gpu: self.gpu_inner(),
                    storage: self.storage_inner(),
                    network: self.network_inner(),
                    system: self.system_inner(),
                    thermal: self.thermal_inner(),
                };
            };

        AllCategoriesPoll {
            cpu,
            memory,
            gpu: gpu_poll,
            storage: stor_poll,
            network,
            system,
            thermal,
        }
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
        let polled = self.poll_all_categories();
        let (cpu, cpu_cached) = polled.cpu;
        let (memory, mem_cached) = polled.memory;
        let (gpu, gpu_cached) = polled.gpu;
        let (storage, storage_cached) = polled.storage;
        let (network, net_cached) = polled.network;
        let (system, sys_cached) = polled.system;
        let (thermal, therm_cached) = polled.thermal;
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

        let alerts = collect_hardware_alerts_with_gpu(
            &memory,
            &storage,
            Some(&gpu),
            &self.config.alert_thresholds,
        );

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
            collect_hardware_alerts_with_gpu(
                &memory,
                &storage,
                want_gpu.then_some(&gpu),
                &self.config.alert_thresholds,
            )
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
                        fans: Vec::new(),
                        voltages: Vec::new(),
                        power_sensors: Vec::new(),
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
                        fans: Vec::new(),
                        voltages: Vec::new(),
                        power_sensors: Vec::new(),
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
        + thermal.sensors.len()
        + thermal.fans.len()
        + thermal.voltages.len()
        + thermal.power_sensors.len();
    let mut list = Vec::with_capacity(total_sensors);
    list.extend(cpu.sensors.iter().cloned());
    list.extend(memory.sensors.iter().cloned());
    list.extend(gpu.sensors.iter().cloned());
    list.extend(storage.sensors.iter().cloned());
    list.extend(network.sensors.iter().cloned());
    list.extend(system.sensors.iter().cloned());
    list.extend(thermal.sensors.iter().cloned());
    list.extend(thermal.fans.iter().cloned());
    list.extend(thermal.voltages.iter().cloned());
    list.extend(thermal.power_sensors.iter().cloned());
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
