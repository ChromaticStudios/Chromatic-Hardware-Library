//! Safe runtime detection and version probe for AMD ADLX (`amdadlx64.dll`).

use core::ffi::{CStr, c_char};

use crate::providers::windows::vendor::loader::SafeDll;

type AdlxQueryFullVersionFn = unsafe extern "C" fn(full_version: *mut u64) -> i32;
type AdlxQueryVersionFn = unsafe extern "C" fn(version: *mut *const c_char) -> i32;

/// Metadata probed from an already-installed `amdadlx64.dll` in `System32`.
#[derive(Debug, Clone)]
pub(crate) struct AdlxRuntimeInfo {
    #[allow(dead_code)]
    pub full_version: Option<u64>,
    #[allow(dead_code)]
    pub version_string: Option<String>,
}

/// Probes `System32\amdadlx64.dll` without installing drivers or loading from CWD.
#[allow(dead_code)]
pub(crate) fn probe_adlx_runtime() -> Option<AdlxRuntimeInfo> {
    let dll = SafeDll::load_system32("amdadlx64.dll").ok()?;

    let full_version = dll.symbol(c"ADLXQueryFullVersion").and_then(|ptr| {
        // SAFETY: `ADLXQueryFullVersion` matches `extern "C" fn(*mut u64) -> i32`.
        let func: AdlxQueryFullVersionFn = unsafe { core::mem::transmute(ptr) };
        let mut ver = 0u64;
        // SAFETY: `ver` is an initialized writable `u64`.
        let res = unsafe { func(&mut ver) };
        (res == 0).then_some(ver)
    });

    let version_string = dll.symbol(c"ADLXQueryVersion").and_then(|ptr| {
        // SAFETY: `ADLXQueryVersion` matches `extern "C" fn(*mut *const c_char) -> i32`.
        let func: AdlxQueryVersionFn = unsafe { core::mem::transmute(ptr) };
        let mut ver_ptr: *const c_char = core::ptr::null();
        // SAFETY: `ver_ptr` is initialized to null and receives a static DLL string on `ADLX_OK` (`0`).
        let res = unsafe { func(&mut ver_ptr) };
        if res == 0 && !ver_ptr.is_null() {
            // SAFETY: Returned static C-string pointer is NUL-terminated for the lifetime of `dll`.
            let s = unsafe { CStr::from_ptr(ver_ptr) }
                .to_string_lossy()
                .trim()
                .to_owned();
            if s.is_empty() { None } else { Some(s) }
        } else {
            None
        }
    });

    Some(AdlxRuntimeInfo {
        full_version,
        version_string,
    })
}
