//! Windows system provider: OS metadata, uptime, SMBIOS identity, and process enumeration.

use std::collections::HashMap;

use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{
    GetPerformanceInfo, GetProcessMemoryInfo, PERFORMANCE_INFORMATION, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{
    ComputerNameDnsHostname, FIRMWARE_TABLE_PROVIDER, GetComputerNameExW, GetNativeSystemInfo,
    GetSystemFirmwareTable, GetTickCount64, PROCESSOR_ARCHITECTURE_AMD64,
    PROCESSOR_ARCHITECTURE_ARM64, PROCESSOR_ARCHITECTURE_INTEL, SYSTEM_INFO,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::core::w;

use crate::error::ChlError;
use crate::providers::SystemProvider;
use crate::providers::windows::{OwnedWinHandle, utf16_z_to_string};
use crate::sensors::system as sys_sensors;
use crate::types::{
    BatteryChargeState, BatteryInfo, DataSource, HardwareCategory, HardwareIdentity, OsInfo,
    ProcessInfo, SensorReading, SensorUnit, SensorValue, SystemSnapshot,
};

/// Native Windows system information provider.
pub struct WindowsSystemProvider {
    os: OsInfo,
    hardware: HardwareIdentity,
}

impl WindowsSystemProvider {
    #[must_use]
    pub fn new() -> Self {
        Self {
            os: query_os_info(),
            hardware: query_smbios_identity(),
        }
    }
}

impl Default for WindowsSystemProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProvider for WindowsSystemProvider {
    fn read(&mut self, include_processes: bool) -> Result<SystemSnapshot, ChlError> {
        // SAFETY: `GetTickCount64` has no preconditions and always succeeds.
        let uptime_seconds = unsafe { GetTickCount64() } / 1000;

        let (process_count, processes) = if include_processes {
            match enumerate_processes(true) {
                Ok(list) => (Some(list.len() as u32), Some(list)),
                Err(_) => (None, None),
            }
        } else {
            (query_process_count(), None)
        };

        let mut sensors = vec![SensorReading::ok(
            sys_sensors::ID_UPTIME,
            "System Uptime",
            HardwareCategory::System,
            SensorValue::Unsigned(uptime_seconds),
            SensorUnit::Seconds,
            DataSource::Win32Api,
        )];

        match process_count {
            Some(count) => sensors.push(SensorReading::ok(
                sys_sensors::ID_PROCESS_COUNT,
                "Active Processes",
                HardwareCategory::System,
                SensorValue::Unsigned(u64::from(count)),
                SensorUnit::Count,
                DataSource::Win32Api,
            )),
            None => sensors.push(SensorReading::unavailable(
                sys_sensors::ID_PROCESS_COUNT,
                "Active Processes",
                HardwareCategory::System,
                SensorUnit::Count,
                DataSource::Win32Api,
            )),
        }

        let battery = query_battery_info();

        Ok(SystemSnapshot {
            os: self.os.clone(),
            hardware: self.hardware.clone(),
            uptime_seconds: Some(uptime_seconds),
            battery,
            container_limits: None,
            process_count,
            processes,
            sensors,
        })
    }

    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        enumerate_processes(true)
    }
}

fn query_os_info() -> OsInfo {
    let subkey = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let raw_product =
        read_reg_sz(subkey, w!("ProductName")).unwrap_or_else(|| "Windows".to_owned());
    let display_version =
        read_reg_sz(subkey, w!("DisplayVersion")).or_else(|| read_reg_sz(subkey, w!("ReleaseId")));
    let current_build =
        read_reg_sz(subkey, w!("CurrentBuildNumber")).unwrap_or_else(|| "0".to_owned());
    let ubr = read_reg_dword(subkey, w!("UBR"));

    let build_num = current_build.parse::<u32>().unwrap_or(0);
    // Windows 11 keeps "Windows 10 ..." in Registry `ProductName` for compatibility.
    let name = if build_num >= 22_000 && raw_product.starts_with("Windows 10") {
        raw_product.replacen("Windows 10", "Windows 11", 1)
    } else {
        raw_product
    };

    let build = match ubr {
        Some(rev) => format!("{current_build}.{rev}"),
        None => current_build,
    };

    let architecture = query_architecture();
    let hostname = query_hostname();

    OsInfo {
        name,
        display_version,
        build,
        architecture,
        hostname,
    }
}

fn query_architecture() -> String {
    let mut info = SYSTEM_INFO::default();
    // SAFETY: `info` is a valid writable `SYSTEM_INFO` struct.
    unsafe { GetNativeSystemInfo(&mut info) };

    // SAFETY: `Anonymous.Anonymous` is the documented processor architecture/reserved view.
    let arch = unsafe { info.Anonymous.Anonymous.wProcessorArchitecture };
    if arch == PROCESSOR_ARCHITECTURE_AMD64 {
        "x86_64"
    } else if arch == PROCESSOR_ARCHITECTURE_ARM64 {
        "aarch64"
    } else if arch == PROCESSOR_ARCHITECTURE_INTEL {
        "x86"
    } else {
        "unknown"
    }
    .to_owned()
}

fn query_hostname() -> String {
    let mut len: u32 = 0;
    // SAFETY: Querying required length for `ComputerNameDnsHostname`.
    let _ = unsafe { GetComputerNameExW(ComputerNameDnsHostname, None, &mut len) };
    if len == 0 {
        return "localhost".to_owned();
    }

    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` is allocated to `len` UTF-16 code units.
    if unsafe {
        GetComputerNameExW(
            ComputerNameDnsHostname,
            Some(windows::core::PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    }
    .is_ok()
    {
        let name = utf16_z_to_string(&buf);
        if !name.is_empty() {
            return name;
        }
    }
    "localhost".to_owned()
}

fn read_reg_sz(subkey: windows::core::PCWSTR, value: windows::core::PCWSTR) -> Option<String> {
    let mut byte_len: u32 = 0;
    // SAFETY: Querying required buffer byte size.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey,
            value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut byte_len),
        )
    };
    if err.0 != 0 || byte_len < 2 {
        return None;
    }

    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
    // SAFETY: `buf` has enough bytes for `byte_len`.
    let err2 = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut byte_len),
        )
    };
    if err2.0 != 0 {
        return None;
    }

    let s = utf16_z_to_string(&buf);
    if s.is_empty() { None } else { Some(s) }
}

fn read_reg_dword(subkey: windows::core::PCWSTR, value: windows::core::PCWSTR) -> Option<u32> {
    let mut val: u32 = 0;
    let mut byte_len: u32 = size_of::<u32>() as u32;
    // SAFETY: `val` is a 4-byte writable `u32`.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut val).cast()),
            Some(&mut byte_len),
        )
    };
    if err.0 == 0 { Some(val) } else { None }
}

fn query_smbios_identity() -> HardwareIdentity {
    let provider = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    // SAFETY: Calling with `None` returns required byte size for the RSMB firmware table.
    let size = unsafe { GetSystemFirmwareTable(provider, 0, None) };
    if size == 0 {
        return HardwareIdentity::default();
    }

    let mut buf = vec![0u8; size as usize];
    // SAFETY: `buf` has `size` writable bytes.
    let written = unsafe { GetSystemFirmwareTable(provider, 0, Some(&mut buf)) };
    if written == 0 {
        return HardwareIdentity::default();
    }

    parse_smbios_rsmb(&buf[..(written as usize).min(buf.len())])
}

/// Pure-Rust bounds-checked parser for Windows `RawSMBIOSData` (`RSMB` firmware table).
pub(crate) fn parse_smbios_rsmb(buf: &[u8]) -> HardwareIdentity {
    let mut id = HardwareIdentity::default();

    // Windows RawSMBIOSData header is 8 bytes: 4 version/revision bytes + 4-byte LE Length.
    if buf.len() < 8 {
        return id;
    }

    let declared_len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let table_end = (8usize.saturating_add(declared_len)).min(buf.len());
    let mut pos = 8usize;

    while pos + 4 <= table_end {
        let struct_type = buf[pos];
        let formatted_len = buf[pos + 1] as usize;
        if formatted_len < 4 || pos + formatted_len > table_end {
            break;
        }

        // Parse string table immediately following the formatted area until double-NUL (`0x00, 0x00`).
        let mut strings: HashMap<u8, String> = HashMap::new();
        let mut str_pos = pos + formatted_len;
        let mut str_index: u8 = 1;

        let next_pos = loop {
            if str_pos >= table_end {
                break table_end;
            }
            if buf[str_pos] == 0 {
                // Empty string table starts with 0x00 followed by 0x00 (or end of table).
                if str_index == 1 {
                    let after = str_pos + 1;
                    if after < table_end && buf[after] == 0 {
                        break after + 1;
                    }
                    break after;
                }
                break str_pos + 1;
            }

            let rel_end = buf[str_pos..table_end]
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(table_end - str_pos);
            let s = String::from_utf8_lossy(&buf[str_pos..str_pos + rel_end])
                .trim()
                .to_owned();
            if !s.is_empty() && s != "To Be Filled By O.E.M." && s != "Default string" {
                strings.insert(str_index, s);
            }
            str_index = str_index.saturating_add(1);
            str_pos += rel_end + 1;

            if str_pos < table_end && buf[str_pos] == 0 {
                break str_pos + 1;
            }
        };

        let get_str = |offset: usize| -> Option<String> {
            if offset < formatted_len {
                let idx = buf[pos + offset];
                if idx != 0 {
                    return strings.get(&idx).cloned();
                }
            }
            None
        };

        match struct_type {
            0 => {
                if id.bios_vendor.is_none() {
                    id.bios_vendor = get_str(0x04);
                }
                if id.bios_version.is_none() {
                    id.bios_version = get_str(0x05);
                }
            }
            1 => {
                if id.system_manufacturer.is_none() {
                    id.system_manufacturer = get_str(0x04);
                }
                if id.system_product.is_none() {
                    id.system_product = get_str(0x05);
                }
            }
            2 => {
                if id.baseboard_manufacturer.is_none() {
                    id.baseboard_manufacturer = get_str(0x04);
                }
                if id.baseboard_product.is_none() {
                    id.baseboard_product = get_str(0x05);
                }
            }
            17 => {
                if formatted_len >= 0x0E {
                    let size_raw = u16::from_le_bytes([buf[pos + 0x0C], buf[pos + 0x0D]]);
                    if size_raw != 0 && size_raw != 0xFFFF {
                        let size_bytes = if size_raw == 0x7FFF {
                            if formatted_len >= 0x20 {
                                // DMTF SMBIOS: bit 31 of Extended Size is reserved.
                                let mib = u32::from_le_bytes([
                                    buf[pos + 0x1C],
                                    buf[pos + 0x1D],
                                    buf[pos + 0x1E],
                                    buf[pos + 0x1F],
                                ]) & 0x7FFF_FFFF;
                                (mib != 0).then_some(u64::from(mib) * 1024 * 1024)
                            } else {
                                None
                            }
                        } else if size_raw & 0x8000 != 0 {
                            Some(u64::from(size_raw & 0x7FFF) * 1024)
                        } else {
                            Some(u64::from(size_raw) * 1024 * 1024)
                        };
                        let memory_type = if 0x12 < formatted_len {
                            match buf[pos + 0x12] {
                                0x12 => crate::types::MemoryType::Ddr,
                                0x13 => crate::types::MemoryType::Ddr2,
                                0x18 => crate::types::MemoryType::Ddr3,
                                0x1A => crate::types::MemoryType::Ddr4,
                                0x1B => crate::types::MemoryType::Lpddr,
                                0x1C => crate::types::MemoryType::Lpddr2,
                                0x1D => crate::types::MemoryType::Lpddr3,
                                0x1E => crate::types::MemoryType::Lpddr4,
                                0x22 => crate::types::MemoryType::Ddr5,
                                0x23 => crate::types::MemoryType::Lpddr5,
                                _ => crate::types::MemoryType::Unknown,
                            }
                        } else {
                            crate::types::MemoryType::Unknown
                        };
                        let configured_speed = (formatted_len >= 0x22)
                            .then(|| u16::from_le_bytes([buf[pos + 0x20], buf[pos + 0x21]]))
                            .filter(|&v| v != 0 && v < 0xFFFF)
                            .map(u32::from);
                        let rated_speed = (formatted_len >= 0x17)
                            .then(|| u16::from_le_bytes([buf[pos + 0x15], buf[pos + 0x16]]))
                            .filter(|&v| v != 0 && v < 0xFFFF)
                            .map(u32::from);
                        id.memory_modules.push(crate::types::MemoryModuleInfo {
                            locator: get_str(0x10),
                            size_bytes,
                            memory_type,
                            speed_mts: configured_speed.or(rated_speed),
                            manufacturer: get_str(0x17),
                            part_number: get_str(0x1A),
                        });
                    }
                }
            }
            27 => {
                if formatted_len >= 0x07 {
                    let device_type = match buf[pos + 0x06] & 0x1F {
                        0x03 => crate::types::CoolingDeviceType::Fan,
                        0x04 => crate::types::CoolingDeviceType::CentrifugalBlower,
                        0x05 => crate::types::CoolingDeviceType::ChipFan,
                        0x06 => crate::types::CoolingDeviceType::CabinetFan,
                        0x07 => crate::types::CoolingDeviceType::PowerSupplyFan,
                        0x08 => crate::types::CoolingDeviceType::HeatPipe,
                        0x09 => crate::types::CoolingDeviceType::IntegratedRefrigeration,
                        0x10 => crate::types::CoolingDeviceType::ActiveCooling,
                        0x11 => crate::types::CoolingDeviceType::PassiveCooling,
                        _ => crate::types::CoolingDeviceType::Other,
                    };
                    let nominal_rpm = (formatted_len >= 0x0E)
                        .then(|| u16::from_le_bytes([buf[pos + 0x0C], buf[pos + 0x0D]]))
                        .filter(|&v| v != 0 && v != 0x8000)
                        .map(u32::from);
                    id.cooling_devices.push(crate::types::CoolingDeviceInfo {
                        description: get_str(0x0E),
                        device_type,
                        nominal_rpm,
                    });
                }
            }
            39 => {
                let name = get_str(0x06);
                let manufacturer = get_str(0x07);
                let model_part_number = get_str(0x0A);
                let max_power_watts = (formatted_len >= 0x0E)
                    .then(|| u16::from_le_bytes([buf[pos + 0x0C], buf[pos + 0x0D]]))
                    .filter(|&v| v != 0 && v != 0x8000)
                    .map(u32::from);
                if name.is_some()
                    || manufacturer.is_some()
                    || model_part_number.is_some()
                    || max_power_watts.is_some()
                {
                    id.power_supplies.push(crate::types::PowerSupplyInfo {
                        name,
                        manufacturer,
                        model_part_number,
                        max_power_watts,
                    });
                }
            }
            127 => break, // End-of-table SMBIOS marker
            _ => {}
        }

        if next_pos <= pos {
            break;
        }
        pos = next_pos;
    }

    id
}

fn query_battery_info() -> BatteryInfo {
    let mut sps = SYSTEM_POWER_STATUS::default();
    // SAFETY: `sps` is an initialized out-struct for `GetSystemPowerStatus`.
    if unsafe { GetSystemPowerStatus(&mut sps) }.is_err() {
        return BatteryInfo {
            has_battery: None,
            ac_online: None,
            charge_percent: None,
            charge_state: BatteryChargeState::Unknown,
            remaining_seconds: None,
            power_watts: None,
            voltage_volts: None,
            cycle_count: None,
            health_percent: None,
        };
    }

    let has_battery = match sps.BatteryFlag {
        255 => None,
        f if (f & 128) != 0 => Some(false),
        _ => Some(true),
    };
    let present = has_battery == Some(true);
    let ac_online = match sps.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    let charge_percent =
        (present && sps.BatteryLifePercent <= 100).then_some(sps.BatteryLifePercent);
    let charge_state = if !present {
        BatteryChargeState::Unknown
    } else if (sps.BatteryFlag & 8) != 0 {
        BatteryChargeState::Charging
    } else if ac_online == Some(false) {
        BatteryChargeState::Discharging
    } else if ac_online == Some(true) && charge_percent == Some(100) {
        BatteryChargeState::Full
    } else if ac_online == Some(true) {
        BatteryChargeState::NotCharging
    } else {
        BatteryChargeState::Unknown
    };
    let remaining_seconds =
        (present && sps.BatteryLifeTime != u32::MAX).then_some(sps.BatteryLifeTime);

    BatteryInfo {
        has_battery,
        ac_online,
        charge_percent,
        charge_state,
        remaining_seconds,
        power_watts: None,
        voltage_volts: None,
        cycle_count: None,
        health_percent: None,
    }
}

fn query_process_count() -> Option<u32> {
    let mut perf = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    // SAFETY: `perf.cb` is initialized to `size_of::<PERFORMANCE_INFORMATION>()`.
    unsafe { GetPerformanceInfo(&mut perf, size_of::<PERFORMANCE_INFORMATION>() as u32) }.ok()?;
    Some(perf.ProcessCount)
}

fn enumerate_processes(with_memory: bool) -> Result<Vec<ProcessInfo>, ChlError> {
    // SAFETY: `TH32CS_SNAPPROCESS` takes a standard user-mode snapshot of active processes.
    let raw_snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|e| {
        ChlError::ProviderFailed {
            provider: "system",
            message: format!("CreateToolhelp32Snapshot failed: {e}"),
        }
    })?;

    let Some(snap) = OwnedWinHandle::new(raw_snap) else {
        return Err(ChlError::ProviderFailed {
            provider: "system",
            message: "invalid process snapshot handle".to_owned(),
        });
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    let mut list = Vec::new();
    // SAFETY: `entry.dwSize` is initialized and `snap.0` is a valid snapshot handle.
    let mut has_next = unsafe { Process32FirstW(snap.0, &mut entry) }.is_ok();

    while has_next {
        let pid = entry.th32ProcessID;
        let memory_bytes = if with_memory && pid != 0 {
            query_process_memory(pid)
        } else {
            None
        };

        list.push(ProcessInfo {
            pid,
            parent_pid: entry.th32ParentProcessID,
            name: utf16_z_to_string(&entry.szExeFile),
            thread_count: entry.cntThreads,
            memory_bytes,
        });

        // SAFETY: `entry` is reused with valid `dwSize` and `snap.0` is open.
        has_next = unsafe { Process32NextW(snap.0, &mut entry) }.is_ok();
    }

    Ok(list)
}

fn query_process_memory(pid: u32) -> Option<u64> {
    // SAFETY: Requesting only `PROCESS_QUERY_LIMITED_INFORMATION` works without admin for non-protected processes.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let handle = OwnedWinHandle::new(raw)?;

    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: `counters.cb` is set and `handle.0` has query-limited permission.
    unsafe {
        GetProcessMemoryInfo(
            handle.0,
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    }
    .ok()?;

    Some(counters.WorkingSetSize as u64)
}
