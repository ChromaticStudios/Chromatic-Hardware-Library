//! Safe RAII wrapper around Windows Performance Data Helper (PDH) queries.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::ptr;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
    PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{HSTRING, PCWSTR};

use crate::error::ChlError;

/// Sampled item from a wildcard PDH counter array.
#[derive(Debug, Clone)]
pub(crate) struct PdhCounterItem {
    pub instance_name: String,
    pub value: f64,
}

/// Send-safe wrapper around `PDH_HCOUNTER`.
#[derive(Clone, Copy)]
pub(crate) struct PdhCounter(pub(crate) PDH_HCOUNTER);

// SAFETY: `PDH_HCOUNTER` is tied to its owning `PDH_HQUERY` and only accessed via `&PdhQuery` / `&mut PdhQuery`.
unsafe impl Send for PdhCounter {}

/// Owns a PDH query handle (`PDH_HQUERY`) and tracks collected sample count.
pub(crate) struct PdhQuery {
    handle: PDH_HQUERY,
    samples_collected: u64,
}

// SAFETY: Windows PDH query handles are not thread-affine. `PdhQuery` requires `&mut self`
// for all operations, preventing concurrent unsynchronized calls across threads.
unsafe impl Send for PdhQuery {}

impl PdhQuery {
    /// Opens a new live PDH query.
    pub(crate) fn open() -> Result<Self, ChlError> {
        let mut handle = PDH_HQUERY::default();
        // SAFETY: `PCWSTR::null()` selects real-time data source and `handle` is valid out-pointer.
        let status = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) };
        if status != ERROR_SUCCESS.0 {
            return Err(ChlError::InitializationFailed(format!(
                "PdhOpenQueryW failed with status 0x{status:08X}"
            )));
        }
        Ok(Self {
            handle,
            samples_collected: 0,
        })
    }

    /// Adds a language-independent English counter path to the query.
    pub(crate) fn add_english_counter(&mut self, path: &str) -> Result<PdhCounter, u32> {
        let wide_path = HSTRING::from(path);
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: `self.handle` is a valid open PDH query and `wide_path` is NUL-terminated UTF-16.
        let status = unsafe { PdhAddEnglishCounterW(self.handle, &wide_path, 0, &mut counter) };
        if status == ERROR_SUCCESS.0 {
            Ok(PdhCounter(counter))
        } else {
            Err(status)
        }
    }

    /// Collects a snapshot for all counters registered in this query.
    pub(crate) fn collect(&mut self) -> Result<(), u32> {
        // SAFETY: `self.handle` is a valid open PDH query.
        let status = unsafe { PdhCollectQueryData(self.handle) };
        if status == ERROR_SUCCESS.0 {
            self.samples_collected = self.samples_collected.saturating_add(1);
            Ok(())
        } else {
            Err(status)
        }
    }

    /// Number of successful `collect()` calls completed on this query.
    pub(crate) const fn samples_collected(&self) -> u64 {
        self.samples_collected
    }

    /// Reads all valid instances from a wildcard counter path (e.g., `\GPU Engine(*)\...`).
    ///
    /// Returns `Ok(Vec::new())` if no instances currently exist or if the counter is waiting
    /// for its second sample (`PDH_INVALID_DATA` / `PDH_CSTATUS_INVALID_DATA`).
    pub(crate) fn read_double_array(&self, counter: PdhCounter) -> Result<Vec<PdhCounterItem>, u32> {
        let mut buffer_size: u32 = 0;
        let mut item_count: u32 = 0;

        // SAFETY: First call queries required `buffer_size` with `None` buffer.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter.0,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                None,
            )
        };

        if status == ERROR_SUCCESS.0 || item_count == 0 && status != PDH_MORE_DATA {
            return Ok(Vec::new());
        }
        if status != PDH_MORE_DATA {
            return Err(status);
        }
        if buffer_size == 0 {
            return Ok(Vec::new());
        }

        let align = align_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let alloc_size = buffer_size as usize;
        let Ok(layout) = Layout::from_size_align(alloc_size, align) else {
            return Err(status);
        };

        // SAFETY: `layout` has non-zero size (`buffer_size > 0`) and proper alignment for `PDH_FMT_COUNTERVALUE_ITEM_W`.
        let raw_buf = unsafe { alloc_zeroed(layout) };
        if raw_buf.is_null() {
            return Err(status);
        }

        struct RawBufferGuard {
            ptr: *mut u8,
            layout: Layout,
        }
        impl Drop for RawBufferGuard {
            fn drop(&mut self) {
                // SAFETY: `self.ptr` was allocated by `alloc_zeroed(self.layout)`.
                unsafe { dealloc(self.ptr, self.layout) };
            }
        }
        let _guard = RawBufferGuard {
            ptr: raw_buf,
            layout,
        };

        let items_ptr = raw_buf.cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: `items_ptr` points to a zeroed buffer of `buffer_size` bytes aligned for `PDH_FMT_COUNTERVALUE_ITEM_W`.
        let status2 = unsafe {
            PdhGetFormattedCounterArrayW(
                counter.0,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                Some(items_ptr),
            )
        };

        if status2 != ERROR_SUCCESS.0 {
            return Err(status2);
        }

        // SAFETY: `PdhGetFormattedCounterArrayW` populated `item_count` contiguous items within `raw_buf`.
        let items_slice =
            unsafe { std::slice::from_raw_parts(items_ptr, item_count as usize) };
        let mut results = Vec::with_capacity(items_slice.len());

        for item in items_slice {
            if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
                && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
            {
                continue;
            }
            if item.szName.is_null() {
                continue;
            }
            // SAFETY: `item.szName` is a NUL-terminated UTF-16 string inside the same PDH buffer.
            let instance_name = unsafe { item.szName.to_string().unwrap_or_default() };
            // SAFETY: `PDH_FMT_DOUBLE` populates `Anonymous.doubleValue`.
            let val = unsafe { item.FmtValue.Anonymous.doubleValue };
            if val.is_finite() {
                results.push(PdhCounterItem {
                    instance_name,
                    value: val,
                });
            }
        }

        Ok(results)
    }
}

impl Drop for PdhQuery {
    fn drop(&mut self) {
        if !ptr::eq(self.handle.0, ptr::null()) {
            // SAFETY: `self.handle` is owned exclusively by this `PdhQuery`.
            let _ = unsafe { PdhCloseQuery(self.handle) };
        }
    }
}
