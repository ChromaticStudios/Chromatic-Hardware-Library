# CHL — Phase 1 Final Technical Audit

Audit conducted against **CHL (`chromatic-hardware` v0.1.0)** prior to Phase 1 sign-off.
All constraints verified: **100% pure Rust**, **Windows 10/11 user-mode only**, **no C/C++/C#/Python**, **no custom drivers, services, kernel access, MSRs, I/O ports, or external executables**.

---

## Summary of Audit Findings & Fixes

| # | Area | Finding | Severity | Resolution |
|---|---|---|---|---|
| 1 | **GPU Memory Scope** | `WindowsGpuProvider` fell back to DXGI `IDXGIAdapter3::QueryVideoMemoryInfo` (current-process budget/usage) when PDH WDDM `\GPU Adapter Memory(*)\...` had no entry for an adapter LUID, conflating process-scoped usage with global VRAM usage. | High | Separated global WDDM PDH metrics (`dedicated_vram_used_bytes`, `shared_memory_used_bytes`, `gpu.*.vram.used`) from current-process DXGI metrics (`process_dedicated_vram_used_bytes`, `process_shared_memory_used_bytes`, `gpu.*.process.vram.used`). Global sensors report `Unavailable` when PDH lacks the LUID. |
| 2 | **GPU Idle Utilization** | When `engine_rate_ready == true` and an adapter had no PDH engine instances (e.g., virtual display drivers not tracked by WDDM PDH), utilization defaulted to `Some(0.0)` instead of `Unavailable`. | Medium | Restricted `Some(0.0)` idle fallback strictly to adapters whose `luid` actually appears in WDDM PDH (`pdh_dedicated`, `pdh_shared`, or `pdh_engines`); otherwise returns `None` (`ReadingStatus::Unavailable`). |
| 3 | **CPU Topology Bounds Check** | `query_topology` read a full `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` struct via `read_unaligned` after verifying only 8 bytes (`Relationship` + `Size`), which could read past the end of short records (e.g. `RelationProcessorPackage` / `RelationGroup`). | High | Updated `query_topology` to read only the 8-byte header (`Relationship` and `Size`), validate `record_size >= header_size && offset + record_size <= valid_len`, and bounds-check `PROCESSOR_RELATIONSHIP` / `CACHE_RELATIONSHIP` sizes before `read_unaligned`. |
| 4 | **CPU Frequency Semantics** | `CallNtPowerInformation(ProcessorInformation)` frequency labels implied live per-core telemetry, whereas Windows often reports nominal/base MHz under HWP (confirmed on i5-12600KF: `3700 MHz` nominal). | Medium | Renamed sensor labels to `"CPU OS-Reported Frequency (Average)"`, `"CPU OS-Reported Nominal Max Frequency"`, and `"CPU Logical Core {idx} OS-Reported Frequency"`, and documented HWP behavior on `CpuSnapshot`. |
| 5 | **Storage Health vs Temperature Status** | `probe_disk_health` overwrote `status = ReadingStatus::Ok` whenever `temperature_celsius` succeeded, even when `IOCTL_STORAGE_PREDICT_FAILURE` returned `None` (observed on `BC901 NVMe SK hynix 256GB` where temperature succeeded at 61 °C while `predict_failure` was `None`). | High | Added independent `predict_failure_status` and `temperature_status` fields on `DiskHealthInfo`, preserved Win32 errors (`AccessDenied` / `HardwareNotSupported`) in `query_storage_temperature`, rejected `i16::MAX` (`0x7FFF`) sentinel, and ensured `DiskHealthInfo::status` mirrors `predict_failure_status` (never `Ok` without a `predict_failure` reading). |
| 6 | **Thermal Naming** | ACPI thermal zone sensors were named `"ACPI Thermal Zone"` without clearly distinguishing motherboard/OEM firmware zones from CPU package temperatures. | Low | Renamed to `"ACPI Firmware Thermal Zone"` and documented that ACPI zones are firmware/motherboard zones (often static OEM stubs on desktops), never CPU package temperatures. |
| 7 | **System Process Count Allocation & Dead Code** | `WindowsSystemProvider::read(false)` ran a full `CreateToolhelp32Snapshot` loop allocating a `Vec<ProcessInfo>` just to read `.len()`; `PdhQuery::read_double` and `WindowsCpuProvider::identity_source` were unused. | Low | Replaced `include_processes == false` count query with zero-allocation `GetPerformanceInfo().ProcessCount` and removed dead code (`read_double`, `identity_source`). |

---

## Verification by Audit Category

### 1. GPU Accuracy
- **Enumerated controllers on test host** (`Win32_VideoController` + DXGI):
  - `Radeon RX 570 Series` (`Vendor 0x1002, Device 0x67DF`), 8136 MiB dedicated VRAM, 8116 MiB shared memory.
  - Two `Virtual Display Driver` (`ROOT\DISPLAY\0001`, `ROOT\DISPLAY\0002`) adapters reported by DXGI under the host driver with distinct LUIDs (`luid_0x00000000_0x000381fe` vs primary `luid_0x00000000_0x00034156`).
- **PDH cross-check** (`Get-Counter '\GPU Adapter Memory(*)\Dedicated Usage'`):
  - Primary RX 570 LUID (`0x34156`) reported ~1.43 GiB global dedicated VRAM in PDH, matching CHL's global `gpu.0.vram.used` (`DataSource::Pdh`).
  - Secondary LUIDs (`0x381fe`, etc.) report `0` or no PDH engine instances; CHL deduplicates identical LUIDs via `seen_luids` and separates global PDH usage from current-process DXGI `QueryVideoMemoryInfo`.

### 2. CPU Accuracy
- `12th Gen Intel(R) Core(TM) i5-12600KF` (`GenuineIntel`): `CPUID` + `GetLogicalProcessorInformationEx` accurately reports **10 physical cores** (hybrid P+E), **16 logical processors**, **1 package**, and cache hierarchy.
- Total CPU utilization uses `GetSystemTimes` (`busy = (kernel - prev_kernel) + (user - prev_user) - (idle - prev_idle)`), returning `Unavailable` (`None`) on sample 1.
- Per-core utilization uses `\Processor Information(*)\% Processor Utility` (fallback `\Processor(*)\% Processor Time`), excluding `_Total`, requiring `samples_collected >= 2`.
- `CallNtPowerInformation(ProcessorInformation)` is explicitly labeled **OS-Reported** (reports 3700 MHz nominal on i5-12600KF under HWP).

### 3. Storage Accuracy
- Tested live against 4 physical drives on host:
  - `Disk 0`: `ST2000DM005-2CW102` `[SATA]` — `PredictFailure: Some(false) [OK]`, `Temp: Some(43.0) [OK]`.
  - `Disk 1`: `ST1000DM010-2EP102` `[SATA]` — `PredictFailure: Some(false) [OK]`, `Temp: Some(44.0) [OK]`.
  - `Disk 2`: `BC901 NVMe SK hynix 256GB` `[NVMe]` — `PredictFailure: None [QueryFailed/HardwareNotSupported/Unavailable]`, `Temp: Some(61.0) [OK]`. Verified `predict_failure_status` is NOT `OK`.
  - `Disk 3`: `VendorCo ProductCode` `[USB]` — `PredictFailure: None [HardwareNotSupported]`, `Temp: None [HardwareNotSupported]`.
- Verified `IOCTL_STORAGE_PREDICT_FAILURE` is documented as failure-prediction flag only, not full SMART attribute tables.

### 4. Thermal Accuracy
- PDH `\Thermal Zone Information(*)\Temperature` converts Kelvin to Celsius `(K - 273.15)` rounded to 2 decimal places (`301.0 K -> 27.85 °C` on `\_TZ.TZ00`).
- Labeled explicitly as **ACPI Firmware Thermal Zone**; `cpu.temperature.package`, `gpu.*.temperature`, and `gpu.*.fan.rpm` remain explicitly `ReadingStatus::Unsupported` in Phase 1.

### 5. Safety & Windows Compatibility
Reviewed every Win32 API and IOCTL across `src/providers/windows/`:
- **CPU**: `x86_64::__cpuid`, `RegGetValueW(HKLM)`, `GetLogicalProcessorInformationEx`, `GetSystemTimes`, `CallNtPowerInformation(ProcessorInformation)`.
- **Memory**: `GlobalMemoryStatusEx`, `GetPerformanceInfo`.
- **GPU**: `CreateDXGIFactory1`, `IDXGIFactory1::EnumAdapters1`, `IDXGIAdapter1::GetDesc1`, `IDXGIAdapter3::QueryVideoMemoryInfo`, PDH `\GPU Adapter Memory(*)` & `\GPU Engine(*)`.
- **Storage**: `GetLogicalDriveStringsW`, `GetDriveTypeW`, `GetDiskFreeSpaceExW`, `GetVolumeInformationW`, `CreateFileW(0 | GENERIC_READ)` (read-only metadata/health queries; never `GENERIC_WRITE`), `IOCTL_STORAGE_QUERY_PROPERTY(StorageDeviceProperty | StorageDeviceTemperatureProperty)`, `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`, `IOCTL_STORAGE_PREDICT_FAILURE`.
- **System**: `RegGetValueW(HKLM)`, `GetNativeSystemInfo`, `GetComputerNameExW`, `GetTickCount64`, `GetSystemFirmwareTable(RSMB)`, `GetPerformanceInfo`, `CreateToolhelp32Snapshot`, `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`, `GetProcessMemoryInfo`.
- **Thermal**: PDH `\Thermal Zone Information(*)\Temperature`.
- **Handle/Memory Safety**: All Win32 `HANDLE`s wrapped in `OwnedWinHandle` (`Drop` calls `CloseHandle`), PDH query handles closed via `PdhCloseQuery` on `Drop`, PDH wildcard buffer freed via RAII `RawBufferGuard` (`dealloc`), zero hardware-state-mutating calls.

### 6. Reliability & Host Cross-Check
- **PowerMonitor CLI cross-check**: Executed `"C:\Program Files\PowerMonitor\powermonitor-cli.exe" get_watts --json`; PowerMonitor service/app was not running (`Error: PowerMonitor no esta ejecutandose y no hay datos locales disponibles.`), so live cross-check was completed directly against Windows PDH (`Get-Counter`) and CIM (`Win32_VideoController`).
- Partial provider failure isolation, `min_refresh_interval` snapshot caching, non-fabrication invariants, and malformed buffer parsing verified via unit and integration tests.
