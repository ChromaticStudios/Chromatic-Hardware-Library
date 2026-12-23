# CHL (`chromatic-hardware`) — Launch & Marketing Kit (`v1.0.0`)

Practical go-to-market guide for launching **CHL (Chromatic Hardware Library)** to Rust systems developers, desktop app authors, and gaming/overlay builders.

---

## 1. Core Positioning & Value Proposition

**Do NOT pitch CHL as "better HWiNFO / better LibreHardwareMonitor for overclockers".**  
That traps you in maintaining hundreds of Ring-0 Super-I/O motherboard tables forever.

**DO pitch CHL as:**
> **The pure-Rust, zero-driver hardware monitor for apps that cannot ship unsafe Ring-0 drivers.**

### Key Proof Points (facts only)
- **Zero custom drivers / anti-cheat safe**: Pure user-mode by default (`default = ["prometheus"]`). No `WinRing0`, no Defender/Vanguard/EAC flags, no .NET CLR sidecar, no `wmic`/PowerShell spawning.
- **Minimal footprint**: Single OS dependency (`windows 0.61` on Windows, `libc 0.2` on Linux). Optional `serde`, opt-in `experimental-pawnio`.
- **Honest by design**: Never fabricates `0.0` or fake 1-core topologies. Every sensor carries `Option<SensorValue>`, `ReadingStatus`, `Availability`, and `DataSource`.
- **Production-grade concurrency**: `SharedMonitor` (single-flight DCL, `Arc` zero-clone fast path, poison recovery clearing internal + published caches) and `MonitorLoop` (bounded subscriptions, `catch_unwind` callbacks, clean `stop()`).
- **1-line ergonomics**:
  ```rust
  let q = chromatic_hardware::quick()?;
  let snap = chromatic_hardware::snapshot()?;
  let _loop = chromatic_hardware::watch(std::time::Duration::from_secs(1))?;
  ```
- **Cross-platform Windows + Linux**: Native `/proc`, `/sys`, `hwmon` (temps, fans, voltages, power), RAPL multi-socket, `libnvidia-ml.so.1`, `amdgpu` + `fdinfo`, cgroups v1/v2 with ancestor walk.

---

## 2. Where to Post (Ranked by ROI)

| Channel | Best Timing (UTC) | Angle |
|---|---|---|
| **r/rust** | Tue–Thu, 13:00–16:00 | Technical deep-dive: pure-Rust zero-driver monitoring, anti-WinRing0 motivation, honest `ReadingStatus` API, concurrency hardening. |
| **Hacker News (`Show HN`)** | Tue–Thu, 13:00–15:00 | "Why we replaced a .NET/WinRing0 hardware monitor sidecar with a 1-dep pure-Rust crate" + benchmark table + limitations. |
| **This Week in Rust** | Submit PR before Mon | Submit `chromatic-hardware` under *Crate of the Week* / *Call for Participation* / *Updates* (`github.com/rust-lang/this-week-in-rust`). |
| **Lobste.rs** | Wed–Thu | Focus on Windows/Linux API design, RAPL wraparound math, cgroup v2 ancestor walk, and honest failure reporting. |
| **Discord servers** | Launch day | Rust Community (`#showcase`), Tauri (`#showcase`), egui/iced/Bevy (overlay & HUD builders). |
| **X / Twitter & Bluesky** | Launch day + +48h | Short 20s terminal GIF/video running `examples/detailed_report.rs`, 3-line code snippet, link to repo & crates.io. |

---

## 3. Ready-to-Use Post Templates

### Reddit (`r/rust`)
**Title:** `chromatic-hardware v1.0: pure-Rust, zero-driver hardware monitor for Windows & Linux (anti-cheat safe, 1 OS dep, honest Option<T> telemetry)`

**Body:**
> I built **CHL (`chromatic-hardware`)** because monitoring hardware in Rust on Windows usually meant picking between:
> 1. `sysinfo` (great for CPU/RAM, limited GPU/NVMe/power depth), or
> 2. Shipping a C#/.NET sidecar wrapping LibreHardwareMonitor + `WinRing0` (60–150 MB RAM, blocked by Windows Defender / Vanguard / EAC / HVCI).
>
> CHL uses **pure user-mode OS APIs** by default (`windows 0.61` on Windows, `libc 0.2` on Linux) — zero drivers, zero services, zero `wmic`/PowerShell, and zero fabricated `0.0`s:
>
> ```rust
> let q = chromatic_hardware::quick()?;
> println!("GPU: {:?} W | {:?} °C | RAM: {:?}%", q.gpu_power_watts, q.gpu_temp_celsius, q.memory_usage_percent);
> ```
>
> **What's inside:**
> - CPU, RAM (incl. SMBIOS DIMMs), GPU (DXGI/PDH + optional already-installed NVML/ADL2 + Linux `amdgpu`/`fdinfo`), Storage (IOPS, latency, queue depth, SMART, NVMe health log), Network, Battery, SMBIOS PSU/Cooling, Linux `hwmon` fans/voltages/power, RAPL multi-socket, cgroups v1/v2.
> - `SharedMonitor` (lock-free fast path, DCL, poison cache reset) + `MonitorLoop` (bounded subscriptions, `on_alert`/`on_error`, clean `stop()`).
> - Honest limitations documented upfront: no Ring-0 Super-I/O/VRM chips or Windows CPU package power in default user-mode (for that, there is an opt-in `experimental-pawnio` track on the `CHL-PIO` branch).
>
> **Links:** GitHub / crates.io / docs.rs — would love hardware reports from Ryzen, Intel Arc, NVIDIA laptops, and K8s/systemd setups!

### Hacker News (`Show HN`)
**Title:** `Show HN: Chromatic Hardware Library – Pure-Rust, zero-driver hardware monitor for Windows and Linux`

Keep the top comment ultra-concise (3 short paragraphs):
1. The pain: `WinRing0` + .NET sidecars vs incomplete user-mode telemetry.
2. The design choice: honest `ReadingStatus` + `Option<SensorValue>`, `SharedMonitor` single-flight concurrency, 1 OS dep.
3. Call for feedback + exact limitations (no Super-I/O in user-mode, no macOS yet, real-world hardware test matrix wanted).

### Short Post (X / Bluesky / Discord)
> Released **CHL (`chromatic-hardware`)** — pure-Rust hardware monitoring for Windows & Linux with **zero drivers** (no WinRing0, anti-cheat & Defender safe) and **1 OS dependency**.
>
> ```rust
> let q = chromatic_hardware::quick()?;
> ```
>
> CPU, GPU (NVML/ADL2/amdgpu), NVMe SMART, RAM DIMMs, PSU/cooling SMBIOS, cgroups v1/v2, RAPL, Prometheus. Never fabricates `0.0`.
>
> GitHub: https://github.com/ChromaticStudios/Chromatic-Hardware-Library

---

## 4. Visual Demo & Proof Checklist (Before Posting)

1. Record a **15–20 second terminal clip** running `cargo run --release --example detailed_report` and `examples/dump_hardware`.
2. Add a **Hardware Compatibility Matrix** in `README.md` with every real PC tested (CPU, GPU, OS, RAM, tested features).
3. Publish reproducible benchmark numbers (fresh vs cached p50/p95/p99, RSS, binary size) comparing CHL vs `sysinfo` and vs an LHM sidecar.
4. Keep **1 pinned GitHub Issue**: *"Community Hardware Compatibility Reports — paste `examples/dump_hardware` output"*. That turns launch traffic into free testing on Ryzen, Intel Arc, NVIDIA laptops, and Linux distros.
5. Tag `v1.0.0` only after `v1.0.0-rc.1` runs smoothly on real machines and has zero blocking reports.
