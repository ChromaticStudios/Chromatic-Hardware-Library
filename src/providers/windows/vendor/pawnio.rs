//! Experimental opt-in PawnIO MSR/SMN backend (`experimental-pawnio` feature only).
//!
//! Dynamically loads `C:\Program Files\PawnIO\PawnIOLib.dll` via `SafeDll::load_absolute`
//! and a signed vendor module (`IntelMSR.bin` for Intel or `AMDFamily17.bin` for AMD Ryzen)
//! to read CPU package temperature and RAPL package power. Never installs drivers or bundles kernel binaries.

use core::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::config::MonitorConfig;
use crate::providers::windows::vendor::loader::SafeDll;
use crate::types::ReadingStatus;

const E_ACCESSDENIED: i32 = 0x8007_0005u32 as i32;
const MSR_TEMPERATURE_TARGET: u64 = 0x1A2;
const IA32_THERM_STATUS: u64 = 0x19C;
const IA32_PACKAGE_THERM_STATUS: u64 = 0x1B1;
const MSR_RAPL_POWER_UNIT: u64 = 0x606;
const MSR_PKG_ENERGY_STATUS: u64 = 0x611;

const AMD_MSR_PWR_UNIT: u64 = 0xC001_0299;
const AMD_MSR_PKG_ENERGY_STAT: u64 = 0xC001_029B;
const AMD_SMN_THM_TCON_CUR_TMP: u64 = 0x0005_9800;

type PawnIoHandle = *mut c_void;
type PawnIoVersionFn = unsafe extern "system" fn(version: *mut u32) -> i32;
type PawnIoOpenFn = unsafe extern "system" fn(handle: *mut PawnIoHandle) -> i32;
type PawnIoLoadFn =
    unsafe extern "system" fn(handle: PawnIoHandle, blob: *const u8, size: usize) -> i32;
type PawnIoExecuteFn = unsafe extern "system" fn(
    handle: PawnIoHandle,
    name: *const c_char,
    in_buf: *const u64,
    in_size: usize,
    out_buf: *mut u64,
    out_size: usize,
    return_size: *mut usize,
) -> i32;
type PawnIoCloseFn = unsafe extern "system" fn(handle: PawnIoHandle) -> i32;

/// Read-only CPU package telemetry captured via PawnIO (`IntelMSR` or `AMDFamily17`).
#[derive(Debug, Clone)]
pub(crate) struct PawnIoCpuReading {
    pub package_temp_celsius: Option<f64>,
    pub package_temp_status: ReadingStatus,
    pub package_power_watts: Option<f64>,
    pub package_power_status: ReadingStatus,
}

struct RawPawnIoSession {
    _dll: SafeDll,
    handle: PawnIoHandle,
    execute_fn: PawnIoExecuteFn,
    close_fn: PawnIoCloseFn,
    #[allow(dead_code)]
    version: Option<u32>,
}

// SAFETY: `PawnIoHandle` is owned exclusively by `RawPawnIoSession` and used only via `&mut self`.
unsafe impl Send for RawPawnIoSession {}

impl RawPawnIoSession {
    fn open_with_blob(blob_path: PathBuf) -> Result<Self, ReadingStatus> {
        let dll_path = default_pawnio_dll_path();
        let dll = SafeDll::load_absolute(&dll_path).map_err(|_| ReadingStatus::Unavailable)?;

        let Some(open_ptr) = dll.symbol(c"pawnio_open") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing pawnio_open".to_owned(),
            ));
        };
        let Some(load_ptr) = dll.symbol(c"pawnio_load") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing pawnio_load".to_owned(),
            ));
        };
        let Some(exec_ptr) = dll.symbol(c"pawnio_execute") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing pawnio_execute".to_owned(),
            ));
        };
        let Some(close_ptr) = dll.symbol(c"pawnio_close") else {
            return Err(ReadingStatus::InitializationFailed(
                "missing pawnio_close".to_owned(),
            ));
        };

        // SAFETY: Symbol pointers match `PawnIOLib.h` `STDAPICALLTYPE` (`extern "system"`) ABI.
        let open_fn: PawnIoOpenFn = unsafe { core::mem::transmute(open_ptr) };
        let load_fn: PawnIoLoadFn = unsafe { core::mem::transmute(load_ptr) };
        let execute_fn: PawnIoExecuteFn = unsafe { core::mem::transmute(exec_ptr) };
        let close_fn: PawnIoCloseFn = unsafe { core::mem::transmute(close_ptr) };

        let version = dll.symbol(c"pawnio_version").and_then(|p| {
            // SAFETY: Matches `pawnio_version(PULONG)`.
            let f: PawnIoVersionFn = unsafe { core::mem::transmute(p) };
            let mut v = 0u32;
            (unsafe { f(&mut v) } >= 0).then_some(v)
        });

        let blob = std::fs::read(&blob_path).map_err(|_| ReadingStatus::Unavailable)?;
        if blob.is_empty() {
            return Err(ReadingStatus::InitializationFailed(
                "empty PawnIO module blob".to_owned(),
            ));
        }

        let mut handle: PawnIoHandle = core::ptr::null_mut();
        // SAFETY: `handle` is an initialized out-pointer.
        let open_hr = unsafe { open_fn(&mut handle) };
        if open_hr < 0 || handle.is_null() {
            return Err(map_hresult(open_hr, "pawnio_open"));
        }

        // SAFETY: `handle` is open and `blob` is a valid byte slice of length `blob.len()`.
        let load_hr = unsafe { load_fn(handle, blob.as_ptr(), blob.len()) };
        if load_hr < 0 {
            // SAFETY: Close handle before returning error.
            let _ = unsafe { close_fn(handle) };
            return Err(map_hresult(load_hr, "pawnio_load"));
        }

        Ok(Self {
            _dll: dll,
            handle,
            execute_fn,
            close_fn,
            version,
        })
    }

    fn execute_u64(&self, fn_name: &CStr, in_arg: u64) -> Result<u64, ReadingStatus> {
        let input = [in_arg];
        let mut output = [0u64; 1];
        let mut returned = 0usize;

        // SAFETY: `self.handle` is an open PawnIO executor with a loaded signed module.
        let hr = unsafe {
            (self.execute_fn)(
                self.handle,
                fn_name.as_ptr(),
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut returned,
            )
        };
        if hr < 0 {
            return Err(map_hresult(hr, &fn_name.to_string_lossy()));
        }
        if returned == 0 {
            return Err(ReadingStatus::QueryFailed(format!(
                "PawnIO {} returned 0 elements",
                fn_name.to_string_lossy()
            )));
        }
        Ok(output[0])
    }
}

impl Drop for RawPawnIoSession {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` was created by `pawnio_open` and is closed once.
            let _ = unsafe { (self.close_fn)(self.handle) };
            self.handle = core::ptr::null_mut();
        }
    }
}

/// Manages an initialized PawnIO `IntelMSR` session.
pub(crate) struct PawnIoIntelMsr {
    raw: RawPawnIoSession,
    tj_max: Option<i32>,
    energy_unit_joules: Option<f64>,
    prev_energy: Option<(u32, Instant)>,
}

impl PawnIoIntelMsr {
    /// Opens `C:\Program Files\PawnIO\PawnIOLib.dll` and loads `IntelMSR.bin` if present.
    pub(crate) fn open(module_path: Option<&Path>) -> Result<Self, ReadingStatus> {
        let blob_path =
            resolve_module_blob(module_path, "CHL_PAWNIO_INTEL_MSR_MODULE", "IntelMSR.bin")
                .ok_or(ReadingStatus::Unavailable)?;
        let raw = RawPawnIoSession::open_with_blob(blob_path)?;

        let mut session = Self {
            raw,
            tj_max: None,
            energy_unit_joules: None,
            prev_energy: None,
        };

        if let Ok(target) = session.read_msr(MSR_TEMPERATURE_TARGET) {
            session.tj_max = decode_intel_tjmax(target);
        }
        if let Ok(rapl_unit) = session.read_msr(MSR_RAPL_POWER_UNIT) {
            session.energy_unit_joules = decode_rapl_energy_unit(rapl_unit);
        }
        if let Ok(pkg_energy) = session.read_msr(MSR_PKG_ENERGY_STATUS) {
            session.prev_energy = Some((pkg_energy as u32, Instant::now()));
        }

        Ok(session)
    }

    fn read_msr(&self, msr: u64) -> Result<u64, ReadingStatus> {
        self.raw.execute_u64(c"ioctl_read_msr", msr)
    }

    pub(crate) fn read_package_temp_only(&self) -> Option<f64> {
        let tj = self.tj_max?;
        match self.read_msr(IA32_PACKAGE_THERM_STATUS) {
            Ok(raw) => {
                decode_intel_package_temp(tj, raw).or_else(|| self.read_core_temp_fallback(tj).0)
            }
            Err(_) => self.read_core_temp_fallback(tj).0,
        }
    }

    pub(crate) fn read_cpu(&mut self) -> PawnIoCpuReading {
        let (package_temp_celsius, package_temp_status) = match self.tj_max {
            Some(tj) => match self.read_msr(IA32_PACKAGE_THERM_STATUS) {
                Ok(raw) => match decode_intel_package_temp(tj, raw) {
                    Some(c) => (Some(c), ReadingStatus::Ok),
                    None => self.read_core_temp_fallback(tj),
                },
                Err(ReadingStatus::AccessDenied) => (None, ReadingStatus::AccessDenied),
                Err(_) => self.read_core_temp_fallback(tj),
            },
            None => (None, ReadingStatus::HardwareNotSupported),
        };

        let (package_power_watts, package_power_status) = match self.energy_unit_joules {
            Some(unit_j) => match self.read_msr(MSR_PKG_ENERGY_STATUS) {
                Ok(raw) => {
                    let now = Instant::now();
                    let cur = raw as u32;
                    let prev = self.prev_energy.replace((cur, now));
                    match prev {
                        Some((prev_val, prev_t)) => {
                            let dt = now.duration_since(prev_t).as_secs_f64();
                            match compute_rapl_watts(prev_val, cur, unit_j, dt) {
                                Some(w) => (Some(w), ReadingStatus::Ok),
                                None => (None, ReadingStatus::Unavailable),
                            }
                        }
                        None => (None, ReadingStatus::Unavailable),
                    }
                }
                Err(st) => (None, st),
            },
            None => (None, ReadingStatus::HardwareNotSupported),
        };

        PawnIoCpuReading {
            package_temp_celsius,
            package_temp_status,
            package_power_watts,
            package_power_status,
        }
    }

    fn read_core_temp_fallback(&self, tj: i32) -> (Option<f64>, ReadingStatus) {
        match self.read_msr(IA32_THERM_STATUS) {
            Ok(raw) => match decode_intel_core_temp(tj, raw) {
                Some(c) => (Some(c), ReadingStatus::Ok),
                None => (None, ReadingStatus::Unavailable),
            },
            Err(st) => (None, st),
        }
    }
}

/// Manages an initialized PawnIO `AMDFamily17` session for Ryzen (Zen+) CPUs.
pub(crate) struct PawnIoAmdFamily17 {
    raw: RawPawnIoSession,
    energy_unit_joules: Option<f64>,
    prev_energy: Option<(u32, Instant)>,
}

impl PawnIoAmdFamily17 {
    /// Opens `C:\Program Files\PawnIO\PawnIOLib.dll` and loads `AMDFamily17.bin` if present.
    pub(crate) fn open(module_path: Option<&Path>) -> Result<Self, ReadingStatus> {
        let blob_path =
            resolve_module_blob(module_path, "CHL_PAWNIO_AMD_MODULE", "AMDFamily17.bin")
                .ok_or(ReadingStatus::Unavailable)?;
        let raw = RawPawnIoSession::open_with_blob(blob_path)?;

        let mut session = Self {
            raw,
            energy_unit_joules: None,
            prev_energy: None,
        };

        if let Ok(pwr_unit) = session.raw.execute_u64(c"ioctl_read_msr", AMD_MSR_PWR_UNIT) {
            session.energy_unit_joules = decode_rapl_energy_unit(pwr_unit);
        }
        if let Ok(pkg_energy) = session
            .raw
            .execute_u64(c"ioctl_read_msr", AMD_MSR_PKG_ENERGY_STAT)
        {
            session.prev_energy = Some((pkg_energy as u32, Instant::now()));
        }

        Ok(session)
    }

    pub(crate) fn read_package_temp_only(&self) -> Option<f64> {
        self.raw
            .execute_u64(c"ioctl_read_smn", AMD_SMN_THM_TCON_CUR_TMP)
            .ok()
            .and_then(|raw| decode_amd_f17h_tctl_temp(raw as u32))
    }

    pub(crate) fn read_cpu(&mut self) -> PawnIoCpuReading {
        let (package_temp_celsius, package_temp_status) = match self
            .raw
            .execute_u64(c"ioctl_read_smn", AMD_SMN_THM_TCON_CUR_TMP)
        {
            Ok(raw) => match decode_amd_f17h_tctl_temp(raw as u32) {
                Some(c) => (Some(c), ReadingStatus::Ok),
                None => (None, ReadingStatus::Unavailable),
            },
            Err(st) => (None, st),
        };

        let (package_power_watts, package_power_status) = match self.energy_unit_joules {
            Some(unit_j) => match self
                .raw
                .execute_u64(c"ioctl_read_msr", AMD_MSR_PKG_ENERGY_STAT)
            {
                Ok(raw) => {
                    let now = Instant::now();
                    let cur = raw as u32;
                    let prev = self.prev_energy.replace((cur, now));
                    match prev {
                        Some((prev_val, prev_t)) => {
                            let dt = now.duration_since(prev_t).as_secs_f64();
                            match compute_rapl_watts(prev_val, cur, unit_j, dt) {
                                Some(w) => (Some(w), ReadingStatus::Ok),
                                None => (None, ReadingStatus::Unavailable),
                            }
                        }
                        None => (None, ReadingStatus::Unavailable),
                    }
                }
                Err(st) => (None, st),
            },
            None => (None, ReadingStatus::HardwareNotSupported),
        };

        PawnIoCpuReading {
            package_temp_celsius,
            package_temp_status,
            package_power_watts,
            package_power_status,
        }
    }
}

/// Unified vendor-dispatched PawnIO CPU telemetry session (`GenuineIntel` or `AuthenticAMD`).
pub(crate) enum PawnIoCpuSession {
    Intel(PawnIoIntelMsr),
    Amd(PawnIoAmdFamily17),
}

impl PawnIoCpuSession {
    /// Opens the matching signed PawnIO CPU module for the detected CPUID vendor.
    pub(crate) fn open(vendor: &str, config: &MonitorConfig) -> Result<Self, ReadingStatus> {
        match vendor {
            "GenuineIntel" => {
                PawnIoIntelMsr::open(config.pawnio_intel_msr_module.as_deref()).map(Self::Intel)
            }
            "AuthenticAMD" => {
                PawnIoAmdFamily17::open(config.pawnio_amd_module.as_deref()).map(Self::Amd)
            }
            _ => Err(ReadingStatus::Unsupported),
        }
    }

    pub(crate) fn read_cpu(&mut self) -> PawnIoCpuReading {
        match self {
            Self::Intel(s) => s.read_cpu(),
            Self::Amd(s) => s.read_cpu(),
        }
    }

    pub(crate) fn read_package_temp_only(&self) -> Option<f64> {
        match self {
            Self::Intel(s) => s.read_package_temp_only(),
            Self::Amd(s) => s.read_package_temp_only(),
        }
    }
}

fn default_pawnio_dll_path() -> PathBuf {
    let base = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    base.join("PawnIO").join("PawnIOLib.dll")
}

fn resolve_module_blob(explicit: Option<&Path>, env_var: &str, file_name: &str) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return p.is_file().then(|| p.to_path_buf());
    }
    if let Some(env_p) = std::env::var_os(env_var) {
        let pb = PathBuf::from(env_p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let base = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    let default_blob = base.join("PawnIO").join("modules").join(file_name);
    if default_blob.is_file() {
        return Some(default_blob);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let user_blob = PathBuf::from(local)
            .join("ChromaticHardware")
            .join("pawnio")
            .join(file_name);
        if user_blob.is_file() {
            return Some(user_blob);
        }
    }
    None
}

fn map_hresult(hr: i32, context: &str) -> ReadingStatus {
    if hr == E_ACCESSDENIED {
        ReadingStatus::AccessDenied
    } else {
        ReadingStatus::QueryFailed(format!("{context} HRESULT 0x{:08X}", hr as u32))
    }
}

/// Decodes AMD Family 17h+ `THM_TCON_CUR_TMP` (`SMN 0x00059800`) into Celsius (`Tctl`/`Tdie`).
pub(crate) fn decode_amd_f17h_tctl_temp(smn_reg: u32) -> Option<f64> {
    let raw = f64::from((smn_reg >> 21) & 0x7FF) * 0.125;
    let temp = if (smn_reg & (1 << 19)) != 0 {
        raw - 49.0
    } else {
        raw
    };
    if (-20.0..=125.0).contains(&temp) {
        Some((temp * 100.0).round() / 100.0)
    } else {
        None
    }
}

/// Decodes Intel `MSR_TEMPERATURE_TARGET` (0x1A2) bits `23:16` (`TjMax` in °C).
pub(crate) fn decode_intel_tjmax(msr_1a2: u64) -> Option<i32> {
    let tj = ((msr_1a2 >> 16) & 0xFF) as i32;
    (50..=125).contains(&tj).then_some(tj)
}

/// Decodes Intel `IA32_PACKAGE_THERM_STATUS` (0x1B1) temperature (`TjMax - readout`).
pub(crate) fn decode_intel_package_temp(tj_max: i32, msr_1b1: u64) -> Option<f64> {
    let valid = (msr_1b1 & (1 << 31)) != 0;
    if !valid {
        return None;
    }
    let readout = ((msr_1b1 >> 16) & 0x7F) as i32;
    let temp = tj_max - readout;
    (-20..=125).contains(&temp).then_some(f64::from(temp))
}

/// Decodes Intel `IA32_THERM_STATUS` (0x19C) core temperature (`TjMax - readout`).
pub(crate) fn decode_intel_core_temp(tj_max: i32, msr_19c: u64) -> Option<f64> {
    decode_intel_package_temp(tj_max, msr_19c)
}

/// Decodes RAPL `PWR_UNIT` bits `12:8` into energy unit (Joules per LSB) for Intel & AMD.
pub(crate) fn decode_rapl_energy_unit(msr_unit: u64) -> Option<f64> {
    let esu = ((msr_unit >> 8) & 0x1F) as i32;
    if esu > 30 {
        return None;
    }
    Some(0.5_f64.powi(esu))
}

/// Computes RAPL package power in Watts from two wrapping 32-bit `PKG_ENERGY_STATUS` reads.
pub(crate) fn compute_rapl_watts(
    prev_energy: u32,
    cur_energy: u32,
    energy_unit_joules: f64,
    elapsed_secs: f64,
) -> Option<f64> {
    if elapsed_secs <= 0.001 || !energy_unit_joules.is_finite() || energy_unit_joules <= 0.0 {
        return None;
    }
    let delta_ticks = cur_energy.wrapping_sub(prev_energy);
    let joules = f64::from(delta_ticks) * energy_unit_joules;
    let watts = joules / elapsed_secs;
    if (0.0..=2000.0).contains(&watts) {
        Some((watts * 100.0).round() / 100.0)
    } else {
        None
    }
}
