# Changelog

All notable changes to **CHL (Chromatic Hardware Library)** are documented in this file.

## [1.1.0-beta.2] — Single-Spawn Parallel Polling & GPU Thread-Churn Finding (`beta` branch)

Autonomous performance iteration 2 removing redundant storage thread spawn/join in `poll_all_categories()`. Nested thread spawning inside `WindowsGpuProvider::read()` was benchmarked, showed a +31.7% regression (`gpu()` `1.160 ms` → `1.528 ms`, `lean` `1.498 ms` → `3.132 ms`), and was reverted immediately. (`stable` and `CHL-PIO` remain at `v1.0.1`.)

### Changed & Measured (Windows 11 Release, i5-12600KF + RX 570 8GB)
- **Single-spawn `poll_all_categories()` (`src/monitor/mod.rs`)**: Keeps only the GPU worker thread while running `storage` (`0.143 ms`) + `network` (`0.123 ms`) + `cpu`/`memory`/`system`/`thermal` (`0.099 ms`) on the calling thread (~0.37 ms total, well under GPU ~1.19 ms).
- **`lean.read_all_shared()` p50**: `2.461 ms` (`v1.0.1`) → `1.498 ms` (`beta.1`) → **`1.427 ms`** (`min: 1.317 ms`, **1.72x faster** than `v1.0.1`).
- **`monitor.read_all()` fresh min**: `1.955 ms` (`v1.0.1`) → `1.402 ms` (`beta.1`) → **`1.357 ms`** (`p50: 1.556 ms`, `p99: 2.407 ms` vs `16.345 ms` in `v1.0.1`).
- **`read_all_shared()` Arc hit**: **`0.000 ms` (< 1 µs)** — >2,600x faster than fresh `v1.0.1`.
- **`10 Hz` smart cache CPU**: `0.191%` (`v1.0.1`) → **`0.095%`**.
- **Low-Mem Profile cold init**: `8.67 ms` (`v1.0.1`) → **`8.05 ms`**.
- **Hardware ceiling conclusion**: Fresh Windows `read_all()` is now bounded by kernel/driver latency inside `gpu()` (`~1.16–1.19 ms`, PDH + `atiadlxx.dll`). Sub-microsecond (`> 100x`) caller latency is already achieved via `SharedMonitor` / `MonitorLoop` background polling serving `Arc<HardwareSnapshot>`.

## [1.1.0-beta.1] — Parallel Provider Polling Engine (`beta` branch)

Autonomous performance iteration 1 targeting fresh `read_all()` latency by parallelizing heavy OS providers (`gpu`, `storage`, `network`) with zero persistent threads or extra idle RAM. (`stable` and `CHL-PIO` remain at `v1.0.1`.)

### Changed
- **Parallel `read_all_shared()` (`src/monitor/mod.rs`)**: Added `poll_all_categories()` using `std::thread::scope` to execute `gpu` and `storage` concurrently with `network` + `cpu`/`memory`/`system`/`thermal` whenever multiple heavy categories have expired caches and closed circuit breakers. Preserves exact `ProviderBreaker`, `MonitorMetrics`, and per-category cache semantics.

## [1.0.1] — 1-Line Category Functions, `Display` & Docs Cleanup (`stable` branch)

Additive ergonomics patch promoting `v1.0.1-beta.1` to `stable` (zero breaking changes; `stable`, `beta`, and `CHL-PIO` aligned at `v1.0.1`).

### Added & Cleaned
- **1-line category functions (`src/easy.rs`, root & `prelude::*`)**: Added `cpu()`, `memory()`, `gpu()`, `storage()`, `network()`, `system()`, and `thermal()` backed by the lock-free post-init global `SharedMonitor`.
- **Human-readable `fmt::Display` (`src/types/hardware/display.rs`)**: Implemented `Display` for `CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `QuickSummary`, and `HardwareSnapshot`. Unavailable (`None`) values are omitted cleanly instead of fabricating `0.0`.
- **Docs cleanup (`README.md`, `README.es.md`, `docs/README.md`)**: Removed stale `0.5.1 → 0.6.0` breaking-changes section and updated branch/roadmap entries through `v1.0.0` / `v1.0.1-beta.1`.

## [1.0.0] — Pure-Rust, Zero-Driver Hardware Monitoring for Windows & Linux (`stable` branch)

First stable **`1.0.0`** release of **CHL (`chromatic-hardware`)**, promoting `v1.0.0-rc.1` and `v1.0.0-rc.2` into `stable` with `default = ["prometheus"]`, pure user-mode defaults, and zero new dependencies. All three branches (`stable`, `beta`, and `CHL-PIO`) are aligned at `v1.0.0`.

### Highlights (`0.9.0` → `1.0.0`)
- **Ultra-simple 1-line API (`src/easy.rs`)**: `chromatic_hardware::quick()`, `snapshot()`, and `watch(interval)` backed by a lock-free post-init global `OnceLock<Arc<SharedMonitor>>` (transient init errors never cached). Re-exported at the crate root and in `prelude::*`. *(For larger services requiring isolated circuit breakers or custom intervals, use `SharedMonitor::with_config` explicitly.)*
- **Typed SMBIOS inventory (`HardwareIdentity`, `windows/system.rs`, `types/hardware/enums.rs`)**:
  - `MemoryModuleInfo` (**SMBIOS Type 17**): locator, capacity (with `0x7FFF` / reserved bit 31 handling), `MemoryType` (`#[non_exhaustive]` enum), configured/rated MT/s, manufacturer, part number.
  - `CoolingDeviceInfo` (**SMBIOS Type 27**): `CoolingDeviceType` (`#[non_exhaustive]` enum), nominal RPM, description.
  - `PowerSupplyInfo` (**SMBIOS Type 39**): name, manufacturer, model/part number, max output Watts (filters empty firmware stubs).
  - Explicitly documented as populated via SMBIOS on Windows (empty on unprivileged Linux user-mode).
- **Linux `hwmon` power sensors (`ThermalSnapshot::power_sensors`, `linux/thermal.rs`)**: Scans `power*_input` / `power*_average` (µW → W, `SensorUnit::Watts`, e.g., `corsair-psu`) and includes them in `flatten_category_sensors()`, `HardwareSnapshot::sensor()`, and `has_sensor_errors()`.
- **Marketing & launch kit (`docs/LAUNCH_AND_MARKETING.md`)**: Ready-to-use launch templates (`r/rust`, `Show HN`, *This Week in Rust*, `Lobste.rs`, Discord, X/Bluesky) and positioning vs LibreHardwareMonitor / `sysinfo`.
- **Hardened core inherited from `v0.9.0`**: `SharedMonitor` (DCL, lock-free fast path, poison recovery clearing internal + published caches), `MonitorLoop` (reentrancy-safe `catch_unwind` callbacks, `on_error`/`poll_error_count`, `stop()` unblocks `recv()`, post-`stop()` `subscribe()` returns `Disconnected`), strong `#[non_exhaustive]` enums & `AdapterId`, `ProviderSet::builder()`, cgroups v1/v2 ancestor walk, multi-socket RAPL, and unified Win/Linux NVML throttle decoding.

### User-Mode Scope & Platform Limits
- **Linux RAPL (`/sys/class/powercap`)**: Reading `energy_uj` typically requires elevated read permissions; when restricted, CHL reports `ReadingStatus::AccessDenied` instead of fabricating `0 W`.
- **Windows CPU frequency & motherboard sensors**: Default user-mode (no custom Ring-0 driver, anti-cheat/Defender safe) exposes OS-nominal CPU clocks under HWP and does **not** expose Super-I/O chips, VRM voltages, chassis fan RPMs, or CPU package power without opt-in `experimental-pawnio` (available on the `CHL-PIO` branch).

## [1.0.0-rc.2] — Linux CI Fix, Typed SMBIOS Enums & Lock-Free `easy` Fast Path (`beta` branch)

Fixes the Linux `dead_code` blocker from `v1.0.0-rc.1`, replaces the last two stringly-typed SMBIOS fields with `#[non_exhaustive]` enums before `v1.0.0`, tightens SMBIOS Type 17/39 parsing, and removes per-call mutex locking from `easy::quick()` / `snapshot()`. (`stable` remains at `v0.9.0`; `CHL-PIO` is synced with `v0.9.0`.)

### Breaking Changes (`1.0.0-rc.1` → `1.0.0-rc.2`)
- **`MemoryModuleInfo::memory_type`**: Changed from `Option<String>` to `MemoryType` (`#[non_exhaustive]`, `Display`, `Default`, optional `serde`).
- **`CoolingDeviceInfo::device_type`**: Changed from `String` to `CoolingDeviceType` (`#[non_exhaustive]`, `Display`, `Default`, optional `serde`).

### Fixed & Improved
- **Linux CI (`linux/thermal.rs`)**: Marked `read_hwmon_power_sensors_in` as `#[cfg(test)]` (resolves `clippy -D warnings` `dead_code` error on Linux).
- **SMBIOS parsing (`windows/system.rs`, `types/hardware/mod.rs`)**:
  - Type 17 `size_raw == 0x7FFF` returns `None` when `formatted_len < 0x20` and masks reserved bit 31 (`& 0x7FFF_FFFF`) on Extended Size.
  - Type 39 skips empty firmware stubs where all four fields are `None`.
  - Documented on `HardwareIdentity::{memory_modules, power_supplies, cooling_devices}` that these are populated on Windows SMBIOS and remain empty on unprivileged Linux user-mode.
- **Lock-free fast path (`src/easy.rs`)**: Switched `GLOBAL_MONITOR` to `OnceLock<Arc<SharedMonitor>>` + `INIT_LOCK: Mutex<()>` so calls after initialization take zero locks while transient init errors remain uncached.

## [1.0.0-rc.1] — 1-Line API, SMBIOS RAM/PSU/Cooling, `hwmon` Power & Launch Kit (`beta` branch)

Release candidate for `v1.0.0`, keeping `default = ["prometheus"]` pure user-mode with zero new crate dependencies. (`stable` remains at `v0.9.0`; `CHL-PIO` is synced with `v0.9.0`.)

### Added
- **Ultra-simple 1-line API (`src/easy.rs`)**: Added `quick()`, `snapshot()`, and `watch(interval)` backed by a lazy process-wide `SharedMonitor` (re-exported at the crate root and in `prelude::*`). Transient initialization errors are never permanently cached.
- **Richer firmware hardware identity (`HardwareIdentity`, `windows/system.rs`)**:
  - Added `MemoryModuleInfo` (**SMBIOS Type 17**: locator, capacity, DDR/LPDDR type, configured/rated MT/s, manufacturer, part number).
  - Added `CoolingDeviceInfo` (**SMBIOS Type 27**: type classification, nominal RPM, description).
  - Added `PowerSupplyInfo` (**SMBIOS Type 39**: name, manufacturer, model/part number, max output Watts).
- **Linux `hwmon` power sensors (`ThermalSnapshot::power_sensors`, `linux/thermal.rs`)**: Scans `power*_input` / `power*_average` (µW → W, `SensorUnit::Watts`, e.g., digital PSUs like `corsair-psu`) and includes them in `flatten_category_sensors()`, `HardwareSnapshot::sensor()`, and `has_sensor_errors()`.
- **Marketing & launch kit (`docs/LAUNCH_AND_MARKETING.md`)**: Ready-to-use launch copy for `r/rust`, `Show HN`, *This Week in Rust*, `Lobste.rs`, Discord, and X/Bluesky plus positioning vs LibreHardwareMonitor / `sysinfo` and benchmark/demo checklist.

## [0.9.0] — Pre-1.0 API Freeze, Concurrency Hardening & Cross-Platform Parity (`stable` branch)

Consolidated promotion of `v0.9.0-beta.1` through `v0.9.0-beta.6` into `stable` (`default = ["prometheus"]`, pure user-mode, zero new dependencies, zero `experimental-pawnio` enabled by default).

### Breaking Changes (`0.8.0` → `0.9.0`)
- **`MemorySnapshot`**: Replaced ambiguous pagefile/virtual fields with explicit `swap_total_bytes`, `swap_available_bytes`, `process_virtual_total_bytes`, and `process_virtual_available_bytes` (all `Option<u64>`). Linux returns `ChlError::ProviderFailed` if `/proc/meminfo` is missing or reports `MemTotal: 0`.
- **Strong `#[non_exhaustive]` enums & identifiers**: Added `AdapterId` (`WindowsLuid`, `PciBdf`, `InterfaceIndex`, `LocalIndex`, `Unknown`), `BusType` (incl. `Spaces`, `Ufs`), `DriveType`, `NetworkInterfaceType` (incl. `Ppp`, `Bond`, `Bridge`, `Cellular`), `BatteryChargeState`, and `ThrottleReason` (incl. `HardwareSlowdown`). `SensorId.0` is now private (`AsRef<str>` + `Borrow<str>`).
- **Removed sentinel `0`/`false` fields**: `CpuSnapshot::per_core_frequency_mhz: Vec<Option<u32>>`, `CpuInfo::topology_available: bool` (no fabricated 1-core fallback), `GpuAdapterInfo::{vendor_id, device_id, shared_memory_total_bytes}` as `Option<_>`, `BatteryInfo::has_battery: Option<bool>` + `charge_state`, and `NvmeHealthInfo::try_new(...)` (removed `Default`).
- **Providers & constructors**: Replaced 7-argument `ProviderSet::new(...)` with `ProviderSet::builder()`; unified `HardwareMonitor::with_providers` and `SharedMonitor::with_providers` to return `Result<Self, ChlError>`; `GpuProvider::read_gpu_processes` and `top_gpu_processes` return `Result<Vec<GpuProcessMemory>, ChlError>`.
- **`MonitorLoop::spawn` / `SharedMonitor::spawn_loop`**: Return `Result<MonitorLoop, ChlError>`.

### Added & Hardened
- **`MonitorLoop` & `MonitorSubscription` (`monitor/loop_runner.rs`)**: Managed background polling thread with bounded `sync_channel` subscriptions, reentrancy-safe `on_alert`/`on_error` callbacks wrapped in `catch_unwind`, `poll_error_count()`, clean `stop()` (unblocks `recv()` and preserves handle on callback self-stop), and immediate `Disconnected` return when subscribing after `stop()`.
- **`SharedMonitor` (`monitor/shared.rs`)**: Mutex poison recovery now clears both internal provider caches and published snapshot/summary caches (`clear_published_caches()`); unified lock order (`inner` → `latest_snapshot` → `latest_summary`); `quick_summary()` cache hits do not inflate `metrics.read_all`; immutable lock-free `capabilities()`.
- **Pre-1.0 telemetry & alerts**:
  - Extended battery stats (`power_watts`, `voltage_volts`, `cycle_count`, `health_percent`) with single-pass Linux sysfs parsing separating µWh (`energy_full`) and µAh (`charge_full`), and `cycle_count == 0` mapped to `None`.
  - CPU & GPU throttling (`CpuSnapshot::thermal_throttle_count` with cached `physical_package_id` / `thermal_throttle_supported` and pre-open `pkg_seen` dedup; `GpuAdapterInfo::throttle_reasons` via unified Win/Linux `decode_nvml_throttle_reasons` with `0x08` → `HardwareSlowdown`; confirmed `Warning` alerts on GPU thermal throttling).
  - Container limits (`ContainerLimits`, `SystemSnapshot`) from cgroup v2 (ancestor walk up to `/sys/fs/cgroup`, max 32 levels; returns `None` without real limits) and cgroup v1 fallback (`cpu` only, preserving `memory_current_bytes`).
  - Linux `hwmon` chassis fans (`RPM`) and voltages (`V`) on `ThermalSnapshot`, included in `flatten_category_sensors()`, `HardwareSnapshot::sensor()`, and `has_sensor_errors()`.
- **Ergonomics, hygiene & MSRV**: Added `GpuSnapshot::primary_adapter()`, `to_prometheus_into(&mut String)`, `QuickSummary::to_prometheus_into(&mut String)`, Windows MSRV 1.88 `__cpuid` fix, `cargo-semver-checks` CI matrix, and monolith splits (`hardware/`, `monitor/`, `storage/`, `tests/`).

### User-Mode Scope & Platform Limits
- **Linux RAPL (`/sys/class/powercap`)**: Reading `energy_uj` typically requires root/read permissions; without them CHL reports `AccessDenied` instead of fabricating `0 W`.
- **Windows CPU frequency & thermals**: Under default user-mode (no Ring-0 driver), HWP/boost live frequencies are OS-nominal only, and Super-I/O / motherboard VRM / chassis fan RPMs are not exposed without a kernel driver.

## [0.9.0-beta.6] — Stabilization Patch: `MonitorLoop::stop()`, Cgroups Edge Cases & Docs (`beta` branch)

Stabilization release with **zero breaking changes**, closing the remaining bug and edge cases from the `v0.9.0-beta.5` external audits. (`stable` remains at `v0.8.0`.)

### Fixed & Improved
- **`MonitorLoop::stop()` (`monitor/loop_runner.rs`)**:
  - Clears `subscribers` after joining the worker so `MonitorSubscription::recv()` unblocks with `Disconnected` even while `MonitorLoop` stays in scope.
  - Takes the `JoinHandle` only when called from outside the worker thread, so a subsequent `stop()`/`Drop` on another thread still joins the worker cleanly.
  - Clarified callback contract docs on `on_alert`, `on_error`, and `stop`.
- **Linux cgroups (`linux/parsers.rs`, `linux/system.rs`)**:
  - `parse_proc_self_cgroup` matches `ctrl == "cpu"` only (a separate `cpuacct` hierarchy no longer overwrites `v1_cpu`).
  - `read_linux_container_limits_in` walks cgroup v2 ancestor directories up to `/sys/fs/cgroup` (bounded to 32 levels) when the leaf reports `"max"` (systemd slices / Kubernetes pods).
  - Cgroup v1 fallback preserves `memory_current_bytes` when a CPU quota is set without a finite memory limit.
- **Linux `thermal_throttle` (`linux/cpu.rs`)**: Checks `pkg_seen.contains(&pkg_id)` before opening `package_throttle_count`, saving `N - sockets` syscalls per poll on multi-thread CPUs.
- **Docs (`types/hardware/enums.rs`)**: Clarified `ThrottleReason::PowerCap` doc comment to distinguish it from `ThrottleReason::HardwareSlowdown`.

## [0.9.0-beta.5] — `MonitorLoop` Hardening, Thermal Contract, Cgroups & NVML Unification (`beta` branch)

Fixes every blocking issue and Linux efficiency item surfaced by the `v0.9.0-beta.4` external audits, with zero new dependencies. (`stable` remains at `v0.8.0`.)

### Breaking Changes (`0.9.0-beta.4` → `0.9.0-beta.5`)
- **`MonitorLoop::spawn` / `SharedMonitor::spawn_loop`**: Now return `Result<MonitorLoop, ChlError>` instead of silently swallowing thread-spawn failures.
- **`ThrottleReason::HardwareSlowdown`**: Added explicit variant for `nvmlClocksThrottleReasonHwSlowdown` (`0x08`), which is no longer misreported as `ThrottleReason::PowerCap` (`ThrottleReason` is `#[non_exhaustive]`).

### Fixed & Improved
- **`MonitorLoop` hardening (`monitor/loop_runner.rs`)**:
  - Clones `Arc<dyn Fn(...) + Send + Sync>` callbacks and releases the mutex before invoking them, preventing reentrant deadlocks when callbacks call `on_alert()` or `stop()`.
  - Isolates panics inside user callbacks with `catch_unwind(AssertUnwindSafe(...))` so one panicking callback never kills subsequent alerts or the worker thread.
  - Added `on_error(...)` and `poll_error_count()` so `monitor.read_all()` failures are observable instead of silently dropped.
  - `stop()` skips self-`join()` if called from inside a callback running on the worker thread.
  - All internal locks recover via `.unwrap_or_else(|e| e.into_inner())`.
- **`SharedMonitor` poison recovery (`monitor/shared.rs`)**: On mutex poison recovery, clears both internal provider caches and published snapshot/summary caches (`clear_published_caches()`).
- **`ThermalSnapshot::{fans, voltages}` contract (`monitor/mod.rs`, `types/hardware/mod.rs`)**: `flatten_category_sensors()`, `HardwareSnapshot::sensor()`, and `HardwareSnapshot::has_sensor_errors()` now include `thermal.fans` and `thermal.voltages`.
- **Unified NVML throttle decoding (`types/hardware/enums.rs`, `windows/vendor/nvidia/nvml.rs`, `linux/nvml.rs`)**: Removed duplicated `decode_nvml_throttle_reasons` from `windows/vendor/mod.rs`; both Windows and Linux share a single decoder mapping `0x08` → `HardwareSlowdown`, `0x20 | 0x40` → `Thermal`, `0x80` → `CurrentLimit`, and unmapped non-zero bits → `Unknown`.
- **Linux cgroups, battery & `thermal_throttle` caching (`linux/parsers.rs`, `linux/system.rs`, `linux/cpu.rs`)**:
  - `parse_cgroup_v2_limits()` now returns `None` when neither `memory.max` nor `cpu.max` imposes a real limit (no false positive on bare-metal hosts).
  - Resolves actual `/proc/self/cgroup` paths for cgroup v2 and falls back to cgroup v1 `memory` + `cpu`/`cpu,cpuacct` (`cpu.cfs_quota_us` / `cpu.cfs_period_us`).
  - Merged extended battery stats into a single sorted `fs::read_dir` pass, separated µWh (`energy_full`) from µAh (`charge_full`) health math, and treated `cycle_count == 0` as `None`.
  - Cached per-core `physical_package_id` in `LinuxCpuProvider::new()` and gated `thermal_throttle` sysfs probing with `thermal_throttle_supported: Option<bool>` (reset on `clear_caches()`).

## [0.9.0-beta.4] — Micro-fixes, Monolith Split & Pre-1.0 Features (`beta` branch)

Completes the pre-1.0 feature set and splits all four monolith files into cohesive submodules with zero new dependencies. (`stable` remains at `v0.8.0`.)

### Micro-fixes & Architecture Split
- **`src/sensors/memory.rs`**: Removed orphan `ID_PAGEFILE_TOTAL` and `ID_PAGEFILE_AVAILABLE` constants.
- **`linux/parsers.rs` & `linux/cpu.rs`**: `parse_proc_cpuinfo("")` now returns `0/0/0` (no 1-core fabrication) and `LinuxCpuProvider::new()` computes `topology_available = physical_cores > 0 && logical_processors > 0`.
- **Poison recovery (`monitor/shared.rs`)**: `SharedMonitor::lock()` clears caches on mutex poison recovery so partial state cannot leak across polls.
- **Removed `.expect()` from `monitor/mod.rs`**: Zero `.expect()` calls remain in non-test `src/`.
- **Monolith splits (100% public API preserved)**:
  - `src/types/hardware.rs` → `src/types/hardware/{mod.rs, enums.rs, prometheus.rs}`.
  - `src/monitor.rs` → `src/monitor/{mod.rs, alerts.rs, shared.rs, loop_runner.rs}`.
  - `src/providers/windows/storage.rs` → `src/providers/windows/storage/{mod.rs, ioctl.rs}`.
  - `src/tests.rs` → `src/tests/{mod.rs, linux.rs, windows_and_api.rs}`.

### New Pre-1.0 Features
- **`MonitorLoop` & `MonitorSubscription` (`monitor/loop_runner.rs`)**: Managed background polling thread with bounded `sync_channel` subscriptions (`try_send`, auto-pruning dead receivers), `on_alert` callbacks, and clean condvar-based `stop()`/`Drop`. Convenience `SharedMonitor::spawn_loop(interval)`.
- **Extended Battery Telemetry (`BatteryInfo`, `linux/system.rs`)**: Added `power_watts`, `voltage_volts`, `cycle_count`, and `health_percent` (`full / design * 100.0`).
- **CPU & GPU Throttling (`ThrottleReason`, `CpuSnapshot`, `GpuAdapterInfo`, NVML Win+Linux)**: Added `CpuSnapshot::thermal_throttle_count` (Linux `thermal_throttle`), `GpuAdapterInfo::throttle_reasons` (NVML `nvmlDeviceGetCurrentClocksThrottleReasons`), and confirmed `AlertSeverity::Warning` alerts on GPU thermal throttling.
- **Container Limits (`ContainerLimits`, `SystemSnapshot`, `linux/parsers.rs`)**: Added cgroup v2 (`memory.max`, `memory.current`, `cpu.max`) and cgroup v1 memory limit parsing.
- **Linux `hwmon` Chassis Fans & Voltages (`ThermalSnapshot`, `SensorUnit::Volts`, `linux/thermal.rs`)**: Added `fans` (RPM) and `voltages` (V) vectors scanned from `/sys/class/hwmon/hwmon*`.

## [0.9.0-beta.3] — MSRV 1.88 Windows Fix & Semantic Contract Hardening (`beta` branch)

Fixes the Rust 1.88 Windows MSRV build failure from CI run #51 and resolves every semantic, sensor-alignment, and builder ergonomics issue surfaced by the two `v0.9.0-beta.2` audits. (`stable` remains at `v0.8.0`.)

### Breaking Changes (`0.9.0-beta.2` → `0.9.0-beta.3`)
- **`ProviderSet`**: Removed 7-argument positional `ProviderSet::new(...)`; `ProviderSetBuilder` setters now take `impl <Trait> + 'static` (boxing internally).
- **`CpuInfo::topology_available: bool`**: Added explicit availability flag; Windows and Linux no longer fabricate `1`-core topologies when OS queries fail (`0` + `topology_available: false`).
- **`NvmeHealthInfo::try_new(...)`**: Replaced `NvmeHealthInfo::new(...)` with validated `Result<Self, ChlError>` checking `available_spare_percent <= 100`, `available_spare_threshold_percent <= 100`, and `temperature_celsius.is_none_or(f64::is_finite)`.
- **Removed `BusType::from_label`** (internal): `classify_linux_bus_type` returns `BusType` directly (`BusType::Unknown` instead of `"Block"`).

### Fixed & Added
- **MSRV 1.88 Windows (`windows/cpu.rs`)**: Wrapped all three `__cpuid` calls in `#[allow(unused_unsafe)] unsafe { ... }` so Rust 1.88 compiles cleanly without `unused_unsafe` warnings on newer toolchains.
- **Bus & interface enums (`types/hardware.rs`, `windows/storage.rs`, `windows/network.rs`, `linux/network.rs`)**:
  - Added `BusType::Spaces` (Windows code `16`, previously misclassified as `RAID`) and `BusType::Ufs` (code `19`).
  - Added `NetworkInterfaceType::Ppp` (Windows code `23`, previously misclassified as `Tunnel`) and `NetworkInterfaceType::Bond` (Linux).
  - Mapped Windows `IF_TYPE_BRIDGE` (`209`) → `Bridge` and `243 | 244` → `Cellular`.
  - Restored `DriveType::RamDisk` display string `"RAM Disk"`.
- **Memory & sensor alignment (`sensors/memory.rs`, `linux/memory.rs`, `linux/parsers.rs`, `windows/memory.rs`)**:
  - Added `ID_SWAP_TOTAL` / `ID_SWAP_AVAILABLE`; Linux emits swap sensors only when `Some(...)` and no longer emits `ID_VIRTUAL_*` or `ID_PAGEFILE_*`. `LinuxMemInfo::{swap_total_bytes, swap_free_bytes}` changed to `Option<u64>`.
  - Windows computes `commit_limit_bytes` fallback before emitting `ID_COMMIT_LIMIT` and stops emitting misleading `ID_PAGEFILE_*` sensors.
- **Linux network & storage (`linux/network.rs`, `linux/storage.rs`)**:
  - Missing/zero `ifindex` now maps to `AdapterId::Unknown` with a non-colliding FNV-1a sensor key; emits `Unavailable` download/upload on first sample and emits `iface_errors_id`.
  - `enumerate_mounted_volumes()` derives `DriveType` from `/sys/block/<dev>/removable` instead of hardcoding `DriveType::Fixed`.
  - `DiskHealthInfo::status` now matches `predict_failure_status` (`ReadingStatus::Unsupported`) on Linux.
- **`SharedMonitor` & alerts (`monitor.rs`)**:
  - `quick_summary()` cache hits no longer inflate `metrics.read_all`.
  - `capabilities()` reflects `MonitorConfig` (`enable_vendor_telemetry`, `enable_smart_probe`) and is precomputed immutably on `SharedMonitor` (lock-free).
  - Neutralized `kernel_nonpaged_bytes` alert wording for Windows + Linux.
- **Zero-alloc & polish**: Added `QuickSummary::to_prometheus_into(&mut String)`, `impl Borrow<str> for SensorId`, `fold`-based CPU frequency averaging without temporary `Vec`, `saturating_add` in Windows `read_gpu_processes`, bitmask check on Windows `BatteryFlag`, clarified `AdapterId` stability docs, added `Cargo.toml` `exclude` for internal audit docs, and expanded `cargo-semver-checks` CI matrix to `ubuntu-latest` + `windows-latest`.

## [0.9.0-beta.2] — Pre-1.0 SemVer Freeze, Cross-Platform Types & Critical Bug Fixes (`beta` branch)

Resolves all pre-1.0 API/SemVer traps, cross-platform semantic ambiguities, sentinel `0`/`false` fields, and concrete Windows/Linux bugs identified in external audits and Omni Router review. (`stable` remains at `v0.8.0`.)

### Breaking Changes (`0.9.0-beta.1` → `0.9.0-beta.2`)
- **`MemorySnapshot`**: Replaced ambiguous `total_pagefile_bytes` / `available_pagefile_bytes` / `total_virtual_bytes` / `available_virtual_bytes` with explicit `swap_total_bytes`, `swap_available_bytes`, `process_virtual_total_bytes`, and `process_virtual_available_bytes` (all `Option<u64>`). Linux now returns `ChlError::ProviderFailed` if `/proc/meminfo` is missing or reports `MemTotal: 0`.
- **Strong `#[non_exhaustive]` enums & identifiers**:
  - Added `AdapterId` (`WindowsLuid`, `PciBdf`, `InterfaceIndex`, `LocalIndex`, `Unknown`), replacing raw `u64` `luid` on `GpuAdapterInfo::id`, `GpuProcessMemory::adapter_id`, and `NetworkInterfaceInfo::id`.
  - Added `BusType`, `DriveType`, `NetworkInterfaceType`, and `BatteryChargeState` (all `#[non_exhaustive]`, `Display`, optional `serde`).
- **Removed remaining sentinel `0`/`false` fields**:
  - `CpuSnapshot::per_core_frequency_mhz`: `Vec<Option<u32>>`.
  - `GpuAdapterInfo`: `vendor_id: Option<u32>`, `device_id: Option<u32>`, `shared_memory_total_bytes: Option<u64>`.
  - `BatteryInfo`: `has_battery: Option<bool>`, `charge_state: BatteryChargeState` + `is_charging(&self) -> bool`.
  - `NvmeHealthInfo`: removed `Default` derive (no fake healthy `0` default); added `NvmeHealthInfo::new(...)`.
- **`SensorId`**: Made `.0` private; added `AsRef<str>`.
- **`ProviderSet` & constructors**: Added `ProviderSet::builder()` / `ProviderSetBuilder`. Unified `HardwareMonitor::with_providers` and `SharedMonitor::with_providers` to return `Result<Self, ChlError>` (removing `try_with_providers`).
- **`GpuProvider::read_gpu_processes` & `top_gpu_processes`**: Now return `Result<Vec<GpuProcessMemory>, ChlError>`.

### Added, Fixed & CI
- **`HardwareCapabilities` & `to_prometheus_into(&mut String)`**: Added `monitor.capabilities()` and zero-alloc buffer-reusing Prometheus formatter.
- **`GpuSnapshot::primary_adapter()`**: Prefers discrete/higher-VRAM physical GPUs on hybrid/Optimus laptops.
- **`windows/gpu.rs`**: Moved `last_engine_scan` update after `samples_collected() >= 2`, added `is_finite()` guards before `as u64` / engine accumulation, and emitted `Unavailable` instead of `Ok(0)` when total VRAM/shared memory is `0`.
- **`monitor.rs`**: Unified lock order (`latest_snapshot` → `latest_summary`) in `SharedMonitor::clear_published_caches()`; counted `quick_summary()` fast-path hits in `fast_path_hits`.
- **`linux/nvml.rs` & `linux/gpu.rs`**: Added individual `// SAFETY:` comments for all `transmute` calls and bounded 30 s retry backoff for NVML probing.
- **`windows/vendor/amd/adl.rs`**: Recovered poisoned `ADL_ALLOCS` mutex and serialized allocation-growth tests via `ADL_TEST_MUTEX`.
- **`windows/storage.rs`**: Validated `bytes_returned >= size_of::<STORAGE_PREDICT_FAILURE>()` in `query_predict_failure`; raised drive scan ceiling from 16 to 64 with early stop after 8 consecutive misses past index 15.
- **`.github/workflows/ci.yml`**: Expanded MSRV `1.88` matrix to `ubuntu-latest` + `windows-latest`; pointed `cargo-semver-checks` at `baseline-rev: v0.8.0` with `fetch-depth: 0`.

## [0.9.0-beta.1] — Pre-1.0 API Polish, FFI `// SAFETY:` & CI Gates (`beta` branch)

Prepares CHL for the `v1.0.0` freeze by converting the last two sentinel-`0` public fields to `Option<u64>`, completing FFI `// SAFETY:` annotations, removing manual lock acquisition from ADL2 tests, expanding live Linux integration tests, and adding MSRV + `cargo-semver-checks` jobs to CI. (`stable` remains at `v0.8.0`.)

### Breaking Changes (`0.8.0` → `0.9.0-beta.1`)
- **`GpuAdapterInfo::dedicated_vram_total_bytes`**: Changed from `u64` to `Option<u64>` (`None` when unreported instead of `0`).
- **`SystemSnapshot::uptime_seconds`**: Changed from `u64` to `Option<u64>` (`None` when `/proc/uptime` is unavailable instead of `0`).

### Hardening, CI & Tests
- **FFI `// SAFETY:` & turbofish (`windows/vendor/nvidia/nvml.rs`, `windows/cpu.rs`)**: Added explicit `// SAFETY:` comments and turbofish `core::mem::transmute::<*mut c_void, ...>()` annotations across all Windows NVML symbol loads and the `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX::Size` read.
- **ADL2 test hygiene (`windows/vendor/amd/adl.rs`)**: Updated `adl_repeated_adapter_refresh_has_no_allocation_growth` to call `invalidate_adapter_cache()` + `read_adapters()` without manually acquiring `ADL_LOCK`.
- **CI gates (`.github/workflows/ci.yml`)**: Added `msrv` (`1.88`) and `semver` (`cargo-semver-checks-action`, `continue-on-error: true` during `0.x` beta) jobs.
- **Linux integration tests (`tests/linux_integration.rs`)**: Expanded from 2 to 6 tests covering `SharedMonitor`, `quick_summary()`, `read_selected()` + Prometheus filtering, `clear_caches()` repeated polling, and live `uptime_seconds.is_some()` / memory counters.
- Updated `examples/detailed_report.rs`, `examples/dump_hardware.rs`, `tests/windows_integration.rs`, and `src/tests.rs` for `Option<u64>`.

## [0.8.0] — Linux Parity & Production Fixes (`stable` branch)

Consolidates `v0.8.0-beta.1` and `v0.8.0-beta.2` into `stable`. Zero breaking public API changes; verified on Windows and Ubuntu 24.04.5 LTS Linux (GitHub Codespaces).

### Added & Fixed (Linux Production & Parity)
- **Snap `/dev/loop*` & bind-mount filtering (`linux/storage.rs`)**: `filter_proc_mount_entries()` excludes `/dev/loop*`, `squashfs`, and duplicate bind-mounts of the same block device.
- **USB-C PD `ac_online` OR-accumulation (`linux/system.rs`)**: Multiple `Mains` entries (`AC` + `ucsi-source-psy-USBC*`) accumulate with logical OR so unplugged USB-C ports never overwrite an active charger.
- **`LinuxStorageProvider` hot-plug pruning, 50 ms window, bus types, latency & sort (`linux/storage.rs`, `linux/parsers.rs`)**: Added `poll_seq`-based `prev_stats.retain(...)`, 50 ms rate window, `NVMe`/`MMC`/`VirtIO`/`SATA`/`SAS`/`USB` detection, `health.status = Ok` when temperature exists, `avg_latency_ms` from `/proc/diskstats`, and natural sort (`natural_cmp`).
- **Proprietary NVIDIA NVML on Linux (`linux/nvml.rs`, `linux/gpu.rs`)**: Pure-Rust `libc::dlopen("libnvidia-ml.so.1")` loader with RAII `DlHandle` (`dlclose` on every exit path), explicit turbofish `transmute` annotations, and `pci.bus_id` parsing for SR-IOV/VF `func != 0`.
- **Full `amdgpu` hwmon, PCI BDF `luid` & deduplicated GPU processes (`linux/gpu.rs`)**: Added `temp2_input` (hotspot), `temp3_input` (memory), `pwm1`/`pwm1_max` (`fan_speed_percent`), `freq1_input` (`core_clock_mhz`), `freq2_input` (`memory_clock_mhz`); natural numeric sort of `card<N>`; packed PCI BDF `luid`; and `read_gpu_processes()` filtering `/proc/<pid>/fd/*` to `/dev/dri` and deduplicating by `drm-client-id:` via `aggregate_drm_fdinfo_vram()`.
- **Error propagation (`linux/cpu.rs`, `linux/system.rs`)**: Propagated `/proc/stat` and `/proc` directory read failures as `ChlError::ProviderFailed`.
- **Virtual network interface classification (`linux/network.rs`)**: Classified `Wi-Fi`, `Bridge`, `Bond`, `Tunnel` (`tun_flags` / ARP `65534`), `Virtual`, and `Ethernet`.
- **CPU multicore caches, `efficiency_classes`, live fallback freq & cached `hwmon` (`linux/cpu.rs`)**: Grouped `cpu*/cache/index*` by distinct `shared_cpu_list` entries; populated `efficiency_classes` from `cpu_capacity`; re-read live `/proc/cpuinfo` `"cpu MHz"` when `cpufreq` is absent; cached CPU package temp `hwmon` path; gated test-only `read_cpu_package_temp_hwmon_in` under `#[cfg(test)]`.
- **Linux `handle_count` & `thread_count` (`linux/memory.rs`, `linux/parsers.rs`)**: Parsed `/proc/sys/fs/file-nr` and `/proc/loadavg`.
- **Thermal cached topology & natural sort (`linux/thermal.rs`)**: Cached discovered sensor descriptors and naturally sorted `hwmon<N>` / `thermal_zone<N>`.
- **Linux `clear_caches(&mut self)`**: Implemented on `LinuxCpuProvider`, `LinuxGpuProvider`, `LinuxStorageProvider`, `LinuxNetworkProvider`, and `LinuxThermalProvider`.

## [0.8.0-beta.2] — Linux CI, RAII `dlopen` & `fdinfo` Dedup Fixes (`beta` branch)

Fixes the 5 Linux `clippy -D warnings` errors, `dlopen` handle leak, DRM `fdinfo` double-counting/overhead, SR-IOV BDF `func != 0` matching, and multicore cache instance counts reported on `v0.8.0-beta.1` (`ca9bf53`). (`stable` remains at `v0.7.1`.)

### Fixed
- **Linux `clippy -D warnings` CI gate (`linux/cpu.rs`, `linux/nvml.rs`)**: Gated test-only `read_cpu_package_temp_hwmon_in` under `#[cfg(test)]` and added explicit turbofish type annotations on all `core::mem::transmute::<*mut c_void, ...>()` calls in `linux/nvml.rs`.
- **RAII `dlopen` handle guard (`linux/nvml.rs`)**: Wrapped the `libnvidia-ml.so.1` handle in `DlHandle` with `Drop` calling `libc::dlclose` so missing symbols or `nvmlInit_v2` failure never leak the handle; `nvmlShutdown()` still runs before `dlclose`.
- **DRM `fdinfo` deduplication & fast filtering (`linux/gpu.rs`)**: Checked `fs::read_link(/proc/<pid>/fd/<fd>)` starts with `/dev/dri` before reading `fdinfo`; parsed `drm-client-id:` and deduplicated via `aggregate_drm_fdinfo_vram()` so `dup()`ed FDs never double-count VRAM.
- **PCI BDF `func != 0` matching (`linux/nvml.rs`)**: Parsed `pci.bus_id` via `parse_pci_bdf_luid()` so SR-IOV/VF GPUs with `func != 0` match accurately (bitshift fallback only if `bus_id` is empty).
- **Multicore CPU cache counts (`linux/cpu.rs`)**: Grouped `/sys/devices/system/cpu/cpu*/cache/index*` across logical CPUs by distinct `shared_cpu_list` entries instead of hardcoding `count: 1`.

### Tests
- Extended `linux_v080_amdgpu_hwmon_bdf_and_fdinfo_parsers` to verify PCI BDF `func != 0`, `drm-client-id:` parsing, and `aggregate_drm_fdinfo_vram()` deduplication.

## [0.8.0-beta.1] — Linux Parity & Production Fixes (`beta` branch)

Closes the P0 Linux production bugs and P1 Linux parity gaps identified after `v0.7.1` (`stable` remains at `v0.7.1`). Zero breaking public API changes.

### Added & Fixed (P0 — Linux Production)
- **Snap `/dev/loop*` & bind-mount filtering (`linux/storage.rs`)**: Added `filter_proc_mount_entries()` to exclude `/dev/loop*`, `squashfs`, and duplicate bind-mounts of the same block device.
- **USB-C PD `ac_online` OR-accumulation (`linux/system.rs`)**: Multiple `Mains` entries (`AC` + `ucsi-source-psy-USBC*`) now accumulate with logical OR so an unplugged USB-C port never overwrites an active charger.
- **`LinuxStorageProvider` hot-plug pruning & 50 ms rate window (`linux/storage.rs`)**: Added `poll_seq`-based `prev_stats.retain(...)` and a 50 ms minimum sampling window matching CPU/Network.
- **Proprietary NVIDIA NVML on Linux (`linux/nvml.rs`, `linux/gpu.rs`)**: Added pure-Rust `libc::dlopen("libnvidia-ml.so.1")` loader querying name, PCI vendor/device/BDF, VRAM total/used, temperature, fan %, clocks, power (W), and utilization %.
- **Error propagation (`linux/cpu.rs`, `linux/system.rs`)**: Propagated `/proc/stat` and `/proc` directory read failures as `ChlError::ProviderFailed` instead of returning empty `Ok(...)` snapshots.

### Added & Fixed (P1 — Linux Parity vs Windows)
- **Full `amdgpu` hwmon, natural sort, PCI BDF `luid` & GPU processes (`linux/gpu.rs`)**: Added `temp2_input` (hotspot), `temp3_input` (memory), `pwm1`/`pwm1_max` (`fan_speed_percent`), `freq1_input` (`core_clock_mhz`), `freq2_input` (`memory_clock_mhz`); natural numeric sort of `card<N>`; packed PCI BDF `luid`; and `read_gpu_processes()` scanning `/proc/<pid>/fdinfo/*` for `drm-memory-vram` / `drm-pdev`.
- **Storage bus types, `health.status`, latency & natural sort (`linux/storage.rs`, `linux/parsers.rs`)**: Detected `NVMe`, `MMC`, `VirtIO`, `SATA`, `SAS`, `USB`; set `health.status = Ok` when temperature is available; parsed `ms_reading`/`ms_writing` from `/proc/diskstats` for `avg_latency_ms`; natural-sorted block names (`nvme2n1` before `nvme10n1`).
- **Virtual network interface classification (`linux/network.rs`)**: Classified `Wi-Fi`, `Bridge`, `Bond`, `Tunnel` (`tun_flags` / ARP `65534`), `Virtual`, and `Ethernet`.
- **CPU caches, `efficiency_classes`, live fallback freq & cached `hwmon` path (`linux/cpu.rs`)**: Populated `info.caches` and `info.efficiency_classes` from sysfs; re-read live `/proc/cpuinfo` `"cpu MHz"` when `cpufreq` is absent; cached discovered CPU package temp `hwmon` path.
- **Linux `handle_count` & `thread_count` (`linux/memory.rs`, `linux/parsers.rs`)**: Parsed `/proc/sys/fs/file-nr` and `/proc/loadavg`.
- **Thermal cached topology & natural sort (`linux/thermal.rs`)**: Cached discovered sensor descriptors and naturally sorted `hwmon<N>` / `thermal_zone<N>`.
- **Linux `clear_caches(&mut self)`**: Implemented on `LinuxCpuProvider`, `LinuxGpuProvider`, `LinuxStorageProvider`, `LinuxNetworkProvider`, and `LinuxThermalProvider`.

### Tests
- Added 4 cross-platform unit test groups covering Snap/loop filtering + latency + bus sort, dual `Mains` USB-C PD, full `amdgpu` hwmon + PCI BDF + `fdinfo`, and `file-nr`/`loadavg`/cache/interface classifiers. Updated `linux_providers_graceful_fallback_without_proc_sys` for explicit `/proc/stat` and `/proc` error propagation.

## [0.7.1] — Audit Bugfix & Reliability Release (`stable` branch)

Consolidates `v0.7.1-beta.1` and `v0.7.1-beta.2` into `stable`. Zero breaking public API changes; verified on Windows and Linux.

### Fixed
- **Windows storage (`windows/storage.rs`)**: Debounced `KnownInternalDisk` tracking by serial (replacing in place when a healthy drive with a different serial occupies the same `PhysicalDriveN` slot) with `miss_count >= 2` before emitting `storage.disk.{idx}.link`; skipped `DRIVE_REMOTE` (`4`) and `DRIVE_CDROM` (`5`) before `GetDiskFreeSpaceExW`.
- **Windows GPU & Multi-GPU (`windows/gpu.rs`, `windows/vendor/mod.rs`, `amd/{mod,adl}.rs`, `nvidia/nvml.rs`)**: Cleared `cached_engines` / `engine_rate_ready = false` on PDH errors; added `VendorGpuBackend::refresh()` and `AdlSession::invalidate_adapter_cache()` on `clear_caches()` alongside DXGI re-enumeration; separated `pdh_counts` vs `total_counts` in `match_vendor_telemetry_batch()` so 1 physical GPU + 1 non-PDH virtual clone still matches while blocking ambiguous physical duplicates; propagated NVML handle errors when `capped_count > 0 && results.is_empty()` and disabled ADL2 PMLog only on `ADL_ERR_NOT_SUPPORTED` (`-8`) or 3 consecutive failures.
- **Concurrencia, Caché & Prometheus (`monitor.rs`, `types/hardware.rs`, `providers/mod.rs`)**: Added `queried_mask` so `read_selected()` + `to_prometheus()` omits unqueried `chl_provider_ok` categories; implemented manual `PartialEq` on `HardwareSnapshot` ignoring `#[serde(skip)] queried_mask`; added `SharedMonitor::quick_summary()` interval cache with `QuickSummary::has_any_value()` guard; released `inner` mutex before `pub_snap.cached_arc()` in DCL; marked `PollOutcome::Failed` uncacheable; rejected `MonitorState::Inactive` in `try_with_providers()`; added default no-op `clear_caches(&mut self)` to all 7 provider traits.
- **Rate baselines & Network (`windows/cpu.rs`, `linux/cpu.rs`, `windows/network.rs`, `linux/network.rs`)**: Enforced 50 ms minimum sampling window; preserved `last_total_util` on Linux when `total_delta == 0`; summed physical-only network totals when a physical NIC is `Up` with fallback to all `Up` non-loopback interfaces in Docker/WSL2/VMs; propagated `/proc/net/dev` errors.
- **Linux (`linux/gpu.rs`, `linux/thermal.rs`, `linux/storage.rs`)**: Reported `Unavailable` instead of `Ok(0)` for missing `mem_info_vram_total`; replaced fixed `temp1..=16` cap with numeric-sorted `fs::read_dir`; added `unescape_proc_mount_path()` for octal escapes in `/proc/mounts` and probed `dev_dir/hwmon`, `block_dir/hwmon`, and `dev_dir/device/hwmon`.
- **Docs**: Removed stale `AmdAdlx` from `docs/ARCHITECTURE.md` and documented Windows `GetSystemTimes` vs `% Processor Utility` semantics.

## [0.7.1-beta.2] — Multi-GPU, Network Fallback & `PartialEq` Fixes (`beta` branch)

Fixes the 3 high-severity regressions and 4 medium/low findings reported by the Linux/static audit of `v0.7.1-beta.1` (`7ccfd91`). No breaking public API changes. (`stable` remains at `v0.7.0`.)

### Fixed
- **Multi-GPU matching with virtual display clones (`windows/vendor/mod.rs`)**: Separated `pdh_counts` (`!is_software && has_pdh`) from `total_counts` (`!is_software`) in `match_vendor_telemetry_batch()` so 1 PDH-backed physical GPU + 1 non-PDH virtual display clone sharing `(vendor_id, device_id)` still matches the physical GPU while blocking 2+ ambiguous physical duplicates.
- **Aggregate network totals in Docker/WSL2/VMs (`windows/network.rs`, `linux/network.rs`)**: Tracked physical and all-`Up` non-loopback totals in parallel; sums physical-only when at least one physical NIC is `Up`, and falls back to all `Up` non-loopback interfaces when no physical NIC is `Up`.
- **`HardwareSnapshot` `PartialEq` vs `serde` (`types/hardware.rs`)**: Implemented `PartialEq` manually on `HardwareSnapshot` ignoring `#[serde(skip)] queried_mask` so round-tripped snapshots remain equal to originals.
- **ADL2 backend refresh on `clear_caches()` (`windows/vendor/mod.rs`, `windows/vendor/amd/{mod,adl}.rs`, `windows/gpu.rs`)**: Added `VendorGpuBackend::refresh()` and `AdlSession::invalidate_adapter_cache()` (clearing `last_adapter_scan` and resetting `pmlog_supported`/`pmlog_failures`), invoked from `WindowsGpuProvider::clear_caches()`.
- **Same-slot disk replacement & `DRIVE_CDROM` skip (`windows/storage.rs`)**: Replaced `KnownInternalDisk` in place when a healthy drive with a different non-empty serial occupies the same `PhysicalDriveN` index; skipped `DRIVE_CDROM` (`5`) alongside `DRIVE_REMOTE` (`4`) before `GetDiskFreeSpaceExW`.
- **`SharedMonitor::quick_summary()` empty/failed cache guard (`types/hardware.rs`, `monitor.rs`)**: Added `QuickSummary::has_any_value()` so all-`None` failed summaries are never cached for `min_refresh_interval`.
- **Linux CPU `total_delta == 0` parity (`linux/cpu.rs`)**: Preserved `last_total_util` when `compute_cpu_utilization()` returns `None` after the 50 ms window, matching `windows/cpu.rs`.

### Tests
- Extended `ambiguous_identical_physical_gpus_do_not_cross_assign_vendor_telemetry` to cover physical + non-PDH clone and duplicate non-PDH pairs.
- Added `hardware_snapshot_partial_eq_ignores_queried_mask` and `shared_monitor_quick_summary_does_not_cache_all_none_failure`.

## [0.7.1-beta.1] — Audit Bugfix & Reliability Release (`beta` branch)

Fixes every non-breaking correctness, concurrency, error-surfacing, and caching defect identified by the external static audit of `v0.7.0` (`862b72e`). No breaking public API changes.

### Fixed
- **Windows storage hot-unplug & transient link alerts (`windows/storage.rs`)**: Tracked `KnownInternalDisk` by serial (fallback `(index, model)`) with a `miss_count` debounce; `storage.disk.{idx}.link` is now emitted only after 2 consecutive missed topology scans, preventing false critical alerts on transient `CreateFileW` failures.
- **Windows mapped network drive stall (`windows/storage.rs`)**: Checked `GetDriveTypeW` before `GetDiskFreeSpaceExW` and skipped `DRIVE_REMOTE` (`4`) drives so disconnected SMB/network shares cannot stall `SharedMonitor`'s mutex.
- **Windows GPU engine errors & stale readings (`windows/gpu.rs`)**: Cleared `cached_engines` and reset `engine_rate_ready = false` whenever PDH `collect()` or `for_each_double_array()` fails (instead of serving stale engines or discarding errors and fabricating `Some(0.0)`).
- **Windows GPU hot-plug / driver reset (`windows/gpu.rs`)**: Implemented `GpuProvider::clear_caches()` to re-enumerate DXGI adapters and reset engine state.
- **Ambiguous identical multi-GPU matching (`windows/gpu.rs`, `vendor/mod.rs`)**: Added `match_vendor_telemetry_batch()` to refuse cross-assigning vendor telemetry when two or more physical DXGI adapters share the same `(vendor_id, device_id)`.
- **Prometheus unqueried category health (`types/hardware.rs`, `monitor.rs`)**: Added internal `queried_mask` to `HardwareSnapshot` so `read_selected()` + `to_prometheus()` omits `chl_provider_ok` for categories that were never queried (falls back to non-empty `.sensors` when `queried_mask == 0`).
- **`SharedMonitor::quick_summary()` interval cache (`monitor.rs`)**: Added `latest_summary` cache honoring `min_refresh_interval` even when callers never invoke `read_all()`, cleared atomically under `inner` lock on `clear_caches()`, `trim_memory()`, and `set_state(Inactive)`.
- **`SharedMonitor::read_all()` DCL lock release (`monitor.rs`)**: Dropped `inner` mutex before calling `pub_snap.cached_arc()` on the double-checked locking hit path so zero snapshot cloning occurs under the polling mutex.
- **Failed provider cache pinning (`monitor.rs`)**: Set `cacheable = false` on `PollOutcome::Failed` across all 7 categories so transient failures are not pinned for up to 30 s under `smart_defaults()`.
- **`HardwareMonitor::try_with_providers()` (`monitor.rs`)**: Rejects `config.initial_state == MonitorState::Inactive` with `Err(ChlError::InvalidConfig(_))` instead of silently forcing `Active`.
- **Rate baseline minimum window (`windows/cpu.rs`, `linux/cpu.rs`, `windows/network.rs`, `linux/network.rs`)**: Enforced a 50 ms minimum sampling window before overwriting CPU/network baselines so rapid back-to-back calls return the last valid rate instead of resetting the delta window to `None`.
- **Physical-only aggregate network totals (`windows/network.rs`, `linux/network.rs`)**: Summed only `is_physical` interfaces into `total_download_bytes_per_sec` / `total_upload_bytes_per_sec` to avoid double-counting bridges, Docker, and VPNs (per-interface metrics still report for all up interfaces).
- **Linux GPU VRAM availability (`linux/gpu.rs`)**: Reported `Unavailable` instead of `Ok(0)` when `mem_info_vram_total` is missing.
- **Linux thermal `read_dir` scan (`linux/thermal.rs`)**: Replaced fixed `temp1..=16` loop with numeric-sorted `fs::read_dir` scanning so high-core-count CPUs are not truncated.
- **Disguised errors (`linux/network.rs`, `vendor/nvidia/nvml.rs`, `vendor/amd/adl.rs`)**: Propagated `/proc/net/dev` read errors as `ChlError::ProviderFailed`; returned NVML handle errors when `capped_count > 0 && results.is_empty()`; disabled ADL2 PMLog only on `ADL_ERR_NOT_SUPPORTED` (`-8`) or after 3 consecutive failures.
- **Provider cache propagation (`providers/mod.rs`, `monitor.rs`, `windows/network.rs`)**: Added default no-op `clear_caches(&mut self)` to all 7 provider traits and invoked it from `HardwareMonitor::clear_caches()`.
- **Linux `/proc/mounts` octal unescaping & NVMe hwmon paths (`linux/storage.rs`)**: Added `unescape_proc_mount_path()` for `\040`/`\011`/`\134` escapes and probed `dev_dir/hwmon`, `block_dir/hwmon`, and `dev_dir/device/hwmon` for disk temperatures.
- **Docs**: Removed stale `AmdAdlx` entry from `docs/ARCHITECTURE.md` and documented Windows `GetSystemTimes` vs `% Processor Utility` semantics on `WindowsCpuProvider`.

### Tests
- Added 7 targeted tests covering `read_selected()` Prometheus health filtering, `SharedMonitor::quick_summary()` interval caching, `try_with_providers()` rejecting `Inactive`, uncached failed provider snapshots, `clear_caches()` propagation, `/proc/mounts` octal unescaping, and ambiguous multi-GPU vendor matching.

## [0.7.0] — API & SemVer Freeze Release (`stable` branch)

Consolidates `v0.7.0-beta.1` cleanly into `stable` (verified green on GitHub Actions `windows-latest` + `ubuntu-latest`, run `51214263726`). Pure user-mode by default (`default = ["prometheus"]`, zero custom drivers or PawnIO active by default).

### Breaking Changes (`0.6.1` → `0.7.0`)
- **`#[non_exhaustive]` on 15 additional public structs**: `CacheInfo`, `CpuInfo`, `GpuEngineUtilization`, `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `OsInfo`, `HardwareIdentity`, `ProcessInfo`, `GpuProcessMemory`, `BatteryInfo`, `NetworkInterfaceInfo`, `HardwareAlert` (`types::hardware`), `SensorReading` (`types::sensor`), and `ProviderSet` (`providers`). Use `Default::default()` + field assignment or `ProviderSet::new(...)`.
- **`providers::windows` and `providers::linux` made `pub(crate)`**: Concrete OS provider structs (`WindowsGpuProvider`, `LinuxCpuProvider`, etc.) are no longer exported as public SemVer surface; integrate through `HardwareMonitor`, `SharedMonitor`, provider traits, and `ProviderSet::new(...)`.
- **Removed `MonitorState::Waiting`**: Lifecycle modes are now `MonitorState::Inactive` and `MonitorState::Active`. Use the new public `HardwareMonitor::clear_caches(&mut self)` / `SharedMonitor::clear_caches(&self)` to drop cached snapshots while keeping providers armed and open circuit breakers intact.
- **Custom-provider `set_state(MonitorState::Inactive)` returns `Err(ChlError::InvalidConfig(_))`**: Monitors constructed via `with_providers()` cannot reconstruct custom providers on wake; call `clear_caches()` instead. `with_providers()` always initializes `state` to `MonitorState::Active`.
- **Removed `ThermalSamplingMode` and `Exact2`**: Eliminated `MonitorConfig::thermal_sampling`, `with_thermal_sampling()`, `with_exact2_thermal()`, `average_exact2`, Linux `with_thermal_sampling()` constructors, and the `1 ms` `thread::sleep` held under `SharedMonitor`'s `Mutex`.
- **Removed dead `DataSource::AmdAdlx` variant** (no ADLX backend exists in `0.x`).
- **Gated `to_prometheus()` behind default-on `prometheus` feature**: `default = ["prometheus"]`; pass `default-features = false` to omit Prometheus formatting methods.

### Added, Optimized & Hardened
- Complete `Default` implementations for `HardwareSnapshot`, `SensorReading`, `HardwareAlert`, `CacheType` (`#[default] Unknown`), `CacheInfo`, `GpuEngineUtilization`, `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `ProcessInfo`, `GpuProcessMemory`, and `NetworkInterfaceInfo`.
- Added `ProviderSet::new(...)` and `HardwareSnapshot::quick_summary(&self) -> QuickSummary`.
- **`SharedMonitor` hot-path improvements**: lazy `OnceLock` cached snapshot clone outside `inner.lock()`, non-blocking `SharedMonitor::quick_summary()` when `min_refresh_interval` is active, and `AcqRel`/`Acquire` ordering in `reset_metrics()`/`metrics()`.
- Exposed `pub fn clear_caches()` on `HardwareMonitor` and `SharedMonitor` without touching the host process working set (`EmptyWorkingSet`).
- Updated `docs/LIFECYCLE_AND_MODES.md`, `src/lib.rs` crate root doc (`default = ["prometheus"]`), and `.github/workflows/ci.yml` to verify `--no-default-features` clippy & tests on both Windows and Ubuntu.

## [0.7.0-beta.1] — API & SemVer Freeze Ahead of `v1.0.0` (`beta` branch)

Resolves every remaining SemVer trap before freezing the `v1.0.0` public API surface, removes dead/blocking APIs, gates Prometheus export behind a default-on Cargo feature, and optimizes `SharedMonitor` concurrency and hot paths.

### Breaking Changes (`0.6.1` → `0.7.0-beta.1`)
- **`#[non_exhaustive]` on 15 additional public structs**: `CacheInfo`, `CpuInfo`, `GpuEngineUtilization`, `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `OsInfo`, `HardwareIdentity`, `ProcessInfo`, `GpuProcessMemory`, `BatteryInfo`, `NetworkInterfaceInfo`, `HardwareAlert` (`types::hardware`), `SensorReading` (`types::sensor`), and `ProviderSet` (`providers`). Use `Default::default()` + field assignment or `ProviderSet::new(...)`.
- **`providers::windows` and `providers::linux` made `pub(crate)`**: Concrete OS provider structs (`WindowsGpuProvider`, `LinuxCpuProvider`, etc.) are no longer exported as public SemVer surface; integrate through `HardwareMonitor`, `SharedMonitor`, provider traits, and `ProviderSet::new(...)`.
- **Removed `MonitorState::Waiting`**: Lifecycle modes are now `MonitorState::Inactive` and `MonitorState::Active`. Call the new public `HardwareMonitor::clear_caches(&mut self)` / `SharedMonitor::clear_caches(&self)` to drop cached snapshots while keeping providers armed and open circuit breakers intact.
- **Custom-provider `set_state(MonitorState::Inactive)` returns `Err(ChlError::InvalidConfig(_))`**: Monitors constructed via `with_providers()` cannot reconstruct custom providers on wake; call `clear_caches()` instead. `with_providers()` also always initializes `state` to `MonitorState::Active`.
- **Removed `ThermalSamplingMode` and `Exact2`**: Removed `MonitorConfig::thermal_sampling`, `with_thermal_sampling()`, `with_exact2_thermal()`, `average_exact2`, and Linux `with_thermal_sampling()` constructors (eliminating the `1 ms` `thread::sleep` performed under `SharedMonitor`'s `Mutex`).
- **Removed dead `DataSource::AmdAdlx` variant**: No ADLX backend exists in `0.x`.
- **Gated `to_prometheus()` behind default-on `prometheus` feature**: `default = ["prometheus"]`; use `default-features = false` to omit Prometheus formatting methods.

### Added & Optimized
- **Complete `Default` implementations** for `#[non_exhaustive]` structs: `HardwareSnapshot`, `SensorReading`, `HardwareAlert`, `CacheType` (`#[default] Unknown`), `CacheInfo`, `GpuEngineUtilization`, `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `ProcessInfo`, `GpuProcessMemory`, and `NetworkInterfaceInfo`.
- **Constructors for external callers**: `ProviderSet::new(cpu, memory, gpu, storage, network, system, thermal)` and `HardwareSnapshot::quick_summary(&self) -> QuickSummary`.
- **`SharedMonitor` hot-path improvements (`src/monitor.rs`)**:
  - `PublishedSnapshot` now lazily materializes its `DataFreshness::Cached` clone via `std::sync::OnceLock` outside `inner.lock()` (eliminating the eager deep `(*snap).clone()` inside the polling mutex).
  - `SharedMonitor::quick_summary()` now serves non-blocking from `latest_snapshot` when `min_refresh_interval` is active.
  - `SharedMonitor::reset_metrics()` uses `swap(0, Ordering::AcqRel)` paired with `load(Ordering::Acquire)`.
- **Public `clear_caches()`**: Exposed on both `HardwareMonitor` and `SharedMonitor` without touching the host process working set (`EmptyWorkingSet`).
- **Crate metadata (`Cargo.toml`)**: Updated `keywords` and `categories` to cover both Windows and Linux.

## [0.6.1] — Hardening & Accuracy Patch Release (`stable` branch)

Consolidates `v0.6.1-beta.1`..`v0.6.1-beta.3` cleanly into `stable` (zero breaking API changes, `default = []` pure user-mode).

### Fixed & Hardened
- **Trusted `ProgramFilesDir` Lookup (`src/providers/windows/vendor/{loader.rs,pawnio.rs,nvidia/nvml.rs}`)**: Registry-backed `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\ProgramFilesDir` lookup (`RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ`) rejecting `Component::ParentDir` (`..`).
- **PDH Error & Retry Hygiene (`src/providers/windows/pdh.rs`)**: Tolerates `item_count == 0` strictly for `PDH_NO_DATA` / `PDH_CSTATUS_NO_INSTANCE` (surfacing real errors as `Err(status)`), with a bounded 3-attempt retry loop on `PDH_MORE_DATA`.
- **AMD ADL2 Safety & Rescan Verification (`src/providers/windows/vendor/amd/adl.rs`)**: Explicit per-symbol `// SAFETY:` comments on every `core::mem::transmute` plus `adl_repeated_adapter_refresh_has_no_allocation_growth` verifying 0 new allocations across 20 rescans on Radeon RX 570 (and 0 pending on drop).
- **Linux `powercap` RAPL & `hwmon` (`src/providers/linux/{cpu.rs,parsers.rs}`)**: `CLOCK_BOOTTIME` vs `CLOCK_MONOTONIC` suspend guard, atomic multi-socket baselines, `500 W` wrap ceiling (`120 s` when `max_range_uj` is `None`), numeric `hwmon*` ordering, `Tdie`/`Package id` label priority, and `fs::read_dir`-based discovery of existing `temp<N>_input` files (no 64 blind `openat` syscalls).
- **Linux Battery, Uptime & Virtual GPUs (`src/providers/linux/{system.rs,gpu.rs}`)**:
  - Skips peripheral batteries (`scope = Device`) and weights multi-battery charge by `energy_now`/`energy_full` (or `charge_now`/`charge_full`) with **symmetric rounding** (`+ full / 2` before dividing).
  - Emits `ReadingStatus::Unavailable` when `/proc/uptime` is unreadable and adds cross-platform `read_uptime_from(path)` with zero warnings on Linux and Windows.
  - Marks known virtual PCI vendors (`0x1414` Hyper-V, `0x1234` QEMU/Bochs, `0x1AF4` virtio-gpu, `0x15AD` VMware, `0x80EE` VirtualBox, `0x1B36` Red Hat QXL) as `is_software: true`.

## [0.6.1-beta.3] — Battery Scope/Weighting, `hwmon` `read_dir` & Zero-Warning Linux Tests (`beta` branch)

Fixes the 3 P0 blockers and minor polish items identified in the 6-page `v0.6.1-beta.2` re-audit PDF (zero breaking API changes).

### Fixed & Hardened
- **Linux Battery Peripheral Filtering & Energy/Charge Weighting ([src/providers/linux/system.rs](src/providers/linux/system.rs))**:
  - Skips `/sys/class/power_supply/*` entries with `scope = Device` (mice, headsets, gamepads) so desktops never report `has_battery: true` and laptops never average peripheral batteries.
  - Weights multi-battery charge percentage by `energy_now`/`energy_full` (or `charge_now`/`charge_full`), falling back to simple average of `capacity` when unavailable.
- **No More 64 Blind `openat` Syscalls in `read_labeled_cpu_temp()` ([src/providers/linux/cpu.rs](src/providers/linux/cpu.rs))**: Replaced `for idx in 1..=64` with `fs::read_dir(dir)` scanning only existing `temp<N>_input` files sorted numerically, and reading `temp<N>_label` only for files that exist.
- **Zero-Warning Linux Tests & Cross-Platform `read_uptime_from()` ([src/providers/linux/system.rs](src/providers/linux/system.rs), [src/tests.rs](src/tests.rs))**: Removed the Linux `unused_imports` warning (`LinuxSystemProvider`), added `read_uptime_from(path)` tested on both Linux and Windows, and added tests for `scope = Device` exclusion and energy-weighted dual-battery math.
- **Minor Polish ([src/providers/linux/gpu.rs](src/providers/linux/gpu.rs), [src/providers/windows/vendor/loader.rs](src/providers/windows/vendor/loader.rs))**: Added VirtualBox (`0x80EE`) and Red Hat QXL (`0x1B36`) to `is_virtual_pci_vendor()`, and enabled `RRF_RT_REG_EXPAND_SZ` alongside `RRF_RT_REG_SZ` in `trusted_program_files_dir()`.

## [0.6.1-beta.2] — P0 Audit Fixes (`beta` branch)

Fixes the verified P0 findings from the 11-page `v0.6.0` PDF audit and the `omni-router` review pass (zero breaking API changes).

### Fixed & Hardened
- **No More Swallowed PDH Errors ([src/providers/windows/pdh.rs](src/providers/windows/pdh.rs))**: `for_each_double_array()` now tolerates `item_count == 0` **only** when `status` is explicitly `PDH_NO_DATA` or `PDH_CSTATUS_NO_INSTANCE`, surfacing real errors (`PDH_INVALID_HANDLE`, access denied, etc.) as `Err(status)`.
- **Linux Missing `/proc/uptime` & Dual-Battery Aggregation ([src/providers/linux/system.rs](src/providers/linux/system.rs))**:
  - Emits `ReadingStatus::Unavailable` (instead of fabricated `SensorReading::ok(..., Unsigned(0))`) when `/proc/uptime` cannot be read.
  - Refactored `read_linux_battery()` into `read_linux_battery_in(root)` to aggregate all `"Battery"` entries (averaged capacity capped at `100`, `is_charging` if any battery is `"Charging"`).
- **AMD ADL2 Safety Comments & Rescan Allocation Verification ([src/providers/windows/vendor/amd/adl.rs](src/providers/windows/vendor/amd/adl.rs))**: Added explicit per-symbol `// SAFETY:` comments on every `core::mem::transmute` and added `adl_repeated_adapter_refresh_has_no_allocation_growth` verifying 0 new `adl_malloc` allocations across 20 consecutive `refresh_adapters()` rescans on Radeon RX 570 (and 0 pending allocations on drop).
- **Minor Hardening ([src/providers/linux/cpu.rs](src/providers/linux/cpu.rs), [src/providers/windows/vendor/loader.rs](src/providers/windows/vendor/loader.rs))**: Raised `read_labeled_cpu_temp()` sensor scan limit from `1..=16` to `1..=64` and rejected `Component::ParentDir` (`..`) in `trusted_program_files_dir()`.
- **Tests ([src/tests.rs](src/tests.rs))**: Added `linux_dual_battery_and_missing_uptime_never_fabricates_zero`.

## [0.6.1-beta.1] — Hardening Patch Cycle (`beta` branch)

Addresses concrete security, correctness, and accuracy findings from the external `v0.6.0` audits (Gemini & Grok) plus GitHub Codespaces Linux verification.

### Fixed & Hardened
- **Trusted `ProgramFilesDir` Lookup ([src/providers/windows/vendor/loader.rs](src/providers/windows/vendor/loader.rs), [pawnio.rs](src/providers/windows/vendor/pawnio.rs), [nvml.rs](src/providers/windows/vendor/nvidia/nvml.rs))**: Replaced mutable `std::env::var("ProgramFiles")` lookups with `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\ProgramFilesDir` via `RegGetValueW` (zero extra dependencies/features), closing an env-var DLL/module hijacking vector.
- **Bounded `PDH_MORE_DATA` Retry Loop ([src/providers/windows/pdh.rs](src/providers/windows/pdh.rs))**: Retries up to 3 times when dynamic instance lists (e.g., `\GPU Process Memory(*)`) grow between buffer probe and fetch.
- **Linux RAPL `CLOCK_BOOTTIME` Suspend Guard & Atomic Multi-Socket Baseline ([src/providers/linux/cpu.rs](src/providers/linux/cpu.rs), [src/providers/linux/parsers.rs](src/providers/linux/parsers.rs))**:
  - Switched suspend detection from `SystemTime` (NTP-sensitive, misses `< 5s` S3) to `CLOCK_BOOTTIME` vs `CLOCK_MONOTONIC` via `libc::clock_gettime`.
  - Committed multi-socket `domain.prev` baselines atomically so a stalled/failing socket cannot desynchronize healthy sockets' delta windows.
  - Raised single-wrap power ceiling from `300 W` to `500 W` for modern EPYC/Xeon/Threadripper CPUs, and tightened unknown `max_range_uj` ceiling from `3600 s` to `120 s`.
- **Linux `hwmon` Numeric Ordering & Label Priority ([src/providers/linux/cpu.rs](src/providers/linux/cpu.rs))**: Sorted `hwmon*` numerically (`hwmon2` before `hwmon10`) and prioritized `Tdie` (AMD `k10temp`) and `Package id` (Intel `coretemp`) labels over unlabeled `temp1_input` (`Tctl` offset).
- **Linux Virtual GPU Detection ([src/providers/linux/gpu.rs](src/providers/linux/gpu.rs))**: Marked known virtual PCI vendors (`0x1414` Microsoft Hyper-V caught in Codespaces, `0x1234` QEMU/Bochs, `0x1AF4` virtio-gpu, `0x15AD` VMware) as `is_software: true`.

## [0.6.0] — Non-Blocking `SharedMonitor`, `#[non_exhaustive]` Snapshots & Hardened Linux RAPL (`stable` branch)

Consolidates `v0.6.0-beta.1`..`v0.6.0-beta.4` cleanly into `stable` (`default = []` pure user-mode, zero kernel drivers or PawnIO active by default). Unanimously approved (`GO`, zero `CRITICAL`/`HIGH` findings) by **Gemini Helium (XHigh)** and **Gemini Hydrogen (XHigh)** audits on `2458b7d`.

### Added & Hardened
- **Non-Blocking `SharedMonitor` Engine**: `RwLock` fast path + `SharedMonitor::latest_snapshot()`, strict `inner` → `latest_snapshot` lock ordering, double-checked locking coalescing concurrent bursts without double clones or `Fresh` → `Cached` degradation, `Duration::ZERO` guard, `fast_path_hits: AtomicU64` merged into `SharedMonitor::metrics()`, eviction drops outside `RwLockWriteGuard`, and `smart_defaults()` / `BreakerOpen` partial-poll publication fix.
- **Circuit Breaker & Error Hygiene**: `PollOutcome::{Ok, Failed, BreakerOpen}` avoids fake `0 µs` latency samples, avoids extending error caches past `open_until`, and keeps live sibling categories `Fresh`. `ChlError::InitializationFailed` now maps to `SensorReading::initialization_failed(...)`.
- **`#[non_exhaustive]` + `Default` Ergonomics**: Marked `CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `DiskHealthInfo`, `NvmeHealthInfo`, and `QuickSummary` as `#[non_exhaustive]` with `Default` implementations so external crates can construct custom `*Provider` impls and mocks cleanly. (Secondary structs `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `NetworkInterfaceInfo`, and `HardwareAlert` intentionally remain exhaustive in `v0.6.0` to avoid extra breaking churn.)
- **Hardened Linux `powercap` RAPL & `hwmon`**: Multi-socket package discovery (`intel-rapl`, `intel-rapl-mmio`, `root/enabled`, `enabled=0`, subzone/`psys` filtering), `PermissionDenied` preserved as `ReadingStatus::AccessDenied`, non-`PermissionDenied` I/O errors surfaced as `ReadingStatus::QueryFailed`, `SystemTime` S3/s2idle suspend guard, dynamic single-wrap elapsed ceiling (`>= 1 kJ`), single rounding with `Some(0.0)` suppression, no partial single-socket sums, and prioritized `coretemp`/`k10temp`/`zenpower` over `acpitz` in `hwmon`.

### Breaking Changes
- **Migrating from `0.5.1` → `0.6.0`**: Category snapshots (`CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `DiskHealthInfo`, `NvmeHealthInfo`) and `QuickSummary` are now `#[non_exhaustive]`. Replace struct literals with `Default::default()` + field assignment.

### Known Validation Note
- All Linux parsers, RAPL discovery/suspend/multi-socket logic, and `hwmon` priority are unit-tested with tempdir fixtures and compiled in CI. Physical bare-metal Linux verification of live `powercap` RAPL and `hwmon` remains recommended.

## [0.6.0-beta.4] — `SharedMonitor` Partial-Poll Publication Fix, `BreakerOpen` Freshness & RAPL Root Guard (`beta` branch)

Fixes the regression and remaining findings identified in the **Gemini Helium (XHigh)** and **Gemini Hydrogen (XHigh)** re-audits of `v0.6.0-beta.3` (`e7f6e08`).

### Fixed
- **`SharedMonitor::read_all()` Partial-Poll Publication Regression ([src/monitor.rs](src/monitor.rs))**: Replaced the `snap.freshness == DataFreshness::Cached` early-return with an exact `cache_misses` check around `inner.read_all_shared()`, so `smart_defaults()` / `low_memory_profile()` and mixed `category()` + `read_all()` calls continue advancing `latest_snapshot()` and keeping the `RwLock` fast path active.
- **`BreakerOpen` Freshness Flag ([src/monitor.rs](src/monitor.rs))**: Returned `(snap, false)` instead of `(snap, !record_miss)` across all 7 `*_inner()` methods so an open circuit breaker no longer marks live sibling polls as `DataFreshness::Cached`.
- **Linux RAPL Root Enable Check & Lockup Guard ([src/providers/linux/cpu.rs](src/providers/linux/cpu.rs), [src/providers/linux/parsers.rs](src/providers/linux/parsers.rs))**: Extracted shared `rapl_max_safe_elapsed_secs()`, re-baselined `domain.prev` when `elapsed_mono > max_safe_elapsed` even if `curr_uj == prev_uj`, and checked `root/enabled != "0"` in `discover_rapl_domains_in()`.
- **Regression Tests ([tests/shared_monitor_concurrency.rs](tests/shared_monitor_concurrency.rs))**: Added `shared_monitor_smart_defaults_advances_latest_snapshot_and_keeps_fast_path` and `shared_monitor_open_breaker_keeps_fresh_categories_updating`.
- **Documentation Sync**: Updated residual `v0.6.0-beta.1` references in `README.md`, `README.es.md`, `docs/README.md`, and `docs/LINUX_SUPPORT.md`.

## [0.6.0-beta.3] — Double-Checked `SharedMonitor`, RAPL Discovery/Suspend Fixes & `QuickSummary::default()` (`beta` branch)

Fixes every verified finding from the **Gemini Helium (XHigh)** and **Gemini Hydrogen (XHigh)** audits of `v0.6.0-beta.2` (`6ae5dbf`).

### Fixed & Hardened
- **`SharedMonitor` Double-Checked Locking, Zero-Duration Guard & Metrics Atomicity ([src/monitor.rs](src/monitor.rs))**:
  - Re-checks `latest_snapshot` immediately after acquiring `self.lock()` (preserving lock order `inner` → `latest_snapshot`), eliminating double deep clones, redundant write locks, and `Fresh` → `Cached` degradation on concurrent bursts.
  - Skips caching/cloning when `min_refresh_interval == Some(Duration::ZERO)`.
  - Keeps `self.lock()` held while reading `fast_path_hits` (`Acquire`/`Release`), preventing torn reads against `reset_metrics()`.
  - Drops evicted `PublishedSnapshot` values outside `RwLockWriteGuard`.
- **Circuit Breaker & Error Mapping Hygiene ([src/monitor.rs](src/monitor.rs))**:
  - Added `PollOutcome::{Ok, Failed, BreakerOpen}` so open circuit breakers no longer record fake `0 µs` misses/errors into latency percentiles or extend category caches past `open_until`.
  - Mapped `ChlError::InitializationFailed` to `SensorReading::initialization_failed(...)` in `provider_error_reading()`.
  - Replaced dead `empty_{cpu,memory,system}_snapshot()` helpers with `Default::default()`.
- **Linux `powercap` RAPL & `hwmon` Fixes ([src/providers/linux/cpu.rs](src/providers/linux/cpu.rs), [src/providers/linux/parsers.rs](src/providers/linux/parsers.rs))**:
  - Fixed inverted `discover_rapl_domains_in()` filter (`!is_package`) and top-level `<driver>:<socket>` check (`matches(':').count() == 1`), removed blind `intel-rapl:0` fallback that ignored `enabled=0`/`name`, and removed nonexistent `amd-rapl` root.
  - Added `SystemTime` wall-clock discontinuity check in `sample_rapl_watts()` to catch S3/s2idle suspend/resume when `CLOCK_MONOTONIC` freezes, plus dynamic single-wrap elapsed ceiling for small 32-bit counters and re-baselining on `> 2000 W` spikes.
  - Stopped partial single-socket RAPL reads from returning as total package power, eliminated double rounding and post-rounding `Some(0.0)` emissions, and surfaced non-`PermissionDenied` I/O errors as `ReadingStatus::QueryFailed`.
  - Sorted `/sys/class/hwmon` entries and prioritized `coretemp`/`k10temp`/`zenpower` ahead of `acpitz` in `read_cpu_package_temp_hwmon_in()`.
- **`QuickSummary::default()` & Documentation Sync ([src/types/hardware.rs](src/types/hardware.rs), [src/sensors/cpu.rs](src/sensors/cpu.rs), [README.md](README.md), [README.es.md](README.es.md), [docs/README.md](docs/README.md), [docs/LINUX_SUPPORT.md](docs/LINUX_SUPPORT.md))**:
  - Derived `Default` on `#[non_exhaustive]` `QuickSummary`, removed orphan doc comment above `NetworkInterfaceInfo`, corrected `README.es.md` (`Waiting` no longer calls `EmptyWorkingSet`), and synced `0.6.0-beta.3` + Linux RAPL documentation.
- **Tests ([tests/shared_monitor_concurrency.rs](tests/shared_monitor_concurrency.rs), [src/tests.rs](src/tests.rs))**:
  - Added delayed-provider 8-thread `Barrier` coalescing test verifying single live poll, `Arc::ptr_eq`, `Fresh` retention on `latest_snapshot()`, and fast-path metrics consistency.
  - Added tempdir unit tests covering `hwmon` priority, RAPL subzone/`psys`/disabled filtering, multi-socket partial failure, rounded-zero suppression, and suspend/resume discontinuity.

## [0.6.0-beta.2] — `SharedMonitor` Lock Ordering, `Default` for `#[non_exhaustive]` & Hardened Linux RAPL (`beta` branch)

### Fixed & Hardened
- **`SharedMonitor` Lock-Order & Publication Race ([src/monitor.rs](src/monitor.rs))**: Enforced a single strict lock order (`inner` → `latest_snapshot`) across `read_all()`, `set_state()`, and `trim_memory()`. Eliminated stale-snapshot resurrection after `Inactive`/`Waiting`/`trim_memory()`, prevented out-of-order snapshot overwrites, and stopped internal cache hits from extending `captured_at`.
- **`SharedMonitor` Fast-Path Observability & Poisoning Recovery ([src/monitor.rs](src/monitor.rs))**: Added `fast_path_hits: AtomicU64` merged into `SharedMonitor::metrics()` (and cleared by `reset_metrics()`), skipped cloning `cached` snapshots when `min_refresh_interval` is `None`, and unified `read_latest()`/`write_latest()` poisoning recovery helpers.
- **`Default` Implementations for `#[non_exhaustive]` Snapshots ([src/types/hardware.rs](src/types/hardware.rs))**: Implemented `Default` for `CpuInfo`, `CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `NvmeHealthInfo`, `DiskHealthInfo` (`ReadingStatus::Unavailable`), `StorageSnapshot`, `OsInfo`, `HardwareIdentity`, `BatteryInfo`, `SystemSnapshot`, and `ThermalSnapshot` so external crates can implement custom `*Provider` traits. Added cross-platform integration tests in [tests/shared_monitor_concurrency.rs](tests/shared_monitor_concurrency.rs).
- **Linux `powercap` RAPL Hardening ([src/providers/linux/mod.rs](src/providers/linux/mod.rs), [src/providers/linux/cpu.rs](src/providers/linux/cpu.rs), [src/providers/linux/parsers.rs](src/providers/linux/parsers.rs))**: Added multi-socket/multi-backend package domain discovery (`intel-rapl`, `intel-rapl-mmio`, `amd-rapl`), preserved `PermissionDenied` (`read_trimmed_checked`) as `ReadingStatus::AccessDenied` instead of `Unavailable`, retried `max_energy_range_uj` reads, guarded against `delta_uj == 0` (no fabricated `0.0 W`), fixed boundary wraparound (`max_range >= prev_uj`), and added a `3600s` suspend/resume discontinuity guard.
- **Docstring Alignment ([src/monitor.rs](src/monitor.rs), [src/types/hardware.rs](src/types/hardware.rs))**: Updated CPU package temperature/power docstrings to reflect Linux `hwmon`/`powercap` RAPL alongside Windows `experimental-pawnio`.

### Breaking Changes
- **`#[non_exhaustive]` Snapshots (introduced in `0.6.0-beta.1`)**: External crates can no longer construct `CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `DiskHealthInfo`, or `NvmeHealthInfo` using struct literals; use `Default::default()` and mutate fields instead.

## [0.6.0-beta.1] — Non-Blocking `SharedMonitor`, `#[non_exhaustive]` Snapshots & Linux `powercap` RAPL (`beta` branch)

### Added & Changed
- **Non-Blocking Cached Reads on `SharedMonitor` ([src/monitor.rs](src/monitor.rs))**: Added an internal `RwLock<Option<(Instant, Arc<HardwareSnapshot>)>>` fast path plus `SharedMonitor::latest_snapshot()`. Cached `read_all()` hits within `min_refresh_interval` no longer contend on the polling `Mutex`, and high-FPS UI/overlay readers can inspect the latest snapshot without stalling behind slow OS/GPU polls.
- **SemVer `#[non_exhaustive]` Snapshot Hardening ([src/types/hardware.rs](src/types/hardware.rs))**: Marked `CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `DiskHealthInfo`, and `NvmeHealthInfo` as `#[non_exhaustive]` ahead of `v0.6.0` expansions.
- **Linux `powercap` RAPL CPU Package Power ([src/providers/linux/parsers.rs](src/providers/linux/parsers.rs), [src/providers/linux/cpu.rs](src/providers/linux/cpu.rs))**: Added `parse_rapl_energy_uj()` and wraparound-aware `compute_rapl_power_watts()` reading `/sys/class/powercap/intel-rapl/intel-rapl:0/energy_uj` natively when readable (falling back to `Unavailable` when restricted by kernel permissions).

## [0.5.1] — Stabilization & Hardening Release (`stable` branch)

Consolidates `v0.5.1-beta.1` and `v0.5.1-beta.2` into `stable` (`default = []` pure user-mode, zero API bloat):
- **Host Working-Set Safety**: `MonitorState::Waiting` and `Inactive` call `clear_caches()` instead of `EmptyWorkingSet`; `trim_memory()` remains an explicit manual helper with a prominent host-process `# Warning` on both `HardwareMonitor` and `SharedMonitor`.
- **Initialization Isolation (Windows)**: `create_provider_set()` isolates CPU/GPU initialization failures/panics via `FailingCpuProvider` / `FailingGpuProvider` instead of aborting `HardwareMonitor::new()`.
- **Granular Health & Lookup**: Added `providers_ok()`, `has_sensor_errors()`, `ReadingStatus::is_error()`, updated `is_degraded()` (`!providers_ok() || has_sensor_errors()` — use `!providers_ok()` for `v0.5.0` provider-only semantics), updated Prometheus `# HELP chl_snapshot_degraded`, and made `HardwareSnapshot::sensor(id)` scan category slices when `flatten_sensors = false`.
- **Validation & Resilience**: Circuit breakers persist across `Waiting`/`trim_memory()` (resetting only on `Inactive` teardown), added `AlertThresholds::validate()` (invoked in `with_config()` and `try_with_providers()`), clarified `default = []` vs opt-in `experimental-pawnio` in `src/lib.rs`, and added a Windows vs Linux parity table.

## [0.5.1-beta.2] — Audit Hardening, `ReadingStatus::is_error()`, `try_with_providers` & Parity Docs (`beta` branch)

### Fixed & Changed
- **Circuit Breaker Persistence Across `Waiting` / `trim_memory()` ([src/monitor.rs](src/monitor.rs))**: Removed `b.reset()` from `clear_caches()` so clearing snapshot caches no longer resets open circuit breakers on failing providers; breakers now reset only when native providers are torn down in `MonitorState::Inactive` or recover naturally.
- **`HardwareSnapshot::sensor(id)` with `flatten_sensors = false` ([src/types/hardware.rs](src/types/hardware.rs))**: Falls back to scanning the 7 category `.sensors` slices when `self.sensors` is empty instead of silently returning `None`.
- **`ReadingStatus::is_error()` Single Source of Truth ([src/types/sensor.rs](src/types/sensor.rs), [src/types/hardware.rs](src/types/hardware.rs))**: Added `const fn is_error()` (`IoFault | QueryFailed | InitializationFailed`) and wired `has_sensor_errors()` to use it.
- **`is_degraded()` Semantic Note**: Compared to `v0.5.0`, `is_degraded()` now returns `!providers_ok() || has_sensor_errors()`. Callers wanting the `v0.5.0` provider-only check should call `!snapshot.providers_ok()`.
- **Documentation & Validation Alignment ([src/config.rs](src/config.rs), [src/monitor.rs](src/monitor.rs), [src/types/hardware.rs](src/types/hardware.rs), [README.md](README.md), [README.es.md](README.es.md))**: Fixed `MonitorState::Waiting` doc comment (no host working-set trim), copied the `EmptyWorkingSet` host-process `# Warning` onto `SharedMonitor::trim_memory()`, updated Prometheus `# HELP chl_snapshot_degraded`, added `try_with_providers()` for validated custom-provider construction without breaking `0.5.x` `with_providers()`, and added an explicit Windows vs Linux Parity table.

## [0.5.1-beta.1] — Stabilization, Initialization Isolation & Validation (`beta` branch)

### Fixed & Hardened
- **Decoupled Host `EmptyWorkingSet` from `MonitorState` Transitions ([src/monitor.rs](src/monitor.rs), [docs/LIFECYCLE_AND_MODES.md](docs/LIFECYCLE_AND_MODES.md))**: `MonitorState::Waiting` and `MonitorState::Inactive` now clear CHL's internal caches (`clear_caches()`) without calling `EmptyWorkingSet` across the entire host process, eliminating involuntary page-fault micro-stutters. `trim_memory()` remains available as an explicit manual helper with a prominent host-process warning.
- **Partial Failure Isolation During Windows Initialization ([src/providers/windows/mod.rs](src/providers/windows/mod.rs))**: If CPU or GPU initialization fails in `create_provider_set()` (e.g., headless environments without DXGI), CHL now substitutes a degraded fallback provider (`FailingCpuProvider` / `FailingGpuProvider`) instead of failing `HardwareMonitor::new()` globally.
- **Granular Health & Degradation Predicates ([src/types/hardware.rs](src/types/hardware.rs))**: Added `HardwareSnapshot::providers_ok()` and `HardwareSnapshot::has_sensor_errors()` (inspecting per-category sensors even with `flatten_sensors = false`), and updated `HardwareSnapshot::is_degraded()` to report `!providers_ok() || has_sensor_errors()` so individual `IoFault`/`QueryFailed` sensors are never hidden.
- **`AlertThresholds` Validation ([src/config.rs](src/config.rs), [src/monitor.rs](src/monitor.rs))**: Added `AlertThresholds::validate()` rejecting inconsistent thresholds (`warn > critical`, `nvme_wear_warn_percent > 100`) up front in `HardwareMonitor::with_config()`.
- **Clarified Crate Front-Page Docs ([src/lib.rs](src/lib.rs))**: Distinguished pure user-mode defaults (`default = []`) from the opt-in `experimental-pawnio` feature on docs.rs.

## [0.5.0] — Pure User-Mode `stable` Release (`stable` branch)

Promotes the full `0.5.0-beta.1`..`0.5.0-beta.8` cycle cleanly to `stable` with `default = []` (pure user-mode Windows 10/11 & Linux, zero kernel drivers or PawnIO active by default):
- **Architecture, Performance & Lifecycle**: `MonitorState::{Inactive, Waiting, Active}` (near-`0 B` dormant mode, trimmed `Waiting` standby, `Active` default + parallel cold initialization), zero-clone `read_all_shared() -> Arc<HardwareSnapshot>`, `SharedMonitor`, `read_selected`, `CategoryCacheTtls`, lazy Storage/Thermal/GPU-Engine PDH init, `trim_memory()`, `low_memory_profile()`, ultra-lean `with_flatten_sensors(false)` & `with_gpu_engine_pdh(false)`.
- **Ergonomics, Observability & Safety**: `prelude::*`, `QuickSummary` (`monitor.quick_summary()`), 1-liner accessors (`gpu_power_watts()`, `measured_power_watts()`, etc.), zero-dep Prometheus export (`to_prometheus()`), no-lies provider status (`is_ok()`, `is_degraded()`, `Option<f64>` memory helpers), typed `ReadingStatus::IoFault`, configurable `AlertThresholds`, per-provider circuit breaker (`provider_failure_backoff`), hardened PawnIO elevated module resolution, `ThermalSamplingMode::Exact2`, extended GPU specs (`subsys_id`, `revision`, `vram_type`, `vram_bandwidth_mbps`), `[package.metadata.docs.rs]` Windows+Linux docs, `README.es.md`, creator note, and `examples/{dump_hardware,endurance_stress}.rs`.

## [0.5.0-beta.8] — Prometheus Export, Doctests & FFI ABI Layout Tests (`beta` branch)

### Added
- **Zero-Dependency Prometheus Exposition Format ([src/types/hardware.rs](src/types/hardware.rs))**: Added `QuickSummary::to_prometheus()` and `HardwareSnapshot::to_prometheus()` outputting valid Prometheus text gauges (`chl_snapshot_degraded`, `chl_alerts_active`, `chl_provider_ok{category=...}`, CPU/RAM/kernel-pool/GPU/network gauges) while omitting `None` metrics instead of fabricating `0`.
- **Executable Doctests ([src/lib.rs](src/lib.rs), [src/config.rs](src/config.rs), [src/monitor.rs](src/monitor.rs), [src/types/hardware.rs](src/types/hardware.rs))**: Added doctests across `prelude`, `AlertThresholds`, `MonitorState`, `QuickSummary`, and `SharedMonitor` verified by `cargo test --doc`.
- **FFI ABI Layout & Size Tests ([adl.rs](src/providers/windows/vendor/amd/adl.rs), [nvml.rs](src/providers/windows/vendor/nvidia/nvml.rs))**: Verified `size_of` / `align_of` invariants across AMD ADL2 and NVIDIA NVML FFI structs alongside Prometheus unit tests in [src/tests.rs](src/tests.rs).

## [0.5.0-beta.7] — Honest Failure Statuses, `QuickSummary`, Circuit Breaker, `prelude` & Security Hardening (`beta` branch)

### Fixed & Hardened
- **No-Lies Provider Status (`is_ok()` / `is_degraded()` + `Option<f64>` Memory Helpers) ([src/types/hardware.rs](src/types/hardware.rs), [src/monitor.rs](src/monitor.rs))**: Added `provider_status()` and `is_ok()` on all 7 category snapshots plus `HardwareSnapshot::is_degraded()`, and updated `memory_usage_percent()`, `memory_used_gib()`, and `memory_total_gib()` to return `Option<f64>` (`None` when the memory provider fails instead of reporting a misleading `0.0%`).
- **Typed Storage I/O Fault Status ([src/types/sensor.rs](src/types/sensor.rs), [src/providers/windows/storage.rs](src/providers/windows/storage.rs))**: Added `ReadingStatus::IoFault(String)` for Win32 `ERROR_CRC` / `ERROR_IO_DEVICE` errors and replaced fragile `msg.contains("Hardware I/O fault")` alert checks with typed matching.
- **PawnIO Elevated Path Hardening ([src/providers/windows/vendor/pawnio.rs](src/providers/windows/vendor/pawnio.rs))**: Removed implicit `CHL_PAWNIO_*` environment variable and user-writable `%LOCALAPPDATA%` module fallback when resolving signed `.bin` modules; CHL now loads only explicit `MonitorConfig` paths or Admin-protected `C:\Program Files\PawnIO\modules\`.
- **`docs.rs` Multi-Target Metadata ([Cargo.toml](Cargo.toml))**: Configured `[package.metadata.docs.rs]` with `default-target = "x86_64-pc-windows-msvc"` and both Windows/Linux targets so Windows APIs render cleanly on docs.rs.

### Added
- **Configurable `AlertThresholds` ([src/config.rs](src/config.rs), [src/monitor.rs](src/monitor.rs))**: Made Nonpaged Pool warning/critical GiB, disk temperature warning/critical °C, and NVMe endurance wear % configurable (or disableable via `AlertThresholds::disabled()` / `MonitorConfig::with_alerts(false)`).
- **Per-Provider Circuit Breaker ([src/config.rs](src/config.rs), [src/monitor.rs](src/monitor.rs))**: After 3 consecutive failures, failing providers back off for `provider_failure_backoff` (default `5 s`) without stalling the rest of the snapshot.
- **`QuickSummary` & `prelude` ([src/types/hardware.rs](src/types/hardware.rs), [src/lib.rs](src/lib.rs))**: Added `monitor.quick_summary()` (polls only CPU + RAM + GPU for HUDs/overlays) and `use chromatic_hardware::prelude::*;`.

## [0.5.0-beta.6] — Ergonomic 1-Liners (`gpu_power_watts()`, `measured_power_watts()`, Snapshot Helpers) (`beta` branch)

### Added
- **Ergonomic 1-Liner Accessors ([src/types/hardware.rs](src/types/hardware.rs), [src/monitor.rs](src/monitor.rs))**:
  - Added `GpuSnapshot::{primary_adapter, power_watts, total_power_watts, temperature_celsius, utilization_percent}` (skips software/WARP adapters by default when selecting the primary physical GPU and never fabricates `0.0 W` when unavailable).
  - Added `HardwareSnapshot` convenience methods: `cpu_usage_percent()`, `cpu_temp_celsius()`, `cpu_power_watts()`, `memory_usage_percent()`, `memory_used_gib()`, `memory_total_gib()`, `gpu_temp_celsius()`, `gpu_power_watts()`, `total_gpu_power_watts()`, `gpu_usage_percent()`, `measured_power_watts()`, `battery_percent()`, `download_mbps()`, and `upload_mbps()`.
  - Added direct single-subsystem 1-liners on `HardwareMonitor` & `SharedMonitor`: `gpu_power_watts()`, `total_gpu_power_watts()`, `gpu_temp_celsius()`, `gpu_usage_percent()`, `cpu_power_watts()`, `cpu_temp_celsius()`, `cpu_usage_percent()`, `memory_usage_percent()`, and `measured_power_watts()`.

## [0.5.0-beta.5] — 3-Mode Lifecycle (`Inactive` / `Waiting` / `Active`), Exponential Endurance & Organized Docs (`beta` branch)

### Added & Changed
- **Lifecycle Operating Modes ([config.rs](src/config.rs), [monitor.rs](src/monitor.rs), [lib.rs](src/lib.rs))**: Added `MonitorState::{Inactive, Waiting, Active}` plus `new_inactive()`, `with_state()`, `state()`, and `set_state()` on both `HardwareMonitor` and `SharedMonitor`:
  - `Inactive`: tears down native providers (`providers = None`, zero OS handles/PDH/DXGI/vendor DLLs) and trims memory for near-`0 B` overhead; querying while `Inactive` lazily wakes to `Active` on demand (explicitly incurring cold-init latency on that wake call).
  - `Waiting`: keeps providers initialized and armed for instant response while clearing caches and calling `EmptyWorkingSet` on Windows.
  - `Active`: normal active polling (default).
- **Exponential Multi-Thread Stress & 3-Mode Verification ([examples/endurance_stress.rs](examples/endurance_stress.rs))**: Expanded into a 4-part endurance suite verifying `Inactive`/`Waiting`/`Active` memory & wake timings plus `2 -> 4 -> 8 -> 16 -> 32 -> 64`-thread exponential load waves, mixed uncached bursts, 8,000 fresh polls, and 63 `Inactive <-> Active` churn cycles.
- **Documentation & Creator Note ([docs/NOTE_FROM_CREATOR.md](docs/NOTE_FROM_CREATOR.md), [docs/LIFECYCLE_AND_MODES.md](docs/LIFECYCLE_AND_MODES.md), [docs/README.md](docs/README.md))**: Added a personal creator note apologizing for any edge-case bugs (solo developer working with AI + thank-you), documented the 3 lifecycle modes and wake latency tradeoffs, and indexed every guide under `docs/`.

## [0.5.0-beta.4] — Lazy PDH Initialization, `trim_memory()` & `low_memory_profile()` (`beta` branch)

### Added & Changed (Memory & Cold-Init Optimization)
- **Lazy PDH Initialization ([storage.rs](src/providers/windows/storage.rs), [thermal.rs](src/providers/windows/thermal.rs), [gpu.rs](src/providers/windows/gpu.rs))**: Deferred `\PhysicalDisk(*)`, `\Thermal Zone Information(*)`, and `\GPU Engine(*)` PDH handle creation until first query of those subsystems, reducing cold `HardwareMonitor::new()` work and avoiding unused PDH allocations in selective/low-memory profiles.
- **Working-Set Trimming & Low-Memory Preset ([monitor.rs](src/monitor.rs), [config.rs](src/config.rs))**: Added `HardwareMonitor::trim_memory()` / `SharedMonitor::trim_memory()` (clears internal caches and calls Win32 `EmptyWorkingSet(GetCurrentProcess())`) plus `MonitorConfig::low_memory_profile()`.
- **Active Post-Trim Memory Benchmark ([examples/benchmark.rs](examples/benchmark.rs))**: Added pre-trim vs post-trim + 30 live-poll Working Set and Private Bytes measurements for both `Default` and `MonitorConfig::low_memory_profile()`.

## [0.5.0-beta.3] — Ultra-Lean Mode, Linux `Exact2` Fix & Sustained CPU/RAM Profiling (`beta` branch)

### Fixed (Cross-Platform CI)
- **Ubuntu Clippy `dead_code` Fix ([linux/cpu.rs](src/providers/linux/cpu.rs), [linux/gpu.rs](src/providers/linux/gpu.rs), [linux/mod.rs](src/providers/linux/mod.rs))**: Wired `ThermalSamplingMode::Exact2` cleanly into `LinuxCpuProvider` and `LinuxGpuProvider` (`with_thermal_sampling`), fixing the `-D warnings` error on `average_exact2` on Linux targets.

### Added & Changed (Performance & Low-Memory)
- **Ultra-Lean Configuration Flags ([config.rs](src/config.rs), [monitor.rs](src/monitor.rs), [gpu.rs](src/providers/windows/gpu.rs))**: Added `MonitorConfig::with_flatten_sensors(bool)` (skips cloning all readings into `HardwareSnapshot::sensors` when typed snapshots suffice) and `MonitorConfig::with_gpu_engine_pdh(bool)` (skips opening PDH `\GPU Engine(*)\Utilization Percentage` when vendor telemetry or ultra-low RAM/CPU footprint is preferred).
- **Zero-Alloc Sensor Builders & ADL2 Overdrive5 Memoization ([sensors/cpu.rs](src/sensors/cpu.rs), [sensors/gpu.rs](src/sensors/gpu.rs), [adl.rs](src/providers/windows/vendor/amd/adl.rs))**: Changed sensor helpers to accept `impl Into<SensorId>` without allocating on `&'static str`, and memoized unsupported legacy Overdrive5 fan-percentage probes per AMD adapter.
- **Sustained CPU % & Commit RAM Benchmark ([examples/benchmark.rs](examples/benchmark.rs))**: Added live sustained 10 Hz / 60 Hz CPU % (`GetProcessTimes`), Working Set & Private Bytes (`GetProcessMemoryInfo`), and Ultra-Lean profile timings.

## [0.5.0-beta.2] — `ThermalSamplingMode::Exact2` & GPU Memory/Revision Specs (`beta` branch)

### Added
- **2-Sample `Exact2` Thermal Averaging ([config.rs](src/config.rs), [cpu.rs](src/providers/windows/cpu.rs), [gpu.rs](src/providers/windows/gpu.rs))**: Added `ThermalSamplingMode` (`Standard` | `Exact2`) and `MonitorConfig::with_exact2_thermal(bool)`. When enabled, takes two thermal samples 1 ms apart and averages them for steadier CPU package and GPU readings.
- **Full GPU Board & VRAM Specs ([hardware.rs](src/types/hardware.rs), [adl.rs](src/providers/windows/vendor/amd/adl.rs), [gpu.rs](src/providers/windows/gpu.rs))**: Added DXGI `subsys_id` and `revision` plus cached AMD ADL2 `ADL2_Adapter_MemoryInfo_Get` fields (`vram_type`, e.g., `"GDDR5"`, and `vram_bandwidth_mbps`).

## [0.5.0-beta.1] — Zero-Clone `Arc` Cache, `SharedMonitor`, Adaptive TTLs & GPU PDH Split (`beta` branch)

### Added
- **Zero-Clone Shared Snapshots & Single-Flight Concurrency ([monitor.rs](src/monitor.rs), [lib.rs](src/lib.rs))**: Added `HardwareMonitor::read_all_shared() -> Result<Arc<HardwareSnapshot>, ChlError>` returning zero-copy `Arc` hits with `DataFreshness::Cached`, plus thread-safe `SharedMonitor` coalescing concurrent polling across threads cleanly.
- **Selective Category Polling ([monitor.rs](src/monitor.rs))**: Added `HardwareMonitor::read_selected(&[HardwareCategory])` and `SharedMonitor::read_selected` so callers querying specific subsystems (e.g., CPU + Memory + GPU) skip unselected OS/IOCTL/network probes completely.
- **Adaptive Per-Category Cache TTLs ([config.rs](src/config.rs))**: Added `CategoryCacheTtls`, `MonitorConfig::with_category_ttls()`, `MonitorConfig::with_smart_cache_defaults()` (`cpu`/`memory`/`gpu`/`network`: `100 ms`, `thermal`: `500 ms`, `storage`: `2 s`, `system`: `30 s`), and `MonitorConfig::with_gpu_engine_refresh_interval(Option<Duration>)` (default `250 ms`).
- **Anonymized Diagnostic Dumper ([examples/dump_hardware.rs](examples/dump_hardware.rs))**: Added zero-dependency JSON hardware/status diagnostic example omitting hostnames and drive serials for bug reports.
- **Multi-GPU, Ryzen Math & Cache Tests ([src/tests.rs](src/tests.rs))**: Added unit tests for `Arc::ptr_eq` cache hits, 4-thread `SharedMonitor` single-flight coalescing, `read_selected` skipping unrequested providers, `CategoryCacheTtls`, simulated RTX 4070 / Optimus / Intel Arc setups, and AMD Ryzen SMN/RAPL math.
- **Dual-License Files ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE))**: Added explicit repository license files matching `Cargo.toml` (`MIT OR Apache-2.0`).

### Changed (Performance)
- **GPU PDH Engine Split ([gpu.rs](src/providers/windows/gpu.rs), [windows/mod.rs](src/providers/windows/mod.rs))**: Decoupled `\GPU Engine(*)\Utilization Percentage` polling into a dedicated `engine_pdh` refreshed on `gpu_engine_refresh_interval` (`250 ms` default) while keeping global VRAM counters and ADL2/NVML telemetry live every poll.
- **Zero-Alloc `SensorId` ([sensor.rs](src/types/sensor.rs))**: Changed `SensorId` from `String` to `Cow<'static, str>` with `From<&'static str>`, avoiding heap allocations for static sensor IDs.

## [0.4.0] — Cross-Platform Linux Support, High-Speed Polling & SemVer Hardening (`stable` release)

Promotes all validated user-mode, cross-platform, security, and performance work from `v0.4.0-beta.1` through `v0.4.0-beta.7` to `stable` (with `default = []` keeping PawnIO strictly opt-in so default `stable` remains 100% pure user-mode).

### Highlights
- **Native Linux Providers ([docs/LINUX_SUPPORT.md](docs/LINUX_SUPPORT.md))**: Full pure-Rust user-mode monitoring on Linux (`/proc/stat`, `/proc/cpuinfo`, `/proc/meminfo`, `/proc/diskstats`, `/sys/block`, `/proc/net/dev`, `/sys/class/net`, `/sys/class/drm`, `hwmon`, `/sys/class/power_supply`, DMI, `statvfs`) + live integration tests ([tests/linux_integration.rs](tests/linux_integration.rs)).
- **High-Speed Telemetry Paths ([docs/BENCHMARK_BETA6_VS_BETA1.md](docs/BENCHMARK_BETA6_VS_BETA1.md))**: `GetIfEntry2` LUID-cached network polling (`2.27x` faster p50, `15.3x` faster p99 vs `beta.1`), zero-alloc callback `PdhQuery::for_each_double_array` + ASCII fast path, zero-`HashMap` GPU PDH aggregation, ADL2 30s topology + PMLog capability caching, and `2.25x` faster fresh `monitor.read_all()` (`2.277 ms` p50 vs `5.127 ms` in `beta.1`).
- **Security, UB & Soundness Audit**: Eliminated `STORAGE_DEVICE_DESCRIPTOR` `bool` UB via `core::mem::offset_of!`, fixed AMD ADL2 72-byte `AdlOdnPerformanceStatus` stack ABI layout, aligned `GetLogicalProcessorInformationEx` buffers to 8 bytes, guarded Linux `/proc/stat` parsing, and expanded deterministic fuzz-style, concurrency, and hardware edge-case tests (iGPU-only, 2C/2T CPUs, battery states, `AccessDenied` isolation).
- **History Engine & Public API / SemVer Hardening**: Added `MetricHistory::rate_of_change()`, `samples()`, `to_csv()`, `DoubleEndedIterator` on `RingBuffer`, sealed internal `pdh`/`vendor`/`parsers` modules as `pub(crate)`, and guarded public enums and monitor-owned structs with `#[non_exhaustive]`.
- **Multiplatform CI ([.github/workflows/ci.yml](.github/workflows/ci.yml))**: Automated `windows-latest` and `ubuntu-latest` matrix checking `fmt`, `clippy --all-targets --all-features -- -D warnings`, `test`, `test --all-features`, and `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features` (`actions/checkout@v5`).

## [0.4.0-beta.7] — Multiplatform CI, SemVer Audit & Graceful-Degradation Hardening (`beta` branch)

### Added
- **Multiplatform GitHub Actions CI ([.github/workflows/ci.yml](.github/workflows/ci.yml))**: Added automated matrix verification across `windows-latest` and `ubuntu-latest` (`cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test`, `cargo test --all-features`, and `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features`).
- **Linux Live Integration Tests ([tests/linux_integration.rs](tests/linux_integration.rs))**: Added `#![cfg(target_os = "linux")]` live hardware & `/proc` process integration tests plus 64-bit `clippy::unnecessary_cast` cleanliness on `query_statvfs` ([storage.rs](src/providers/linux/storage.rs)).
- **Graceful Degradation Edge-Case Tests ([src/tests.rs](src/tests.rs))**: Added unit tests for headless/Intel-iGPU-only systems, 2C/2T non-hybrid CPUs without `core id`, desktop/charging/discharging battery states, and non-admin `AccessDenied` provider isolation.

### Changed (Public API & SemVer)
- **Sealed Internal Implementation Modules ([windows/mod.rs](src/providers/windows/mod.rs), [linux/mod.rs](src/providers/linux/mod.rs))**: Changed `pdh`, `vendor`, and `parsers` helper modules from `pub` to `pub(crate)` so FFI and OS-parser internals never leak into the public crate API.
- **SemVer Evolution Guards (`#[non_exhaustive]`) ([error.rs](src/error.rs), [config.rs](src/config.rs), [metrics.rs](src/metrics.rs), [hardware.rs](src/types/hardware.rs), [sensor.rs](src/types/sensor.rs))**: Added `#[non_exhaustive]` on all 11 public enums (`ChlError`, `CacheType`, `AlertSeverity`, `AlertEvidence`, `HardwareCategory`, `SensorUnit`, `SensorValue`, `DataSource`, `Availability`, `DataFreshness`, `ReadingStatus`) and monitor-owned structs (`MonitorConfig`, `HardwareSnapshot`, `MonitorMetrics`, `ProviderMetrics`).
- **MSRV & Documentation Sync ([Cargo.toml](Cargo.toml), [lib.rs](src/lib.rs), [error.rs](src/error.rs))**: Aligned `rust-version = "1.88"` with edition `2024` `let_chains` usage and updated platform docstrings and error text to reference Windows 10/11 and Linux.

## [0.4.0-beta.6] — `GetIfEntry2` Fast Path, ADL2/GPU PDH Optimization & `beta.6` vs `beta.1` Benchmark (`beta` branch)

### Changed (Performance)
- **Network `GetIfEntry2` Fast Path ([network.rs](src/providers/windows/network.rs))**: Added 5-second LUID topology caching (`cached_luids` + reusable `row_scratch`) using `GetIfEntry2` on steady-state polls instead of reallocating `GetIfTable2` every cycle, with automatic full-table fallback on any error/change. Cut `monitor.network()` p50 from `0.670 ms` (`beta.1`) to `0.295 ms` (`2.27x` faster) and p99 from `20.009 ms` to `1.311 ms` (`15.3x` faster).
- **AMD ADL2 Topology & PMLog Capability Cache ([adl.rs](src/providers/windows/vendor/amd/adl.rs))**: Cached active PCI-BDF-deduplicated adapters for 30 seconds and memoized `ADL2_New_QueryPMLogData_Get` support per adapter, skipping unsupported PMLog stacks on Polaris/RX 570 after the first poll.
- **Zero-`HashMap` GPU PDH Aggregation & Vendor Gate ([gpu.rs](src/providers/windows/gpu.rs), [pdh.rs](src/providers/windows/pdh.rs))**: Gated AMD/NVIDIA DLL initialization on physical DXGI adapter vendor IDs, replaced 3 temporary PDH `HashMap`s/`BTreeMap`s with adapter-indexed vectors and deterministic engine sorting, and added a safe ASCII fast path for PDH UTF-16 instance names.
- **Head-to-Head Benchmark (`v0.4.0-beta.6` vs `v0.4.0-beta.1`) ([docs/BENCHMARK_BETA6_VS_BETA1.md](docs/BENCHMARK_BETA6_VS_BETA1.md))**: Fresh `monitor.read_all()` improved from `5.127 ms` (`p50`) / `12.842 ms` (`p95`) / `23.277 ms` (`p99`) in `beta.1` to `2.277 ms` (`p50`) / `3.303 ms` (`p95`) / `4.369 ms` (`p99`) in `beta.6` (`2.25x` p50, `5.33x` p99), while lowering Working Set from `20.89 MiB` to `19.85 MiB`.

### Added
- **Regression Tests ([src/tests.rs](src/tests.rs), [tests/windows_integration.rs](tests/windows_integration.rs))**: Added `windows_gpu_engine_accumulation_and_deterministic_sort` and `network_fast_path_preserves_interfaces_across_polls`.

## [0.4.0-beta.5] — Final Diff Audit, UB Fix & Fair Benchmark Sync (`beta` branch)

### Fixed (Safety & Edge Cases)
- **Storage Descriptor UB Elimination ([storage.rs](src/providers/windows/storage.rs))**: Replaced `.cast::<STORAGE_DEVICE_DESCRIPTOR>().read_unaligned()` (where `windows` 0.61.3 types `RemovableMedia` and `CommandQueueing` as Rust `bool`) with `core::mem::offset_of!` field-by-field unaligned reads and explicit `!= 0` boolean conversion.
- **Volume Metadata Cache Stale Entry Prevention ([storage.rs](src/providers/windows/storage.rs))**: Excluded non-`"Fixed"` drives (`Removable`, `CD-ROM`, etc.) from `volume_meta_cache` and evicted cached entries whenever `GetDiskFreeSpaceExW` fails or reports zero capacity.
- **Linux `/proc/stat` Core Count Overflow/OOM Guard ([cpu.rs](src/providers/linux/cpu.rs))**: Used `id.saturating_add(1).min(4096)` and clamped `logical_processors` to `1..=4096` before allocating `per_core_utilization_percent`.
- **GPU Safety Comment Sync ([gpu.rs](src/providers/windows/gpu.rs))**: Updated `WindowsGpuProvider` `// SAFETY:` documentation to match `IDXGIAdapter3`.

### Changed & Added
- **Fair Fresh vs Cached Benchmark ([examples/benchmark.rs](examples/benchmark.rs))**: Synced `beta` benchmark with `stable` `v0.3.x` split (`=== FRESH READS (all caches disabled) ===` vs `=== CACHED READS (explicit cache hit measurement) ===` asserting `DataFreshness::Cached`).
- **Overnight Audit & Regression Tests ([docs/OVERNIGHT_AUDIT_V040.md](docs/OVERNIGHT_AUDIT_V040.md), [tests.rs](src/tests.rs))**: Documented the full 3-iteration audit (`v0.4.0-beta.3`–`v0.4.0-beta.5`), verified release benchmarks, quota readings, and added targeted regression tests (`percentile` `len = 200` heap branch + wrapped `MetricHistory`, `cpuinfo` cap without `core id`, `map_ioctl_error_to_status`, non-bool `RemovableMedia = 0xAA`, and case-insensitive PDH GPU parsing).

## [0.4.0-beta.4] — History Engine Upgrade, Adversarial & Multi-Thread Tests (`beta` branch)

### Added
- **History Engine ([history.rs](src/history.rs))**: Added `MetricHistory::rate_of_change()`, `MetricHistory::samples()`, and `MetricHistory::to_csv()` for lightweight delta tracking and CSV export.
- **Adversarial & Concurrency Tests ([tests.rs](src/tests.rs), [windows_integration.rs](tests/windows_integration.rs))**:
  - Added deterministic fuzz-style parser resilience test (`adversarial_binary_and_text_parsers_never_panic`) covering SMBIOS, Storage descriptors, NVMe Health logs, and Linux `/proc` parsers across boundary/malformed buffers.
  - Added 3-thread concurrent `HardwareMonitor` Windows integration test (`concurrent_monitors_poll_safely_across_threads`).

## [0.4.0-beta.3] — Security, Safety & Zero-Alloc Audit Fixes (`beta` branch)

### Fixed (Security & Safety)
- **ADL2 `AdlOdnPerformanceStatus` Stack Buffer Overflow ([adl.rs](src/providers/windows/vendor/amd/adl.rs))**: Fixed 60-byte vs 72-byte ABI mismatch with AMD's `ADLODNPerformanceStatus` (removed phantom `i_size`, added `iDCEFClock`, `iGFXClock`, `iUVDClock`, `iVCEClock`) and capped ADL/NVML adapter counts at 256.
- **CPU Topology Alignment & Overflow ([cpu.rs](src/providers/windows/cpu.rs))**: Switched `GetLogicalProcessorInformationEx` backing buffer to 8-byte aligned `Vec<u64>` with `checked_add`.
- **Storage IOCTL Bounds & False-Positive Alerts ([storage.rs](src/providers/windows/storage.rs))**: Clamped `bytes_returned` in `query_device_descriptor` and `probe_nvme_health`, skipped `RemovableMedia` drives and stopped early-break at gap 4, and narrowed `"Hardware I/O fault"` strictly to CRC/device errors (`23 | 1117`).
- **Linux Parser Safety & Offline Cores ([parsers.rs](src/providers/linux/parsers.rs), [cpu.rs](src/providers/linux/cpu.rs))**: Prevented u64 `.sum()` overflow in `/proc/stat`, matched per-core stats by actual `cpuN` index, and capped `logical_processors` cleanly when `core id` is omitted.

### Changed (Performance & API)
- Eliminated full `HardwareSnapshot` deep-clone in `read_all()` when `min_refresh_interval` is `None`.
- Replaced `PdhQuery::read_double_array` per-poll `Vec`/`String` allocations with zero-alloc `for_each_double_array` across GPU, Storage, and Thermal providers.
- Pre-cast `IDXGIAdapter3`, eliminated temporary `HashMap`/`HashSet` allocations in Storage & Network, cached volume metadata, switched IOCTL scratch buffers to stack arrays, and replaced `MetricHistory::percentile` sort with `O(n)` `select_nth_unstable_by` on a stack buffer.
- Added `NetworkInterfaceInfo::is_physical` (`HardwareInterface` bit on Windows, `/sys/class/net/<iface>/device` on Linux) and filtered noisy Windows `WAN Miniport` stubs prior to string allocation.

## [0.4.0-beta.2] — AMD Ryzen PawnIO & NVML Hardening (`beta` branch)

### Added
- **AMD Ryzen CPU Telemetry (`AMDFamily17.bin`) via `experimental-pawnio`**:
  - Added [`PawnIoAmdFamily17`](src/providers/windows/vendor/pawnio.rs) and unified [`PawnIoCpuSession`](src/providers/windows/vendor/pawnio.rs) dispatching on CPU vendor (`GenuineIntel` -> `IntelMSR.bin`, `AuthenticAMD` -> `AMDFamily17.bin`).
  - Reads AMD Family 17h+ SMN `THM_TCON_CUR_TMP` (`0x00059800`) for `Tctl`/`Tdie` package temperature and RAPL MSRs (`0xC0010299`/`0xC001029B`) for package power in Watts (mock/decoder unit-tested on Windows; physical Ryzen verification pending).
  - Added `MonitorConfig::with_pawnio_amd_module` and `CHL_PAWNIO_AMD_MODULE` env resolution.
- **Synced `v0.3.1` NVIDIA NVML Hardening**:
  - Added `nvmlDeviceGetFanSpeed_v2` / `nvmlDeviceGetFanSpeedRPM` (`NvmlFanSpeedInfo` v1) and legacy symbol fallbacks (`nvmlInit`, `nvmlDeviceGetCount`, `nvmlDeviceGetHandleByIndex`).

## [0.4.0-beta.1] — Stage 1: Native Linux Providers (`beta` branch)

### Added
- **Linux Native Providers (`src/providers/linux/`)**:
  - CPU identification, topology, `/proc/stat` total/per-core utilization deltas, `cpufreq` clocks, and `hwmon` package temperature (`coretemp` / `k10temp` / `zenpower`) when exposed.
  - Memory breakdown via `/proc/meminfo` (`MemTotal`, `MemAvailable`, `Slab`/`SReclaimable`/`SUnreclaim`, `Buffers + Cached`, swap, and commit counters).
  - GPU monitoring via `/sys/class/drm/card*` and device `hwmon` (`gpu_busy_percent`, VRAM total/used, temp, fan RPM, power watts).
  - Storage monitoring via `/sys/block`, `/proc/diskstats` throughput/IOPS/queue depth deltas, NVMe `hwmon` temps, and `/proc/mounts` + `statvfs`.
  - Network monitoring via `/sys/class/net` + `/proc/net/dev` upload/download deltas with automatic pruning for offline/vanished interfaces.
  - System, DMI, battery (`/sys/class/power_supply/*`), `/proc` process listings, and `/sys/class/hwmon` + `/sys/class/thermal` sensors.
  - Added [`DataSource`](src/types/sensor.rs) variants `ProcFs`, `SysFs`, `Hwmon`, and `Drm`.
  - Documented Linux distro/hardware compatibility matrix in [docs/LINUX_SUPPORT.md](docs/LINUX_SUPPORT.md) (parser and provider behavior unit-tested on Windows; physical Linux hardware test pending).
- **Synced `v0.3.0` Audit Improvements**:
  - `DataFreshness` micro-cache propagation in `read_all()`, dynamic network LUID pruning, NVMe spare bounds/threshold guards, and `HardwareSnapshot::sensor()`.

## [0.3.0] — Stable Release (Windows Native User-Mode)

Promoted validated user-mode telemetry, diagnostics, and performance optimizations from `v0.3.0-beta.5`. Strictly excludes experimental kernel/PawnIO dependencies.

### Added
- **Freshness & Internal Instrumentation**:
  - Added [`DataFreshness`](src/types/sensor.rs) (`Fresh`, `Cached`, `Stale`) on [`HardwareSnapshot`](src/types/hardware.rs) so callers never confuse cached snapshots (`min_refresh_interval` or `category_cache_ttl`) with freshly measured readings.
  - Added [`MonitorMetrics`](src/metrics.rs) & [`ProviderMetrics`](src/metrics.rs) (`calls`, `cache_hits`, `cache_misses`, `errors`, `last_duration_us`, rolling `p50`/`p95`/`p99`) exposed via `HardwareMonitor::metrics()` and `reset_metrics()`.
  - Added `HardwareSnapshot::sensor(id)` convenience lookup.
- **Native Network Telemetry (`NetworkProvider` / `WindowsNetworkProvider`)**:
  - Enumerates non-loopback/non-tunnel interfaces via Windows IP Helper (`GetIfTable2` + RAII `FreeMibTable`) without Administrator privileges.
  - Tracks link state, negotiated transmit/receive link speeds (`bps`), RX/TX bytes and packets, error counters, and delta-computed live upload/download `B/s` (`monitor.network()`), with `MonitorConfig::with_network(false)` for zero overhead when disabled.
- **Storage Diagnostics & Native NVMe SMART/Health Log**:
  - Added live PDH `read_iops`, `write_iops`, `avg_latency_ms`, and `queue_length` per physical disk.
  - Added native Windows `StorageAdapterProtocolSpecificProperty` NVMe Health Log (`0x02`) probing (`critical_warning`, composite temperature, `available_spare_percent`, `available_spare_threshold_percent`, `percentage_used`, `media_errors`).
  - Added physical disk topology (`30s` default) and health (`5s` default) caching, plus internal disk disappearance detection.
- **RAMMap-Style Kernel Memory & Battery Telemetry**:
  - Added `kernel_paged_bytes`, `kernel_nonpaged_bytes`, `kernel_total_bytes`, `system_cache_bytes`, `handle_count`, and `thread_count` on `MemorySnapshot` (via `GetPerformanceInfo`).
  - Added `BatteryInfo` (`GetSystemPowerStatus`) on `SystemSnapshot`.
  - Added on-demand `monitor.top_processes_by_memory(limit)` and `monitor.top_gpu_processes(limit)`.
- **Evidence-Graded Alerts & Bounded History**:
  - Added `HardwareAlert` with [`AlertEvidence`](src/types/hardware.rs) (`Confirmed`, `StrongIndicator`, `PossibleCause`, `InsufficientEvidence`).
  - Added fixed-capacity `RingBuffer<T>` and `MetricHistory` (`min`, `max`, `avg`, `percentile`, `p50`, `p95`, `p99`).
  - Added configurable 1 ms per-category micro-cache (`MonitorConfig::with_category_cache_ttl`).

### Changed & Audited
- Separated `examples/benchmark.rs` into explicit `FRESH READS` (caches off) and `CACHED READS` (explicit cache hit) sections reporting `min`, `p50`, `avg`, `p95`, `p99`, and `max`.
- Validated NVMe SMART log bounds and alert thresholds so unpopulated `0/0` spare thresholds cannot trigger false critical alerts.
- Pruned offline/disappeared interface counters in `WindowsNetworkProvider` to prevent stale delta spikes or unbounded map growth.

---

## [0.2.0] — Phase 2 (GPU Vendor Telemetry)

- Added read-only GPU vendor telemetry via already-installed driver DLLs with safe absolute/System32 loading:
  - AMD ADL2 (`atiadlxx.dll`) with mutex serialization (`ADL_LOCK`) and deterministic per-allocation freeing (hardware-verified on Radeon RX 570 8GB).
  - NVIDIA NVML (`nvml.dll`) implementation and mock test coverage (not yet validated on physical NVIDIA hardware).
- Preserved strictly unprivileged user-mode execution and Phase 1 isolation guarantees.

---

## [0.1.0] — Phase 1 (Windows Native Monitoring Baseline)

- Initial release with modular trait architecture (`CpuProvider`, `MemoryProvider`, `GpuProvider`, `StorageProvider`, `SystemProvider`, `ThermalProvider`).
- Native Win32/DXGI/WDDM PDH/IOCTL/SMBIOS telemetry for CPU, RAM, GPU (separating global WDDM vs current-process DXGI VRAM), storage volumes & failure prediction, system metadata, and ACPI firmware thermal zones.
- Strict non-fabrication policy with typed `ReadingStatus` & `Availability` on every sensor.
