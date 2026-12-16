//! Storage sensor ID formatters.

/// Formats a physical disk capacity sensor ID.
#[must_use]
pub fn disk_capacity_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.capacity")
}

/// Formats a physical disk temperature sensor ID.
#[must_use]
pub fn disk_temperature_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.temperature")
}

/// Formats a physical disk SMART failure prediction sensor ID.
#[must_use]
pub fn disk_predict_failure_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.smart.predict_failure")
}

/// Formats a physical disk live read throughput sensor ID.
#[must_use]
pub fn disk_read_bps_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.throughput.read")
}

/// Formats a physical disk live write throughput sensor ID.
#[must_use]
pub fn disk_write_bps_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.throughput.write")
}

/// Formats a physical disk live read IOPS sensor ID.
#[must_use]
pub fn disk_read_iops_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.iops.read")
}

/// Formats a physical disk live write IOPS sensor ID.
#[must_use]
pub fn disk_write_iops_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.iops.write")
}

/// Formats a physical disk average transfer latency sensor ID.
#[must_use]
pub fn disk_latency_ms_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.latency_ms")
}

/// Formats a physical disk queue depth sensor ID.
#[must_use]
pub fn disk_queue_length_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.queue_length")
}

/// Formats an NVMe available spare percentage sensor ID.
#[must_use]
pub fn disk_nvme_spare_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.nvme.spare")
}

/// Formats an NVMe percentage endurance used sensor ID.
#[must_use]
pub fn disk_nvme_percentage_used_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.nvme.percentage_used")
}

/// Formats an NVMe media error counter sensor ID.
#[must_use]
pub fn disk_nvme_media_errors_id(disk_index: u32) -> String {
    format!("storage.disk.{disk_index}.nvme.media_errors")
}

/// Formats a logical volume identifier suffix from a mount point like `"C:\\"`.
#[must_use]
pub fn normalize_mount_key(mount_point: &str) -> String {
    let trimmed = mount_point.trim_end_matches(['\\', '/', ':']);
    if trimmed.is_empty() {
        "root".to_owned()
    } else {
        trimmed
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect()
    }
}

/// Formats a logical volume capacity sensor ID.
#[must_use]
pub fn volume_total_id(mount_point: &str) -> String {
    format!("storage.volume.{}.total", normalize_mount_key(mount_point))
}

/// Formats a logical volume free space sensor ID.
#[must_use]
pub fn volume_free_id(mount_point: &str) -> String {
    format!("storage.volume.{}.free", normalize_mount_key(mount_point))
}

/// Formats a logical volume used space sensor ID.
#[must_use]
pub fn volume_used_id(mount_point: &str) -> String {
    format!("storage.volume.{}.used", normalize_mount_key(mount_point))
}

/// Formats a logical volume utilization percentage sensor ID.
#[must_use]
pub fn volume_utilization_id(mount_point: &str) -> String {
    format!(
        "storage.volume.{}.utilization",
        normalize_mount_key(mount_point)
    )
}
