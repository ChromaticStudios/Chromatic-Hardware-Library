# CHL Overnight Engineering Audit (`v0.4.0-beta.3` — `v0.4.0-beta.5`)

**Date:** 2026-12-16  
**Branch audited:** `beta` (base: `v0.4.0-beta.2` @ `c60d944`; `stable` remains untouched at `v0.3.1` @ `ca5b14f`)  
**Scope:** Automated multi-pass security, performance, API ergonomics, and final-diff review loop across three internal `beta` releases (`v0.4.0-beta.3`, `v0.4.0-beta.4`, `v0.4.0-beta.5`).

---

## 1. Orchestration, Adversarial Review & Quota Log

### Adversarial Review Transparency (`omni-router` vs `research` subagents)

- An inspection of the host MCP configuration showed that `omni-router` tools (`list_models` and `chat_completion`) were **disabled** in this session (`tool ... is not enabled for server omni-router`).
- Rather than skipping adversarial review or fabricating external outputs, each iteration delegated independent code audits to isolated `research` subagents (`Security and Unsafe Auditor`, `Performance and API Auditor`, and `Final Diff Reviewer`).

### Quota Readings (`agy-quota:get_quota`)

| Model Group | Metric | Start of Overnight Loop | End of Overnight Loop | Reset Time (UTC) |
|---|---|---|---|---|
| Gemini Models | Weekly Limit Remaining | `63%` | `59%` | `2026-12-22T19:41:05Z` |
| Gemini Models | Five Hour Limit Remaining | `91%` | `77%` | `2026-12-16T19:22:20Z` |
| Claude and GPT models | Weekly Limit Remaining | `0%` | `0%` | `2026-12-16T19:37:20Z` |
| Claude and GPT models | Five Hour Limit Remaining | `disabled` | `disabled` | — |

---

## 2. Verified Fixes & Improvements by Iteration

### Iteration 1 — `v0.4.0-beta.3` (Security, Soundness & Zero-Alloc Polling)

- **AMD ADL2 ABI Stack Buffer Overflow (`src/providers/windows/vendor/amd/adl.rs`)**: Fixed `AdlOdnPerformanceStatus` layout (`60` bytes -> `72` bytes matching AMD's `ADLODNPerformanceStatus`: removed phantom `i_size`, added `iDCEFClock`, `iGFXClock`, `iUVDClock`, `iVCEClock`). Bounded ADL and NVML adapter enumeration counts (`<= 256`).
- **Windows CPU Topology Alignment (`src/providers/windows/cpu.rs`)**: Replaced byte-aligned backing storage for `GetLogicalProcessorInformationEx` with an 8-byte aligned `Vec<u64>` and `checked_add` offset stepping.
- **Storage IOCTL Bounds & Alert Precision (`src/providers/windows/storage.rs`)**: Clamped `bytes_returned` in `query_device_descriptor` and `probe_nvme_health`, removed early break on drive gaps, excluded `RemovableMedia` from `known_internal_disks`, and narrowed `"Hardware I/O fault"` alerts strictly to Win32 CRC/device errors (`23 | 1117`, mapping `21` to `Unavailable` and `31` to `HardwareNotSupported`).
- **Linux Parser Bounds (`src/providers/linux/parsers.rs`, `src/providers/linux/cpu.rs`)**: Used saturating accumulation in `/proc/stat`, matched per-core samples by `cpuN` ID, and capped parsed `/proc/cpuinfo` `logical_processors`.
- **Zero-Allocation Hot Paths**:
  - Skipped redundant `cached_snapshot.clone()` in `src/monitor.rs` when `min_refresh_interval` is `None`.
  - Replaced `Vec` allocations in `PdhQuery` (`src/providers/windows/pdh.rs`) with callback-based `for_each_double_array` across CPU, GPU, storage, and thermal providers.
  - Pre-cast `IDXGIAdapter3` handles in `src/providers/windows/gpu.rs` and eliminated temporary string allocations in PDH PID/LUID/engine parsing.
  - Added `[f64; 128]` stack fast path with `select_nth_unstable_by` in `MetricHistory::percentile` (`src/history.rs`).
  - Cached fixed-volume metadata, replaced temporary `HashMap`s with indexed vectors + stack IOCTL buffers in `storage.rs`, added `NetworkInterfaceInfo::is_physical`, skipped Win32 filter/WAN-Miniport adapters prior to string allocation, and replaced `HashSet` churn with `poll_seq` tracking in Windows and Linux network providers.

### Iteration 2 — `v0.4.0-beta.4` (History Engine Export, Fuzzing & Concurrency Tests)

- **History Engine Ergonomics (`src/history.rs`)**: Updated `RingBuffer::iter()` to return `impl DoubleEndedIterator<Item = &T>`, and added `MetricHistory::rate_of_change()`, `MetricHistory::samples()`, and `MetricHistory::to_csv()`.
- **Regression & Stress Tests (`src/tests.rs`, `tests/windows_integration.rs`)**:
  - Added `metric_history_rate_of_change_and_csv_export`.
  - Added deterministic LCG parser resilience test `adversarial_binary_and_text_parsers_never_panic` spanning SMBIOS, `STORAGE_DEVICE_DESCRIPTOR`, NVMe SMART logs, and Linux `/proc` parsers.
  - Added 3-thread `concurrent_monitors_poll_safely_across_threads` Windows integration test.

### Iteration 3 — `v0.4.0-beta.5` (Final Diff Audit, UB Fix & Fair Benchmark Sync)

Findings raised by `Final Diff Reviewer` over `git diff v0.4.0-beta.2..HEAD` and resolved in `v0.4.0-beta.5`:

1. **`STORAGE_DEVICE_DESCRIPTOR` `bool` UB Eliminated (`src/providers/windows/storage.rs`)**: Because `windows` `0.61.3` types `RemovableMedia` and `CommandQueueing` as Rust `bool`, `.cast::<STORAGE_DEVICE_DESCRIPTOR>().read_unaligned()` could trigger Undefined Behavior on arbitrary non-`0`/`1` driver/fuzzed bytes. Replaced with `core::mem::offset_of!` field-by-field unaligned reads and `!= 0` conversion for `RemovableMedia`.
2. **Linux `/proc/stat` `cpu_id` Overflow/OOM Guard (`src/providers/linux/cpu.rs`)**: Switched to `id.saturating_add(1).min(4096)` and `.clamp(1, 4096)` on `logical_processors` before allocating `per_core_utilization_percent`.
3. **Removable Volume Cache Stale Entry Fix (`src/providers/windows/storage.rs`)**: Restricted `volume_meta_cache` caching strictly to `"Fixed"` volumes and evicted entries when `GetDiskFreeSpaceExW` fails or reports `0` bytes.
4. **Safety Comment & Documentation Sync (`src/providers/windows/gpu.rs`, `README.md`, `docs/README.md`)**: Updated `WindowsGpuProvider` safety comment from `IDXGIAdapter1` to `IDXGIAdapter3` and synchronized branch version/capability tables.
5. **Additional Targeted Unit Tests (`src/tests.rs`)**: Added `metric_history_large_percentile_and_wrapped_rollups` (`len = 200` heap branch + wrapped `RingBuffer`), `linux_cpuinfo_without_core_id_caps_physical_cores`, `windows_storage_ioctl_error_mapping_and_non_bool_descriptor` (testing `RemovableMedia = 0xAA`, `CommandQueueing = 0xFF`, Win32 errors `21`/`31`/`23`/`1117`), and `windows_pdh_gpu_instance_parsing_is_case_insensitive`.
6. **Fair Fresh-vs-Cached Benchmark (`examples/benchmark.rs`)**: Synchronized `beta` benchmark formatting with `stable` (`=== FRESH READS (all caches disabled) ===` vs `=== CACHED READS (explicit cache hit measurement) ===` asserting `DataFreshness::Cached`).

---

## 3. Measured Release Benchmarks & Live Hardware Telemetry (`v0.4.0-beta.5`)

**Test bench:** Windows 11 Pro 26H2 (`Build 26300.10251`, `x86_64`), Intel Core i5-12600KF (10P/16L), 16 GiB DDR4 (`PRO B760M-E DDR4`), AMD Radeon RX 570 8 GiB, SK hynix BC901 NVMe + 2x SATA HDDs + 1x USB flash drive.

### Release Latency (`examples/benchmark.rs`, non-admin user-mode)

| Operation / Mode | Standard (`beta`, p50 / p95 / p99 ms) | `experimental-pawnio` (p50 / p95 / p99 ms) |
|---|---|---|
| Cold `HardwareMonitor::new()` | `481.45 ms` | `465.49 ms` |
| `monitor.cpu()` (Fresh) | `0.084` / `0.093` / `0.116` | `0.062` / `0.153` / `0.260` |
| `monitor.memory()` (Fresh) | `0.019` / `0.028` / `0.042` | `0.018` / `0.019` / `0.020` |
| `monitor.gpu()` (Fresh) | `1.668` / `1.865` / `2.010` | `1.634` / `1.801` / `1.838` |
| `monitor.storage()` (Fresh) | `0.164` / `0.202` / `0.219` | `0.144` / `0.163` / `0.187` |
| `monitor.network()` (Fresh) | `0.607` / `0.663` / `0.699` | `0.612` / `0.686` / `0.727` |
| `monitor.system()` (Fresh) | `0.018` / `0.030` / `0.037` | `0.021` / `0.024` / `0.026` |
| `monitor.thermal()` (Fresh) | `0.046` / `0.047` / `0.081` | `0.046` / `0.047` / `0.048` |
| `monitor.read_all()` (Fresh) | `3.071` / `3.472` / `3.616` | `3.105` / `3.459` / `3.490` |
| `read_all()` (Cached Hit) | `0.025` / `0.026` / `0.026` | `0.026` / `0.032` / `0.033` |
| Working Set (after benchmarks) | `20.08 MiB` | `19.80 MiB` |

### Verification Suite (`cargo test` / `clippy` / `doc`)

- `cargo fmt --check`: Passed cleanly.
- `cargo test`: `23` unit + `4` Windows integration + `2` doc tests passed (`0` failed).
- `cargo test --all-features`: `24` unit + `4` Windows integration + `2` doc tests passed (`0` failed).
- `cargo clippy --all-targets --all-features -- -D warnings`: Passed with zero warnings.
- `cargo doc --no-deps --all-features`: Built with zero warnings.

---

## 4. Recommended Next Loop (`v0.4.0-beta.6`+)

1. **Linux Real-Hardware Execution (`x86_64` / `aarch64`)**: Run full test suite + `detailed_report` + `benchmark` natively on a real Linux machine (Intel + AMD Ryzen) to validate `/proc`, `hwmon`, `/sys/class/drm`, `/sys/class/net`, and `/sys/class/power_supply` end-to-end.
2. **Physical NVIDIA & AMD Ryzen PawnIO Verification**: Validate NVML (`v0.3.1` hardening) on physical NVIDIA GeForce/RTX hardware and `AMDFamily17.bin` SMN/RAPL telemetry on a physical AMD Ryzen CPU with signed PawnIO installed.
3. **Explicit PawnIO Module Installer & Publisher Verification**: Before promoting `experimental-pawnio` beyond opt-in experimental builds, verify publisher/Authenticode provenance alongside SHA-256 and keep all LGPL-2.1-licensed `.bin` modules outside the `MIT OR Apache-2.0` CHL repository.
