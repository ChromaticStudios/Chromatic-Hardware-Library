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
    pdh_initialized: bool,
    pdh: Option<PdhQuery>,
    counter: Option<PdhCounter>,
}

impl WindowsThermalProvider {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            pdh_initialized: false,
            pdh: None,
            counter: None,
        }
    }

    fn ensure_pdh_initialized(&mut self) {
        if self.pdh_initialized || !self.enabled {
            return;
        }
        self.pdh_initialized = true;
        if let Ok(mut q) = PdhQuery::open()
            && let Ok(c) = q.add_english_counter(r"\Thermal Zone Information(*)\Temperature")
        {
            self.pdh = Some(q);
            self.counter = Some(c);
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
            fans: Vec::new(),
            voltages: Vec::new(),
            power_sensors: Vec::new(),
        };

        if !self.enabled {
            return Ok(unavailable());
        }

        self.ensure_pdh_initialized();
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
        let mut idx = 0usize;
        let _ = pdh.for_each_double_array(counter, |instance_name, value| {
            if instance_name.eq_ignore_ascii_case("_Total") {
                return;
            }
            // Windows Thermal Zone Information\Temperature is reported in Kelvin.
            let celsius = ((value - 273.15) * 100.0).round() / 100.0;
            if (-50.0..=150.0).contains(&celsius) {
                let clean_name = instance_name.trim();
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
                idx += 1;
            }
        });

        if sensors.is_empty() {
            return Ok(unavailable());
        }

        Ok(ThermalSnapshot {
            sensors,
            fans: Vec::new(),
            voltages: Vec::new(),
            power_sensors: Vec::new(),
        })
    }
}
