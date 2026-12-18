//! Linux CPU provider using `/proc/cpuinfo`, `/proc/stat`, `/sys/devices/system/cpu/cpufreq`, and `hwmon`.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::config::{ThermalSamplingMode, average_exact2};
use crate::error::ChlError;
use crate::providers::CpuProvider;
use crate::providers::linux::parsers::{
    CpuTimes, LinuxCpuInfo, compute_cpu_utilization, compute_rapl_power_watts,
    parse_hwmon_millidegrees, parse_proc_cpuinfo, parse_proc_stat, parse_rapl_energy_uj,
};
use crate::providers::linux::{read_trimmed, read_trimmed_checked};
use crate::sensors::cpu as cpu_sensors;
use crate::types::{
    CpuInfo, CpuSnapshot, DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue,
};

struct RaplDomainState {
    dir: PathBuf,
    max_range_uj: Option<u64>,
    prev: Option<(u64, Instant)>,
}

/// Native Linux CPU telemetry provider.
pub struct LinuxCpuProvider {
    info: CpuInfo,
    prev_total: Option<CpuTimes>,
    prev_cores: Vec<(usize, CpuTimes)>,
    cpuinfo_fallback_mhz: Vec<u32>,
    thermal_sampling: ThermalSamplingMode,
    rapl_domains: Vec<RaplDomainState>,
}

impl LinuxCpuProvider {
    /// Initializes static CPU metadata and primes baseline `/proc/stat` counters.
    #[must_use]
    pub fn new() -> Self {
        Self::with_thermal_sampling(ThermalSamplingMode::Standard)
    }

    /// Initializes the Linux CPU provider with explicit thermal sampling mode.
    #[must_use]
    pub fn with_thermal_sampling(thermal_sampling: ThermalSamplingMode) -> Self {
        let parsed = fs::read_to_string("/proc/cpuinfo")
            .map(|s| parse_proc_cpuinfo(&s))
            .unwrap_or(LinuxCpuInfo {
                name: "Linux CPU".to_owned(),
                vendor: "Unknown".to_owned(),
                physical_cores: 1,
                logical_processors: 1,
                packages: 1,
                per_core_mhz: Vec::new(),
            });

        let (prev_total, prev_cores) = fs::read_to_string("/proc/stat")
            .map(|s| parse_proc_stat(&s))
            .unwrap_or((None, Vec::new()));

        let rapl_domains = discover_rapl_domains();

        Self {
            info: CpuInfo {
                name: parsed.name,
                vendor: parsed.vendor,
                physical_cores: parsed.physical_cores,
                logical_processors: parsed.logical_processors,
                packages: parsed.packages,
                caches: Vec::new(),
                efficiency_classes: Vec::new(),
            },
            prev_total,
            prev_cores,
            cpuinfo_fallback_mhz: parsed.per_core_mhz,
            thermal_sampling,
            rapl_domains,
        }
    }
}

impl Default for LinuxCpuProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuProvider for LinuxCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        let (curr_total, curr_cores) = fs::read_to_string("/proc/stat")
            .map(|s| parse_proc_stat(&s))
            .unwrap_or((None, Vec::new()));

        let total_utilization_percent = match (self.prev_total, curr_total) {
            (Some(prev), Some(curr)) => compute_cpu_utilization(prev, curr),
            _ => None,
        };
        if curr_total.is_some() {
            self.prev_total = curr_total;
        }

        let max_seen_id = curr_cores
            .iter()
            .map(|(id, _)| id.saturating_add(1).min(4096))
            .max()
            .unwrap_or(0);
        let core_count = (self.info.logical_processors as usize)
            .clamp(1, 4096)
            .max(max_seen_id);
        let mut per_core_utilization_percent = vec![None; core_count];
        for &(cpu_id, curr) in &curr_cores {
            if cpu_id < core_count
                && let Some(&(_, prev)) = self.prev_cores.iter().find(|&&(id, _)| id == cpu_id)
            {
                per_core_utilization_percent[cpu_id] = compute_cpu_utilization(prev, curr);
            }
        }
        if !curr_cores.is_empty() {
            self.prev_cores = curr_cores;
        }

        let (current_frequency_mhz, max_frequency_mhz, per_core_frequency_mhz) =
            read_linux_frequencies(core_count, &self.cpuinfo_fallback_mhz);

        let mut package_temperature_celsius = read_cpu_package_temp_hwmon();
        if self.thermal_sampling == ThermalSamplingMode::Exact2
            && package_temperature_celsius.is_some()
        {
            std::thread::sleep(Duration::from_millis(1));
            let second = read_cpu_package_temp_hwmon();
            package_temperature_celsius = average_exact2(package_temperature_celsius, second);
        }

        let mut sensors = Vec::with_capacity(
            6 + per_core_utilization_percent.len() + per_core_frequency_mhz.len(),
        );
        sensors.push(SensorReading::ok(
            cpu_sensors::ID_PHYSICAL_CORES,
            "CPU Physical Cores",
            HardwareCategory::Cpu,
            SensorValue::Unsigned(u64::from(self.info.physical_cores)),
            SensorUnit::Count,
            DataSource::ProcFs,
        ));
        sensors.push(SensorReading::ok(
            cpu_sensors::ID_LOGICAL_PROCESSORS,
            "CPU Logical Processors",
            HardwareCategory::Cpu,
            SensorValue::Unsigned(u64::from(self.info.logical_processors)),
            SensorUnit::Count,
            DataSource::ProcFs,
        ));
        sensors.push(cpu_sensors::utilization_reading(
            cpu_sensors::ID_TOTAL_UTILIZATION,
            "CPU Total Utilization",
            total_utilization_percent,
            DataSource::ProcFs,
        ));
        for (idx, pct) in per_core_utilization_percent.iter().enumerate() {
            sensors.push(cpu_sensors::utilization_reading(
                cpu_sensors::core_utilization_id(idx),
                format!("CPU Logical Core {idx} Utilization"),
                *pct,
                DataSource::ProcFs,
            ));
        }
        sensors.push(cpu_sensors::frequency_reading(
            cpu_sensors::ID_CURRENT_FREQUENCY,
            "CPU Current Frequency (Average)",
            current_frequency_mhz,
            DataSource::SysFs,
        ));
        sensors.push(cpu_sensors::frequency_reading(
            cpu_sensors::ID_MAX_FREQUENCY,
            "CPU Nominal Max Frequency",
            max_frequency_mhz,
            DataSource::SysFs,
        ));
        for (idx, &mhz) in per_core_frequency_mhz.iter().enumerate() {
            sensors.push(cpu_sensors::frequency_reading(
                cpu_sensors::core_frequency_id(idx),
                format!("CPU Logical Core {idx} Frequency"),
                Some(mhz),
                DataSource::SysFs,
            ));
        }
        if let Some(temp) = package_temperature_celsius {
            sensors.push(SensorReading::ok(
                cpu_sensors::ID_PACKAGE_TEMPERATURE,
                "CPU Package Temperature",
                HardwareCategory::Cpu,
                SensorValue::Float(temp),
                SensorUnit::Celsius,
                DataSource::Hwmon,
            ));
        } else {
            sensors.push(SensorReading::unavailable(
                cpu_sensors::ID_PACKAGE_TEMPERATURE,
                "CPU Package Temperature",
                HardwareCategory::Cpu,
                SensorUnit::Celsius,
                DataSource::Hwmon,
            ));
        }
        let (package_power_watts, rapl_access_denied) = sample_rapl_watts(&mut self.rapl_domains);

        if let Some(watts) = package_power_watts {
            sensors.push(SensorReading::ok(
                cpu_sensors::ID_PACKAGE_POWER,
                "CPU Package Power",
                HardwareCategory::Cpu,
                SensorValue::Float(watts),
                SensorUnit::Watts,
                DataSource::SysFs,
            ));
        } else if rapl_access_denied {
            sensors.push(SensorReading::access_denied(
                cpu_sensors::ID_PACKAGE_POWER,
                "CPU Package Power",
                HardwareCategory::Cpu,
                SensorUnit::Watts,
                DataSource::SysFs,
            ));
        } else {
            sensors.push(SensorReading::unavailable(
                cpu_sensors::ID_PACKAGE_POWER,
                "CPU Package Power",
                HardwareCategory::Cpu,
                SensorUnit::Watts,
                DataSource::SysFs,
            ));
        }

        Ok(CpuSnapshot {
            info: self.info.clone(),
            total_utilization_percent,
            per_core_utilization_percent,
            current_frequency_mhz,
            max_frequency_mhz,
            per_core_frequency_mhz,
            package_temperature_celsius,
            package_power_watts,
            sensors,
        })
    }
}

fn read_linux_frequencies(
    core_count: usize,
    fallback_mhz: &[u32],
) -> (Option<u32>, Option<u32>, Vec<u32>) {
    let mut per_core = Vec::with_capacity(core_count);
    let mut max_mhz: Option<u32> = None;

    for idx in 0..core_count {
        let base = format!("/sys/devices/system/cpu/cpu{idx}/cpufreq");
        let cur_khz = read_trimmed(Path::new(&format!("{base}/scaling_cur_freq")))
            .and_then(|s| s.parse::<u64>().ok());
        let cur_mhz = cur_khz
            .map(|k| (k / 1000) as u32)
            .or_else(|| fallback_mhz.get(idx).copied());
        if let Some(m) = cur_mhz {
            per_core.push(m);
        }
        if let Some(mkhz) = read_trimmed(Path::new(&format!("{base}/cpuinfo_max_freq")))
            .and_then(|s| s.parse::<u64>().ok())
        {
            let m = (mkhz / 1000) as u32;
            max_mhz = Some(max_mhz.map_or(m, |prev| prev.max(m)));
        }
    }

    let avg_cur = if per_core.is_empty() {
        None
    } else {
        let sum: u64 = per_core.iter().map(|&v| u64::from(v)).sum();
        Some((sum / per_core.len() as u64) as u32)
    };

    (avg_cur, max_mhz, per_core)
}

fn read_cpu_package_temp_hwmon() -> Option<f64> {
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(name) = read_trimmed(&dir.join("name")) else {
            continue;
        };
        if matches!(
            name.as_str(),
            "coretemp" | "k10temp" | "zenpower" | "acpitz"
        ) && let Some(raw) = read_trimmed(&dir.join("temp1_input"))
            && let Some(temp) = parse_hwmon_millidegrees(&raw)
        {
            return Some(temp);
        }
    }
    None
}

fn discover_rapl_domains() -> Vec<RaplDomainState> {
    const ROOTS: &[&str] = &[
        "/sys/class/powercap/intel-rapl",
        "/sys/class/powercap/intel-rapl-mmio",
        "/sys/class/powercap/amd-rapl",
    ];
    let mut domains = Vec::new();
    for root in ROOTS {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.join("energy_uj").exists() {
                continue;
            }
            if let Some(enabled) = read_trimmed(&dir.join("enabled"))
                && enabled == "0"
            {
                continue;
            }
            // Prefer package-level domains (`package-0`, `package-1`, ...); skip subzones (core/dram).
            let name = read_trimmed(&dir.join("name")).unwrap_or_default();
            let is_package = name.starts_with("package")
                || (name.is_empty()
                    && dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| !n.contains(':')));
            if !is_package && !name.is_empty() {
                continue;
            }
            let max_range_uj = read_trimmed(&dir.join("max_energy_range_uj"))
                .and_then(|s| parse_rapl_energy_uj(&s));
            let prev = read_trimmed(&dir.join("energy_uj"))
                .and_then(|s| parse_rapl_energy_uj(&s))
                .map(|uj| (uj, Instant::now()));
            domains.push(RaplDomainState {
                dir,
                max_range_uj,
                prev,
            });
        }
        if !domains.is_empty() {
            break;
        }
    }

    if domains.is_empty() {
        let fallback = PathBuf::from("/sys/class/powercap/intel-rapl/intel-rapl:0");
        if fallback.join("energy_uj").exists() {
            let max_range_uj = read_trimmed(&fallback.join("max_energy_range_uj"))
                .and_then(|s| parse_rapl_energy_uj(&s));
            let prev = read_trimmed(&fallback.join("energy_uj"))
                .and_then(|s| parse_rapl_energy_uj(&s))
                .map(|uj| (uj, Instant::now()));
            domains.push(RaplDomainState {
                dir: fallback,
                max_range_uj,
                prev,
            });
        }
    }
    domains
}

fn sample_rapl_watts(domains: &mut [RaplDomainState]) -> (Option<f64>, bool) {
    let mut total_watts = 0.0;
    let mut any_valid = false;
    let mut any_denied = false;

    for domain in domains {
        if domain.max_range_uj.is_none() {
            domain.max_range_uj = read_trimmed(&domain.dir.join("max_energy_range_uj"))
                .and_then(|s| parse_rapl_energy_uj(&s));
        }
        match read_trimmed_checked(&domain.dir.join("energy_uj")) {
            Ok(Some(raw)) => {
                if let Some(curr_uj) = parse_rapl_energy_uj(&raw) {
                    let now = Instant::now();
                    if let Some((prev_uj, prev_ts)) = domain.prev {
                        let elapsed = now.duration_since(prev_ts).as_secs_f64();
                        if let Some(watts) =
                            compute_rapl_power_watts(prev_uj, curr_uj, domain.max_range_uj, elapsed)
                        {
                            total_watts += watts;
                            any_valid = true;
                            domain.prev = Some((curr_uj, now));
                        } else if elapsed > 3600.0 || curr_uj < prev_uj {
                            // Re-baseline after suspend/resume or counter reset.
                            domain.prev = Some((curr_uj, now));
                        }
                    } else {
                        domain.prev = Some((curr_uj, now));
                    }
                }
            }
            Err(ErrorKind::PermissionDenied) => {
                any_denied = true;
            }
            _ => {}
        }
    }

    if any_valid {
        (Some((total_watts * 100.0).round() / 100.0), false)
    } else {
        (None, any_denied)
    }
}
