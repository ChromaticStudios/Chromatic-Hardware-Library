//! Windows user-mode thermal zone provider (`\Thermal Zone Information(*)\Temperature`).

use crate::error::ChlError;
use crate::providers::ThermalProvider;
use crate::providers::windows::pdh::{PdhCounter, PdhQuery};
use crate::types::{
    DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue, ThermalSnapshot,
};

/// Probes documented Windows ACPI firmware thermal zones via PDH.
///
/// ACPI thermal zones represent motherboard/firmware thermal zones (which are often absent or
/// static OEM stubs on desktops) and MUST NOT be confused with CPU package temperatures.
/// When absent, CHL explicitly reports `ReadingStatus::Unavailable` rather than fabricating values.
pub struct WindowsThermalProvider {
    enabled: bool,
    pdh: Option<PdhQuery>,
    counter: Option<PdhCounter>,
}

impl WindowsThermalProvider {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        if !enabled {
            return Self {
                enabled: false,
                pdh: None,
                counter: None,
            };
        }

        let (pdh, counter) = match PdhQuery::open() {
            Ok(mut q) => match q.add_english_counter(r"\Thermal Zone Information(*)\Temperature") {
                Ok(c) => (Some(q), Some(c)),
                Err(_) => (None, None),
            },
            Err(_) => (None, None),
        };

        Self {
            enabled: true,
            pdh,
            counter,
        }
    }
}

impl ThermalProvider for WindowsThermalProvider {
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
        let unavailable = || ThermalSnapshot {
            sensors: vec![SensorReading::unavailable(
                "thermal.acpi.zone",
                "ACPI Firmware Thermal Zone",
                HardwareCategory::Thermal,
                SensorUnit::Celsius,
                DataSource::Pdh,
            )],
        };

        if !self.enabled {
            return Ok(unavailable());
        }

        let Some(pdh) = self.pdh.as_mut() else {
            return Ok(unavailable());
        };

        let Some(counter) = self.counter else {
            return Ok(unavailable());
        };

        if pdh.collect().is_err() {
            return Ok(unavailable());
        }

        let mut sensors = Vec::new();
        if let Ok(items) = pdh.read_double_array(counter) {
            for (idx, item) in items.into_iter().enumerate() {
                if item.instance_name.eq_ignore_ascii_case("_Total") {
                    continue;
                }
                // Windows Thermal Zone Information\Temperature is reported in Kelvin.
                let celsius = ((item.value - 273.15) * 100.0).round() / 100.0;
                if (-50.0..=150.0).contains(&celsius) {
                    let clean_name = item.instance_name.trim();
                    sensors.push(SensorReading::ok(
                        format!("thermal.acpi.zone.{idx}"),
                        if clean_name.is_empty() {
                            format!("ACPI Firmware Thermal Zone {idx}")
                        } else {
                            format!("ACPI Firmware Thermal Zone ({clean_name})")
                        },
                        HardwareCategory::Thermal,
                        SensorValue::Float(celsius),
                        SensorUnit::Celsius,
                        DataSource::Pdh,
                    ));
                }
            }
        }

        if sensors.is_empty() {
            return Ok(unavailable());
        }

        Ok(ThermalSnapshot { sensors })
    }
}
