//! Prometheus text exposition (`0.0.4`) formatters for CHL snapshots.

use std::fmt::Write as _;

use super::{HardwareSnapshot, QuickSummary};

impl QuickSummary {
    /// Formats available summary metrics in Prometheus text exposition format (`0.0.4`),
    /// appending into `out` so callers can reuse an existing buffer.
    ///
    /// Unavailable (`None`) metrics are omitted cleanly instead of emitting fabricated zeros.
    #[cfg(feature = "prometheus")]
    pub fn to_prometheus_into(&self, out: &mut String) {
        push_prom_opt(
            out,
            "chl_cpu_utilization_percent",
            "Total CPU utilization percentage.",
            self.cpu_usage_percent,
        );
        push_prom_opt(
            out,
            "chl_cpu_temperature_celsius",
            "CPU package temperature in Celsius.",
            self.cpu_temp_celsius,
        );
        push_prom_opt(
            out,
            "chl_cpu_power_watts",
            "CPU package power draw in Watts.",
            self.cpu_power_watts,
        );
        push_prom_opt(
            out,
            "chl_memory_utilization_percent",
            "Physical RAM utilization percentage.",
            self.memory_usage_percent,
        );
        push_prom_opt(
            out,
            "chl_memory_used_gib",
            "Used physical RAM in GiB.",
            self.memory_used_gib,
        );
        push_prom_opt(
            out,
            "chl_gpu_utilization_percent",
            "Primary physical GPU utilization percentage.",
            self.gpu_usage_percent,
        );
        push_prom_opt(
            out,
            "chl_gpu_temperature_celsius",
            "Primary physical GPU temperature in Celsius.",
            self.gpu_temp_celsius,
        );
        push_prom_opt(
            out,
            "chl_gpu_power_watts",
            "Primary physical GPU power draw in Watts.",
            self.gpu_power_watts,
        );
        push_prom_opt(
            out,
            "chl_measured_power_watts",
            "Combined directly measured CPU + GPU power draw in Watts.",
            self.measured_power_watts,
        );
    }

    /// Formats available summary metrics in Prometheus text exposition format (`0.0.4`).
    ///
    /// Unavailable (`None`) metrics are omitted cleanly instead of emitting fabricated zeros.
    #[cfg(feature = "prometheus")]
    #[must_use]
    pub fn to_prometheus(&self) -> String {
        let mut out = String::with_capacity(512);
        self.to_prometheus_into(&mut out);
        out
    }
}

impl HardwareSnapshot {
    /// Formats snapshot health, provider status, and available telemetry in Prometheus exposition
    /// format, appending into `out` so callers can reuse an existing buffer.
    ///
    /// Unavailable metrics are omitted instead of emitting fabricated zero values.
    #[cfg(feature = "prometheus")]
    pub fn to_prometheus_into(&self, out: &mut String) {
        let degraded = u8::from(self.is_degraded());
        let _ = writeln!(
            out,
            "# HELP chl_snapshot_degraded Whether any hardware provider failed or any sensor reported an operational error (1 = degraded, 0 = healthy).\n# TYPE chl_snapshot_degraded gauge\nchl_snapshot_degraded {degraded}"
        );
        let _ = writeln!(
            out,
            "# HELP chl_alerts_active Number of active hardware diagnostic alerts.\n# TYPE chl_alerts_active gauge\nchl_alerts_active {}",
            self.alerts.len()
        );
        let mask = self.queried_mask;
        let categories = [
            (0u8, "cpu", self.cpu.is_ok(), !self.cpu.sensors.is_empty()),
            (
                1u8,
                "memory",
                self.memory.is_ok(),
                !self.memory.sensors.is_empty(),
            ),
            (2u8, "gpu", self.gpu.is_ok(), !self.gpu.sensors.is_empty()),
            (
                3u8,
                "storage",
                self.storage.is_ok(),
                !self.storage.sensors.is_empty(),
            ),
            (
                4u8,
                "network",
                self.network.is_ok(),
                !self.network.sensors.is_empty(),
            ),
            (
                5u8,
                "system",
                self.system.is_ok(),
                !self.system.sensors.is_empty(),
            ),
            (
                6u8,
                "thermal",
                self.thermal.is_ok(),
                !self.thermal.sensors.is_empty(),
            ),
        ];
        let mut header_written = false;
        for (bit, cat, ok, has_sensors) in categories {
            let include = if mask != 0 {
                (mask & (1 << bit)) != 0
            } else {
                has_sensors
            };
            if include {
                if !header_written {
                    let _ = writeln!(
                        out,
                        "# HELP chl_provider_ok Per-category provider health status (1 = ok, 0 = failed).\n# TYPE chl_provider_ok gauge"
                    );
                    header_written = true;
                }
                let _ = writeln!(
                    out,
                    "chl_provider_ok{{category=\"{cat}\"}} {}",
                    u8::from(ok)
                );
            }
        }

        push_prom_opt(
            out,
            "chl_cpu_utilization_percent",
            "Total CPU utilization percentage.",
            self.cpu_usage_percent(),
        );
        push_prom_opt(
            out,
            "chl_cpu_temperature_celsius",
            "CPU package temperature in Celsius.",
            self.cpu_temp_celsius(),
        );
        push_prom_opt(
            out,
            "chl_cpu_power_watts",
            "CPU package power draw in Watts.",
            self.cpu_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_memory_utilization_percent",
            "Physical RAM utilization percentage.",
            self.memory_usage_percent(),
        );
        if self.memory.is_ok() && self.memory.total_physical_bytes > 0 {
            push_prom_opt(
                out,
                "chl_memory_used_bytes",
                "Used physical RAM in bytes.",
                Some(self.memory.used_physical_bytes as f64),
            );
            push_prom_opt(
                out,
                "chl_memory_total_bytes",
                "Total installed physical RAM in bytes.",
                Some(self.memory.total_physical_bytes as f64),
            );
        }
        push_prom_opt(
            out,
            "chl_memory_kernel_nonpaged_bytes",
            "Kernel nonpaged pool size in bytes.",
            self.memory.kernel_nonpaged_bytes.map(|v| v as f64),
        );
        push_prom_opt(
            out,
            "chl_gpu_utilization_percent",
            "Primary physical GPU utilization percentage.",
            self.gpu_usage_percent(),
        );
        push_prom_opt(
            out,
            "chl_gpu_temperature_celsius",
            "Primary physical GPU temperature in Celsius.",
            self.gpu_temp_celsius(),
        );
        push_prom_opt(
            out,
            "chl_gpu_power_watts",
            "Primary physical GPU power draw in Watts.",
            self.gpu_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_gpu_total_power_watts",
            "Combined power draw across physical GPUs in Watts.",
            self.total_gpu_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_measured_power_watts",
            "Combined directly measured CPU + GPU power draw in Watts.",
            self.measured_power_watts(),
        );
        push_prom_opt(
            out,
            "chl_network_download_bytes_per_sec",
            "Aggregate network download throughput in bytes/sec.",
            self.network.total_download_bytes_per_sec.map(|v| v as f64),
        );
        push_prom_opt(
            out,
            "chl_network_upload_bytes_per_sec",
            "Aggregate network upload throughput in bytes/sec.",
            self.network.total_upload_bytes_per_sec.map(|v| v as f64),
        );
    }

    /// Formats snapshot health, provider status, and available telemetry in Prometheus exposition format.
    ///
    /// Unavailable metrics are omitted instead of emitting fabricated zero values.
    #[cfg(feature = "prometheus")]
    #[must_use]
    pub fn to_prometheus(&self) -> String {
        let mut out = String::with_capacity(1024);
        self.to_prometheus_into(&mut out);
        out
    }
}

fn push_prom_opt(out: &mut String, metric: &str, help: &str, val: Option<f64>) {
    if let Some(v) = val
        && v.is_finite()
    {
        let _ = writeln!(
            out,
            "# HELP {metric} {help}\n# TYPE {metric} gauge\n{metric} {v}"
        );
    }
}
