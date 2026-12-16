//! Endurance and durability stress test for CHL:
//! 1. Millions of concurrent cached `SharedMonitor` reads across worker threads.
//! 2. Differentiated uncached reads across categories, `read_selected`, and process queries.
//! 3. Sustained fresh kernel/DXGI/PDH/ADL2 polling + repeated init/trim/drop leak detection.
//!
//! Run with: `cargo run --release --example endurance_stress`

use std::hint::black_box;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use chromatic_hardware::{
    DataFreshness, HardwareCategory, HardwareMonitor, MonitorConfig, SharedMonitor,
};

#[derive(Clone, Copy)]
struct ProcStats {
    ws_mib: f64,
    private_mib: f64,
    handles: Option<u32>,
}

#[cfg(windows)]
fn sample_proc_stats() -> ProcStats {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
    let cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle and `pmc` is valid writable memory.
    let mem_ok =
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut pmc).cast(), cb) }.is_ok();

    let mut handles = 0u32;
    // SAFETY: `GetCurrentProcess` returns a pseudo-handle and `handles` is a valid out-pointer.
    let h_ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) }.is_ok();

    const MIB: f64 = 1024.0 * 1024.0;
    ProcStats {
        ws_mib: if mem_ok {
            pmc.WorkingSetSize as f64 / MIB
        } else {
            0.0
        },
        private_mib: if mem_ok {
            pmc.PrivateUsage as f64 / MIB
        } else {
            0.0
        },
        handles: h_ok.then_some(handles),
    }
}

#[cfg(not(windows))]
fn sample_proc_stats() -> ProcStats {
    ProcStats {
        ws_mib: 0.0,
        private_mib: 0.0,
        handles: None,
    }
}

fn print_stats(tag: &str, s: ProcStats) {
    println!(
        "  {tag:<26} | WorkingSet: {:>6.2} MiB | Private: {:>6.2} MiB | Handles: {}",
        s.ws_mib,
        s.private_mib,
        s.handles
            .map_or_else(|| "N/A".to_owned(), |h| h.to_string())
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("=== CHL Endurance Stress Suite ===");
    print_stats("Process baseline", sample_proc_stats());

    // -------------------------------------------------------------------------
    // Phase 1: 4,000,000 concurrent cached reads via SharedMonitor (4 threads)
    // -------------------------------------------------------------------------
    println!("\n[Phase 1] 4,000,000 concurrent SharedMonitor reads (4 threads x 1,000,000)");
    let shared = Arc::new(SharedMonitor::with_config(
        MonitorConfig::new()
            .with_smart_cache_defaults()
            .with_min_refresh_interval(Some(Duration::from_millis(250)))
            .with_flatten_sensors(false),
    )?);
    let _ = shared.read_all()?;
    shared.trim_memory();
    let p1_start = sample_proc_stats();
    print_stats("Phase 1 start (trimmed)", p1_start);

    let t1 = Instant::now();
    let threads = 4usize;
    let per_thread = 1_000_000usize;
    let mut workers = Vec::with_capacity(threads);
    for _ in 0..threads {
        let m = Arc::clone(&shared);
        workers.push(thread::spawn(move || {
            let mut local_sum = 0u64;
            for _ in 0..per_thread {
                if let Ok(snap) = m.read_all() {
                    local_sum = local_sum.wrapping_add(snap.memory.total_physical_bytes & 0xFF);
                }
            }
            black_box(local_sum)
        }));
    }
    for w in workers {
        let _ = w.join().expect("worker thread panicked");
    }
    let elapsed1 = t1.elapsed().as_secs_f64();
    let total_reads = (threads * per_thread) as f64;
    let p1_end = sample_proc_stats();
    let m1 = shared.metrics();
    print_stats("Phase 1 end", p1_end);
    println!(
        "  Throughput: {:.2} M reads/sec ({:.3} s) | cache_hits={}, misses={}",
        (total_reads / 1_000_000.0) / elapsed1,
        elapsed1,
        m1.read_all.cache_hits,
        m1.read_all.cache_misses
    );
    drop(shared);

    // -------------------------------------------------------------------------
    // Phase 2: 1,000 Differentiated uncached reads (read_selected + category + processes)
    // -------------------------------------------------------------------------
    println!("\n[Phase 2] 1,000 differentiated uncached iterations (cache disabled)");
    let mut diff_mon = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(None),
    )?;
    let _ = diff_mon.read_all_shared()?;
    diff_mon.trim_memory();
    let p2_start = sample_proc_stats();
    print_stats("Phase 2 start (trimmed)", p2_start);

    let t2 = Instant::now();
    for i in 0..1_000usize {
        match i % 5 {
            0 => {
                let s =
                    diff_mon.read_selected(&[HardwareCategory::Cpu, HardwareCategory::Memory])?;
                assert_eq!(s.freshness, DataFreshness::Fresh);
                black_box(s.cpu.total_utilization_percent);
            }
            1 => {
                let s =
                    diff_mon.read_selected(&[HardwareCategory::Gpu, HardwareCategory::Network])?;
                assert_eq!(s.freshness, DataFreshness::Fresh);
                black_box(s.gpu.adapters.len());
            }
            2 => {
                let s = diff_mon.read_selected(&[
                    HardwareCategory::Storage,
                    HardwareCategory::System,
                    HardwareCategory::Thermal,
                ])?;
                assert_eq!(s.freshness, DataFreshness::Fresh);
                black_box(s.storage.physical_disks.len());
            }
            3 => {
                let _ = black_box(diff_mon.cpu());
                let _ = black_box(diff_mon.memory());
                let _ = black_box(diff_mon.network());
            }
            _ => {
                let _ = black_box(diff_mon.gpu());
                let _ = black_box(diff_mon.storage());
                let _ = black_box(diff_mon.top_processes_by_memory(5));
                let _ = black_box(diff_mon.top_gpu_processes(5));
            }
        }
    }
    let elapsed2 = t2.elapsed().as_secs_f64();
    let p2_end = sample_proc_stats();
    print_stats("Phase 2 end", p2_end);
    println!("  Completed 1,000 mixed uncached iterations in {elapsed2:.3} s");
    drop(diff_mon);

    // -------------------------------------------------------------------------
    // Phase 3: 3,000 full fresh kernel/driver polls + 10 init/trim/drop cycles
    // -------------------------------------------------------------------------
    println!("\n[Phase 3] 3,000 full uncached read_all_shared() + 10 init/trim/drop cycles");
    let mut fresh_mon = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(None),
    )?;
    let _ = fresh_mon.read_all_shared()?;
    fresh_mon.trim_memory();
    let p3_start = sample_proc_stats();
    print_stats("Phase 3 start (trimmed)", p3_start);

    let t3 = Instant::now();
    let mut first_half_ms = Vec::with_capacity(1_500);
    let mut second_half_ms = Vec::with_capacity(1_500);
    for i in 0..3_000usize {
        let it = Instant::now();
        let snap = fresh_mon.read_all_shared()?;
        let ms = it.elapsed().as_secs_f64() * 1000.0;
        if i < 1_500 {
            first_half_ms.push(ms);
        } else {
            second_half_ms.push(ms);
        }
        black_box(snap.sensors.len());
    }
    let elapsed3 = t3.elapsed().as_secs_f64();
    let p3_mid = sample_proc_stats();
    print_stats("Phase 3 after 3,000 fresh", p3_mid);
    drop(fresh_mon);

    for _ in 0..10 {
        let mut m = HardwareMonitor::with_config(MonitorConfig::low_memory_profile())?;
        let _ = black_box(m.read_all_shared()?);
        m.trim_memory();
        let _ = black_box(m.read_all_shared()?);
    }
    let p3_end = sample_proc_stats();
    print_stats("Phase 3 after 10 reinits", p3_end);

    first_half_ms.sort_by(f64::total_cmp);
    second_half_ms.sort_by(f64::total_cmp);
    let p50_1 = first_half_ms[first_half_ms.len() / 2];
    let p50_2 = second_half_ms[second_half_ms.len() / 2];
    let p99_1 = first_half_ms[(first_half_ms.len() * 99) / 100];
    let p99_2 = second_half_ms[(second_half_ms.len() * 99) / 100];
    println!(
        "  3,000 fresh polls in {elapsed3:.3} s | 1st-half p50/p99: {p50_1:.3}/{p99_1:.3} ms | 2nd-half p50/p99: {p50_2:.3}/{p99_2:.3} ms"
    );
    println!(
        "  Net deltas vs start: Private {:+.2} MiB | WorkingSet {:+.2} MiB | Handles {}",
        p3_end.private_mib - p1_start.private_mib,
        p3_end.ws_mib - p1_start.ws_mib,
        match (p1_start.handles, p3_end.handles) {
            (Some(a), Some(b)) => format!("{:+}", b as i64 - a as i64),
            _ => "N/A".to_owned(),
        }
    );

    Ok(())
}
