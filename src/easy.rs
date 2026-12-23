//! Ultra-simple 1-line entry points backed by a lazy process-wide [`SharedMonitor`].
//!
//! These helpers reuse a single [`SharedMonitor`] across calls (so OS sessions, micro-caches,
//! and circuit breakers stay warm) while keeping integration down to a single line of code:
//!
//! ```no_run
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
use crate::types::{HardwareSnapshot, QuickSummary};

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

/// Starts a managed background polling [`MonitorLoop`] running every `interval` in one line.
pub fn watch(interval: Duration) -> Result<MonitorLoop, ChlError> {
    global_monitor()?.spawn_loop(interval)
}
