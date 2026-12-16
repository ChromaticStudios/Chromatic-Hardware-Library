//! Safe RAII Windows DLL loader restricted to System32 or verified absolute vendor paths.

use std::ffi::CStr;
use std::path::Path;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR};

/// Owns a dynamically loaded `HMODULE` and frees it on `Drop`.
pub(crate) struct SafeDll(HMODULE);

// SAFETY: `HMODULE` represents a process-wide loaded DLL handle; access to loaded symbols
// is synchronized via `&mut self` on the owning provider.
unsafe impl Send for SafeDll {}

impl SafeDll {
    /// Loads a bare DLL file name strictly from `%SystemRoot%\System32`.
    ///
    /// Rejects paths containing directory separators so callers cannot escape `System32`,
    /// and never searches the current working directory or arbitrary `PATH` entries.
    pub(crate) fn load_system32(file_name: &str) -> Result<Self, u32> {
        if file_name.is_empty() || file_name.contains(['\\', '/', ':']) {
            return Err(87); // ERROR_INVALID_PARAMETER
        }
        let wide = HSTRING::from(file_name);
        // SAFETY: `wide` is a NUL-terminated UTF-16 file name and `LOAD_LIBRARY_SEARCH_SYSTEM32`
        // restricts lookup to `%SystemRoot%\System32`.
        let module = unsafe { LoadLibraryExW(&wide, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|e| e.code().0 as u32 & 0xFFFF)?;
        Ok(Self(module))
    }

    /// Loads a vendor DLL from an explicit absolute path (e.g., `%ProgramFiles%\NVIDIA Corporation\NVSMI\nvml.dll`).
    pub(crate) fn load_absolute(path: &Path) -> Result<Self, u32> {
        if !path.is_absolute() {
            return Err(87);
        }
        let Some(path_str) = path.to_str() else {
            return Err(87);
        };
        let wide = HSTRING::from(path_str);
        // SAFETY: `wide` is an absolute path and search flags restrict dependencies to the DLL's
        // own directory and `System32`.
        let module = unsafe {
            LoadLibraryExW(
                &wide,
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|e| e.code().0 as u32 & 0xFFFF)?;
        Ok(Self(module))
    }

    /// Looks up an exported C symbol by NUL-terminated name.
    pub(crate) fn symbol(&self, name: &CStr) -> Option<*const core::ffi::c_void> {
        // SAFETY: `self.0` is a valid loaded `HMODULE` and `name` is NUL-terminated ASCII.
        let proc = unsafe { GetProcAddress(self.0, PCSTR(name.as_ptr().cast())) };
        proc.map(|f| f as *const core::ffi::c_void)
    }
}

impl Drop for SafeDll {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is exclusively owned by this `SafeDll`.
            let _ = unsafe { FreeLibrary(self.0) };
        }
    }
}
