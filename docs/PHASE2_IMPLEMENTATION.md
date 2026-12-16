# CHL — Phase 2 Vendor Hardware Telemetry Implementation

## Overview

Phase 2 extends **CHL (`chromatic-hardware`)** with strictly read-only GPU telemetry retrieved from official, already-installed manufacturer driver libraries in pure Rust—without custom drivers, C/C++ builds, external processes, or SDK installations on end-user machines.

## Architecture & Safe DLL Loading

- **Zero new external crates**: Uses `LoadLibraryExW`, `GetProcAddress`, and `FreeLibrary` from `windows = "0.61"` (`Win32_System_LibraryLoader`).
- **`SafeDll`** (`src/providers/windows/vendor/loader.rs`):
  - `load_system32(name)` enforces bare filenames (no path separators) and `LOAD_LIBRARY_SEARCH_SYSTEM32`.
  - `load_absolute(path)` enforces `path.is_absolute()` and `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32` (for NVIDIA's `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll`).
  - Never searches the current working directory or untrusted `PATH` directories.
- **Session reuse & cleanup**:
  - `AdlSession` calls `ADL2_Main_Control_Create` once and `ADL2_Main_Control_Destroy` on `Drop`.
  - `NvmlSession` calls `nvmlInit_v2` once and `nvmlShutdown` on `Drop`.
  - Missing DLLs return `ReadingStatus::Unavailable` without affecting Phase 1 Windows native providers.
- **Adapter matching & Phase 1 priority**:
  - Phase 1 WDDM PDH global VRAM (`gpu.*.vram.used`, `gpu.*.shared.used`) and global utilization (`gpu.*.utilization`) are **never overwritten** by vendor metrics when PDH succeeds.
  - DXGI adapters with active WDDM PDH presence are matched 1:1 by `(vendor_id, device_id)` before non-PDH adapters so virtual display clones never steal physical GPU readings.

## Hardware Verification Matrix

| Vendor / Backend | DLL | Hardware Verified? | Observed / Supported Metrics | Notes |
|---|---|---|---|---|
| **AMD ADL2 (`AmdVendorProvider`)** | `System32\atiadlxx.dll` (plus `System32\amdadlx64.dll` version probe) | **Yes — AMD Radeon RX 570 8GB** (`1002:67DF`, ADL `7.23.19.1541`) | Edge temperature (`44.0 °C`), Fan speed (`829 RPM`), Core clock (`300 MHz`), Power (`4.8 W` idle) | ADL reports `iVendorID = 1002` decimal (`0x3EA`) rather than `0x1002` hex; normalized cleanly. Hotspot/memory temp & memory clock on idle RX 570 reported `Unsupported`. |
| **NVIDIA NVML (`NvidiaVendorProvider`)** | `System32\nvml.dll` or `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll` | **No — Mock-tested only** (no NVIDIA GPU on test host) | Core temp, fan %, graphics/mem clocks, power (W), utilization (%) | Real NVIDIA hardware integration remains unverified until run on an NVIDIA GPU host. Missing DLL degrades gracefully to `Unavailable`. |
