//! Linux GPU provider using `/sys/class/drm/card*`, full `amdgpu`/`hwmon`, optional
//! `libnvidia-ml.so.1` NVML telemetry, and `/proc/<pid>/fdinfo/*` VRAM usage.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

use crate::error::ChlError;
use crate::providers::GpuProvider;
use crate::providers::linux::parsers::{natural_cmp, parse_hwmon_millidegrees};
use crate::providers::linux::read_trimmed;
use crate::sensors::gpu as gpu_sensors;
use crate::types::{
    AdapterId, DataSource, GpuAdapterInfo, GpuProcessMemory, GpuSnapshot, HardwareCategory,
    SensorReading, SensorUnit, SensorValue,
};

#[cfg(target_os = "linux")]
use crate::providers::linux::nvml::LinuxNvmlSession;

/// Parsed Linux GPU `hwmon` telemetry snapshot (`amdgpu` / `i915` / `xe`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GpuHwmonReading {
    pub temp_edge: Option<f64>,
    pub temp_hotspot: Option<f64>,
    pub temp_mem: Option<f64>,
    pub fan_rpm: Option<u32>,
    pub fan_percent: Option<f64>,
    pub power_w: Option<f64>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
}

#[cfg(target_os = "linux")]
const NVML_PROBE_RETRY_INTERVAL: Duration = Duration::from_secs(30);

/// Native Linux GPU telemetry provider via DRM sysfs, `hwmon`, and optional `libnvidia-ml.so.1`.
pub struct LinuxGpuProvider {
    #[cfg(target_os = "linux")]
    nvml: Option<LinuxNvmlSession>,
    #[cfg(target_os = "linux")]
    nvml_last_probe: Option<Instant>,
}

impl LinuxGpuProvider {
    /// Initializes the Linux GPU provider.
    #[must_use]
    pub fn new() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            nvml: None,
            #[cfg(target_os = "linux")]
            nvml_last_probe: None,
        }
    }
}

impl Default for LinuxGpuProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuProvider for LinuxGpuProvider {
    fn clear_caches(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.nvml = None;
            self.nvml_last_probe = None;
        }
    }

    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        let mut adapters = Vec::new();
        let mut sensors = Vec::new();

        let mut card_dirs: Vec<_> = fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some(rest) = name.strip_prefix("card")
                    && !rest.is_empty()
                    && rest.chars().all(|c| c.is_ascii_digit())
                {
                    Some(e.path())
                } else {
                    None
                }
            })
            .collect();
        card_dirs.sort_by(|a, b| {
            let na = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let nb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
            natural_cmp(na, nb)
        });

        #[cfg(target_os = "linux")]
        let has_nvidia_or_empty = card_dirs.is_empty()
            || card_dirs
                .iter()
                .any(|p| parse_hex_id(&p.join("device").join("vendor")) == Some(0x10DE));
        #[cfg(target_os = "linux")]
        let mut nvml_entries = {
            let probe_due = self.nvml.is_none()
                && self
                    .nvml_last_probe
                    .is_none_or(|t| t.elapsed() >= NVML_PROBE_RETRY_INTERVAL);
            if probe_due && has_nvidia_or_empty {
                self.nvml_last_probe = Some(Instant::now());
                self.nvml = LinuxNvmlSession::open();
            }
            self.nvml
                .as_mut()
                .map_or_else(Vec::new, |s| s.read_adapters())
        };

        for (index, card_path) in card_dirs.into_iter().enumerate() {
            let idx = index as u32;
            let dev_dir = card_path.join("device");
            let vendor_id = parse_hex_id(&dev_dir.join("vendor")).unwrap_or(0);
            let device_id = parse_hex_id(&dev_dir.join("device")).unwrap_or(0);
            let bdf_luid = fs::read_link(&dev_dir)
                .ok()
                .and_then(|p| parse_pci_bdf_luid(&p.to_string_lossy()));
            let id = bdf_luid.map_or(AdapterId::LocalIndex(idx), AdapterId::PciBdf);

            let mut name = format!(
                "DRM {} (0x{:04X}:0x{:04X})",
                card_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("card"),
                vendor_id,
                device_id
            );

            let mut utilization_percent = read_trimmed(&dev_dir.join("gpu_busy_percent"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
            let mut vram_total = read_trimmed(&dev_dir.join("mem_info_vram_total"))
                .and_then(|s| s.parse::<u64>().ok());
            let mut vram_used = read_trimmed(&dev_dir.join("mem_info_vram_used"))
                .and_then(|s| s.parse::<u64>().ok());

            let hw = read_gpu_hwmon(&dev_dir.join("hwmon"));
            let mut temp_c = hw.temp_edge;
            let temp_hotspot = hw.temp_hotspot;
            let temp_mem = hw.temp_mem;
            let fan_rpm = hw.fan_rpm;
            let mut fan_percent = hw.fan_percent;
            let mut power_w = hw.power_w;
            let mut core_clock_mhz = hw.core_clock_mhz;
            let mut mem_clock_mhz = hw.mem_clock_mhz;
            let mut primary_source = DataSource::Drm;
            let mut metric_source = DataSource::Hwmon;

            #[cfg(target_os = "linux")]
            if vendor_id == 0x10DE && !nvml_entries.is_empty() {
                let pos = bdf_luid
                    .and_then(|b| nvml_entries.iter().position(|n| n.bdf_luid == Some(b)))
                    .or_else(|| {
                        nvml_entries
                            .iter()
                            .position(|n| n.vendor_id == vendor_id && n.device_id == device_id)
                    });
                if let Some(i) = pos {
                    let nv = nvml_entries.remove(i);
                    name = nv.name;
                    primary_source = DataSource::NvidiaNvml;
                    metric_source = DataSource::NvidiaNvml;
                    if vram_total.is_none() {
                        vram_total = nv.vram_total_bytes;
                    }
                    if vram_used.is_none() {
                        vram_used = nv.vram_used_bytes;
                    }
                    if utilization_percent.is_none() {
                        utilization_percent = nv.utilization_percent;
                    }
                    if temp_c.is_none() {
                        temp_c = nv.temperature_celsius;
                    }
                    if fan_percent.is_none() {
                        fan_percent = nv.fan_speed_percent;
                    }
                    if power_w.is_none() {
                        power_w = nv.power_watts;
                    }
                    if core_clock_mhz.is_none() {
                        core_clock_mhz = nv.core_clock_mhz;
                    }
                    if mem_clock_mhz.is_none() {
                        mem_clock_mhz = nv.memory_clock_mhz;
                    }
                }
            }

            push_gpu_sensors(
                &mut sensors,
                idx,
                &name,
                vram_total,
                vram_used,
                utilization_percent,
                temp_c,
                temp_hotspot,
                temp_mem,
                fan_rpm,
                fan_percent,
                core_clock_mhz,
                mem_clock_mhz,
                power_w,
                primary_source,
                metric_source,
            );

            adapters.push(GpuAdapterInfo {
                index: idx,
                name,
                vendor_id: (vendor_id != 0).then_some(vendor_id),
                device_id: (device_id != 0).then_some(device_id),
                id,
                is_software: is_virtual_pci_vendor(vendor_id),
                dedicated_vram_total_bytes: vram_total,
                dedicated_vram_used_bytes: vram_used,
                shared_memory_total_bytes: None,
                shared_memory_used_bytes: None,
                process_dedicated_vram_used_bytes: None,
                process_shared_memory_used_bytes: None,
                utilization_percent,
                engines: Vec::new(),
                temperature_celsius: temp_c,
                hotspot_temperature_celsius: temp_hotspot,
                memory_temperature_celsius: temp_mem,
                fan_speed_rpm: fan_rpm,
                fan_speed_percent: fan_percent,
                core_clock_mhz,
                memory_clock_mhz: mem_clock_mhz,
                power_watts: power_w,
                subsys_id: None,
                revision: None,
                vram_type: None,
                vram_bandwidth_mbps: None,
                throttle_reasons: Vec::new(),
            });
        }

        #[cfg(target_os = "linux")]
        for nv in nvml_entries {
            let idx = adapters.len() as u32;
            let id = nv
                .bdf_luid
                .map_or(AdapterId::LocalIndex(idx), AdapterId::PciBdf);
            push_gpu_sensors(
                &mut sensors,
                idx,
                &nv.name,
                nv.vram_total_bytes,
                nv.vram_used_bytes,
                nv.utilization_percent,
                nv.temperature_celsius,
                None,
                None,
                None,
                nv.fan_speed_percent,
                nv.core_clock_mhz,
                nv.memory_clock_mhz,
                nv.power_watts,
                DataSource::NvidiaNvml,
                DataSource::NvidiaNvml,
            );
            adapters.push(GpuAdapterInfo {
                index: idx,
                name: nv.name,
                vendor_id: (nv.vendor_id != 0).then_some(nv.vendor_id),
                device_id: (nv.device_id != 0).then_some(nv.device_id),
                id,
                is_software: false,
                dedicated_vram_total_bytes: nv.vram_total_bytes,
                dedicated_vram_used_bytes: nv.vram_used_bytes,
                shared_memory_total_bytes: None,
                shared_memory_used_bytes: None,
                process_dedicated_vram_used_bytes: None,
                process_shared_memory_used_bytes: None,
                utilization_percent: nv.utilization_percent,
                engines: Vec::new(),
                temperature_celsius: nv.temperature_celsius,
                hotspot_temperature_celsius: None,
                memory_temperature_celsius: None,
                fan_speed_rpm: None,
                fan_speed_percent: nv.fan_speed_percent,
                core_clock_mhz: nv.core_clock_mhz,
                memory_clock_mhz: nv.memory_clock_mhz,
                power_watts: nv.power_watts,
                subsys_id: None,
                revision: None,
                vram_type: None,
                vram_bandwidth_mbps: None,
                throttle_reasons: nv.throttle_reasons,
            });
        }

        Ok(GpuSnapshot { adapters, sensors })
    }

    fn read_gpu_processes(&mut self) -> Result<Vec<GpuProcessMemory>, ChlError> {
        let mut samples = Vec::new();
        let proc_entries = fs::read_dir("/proc").map_err(|e| ChlError::ProviderFailed {
            provider: "gpu",
            message: format!("failed to read /proc for GPU process VRAM: {e}"),
        })?;
        for proc_entry in proc_entries.flatten() {
            let pid_name = proc_entry.file_name();
            let Some(pid_str) = pid_name.to_str() else {
                continue;
            };
            let Ok(pid) = pid_str.parse::<u32>() else {
                continue;
            };
            let proc_dir = proc_entry.path();
            let Ok(fd_entries) = fs::read_dir(proc_dir.join("fd")) else {
                continue;
            };
            for fd in fd_entries.flatten() {
                let target = match fs::read_link(fd.path()) {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                if !target.starts_with("/dev/dri") {
                    continue;
                }
                let fdinfo_path = proc_dir.join("fdinfo").join(fd.file_name());
                if let Ok(content) = fs::read_to_string(fdinfo_path)
                    && let Some((luid, client_id, bytes)) = parse_drm_fdinfo_vram(&content)
                    && bytes > 0
                {
                    samples.push((pid, luid, client_id, bytes));
                }
            }
        }
        Ok(aggregate_drm_fdinfo_vram(samples))
    }
}

#[allow(clippy::too_many_arguments)]
fn push_gpu_sensors(
    sensors: &mut Vec<SensorReading>,
    idx: u32,
    name: &str,
    vram_total: Option<u64>,
    vram_used: Option<u64>,
    utilization_percent: Option<f64>,
    temp_c: Option<f64>,
    temp_hotspot: Option<f64>,
    temp_mem: Option<f64>,
    fan_rpm: Option<u32>,
    fan_percent: Option<f64>,
    core_clock_mhz: Option<u32>,
    mem_clock_mhz: Option<u32>,
    power_w: Option<f64>,
    primary_source: DataSource,
    metric_source: DataSource,
) {
    sensors.push(gpu_sensors::bytes_reading(
        gpu_sensors::vram_total_id(idx),
        format!("{name} Dedicated VRAM Total"),
        vram_total,
        primary_source,
    ));
    sensors.push(gpu_sensors::bytes_reading(
        gpu_sensors::vram_used_id(idx),
        format!("{name} Global Dedicated VRAM Used"),
        vram_used,
        primary_source,
    ));
    if let Some(util) = utilization_percent {
        sensors.push(SensorReading::ok(
            gpu_sensors::utilization_id(idx),
            format!("{name} Utilization"),
            HardwareCategory::Gpu,
            SensorValue::Float(util),
            SensorUnit::Percent,
            primary_source,
        ));
    } else {
        sensors.push(SensorReading::unavailable(
            gpu_sensors::utilization_id(idx),
            format!("{name} Utilization"),
            HardwareCategory::Gpu,
            SensorUnit::Percent,
            primary_source,
        ));
    }
    if let Some(t) = temp_c {
        sensors.push(SensorReading::ok(
            gpu_sensors::temperature_id(idx),
            format!("{name} Temperature"),
            HardwareCategory::Gpu,
            SensorValue::Float(t),
            SensorUnit::Celsius,
            metric_source,
        ));
    }
    if let Some(t) = temp_hotspot {
        sensors.push(SensorReading::ok(
            gpu_sensors::hotspot_temperature_id(idx),
            format!("{name} Hotspot Temperature"),
            HardwareCategory::Gpu,
            SensorValue::Float(t),
            SensorUnit::Celsius,
            metric_source,
        ));
    }
    if let Some(t) = temp_mem {
        sensors.push(SensorReading::ok(
            gpu_sensors::memory_temperature_id(idx),
            format!("{name} Memory Temperature"),
            HardwareCategory::Gpu,
            SensorValue::Float(t),
            SensorUnit::Celsius,
            metric_source,
        ));
    }
    if let Some(rpm) = fan_rpm {
        sensors.push(SensorReading::ok(
            gpu_sensors::fan_rpm_id(idx),
            format!("{name} Fan Speed"),
            HardwareCategory::Gpu,
            SensorValue::Unsigned(u64::from(rpm)),
            SensorUnit::Rpm,
            metric_source,
        ));
    }
    if let Some(pct) = fan_percent {
        sensors.push(SensorReading::ok(
            gpu_sensors::fan_percent_id(idx),
            format!("{name} Fan Duty"),
            HardwareCategory::Gpu,
            SensorValue::Float(pct),
            SensorUnit::Percent,
            metric_source,
        ));
    }
    if let Some(mhz) = core_clock_mhz {
        sensors.push(SensorReading::ok(
            gpu_sensors::core_clock_id(idx),
            format!("{name} Core Clock"),
            HardwareCategory::Gpu,
            SensorValue::Unsigned(u64::from(mhz)),
            SensorUnit::Megahertz,
            metric_source,
        ));
    }
    if let Some(mhz) = mem_clock_mhz {
        sensors.push(SensorReading::ok(
            gpu_sensors::memory_clock_id(idx),
            format!("{name} Memory Clock"),
            HardwareCategory::Gpu,
            SensorValue::Unsigned(u64::from(mhz)),
            SensorUnit::Megahertz,
            metric_source,
        ));
    }
    if let Some(w) = power_w {
        sensors.push(SensorReading::ok(
            gpu_sensors::power_id(idx),
            format!("{name} Power"),
            HardwareCategory::Gpu,
            SensorValue::Float(w),
            SensorUnit::Watts,
            metric_source,
        ));
    }
}

pub(crate) const fn is_virtual_pci_vendor(vendor_id: u32) -> bool {
    matches!(
        vendor_id,
        0x1414 | 0x1234 | 0x1AF4 | 0x15AD | 0x80EE | 0x1B36
    )
}

fn parse_hex_id(path: &Path) -> Option<u32> {
    let raw = read_trimmed(path)?;
    u32::from_str_radix(raw.trim_start_matches("0x"), 16).ok()
}

/// Parses a PCI BDF address like `0000:01:00.0` (or a symlink path ending in it) into a packed `u64`.
pub(crate) fn parse_pci_bdf_luid(text: &str) -> Option<u64> {
    let seg = text.trim().rsplit('/').next()?;
    let (domain_hex, rest) = seg.split_once(':')?;
    let (bus_hex, rest) = rest.split_once(':')?;
    let (dev_hex, func_hex) = rest.split_once('.')?;
    let domain = u64::from_str_radix(domain_hex, 16).ok()?;
    let bus = u64::from_str_radix(bus_hex, 16).ok()?;
    let dev = u64::from_str_radix(dev_hex, 16).ok()?;
    let func = u64::from_str_radix(func_hex, 16).ok()?;
    Some((domain << 32) | (bus << 16) | (dev << 8) | func)
}

/// Parses `drm-pdev`, optional `drm-client-id`, and `drm-memory-vram` from `/proc/<pid>/fdinfo/<fd>`.
pub(crate) fn parse_drm_fdinfo_vram(content: &str) -> Option<(u64, Option<u64>, u64)> {
    let mut luid = None;
    let mut client_id = None;
    let mut bytes = None;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("drm-pdev:") {
            luid = parse_pci_bdf_luid(rest);
        } else if let Some(rest) = line.strip_prefix("drm-client-id:") {
            client_id = rest.trim().parse::<u64>().ok();
        } else if let Some(rest) = line.strip_prefix("drm-memory-vram:") {
            let mut parts = rest.split_whitespace();
            let val = parts.next()?.parse::<u64>().ok()?;
            let mult = match parts.next() {
                Some("KiB") | Some("KB") | Some("kB") => 1024u64,
                Some("MiB") | Some("MB") => 1024 * 1024,
                Some("GiB") | Some("GB") => 1024 * 1024 * 1024,
                _ => 1,
            };
            bytes = Some(val.saturating_mul(mult));
        }
    }
    Some((luid?, client_id, bytes?))
}

/// Deduplicates DRM fdinfo VRAM samples by `(pid, luid, client_id)` (preventing 2x–4x double
/// counting across `dup()`ed FDs) before summing per `(pid, luid)` and sorting descending.
pub(crate) fn aggregate_drm_fdinfo_vram(
    samples: impl IntoIterator<Item = (u32, u64, Option<u64>, u64)>,
) -> Vec<GpuProcessMemory> {
    let mut by_client: HashMap<(u32, u64, u64), u64> = HashMap::new();
    let mut unkeyed: Vec<(u32, u64, u64)> = Vec::new();
    for (pid, luid, client_id, bytes) in samples {
        if bytes == 0 {
            continue;
        }
        if let Some(cid) = client_id {
            let slot = by_client.entry((pid, luid, cid)).or_insert(0);
            if bytes > *slot {
                *slot = bytes;
            }
        } else {
            unkeyed.push((pid, luid, bytes));
        }
    }

    let mut by_proc: HashMap<(u32, u64), u64> = HashMap::new();
    for ((pid, luid, _), bytes) in by_client {
        let slot = by_proc.entry((pid, luid)).or_insert(0);
        *slot = slot.saturating_add(bytes);
    }
    for (pid, luid, bytes) in unkeyed {
        let slot = by_proc.entry((pid, luid)).or_insert(0);
        *slot = slot.saturating_add(bytes);
    }

    let mut list: Vec<GpuProcessMemory> = by_proc
        .into_iter()
        .map(|((pid, luid), dedicated_vram_bytes)| GpuProcessMemory {
            pid,
            adapter_id: AdapterId::PciBdf(luid),
            dedicated_vram_bytes,
        })
        .collect();
    list.sort_by(|a, b| {
        b.dedicated_vram_bytes
            .cmp(&a.dedicated_vram_bytes)
            .then_with(|| a.pid.cmp(&b.pid))
    });
    list
}

/// Reads full `amdgpu` / DRM `hwmon` sensors from a device `hwmon` root directory.
pub(crate) fn read_gpu_hwmon(hwmon_root: &Path) -> GpuHwmonReading {
    let Ok(entries) = fs::read_dir(hwmon_root) else {
        return GpuHwmonReading::default();
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let temp_edge =
            read_trimmed(&dir.join("temp1_input")).and_then(|s| parse_hwmon_millidegrees(&s));
        let temp_hotspot =
            read_trimmed(&dir.join("temp2_input")).and_then(|s| parse_hwmon_millidegrees(&s));
        let temp_mem =
            read_trimmed(&dir.join("temp3_input")).and_then(|s| parse_hwmon_millidegrees(&s));
        let fan_rpm = read_trimmed(&dir.join("fan1_input")).and_then(|s| s.parse::<u32>().ok());
        let pwm_max = read_trimmed(&dir.join("pwm1_max"))
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|&m| m > 0.0)
            .unwrap_or(255.0);
        let fan_percent = read_trimmed(&dir.join("pwm1"))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|p| ((p / pwm_max) * 100.0).clamp(0.0, 100.0));
        let power_w = read_trimmed(&dir.join("power1_average"))
            .or_else(|| read_trimmed(&dir.join("power1_input")))
            .and_then(|s| s.parse::<u64>().ok())
            .map(|uw| (uw as f64) / 1_000_000.0);
        let core_clock_mhz = read_trimmed(&dir.join("freq1_input"))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&hz| hz > 0)
            .map(|hz| (hz / 1_000_000) as u32);
        let mem_clock_mhz = read_trimmed(&dir.join("freq2_input"))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&hz| hz > 0)
            .map(|hz| (hz / 1_000_000) as u32);

        let reading = GpuHwmonReading {
            temp_edge,
            temp_hotspot,
            temp_mem,
            fan_rpm,
            fan_percent,
            power_w,
            core_clock_mhz,
            mem_clock_mhz,
        };
        if reading != GpuHwmonReading::default() {
            return reading;
        }
    }
    GpuHwmonReading::default()
}
