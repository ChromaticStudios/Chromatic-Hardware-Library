//! Latency and memory footprint benchmark for CHL / CHL-BETA.

use std::hint::black_box;
use std::time::{Duration, Instant};

use chromatic_hardware::{HardwareMonitor, MonitorConfig};

struct Stats {
    min_ms: f64,
    avg_ms: f64,
    p95_ms: f64,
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
    let p95_idx = ((samples.len() as f64) * 0.95).ceil() as usize;
    let p95 = samples[p95_idx.saturating_sub(1).min(samples.len() - 1)];
    Stats {
        min_ms: samples[0],
        avg_ms: sum / samples.len() as f64,
        p95_ms: p95,
        max_ms: *samples.last().unwrap(),
    }
}

fn print_stats(label: &str, s: &Stats) {
    println!(
        "{label:<22} | min: {:>7.3} ms | avg: {:>7.3} ms | p95: {:>7.3} ms | max: {:>7.3} ms",
        s.min_ms, s.avg_ms, s.p95_ms, s.max_ms
    );
}

fn current_rss_mib(monitor: &mut HardwareMonitor) -> Option<f64> {
    let pid = std::process::id();
    monitor
        .processes()
        .ok()?
        .into_iter()
        .find(|p| p.pid == pid)
        .and_then(|p| p.memory_bytes)
        .map(|b| b as f64 / (1024.0 * 1024.0))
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
    print_stats("monitor.cpu()", &s_cpu);
    print_stats("monitor.memory()", &s_mem);
    print_stats("monitor.gpu()", &s_gpu);
    print_stats("monitor.storage()", &s_storage);
    print_stats("monitor.system()", &s_sys);
    print_stats("monitor.thermal()", &s_therm);
    print_stats("monitor.read_all()", &s_all);

    if let Some(rss) = current_rss_mib(&mut monitor) {
        println!("\nProcess Working Set (after benchmarks): {rss:.2} MiB");
    }

    // Burst benchmark with 1 ms category micro-cache enabled
    let mut cached_monitor = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(Some(Duration::from_millis(1))),
    )?;
    let _ = cached_monitor.read_all()?;
    let s_cached = bench(2, 50, || {
        let _ = black_box(cached_monitor.read_all());
    });
    print_stats("read_all() (1ms cache)", &s_cached);

    Ok(())
}
