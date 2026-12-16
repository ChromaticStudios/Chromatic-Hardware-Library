//! CPU sensor ID constants and reading builders.

use crate::types::{DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue};

/// Total CPU utilization sensor ID.
pub const ID_TOTAL_UTILIZATION: &str = "cpu.utilization.total";
/// Current average CPU frequency sensor ID.
pub const ID_CURRENT_FREQUENCY: &str = "cpu.frequency.current";
/// Maximum nominal CPU frequency sensor ID.
pub const ID_MAX_FREQUENCY: &str = "cpu.frequency.max";
/// Physical core count sensor ID.
pub const ID_PHYSICAL_CORES: &str = "cpu.topology.physical_cores";
/// Logical processor count sensor ID.
pub const ID_LOGICAL_PROCESSORS: &str = "cpu.topology.logical_processors";
/// CPU package temperature sensor ID (supported in `beta` via `experimental-pawnio`).
pub const ID_PACKAGE_TEMPERATURE: &str = "cpu.temperature.package";
/// CPU package power draw sensor ID (supported in `beta` via `experimental-pawnio`).
pub const ID_PACKAGE_POWER: &str = "cpu.power.package";

/// Formats a per-logical-processor utilization sensor ID.
#[must_use]
pub fn core_utilization_id(index: usize) -> String {
    format!("cpu.core.{index}.utilization")
}

/// Formats a per-logical-processor frequency sensor ID.
#[must_use]
pub fn core_frequency_id(index: usize) -> String {
    format!("cpu.core.{index}.frequency")
}

/// Builds a percentage utilization reading for CPU.
#[must_use]
pub fn utilization_reading(
    id: impl Into<String>,
    name: impl Into<String>,
    value: Option<f64>,
    source: DataSource,
) -> SensorReading {
    let id = id.into();
    let name = name.into();
    match value {
        Some(pct) => SensorReading::ok(
            id,
            name,
            HardwareCategory::Cpu,
            SensorValue::Float(pct),
            SensorUnit::Percent,
            source,
        ),
        None => SensorReading::unavailable(
            id,
            name,
            HardwareCategory::Cpu,
            SensorUnit::Percent,
            source,
        ),
    }
}

/// Builds a MHz frequency reading for CPU.
#[must_use]
pub fn frequency_reading(
    id: impl Into<String>,
    name: impl Into<String>,
    mhz: Option<u32>,
    source: DataSource,
) -> SensorReading {
    let id = id.into();
    let name = name.into();
    match mhz {
        Some(v) => SensorReading::ok(
            id,
            name,
            HardwareCategory::Cpu,
            SensorValue::Unsigned(u64::from(v)),
            SensorUnit::Megahertz,
            source,
        ),
        None => SensorReading::unavailable(
            id,
            name,
            HardwareCategory::Cpu,
            SensorUnit::Megahertz,
            source,
        ),
    }
}
