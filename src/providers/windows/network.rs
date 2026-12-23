//! Windows native network interface provider using IP Helper API (`GetIfTable2`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::NO_ERROR;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};

const TOPOLOGY_REFRESH_INTERVAL: Duration = Duration::from_secs(5);
const MIN_RATE_SAMPLE_SECS: f64 = 0.05;

use crate::error::ChlError;
use crate::providers::NetworkProvider;
use crate::providers::windows::utf16_z_to_string;
use crate::sensors::network as net_sensors;
use crate::types::{
    AdapterId, DataSource, HardwareCategory, NetworkInterfaceInfo, NetworkInterfaceType,
    NetworkSnapshot, SensorReading, SensorUnit, SensorValue,
};

const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;
// UTF-16 prefix for "WAN Miniport"
const WAN_MINIPORT_UTF16: [u16; 12] = [
    0x57, 0x41, 0x4E, 0x20, 0x4D, 0x69, 0x6E, 0x69, 0x70, 0x6F, 0x72, 0x74,
];

struct OwnedMibTable(*mut MIB_IF_TABLE2);

impl Drop for OwnedMibTable {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` was allocated by `GetIfTable2` and is freed exactly once.
            unsafe { FreeMibTable(self.0.cast()) };
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PrevNetCounters {
    in_octets: u64,
    out_octets: u64,
    last_dl: Option<u64>,
    last_ul: Option<u64>,
    at: Instant,
    seq: u64,
}

/// Native Windows network provider backed by `GetIfTable2` / `GetIfEntry2` (user-mode, zero-cost when disabled).
pub struct WindowsNetworkProvider {
    enabled: bool,
    poll_seq: u64,
    prev: HashMap<u64, PrevNetCounters>,
    cached_luids: Vec<NET_LUID_LH>,
    last_topology_scan: Option<Instant>,
    row_scratch: Vec<MIB_IF_ROW2>,
}

impl WindowsNetworkProvider {
    /// Creates a new [`WindowsNetworkProvider`].
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            poll_seq: 0,
            prev: HashMap::new(),
            cached_luids: Vec::new(),
            last_topology_scan: None,
            row_scratch: Vec::new(),
        }
    }
}

#[inline]
fn should_skip_row(row: &MIB_IF_ROW2) -> bool {
    row.Type == IF_TYPE_SOFTWARE_LOOPBACK
        || row.Type == IF_TYPE_TUNNEL
        || (row.InterfaceAndOperStatusFlags._bitfield & 0x82) != 0
        || row.Description.starts_with(&WAN_MINIPORT_UTF16)
}

/// Computes live byte/sec throughput from monotonic counter deltas (`None` on first sample or reset).
#[must_use]
pub(crate) fn compute_throughput_delta(prev: u64, curr: u64, elapsed_secs: f64) -> Option<u64> {
    if elapsed_secs <= 0.0 || !elapsed_secs.is_finite() || curr < prev {
        return None;
    }
    let delta = curr - prev;
    let rate = (delta as f64) / elapsed_secs;
    if rate.is_finite() && rate >= 0.0 {
        Some(rate.round() as u64)
    } else {
        None
    }
}

fn format_interface_type(if_type: u32) -> NetworkInterfaceType {
    match if_type {
        6 => NetworkInterfaceType::Ethernet,
        23 => NetworkInterfaceType::Ppp,
        24 => NetworkInterfaceType::Loopback,
        71 => NetworkInterfaceType::WiFi,
        131 => NetworkInterfaceType::Tunnel,
        209 => NetworkInterfaceType::Bridge,
        243 | 244 => NetworkInterfaceType::Cellular,
        _ => NetworkInterfaceType::Unknown,
    }
}

fn clean_link_speed(bps: u64) -> Option<u64> {
    if bps == 0 || bps == u64::MAX {
        None
    } else {
        Some(bps)
    }
}

impl NetworkProvider for WindowsNetworkProvider {
    fn clear_caches(&mut self) {
        self.last_topology_scan = None;
        self.cached_luids.clear();
    }

    fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
        if !self.enabled {
            return Ok(NetworkSnapshot::default());
        }

        let now = Instant::now();
        let topology_due = self
            .last_topology_scan
            .is_none_or(|t| now.duration_since(t) >= TOPOLOGY_REFRESH_INTERVAL)
            || self.cached_luids.is_empty();

        let mut fast_ok = false;
        if !topology_due {
            self.row_scratch.clear();
            fast_ok = true;
            for &luid in &self.cached_luids {
                let mut row = MIB_IF_ROW2 {
                    InterfaceLuid: luid,
                    ..Default::default()
                };
                // SAFETY: `row.InterfaceLuid` identifies a cached interface and `row` is valid out-memory.
                if unsafe { GetIfEntry2(&mut row) } != NO_ERROR || should_skip_row(&row) {
                    fast_ok = false;
                    break;
                }
                self.row_scratch.push(row);
            }
        }

        let mut _table_guard = OwnedMibTable(core::ptr::null_mut());
        let rows: &[MIB_IF_ROW2] = if fast_ok {
            &self.row_scratch
        } else {
            let mut table_ptr: *mut MIB_IF_TABLE2 = core::ptr::null_mut();
            // SAFETY: `table_ptr` is a valid out-pointer for `GetIfTable2`; freed via `OwnedMibTable`.
            let err = unsafe { GetIfTable2(&mut table_ptr) };
            _table_guard = OwnedMibTable(table_ptr);

            if err != NO_ERROR || table_ptr.is_null() {
                return Err(ChlError::ProviderFailed {
                    provider: "network",
                    message: format!("GetIfTable2 failed with Win32 error {}", err.0),
                });
            }

            // SAFETY: `table_ptr` is non-null and `NumEntries` specifies valid array elements.
            let table_rows: &[MIB_IF_ROW2] = unsafe {
                let num = (*table_ptr).NumEntries as usize;
                core::slice::from_raw_parts((*table_ptr).Table.as_ptr(), num)
            };

            self.cached_luids.clear();
            for row in table_rows {
                if !should_skip_row(row) {
                    self.cached_luids.push(row.InterfaceLuid);
                }
            }
            self.last_topology_scan = Some(now);
            table_rows
        };

        self.poll_seq = self.poll_seq.wrapping_add(1);
        let seq = self.poll_seq;
        let mut interfaces = Vec::with_capacity(rows.len());
        let mut sensors = Vec::new();
        let mut phys_rx_bps: u64 = 0;
        let mut phys_tx_bps: u64 = 0;
        let mut phys_any_delta = false;
        let mut any_physical_up = false;
        let mut all_rx_bps: u64 = 0;
        let mut all_tx_bps: u64 = 0;
        let mut all_any_delta = false;

        for row in rows {
            if should_skip_row(row) {
                continue;
            }

            let is_physical = (row.InterfaceAndOperStatusFlags._bitfield & 0x1) != 0;
            // SAFETY: Accessing union field `Value` (fixed `u64`) of `NET_LUID_LH`.
            let luid = unsafe { row.InterfaceLuid.Value };
            let alias = utf16_z_to_string(&row.Alias);
            let description = utf16_z_to_string(&row.Description);
            let is_up = row.OperStatus == IfOperStatusUp;
            let tx_speed = clean_link_speed(row.TransmitLinkSpeed);
            let rx_speed = clean_link_speed(row.ReceiveLinkSpeed);
            let bytes_received = row.InOctets;
            let bytes_sent = row.OutOctets;
            let packets_received = row.InUcastPkts.saturating_add(row.InNUcastPkts);
            let packets_sent = row.OutUcastPkts.saturating_add(row.OutNUcastPkts);

            let (dl_bps, ul_bps) = if is_up {
                if is_physical {
                    any_physical_up = true;
                }
                if let Some(prev) = self.prev.get_mut(&luid) {
                    let elapsed = now.duration_since(prev.at).as_secs_f64();
                    if elapsed < MIN_RATE_SAMPLE_SECS {
                        prev.seq = seq;
                        if prev.last_dl.is_some() || prev.last_ul.is_some() {
                            all_any_delta = true;
                            if is_physical {
                                phys_any_delta = true;
                            }
                        }
                        (prev.last_dl, prev.last_ul)
                    } else {
                        let dl = compute_throughput_delta(prev.in_octets, bytes_received, elapsed);
                        let ul = compute_throughput_delta(prev.out_octets, bytes_sent, elapsed);
                        if dl.is_some() || ul.is_some() {
                            all_any_delta = true;
                            if is_physical {
                                phys_any_delta = true;
                            }
                        }
                        prev.in_octets = bytes_received;
                        prev.out_octets = bytes_sent;
                        prev.last_dl = dl;
                        prev.last_ul = ul;
                        prev.at = now;
                        prev.seq = seq;
                        (dl, ul)
                    }
                } else {
                    self.prev.insert(
                        luid,
                        PrevNetCounters {
                            in_octets: bytes_received,
                            out_octets: bytes_sent,
                            last_dl: None,
                            last_ul: None,
                            at: now,
                            seq,
                        },
                    );
                    (None, None)
                }
            } else {
                // Drop counters while interface is Down so reconnects start with a clean baseline.
                self.prev.remove(&luid);
                (None, None)
            };

            if is_up {
                if let Some(dl) = dl_bps {
                    all_rx_bps = all_rx_bps.saturating_add(dl);
                    if is_physical {
                        phys_rx_bps = phys_rx_bps.saturating_add(dl);
                    }
                    sensors.push(SensorReading::ok(
                        net_sensors::iface_download_bps_id(luid),
                        format!("Network {alias} Download"),
                        HardwareCategory::Network,
                        SensorValue::Unsigned(dl),
                        SensorUnit::BytesPerSecond,
                        DataSource::IpHelper,
                    ));
                } else {
                    sensors.push(SensorReading::unavailable(
                        net_sensors::iface_download_bps_id(luid),
                        format!("Network {alias} Download"),
                        HardwareCategory::Network,
                        SensorUnit::BytesPerSecond,
                        DataSource::IpHelper,
                    ));
                }

                if let Some(ul) = ul_bps {
                    all_tx_bps = all_tx_bps.saturating_add(ul);
                    if is_physical {
                        phys_tx_bps = phys_tx_bps.saturating_add(ul);
                    }
                    sensors.push(SensorReading::ok(
                        net_sensors::iface_upload_bps_id(luid),
                        format!("Network {alias} Upload"),
                        HardwareCategory::Network,
                        SensorValue::Unsigned(ul),
                        SensorUnit::BytesPerSecond,
                        DataSource::IpHelper,
                    ));
                } else {
                    sensors.push(SensorReading::unavailable(
                        net_sensors::iface_upload_bps_id(luid),
                        format!("Network {alias} Upload"),
                        HardwareCategory::Network,
                        SensorUnit::BytesPerSecond,
                        DataSource::IpHelper,
                    ));
                }

                if let Some(speed) = tx_speed {
                    sensors.push(SensorReading::ok(
                        net_sensors::iface_link_speed_id(luid),
                        format!("Network {alias} Link Speed"),
                        HardwareCategory::Network,
                        SensorValue::Unsigned(speed),
                        SensorUnit::BitsPerSecond,
                        DataSource::IpHelper,
                    ));
                }

                let total_errs = row.InErrors.saturating_add(row.OutErrors);
                sensors.push(SensorReading::ok(
                    net_sensors::iface_errors_id(luid),
                    format!("Network {alias} Errors"),
                    HardwareCategory::Network,
                    SensorValue::Unsigned(total_errs),
                    SensorUnit::Count,
                    DataSource::IpHelper,
                ));
            }

            interfaces.push(NetworkInterfaceInfo {
                id: AdapterId::WindowsLuid(luid),
                alias,
                description,
                interface_type: format_interface_type(row.Type),
                is_up,
                is_physical,
                transmit_link_speed_bps: tx_speed,
                receive_link_speed_bps: rx_speed,
                bytes_received,
                bytes_sent,
                packets_received,
                packets_sent,
                in_errors: row.InErrors,
                out_errors: row.OutErrors,
                download_bytes_per_sec: dl_bps,
                upload_bytes_per_sec: ul_bps,
            });
        }

        // Prevent unbounded map growth when virtual or hotplug interfaces disappear.
        self.prev.retain(|_, entry| entry.seq == seq);

        let (total_rx_bps, total_tx_bps, any_delta) = if any_physical_up {
            (phys_rx_bps, phys_tx_bps, phys_any_delta)
        } else {
            (all_rx_bps, all_tx_bps, all_any_delta)
        };
        let (total_download_bytes_per_sec, total_upload_bytes_per_sec) = if any_delta {
            sensors.push(SensorReading::ok(
                net_sensors::ID_TOTAL_DOWNLOAD_BPS,
                "Network Total Download",
                HardwareCategory::Network,
                SensorValue::Unsigned(total_rx_bps),
                SensorUnit::BytesPerSecond,
                DataSource::IpHelper,
            ));
            sensors.push(SensorReading::ok(
                net_sensors::ID_TOTAL_UPLOAD_BPS,
                "Network Total Upload",
                HardwareCategory::Network,
                SensorValue::Unsigned(total_tx_bps),
                SensorUnit::BytesPerSecond,
                DataSource::IpHelper,
            ));
            (Some(total_rx_bps), Some(total_tx_bps))
        } else {
            sensors.push(SensorReading::unavailable(
                net_sensors::ID_TOTAL_DOWNLOAD_BPS,
                "Network Total Download",
                HardwareCategory::Network,
                SensorUnit::BytesPerSecond,
                DataSource::IpHelper,
            ));
            sensors.push(SensorReading::unavailable(
                net_sensors::ID_TOTAL_UPLOAD_BPS,
                "Network Total Upload",
                HardwareCategory::Network,
                SensorUnit::BytesPerSecond,
                DataSource::IpHelper,
            ));
            (None, None)
        };

        Ok(NetworkSnapshot {
            interfaces,
            total_download_bytes_per_sec,
            total_upload_bytes_per_sec,
            sensors,
        })
    }
}
