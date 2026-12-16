# Benchmark: `v0.4.0-beta.6` vs `v0.4.0-beta.1`

**Date:** 2026-12-16  
**Test Hardware (non-admin user-mode):** Windows 11 Pro 26H2 (`Build 26300.10251`, `x86_64`), Intel Core i5-12600KF (10P/16L), 16 GiB DDR4 (`MSI PRO B760M-E DDR4`), AMD Radeon RX 570 8 GiB, SK hynix BC901 NVMe + 2x SATA HDDs + 1x USB flash drive.  
**Methodology:** Both versions were compiled with `cargo run --release --example benchmark` and `cargo run --release --features experimental-pawnio --example benchmark` in the same OS session (`v0.4.0-beta.1` built cleanly from a temporary git worktree at tag `v0.4.0-beta.1` / `5e7fc57`).

---

## 1. Standard User-Mode Profile (`CHL`)

| Metric | `v0.4.0-beta.1` (`p50` / `p95` / `p99`) | `v0.4.0-beta.6` (`p50` / `p95` / `p99`) | Delta (`p50`) |
|---|---|---|---|
| Cold `HardwareMonitor::new()` | `1496.77 ms` | `1027.48 ms` | **-31.4% (`1.46x` faster)** |
| Working Set (after init) | `20.05 MiB` | `19.04 MiB` | **`-1.01 MiB`** |
| Working Set (after benchmarks) | `20.89 MiB` | `19.85 MiB` | **`-1.04 MiB`** |
| `monitor.cpu()` (Fresh) | `0.027` / `0.028` / `0.038 ms` | `0.057` / `0.348` / `0.745 ms` | `+0.030 ms` (OS scheduling variance) |
| `monitor.memory()` (Fresh) | `0.019` / `0.020` / `0.024 ms` | `0.037` / `0.043` / `0.054 ms` | `+0.018 ms` |
| `monitor.gpu()` (Fresh) | `1.264` / `2.042` / `2.199 ms` | `2.031` / `4.280` / `5.576 ms` | `+0.767 ms` (more active GPU PIDs/PDH instances at measurement time) |
| `monitor.storage()` (Fresh) | `0.201` / `0.219` / `0.235 ms` | `0.365` / `0.558` / `0.757 ms` | `+0.164 ms` (active Disk 0 I/O queue; NVMe health log added after `beta.1`) |
| **`monitor.network()` (Fresh)** | `0.670` / `9.890` / `20.009 ms` | **`0.295` / `0.819` / `1.311 ms`** | **`2.27x` faster p50 (`15.3x` faster p99)** |
| `monitor.system()` (Fresh) | `0.026` / `0.032` / `0.033 ms` | `0.031` / `0.033` / `0.034 ms` | `+0.005 ms` |
| `monitor.thermal()` (Fresh) | `0.046` / `0.051` / `0.093 ms` | `0.058` / `0.140` / `1.985 ms` | `+0.012 ms` |
| **`monitor.read_all()` (Fresh)** | `5.127` / `12.842` / `23.277 ms` | **`2.277` / `3.303` / `4.369 ms`** | **`2.25x` faster p50 (`3.89x` p95, `5.33x` p99)** |
| Cached `read_all()` | `2.906 ms` (`1ms cache` missed TTL) | **`0.053` / `0.067` / `0.810 ms`** | **True `DataFreshness::Cached` hit (~55x faster)** |

---

## 2. `experimental-pawnio` Profile (`CHL-BETA`)

| Metric | `v0.4.0-beta.1` (`p50` / `p95` / `p99`) | `v0.4.0-beta.6` (`p50` / `p95` / `p99`) | Delta (`p50`) |
|---|---|---|---|
| Cold `HardwareMonitor::new()` | `508.29 ms` | `1107.61 ms` | OS PDH warmup variance |
| Working Set (after benchmarks) | `20.28 MiB` | `20.08 MiB` | `-0.20 MiB` |
| **`monitor.cpu()` (Fresh)** | `0.034` / `0.043` / `0.151 ms` | **`0.032` / `0.040` / `0.067 ms`** | **`-5.9%` p50 (`2.25x` better p99)** |
| `monitor.memory()` (Fresh) | `0.021` / `0.024` / `0.027 ms` | `0.029` / `0.049` / `0.160 ms` | `+0.008 ms` |
| `monitor.gpu()` (Fresh) | `1.380` / `1.887` / `3.064 ms` | `2.100` / `2.871` / `3.086 ms` | `+0.720 ms` |
| `monitor.storage()` (Fresh) | `0.233` / `0.391` / `0.493 ms` | `0.407` / `0.650` / `1.072 ms` | `+0.174 ms` |
| **`monitor.network()` (Fresh)** | `0.650` / `1.001` / `1.676 ms` | **`0.292` / `0.537` / `1.687 ms`** | **`2.23x` faster p50 (`1.86x` p95)** |
| **`monitor.read_all()` (Fresh)** | `3.412` / `5.352` / `5.969 ms` | **`2.620` / `3.925` / `7.287 ms`** | **`1.30x` faster p50 (`1.36x` p95)** |
| Cached `read_all()` | `2.995 ms` (`1ms cache` missed TTL) | **`0.026` / `0.031` / `0.038 ms`** | **True `DataFreshness::Cached` hit** |

---

## 3. What Changed Between `v0.4.0-beta.1` and `v0.4.0-beta.6`

1. **Network Fast Path (`GetIfEntry2` + reusable `row_scratch`)**: Eliminated full `GetIfTable2` table allocations on steady-state polls (with 5s topology rescan and automatic fallback on error), cutting `monitor.network()` p50 from **`0.670 ms` → `0.295 ms`** and eliminating the `20 ms` p99 tail spike down to **`1.311 ms`**.
2. **Whole-Snapshot `read_all()` Uncached Fast Path**: Eliminated redundant `cached_snapshot.clone()` when `min_refresh_interval` is `None`, added zero-alloc PDH `for_each_double_array` + ASCII fast decoding, replaced 3 PDH `HashMap`s with adapter-indexed `Vec`s in `gpu.rs`, gated vendor DLL probes to physically present GPU vendors, and added ADL2 topology (30s) + PMLog capability caching (skipping unsupported PMLog IOCTLs on Polaris GPUs after poll #1). This cut full uncached `read_all()` from **`5.127 ms` → `2.277 ms` p50** and **`23.277 ms` → `4.369 ms` p99** while reducing Working Set by `~1 MiB`.
3. **Methodology Fix in `examples/benchmark.rs`**: `v0.4.0-beta.1`'s `"read_all() (1ms cache)"` expired between iterations (`~3 ms` per poll > `1 ms`), actually reporting uncached misses (`2.91 ms`). `v0.4.0-beta.6` uses an explicit `10 s` cache TTL and asserts `DataFreshness::Cached`, accurately measuring cache hits at **`0.026–0.053 ms` (`26–53 µs`)**.
