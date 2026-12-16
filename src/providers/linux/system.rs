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
        let uptime_seconds = fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|s| parse_proc_uptime(&s))
            .unwrap_or(0);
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

        let mut sensors = vec![SensorReading::ok(
            sys_sensors::ID_UPTIME,
            "System Uptime",
            HardwareCategory::System,
            SensorValue::Unsigned(uptime_seconds),
            SensorUnit::Seconds,
            DataSource::ProcFs,
        )];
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
        let Ok(entries) = fs::read_dir("/proc") else {
            return Ok(Vec::new());
        };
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

fn read_linux_battery() -> BatteryInfo {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return parse_battery_info(false, None, None, None);
    };
    let mut has_battery = false;
    let mut ac_online = None;
    let mut capacity = None;
    let mut status = None;

    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(kind) = read_trimmed(&dir.join("type")) else {
            continue;
        };
        if kind.eq_ignore_ascii_case("Mains") {
            ac_online = read_trimmed(&dir.join("online")).map(|v| v == "1");
        } else if kind.eq_ignore_ascii_case("Battery") && !has_battery {
            has_battery = true;
            capacity = read_trimmed(&dir.join("capacity")).and_then(|v| v.parse::<u8>().ok());
            status = read_trimmed(&dir.join("status"));
        }
    }

    parse_battery_info(has_battery, ac_online, capacity, status.as_deref())
}
