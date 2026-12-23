//! Pure-Rust FFI bindings to AMD Display Library (`atiadlxx.dll` / ADL2) for read-only telemetry.

use core::ffi::{CStr, c_char, c_int, c_void};
use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const ADAPTER_SCAN_INTERVAL: Duration = Duration::from_secs(30);

use crate::providers::windows::vendor::loader::SafeDll;
use crate::providers::windows::vendor::{VendorGpuTelemetry, parse_pci_device_id};
use crate::types::{DataSource, ReadingStatus};

const ADL_OK: c_int = 0;
const ADL_ERR_NOT_SUPPORTED: c_int = -8;
const ADL_MAX_PATH: usize = 256;
// AMD ADL reports `iVendorID` as decimal `1002` (0x3EA) on Windows drivers; PCI ID is `0x1002`.
const ADL_AMD_VENDOR_ID_DEC: i32 = 1002;
const AMD_PCI_VENDOR_ID: u32 = 0x1002;
const ADL_DL_FANCTRL_SPEED_TYPE_PERCENT: c_int = 1;
const ADL_DL_FANCTRL_SPEED_TYPE_RPM: c_int = 2;

// ADLSensorType indices from AMD `adl_defines.h`
const PMLOG_CLK_GFXCLK: usize = 1;
const PMLOG_CLK_MEMCLK: usize = 2;
const PMLOG_TEMPERATURE_EDGE: usize = 8;
const PMLOG_TEMPERATURE_MEM: usize = 9;
const PMLOG_FAN_RPM: usize = 14;
const PMLOG_FAN_PERCENTAGE: usize = 15;
const PMLOG_INFO_ACTIVITY_GFX: usize = 19;
const PMLOG_ASIC_POWER: usize = 23;
const PMLOG_TEMPERATURE_HOTSPOT: usize = 27;
const PMLOG_BOARD_POWER: usize = 73;

type AdlContextHandle = *mut c_void;
type AdlMallocCallback = unsafe extern "C" fn(size: c_int) -> *mut c_void;

type Adl2MainControlCreateFn = unsafe extern "C" fn(
    callback: AdlMallocCallback,
    i_enum_connected_adapters: c_int,
    context: *mut AdlContextHandle,
) -> c_int;
type Adl2MainControlDestroyFn = unsafe extern "C" fn(context: AdlContextHandle) -> c_int;
type Adl2AdapterNumberOfAdaptersGetFn =
    unsafe extern "C" fn(context: AdlContextHandle, num_adapters: *mut c_int) -> c_int;
type Adl2AdapterAdapterInfoGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    info: *mut AdlAdapterInfo,
    i_input_size: c_int,
) -> c_int;
type Adl2AdapterMemoryInfoGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    lp_memory_info: *mut AdlMemoryInfo,
) -> c_int;
type Adl2NewQueryPmLogDataGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    lp_data_output: *mut AdlPmLogDataOutput,
) -> c_int;
type Adl2OverdriveNTemperatureGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    i_temperature_type: c_int,
    i_temperature: *mut c_int,
) -> c_int;
type Adl2OverdriveNFanControlGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    lp_od_fan_control: *mut AdlOdnFanControl,
) -> c_int;
type Adl2OverdriveNPerformanceStatusGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    lp_od_performance_status: *mut AdlOdnPerformanceStatus,
) -> c_int;
type Adl2Overdrive6CurrentPowerGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    i_power_type: c_int,
    lp_current_value: *mut c_int,
) -> c_int;
type Adl2Overdrive5TemperatureGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    i_thermal_controller_index: c_int,
    lp_temperature: *mut AdlTemperature,
) -> c_int;
type Adl2Overdrive5FanSpeedGetFn = unsafe extern "C" fn(
    context: AdlContextHandle,
    i_adapter_index: c_int,
    i_thermal_controller_index: c_int,
    lp_fan_speed_value: *mut AdlFanSpeedValue,
) -> c_int;

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlAdapterInfo {
    i_size: c_int,
    i_adapter_index: c_int,
    str_udid: [c_char; ADL_MAX_PATH],
    i_bus_number: c_int,
    i_device_number: c_int,
    i_function_number: c_int,
    i_vendor_id: c_int,
    str_adapter_name: [c_char; ADL_MAX_PATH],
    str_display_name: [c_char; ADL_MAX_PATH],
    i_present: c_int,
    i_exist: c_int,
    str_driver_path: [c_char; ADL_MAX_PATH],
    str_driver_path_ext: [c_char; ADL_MAX_PATH],
    str_pnp_string: [c_char; ADL_MAX_PATH],
    i_os_display_index: c_int,
}

impl Default for AdlAdapterInfo {
    fn default() -> Self {
        // SAFETY: `AdlAdapterInfo` is a plain C struct of integers and fixed char arrays.
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdlSingleSensorData {
    supported: c_int,
    value: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlPmLogDataOutput {
    size: c_int,
    sensors: [AdlSingleSensorData; 256],
}

impl Default for AdlPmLogDataOutput {
    fn default() -> Self {
        Self {
            size: size_of::<Self>() as c_int,
            sensors: [AdlSingleSensorData::default(); 256],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdlOdnFanControl {
    i_mode: c_int,
    i_fan_control_mode: c_int,
    i_current_fan_speed_mode: c_int,
    i_current_fan_speed: c_int,
    i_target_fan_speed: c_int,
    i_target_temperature: c_int,
    i_min_performance_clock: c_int,
    i_min_fan_limit: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct AdlMemoryInfo {
    i_memory_size: i64,
    str_memory_type: [c_char; ADL_MAX_PATH],
    i_memory_bandwidth: i64,
}

impl Default for AdlMemoryInfo {
    fn default() -> Self {
        Self {
            i_memory_size: 0,
            str_memory_type: [0; ADL_MAX_PATH],
            i_memory_bandwidth: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct AdlOdnPerformanceStatus {
    i_core_clock: c_int,
    i_memory_clock: c_int,
    i_dcef_clock: c_int,
    i_gfx_clock: c_int,
    i_uvd_clock: c_int,
    i_vce_clock: c_int,
    i_gpu_activity_percent: c_int,
    i_current_core_performance_level: c_int,
    i_current_memory_performance_level: c_int,
    i_current_dcef_performance_level: c_int,
    i_current_gfx_performance_level: c_int,
    i_uvd_performance_level: c_int,
    i_vce_performance_level: c_int,
    i_current_bus_speed: c_int,
    i_current_bus_lanes: c_int,
    i_maximum_bus_lanes: c_int,
    i_vddc: c_int,
    i_vddci: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlTemperature {
    i_size: c_int,
    i_temperature: c_int,
}

impl Default for AdlTemperature {
    fn default() -> Self {
        Self {
            i_size: size_of::<Self>() as c_int,
            i_temperature: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AdlFanSpeedValue {
    i_size: c_int,
    i_speed_type: c_int,
    i_fan_speed: c_int,
    i_flags: c_int,
}

impl Default for AdlFanSpeedValue {
    fn default() -> Self {
        Self {
            i_size: size_of::<Self>() as c_int,
            i_speed_type: ADL_DL_FANCTRL_SPEED_TYPE_RPM,
            i_fan_speed: 0,
            i_flags: 0,
        }
    }
}

static ACTIVE_SESSIONS: AtomicUsize = AtomicUsize::new(0);
// AMD ADL2 does not pass a matching free callback to the client; allocations made via `adl_malloc`
// are released once all sessions close. Verified on Radeon RX 570: 1,000 telemetry polls and 20
// consecutive `refresh_adapters()` rescans produce 0 additional allocations.
static ADL_ALLOCS: Mutex<Vec<(usize, Layout)>> = Mutex::new(Vec::new());
// AMD ADL2 is not guaranteed thread-safe across concurrent calls; serialize all ADL2 API access.
static ADL_LOCK: Mutex<()> = Mutex::new(());

/// Returns the number of tracked `adl_malloc` allocations currently pending deallocation.
#[cfg(test)]
pub(crate) fn pending_adl_allocations() -> usize {
    ADL_ALLOCS.lock().unwrap_or_else(|e| e.into_inner()).len()
}

unsafe extern "C" fn adl_malloc(size: c_int) -> *mut c_void {
    if size <= 0 {
        return core::ptr::null_mut();
    }
    let Ok(layout) = Layout::from_size_align(size as usize, 16) else {
        return core::ptr::null_mut();
    };
    // SAFETY: `layout` has non-zero size and power-of-two alignment 16.
    let ptr = unsafe { alloc_zeroed(layout) };
    if !ptr.is_null() {
        ADL_ALLOCS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((ptr as usize, layout));
    }
    ptr.cast()
}

fn free_adl_allocs_if_idle() {
    if ACTIVE_SESSIONS.load(Ordering::SeqCst) == 0 {
        let mut guard = ADL_ALLOCS.lock().unwrap_or_else(|e| e.into_inner());
        for (addr, layout) in guard.drain(..) {
            // SAFETY: Every `(addr, layout)` was allocated by `adl_malloc` with `alloc_zeroed(layout)`
            // and is freed only after all `AdlSession` contexts have been destroyed.
            unsafe { dealloc(addr as *mut u8, layout) };
        }
    }
}

#[derive(Clone, Copy)]
struct AdlTelemetryFns {
    pmlog_fn: Option<Adl2NewQueryPmLogDataGetFn>,
    odn_temp_fn: Option<Adl2OverdriveNTemperatureGetFn>,
    odn_fan_fn: Option<Adl2OverdriveNFanControlGetFn>,
    odn_perf_fn: Option<Adl2OverdriveNPerformanceStatusGetFn>,
    od6_power_fn: Option<Adl2Overdrive6CurrentPowerGetFn>,
    od5_temp_fn: Option<Adl2Overdrive5TemperatureGetFn>,
    od5_fan_fn: Option<Adl2Overdrive5FanSpeedGetFn>,
}

struct CachedAdlAdapter {
    adapter_index: c_int,
    device_id: Option<u32>,
    name: String,
    pmlog_supported: Option<bool>,
    pmlog_failures: u8,
    od5_fan_percent_supported: Option<bool>,
    vram_type: Option<String>,
    vram_bandwidth_mbps: Option<u64>,
}

/// Manages an active `ADL2` context loaded safely from `System32\atiadlxx.dll`.
pub(crate) struct AdlSession {
    _dll: SafeDll,
    context: AdlContextHandle,
    destroy_fn: Adl2MainControlDestroyFn,
    num_adapters_fn: Adl2AdapterNumberOfAdaptersGetFn,
    adapter_info_fn: Adl2AdapterAdapterInfoGetFn,
    memory_info_fn: Option<Adl2AdapterMemoryInfoGetFn>,
    fns: AdlTelemetryFns,
    cached_adapters: Vec<CachedAdlAdapter>,
    last_adapter_scan: Option<Instant>,
}

// SAFETY: `AdlContextHandle` is accessed exclusively through `&mut self` inside `AdlSession`.
unsafe impl Send for AdlSession {}

impl AdlSession {
    pub(crate) fn open() -> Result<Self, ReadingStatus> {
        let dll = SafeDll::load_system32("atiadlxx.dll").map_err(|_| ReadingStatus::Unavailable)?;

        let Some(create_ptr) = dll.symbol(c"ADL2_Main_Control_Create") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing ADL2_Main_Control_Create".to_owned(),
            ));
        };
        let Some(destroy_ptr) = dll.symbol(c"ADL2_Main_Control_Destroy") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing ADL2_Main_Control_Destroy".to_owned(),
            ));
        };
        let Some(num_ptr) = dll.symbol(c"ADL2_Adapter_NumberOfAdapters_Get") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing ADL2_Adapter_NumberOfAdapters_Get".to_owned(),
            ));
        };
        let Some(info_ptr) = dll.symbol(c"ADL2_Adapter_AdapterInfo_Get") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing ADL2_Adapter_AdapterInfo_Get".to_owned(),
            ));
        };

        // SAFETY: Symbol pointer matches documented `ADL2_Main_Control_Create` C signature.
        let create_fn: Adl2MainControlCreateFn = unsafe { core::mem::transmute(create_ptr) };
        // SAFETY: Symbol pointer matches documented `ADL2_Main_Control_Destroy` C signature.
        let destroy_fn: Adl2MainControlDestroyFn = unsafe { core::mem::transmute(destroy_ptr) };
        // SAFETY: Symbol pointer matches documented `ADL2_Adapter_NumberOfAdapters_Get` C signature.
        let num_adapters_fn: Adl2AdapterNumberOfAdaptersGetFn =
            unsafe { core::mem::transmute(num_ptr) };
        // SAFETY: Symbol pointer matches documented `ADL2_Adapter_AdapterInfo_Get` C signature.
        let adapter_info_fn: Adl2AdapterAdapterInfoGetFn =
            unsafe { core::mem::transmute(info_ptr) };

        let _adl_guard = ADL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut context: AdlContextHandle = core::ptr::null_mut();
        ACTIVE_SESSIONS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: `adl_malloc` is a valid C allocator callback and `context` is an out-pointer.
        let status = unsafe { create_fn(adl_malloc, 1, &mut context) };
        if status != ADL_OK || context.is_null() {
            ACTIVE_SESSIONS.fetch_sub(1, Ordering::SeqCst);
            free_adl_allocs_if_idle();
            return Err(ReadingStatus::InitializationFailed(format!(
                "ADL2_Main_Control_Create returned {status}"
            )));
        }

        let memory_info_fn = dll.symbol(c"ADL2_Adapter_MemoryInfo_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_Adapter_MemoryInfo_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });
        let pmlog_fn = dll.symbol(c"ADL2_New_QueryPMLogData_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_New_QueryPMLogData_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });
        let odn_temp_fn = dll.symbol(c"ADL2_OverdriveN_Temperature_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_OverdriveN_Temperature_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });
        let odn_fan_fn = dll.symbol(c"ADL2_OverdriveN_FanControl_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_OverdriveN_FanControl_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });
        let odn_perf_fn = dll
            .symbol(c"ADL2_OverdriveN_PerformanceStatus_Get")
            .map(|p| {
                // SAFETY: Optional symbol `ADL2_OverdriveN_PerformanceStatus_Get` matches its documented ADL2 C signature.
                unsafe { core::mem::transmute(p) }
            });
        let od6_power_fn = dll.symbol(c"ADL2_Overdrive6_CurrentPower_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_Overdrive6_CurrentPower_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });
        let od5_temp_fn = dll.symbol(c"ADL2_Overdrive5_Temperature_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_Overdrive5_Temperature_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });
        let od5_fan_fn = dll.symbol(c"ADL2_Overdrive5_FanSpeed_Get").map(|p| {
            // SAFETY: Optional symbol `ADL2_Overdrive5_FanSpeed_Get` matches its documented ADL2 C signature.
            unsafe { core::mem::transmute(p) }
        });

        Ok(Self {
            _dll: dll,
            context,
            destroy_fn,
            num_adapters_fn,
            adapter_info_fn,
            memory_info_fn,
            fns: AdlTelemetryFns {
                pmlog_fn,
                odn_temp_fn,
                odn_fan_fn,
                odn_perf_fn,
                od6_power_fn,
                od5_temp_fn,
                od5_fan_fn,
            },
            cached_adapters: Vec::new(),
            last_adapter_scan: None,
        })
    }

    fn refresh_adapters(&mut self) -> Result<(), ReadingStatus> {
        let mut count: c_int = 0;
        // SAFETY: `self.context` is a valid initialized ADL2 context.
        let status = unsafe { (self.num_adapters_fn)(self.context, &mut count) };
        if status != ADL_OK {
            return Err(ReadingStatus::QueryFailed(format!(
                "ADL2_Adapter_NumberOfAdapters_Get returned {status}"
            )));
        }
        self.cached_adapters.clear();
        if count <= 0 {
            self.last_adapter_scan = Some(Instant::now());
            return Ok(());
        }
        const MAX_ADAPTERS: c_int = 256;
        let capped = (count as usize).min(MAX_ADAPTERS as usize);
        let total_bytes = capped
            .checked_mul(size_of::<AdlAdapterInfo>())
            .and_then(|b| c_int::try_from(b).ok())
            .ok_or_else(|| {
                ReadingStatus::QueryFailed("ADL adapter buffer size overflow".to_owned())
            })?;

        let mut infos = vec![AdlAdapterInfo::default(); capped];
        // SAFETY: `infos` has `capped` zero-initialized elements matching `total_bytes`.
        let info_status =
            unsafe { (self.adapter_info_fn)(self.context, infos.as_mut_ptr(), total_bytes) };
        if info_status != ADL_OK {
            return Err(ReadingStatus::QueryFailed(format!(
                "ADL2_Adapter_AdapterInfo_Get returned {info_status}"
            )));
        }

        let mut seen_bdf = HashSet::new();
        for info in &infos {
            if (info.i_vendor_id != ADL_AMD_VENDOR_ID_DEC
                && info.i_vendor_id != AMD_PCI_VENDOR_ID as i32)
                || info.i_exist == 0
            {
                continue;
            }
            // ADL enumerates one entry per display output on the same physical GPU; deduplicate by PCI BDF.
            let bdf = (
                info.i_bus_number,
                info.i_device_number,
                info.i_function_number,
            );
            if !seen_bdf.insert(bdf) {
                continue;
            }

            let name = c_buf_to_string(&info.str_adapter_name);
            let device_id = parse_pci_device_id(&c_buf_to_string(&info.str_pnp_string))
                .or_else(|| parse_pci_device_id(&c_buf_to_string(&info.str_udid)));

            let (vram_type, vram_bandwidth_mbps) = if let Some(mem_fn) = self.memory_info_fn {
                let mut mem = AdlMemoryInfo::default();
                // SAFETY: `self.context` is a valid ADL2 context and `mem` is zero-initialized.
                if unsafe { mem_fn(self.context, info.i_adapter_index, &mut mem) } == ADL_OK {
                    let kind = c_buf_to_string(&mem.str_memory_type);
                    let bw = (mem.i_memory_bandwidth > 0).then_some(mem.i_memory_bandwidth as u64);
                    ((!kind.is_empty()).then_some(kind), bw)
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };

            self.cached_adapters.push(CachedAdlAdapter {
                adapter_index: info.i_adapter_index,
                device_id,
                name,
                pmlog_supported: None,
                pmlog_failures: 0,
                od5_fan_percent_supported: None,
                vram_type,
                vram_bandwidth_mbps,
            });
        }
        self.last_adapter_scan = Some(Instant::now());
        Ok(())
    }

    pub(crate) fn invalidate_adapter_cache(&mut self) {
        self.last_adapter_scan = None;
        for adapter in &mut self.cached_adapters {
            adapter.pmlog_supported = None;
            adapter.pmlog_failures = 0;
        }
    }

    pub(crate) fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus> {
        let _adl_guard = ADL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let scan_due = self
            .last_adapter_scan
            .is_none_or(|t| t.elapsed() >= ADAPTER_SCAN_INTERVAL);
        if scan_due {
            self.refresh_adapters()?;
        }

        let fns = self.fns;
        let context = self.context;
        let mut results = Vec::with_capacity(self.cached_adapters.len());

        for adapter in &mut self.cached_adapters {
            let mut entry = VendorGpuTelemetry::empty(
                AMD_PCI_VENDOR_ID,
                adapter.device_id,
                adapter.name.clone(),
                DataSource::AmdAdl,
            );
            entry.vram_type = adapter.vram_type.clone();
            entry.vram_bandwidth_mbps = adapter.vram_bandwidth_mbps;
            populate_adapter_telemetry(
                &fns,
                context,
                adapter.adapter_index,
                &mut adapter.pmlog_supported,
                &mut adapter.pmlog_failures,
                &mut adapter.od5_fan_percent_supported,
                &mut entry,
            );
            results.push(entry);
        }

        Ok(results)
    }
}

fn populate_adapter_telemetry(
    fns: &AdlTelemetryFns,
    context: AdlContextHandle,
    idx: c_int,
    pmlog_supported: &mut Option<bool>,
    pmlog_failures: &mut u8,
    od5_fan_percent_supported: &mut Option<bool>,
    out: &mut VendorGpuTelemetry,
) {
    // 1. Try modern ADL2 PMLog first (RDNA, Vega, and newer Polaris driver builds).
    if *pmlog_supported != Some(false)
        && let Some(pmlog_fn) = fns.pmlog_fn
    {
        let mut data = AdlPmLogDataOutput::default();
        // SAFETY: `data.size` is initialized and `context` is valid.
        let res = unsafe { pmlog_fn(context, idx, &mut data) };
        if res == ADL_OK {
            *pmlog_supported = Some(true);
            *pmlog_failures = 0;
            if let Some(edge) = read_pmlog_sensor(&data, PMLOG_TEMPERATURE_EDGE) {
                out.temperature_celsius = Some(f64::from(edge));
                out.temperature_status = ReadingStatus::Ok;
            }
            if let Some(hotspot) = read_pmlog_sensor(&data, PMLOG_TEMPERATURE_HOTSPOT) {
                out.hotspot_temperature_celsius = Some(f64::from(hotspot));
                out.hotspot_temperature_status = ReadingStatus::Ok;
            }
            if let Some(mem_t) = read_pmlog_sensor(&data, PMLOG_TEMPERATURE_MEM) {
                out.memory_temperature_celsius = Some(f64::from(mem_t));
                out.memory_temperature_status = ReadingStatus::Ok;
            }
            if let Some(rpm) = read_pmlog_sensor(&data, PMLOG_FAN_RPM)
                && rpm >= 0
            {
                out.fan_speed_rpm = Some(rpm as u32);
                out.fan_speed_rpm_status = ReadingStatus::Ok;
            }
            if let Some(pct) = read_pmlog_sensor(&data, PMLOG_FAN_PERCENTAGE)
                && (0..=100).contains(&pct)
            {
                out.fan_speed_percent = Some(f64::from(pct));
                out.fan_speed_percent_status = ReadingStatus::Ok;
            }
            if let Some(gfx_clk) = read_pmlog_sensor(&data, PMLOG_CLK_GFXCLK)
                && gfx_clk > 0
            {
                out.core_clock_mhz = Some(gfx_clk as u32);
                out.core_clock_status = ReadingStatus::Ok;
            }
            if let Some(mem_clk) = read_pmlog_sensor(&data, PMLOG_CLK_MEMCLK)
                && mem_clk > 0
            {
                out.memory_clock_mhz = Some(mem_clk as u32);
                out.memory_clock_status = ReadingStatus::Ok;
            }
            if let Some(util) = read_pmlog_sensor(&data, PMLOG_INFO_ACTIVITY_GFX)
                && (0..=100).contains(&util)
            {
                out.utilization_percent = Some(f64::from(util));
            }
            if let Some(watts) = read_pmlog_sensor(&data, PMLOG_BOARD_POWER)
                .or_else(|| read_pmlog_sensor(&data, PMLOG_ASIC_POWER))
                && watts >= 0
            {
                out.power_watts = Some(f64::from(watts));
                out.power_status = ReadingStatus::Ok;
            }
        } else {
            *pmlog_failures = pmlog_failures.saturating_add(1);
            if res == ADL_ERR_NOT_SUPPORTED || *pmlog_failures >= 3 {
                *pmlog_supported = Some(false);
            }
        }
    }

    // 2. OverdriveN fallback (primary path for Polaris / RX 570).
    if out.temperature_celsius.is_none()
        && let Some(temp_fn) = fns.odn_temp_fn
    {
        let mut raw_mc: c_int = 0;
        // Temperature type 1 = GPU core/edge temperature in millidegrees Celsius.
        // SAFETY: `raw_mc` is a valid writable `c_int`.
        if unsafe { temp_fn(context, idx, 1, &mut raw_mc) } == ADL_OK
            && let Some(c) = millidegrees_to_celsius(raw_mc)
        {
            out.temperature_celsius = Some(c);
            out.temperature_status = ReadingStatus::Ok;
        }
    }

    if out.fan_speed_rpm.is_none()
        && let Some(fan_fn) = fns.odn_fan_fn
    {
        let mut fan = AdlOdnFanControl {
            i_current_fan_speed_mode: ADL_DL_FANCTRL_SPEED_TYPE_RPM,
            ..Default::default()
        };
        // SAFETY: `fan` is zero-initialized with valid `i_current_fan_speed_mode`.
        if unsafe { fan_fn(context, idx, &mut fan) } == ADL_OK {
            if fan.i_current_fan_speed_mode == ADL_DL_FANCTRL_SPEED_TYPE_RPM
                && fan.i_current_fan_speed >= 0
            {
                out.fan_speed_rpm = Some(fan.i_current_fan_speed as u32);
                out.fan_speed_rpm_status = ReadingStatus::Ok;
            } else if fan.i_current_fan_speed_mode == ADL_DL_FANCTRL_SPEED_TYPE_PERCENT
                && (0..=100).contains(&fan.i_current_fan_speed)
            {
                out.fan_speed_percent = Some(f64::from(fan.i_current_fan_speed));
                out.fan_speed_percent_status = ReadingStatus::Ok;
            }
        }
    }

    if (out.core_clock_mhz.is_none() || out.memory_clock_mhz.is_none())
        && let Some(perf_fn) = fns.odn_perf_fn
    {
        let mut perf = AdlOdnPerformanceStatus::default();
        // SAFETY: `AdlOdnPerformanceStatus` matches AMD's 72-byte `ADLODNPerformanceStatus`.
        if unsafe { perf_fn(context, idx, &mut perf) } == ADL_OK {
            if out.core_clock_mhz.is_none() && perf.i_core_clock > 0 {
                out.core_clock_mhz = Some(od_clock_10khz_to_mhz(perf.i_core_clock));
                out.core_clock_status = ReadingStatus::Ok;
            }
            if out.memory_clock_mhz.is_none() && perf.i_memory_clock > 0 {
                out.memory_clock_mhz = Some(od_clock_10khz_to_mhz(perf.i_memory_clock));
                out.memory_clock_status = ReadingStatus::Ok;
            }
            if out.utilization_percent.is_none() && (0..=100).contains(&perf.i_gpu_activity_percent)
            {
                out.utilization_percent = Some(f64::from(perf.i_gpu_activity_percent));
            }
        }
    }

    if out.power_watts.is_none()
        && let Some(power_fn) = fns.od6_power_fn
    {
        let mut q8_watts: c_int = 0;
        // Power type 0 = total GPU power in Q8.8 fixed point (1/256 W).
        // SAFETY: `q8_watts` is a valid writable `c_int`.
        if unsafe { power_fn(context, idx, 0, &mut q8_watts) } == ADL_OK && q8_watts >= 0 {
            out.power_watts = Some(q8_to_watts(q8_watts));
            out.power_status = ReadingStatus::Ok;
        }
    }

    // 3. Overdrive5 legacy fallback for pre-OverdriveN hardware.
    if out.temperature_celsius.is_none()
        && let Some(temp5_fn) = fns.od5_temp_fn
    {
        let mut temp = AdlTemperature::default();
        // SAFETY: `temp.i_size` is initialized.
        if unsafe { temp5_fn(context, idx, 0, &mut temp) } == ADL_OK
            && let Some(c) = millidegrees_to_celsius(temp.i_temperature)
        {
            out.temperature_celsius = Some(c);
            out.temperature_status = ReadingStatus::Ok;
        }
    }

    if out.fan_speed_rpm.is_none()
        && let Some(fan5_fn) = fns.od5_fan_fn
    {
        let mut fan = AdlFanSpeedValue::default();
        // SAFETY: `fan.i_size` is initialized.
        if unsafe { fan5_fn(context, idx, 0, &mut fan) } == ADL_OK && fan.i_fan_speed >= 0 {
            out.fan_speed_rpm = Some(fan.i_fan_speed as u32);
            out.fan_speed_rpm_status = ReadingStatus::Ok;
        }
    }

    if out.fan_speed_percent.is_none()
        && *od5_fan_percent_supported != Some(false)
        && let Some(fan5_fn) = fns.od5_fan_fn
    {
        let mut fan = AdlFanSpeedValue {
            i_speed_type: ADL_DL_FANCTRL_SPEED_TYPE_PERCENT,
            ..Default::default()
        };
        // SAFETY: `fan.i_size` is initialized.
        if unsafe { fan5_fn(context, idx, 0, &mut fan) } == ADL_OK
            && (0..=100).contains(&fan.i_fan_speed)
        {
            *od5_fan_percent_supported = Some(true);
            out.fan_speed_percent = Some(f64::from(fan.i_fan_speed));
            out.fan_speed_percent_status = ReadingStatus::Ok;
        } else {
            *od5_fan_percent_supported = Some(false);
        }
    }
}

impl Drop for AdlSession {
    fn drop(&mut self) {
        let _adl_guard = ADL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !self.context.is_null() {
            // SAFETY: `self.context` was created by `ADL2_Main_Control_Create` and is destroyed once.
            let _ = unsafe { (self.destroy_fn)(self.context) };
            self.context = core::ptr::null_mut();
            ACTIVE_SESSIONS.fetch_sub(1, Ordering::SeqCst);
            free_adl_allocs_if_idle();
        }
    }
}

fn read_pmlog_sensor(data: &AdlPmLogDataOutput, sensor_idx: usize) -> Option<c_int> {
    let entry = data.sensors.get(sensor_idx)?;
    (entry.supported != 0).then_some(entry.value)
}

/// Converts ADL millidegrees Celsius (e.g. `45000`) to `45.0` °C within valid thermal bounds.
pub(crate) fn millidegrees_to_celsius(raw_mc: c_int) -> Option<f64> {
    let c = f64::from(raw_mc) / 1000.0;
    (-50.0..=150.0).contains(&c).then_some(c)
}

/// Converts ADL Overdrive 10 kHz clock units (e.g. `124400`) to MHz (`1244`).
pub(crate) fn od_clock_10khz_to_mhz(raw_10khz: c_int) -> u32 {
    if raw_10khz <= 0 {
        0
    } else {
        (raw_10khz as u32) / 100
    }
}

/// Converts ADL Overdrive6 Q8.8 fixed-point power to Watts.
pub(crate) fn q8_to_watts(raw_q8: c_int) -> f64 {
    ((f64::from(raw_q8) / 256.0) * 100.0).round() / 100.0
}

fn c_buf_to_string(buf: &[c_char]) -> String {
    // SAFETY: `buf` is a fixed-size C char slice; `from_ptr` stops at NUL if present, else bound by `buf.len()`.
    if buf.contains(&0) {
        unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_owned()
    } else {
        let bytes: Vec<u8> = buf.iter().map(|&c| c as u8).collect();
        String::from_utf8_lossy(&bytes).trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adl_ffi_structs_match_expected_abi_layout() {
        assert_eq!(size_of::<AdlTemperature>(), 8);
        assert_eq!(align_of::<AdlTemperature>(), 4);
        assert_eq!(size_of::<AdlFanSpeedValue>(), 16);
        assert_eq!(align_of::<AdlFanSpeedValue>(), 4);
        assert_eq!(size_of::<AdlSingleSensorData>(), 8);
        assert_eq!(size_of::<AdlPmLogDataOutput>(), 4 + 256 * 8);
        assert_eq!(size_of::<AdlOdnFanControl>(), 32);
        assert_eq!(size_of::<AdlOdnPerformanceStatus>(), 72);
        assert_eq!(size_of::<AdlAdapterInfo>(), 36 + 6 * ADL_MAX_PATH);
        assert_eq!(core::mem::offset_of!(AdlAdapterInfo, i_vendor_id), 276);
        assert_eq!(
            core::mem::offset_of!(AdlAdapterInfo, i_os_display_index),
            1568
        );
    }

    static ADL_TEST_MUTEX: Mutex<()> = Mutex::new(());

    #[test]
    fn adl_1000_polls_same_session_has_no_allocation_growth() {
        let _test_guard = ADL_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut session) = AdlSession::open() else {
            return;
        };
        let pending_after_open = pending_adl_allocations();
        for _ in 0..1000 {
            let _ = session
                .read_adapters()
                .expect("ADL read_adapters should succeed");
        }
        assert_eq!(
            pending_adl_allocations(),
            pending_after_open,
            "adl_malloc should not accumulate allocations across 1000 polls on the same session"
        );
        drop(session);
        assert_eq!(
            pending_adl_allocations(),
            0,
            "all tracked adl_malloc allocations must be freed after session drop"
        );
    }

    #[test]
    fn adl_repeated_adapter_refresh_has_no_allocation_growth() {
        let _test_guard = ADL_TEST_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut session) = AdlSession::open() else {
            return;
        };
        let _ = session.read_adapters().expect("initial read_adapters");
        let pending_after_first = pending_adl_allocations();
        for _ in 0..20 {
            session.invalidate_adapter_cache();
            let _ = session
                .read_adapters()
                .expect("ADL read_adapters should succeed");
        }
        let pending_after_refreshes = pending_adl_allocations();
        assert_eq!(
            pending_after_refreshes, pending_after_first,
            "refresh_adapters grew ADL_ALLOCS from {pending_after_first} to {pending_after_refreshes}"
        );
        drop(session);
        assert_eq!(pending_adl_allocations(), 0);
    }
}
