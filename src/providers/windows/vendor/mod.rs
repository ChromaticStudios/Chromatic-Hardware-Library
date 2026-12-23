//! Vendor GPU telemetry backends (Phase 2: AMD ADL/ADLX & NVIDIA NVML).

pub mod amd;
pub mod loader;
pub mod nvidia;
#[cfg(feature = "experimental-pawnio")]
pub mod pawnio;

use crate::types::{DataSource, ReadingStatus, ThrottleReason};

/// Normalized read-only telemetry for one physical GPU adapter reported by a vendor interface.
#[derive(Debug, Clone)]
pub(crate) struct VendorGpuTelemetry {
    pub vendor_id: u32,
    pub device_id: Option<u32>,
    pub name: String,
    pub source: DataSource,
    pub temperature_celsius: Option<f64>,
    pub temperature_status: ReadingStatus,
    pub hotspot_temperature_celsius: Option<f64>,
    pub hotspot_temperature_status: ReadingStatus,
    pub memory_temperature_celsius: Option<f64>,
    pub memory_temperature_status: ReadingStatus,
    pub fan_speed_rpm: Option<u32>,
    pub fan_speed_rpm_status: ReadingStatus,
    pub fan_speed_percent: Option<f64>,
    pub fan_speed_percent_status: ReadingStatus,
    pub core_clock_mhz: Option<u32>,
    pub core_clock_status: ReadingStatus,
    pub memory_clock_mhz: Option<u32>,
    pub memory_clock_status: ReadingStatus,
    pub power_watts: Option<f64>,
    pub power_status: ReadingStatus,
    pub utilization_percent: Option<f64>,
    pub vram_type: Option<String>,
    pub vram_bandwidth_mbps: Option<u64>,
    pub throttle_reasons: Vec<ThrottleReason>,
}

impl VendorGpuTelemetry {
    pub(crate) fn empty(
        vendor_id: u32,
        device_id: Option<u32>,
        name: String,
        source: DataSource,
    ) -> Self {
        Self {
            vendor_id,
            device_id,
            name,
            source,
            temperature_celsius: None,
            temperature_status: ReadingStatus::Unsupported,
            hotspot_temperature_celsius: None,
            hotspot_temperature_status: ReadingStatus::Unsupported,
            memory_temperature_celsius: None,
            memory_temperature_status: ReadingStatus::Unsupported,
            fan_speed_rpm: None,
            fan_speed_rpm_status: ReadingStatus::Unsupported,
            fan_speed_percent: None,
            fan_speed_percent_status: ReadingStatus::Unsupported,
            core_clock_mhz: None,
            core_clock_status: ReadingStatus::Unsupported,
            memory_clock_mhz: None,
            memory_clock_status: ReadingStatus::Unsupported,
            power_watts: None,
            power_status: ReadingStatus::Unsupported,
            utilization_percent: None,
            vram_type: None,
            vram_bandwidth_mbps: None,
            throttle_reasons: Vec::new(),
        }
    }
}

/// Decodes standard NVML `nvmlDeviceGetCurrentClocksThrottleReasons` bitmask flags.
pub(crate) fn decode_nvml_throttle_reasons(bits: u64) -> Vec<ThrottleReason> {
    let mut out = Vec::new();
    if bits & 0x01 != 0 {
        out.push(ThrottleReason::Idle);
    }
    if bits & 0x04 != 0 {
        out.push(ThrottleReason::SoftwarePowerCap);
    }
    if bits & 0x08 != 0 {
        out.push(ThrottleReason::PowerCap);
    }
    if bits & (0x20 | 0x40) != 0 {
        out.push(ThrottleReason::Thermal);
    }
    if bits & 0x80 != 0 {
        out.push(ThrottleReason::CurrentLimit);
    }
    out
}

/// Trait implemented by read-only vendor GPU telemetry backends.
pub(crate) trait VendorGpuBackend: Send {
    fn read_adapters(&mut self) -> Result<Vec<VendorGpuTelemetry>, ReadingStatus>;
    fn refresh(&mut self) {}
}

/// Extracts a 16-bit PCI device ID from PnP/UDID strings like `PCI\VEN_1002&DEV_67DF&...` or `PCI_VEN_1002&DEV_67DF`.
pub(crate) fn parse_pci_device_id(text: &str) -> Option<u32> {
    let upper = text.to_ascii_uppercase();
    let idx = upper.find("DEV_")?;
    let rest = &upper[idx + 4..];
    let hex: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if hex.is_empty() {
        None
    } else {
        u32::from_str_radix(&hex, 16).ok()
    }
}

/// Matches a DXGI adapter (`vendor_id`, `device_id`, `name`) to an unclaimed vendor entry (1:1 consumption).
pub(crate) fn take_matching_vendor_telemetry(
    vendor_entries: &mut Vec<VendorGpuTelemetry>,
    vendor_id: u32,
    device_id: u32,
    adapter_name: &str,
) -> Option<VendorGpuTelemetry> {
    // Pass 1: exact (vendor_id, device_id) match.
    if let Some(pos) = vendor_entries
        .iter()
        .position(|v| v.vendor_id == vendor_id && v.device_id == Some(device_id))
    {
        return Some(vendor_entries.remove(pos));
    }

    // Pass 2: same vendor_id with fuzzy name match (for cases where device_id was unavailable).
    let norm_dxgi = adapter_name.to_ascii_lowercase();
    if let Some(pos) = vendor_entries.iter().position(|v| {
        v.vendor_id == vendor_id
            && v.device_id.is_none()
            && !v.name.is_empty()
            && (norm_dxgi.contains(&v.name.to_ascii_lowercase())
                || v.name.to_ascii_lowercase().contains(&norm_dxgi))
    }) {
        return Some(vendor_entries.remove(pos));
    }

    None
}

/// Matches physical DXGI adapters `(vendor_id, device_id, name, is_software, has_pdh)` against
/// vendor telemetry entries, refusing to cross-assign telemetry when two or more physical adapters
/// share the same `(vendor_id, device_id)` (while still allowing a single PDH-backed physical GPU
/// to match when a non-PDH virtual display clone shares its ID).
pub(crate) fn match_vendor_telemetry_batch(
    adapters: &[(u32, u32, &str, bool, bool)],
    vendor_entries: &mut Vec<VendorGpuTelemetry>,
) -> Vec<Option<VendorGpuTelemetry>> {
    let mut pdh_counts: std::collections::HashMap<(u32, u32), usize> =
        std::collections::HashMap::new();
    let mut total_counts: std::collections::HashMap<(u32, u32), usize> =
        std::collections::HashMap::new();
    for &(vendor_id, device_id, _, is_software, has_pdh) in adapters {
        if !is_software {
            *total_counts.entry((vendor_id, device_id)).or_insert(0) += 1;
            if has_pdh {
                *pdh_counts.entry((vendor_id, device_id)).or_insert(0) += 1;
            }
        }
    }

    let mut matched: Vec<Option<VendorGpuTelemetry>> = vec![None; adapters.len()];
    for pass_pdh in [true, false] {
        for (idx, &(vendor_id, device_id, name, is_software, has_pdh)) in
            adapters.iter().enumerate()
        {
            if is_software || matched[idx].is_some() {
                continue;
            }
            if pass_pdh {
                if !has_pdh
                    || pdh_counts
                        .get(&(vendor_id, device_id))
                        .copied()
                        .unwrap_or(0)
                        > 1
                {
                    continue;
                }
            } else if total_counts
                .get(&(vendor_id, device_id))
                .copied()
                .unwrap_or(0)
                > 1
            {
                continue;
            }
            matched[idx] =
                take_matching_vendor_telemetry(vendor_entries, vendor_id, device_id, name);
        }
    }
    matched
}
