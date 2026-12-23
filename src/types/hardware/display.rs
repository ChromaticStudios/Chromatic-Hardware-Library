//! Human-readable `Display` implementations for all CHL hardware snapshot types.
//!
//! Unavailable (`None`) values are omitted or shown explicitly rather than fabricating `0.0`,
//! so users can simply run `println!("{}", chromatic_hardware::cpu()?)` without inspecting
//! individual sensor IDs.

use std::fmt;

use super::{
    CpuSnapshot, GpuSnapshot, HardwareSnapshot, MemorySnapshot, NetworkSnapshot, QuickSummary,
    StorageSnapshot, SystemSnapshot, ThermalSnapshot,
};
use crate::types::sensor::SensorReading;

const BYTES_PER_GIB: f64 = 1_073_741_824.0;

fn fmt_gib(bytes: u64) -> f64 {
    bytes as f64 / BYTES_PER_GIB
}

fn fmt_sensor_group(
    f: &mut fmt::Formatter<'_>,
    title: &str,
    sensors: &[SensorReading],
) -> fmt::Result {
    let available: Vec<&SensorReading> = sensors.iter().filter(|s| s.value.is_some()).collect();
    if available.is_empty() {
        return Ok(());
    }
    writeln!(f, "  {title}:")?;
    for s in available {
        if let Some(val) = &s.value {
            writeln!(f, "    {}: {} {}", s.name, val, s.unit)?;
        }
    }
    Ok(())
}

impl fmt::Display for CpuSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = if self.info.name.is_empty() {
            "Unknown CPU"
        } else {
            self.info.name.as_str()
        };
        write!(f, "CPU: {name}")?;
        if !self.info.vendor.is_empty() {
            write!(f, " ({})", self.info.vendor)?;
        }
        writeln!(f)?;
        if self.info.topology_available {
            writeln!(
                f,
                "  Cores: {} physical / {} logical ({} package(s))",
                self.info.physical_cores, self.info.logical_processors, self.info.packages
            )?;
        }
        if let Some(util) = self.total_utilization_percent {
            writeln!(f, "  Usage: {util:.1}%")?;
        }
        match (self.current_frequency_mhz, self.max_frequency_mhz) {
            (Some(cur), Some(max)) => writeln!(f, "  Clock: {cur} MHz (max {max} MHz)")?,
            (Some(cur), None) => writeln!(f, "  Clock: {cur} MHz")?,
            (None, Some(max)) => writeln!(f, "  Max Clock: {max} MHz")?,
            (None, None) => {}
        }
        if let Some(temp) = self.package_temperature_celsius {
            writeln!(f, "  Package Temp: {temp:.1} °C")?;
        }
        if let Some(watts) = self.package_power_watts {
            writeln!(f, "  Package Power: {watts:.2} W")?;
        }
        if let Some(throttle) = self.thermal_throttle_count {
            writeln!(f, "  Thermal Throttle Count: {throttle}")?;
        }
        Ok(())
    }
}

impl fmt::Display for MemorySnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Memory:")?;
        if self.total_physical_bytes > 0 {
            writeln!(
                f,
                "  RAM: {:.2} / {:.2} GiB ({:.1}% used, {:.2} GiB available)",
                fmt_gib(self.used_physical_bytes),
                fmt_gib(self.total_physical_bytes),
                self.utilization_percent,
                fmt_gib(self.available_physical_bytes)
            )?;
        }
        if let (Some(total), Some(avail)) = (self.swap_total_bytes, self.swap_available_bytes) {
            let used = total.saturating_sub(avail);
            writeln!(
                f,
                "  Swap: {:.2} / {:.2} GiB used",
                fmt_gib(used),
                fmt_gib(total)
            )?;
        }
        if let (Some(total), Some(limit)) = (self.commit_total_bytes, self.commit_limit_bytes) {
            writeln!(
                f,
                "  Commit: {:.2} / {:.2} GiB",
                fmt_gib(total),
                fmt_gib(limit)
            )?;
        }
        if self.kernel_paged_bytes.is_some() || self.kernel_nonpaged_bytes.is_some() {
            write!(f, "  Kernel:")?;
            if let Some(p) = self.kernel_paged_bytes {
                write!(f, " paged {:.2} GiB", fmt_gib(p))?;
            }
            if let Some(np) = self.kernel_nonpaged_bytes {
                write!(f, " nonpaged {:.2} GiB", fmt_gib(np))?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}

impl fmt::Display for GpuSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.adapters.is_empty() {
            return writeln!(f, "GPU: none detected");
        }
        for gpu in &self.adapters {
            let kind = if gpu.is_software { " [software]" } else { "" };
            writeln!(f, "GPU {}: {}{kind}", gpu.index, gpu.name)?;
            match (
                gpu.dedicated_vram_used_bytes,
                gpu.dedicated_vram_total_bytes,
            ) {
                (Some(used), Some(total)) => writeln!(
                    f,
                    "  VRAM: {:.2} / {:.2} GiB",
                    fmt_gib(used),
                    fmt_gib(total)
                )?,
                (None, Some(total)) => writeln!(f, "  VRAM Total: {:.2} GiB", fmt_gib(total))?,
                (Some(used), None) => writeln!(f, "  VRAM Used: {:.2} GiB", fmt_gib(used))?,
                (None, None) => {}
            }
            if let Some(util) = gpu.utilization_percent {
                writeln!(f, "  Usage: {util:.1}%")?;
            }
            if let Some(temp) = gpu.temperature_celsius {
                writeln!(f, "  Temp: {temp:.1} °C")?;
            }
            if let Some(watts) = gpu.power_watts {
                writeln!(f, "  Power: {watts:.2} W")?;
            }
            if gpu.core_clock_mhz.is_some() || gpu.memory_clock_mhz.is_some() {
                write!(f, "  Clocks:")?;
                if let Some(c) = gpu.core_clock_mhz {
                    write!(f, " core {c} MHz")?;
                }
                if let Some(m) = gpu.memory_clock_mhz {
                    write!(f, " mem {m} MHz")?;
                }
                writeln!(f)?;
            }
            if gpu.fan_speed_rpm.is_some() || gpu.fan_speed_percent.is_some() {
                write!(f, "  Fan:")?;
                if let Some(rpm) = gpu.fan_speed_rpm {
                    write!(f, " {rpm} RPM")?;
                }
                if let Some(pct) = gpu.fan_speed_percent {
                    write!(f, " ({pct:.0}%)")?;
                }
                writeln!(f)?;
            }
            if !gpu.throttle_reasons.is_empty() {
                write!(f, "  Throttle: ")?;
                for (i, r) in gpu.throttle_reasons.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{r}")?;
                }
                writeln!(f)?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for StorageSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Storage:")?;
        for disk in &self.physical_disks {
            write!(
                f,
                "  Disk {}: {} ({})",
                disk.index, disk.model, disk.bus_type
            )?;
            if let Some(cap) = disk.capacity_bytes {
                write!(f, " — {:.1} GiB", fmt_gib(cap))?;
            }
            writeln!(f)?;
            if let Some(temp) = disk.health.temperature_celsius {
                writeln!(f, "    Temp: {temp:.1} °C")?;
            }
            if let Some(fail) = disk.health.predict_failure {
                writeln!(f, "    SMART Predict Failure: {fail}")?;
            }
            if let Some(nvme) = &disk.health.nvme_health {
                writeln!(
                    f,
                    "    NVMe Health: {}% used, {}% spare, {} media errors",
                    nvme.percentage_used, nvme.available_spare_percent, nvme.media_errors
                )?;
            }
            if disk.read_iops.is_some() || disk.write_iops.is_some() {
                writeln!(
                    f,
                    "    IOPS: read {:.0} / write {:.0}",
                    disk.read_iops.unwrap_or(0.0),
                    disk.write_iops.unwrap_or(0.0)
                )?;
            }
            if let Some(lat) = disk.avg_latency_ms {
                writeln!(f, "    Avg Latency: {lat:.2} ms")?;
            }
            if let Some(q) = disk.queue_length {
                writeln!(f, "    Queue Length: {q:.2}")?;
            }
        }
        for vol in &self.volumes {
            writeln!(
                f,
                "  Volume {} ({}): {:.1} / {:.1} GiB ({:.1}% used)",
                vol.mount_point,
                vol.drive_type,
                fmt_gib(vol.used_bytes),
                fmt_gib(vol.total_bytes),
                vol.utilization_percent
            )?;
        }
        Ok(())
    }
}

impl fmt::Display for NetworkSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Network:")?;
        if self.total_download_bytes_per_sec.is_some() || self.total_upload_bytes_per_sec.is_some()
        {
            write!(f, "  Total:")?;
            if let Some(rx) = self.total_download_bytes_per_sec {
                write!(f, " down {rx} B/s")?;
            }
            if let Some(tx) = self.total_upload_bytes_per_sec {
                write!(f, " up {tx} B/s")?;
            }
            writeln!(f)?;
        }
        for nic in &self.interfaces {
            let state = if nic.is_up { "up" } else { "down" };
            write!(f, "  {} ({}, {state})", nic.alias, nic.interface_type)?;
            if let Some(rx) = nic.download_bytes_per_sec {
                write!(f, " rx={rx} B/s")?;
            }
            if let Some(tx) = nic.upload_bytes_per_sec {
                write!(f, " tx={tx} B/s")?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}

impl fmt::Display for SystemSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "System:")?;
        if !self.os.name.is_empty() {
            write!(f, "  OS: {}", self.os.name)?;
            if let Some(ver) = &self.os.display_version {
                write!(f, " {ver}")?;
            }
            if !self.os.build.is_empty() {
                write!(f, " (build {})", self.os.build)?;
            }
            if !self.os.architecture.is_empty() {
                write!(f, " [{}]", self.os.architecture)?;
            }
            writeln!(f)?;
        }
        if !self.os.hostname.is_empty() {
            writeln!(f, "  Host: {}", self.os.hostname)?;
        }
        if let Some(up) = self.uptime_seconds {
            writeln!(f, "  Uptime: {up} s")?;
        }
        if self.hardware.baseboard_manufacturer.is_some()
            || self.hardware.baseboard_product.is_some()
        {
            let mfr = self
                .hardware
                .baseboard_manufacturer
                .as_deref()
                .unwrap_or("");
            let prod = self.hardware.baseboard_product.as_deref().unwrap_or("");
            writeln!(f, "  Board: {} {}", mfr, prod)?;
        }
        if self.hardware.bios_vendor.is_some() || self.hardware.bios_version.is_some() {
            let vendor = self.hardware.bios_vendor.as_deref().unwrap_or("");
            let ver = self.hardware.bios_version.as_deref().unwrap_or("");
            writeln!(f, "  BIOS: {} {}", vendor, ver)?;
        }
        for dimm in &self.hardware.memory_modules {
            let loc = dimm.locator.as_deref().unwrap_or("DIMM");
            write!(f, "  RAM Module [{loc}]: {}", dimm.memory_type)?;
            if let Some(sz) = dimm.size_bytes {
                write!(f, " {:.1} GiB", fmt_gib(sz))?;
            }
            if let Some(spd) = dimm.speed_mts {
                write!(f, " @ {spd} MT/s")?;
            }
            if let Some(mfr) = &dimm.manufacturer {
                write!(f, " ({mfr})")?;
            }
            writeln!(f)?;
        }
        for psu in &self.hardware.power_supplies {
            write!(
                f,
                "  PSU: {}",
                psu.name
                    .as_deref()
                    .or(psu.model_part_number.as_deref())
                    .unwrap_or("Power Supply")
            )?;
            if let Some(w) = psu.max_power_watts {
                write!(f, " ({w} W)")?;
            }
            if let Some(mfr) = &psu.manufacturer {
                write!(f, " [{mfr}]")?;
            }
            writeln!(f)?;
        }
        for cool in &self.hardware.cooling_devices {
            write!(f, "  Cooling: {}", cool.device_type)?;
            if let Some(desc) = &cool.description {
                write!(f, " ({desc})")?;
            }
            if let Some(rpm) = cool.nominal_rpm {
                write!(f, " @ {rpm} RPM")?;
            }
            writeln!(f)?;
        }
        if self.battery.has_battery == Some(true) {
            write!(f, "  Battery: {}", self.battery.charge_state)?;
            if let Some(pct) = self.battery.charge_percent {
                write!(f, " {pct}%")?;
            }
            if let Some(w) = self.battery.power_watts {
                write!(f, " {w:.2} W")?;
            }
            if let Some(v) = self.battery.voltage_volts {
                write!(f, " {v:.2} V")?;
            }
            if let Some(h) = self.battery.health_percent {
                write!(f, " (health {h:.1}%)")?;
            }
            if let Some(c) = self.battery.cycle_count {
                write!(f, " [{c} cycles]")?;
            }
            writeln!(f)?;
        }
        if let Some(cg) = &self.container_limits {
            write!(f, "  Container Limits:")?;
            if let Some(lim) = cg.memory_limit_bytes {
                write!(f, " mem_limit {:.2} GiB", fmt_gib(lim))?;
            }
            if let Some(cur) = cg.memory_current_bytes {
                write!(f, " mem_cur {:.2} GiB", fmt_gib(cur))?;
            }
            if let Some(q) = cg.cpu_quota_cores {
                write!(f, " cpu_quota {q:.2} cores")?;
            }
            writeln!(f)?;
        }
        if let Some(pc) = self.process_count {
            writeln!(f, "  Processes: {pc}")?;
        }
        Ok(())
    }
}

impl fmt::Display for ThermalSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Thermal:")?;
        let any = self.sensors.iter().any(|s| s.value.is_some())
            || self.fans.iter().any(|s| s.value.is_some())
            || self.voltages.iter().any(|s| s.value.is_some())
            || self.power_sensors.iter().any(|s| s.value.is_some());
        if !any {
            return writeln!(f, "  (no active thermal, fan, voltage, or power readings)");
        }
        fmt_sensor_group(f, "Temperatures", &self.sensors)?;
        fmt_sensor_group(f, "Fans", &self.fans)?;
        fmt_sensor_group(f, "Voltages", &self.voltages)?;
        fmt_sensor_group(f, "Power Sensors", &self.power_sensors)?;
        Ok(())
    }
}

impl fmt::Display for QuickSummary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Vec::new();
        if let Some(v) = self.cpu_usage_percent {
            parts.push(format!("CPU {v:.1}%"));
        }
        if let Some(v) = self.cpu_temp_celsius {
            parts.push(format!("CPU {v:.1}°C"));
        }
        if let Some(v) = self.cpu_power_watts {
            parts.push(format!("CPU {v:.1}W"));
        }
        if let Some(v) = self.memory_usage_percent {
            parts.push(format!("RAM {v:.1}%"));
        }
        if let Some(v) = self.gpu_usage_percent {
            parts.push(format!("GPU {v:.1}%"));
        }
        if let Some(v) = self.gpu_temp_celsius {
            parts.push(format!("GPU {v:.1}°C"));
        }
        if let Some(v) = self.gpu_power_watts {
            parts.push(format!("GPU {v:.1}W"));
        }
        if let Some(v) = self.measured_power_watts {
            parts.push(format!("Total {v:.1}W"));
        }
        if parts.is_empty() {
            f.write_str("QuickSummary (no readings available)")
        } else {
            f.write_str(&parts.join(" | "))
        }
    }
}

impl fmt::Display for HardwareSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}{}{}{}{}{}",
            self.cpu, self.memory, self.gpu, self.storage, self.network, self.system, self.thermal
        )?;
        if !self.alerts.is_empty() {
            writeln!(f, "Alerts ({}):", self.alerts.len())?;
            for alert in &self.alerts {
                writeln!(
                    f,
                    "  [{:?}/{:?}] {}: {}",
                    alert.severity, alert.evidence, alert.source_id, alert.message
                )?;
            }
        }
        Ok(())
    }
}
