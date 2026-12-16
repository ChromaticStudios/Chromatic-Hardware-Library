# CHL — Chromatic Hardware Library Documentation

Central documentation index for **CHL (`chromatic-hardware`)** by **Chromatic Studios**.

## Documentation Index

| Document | Scope |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crate layout, provider traits, partial failure isolation, sensor model |
| [LINUX_SUPPORT.md](LINUX_SUPPORT.md) | Linux `/proc`, `/sys`, `hwmon`, DRM, network, and battery coverage (`v0.4.0-beta.1`) |
| [OVERNIGHT_AUDIT_V040.md](OVERNIGHT_AUDIT_V040.md) | 3-iteration overnight audit, UB/security/zero-alloc fixes, benchmarks, and `v0.4.0-beta.6` roadmap (`v0.4.0-beta.3`–`beta.5`) |
| [PHASE1_API_ANALYSIS.md](PHASE1_API_ANALYSIS.md) | Windows 10/11 user-mode API matrix, quirks, and Phase 1 boundaries |
| [PHASE1_FINAL_AUDIT.md](PHASE1_FINAL_AUDIT.md) | Final Phase 1 technical audit, fixes, and Win32/IOCTL safety review |
| [PHASE2_COMPATIBILITY.md](PHASE2_COMPATIBILITY.md) | AMD ADLX/ADL2 & NVIDIA NVML compatibility and Cargo dependency audit |
| [PHASE2_IMPLEMENTATION.md](PHASE2_IMPLEMENTATION.md) | Safe DLL loading, vendor provider integration, and verified hardware matrix |
| [BENCHMARK_AND_COMPARISON.md](BENCHMARK_AND_COMPARISON.md) | Measured release benchmarks: CHL vs CHL-BETA (`experimental-pawnio`) vs LibreHardwareMonitor |
| [BENCHMARK_BETA6_VS_BETA1.md](BENCHMARK_BETA6_VS_BETA1.md) | Head-to-head release benchmark: `v0.4.0-beta.6` vs `v0.4.0-beta.1` (`2.25x` faster `read_all()` p50) |

---

## Branches & Versions

- **`stable` (`v0.4.0`)**: Pure user-mode Windows 10/11 & native Linux (`/proc`, `/sys`, `hwmon`, `/sys/class/drm`, `/sys/class/net`, `/sys/class/power_supply`) monitoring (`default = []` keeps `0` custom drivers and `0` PawnIO active by default), hardened NVIDIA NVML + AMD ADL2/ADLX, `GetIfEntry2` + ADL2/GPU PDH optimizations (`2.25x` faster `read_all()` vs `beta.1`), `MetricHistory` export (`rate_of_change`/`samples`/`to_csv`), SemVer `#[non_exhaustive]` hardening, and multiplatform GitHub Actions CI.
- **`beta` (`v0.5.0-beta.1`)**: High-performance caching & telemetry cycle: zero-clone `read_all_shared() -> Arc<HardwareSnapshot>`, thread-safe single-flight `SharedMonitor`, adaptive `CategoryCacheTtls` (`with_smart_cache_defaults`), `read_selected` partial polling, zero-alloc `SensorId(Cow<'static, str>)`, split `\GPU Engine` PDH cadence (`gpu_engine_refresh_interval`), and `examples/dump_hardware.rs` anonymized diagnostics.
- **`CHL-PIO`**: Dedicated experimental branch for `experimental-pawnio` MSR/SMU telemetry (`IntelMSR.bin` + `AMDFamily17.bin`).

---

## Using `experimental-pawnio` (`beta`)

When compiled with `--features experimental-pawnio`, CHL looks for:
1. `C:\Program Files\PawnIO\PawnIOLib.dll` (loaded via `SafeDll::load_absolute`).
2. Signed CPU modules matching `GenuineIntel` (`IntelMSR.bin`) or `AuthenticAMD` (`AMDFamily17.bin`):
   - `MonitorConfig::with_pawnio_intel_msr_module` / `with_pawnio_amd_module`, or
   - environment variables `CHL_PAWNIO_INTEL_MSR_MODULE` / `CHL_PAWNIO_AMD_MODULE`, or
   - `C:\Program Files\PawnIO\modules\{IntelMSR,AMDFamily17}.bin` / `%LOCALAPPDATA%\ChromaticHardware\pawnio\`.

If either the DLL or the signed `.bin` module is absent, `cpu.temperature.package` and `cpu.power.package` gracefully report `ReadingStatus::Unavailable` without affecting other sensors.

---

## Differentiators & Proposed Features Beyond LibreHardwareMonitor

1. **Windows Memory & Kernel Pool Breakdown (RAMMap-style, no driver required)**:
   - `GetPerformanceInfo` (`KernelPaged`, `KernelNonpaged`, `SystemCache`, `PageSize`, `CommitTotal`, `CommitLimit`) + `NtQuerySystemInformation(SystemMemoryListInformation)` (Zeroed, Free, Standby, Modified, Bad page lists) + top RAM-consuming processes.
   - Detects kernel Nonpaged Pool leaks (like the 13.16 GiB kernel pool exhaustion observed on Windows) directly in pure Rust user-mode.
2. **Per-Process GPU VRAM & Engine Breakdown**:
   - Combine WDDM PDH `\GPU Process Memory(*)` and `\GPU Engine(*)` to list which PIDs consume VRAM and 3D/VideoDecode GPU time.
3. **Storage & Network Live Throughput**:
   - Real-time disk read/write MB/s and queue depth (`\PhysicalDisk(*)\Disk Read Bytes/sec`, `Write Bytes/sec`), plus per-adapter network Rx/Tx Mbps (`GetIfTable2`).
4. **Battery & Power Telemetry (`IOCTL_BATTERY_QUERY_INFORMATION`)**:
   - Design capacity, full-charge capacity, wear %, cycle count, charge/discharge rate (W), and AC/DC status natively in user-mode.
