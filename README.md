# CHL — Chromatic Hardware Library (`chromatic-hardware`)

[![Version](https://img.shields.io/badge/version-0.3.1-purple.svg)](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6.svg)](https://microsoft.com)
[![Language](https://img.shields.io/badge/rust-1.85%2B%20(edition%202024)-DEA584.svg)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-blue.svg)](Cargo.toml)
[![Mode](https://img.shields.io/badge/mode-Pure%20Rust%20User--Mode-brightgreen.svg)](docs/ARCHITECTURE.md)

> **Current branch version:** `v0.3.1` (`stable` branch) | **Experimental branch:** `beta`

**CHL (Chromatic Hardware Library)** is a pure-Rust, user-mode hardware monitoring library created by **Chromatic Studios**.

It is distributed as a standard Cargo crate (`MIT OR Apache-2.0`) with zero C/C++ build steps, no custom kernel drivers (which reduces AV/Defender surface compared to unsigned/legacy Ring-0 drivers), no Windows services, and no external executables (`wmic`, `powershell`, etc.).

## Branches: `stable` vs `beta`

| Track | Branch | Version | Scope |
|---|---|---|---|
| **Stable** | `stable` | `0.3.1` | **100% user-mode** Windows 10/11 native APIs + already-installed GPU driver DLLs (AMD ADL2/ADLX, NVIDIA NVML). Zero kernel drivers, zero PawnIO/MSR access, works completely unprivileged. |
| **Beta / Experimental** | `beta` | `0.4.0-beta.2+` | Experimental channel for Linux native monitoring (`/proc`/`/sys`/`hwmon`) and opt-in `experimental-pawnio` (Intel MSRs + AMD Ryzen SMU/RAPL). |

## Installation & Integrating into a Rust App

From crates.io (once published):
```sh
cargo add chromatic-hardware
```

Or directly from a local workspace path / Git repository while developing:
```toml
[dependencies]
chromatic-hardware = { path = "../Chromatic Hardware Monitor" }
# optional serde serialization:
# chromatic-hardware = { path = "../Chromatic Hardware Monitor", features = ["serde"] }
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

## Quick Start

```rust
use std::thread;
use std::time::Duration;
use chromatic_hardware::HardwareMonitor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut monitor = HardwareMonitor::new()?;

    // Brief interval so rate counters (CPU/GPU utilization) have two samples.
    thread::sleep(Duration::from_millis(300));

    let snapshot = monitor.read_all()?;

    println!("Freshness: {:?}", snapshot.freshness);
    println!("CPU: {}", snapshot.cpu.info.name);
    if let Some(ram) = snapshot.sensor("memory.physical.utilization") {
        println!("RAM load: {:?} {}", ram.value, ram.unit);
    }

    for sensor in &snapshot.sensors {
        println!(
            "[{}] {} = {:?} {} ({})",
            sensor.category, sensor.name, sensor.value, sensor.unit, sensor.status
        );
    }

    Ok(())
}
```

You can also query individual subsystems, snapshot freshness (`DataFreshness::Fresh` vs `Cached`), internal latency instrumentation, historical percentiles, and on-demand process rankings directly:
- `monitor.cpu()`, `monitor.memory()`, `monitor.gpu()`, `monitor.storage()`, `monitor.network()`, `monitor.system()`, `monitor.thermal()`
- `monitor.metrics()` / `monitor.reset_metrics()` (`calls`, `cache_hits`, `cache_misses`, `p50`/`p95`/`p99`)
- `snapshot.sensor("cpu.utilization.total")`
- `monitor.processes()`, `monitor.top_processes_by_memory(limit)`, `monitor.top_gpu_processes(limit)`
- `RingBuffer<T>` & `MetricHistory` (`min`/`max`/`avg`/`p50`/`p95`/`p99`)

## Capabilities (`v0.3.0`, Windows 10 / 11 User-Mode)

| Domain | Supported Metrics | Interfaces Used |
|---|---|---|
| **CPU** | Brand/vendor, physical cores, logical processors, packages, cache hierarchy, hybrid efficiency classes, total & per-core utilization (%), OS-reported current & nominal max frequency (MHz) | `CPUID`, Registry, `GetLogicalProcessorInformationEx`, `GetSystemTimes`, PDH, `CallNtPowerInformation` |
| **Memory** | Physical RAM total/available/used/load %, pagefile total/available, virtual memory total/available, commit total/limit, plus RAMMap-style breakdown (`kernel_paged_bytes`, `kernel_nonpaged_bytes`, `kernel_total_bytes`, `system_cache_bytes`, `handle_count`, `thread_count`) | `GlobalMemoryStatusEx`, `GetPerformanceInfo` |
| **GPU** | Adapter name, PCI vendor/device IDs, LUID, dedicated VRAM total, global VRAM/shared used (PDH), current-process VRAM/shared used (DXGI), per-engine utilization, per-process GPU memory (`top_gpu_processes`), plus vendor temperature, fan RPM/%, core/memory clocks, and power (W) when driver DLLs are installed | DXGI (`IDXGIFactory1` / `IDXGIAdapter3`), WDDM PDH, AMD ADL2 (`atiadlxx.dll`) / ADLX probe, NVIDIA NVML (`nvml.dll`) |
| **Storage** | Physical disk model/vendor/serial/firmware/bus/capacity, live throughput, read/write IOPS, avg latency (ms), queue depth, logical volumes, independent SMART failure-prediction flag, storage temperature & NVMe SMART/Health log (spare %, wear used %, media errors) | `GetLogicalDriveStringsW`, `GetDiskFreeSpaceExW`, `GetVolumeInformationW`, `IOCTL_STORAGE_QUERY_PROPERTY` (including `StorageAdapterProtocolSpecificProperty`), `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`, `IOCTL_STORAGE_PREDICT_FAILURE`, PDH `\PhysicalDisk(*)` |
| **Network** | Non-loopback interface alias, description, link state, negotiated Tx/Rx link speed (bps), RX/TX byte & packet counters, error counters, live download/upload B/s & aggregate totals (disable with `MonitorConfig::with_network(false)` for zero overhead) | IP Helper API (`GetIfTable2`, `FreeMibTable`) |
| **System & Alerts** | OS name (with Windows 11 build normalization), version, build/UBR, architecture, hostname, uptime, SMBIOS BIOS/System/Baseboard identity, battery status (`GetSystemPowerStatus`), process count & on-demand top processes, and evidence-graded `HardwareAlert` diagnostics (`AlertEvidence`: `Confirmed`, `StrongIndicator`, `PossibleCause`, `InsufficientEvidence`) | Registry, `GetNativeSystemInfo`, `GetTickCount64`, `GetSystemFirmwareTable(RSMB)`, `GetSystemPowerStatus`, `GetPerformanceInfo`, `CreateToolhelp32Snapshot`, `GetProcessMemoryInfo` |
| **Thermal** | ACPI Firmware Thermal Zones (motherboard/OEM firmware only, not CPU package) | PDH `\Thermal Zone Information(*)\Temperature` |

## Known Limitations & Hardware Verification Matrix

CHL **never fabricates sensor values** and **never installs kernel drivers or accesses MSRs/I/O ports** on `stable`:

- **Hardware verified vs device-dependent**:
  - **Verified on real hardware**: Windows 11 Pro (x86_64), Intel Core i5-12600KF, 16 GiB DDR4, AMD Radeon RX 570 8GB (ADL2 temp/fan/core-clock/power verified; hotspot/memory temp/idle mem clock reported `Unsupported` by hardware), Seagate SATA HDDs (`IOCTL_STORAGE_PREDICT_FAILURE`, temperature, IOPS/latency), SK hynix BC901 NVMe (`StorageAdapterProtocolSpecificProperty` SMART/Health log + IOPS/latency verified; `IOCTL_STORAGE_PREDICT_FAILURE` reported `HardwareNotSupported`), USB flash drive, TP-Link Wi-Fi adapter (`GetIfTable2`), and ACPI `\_TZ.TZ00`.
  - **Implemented & unit/mock tested (not yet verified on physical hardware)**: NVIDIA NVML (`nvml.dll`, GeForce/RTX coverage also varies by SKU/driver), laptop battery discharge/charge telemetry (`GetSystemPowerStatus` verified as AC desktop), and multi-GPU / RAID configurations.
- **CPU package/core temperatures & RAPL power**: Explicitly reported as `ReadingStatus::Unsupported` in user-mode Windows (`stable` does not bundle or require kernel drivers).
- **CPU frequency (`CallNtPowerInformation`)**: Under modern Hardware-Controlled Performance States (HWP), Windows often reports nominal/base MHz rather than live per-core boost telemetry.
- **GPU memory scope**: Global adapter VRAM/shared usage (`gpu.*.vram.used`, `gpu.*.shared.used`) comes strictly from WDDM PDH counters; DXGI `QueryVideoMemoryInfo` is current-process only (`gpu.*.process.vram.used`, `gpu.*.process.shared.used`).
- **Storage SMART & NVMe probing**: SATA failure prediction (`IOCTL_STORAGE_PREDICT_FAILURE`) and NVMe Health Log (`StorageAdapterProtocolSpecificProperty`) depend on storage miniport driver support; USB bridges or locked controllers may return `HardwareNotSupported`, `AccessDenied`, or `QueryFailed`.
- **Rate counters**: CPU utilization, GPU utilization, and network throughput return `ReadingStatus::Unavailable` / `None` on the first sample before a delta exists (`HardwareMonitor::new()` primes CPU/GPU/storage baselines automatically; network requires two polls separated by an interval).
- **Alert evidence grading**: `HardwareAlert::evidence` distinguishes `Confirmed` firmware faults from `StrongIndicator` anomalies and `PossibleCause` OS symptoms — CHL never claims a physical cable is unplugged when the OS only reports communication/disappearance errors.

## Architecture & Docs

- [Changelog](CHANGELOG.md)
- [Architecture Overview](docs/ARCHITECTURE.md)
- [Phase 1 API Analysis Matrix](docs/PHASE1_API_ANALYSIS.md)
- [Phase 1 Final Technical Audit](docs/PHASE1_FINAL_AUDIT.md)
- [Phase 2 Compatibility Research](docs/PHASE2_COMPATIBILITY.md)
- [Phase 2 Implementation Notes](docs/PHASE2_IMPLEMENTATION.md)
- [Benchmark & Comparison](docs/BENCHMARK_AND_COMPARISON.md)

## Roadmap

1. **Phase 1 (`v0.1.0`, Closed)**: Windows 10/11 native documented user-mode APIs.
2. **Phase 2 (`v0.2.0`, Closed)**: Read-only GPU vendor telemetry via already-installed driver DLLs (AMD ADL2/ADLX, NVIDIA NVML) with safe DLL loading.
3. **Phase 3 (`v0.3.1`, Current Stable)**: Performance Engine (`DataFreshness`, `MonitorMetrics`, `p50`/`p95`/`p99`), native `NetworkSnapshot` (`GetIfTable2`), NVMe Health Log & disk IOPS/latency/queue depth, evidence-graded `HardwareAlert`s, RAMMap kernel pool diagnostics, battery, `RingBuffer`/`MetricHistory`, and hardened NVIDIA NVML fan RPM / fallback symbols.
4. **Phase 4 (`0.4.0-beta` -> `1.0.0`)**: Multiplatform providers (Linux `/proc`/`/sys`/`hwmon`/`DRM` first) sharing the same public API, plus experimental `beta`-only extensions.

## License

Dual-licensed under `MIT OR Apache-2.0`.
