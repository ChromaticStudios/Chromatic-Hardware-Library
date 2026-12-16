# Benchmark & Comparison: CHL vs CHL-BETA (PawnIO) vs LibreHardwareMonitor

All measurements captured on the exact same physical host on **2026-12-16** (release builds, standard non-admin user session):
- **OS**: Windows 11 Pro 26H2 (Build 26300.10251, x86_64)
- **CPU**: 12th Gen Intel Core i5-12600KF (10 physical cores / 16 logical processors)
- **RAM**: 16 GiB DDR4 (15.85 GiB usable)
- **GPU**: AMD Radeon RX 570 Series 8GB (`1002:67DF`, ADL `7.23.19.1541`)
- **Storage**: 2x SATA HDD (`ST2000DM005`, `ST1000DM010`), 1x NVMe (`BC901 SK hynix 256GB`), 1x USB flash drive, 6 logical volumes
- **PawnIO host state**: `PawnIO` kernel service `RUNNING`, `C:\Program Files\PawnIO\PawnIOLib.dll` present; no `.bin` module pre-installed under `C:\Program Files\PawnIO\modules\` (CHL-BETA gracefully reports `Unavailable` for `cpu.temperature.package` / `cpu.power.package` until an explicit signed `IntelMSR.bin` path is provided).
- **LHM binary tested**: `C:\Program Files\PowerMonitor\LibreHardwareMonitorLib.dll` running under `.NET 10.0` (`Release`).

---

## 1. Speed & Memory Benchmark Results (Measured)

### Startup & Footprint

| Metric | CHL (`v0.2.0` / default) | CHL-BETA (`experimental-pawnio`) | LibreHardwareMonitorLib (`.NET 10 Release`) |
|---|---|---|---|
| **Cold Initialization** | **416.55 ms** (`HardwareMonitor::new`) | **451.12 ms** (`HardwareMonitor::new`) | **1,118.26 ms** (`Computer.Open`) |
| **Working Set (after init)** | **18.07 MiB** | **17.43 MiB** | **50.50 MiB** |
| **Working Set (after bench)** | **18.80 MiB** | **18.14 MiB** | **51.54 MiB** |

### Per-Category & Full Update Latency (`v0.3.0-beta.1` baseline vs `v0.3.0-beta.3` optimized vs LHM)

| Operation | CHL `beta.1` (avg / p95) | CHL `v0.3.0-beta.3` (avg / p95) | CHL-BETA `v0.3.0-beta.3` (avg / p95) | LHM `.NET 10` (avg / p95) | Notes |
|---|---|---|---|---|---|
| **CPU** | 0.028 ms / 0.028 ms | **0.031 ms** / 0.036 ms | **0.027 ms** / 0.030 ms | 1.340 ms / 13.022 ms | CHL is **43x–50x faster** than LHM |
| **Memory** | 0.022 ms / 0.025 ms | **0.017 ms** / 0.019 ms | **0.019 ms** / 0.025 ms | **0.001 ms** / 0.001 ms | Sub-20 µs win32 query |
| **GPU** | 1.411 ms / 1.661 ms | **1.671 ms** / 2.140 ms | **1.815 ms** / 2.263 ms | 4.289 ms / 4.691 ms | CHL includes PDH + DXGI + ADL2 and is **2.4x–2.6x faster** |
| **Storage** | 318.109 ms / 383.148 ms | **0.578 ms** / 0.617 ms | **0.604 ms** / 0.830 ms | *0.000 ms (0 nodes)* | **550x speedup** via 30s topology + 5s SMART/temp caching; logical volumes live every tick |
| **System** | 0.020 ms / 0.029 ms | **0.021 ms** / 0.026 ms | **0.021 ms** / 0.024 ms | N/A | OS, uptime, SMBIOS, `ProcessCount` |
| **Thermal (ACPI)** | 0.050 ms / 0.086 ms | **0.045 ms** / 0.047 ms | **0.043 ms** / 0.045 ms | N/A | Zero-alloc steady-state PDH buffer |
| **Full `read_all()` / `All.Update()`** | 325.099 ms / 413.804 ms | **2.598 ms** / 3.171 ms | **2.817 ms** / 3.377 ms | 6.010 ms / 6.448 ms *(without storage)* | **125x speedup**; `v0.3.0-beta.3` `read_all()` is **2.1x–2.3x faster than LHM** even while providing full storage telemetry |

### `v0.3.0-beta.3` Experimental & Release Optimizations
1. **Storage Topology & SMART/Temp Caching** (`30s` topology / `5s` health defaults, configurable via `MonitorConfig`): eliminates re-opening `PhysicalDrive0..15` and spinning-HDD SMART IOCTLs on every poll (**318 ms -> 0.58 ms**), while still keeping logical volumes live every call.
2. **Zero-Allocation Steady-State PDH Buffer**: `PdhQuery` reuses an aligned `Vec<PDH_FMT_COUNTERVALUE_ITEM_W>` scratch buffer across polls, reducing steady-state `PdhGetFormattedCounterArrayW` syscalls from 2 to 1 with zero heap reallocations.
3. **Rust Release Profile Tuning**: `[profile.release]` uses `opt-level = 3`, `lto = "thin"`, and `codegen-units = 1` (keeping Working Set at **17.46–18.34 MiB** vs LHM's **50.50–51.54 MiB**).
4. **PawnIO Core Temp Fallback**: Added `IA32_THERM_STATUS` (`0x19C`) fallback alongside `IA32_PACKAGE_THERM_STATUS` (`0x1B1`).

---

## 2. Feature & Architecture Comparison

| Capability | CHL (`main` v0.2.0) | CHL-BETA (`beta` + `experimental-pawnio`) | LibreHardwareMonitor (LHM) |
|---|---|---|---|
| **Language & Runtime** | **100% Pure Rust** (native binary) | **100% Pure Rust** (native binary) | C# / .NET + native helper DLLs |
| **License** | `MIT OR Apache-2.0` | `MIT OR Apache-2.0` | `MPL-2.0` (copyleft per file) |
| **Kernel Driver Required** | **No** (user-mode only) | **Optional** (`PawnIO` + signed `IntelMSR.bin` if user installs it) | **Yes** for CPU temp/power/motherboard (`PawnIO` / `WinRing0`) |
| **Admin Privileges Needed** | **No** (SMART gracefully degrades if denied) | **No** for baseline; PawnIO security depends on module/system policy | Usually needed for full Storage/Super-I/O |
| **CPU Utilization & Topology** | Total %, per-thread %, hybrid P/E classes, caches | Same + Intel MSR Package Temp & RAPL Watts (when `IntelMSR.bin` present) | Total %, per-core %, temp, clocks, voltages, RAPL power |
| **Memory** | Physical, pagefile, virtual, system commit limit/total | Same | Physical load/used/avail (+ DIMM SPD via `RAMSPDToolkit`) |
| **GPU (Windows WDDM + DXGI)** | **Global VRAM (PDH) vs Process VRAM (DXGI) + per-engine load (`3D`, `Copy`, etc.)** | Same | Global adapter metrics (no process vs global split or WDDM engine list) |
| **GPU (AMD / NVIDIA Vendor)** | AMD ADL2 (verified on RX 570: temp, RPM, %, core clock, Watts) + NVIDIA NVML (mock-tested) | Same | Broad AMD/NVIDIA/Intel support (incl. legacy GPUs) |
| **Storage** | Physical disks + volumes + SMART failure prediction + disk temp (without admin) | Same | Full SMART raw attribute tables + temps (typically needs admin) |
| **Motherboard / Fans / Voltages** | ACPI Thermal Zones only | ACPI Thermal Zones (Super-I/O not implemented in beta yet) | **Full Super-I/O** (Nuvoton, ITE, Fintek, ASUS/MSI EC) |
| **Error & Availability Semantics** | Explicit `ReadingStatus` per sensor (`Ok`, `Unsupported`, `Unavailable`, `AccessDenied`, `HardwareNotSupported`) | Same | Nullable float (`null` when unavailable; no structured error cause per sensor) |
| **Rust App Integration** | `cargo add chromatic-hardware` | `cargo add chromatic-hardware --features experimental-pawnio` | External .NET process + HTTP/Named Pipe IPC |
