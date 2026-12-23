//! Linux CPU provider using `/proc/cpuinfo`, `/proc/stat`, `/sys/devices/system/cpu/cpufreq`, and `hwmon`.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MIN_RATE_SAMPLE_INTERVAL: Duration = Duration::from_millis(50);

use crate::error::ChlError;
use crate::providers::CpuProvider;
use crate::providers::linux::parsers::{
    CpuTimes, LinuxCpuInfo, compute_cpu_utilization, compute_rapl_power_watts,
    parse_cache_size_bytes, parse_hwmon_millidegrees, parse_proc_cpuinfo, parse_proc_stat,
    parse_rapl_energy_uj, rapl_max_safe_elapsed_secs,
};
use crate::providers::linux::{read_trimmed, read_trimmed_checked};
use crate::sensors::cpu as cpu_sensors;
use crate::types::{
    CacheInfo, CacheType, CpuInfo, CpuSnapshot, DataSource, HardwareCategory, SensorReading,
    SensorUnit, SensorValue,
};

pub(crate) struct RaplDomainState {
    pub(crate) energy_path: PathBuf,
    pub(crate) max_range_path: PathBuf,
    pub(crate) max_range_uj: Option<u64>,
    /// `(energy_uj, monotonic_instant, boottime_secs)` — `CLOCK_BOOTTIME` advances during
    /// S3/s2idle suspend while `CLOCK_MONOTONIC` freezes, making suspend detection immune to NTP.
    pub(crate) prev: Option<(u64, Instant, Option<f64>)>,
}

pub(crate) struct RaplSample {
    pub(crate) watts: Option<f64>,
    pub(crate) access_denied: bool,
    pub(crate) io_error: Option<String>,
}

/// Native Linux CPU telemetry provider.
pub struct LinuxCpuProvider {
    info: CpuInfo,
    prev_total: Option<CpuTimes>,
    prev_cores: Vec<(usize, CpuTimes)>,
    last_stat_at: Option<Instant>,
    last_total_util: Option<f64>,
    last_per_core_util: Vec<Option<f64>>,
    cpuinfo_fallback_mhz: Vec<u32>,
    cached_temp_path: Option<PathBuf>,
    temp_path_probed: bool,
    core_package_ids: Vec<Option<u32>>,
    thermal_throttle_supported: Option<bool>,
    rapl_domains: Vec<RaplDomainState>,
}

impl LinuxCpuProvider {
    /// Initializes static CPU metadata and primes baseline `/proc/stat` counters.
    #[must_use]
    pub fn new() -> Self {
        let (parsed, topology_available) = match fs::read_to_string("/proc/cpuinfo") {
            Ok(s) => {
                let p = parse_proc_cpuinfo(&s);
                let ok = p.physical_cores > 0 && p.logical_processors > 0;
                (p, ok)
            }
            Err(_) => (
                LinuxCpuInfo {
                    name: "Unknown CPU".to_owned(),
                    vendor: "Unknown".to_owned(),
                    physical_cores: 0,
                    logical_processors: 0,
                    packages: 0,
                    per_core_mhz: Vec::new(),
                },
                false,
            ),
        };

        let (prev_total, prev_cores) = fs::read_to_string("/proc/stat")
            .map(|s| parse_proc_stat(&s))
            .unwrap_or((None, Vec::new()));

        let rapl_domains = discover_rapl_domains();
        let caches = read_linux_cpu_caches(parsed.logical_processors as usize);
        let efficiency_classes = read_linux_efficiency_classes(parsed.logical_processors as usize);
        let core_package_ids = read_linux_core_package_ids(parsed.logical_processors as usize);

        Self {
            info: CpuInfo {
                name: parsed.name,
                vendor: parsed.vendor,
                physical_cores: parsed.physical_cores,
                logical_processors: parsed.logical_processors,
                packages: parsed.packages,
                topology_available,
                caches,
                efficiency_classes,
            },
            last_stat_at: prev_total.map(|_| Instant::now()),
            last_total_util: None,
            last_per_core_util: Vec::new(),
            prev_total,
            prev_cores,
            cpuinfo_fallback_mhz: parsed.per_core_mhz,
            cached_temp_path: None,
            temp_path_probed: false,
            core_package_ids,
            thermal_throttle_supported: None,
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
    fn clear_caches(&mut self) {
        self.prev_total = None;
        self.prev_cores.clear();
        self.last_stat_at = None;
        self.last_total_util = None;
        self.last_per_core_util.clear();
        self.cached_temp_path = None;
        self.temp_path_probed = false;
        self.thermal_throttle_supported = None;
        self.rapl_domains = discover_rapl_domains();
    }

    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        let now = Instant::now();
        let reuse_util = self
            .last_stat_at
            .is_some_and(|t| now.duration_since(t) < MIN_RATE_SAMPLE_INTERVAL);

        let (total_utilization_percent, per_core_utilization_percent, core_count) = if reuse_util {
            let core_count = (self.info.logical_processors as usize)
                .clamp(1, 4096)
                .max(self.last_per_core_util.len());
            let mut per_core = self.last_per_core_util.clone();
            per_core.resize(core_count, None);
            (self.last_total_util, per_core, core_count)
        } else {
            let stat_content =
                fs::read_to_string("/proc/stat").map_err(|e| ChlError::ProviderFailed {
                    provider: "cpu",
                    message: format!("failed to read /proc/stat: {e}"),
                })?;
            let (curr_total, curr_cores) = parse_proc_stat(&stat_content);

            let total_util = match (self.prev_total, curr_total) {
                (Some(prev), Some(curr)) => compute_cpu_utilization(prev, curr),
                _ => None,
            };
            if curr_total.is_some() {
                self.prev_total = curr_total;
                self.last_stat_at = Some(now);
            }

            let max_seen_id = curr_cores
                .iter()
                .map(|(id, _)| id.saturating_add(1).min(4096))
                .max()
                .unwrap_or(0);
            let core_count = (self.info.logical_processors as usize)
                .clamp(1, 4096)
                .max(max_seen_id);
            let mut per_core = vec![None; core_count];
            for &(cpu_id, curr) in &curr_cores {
                if cpu_id < core_count
                    && let Some(&(_, prev)) = self.prev_cores.iter().find(|&&(id, _)| id == cpu_id)
                {
                    per_core[cpu_id] = compute_cpu_utilization(prev, curr);
                }
            }
            if !curr_cores.is_empty() {
                self.prev_cores = curr_cores;
            }
            let total_util = total_util.or(self.last_total_util);
            self.last_total_util = total_util;
            self.last_per_core_util.clone_from(&per_core);
            (total_util, per_core, core_count)
        };

        let (current_frequency_mhz, max_frequency_mhz, per_core_frequency_mhz) =
            read_linux_frequencies(core_count, &mut self.cpuinfo_fallback_mhz);

        let package_temperature_celsius = self.read_package_temp_cached();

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
                mhz,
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
        let rapl_sample = sample_rapl_watts(&mut self.rapl_domains);
        let package_power_watts = rapl_sample.watts;

        if let Some(watts) = package_power_watts {
            sensors.push(SensorReading::ok(
                cpu_sensors::ID_PACKAGE_POWER,
                "CPU Package Power",
                HardwareCategory::Cpu,
                SensorValue::Float(watts),
                SensorUnit::Watts,
                DataSource::SysFs,
            ));
        } else if rapl_sample.access_denied {
            sensors.push(SensorReading::access_denied(
                cpu_sensors::ID_PACKAGE_POWER,
                "CPU Package Power",
                HardwareCategory::Cpu,
                SensorUnit::Watts,
                DataSource::SysFs,
            ));
        } else if let Some(msg) = rapl_sample.io_error {
            sensors.push(SensorReading::query_failed(
                cpu_sensors::ID_PACKAGE_POWER,
                "CPU Package Power",
                HardwareCategory::Cpu,
                SensorUnit::Watts,
                DataSource::SysFs,
                msg,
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

        let thermal_throttle_count = if self.thermal_throttle_supported == Some(false) {
            None
        } else {
            let count = read_linux_thermal_throttle_count(core_count, &self.core_package_ids);
            if self.thermal_throttle_supported.is_none() {
                self.thermal_throttle_supported = Some(count.is_some());
            }
            count
        };

        Ok(CpuSnapshot {
            info: self.info.clone(),
            total_utilization_percent,
            per_core_utilization_percent,
            current_frequency_mhz,
            max_frequency_mhz,
            per_core_frequency_mhz,
            package_temperature_celsius,
            package_power_watts,
            thermal_throttle_count,
            sensors,
        })
    }
}

fn read_linux_core_package_ids(core_count: usize) -> Vec<Option<u32>> {
    (0..core_count)
        .map(|idx| {
            let path = format!("/sys/devices/system/cpu/cpu{idx}/topology/physical_package_id");
            read_trimmed(Path::new(&path)).and_then(|s| s.parse::<u32>().ok())
        })
        .collect()
}

fn read_linux_thermal_throttle_count(
    core_count: usize,
    core_package_ids: &[Option<u32>],
) -> Option<u64> {
    let mut pkg_seen = std::collections::BTreeSet::new();
    let mut pkg_sum: u64 = 0;
    let mut any_pkg = false;
    let mut core_sum: u64 = 0;
    let mut any_core = false;

    for idx in 0..core_count {
        let base = format!("/sys/devices/system/cpu/cpu{idx}");
        let pkg_id = core_package_ids
            .get(idx)
            .copied()
            .flatten()
            .unwrap_or(idx as u32);
        if !pkg_seen.contains(&pkg_id) {
            let pkg_path = format!("{base}/thermal_throttle/package_throttle_count");
            if let Some(cnt) =
                read_trimmed(Path::new(&pkg_path)).and_then(|s| s.parse::<u64>().ok())
            {
                pkg_seen.insert(pkg_id);
                pkg_sum = pkg_sum.saturating_add(cnt);
                any_pkg = true;
            }
        }
        let core_path = format!("{base}/thermal_throttle/core_throttle_count");
        if let Some(cnt) = read_trimmed(Path::new(&core_path)).and_then(|s| s.parse::<u64>().ok()) {
            core_sum = core_sum.saturating_add(cnt);
            any_core = true;
        }
    }

    if any_pkg {
        Some(pkg_sum)
    } else if any_core {
        Some(core_sum)
    } else {
        None
    }
}

fn read_linux_frequencies(
    core_count: usize,
    fallback_mhz: &mut Vec<u32>,
) -> (Option<u32>, Option<u32>, Vec<Option<u32>>) {
    let mut per_core = Vec::with_capacity(core_count);
    let mut max_mhz: Option<u32> = None;
    let mut any_cpufreq = false;

    for idx in 0..core_count {
        let base = format!("/sys/devices/system/cpu/cpu{idx}/cpufreq");
        let cur_khz = read_trimmed(Path::new(&format!("{base}/scaling_cur_freq")))
            .and_then(|s| s.parse::<u64>().ok());
        if let Some(k) = cur_khz {
            any_cpufreq = true;
            let m = (k / 1000) as u32;
            per_core.push((m > 0).then_some(m));
        } else {
            per_core.push(None);
        }
        if let Some(mkhz) = read_trimmed(Path::new(&format!("{base}/cpuinfo_max_freq")))
            .and_then(|s| s.parse::<u64>().ok())
        {
            let m = (mkhz / 1000) as u32;
            max_mhz = Some(max_mhz.map_or(m, |prev| prev.max(m)));
        }
    }

    if !any_cpufreq {
        per_core.clear();
        if let Ok(content) = fs::read_to_string("/proc/cpuinfo") {
            let live = parse_proc_cpuinfo(&content).per_core_mhz;
            if !live.is_empty() {
                *fallback_mhz = live;
            }
        }
        per_core.extend(fallback_mhz.iter().map(|&v| (v > 0).then_some(v)));
    }

    let (sum, count) = per_core
        .iter()
        .flatten()
        .fold((0u64, 0u64), |(s, c), &v| (s + u64::from(v), c + 1));
    let avg_cur = (count > 0).then(|| (sum / count) as u32);

    (avg_cur, max_mhz, per_core)
}

impl LinuxCpuProvider {
    fn read_package_temp_cached(&mut self) -> Option<f64> {
        if let Some(path) = &self.cached_temp_path {
            if let Some(raw) = read_trimmed(path)
                && let Some(t) = parse_hwmon_millidegrees(&raw)
            {
                return Some(t);
            }
            self.cached_temp_path = None;
            self.temp_path_probed = false;
        }
        if self.temp_path_probed {
            return None;
        }
        self.temp_path_probed = true;
        if let Some((path, temp)) = discover_cpu_package_temp_path(Path::new("/sys/class/hwmon")) {
            self.cached_temp_path = Some(path);
            return Some(temp);
        }
        None
    }
}

fn read_linux_cpu_caches(logical_processors: usize) -> Vec<CacheInfo> {
    type CacheKey = (u8, u8, u64);
    type CacheGroup = (CacheType, std::collections::BTreeSet<String>, u32);
    let mut grouped: std::collections::BTreeMap<CacheKey, CacheGroup> =
        std::collections::BTreeMap::new();

    for cpu_idx in 0..logical_processors.clamp(1, 1024) {
        let cache_root = format!("/sys/devices/system/cpu/cpu{cpu_idx}/cache");
        let Ok(entries) = fs::read_dir(&cache_root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("index"))
            })
            .map(|e| e.path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let Some(level) = read_trimmed(&dir.join("level")).and_then(|s| s.parse::<u8>().ok())
            else {
                continue;
            };
            let Some(size_bytes) =
                read_trimmed(&dir.join("size")).and_then(|s| parse_cache_size_bytes(&s))
            else {
                continue;
            };
            let (type_key, cache_type) = match read_trimmed(&dir.join("type")).as_deref() {
                Some("Unified") => (0u8, CacheType::Unified),
                Some("Instruction") => (1u8, CacheType::Instruction),
                Some("Data") => (2u8, CacheType::Data),
                _ => (255u8, CacheType::Unknown),
            };
            let entry = grouped
                .entry((level, type_key, size_bytes))
                .or_insert_with(|| (cache_type, std::collections::BTreeSet::new(), 0));
            if let Some(shared) = read_trimmed(&dir.join("shared_cpu_list")) {
                entry.1.insert(shared);
            } else {
                entry.2 = entry.2.saturating_add(1);
            }
        }
    }

    grouped
        .into_iter()
        .map(|((level, _, size_bytes), (cache_type, shared, fallback))| {
            let count = if !shared.is_empty() {
                shared.len() as u32
            } else {
                fallback.max(1)
            };
            CacheInfo {
                level,
                size_bytes,
                cache_type,
                count,
            }
        })
        .collect()
}

fn read_linux_efficiency_classes(logical_processors: usize) -> Vec<u8> {
    let mut caps = std::collections::BTreeSet::new();
    for idx in 0..logical_processors.min(4096) {
        let path = format!("/sys/devices/system/cpu/cpu{idx}/cpu_capacity");
        if let Some(cap) = read_trimmed(Path::new(&path)).and_then(|s| s.parse::<u32>().ok()) {
            caps.insert(cap);
        }
    }
    (0..caps.len().min(255) as u8).collect()
}

#[cfg(test)]
pub(crate) fn read_cpu_package_temp_hwmon_in(root: &Path) -> Option<f64> {
    discover_cpu_package_temp_path(root).map(|(_, temp)| temp)
}

fn discover_cpu_package_temp_path(root: &Path) -> Option<(PathBuf, f64)> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    // Numeric sort so `hwmon2` precedes `hwmon10`.
    dirs.sort_by_key(|p| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let num = name
            .strip_prefix("hwmon")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(u32::MAX);
        (num, name.to_owned())
    });

    let mut cpu_fallback: Option<(PathBuf, f64)> = None;
    let mut acpi_fallback: Option<(PathBuf, f64)> = None;
    for dir in dirs {
        let Some(name) = read_trimmed(&dir.join("name")) else {
            continue;
        };
        let is_cpu_sensor = matches!(name.as_str(), "coretemp" | "k10temp" | "zenpower");
        let is_acpi = name == "acpitz";
        if (!is_cpu_sensor && !is_acpi) || (is_acpi && acpi_fallback.is_some()) {
            continue;
        }
        if is_cpu_sensor {
            if let Some((path, temp, preferred)) = read_labeled_cpu_temp(&dir) {
                if preferred {
                    return Some((path, temp));
                }
                if cpu_fallback.is_none() {
                    cpu_fallback = Some((path, temp));
                }
            }
        } else {
            let p = dir.join("temp1_input");
            if let Some(raw) = read_trimmed(&p)
                && let Some(temp) = parse_hwmon_millidegrees(&raw)
            {
                acpi_fallback = Some((p, temp));
            }
        }
    }
    cpu_fallback.or(acpi_fallback)
}

/// Reads a CPU `hwmon` directory, preferring `Tdie` (AMD) or `Package id` (Intel) labels
/// over unlabeled `temp1_input` (`Tctl` can carry +10/+20 °C offset on older Ryzen CPUs).
fn read_labeled_cpu_temp(dir: &Path) -> Option<(PathBuf, f64, bool)> {
    let mut inputs: Vec<(u32, PathBuf)> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let s = name.to_str()?;
            let idx_str = s.strip_prefix("temp")?.strip_suffix("_input")?;
            let idx = idx_str.parse::<u32>().ok()?;
            Some((idx, e.path()))
        })
        .collect();
    inputs.sort_by_key(|(idx, _)| *idx);

    let mut first_valid: Option<(PathBuf, f64)> = None;
    for (idx, input_path) in inputs {
        let Some(raw) = read_trimmed(&input_path) else {
            continue;
        };
        let Some(temp) = parse_hwmon_millidegrees(&raw) else {
            continue;
        };
        if let Some(label) = read_trimmed(&dir.join(format!("temp{idx}_label")))
            && (label.eq_ignore_ascii_case("tdie")
                || label.to_ascii_lowercase().starts_with("package id"))
        {
            return Some((input_path, temp, true));
        }
        if first_valid.is_none() {
            first_valid = Some((input_path, temp));
        }
    }
    first_valid.map(|(p, t)| (p, t, false))
}

#[cfg(target_os = "linux")]
fn read_boottime_secs() -> Option<f64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid writable `libc::timespec`.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
    if rc == 0 {
        Some(ts.tv_sec as f64 + (ts.tv_nsec as f64) / 1_000_000_000.0)
    } else {
        None
    }
}

#[cfg(not(target_os = "linux"))]
fn read_boottime_secs() -> Option<f64> {
    None
}

fn discover_rapl_domains() -> Vec<RaplDomainState> {
    let roots = [
        Path::new("/sys/class/powercap/intel-rapl"),
        Path::new("/sys/class/powercap/intel-rapl-mmio"),
    ];
    discover_rapl_domains_in(&roots)
}

pub(crate) fn discover_rapl_domains_in(roots: &[&Path]) -> Vec<RaplDomainState> {
    let mut domains = Vec::new();
    for root in roots {
        if let Some(enabled) = read_trimmed(&root.join("enabled"))
            && enabled == "0"
        {
            continue;
        }
        let Ok(read_dir) = fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = read_dir.flatten().map(|e| e.path()).collect();
        dirs.sort();

        for dir in dirs {
            let energy_path = dir.join("energy_uj");
            if fs::symlink_metadata(&energy_path).is_err() {
                continue;
            }
            if let Some(enabled) = read_trimmed(&dir.join("enabled"))
                && enabled == "0"
            {
                continue;
            }
            // Select package-level domains (`package-0`, `package-1`, ...); skip subzones (`core`, `dram`, `psys`).
            let name = read_trimmed(&dir.join("name")).unwrap_or_default();
            let is_package = if !name.is_empty() {
                name.starts_with("package")
            } else {
                // Top-level powercap zone dirs follow `<driver>:<socket>` (exactly one `:`).
                // Subzones follow `<driver>:<socket>:<subzone>` (two `:`).
                dir.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.matches(':').count() == 1)
            };
            if !is_package {
                continue;
            }
            let max_range_path = dir.join("max_energy_range_uj");
            let max_range_uj = read_trimmed(&max_range_path).and_then(|s| parse_rapl_energy_uj(&s));
            let prev = read_trimmed(&energy_path)
                .and_then(|s| parse_rapl_energy_uj(&s))
                .map(|uj| (uj, Instant::now(), read_boottime_secs()));
            domains.push(RaplDomainState {
                energy_path,
                max_range_path,
                max_range_uj,
                prev,
            });
        }
        if !domains.is_empty() {
            break;
        }
    }
    domains
}

pub(crate) fn sample_rapl_watts(domains: &mut [RaplDomainState]) -> RaplSample {
    sample_rapl_watts_with_clock(domains, Instant::now(), read_boottime_secs())
}

pub(crate) fn sample_rapl_watts_with_clock(
    domains: &mut [RaplDomainState],
    now_mono: Instant,
    now_boot: Option<f64>,
) -> RaplSample {
    if domains.is_empty() {
        return RaplSample {
            watts: None,
            access_denied: false,
            io_error: None,
        };
    }

    let mut total_watts = 0.0;
    let mut valid_count = 0usize;
    let mut any_denied = false;
    let mut first_io_error: Option<String> = None;
    let mut pending_updates: Vec<(usize, u64)> = Vec::with_capacity(domains.len());
    let mut rebaseline_indices: Vec<(usize, u64)> = Vec::new();

    for (idx, domain) in domains.iter_mut().enumerate() {
        if domain.max_range_uj.is_none() {
            domain.max_range_uj =
                read_trimmed(&domain.max_range_path).and_then(|s| parse_rapl_energy_uj(&s));
        }
        match read_trimmed_checked(&domain.energy_path) {
            Ok(Some(raw)) => {
                if let Some(curr_uj) = parse_rapl_energy_uj(&raw) {
                    if let Some((prev_uj, prev_mono, prev_boot)) = domain.prev {
                        let elapsed_mono = now_mono.duration_since(prev_mono).as_secs_f64();
                        // Detect S3/s2idle suspend where CLOCK_MONOTONIC freezes while
                        // CLOCK_BOOTTIME advances (immune to NTP wall-clock steps).
                        let suspended = match (prev_boot, now_boot) {
                            (Some(pb), Some(nb)) => (nb - pb) > elapsed_mono + 0.5 || nb < pb,
                            _ => false,
                        };
                        if suspended {
                            rebaseline_indices.push((idx, curr_uj));
                            continue;
                        }
                        if let Some(watts) = compute_rapl_power_watts(
                            prev_uj,
                            curr_uj,
                            domain.max_range_uj,
                            elapsed_mono,
                        ) {
                            total_watts += watts;
                            valid_count += 1;
                            pending_updates.push((idx, curr_uj));
                        } else if curr_uj != prev_uj
                            || elapsed_mono > rapl_max_safe_elapsed_secs(domain.max_range_uj)
                        {
                            // Re-baseline after wrap/range overflow, multi-wrap gap (even if
                            // curr_uj == prev_uj), or >2000 W spike.
                            rebaseline_indices.push((idx, curr_uj));
                        }
                    } else {
                        rebaseline_indices.push((idx, curr_uj));
                    }
                }
            }
            Err(ErrorKind::PermissionDenied) => {
                any_denied = true;
            }
            Err(kind) => {
                if first_io_error.is_none() {
                    first_io_error = Some(format!("RAPL read failed ({kind:?})"));
                }
            }
            Ok(None) => {}
        }
    }

    for (idx, curr_uj) in rebaseline_indices {
        domains[idx].prev = Some((curr_uj, now_mono, now_boot));
    }

    // Require every discovered package domain to return a valid reading so multi-socket systems
    // never silently report a partial single-socket total or desynchronize baseline windows.
    if valid_count == domains.len() {
        for (idx, curr_uj) in pending_updates {
            domains[idx].prev = Some((curr_uj, now_mono, now_boot));
        }
        let rounded = (total_watts * 100.0).round() / 100.0;
        let watts = (rounded > 0.0).then_some(rounded);
        RaplSample {
            watts,
            access_denied: false,
            io_error: None,
        }
    } else {
        RaplSample {
            watts: None,
            access_denied: any_denied,
            io_error: first_io_error,
        }
    }
}
