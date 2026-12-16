# CHL Phase 1 — Windows 10/11 User-Mode API Analysis

This document records the Phase 0/1 investigation of documented Windows 10 and Windows 11 user-mode interfaces available strictly in **pure Rust** without custom drivers, kernel-mode code, external executables, or unnecessary administrator privileges.

## Absolute Technical Constraints

- **100% pure Rust** (`windows` crate bindings to documented Win32/DXGI/PDH/NtPower APIs only).
- **No C/C++, C#, Python, or external processes** (`wmic.exe`, `powershell.exe`, etc.).
- **No custom drivers, services, MSRs, I/O ports, or physical memory access**.
- **No elevation required** for baseline monitoring; metrics requiring elevation return `ReadingStatus::AccessDenied`.
- **Never fabricate values**: unavailable or unsupported metrics explicitly return `None` with an accurate `ReadingStatus`.

---

## Hardware Category & API Matrix

| Category | Metric | Windows User-Mode API | Admin Required | Availability on Win 10/11 | Phase 1 Status |
|---|---|---|---|---|---|
| **CPU** | Vendor & Brand Name | `x86_64::__cpuid` + Registry `CentralProcessor\0` | No | Universal | Supported |
| **CPU** | Physical Cores, Logical Processors, Packages, Caches, Efficiency Class | `GetLogicalProcessorInformationEx` | No | Universal | Supported |
| **CPU** | Total Utilization (%) | `GetSystemTimes` (idle/kernel/user delta) | No | Universal (2nd+ sample) | Supported |
| **CPU** | Per-Core Utilization (%) | PDH `\Processor Information(*)\% Processor Utility` (fallback `\Processor(*)\% Processor Time`) | No | Universal (2nd+ sample) | Supported |
| **CPU** | OS-Reported Current & Nominal Max Frequency (MHz) | `CallNtPowerInformation(ProcessorInformation)` | No | Universal (note: under HWP often reports nominal/base MHz, not live turbo) | Supported (OS-reported) |
| **CPU** | Package / Core Temperatures | Not exposed by standard user-mode Windows APIs | N/A | Hardware/vendor dependent (ACPI thermal zones only if OEM exposes) | `Unsupported` (Phase 2) |
| **CPU** | Package Power / Core Voltages | Not exposed without MSR/vendor driver | N/A | Not available in Phase 1 | `Unsupported` (Phase 2) |
| **Memory** | Total/Available/Used Physical RAM, Load %, Pagefile, Virtual Memory | `GlobalMemoryStatusEx` | No | Universal | Supported |
| **Memory** | Commit Total & Commit Limit | `GetPerformanceInfo` | No | Universal | Supported |
| **GPU** | Adapter Name, Vendor/Device ID, LUID, Dedicated & Shared Totals | `IDXGIFactory1::EnumAdapters1` / `GetDesc1` | No | Universal | Supported |
| **GPU** | Global Dedicated & Shared Memory Usage | PDH `\GPU Adapter Memory(*)\Dedicated Usage` & `Shared Usage` | No | Windows 10 1709+ WDDM 2.x | Supported |
| **GPU** | Current-Process Dedicated & Shared Memory Usage | `IDXGIAdapter3::QueryVideoMemoryInfo` | No | Windows 10+ WDDM 2.x | Supported (process-scoped) |
| **GPU** | Adapter & Per-Engine Utilization (%) | PDH `\GPU Engine(*)\Utilization Percentage` | No | Windows 10 1709+ WDDM 2.x (2nd+ sample) | Supported |
| **GPU** | Temperature, Fan RPM, Clocks, Power | Not in DXGI / PDH | N/A | Requires vendor user-mode SDK (NVML/ADL) | `Unsupported` (Phase 2) |
| **Storage** | Logical Volumes (Mount, Label, FS, Capacity, Free, Used) | `GetLogicalDriveStringsW`, `GetDriveTypeW`, `GetDiskFreeSpaceExW`, `GetVolumeInformationW` | No | Universal | Supported |
| **Storage** | Physical Disk Identity (Model, Vendor, Serial, Firmware, Bus) | `CreateFileW(dwDesiredAccess=0)` + `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceProperty`) | No | Universal | Supported |
| **Storage** | Physical Disk Capacity | `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX` | Often No (sometimes Yes depending on policy/handle) | High | Supported (graceful `AccessDenied`) |
| **Storage** | SMART Failure Prediction Flag & Storage Temperature | `IOCTL_STORAGE_PREDICT_FAILURE` (failure flag only) & `StorageDeviceTemperatureProperty` | Often Yes (`GENERIC_READ`) or driver-dependent | Best-effort (SATA/NVMe vary; not full SMART tables) | Best-effort (`Ok` / `AccessDenied` / `HardwareNotSupported`) |
| **System** | OS Name, Version, Build, UBR, Architecture | Registry `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion` + `GetNativeSystemInfo` | No | Universal | Supported |
| **System** | Uptime (seconds) & Hostname | `GetTickCount64`, `GetComputerNameExW` | No | Universal | Supported |
| **System** | BIOS / System / Baseboard Identity | `GetSystemFirmwareTable(RSMB, 0, ...)` (SMBIOS Type 0/1/2) | No | Universal on physical PCs (optional in some VMs) | Supported |
| **System** | Process List & Memory Usage | `CreateToolhelp32Snapshot` + `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `GetProcessMemoryInfo` | No (protected processes return `None` memory) | Universal | Supported |
| **Thermal** | ACPI Thermal Zones (°C) | PDH `\Thermal Zone Information(*)\Temperature` | No | OEM/BIOS dependent (common on laptops, often absent on desktops) | Best-effort (`Ok` / `Unavailable`) |

---

## Detailed Notes & Platform Quirks

1. **First-Sample Rate Counters**:
   - `GetSystemTimes` and PDH rate counters (`% Processor Utility`, `\GPU Engine(*)\Utilization Percentage`) require two samples to compute a delta over time.
   - On the very first poll, CHL explicitly reports `ReadingStatus::Unavailable` (`value: None`) instead of fabricating `0.0%`.
2. **Windows 11 ProductName Registry Quirk**:
   - `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProductName` still reports `"Windows 10 ..."` on Windows 11 systems for backward compatibility.
   - CHL checks `CurrentBuildNumber >= 22000` and adjusts the normalized OS display name to `"Windows 11 ..."` while keeping the exact build number and UBR intact.
3. **Physical Disk Access Without Admin**:
   - Opening `\\.\PhysicalDriveN` with `GENERIC_READ` fails with `ERROR_ACCESS_DENIED` for standard users on Windows 10/11.
   - Opening with `dwDesiredAccess = 0` (metadata/attribute-only access) succeeds without admin for `IOCTL_STORAGE_QUERY_PROPERTY(StorageDeviceProperty)`.
   - SMART/temperature probes that require `GENERIC_READ` are attempted separately and return `ReadingStatus::AccessDenied` or `ReadingStatus::Unsupported` without failing disk enumeration.
4. **Thermal Sensor Reality in User-Mode**:
   - Standard desktop motherboards typically do not expose CPU package, GPU core, or motherboard fan/voltage sensors via ACPI Thermal Zones or standard Windows PDH counters.
   - Phase 1 reports ACPI Thermal Zones when exposed by the firmware and explicitly marks CPU package temperature, GPU temperature, and GPU fan RPM as `Unsupported` in Phase 1.
