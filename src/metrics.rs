//! Lightweight internal performance instrumentation for [`crate::HardwareMonitor`].

use crate::history::MetricHistory;

const DEFAULT_LATENCY_WINDOW: usize = 128;

/// Execution latency and cache statistics for a single hardware provider or poll path.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ProviderMetrics {
    /// Total invocations (cache hits + cache misses).
    pub calls: u64,
    /// Number of calls served directly from cache.
    pub cache_hits: u64,
    /// Number of calls that executed an actual provider query.
    pub cache_misses: u64,
    /// Number of cache-miss executions that returned an error.
    pub errors: u64,
    /// Duration of the most recent live provider execution in microseconds.
    pub last_duration_us: u64,
    /// Rolling window of live provider execution durations in microseconds.
    pub latency_us: MetricHistory,
}

impl Default for ProviderMetrics {
    fn default() -> Self {
        Self {
            calls: 0,
            cache_hits: 0,
            cache_misses: 0,
            errors: 0,
            last_duration_us: 0,
            latency_us: MetricHistory::with_capacity(DEFAULT_LATENCY_WINDOW),
        }
    }
}

impl ProviderMetrics {
    /// Creates an empty [`ProviderMetrics`] instance.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a cache-served invocation.
    pub fn record_hit(&mut self) {
        self.calls = self.calls.saturating_add(1);
        self.cache_hits = self.cache_hits.saturating_add(1);
    }

    /// Records a live provider execution in microseconds.
    pub fn record_miss(&mut self, duration_us: u64, is_error: bool) {
        self.calls = self.calls.saturating_add(1);
        self.cache_misses = self.cache_misses.saturating_add(1);
        if is_error {
            self.errors = self.errors.saturating_add(1);
        }
        self.last_duration_us = duration_us;
        self.latency_us.push(duration_us as f64);
    }

    /// Median (p50) live execution latency in microseconds.
    #[must_use]
    pub fn p50_us(&self) -> Option<f64> {
        self.latency_us.p50()
    }

    /// 95th percentile live execution latency in microseconds.
    #[must_use]
    pub fn p95_us(&self) -> Option<f64> {
        self.latency_us.p95()
    }

    /// 99th percentile live execution latency in microseconds.
    #[must_use]
    pub fn p99_us(&self) -> Option<f64> {
        self.latency_us.p99()
    }

    /// Cache hit ratio in `0.0..=1.0`, or `0.0` if no calls have been recorded.
    #[must_use]
    pub fn hit_ratio(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            self.cache_hits as f64 / self.calls as f64
        }
    }
}

/// Aggregated internal performance instrumentation across all subsystems in [`crate::HardwareMonitor`].
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct MonitorMetrics {
    pub cpu: ProviderMetrics,
    pub memory: ProviderMetrics,
    pub gpu: ProviderMetrics,
    pub storage: ProviderMetrics,
    pub network: ProviderMetrics,
    pub system: ProviderMetrics,
    pub thermal: ProviderMetrics,
    pub read_all: ProviderMetrics,
}

impl MonitorMetrics {
    /// Creates zeroed [`MonitorMetrics`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Resets all counters and rolling latency histories.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
