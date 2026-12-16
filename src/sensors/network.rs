//! Network sensor ID formatters.

/// Sensor ID for aggregate live download speed across active interfaces.
pub const ID_TOTAL_DOWNLOAD_BPS: &str = "network.total.download_bps";
/// Sensor ID for aggregate live upload speed across active interfaces.
pub const ID_TOTAL_UPLOAD_BPS: &str = "network.total.upload_bps";

/// Formats a normalized network interface key from its `NET_LUID` integer value.
#[must_use]
pub fn iface_download_bps_id(luid: u64) -> String {
    format!("network.iface.{luid:016x}.download_bps")
}

/// Formats a per-interface live upload speed sensor ID.
#[must_use]
pub fn iface_upload_bps_id(luid: u64) -> String {
    format!("network.iface.{luid:016x}.upload_bps")
}

/// Formats a per-interface transmit link speed sensor ID.
#[must_use]
pub fn iface_link_speed_id(luid: u64) -> String {
    format!("network.iface.{luid:016x}.link_speed")
}

/// Formats a per-interface total error counter sensor ID.
#[must_use]
pub fn iface_errors_id(luid: u64) -> String {
    format!("network.iface.{luid:016x}.errors")
}
