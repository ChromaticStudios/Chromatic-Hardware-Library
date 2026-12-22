//! Safe RAII wrapper around Windows Performance Data Helper (PDH) queries.

use std::ptr;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_NO_INSTANCE, PDH_CSTATUS_VALID_DATA,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PDH_NO_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{HSTRING, PCWSTR};

use crate::error::ChlError;

/// Send-safe wrapper around `PDH_HCOUNTER`.
#[derive(Clone, Copy)]
pub(crate) struct PdhCounter(pub(crate) PDH_HCOUNTER);

// SAFETY: `PDH_HCOUNTER` is tied to its owning `PDH_HQUERY` and only accessed via `&PdhQuery` / `&mut PdhQuery`.
unsafe impl Send for PdhCounter {}

/// Owns a PDH query handle (`PDH_HQUERY`), tracks collected sample count, and reuses aligned scratch buffers.
pub(crate) struct PdhQuery {
    handle: PDH_HQUERY,
    samples_collected: u64,
    scratch: Vec<PDH_FMT_COUNTERVALUE_ITEM_W>,
    name_scratch: String,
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
            scratch: Vec::new(),
            name_scratch: String::with_capacity(128),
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

    /// Streams all valid instances from a wildcard counter array using zero-alloc reusable buffers.
    pub(crate) fn for_each_double_array<F>(
        &mut self,
        counter: PdhCounter,
        mut f: F,
    ) -> Result<(), u32>
    where
        F: FnMut(&str, f64),
    {
        let item_size = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut item_count: u32 = 0;

        let mut buffer_size: u32 = if self.scratch.is_empty() {
            0
        } else {
            (self.scratch.len() * item_size) as u32
        };

        // SAFETY: Either `scratch` is empty (`None` buffer probes size) or has `buffer_size` aligned bytes.
        let mut status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter.0,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                if self.scratch.is_empty() {
                    None
                } else {
                    Some(self.scratch.as_mut_ptr())
                },
            )
        };

        for _ in 0..3 {
            if status != PDH_MORE_DATA {
                break;
            }
            if buffer_size == 0 {
                return Ok(());
            }
            let needed_items = (buffer_size as usize).div_ceil(item_size).max(1);
            self.scratch
                .resize(needed_items, PDH_FMT_COUNTERVALUE_ITEM_W::default());
            buffer_size = (self.scratch.len() * item_size) as u32;
            item_count = 0;

            // SAFETY: `self.scratch` was resized to at least `buffer_size` bytes aligned for `PDH_FMT_COUNTERVALUE_ITEM_W`.
            status = unsafe {
                PdhGetFormattedCounterArrayW(
                    counter.0,
                    PDH_FMT_DOUBLE,
                    &mut buffer_size,
                    &mut item_count,
                    Some(self.scratch.as_mut_ptr()),
                )
            };
        }

        if status != ERROR_SUCCESS.0 {
            let no_instances = status == PDH_NO_DATA || status == PDH_CSTATUS_NO_INSTANCE;
            return if item_count == 0 && no_instances {
                Ok(())
            } else {
                Err(status)
            };
        }

        let count = (item_count as usize).min(self.scratch.len());
        for item in &self.scratch[..count] {
            if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA
                && item.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA
            {
                continue;
            }
            if item.szName.is_null() {
                continue;
            }
            // SAFETY: `PDH_FMT_DOUBLE` populates `Anonymous.doubleValue`.
            let val = unsafe { item.FmtValue.Anonymous.doubleValue };
            if !val.is_finite() {
                continue;
            }
            self.name_scratch.clear();
            // SAFETY: `item.szName` is a NUL-terminated UTF-16 string inside `self.scratch`.
            let wide = unsafe { item.szName.as_wide() };
            if wide.iter().all(|&u| u < 0x80) {
                self.name_scratch
                    .extend(wide.iter().map(|&u| u as u8 as char));
            } else {
                for ch in core::char::decode_utf16(wide.iter().copied()) {
                    self.name_scratch
                        .push(ch.unwrap_or(char::REPLACEMENT_CHARACTER));
                }
            }
            f(&self.name_scratch, val);
        }

        Ok(())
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
