//! Detailed Phase 1 hardware monitoring report.

use std::thread;
use std::time::Duration;

use chromatic_hardware::{HardwareMonitor, MonitorConfig, ReadingStatus};

const MIB: f64 = 1024.0 * 1024.0;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = MonitorConfig::new()
        .with_include_processes(false)
        .with_smart_probe(true)
        .with_thermal_probe(true);

    let mut monitor = HardwareMonitor::with_config(config)?;

    // Prime initial sample, wait 500 ms, then collect full delta snapshot.
    let _ = monitor.read_all()?;
    thread::sleep(Duration::from_millis(500));
    let snap = monitor.read_all()?;

    println!("=== SYSTEM (Freshness: {:?}) ===", snap.freshness);
    println!(
        "OS: {} {} (Build {}, {})",
        snap.system.os.name,
        snap.system.os.display_version.as_deref().unwrap_or("-"),
        snap.system.os.build,
        snap.system.os.architecture
    );
    println!("Hostname: {}", snap.system.os.hostname);
    println!(
        "Uptime: {}",
        snap.system
            .uptime_seconds
            .map_or_else(|| "Unavailable".to_owned(), |s| format!("{s} s"))
    );
    println!(
        "Board: {} / {} (BIOS: {} {})",
        snap.system
            .hardware
            .baseboard_manufacturer
            .as_deref()
            .unwrap_or("N/A"),
        snap.system
            .hardware
            .baseboard_product
            .as_deref()
            .unwrap_or("N/A"),
        snap.system.hardware.bios_vendor.as_deref().unwrap_or("N/A"),
        snap.system
            .hardware
            .bios_version
            .as_deref()
            .unwrap_or("N/A"),
    );

    println!("\n=== CPU ===");
    println!(
        "{} [{}] — {} physical cores, {} logical processors, {} package(s)",
        snap.cpu.info.name,
        snap.cpu.info.vendor,
        snap.cpu.info.physical_cores,
        snap.cpu.info.logical_processors,
        snap.cpu.info.packages
    );
    println!(
        "Total Utilization: {}",
        snap.cpu
            .total_utilization_percent
            .map_or_else(|| "Unavailable".to_owned(), |v| format!("{v:.1}%"))
    );
    println!(
        "Frequency: {} MHz (Max: {} MHz)",
        snap.cpu
            .current_frequency_mhz
            .map_or_else(|| "Unavailable".to_owned(), |v| v.to_string()),
        snap.cpu
            .max_frequency_mhz
            .map_or_else(|| "Unavailable".to_owned(), |v| v.to_string())
    );
    println!(
        "Package Temp / Power: {} / {}",
        snap.cpu
            .package_temperature_celsius
            .map_or_else(|| "Unavailable".to_owned(), |v| format!("{v:.1} °C")),
        snap.cpu
            .package_power_watts
            .map_or_else(|| "Unavailable".to_owned(), |v| format!("{v:.2} W")),
    );

    println!("\n=== MEMORY ===");
    println!(
        "Physical RAM: {:.2} GiB used / {:.2} GiB total ({:.1}%)",
        snap.memory.used_physical_bytes as f64 / GIB,
        snap.memory.total_physical_bytes as f64 / GIB,
        snap.memory.utilization_percent
    );
    println!(
        "Available RAM: {:.2} GiB",
        snap.memory.available_physical_bytes as f64 / GIB
    );
    println!(
        "Kernel Breakdown (RAMMap): Nonpaged {} | Paged {} | SystemCache {} | Handles: {:?} | Threads: {:?}",
        snap.memory.kernel_nonpaged_bytes.map_or_else(
            || "N/A".to_owned(),
            |b| format!("{:.1} MiB", b as f64 / MIB)
        ),
        snap.memory.kernel_paged_bytes.map_or_else(
            || "N/A".to_owned(),
            |b| format!("{:.1} MiB", b as f64 / MIB)
        ),
        snap.memory.system_cache_bytes.map_or_else(
            || "N/A".to_owned(),
            |b| format!("{:.1} MiB", b as f64 / MIB)
        ),
        snap.memory.handle_count,
        snap.memory.thread_count
    );
    if snap.system.battery.has_battery == Some(true) {
        println!(
            "Battery: {:?}% (AC: {:?}, State: {})",
            snap.system.battery.charge_percent,
            snap.system.battery.ac_online,
            snap.system.battery.charge_state
        );
    }

    println!("\n=== GPU ===");
    for gpu in &snap.gpu.adapters {
        println!(
            "GPU {}: {} (Vendor {}, Device {}, SubSys {}, Rev {})",
            gpu.index,
            gpu.name,
            gpu.vendor_id
                .map_or_else(|| "N/A".to_owned(), |v| format!("0x{v:04X}")),
            gpu.device_id
                .map_or_else(|| "N/A".to_owned(), |v| format!("0x{v:04X}")),
            gpu.subsys_id
                .map_or_else(|| "N/A".to_owned(), |v| format!("0x{v:08X}")),
            gpu.revision
                .map_or_else(|| "N/A".to_owned(), |v| format!("0x{v:02X}"))
        );
        if gpu.vram_type.is_some() || gpu.vram_bandwidth_mbps.is_some() {
            println!(
                "  VRAM Specs: {} | Bandwidth: {}",
                gpu.vram_type.as_deref().unwrap_or("Unknown"),
                gpu.vram_bandwidth_mbps
                    .map_or_else(|| "N/A".to_owned(), |bw| format!("{bw} MB/s"))
            );
        }
        println!(
            "  Utilization: {}",
            gpu.utilization_percent
                .map_or_else(|| "Unavailable".to_owned(), |v| format!("{v:.1}%"))
        );
        println!(
            "  Global Dedicated VRAM: {} / {}",
            gpu.dedicated_vram_used_bytes.map_or_else(
                || "Unavailable".to_owned(),
                |v| format!("{:.0} MiB", v as f64 / MIB)
            ),
            gpu.dedicated_vram_total_bytes.map_or_else(
                || "Unavailable".to_owned(),
                |v| format!("{:.0} MiB", v as f64 / MIB)
            )
        );
        println!(
            "  Global Shared Memory: {} / {}",
            gpu.shared_memory_used_bytes.map_or_else(
                || "Unavailable".to_owned(),
                |v| format!("{:.0} MiB", v as f64 / MIB)
            ),
            gpu.shared_memory_total_bytes.map_or_else(
                || "Unavailable".to_owned(),
                |v| format!("{:.0} MiB", v as f64 / MIB)
            )
        );
        println!(
            "  Current-Process VRAM/Shared: {} / {}",
            gpu.process_dedicated_vram_used_bytes.map_or_else(
                || "Unavailable".to_owned(),
                |v| format!("{:.0} MiB", v as f64 / MIB)
            ),
            gpu.process_shared_memory_used_bytes.map_or_else(
                || "Unavailable".to_owned(),
                |v| format!("{:.0} MiB", v as f64 / MIB)
            ),
        );
        println!(
            "  Temp: {} | Hotspot: {} | Mem Temp: {} | Fan: {} / {}",
            gpu.temperature_celsius
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v:.1} °C")),
            gpu.hotspot_temperature_celsius
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v:.1} °C")),
            gpu.memory_temperature_celsius
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v:.1} °C")),
            gpu.fan_speed_rpm
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v} RPM")),
            gpu.fan_speed_percent
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v:.0}%")),
        );
        println!(
            "  Clocks: Core {} / Mem {} | Power: {}",
            gpu.core_clock_mhz
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v} MHz")),
            gpu.memory_clock_mhz
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v} MHz")),
            gpu.power_watts
                .map_or_else(|| "N/A".to_owned(), |v| format!("{v:.1} W")),
        );
    }

    println!("\n=== STORAGE ===");
    for disk in &snap.storage.physical_disks {
        let r_mb = disk
            .read_bytes_per_sec
            .map_or_else(|| "-".to_owned(), |b| format!("{:.2} MB/s", b as f64 / MIB));
        let w_mb = disk
            .write_bytes_per_sec
            .map_or_else(|| "-".to_owned(), |b| format!("{:.2} MB/s", b as f64 / MIB));
        let iops = match (disk.read_iops, disk.write_iops) {
            (Some(r), Some(w)) => format!("R:{r:.0} W:{w:.0} IOPS"),
            _ => "-".to_owned(),
        };
        let lat = disk
            .avg_latency_ms
            .map_or_else(|| "-".to_owned(), |ms| format!("{ms:.2} ms"));
        println!(
            "Disk {}: {} [{}] — {} (R: {r_mb}, W: {w_mb}, {iops}, Lat: {lat}, Q: {:?}, PredictFailure: {:?} [{}], Temp: {:?} [{}])",
            disk.index,
            disk.model,
            disk.bus_type,
            disk.capacity_bytes.map_or_else(
                || "Unknown size".to_owned(),
                |b| format!("{:.1} GiB", b as f64 / GIB)
            ),
            disk.queue_length,
            disk.health.predict_failure,
            disk.health.predict_failure_status,
            disk.health.temperature_celsius,
            disk.health.temperature_status
        );
        if let Some(nvme) = &disk.health.nvme_health {
            println!(
                "  NVMe Health: Spare {}% (thresh {}%) | Wear {}% | MediaErrors {} | Warn 0x{:02X}",
                nvme.available_spare_percent,
                nvme.available_spare_threshold_percent,
                nvme.percentage_used,
                nvme.media_errors,
                nvme.critical_warning
            );
        }
    }
    for vol in &snap.storage.volumes {
        println!(
            "Volume {} ({}, {}): {:.1} GiB free / {:.1} GiB total ({:.1}% used)",
            vol.mount_point,
            vol.filesystem,
            vol.drive_type,
            vol.free_bytes as f64 / GIB,
            vol.total_bytes as f64 / GIB,
            vol.utilization_percent
        );
    }

    println!("\n=== NETWORK ===");
    for iface in &snap.network.interfaces {
        if !iface.is_up {
            continue;
        }
        let dl = iface.download_bytes_per_sec.map_or_else(
            || "-".to_owned(),
            |b| format!("{:.2} KB/s", b as f64 / 1024.0),
        );
        let ul = iface.upload_bytes_per_sec.map_or_else(
            || "-".to_owned(),
            |b| format!("{:.2} KB/s", b as f64 / 1024.0),
        );
        let link = iface.transmit_link_speed_bps.map_or_else(
            || "-".to_owned(),
            |b| format!("{:.0} Mbps", b as f64 / 1_000_000.0),
        );
        println!(
            "Net [{}, {}] {} ({}) — Link: {link} | DL: {dl} | UL: {ul} | Err: {}/{}",
            if iface.is_physical { "Phys" } else { "Virt" },
            iface.interface_type,
            iface.alias,
            iface.description,
            iface.in_errors,
            iface.out_errors
        );
    }

    println!("\n=== THERMAL ===");
    for sensor in &snap.thermal.sensors {
        println!("{} -> {:?} ({})", sensor.name, sensor.value, sensor.status);
    }

    println!("\n=== TOP 3 RAM & GPU VRAM CONSUMERS ===");
    if let Ok(top_ram) = monitor.top_processes_by_memory(3) {
        for p in top_ram {
            println!(
                "  RAM PID {:>6} ({}): {:.1} MiB",
                p.pid,
                p.name,
                p.memory_bytes.unwrap_or(0) as f64 / MIB
            );
        }
    }
    if let Ok(gpu_procs) = monitor.top_gpu_processes(3) {
        for g in gpu_procs {
            println!(
                "  GPU PID {:>6} ({}): {:.1} MiB VRAM",
                g.pid,
                g.adapter_id,
                g.dedicated_vram_bytes as f64 / MIB
            );
        }
    }

    if !snap.alerts.is_empty() {
        println!("\n=== HARDWARE ALERTS ===");
        for alert in &snap.alerts {
            println!(
                "[{:?} | {:?}] [{}] {}",
                alert.severity, alert.evidence, alert.source_id, alert.message
            );
        }
    }

    println!("\n=== EXPLICITLY UNSUPPORTED / UNAVAILABLE SENSORS ===");
    for sensor in &snap.sensors {
        if sensor.status != ReadingStatus::Ok {
            println!("[{}] {} -> {}", sensor.id, sensor.name, sensor.status);
        }
    }

    Ok(())
}
