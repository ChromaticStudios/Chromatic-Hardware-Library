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
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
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

    /// Nearest-rank percentile (`p` clamped to `0.0..=100.0`) over stored samples.
    #[must_use]
    pub fn percentile(&self, p: f64) -> Option<f64> {
        let len = self.samples.len();
        if len == 0 || !p.is_finite() {
            return None;
        }
        let clamped = p.clamp(0.0, 100.0);
        let idx = if clamped == 0.0 {
            0
        } else {
            (((clamped / 100.0) * (len as f64)).ceil() as usize)
                .saturating_sub(1)
                .min(len - 1)
        };
        if len <= 128 {
            let mut stack_buf = [0.0f64; 128];
            for (dst, &src) in stack_buf[..len].iter_mut().zip(self.samples.iter()) {
                *dst = src;
            }
            let (_, val, _) = stack_buf[..len].select_nth_unstable_by(idx, f64::total_cmp);
            Some(*val)
        } else {
            let mut heap_buf: Vec<f64> = self.samples.iter().copied().collect();
            let (_, val, _) = heap_buf.select_nth_unstable_by(idx, f64::total_cmp);
            Some(*val)
        }
    }

    /// Median (50th percentile) over stored samples.
    #[must_use]
    pub fn p50(&self) -> Option<f64> {
        self.percentile(50.0)
    }

    /// 95th percentile over stored samples.
    #[must_use]
    pub fn p95(&self) -> Option<f64> {
        self.percentile(95.0)
    }

    /// 99th percentile over stored samples.
    #[must_use]
    pub fn p99(&self) -> Option<f64> {
        self.percentile(99.0)
    }

    /// Difference between the most recent sample and the immediately preceding sample.
    #[must_use]
    pub fn rate_of_change(&self) -> Option<f64> {
        let len = self.samples.len();
        if len < 2 {
            return None;
        }
        let mut iter = self.samples.iter().rev();
        let last = *iter.next()?;
        let prev = *iter.next()?;
        Some(last - prev)
    }

    /// Returns all stored samples in chronological order (oldest to newest).
    #[must_use]
    pub fn samples(&self) -> Vec<f64> {
        self.samples.iter().copied().collect()
    }

    /// Exports stored samples as simple CSV (`index,value\n...`).
    #[must_use]
    pub fn to_csv(&self) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(16 + self.samples.len() * 16);
        out.push_str("index,value\n");
        for (idx, val) in self.samples.iter().enumerate() {
            let _ = writeln!(out, "{idx},{val}");
        }
        out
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
