//! Windows storage IOCTL helpers and bounds-checked binary descriptor/SMART parsers.

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, GENERIC_READ,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    STORAGE_BUS_TYPE,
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

use crate::providers::windows::OwnedWinHandle;
use crate::types::{
    BusType, DataSource, DiskHealthInfo, HardwareCategory, NvmeHealthInfo, ReadingStatus,
    SensorReading, SensorUnit,
};

#[allow(clippy::type_complexity)]
pub(super) fn query_device_descriptor(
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

pub(super) fn query_disk_capacity(handle: &OwnedWinHandle) -> Option<u64> {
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

pub(super) fn status_to_reading(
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

pub(super) fn refresh_disk_health(wide_path: &HSTRING, is_nvme: bool) -> DiskHealthInfo {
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

pub(super) fn probe_disk_health(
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
