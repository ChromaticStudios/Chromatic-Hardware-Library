//! Linux system metadata, DMI hardware identity, uptime, power supply battery, and process listings.

use std::fs;
use std::path::Path;

use crate::error::ChlError;
use crate::providers::SystemProvider;
use crate::providers::linux::parsers::{
    parse_battery_info, parse_cgroup_v2_limits, parse_os_release, parse_proc_uptime,
};
use crate::providers::linux::read_trimmed;
use crate::sensors::system as sys_sensors;
use crate::types::{
    BatteryInfo, DataSource, HardwareCategory, HardwareIdentity, OsInfo, ProcessInfo,
    SensorReading, SensorUnit, SensorValue, SystemSnapshot,
};

/// Native Linux system & DMI telemetry provider.
pub struct LinuxSystemProvider {
    os: OsInfo,
    hardware: HardwareIdentity,
}

impl LinuxSystemProvider {
    #[must_use]
    pub fn new() -> Self {
        let (name, display_version) = fs::read_to_string("/etc/os-release")
            .map(|s| parse_os_release(&s))
            .unwrap_or_else(|_| ("Linux".to_owned(), None));
        let build = read_trimmed(Path::new("/proc/sys/kernel/osrelease")).unwrap_or_default();
        let hostname = read_trimmed(Path::new("/proc/sys/kernel/hostname")).unwrap_or_default();

        let os = OsInfo {
            name,
            display_version,
            build,
            architecture: std::env::consts::ARCH.to_owned(),
            hostname,
        };

        let dmi = Path::new("/sys/class/dmi/id");
        let hardware = HardwareIdentity {
            system_manufacturer: read_trimmed(&dmi.join("sys_vendor")),
            system_product: read_trimmed(&dmi.join("product_name")),
            baseboard_manufacturer: read_trimmed(&dmi.join("board_vendor")),
            baseboard_product: read_trimmed(&dmi.join("board_name")),
            bios_vendor: read_trimmed(&dmi.join("bios_vendor")),
            bios_version: read_trimmed(&dmi.join("bios_version")),
        };

        Self { os, hardware }
    }
}

impl Default for LinuxSystemProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProvider for LinuxSystemProvider {
    fn read(&mut self, include_processes: bool) -> Result<SystemSnapshot, ChlError> {
        let uptime_seconds = read_uptime_from(Path::new("/proc/uptime"));
        let battery = read_linux_battery();

        let processes = if include_processes {
            Some(self.read_processes()?)
        } else {
            None
        };
        let process_count = processes
            .as_ref()
            .map(|p| p.len() as u32)
            .or_else(count_proc_pids);

        let mut sensors = vec![if let Some(secs) = uptime_seconds {
            SensorReading::ok(
                sys_sensors::ID_UPTIME,
                "System Uptime",
                HardwareCategory::System,
                SensorValue::Unsigned(secs),
                SensorUnit::Seconds,
                DataSource::ProcFs,
            )
        } else {
            SensorReading::unavailable(
                sys_sensors::ID_UPTIME,
                "System Uptime",
                HardwareCategory::System,
                SensorUnit::Seconds,
                DataSource::ProcFs,
            )
        }];
        if let Some(count) = process_count {
            sensors.push(SensorReading::ok(
                sys_sensors::ID_PROCESS_COUNT,
                "Running Process Count",
                HardwareCategory::System,
                SensorValue::Unsigned(u64::from(count)),
                SensorUnit::Count,
                DataSource::ProcFs,
            ));
        }

        let container_limits = read_linux_container_limits();

        Ok(SystemSnapshot {
            os: self.os.clone(),
            hardware: self.hardware.clone(),
            uptime_seconds,
            battery,
            container_limits,
            process_count,
            processes,
            sensors,
        })
    }

    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        let entries = fs::read_dir("/proc").map_err(|e| ChlError::ProviderFailed {
            provider: "system",
            message: format!("failed to read /proc: {e}"),
        })?;
        let mut list = Vec::new();
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let Some(pid_str) = fname.to_str() else {
                continue;
            };
            let Ok(pid) = pid_str.parse::<u32>() else {
                continue;
            };
            let pdir = entry.path();
            let name = read_trimmed(&pdir.join("comm")).unwrap_or_else(|| pid_str.to_owned());
            let (parent_pid, thread_count, memory_bytes) =
                parse_proc_pid_status(&pdir.join("status"));
            list.push(ProcessInfo {
                pid,
                parent_pid,
                name,
                thread_count,
                memory_bytes,
            });
        }
        Ok(list)
    }
}

fn count_proc_pids() -> Option<u32> {
    let entries = fs::read_dir("/proc").ok()?;
    let count = entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()))
        })
        .count();
    Some(count as u32)
}

fn parse_proc_pid_status(status_path: &Path) -> (u32, u32, Option<u64>) {
    let Ok(content) = fs::read_to_string(status_path) else {
        return (0, 0, None);
    };
    let mut ppid = 0u32;
    let mut threads = 0u32;
    let mut rss = None;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("PPid:") {
            ppid = rest.trim().parse::<u32>().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("Threads:") {
            threads = rest.trim().parse::<u32>().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("VmRSS:")
            && let Some(num) = rest.split_whitespace().next()
            && let Ok(kb) = num.parse::<u64>()
        {
            rss = Some(kb.saturating_mul(1024));
        }
    }
    (ppid, threads, rss)
}

pub(crate) fn read_uptime_from(path: &Path) -> Option<u64> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| parse_proc_uptime(&s))
}

fn read_linux_battery() -> BatteryInfo {
    read_linux_battery_in(Path::new("/sys/class/power_supply"))
}

pub(crate) fn read_linux_battery_in(root: &Path) -> BatteryInfo {
    let Ok(entries) = fs::read_dir(root) else {
        return parse_battery_info(None, None, None, None);
    };
    let mut has_battery = false;
    let mut battery_count: u32 = 0;
    let mut ac_online = None;
    let mut capacity_sum: u32 = 0;
    let mut capacity_count: u32 = 0;
    let mut energy_now_sum: u128 = 0;
    let mut energy_full_sum: u128 = 0;
    let mut energy_count: u32 = 0;
    let mut charge_now_sum: u128 = 0;
    let mut charge_full_sum: u128 = 0;
    let mut charge_count: u32 = 0;
    let mut any_charging = false;
    let mut any_discharging = false;
    let mut any_full = false;
    let mut any_not_charging = false;

    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(kind) = read_trimmed(&dir.join("type")) else {
            continue;
        };
        if kind.eq_ignore_ascii_case("Mains") {
            if let Some(online) = read_trimmed(&dir.join("online")).map(|v| v == "1") {
                ac_online = Some(ac_online.unwrap_or(false) || online);
            }
        } else if kind.eq_ignore_ascii_case("Battery") {
            // Skip peripheral batteries (mice, headsets, gamepads) that report `scope = Device`.
            if read_trimmed(&dir.join("scope"))
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("Device"))
            {
                continue;
            }
            has_battery = true;
            battery_count = battery_count.saturating_add(1);

            if let (Some(e_now), Some(e_full)) = (
                read_trimmed(&dir.join("energy_now")).and_then(|v| v.parse::<u64>().ok()),
                read_trimmed(&dir.join("energy_full")).and_then(|v| v.parse::<u64>().ok()),
            ) && e_full > 0
            {
                energy_now_sum = energy_now_sum.saturating_add(u128::from(e_now));
                energy_full_sum = energy_full_sum.saturating_add(u128::from(e_full));
                energy_count = energy_count.saturating_add(1);
            } else if let (Some(c_now), Some(c_full)) = (
                read_trimmed(&dir.join("charge_now")).and_then(|v| v.parse::<u64>().ok()),
                read_trimmed(&dir.join("charge_full")).and_then(|v| v.parse::<u64>().ok()),
            ) && c_full > 0
            {
                charge_now_sum = charge_now_sum.saturating_add(u128::from(c_now));
                charge_full_sum = charge_full_sum.saturating_add(u128::from(c_full));
                charge_count = charge_count.saturating_add(1);
            }

            if let Some(cap) =
                read_trimmed(&dir.join("capacity")).and_then(|v| v.parse::<u8>().ok())
            {
                capacity_sum = capacity_sum.saturating_add(u32::from(cap.min(100)));
                capacity_count = capacity_count.saturating_add(1);
            }
            if let Some(st) = read_trimmed(&dir.join("status")) {
                match st.trim().to_ascii_lowercase().as_str() {
                    "charging" => any_charging = true,
                    "discharging" => any_discharging = true,
                    "full" => any_full = true,
                    "not charging" => any_not_charging = true,
                    _ => {}
                }
            }
        }
    }

    let capacity = if battery_count > 0 && energy_count == battery_count && energy_full_sum > 0 {
        Some(
            ((energy_now_sum
                .saturating_mul(100)
                .saturating_add(energy_full_sum / 2))
                / energy_full_sum)
                .min(100) as u8,
        )
    } else if battery_count > 0 && charge_count == battery_count && charge_full_sum > 0 {
        Some(
            ((charge_now_sum
                .saturating_mul(100)
                .saturating_add(charge_full_sum / 2))
                / charge_full_sum)
                .min(100) as u8,
        )
    } else {
        capacity_sum.checked_div(capacity_count).map(|v| v as u8)
    };
    let status = if any_charging {
        Some("Charging")
    } else if any_discharging {
        Some("Discharging")
    } else if any_full {
        Some("Full")
    } else if any_not_charging {
        Some("Not charging")
    } else {
        None
    };
    let mut info = parse_battery_info(Some(has_battery), ac_online, capacity, status);
    if has_battery {
        let (power_watts, voltage_volts, cycle_count, health_percent) =
            read_extended_battery_stats_in(root);
        info.power_watts = power_watts;
        info.voltage_volts = voltage_volts;
        info.cycle_count = cycle_count;
        info.health_percent = health_percent;
    }
    info
}

fn read_extended_battery_stats_in(
    root: &Path,
) -> (Option<f64>, Option<f64>, Option<u32>, Option<f64>) {
    let Ok(entries) = fs::read_dir(root) else {
        return (None, None, None, None);
    };
    let mut total_power_w = 0.0f64;
    let mut any_power = false;
    let mut voltage_v: Option<f64> = None;
    let mut cycle_count: Option<u32> = None;
    let mut full_sum: u128 = 0;
    let mut design_sum: u128 = 0;

    for entry in entries.flatten() {
        let dir = entry.path();
        if !read_trimmed(&dir.join("type")).is_some_and(|k| k.eq_ignore_ascii_case("Battery")) {
            continue;
        }
        if read_trimmed(&dir.join("scope")).is_some_and(|s| s.trim().eq_ignore_ascii_case("Device"))
        {
            continue;
        }
        let v_uv = read_trimmed(&dir.join("voltage_now")).and_then(|s| s.parse::<u64>().ok());
        if voltage_v.is_none()
            && let Some(uv) = v_uv
            && uv > 0
        {
            voltage_v = Some(uv as f64 / 1_000_000.0);
        }
        if let Some(pw) = read_trimmed(&dir.join("power_now"))
            .and_then(|s| s.parse::<i64>().ok())
            .map(|uw| (uw.unsigned_abs() as f64) / 1_000_000.0)
            .or_else(|| {
                let i_ua =
                    read_trimmed(&dir.join("current_now")).and_then(|s| s.parse::<i64>().ok())?;
                let uv = v_uv?;
                Some((i_ua.unsigned_abs() as f64 * uv as f64) / 1_000_000_000_000.0)
            })
            && pw.is_finite()
        {
            total_power_w += pw;
            any_power = true;
        }
        if cycle_count.is_none() {
            cycle_count =
                read_trimmed(&dir.join("cycle_count")).and_then(|s| s.parse::<u32>().ok());
        }
        if let (Some(full), Some(design)) = (
            read_trimmed(&dir.join("energy_full")).and_then(|s| s.parse::<u64>().ok()),
            read_trimmed(&dir.join("energy_full_design")).and_then(|s| s.parse::<u64>().ok()),
        ) && design > 0
        {
            full_sum = full_sum.saturating_add(u128::from(full));
            design_sum = design_sum.saturating_add(u128::from(design));
        } else if let (Some(full), Some(design)) = (
            read_trimmed(&dir.join("charge_full")).and_then(|s| s.parse::<u64>().ok()),
            read_trimmed(&dir.join("charge_full_design")).and_then(|s| s.parse::<u64>().ok()),
        ) && design > 0
        {
            full_sum = full_sum.saturating_add(u128::from(full));
            design_sum = design_sum.saturating_add(u128::from(design));
        }
    }

    let health_percent =
        (design_sum > 0).then(|| ((full_sum as f64 / design_sum as f64) * 100.0).clamp(0.0, 100.0));
    (
        any_power.then_some(total_power_w),
        voltage_v,
        cycle_count,
        health_percent,
    )
}

fn read_linux_container_limits() -> Option<crate::types::ContainerLimits> {
    let mem_max = read_trimmed(Path::new("/sys/fs/cgroup/memory.max"));
    let mem_cur = read_trimmed(Path::new("/sys/fs/cgroup/memory.current"));
    let cpu_max = read_trimmed(Path::new("/sys/fs/cgroup/cpu.max"));
    if let Some(limits) =
        parse_cgroup_v2_limits(mem_max.as_deref(), mem_cur.as_deref(), cpu_max.as_deref())
    {
        return Some(limits);
    }
    let v1_max = read_trimmed(Path::new("/sys/fs/cgroup/memory/memory.limit_in_bytes"));
    let v1_cur = read_trimmed(Path::new("/sys/fs/cgroup/memory/memory.usage_in_bytes"));
    parse_cgroup_v2_limits(v1_max.as_deref(), v1_cur.as_deref(), None)
}
