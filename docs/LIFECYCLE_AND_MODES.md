# Lifecycle Operating Modes (`MonitorState`: `Inactive`, `Active`) & `clear_caches()`

CHL (`v0.7.0+`) supports two explicit operating modes via [`MonitorState`](../src/config.rs) on both `HardwareMonitor` and `SharedMonitor`, plus warm cache invalidation via `clear_caches()`.

> **Default vs. Opt-In Extreme Optimization:**  
> By default, if you call `HardwareMonitor::new()` or `MonitorConfig::default()` without specifying a state, CHL starts in **`MonitorState::Active`** automatically (zero extra code required).  
> Starting in **`MonitorState::Inactive`** (`HardwareMonitor::new_inactive()` or `MonitorConfig::new().with_initial_state(MonitorState::Inactive)`) and waking lazily or explicitly to `Active` is strictly **opt-in for developers seeking extreme memory/handle optimization** (near-`0 B` overhead while unused).

| Mode / Operation | Providers & OS Handles | Snapshot Caches | Working Set (RAM) | First-Query Latency | When to Use |
|---|---|---|---|---|---|
| **`MonitorState::Inactive`** | **Dropped (`None`)** — `0` new CHL OS handles (`20.3 µs` init) | Cleared (`None`) | **Near `0 B` CHL overhead** | **Cold-init + 1st full read (~1.87 s; `932 ms` cold `new()`, `10.4 ms` `low_memory_profile()`)** on wake | CHL is compiled/instantiated in your app as a standby feature, might be unused, or is paused long-term. |
| **`clear_caches()`** *(while `Active`)* | **Kept Initialized & Armed (`Some`)** — PDH/DXGI/vendor handles & open circuit breakers preserved | Cleared (`None`) | Low CHL footprint (no process-wide `EmptyWorkingSet`) | **Warm (`6.51 ms` measured full `read_all()`)** — zero cold-init stall | Your app knows a hardware request *will* arrive soon, wants fresh data without stale snapshots, and wants to avoid cold-init overhead. |
| **`MonitorState::Active`** *(default)* | **Initialized & Running** | Active TTL / micro-caches | Active (~4–6 MiB WS, shared zero-clone `Arc`) | **Sub-microsecond cached (`~0.1–0.5 µs`)** / fast fresh poll | Continuous dashboard, overlay, tray graph, or PowerMonitor live loop. |

---

## ⚠️ Important Latency & Custom-Provider Behavior

If a monitor is currently in **`MonitorState::Inactive`** and your code calls a read method (`read_all()`, `read_all_shared()`, `read_selected()`, `cpu()`, `memory()`, `gpu()`, `storage()`, `network()`, `system()`, `thermal()`, `processes()`, or `top_gpu_processes()`):

1. **CHL will NOT fail or crash** — it automatically performs an on-demand transition (`Inactive` → `Active`), initializing Windows/Linux OS providers transparently and fulfilling the request.
2. **However, that wake-up request WILL take longer** (measured **1,870.85 ms** on Windows for first cold `Inactive -> Active` + full `read_all()`, where `Cold HardwareMonitor::new()` takes **932.39 ms** — or **10.40 ms** with `low_memory_profile()` — vs **6.51 ms** after `clear_caches()` or **sub-microsecond** on cached `Active` reads). Subsequent calls remain fast in `Active`.
3. Once finished with a burst of telemetry, call `set_state(MonitorState::Inactive)` to drop native providers/handles, or call `clear_caches()` to drop cached snapshots while keeping providers armed and open circuit breakers intact. *(Note: `EmptyWorkingSet` is never called automatically by `set_state(Inactive)` or `clear_caches()`; call `monitor.trim_memory()` manually only in idle background tray tools.)*
4. **Custom providers (`with_providers()`)**: Calling `set_state(MonitorState::Inactive)` on a monitor built with custom providers returns `Err(ChlError::InvalidConfig(_))`, since CHL cannot reconstruct custom providers on wake. Call `clear_caches()` instead.

---

## Code Examples

### 1. Start `Inactive` (near `0 B` if unused) and wake only when needed

```rust
use chromatic_hardware::{HardwareMonitor, MonitorState};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Near-0 B footprint: opens zero PDH queries, DXGI adapters, or vendor DLLs.
    let mut monitor = HardwareMonitor::new_inactive()?;
    assert_eq!(monitor.state(), MonitorState::Inactive);

    // Later, if user opens the Hardware tab, a direct call wakes CHL automatically.
    // Note: this first wake-up call takes longer because providers initialize on demand.
    let snap = monitor.read_all()?;
    assert_eq!(monitor.state(), MonitorState::Active);
    println!("CPU: {}", snap.cpu.info.name);

    // Put it back to sleep once the user closes the tab.
    monitor.set_state(MonitorState::Inactive)?;
    Ok(())
}
```

### 2. Stay `Active` and use `clear_caches()` to force fresh reads without cold-init

```rust
use chromatic_hardware::{MonitorConfig, MonitorState, SharedMonitor};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let monitor = SharedMonitor::with_config(MonitorConfig::low_memory_profile())?;
    assert_eq!(monitor.state(), MonitorState::Active);

    // First poll warms providers and populates latest_snapshot().
    let snap = monitor.read_all()?;
    println!("RAM used: {} bytes", snap.memory.used_physical_bytes);

    // Drop cached snapshots & latest_snapshot() while keeping providers armed:
    // does NOT call EmptyWorkingSet and does NOT reset open circuit breakers.
    monitor.clear_caches();
    assert!(monitor.latest_snapshot().is_none());

    // Next poll hits live providers with zero cold-init stall.
    let _fresh = monitor.read_all()?;
    Ok(())
}
```
