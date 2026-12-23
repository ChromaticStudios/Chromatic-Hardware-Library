//! Linux thermal provider scanning `/sys/class/hwmon` and `/sys/class/thermal`.

use std::fs;

use crate::error::ChlError;
use crate::providers::ThermalProvider;
use crate::providers::linux::parsers::parse_hwmon_millidegrees;
use crate::providers::linux::read_trimmed;
use crate::types::{
    DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue, ThermalSnapshot,
};

/// Native Linux hwmon & thermal zone provider.
pub struct LinuxThermalProvider {
    enabled: bool,
}

impl LinuxThermalProvider {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }
}

impl ThermalProvider for LinuxThermalProvider {
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
        if !self.enabled {
            return Ok(ThermalSnapshot {
                sensors: vec![SensorReading::unavailable(
                    "thermal.linux.probe",
                    "Linux Thermal Probe",
                    HardwareCategory::Thermal,
                    SensorUnit::Celsius,
                    DataSource::Hwmon,
                )],
            });
        }

        let mut sensors = Vec::new();

        if let Ok(hwmon_entries) = fs::read_dir("/sys/class/hwmon") {
            let mut dirs: Vec<_> = hwmon_entries.flatten().map(|e| e.path()).collect();
            dirs.sort();
            for dir in dirs {
                let chip = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("hwmon")
                    .to_owned();
                let chip_name = read_trimmed(&dir.join("name")).unwrap_or_else(|| chip.clone());
                let mut temp_indices: Vec<u32> = fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name();
                        let s = name.to_str()?;
                        s.strip_prefix("temp")?
                            .strip_suffix("_input")?
                            .parse::<u32>()
                            .ok()
                    })
                    .collect();
                temp_indices.sort_unstable();
                for idx in temp_indices {
                    let input_path = dir.join(format!("temp{idx}_input"));
                    let Some(raw) = read_trimmed(&input_path) else {
                        continue;
                    };
                    let Some(celsius) = parse_hwmon_millidegrees(&raw) else {
                        continue;
                    };
                    let label = read_trimmed(&dir.join(format!("temp{idx}_label")))
                        .unwrap_or_else(|| format!("temp{idx}"));
                    sensors.push(SensorReading::ok(
                        format!("thermal.hwmon.{chip}.temp{idx}"),
                        format!("{chip_name} ({label})"),
                        HardwareCategory::Thermal,
                        SensorValue::Float(celsius),
                        SensorUnit::Celsius,
                        DataSource::Hwmon,
                    ));
                }
            }
        }

        if let Ok(tz_entries) = fs::read_dir("/sys/class/thermal") {
            let mut dirs: Vec<_> = tz_entries
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with("thermal_zone"))
                })
                .map(|e| e.path())
                .collect();
            dirs.sort();
            for dir in dirs {
                let zone = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("thermal_zone")
                    .to_owned();
                let zone_type = read_trimmed(&dir.join("type")).unwrap_or_else(|| zone.clone());
                if let Some(raw) = read_trimmed(&dir.join("temp"))
                    && let Some(celsius) = parse_hwmon_millidegrees(&raw)
                {
                    sensors.push(SensorReading::ok(
                        format!("thermal.zone.{zone}"),
                        format!("Thermal Zone {zone_type}"),
                        HardwareCategory::Thermal,
                        SensorValue::Float(celsius),
                        SensorUnit::Celsius,
                        DataSource::SysFs,
                    ));
                }
            }
        }

        if sensors.is_empty() {
            sensors.push(SensorReading::unavailable(
                "thermal.linux.zone",
                "Linux Thermal Sensors",
                HardwareCategory::Thermal,
                SensorUnit::Celsius,
                DataSource::Hwmon,
            ));
        }

        Ok(ThermalSnapshot { sensors })
    }
}
