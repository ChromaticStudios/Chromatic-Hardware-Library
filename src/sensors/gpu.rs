//! GPU sensor ID formatters and reading builders.

use crate::types::{DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue};

/// Formats the adapter overall utilization sensor ID.
#[must_use]
pub fn utilization_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.utilization")
}

/// Formats an adapter engine utilization sensor ID.
#[must_use]
pub fn engine_utilization_id(adapter_index: u32, engine_name: &str) -> String {
    let normalized = engine_name.to_ascii_lowercase().replace(' ', "_");
    format!("gpu.{adapter_index}.engine.{normalized}.utilization")
}

/// Formats the total dedicated VRAM sensor ID.
#[must_use]
pub fn vram_total_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.vram.total")
}

/// Formats the used dedicated VRAM sensor ID.
#[must_use]
pub fn vram_used_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.vram.used")
}

/// Formats the total shared GPU memory sensor ID.
#[must_use]
pub fn shared_total_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.shared.total")
}

/// Formats the used shared GPU memory sensor ID (global WDDM).
#[must_use]
pub fn shared_used_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.shared.used")
}

/// Formats the current-process dedicated VRAM usage sensor ID (DXGI).
#[must_use]
pub fn process_vram_used_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.process.vram.used")
}

/// Formats the current-process shared GPU memory usage sensor ID (DXGI).
#[must_use]
pub fn process_shared_used_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.process.shared.used")
}

/// Formats the GPU core/edge temperature sensor ID.
#[must_use]
pub fn temperature_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.temperature")
}

/// Formats the GPU hotspot/junction temperature sensor ID.
#[must_use]
pub fn hotspot_temperature_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.temperature.hotspot")
}

/// Formats the GPU memory temperature sensor ID.
#[must_use]
pub fn memory_temperature_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.temperature.memory")
}

/// Formats the GPU fan RPM sensor ID.
#[must_use]
pub fn fan_rpm_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.fan.rpm")
}

/// Formats the GPU fan duty percentage sensor ID.
#[must_use]
pub fn fan_percent_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.fan.percent")
}

/// Formats the GPU graphics/core clock sensor ID.
#[must_use]
pub fn core_clock_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.clock.core")
}

/// Formats the GPU memory clock sensor ID.
#[must_use]
pub fn memory_clock_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.clock.memory")
}

/// Formats the GPU power consumption sensor ID.
#[must_use]
pub fn power_id(adapter_index: u32) -> String {
    format!("gpu.{adapter_index}.power")
}

/// Builds a GPU byte-valued memory reading.
#[must_use]
pub fn bytes_reading(
    id: impl Into<String>,
    name: impl Into<String>,
    bytes: Option<u64>,
    source: DataSource,
) -> SensorReading {
    let id = id.into();
    let name = name.into();
    match bytes {
        Some(v) => SensorReading::ok(
            id,
            name,
            HardwareCategory::Gpu,
            SensorValue::Unsigned(v),
            SensorUnit::Bytes,
            source,
        ),
        None => SensorReading::unavailable(
            id,
            name,
            HardwareCategory::Gpu,
            SensorUnit::Bytes,
            source,
        ),
    }
}
