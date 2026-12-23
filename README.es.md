# CHL — Chromatic Hardware Library (`chromatic-hardware`)

[![Version](https://img.shields.io/badge/version-0.9.0-blue.svg)](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/releases)
[![CI](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/actions/workflows/ci.yml/badge.svg?branch=stable)](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011%20%7C%20Linux-0078D6.svg)](docs/LINUX_SUPPORT.md)
[![Language](https://img.shields.io/badge/rust-1.88%2B%20(edition%202024)-DEA584.svg)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-blue.svg)](Cargo.toml)

**Idioma:** [English](README.md) | Español

> **Versión actual:** `v0.9.0` (rama `stable`, `default = ["prometheus"]` user-mode puro) | **Rama RC:** `beta` (`v1.0.0-rc.2`) | **Rama PawnIO:** `CHL-PIO` (sincronizada con `v0.9.0`)  
> 📖 ¿Recién llegás? Leé la [Nota del Creador](docs/NOTE_FROM_CREATOR.md) y el [Índice de Documentación](docs/README.md).

**CHL (Chromatic Hardware Library)** es una librería nativa de monitoreo de hardware escrita exclusivamente en Rust por **Chromatic Studios**.

Se distribuye como un crate estándar de Cargo (`MIT OR Apache-2.0`), sin compilación de C/C++, sin drivers propios de kernel empaquetados (lo que reduce falsos positivos frente a drivers Ring-0 sin firma o legacy), sin servicios de Windows y sin ejecutables externos (`wmic`, `powershell`, etc.).

## Ramas: `stable` vs `beta` vs `CHL-PIO`

| Canal | Rama | Versión | Alcance |
|---|---|---|---|
| **Estable** | `stable` | `0.9.0` | **Congelación de API pre-1.0, concurrencia endurecida y paridad multiplataforma** (`default = ["prometheus"]`, user-mode puro, cero drivers ni PawnIO activo por defecto): `MonitorLoop`/`MonitorSubscription` + callbacks `on_alert`/`on_error` seguros ante reentrancia y desconexión post-`stop()`, limpieza de cachés ante poison en `SharedMonitor`, enums `#[non_exhaustive]` + `AdapterId`, `ProviderSet::builder()`, batería extendida en Linux (W/V/ciclos/salud), decodificador NVML unificado (`HardwareSlowdown`), `ContainerLimits` cgroups v1/v2 con recorrido de ancestros, ventiladores/voltajes `hwmon` en Linux y caché de `thermal_throttle`. |
| **Beta / Desarrollo** | `beta` | `1.0.0-rc.2` | API de 1 línea (`quick()`, `snapshot()`, `watch()` con fast path lock-free), SMBIOS Type 17/27/39 tipados (`MemoryType`, `CoolingDeviceType`, `PowerSupplyInfo`), `power_sensors` `hwmon` en Linux (fix CI `#[cfg(test)]`) y kit de marketing (`docs/LAUNCH_AND_MARKETING.md`). |
| **PawnIO Experimental** | `CHL-PIO` | `0.9.0` | Rama dedicada exclusivamente a telemetría experimental de MSR/SMU vía PawnIO (`IntelMSR.bin` + `AMDFamily17.bin`), sincronizada con `v0.9.0`. |

### Alcance User-Mode y Límites por Plataforma
- **Linux RAPL (`/sys/class/powercap`)**: leer `energy_uj` suele requerir permisos de lectura elevados; si no están disponibles, CHL reporta honestamente `ReadingStatus::AccessDenied` en lugar de inventar `0 W`.
- **Frecuencia CPU y placa madre en Windows**: en modo user-mode por defecto (sin driver Ring-0, seguro para anti-cheats/Defender), Windows expone frecuencias nominales del SO bajo HWP y **no** expone chips Super-I/O, voltajes VRM, RPM de ventiladores de gabinete ni potencia de CPU sin `experimental-pawnio`.

## Instalación e Integración en una App Rust

Desde crates.io:
```sh
cargo add chromatic-hardware
```

O directamente desde un repositorio o workspace local:
```toml
[dependencies]
chromatic-hardware = { path = "../Chromatic Hardware Monitor" }
# features opcionales (`prometheus` viene activa por defecto en `0.8.0`):
# chromatic-hardware = { path = "../Chromatic Hardware Monitor", default-features = false }
# chromatic-hardware = { path = "../Chromatic Hardware Monitor", features = ["serde", "experimental-pawnio"] }
```

En aplicaciones con bucle de refresco, creá `HardwareMonitor` una sola vez y reutilizalo entre ticks (así las sesiones PDH, DXGI y ADL2 permanecen abiertas sin reinicializarse en cada lectura), configurando `min_refresh_interval` si varios componentes leen en paralelo:

```rust
use std::time::Duration;
use chromatic_hardware::{HardwareMonitor, MonitorConfig};

let config = MonitorConfig::new()
    .with_min_refresh_interval(Some(Duration::from_millis(500)))
    .with_category_cache_ttl(Some(Duration::from_millis(1)))
    .with_include_processes(false);

let mut monitor = HardwareMonitor::with_config(config)?;
```

### Modos de ciclo de vida (`MonitorState`: optimización extrema opcional)

Por defecto, si el desarrollador **no especifica nada** (`HardwareMonitor::new()`), CHL inicia en **`MonitorState::Active`**.  
Para apps donde buscás optimización extrema de memoria cuando CHL todavía no se está usando, podés optar explícitamente por `Inactive` (ver [docs/LIFECYCLE_AND_MODES.md](docs/LIFECYCLE_AND_MODES.md)):

- **`MonitorState::Inactive`** (`HardwareMonitor::new_inactive()`): casi **`0 B`** extra y `0` handles abiertos al crearlo. Si se envía una consulta directamente en `Inactive`, CHL despierta automáticamente a `Active`, pero esa primera llamada paga la inicialización en frío. *(En monitores creados con `with_providers()`, `set_state(MonitorState::Inactive)` devuelve `Err(ChlError::InvalidConfig(_))`; usá `clear_caches()`).*
- **`monitor.clear_caches()`**: mantiene los providers armados para responder sin arranque en frío y limpia las cachés internas de CHL sin tocar el Working Set global del proceso host (`EmptyWorkingSet` solo ocurre si llamás explícitamente a `trim_memory()`).
- **`MonitorState::Active`**: funcionamiento completo por defecto.

## Inicio Rápido (1 línea o Snapshot completo)

En `v1.0.0-rc.2` (`beta`), obtener métricas es literalmente una sola línea:

```rust
let q = chromatic_hardware::quick()?;
println!("GPU: {:?} W | {:?} °C | RAM: {:?}%", q.gpu_power_watts, q.gpu_temp_celsius, q.memory_usage_percent);
```

¿Querés sacar Watts, temperatura o uso con una instancia propia? CHL trae atajos directos tanto en `HardwareMonitor` / `SharedMonitor` como en `HardwareSnapshot`:

```rust
use chromatic_hardware::prelude::*;

let mut monitor = HardwareMonitor::new()?;
let q = monitor.quick_summary();
println!("GPU: {:?} W | {:?} °C | Total medido: {:?} W", q.gpu_power_watts, q.gpu_temp_celsius, q.measured_power_watts);
println!("RAM: {:?}% ({:?} GiB usados)", monitor.memory_usage_percent(), monitor.read_all()?.memory_used_gib());
```

O consultá el snapshot completo tipado:

```rust
use std::thread;
use std::time::Duration;
use chromatic_hardware::HardwareMonitor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut monitor = HardwareMonitor::new()?;

    // Breve pausa para que los contadores por tasa (% CPU/GPU) tengan dos muestras.
    thread::sleep(Duration::from_millis(300));

    let snapshot = monitor.read_all()?;

    println!("CPU: {}", snapshot.cpu.info.name);
    println!(
        "RAM: {} / {} bytes ({:.1}%)",
        snapshot.memory.used_physical_bytes,
        snapshot.memory.total_physical_bytes,
        snapshot.memory.utilization_percent
    );

    for sensor in &snapshot.sensors {
        println!(
            "[{}] {} = {:?} {} ({})",
            sensor.category, sensor.name, sensor.value, sensor.unit, sensor.status
        );
    }

    Ok(())
}
```

También podés consultar subsistemas por separado, métricas internas, percentiles históricos y rankings de procesos bajo demanda:
- `monitor.cpu()`, `monitor.memory()`, `monitor.gpu()`, `monitor.storage()`, `monitor.network()`, `monitor.system()`, `monitor.thermal()`
- `monitor.metrics()` / `monitor.reset_metrics()` (`calls`, `cache_hits`, `cache_misses`, `p50`/`p95`/`p99`)
- `monitor.processes()`, `monitor.top_processes_by_memory(limit)`, `monitor.top_gpu_processes(limit)`
- `RingBuffer<T>` & `MetricHistory` (`min`/`max`/`avg`/`p50`/`p95`/`p99`/`rate_of_change`/`samples`/`to_csv`)

## Capacidades (`v0.8.0`, Windows 10/11 & Linux `/proc`/`/sys`)

| Dominio | Métricas soportadas | Interfaces utilizadas |
|---|---|---|
| **CPU** | Marca/vendor, núcleos físicos, hilos lógicos, sockets/packages, jerarquía de caché, clases de eficiencia híbrida, utilización total y por núcleo (%), frecuencia actual y nominal reportada por el SO (MHz); temperatura de paquete y consumo RAPL opcional (`experimental-pawnio` con elevación y `IntelMSR.bin` / `AMDFamily17.bin`) | `CPUID`, Registro, `GetLogicalProcessorInformationEx`, `GetSystemTimes`, PDH, `CallNtPowerInformation`, `PawnIOLib.dll` opcional |
| **Memoria** | RAM física total/disponible/usada/carga %, archivo de paginación, memoria virtual, commit total/límite, y desglose estilo RAMMap (`kernel_paged_bytes`, `kernel_nonpaged_bytes`, `kernel_total_bytes`, `system_cache_bytes`, `handle_count`, `thread_count`) | `GlobalMemoryStatusEx`, `GetPerformanceInfo` |
| **GPU** | Nombre, PCI vendor/device IDs, `subsys_id`, `revision`, LUID, VRAM total, VRAM/memoria compartida global en uso (PDH), VRAM/compartida del proceso actual (DXGI), uso por motor, VRAM por proceso (`top_gpu_processes`), además de temperatura, RPM/%, clocks core/memoria, tipo/ancho de banda VRAM y consumo (W) cuando las DLL oficiales del fabricante están instaladas | DXGI (`IDXGIFactory1` / `IDXGIAdapter3`), WDDM PDH, AMD ADL2 (`atiadlxx.dll`), NVIDIA NVML (`nvml.dll`) |
| **Almacenamiento** | Modelo/fabricante/serie/firmware/bus/capacidad por disco físico, throughput en vivo, IOPS lectura/escritura, latencia promedio (ms), profundidad de cola, volúmenes lógicos, flag SMART de predicción de fallo, temperatura y registro SMART/Health NVMe (spare %, desgaste %, media errors) | `GetLogicalDriveStringsW`, `GetDiskFreeSpaceExW`, `GetVolumeInformationW`, `IOCTL_STORAGE_QUERY_PROPERTY`, `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`, `IOCTL_STORAGE_PREDICT_FAILURE`, PDH `\PhysicalDisk(*)` |
| **Red** | Alias de interfaz no-loopback, descripción, estado del enlace, velocidad negociada Tx/Rx (bps), contadores de bytes/paquetes RX/TX, errores, velocidad de descarga/subida B/s y totales (desactivable con `MonitorConfig::with_network(false)`) | IP Helper API (`GetIfTable2`, `GetIfEntry2`, `FreeMibTable`) |
| **Sistema y Alertas** | Nombre del SO, versión, build/UBR, arquitectura, hostname, uptime, identidad SMBIOS BIOS/System/Baseboard, estado de batería (`GetSystemPowerStatus`), cantidad y ranking de procesos bajo demanda, y alertas `HardwareAlert` clasificadas por evidencia (`AlertEvidence`: `Confirmed`, `StrongIndicator`, `PossibleCause`, `InsufficientEvidence`) | Registro, `GetNativeSystemInfo`, `GetTickCount64`, `GetSystemFirmwareTable(RSMB)`, `GetSystemPowerStatus`, `GetPerformanceInfo`, `CreateToolhelp32Snapshot`, `GetProcessMemoryInfo` |
| **Térmico** | Zonas térmicas ACPI del firmware (placa/OEM, nunca temperatura del CPU) | PDH `\Thermal Zone Information(*)\Temperature` |

## Paridad Windows vs Linux

| Capacidad | Windows 10/11 | Linux |
|---|---|---|
| Uso y topología de CPU | Win32 + PDH | `/proc/stat`, `/proc/cpuinfo` |
| Temp / potencia CPU | Opcional `experimental-pawnio` (Admin) | `hwmon` (temp) + `powercap`/RAPL (si tiene permisos, `v0.6.0`) |
| RAM / pools de kernel | `GlobalMemoryStatusEx` + `GetPerformanceInfo` | `/proc/meminfo` (sin pools Win32) |
| GPU VRAM / engines / vendor | DXGI + WDDM PDH + AMD ADL2 + NVIDIA NVML | DRM + `hwmon` (mejor en `amdgpu`; NVIDIA/Intel limitado) |
| Almacenamiento / SMART | PDH + IOCTL + NVMe Health Log | `/proc/diskstats` + temp `hwmon` (sin wear NVMe aún) |
| Red | IP Helper (`GetIfTable2` / `GetIfEntry2`) | `/proc/net/dev` + `/sys/class/net` |

## Cambios incompatibles (`0.5.1` → `0.6.0`)

Los snapshots por categoría (`CpuSnapshot`, `MemorySnapshot`, `GpuSnapshot`, `StorageSnapshot`, `NetworkSnapshot`, `SystemSnapshot`, `ThermalSnapshot`, `DiskHealthInfo`, `NvmeHealthInfo`) y `QuickSummary` ahora son `#[non_exhaustive]` e implementan `Default`. Reemplazá literales de struct por `Default::default()` + asignación de campos (los structs secundarios `GpuAdapterInfo`, `PhysicalDiskInfo`, `LogicalVolumeInfo`, `NetworkInterfaceInfo` y `HardwareAlert` siguen exhaustivos en `v0.6.0`).

## Limitaciones por Diseño y Alcance Actual

CHL **nunca inventa valores** y **no instala drivers de kernel ni accede directamente a MSRs o puertos I/O**. Como Windows 10/11 no ofrece una API user-mode universal para chips Super-I/O o sensores propietarios de placas madre:

- **Frecuencia de CPU (`CallNtPowerInformation`)**: con HWP moderno, Windows suele reportar MHz nominales/base en lugar del boost físico instante a instante por núcleo.
- **Alcance de VRAM en GPU**: el uso global de VRAM/compartida proviene de contadores PDH WDDM; DXGI `QueryVideoMemoryInfo` mide únicamente el proceso actual y se expone por separado.
- **Temperaturas de CPU** se informan explícitamente como `ReadingStatus::Unsupported` en compilaciones user-mode estándar (`stable` y `beta` por defecto). Con `--features experimental-pawnio` en `beta` o `CHL-PIO` y elevación de administrador más módulos firmados (`IntelMSR.bin` / `AMDFamily17.bin`), se leen temperaturas de paquete y potencia RAPL; sin permisos devuelve `ReadingStatus::AccessDenied` y sin módulo/DLL devuelve `ReadingStatus::Unavailable`.
- **Telemetría de GPU por fabricante (Fase 2)** usa `atiadlxx.dll` ya instalado (AMD, verificado en hardware real con Radeon RX 570 8GB) o `nvml.dll` (NVIDIA, implementado y probado con mocks; **aún sin validar en GPU NVIDIA física**). Si falta la DLL se reporta `ReadingStatus::Unavailable` sin afectar el resto de sensores.
- **Alcance de hardware validado**:
  - **Windows (físico):** Windows 11 Pro (`x86_64`), Intel Core i5-12600KF, 16 GiB DDR4, AMD Radeon RX 570 8GB, discos SATA/NVMe/USB y ACPI `\_TZ.TZ00`.
  - **Linux (virtualizado — GitHub Codespaces):** Verificado en Ubuntu 24.04.5 LTS (`6.8.0-1073-azure`, `rustc 1.100.1`, VM AMD EPYC 9V74): `42/42` unit, `2/2` `linux_integration`, `6/6` `shared_monitor_concurrency` y `7/7` doctests OK, con `dump_hardware` informando limpiamente `Unavailable`/`Unsupported` en sensores virtuales ausentes. *(Detalle menor conocido: la GPU virtual Hyper-V `0x1414:0x0006` actualmente informa `is_software: false`.)*
  - **Linux `powercap` RAPL y bare-metal:** Muchas distros restringen `energy_uj` a `0400 root:root` (CVE-2020-8694), por lo que sin privilegios/reglas udev reporta `ReadingStatus::AccessDenied`. La validación en hardware Linux físico real para RAPL y `hwmon` (`coretemp`/`k10temp`) sigue pendiente.
  - Otras combinaciones de hardware deben tratarse como listas para pruebas de integración.
- **Zonas térmicas ACPI** reflejan zonas térmicas del firmware/OEM (a menudo ausentes o estáticas en escritorio), nunca el paquete del CPU.
- **SMART de almacenamiento** consulta `IOCTL_STORAGE_PREDICT_FAILURE` y `StorageDeviceTemperatureProperty` de forma independiente; controladores sin soporte reportan `AccessDenied` o `HardwareNotSupported`.
- **Contadores de tasa** (% de uso de CPU o GPU Engine) devuelven `ReadingStatus::Unavailable` en el primer muestreo previo al delta.

## Arquitectura y Documentación

- [Índice de Documentación](docs/README.md)
- [Nota del Creador (Programador en solitario + IA)](docs/NOTE_FROM_CREATOR.md)
- [Modos de Ciclo de Vida (`Inactive` / `Waiting` / `Active`)](docs/LIFECYCLE_AND_MODES.md)
- [Changelog](CHANGELOG.md)
- [Soporte Linux y Distribuciones](docs/LINUX_SUPPORT.md)
- [Resumen de Arquitectura](docs/ARCHITECTURE.md)
- [Matriz de Análisis API Fase 1](docs/PHASE1_API_ANALYSIS.md)
- [Auditoría Técnica Final Fase 1](docs/PHASE1_FINAL_AUDIT.md)
- [Investigación de Compatibilidad Fase 2](docs/PHASE2_COMPATIBILITY.md)
- [Notas de Implementación Fase 2](docs/PHASE2_IMPLEMENTATION.md)
- [Benchmark y Comparación (CHL vs CHL-BETA vs LHM)](docs/BENCHMARK_AND_COMPARISON.md)
- [Benchmark (`v0.4.0-beta.6` vs `v0.4.0-beta.1`)](docs/BENCHMARK_BETA6_VS_BETA1.md)

## Hoja de Ruta

1. **Fase 1 (`v0.1.0`, Cerrada)**: APIs nativas documentadas de Windows 10/11 en user-mode.
2. **Fase 2 (`v0.2.0`, Cerrada)**: Telemetría de solo lectura vía DLLs ya instaladas de AMD (ADL2/ADLX) y NVIDIA (NVML).
3. **Fase 3 (`v0.3.0` / `v0.3.1`, Cerrada)**: Motor de rendimiento (`DataFreshness`, `MonitorMetrics`, `p50`/`p95`/`p99`), `NetworkSnapshot`, NVMe Health Log + IOPS/latencia/cola de disco, `HardwareAlert`s con evidencia, desglose RAMMap de kernel, batería y `RingBuffer`/`MetricHistory`.
4. **Fase 4 (`stable` v0.4.0, Cerrada)**: Providers nativos para Linux, optimizaciones `GetIfEntry2` + ADL2/GPU PDH, exportación de historial, SemVer `#[non_exhaustive]` y CI multiplataforma (`windows-latest` + `ubuntu-latest`), publicado en crates.io.
5. **Fase 5 (`stable` v0.5.0 / v0.5.1, Cerrada)**: Modos `MonitorState::{Inactive, Waiting, Active}`, `QuickSummary`, atajos de 1 línea, exportación `to_prometheus()` sin dependencias, `prelude`, estado honesto (`is_ok()`, `is_degraded()`, `providers_ok()`, `has_sensor_errors()`, `ReadingStatus::is_error()`, memoria en `Option`), `ReadingStatus::IoFault` tipado, `AlertThresholds::validate()`, persistencia de circuit breaker, `EmptyWorkingSet` desacoplado de `MonitorState`, aislamiento de init CPU/GPU en Windows, `try_with_providers()`, hardening de PawnIO, `Arc<HardwareSnapshot>`, `SharedMonitor`, `CategoryCacheTtls`, `read_selected`, PDH diferido + `trim_memory()` + `low_memory_profile()`, `Exact2`, specs extendidas de GPU, `docs.rs` Windows+Linux, `README.es.md`, carpeta `docs/` organizada y ejemplos `dump_hardware` + `endurance_stress`.
6. **Fase 6 (`stable` v0.6.0, Actual)**: `SharedMonitor::latest_snapshot()` no bloqueante con orden estricto `inner` → `latest_snapshot`, double-checked locking, guarda exacta de `cache_misses` para polls parciales (`smart_defaults()` / `BreakerOpen`), `fast_path_hits` integrado en `metrics()`, higiene de `PollOutcome::BreakerOpen`, mapeo `InitializationFailed`, `#[non_exhaustive]` + `Default` en snapshots y `QuickSummary`, Linux `powercap` RAPL endurecido (multi-socket, guarda suspend, `AccessDenied`, `enabled` en raíz) + prioridad `hwmon`, y verificado en Linux vía GitHub Codespaces (`Ubuntu 24.04.5 LTS`, `6.8.0-1073-azure`).

## Licencia

Licencia dual `MIT OR Apache-2.0` ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).
