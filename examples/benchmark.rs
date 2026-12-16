//! Latency and memory footprint benchmark for CHL / CHL-BETA.

use std::hint::black_box;
use std::time::{Duration, Instant};

use chromatic_hardware::{DataFreshness, HardwareMonitor, MonitorConfig};

struct Stats {
    min_ms: f64,
    p50_ms: f64,
    avg_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    max_ms: f64,
}

fn bench<F: FnMut()>(warmup: usize, iters: usize, mut f: F) -> Stats {
    for _ in 0..warmup {
        f();
    }
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        f();
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    let sum: f64 = samples.iter().sum();
    let pct = |p: f64| -> f64 {
        let idx = ((samples.len() as f64) * p).ceil() as usize;
        samples[idx.saturating_sub(1).min(samples.len() - 1)]
    };
    Stats {
        min_ms: samples[0],
        p50_ms: pct(0.50),
        avg_ms: sum / samples.len() as f64,
        p95_ms: pct(0.95),
        p99_ms: pct(0.99),
        max_ms: *samples.last().unwrap(),
    }
}

fn print_stats(label: &str, s: &Stats) {
    println!(
        "{label:<22} | min: {:>6.3} | p50: {:>6.3} | avg: {:>6.3} | p95: {:>6.3} | p99: {:>6.3} | max: {:>6.3} ms",
        s.min_ms, s.p50_ms, s.avg_ms, s.p95_ms, s.p99_ms, s.max_ms
    );
}

#[cfg(windows)]
fn process_mem_mib(_monitor: &mut HardwareMonitor) -> (Option<f64>, Option<f64>) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
    let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle and `pmc` is valid out-memory.
    let ok =
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut pmc).cast(), cb) }.is_ok();
    if ok {
        const MIB: f64 = 1024.0 * 1024.0;
        (
            Some(pmc.WorkingSetSize as f64 / MIB),
            Some(pmc.PrivateUsage as f64 / MIB),
        )
    } else {
        (None, None)
    }
}

#[cfg(not(windows))]
fn process_mem_mib(monitor: &mut HardwareMonitor) -> (Option<f64>, Option<f64>) {
    let pid = std::process::id();
    let ws = monitor
        .processes()
        .ok()
        .and_then(|list| list.into_iter().find(|p| p.pid == pid))
        .and_then(|p| p.memory_bytes)
        .map(|b| b as f64 / (1024.0 * 1024.0));
    (ws, None)
}

#[cfg(windows)]
fn process_cpu_time_secs() -> Option<f64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: All `FILETIME` pointers point to initialized stack storage.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    let to_u64 = |ft: FILETIME| (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    let ticks = to_u64(kernel).saturating_add(to_u64(user));
    Some(ticks as f64 * 1e-7)
}

#[cfg(not(windows))]
fn process_cpu_time_secs() -> Option<f64> {
    None
}

fn current_rss_mib(monitor: &mut HardwareMonitor) -> Option<f64> {
    process_mem_mib(monitor).0
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let profile = if cfg!(feature = "experimental-pawnio") {
        "CHL-BETA (experimental-pawnio)"
    } else {
        "CHL (standard user-mode)"
    };
    println!("=== Benchmark Profile: {profile} ===");

    let t_init = Instant::now();
    let mut monitor = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(None),
    )?;
    let init_ms = t_init.elapsed().as_secs_f64() * 1000.0;
    println!("Cold HardwareMonitor::new(): {init_ms:.2} ms");
    if let Some(rss) = current_rss_mib(&mut monitor) {
        println!("Process Working Set (after init): {rss:.2} MiB");
    }

    // Prime rate counters
    let _ = monitor.read_all()?;
    std::thread::sleep(Duration::from_millis(200));

    let s_cpu = bench(5, 50, || {
        black_box(monitor.cpu());
    });
    let s_mem = bench(5, 100, || {
        black_box(monitor.memory());
    });
    let s_gpu = bench(5, 50, || {
        black_box(monitor.gpu());
    });
    let s_storage = bench(2, 20, || {
        black_box(monitor.storage());
    });
    let s_net = bench(5, 50, || {
        black_box(monitor.network());
    });
    let s_sys = bench(5, 100, || {
        black_box(monitor.system());
    });
    let s_therm = bench(5, 50, || {
        black_box(monitor.thermal());
    });
    let s_all = bench(2, 25, || {
        let _ = black_box(monitor.read_all());
    });

    println!();
    println!("=== FRESH READS (all caches disabled) ===");
    print_stats("monitor.cpu()", &s_cpu);
    print_stats("monitor.memory()", &s_mem);
    print_stats("monitor.gpu()", &s_gpu);
    print_stats("monitor.storage()", &s_storage);
    print_stats("monitor.network()", &s_net);
    print_stats("monitor.system()", &s_sys);
    print_stats("monitor.thermal()", &s_therm);
    print_stats("monitor.read_all()", &s_all);

    let m = monitor.metrics();
    println!(
        "\nInternal Metrics (read_all): calls={}, misses={}, hits={}, p95={:.3} ms",
        m.read_all.calls,
        m.read_all.cache_misses,
        m.read_all.cache_hits,
        m.read_all.p95_us().unwrap_or(0.0) / 1000.0
    );

    if let Some(rss) = current_rss_mib(&mut monitor) {
        println!("\nProcess Working Set (after benchmarks): {rss:.2} MiB");
    }

    println!();
    println!("=== CACHED READS (explicit cache hit measurement) ===");
    let mut cached_monitor = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(Some(Duration::from_secs(10)))
            .with_category_cache_ttl(Some(Duration::from_secs(10))),
    )?;
    let first = cached_monitor.read_all()?;
    assert_eq!(first.freshness, DataFreshness::Fresh);
    let second = cached_monitor.read_all()?;
    assert_eq!(second.freshness, DataFreshness::Cached);
    let s_cached = bench(2, 50, || {
        let _ = black_box(cached_monitor.read_all());
    });
    print_stats("read_all() (cached clone)", &s_cached);

    let s_arc = bench(2, 50, || {
        let _ = black_box(cached_monitor.read_all_shared());
    });
    print_stats("read_all_shared() (Arc hit)", &s_arc);

    let s_sel = bench(2, 30, || {
        let _ = black_box(monitor.read_selected(&[
            chromatic_hardware::HardwareCategory::Cpu,
            chromatic_hardware::HardwareCategory::Memory,
            chromatic_hardware::HardwareCategory::Gpu,
        ]));
    });
    print_stats("read_selected(Cpu+Mem+Gpu)", &s_sel);

    println!();
    println!("=== ULTRA-LEAN PROFILE (no flatten_sensors, no GPU engine PDH) ===");
    let mut lean_monitor = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(None)
            .with_flatten_sensors(false)
            .with_gpu_engine_pdh(false),
    )?;
    let _ = lean_monitor.read_all_shared()?;
    let s_lean = bench(2, 30, || {
        let _ = black_box(lean_monitor.read_all_shared());
    });
    print_stats("lean.read_all_shared()", &s_lean);
    let (lean_ws, lean_priv) = process_mem_mib(&mut lean_monitor);
    println!(
        "Lean Memory: WorkingSet={} MiB | PrivateBytes={} MiB",
        lean_ws.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}")),
        lean_priv.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}"))
    );

    println!();
    println!("=== SUSTAINED CPU% & MEMORY OVERHEAD ===");
    let logical_cpus = lean_monitor.cpu().info.logical_processors.max(1) as f64;
    for (label, hz, iters) in [
        ("10 Hz (smart cache)", 10u64, 10usize),
        ("60 Hz (Arc cache)", 60u64, 60usize),
    ] {
        let mut mon = HardwareMonitor::with_config(
            MonitorConfig::new()
                .with_smart_cache_defaults()
                .with_min_refresh_interval(Some(Duration::from_millis(95)))
                .with_flatten_sensors(false)
                .with_gpu_engine_pdh(false),
        )?;
        let _ = mon.read_all_shared()?;
        let t_start = Instant::now();
        let cpu0 = process_cpu_time_secs();
        let interval = Duration::from_millis(1000 / hz);
        for _ in 0..iters {
            let _ = black_box(mon.read_all_shared());
            std::thread::sleep(interval);
        }
        let wall_s = t_start.elapsed().as_secs_f64();
        let cpu_pct = cpu0
            .zip(process_cpu_time_secs())
            .map(|(c0, c1)| ((c1 - c0).max(0.0) / (wall_s * logical_cpus)) * 100.0);
        let (ws, priv_b) = process_mem_mib(&mut mon);
        println!(
            "{label:<22} | CPU: {:>6} | WorkingSet: {:>6} MiB | Private: {:>6} MiB",
            cpu_pct.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.3}%")),
            ws.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}")),
            priv_b.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}")),
        );
    }

    println!();
    println!("=== MEMORY FOOTPRINT & TRIM (30 live polls after trim_memory) ===");
    let (ws_before, priv_before) = process_mem_mib(&mut monitor);
    println!(
        "Default before trim    | WorkingSet: {} MiB | Private: {} MiB",
        ws_before.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}")),
        priv_before.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}"))
    );
    monitor.trim_memory();
    for _ in 0..30 {
        let _ = black_box(monitor.read_all_shared());
    }
    let (ws_after, priv_after) = process_mem_mib(&mut monitor);
    println!(
        "Default active (30x)   | WorkingSet: {} MiB | Private: {} MiB",
        ws_after.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}")),
        priv_after.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}"))
    );

    let t_low = Instant::now();
    let mut low_mem = HardwareMonitor::with_config(MonitorConfig::low_memory_profile())?;
    let low_init_ms = t_low.elapsed().as_secs_f64() * 1000.0;
    let _ = low_mem.read_all_shared()?;
    low_mem.trim_memory();
    for _ in 0..30 {
        let _ = black_box(low_mem.read_all_shared());
    }
    let (ws_low, priv_low) = process_mem_mib(&mut low_mem);
    println!(
        "Low-Mem Profile (30x)  | Cold Init: {:.2} ms | WorkingSet: {} MiB | Private: {} MiB",
        low_init_ms,
        ws_low.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}")),
        priv_low.map_or_else(|| "N/A".to_owned(), |v| format!("{v:.2}"))
    );

    Ok(())
}
