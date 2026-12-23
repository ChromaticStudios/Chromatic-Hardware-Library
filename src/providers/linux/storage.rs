//! Linux storage provider using `/sys/block`, `/proc/diskstats`, `hwmon`, and `/proc/mounts`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::error::ChlError;
use crate::providers::StorageProvider;
use crate::providers::linux::parsers::{
    DiskStatEntry, compute_rate_delta, parse_hwmon_millidegrees, parse_proc_diskstats,
};
use crate::providers::linux::read_trimmed;
use crate::sensors::storage as storage_sensors;
use crate::types::{
    DataSource, DiskHealthInfo, HardwareCategory, LogicalVolumeInfo, PhysicalDiskInfo,
    ReadingStatus, SensorReading, SensorUnit, SensorValue, StorageSnapshot,
};

struct PrevDiskStat {
    entry: DiskStatEntry,
    at: Instant,
}

/// Native Linux physical block device, IOPS/throughput, and mounted volume provider.
pub struct LinuxStorageProvider {
    enable_smart_probe: bool,
    prev_stats: HashMap<String, PrevDiskStat>,
}

impl LinuxStorageProvider {
    #[must_use]
    pub fn new(enable_smart_probe: bool) -> Self {
        Self {
            enable_smart_probe,
            prev_stats: HashMap::new(),
        }
    }
}

impl StorageProvider for LinuxStorageProvider {
    fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
        let now = Instant::now();
        let diskstats: HashMap<String, DiskStatEntry> = fs::read_to_string("/proc/diskstats")
            .map(|s| {
                parse_proc_diskstats(&s)
                    .into_iter()
                    .map(|e| (e.name.clone(), e))
                    .collect()
            })
            .unwrap_or_default();

        let mut block_names: Vec<String> = fs::read_dir("/sys/block")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| {
                !n.starts_with("loop")
                    && !n.starts_with("ram")
                    && !n.starts_with("dm-")
                    && !n.starts_with("sr")
                    && !n.starts_with("zram")
            })
            .collect();
        block_names.sort();

        let mut physical_disks = Vec::with_capacity(block_names.len());
        let mut sensors = Vec::new();

        for (idx, name) in block_names.iter().enumerate() {
            let index = idx as u32;
            let block_dir = Path::new("/sys/block").join(name);
            let dev_dir = block_dir.join("device");

            let model = read_trimmed(&dev_dir.join("model")).unwrap_or_else(|| name.clone());
            let vendor = read_trimmed(&dev_dir.join("vendor"));
            let serial = read_trimmed(&dev_dir.join("serial"));
            let firmware = read_trimmed(&dev_dir.join("firmware_rev"));
            let bus_type = if name.starts_with("nvme") {
                "NVMe".to_owned()
            } else {
                "Block".to_owned()
            };

            let capacity_bytes = read_trimmed(&block_dir.join("size"))
                .and_then(|s| s.parse::<u64>().ok())
                .map(|sectors| sectors.saturating_mul(512));

            let (read_bytes_per_sec, write_bytes_per_sec, read_iops, write_iops, queue_length) =
                if let Some(curr) = diskstats.get(name) {
                    let rates = if let Some(prev) = self.prev_stats.get(name) {
                        let elapsed = now.duration_since(prev.at).as_secs_f64();
                        let rbps = compute_rate_delta(
                            prev.entry.sectors_read.saturating_mul(512),
                            curr.sectors_read.saturating_mul(512),
                            elapsed,
                        );
                        let wbps = compute_rate_delta(
                            prev.entry.sectors_written.saturating_mul(512),
                            curr.sectors_written.saturating_mul(512),
                            elapsed,
                        );
                        let riops = compute_rate_delta(
                            prev.entry.reads_completed,
                            curr.reads_completed,
                            elapsed,
                        )
                        .map(|v| v as f64);
                        let wiops = compute_rate_delta(
                            prev.entry.writes_completed,
                            curr.writes_completed,
                            elapsed,
                        )
                        .map(|v| v as f64);
                        (rbps, wbps, riops, wiops, Some(curr.io_in_progress as f64))
                    } else {
                        (None, None, None, None, Some(curr.io_in_progress as f64))
                    };
                    self.prev_stats.insert(
                        name.clone(),
                        PrevDiskStat {
                            entry: curr.clone(),
                            at: now,
                        },
                    );
                    rates
                } else {
                    (None, None, None, None, None)
                };

            let temp_c = if self.enable_smart_probe {
                read_block_hwmon_temp(&dev_dir.join("hwmon"))
                    .or_else(|| read_block_hwmon_temp(&block_dir.join("hwmon")))
                    .or_else(|| read_block_hwmon_temp(&dev_dir.join("device").join("hwmon")))
            } else {
                None
            };
            let temp_status = if temp_c.is_some() {
                ReadingStatus::Ok
            } else {
                ReadingStatus::Unavailable
            };

            if let Some(cap) = capacity_bytes {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_capacity_id(index),
                    format!("Disk {index} ({model}) Capacity"),
                    HardwareCategory::Storage,
                    SensorValue::Unsigned(cap),
                    SensorUnit::Bytes,
                    DataSource::SysFs,
                ));
            }
            if let Some(rbps) = read_bytes_per_sec {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_read_bps_id(index),
                    format!("Disk {index} ({model}) Read Throughput"),
                    HardwareCategory::Storage,
                    SensorValue::Unsigned(rbps),
                    SensorUnit::BytesPerSecond,
                    DataSource::ProcFs,
                ));
            }
            if let Some(wbps) = write_bytes_per_sec {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_write_bps_id(index),
                    format!("Disk {index} ({model}) Write Throughput"),
                    HardwareCategory::Storage,
                    SensorValue::Unsigned(wbps),
                    SensorUnit::BytesPerSecond,
                    DataSource::ProcFs,
                ));
            }
            if let Some(t) = temp_c {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_temperature_id(index),
                    format!("Disk {index} ({model}) Temperature"),
                    HardwareCategory::Storage,
                    SensorValue::Float(t),
                    SensorUnit::Celsius,
                    DataSource::Hwmon,
                ));
            }

            physical_disks.push(PhysicalDiskInfo {
                index,
                device_path: format!("/dev/{name}"),
                model,
                vendor,
                serial,
                firmware,
                bus_type,
                capacity_bytes,
                read_bytes_per_sec,
                write_bytes_per_sec,
                read_iops,
                write_iops,
                avg_latency_ms: None,
                queue_length,
                health: DiskHealthInfo {
                    predict_failure: None,
                    temperature_celsius: temp_c,
                    nvme_health: None,
                    predict_failure_status: ReadingStatus::Unsupported,
                    temperature_status: temp_status,
                    status: ReadingStatus::Unsupported,
                },
            });
        }

        let volumes = enumerate_mounted_volumes();

        Ok(StorageSnapshot {
            physical_disks,
            volumes,
            sensors,
        })
    }
}

fn read_block_hwmon_temp(hwmon_root: &Path) -> Option<f64> {
    let entries = fs::read_dir(hwmon_root).ok()?;
    for entry in entries.flatten() {
        if let Some(raw) = read_trimmed(&entry.path().join("temp1_input"))
            && let Some(t) = parse_hwmon_millidegrees(&raw)
        {
            return Some(t);
        }
    }
    None
}

/// Decodes octal escape sequences in `/proc/mounts` fields (e.g. `\040` -> `' '`).
pub(crate) fn unescape_proc_mount_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && (b'0'..=b'3').contains(&bytes[i + 1])
            && (b'0'..=b'7').contains(&bytes[i + 2])
            && (b'0'..=b'7').contains(&bytes[i + 3])
        {
            let val =
                ((bytes[i + 1] - b'0') << 6) | ((bytes[i + 2] - b'0') << 3) | (bytes[i + 3] - b'0');
            out.push(val);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn enumerate_mounted_volumes() -> Vec<LogicalVolumeInfo> {
    let Ok(mounts) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut volumes = Vec::new();
    for line in mounts.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let source = parts[0];
        let mount_point = unescape_proc_mount_path(parts[1]);
        let filesystem = parts[2];
        if !source.starts_with("/dev/") {
            continue;
        }
        let Some((total_bytes, free_bytes)) = query_statvfs(&mount_point) else {
            continue;
        };
        if total_bytes == 0 {
            continue;
        }
        let used_bytes = total_bytes.saturating_sub(free_bytes);
        let utilization_percent =
            ((used_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0);

        volumes.push(LogicalVolumeInfo {
            mount_point,
            label: String::new(),
            filesystem: filesystem.to_owned(),
            drive_type: "Fixed".to_owned(),
            total_bytes,
            free_bytes,
            used_bytes,
            utilization_percent,
        });
    }
    volumes
}

#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)]
fn query_statvfs(mount_point: &str) -> Option<(u64, u64)> {
    use std::ffi::CString;
    let c_path = CString::new(mount_point).ok()?;
    let mut stat: libc::statvfs = unsafe { core::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated C string and `stat` is a zeroed out-struct.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let frsize = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    let total = (stat.f_blocks as u64).saturating_mul(frsize);
    let avail = (stat.f_bavail as u64).saturating_mul(frsize);
    Some((total, avail))
}

#[cfg(not(target_os = "linux"))]
fn query_statvfs(_mount_point: &str) -> Option<(u64, u64)> {
    None
}
