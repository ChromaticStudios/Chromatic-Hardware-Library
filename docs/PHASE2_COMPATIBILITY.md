# CHL — Phase 2A Compatibility Research & Dependency Evaluation

## Constraints
- **100% pure Rust** implementation (no C/C++ build scripts, no bundled/downloaded DLLs, no external executables).
- **Read-only telemetry** from already-installed official GPU driver libraries (`System32` / `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll`).
- **Safe DLL loading** via `LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_SYSTEM32` (never searching CWD or untrusted `PATH`).

---

## 1. Host Verification (Development PC)

Hardware: **Intel Core i5-12600KF + AMD Radeon RX 570 8GB (Polaris 20, PCI `1002:67DF`) + 16 GiB DDR4**.

| DLL Path | Status on Host | Version | Notes |
|---|---|---|---|
| `C:\WINDOWS\System32\amdadlx64.dll` | Present | `1.1.0.56` | ADLX runtime component installed by AMD driver |
| `C:\WINDOWS\System32\atiadlxx.dll` | Present | `7.23.19.1541` | ADL2 64-bit component installed by AMD driver |
| `C:\WINDOWS\System32\nvml.dll` | Absent | — | No NVIDIA GPU/driver on host |
| `C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll` | Absent | — | Legacy NVIDIA NVML path also checked at runtime |

---

## 2. AMD Interfaces: ADLX vs ADL2

### AMD ADLX (`amdadlx64.dll`)
- **Target hardware**: Modern Radeon GPUs (RX 5000 / RDNA 1 and newer).
- **Official Rust guidance**: GPUOpen documents calling ADLX from Rust via C/COM-style vtable FFI.
- **Polaris / RX 570 limitation**: AMD explicitly warns that older pre-RDNA GPUs (including Polaris RX 400/500 series) have limited or unsupported ADLX telemetry coverage depending on driver branch.
- **Role in CHL**: CHL detects `amdadlx64.dll` in `System32` and probes `ADLXQueryVersion` / `ADLXQueryFullVersion` safely for diagnostics, while using **ADL2** for broad Radeon hardware telemetry (including RX 570).

### AMD ADL / ADL2 (`atiadlxx.dll`)
- **Runtime requirement**: `atiadlxx.dll` in `System32`, installed automatically with AMD Adrenalin / Radeon Software drivers. No SDK required on end-user machines.
- **Supported generations**: Broad Radeon coverage from legacy HD/Rx/Polaris (RX 570) through Vega and RDNA.
- **Read-only telemetry interfaces**:
  - `ADL2_New_QueryPMLogData_Get`: unified sensor array (`PMLOG_TEMPERATURE_EDGE`, `PMLOG_TEMPERATURE_MEM`, `PMLOG_TEMPERATURE_HOTSPOT`, `PMLOG_FAN_RPM`, `PMLOG_FAN_PERCENTAGE`, `PMLOG_CLK_GFXCLK`, `PMLOG_CLK_MEMCLK`, `PMLOG_INFO_ACTIVITY_GFX`, `PMLOG_ASIC_POWER`, `PMLOG_BOARD_POWER`) for Vega/RDNA and newer Polaris driver builds.
  - `ADL2_OverdriveN_Temperature_Get` (millidegrees Celsius -> `/ 1000.0`), `ADL2_OverdriveN_FanControl_Get` (RPM & %), `ADL2_OverdriveN_PerformanceStatus_Get` (clocks in 10 kHz -> `/ 100`, GPU activity %), and `ADL2_Overdrive6_CurrentPower_Get` (Q8.8 Watts -> `/ 256.0`) for Polaris (RX 570) and pre-PMLog GPUs.
  - `ADL2_Overdrive5_*` fallback for older pre-OverdriveN GPUs.

---

## 3. NVIDIA Interface: NVML (`nvml.dll`)

- **Official API**: NVIDIA Management Library (C ABI), documented in the NVML API Reference Guide.
- **Runtime DLL locations**:
  1. `%SystemRoot%\System32\nvml.dll` (modern DCH drivers).
  2. `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll` (older standard drivers).
- **Supported generations**: Kepler / Maxwell / Pascal / Turing / Ampere / Ada / Blackwell (varies by metric and driver).
- **GeForce / RTX known limitations**:
  - Consumer GeForce GPUs frequently return `NVML_ERROR_NOT_SUPPORTED` (`3`) for memory junction temperature, board-level sub-rails, or legacy fan queries on certain boards; CHL maps `NVML_ERROR_NOT_SUPPORTED` to `ReadingStatus::Unsupported` and never fabricates values.
  - `nvmlDeviceGetPowerUsage` reports milliwatts (`mW / 1000.0` = Watts) when supported.
  - `nvmlDeviceGetFanSpeed` reports fan percentage (`0..=100%`); RPM is not universally exposed by NVML (`Unavailable`/`Unsupported` unless exposed).
- **Status on development PC**: No physical NVIDIA GPU is installed; NVML is verified via mock tests and graceful missing-DLL handling (`Unverified on real NVIDIA hardware` until tested on an NVIDIA host).

---

## 4. Cargo Dependency Evaluation

| Crate / Approach | Version | C/C++ Build? | License | Decision |
|---|---|---|---|---|
| `amd-adlx` | N/A | N/A | N/A | **Not on crates.io** (`cargo info amd-adlx` returned not found). |
| `nvml-wrapper` | `0.13.0` | No (`nvml-wrapper-sys` + `libloading`), pulls 6+ transitive crates (`bitflags`, `libloading`, `wrapcenum-derive`, `thiserror`, etc.) | MIT / Apache-2.0 | **Rejected**: `libloading` default search uses standard `LoadLibrary` search order unless manually hardened, and adds unnecessary transitive crates for ~12 C functions. |
| **Direct Pure-Rust FFI + `windows::Win32::System::LibraryLoader`** | `0.61` (already in `Cargo.toml`) | **No** | MIT / Apache-2.0 | **Selected**: Zero new crates, strict `LoadLibraryExW` flags (`LOAD_LIBRARY_SEARCH_SYSTEM32` / `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR`), full control over ABI structs and version fallbacks. |

---

## 5. Recommended Provider Architecture

- `src/providers/windows/vendor/loader.rs`: `SafeDll` RAII wrapper using `LoadLibraryExW` + `GetProcAddress` + `FreeLibrary`.
- `src/providers/windows/vendor/mod.rs`: `VendorGpuBackend` trait (`Send`), `VendorGpuTelemetry` normalized struct, PCI device ID parser, and 1:1 adapter matching that prioritizes adapters with WDDM PDH presence so virtual display clones never steal hardware telemetry.
- `src/providers/windows/vendor/amd/{mod,adlx,adl}.rs`: ADLX presence/version check + ADL2 initialized once per monitor lifetime with `ADL2_Main_Control_Destroy` on `Drop`.
- `src/providers/windows/vendor/nvidia/{mod,nvml}.rs`: NVML initialized once via `nvmlInit_v2` with `nvmlShutdown` on `Drop`.
- Phase 1 PDH global VRAM and utilization readings are never overwritten by vendor fallbacks when valid.
