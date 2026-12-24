//! Ultra-simple 1-line entry points backed by a lazy process-wide [`SharedMonitor`].
//!
//! These helpers reuse a single [`SharedMonitor`] across calls (so OS sessions, micro-caches,
//! and circuit breakers stay warm) while keeping integration down to a single line of code:
//!
//! ```no_run
//! let cpu = chromatic_hardware::cpu()?;
//! println!("{cpu}");
//! let q = chromatic_hardware::quick()?;
//! println!("GPU: {:?} W | RAM: {:?}%", q.gpu_power_watts, q.memory_usage_percent);
//! # Ok::<(), chromatic_hardware::ChlError>(())
//! ```
//!
//! Transient initialization errors are **not** cached: a subsequent call retries initialization.
//!
//! For larger services that need isolated circuit breakers, separate refresh intervals, or custom
//! [`crate::MonitorConfig`], construct a [`SharedMonitor::with_config`] instance explicitly.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::error::ChlError;
use crate::monitor::{MonitorLoop, SharedMonitor};
use crate::types::{
    CpuSnapshot, GpuSnapshot, HardwareSnapshot, MemorySnapshot, NetworkSnapshot, QuickSummary,
    StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};

static GLOBAL_MONITOR: OnceLock<Arc<SharedMonitor>> = OnceLock::new();
static INIT_LOCK: Mutex<()> = Mutex::new(());

fn global_monitor() -> Result<Arc<SharedMonitor>, ChlError> {
    if let Some(monitor) = GLOBAL_MONITOR.get() {
        return Ok(Arc::clone(monitor));
    }
    let _guard = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(monitor) = GLOBAL_MONITOR.get() {
        return Ok(Arc::clone(monitor));
    }
    let monitor = Arc::new(SharedMonitor::new()?);
    let _ = GLOBAL_MONITOR.set(Arc::clone(&monitor));
    Ok(monitor)
}

/// Returns a [`QuickSummary`] (CPU/RAM/GPU usage, temps, and measured Watts) in one line.
pub fn quick() -> Result<QuickSummary, ChlError> {
    Ok(global_monitor()?.quick_summary())
}

/// Returns a shared, full [`HardwareSnapshot`] across all seven hardware categories in one line.
pub fn snapshot() -> Result<Arc<HardwareSnapshot>, ChlError> {
    global_monitor()?.read_all()
}

/// Returns all CPU telemetry and topology ([`CpuSnapshot`]) in one line.
pub fn cpu() -> Result<CpuSnapshot, ChlError> {
    Ok(global_monitor()?.cpu())
}

/// Returns all memory/RAM telemetry ([`MemorySnapshot`]) in one line.
pub fn memory() -> Result<MemorySnapshot, ChlError> {
    Ok(global_monitor()?.memory())
}

/// Returns all GPU telemetry across detected adapters ([`GpuSnapshot`]) in one line.
pub fn gpu() -> Result<GpuSnapshot, ChlError> {
    Ok(global_monitor()?.gpu())
}

/// Returns all storage disks, volumes, IOPS, and SMART health ([`StorageSnapshot`]) in one line.
pub fn storage() -> Result<StorageSnapshot, ChlError> {
    Ok(global_monitor()?.storage())
}

/// Returns all network interfaces and live throughput ([`NetworkSnapshot`]) in one line.
pub fn network() -> Result<NetworkSnapshot, ChlError> {
    Ok(global_monitor()?.network())
}

/// Returns OS metadata, motherboard/BIOS/RAM/PSU/cooling identity, battery, and container limits ([`SystemSnapshot`]) in one line.
pub fn system() -> Result<SystemSnapshot, ChlError> {
    Ok(global_monitor()?.system())
}

/// Returns temperatures, chassis fans, voltages, and power sensors ([`ThermalSnapshot`]) in one line.
pub fn thermal() -> Result<ThermalSnapshot, ChlError> {
    Ok(global_monitor()?.thermal())
}

/// Starts a managed background polling [`MonitorLoop`] running every `interval` in one line.
pub fn watch(interval: Duration) -> Result<MonitorLoop, ChlError> {
    global_monitor()?.spawn_loop(interval)
}
