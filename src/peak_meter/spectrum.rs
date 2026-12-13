//! One producer per loaded deck. The extra half of the ring lets the audio
//! thread advance while the UI copies a window, without coordinating a pause.
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_FRAMES: usize = 8192;
const CAPACITY: usize = 2 * MAX_FRAMES;

pub(super) struct Ring {
    slots: Box<[AtomicU64]>,
    format: AtomicU64,
    epoch: AtomicU64,
    active: AtomicU64,
    first: AtomicU64,
    end: AtomicU64,
}

impl Ring {
    pub(super) fn new() -> Self {
        Self {
            slots: (0..CAPACITY).map(|_| AtomicU64::new(0)).collect(),
            format: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            active: AtomicU64::new(0),
            first: AtomicU64::new(0),
            end: AtomicU64::new(0),
        }
    }

    pub(super) fn writer(&self, channels: u16, rate: u32) -> Writer {
        let format = (u64::from(rate) << 8) | u64::from(channels.min(2));
        self.format.store(format, Ordering::Release);
        Writer::default()
    }

    pub(super) fn enable(&self, enabled: bool) {
        // The UI owns this setting. Odd epochs are enabled, even ones muted.
        // A quick off/on between two frames must still invalidate the history.
        let epoch = self.epoch.load(Ordering::Relaxed);
        if (epoch & 1 != 0) != enabled {
            self.epoch.store(epoch.wrapping_add(1), Ordering::Release);
        }
    }

    pub(super) fn snapshot(&self, frames: usize) -> Option<(Vec<f32>, usize, u32, u64)> {
        let epoch = self.epoch.load(Ordering::Acquire);
        if epoch & 1 == 0 || self.active.load(Ordering::Acquire) != epoch {
            return None;
        }
        let first = self.first.load(Ordering::Relaxed);
        let end = self.end.load(Ordering::Acquire);
        let start = first.max(end.saturating_sub(frames.min(MAX_FRAMES) as u64));
        if start >= end {
            return None;
        }
        let format = self.format.load(Ordering::Acquire);
        let channels = (format & 0xff) as usize;
        let rate = (format >> 8) as u32;
        let mut out = Vec::with_capacity((end - start) as usize * channels);
        for index in start..end {
            let pair = self.slots[index as usize % CAPACITY].load(Ordering::Acquire);
            out.push(f32::from_bits(pair as u32));
            if channels == 2 {
                out.push(f32::from_bits((pair >> 32) as u32));
            }
        }
        // A producer can be writing slot 'end' before publishing end + 1.
        // Reject even equality, since that slot could already replace 'start'.
        if self.end.load(Ordering::Acquire).wrapping_sub(start) >= CAPACITY as u64
            || self.epoch.load(Ordering::Acquire) != epoch
        {
            return None;
        }
        Some((out, channels, rate, end))
    }
}

#[derive(Default)]
pub(super) struct Writer {
    epoch: u64,
    end: u64,
    pair: [f32; 2],
}

impl Writer {
    #[inline]
    pub(super) fn sample(&mut self, ring: &Ring, sample: f32, channel: u16, channels: u16) {
        if channel == 0 {
            let epoch = ring.epoch.load(Ordering::Acquire);
            if self.epoch != epoch {
                self.epoch = epoch;
                if epoch & 1 != 0 {
                    ring.first.store(self.end, Ordering::Relaxed);
                    ring.active.store(epoch, Ordering::Release);
                }
            }
        }
        if self.epoch & 1 == 0 {
            return;
        }
        if channel < 2 {
            self.pair[channel as usize] = if sample.is_finite() { sample } else { 0.0 };
        }
        if channel + 1 == channels {
            // Atomically publish both channels, then advance the frame cursor.
            let bits =
                u64::from(self.pair[0].to_bits()) | (u64::from(self.pair[1].to_bits()) << 32);
            ring.slots[self.end as usize % CAPACITY].store(bits, Ordering::Release);
            self.end = self.end.wrapping_add(1);
            ring.end.store(self.end, Ordering::Release);
        }
    }
}
