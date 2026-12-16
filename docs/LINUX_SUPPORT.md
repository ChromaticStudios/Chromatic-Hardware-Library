# Linux Support (`v0.4.0-beta.1` — Stage 1)

CHL implements native Linux telemetry using documented Linux kernel user-space pseudo-filesystems (`/proc`, `/sys`, `hwmon`, `DRM`) without external executables, C/C++ build scripts, or custom kernel modules.

> **Verification status:** All Linux parsers (`parse_proc_stat`, `parse_proc_cpuinfo`, `parse_proc_meminfo`, `parse_proc_diskstats`, `parse_proc_net_dev`, `parse_os_release`, `parse_hwmon_millidegrees`, `parse_battery_info`) and graceful missing-path fallbacks are compiled, clippy-linted, and unit-tested on Windows. **Physical Linux hardware validation is still pending** and should be run on a real Linux host (`cargo test`) before promoting Linux support to `stable`.

---

## Interface & Coverage Matrix

| Domain | Linux Interfaces Read | Availability Across Distros & Hardware |
|---|---|---|
| **CPU** | `/proc/cpuinfo`, `/proc/stat`, `/sys/devices/system/cpu/cpu*/cpufreq/{scaling_cur_freq,cpuinfo_max_freq}`, `/sys/class/hwmon/hwmon*` (`coretemp`, `k10temp`, `zenpower`, `acpitz`) | Identification, topology, and utilization work on virtually all kernels (bare metal & VMs). `cpufreq` may be absent inside VMs/containers. Package temperature requires `coretemp` (Intel), `k10temp`/`zenpower` (AMD), or ACPI thermal drivers loaded; otherwise reports `ReadingStatus::Unavailable`. Package power (Watts) currently reports `ReadingStatus::Unavailable` (unprivileged RAPL `energy_uj` is intentionally not read via root-only sysfs on Stage 1). |
| **Memory** | `/proc/meminfo` (`MemTotal`, `MemAvailable`, `MemFree`, `Buffers`, `Cached`, `Slab`, `SReclaimable`, `SUnreclaim`, `SwapTotal`, `SwapFree`, `CommitLimit`, `Committed_AS`) | Works unprivileged across all distributions. `kernel_paged_bytes` maps to `SReclaimable`, `kernel_nonpaged_bytes` maps to `SUnreclaim`, `kernel_total_bytes` maps to `Slab`, and `system_cache_bytes` maps to `Cached + Buffers`. |
| **GPU** | `/sys/class/drm/card*/device/{vendor,device,gpu_busy_percent,mem_info_vram_total,mem_info_vram_used}`, `/sys/class/drm/card*/device/hwmon/hwmon*/{temp1_input,fan1_input,power1_average}` | Works best on open-source kernel drivers exposing DRM/hwmon attributes (`amdgpu`). Intel (`i915`/`xe`) and proprietary NVIDIA drivers often omit `mem_info_vram_*` or `gpu_busy_percent` in DRM sysfs and will report `ReadingStatus::Unavailable` cleanly rather than fabricating zeros. |
| **Storage** | `/sys/block/*`, `/proc/diskstats`, `/sys/block/*/device/hwmon*/temp1_input`, `/proc/mounts` + `libc::statvfs` | Capacity, live read/write throughput, IOPS, queue depth, and mounted volume usage work unprivileged. NVMe temperature requires the `nvme` `hwmon` kernel module (kernel 5.5+). `predict_failure` reports `ReadingStatus::Unsupported` without root SMART passthrough. |
| **Network** | `/sys/class/net/*` (`operstate`, `speed`, `ifindex`, `wireless`), `/proc/net/dev` | Interface state, byte/packet/error counters, and delta upload/download rates work unprivileged on physical and virtual interfaces. `speed` may return `-1` / absent on virtual or Wi-Fi interfaces and cleanly maps to `None`. Disable with `MonitorConfig::with_network(false)` for zero overhead. |
| **System & Battery** | `/etc/os-release`, `/proc/sys/kernel/{osrelease,hostname}`, `/proc/uptime`, `/sys/class/dmi/id/*`, `/sys/class/power_supply/*`, `/proc/<pid>/{comm,status}` | OS metadata, uptime, battery percentage/AC/charging status, and user-owned `/proc/<pid>` enumeration work unprivileged. Some `/sys/class/dmi/id/*` fields (e.g., OEM tables on restricted kernels) return `None` cleanly without root. |
| **Thermal** | `/sys/class/hwmon/hwmon*/temp*_input`, `/sys/class/thermal/thermal_zone*/temp` | Enumerates every readable unprivileged kernel `hwmon` sensor and ACPI thermal zone (`°C`). |
