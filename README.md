# CHL — Chromatic Hardware Library (`chromatic-hardware`)

[![Version](https://img.shields.io/badge/version-0.9.0-blue.svg)](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/releases)
[![CI](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/actions/workflows/ci.yml/badge.svg?branch=stable)](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20%7C%20Linux-0078D6.svg)](docs/LINUX_SUPPORT.md)
[![Language](https://img.shields.io/badge/rust-1.88%2B%20(edition%202024)-DEA584.svg)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-blue.svg)](Cargo.toml)

**Language:** English | [Español](README.es.md)

> **Current release:** `v0.9.0` (`stable` branch, `default = ["prometheus"]` pure user-mode) | **RC branch:** `beta` (`v1.0.0-rc.2`) | **PawnIO branch:** `CHL-PIO` (synced with `v0.9.0`)  
> 📖 New here? Read the [Creator's Note](docs/NOTE_FROM_CREATOR.md) and the [Documentation Index](docs/README.md).

**CHL (Chromatic Hardware Library)** is a pure-Rust hardware monitoring library created by **Chromatic Studios**.

It is distributed as a standard Cargo crate (`MIT OR Apache-2.0`) with zero C/C++ build steps, no bundled custom kernel drivers (which reduces AV/Defender surface compared to unsigned/legacy Ring-0 drivers), no Windows services, and no external executables (`wmic`, `powershell`, etc.).

## Branches: `stable` vs `beta`

| Track | Branch | Version | Scope |
|---|---|---|---|
| **Stable** | `stable` | `0.9.0` | **Pre-1.0 API freeze, hardened concurrency & cross-platform parity** (`default = ["prometheus"]`, pure user-mode, zero drivers or PawnIO active by default): `MonitorLoop`/`MonitorSubscription` + reentrancy-safe `on_alert`/`on_error` + post-stop disconnect guard, `SharedMonitor` poison cache clear, strong `#[non_exhaustive]` enums & `AdapterId`, `ProviderSet::builder()`, extended Linux battery (W/V/cycles/health), unified Win/Linux NVML throttle decode (`HardwareSlowdown`), cgroups v1/v2 `ContainerLimits` with ancestor walk, Linux `hwmon` chassis fans & voltages, and cached `thermal_throttle` probing. |
| **Beta / Development** | `beta` | `1.0.0-rc.2` | 1-line API (`quick()`, `snapshot()`, `watch()` with lock-free fast path), typed SMBIOS Type 17/27/39 (`MemoryType`, `CoolingDeviceType`, `PowerSupplyInfo`), Linux `hwmon` `power_sensors` (`#[cfg(test)]` CI fix), and launch/marketing kit (`docs/LAUNCH_AND_MARKETING.md`). |
| **PawnIO Experimental** | `CHL-PIO` | `0.9.0` | Dedicated branch exclusively for `experimental-pawnio` kernel-assisted MSR/SMU telemetry (`IntelMSR.bin` + `AMDFamily17.bin`), synced with `v0.9.0`. |

### User-Mode Scope & Platform Limits
- **Linux RAPL (`/sys/class/powercap`)**: Reading `energy_uj` usually requires elevated read permissions; when restricted, CHL honestly reports `ReadingStatus::AccessDenied` rather than fabricating `0 W`.
- **Windows CPU frequency & motherboard sensors**: In default user-mode (no custom Ring-0 driver, anti-cheat/Defender safe), Windows reports OS-nominal CPU clocks under HWP and does **not** expose Super-I/O chips, VRM voltages, chassis fan RPMs, or CPU package power without `experimental-pawnio`.

## Installation & Integrating into a Rust App

From crates.io:
```sh
cargo add chromatic-hardware
```

Or directly from a local workspace path / Git repository while developing:
```toml
[dependencies]
chromatic-hardware = { path = "../Chromatic Hardware Monitor" }
# optional features (`prometheus` is enabled by default on `0.8.0`):
# chromatic-hardware = { path = "../Chromatic Hardware Monitor", default-features = false }
# chromatic-hardware = { path = "../Chromatic Hardware Monitor", features = ["serde", "experimental-pawnio"] }
```

In a real application loop, create `HardwareMonitor` once, reuse it across ticks (so PDH, DXGI, and ADL2 sessions stay open with zero per-poll re-init), and set `min_refresh_interval` if multiple UI/API callers read snapshots concurrently:

```rust
use std::time::Duration;
use chromatic_hardware::{HardwareMonitor, MonitorConfig, ReadingStatus};

let config = MonitorConfig::new()
    .with_min_refresh_interval(Some(Duration::from_millis(500)))
    .with_category_cache_ttl(Some(Duration::from_millis(1)))
    .with_include_processes(false);

let mut monitor = HardwareMonitor::with_config(config)?;
```

## Quick Start (1-Line, 3-Line & Full Examples)

On `v1.0.0-rc.2` (`beta`), getting hardware metrics is literally one line:

```rust
let q = chromatic_hardware::quick()?;
println!("GPU: {:?} W | {:?} °C | RAM: {:?}%", q.gpu_power_watts, q.gpu_temp_celsius, q.memory_usage_percent);
```

Need Watts, temperature, or usage with an explicit monitor instance? CHL gives you 1-liner shortcuts on both `HardwareMonitor` / `SharedMonitor` and `HardwareSnapshot`:

```rust
use chromatic_hardware::prelude::*;

let mut monitor = HardwareMonitor::new()?;
let q = monitor.quick_summary();
println!("GPU: {:?} W | {:?} °C | Measured total: {:?} W", q.gpu_power_watts, q.gpu_temp_celsius, q.measured_power_watts);
println!("RAM: {:?}% ({:?} GiB used)", monitor.memory_usage_percent(), monitor.read_all()?.memory_used_gib());
```

Or poll the full snapshot with typed categories and per-sensor statuses:

```rust
use std::thread;
use std::time::Duration;
use chromatic_hardware::HardwareMonitor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut monitor = HardwareMonitor::new()?;

    // Brief interval so rate counters (CPU/GPU utilization) have two samples.
    thread::sleep(Duration::from_millis(300));

    let snapshot = monitor.read_all()?;

    println!("CPU: {}", snapshot.cpu.info.name);
    println!(
        "RAM: {} / {} bytes ({:.1}%)",
        snapshot.memory.used_physical_bytes,
        snapshot.memory.total_physical_bytes,
        snapshot.memory.utilization_percent
    );

    for sensor in &snapshot.sensors {
        println!(
            "[{}] {} = {:?} {} ({})",
            sensor.category, sensor.name, sensor.value, sensor.unit, sensor.status
        );
    }

    Ok(())
}
```

You can also query individual subsystems, performance metrics, historical percentiles, and on-demand process rankings directly:
- `monitor.cpu()`, `monitor.memory()`, `monitor.gpu()`, `monitor.storage()`, `monitor.network()`, `monitor.system()`, `monitor.thermal()`
- `monitor.metrics()` / `monitor.reset_metrics()` (`calls`, `cache_hits`, `cache_misses`, `p50`/`p95`/`p99`)
- `monitor.processes()`, `monitor.top_processes_by_memory(limit)`, `monitor.top_gpu_processes(limit)`
- `RingBuffer<T>` & `MetricHistory` (`min`/`max`/`avg`/`p50`/`p95`/`p99`/`rate_of_change`/`samples`/`to_csv`)

## Capabilities (`v0.8.0`, Windows 10/11 & Linux `/proc`/`/sys`)

| Domain | Supported Metrics | Interfaces Used |
|---|---|---|
| **CPU** | Brand/vendor, physical cores, logical processors, packages, cache hierarchy, hybrid efficiency classes, total & per-core utilization (%), OS-reported current & nominal max frequency (MHz); optional Intel Package Temp & Package Power (`experimental-pawnio` when elevated with signed PawnIO + `IntelMSR.bin`) | `CPUID`, Registry, `GetLogicalProcessorInformationEx`, `GetSystemTimes`, PDH, `CallNtPowerInformation`, optional `PawnIOLib.dll` |
| **Memory** | Physical RAM total/available/used/load %, pagefile total/available, virtual memory total/available, commit total/limit, plus RAMMap-style breakdown (`kernel_paged_bytes`, `kernel_nonpaged_bytes`, `kernel_total_bytes`, `system_cache_bytes`, `handle_count`, `thread_count`) | `GlobalMemoryStatusEx`, `GetPerformanceInfo` |
| **GPU** | Adapter name, PCI vendor/device IDs, LUID, dedicated VRAM total, global VRAM/shared used (PDH), current-process VRAM/shared used (DXGI), per-engine utilization, per-process GPU memory (`top_gpu_processes`), plus vendor temperature, fan RPM/%, core/memory clocks, and power (W) when driver DLLs are installed | DXGI (`IDXGIFactory1` / `IDXGIAdapter3`), WDDM PDH, AMD ADL2 (`atiadlxx.dll`), NVIDIA NVML (`nvml.dll`) |
| **Storage** | Physical disk model/vendor/serial/firmware/bus/capacity, live throughput, read/write IOPS, avg latency (ms), queue depth, logical volumes, independent SMART failure-prediction flag, storage temperature & NVMe SMART/Health log (spare %, wear used %, media errors) | `GetLogicalDriveStringsW`, `GetDiskFreeSpaceExW`, `GetVolumeInformationW`, `IOCTL_STORAGE_QUERY_PROPERTY` (including `StorageAdapterProtocolSpecificProperty`), `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`, `IOCTL_STORAGE_PREDICT_FAILURE`, PDH `\PhysicalDisk(*)` |
| **Network** | Non-loopback interface alias, description, link state, negotiated Tx/Rx link speed (bps), RX/TX byte & packet counters, error counters, live download/upload B/s & aggregate totals (disable with `MonitorConfig::with_network(false)` for zero overhead) | IP Helper API (`GetIfTable2`, `GetIfEntry2`, `FreeMibTable`) |
| **System & Alerts** | OS name (with Windows 11 build normalization), version, build/UBR, architecture, hostname, uptime, SMBIOS BIOS/System/Baseboard identity, battery status (`GetSystemPowerStatus`), process count & on-demand top processes, and evidence-graded `HardwareAlert` diagnostics (`AlertEvidence`: `Confirmed`, `StrongIndicator`, `PossibleCause`, `InsufficientEvidence`) | Registry, `GetNativeSystemInfo`, `GetTickCount64`, `GetSystemFirmwareTable(RSMB)`, `GetSystemPowerStatus`, `GetPerformanceInfo`, `CreateToolhelp32Snapshot`, `GetProcessMemoryInfo` |
| **Thermal** | ACPI Firmware Thermal Zones (motherboard/OEM firmware only, not CPU package) | PDH `\Thermal Zone Information(*)\Temperature` |

## Windows vs Linux Parity

| Capability | Windows 10/11 | Linux |
|---|---|---|
| CPU utilization & topology | Win32 + PDH | `/proc/stat`, `/proc/cpuinfo` |
| CPU temp / power | Opt-in `experimental-pawnio` (Admin) | `hwmon` (temp) + `powercap`/RAPL (when readable, `v0.6.0`) |
| RAM & commit / kernel pools | `GlobalMemoryStatusEx` + `GetPerformanceInfo` | `/proc/meminfo` (no Win32 pool metrics) |
| GPU VRAM / engines / vendor | DXGI + WDDM PDH + AMD ADL2 + NVIDIA NVML | DRM + `hwmon` (`amdgpu` best; NVIDIA/Intel limited) |
| Storage throughput / SMART | PDH + IOCTL + NVMe Health Log | `/proc/diskstats` + `hwmon` temp (no NVMe wear log yet) |
| Network | IP Helper (`GetIfTable2` / `GetIfEntry2`) | `/proc/net/dev` + `/sys/class/net` |

## Breaking Changes (`0.5.1` → `0.6.0`)

Category snapshots (`CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `DiskHealthInfo`, `NvmeHealthInfo`) and `QuickSummary` are now `#[non_exhaustive]` and implement `Default`. Replace struct literals with `Default::default()` and field assignments (secondary structs `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `NetworkInterfaceInfo`, and `HardwareAlert` remain exhaustive in `v0.6.0`).

## Limitations (By Design & Current Scope)

CHL **never fabricates sensor values** and **never installs kernel drivers or accesses MSRs/I/O ports**. Because Windows 10/11 does not expose a universal user-mode API for motherboard/super-I/O or vendor thermal telemetry:

- **CPU frequency (`CallNtPowerInformation`)**: Under modern Hardware-Controlled Performance States (HWP), Windows often reports nominal/base MHz rather than live per-core boost telemetry.
- **GPU memory scope**: Global adapter VRAM/shared usage (`gpu.*.vram.used`, `gpu.*.shared.used`) comes strictly from WDDM PDH counters; DXGI `QueryVideoMemoryInfo` is current-process only and is exposed separately (`gpu.*.process.vram.used`, `gpu.*.process.shared.used`).
- **CPU package/core temperatures** are explicitly reported as `ReadingStatus::Unsupported` in default user-mode builds (`stable` and default `beta` features). On `beta`, enabling opt-in feature `experimental-pawnio` loads an already-installed `C:\Program Files\PawnIO\PawnIOLib.dll` and a signed `IntelMSR.bin` / `AMDFamily17.bin` from `MonitorConfig::with_pawnio_intel_msr_module` / `with_pawnio_amd_module` or Admin-protected `C:\Program Files\PawnIO\modules\` to read Intel/AMD telemetry. Because `\\.\PawnIO` enforces an Administrator DACL by default, non-elevated runs report `ReadingStatus::AccessDenied` (and missing DLL/module reports `ReadingStatus::Unavailable`).
- **GPU vendor telemetry (Phase 2)** reads already-installed `atiadlxx.dll` (AMD, hardware-verified on Radeon RX 570 8GB) or `nvml.dll` (NVIDIA, implemented and mock-tested, **not yet validated on physical NVIDIA hardware**; GeForce/RTX metric coverage also varies by model and driver). Missing vendor DLLs report `ReadingStatus::Unavailable` and never fail Phase 1 monitoring. Some GPUs (e.g., RX 570 Polaris) do not expose hotspot/memory temps or idle memory clocks via ADL and report `ReadingStatus::Unsupported` for those sensors.
- **Validated hardware scope**:
  - **Windows (physical):** Windows 11 Pro (`x86_64`), Intel Core i5-12600KF, 16 GiB DDR4, AMD Radeon RX 570 8GB, SATA/NVMe/USB drives, and ACPI `\_TZ.TZ00`.
  - **Linux (virtualized — GitHub Codespaces):** Verified on Ubuntu 24.04.5 LTS (`6.8.0-1073-azure`, `rustc 1.100.1`, AMD EPYC 9V74 VM): `42/42` unit, `2/2` `linux_integration`, `6/6` `shared_monitor_concurrency`, and `7/7` doctests passing, with `dump_hardware` cleanly reporting `Unavailable`/`Unsupported` for absent virtual sensors. *(Minor known issue: Hyper-V DRM `0x1414:0x0006` currently reports `is_software: false`.)*
  - **Linux `powercap` RAPL & bare-metal:** Many distros restrict `energy_uj` to `0400 root:root` (CVE-2020-8694), so unprivileged runs report `ReadingStatus::AccessDenied` unless udev rules grant read access. Physical bare-metal Linux validation of live RAPL and `hwmon` (`coretemp`/`k10temp`) is still pending.
  - Other hardware combinations should be treated as ready for integration testing rather than universally validated.
- **ACPI thermal zones** represent firmware/motherboard thermal zones (often absent or static stubs on desktops), never CPU package temperature, and report `ReadingStatus::Unavailable` when absent.
- **Storage SMART probing** queries `IOCTL_STORAGE_PREDICT_FAILURE` (failure-prediction flag only, not full SMART attribute logs) independently from `StorageDeviceTemperatureProperty`; drivers/controllers may return `ReadingStatus::AccessDenied` or `ReadingStatus::HardwareNotSupported`.
- **Rate counters** (CPU total/per-core utilization, GPU engine utilization) return `ReadingStatus::Unavailable` on the very first sample before a delta exists (`HardwareMonitor::new()` primes baseline CPU/GPU samples automatically; allow a short interval before `read_all()`).

## Architecture & Docs

- [Documentation Index](docs/README.md)
- [Creator's Note (Solo Dev + AI)](docs/NOTE_FROM_CREATOR.md)
- [Lifecycle Operating Modes (`Inactive` / `Waiting` / `Active`)](docs/LIFECYCLE_AND_MODES.md)
- [Changelog](CHANGELOG.md)
- [Linux Support & Distro Coverage](docs/LINUX_SUPPORT.md)
- [Architecture Overview](docs/ARCHITECTURE.md)
- [Phase 1 API Analysis Matrix](docs/PHASE1_API_ANALYSIS.md)
- [Phase 1 Final Technical Audit](docs/PHASE1_FINAL_AUDIT.md)
- [Phase 2 Compatibility Research](docs/PHASE2_COMPATIBILITY.md)
- [Phase 2 Implementation Notes](docs/PHASE2_IMPLEMENTATION.md)
- [Benchmark & Comparison (CHL vs CHL-BETA vs LHM)](docs/BENCHMARK_AND_COMPARISON.md)
- [Benchmark (`v0.4.0-beta.6` vs `v0.4.0-beta.1`)](docs/BENCHMARK_BETA6_VS_BETA1.md)

## Roadmap

1. **Phase 1 (`v0.1.0`, Closed)**: Windows 10/11 native documented user-mode APIs.
2. **Phase 2 (`v0.2.0`, Closed)**: Read-only GPU vendor telemetry via already-installed driver DLLs (AMD ADL2/ADLX, NVIDIA NVML) with safe DLL loading.
3. **Phase 3 (`v0.3.0` / `v0.3.1`, Closed)**: Performance Engine (`DataFreshness`, `MonitorMetrics`, `p50`/`p95`/`p99`), native `NetworkSnapshot`, NVMe Health Log & disk IOPS/latency/queue depth, evidence-graded `HardwareAlert`s, RAMMap kernel pool diagnostics, battery, and `RingBuffer`/`MetricHistory`.
4. **Phase 4 (`stable` v0.4.0, Closed)**: Native Linux providers, `GetIfEntry2` + ADL2/GPU PDH latency optimizations, History Engine export, SemVer `#[non_exhaustive]` & multiplatform CI (`windows-latest` + `ubuntu-latest`), published on crates.io.
5. **Phase 5 (`stable` v0.5.0 / v0.5.1, Closed)**: `MonitorState::{Inactive, Waiting, Active}` lifecycle modes, `QuickSummary`, 1-liner accessors, `to_prometheus()` zero-dep export, `prelude`, no-lies snapshot status (`is_ok()`, `is_degraded()`, `providers_ok()`, `has_sensor_errors()`, `ReadingStatus::is_error()`, `Option` memory helpers), typed `ReadingStatus::IoFault`, `AlertThresholds::validate()`, per-provider circuit breaker persistence, `EmptyWorkingSet` decoupled from `MonitorState`, CPU/GPU init isolation on Windows, `try_with_providers()`, hardened PawnIO module resolution, zero-clone `Arc<HardwareSnapshot>`, `SharedMonitor`, `CategoryCacheTtls`, `read_selected`, lazy PDH init + `trim_memory()` + `low_memory_profile()`, `Exact2` thermal averaging, extended GPU specs, `[package.metadata.docs.rs]` Windows+Linux docs, organized `docs/` + `README.es.md`, and `examples/{dump_hardware,endurance_stress}.rs`.
6. **Phase 6 (`stable` v0.6.0, Current)**: Non-blocking `SharedMonitor::latest_snapshot()` with strict `inner` → `latest_snapshot` lock ordering, double-checked locking, exact `cache_misses` partial-poll publication guard (`smart_defaults()` / `BreakerOpen`), `fast_path_hits` merged into `metrics()`, `PollOutcome::BreakerOpen` hygiene, `InitializationFailed` sensor mapping, `#[non_exhaustive]` + `Default` on category snapshots & `QuickSummary`, hardened Linux `powercap` RAPL (multi-socket, suspend guard, `AccessDenied`, root `enabled` check) + prioritized `hwmon`, and verified on Linux in GitHub Codespaces (`Ubuntu 24.04.5 LTS`, `6.8.0-1073-azure`).

## License

Dual-licensed under `MIT OR Apache-2.0` ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).
