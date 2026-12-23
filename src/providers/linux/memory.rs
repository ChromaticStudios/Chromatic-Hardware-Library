//! Linux memory provider backed by `/proc/meminfo`.

use std::fs;

use crate::error::ChlError;
use crate::providers::MemoryProvider;
use crate::providers::linux::parsers::{
    parse_proc_file_nr, parse_proc_loadavg_threads, parse_proc_meminfo,
};
use crate::sensors::memory as mem_sensors;
use crate::types::{
    DataSource, HardwareCategory, MemorySnapshot, SensorReading, SensorUnit, SensorValue,
};

/// Native Linux physical, swap, cache, and slab memory provider.
pub struct LinuxMemoryProvider;

impl LinuxMemoryProvider {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Default for LinuxMemoryProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryProvider for LinuxMemoryProvider {
    fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
        let content =
            fs::read_to_string("/proc/meminfo").map_err(|e| ChlError::ProviderFailed {
                provider: "memory",
                message: format!("failed to read /proc/meminfo: {e}"),
            })?;
        let m = parse_proc_meminfo(&content);

        let total_physical_bytes = m.mem_total_bytes;
        if total_physical_bytes == 0 {
            return Err(ChlError::ProviderFailed {
                provider: "memory",
                message: "/proc/meminfo missing or zero MemTotal".to_owned(),
            });
        }
        let available_physical_bytes = m.mem_available_bytes.unwrap_or(m.mem_free_bytes);
        let used_physical_bytes = total_physical_bytes.saturating_sub(available_physical_bytes);
        let utilization_percent =
            ((used_physical_bytes as f64 / total_physical_bytes as f64) * 100.0).clamp(0.0, 100.0);

        let system_cache_bytes = Some(m.cached_bytes.saturating_add(m.buffers_bytes));
        let kernel_total_bytes = m.slab_bytes;
        let kernel_paged_bytes = m.s_reclaimable_bytes;
        let kernel_nonpaged_bytes = m.s_unreclaim_bytes;

        let mut sensors = vec![
            mem_sensors::bytes_reading(
                mem_sensors::ID_PHYSICAL_TOTAL,
                "Physical RAM Total",
                total_physical_bytes,
                DataSource::ProcFs,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PHYSICAL_AVAILABLE,
                "Physical RAM Available",
                available_physical_bytes,
                DataSource::ProcFs,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PHYSICAL_USED,
                "Physical RAM Used",
                used_physical_bytes,
                DataSource::ProcFs,
            ),
            SensorReading::ok(
                mem_sensors::ID_PHYSICAL_UTILIZATION,
                "Physical RAM Utilization",
                HardwareCategory::Memory,
                SensorValue::Float(utilization_percent),
                SensorUnit::Percent,
                DataSource::ProcFs,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PAGEFILE_TOTAL,
                "Swap Total",
                m.swap_total_bytes,
                DataSource::ProcFs,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PAGEFILE_AVAILABLE,
                "Swap Available",
                m.swap_free_bytes,
                DataSource::ProcFs,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_VIRTUAL_TOTAL,
                "Virtual Memory Total",
                total_physical_bytes.saturating_add(m.swap_total_bytes),
                DataSource::ProcFs,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_VIRTUAL_AVAILABLE,
                "Virtual Memory Available",
                available_physical_bytes.saturating_add(m.swap_free_bytes),
                DataSource::ProcFs,
            ),
        ];

        if let Some(c) = m.committed_as_bytes {
            sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_COMMIT_TOTAL,
                "System Commit Total",
                c,
                DataSource::ProcFs,
            ));
        }
        if let Some(lim) = m.commit_limit_bytes {
            sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_COMMIT_LIMIT,
                "System Commit Limit",
                lim,
                DataSource::ProcFs,
            ));
        }
        if let Some(kr) = kernel_paged_bytes {
            sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_KERNEL_PAGED,
                "Kernel Slab Reclaimable",
                kr,
                DataSource::ProcFs,
            ));
        }
        if let Some(ku) = kernel_nonpaged_bytes {
            sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_KERNEL_NONPAGED,
                "Kernel Slab Unreclaimable",
                ku,
                DataSource::ProcFs,
            ));
        }
        if let Some(kt) = kernel_total_bytes {
            sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_KERNEL_TOTAL,
                "Kernel Slab Total",
                kt,
                DataSource::ProcFs,
            ));
        }
        if let Some(sc) = system_cache_bytes {
            sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_SYSTEM_CACHE,
                "Page Cache + Buffers",
                sc,
                DataSource::ProcFs,
            ));
        }

        let handle_count = fs::read_to_string("/proc/sys/fs/file-nr")
            .ok()
            .and_then(|s| parse_proc_file_nr(&s));
        let thread_count = fs::read_to_string("/proc/loadavg")
            .ok()
            .and_then(|s| parse_proc_loadavg_threads(&s));

        Ok(MemorySnapshot {
            total_physical_bytes,
            available_physical_bytes,
            used_physical_bytes,
            utilization_percent,
            swap_total_bytes: Some(m.swap_total_bytes),
            swap_available_bytes: Some(m.swap_free_bytes),
            process_virtual_total_bytes: None,
            process_virtual_available_bytes: None,
            commit_total_bytes: m.committed_as_bytes,
            commit_limit_bytes: m.commit_limit_bytes,
            kernel_paged_bytes,
            kernel_nonpaged_bytes,
            kernel_total_bytes,
            system_cache_bytes,
            handle_count,
            thread_count,
            sensors,
        })
    }
}
