//! Linux thermal, fan, and voltage provider scanning `/sys/class/hwmon` and `/sys/class/thermal`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::ChlError;
use crate::providers::ThermalProvider;
use crate::providers::linux::parsers::{natural_cmp, parse_hwmon_millidegrees};
use crate::providers::linux::read_trimmed;
use crate::types::{
    DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue, ThermalSnapshot,
};

const MAX_HWMON_EXTRA_SENSORS: usize = 64;

struct CachedThermalSensor {
    id: String,
    name: String,
    input_path: PathBuf,
    source: DataSource,
}

/// Native Linux `hwmon` (temperatures, chassis fans, voltages) and thermal zone provider.
pub struct LinuxThermalProvider {
    enabled: bool,
    topology_scanned: bool,
    cached_sensors: Vec<CachedThermalSensor>,
    cached_fans: Vec<CachedThermalSensor>,
    cached_voltages: Vec<CachedThermalSensor>,
}

impl LinuxThermalProvider {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            topology_scanned: false,
            cached_sensors: Vec::new(),
            cached_fans: Vec::new(),
            cached_voltages: Vec::new(),
        }
    }

    fn discover_topology(&mut self) {
        self.cached_sensors.clear();
        self.cached_fans.clear();
        self.cached_voltages.clear();
        self.topology_scanned = true;

        let (temps, fans, volts) = discover_hwmon_sensors_in(Path::new("/sys/class/hwmon"));
        self.cached_sensors.extend(temps);
        self.cached_fans = fans;
        self.cached_voltages = volts;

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

fn collect_indexed_inputs(dir: &Path, prefix: &str) -> Vec<u32> {
    let mut indices: Vec<u32> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let s = name.to_str()?;
            s.strip_prefix(prefix)?
                .strip_suffix("_input")?
                .parse::<u32>()
                .ok()
        })
        .collect();
    indices.sort_unstable();
    indices
}

fn discover_hwmon_sensors_in(
    root: &Path,
) -> (
    Vec<CachedThermalSensor>,
    Vec<CachedThermalSensor>,
    Vec<CachedThermalSensor>,
) {
    let mut temps = Vec::new();
    let mut fans = Vec::new();
    let mut voltages = Vec::new();

    if let Ok(hwmon_entries) = fs::read_dir(root) {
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

            for idx in collect_indexed_inputs(&dir, "temp") {
                let label = read_trimmed(&dir.join(format!("temp{idx}_label")))
                    .unwrap_or_else(|| format!("temp{idx}"));
                temps.push(CachedThermalSensor {
                    id: format!("thermal.hwmon.{chip}.temp{idx}"),
                    name: format!("{chip_name} ({label})"),
                    input_path: dir.join(format!("temp{idx}_input")),
                    source: DataSource::Hwmon,
                });
            }

            for idx in collect_indexed_inputs(&dir, "fan") {
                if fans.len() >= MAX_HWMON_EXTRA_SENSORS {
                    break;
                }
                let label = read_trimmed(&dir.join(format!("fan{idx}_label")))
                    .unwrap_or_else(|| format!("fan{idx}"));
                fans.push(CachedThermalSensor {
                    id: format!("thermal.hwmon.{chip}.fan{idx}"),
                    name: format!("{chip_name} ({label})"),
                    input_path: dir.join(format!("fan{idx}_input")),
                    source: DataSource::Hwmon,
                });
            }

            for idx in collect_indexed_inputs(&dir, "in") {
                if voltages.len() >= MAX_HWMON_EXTRA_SENSORS {
                    break;
                }
                let label = read_trimmed(&dir.join(format!("in{idx}_label")))
                    .unwrap_or_else(|| format!("in{idx}"));
                voltages.push(CachedThermalSensor {
                    id: format!("thermal.hwmon.{chip}.in{idx}"),
                    name: format!("{chip_name} ({label})"),
                    input_path: dir.join(format!("in{idx}_input")),
                    source: DataSource::Hwmon,
                });
            }
        }
    }

    (temps, fans, voltages)
}

#[cfg(test)]
pub(crate) fn read_hwmon_fans_and_voltages_in(
    root: &Path,
) -> (Vec<SensorReading>, Vec<SensorReading>) {
    let (_, fan_descs, volt_descs) = discover_hwmon_sensors_in(root);
    (
        read_fan_readings(&fan_descs),
        read_voltage_readings(&volt_descs),
    )
}

fn read_fan_readings(descs: &[CachedThermalSensor]) -> Vec<SensorReading> {
    let mut fans = Vec::with_capacity(descs.len());
    for desc in descs {
        if let Some(raw) = read_trimmed(&desc.input_path)
            && let Ok(rpm) = raw.parse::<u64>()
        {
            fans.push(SensorReading::ok(
                desc.id.clone(),
                desc.name.clone(),
                HardwareCategory::Thermal,
                SensorValue::Unsigned(rpm),
                SensorUnit::Rpm,
                desc.source,
            ));
        }
    }
    fans
}

fn read_voltage_readings(descs: &[CachedThermalSensor]) -> Vec<SensorReading> {
    let mut voltages = Vec::with_capacity(descs.len());
    for desc in descs {
        if let Some(raw) = read_trimmed(&desc.input_path)
            && let Ok(mv) = raw.parse::<i64>()
        {
            let volts = mv as f64 / 1000.0;
            if volts.is_finite() {
                voltages.push(SensorReading::ok(
                    desc.id.clone(),
                    desc.name.clone(),
                    HardwareCategory::Thermal,
                    SensorValue::Float(volts),
                    SensorUnit::Volts,
                    desc.source,
                ));
            }
        }
    }
    voltages
}

impl ThermalProvider for LinuxThermalProvider {
    fn clear_caches(&mut self) {
        self.topology_scanned = false;
        self.cached_sensors.clear();
        self.cached_fans.clear();
        self.cached_voltages.clear();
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
                fans: Vec::new(),
                voltages: Vec::new(),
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

        let fans = read_fan_readings(&self.cached_fans);
        let voltages = read_voltage_readings(&self.cached_voltages);

        Ok(ThermalSnapshot {
            sensors,
            fans,
            voltages,
        })
    }
}
