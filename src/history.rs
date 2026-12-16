//! Fixed-capacity zero-allocation circular buffers for high-frequency telemetry history.

use std::collections::VecDeque;

/// Fixed-capacity circular buffer that never allocates after creation.
#[derive(Debug, Clone)]
pub struct RingBuffer<T> {
    buf: VecDeque<T>,
    capacity: usize,
}

impl<T> RingBuffer<T> {
    /// Creates a new [`RingBuffer`] with a fixed maximum capacity (clamped to at least `1`).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            buf: VecDeque::with_capacity(cap),
            capacity: cap,
        }
    }

    /// Pushes a new item, evicting the oldest element when at capacity.
    pub fn push(&mut self, value: T) {
        if self.buf.len() == self.capacity {
            let _ = self.buf.pop_front();
        }
        self.buf.push_back(value);
    }

    /// Number of stored items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Returns `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Maximum capacity of the buffer.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the most recently pushed item.
    #[must_use]
    pub fn latest(&self) -> Option<&T> {
        self.buf.back()
    }

    /// Iterates from oldest to newest.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.buf.iter()
    }

    /// Clears all stored samples while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

/// Rolling numeric metric history backed by [`RingBuffer<f64>`].
#[derive(Debug, Clone)]
pub struct MetricHistory {
    samples: RingBuffer<f64>,
}

impl MetricHistory {
    /// Creates a new [`MetricHistory`] storing up to `capacity` samples.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            samples: RingBuffer::with_capacity(capacity),
        }
    }

    /// Records a sample (non-finite values are ignored).
    pub fn push(&mut self, value: f64) {
        if value.is_finite() {
            self.samples.push(value);
        }
    }

    /// Most recent sample.
    #[must_use]
    pub fn latest(&self) -> Option<f64> {
        self.samples.latest().copied()
    }

    /// Minimum sample in the window.
    #[must_use]
    pub fn min(&self) -> Option<f64> {
        self.samples.iter().copied().reduce(f64::min)
    }

    /// Maximum sample in the window.
    #[must_use]
    pub fn max(&self) -> Option<f64> {
        self.samples.iter().copied().reduce(f64::max)
    }

    /// Arithmetic mean across stored samples.
    #[must_use]
    pub fn avg(&self) -> Option<f64> {
        let len = self.samples.len();
        if len == 0 {
            None
        } else {
            let sum: f64 = self.samples.iter().sum();
            Some(sum / len as f64)
        }
    }

    /// Number of stored samples.
    #[must_use]
    pub fn len(&self) -> usize {
        self.samples.len()
    }

    /// Returns `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}
