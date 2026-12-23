//! Windows storage provider: logical volumes, physical disks, and best-effort SMART/temperature probes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, GENERIC_READ,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
    GetDriveTypeW, GetLogicalDriveStringsW, GetVolumeInformationW, OPEN_EXISTING, STORAGE_BUS_TYPE,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DISK_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_PREDICT_FAILURE,
    IOCTL_STORAGE_QUERY_PROPERTY, NVMeDataTypeLogPage, PropertyStandardQuery, ProtocolTypeNvme,
    STORAGE_DEVICE_DESCRIPTOR, STORAGE_PREDICT_FAILURE, STORAGE_PROPERTY_QUERY,
    STORAGE_PROTOCOL_DATA_DESCRIPTOR, STORAGE_PROTOCOL_SPECIFIC_DATA,
    STORAGE_TEMPERATURE_DATA_DESCRIPTOR, StorageAdapterProtocolSpecificProperty,
    StorageDeviceProperty, StorageDeviceTemperatureProperty,
};
use windows::core::{HSTRING, PCWSTR};

use crate::error::ChlError;
use crate::providers::StorageProvider;
use crate::providers::windows::pdh::{PdhCounter, PdhQuery};
use crate::providers::windows::{OwnedWinHandle, utf16_z_to_string};
use crate::sensors::storage as storage_sensors;
use crate::types::{
    BusType, DataSource, DiskHealthInfo, DriveType, HardwareCategory, LogicalVolumeInfo,
    NvmeHealthInfo, PhysicalDiskInfo, ReadingStatus, SensorReading, SensorUnit, SensorValue,
    StorageSnapshot,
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

#[allow(clippy::type_complexity)]
fn query_device_descriptor(
    handle: &OwnedWinHandle,
) -> Option<(
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    BusType,
    bool,
)> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };

    let mut out_buf = [0u8; 1024];
    let mut bytes_returned: u32 = 0;

    // SAFETY: `query` is a valid input struct and `out_buf` is a 1024-byte writable buffer.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out_buf.as_mut_ptr().cast()),
            out_buf.len() as u32,
            Some(&mut bytes_returned),
            None,
        )
    }
    .is_ok();

    let valid_bytes = (bytes_returned as usize).min(out_buf.len());
    if !ok || valid_bytes < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return None;
    }

    parse_storage_device_descriptor_full(&out_buf[..valid_bytes])
}

#[allow(clippy::type_complexity)]
pub(crate) fn parse_storage_device_descriptor_full(
    buf: &[u8],
) -> Option<(
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    BusType,
    bool,
)> {
    if buf.len() < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return None;
    }

    // Read fields individually via `offset_of!` rather than materializing a full
    // `STORAGE_DEVICE_DESCRIPTOR`, because `windows` types `RemovableMedia` and
    // `CommandQueueing` as Rust `bool` and any non-0/1 byte from a driver is UB.
    let read_u32 = |offset: usize| -> u32 {
        // SAFETY: `buf.len() >= size_of::<STORAGE_DEVICE_DESCRIPTOR>()` is verified above
        // and each field offset + `size_of::<u32>()` lies within the struct.
        unsafe { buf.as_ptr().add(offset).cast::<u32>().read_unaligned() }
    };

    let vendor_offset = read_u32(core::mem::offset_of!(
        STORAGE_DEVICE_DESCRIPTOR,
        VendorIdOffset
    )) as usize;
    let product_offset = read_u32(core::mem::offset_of!(
        STORAGE_DEVICE_DESCRIPTOR,
        ProductIdOffset
    )) as usize;
    let revision_offset = read_u32(core::mem::offset_of!(
        STORAGE_DEVICE_DESCRIPTOR,
        ProductRevisionOffset
    )) as usize;
    let serial_offset = read_u32(core::mem::offset_of!(
        STORAGE_DEVICE_DESCRIPTOR,
        SerialNumberOffset
    )) as usize;
    // SAFETY: `buf.len() >= size_of::<STORAGE_DEVICE_DESCRIPTOR>()` and `BusType` is a
    // `#[repr(transparent)]` wrapper around `i32` (valid for all bit patterns).
    let bus_type_raw = unsafe {
        buf.as_ptr()
            .add(core::mem::offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType))
            .cast::<STORAGE_BUS_TYPE>()
            .read_unaligned()
    };
    let removable_media = buf
        .get(core::mem::offset_of!(
            STORAGE_DEVICE_DESCRIPTOR,
            RemovableMedia
        ))
        .copied()
        .unwrap_or(0)
        != 0;

    let vendor = extract_cstr_at(buf, vendor_offset);
    let product = extract_cstr_at(buf, product_offset);
    let revision = extract_cstr_at(buf, revision_offset);
    let serial = extract_cstr_at(buf, serial_offset);
    let bus_type = format_bus_type(bus_type_raw);

    let model = match (&vendor, &product) {
        (Some(v), Some(p)) if !p.to_ascii_lowercase().starts_with(&v.to_ascii_lowercase()) => {
            format!("{v} {p}")
        }
        (_, Some(p)) => p.clone(),
        (Some(v), None) => v.clone(),
        (None, None) => "Storage Device".to_owned(),
    };

    Some((vendor, model, revision, serial, bus_type, removable_media))
}

/// Pure-Rust parser for Windows `STORAGE_DEVICE_DESCRIPTOR` bytes.
#[cfg(test)]
#[allow(clippy::type_complexity)]
pub(crate) fn parse_storage_device_descriptor(
    buf: &[u8],
) -> Option<(
    Option<String>,
    String,
    Option<String>,
    Option<String>,
    BusType,
)> {
    let (v, m, r, s, b, _) = parse_storage_device_descriptor_full(buf)?;
    Some((v, m, r, s, b))
}

fn extract_cstr_at(buf: &[u8], offset: usize) -> Option<String> {
    if offset == 0 || offset >= buf.len() {
        return None;
    }
    let slice = &buf[offset..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let s = String::from_utf8_lossy(&slice[..end]).trim().to_owned();
    if s.is_empty() { None } else { Some(s) }
}

fn format_bus_type(bus: STORAGE_BUS_TYPE) -> BusType {
    match bus.0 {
        1 => BusType::Scsi,
        2 | 3 => BusType::Ata,
        7 => BusType::Usb,
        8 => BusType::Raid,
        10 => BusType::Sas,
        11 => BusType::Sata,
        12 => BusType::Sd,
        13 => BusType::Mmc,
        14 => BusType::Virtual,
        15 => BusType::FileBackedVirtual,
        16 => BusType::Spaces,
        17 => BusType::Nvme,
        19 => BusType::Ufs,
        _ => BusType::Unknown,
    }
}

fn query_disk_capacity(handle: &OwnedWinHandle) -> Option<u64> {
    let mut geometry = DISK_GEOMETRY_EX::default();
    let mut bytes_returned: u32 = 0;

    // SAFETY: `geometry` is an initialized out-struct for `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_DISK_GET_DRIVE_GEOMETRY_EX,
            None,
            0,
            Some((&raw mut geometry).cast()),
            size_of::<DISK_GEOMETRY_EX>() as u32,
            Some(&mut bytes_returned),
            None,
        )
    }
    .is_ok();

    if ok && geometry.DiskSize > 0 {
        Some(geometry.DiskSize as u64)
    } else {
        None
    }
}

fn status_to_reading(
    id: String,
    name: String,
    unit: SensorUnit,
    status: &ReadingStatus,
) -> SensorReading {
    match status {
        ReadingStatus::AccessDenied => SensorReading::access_denied(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
        ),
        ReadingStatus::HardwareNotSupported => SensorReading::hardware_not_supported(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
        ),
        ReadingStatus::Unsupported => SensorReading::unsupported(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
        ),
        ReadingStatus::InitializationFailed(msg) => SensorReading::initialization_failed(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
            msg.clone(),
        ),
        ReadingStatus::QueryFailed(msg) => SensorReading::query_failed(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
            msg.clone(),
        ),
        ReadingStatus::IoFault(msg) => SensorReading::io_fault(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
            msg.clone(),
        ),
        ReadingStatus::Unavailable | ReadingStatus::Ok => SensorReading::unavailable(
            id,
            name,
            HardwareCategory::Storage,
            unit,
            DataSource::StorageIoctl,
        ),
    }
}

fn refresh_disk_health(wide_path: &HSTRING, is_nvme: bool) -> DiskHealthInfo {
    // SAFETY: `wide_path` is NUL-terminated UTF-16 and uses metadata-only access first.
    let handle_res = unsafe {
        CreateFileW(
            wide_path,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };
    match handle_res {
        Ok(raw) => match OwnedWinHandle::new(raw) {
            Some(owned) => probe_disk_health(&owned, wide_path, is_nvme),
            None => DiskHealthInfo {
                predict_failure: None,
                temperature_celsius: None,
                nvme_health: None,
                predict_failure_status: ReadingStatus::Unavailable,
                temperature_status: ReadingStatus::Unavailable,
                status: ReadingStatus::Unavailable,
            },
        },
        Err(err) => {
            let status = map_ioctl_error_to_status(err.code().0 as u32 & 0xFFFF);
            DiskHealthInfo {
                predict_failure: None,
                temperature_celsius: None,
                nvme_health: None,
                predict_failure_status: status.clone(),
                temperature_status: status.clone(),
                status,
            }
        }
    }
}

fn probe_disk_health(
    meta_handle: &OwnedWinHandle,
    wide_path: &HSTRING,
    is_nvme: bool,
) -> DiskHealthInfo {
    let mut temp_res = query_storage_temperature(meta_handle);
    let mut pred_res = query_predict_failure(meta_handle);
    let mut nvme_health = None;

    let need_rw = matches!(pred_res, Err(c) if c == ERROR_ACCESS_DENIED.0)
        || matches!(temp_res, Err(c) if c == ERROR_ACCESS_DENIED.0)
        || is_nvme;

    if need_rw {
        // Retry with `GENERIC_READ` only when permitted; never force elevation.
        // SAFETY: `wide_path` is a NUL-terminated UTF-16 device path.
        match unsafe {
            CreateFileW(
                PCWSTR(wide_path.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        } {
            Ok(raw) => {
                if let Some(owned) = OwnedWinHandle::new(raw) {
                    if matches!(temp_res, Err(c) if c == ERROR_ACCESS_DENIED.0) {
                        temp_res = query_storage_temperature(&owned);
                    }
                    if matches!(pred_res, Err(c) if c == ERROR_ACCESS_DENIED.0) {
                        pred_res = query_predict_failure(&owned);
                    }
                    if is_nvme {
                        nvme_health = probe_nvme_health(&owned);
                    }
                }
            }
            Err(e) => {
                let code = e.code().0 as u32 & 0xFFFF;
                if matches!(temp_res, Err(c) if c == ERROR_ACCESS_DENIED.0) {
                    temp_res = Err(code);
                }
                if matches!(pred_res, Err(c) if c == ERROR_ACCESS_DENIED.0) {
                    pred_res = Err(code);
                }
            }
        }
    }

    let (predict_failure, predict_failure_status) = match pred_res {
        Ok(flag) => (Some(flag), ReadingStatus::Ok),
        Err(code) => (None, map_ioctl_error_to_status(code)),
    };

    let (mut temperature_celsius, mut temperature_status) = match temp_res {
        Ok(Some(temp)) => (Some(temp), ReadingStatus::Ok),
        Ok(None) => (None, ReadingStatus::HardwareNotSupported),
        Err(code) => (None, map_ioctl_error_to_status(code)),
    };

    if temperature_celsius.is_none()
        && let Some(nvme_temp) = nvme_health.as_ref().and_then(|n| n.temperature_celsius)
    {
        temperature_celsius = Some(nvme_temp);
        temperature_status = ReadingStatus::Ok;
    }

    let status = predict_failure_status.clone();

    DiskHealthInfo {
        predict_failure,
        temperature_celsius,
        nvme_health,
        predict_failure_status,
        temperature_status,
        status,
    }
}

/// Parses a 512-byte NVMe SMART / Health Information Log page (`Log Page ID 0x02`).
pub(crate) fn parse_nvme_smart_log(buf: &[u8]) -> Option<NvmeHealthInfo> {
    if buf.len() < 176 {
        return None;
    }
    let critical_warning = buf[0];
    let kelvin = u16::from_le_bytes([buf[1], buf[2]]);
    let temperature_celsius = (200..=450)
        .contains(&kelvin)
        .then(|| f64::from(kelvin) - 273.15);
    let available_spare_percent = buf[3];
    let available_spare_threshold_percent = buf[4];
    if available_spare_percent > 100 || available_spare_threshold_percent > 100 {
        return None;
    }
    let percentage_used = buf[5];
    let mut media_err_bytes = [0u8; 16];
    media_err_bytes.copy_from_slice(&buf[160..176]);
    let media_errors = u128::from_le_bytes(media_err_bytes);

    Some(NvmeHealthInfo {
        critical_warning,
        temperature_celsius,
        available_spare_percent,
        available_spare_threshold_percent,
        percentage_used,
        media_errors,
    })
}

fn probe_nvme_health(handle: &OwnedWinHandle) -> Option<NvmeHealthInfo> {
    const NVME_LOG_PAGE_SMART_HEALTH: u32 = 0x02;
    const NVME_LOG_LEN: usize = 512;
    const MAX_STACK_BUF: usize = 640;

    let header_size = core::mem::offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters);
    let proto_size = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
    let total_size = header_size + proto_size + NVME_LOG_LEN;
    if total_size > MAX_STACK_BUF {
        return None;
    }
    let mut buf = [0u8; MAX_STACK_BUF];

    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageAdapterProtocolSpecificProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let proto = STORAGE_PROTOCOL_SPECIFIC_DATA {
        ProtocolType: ProtocolTypeNvme,
        DataType: NVMeDataTypeLogPage.0 as u32,
        ProtocolDataRequestValue: NVME_LOG_PAGE_SMART_HEALTH,
        ProtocolDataRequestSubValue: 0,
        ProtocolDataOffset: proto_size as u32,
        ProtocolDataLength: NVME_LOG_LEN as u32,
        FixedProtocolReturnData: 0,
        ProtocolDataRequestSubValue2: 0,
        ProtocolDataRequestSubValue3: 0,
        ProtocolDataRequestSubValue4: 0,
    };

    // SAFETY: Writing aligned POD structs via `write_unaligned` into `buf[..total_size]`.
    unsafe {
        buf.as_mut_ptr()
            .cast::<STORAGE_PROPERTY_QUERY>()
            .write_unaligned(query);
        buf.as_mut_ptr()
            .add(header_size)
            .cast::<STORAGE_PROTOCOL_SPECIFIC_DATA>()
            .write_unaligned(proto);
    }

    let mut bytes_returned: u32 = 0;
    // SAFETY: `buf[..total_size]` serves as both input query descriptor and output data buffer.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(buf.as_ptr().cast()),
            total_size as u32,
            Some(buf.as_mut_ptr().cast()),
            total_size as u32,
            Some(&mut bytes_returned),
            None,
        )
    }
    .is_ok();

    let returned_len = (bytes_returned as usize).min(total_size);
    if !ok || returned_len < size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() {
        return None;
    }

    // SAFETY: Response size verified to hold `STORAGE_PROTOCOL_DATA_DESCRIPTOR`.
    let desc = unsafe {
        buf.as_ptr()
            .cast::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>()
            .read_unaligned()
    };
    let data_start = core::mem::offset_of!(STORAGE_PROTOCOL_DATA_DESCRIPTOR, ProtocolSpecificData)
        + desc.ProtocolSpecificData.ProtocolDataOffset as usize;
    let data_len = desc.ProtocolSpecificData.ProtocolDataLength as usize;
    let data_end = data_start.checked_add(data_len)?;
    if data_len == 0 || data_end > returned_len {
        return None;
    }

    parse_nvme_smart_log(&buf[data_start..data_end])
}

fn query_storage_temperature(handle: &OwnedWinHandle) -> Result<Option<f64>, u32> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceTemperatureProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut out_buf = [0u8; 512];
    let mut bytes_returned: u32 = 0;

    // SAFETY: `query` is initialized and `out_buf` is 512 writable bytes.
    if let Err(e) = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(out_buf.as_mut_ptr().cast()),
            out_buf.len() as u32,
            Some(&mut bytes_returned),
            None,
        )
    } {
        return Err(e.code().0 as u32 & 0xFFFF);
    }

    if (bytes_returned as usize) < size_of::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>() {
        return Ok(None);
    }

    // SAFETY: Buffer size verified to cover `STORAGE_TEMPERATURE_DATA_DESCRIPTOR`.
    let desc = unsafe {
        out_buf
            .as_ptr()
            .cast::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>()
            .read_unaligned()
    };
    if desc.InfoCount == 0 {
        return Ok(None);
    }
    let raw_temp = desc.TemperatureInfo[0].Temperature;
    if raw_temp == i16::MAX {
        return Ok(None);
    }
    let temp_c = i32::from(raw_temp);
    if (-50..=150).contains(&temp_c) {
        Ok(Some(f64::from(temp_c)))
    } else {
        Ok(None)
    }
}

fn query_predict_failure(handle: &OwnedWinHandle) -> Result<bool, u32> {
    let mut out = STORAGE_PREDICT_FAILURE::default();
    let mut bytes_returned: u32 = 0;

    // SAFETY: `out` is an initialized out-struct for `IOCTL_STORAGE_PREDICT_FAILURE`.
    let res = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_PREDICT_FAILURE,
            None,
            0,
            Some((&raw mut out).cast()),
            size_of::<STORAGE_PREDICT_FAILURE>() as u32,
            Some(&mut bytes_returned),
            None,
        )
    };

    match res {
        Ok(()) => {
            if (bytes_returned as usize) < size_of::<STORAGE_PREDICT_FAILURE>() {
                Err(13) // ERROR_INVALID_DATA
            } else {
                Ok(out.PredictFailure != 0)
            }
        }
        Err(e) => Err(e.code().0 as u32 & 0xFFFF),
    }
}

pub(crate) fn map_ioctl_error_to_status(code: u32) -> ReadingStatus {
    if code == ERROR_ACCESS_DENIED.0 {
        ReadingStatus::AccessDenied
    } else if code == ERROR_INVALID_FUNCTION.0 || code == ERROR_NOT_SUPPORTED.0 || code == 31 {
        ReadingStatus::HardwareNotSupported
    } else if code == 21 {
        // ERROR_NOT_READY: empty card readers or spun-down/standby drives.
        ReadingStatus::Unavailable
    } else if matches!(code, 23 | 1117) {
        // ERROR_CRC / ERROR_IO_DEVICE: genuine communication/media I/O errors.
        ReadingStatus::IoFault(format!(
            "Win32 error {code} — check SATA/power cable or controller"
        ))
    } else {
        ReadingStatus::QueryFailed(format!("Win32 error {code}"))
    }
}
