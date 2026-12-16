# Changelog

All notable changes to **CHL (Chromatic Hardware Library)** are documented in this file.

## [0.3.1] — Stable Maintenance Release (NVML Hardening)

### Improved
- **Hardened NVIDIA NVML Provider ([nvml.rs](src/providers/windows/vendor/nvidia/nvml.rs))**:
  - Added legacy symbol fallbacks (`nvmlInit_v2` -> `nvmlInit`, `nvmlDeviceGetCount_v2` -> `nvmlDeviceGetCount`, `nvmlDeviceGetHandleByIndex_v2` -> `nvmlDeviceGetHandleByIndex`).
  - Added `nvmlDeviceGetFanSpeed_v2` (fan 0) with fallback to `nvmlDeviceGetFanSpeed` for fan percentage.
  - Added `nvmlDeviceGetFanSpeedRPM` (`NvmlFanSpeedInfo` v1) to expose real GPU fan RPM on supported GeForce/RTX drivers.
  - Added GPU temperature range guard (`<= 150 °C`) and explicit handling of `NVML_ERROR_GPU_IS_LOST` / `NVML_ERROR_RESET_REQUIRED`.

## [0.3.0] — Stable Release (Windows Native User-Mode)

Promoted validated user-mode telemetry, diagnostics, and performance optimizations from `v0.3.0-beta.5`. Strictly excludes experimental kernel/PawnIO dependencies.

### Added
- **Freshness & Internal Instrumentation**:
  - Added [`DataFreshness`](src/types/sensor.rs) (`Fresh`, `Cached`, `Stale`) on [`HardwareSnapshot`](src/types/hardware.rs) so callers never confuse cached snapshots (`min_refresh_interval` or `category_cache_ttl`) with freshly measured readings.
  - Added [`MonitorMetrics`](src/metrics.rs) & [`ProviderMetrics`](src/metrics.rs) (`calls`, `cache_hits`, `cache_misses`, `errors`, `last_duration_us`, rolling `p50`/`p95`/`p99`) exposed via `HardwareMonitor::metrics()` and `reset_metrics()`.
  - Added `HardwareSnapshot::sensor(id)` convenience lookup.
- **Native Network Telemetry (`NetworkProvider` / `WindowsNetworkProvider`)**:
  - Enumerates non-loopback/non-tunnel interfaces via Windows IP Helper (`GetIfTable2` + RAII `FreeMibTable`) without Administrator privileges.
  - Tracks link state, negotiated transmit/receive link speeds (`bps`), RX/TX bytes and packets, error counters, and delta-computed live upload/download `B/s` (`monitor.network()`), with `MonitorConfig::with_network(false)` for zero overhead when disabled.
- **Storage Diagnostics & Native NVMe SMART/Health Log**:
  - Added live PDH `read_iops`, `write_iops`, `avg_latency_ms`, and `queue_length` per physical disk.
  - Added native Windows `StorageAdapterProtocolSpecificProperty` NVMe Health Log (`0x02`) probing (`critical_warning`, composite temperature, `available_spare_percent`, `available_spare_threshold_percent`, `percentage_used`, `media_errors`).
  - Added physical disk topology (`30s` default) and health (`5s` default) caching, plus internal disk disappearance detection.
- **RAMMap-Style Kernel Memory & Battery Telemetry**:
  - Added `kernel_paged_bytes`, `kernel_nonpaged_bytes`, `kernel_total_bytes`, `system_cache_bytes`, `handle_count`, and `thread_count` on `MemorySnapshot` (via `GetPerformanceInfo`).
  - Added `BatteryInfo` (`GetSystemPowerStatus`) on `SystemSnapshot`.
  - Added on-demand `monitor.top_processes_by_memory(limit)` and `monitor.top_gpu_processes(limit)`.
- **Evidence-Graded Alerts & Bounded History**:
  - Added `HardwareAlert` with [`AlertEvidence`](src/types/hardware.rs) (`Confirmed`, `StrongIndicator`, `PossibleCause`, `InsufficientEvidence`).
  - Added fixed-capacity `RingBuffer<T>` and `MetricHistory` (`min`, `max`, `avg`, `percentile`, `p50`, `p95`, `p99`).
  - Added configurable 1 ms per-category micro-cache (`MonitorConfig::with_category_cache_ttl`).

### Changed & Audited
- Separated `examples/benchmark.rs` into explicit `FRESH READS` (caches off) and `CACHED READS` (explicit cache hit) sections reporting `min`, `p50`, `avg`, `p95`, `p99`, and `max`.
- Validated NVMe SMART log bounds and alert thresholds so unpopulated `0/0` spare thresholds cannot trigger false critical alerts.
- Pruned offline/disappeared interface counters in `WindowsNetworkProvider` to prevent stale delta spikes or unbounded map growth.

---

## [0.2.0] — Phase 2 (GPU Vendor Telemetry)

- Added read-only GPU vendor telemetry via already-installed driver DLLs with safe absolute/System32 loading:
  - AMD ADL2 (`atiadlxx.dll`) with mutex serialization (`ADL_LOCK`) and deterministic per-allocation freeing (hardware-verified on Radeon RX 570 8GB).
  - NVIDIA NVML (`nvml.dll`) implementation and mock test coverage (not yet validated on physical NVIDIA hardware).
- Preserved strictly unprivileged user-mode execution and Phase 1 isolation guarantees.

---

## [0.1.0] — Phase 1 (Windows Native Monitoring Baseline)

- Initial release with modular trait architecture (`CpuProvider`, `MemoryProvider`, `GpuProvider`, `StorageProvider`, `SystemProvider`, `ThermalProvider`).
- Native Win32/DXGI/WDDM PDH/IOCTL/SMBIOS telemetry for CPU, RAM, GPU (separating global WDDM vs current-process DXGI VRAM), storage volumes & failure prediction, system metadata, and ACPI firmware thermal zones.
- Strict non-fabrication policy with typed `ReadingStatus` & `Availability` on every sensor.
