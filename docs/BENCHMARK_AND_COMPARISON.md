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

### Per-Category & Full Update Latency

| Operation | CHL (avg / p95) | CHL-BETA (avg / p95) | LHM `.NET 10` (avg / p95) | Notes |
|---|---|---|---|---|
| **CPU** | **0.028 ms** / 0.028 ms | **0.057 ms** / 0.196 ms | 1.340 ms / 13.022 ms | CHL is **23x–48x faster** |
| **Memory** | 0.022 ms / 0.025 ms | 0.016 ms / 0.017 ms | **0.001 ms** / 0.001 ms | LHM reads a cached/light struct without `GetPerformanceInfo` commit query |
| **GPU** | **1.411 ms** / 1.661 ms | **1.810 ms** / 2.075 ms | 4.289 ms / 4.691 ms | CHL includes PDH + DXGI + ADL2 and is **2.4x–3x faster** |
| **Storage** | 318.109 ms / 383.148 ms | 325.843 ms / 416.815 ms | *0.000 ms (0 nodes)* | Without admin, LHM enumerated `STORAGE=0`; CHL enumerated 4 physical disks + 6 volumes + SMART/temps, but re-opens `PhysicalDrive0..15` on every poll |
| **System** | **0.020 ms** / 0.029 ms | **0.019 ms** / 0.030 ms | N/A | OS, uptime, SMBIOS, `ProcessCount` |
| **Thermal (ACPI)** | **0.050 ms** / 0.086 ms | **0.064 ms** / 0.083 ms | N/A | PDH ACPI Thermal Zone |
| **CPU+Mem+GPU+Sys+Therm** | **~1.53 ms** | **~1.97 ms** | ~5.63 ms | CHL core telemetry is **~3x–3.7x faster** |
| **Full `read_all()` / `All.Update()`** | 325.099 ms / 413.804 ms | 315.474 ms / 374.995 ms | 6.010 ms / 6.448 ms *(without storage)* | In CHL, **~98%** of `read_all()` time is `storage()` re-probing physical disks |

### Key Benchmark Takeaways
1. **CHL beats LHM decisively on startup (~2.6x faster), RAM footprint (~2.8x smaller: ~18 MiB vs ~51 MiB), CPU polling (23x–48x faster), and GPU polling (2.4x–3x faster).**
2. **Without admin, CHL discovers and reads physical storage (4 drives, SATA/NVMe temps, logical volumes) where LHM reported `STORAGE=0`.**
3. **Identified optimization opportunity for CHL Phase 3**: `storage()` currently re-probes `\\.\PhysicalDrive0..15` and SMART IOCTLs synchronously on every `read_all()`, costing ~318 ms on systems with spinning HDDs. Callers needing fast 60 Hz / 2 Hz overlays should call `monitor.cpu()`, `monitor.gpu()`, and `monitor.memory()` (~1.5 ms total) and poll `monitor.storage()` at a slower cadence (e.g., every 5–30 seconds).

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
