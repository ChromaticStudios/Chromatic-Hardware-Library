//! Windows GPU provider: DXGI adapter enumeration + WDDM PDH GPU memory/engine counters.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND,
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,
    DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory1,
};
use windows::core::Interface;

use crate::error::ChlError;
use crate::providers::GpuProvider;
use crate::providers::windows::pdh::{PdhCounter, PdhQuery};
use crate::providers::windows::vendor::amd::AmdVendorProvider;
use crate::providers::windows::vendor::nvidia::NvidiaVendorProvider;
use crate::providers::windows::vendor::{VendorGpuBackend, match_vendor_telemetry_batch};
use crate::sensors::gpu as gpu_sensors;
use crate::types::{
    AdapterId, DataSource, GpuAdapterInfo, GpuEngineUtilization, GpuProcessMemory, GpuSnapshot,
    HardwareCategory, ReadingStatus, SensorReading, SensorUnit, SensorValue,
};

struct StaticAdapter {
    adapter3: Option<IDXGIAdapter3>,
    name: String,
    vendor_id: u32,
    device_id: u32,
    subsys_id: Option<u32>,
    revision: Option<u32>,
    luid: u64,
    is_software: bool,
    dedicated_vram_total_bytes: u64,
    shared_memory_total_bytes: u64,
}

/// Native Windows GPU monitoring provider using DXGI, WDDM PDH counters, and optional vendor DLLs.
pub struct WindowsGpuProvider {
    include_software_gpus: bool,
    adapters: Vec<StaticAdapter>,
    pdh: Option<PdhQuery>,
    dedicated_counter: Option<PdhCounter>,
    shared_counter: Option<PdhCounter>,
    enable_engine_pdh: bool,
    engine_pdh_initialized: bool,
    engine_pdh: Option<PdhQuery>,
    engine_counter: Option<PdhCounter>,
    engine_refresh_interval: Option<Duration>,
    last_engine_scan: Option<Instant>,
    cached_engines: Vec<Vec<(String, f64)>>,
    engine_rate_ready: bool,
    amd_backend: Option<Box<dyn VendorGpuBackend>>,
    nvidia_backend: Option<Box<dyn VendorGpuBackend>>,
    proc_pdh: Option<PdhQuery>,
    proc_vram_counter: Option<PdhCounter>,
}

// SAFETY: `IDXGIAdapter3` COM pointers in `StaticAdapter` are free-threaded / apartment-safe
// when accessed exclusively via `&mut self` inside `WindowsGpuProvider`.
unsafe impl Send for WindowsGpuProvider {}

impl WindowsGpuProvider {
    /// Enumerates DXGI adapters, registers WDDM PDH GPU counters, and initializes optional vendor backends.
    pub fn new(
        include_software_gpus: bool,
        enable_vendor_telemetry: bool,
        gpu_engine_refresh_interval: Option<Duration>,
        enable_gpu_engine_pdh: bool,
    ) -> Result<Self, ChlError> {
        let adapters = enumerate_dxgi_adapters(include_software_gpus)?;
        let adapter_count = adapters.len();

        let has_amd = adapters
            .iter()
            .any(|a| !a.is_software && a.vendor_id == 0x1002);
        let has_nvidia = adapters
            .iter()
            .any(|a| !a.is_software && a.vendor_id == 0x10DE);

        let ((pdh, dedicated_counter, shared_counter), amd_backend, nvidia_backend) =
            std::thread::scope(|s| {
                let vendor_handle = s.spawn(|| {
                    let amd_backend: Option<Box<dyn VendorGpuBackend>> = (enable_vendor_telemetry
                        && has_amd)
                        .then(|| Box::new(AmdVendorProvider::new()) as _);
                    let nvidia_backend: Option<Box<dyn VendorGpuBackend>> =
                        (enable_vendor_telemetry && has_nvidia)
                            .then(|| Box::new(NvidiaVendorProvider::new()) as _);
                    (amd_backend, nvidia_backend)
                });

                let pdh_tuple = match PdhQuery::open() {
                    Ok(mut q) => {
                        let ded = q
                            .add_english_counter(r"\GPU Adapter Memory(*)\Dedicated Usage")
                            .ok();
                        let shr = q
                            .add_english_counter(r"\GPU Adapter Memory(*)\Shared Usage")
                            .ok();
                        if ded.is_some() || shr.is_some() {
                            let _ = q.collect();
                            (Some(q), ded, shr)
                        } else {
                            (None, None, None)
                        }
                    }
                    Err(_) => (None, None, None),
                };

                let (amd_backend, nvidia_backend) = vendor_handle.join().unwrap_or((None, None));
                (pdh_tuple, amd_backend, nvidia_backend)
            });

        Ok(Self {
            include_software_gpus,
            adapters,
            pdh,
            dedicated_counter,
            shared_counter,
            enable_engine_pdh: enable_gpu_engine_pdh,
            engine_pdh_initialized: !enable_gpu_engine_pdh,
            engine_pdh: None,
            engine_counter: None,
            engine_refresh_interval: gpu_engine_refresh_interval,
            last_engine_scan: None,
            cached_engines: vec![Vec::new(); adapter_count],
            engine_rate_ready: false,
            amd_backend,
            nvidia_backend,
            proc_pdh: None,
            proc_vram_counter: None,
        })
    }

    fn ensure_engine_pdh_initialized(&mut self) {
        if self.engine_pdh_initialized || !self.enable_engine_pdh {
            return;
        }
        self.engine_pdh_initialized = true;
        if let Ok(mut q) = PdhQuery::open()
            && let Ok(eng) = q.add_english_counter(r"\GPU Engine(*)\Utilization Percentage")
        {
            let _ = q.collect();
            self.engine_pdh = Some(q);
            self.engine_counter = Some(eng);
        }
    }
}

impl GpuProvider for WindowsGpuProvider {
    fn clear_caches(&mut self) {
        self.last_engine_scan = None;
        self.engine_rate_ready = false;
        if let Some(amd) = self.amd_backend.as_mut() {
            amd.refresh();
        }
        if let Some(nv) = self.nvidia_backend.as_mut() {
            nv.refresh();
        }
        if let Ok(fresh) = enumerate_dxgi_adapters(self.include_software_gpus) {
            self.adapters = fresh;
            self.cached_engines = vec![Vec::new(); self.adapters.len()];
        } else {
            for list in &mut self.cached_engines {
                list.clear();
            }
        }
    }

    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        let adapter_count = self.adapters.len();
        let mut pdh_dedicated: Vec<Option<u64>> = vec![None; adapter_count];
        let mut pdh_shared: Vec<Option<u64>> = vec![None; adapter_count];

        if let Some(pdh) = self.pdh.as_mut()
            && pdh.collect().is_ok()
        {
            if let Some(counter) = self.dedicated_counter {
                let _ = pdh.for_each_double_array(counter, |instance_name, value| {
                    if value.is_finite()
                        && let Some(idx) = parse_pdh_luid(instance_name)
                            .and_then(|luid| adapter_index_by_luid(&self.adapters, luid))
                    {
                        let slot = &mut pdh_dedicated[idx];
                        *slot = Some(slot.unwrap_or(0).saturating_add(value.max(0.0) as u64));
                    }
                });
            }

            if let Some(counter) = self.shared_counter {
                let _ = pdh.for_each_double_array(counter, |instance_name, value| {
                    if value.is_finite()
                        && let Some(idx) = parse_pdh_luid(instance_name)
                            .and_then(|luid| adapter_index_by_luid(&self.adapters, luid))
                    {
                        let slot = &mut pdh_shared[idx];
                        *slot = Some(slot.unwrap_or(0).saturating_add(value.max(0.0) as u64));
                    }
                });
            }
        }

        let engine_scan_due = match (self.engine_refresh_interval, self.last_engine_scan) {
            (None, _) | (_, None) => true,
            (Some(interval), Some(last)) => last.elapsed() >= interval,
        };
        if engine_scan_due && self.enable_engine_pdh {
            self.ensure_engine_pdh_initialized();
        }
        if engine_scan_due
            && let (Some(eng_pdh), Some(counter)) = (self.engine_pdh.as_mut(), self.engine_counter)
        {
            if eng_pdh.collect().is_ok() {
                if eng_pdh.samples_collected() >= 2 {
                    self.last_engine_scan = Some(Instant::now());
                    for list in &mut self.cached_engines {
                        list.clear();
                    }
                    let adapters = &self.adapters;
                    let cached = &mut self.cached_engines;
                    let read_res =
                        eng_pdh.for_each_double_array(counter, |instance_name, value| {
                            if value.is_finite()
                                && let Some((luid, eng_type)) =
                                    parse_pdh_gpu_engine_str(instance_name)
                                && let Some(idx) = adapter_index_by_luid(adapters, luid)
                            {
                                accumulate_gpu_engine(&mut cached[idx], eng_type, value.max(0.0));
                            }
                        });
                    if read_res.is_ok() {
                        self.engine_rate_ready = true;
                    } else {
                        for list in &mut self.cached_engines {
                            list.clear();
                        }
                        self.engine_rate_ready = false;
                    }
                }
            } else {
                self.last_engine_scan = Some(Instant::now());
                for list in &mut self.cached_engines {
                    list.clear();
                }
                self.engine_rate_ready = false;
            }
        }
        let engine_rate_ready = self.engine_rate_ready;

        let mut vendor_entries = Vec::new();
        let mut amd_backend_status = ReadingStatus::Unavailable;
        if let Some(amd) = self.amd_backend.as_mut() {
            match amd.read_adapters() {
                Ok(list) => {
                    amd_backend_status = ReadingStatus::Ok;
                    vendor_entries.extend(list);
                }
                Err(st) => amd_backend_status = st,
            }
        }
        let mut nvidia_backend_status = ReadingStatus::Unavailable;
        if let Some(nv) = self.nvidia_backend.as_mut() {
            match nv.read_adapters() {
                Ok(list) => {
                    nvidia_backend_status = ReadingStatus::Ok;
                    vendor_entries.extend(list);
                }
                Err(st) => nvidia_backend_status = st,
            }
        }

        // Match adapters with active WDDM PDH presence first so virtual display clones do not steal
        // physical hardware telemetry; skip ambiguous identical physical `(vendor_id, device_id)` pairs.
        let pdh_flags: Vec<bool> = (0..adapter_count)
            .map(|idx| {
                pdh_dedicated[idx].is_some()
                    || pdh_shared[idx].is_some()
                    || !self.cached_engines[idx].is_empty()
            })
            .collect();
        let adapter_keys: Vec<(u32, u32, &str, bool, bool)> = self
            .adapters
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                (
                    item.vendor_id,
                    item.device_id,
                    item.name.as_str(),
                    item.is_software,
                    pdh_flags[idx],
                )
            })
            .collect();
        let mut matched_vendor = match_vendor_telemetry_batch(&adapter_keys, &mut vendor_entries);

        let mut adapter_infos = Vec::with_capacity(self.adapters.len());
        let mut sensors = Vec::new();

        for (idx, item) in self.adapters.iter().enumerate() {
            let index = idx as u32;
            let vendor = matched_vendor[idx].take();
            let luid_in_pdh = pdh_flags[idx];

            // Global adapter memory across all processes comes exclusively from WDDM PDH.
            let dedicated_used = pdh_dedicated[idx];
            let shared_used = pdh_shared[idx];

            // Current-process memory comes from DXGI `IDXGIAdapter3::QueryVideoMemoryInfo`.
            let (process_dedicated_used, process_shared_used) =
                query_dxgi_vram(item.adapter3.as_ref());

            let mut engines: Vec<GpuEngineUtilization> = self.cached_engines[idx]
                .iter()
                .map(|(engine_name, val)| GpuEngineUtilization {
                    engine_name: engine_name.clone(),
                    utilization_percent: val.clamp(0.0, 100.0),
                })
                .collect();
            engines.sort_by(|a, b| a.engine_name.cmp(&b.engine_name));

            let pdh_utilization = if !engines.is_empty() {
                engines
                    .iter()
                    .map(|e| e.utilization_percent)
                    .reduce(f64::max)
            } else if engine_rate_ready && luid_in_pdh {
                // Rate counter was ready and WDDM PDH tracks this LUID with 0 active engine samples.
                Some(0.0)
            } else {
                None
            };

            // Never overwrite valid Phase 1 PDH global utilization with vendor metrics.
            let (utilization_percent, util_source) = match pdh_utilization {
                Some(v) => (Some(v), DataSource::Pdh),
                None => match vendor.as_ref().and_then(|v| v.utilization_percent) {
                    Some(v) => (
                        Some(v),
                        vendor.as_ref().map_or(DataSource::Unknown, |x| x.source),
                    ),
                    None => (None, DataSource::Pdh),
                },
            };

            match utilization_percent {
                Some(pct) => sensors.push(SensorReading::ok(
                    gpu_sensors::utilization_id(index),
                    format!("GPU {index} ({}) Utilization", item.name),
                    HardwareCategory::Gpu,
                    SensorValue::Float(pct),
                    SensorUnit::Percent,
                    util_source,
                )),
                None => sensors.push(SensorReading::unavailable(
                    gpu_sensors::utilization_id(index),
                    format!("GPU {index} ({}) Utilization", item.name),
                    HardwareCategory::Gpu,
                    SensorUnit::Percent,
                    util_source,
                )),
            }

            for eng in &engines {
                sensors.push(SensorReading::ok(
                    gpu_sensors::engine_utilization_id(index, &eng.engine_name),
                    format!("GPU {index} Engine {} Utilization", eng.engine_name),
                    HardwareCategory::Gpu,
                    SensorValue::Float(eng.utilization_percent),
                    SensorUnit::Percent,
                    DataSource::Pdh,
                ));
            }

            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::vram_total_id(index),
                format!("GPU {index} Dedicated VRAM Total"),
                (item.dedicated_vram_total_bytes > 0).then_some(item.dedicated_vram_total_bytes),
                DataSource::Dxgi,
            ));
            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::vram_used_id(index),
                format!("GPU {index} Dedicated VRAM Used (Global)"),
                dedicated_used,
                DataSource::Pdh,
            ));
            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::shared_total_id(index),
                format!("GPU {index} Shared Memory Total"),
                (item.shared_memory_total_bytes > 0).then_some(item.shared_memory_total_bytes),
                DataSource::Dxgi,
            ));
            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::shared_used_id(index),
                format!("GPU {index} Shared Memory Used (Global)"),
                shared_used,
                DataSource::Pdh,
            ));
            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::process_vram_used_id(index),
                format!("GPU {index} Current-Process Dedicated VRAM Used"),
                process_dedicated_used,
                DataSource::Dxgi,
            ));
            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::process_shared_used_id(index),
                format!("GPU {index} Current-Process Shared Memory Used"),
                process_shared_used,
                DataSource::Dxgi,
            ));

            let default_vendor_source = match item.vendor_id {
                0x1002 => DataSource::AmdAdl,
                0x10DE => DataSource::NvidiaNvml,
                _ => DataSource::Dxgi,
            };
            let fallback_status = match item.vendor_id {
                0x1002 if !amd_backend_status.is_ok() => amd_backend_status.clone(),
                0x10DE if !nvidia_backend_status.is_ok() => nvidia_backend_status.clone(),
                _ => ReadingStatus::Unsupported,
            };

            let v_src = vendor.as_ref().map_or(default_vendor_source, |v| v.source);

            let (
                temperature_celsius,
                hotspot_temperature_celsius,
                memory_temperature_celsius,
                fan_speed_rpm,
                fan_speed_percent,
                core_clock_mhz,
                memory_clock_mhz,
                power_watts,
            ) = if let Some(v) = &vendor {
                sensors.push(vendor_float_sensor(
                    gpu_sensors::temperature_id(index),
                    format!("GPU {index} Temperature"),
                    v.temperature_celsius,
                    &v.temperature_status,
                    SensorUnit::Celsius,
                    v_src,
                ));
                sensors.push(vendor_float_sensor(
                    gpu_sensors::hotspot_temperature_id(index),
                    format!("GPU {index} Hotspot Temperature"),
                    v.hotspot_temperature_celsius,
                    &v.hotspot_temperature_status,
                    SensorUnit::Celsius,
                    v_src,
                ));
                sensors.push(vendor_float_sensor(
                    gpu_sensors::memory_temperature_id(index),
                    format!("GPU {index} Memory Temperature"),
                    v.memory_temperature_celsius,
                    &v.memory_temperature_status,
                    SensorUnit::Celsius,
                    v_src,
                ));
                sensors.push(vendor_u32_sensor(
                    gpu_sensors::fan_rpm_id(index),
                    format!("GPU {index} Fan Speed"),
                    v.fan_speed_rpm,
                    &v.fan_speed_rpm_status,
                    SensorUnit::Rpm,
                    v_src,
                ));
                sensors.push(vendor_float_sensor(
                    gpu_sensors::fan_percent_id(index),
                    format!("GPU {index} Fan Duty"),
                    v.fan_speed_percent,
                    &v.fan_speed_percent_status,
                    SensorUnit::Percent,
                    v_src,
                ));
                sensors.push(vendor_u32_sensor(
                    gpu_sensors::core_clock_id(index),
                    format!("GPU {index} Core Clock"),
                    v.core_clock_mhz,
                    &v.core_clock_status,
                    SensorUnit::Megahertz,
                    v_src,
                ));
                sensors.push(vendor_u32_sensor(
                    gpu_sensors::memory_clock_id(index),
                    format!("GPU {index} Memory Clock"),
                    v.memory_clock_mhz,
                    &v.memory_clock_status,
                    SensorUnit::Megahertz,
                    v_src,
                ));
                sensors.push(vendor_float_sensor(
                    gpu_sensors::power_id(index),
                    format!("GPU {index} Power Draw"),
                    v.power_watts,
                    &v.power_status,
                    SensorUnit::Watts,
                    v_src,
                ));

                (
                    v.temperature_celsius,
                    v.hotspot_temperature_celsius,
                    v.memory_temperature_celsius,
                    v.fan_speed_rpm,
                    v.fan_speed_percent,
                    v.core_clock_mhz,
                    v.memory_clock_mhz,
                    v.power_watts,
                )
            } else {
                for (id, label, unit) in [
                    (
                        gpu_sensors::temperature_id(index),
                        format!("GPU {index} Temperature"),
                        SensorUnit::Celsius,
                    ),
                    (
                        gpu_sensors::hotspot_temperature_id(index),
                        format!("GPU {index} Hotspot Temperature"),
                        SensorUnit::Celsius,
                    ),
                    (
                        gpu_sensors::memory_temperature_id(index),
                        format!("GPU {index} Memory Temperature"),
                        SensorUnit::Celsius,
                    ),
                    (
                        gpu_sensors::fan_rpm_id(index),
                        format!("GPU {index} Fan Speed"),
                        SensorUnit::Rpm,
                    ),
                    (
                        gpu_sensors::fan_percent_id(index),
                        format!("GPU {index} Fan Duty"),
                        SensorUnit::Percent,
                    ),
                    (
                        gpu_sensors::core_clock_id(index),
                        format!("GPU {index} Core Clock"),
                        SensorUnit::Megahertz,
                    ),
                    (
                        gpu_sensors::memory_clock_id(index),
                        format!("GPU {index} Memory Clock"),
                        SensorUnit::Megahertz,
                    ),
                    (
                        gpu_sensors::power_id(index),
                        format!("GPU {index} Power Draw"),
                        SensorUnit::Watts,
                    ),
                ] {
                    sensors.push(vendor_float_sensor(
                        id,
                        label,
                        None,
                        &fallback_status,
                        unit,
                        v_src,
                    ));
                }
                (None, None, None, None, None, None, None, None)
            };

            adapter_infos.push(GpuAdapterInfo {
                index,
                name: item.name.clone(),
                vendor_id: (item.vendor_id != 0).then_some(item.vendor_id),
                device_id: (item.device_id != 0).then_some(item.device_id),
                id: AdapterId::WindowsLuid(item.luid),
                is_software: item.is_software,
                dedicated_vram_total_bytes: (item.dedicated_vram_total_bytes > 0)
                    .then_some(item.dedicated_vram_total_bytes),
                dedicated_vram_used_bytes: dedicated_used,
                shared_memory_total_bytes: (item.shared_memory_total_bytes > 0)
                    .then_some(item.shared_memory_total_bytes),
                shared_memory_used_bytes: shared_used,
                process_dedicated_vram_used_bytes: process_dedicated_used,
                process_shared_memory_used_bytes: process_shared_used,
                utilization_percent,
                engines,
                temperature_celsius,
                hotspot_temperature_celsius,
                memory_temperature_celsius,
                fan_speed_rpm,
                fan_speed_percent,
                core_clock_mhz,
                memory_clock_mhz,
                power_watts,
                subsys_id: item.subsys_id,
                revision: item.revision,
                vram_type: vendor.as_ref().and_then(|v| v.vram_type.clone()),
                vram_bandwidth_mbps: vendor.as_ref().and_then(|v| v.vram_bandwidth_mbps),
                throttle_reasons: vendor
                    .as_ref()
                    .map_or_else(Vec::new, |v| v.throttle_reasons.clone()),
            });
        }

        Ok(GpuSnapshot {
            adapters: adapter_infos,
            sensors,
        })
    }

    fn read_gpu_processes(&mut self) -> Result<Vec<GpuProcessMemory>, ChlError> {
        if self.proc_pdh.is_none() {
            let mut q = PdhQuery::open().map_err(|e| ChlError::ProviderFailed {
                provider: "gpu",
                message: format!("PDH open failed for GPU process memory: {e}"),
            })?;
            let c = q
                .add_english_counter(r"\GPU Process Memory(*)\Dedicated Usage")
                .map_err(|e| ChlError::ProviderFailed {
                    provider: "gpu",
                    message: format!("PDH counter failed for GPU process memory: {e}"),
                })?;
            self.proc_pdh = Some(q);
            self.proc_vram_counter = Some(c);
        }

        let (Some(pdh), Some(counter)) = (self.proc_pdh.as_mut(), self.proc_vram_counter) else {
            return Ok(Vec::new());
        };
        if let Err(e) = pdh.collect() {
            return Err(ChlError::ProviderFailed {
                provider: "gpu",
                message: format!("PDH collect failed for GPU process memory: {e}"),
            });
        }
        let mut by_key: HashMap<(u32, u64), u64> = HashMap::new();
        pdh.for_each_double_array(counter, |instance_name, value| {
            if value.is_finite()
                && let (Some(pid), Some(luid)) =
                    (parse_pdh_pid(instance_name), parse_pdh_luid(instance_name))
            {
                let bytes = value.max(0.0) as u64;
                if bytes > 0 {
                    let slot = by_key.entry((pid, luid)).or_insert(0);
                    *slot = slot.saturating_add(bytes);
                }
            }
        })
        .map_err(|e| ChlError::ProviderFailed {
            provider: "gpu",
            message: format!("PDH read failed for GPU process memory: {e}"),
        })?;

        let mut list: Vec<GpuProcessMemory> = by_key
            .into_iter()
            .map(|((pid, luid), dedicated_vram_bytes)| GpuProcessMemory {
                pid,
                adapter_id: AdapterId::WindowsLuid(luid),
                dedicated_vram_bytes,
            })
            .collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.dedicated_vram_bytes));
        Ok(list)
    }
}

fn vendor_float_sensor(
    id: String,
    name: String,
    val: Option<f64>,
    status: &ReadingStatus,
    unit: SensorUnit,
    source: DataSource,
) -> SensorReading {
    match (val, status) {
        (Some(v), ReadingStatus::Ok) => SensorReading::ok(
            id,
            name,
            HardwareCategory::Gpu,
            SensorValue::Float(v),
            unit,
            source,
        ),
        (_, ReadingStatus::Unsupported) => {
            SensorReading::unsupported(id, name, HardwareCategory::Gpu, unit, source)
        }
        (_, ReadingStatus::AccessDenied) => {
            SensorReading::access_denied(id, name, HardwareCategory::Gpu, unit, source)
        }
        (_, ReadingStatus::HardwareNotSupported) => {
            SensorReading::hardware_not_supported(id, name, HardwareCategory::Gpu, unit, source)
        }
        (_, ReadingStatus::InitializationFailed(msg)) => SensorReading::initialization_failed(
            id,
            name,
            HardwareCategory::Gpu,
            unit,
            source,
            msg.clone(),
        ),
        (_, ReadingStatus::QueryFailed(msg)) => {
            SensorReading::query_failed(id, name, HardwareCategory::Gpu, unit, source, msg.clone())
        }
        _ => SensorReading::unavailable(id, name, HardwareCategory::Gpu, unit, source),
    }
}

fn vendor_u32_sensor(
    id: String,
    name: String,
    val: Option<u32>,
    status: &ReadingStatus,
    unit: SensorUnit,
    source: DataSource,
) -> SensorReading {
    match (val, status) {
        (Some(v), ReadingStatus::Ok) => SensorReading::ok(
            id,
            name,
            HardwareCategory::Gpu,
            SensorValue::Unsigned(u64::from(v)),
            unit,
            source,
        ),
        _ => vendor_float_sensor(id, name, None, status, unit, source),
    }
}

fn enumerate_dxgi_adapters(include_software: bool) -> Result<Vec<StaticAdapter>, ChlError> {
    // SAFETY: `CreateDXGIFactory1` creates a standard user-mode DXGI factory interface.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
        .map_err(|e| ChlError::InitializationFailed(format!("CreateDXGIFactory1 failed: {e}")))?;

    let mut adapters = Vec::new();
    let mut seen_luids = HashSet::new();
    let mut index = 0u32;

    loop {
        // SAFETY: `index` increments sequentially until `DXGI_ERROR_NOT_FOUND`.
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(_) => break,
        };
        index += 1;

        // SAFETY: `GetDesc1` returns static adapter metadata.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };

        let is_software = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0;
        if is_software && !include_software {
            continue;
        }

        let name = crate::providers::windows::utf16_z_to_string(&desc.Description);
        let luid =
            ((desc.AdapterLuid.HighPart as u32 as u64) << 32) | u64::from(desc.AdapterLuid.LowPart);
        if !seen_luids.insert(luid) {
            continue;
        }

        let adapter3 = adapter.cast::<IDXGIAdapter3>().ok();
        adapters.push(StaticAdapter {
            adapter3,
            name,
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            subsys_id: (desc.SubSysId != 0).then_some(desc.SubSysId),
            revision: Some(desc.Revision),
            luid,
            is_software,
            dedicated_vram_total_bytes: desc.DedicatedVideoMemory as u64,
            shared_memory_total_bytes: desc.SharedSystemMemory as u64,
        });
    }

    Ok(adapters)
}

fn query_dxgi_vram(adapter3: Option<&IDXGIAdapter3>) -> (Option<u64>, Option<u64>) {
    let Some(adapter3) = adapter3 else {
        return (None, None);
    };

    let mut local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: `local` is an initialized out-struct for node 0 local video memory.
    let local_ok =
        unsafe { adapter3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut local) }
            .is_ok();

    let mut non_local = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: `non_local` is an initialized out-struct for node 0 non-local shared memory.
    let non_local_ok = unsafe {
        adapter3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL, &mut non_local)
    }
    .is_ok();

    (
        local_ok.then_some(local.CurrentUsage),
        non_local_ok.then_some(non_local.CurrentUsage),
    )
}

fn find_ascii_ignore_case(haystack: &str, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// Extracts PID from a PDH GPU instance name such as `"pid_1234_luid_0x00000000_0x00010D4F_phys_0"`.
pub(crate) fn parse_pdh_pid(instance_name: &str) -> Option<u32> {
    let bytes = instance_name.as_bytes();
    if bytes.len() < 4 || !bytes[..4].eq_ignore_ascii_case(b"pid_") {
        return None;
    }
    let rest = &instance_name[4..];
    let pid_str = rest.split('_').next()?;
    pid_str.parse::<u32>().ok()
}

/// Extracts a packed LUID `u64` from a PDH GPU instance name such as
/// `"pid_1234_luid_0x00000000_0x00010D4F_phys_0_eng_0_engtype_3D"` or `"luid_0x00000000_0x00010D4F_phys_0"`.
pub(crate) fn parse_pdh_luid(instance_name: &str) -> Option<u64> {
    let marker = b"luid_0x";
    let start = find_ascii_ignore_case(instance_name, marker)?;
    let rest = &instance_name[start + marker.len()..];
    let (high_hex, after_high) = rest.split_once("_0x").or_else(|| rest.split_once("_0X"))?;
    let low_hex = after_high.split('_').next().unwrap_or(after_high);

    let high = u32::from_str_radix(high_hex, 16).ok()?;
    let low = u32::from_str_radix(low_hex, 16).ok()?;
    Some((u64::from(high) << 32) | u64::from(low))
}

fn parse_pdh_gpu_engine_str(instance_name: &str) -> Option<(u64, &str)> {
    let luid = parse_pdh_luid(instance_name)?;
    let marker = b"engtype_";
    let idx = find_ascii_ignore_case(instance_name, marker)?;
    let engine = instance_name[idx + marker.len()..].trim();
    Some((luid, if engine.is_empty() { "Other" } else { engine }))
}

/// Extracts `(luid, engine_type)` from a PDH `\GPU Engine(*)\Utilization Percentage` instance name.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn parse_pdh_gpu_engine_instance(instance_name: &str) -> Option<(u64, String)> {
    parse_pdh_gpu_engine_str(instance_name).map(|(luid, eng)| (luid, eng.to_owned()))
}

#[inline]
fn adapter_index_by_luid(adapters: &[StaticAdapter], luid: u64) -> Option<usize> {
    adapters.iter().position(|a| a.luid == luid)
}

pub(crate) fn accumulate_gpu_engine(engines: &mut Vec<(String, f64)>, eng_type: &str, value: f64) {
    if let Some((_, existing)) = engines.iter_mut().find(|(name, _)| name == eng_type) {
        *existing += value;
    } else {
        engines.push((eng_type.to_owned(), value));
    }
}
