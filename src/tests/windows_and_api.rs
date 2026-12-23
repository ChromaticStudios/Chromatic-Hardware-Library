//! Dedicated `MonitorLoop`, throttling alert, and API tests for `v0.9.0-beta.4`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::config::{AlertThresholds, MonitorConfig};
use crate::error::ChlError;
use crate::monitor::{SharedMonitor, collect_hardware_alerts_with_gpu};
use crate::providers::{
    CpuProvider, GpuProvider, MemoryProvider, NetworkProvider, ProviderSet, StorageProvider,
    SystemProvider, ThermalProvider,
};
use crate::types::{
    AdapterId, AlertEvidence, AlertSeverity, CpuSnapshot, GpuAdapterInfo, GpuSnapshot,
    MemorySnapshot, NetworkSnapshot, ProcessInfo, StorageSnapshot, SystemSnapshot, ThermalSnapshot,
    ThrottleReason,
};

struct LoopCpu;
impl CpuProvider for LoopCpu {
    fn read(&mut self) -> Result<CpuSnapshot, ChlError> {
        Ok(CpuSnapshot {
            total_utilization_percent: Some(15.0),
            ..CpuSnapshot::default()
        })
    }
}
struct LoopMem;
impl MemoryProvider for LoopMem {
    fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
        Ok(MemorySnapshot::default())
    }
}
struct LoopGpu {
    thermal_throttle: bool,
}
impl GpuProvider for LoopGpu {
    fn read(&mut self) -> Result<GpuSnapshot, ChlError> {
        let reasons = if self.thermal_throttle {
            vec![ThrottleReason::Thermal]
        } else {
            Vec::new()
        };
        Ok(GpuSnapshot {
            adapters: vec![GpuAdapterInfo {
                index: 0,
                name: "Test GPU".to_owned(),
                id: AdapterId::WindowsLuid(1),
                is_software: false,
                throttle_reasons: reasons,
                ..GpuAdapterInfo::default()
            }],
            sensors: Vec::new(),
        })
    }
}
struct LoopStorage;
impl StorageProvider for LoopStorage {
    fn read(&mut self) -> Result<StorageSnapshot, ChlError> {
        Ok(StorageSnapshot::default())
    }
}
struct LoopNet;
impl NetworkProvider for LoopNet {
    fn read(&mut self) -> Result<NetworkSnapshot, ChlError> {
        Ok(NetworkSnapshot::default())
    }
}
struct LoopSys;
impl SystemProvider for LoopSys {
    fn read(&mut self, _: bool) -> Result<SystemSnapshot, ChlError> {
        Ok(SystemSnapshot::default())
    }
    fn read_processes(&mut self) -> Result<Vec<ProcessInfo>, ChlError> {
        Ok(Vec::new())
    }
}
struct LoopThermal;
impl ThermalProvider for LoopThermal {
    fn read(&mut self) -> Result<ThermalSnapshot, ChlError> {
        Ok(ThermalSnapshot::default())
    }
}

#[test]
fn v090_beta4_monitor_loop_subscribe_alert_and_clean_stop() {
    let set = ProviderSet::builder()
        .cpu(LoopCpu)
        .memory(LoopMem)
        .gpu(LoopGpu {
            thermal_throttle: true,
        })
        .storage(LoopStorage)
        .network(LoopNet)
        .system(LoopSys)
        .thermal(LoopThermal)
        .build()
        .expect("valid provider set");

    let shared = Arc::new(
        SharedMonitor::with_providers(MonitorConfig::default(), set).expect("valid monitor"),
    );
    let monitor_loop = shared.spawn_loop(Duration::from_millis(15));
    let sub = monitor_loop.subscribe(4);
    let alert_hits = Arc::new(AtomicUsize::new(0));
    let alert_hits_cb = Arc::clone(&alert_hits);
    monitor_loop.on_alert(move |alert| {
        if alert.source_id.contains("throttle.thermal") {
            alert_hits_cb.fetch_add(1, Ordering::SeqCst);
        }
    });

    let snap = sub
        .recv_timeout(Duration::from_secs(2))
        .expect("should receive snapshot from MonitorLoop");
    assert_eq!(snap.cpu.total_utilization_percent, Some(15.0));
    assert!(
        snap.alerts
            .iter()
            .any(|a| a.source_id == "gpu.0.throttle.thermal")
    );
    monitor_loop.stop();
}

#[test]
fn v090_beta4_gpu_thermal_throttle_alert_confirmed() {
    let gpu = GpuSnapshot {
        adapters: vec![GpuAdapterInfo {
            index: 0,
            name: "RTX 4090".to_owned(),
            is_software: false,
            throttle_reasons: vec![ThrottleReason::Thermal, ThrottleReason::PowerCap],
            ..GpuAdapterInfo::default()
        }],
        sensors: Vec::new(),
    };
    let alerts = collect_hardware_alerts_with_gpu(
        &MemorySnapshot::default(),
        &StorageSnapshot::default(),
        Some(&gpu),
        &AlertThresholds::default(),
    );
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].severity, AlertSeverity::Warning);
    assert_eq!(alerts[0].evidence, AlertEvidence::Confirmed);
    assert_eq!(alerts[0].source_id, "gpu.0.throttle.thermal");
}

#[test]
fn v090_beta4_throttle_reason_display() {
    assert_eq!(ThrottleReason::Thermal.to_string(), "Thermal");
    assert_eq!(ThrottleReason::PowerCap.to_string(), "Power Cap");
    assert_eq!(ThrottleReason::CurrentLimit.to_string(), "Current Limit");
}
