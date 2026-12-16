# CHL (Chromatic Hardware Library) — Architecture

## Design Goals

1. **Platform-Independent Public API**: Consumers interact only with `HardwareMonitor`, `MonitorConfig`, `ChlError`, and strongly typed snapshots/readings (`CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `SensorReading`). No Windows types or handles leak into the public API.
2. **Modular Provider Architecture**: Each hardware domain is backed by a Rust trait (`CpuProvider`, `MemoryProvider`, `GpuProvider`, `StorageProvider`, `SystemProvider`, `ThermalProvider`). Future phases (Phase 2 vendor user-mode SDKs, Phase 4 Linux/macOS providers) can plug in new implementations without breaking callers.
3. **Partial Failure Isolation**: Every `SensorReading` carries its own `ReadingStatus`, `Availability`, `DataSource`, and `SystemTime`. A single failing or access-denied sensor never aborts the rest of the snapshot.
4. **Zero Background Threads by Default**: Polling happens synchronously when requested, with optional `min_refresh_interval` throttling in `HardwareMonitor` to avoid redundant OS queries.
5. **Pure Rust & Minimal Unsafe**: All business logic, parsers (SMBIOS, PDH instance names, storage descriptors), and aggregation are safe Rust. `unsafe` FFI calls are strictly confined inside `src/providers/windows/` with explicit `// SAFETY:` invariants.

## Module Layout

```text
chromatic-hardware/
├── Cargo.toml
├── README.md
├── docs/
│   ├── ARCHITECTURE.md
│   └── PHASE1_API_ANALYSIS.md
├── examples/
│   ├── basic_monitor.rs
│   └── detailed_report.rs
├── src/
│   ├── lib.rs              # Crate root and curated public re-exports
│   ├── config.rs           # MonitorConfig & builder methods
│   ├── error.rs            # ChlError enum and std::error::Error impl
│   ├── monitor.rs          # HardwareMonitor engine & refresh-interval caching
│   ├── sensors/            # Standardized sensor IDs & SensorReading builders
│   │   ├── mod.rs
│   │   ├── cpu.rs
│   │   ├── gpu.rs
│   │   ├── memory.rs
│   │   ├── storage.rs
│   │   └── system.rs
│   ├── types/              # Platform-independent types & typed snapshots
│   │   ├── mod.rs
│   │   ├── hardware.rs
│   │   └── sensor.rs
│   └── providers/          # Provider traits & OS-specific implementations
│       ├── mod.rs
│       └── windows/        # #[cfg(windows)] pure-Rust Win32/DXGI/PDH bindings
│           ├── mod.rs
│           ├── pdh.rs
│           ├── cpu.rs
│           ├── memory.rs
│           ├── gpu.rs
│           ├── storage.rs
│           ├── system.rs
│           ├── thermal.rs
│           └── vendor/     # Phase 2 safe-loaded AMD ADL2/ADLX & NVIDIA NVML backends
└── tests/
    └── windows_integration.rs
```

## Sensor Model & Status Semantics

Every `SensorReading` contains:
- `id`: Stable dot-separated `SensorId` (e.g. `cpu.utilization.total`, `gpu.0.vram.used`, `memory.physical.available`).
- `name`: Human-readable sensor label.
- `category`: `HardwareCategory` (`Cpu`, `Memory`, `Gpu`, `Storage`, `System`, `Thermal`).
- `value`: `Option<SensorValue>` (`None` whenever status is not `Ok`).
- `unit`: `SensorUnit` (`Percent`, `Bytes`, `Megahertz`, `Celsius`, `Watts`, `Rpm`, `Seconds`, `Count`, `Unitless`).
- `source`: `DataSource` (`Win32Api`, `Pdh`, `Dxgi`, `StorageIoctl`, `Smbios`, `Cpuid`, `WindowsRegistry`, `AmdAdlx`, `AmdAdl`, `NvidiaNvml`, `Unknown`).
- `availability`: `Availability` (`Available`, `Unavailable`, `Unsupported`).
- `timestamp`: `std::time::SystemTime`.
- `status`: `ReadingStatus` (`Ok`, `Unavailable`, `Unsupported`, `AccessDenied`, `HardwareNotSupported`, `InitializationFailed(String)`, `QueryFailed(String)`).

## Future Phases (Roadmap)

- **Phase 2 — Hardware Sensors**: Optional user-mode vendor interfaces (e.g. NVML, AMD ADL/ADLX, Intel/OEM user-mode telemetry) for CPU package temperatures, GPU temperatures/fan RPM, and motherboard sensors, without custom kernel drivers.
- **Phase 3 — Advanced Monitoring**: Enhanced hardware correlation, refined polling diagnostics, and expanded device coverage.
- **Phase 4 — Multiplatform**: Native `providers/linux/` and `providers/macos/` implementations behind the exact same public API.
