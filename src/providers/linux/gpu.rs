//! Linux GPU provider using `/sys/class/drm/card*` and device `hwmon` nodes.

use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::config::{ThermalSamplingMode, average_exact2};
use crate::error::ChlError;
use crate::providers::GpuProvider;
use crate::providers::linux::parsers::parse_hwmon_millidegrees;
use crate::providers::linux::read_trimmed;
use crate::sensors::gpu as gpu_sensors;
use crate::types::{
    DataSource, GpuAdapterInfo, GpuSnapshot, HardwareCategory, SensorReading, SensorUnit,
    SensorValue,
};

/// Native Linux GPU telemetry provider via DRM sysfs (`/sys/class/drm/card*`).
pub struct LinuxGpuProvider {
    thermal_sampling: ThermalSamplingMode,
}

impl LinuxGpuProvider {
    /// Initializes the Linux GPU provider with default [`ThermalSamplingMode::Standard`].
    #[must_use]
    pub fn new() -> Self {
        Self::with_thermal_sampling(ThermalSamplingMode::Standard)
    }

    /// Initializes the Linux GPU provider with explicit [`ThermalSamplingMode`].
    #[must_use]
    pub fn with_thermal_sampling(thermal_sampling: ThermalSamplingMode) -> Self {
        Self { thermal_sampling }
    }
}

impl Default for LinuxGpuProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuProvider for LinuxGpuProvider {
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        let mut adapters = Vec::new();
        let mut sensors = Vec::new();

        let Ok(entries) = fs::read_dir("/sys/class/drm") else {
            return Ok(GpuSnapshot { adapters, sensors });
        };

        let mut card_dirs: Vec<_> = entries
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
        card_dirs.sort();

        for (index, card_path) in card_dirs.into_iter().enumerate() {
            let idx = index as u32;
            let dev_dir = card_path.join("device");
            let vendor_id = parse_hex_id(&dev_dir.join("vendor")).unwrap_or(0);
            let device_id = parse_hex_id(&dev_dir.join("device")).unwrap_or(0);
            let name = format!(
                "DRM {} (0x{:04X}:0x{:04X})",
                card_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("card"),
                vendor_id,
                device_id
            );

            let utilization_percent = read_trimmed(&dev_dir.join("gpu_busy_percent"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
            let vram_total = read_trimmed(&dev_dir.join("mem_info_vram_total"))
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let vram_used = read_trimmed(&dev_dir.join("mem_info_vram_used"))
                .and_then(|s| s.parse::<u64>().ok());

            let (mut temp_c, fan_rpm, power_w) = read_gpu_hwmon(&dev_dir.join("hwmon"));
            if self.thermal_sampling == ThermalSamplingMode::Exact2 && temp_c.is_some() {
                std::thread::sleep(Duration::from_millis(1));
                let (t2, _, _) = read_gpu_hwmon(&dev_dir.join("hwmon"));
                temp_c = average_exact2(temp_c, t2);
            }

            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::vram_total_id(idx),
                format!("{name} Dedicated VRAM Total"),
                Some(vram_total),
                DataSource::Drm,
            ));
            sensors.push(gpu_sensors::bytes_reading(
                gpu_sensors::vram_used_id(idx),
                format!("{name} Global Dedicated VRAM Used"),
                vram_used,
                DataSource::Drm,
            ));

            if let Some(util) = utilization_percent {
                sensors.push(SensorReading::ok(
                    gpu_sensors::utilization_id(idx),
                    format!("{name} Utilization"),
                    HardwareCategory::Gpu,
                    SensorValue::Float(util),
                    SensorUnit::Percent,
                    DataSource::Drm,
                ));
            } else {
                sensors.push(SensorReading::unavailable(
                    gpu_sensors::utilization_id(idx),
                    format!("{name} Utilization"),
                    HardwareCategory::Gpu,
                    SensorUnit::Percent,
                    DataSource::Drm,
                ));
            }

            if let Some(t) = temp_c {
                sensors.push(SensorReading::ok(
                    gpu_sensors::temperature_id(idx),
                    format!("{name} Temperature"),
                    HardwareCategory::Gpu,
                    SensorValue::Float(t),
                    SensorUnit::Celsius,
                    DataSource::Hwmon,
                ));
            }
            if let Some(rpm) = fan_rpm {
                sensors.push(SensorReading::ok(
                    gpu_sensors::fan_rpm_id(idx),
                    format!("{name} Fan Speed"),
                    HardwareCategory::Gpu,
                    SensorValue::Unsigned(u64::from(rpm)),
                    SensorUnit::Rpm,
                    DataSource::Hwmon,
                ));
            }
            if let Some(w) = power_w {
                sensors.push(SensorReading::ok(
                    gpu_sensors::power_id(idx),
                    format!("{name} Power"),
                    HardwareCategory::Gpu,
                    SensorValue::Float(w),
                    SensorUnit::Watts,
                    DataSource::Hwmon,
                ));
            }

            adapters.push(GpuAdapterInfo {
                index: idx,
                name,
                vendor_id,
                device_id,
                luid: u64::from(idx),
                is_software: is_virtual_pci_vendor(vendor_id),
                dedicated_vram_total_bytes: vram_total,
                dedicated_vram_used_bytes: vram_used,
                shared_memory_total_bytes: 0,
                shared_memory_used_bytes: None,
                process_dedicated_vram_used_bytes: None,
                process_shared_memory_used_bytes: None,
                utilization_percent,
                engines: Vec::new(),
                temperature_celsius: temp_c,
                hotspot_temperature_celsius: None,
                memory_temperature_celsius: None,
                fan_speed_rpm: fan_rpm,
                fan_speed_percent: None,
                core_clock_mhz: None,
                memory_clock_mhz: None,
                power_watts: power_w,
                subsys_id: None,
                revision: None,
                vram_type: None,
                vram_bandwidth_mbps: None,
            });
        }

        Ok(GpuSnapshot { adapters, sensors })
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

fn read_gpu_hwmon(hwmon_root: &Path) -> (Option<f64>, Option<u32>, Option<f64>) {
    let Ok(entries) = fs::read_dir(hwmon_root) else {
        return (None, None, None);
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let temp =
            read_trimmed(&dir.join("temp1_input")).and_then(|s| parse_hwmon_millidegrees(&s));
        let fan = read_trimmed(&dir.join("fan1_input")).and_then(|s| s.parse::<u32>().ok());
        let power = read_trimmed(&dir.join("power1_average"))
            .or_else(|| read_trimmed(&dir.join("power1_input")))
            .and_then(|s| s.parse::<u64>().ok())
            .map(|uw| (uw as f64) / 1_000_000.0);
        if temp.is_some() || fan.is_some() || power.is_some() {
            return (temp, fan, power);
        }
    }
    (None, None, None)
}
