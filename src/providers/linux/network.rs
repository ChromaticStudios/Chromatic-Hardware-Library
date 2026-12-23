//! Linux network interface provider using `/sys/class/net` and `/proc/net/dev`.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::error::ChlError;
use crate::providers::NetworkProvider;
use crate::providers::linux::parsers::{compute_rate_delta, parse_proc_net_dev};
use crate::providers::linux::read_trimmed;
use crate::sensors::network as net_sensors;
use crate::types::{
    AdapterId, DataSource, HardwareCategory, NetworkInterfaceInfo, NetworkInterfaceType,
    NetworkSnapshot, SensorReading, SensorUnit, SensorValue,
};

const MIN_RATE_SAMPLE_SECS: f64 = 0.05;

#[derive(Debug, Clone, Copy)]
struct PrevNetBytes {
    rx_bytes: u64,
    tx_bytes: u64,
    last_dl: Option<u64>,
    last_ul: Option<u64>,
    at: Instant,
    seq: u64,
}

/// Native Linux network provider using `/proc/net/dev` and `/sys/class/net/*`.
pub struct LinuxNetworkProvider {
    enabled: bool,
    poll_seq: u64,
    prev: HashMap<String, PrevNetBytes>,
}

impl LinuxNetworkProvider {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            poll_seq: 0,
            prev: HashMap::new(),
        }
    }
}

impl NetworkProvider for LinuxNetworkProvider {
    fn clear_caches(&mut self) {
        self.prev.clear();
    }

    fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
        if !self.enabled {
            return Ok(NetworkSnapshot::default());
        }

        let content =
            fs::read_to_string("/proc/net/dev").map_err(|e| ChlError::ProviderFailed {
                provider: "network",
                message: format!("failed to read /proc/net/dev: {e}"),
            })?;
        let entries = parse_proc_net_dev(&content);
        let now = Instant::now();
        self.poll_seq = self.poll_seq.wrapping_add(1);
        let seq = self.poll_seq;

        let mut interfaces = Vec::with_capacity(entries.len());
        let mut sensors = Vec::new();
        let mut phys_rx_bps: u64 = 0;
        let mut phys_tx_bps: u64 = 0;
        let mut phys_any_delta = false;
        let mut any_physical_up = false;
        let mut all_rx_bps: u64 = 0;
        let mut all_tx_bps: u64 = 0;
        let mut all_any_delta = false;

        for e in entries {
            if e.name == "lo" {
                continue;
            }
            let sys_dir = Path::new("/sys/class/net").join(&e.name);
            let ifindex = read_trimmed(&sys_dir.join("ifindex"))
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|&v| v > 0);
            let adapter_id = ifindex.map_or(AdapterId::Unknown, AdapterId::InterfaceIndex);
            let sensor_key =
                ifindex.map_or_else(|| fnv1a_u64(e.name.as_bytes()) | (1u64 << 63), u64::from);
            let is_up = read_trimmed(&sys_dir.join("operstate"))
                .map(|s| s.eq_ignore_ascii_case("up"))
                .unwrap_or(false);
            let is_physical = sys_dir.join("device").exists();
            let link_speed_bps = read_trimmed(&sys_dir.join("speed"))
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|&mbps| mbps > 0)
                .map(|mbps| (mbps as u64).saturating_mul(1_000_000));
            let is_wifi = sys_dir.join("wireless").exists();
            let is_bridge = sys_dir.join("bridge").exists();
            let is_bond = sys_dir.join("bonding").exists();
            let has_tun_flags = sys_dir.join("tun_flags").exists();
            let arp_type = read_trimmed(&sys_dir.join("type")).and_then(|s| s.parse::<u32>().ok());
            let interface_type = match classify_linux_interface_type(
                is_wifi,
                is_bridge,
                is_bond,
                has_tun_flags,
                arp_type,
                is_physical,
            ) {
                "Wi-Fi" => NetworkInterfaceType::WiFi,
                "Bridge" => NetworkInterfaceType::Bridge,
                "Bond" => NetworkInterfaceType::Bond,
                "Tunnel" => NetworkInterfaceType::Tunnel,
                "Virtual" => NetworkInterfaceType::Virtual,
                "Ethernet" => NetworkInterfaceType::Ethernet,
                _ => NetworkInterfaceType::Unknown,
            };

            let (dl_bps, ul_bps) = if is_up {
                if is_physical {
                    any_physical_up = true;
                }
                if let Some(prev) = self.prev.get_mut(&e.name) {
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
                        let dl = compute_rate_delta(prev.rx_bytes, e.rx_bytes, elapsed);
                        let ul = compute_rate_delta(prev.tx_bytes, e.tx_bytes, elapsed);
                        if dl.is_some() || ul.is_some() {
                            all_any_delta = true;
                            if is_physical {
                                phys_any_delta = true;
                            }
                        }
                        prev.rx_bytes = e.rx_bytes;
                        prev.tx_bytes = e.tx_bytes;
                        prev.last_dl = dl;
                        prev.last_ul = ul;
                        prev.at = now;
                        prev.seq = seq;
                        (dl, ul)
                    }
                } else {
                    self.prev.insert(
                        e.name.clone(),
                        PrevNetBytes {
                            rx_bytes: e.rx_bytes,
                            tx_bytes: e.tx_bytes,
                            last_dl: None,
                            last_ul: None,
                            at: now,
                            seq,
                        },
                    );
                    (None, None)
                }
            } else {
                self.prev.remove(&e.name);
                (None, None)
            };

            if is_up {
                if let Some(dl) = dl_bps {
                    all_rx_bps = all_rx_bps.saturating_add(dl);
                    if is_physical {
                        phys_rx_bps = phys_rx_bps.saturating_add(dl);
                    }
                    sensors.push(SensorReading::ok(
                        net_sensors::iface_download_bps_id(sensor_key),
                        format!("Network {} Download", e.name),
                        HardwareCategory::Network,
                        SensorValue::Unsigned(dl),
                        SensorUnit::BytesPerSecond,
                        DataSource::ProcFs,
                    ));
                } else {
                    sensors.push(SensorReading::unavailable(
                        net_sensors::iface_download_bps_id(sensor_key),
                        format!("Network {} Download", e.name),
                        HardwareCategory::Network,
                        SensorUnit::BytesPerSecond,
                        DataSource::ProcFs,
                    ));
                }
                if let Some(ul) = ul_bps {
                    all_tx_bps = all_tx_bps.saturating_add(ul);
                    if is_physical {
                        phys_tx_bps = phys_tx_bps.saturating_add(ul);
                    }
                    sensors.push(SensorReading::ok(
                        net_sensors::iface_upload_bps_id(sensor_key),
                        format!("Network {} Upload", e.name),
                        HardwareCategory::Network,
                        SensorValue::Unsigned(ul),
                        SensorUnit::BytesPerSecond,
                        DataSource::ProcFs,
                    ));
                } else {
                    sensors.push(SensorReading::unavailable(
                        net_sensors::iface_upload_bps_id(sensor_key),
                        format!("Network {} Upload", e.name),
                        HardwareCategory::Network,
                        SensorUnit::BytesPerSecond,
                        DataSource::ProcFs,
                    ));
                }
                if let Some(speed) = link_speed_bps {
                    sensors.push(SensorReading::ok(
                        net_sensors::iface_link_speed_id(sensor_key),
                        format!("Network {} Link Speed", e.name),
                        HardwareCategory::Network,
                        SensorValue::Unsigned(speed),
                        SensorUnit::BitsPerSecond,
                        DataSource::SysFs,
                    ));
                }
                let total_errs = e.rx_errs.saturating_add(e.tx_errs);
                sensors.push(SensorReading::ok(
                    net_sensors::iface_errors_id(sensor_key),
                    format!("Network {} Errors", e.name),
                    HardwareCategory::Network,
                    SensorValue::Unsigned(total_errs),
                    SensorUnit::Count,
                    DataSource::ProcFs,
                ));
            }

            interfaces.push(NetworkInterfaceInfo {
                id: adapter_id,
                alias: e.name.clone(),
                description: e.name,
                interface_type,
                is_up,
                is_physical,
                transmit_link_speed_bps: link_speed_bps,
                receive_link_speed_bps: link_speed_bps,
                bytes_received: e.rx_bytes,
                bytes_sent: e.tx_bytes,
                packets_received: e.rx_packets,
                packets_sent: e.tx_packets,
                in_errors: e.rx_errs,
                out_errors: e.tx_errs,
                download_bytes_per_sec: dl_bps,
                upload_bytes_per_sec: ul_bps,
            });
        }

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
                DataSource::ProcFs,
            ));
            sensors.push(SensorReading::ok(
                net_sensors::ID_TOTAL_UPLOAD_BPS,
                "Network Total Upload",
                HardwareCategory::Network,
                SensorValue::Unsigned(total_tx_bps),
                SensorUnit::BytesPerSecond,
                DataSource::ProcFs,
            ));
            (Some(total_rx_bps), Some(total_tx_bps))
        } else {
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

fn fnv1a_u64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(crate) const fn classify_linux_interface_type(
    is_wifi: bool,
    is_bridge: bool,
    is_bond: bool,
    has_tun_flags: bool,
    arp_type: Option<u32>,
    is_physical: bool,
) -> &'static str {
    if is_wifi {
        "Wi-Fi"
    } else if is_bridge {
        "Bridge"
    } else if is_bond {
        "Bond"
    } else if has_tun_flags || matches!(arp_type, Some(65534)) {
        "Tunnel"
    } else if !is_physical {
        "Virtual"
    } else {
        "Ethernet"
    }
}
