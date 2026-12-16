//! Latency and memory footprint benchmark for CHL v0.3.0 (fresh vs cached measurements).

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
    println!("=== CHL v0.3.0 (Windows native user-mode) Benchmark ===");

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

    println!("\n=== FRESH READS (all caches disabled) ===");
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
        "\nInternal Fresh Metrics (read_all): calls={}, misses={}, hits={}, p95={:.3} ms",
        m.read_all.calls,
        m.read_all.cache_misses,
        m.read_all.cache_hits,
        m.read_all.p95_us().unwrap_or(0.0) / 1000.0
    );

    if let Some(rss) = current_rss_mib(&mut monitor) {
        println!("Process Working Set (after fresh benchmarks): {rss:.2} MiB");
    }

    // Explicit cached-hit measurement with long TTLs
    let mut cached_snap_monitor = HardwareMonitor::with_config(
        MonitorConfig::new().with_min_refresh_interval(Some(Duration::from_secs(60))),
    )?;
    let _ = cached_snap_monitor.read_all()?;
    let cached_snap = cached_snap_monitor.read_all()?;
    assert_eq!(cached_snap.freshness, DataFreshness::Cached);
    let s_cached_all = bench(5, 200, || {
        let _ = black_box(cached_snap_monitor.read_all());
    });

    let mut cached_cat_monitor = HardwareMonitor::with_config(
        MonitorConfig::new().with_category_cache_ttl(Some(Duration::from_secs(10))),
    )?;
    let _ = cached_cat_monitor.memory();
    let _ = cached_cat_monitor.cpu();
    let s_cached_mem = bench(5, 200, || {
        black_box(cached_cat_monitor.memory());
    });
    let s_cached_cpu = bench(5, 200, || {
        black_box(cached_cat_monitor.cpu());
    });

    println!("\n=== CACHED READS (explicit cache hit measurement) ===");
    print_stats("read_all() [Cached]", &s_cached_all);
    print_stats("memory() [Cached]", &s_cached_mem);
    print_stats("cpu() [Cached]", &s_cached_cpu);
    println!(
        "Cache Hit Ratio — read_all: {:.2}%, memory: {:.2}%",
        cached_snap_monitor.metrics().read_all.hit_ratio() * 100.0,
        cached_cat_monitor.metrics().memory.hit_ratio() * 100.0,
    );

    Ok(())
}
