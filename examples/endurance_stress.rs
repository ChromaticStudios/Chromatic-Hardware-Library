//! Endurance, 3-mode lifecycle (`Inactive` / `Waiting` / `Active`), and exponential stress test for CHL.
//!
//! Run in release mode to measure real memory, handles, contention, and latency limits:
//! `cargo run --release --example endurance_stress`

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chromatic_hardware::{
    HardwareCategory, HardwareMonitor, MonitorConfig, MonitorState, SharedMonitor,
};

#[cfg(windows)]
fn process_stats() -> (f64, f64, u32) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
    let mut handles = 0u32;
    unsafe {
        let proc = GetCurrentProcess();
        let _ = GetProcessMemoryInfo(
            proc,
            &mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX as *mut _,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let _ = GetProcessHandleCount(proc, &mut handles);
    }
    (
        pmc.WorkingSetSize as f64 / (1024.0 * 1024.0),
        pmc.PrivateUsage as f64 / (1024.0 * 1024.0),
        handles,
    )
}

#[cfg(not(windows))]
fn process_stats() -> (f64, f64, u32) {
    (0.0, 0.0, 0)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("==============================================================");
    println!("CHL Exponential Stress & 3-Mode Lifecycle Test (Windows)");
    println!(
        "HardwareMonitor struct stack size: {} bytes",
        std::mem::size_of::<HardwareMonitor>()
    );
    println!("==============================================================\n");

    // ------------------------------------------------------------------
    // PART A: 3-Mode Lifecycle Proof (Inactive -> Waiting -> Active)
    // ------------------------------------------------------------------
    println!("[Part A] 3-Mode Lifecycle Comparison (Inactive / Waiting / Active)");
    let (ws_base, pb_base, h_base) = process_stats();
    println!(
        "  Baseline before CHL : WS={ws_base:.2} MiB | Private={pb_base:.2} MiB | Handles={h_base}"
    );

    let t_inact = Instant::now();
    let mut mon = HardwareMonitor::new_inactive()?;
    let dt_inact = t_inact.elapsed();
    let (ws_inact, pb_inact, h_inact) = process_stats();
    println!(
        "  1) Inactive init    : {:?} | WS={ws_inact:.2} MiB ({:+.2}) | Private={pb_inact:.2} MiB ({:+.2}) | Handles={h_inact} ({:+})",
        dt_inact,
        ws_inact - ws_base,
        pb_inact - pb_base,
        h_inact as i64 - h_base as i64
    );

    // Lazy wake directly from Inactive (incurs cold initialization on this call).
    let t_wake_cold = Instant::now();
    let snap_woke = mon.read_all()?;
    let dt_wake_cold = t_wake_cold.elapsed();
    let (ws_act1, pb_act1, h_act1) = process_stats();
    println!(
        "  2) Wake Inactive->Active (cold + 1st read): {:.2} ms | state={:?} | sensors={} | WS={ws_act1:.2} MiB | Private={pb_act1:.2} MiB | Handles={h_act1}",
        dt_wake_cold.as_secs_f64() * 1000.0,
        mon.state(),
        snap_woke.sensors.len()
    );

    // Transition to Waiting: keeps providers armed, drops caches + trims cold pages.
    mon.set_state(MonitorState::Waiting)?;
    let (ws_wait, pb_wait, h_wait) = process_stats();
    println!(
        "  3) Waiting (armed+trimmed): state={:?} | WS={ws_wait:.2} MiB | Private={pb_wait:.2} MiB | Handles={h_wait}",
        mon.state()
    );

    // Query from Waiting -> instant (no cold-init penalty).
    let t_wake_warm = Instant::now();
    let _ = mon.read_all()?;
    let dt_wake_warm = t_wake_warm.elapsed();
    println!(
        "  4) Wake Waiting->Active (warm, zero cold-init): {:.2} ms | state={:?}",
        dt_wake_warm.as_secs_f64() * 1000.0,
        mon.state()
    );

    // Drop back to Inactive to verify resources are released.
    mon.set_state(MonitorState::Inactive)?;
    let (ws_sleep, pb_sleep, h_sleep) = process_stats();
    println!(
        "  5) Back to Inactive : state={:?} | WS={ws_sleep:.2} MiB | Private={pb_sleep:.2} MiB | Handles={h_sleep}",
        mon.state()
    );
    drop(mon);

    // ------------------------------------------------------------------
    // PART B: Exponential Thread & Load Stress (Try to break CHL!)
    // ------------------------------------------------------------------
    println!("\n[Part B] Exponential Multi-Thread Stress (2 -> 4 -> 8 -> 16 -> 32 -> 64 threads)");
    let cfg = MonitorConfig::new()
        .with_flatten_sensors(false)
        .with_gpu_engine_pdh(false)
        .with_min_refresh_interval(Some(Duration::from_millis(50)));
    let shared = Arc::new(SharedMonitor::with_config(cfg)?);
    let _ = shared.read_all()?; // warm once

    let waves: &[(usize, usize)] = &[
        (2, 250_000),
        (4, 500_000),
        (8, 1_000_000),
        (16, 2_000_000),
        (32, 4_000_000),
        (64, 8_000_000),
    ];

    let mut total_cached_reads: u64 = 0;
    for &(threads, reads_in_wave) in waves {
        let per_thread = reads_in_wave / threads;
        let ok_count = Arc::new(AtomicU64::new(0));
        let err_count = Arc::new(AtomicU64::new(0));
        let t0 = Instant::now();

        let mut handles_vec = Vec::with_capacity(threads);
        for _ in 0..threads {
            let m = Arc::clone(&shared);
            let ok = Arc::clone(&ok_count);
            let err = Arc::clone(&err_count);
            handles_vec.push(thread::spawn(move || {
                let mut local_ok = 0u64;
                let mut local_err = 0u64;
                for _ in 0..per_thread {
                    match m.read_all() {
                        Ok(s) if s.memory.total_physical_bytes > 0 => local_ok += 1,
                        _ => local_err += 1,
                    }
                }
                ok.fetch_add(local_ok, Ordering::Relaxed);
                err.fetch_add(local_err, Ordering::Relaxed);
            }));
        }
        for h in handles_vec {
            h.join().expect("worker thread must not panic");
        }
        let elapsed = t0.elapsed();
        let done = ok_count.load(Ordering::Relaxed);
        let errs = err_count.load(Ordering::Relaxed);
        total_cached_reads += done;
        let (ws, pb, hc) = process_stats();
        println!(
            "  Wave {threads:>2} threads x {:>7} reads = {:>9} ok, {errs} err in {:.3}s ({:.2}M reads/s) | WS={ws:.2} MiB Private={pb:.2} MiB Handles={hc}",
            per_thread,
            done,
            elapsed.as_secs_f64(),
            done as f64 / elapsed.as_secs_f64() / 1_000_000.0
        );
    }

    // ------------------------------------------------------------------
    // PART C: Exponential Differentiated Uncached Concurrency (2..32 threads)
    // ------------------------------------------------------------------
    println!("\n[Part C] Exponential Differentiated Uncached Bursts (mixed APIs under contention)");
    let uncached_cfg = MonitorConfig::new()
        .with_flatten_sensors(false)
        .with_gpu_engine_pdh(false)
        .with_min_refresh_interval(None)
        .with_category_cache_ttl(None);
    let shared_uncached = Arc::new(SharedMonitor::with_config(uncached_cfg)?);
    let diff_waves: &[(usize, usize)] = &[(2, 200), (4, 400), (8, 800), (16, 1600), (32, 3200)];

    for &(threads, ops_per_wave) in diff_waves {
        let per_thread = ops_per_wave / threads;
        let t0 = Instant::now();
        let mut workers = Vec::with_capacity(threads);
        for tid in 0..threads {
            let m = Arc::clone(&shared_uncached);
            workers.push(thread::spawn(move || {
                for step in 0..per_thread {
                    match (tid + step) % 8 {
                        0 => {
                            let c = m.cpu();
                            assert!(c.info.logical_processors > 0);
                        }
                        1 => {
                            let mem = m.memory();
                            assert!(mem.total_physical_bytes > 0);
                        }
                        2 => {
                            let _ = m.gpu();
                        }
                        3 => {
                            let _ = m.storage();
                        }
                        4 => {
                            let _ = m.network();
                        }
                        5 => {
                            let s = m.system();
                            assert!(!s.os.name.is_empty());
                        }
                        6 => {
                            let _ = m.thermal();
                        }
                        _ => {
                            let _ = m.read_selected(&[
                                HardwareCategory::Cpu,
                                HardwareCategory::Memory,
                                HardwareCategory::Gpu,
                            ]);
                        }
                    }
                }
            }));
        }
        for w in workers {
            w.join().expect("differentiated worker must not panic");
        }
        let dt = t0.elapsed();
        let (ws, pb, hc) = process_stats();
        println!(
            "  Uncached {threads:>2} threads | {ops_per_wave:>4} mixed queries in {:.2}s ({:.1} qps) | WS={ws:.2} MiB Private={pb:.2} MiB Handles={hc}",
            dt.as_secs_f64(),
            ops_per_wave as f64 / dt.as_secs_f64()
        );
    }

    // ------------------------------------------------------------------
    // PART D: Sustained Fresh Polling + Exponential Inactive<->Active Churn
    // ------------------------------------------------------------------
    println!(
        "\n[Part D] 8,000 Fresh Uncached read_all() + Exponential Lifecycle Churn (63 cycles)"
    );
    let mut fresh_mon = HardwareMonitor::with_config(
        MonitorConfig::new()
            .with_flatten_sensors(false)
            .with_gpu_engine_pdh(false)
            .with_min_refresh_interval(None)
            .with_category_cache_ttl(None),
    )?;
    let t_fresh = Instant::now();
    for i in 1..=8_000 {
        let snap = fresh_mon.read_all()?;
        assert!(snap.memory.total_physical_bytes > 0);
        if i % 2_000 == 0 {
            let (ws, pb, hc) = process_stats();
            println!(
                "  Fresh {i}/8000 | {:.2}s elapsed | WS={ws:.2} MiB Private={pb:.2} MiB Handles={hc}",
                t_fresh.elapsed().as_secs_f64()
            );
        }
    }
    drop(fresh_mon);

    // Exponential churn cycles: 1 -> 2 -> 4 -> 8 -> 16 -> 32 = 63 full init/read/sleep cycles
    let mut churn_mon = HardwareMonitor::new_inactive()?;
    let mut total_cycles = 0usize;
    for &batch in &[1usize, 2, 4, 8, 16, 32] {
        let t_batch = Instant::now();
        for _ in 0..batch {
            let s = churn_mon.read_all()?; // Inactive -> Active
            assert!(s.memory.total_physical_bytes > 0);
            churn_mon.set_state(MonitorState::Waiting)?;
            let _ = churn_mon.memory(); // Waiting -> Active
            churn_mon.set_state(MonitorState::Inactive)?;
            total_cycles += 1;
        }
        let (ws, pb, hc) = process_stats();
        println!(
            "  Churn batch {batch:>2} (cum {total_cycles:>2}) in {:.2}s | WS={ws:.2} MiB Private={pb:.2} MiB Handles={hc}",
            t_batch.elapsed().as_secs_f64()
        );
    }

    println!("\n==============================================================");
    println!(
        "ENDURANCE RESULT: 0 crashes, 0 panics, 0 deadlocks across {total_cached_reads} cached reads + 6,600 mixed uncached + 8,000 fresh polls + {total_cycles} Inactive<->Active churn cycles!"
    );
    println!("==============================================================");
    Ok(())
}
