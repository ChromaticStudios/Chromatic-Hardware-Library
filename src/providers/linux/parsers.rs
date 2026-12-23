//! Pure-Rust parsers for Linux `/proc` and `/sys` interfaces.

use std::collections::BTreeSet;

use crate::types::{BatteryChargeState, BatteryInfo};

/// Raw cumulative CPU jiffy counters from `/proc/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

/// Computes utilization percentage (`0.0..=100.0`) from two `/proc/stat` samples.
#[must_use]
pub(crate) fn compute_cpu_utilization(prev: CpuTimes, curr: CpuTimes) -> Option<f64> {
    if curr.total <= prev.total || curr.idle < prev.idle {
        return None;
    }
    let delta_total = curr.total - prev.total;
    let delta_idle = curr.idle - prev.idle;
    if delta_total == 0 {
        return None;
    }
    let busy = delta_total.saturating_sub(delta_idle);
    let pct = ((busy as f64) / (delta_total as f64)) * 100.0;
    pct.is_finite().then(|| pct.clamp(0.0, 100.0))
}

fn parse_stat_cpu_line(fields: &[&str]) -> Option<CpuTimes> {
    // `/proc/stat`: `cpu  user nice system idle iowait irq softirq steal ...`
    if fields.len() < 5 {
        return None;
    }
    let mut values = [0u64; 8];
    let count = (fields.len() - 1).min(values.len());
    for (i, token) in fields[1..1 + count].iter().enumerate() {
        values[i] = token.parse::<u64>().ok()?;
    }
    let idle = values[3].saturating_add(values[4]); // idle + iowait
    let total = values[..count]
        .iter()
        .copied()
        .fold(0u64, u64::saturating_add);
    Some(CpuTimes { total, idle })
}

/// Parses aggregate and per-CPU cumulative `(cpu_id, CpuTimes)` pairs from `/proc/stat`.
pub(crate) fn parse_proc_stat(content: &str) -> (Option<CpuTimes>, Vec<(usize, CpuTimes)>) {
    let mut total = None;
    let mut cores = Vec::new();
    for line in content.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(tag) = fields.first().copied() else {
            continue;
        };
        if tag == "cpu" {
            total = parse_stat_cpu_line(&fields);
        } else if let Some(suffix) = tag.strip_prefix("cpu")
            && !suffix.is_empty()
            && let Ok(cpu_id) = suffix.parse::<usize>()
            && let Some(times) = parse_stat_cpu_line(&fields)
        {
            cores.push((cpu_id, times));
        }
    }
    (total, cores)
}

/// Parsed CPU identification and topology metadata from `/proc/cpuinfo`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinuxCpuInfo {
    pub name: String,
    pub vendor: String,
    pub physical_cores: u32,
    pub logical_processors: u32,
    pub packages: u32,
    pub per_core_mhz: Vec<u32>,
}

/// Parses `/proc/cpuinfo` into normalized topology and core frequency fallback.
pub(crate) fn parse_proc_cpuinfo(content: &str) -> LinuxCpuInfo {
    let mut name = String::new();
    let mut vendor = String::new();
    let mut logical_processors: u32 = 0;
    let mut packages: BTreeSet<u32> = BTreeSet::new();
    let mut physical_cores_set: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut per_core_mhz = Vec::new();

    let mut cur_phys_id: Option<u32> = None;
    let mut cur_core_id: Option<u32> = None;
    let mut cur_cpu_cores: Option<u32> = None;
    let mut cur_mhz: Option<u32> = None;
    let mut in_block = false;

    let flush_block = |in_blk: bool,
                       phys: Option<u32>,
                       core: Option<u32>,
                       mhz: Option<u32>,
                       pkgs: &mut BTreeSet<u32>,
                       core_set: &mut BTreeSet<(u32, u32)>,
                       mhz_vec: &mut Vec<u32>| {
        if !in_blk {
            return;
        }
        let pid = phys.unwrap_or(0);
        pkgs.insert(pid);
        if let Some(cid) = core {
            core_set.insert((pid, cid));
        }
        if let Some(f) = mhz {
            mhz_vec.push(f);
        }
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            flush_block(
                in_block,
                cur_phys_id,
                cur_core_id,
                cur_mhz,
                &mut packages,
                &mut physical_cores_set,
                &mut per_core_mhz,
            );
            in_block = false;
            cur_phys_id = None;
            cur_core_id = None;
            cur_mhz = None;
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();

        match key {
            "processor" => {
                in_block = true;
                logical_processors = logical_processors.saturating_add(1);
            }
            "model name" | "Model" | "Hardware" if name.is_empty() => {
                name = val.to_owned();
            }
            "vendor_id" | "CPU implementer" if vendor.is_empty() => {
                vendor = val.to_owned();
            }
            "physical id" => {
                cur_phys_id = val.parse::<u32>().ok();
            }
            "core id" => {
                cur_core_id = val.parse::<u32>().ok();
            }
            "cpu cores" if cur_cpu_cores.is_none() => {
                cur_cpu_cores = val.parse::<u32>().ok();
            }
            "cpu MHz" => {
                if let Ok(mhz) = val.parse::<f64>()
                    && mhz.is_finite()
                    && mhz > 0.0
                {
                    cur_mhz = Some(mhz.round() as u32);
                }
            }
            _ => {}
        }
    }

    flush_block(
        in_block,
        cur_phys_id,
        cur_core_id,
        cur_mhz,
        &mut packages,
        &mut physical_cores_set,
        &mut per_core_mhz,
    );

    let (pkg_count, logical_capped, physical_cores) = if logical_processors == 0 {
        (0, 0, 0)
    } else {
        let pkgs = (packages.len() as u32).max(1);
        let logical = logical_processors;
        let phys = if !physical_cores_set.is_empty() {
            physical_cores_set.len() as u32
        } else if let Some(c) = cur_cpu_cores {
            c.saturating_mul(pkgs).min(logical).max(1)
        } else {
            logical
        };
        (pkgs, logical, phys)
    };

    LinuxCpuInfo {
        name: if name.is_empty() {
            "Linux CPU".to_owned()
        } else {
            name
        },
        vendor: if vendor.is_empty() {
            "Unknown".to_owned()
        } else {
            vendor
        },
        physical_cores,
        logical_processors: logical_capped,
        packages: pkg_count,
        per_core_mhz,
    }
}

/// Parsed byte-scaled fields from `/proc/meminfo`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LinuxMemInfo {
    pub mem_total_bytes: u64,
    pub mem_available_bytes: Option<u64>,
    pub mem_free_bytes: u64,
    pub buffers_bytes: u64,
    pub cached_bytes: u64,
    pub slab_bytes: Option<u64>,
    pub s_reclaimable_bytes: Option<u64>,
    pub s_unreclaim_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub swap_free_bytes: Option<u64>,
    pub commit_limit_bytes: Option<u64>,
    pub committed_as_bytes: Option<u64>,
}

/// Parses `/proc/meminfo` entries (`kB` -> bytes).
pub(crate) fn parse_proc_meminfo(content: &str) -> LinuxMemInfo {
    let mut out = LinuxMemInfo::default();
    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(num_str) = rest.split_whitespace().next() else {
            continue;
        };
        let Ok(kb) = num_str.parse::<u64>() else {
            continue;
        };
        let bytes = kb.saturating_mul(1024);
        match key.trim() {
            "MemTotal" => out.mem_total_bytes = bytes,
            "MemAvailable" => out.mem_available_bytes = Some(bytes),
            "MemFree" => out.mem_free_bytes = bytes,
            "Buffers" => out.buffers_bytes = bytes,
            "Cached" => out.cached_bytes = bytes,
            "Slab" => out.slab_bytes = Some(bytes),
            "SReclaimable" => out.s_reclaimable_bytes = Some(bytes),
            "SUnreclaim" => out.s_unreclaim_bytes = Some(bytes),
            "SwapTotal" => out.swap_total_bytes = Some(bytes),
            "SwapFree" => out.swap_free_bytes = Some(bytes),
            "CommitLimit" => out.commit_limit_bytes = Some(bytes),
            "Committed_AS" => out.committed_as_bytes = Some(bytes),
            _ => {}
        }
    }
    out
}

/// Parses integer uptime seconds from `/proc/uptime`.
pub(crate) fn parse_proc_uptime(content: &str) -> Option<u64> {
    let first = content.split_whitespace().next()?;
    let secs = first.parse::<f64>().ok()?;
    (secs.is_finite() && secs >= 0.0).then_some(secs.floor() as u64)
}

/// Parses OS name (`PRETTY_NAME` or `NAME`) and optional `VERSION_ID` from `/etc/os-release`.
pub(crate) fn parse_os_release(content: &str) -> (String, Option<String>) {
    let mut pretty = None;
    let mut name = None;
    let mut version_id = None;
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let val = v.trim().trim_matches('"').trim_matches('\'').to_owned();
        if val.is_empty() {
            continue;
        }
        match k.trim() {
            "PRETTY_NAME" => pretty = Some(val),
            "NAME" => name = Some(val),
            "VERSION_ID" => version_id = Some(val),
            _ => {}
        }
    }
    let display = pretty.or(name).unwrap_or_else(|| "Linux".to_owned());
    (display, version_id)
}

/// Parsed counters for one block device in `/proc/diskstats`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiskStatEntry {
    pub name: String,
    pub reads_completed: u64,
    pub sectors_read: u64,
    pub ms_reading: u64,
    pub writes_completed: u64,
    pub sectors_written: u64,
    pub ms_writing: u64,
    pub io_in_progress: u64,
    pub weighted_io_ms: u64,
}

/// Parses `/proc/diskstats` rows.
pub(crate) fn parse_proc_diskstats(content: &str) -> Vec<DiskStatEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 14 {
            continue;
        }
        let name = parts[2].to_owned();
        let Ok(reads_completed) = parts[3].parse::<u64>() else {
            continue;
        };
        let Ok(sectors_read) = parts[5].parse::<u64>() else {
            continue;
        };
        let ms_reading = parts[6].parse::<u64>().unwrap_or(0);
        let Ok(writes_completed) = parts[7].parse::<u64>() else {
            continue;
        };
        let Ok(sectors_written) = parts[9].parse::<u64>() else {
            continue;
        };
        let ms_writing = parts[10].parse::<u64>().unwrap_or(0);
        let Ok(io_in_progress) = parts[11].parse::<u64>() else {
            continue;
        };
        let Ok(weighted_io_ms) = parts[13].parse::<u64>() else {
            continue;
        };
        entries.push(DiskStatEntry {
            name,
            reads_completed,
            sectors_read,
            ms_reading,
            writes_completed,
            sectors_written,
            ms_writing,
            io_in_progress,
            weighted_io_ms,
        });
    }
    entries
}

/// Computes average I/O latency in milliseconds from two `/proc/diskstats` snapshots.
#[must_use]
pub(crate) fn compute_avg_latency_ms(prev: &DiskStatEntry, curr: &DiskStatEntry) -> Option<f64> {
    let d_reads = curr.reads_completed.checked_sub(prev.reads_completed)?;
    let d_writes = curr.writes_completed.checked_sub(prev.writes_completed)?;
    let d_ios = d_reads.saturating_add(d_writes);
    if d_ios == 0 {
        return None;
    }
    let d_ms_r = curr.ms_reading.saturating_sub(prev.ms_reading);
    let d_ms_w = curr.ms_writing.saturating_sub(prev.ms_writing);
    let avg = (d_ms_r.saturating_add(d_ms_w) as f64) / (d_ios as f64);
    avg.is_finite().then_some(avg)
}

/// Parsed per-interface cumulative counters from `/proc/net/dev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NetDevEntry {
    pub name: String,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub rx_errs: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
    pub tx_errs: u64,
}

/// Parses `/proc/net/dev` rows (skips the two header lines).
pub(crate) fn parse_proc_net_dev(content: &str) -> Vec<NetDevEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if fields.len() < 16 {
            continue;
        }
        let Ok(rx_bytes) = fields[0].parse::<u64>() else {
            continue;
        };
        let Ok(rx_packets) = fields[1].parse::<u64>() else {
            continue;
        };
        let Ok(rx_errs) = fields[2].parse::<u64>() else {
            continue;
        };
        let Ok(tx_bytes) = fields[8].parse::<u64>() else {
            continue;
        };
        let Ok(tx_packets) = fields[9].parse::<u64>() else {
            continue;
        };
        let Ok(tx_errs) = fields[10].parse::<u64>() else {
            continue;
        };
        entries.push(NetDevEntry {
            name: iface.trim().to_owned(),
            rx_bytes,
            rx_packets,
            rx_errs,
            tx_bytes,
            tx_packets,
            tx_errs,
        });
    }
    entries
}

/// Computes positive rate per second from monotonic counters (`None` on reset or zero elapsed).
#[must_use]
pub(crate) fn compute_rate_delta(prev: u64, curr: u64, elapsed_secs: f64) -> Option<u64> {
    if elapsed_secs <= 0.0 || !elapsed_secs.is_finite() || curr < prev {
        return None;
    }
    let rate = ((curr - prev) as f64) / elapsed_secs;
    (rate.is_finite() && rate >= 0.0).then_some(rate.round() as u64)
}

/// Converts Linux hwmon / thermal_zone millidegrees Celsius text to `f64` °C.
#[must_use]
pub(crate) fn parse_hwmon_millidegrees(raw: &str) -> Option<f64> {
    let milli = raw.trim().parse::<i64>().ok()?;
    let celsius = (milli as f64) / 1000.0;
    ((-40.0..=150.0).contains(&celsius)).then_some(celsius)
}

/// Parses a Linux `powercap` RAPL `energy_uj` or `max_energy_range_uj` counter value (microjoules).
#[must_use]
pub(crate) fn parse_rapl_energy_uj(raw: &str) -> Option<u64> {
    raw.trim().parse::<u64>().ok()
}

/// Returns the safe single-wrap elapsed ceiling in seconds for a RAPL energy counter.
///
/// For real hardware-scale counters (`>= 1 kJ`), caps elapsed time assuming up to `500 W`
/// draw per socket (at most `3600.0 s`) so 32-bit counters (~65 kJ) reject multi-wrap gaps
/// on modern high-TDP CPUs instead of silently under-reporting power. When `max_range_uj`
/// is unknown, caps at a conservative `120.0 s`.
#[must_use]
pub(crate) fn rapl_max_safe_elapsed_secs(max_range_uj: Option<u64>) -> f64 {
    match max_range_uj {
        Some(max_range) if max_range >= 1_000_000_000 => {
            ((max_range as f64) / 1_000_000.0 / 500.0).clamp(1.0, 3600.0)
        }
        _ => 120.0,
    }
}

/// Computes unrounded CPU package power draw in Watts from two Linux RAPL microjoule samples,
/// handling counter wraparound cleanly when `max_range_uj` is available.
///
/// Returns `None` when:
/// - `elapsed_secs` is non-positive, non-finite, or exceeds [`rapl_max_safe_elapsed_secs`].
/// - `delta_uj == 0` (e.g., poll interval shorter than the firmware energy update window),
///   avoiding fabricated `0.0 W` readings.
/// - `curr_uj < prev_uj` without a valid `max_range_uj >= prev_uj`.
/// - Resulting power is not finite or outside `(0.0, 2000.0]`.
#[must_use]
pub(crate) fn compute_rapl_power_watts(
    prev_uj: u64,
    curr_uj: u64,
    max_range_uj: Option<u64>,
    elapsed_secs: f64,
) -> Option<f64> {
    let max_safe_elapsed = rapl_max_safe_elapsed_secs(max_range_uj);
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 || elapsed_secs > max_safe_elapsed {
        return None;
    }
    let delta_uj = if curr_uj >= prev_uj {
        curr_uj - prev_uj
    } else if let Some(max_range) = max_range_uj
        && max_range >= prev_uj
    {
        (max_range - prev_uj).saturating_add(curr_uj)
    } else {
        return None;
    };
    if delta_uj == 0 {
        return None;
    }
    let watts = ((delta_uj as f64) / 1_000_000.0) / elapsed_secs;
    (watts.is_finite() && watts > 0.0 && watts <= 2000.0).then_some(watts)
}

/// Normalizes `/sys/class/power_supply/*` inputs into CHL [`BatteryInfo`].
#[must_use]
pub(crate) fn parse_battery_info(
    has_battery: Option<bool>,
    ac_online: Option<bool>,
    capacity: Option<u8>,
    status: Option<&str>,
) -> BatteryInfo {
    let charge_percent = capacity.map(|c| c.min(100));
    let charge_state = if has_battery != Some(true) {
        BatteryChargeState::Unknown
    } else {
        match status.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("charging") => BatteryChargeState::Charging,
            Some("discharging") => BatteryChargeState::Discharging,
            Some("full") => BatteryChargeState::Full,
            Some("not charging") => BatteryChargeState::NotCharging,
            _ => BatteryChargeState::Unknown,
        }
    };
    BatteryInfo {
        has_battery,
        ac_online,
        charge_percent,
        charge_state,
        remaining_seconds: None,
        power_watts: None,
        voltage_volts: None,
        cycle_count: None,
        health_percent: None,
    }
}

/// Parses allocated kernel file descriptors from `/proc/sys/fs/file-nr` (field 0).
#[must_use]
pub(crate) fn parse_proc_file_nr(content: &str) -> Option<u32> {
    content.split_whitespace().next()?.parse::<u32>().ok()
}

/// Parses total OS threads/tasks from `/proc/loadavg` (4th field `running/total`).
#[must_use]
pub(crate) fn parse_proc_loadavg_threads(content: &str) -> Option<u32> {
    let field = content.split_whitespace().nth(3)?;
    let (_, total) = field.split_once('/')?;
    total.parse::<u32>().ok()
}

/// Parses Linux sysfs cache size strings like `"32K"`, `"512K"`, `"18M"`, `"1G"` into bytes.
#[must_use]
pub(crate) fn parse_cache_size_bytes(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if let Some(n) = s.strip_suffix('K').or_else(|| s.strip_suffix('k')) {
        return n.trim().parse::<u64>().ok()?.checked_mul(1024);
    }
    if let Some(n) = s.strip_suffix('M').or_else(|| s.strip_suffix('m')) {
        return n.trim().parse::<u64>().ok()?.checked_mul(1024 * 1024);
    }
    if let Some(n) = s.strip_suffix('G').or_else(|| s.strip_suffix('g')) {
        return n
            .trim()
            .parse::<u64>()
            .ok()?
            .checked_mul(1024 * 1024 * 1024);
    }
    s.parse::<u64>().ok()
}

/// Parses `/proc/self/cgroup` into relative `(v2_path, v1_memory_path, v1_cpu_path)` paths
/// with leading `/` stripped.
#[must_use]
pub(crate) fn parse_proc_self_cgroup(
    content: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut v2 = None;
    let mut v1_mem = None;
    let mut v1_cpu = None;
    for line in content.lines() {
        let mut parts = line.splitn(3, ':');
        let (Some(hier), Some(controllers), Some(path)) =
            (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let rel = path.trim().trim_start_matches('/').to_owned();
        if hier == "0" && controllers.is_empty() {
            v2 = Some(rel);
        } else {
            for ctrl in controllers.split(',') {
                if ctrl == "memory" {
                    v1_mem = Some(rel.clone());
                } else if ctrl == "cpu" || ctrl == "cpuacct" {
                    v1_cpu = Some(rel.clone());
                }
            }
        }
    }
    (v2, v1_mem, v1_cpu)
}

/// Parses cgroup v1 (`cpu.cfs_quota_us`, `cpu.cfs_period_us`) into effective CPU quota in cores.
#[must_use]
pub(crate) fn parse_cgroup_v1_cpu_quota(
    quota_us: Option<&str>,
    period_us: Option<&str>,
) -> Option<f64> {
    let quota = quota_us?.trim().parse::<f64>().ok()?;
    let period = period_us?.trim().parse::<f64>().ok()?;
    (quota.is_finite() && period.is_finite() && quota > 0.0 && period > 0.0)
        .then_some(quota / period)
}

/// Parses cgroup v2 (`memory.max`, `memory.current`, `cpu.max`) into [`crate::types::ContainerLimits`].
///
/// Returns `None` unless at least one **actual resource limit** (`memory_limit_bytes` or
/// `cpu_quota_cores`) is configured, preventing false positives on bare-metal hosts without limits.
#[must_use]
pub(crate) fn parse_cgroup_v2_limits(
    memory_max: Option<&str>,
    memory_current: Option<&str>,
    cpu_max: Option<&str>,
) -> Option<crate::types::ContainerLimits> {
    let memory_limit_bytes = memory_max
        .map(str::trim)
        .filter(|&s| !s.is_empty() && s != "max")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|&v| v > 0 && v < (1u64 << 60));

    let memory_current_bytes = memory_current
        .map(str::trim)
        .and_then(|s| s.parse::<u64>().ok());

    let cpu_quota_cores = cpu_max.and_then(|raw| {
        let mut parts = raw.split_whitespace();
        let quota_str = parts.next()?;
        if quota_str == "max" {
            return None;
        }
        let quota = quota_str.parse::<f64>().ok()?;
        let period = parts.next()?.parse::<f64>().ok()?;
        (quota.is_finite() && period.is_finite() && quota > 0.0 && period > 0.0)
            .then_some(quota / period)
    });

    if memory_limit_bytes.is_none() && cpu_quota_cores.is_none() {
        None
    } else {
        Some(crate::types::ContainerLimits {
            memory_limit_bytes,
            memory_current_bytes,
            cpu_quota_cores,
        })
    }
}

/// Natural sort comparison for sysfs names (`nvme2n1` < `nvme10n1`, `hwmon2` < `hwmon10`).
#[must_use]
pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.as_bytes().iter().peekable();
    let mut bi = b.as_bytes().iter().peekable();
    while let (Some(&ac), Some(&bc)) = (ai.peek(), bi.peek()) {
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let mut an: u64 = 0;
            let mut bn: u64 = 0;
            while let Some(&&d) = ai.peek() {
                if !d.is_ascii_digit() {
                    break;
                }
                an = an.saturating_mul(10).saturating_add(u64::from(d - b'0'));
                ai.next();
            }
            while let Some(&&d) = bi.peek() {
                if !d.is_ascii_digit() {
                    break;
                }
                bn = bn.saturating_mul(10).saturating_add(u64::from(d - b'0'));
                bi.next();
            }
            match an.cmp(&bn) {
                std::cmp::Ordering::Equal => continue,
                ord => return ord,
            }
        }
        match ac.cmp(bc) {
            std::cmp::Ordering::Equal => {
                ai.next();
                bi.next();
            }
            ord => return ord,
        }
    }
    a.len().cmp(&b.len())
}
