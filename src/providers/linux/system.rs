//! Linux system metadata, DMI hardware identity, uptime, power supply battery, and process listings.

use std::fs;
use std::path::Path;

use crate::error::ChlError;
use crate::providers::SystemProvider;
use crate::providers::linux::parsers::{parse_battery_info, parse_os_release, parse_proc_uptime};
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

        Ok(SystemSnapshot {
            os: self.os.clone(),
            hardware: self.hardware.clone(),
            uptime_seconds,
            battery,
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
    parse_battery_info(Some(has_battery), ac_online, capacity, status)
}
