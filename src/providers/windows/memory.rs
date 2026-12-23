//! Windows physical and virtual memory provider (`GlobalMemoryStatusEx` + `GetPerformanceInfo`).

use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::error::ChlError;
use crate::providers::MemoryProvider;
use crate::sensors::memory as mem_sensors;
use crate::types::{
    DataSource, HardwareCategory, MemorySnapshot, SensorReading, SensorUnit, SensorValue,
};

/// Queries Windows physical memory, pagefile, virtual address space, and commit limits.
pub struct WindowsMemoryProvider;

impl WindowsMemoryProvider {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsMemoryProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryProvider for WindowsMemoryProvider {
    fn read(&mut self) -> Result<MemorySnapshot, ChlError> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };

        // SAFETY: `status.dwLength` is initialized to the exact size of `MEMORYSTATUSEX`.
        unsafe { GlobalMemoryStatusEx(&mut status) }.map_err(|e| ChlError::ProviderFailed {
            provider: "memory",
            message: format!("GlobalMemoryStatusEx failed: {e}"),
        })?;

        let total_physical_bytes = status.ullTotalPhys;
        let available_physical_bytes = status.ullAvailPhys;
        let used_physical_bytes = total_physical_bytes.saturating_sub(available_physical_bytes);
        let utilization_percent = if total_physical_bytes > 0 {
            ((used_physical_bytes as f64 / total_physical_bytes as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            f64::from(status.dwMemoryLoad)
        };

        let mut perf = PERFORMANCE_INFORMATION {
            cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };
        // SAFETY: `perf.cb` is initialized to the exact size of `PERFORMANCE_INFORMATION`.
        let perf_ok =
            unsafe { GetPerformanceInfo(&mut perf, size_of::<PERFORMANCE_INFORMATION>() as u32) }
                .is_ok();

        let (
            commit_total_bytes,
            commit_limit_bytes,
            kernel_paged_bytes,
            kernel_nonpaged_bytes,
            kernel_total_bytes,
            system_cache_bytes,
            handle_count,
            thread_count,
        ) = if perf_ok {
            let page_size = perf.PageSize as u64;
            (
                Some((perf.CommitTotal as u64).saturating_mul(page_size)),
                Some((perf.CommitLimit as u64).saturating_mul(page_size)),
                Some((perf.KernelPaged as u64).saturating_mul(page_size)),
                Some((perf.KernelNonpaged as u64).saturating_mul(page_size)),
                Some((perf.KernelTotal as u64).saturating_mul(page_size)),
                Some((perf.SystemCache as u64).saturating_mul(page_size)),
                Some(perf.HandleCount),
                Some(perf.ThreadCount),
            )
        } else {
            (None, None, None, None, None, None, None, None)
        };

        let mut sensors = vec![
            mem_sensors::bytes_reading(
                mem_sensors::ID_PHYSICAL_TOTAL,
                "Physical RAM Total",
                total_physical_bytes,
                DataSource::Win32Api,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PHYSICAL_AVAILABLE,
                "Physical RAM Available",
                available_physical_bytes,
                DataSource::Win32Api,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PHYSICAL_USED,
                "Physical RAM Used",
                used_physical_bytes,
                DataSource::Win32Api,
            ),
            SensorReading::ok(
                mem_sensors::ID_PHYSICAL_UTILIZATION,
                "Physical RAM Utilization",
                HardwareCategory::Memory,
                SensorValue::Float(utilization_percent),
                SensorUnit::Percent,
                DataSource::Win32Api,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PAGEFILE_TOTAL,
                "Pagefile Total",
                status.ullTotalPageFile,
                DataSource::Win32Api,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_PAGEFILE_AVAILABLE,
                "Pagefile Available",
                status.ullAvailPageFile,
                DataSource::Win32Api,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_VIRTUAL_TOTAL,
                "Virtual Memory Total",
                status.ullTotalVirtual,
                DataSource::Win32Api,
            ),
            mem_sensors::bytes_reading(
                mem_sensors::ID_VIRTUAL_AVAILABLE,
                "Virtual Memory Available",
                status.ullAvailVirtual,
                DataSource::Win32Api,
            ),
        ];

        match commit_total_bytes {
            Some(v) => sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_COMMIT_TOTAL,
                "System Commit Total",
                v,
                DataSource::Win32Api,
            )),
            None => sensors.push(SensorReading::unavailable(
                mem_sensors::ID_COMMIT_TOTAL,
                "System Commit Total",
                HardwareCategory::Memory,
                SensorUnit::Bytes,
                DataSource::Win32Api,
            )),
        }

        match commit_limit_bytes {
            Some(v) => sensors.push(mem_sensors::bytes_reading(
                mem_sensors::ID_COMMIT_LIMIT,
                "System Commit Limit",
                v,
                DataSource::Win32Api,
            )),
            None => sensors.push(SensorReading::unavailable(
                mem_sensors::ID_COMMIT_LIMIT,
                "System Commit Limit",
                HardwareCategory::Memory,
                SensorUnit::Bytes,
                DataSource::Win32Api,
            )),
        }

        for (id, name, val_opt) in [
            (
                mem_sensors::ID_KERNEL_PAGED,
                "Kernel Paged Pool",
                kernel_paged_bytes,
            ),
            (
                mem_sensors::ID_KERNEL_NONPAGED,
                "Kernel Nonpaged Pool",
                kernel_nonpaged_bytes,
            ),
            (
                mem_sensors::ID_KERNEL_TOTAL,
                "Kernel Total Memory",
                kernel_total_bytes,
            ),
            (
                mem_sensors::ID_SYSTEM_CACHE,
                "System File Cache",
                system_cache_bytes,
            ),
        ] {
            match val_opt {
                Some(v) => sensors.push(mem_sensors::bytes_reading(
                    id,
                    name,
                    v,
                    DataSource::Win32Api,
                )),
                None => sensors.push(SensorReading::unavailable(
                    id,
                    name,
                    HardwareCategory::Memory,
                    SensorUnit::Bytes,
                    DataSource::Win32Api,
                )),
            }
        }

        Ok(MemorySnapshot {
            total_physical_bytes,
            available_physical_bytes,
            used_physical_bytes,
            utilization_percent,
            swap_total_bytes: None,
            swap_available_bytes: None,
            process_virtual_total_bytes: Some(status.ullTotalVirtual),
            process_virtual_available_bytes: Some(status.ullAvailVirtual),
            commit_total_bytes,
            commit_limit_bytes: commit_limit_bytes.or(Some(status.ullTotalPageFile)),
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
