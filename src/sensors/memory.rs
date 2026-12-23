//! Memory sensor ID constants and reading builders.

use crate::types::{DataSource, HardwareCategory, SensorReading, SensorUnit, SensorValue};

pub const ID_PHYSICAL_TOTAL: &str = "memory.physical.total";
pub const ID_PHYSICAL_AVAILABLE: &str = "memory.physical.available";
pub const ID_PHYSICAL_USED: &str = "memory.physical.used";
pub const ID_PHYSICAL_UTILIZATION: &str = "memory.physical.utilization";
pub const ID_PAGEFILE_TOTAL: &str = "memory.pagefile.total";
pub const ID_PAGEFILE_AVAILABLE: &str = "memory.pagefile.available";
pub const ID_SWAP_TOTAL: &str = "memory.swap.total";
pub const ID_SWAP_AVAILABLE: &str = "memory.swap.available";
pub const ID_VIRTUAL_TOTAL: &str = "memory.virtual.total";
pub const ID_VIRTUAL_AVAILABLE: &str = "memory.virtual.available";
pub const ID_COMMIT_TOTAL: &str = "memory.commit.total";
pub const ID_COMMIT_LIMIT: &str = "memory.commit.limit";
pub const ID_KERNEL_PAGED: &str = "memory.kernel.paged";
pub const ID_KERNEL_NONPAGED: &str = "memory.kernel.nonpaged";
pub const ID_KERNEL_TOTAL: &str = "memory.kernel.total";
pub const ID_SYSTEM_CACHE: &str = "memory.system_cache";

/// Builds a byte-valued memory sensor reading.
#[must_use]
pub fn bytes_reading(
    id: &'static str,
    name: &'static str,
    bytes: u64,
    source: DataSource,
) -> SensorReading {
    SensorReading::ok(
        id,
        name,
        HardwareCategory::Memory,
        SensorValue::Unsigned(bytes),
        SensorUnit::Bytes,
        source,
    )
}
