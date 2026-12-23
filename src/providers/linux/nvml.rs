//! Pure-Rust Linux NVML loader via `libc::dlopen("libnvidia-ml.so.1")` for read-only telemetry.

use core::ffi::{CStr, c_char, c_uint, c_void};

const NVML_SUCCESS: c_uint = 0;
const NVML_TEMPERATURE_GPU: c_uint = 0;
const NVML_CLOCK_GRAPHICS: c_uint = 0;
const NVML_CLOCK_MEM: c_uint = 2;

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

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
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
type NvmlDeviceGetMemoryInfoFn =
    unsafe extern "C" fn(device: NvmlDevice, memory: *mut NvmlMemory) -> c_uint;
type NvmlDeviceGetTemperatureFn =
    unsafe extern "C" fn(device: NvmlDevice, sensor_type: c_uint, temp: *mut c_uint) -> c_uint;
type NvmlDeviceGetFanSpeedFn =
    unsafe extern "C" fn(device: NvmlDevice, speed: *mut c_uint) -> c_uint;
type NvmlDeviceGetClockInfoFn =
    unsafe extern "C" fn(device: NvmlDevice, clock_type: c_uint, clock: *mut c_uint) -> c_uint;
type NvmlDeviceGetPowerUsageFn =
    unsafe extern "C" fn(device: NvmlDevice, power: *mut c_uint) -> c_uint;
type NvmlDeviceGetUtilizationRatesFn =
    unsafe extern "C" fn(device: NvmlDevice, utilization: *mut NvmlUtilization) -> c_uint;
type NvmlDeviceGetCurrentClocksThrottleReasonsFn =
    unsafe extern "C" fn(device: NvmlDevice, reasons: *mut u64) -> c_uint;

/// Normalized telemetry for one NVIDIA GPU reported by `libnvidia-ml.so.1`.
#[derive(Debug, Clone)]
pub(crate) struct LinuxNvmlGpu {
    pub vendor_id: u32,
    pub device_id: u32,
    pub bdf_luid: Option<u64>,
    pub name: String,
    pub vram_total_bytes: Option<u64>,
    pub vram_used_bytes: Option<u64>,
    pub utilization_percent: Option<f64>,
    pub temperature_celsius: Option<f64>,
    pub fan_speed_percent: Option<f64>,
    pub core_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub power_watts: Option<f64>,
    pub throttle_reasons: Vec<crate::types::ThrottleReason>,
}

/// RAII guard for a `dlopen` handle ensuring `dlclose` runs on every exit path.
struct DlHandle(*mut c_void);

// SAFETY: Only passed to `dlsym` during construction and `dlclose` on drop under `&mut self` ownership.
unsafe impl Send for DlHandle {}

impl Drop for DlHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Handle was returned by `libc::dlopen` and is closed exactly once here.
            unsafe { libc::dlclose(self.0) };
        }
    }
}

/// Active Linux NVML session dynamically loaded from `libnvidia-ml.so.1`.
pub(crate) struct LinuxNvmlSession {
    // Field order matters: `Drop::drop` runs `nvmlShutdown` before `_handle` drops and calls `dlclose`.
    _handle: DlHandle,
    shutdown_fn: NvmlShutdownFn,
    get_count_fn: NvmlDeviceGetCountV2Fn,
    get_handle_fn: NvmlDeviceGetHandleByIndexV2Fn,
    get_name_fn: Option<NvmlDeviceGetNameFn>,
    get_pci_fn: Option<NvmlDeviceGetPciInfoFn>,
    get_memory_fn: Option<NvmlDeviceGetMemoryInfoFn>,
    get_temp_fn: Option<NvmlDeviceGetTemperatureFn>,
    get_fan_fn: Option<NvmlDeviceGetFanSpeedFn>,
    get_clock_fn: Option<NvmlDeviceGetClockInfoFn>,
    get_power_fn: Option<NvmlDeviceGetPowerUsageFn>,
    get_util_fn: Option<NvmlDeviceGetUtilizationRatesFn>,
    get_throttle_fn: Option<NvmlDeviceGetCurrentClocksThrottleReasonsFn>,
}

fn load_sym(handle: &DlHandle, name: &CStr) -> Option<*mut c_void> {
    // SAFETY: `handle.0` is a valid `dlopen` handle and `name` is NUL-terminated.
    let ptr = unsafe { libc::dlsym(handle.0, name.as_ptr()) };
    (!ptr.is_null()).then_some(ptr)
}

impl LinuxNvmlSession {
    pub(crate) fn open() -> Option<Self> {
        let soname = c"libnvidia-ml.so.1";
        // SAFETY: `soname` is a static NUL-terminated C string.
        let raw = unsafe { libc::dlopen(soname.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if raw.is_null() {
            return None;
        }
        let handle = DlHandle(raw);

        let init_ptr = load_sym(&handle, c"nvmlInit_v2")?;
        let shutdown_ptr = load_sym(&handle, c"nvmlShutdown")?;
        let count_ptr = load_sym(&handle, c"nvmlDeviceGetCount_v2")?;
        let get_handle_ptr = load_sym(&handle, c"nvmlDeviceGetHandleByIndex_v2")?;

        // SAFETY: All symbol pointers match NVML's documented C ABI signatures.
        let (init_fn, shutdown_fn, get_count_fn, get_handle_fn) = unsafe {
            (
                core::mem::transmute::<*mut c_void, NvmlInitV2Fn>(init_ptr),
                core::mem::transmute::<*mut c_void, NvmlShutdownFn>(shutdown_ptr),
                core::mem::transmute::<*mut c_void, NvmlDeviceGetCountV2Fn>(count_ptr),
                core::mem::transmute::<*mut c_void, NvmlDeviceGetHandleByIndexV2Fn>(get_handle_ptr),
            )
        };

        // SAFETY: Calling `nvmlInit_v2` initializes the library before any queries.
        if unsafe { init_fn() } != NVML_SUCCESS {
            return None;
        }

        let get_name_fn = load_sym(&handle, c"nvmlDeviceGetName").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetNameFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetNameFn>(p) }
        });
        let get_pci_fn = load_sym(&handle, c"nvmlDeviceGetPciInfo_v3")
            .or_else(|| load_sym(&handle, c"nvmlDeviceGetPciInfo"))
            .map(|p| {
                // SAFETY: Symbol matches `NvmlDeviceGetPciInfoFn` C ABI signature.
                unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetPciInfoFn>(p) }
            });
        let get_memory_fn = load_sym(&handle, c"nvmlDeviceGetMemoryInfo").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetMemoryInfoFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetMemoryInfoFn>(p) }
        });
        let get_temp_fn = load_sym(&handle, c"nvmlDeviceGetTemperature").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetTemperatureFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetTemperatureFn>(p) }
        });
        let get_fan_fn = load_sym(&handle, c"nvmlDeviceGetFanSpeed").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetFanSpeedFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetFanSpeedFn>(p) }
        });
        let get_clock_fn = load_sym(&handle, c"nvmlDeviceGetClockInfo").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetClockInfoFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetClockInfoFn>(p) }
        });
        let get_power_fn = load_sym(&handle, c"nvmlDeviceGetPowerUsage").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetPowerUsageFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetPowerUsageFn>(p) }
        });
        let get_util_fn = load_sym(&handle, c"nvmlDeviceGetUtilizationRates").map(|p| {
            // SAFETY: Symbol matches `NvmlDeviceGetUtilizationRatesFn` C ABI signature.
            unsafe { core::mem::transmute::<*mut c_void, NvmlDeviceGetUtilizationRatesFn>(p) }
        });
        let get_throttle_fn = load_sym(&handle, c"nvmlDeviceGetCurrentClocksThrottleReasons").map(
            |p| {
                // SAFETY: Symbol matches `NvmlDeviceGetCurrentClocksThrottleReasonsFn` C ABI signature.
                unsafe {
                    core::mem::transmute::<*mut c_void, NvmlDeviceGetCurrentClocksThrottleReasonsFn>(
                        p,
                    )
                }
            },
        );

        Some(Self {
            _handle: handle,
            shutdown_fn,
            get_count_fn,
            get_handle_fn,
            get_name_fn,
            get_pci_fn,
            get_memory_fn,
            get_temp_fn,
            get_fan_fn,
            get_clock_fn,
            get_power_fn,
            get_util_fn,
            get_throttle_fn,
        })
    }

    pub(crate) fn read_adapters(&mut self) -> Vec<LinuxNvmlGpu> {
        let mut count: c_uint = 0;
        // SAFETY: NVML is initialized and `count` is a valid out-pointer.
        if unsafe { (self.get_count_fn)(&mut count) } != NVML_SUCCESS {
            return Vec::new();
        }
        let capped = count.min(64);
        let mut out = Vec::with_capacity(capped as usize);

        for idx in 0..capped {
            let mut dev: NvmlDevice = core::ptr::null_mut();
            // SAFETY: `idx < count` and `dev` is a valid out-pointer.
            if unsafe { (self.get_handle_fn)(idx, &mut dev) } != NVML_SUCCESS || dev.is_null() {
                continue;
            }

            let name = self
                .get_name_fn
                .and_then(|f| {
                    let mut buf = [0 as c_char; 96];
                    // SAFETY: `buf` is 96 writable bytes.
                    (unsafe { f(dev, buf.as_mut_ptr(), buf.len() as c_uint) } == NVML_SUCCESS
                        && buf.contains(&0))
                    .then(|| {
                        // SAFETY: Verified NUL byte in `buf`.
                        unsafe { CStr::from_ptr(buf.as_ptr()) }
                            .to_string_lossy()
                            .trim()
                            .to_owned()
                    })
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("NVIDIA GPU {idx}"));

            let (vendor_id, device_id, bdf_luid) = self
                .get_pci_fn
                .and_then(|f| {
                    let mut pci = NvmlPciInfo::default();
                    // SAFETY: `pci` is zero-initialized and valid for write.
                    (unsafe { f(dev, &mut pci) } == NVML_SUCCESS).then(|| {
                        let vid = pci.pci_device_id & 0xFFFF;
                        let did = (pci.pci_device_id >> 16) & 0xFFFF;
                        let bdf = pci
                            .bus_id
                            .contains(&0)
                            .then(|| {
                                // SAFETY: Verified NUL byte in `pci.bus_id`.
                                unsafe { CStr::from_ptr(pci.bus_id.as_ptr()) }.to_string_lossy()
                            })
                            .and_then(|s| crate::providers::linux::gpu::parse_pci_bdf_luid(&s))
                            .unwrap_or_else(|| {
                                (u64::from(pci.domain) << 32)
                                    | (u64::from(pci.bus) << 16)
                                    | (u64::from(pci.device) << 8)
                            });
                        (vid, did, Some(bdf))
                    })
                })
                .unwrap_or((0x10DE, 0, None));

            let (vram_total_bytes, vram_used_bytes) = self
                .get_memory_fn
                .and_then(|f| {
                    let mut mem = NvmlMemory::default();
                    // SAFETY: `mem` is zero-initialized and valid for write.
                    (unsafe { f(dev, &mut mem) } == NVML_SUCCESS)
                        .then_some((Some(mem.total), Some(mem.used)))
                })
                .unwrap_or((None, None));

            let temperature_celsius = self.get_temp_fn.and_then(|f| {
                let mut raw: c_uint = 0;
                // SAFETY: `raw` is a valid writable `c_uint`.
                (unsafe { f(dev, NVML_TEMPERATURE_GPU, &mut raw) } == NVML_SUCCESS && raw <= 150)
                    .then(|| f64::from(raw))
            });

            let fan_speed_percent = self.get_fan_fn.and_then(|f| {
                let mut raw: c_uint = 0;
                // SAFETY: `raw` is a valid writable `c_uint`.
                (unsafe { f(dev, &mut raw) } == NVML_SUCCESS && raw <= 100).then(|| f64::from(raw))
            });

            let core_clock_mhz = self.get_clock_fn.and_then(|f| {
                let mut raw: c_uint = 0;
                // SAFETY: `raw` is a valid writable `c_uint`.
                (unsafe { f(dev, NVML_CLOCK_GRAPHICS, &mut raw) } == NVML_SUCCESS && raw > 0)
                    .then_some(raw)
            });

            let memory_clock_mhz = self.get_clock_fn.and_then(|f| {
                let mut raw: c_uint = 0;
                // SAFETY: `raw` is a valid writable `c_uint`.
                (unsafe { f(dev, NVML_CLOCK_MEM, &mut raw) } == NVML_SUCCESS && raw > 0)
                    .then_some(raw)
            });

            let power_watts = self.get_power_fn.and_then(|f| {
                let mut mw: c_uint = 0;
                // SAFETY: `mw` is a valid writable `c_uint`.
                (unsafe { f(dev, &mut mw) } == NVML_SUCCESS && mw <= 2_000_000)
                    .then(|| f64::from(mw) / 1000.0)
            });

            let utilization_percent = self.get_util_fn.and_then(|f| {
                let mut util = NvmlUtilization::default();
                // SAFETY: `util` is zero-initialized and valid for write.
                (unsafe { f(dev, &mut util) } == NVML_SUCCESS).then(|| f64::from(util.gpu.min(100)))
            });

            let throttle_reasons = self
                .get_throttle_fn
                .and_then(|f| {
                    let mut bits: u64 = 0;
                    // SAFETY: `bits` is a valid writable `u64`.
                    (unsafe { f(dev, &mut bits) } == NVML_SUCCESS && bits != 0).then(|| {
                        let mut out = Vec::new();
                        if bits & 0x01 != 0 {
                            out.push(crate::types::ThrottleReason::Idle);
                        }
                        if bits & 0x04 != 0 {
                            out.push(crate::types::ThrottleReason::SoftwarePowerCap);
                        }
                        if bits & 0x08 != 0 {
                            out.push(crate::types::ThrottleReason::PowerCap);
                        }
                        if bits & (0x20 | 0x40) != 0 {
                            out.push(crate::types::ThrottleReason::Thermal);
                        }
                        if bits & 0x80 != 0 {
                            out.push(crate::types::ThrottleReason::CurrentLimit);
                        }
                        out
                    })
                })
                .unwrap_or_default();

            out.push(LinuxNvmlGpu {
                vendor_id,
                device_id,
                bdf_luid,
                name,
                vram_total_bytes,
                vram_used_bytes,
                utilization_percent,
                temperature_celsius,
                fan_speed_percent,
                core_clock_mhz,
                memory_clock_mhz,
                power_watts,
                throttle_reasons,
            });
        }

        out
    }
}

impl Drop for LinuxNvmlSession {
    fn drop(&mut self) {
        // SAFETY: NVML was initialized in `open()`; `_handle` drops afterwards and calls `dlclose`.
        let _ = unsafe { (self.shutdown_fn)() };
    }
}
