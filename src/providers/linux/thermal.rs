//! Linux thermal provider scanning `/sys/class/hwmon` and `/sys/class/thermal` with cached topology.

use std::fs;
use std::path::PathBuf;

use crate::error::ChlError;
use crate::providers::ThermalProvider;
use crate::providers::linux::parsers::{natural_cmp, parse_hwmon_millidegrees};
use crate::providers::linux::read_trimmed;
use crate::types::{
    DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue, ThermalSnapshot,
};

struct CachedThermalSensor {
    id: String,
    name: String,
    input_path: PathBuf,
    source: DataSource,
}

/// Native Linux hwmon & thermal zone provider.
pub struct LinuxThermalProvider {
    enabled: bool,
    topology_scanned: bool,
    cached_sensors: Vec<CachedThermalSensor>,
}

impl LinuxThermalProvider {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            topology_scanned: false,
            cached_sensors: Vec::new(),
        }
    }

    fn discover_topology(&mut self) {
        self.cached_sensors.clear();
        self.topology_scanned = true;

        if let Ok(hwmon_entries) = fs::read_dir("/sys/class/hwmon") {
            let mut dirs: Vec<_> = hwmon_entries.flatten().map(|e| e.path()).collect();
            dirs.sort_by(|a, b| {
                let na = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let nb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
                natural_cmp(na, nb)
            });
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
                    let label = read_trimmed(&dir.join(format!("temp{idx}_label")))
                        .unwrap_or_else(|| format!("temp{idx}"));
                    self.cached_sensors.push(CachedThermalSensor {
                        id: format!("thermal.hwmon.{chip}.temp{idx}"),
                        name: format!("{chip_name} ({label})"),
                        input_path,
                        source: DataSource::Hwmon,
                    });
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
            dirs.sort_by(|a, b| {
                let na = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let nb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
                natural_cmp(na, nb)
            });
            for dir in dirs {
                let zone = dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("thermal_zone")
                    .to_owned();
                let zone_type = read_trimmed(&dir.join("type")).unwrap_or_else(|| zone.clone());
                let input_path = dir.join("temp");
                if input_path.exists() {
                    self.cached_sensors.push(CachedThermalSensor {
                        id: format!("thermal.zone.{zone}"),
                        name: format!("Thermal Zone {zone_type}"),
                        input_path,
                        source: DataSource::SysFs,
                    });
                }
            }
        }
    }
}

impl ThermalProvider for LinuxThermalProvider {
    fn clear_caches(&mut self) {
        self.topology_scanned = false;
        self.cached_sensors.clear();
    }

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

        if !self.topology_scanned {
            self.discover_topology();
        }

        let mut sensors = Vec::with_capacity(self.cached_sensors.len());
        for desc in &self.cached_sensors {
            if let Some(raw) = read_trimmed(&desc.input_path)
                && let Some(celsius) = parse_hwmon_millidegrees(&raw)
            {
                sensors.push(SensorReading::ok(
                    desc.id.clone(),
                    desc.name.clone(),
                    HardwareCategory::Thermal,
                    SensorValue::Float(celsius),
                    SensorUnit::Celsius,
                    desc.source,
                ));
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
