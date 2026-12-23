//! Windows storage provider: logical volumes, physical disks, and best-effort SMART/temperature probes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW, OPEN_EXISTING,
};
use windows::core::{HSTRING, PCWSTR};

use crate::error::ChlError;
use crate::providers::StorageProvider;
use crate::providers::windows::pdh::{PdhCounter, PdhQuery};
use crate::providers::windows::{OwnedWinHandle, utf16_z_to_string};
use crate::sensors::storage as storage_sensors;
mod ioctl;

#[cfg(test)]
pub(crate) use ioctl::*;
use ioctl::{
    probe_disk_health, query_device_descriptor, query_disk_capacity, refresh_disk_health,
    status_to_reading,
};

use crate::types::{
    BusType, DataSource, DiskHealthInfo, DriveType, HardwareCategory, LogicalVolumeInfo,
    PhysicalDiskInfo, ReadingStatus, SensorReading, SensorUnit, SensorValue, StorageSnapshot,
};

const MAX_PHYSICAL_DRIVES: u32 = 64;
const EARLY_STOP_INDEX: u32 = 16;
const MAX_CONSECUTIVE_MISSES: u32 = 8;

struct KnownInternalDisk {
    index: u32,
    serial: String,
    model: String,
    miss_count: u8,
}

/// Native Windows storage monitoring provider with configurable topology, health caching, and throughput PDH.
pub struct WindowsStorageProvider {
    enable_smart_probe: bool,
    topology_refresh_interval: Option<Duration>,
    health_refresh_interval: Option<Duration>,
    cached_disks: Vec<PhysicalDiskInfo>,
    disk_wide_paths: HashMap<u32, HSTRING>,
    volume_meta_cache: HashMap<String, (DriveType, String, String)>,
    known_internal_disks: Vec<KnownInternalDisk>,
    last_topology_scan: Option<Instant>,
    last_health_scan: Option<Instant>,
    pdh_initialized: bool,
    pdh: Option<PdhQuery>,
    read_counter: Option<PdhCounter>,
    write_counter: Option<PdhCounter>,
    read_iops_counter: Option<PdhCounter>,
    write_iops_counter: Option<PdhCounter>,
    latency_counter: Option<PdhCounter>,
    queue_len_counter: Option<PdhCounter>,
}

impl WindowsStorageProvider {
    #[must_use]
    pub fn new(
        enable_smart_probe: bool,
        topology_refresh_interval: Option<Duration>,
        health_refresh_interval: Option<Duration>,
    ) -> Self {
        Self {
            enable_smart_probe,
            topology_refresh_interval,
            health_refresh_interval,
            cached_disks: Vec::new(),
            disk_wide_paths: HashMap::new(),
            volume_meta_cache: HashMap::new(),
            known_internal_disks: Vec::new(),
            last_topology_scan: None,
            last_health_scan: None,
            pdh_initialized: false,
            pdh: None,
            read_counter: None,
            write_counter: None,
            read_iops_counter: None,
            write_iops_counter: None,
            latency_counter: None,
            queue_len_counter: None,
        }
    }

    fn ensure_pdh_initialized(&mut self) {
        if self.pdh_initialized {
            return;
        }
        self.pdh_initialized = true;
        if let Ok(mut q) = PdhQuery::open() {
            let r = q
                .add_english_counter(r"\PhysicalDisk(*)\Disk Read Bytes/sec")
                .ok();
            let w = q
                .add_english_counter(r"\PhysicalDisk(*)\Disk Write Bytes/sec")
                .ok();
            let ri = q
                .add_english_counter(r"\PhysicalDisk(*)\Disk Reads/sec")
                .ok();
            let wi = q
                .add_english_counter(r"\PhysicalDisk(*)\Disk Writes/sec")
                .ok();
            let lat = q
                .add_english_counter(r"\PhysicalDisk(*)\Avg. Disk sec/Transfer")
                .ok();
            let ql = q
                .add_english_counter(r"\PhysicalDisk(*)\Current Disk Queue Length")
                .ok();
            if r.is_some()
                || w.is_some()
                || ri.is_some()
                || wi.is_some()
                || lat.is_some()
                || ql.is_some()
            {
                let _ = q.collect();
                self.pdh = Some(q);
                self.read_counter = r;
                self.write_counter = w;
                self.read_iops_counter = ri;
                self.write_iops_counter = wi;
                self.latency_counter = lat;
                self.queue_len_counter = ql;
            }
        }
    }
}

/// Parses PDH `\PhysicalDisk(*)` instance name like `"0 C: D:"` into disk index `Some(0)`.
pub(crate) fn parse_pdh_disk_index(instance_name: &str) -> Option<u32> {
    let trimmed = instance_name.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("_Total") {
        return None;
    }
    trimmed.split_whitespace().next()?.parse::<u32>().ok()
}

fn is_refresh_due(last: Option<Instant>, interval: Option<Duration>) -> bool {
    match (last, interval) {
        (None, _) => true,
        (_, None) => true,
        (Some(t), Some(dur)) => t.elapsed() >= dur,
    }
}

impl StorageProvider for WindowsStorageProvider {
    fn clear_caches(&mut self) {
        self.known_internal_disks.clear();
        self.cached_disks.clear();
        self.disk_wide_paths.clear();
        self.volume_meta_cache.clear();
        self.last_topology_scan = None;
        self.last_health_scan = None;
    }

    fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
        let topology_due = is_refresh_due(self.last_topology_scan, self.topology_refresh_interval);
        if topology_due {
            let (disks, internal_flags) = enumerate_physical_disks(self.enable_smart_probe);
            self.cached_disks = disks;
            self.disk_wide_paths.clear();
            self.volume_meta_cache.clear();
            for known in &mut self.known_internal_disks {
                known.miss_count = known.miss_count.saturating_add(1);
            }
            for (d, &is_removable) in self.cached_disks.iter().zip(&internal_flags) {
                self.disk_wide_paths
                    .insert(d.index, HSTRING::from(&d.device_path));
                if !is_removable
                    && matches!(d.bus_type, BusType::Sata | BusType::Nvme | BusType::Ata)
                {
                    let serial = d.serial.as_deref().unwrap_or("");
                    if let Some(existing) = self.known_internal_disks.iter_mut().find(|k| {
                        if !serial.is_empty() && !k.serial.is_empty() {
                            k.serial == serial
                        } else {
                            k.index == d.index && k.model == d.model
                        }
                    }) {
                        existing.index = d.index;
                        existing.model.clone_from(&d.model);
                        if !serial.is_empty() {
                            existing.serial = serial.to_owned();
                        }
                        existing.miss_count = 0;
                    } else if let Some(slot_owner) = (!serial.is_empty())
                        .then(|| {
                            self.known_internal_disks.iter_mut().find(|k| {
                                k.index == d.index && !k.serial.is_empty() && k.serial != serial
                            })
                        })
                        .flatten()
                    {
                        // A healthy drive with a different serial replaced the old drive in the same slot.
                        slot_owner.serial = serial.to_owned();
                        slot_owner.model.clone_from(&d.model);
                        slot_owner.miss_count = 0;
                    } else {
                        self.known_internal_disks.push(KnownInternalDisk {
                            index: d.index,
                            serial: serial.to_owned(),
                            model: d.model.clone(),
                            miss_count: 0,
                        });
                    }
                }
            }
            let now = Instant::now();
            self.last_topology_scan = Some(now);
            if self.enable_smart_probe {
                self.last_health_scan = Some(now);
            }
        } else if self.enable_smart_probe
            && is_refresh_due(self.last_health_scan, self.health_refresh_interval)
        {
            for disk in &mut self.cached_disks {
                if let Some(wide_path) = self.disk_wide_paths.get(&disk.index) {
                    disk.health = refresh_disk_health(wide_path, disk.bus_type == BusType::Nvme);
                }
            }
            self.last_health_scan = Some(Instant::now());
        }

        for disk in &mut self.cached_disks {
            disk.read_bytes_per_sec = None;
            disk.write_bytes_per_sec = None;
            disk.read_iops = None;
            disk.write_iops = None;
            disk.avg_latency_ms = None;
            disk.queue_length = None;
        }

        self.ensure_pdh_initialized();
        if let Some(pdh) = self.pdh.as_mut()
            && pdh.collect().is_ok()
            && pdh.samples_collected() >= 2
        {
            let disks = &mut self.cached_disks;
            if let Some(c) = self.read_counter {
                let _ = pdh.for_each_double_array(c, |inst, val| {
                    if let Some(idx) = parse_pdh_disk_index(inst)
                        && let Some(d) = disks.iter_mut().find(|d| d.index == idx)
                    {
                        d.read_bytes_per_sec = Some(val.max(0.0) as u64);
                    }
                });
            }
            if let Some(c) = self.write_counter {
                let _ = pdh.for_each_double_array(c, |inst, val| {
                    if let Some(idx) = parse_pdh_disk_index(inst)
                        && let Some(d) = disks.iter_mut().find(|d| d.index == idx)
                    {
                        d.write_bytes_per_sec = Some(val.max(0.0) as u64);
                    }
                });
            }
            if let Some(c) = self.read_iops_counter {
                let _ = pdh.for_each_double_array(c, |inst, val| {
                    if let Some(idx) = parse_pdh_disk_index(inst)
                        && let Some(d) = disks.iter_mut().find(|d| d.index == idx)
                    {
                        d.read_iops = Some(val.max(0.0));
                    }
                });
            }
            if let Some(c) = self.write_iops_counter {
                let _ = pdh.for_each_double_array(c, |inst, val| {
                    if let Some(idx) = parse_pdh_disk_index(inst)
                        && let Some(d) = disks.iter_mut().find(|d| d.index == idx)
                    {
                        d.write_iops = Some(val.max(0.0));
                    }
                });
            }
            if let Some(c) = self.latency_counter {
                let _ = pdh.for_each_double_array(c, |inst, val| {
                    if let Some(idx) = parse_pdh_disk_index(inst)
                        && let Some(d) = disks.iter_mut().find(|d| d.index == idx)
                    {
                        d.avg_latency_ms = Some(val.max(0.0) * 1000.0);
                    }
                });
            }
            if let Some(c) = self.queue_len_counter {
                let _ = pdh.for_each_double_array(c, |inst, val| {
                    if let Some(idx) = parse_pdh_disk_index(inst)
                        && let Some(d) = disks.iter_mut().find(|d| d.index == idx)
                    {
                        d.queue_length = Some(val.max(0.0));
                    }
                });
            }
        }

        let physical_disks = self.cached_disks.clone();
        let volumes = enumerate_logical_volumes(&mut self.volume_meta_cache);

        let mut sensors = Vec::new();

        for known in &self.known_internal_disks {
            if known.miss_count >= 2 {
                sensors.push(SensorReading::query_failed(
                    format!("storage.disk.{}.link", known.index),
                    format!("Disk {} ({}) Link", known.index, known.model),
                    HardwareCategory::Storage,
                    SensorUnit::Unitless,
                    DataSource::StorageIoctl,
                    "Internal disk vanished (possible SATA/NVMe cable or controller link loss)"
                        .to_owned(),
                ));
            }
        }

        for disk in &physical_disks {
            if let Some(cap) = disk.capacity_bytes {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_capacity_id(disk.index),
                    format!("Disk {} ({}) Capacity", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Unsigned(cap),
                    SensorUnit::Bytes,
                    DataSource::StorageIoctl,
                ));
            } else {
                sensors.push(SensorReading::unavailable(
                    storage_sensors::disk_capacity_id(disk.index),
                    format!("Disk {} ({}) Capacity", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorUnit::Bytes,
                    DataSource::StorageIoctl,
                ));
            }

            if let Some(rbps) = disk.read_bytes_per_sec {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_read_bps_id(disk.index),
                    format!("Disk {} ({}) Read Throughput", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Unsigned(rbps),
                    SensorUnit::BytesPerSecond,
                    DataSource::Pdh,
                ));
            }
            if let Some(wbps) = disk.write_bytes_per_sec {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_write_bps_id(disk.index),
                    format!("Disk {} ({}) Write Throughput", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Unsigned(wbps),
                    SensorUnit::BytesPerSecond,
                    DataSource::Pdh,
                ));
            }
            if let Some(riops) = disk.read_iops {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_read_iops_id(disk.index),
                    format!("Disk {} ({}) Read IOPS", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Float(riops),
                    SensorUnit::Iops,
                    DataSource::Pdh,
                ));
            }
            if let Some(wiops) = disk.write_iops {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_write_iops_id(disk.index),
                    format!("Disk {} ({}) Write IOPS", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Float(wiops),
                    SensorUnit::Iops,
                    DataSource::Pdh,
                ));
            }
            if let Some(lat) = disk.avg_latency_ms {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_latency_ms_id(disk.index),
                    format!("Disk {} ({}) Avg Latency", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Float(lat),
                    SensorUnit::Milliseconds,
                    DataSource::Pdh,
                ));
            }
            if let Some(ql) = disk.queue_length {
                sensors.push(SensorReading::ok(
                    storage_sensors::disk_queue_length_id(disk.index),
                    format!("Disk {} ({}) Queue Length", disk.index, disk.model),
                    HardwareCategory::Storage,
                    SensorValue::Float(ql),
                    SensorUnit::Count,
                    DataSource::Pdh,
                ));
            }

            if self.enable_smart_probe {
                let pred_id = storage_sensors::disk_predict_failure_id(disk.index);
                let pred_name =
                    format!("Disk {} ({}) SMART Predict Failure", disk.index, disk.model);
                sensors.push(
                    match (
                        disk.health.predict_failure,
                        &disk.health.predict_failure_status,
                    ) {
                        (Some(flag), ReadingStatus::Ok) => SensorReading::ok(
                            pred_id,
                            pred_name,
                            HardwareCategory::Storage,
                            SensorValue::Bool(flag),
                            SensorUnit::Unitless,
                            DataSource::StorageIoctl,
                        ),
                        (_, status) => {
                            status_to_reading(pred_id, pred_name, SensorUnit::Unitless, status)
                        }
                    },
                );

                let temp_id = storage_sensors::disk_temperature_id(disk.index);
                let temp_name = format!("Disk {} ({}) Temperature", disk.index, disk.model);
                sensors.push(
                    match (
                        disk.health.temperature_celsius,
                        &disk.health.temperature_status,
                    ) {
                        (Some(temp), ReadingStatus::Ok) => SensorReading::ok(
                            temp_id,
                            temp_name,
                            HardwareCategory::Storage,
                            SensorValue::Float(temp),
                            SensorUnit::Celsius,
                            DataSource::StorageIoctl,
                        ),
                        (_, status) => {
                            status_to_reading(temp_id, temp_name, SensorUnit::Celsius, status)
                        }
                    },
                );

                if let Some(nvme) = &disk.health.nvme_health {
                    sensors.push(SensorReading::ok(
                        storage_sensors::disk_nvme_spare_id(disk.index),
                        format!("Disk {} ({}) NVMe Available Spare", disk.index, disk.model),
                        HardwareCategory::Storage,
                        SensorValue::Unsigned(u64::from(nvme.available_spare_percent)),
                        SensorUnit::Percent,
                        DataSource::StorageIoctl,
                    ));
                    sensors.push(SensorReading::ok(
                        storage_sensors::disk_nvme_percentage_used_id(disk.index),
                        format!("Disk {} ({}) NVMe Wear Used", disk.index, disk.model),
                        HardwareCategory::Storage,
                        SensorValue::Unsigned(u64::from(nvme.percentage_used)),
                        SensorUnit::Percent,
                        DataSource::StorageIoctl,
                    ));
                    let errs = u64::try_from(nvme.media_errors).unwrap_or(u64::MAX);
                    sensors.push(SensorReading::ok(
                        storage_sensors::disk_nvme_media_errors_id(disk.index),
                        format!("Disk {} ({}) NVMe Media Errors", disk.index, disk.model),
                        HardwareCategory::Storage,
                        SensorValue::Unsigned(errs),
                        SensorUnit::Count,
                        DataSource::StorageIoctl,
                    ));
                }
            }
        }

        for vol in &volumes {
            let prefix = if vol.label.is_empty() {
                vol.mount_point.clone()
            } else {
                format!("{} ({})", vol.mount_point, vol.label)
            };

            sensors.push(SensorReading::ok(
                storage_sensors::volume_total_id(&vol.mount_point),
                format!("Volume {prefix} Total"),
                HardwareCategory::Storage,
                SensorValue::Unsigned(vol.total_bytes),
                SensorUnit::Bytes,
                DataSource::Win32Api,
            ));
            sensors.push(SensorReading::ok(
                storage_sensors::volume_free_id(&vol.mount_point),
                format!("Volume {prefix} Free"),
                HardwareCategory::Storage,
                SensorValue::Unsigned(vol.free_bytes),
                SensorUnit::Bytes,
                DataSource::Win32Api,
            ));
            sensors.push(SensorReading::ok(
                storage_sensors::volume_used_id(&vol.mount_point),
                format!("Volume {prefix} Used"),
                HardwareCategory::Storage,
                SensorValue::Unsigned(vol.used_bytes),
                SensorUnit::Bytes,
                DataSource::Win32Api,
            ));
            sensors.push(SensorReading::ok(
                storage_sensors::volume_utilization_id(&vol.mount_point),
                format!("Volume {prefix} Utilization"),
                HardwareCategory::Storage,
                SensorValue::Float(vol.utilization_percent),
                SensorUnit::Percent,
                DataSource::Win32Api,
            ));
        }

        Ok(StorageSnapshot {
            physical_disks,
            volumes,
            sensors,
        })
    }
}

fn enumerate_logical_volumes(
    meta_cache: &mut HashMap<String, (DriveType, String, String)>,
) -> Vec<LogicalVolumeInfo> {
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is writable for `buf.len()` UTF-16 code units.
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    if len == 0 {
        return Vec::new();
    }

    let valid_len = len.min(buf.len());
    let mut volumes = Vec::new();
    let mut start = 0usize;

    while start < valid_len {
        let Some(rel_end) = buf[start..valid_len].iter().position(|&c| c == 0) else {
            break;
        };
        if rel_end == 0 {
            break;
        }

        let slice = &buf[start..start + rel_end];
        let wide_root = PCWSTR(buf[start..].as_ptr());
        let mount_point = String::from_utf16_lossy(slice);
        start += rel_end + 1;

        // Check drive type before querying space so disconnected mapped network drives
        // (`DRIVE_REMOTE` == 4) and optical drives (`DRIVE_CDROM` == 5) cannot stall the mutex.
        // SAFETY: `wide_root` is a NUL-terminated UTF-16 path like `"C:\\"`.
        let drive_code = unsafe { GetDriveTypeW(wide_root) };
        if drive_code == 4 || drive_code == 5 {
            meta_cache.remove(&mount_point);
            continue;
        }

        // Skip optical/unmounted drives that fail space queries cleanly.
        let mut free_available = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        // SAFETY: `wide_root` points to a NUL-terminated UTF-16 entry in `buf`.
        let space_ok = unsafe {
            GetDiskFreeSpaceExW(
                wide_root,
                Some(&mut free_available),
                Some(&mut total_bytes),
                Some(&mut total_free),
            )
        }
        .is_ok();

        if !space_ok || total_bytes == 0 {
            meta_cache.remove(&mount_point);
            continue;
        }

        let (drive_type, label, filesystem) = if let Some(cached) = meta_cache.get(&mount_point) {
            cached.clone()
        } else {
            let drive_type = match drive_code {
                2 => DriveType::Removable,
                3 => DriveType::Fixed,
                4 => DriveType::Network,
                5 => DriveType::CdRom,
                6 => DriveType::RamDisk,
                _ => DriveType::Unknown,
            };

            let mut label_buf = [0u16; 260];
            let mut fs_buf = [0u16; 64];
            // SAFETY: All slices are valid UTF-16 output buffers.
            let info_ok = unsafe {
                GetVolumeInformationW(
                    wide_root,
                    Some(&mut label_buf),
                    None,
                    None,
                    None,
                    Some(&mut fs_buf),
                )
            }
            .is_ok();

            let (label, filesystem) = if info_ok {
                (utf16_z_to_string(&label_buf), utf16_z_to_string(&fs_buf))
            } else {
                (String::new(), String::new())
            };
            if drive_type == DriveType::Fixed {
                meta_cache.insert(
                    mount_point.clone(),
                    (drive_type, label.clone(), filesystem.clone()),
                );
            }
            (drive_type, label, filesystem)
        };

        let used_bytes = total_bytes.saturating_sub(free_available);
        let utilization_percent =
            ((used_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0);

        volumes.push(LogicalVolumeInfo {
            mount_point,
            label,
            filesystem,
            drive_type,
            total_bytes,
            free_bytes: free_available,
            used_bytes,
            utilization_percent,
        });
    }

    volumes
}

fn enumerate_physical_disks(enable_smart_probe: bool) -> (Vec<PhysicalDiskInfo>, Vec<bool>) {
    let mut disks = Vec::new();
    let mut is_removable_flags = Vec::new();

    let mut consecutive_misses: u32 = 0;
    for index in 0..MAX_PHYSICAL_DRIVES {
        let device_path = format!(r"\\.\PhysicalDrive{index}");
        let wide_path = HSTRING::from(&device_path);

        // Open with dwDesiredAccess = 0 (attribute/metadata access, works without administrator rights).
        // SAFETY: `wide_path` is NUL-terminated UTF-16 and standard Win32 flags are passed.
        let handle_res = unsafe {
            CreateFileW(
                &wide_path,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };

        let handle = match handle_res {
            Ok(h) => match OwnedWinHandle::new(h) {
                Some(owned) => {
                    consecutive_misses = 0;
                    owned
                }
                None => {
                    consecutive_misses = consecutive_misses.saturating_add(1);
                    if index >= EARLY_STOP_INDEX && consecutive_misses >= MAX_CONSECUTIVE_MISSES {
                        break;
                    }
                    continue;
                }
            },
            Err(_) => {
                consecutive_misses = consecutive_misses.saturating_add(1);
                if index >= EARLY_STOP_INDEX && consecutive_misses >= MAX_CONSECUTIVE_MISSES {
                    break;
                }
                continue;
            }
        };

        let (vendor, model, firmware, serial, bus_type, is_removable) =
            query_device_descriptor(&handle).unwrap_or_else(|| {
                (
                    None,
                    format!("PhysicalDrive{index}"),
                    None,
                    None,
                    BusType::Unknown,
                    false,
                )
            });

        let capacity_bytes = query_disk_capacity(&handle);

        let health = if enable_smart_probe {
            probe_disk_health(&handle, &wide_path, bus_type == BusType::Nvme)
        } else {
            DiskHealthInfo {
                predict_failure: None,
                temperature_celsius: None,
                nvme_health: None,
                predict_failure_status: ReadingStatus::Unavailable,
                temperature_status: ReadingStatus::Unavailable,
                status: ReadingStatus::Unavailable,
            }
        };

        is_removable_flags.push(is_removable);
        disks.push(PhysicalDiskInfo {
            index,
            device_path,
            model,
            vendor,
            serial,
            firmware,
            bus_type,
            capacity_bytes,
            read_bytes_per_sec: None,
            write_bytes_per_sec: None,
            read_iops: None,
            write_iops: None,
            avg_latency_ms: None,
            queue_length: None,
            health,
        });
    }

    (disks, is_removable_flags)
}
