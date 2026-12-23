//! Pure-Rust FFI bindings to NVIDIA Management Library (`nvml.dll`) for read-only telemetry.

use core::ffi::{CStr, c_char, c_uint, c_void};

use crate::providers::windows::vendor::VendorGpuTelemetry;
use crate::providers::windows::vendor::loader::SafeDll;
use crate::types::{DataSource, ReadingStatus};

const NVML_SUCCESS: c_uint = 0;
const NVML_ERROR_NOT_SUPPORTED: c_uint = 3;
const NVML_ERROR_NO_PERMISSION: c_uint = 4;
const NVML_ERROR_GPU_IS_LOST: c_uint = 15;
const NVML_ERROR_RESET_REQUIRED: c_uint = 25;

const NVML_TEMPERATURE_GPU: c_uint = 0;
const NVML_CLOCK_GRAPHICS: c_uint = 0;
const NVML_CLOCK_MEM: c_uint = 2;

/// Struct version macro `(1 << 24) | sizeof(NvmlFanSpeedInfo)` for `nvmlDeviceGetFanSpeedRPM`.
pub(crate) const NVML_FAN_SPEED_INFO_V1: c_uint =
    (1u32 << 24) | (size_of::<NvmlFanSpeedInfo>() as u32);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct NvmlFanSpeedInfo {
    pub version: c_uint,
    pub fan: c_uint,
    pub speed: c_uint,
}

type NvmlDevice = *mut c_void;

type NvmlInitV2Fn = unsafe extern "C" fn() -> c_uint;
type NvmlShutdownFn = unsafe extern "C" fn() -> c_uint;
type NvmlDeviceGetCountV2Fn = unsafe extern "C" fn(device_count: *mut c_uint) -> c_uint;
type NvmlDeviceGetHandleByIndexV2Fn =
    unsafe extern "C" fn(index: c_uint, device: *mut NvmlDevice) -> c_uint;
type NvmlDeviceGetNameFn =
    unsafe extern "C" fn(device: NvmlDevice, name: *mut c_char, length: c_uint) -> c_uint;
type NvmlDeviceGetPciInfoFn =
    unsafe extern "C" fn(device: NvmlDevice, pci: *mut NvmlPciInfo) -> c_uint;
type NvmlDeviceGetTemperatureFn =
    unsafe extern "C" fn(device: NvmlDevice, sensor_type: c_uint, temp: *mut c_uint) -> c_uint;
type NvmlDeviceGetFanSpeedFn =
    unsafe extern "C" fn(device: NvmlDevice, speed: *mut c_uint) -> c_uint;
type NvmlDeviceGetFanSpeedV2Fn =
    unsafe extern "C" fn(device: NvmlDevice, fan: c_uint, speed: *mut c_uint) -> c_uint;
type NvmlDeviceGetFanSpeedRpmFn =
    unsafe extern "C" fn(device: NvmlDevice, fan_speed: *mut NvmlFanSpeedInfo) -> c_uint;
type NvmlDeviceGetClockInfoFn =
    unsafe extern "C" fn(device: NvmlDevice, clock_type: c_uint, clock: *mut c_uint) -> c_uint;
type NvmlDeviceGetPowerUsageFn =
    unsafe extern "C" fn(device: NvmlDevice, power: *mut c_uint) -> c_uint;
type NvmlDeviceGetUtilizationRatesFn =
    unsafe extern "C" fn(device: NvmlDevice, utilization: *mut NvmlUtilization) -> c_uint;
type NvmlDeviceGetCurrentClocksThrottleReasonsFn =
    unsafe extern "C" fn(device: NvmlDevice, reasons: *mut u64) -> c_uint;

#[repr(C)]
#[derive(Clone, Copy)]
struct NvmlPciInfo {
    bus_id_legacy: [c_char; 16],
    domain: c_uint,
    bus: c_uint,
    device: c_uint,
    pci_device_id: c_uint,
    pci_sub_system_id: c_uint,
    bus_id: [c_char; 32],
}

impl Default for NvmlPciInfo {
    fn default() -> Self {
        // SAFETY: `NvmlPciInfo` is a plain C struct of integers and fixed char arrays.
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

/// Manages an active NVML session loaded from `System32\nvml.dll` or `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll`.
pub(crate) struct NvmlSession {
    _dll: SafeDll,
    shutdown_fn: NvmlShutdownFn,
    get_count_fn: NvmlDeviceGetCountV2Fn,
    get_handle_fn: NvmlDeviceGetHandleByIndexV2Fn,
    get_name_fn: Option<NvmlDeviceGetNameFn>,
    get_pci_fn: Option<NvmlDeviceGetPciInfoFn>,
    get_temp_fn: Option<NvmlDeviceGetTemperatureFn>,
    get_fan_fn: Option<NvmlDeviceGetFanSpeedFn>,
    get_fan_v2_fn: Option<NvmlDeviceGetFanSpeedV2Fn>,
    get_fan_rpm_fn: Option<NvmlDeviceGetFanSpeedRpmFn>,
    get_clock_fn: Option<NvmlDeviceGetClockInfoFn>,
    get_power_fn: Option<NvmlDeviceGetPowerUsageFn>,
    get_util_fn: Option<NvmlDeviceGetUtilizationRatesFn>,
    get_throttle_fn: Option<NvmlDeviceGetCurrentClocksThrottleReasonsFn>,
}

// SAFETY: NVML calls are synchronized via `&mut self` inside `NvmlSession`.
unsafe impl Send for NvmlSession {}

impl NvmlSession {
    pub(crate) fn open() -> Result<Self, ReadingStatus> {
        let dll = load_nvml_dll().ok_or(ReadingStatus::Unavailable)?;

        let Some(init_ptr) = dll
            .symbol(c"nvmlInit_v2")
            .or_else(|| dll.symbol(c"nvmlInit"))
        else {
            return Err(ReadingStatus::InitializationFailed(
                "missing nvmlInit_v2 / nvmlInit".to_owned(),
            ));
        };
        let Some(shutdown_ptr) = dll.symbol(c"nvmlShutdown") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing nvmlShutdown".to_owned(),
            ));
        };
        let Some(count_ptr) = dll
            .symbol(c"nvmlDeviceGetCount_v2")
            .or_else(|| dll.symbol(c"nvmlDeviceGetCount"))
        else {
            return Err(ReadingStatus::InitializationFailed(
                "missing nvmlDeviceGetCount_v2 / nvmlDeviceGetCount".to_owned(),
            ));
        };
        let Some(handle_ptr) = dll
            .symbol(c"nvmlDeviceGetHandleByIndex_v2")
            .or_else(|| dll.symbol(c"nvmlDeviceGetHandleByIndex"))
        else {
            return Err(ReadingStatus::InitializationFailed(
                "missing nvmlDeviceGetHandleByIndex_v2 / nvmlDeviceGetHandleByIndex".to_owned(),
            ));
        };

        // SAFETY: Symbol pointers match documented NVML C signatures.
        let init_fn = unsafe { core::mem::transmute::<*const c_void, NvmlInitV2Fn>(init_ptr) };
        // SAFETY: Symbol pointer matches `nvmlShutdown` C signature.
        let shutdown_fn =
            unsafe { core::mem::transmute::<*const c_void, NvmlShutdownFn>(shutdown_ptr) };
        // SAFETY: Symbol pointer matches `nvmlDeviceGetCount_v2` C signature.
        let get_count_fn =
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetCountV2Fn>(count_ptr) };
        // SAFETY: Symbol pointer matches `nvmlDeviceGetHandleByIndex_v2` C signature.
        let get_handle_fn = unsafe {
            core::mem::transmute::<*const c_void, NvmlDeviceGetHandleByIndexV2Fn>(handle_ptr)
        };

        // SAFETY: Initializes the NVML library for this process.
        let status = unsafe { init_fn() };
        if status != NVML_SUCCESS {
            return Err(ReadingStatus::InitializationFailed(format!(
                "nvmlInit_v2 returned code {status}"
            )));
        }

        let get_name_fn = dll.symbol(c"nvmlDeviceGetName").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetName` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetNameFn>(p) }
        });
        let get_pci_fn = dll
            .symbol(c"nvmlDeviceGetPciInfo_v3")
            .or_else(|| dll.symbol(c"nvmlDeviceGetPciInfo_v2"))
            .map(|p| {
                // SAFETY: Optional symbol `nvmlDeviceGetPciInfo*` matches its documented NVML C signature.
                unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetPciInfoFn>(p) }
            });
        let get_temp_fn = dll.symbol(c"nvmlDeviceGetTemperature").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetTemperature` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetTemperatureFn>(p) }
        });
        let get_fan_fn = dll.symbol(c"nvmlDeviceGetFanSpeed").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetFanSpeed` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetFanSpeedFn>(p) }
        });
        let get_fan_v2_fn = dll.symbol(c"nvmlDeviceGetFanSpeed_v2").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetFanSpeed_v2` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetFanSpeedV2Fn>(p) }
        });
        let get_fan_rpm_fn = dll.symbol(c"nvmlDeviceGetFanSpeedRPM").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetFanSpeedRPM` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetFanSpeedRpmFn>(p) }
        });
        let get_clock_fn = dll.symbol(c"nvmlDeviceGetClockInfo").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetClockInfo` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetClockInfoFn>(p) }
        });
        let get_power_fn = dll.symbol(c"nvmlDeviceGetPowerUsage").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetPowerUsage` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetPowerUsageFn>(p) }
        });
        let get_util_fn = dll.symbol(c"nvmlDeviceGetUtilizationRates").map(|p| {
            // SAFETY: Optional symbol `nvmlDeviceGetUtilizationRates` matches its documented NVML C signature.
            unsafe { core::mem::transmute::<*const c_void, NvmlDeviceGetUtilizationRatesFn>(p) }
        });
        let get_throttle_fn =
            dll.symbol(c"nvmlDeviceGetCurrentClocksThrottleReasons")
                .map(|p| {
                    // SAFETY: Optional symbol `nvmlDeviceGetCurrentClocksThrottleReasons` matches its documented NVML C signature.
                    unsafe {
                        core::mem::transmute::<
                            *const c_void,
                            NvmlDeviceGetCurrentClocksThrottleReasonsFn,
                        >(p)
                    }
                });

        Ok(Self {
            _dll: dll,
            shutdown_fn,
            get_count_fn,
            get_handle_fn,
            get_name_fn,
            get_pci_fn,
            get_temp_fn,
            get_fan_fn,
            get_fan_v2_fn,
            get_fan_rpm_fn,
            get_clock_fn,
            get_power_fn,
            get_util_fn,
            get_throttle_fn,
        })
    }

    pub(crate) fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus> {
        let mut count: c_uint = 0;
        // SAFETY: NVML is initialized and `count` is a valid out-pointer.
        let status = unsafe { (self.get_count_fn)(&mut count) };
        if status != NVML_SUCCESS {
            return Err(map_nvml_error(status));
        }

        let capped_count = count.min(256);
        let mut results = Vec::with_capacity(capped_count as usize);
        let mut last_handle_err: Option<c_uint> = None;

        for idx in 0..capped_count {
            let mut dev: NvmlDevice = core::ptr::null_mut();
            // SAFETY: `idx < count` and `dev` is a valid out-pointer.
            let handle_status = unsafe { (self.get_handle_fn)(idx, &mut dev) };
            if handle_status != NVML_SUCCESS || dev.is_null() {
                last_handle_err = Some(handle_status);
                continue;
            }

            let name = self
                .get_name_fn
                .and_then(|f| {
                    let mut buf = [0 as c_char; 96];
                    // SAFETY: `buf` is 96 bytes writable.
                    let ok =
                        unsafe { f(dev, buf.as_mut_ptr(), buf.len() as c_uint) } == NVML_SUCCESS;
                    ok.then(|| {
                        if buf.contains(&0) {
                            // SAFETY: `buf` contains a NUL byte.
                            unsafe { CStr::from_ptr(buf.as_ptr()) }
                                .to_string_lossy()
                                .trim()
                                .to_owned()
                        } else {
                            String::new()
                        }
                    })
                })
                .unwrap_or_else(|| format!("NVIDIA GPU {idx}"));

            let (vendor_id, device_id) = self
                .get_pci_fn
                .and_then(|f| {
                    let mut pci = NvmlPciInfo::default();
                    // SAFETY: `pci` is zero-initialized.
                    (unsafe { f(dev, &mut pci) } == NVML_SUCCESS)
                        .then(|| split_nvml_pci_id(pci.pci_device_id))
                })
                .map_or((0x10DE, None), |(v, d)| (v, Some(d)));

            let mut entry =
                VendorGpuTelemetry::empty(vendor_id, device_id, name, DataSource::NvidiaNvml);

            if let Some(f) = self.get_temp_fn {
                let mut temp: c_uint = 0;
                // SAFETY: `temp` is writable.
                let res = unsafe { f(dev, NVML_TEMPERATURE_GPU, &mut temp) };
                if res == NVML_SUCCESS {
                    if let Some(clean_c) = sanitize_nvml_temp(temp) {
                        entry.temperature_celsius = Some(clean_c);
                        entry.temperature_status = ReadingStatus::Ok;
                    } else {
                        entry.temperature_status = ReadingStatus::Unavailable;
                    }
                } else {
                    entry.temperature_status = map_nvml_error(res);
                }
            }

            if let Some(f_v2) = self.get_fan_v2_fn {
                let mut pct: c_uint = 0;
                // SAFETY: `pct` is writable; fan `0` queries primary GPU cooler.
                let res = unsafe { f_v2(dev, 0, &mut pct) };
                if res == NVML_SUCCESS {
                    entry.fan_speed_percent = Some(f64::from(pct.min(100)));
                    entry.fan_speed_percent_status = ReadingStatus::Ok;
                } else if let Some(f_v1) = self.get_fan_fn {
                    // SAFETY: Fallback to legacy `nvmlDeviceGetFanSpeed`.
                    let res1 = unsafe { f_v1(dev, &mut pct) };
                    if res1 == NVML_SUCCESS {
                        entry.fan_speed_percent = Some(f64::from(pct.min(100)));
                        entry.fan_speed_percent_status = ReadingStatus::Ok;
                    } else {
                        entry.fan_speed_percent_status = map_nvml_error(res1);
                    }
                } else {
                    entry.fan_speed_percent_status = map_nvml_error(res);
                }
            } else if let Some(f) = self.get_fan_fn {
                let mut pct: c_uint = 0;
                // SAFETY: `pct` is writable.
                let res = unsafe { f(dev, &mut pct) };
                if res == NVML_SUCCESS {
                    entry.fan_speed_percent = Some(f64::from(pct.min(100)));
                    entry.fan_speed_percent_status = ReadingStatus::Ok;
                } else {
                    entry.fan_speed_percent_status = map_nvml_error(res);
                }
            }

            if let Some(f_rpm) = self.get_fan_rpm_fn {
                let mut info = NvmlFanSpeedInfo {
                    version: NVML_FAN_SPEED_INFO_V1,
                    fan: 0,
                    speed: 0,
                };
                // SAFETY: `info` carries `NVML_FAN_SPEED_INFO_V1` version header.
                let res = unsafe { f_rpm(dev, &mut info) };
                if res == NVML_SUCCESS {
                    entry.fan_speed_rpm = Some(info.speed);
                    entry.fan_speed_rpm_status = ReadingStatus::Ok;
                } else {
                    entry.fan_speed_rpm_status = map_nvml_error(res);
                }
            }

            if let Some(f) = self.get_clock_fn {
                let mut core_mhz: c_uint = 0;
                // SAFETY: `core_mhz` is writable.
                let res_c = unsafe { f(dev, NVML_CLOCK_GRAPHICS, &mut core_mhz) };
                if res_c == NVML_SUCCESS {
                    entry.core_clock_mhz = Some(core_mhz);
                    entry.core_clock_status = ReadingStatus::Ok;
                } else {
                    entry.core_clock_status = map_nvml_error(res_c);
                }

                let mut mem_mhz: c_uint = 0;
                // SAFETY: `mem_mhz` is writable.
                let res_m = unsafe { f(dev, NVML_CLOCK_MEM, &mut mem_mhz) };
                if res_m == NVML_SUCCESS {
                    entry.memory_clock_mhz = Some(mem_mhz);
                    entry.memory_clock_status = ReadingStatus::Ok;
                } else {
                    entry.memory_clock_status = map_nvml_error(res_m);
                }
            }

            if let Some(f) = self.get_power_fn {
                let mut mw: c_uint = 0;
                // SAFETY: `mw` is writable.
                let res = unsafe { f(dev, &mut mw) };
                if res == NVML_SUCCESS {
                    entry.power_watts = Some(milliwatts_to_watts(mw));
                    entry.power_status = ReadingStatus::Ok;
                } else {
                    entry.power_status = map_nvml_error(res);
                }
            }

            if let Some(f) = self.get_util_fn {
                let mut util = NvmlUtilization::default();
                // SAFETY: `util` is zero-initialized.
                if unsafe { f(dev, &mut util) } == NVML_SUCCESS {
                    entry.utilization_percent = Some(f64::from(util.gpu.min(100)));
                }
            }

            if let Some(f) = self.get_throttle_fn {
                let mut reasons: u64 = 0;
                // SAFETY: `reasons` is a valid writable `u64`.
                if unsafe { f(dev, &mut reasons) } == NVML_SUCCESS && reasons != 0 {
                    entry.throttle_reasons =
                        crate::providers::windows::vendor::decode_nvml_throttle_reasons(reasons);
                }
            }

            results.push(entry);
        }

        if capped_count > 0
            && results.is_empty()
            && let Some(err) = last_handle_err
        {
            return Err(map_nvml_error(err));
        }
        Ok(results)
    }
}

impl Drop for NvmlSession {
    fn drop(&mut self) {
        // SAFETY: NVML was initialized by `nvmlInit_v2` in `NvmlSession::open`.
        let _ = unsafe { (self.shutdown_fn)() };
    }
}

fn load_nvml_dll() -> Option<SafeDll> {
    if let Ok(dll) = SafeDll::load_system32("nvml.dll") {
        return Some(dll);
    }
    let candidate = crate::providers::windows::vendor::loader::trusted_program_files_dir()
        .join("NVIDIA Corporation")
        .join("NVSMI")
        .join("nvml.dll");
    if let Ok(dll) = SafeDll::load_absolute(&candidate) {
        return Some(dll);
    }
    None
}

fn map_nvml_error(code: c_uint) -> ReadingStatus {
    match code {
        NVML_ERROR_NOT_SUPPORTED => ReadingStatus::Unsupported,
        NVML_ERROR_NO_PERMISSION => ReadingStatus::AccessDenied,
        NVML_ERROR_GPU_IS_LOST | NVML_ERROR_RESET_REQUIRED => {
            ReadingStatus::QueryFailed(format!("NVML device reset/lost (code {code})"))
        }
        other => ReadingStatus::QueryFailed(format!("NVML error {other}")),
    }
}

/// Validates raw NVML GPU temperature in Celsius (`0..=150 °C`).
pub(crate) fn sanitize_nvml_temp(raw_c: u32) -> Option<f64> {
    (raw_c <= 150).then(|| f64::from(raw_c))
}

/// Splits NVML packed `pciDeviceId` (`(device_id << 16) | vendor_id`) into `(vendor_id, device_id)`.
pub(crate) const fn split_nvml_pci_id(pci_device_id: u32) -> (u32, u32) {
    (pci_device_id & 0xFFFF, (pci_device_id >> 16) & 0xFFFF)
}

/// Converts NVML milliwatts (e.g. `145200`) to Watts (`145.2`).
pub(crate) fn milliwatts_to_watts(mw: u32) -> f64 {
    ((f64::from(mw) / 1000.0) * 100.0).round() / 100.0
}

#[cfg(test)]
mod abi_tests {
    use super::*;

    #[test]
    fn nvml_ffi_structs_match_expected_abi_layout() {
        assert_eq!(size_of::<NvmlFanSpeedInfo>(), 12);
        assert_eq!(align_of::<NvmlFanSpeedInfo>(), 4);
        assert_eq!(NVML_FAN_SPEED_INFO_V1, (1u32 << 24) | 12);
        assert_eq!(size_of::<NvmlUtilization>(), 8);
        assert_eq!(align_of::<NvmlUtilization>(), 4);
        assert_eq!(size_of::<NvmlPciInfo>(), 16 + 5 * 4 + 32);
        assert_eq!(align_of::<NvmlPciInfo>(), 4);
    }
}
