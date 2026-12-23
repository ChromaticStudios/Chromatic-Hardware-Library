//! Anonymized hardware diagnostic JSON dumper for GitHub bug reports and hardware bring-up.
//!
//! Run with: `cargo run --release --example dump_hardware`

use std::fmt::Write as _;
use std::thread;
use std::time::Duration;

use chromatic_hardware::{HardwareMonitor, ReadingStatus};

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_opt_str(val: Option<&str>) -> String {
    val.map_or_else(|| "null".to_owned(), json_escape)
}

fn json_opt_f64(val: Option<f64>) -> String {
    val.filter(|v| v.is_finite())
        .map_or_else(|| "null".to_owned(), |v| format!("{v:.2}"))
}

fn json_opt_u64(val: Option<u64>) -> String {
    val.map_or_else(|| "null".to_owned(), |v| v.to_string())
}

fn json_opt_u32(val: Option<u32>) -> String {
    val.map_or_else(|| "null".to_owned(), |v| v.to_string())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut monitor = HardwareMonitor::new()?;
    thread::sleep(Duration::from_millis(250));
    let snap = monitor.read_all()?;

    println!("{{");
    println!(
        "  \"chl_version\": {},",
        json_escape(env!("CARGO_PKG_VERSION"))
    );
    println!("  \"os\": {{");
    println!("    \"name\": {},", json_escape(&snap.system.os.name));
    println!(
        "    \"display_version\": {},",
        json_opt_str(snap.system.os.display_version.as_deref())
    );
    println!("    \"build\": {},", json_escape(&snap.system.os.build));
    println!(
        "    \"architecture\": {},",
        json_escape(&snap.system.os.architecture)
    );
    println!(
        "    \"uptime_seconds\": {}",
        json_opt_u64(snap.system.uptime_seconds)
    );
    println!("  }},");

    println!("  \"hardware\": {{");
    println!(
        "    \"system_manufacturer\": {},",
        json_opt_str(snap.system.hardware.system_manufacturer.as_deref())
    );
    println!(
        "    \"system_product\": {},",
        json_opt_str(snap.system.hardware.system_product.as_deref())
    );
    println!(
        "    \"baseboard_manufacturer\": {},",
        json_opt_str(snap.system.hardware.baseboard_manufacturer.as_deref())
    );
    println!(
        "    \"baseboard_product\": {},",
        json_opt_str(snap.system.hardware.baseboard_product.as_deref())
    );
    println!(
        "    \"bios_vendor\": {},",
        json_opt_str(snap.system.hardware.bios_vendor.as_deref())
    );
    println!(
        "    \"bios_version\": {},",
        json_opt_str(snap.system.hardware.bios_version.as_deref())
    );
    println!(
        "    \"has_battery\": {},",
        snap.system
            .battery
            .has_battery
            .map_or_else(|| "null".to_owned(), |b| b.to_string())
    );
    println!(
        "    \"ac_online\": {}",
        snap.system
            .battery
            .ac_online
            .map_or_else(|| "null".to_owned(), |b| b.to_string())
    );
    println!("  }},");

    println!("  \"cpu\": {{");
    println!("    \"name\": {},", json_escape(&snap.cpu.info.name));
    println!("    \"vendor\": {},", json_escape(&snap.cpu.info.vendor));
    println!("    \"physical_cores\": {},", snap.cpu.info.physical_cores);
    println!(
        "    \"logical_processors\": {},",
        snap.cpu.info.logical_processors
    );
    println!("    \"packages\": {},", snap.cpu.info.packages);
    println!(
        "    \"efficiency_classes\": {:?},",
        snap.cpu.info.efficiency_classes
    );
    println!(
        "    \"total_utilization_percent\": {},",
        json_opt_f64(snap.cpu.total_utilization_percent)
    );
    println!(
        "    \"current_frequency_mhz\": {},",
        json_opt_u32(snap.cpu.current_frequency_mhz)
    );
    println!(
        "    \"package_temperature_celsius\": {},",
        json_opt_f64(snap.cpu.package_temperature_celsius)
    );
    println!(
        "    \"package_power_watts\": {}",
        json_opt_f64(snap.cpu.package_power_watts)
    );
    println!("  }},");

    println!("  \"memory\": {{");
    println!(
        "    \"total_physical_bytes\": {},",
        snap.memory.total_physical_bytes
    );
    println!(
        "    \"available_physical_bytes\": {},",
        snap.memory.available_physical_bytes
    );
    println!(
        "    \"utilization_percent\": {:.2}",
        snap.memory.utilization_percent
    );
    println!("  }},");

    println!("  \"gpus\": [");
    for (i, gpu) in snap.gpu.adapters.iter().enumerate() {
        let comma = if i + 1 < snap.gpu.adapters.len() {
            ","
        } else {
            ""
        };
        println!("    {{");
        println!("      \"index\": {},", gpu.index);
        println!("      \"name\": {},", json_escape(&gpu.name));
        println!(
            "      \"vendor_id\": {},",
            json_opt_str(gpu.vendor_id.map(|v| format!("0x{v:04X}")).as_deref())
        );
        println!(
            "      \"device_id\": {},",
            json_opt_str(gpu.device_id.map(|v| format!("0x{v:04X}")).as_deref())
        );
        println!(
            "      \"subsys_id\": {},",
            json_opt_str(gpu.subsys_id.map(|v| format!("0x{v:08X}")).as_deref())
        );
        println!("      \"revision\": {},", json_opt_u32(gpu.revision));
        println!(
            "      \"vram_type\": {},",
            json_opt_str(gpu.vram_type.as_deref())
        );
        println!(
            "      \"vram_bandwidth_mbps\": {},",
            json_opt_u64(gpu.vram_bandwidth_mbps)
        );
        println!("      \"is_software\": {},", gpu.is_software);
        println!(
            "      \"dedicated_vram_total_bytes\": {},",
            json_opt_u64(gpu.dedicated_vram_total_bytes)
        );
        println!(
            "      \"dedicated_vram_used_bytes\": {},",
            json_opt_u64(gpu.dedicated_vram_used_bytes)
        );
        println!(
            "      \"utilization_percent\": {},",
            json_opt_f64(gpu.utilization_percent)
        );
        println!(
            "      \"temperature_celsius\": {},",
            json_opt_f64(gpu.temperature_celsius)
        );
        println!(
            "      \"fan_speed_rpm\": {},",
            json_opt_u32(gpu.fan_speed_rpm)
        );
        println!("      \"power_watts\": {}", json_opt_f64(gpu.power_watts));
        println!("    }}{comma}");
    }
    println!("  ],");

    println!("  \"storage_disks\": [");
    for (i, d) in snap.storage.physical_disks.iter().enumerate() {
        let comma = if i + 1 < snap.storage.physical_disks.len() {
            ","
        } else {
            ""
        };
        println!("    {{");
        println!("      \"index\": {},", d.index);
        println!("      \"model\": {},", json_escape(&d.model));
        println!(
            "      \"bus_type\": {},",
            json_escape(&d.bus_type.to_string())
        );
        println!(
            "      \"capacity_bytes\": {},",
            json_opt_u64(d.capacity_bytes)
        );
        println!(
            "      \"temperature_celsius\": {},",
            json_opt_f64(d.health.temperature_celsius)
        );
        println!(
            "      \"health_status\": {},",
            json_escape(&d.health.status.to_string())
        );
        println!(
            "      \"nvme_health_present\": {}",
            d.health.nvme_health.is_some()
        );
        println!("    }}{comma}");
    }
    println!("  ],");

    let non_ok: Vec<_> = snap
        .sensors
        .iter()
        .filter(|s| s.status != ReadingStatus::Ok)
        .collect();
    println!("  \"non_ok_sensors\": [");
    for (i, s) in non_ok.iter().enumerate() {
        let comma = if i + 1 < non_ok.len() { "," } else { "" };
        println!(
            "    {{\"id\": {}, \"category\": {}, \"source\": {}, \"status\": {}}}{comma}",
            json_escape(s.id.as_str()),
            json_escape(&s.category.to_string()),
            json_escape(&s.source.to_string()),
            json_escape(&s.status.to_string())
        );
    }
    println!("  ]");
    println!("}}");

    Ok(())
}
