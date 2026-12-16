# CHL — Chromatic Hardware Library Documentation

Central documentation index for **CHL (`chromatic-hardware`)** by **Chromatic Studios**.

## Documentation Index

| Document | Scope |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crate layout, provider traits, partial failure isolation, sensor model |
| [PHASE1_API_ANALYSIS.md](PHASE1_API_ANALYSIS.md) | Windows 10/11 user-mode API matrix, quirks, and Phase 1 boundaries |
| [PHASE1_FINAL_AUDIT.md](PHASE1_FINAL_AUDIT.md) | Final Phase 1 technical audit, fixes, and Win32/IOCTL safety review |
| [PHASE2_COMPATIBILITY.md](PHASE2_COMPATIBILITY.md) | AMD ADLX/ADL2 & NVIDIA NVML compatibility and Cargo dependency audit |
| [PHASE2_IMPLEMENTATION.md](PHASE2_IMPLEMENTATION.md) | Safe DLL loading, vendor provider integration, and verified hardware matrix |
| [BENCHMARK_AND_COMPARISON.md](BENCHMARK_AND_COMPARISON.md) | Measured release benchmarks: CHL vs CHL-BETA (`experimental-pawnio`) vs LibreHardwareMonitor |

---

## Branches & Versions

- **`stable` (`v0.2.0`)**: Strictly user-mode Windows 10/11 monitoring (`0` custom drivers, `0` kernel access, `0` C/C++).
- **`beta` (`v0.3.0-beta.5`)**: Adds `DataFreshness` & `MonitorMetrics` (`p50`/`p95`/`p99`), native `NetworkSnapshot` (`GetIfTable2`), NVMe SMART/Health log + disk IOPS/latency/queue length, evidence-graded `HardwareAlert`s, RAMMap kernel pool breakdown, battery telemetry, 30 s/5 s storage topology & health caching, 1 ms micro-cache, release LTO tuning, and opt-in `experimental-pawnio`.

---

## Using `experimental-pawnio` (`beta`)

When compiled with `--features experimental-pawnio`, CHL looks for:
1. `C:\Program Files\PawnIO\PawnIOLib.dll` (loaded via `SafeDll::load_absolute`).
2. A signed `IntelMSR.bin` module at:
   - `MonitorConfig::with_pawnio_intel_msr_module(Some(path))`, or
   - environment variable `CHL_PAWNIO_INTEL_MSR_MODULE`, or
   - `C:\Program Files\PawnIO\modules\IntelMSR.bin`.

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
