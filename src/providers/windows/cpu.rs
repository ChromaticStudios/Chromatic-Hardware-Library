//! Windows CPU provider: CPUID/Registry identity, topology, utilization, and frequency.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

const MIN_RATE_SAMPLE_INTERVAL: Duration = Duration::from_millis(50);

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{
    CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    CACHE_RELATIONSHIP, GROUP_AFFINITY, GetLogicalProcessorInformationEx,
    LOGICAL_PROCESSOR_RELATIONSHIP, PROCESSOR_CACHE_TYPE, PROCESSOR_RELATIONSHIP, RelationAll,
    RelationCache, RelationProcessorCore, RelationProcessorPackage,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::w;

use crate::config::MonitorConfig;
use crate::error::ChlError;
use crate::providers::CpuProvider;
use crate::providers::windows::pdh::{PdhCounter, PdhQuery};
#[cfg(feature = "experimental-pawnio")]
use crate::providers::windows::vendor::pawnio::PawnIoCpuSession;
use crate::sensors::cpu as cpu_sensors;
#[cfg(feature = "experimental-pawnio")]
use crate::types::ReadingStatus;
use crate::types::{
    CacheInfo, CacheType, CpuInfo, CpuSnapshot, DataSource, HardwareCategory, SensorReading,
    SensorUnit, SensorValue,
};

/// Native Windows CPU monitoring provider.
///
/// Note on utilization semantics: `total_utilization_percent` uses `GetSystemTimes`
/// (kernel/user/idle time deltas, matching Task Manager's overall OS busy time), while
/// `per_core_utilization_percent` uses PDH `\Processor Information(*)\% Processor Utility`
/// (which accounts for processor performance scaling / turbo boost relative to nominal clock).
pub struct WindowsCpuProvider {
    info: CpuInfo,
    prev_times: Option<(u64, u64, u64)>,
    last_times_at: Option<Instant>,
    last_total_util: Option<f64>,
    pdh: Option<PdhQuery>,
    per_core_counter: Option<PdhCounter>,
    #[cfg(feature = "experimental-pawnio")]
    pawnio: Result<PawnIoCpuSession, ReadingStatus>,
}

impl WindowsCpuProvider {
    /// Initializes static CPU topology, PDH per-core query, and optional PawnIO session.
    pub fn new(config: &MonitorConfig) -> Result<Self, ChlError> {
        #[cfg(not(feature = "experimental-pawnio"))]
        let _ = config;
        let info = query_cpu_info();

        let (pdh, per_core_counter) = match PdhQuery::open() {
            Ok(mut query) => {
                let counter = query
                    .add_english_counter(r"\Processor Information(*)\% Processor Utility")
                    .or_else(|_| query.add_english_counter(r"\Processor(*)\% Processor Time"))
                    .ok();
                if counter.is_some() {
                    // Prime first baseline sample immediately; `samples_collected` becomes 1,
                    // while utilization still requires a 2nd sample so we never fabricate 0.0%.
                    let _ = query.collect();
                    (Some(query), counter)
                } else {
                    (None, None)
                }
            }
            Err(_) => (None, None),
        };

        #[cfg(feature = "experimental-pawnio")]
        let pawnio = PawnIoCpuSession::open(&info.vendor, config);

        let prev_times = read_system_times();
        Ok(Self {
            info,
            last_times_at: prev_times.map(|_| Instant::now()),
            last_total_util: None,
            prev_times,
            pdh,
            per_core_counter,
            #[cfg(feature = "experimental-pawnio")]
            pawnio,
        })
    }
}

impl CpuProvider for WindowsCpuProvider {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        let total_utilization_percent = self.sample_total_utilization();
        let per_core_utilization_percent = self.sample_per_core_utilization();
        let (current_frequency_mhz, max_frequency_mhz, per_core_frequency_mhz) =
            query_frequencies(self.info.logical_processors.max(1) as usize);

        let mut sensors = Vec::with_capacity(
            6 + per_core_utilization_percent.len() + per_core_frequency_mhz.len(),
        );

        sensors.push(SensorReading::ok(
            cpu_sensors::ID_PHYSICAL_CORES,
            "CPU Physical Cores",
            HardwareCategory::Cpu,
            SensorValue::Unsigned(u64::from(self.info.physical_cores)),
            SensorUnit::Count,
            DataSource::Win32Api,
        ));
        sensors.push(SensorReading::ok(
            cpu_sensors::ID_LOGICAL_PROCESSORS,
            "CPU Logical Processors",
            HardwareCategory::Cpu,
            SensorValue::Unsigned(u64::from(self.info.logical_processors)),
            SensorUnit::Count,
            DataSource::Win32Api,
        ));

        sensors.push(cpu_sensors::utilization_reading(
            cpu_sensors::ID_TOTAL_UTILIZATION,
            "CPU Total Utilization",
            total_utilization_percent,
            DataSource::Win32Api,
        ));

        for (idx, pct) in per_core_utilization_percent.iter().enumerate() {
            sensors.push(cpu_sensors::utilization_reading(
                cpu_sensors::core_utilization_id(idx),
                format!("CPU Logical Core {idx} Utilization"),
                *pct,
                DataSource::Pdh,
            ));
        }

        sensors.push(cpu_sensors::frequency_reading(
            cpu_sensors::ID_CURRENT_FREQUENCY,
            "CPU OS-Reported Frequency (Average)",
            current_frequency_mhz,
            DataSource::Win32Api,
        ));
        sensors.push(cpu_sensors::frequency_reading(
            cpu_sensors::ID_MAX_FREQUENCY,
            "CPU OS-Reported Nominal Max Frequency",
            max_frequency_mhz,
            DataSource::Win32Api,
        ));

        for (idx, &mhz) in per_core_frequency_mhz.iter().enumerate() {
            sensors.push(cpu_sensors::frequency_reading(
                cpu_sensors::core_frequency_id(idx),
                format!("CPU Logical Core {idx} OS-Reported Frequency"),
                mhz,
                DataSource::Win32Api,
            ));
        }

        let (package_temperature_celsius, package_power_watts) = {
            #[cfg(feature = "experimental-pawnio")]
            {
                match self.pawnio.as_mut() {
                    Ok(session) => {
                        let r = session.read_cpu();
                        sensors.push(pawnio_float_sensor(
                            cpu_sensors::ID_PACKAGE_TEMPERATURE,
                            "CPU Package Temperature",
                            r.package_temp_celsius,
                            &r.package_temp_status,
                            SensorUnit::Celsius,
                        ));
                        sensors.push(pawnio_float_sensor(
                            cpu_sensors::ID_PACKAGE_POWER,
                            "CPU Package Power",
                            r.package_power_watts,
                            &r.package_power_status,
                            SensorUnit::Watts,
                        ));
                        (r.package_temp_celsius, r.package_power_watts)
                    }
                    Err(st) => {
                        sensors.push(pawnio_float_sensor(
                            cpu_sensors::ID_PACKAGE_TEMPERATURE,
                            "CPU Package Temperature",
                            None,
                            st,
                            SensorUnit::Celsius,
                        ));
                        sensors.push(pawnio_float_sensor(
                            cpu_sensors::ID_PACKAGE_POWER,
                            "CPU Package Power",
                            None,
                            st,
                            SensorUnit::Watts,
                        ));
                        (None, None)
                    }
                }
            }
            #[cfg(not(feature = "experimental-pawnio"))]
            {
                sensors.push(SensorReading::unsupported(
                    cpu_sensors::ID_PACKAGE_TEMPERATURE,
                    "CPU Package Temperature",
                    HardwareCategory::Cpu,
                    SensorUnit::Celsius,
                    DataSource::Win32Api,
                ));
                sensors.push(SensorReading::unsupported(
                    cpu_sensors::ID_PACKAGE_POWER,
                    "CPU Package Power",
                    HardwareCategory::Cpu,
                    SensorUnit::Watts,
                    DataSource::Win32Api,
                ));
                (None, None)
            }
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
            thermal_throttle_count: None,
            sensors,
        })
    }
}

#[cfg(feature = "experimental-pawnio")]
fn pawnio_float_sensor(
    id: &'static str,
    name: &'static str,
    val: Option<f64>,
    status: &ReadingStatus,
    unit: SensorUnit,
) -> SensorReading {
    match (val, status) {
        (Some(v), ReadingStatus::Ok) => SensorReading::ok(
            id,
            name,
            HardwareCategory::Cpu,
            SensorValue::Float(v),
            unit,
            DataSource::PawnIo,
        ),
        (_, ReadingStatus::AccessDenied) => {
            SensorReading::access_denied(id, name, HardwareCategory::Cpu, unit, DataSource::PawnIo)
        }
        (_, ReadingStatus::HardwareNotSupported) => SensorReading::hardware_not_supported(
            id,
            name,
            HardwareCategory::Cpu,
            unit,
            DataSource::PawnIo,
        ),
        (_, ReadingStatus::Unsupported) => {
            SensorReading::unsupported(id, name, HardwareCategory::Cpu, unit, DataSource::PawnIo)
        }
        (_, ReadingStatus::InitializationFailed(msg)) => SensorReading::initialization_failed(
            id,
            name,
            HardwareCategory::Cpu,
            unit,
            DataSource::PawnIo,
            msg.clone(),
        ),
        (_, ReadingStatus::QueryFailed(msg)) => SensorReading::query_failed(
            id,
            name,
            HardwareCategory::Cpu,
            unit,
            DataSource::PawnIo,
            msg.clone(),
        ),
        _ => SensorReading::unavailable(id, name, HardwareCategory::Cpu, unit, DataSource::PawnIo),
    }
}

impl WindowsCpuProvider {
    fn sample_total_utilization(&mut self) -> Option<f64> {
        let now = Instant::now();
        if let Some(prev_at) = self.last_times_at
            && now.duration_since(prev_at) < MIN_RATE_SAMPLE_INTERVAL
        {
            return self.last_total_util;
        }
        let current = read_system_times()?;
        let prev = self.prev_times.replace(current);
        self.last_times_at = Some(now);
        let (prev_idle, prev_kernel, prev_user) = prev?;

        let idle_delta = current.0.saturating_sub(prev_idle);
        let kernel_delta = current.1.saturating_sub(prev_kernel);
        let user_delta = current.2.saturating_sub(prev_user);
        let total_delta = kernel_delta.saturating_add(user_delta);

        if total_delta == 0 {
            return self.last_total_util;
        }
        // On Windows, `kernel_time` includes `idle_time`.
        let busy_delta = total_delta.saturating_sub(idle_delta);
        let util = ((busy_delta as f64 / total_delta as f64) * 100.0).clamp(0.0, 100.0);
        self.last_total_util = Some(util);
        Some(util)
    }

    fn sample_per_core_utilization(&mut self) -> Vec<Option<f64>> {
        let expected = self.info.logical_processors as usize;
        let (Some(pdh), Some(counter)) = (self.pdh.as_mut(), self.per_core_counter) else {
            return vec![None; expected];
        };

        if pdh.collect().is_err() {
            return vec![None; expected];
        }

        // Rate counters require at least 2 collected samples.
        if pdh.samples_collected() < 2 {
            return vec![None; expected];
        }

        let mut parsed: BTreeMap<(u32, u32), f64> = BTreeMap::new();
        if pdh
            .for_each_double_array(counter, |instance_name, value| {
                if let Some(key) = parse_pdh_core_instance(instance_name) {
                    parsed.insert(key, value.clamp(0.0, 100.0));
                }
            })
            .is_err()
        {
            return vec![None; expected];
        }

        if parsed.is_empty() {
            return vec![None; expected];
        }

        let mut values: Vec<Option<f64>> = parsed.into_values().map(Some).collect();
        if expected > 0 && values.len() < expected {
            values.resize(expected, None);
        }
        values
    }
}

/// Parses PDH processor instance names like `"0,3"` or `"3"`, rejecting `"_Total"` and `"0,_Total"`.
pub(crate) fn parse_pdh_core_instance(name: &str) -> Option<(u32, u32)> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains("_Total") {
        return None;
    }
    if let Some((group_str, core_str)) = trimmed.split_once(',') {
        let group = group_str.trim().parse::<u32>().ok()?;
        let core = core_str.trim().parse::<u32>().ok()?;
        Some((group, core))
    } else {
        let core = trimmed.parse::<u32>().ok()?;
        Some((0, core))
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn read_system_times() -> Option<(u64, u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: All three pointers point to initialized stack `FILETIME` structs.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    Some((
        filetime_to_u64(idle),
        filetime_to_u64(kernel),
        filetime_to_u64(user),
    ))
}

fn query_frequencies(logical_count: usize) -> (Option<u32>, Option<u32>, Vec<Option<u32>>) {
    let count = logical_count.max(1);
    let mut buffer = vec![PROCESSOR_POWER_INFORMATION::default(); count];
    let byte_len = (count * size_of::<PROCESSOR_POWER_INFORMATION>()) as u32;

    // SAFETY: `buffer` is properly aligned and sized for `count` `PROCESSOR_POWER_INFORMATION` entries.
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(buffer.as_mut_ptr().cast()),
            byte_len,
        )
    };

    if status.0 != 0 {
        return (None, None, Vec::new());
    }

    let per_core: Vec<Option<u32>> = buffer
        .iter()
        .map(|p| (p.CurrentMhz > 0).then_some(p.CurrentMhz))
        .collect();
    let max_mhz = buffer.iter().map(|p| p.MaxMhz).max().filter(|&v| v > 0);
    let (sum, count) = per_core
        .iter()
        .flatten()
        .fold((0u64, 0u64), |(s, c), &v| (s + u64::from(v), c + 1));
    let avg_mhz = (count > 0).then(|| (sum / count) as u32);

    (avg_mhz, max_mhz, per_core)
}

fn query_cpu_info() -> CpuInfo {
    let (cpuid_name, cpuid_vendor) = read_cpuid_strings();
    let (reg_name, reg_vendor) = read_registry_cpu_strings();

    let name = cpuid_name
        .or(reg_name)
        .unwrap_or_else(|| "Unknown Processor".to_owned());

    let vendor = cpuid_vendor
        .or(reg_vendor)
        .unwrap_or_else(|| "Unknown".to_owned());

    let (physical_cores, logical_processors, packages, caches, efficiency_classes, topology_ok) =
        query_topology();

    CpuInfo {
        name,
        vendor,
        physical_cores,
        logical_processors,
        packages,
        topology_available: topology_ok,
        caches,
        efficiency_classes,
    }
}

#[cfg(target_arch = "x86_64")]
fn read_cpuid_strings() -> (Option<String>, Option<String>) {
    use std::arch::x86_64::__cpuid;

    // SAFETY: CPUID is supported on all x86_64 CPUs; explicit unsafe block is required on Rust 1.88 MSRV.
    #[allow(unused_unsafe)]
    let leaf0 = unsafe { __cpuid(0) };
    let mut vendor_bytes = [0u8; 12];
    vendor_bytes[0..4].copy_from_slice(&leaf0.ebx.to_le_bytes());
    vendor_bytes[4..8].copy_from_slice(&leaf0.edx.to_le_bytes());
    vendor_bytes[8..12].copy_from_slice(&leaf0.ecx.to_le_bytes());
    let vendor = String::from_utf8_lossy(&vendor_bytes).trim().to_owned();
    let vendor_opt = if vendor.is_empty() {
        None
    } else {
        Some(vendor)
    };

    // SAFETY: CPUID is supported on all x86_64 CPUs; explicit unsafe block is required on Rust 1.88 MSRV.
    #[allow(unused_unsafe)]
    let max_ext = unsafe { __cpuid(0x8000_0000) }.eax;
    let brand_opt = if max_ext >= 0x8000_0004 {
        let mut brand_bytes = [0u8; 48];
        for (i, leaf_id) in [0x8000_0002u32, 0x8000_0003, 0x8000_0004]
            .into_iter()
            .enumerate()
        {
            // SAFETY: `max_ext >= 0x8000_0004` ensures extended brand leaves exist on x86_64.
            #[allow(unused_unsafe)]
            let res = unsafe { __cpuid(leaf_id) };
            let base = i * 16;
            brand_bytes[base..base + 4].copy_from_slice(&res.eax.to_le_bytes());
            brand_bytes[base + 4..base + 8].copy_from_slice(&res.ebx.to_le_bytes());
            brand_bytes[base + 8..base + 12].copy_from_slice(&res.ecx.to_le_bytes());
            brand_bytes[base + 12..base + 16].copy_from_slice(&res.edx.to_le_bytes());
        }
        let end = brand_bytes.iter().position(|&b| b == 0).unwrap_or(48);
        let s = String::from_utf8_lossy(&brand_bytes[..end])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    };

    (brand_opt, vendor_opt)
}

#[cfg(not(target_arch = "x86_64"))]
fn read_cpuid_strings() -> (Option<String>, Option<String>) {
    (None, None)
}

fn read_registry_cpu_strings() -> (Option<String>, Option<String>) {
    let subkey = w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let name = read_reg_string(subkey, w!("ProcessorNameString"));
    let vendor = read_reg_string(subkey, w!("VendorIdentifier"));
    (name, vendor)
}

fn read_reg_string(
    subkey: windows::core::PCWSTR,
    value_name: windows::core::PCWSTR,
) -> Option<String> {
    let mut byte_len: u32 = 0;
    // SAFETY: Querying required buffer size for a registry string value.
    let err = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey,
            value_name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut byte_len),
        )
    };
    if err.0 != 0 || byte_len < 2 {
        return None;
    }

    let u16_len = (byte_len as usize).div_ceil(2);
    let mut buf = vec![0u16; u16_len];
    // SAFETY: `buf` is at least `byte_len` bytes long and writable.
    let err2 = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey,
            value_name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut byte_len),
        )
    };
    if err2.0 != 0 {
        return None;
    }

    let s = crate::providers::windows::utf16_z_to_string(&buf);
    if s.is_empty() { None } else { Some(s) }
}

fn query_topology() -> (u32, u32, u32, Vec<CacheInfo>, Vec<u8>, bool) {
    let mut byte_len: u32 = 0;
    // SAFETY: First call queries required buffer size.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut byte_len) };
    if byte_len == 0 {
        return (0, 0, 0, Vec::new(), Vec::new(), false);
    }

    let word_len = (byte_len as usize).div_ceil(size_of::<u64>()).max(1);
    let mut aligned_buf = vec![0u64; word_len];
    // SAFETY: `aligned_buf` is 8-byte aligned and covers at least `byte_len` bytes.
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RelationAll,
            Some(
                aligned_buf
                    .as_mut_ptr()
                    .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>(),
            ),
            &mut byte_len,
        )
    }
    .is_ok();

    if !ok {
        return (0, 0, 0, Vec::new(), Vec::new(), false);
    }

    let valid_len = (byte_len as usize).min(word_len * size_of::<u64>());
    // SAFETY: `aligned_buf` is initialized for `word_len * 8` bytes and `valid_len` is within bounds.
    let buffer: &[u8] =
        unsafe { core::slice::from_raw_parts(aligned_buf.as_ptr().cast::<u8>(), valid_len) };

    let mut physical_cores: u32 = 0;
    let mut logical_processors: u32 = 0;
    let mut packages: u32 = 0;
    let mut efficiency_set = BTreeSet::new();
    let mut cache_map: BTreeMap<(u8, u8, u64), (CacheType, u32)> = BTreeMap::new();

    let mut offset = 0usize;
    let header_size = std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous);

    while offset + header_size <= valid_len {
        // SAFETY: `offset + header_size <= valid_len` guarantees Relationship (4B) and Size (4B) are in bounds.
        let relationship = unsafe {
            buffer
                .as_ptr()
                .add(offset)
                .cast::<LOGICAL_PROCESSOR_RELATIONSHIP>()
                .read_unaligned()
        };
        // SAFETY: `offset + header_size <= valid_len` guarantees `Size` (4B) is in bounds.
        let record_size = unsafe {
            buffer
                .as_ptr()
                .add(offset + std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size))
                .cast::<u32>()
                .read_unaligned()
        } as usize;

        let Some(record_end) = offset.checked_add(record_size) else {
            break;
        };
        if record_size < header_size || record_end > valid_len {
            break;
        }

        let anon_off = offset + header_size;

        if relationship == RelationProcessorCore {
            if anon_off + size_of::<PROCESSOR_RELATIONSHIP>() <= record_end {
                // SAFETY: Bounds verified above for `PROCESSOR_RELATIONSHIP`.
                let proc_rel = unsafe {
                    buffer
                        .as_ptr()
                        .add(anon_off)
                        .cast::<PROCESSOR_RELATIONSHIP>()
                        .read_unaligned()
                };
                physical_cores = physical_cores.saturating_add(1);
                efficiency_set.insert(proc_rel.EfficiencyClass);

                let group_count = usize::from(proc_rel.GroupCount);
                let mask_offset =
                    anon_off + std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
                for g in 0..group_count {
                    let item_off = mask_offset + g * size_of::<GROUP_AFFINITY>();
                    if item_off + size_of::<GROUP_AFFINITY>() <= record_end {
                        // SAFETY: `item_off` is within the bounds of the current record.
                        let affinity = unsafe {
                            buffer
                                .as_ptr()
                                .add(item_off)
                                .cast::<GROUP_AFFINITY>()
                                .read_unaligned()
                        };
                        logical_processors =
                            logical_processors.saturating_add(affinity.Mask.count_ones());
                    }
                }
            }
        } else if relationship == RelationProcessorPackage {
            packages = packages.saturating_add(1);
        } else if relationship == RelationCache
            && anon_off + size_of::<CACHE_RELATIONSHIP>() <= offset + record_size
        {
            // SAFETY: Bounds verified above for `CACHE_RELATIONSHIP`.
            let cache_rel = unsafe {
                buffer
                    .as_ptr()
                    .add(anon_off)
                    .cast::<CACHE_RELATIONSHIP>()
                    .read_unaligned()
            };
            let (kind_key, kind) = map_cache_type(cache_rel.Type);
            let key = (cache_rel.Level, kind_key, u64::from(cache_rel.CacheSize));
            let entry = cache_map.entry(key).or_insert((kind, 0));
            entry.1 = entry.1.saturating_add(1);
        }

        offset += record_size;
    }

    let caches = cache_map
        .into_iter()
        .map(|((level, _, size_bytes), (cache_type, count))| CacheInfo {
            level,
            size_bytes,
            cache_type,
            count,
        })
        .collect();

    let topology_available = physical_cores > 0 && logical_processors > 0;
    (
        physical_cores,
        logical_processors,
        packages,
        caches,
        efficiency_set.into_iter().collect(),
        topology_available,
    )
}

fn map_cache_type(ty: PROCESSOR_CACHE_TYPE) -> (u8, CacheType) {
    match ty.0 {
        0 => (0, CacheType::Unified),
        1 => (1, CacheType::Instruction),
        2 => (2, CacheType::Data),
        3 => (3, CacheType::Trace),
        _ => (255, CacheType::Unknown),
    }
}
