//! Fixed-capacity, single-writer page cache for prepared stems. Render only
//! reads atomics and posts the latest desired position. It never waits, retries,
//! allocates, wakes a thread or releases a file handle.
use drdjpro_ui_spike::prepared_stems::{DeckPages, PAGE_FRAMES};
use std::sync::{
    atomic::{fence, AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc,
};

const SLOTS: usize = 48; // 6 MiB of sample data at most per deck
const HISTORY: usize = 12; // > 1 s, including the longest delay tap (400 ms)
const EMPTY: usize = usize::MAX;
// A one-hour track at 44.1 kHz has 38,760 pages. The low 16 bits
// encode page + 1 (zero = invalid), the remaining 48 bits a write epoch.
const PAGE_MASK: u64 = 0xffff;

struct Slot {
    tag: AtomicU64,
    frames: Vec<[AtomicU64; 4]>,
}

impl Slot {
    fn new() -> Result<Self, String> {
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(PAGE_FRAMES)
            .map_err(|e| e.to_string())?;
        frames.resize_with(PAGE_FRAMES, Default::default);
        Ok(Self {
            tag: 0.into(),
            frames,
        })
    }

    fn store(&self, page: usize, samples: &[[f32; 8]]) -> Result<(), String> {
        // Exactly one writer per slot. Never recycle a tag, even on A -> B -> A.
        let previous = self.tag.load(Ordering::Relaxed);
        let epoch = (previous >> 16) + 1;
        if page >= PAGE_MASK as usize || epoch > u64::MAX >> 16 {
            return Err("Stem page or write generation out of range".into());
        }
        let tag = (epoch << 16) | (page as u64 + 1);
        self.tag.store(0, Ordering::Relaxed);
        // Observing a replacement sample synchronizes our release fence
        // with finish_read's acquire fence, exposing the invalidation.
        fence(Ordering::Release);
        for (frame, input) in self.frames.iter().zip(samples) {
            for (lane, pair) in frame.iter().zip(input.as_chunks::<2>().0) {
                // Retain floating-point precision inside the original PCM rails.
                // Even finite untrusted values can overflow interpolation or FX.
                // This only limits the deck copy, never the lossless cache.
                let bits = u64::from(pair[0].clamp(-1., 1.).to_bits())
                    | (u64::from(pair[1].clamp(-1., 1.).to_bits()) << 32);
                lane.store(bits, Ordering::Relaxed);
            }
        }
        self.tag.store(tag, Ordering::Release);
        Ok(())
    }

    fn read(&self, page: usize, offset: usize, lane: usize) -> Option<[f32; 2]> {
        let tag = self.tag.load(Ordering::Acquire);
        if tag & PAGE_MASK != page as u64 + 1 {
            return None;
        }
        let pair = self.frames[offset][lane].load(Ordering::Relaxed);
        self.finish_read(tag, pair)
    }

    fn finish_read(&self, tag: u64, pair: u64) -> Option<[f32; 2]> {
        fence(Ordering::Acquire);
        if self.tag.load(Ordering::Relaxed) != tag {
            return None;
        }
        Some([
            f32::from_bits(pair as u32),
            f32::from_bits((pair >> 32) as u32),
        ])
    }
}

struct Buffer {
    slots: Vec<Slot>,
    wanted: AtomicUsize,
    stop: AtomicBool,
    failed: AtomicBool,
}

impl Buffer {
    fn new(count: usize) -> Result<Self, String> {
        if count == 0 {
            return Err("Empty stem track".into());
        }
        let slots = (0..count.min(SLOTS))
            .map(|_| Slot::new())
            .collect::<Result<_, _>>()?;
        Ok(Self {
            slots,
            wanted: 0.into(),
            stop: false.into(),
            failed: false.into(),
        })
    }

    fn slot(&self, page: usize) -> &Slot {
        &self.slots[page % self.slots.len()]
    }

    fn fill(&self, pages: &mut DeckPages, page: usize) -> Result<(), String> {
        let slot = self.slot(page);
        if slot.tag.load(Ordering::Relaxed) & PAGE_MASK != page as u64 + 1 {
            let samples = pages.load(page).map_err(|e| e.to_string())?;
            slot.store(page, samples)?;
        }
        Ok(())
    }

    fn run(&self, mut pages: DeckPages) {
        use std::{thread, time::Duration};
        let mut last = EMPTY;
        while !self.stop.load(Ordering::Acquire) {
            let current = self.wanted.load(Ordering::Acquire).min(pages.count() - 1);
            if current == last {
                thread::sleep(Duration::from_millis(4));
                continue;
            }
            last = current;
            let start = current
                .saturating_sub(HISTORY)
                .min(pages.count() - self.slots.len());
            let end = start + self.slots.len();
            // The adjacent pair is needed for interpolation. Give FX history
            // priority over the rest of the forward read-ahead after a jump.
            let next = (current + 2).min(end);
            for page in (current..next)
                .chain((start..current).rev())
                .chain(next..end)
            {
                if self.stop.load(Ordering::Acquire)
                    || self.wanted.load(Ordering::Acquire) != current
                {
                    last = EMPTY;
                    break;
                }
                if self.fill(&mut pages, page).is_err() {
                    self.failed.store(true, Ordering::Release);
                    return;
                }
            }
        }
    }
}

pub(super) struct Window(Arc<Buffer>);

impl Window {
    pub(super) fn start(mut pages: DeckPages, cancel: &dyn Fn() -> bool) -> Result<Self, String> {
        let count = pages.count();
        let buffer = Arc::new(Buffer::new(count)?);
        for page in 0..count.min(4) {
            if cancel() {
                return Err("Cancelled".into());
            }
            buffer.fill(&mut pages, page)?;
        }
        if count > 4 {
            let worker = Arc::clone(&buffer);
            std::thread::Builder::new()
                .name("stem-read-ahead".into())
                .spawn(move || worker.run(pages))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self(buffer))
    }

    pub(super) fn request(&self, frame: usize) {
        let page = frame / PAGE_FRAMES;
        if page != self.0.wanted.load(Ordering::Relaxed) {
            self.0.wanted.store(page, Ordering::Release);
        }
    }

    pub(super) fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Acquire)
    }

    pub(super) fn read(&self, frame: usize, lane: usize) -> Option<[f32; 2]> {
        let page = frame / PAGE_FRAMES;
        self.0.slot(page).read(page, frame % PAGE_FRAMES, lane)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepared_window_capacity_is_constant_and_never_aliases_a_seek() {
        let count = (44_100usize * 3600).div_ceil(PAGE_FRAMES);
        let b = Buffer::new(count).unwrap();
        assert_eq!(b.slots.len() * PAGE_FRAMES * 32, 6 << 20);
        let p = count - 1;
        b.slot(p)
            .store(p, &[[0.125, -0.5, 0., 0., 0., 0., 0., 0.]])
            .unwrap();
        assert_eq!(b.slot(p).read(p, 0, 0), Some([0.125, -0.5]));
        assert_eq!(b.slot(p - SLOTS).read(p - SLOTS, 0, 0), None);
        b.slot(p - SLOTS).store(p - SLOTS, &[[0.75; 8]]).unwrap();
        assert_eq!(b.slot(p).read(p, 0, 0), None);
        assert_eq!(b.slot(p - SLOTS).read(p - SLOTS, 0, 3), Some([0.75; 2]));
    }

    #[test]
    fn prepared_window_rejects_an_intervening_page_even_after_return_to_same_position() {
        let slot = Slot::new().unwrap();
        slot.store(0, &[[0.25; 8]]).unwrap();
        let initial = slot.tag.load(Ordering::Acquire);
        slot.store(SLOTS, &[[-0.5; 8]]).unwrap();
        let wrong = slot.frames[0][0].load(Ordering::Relaxed);
        slot.store(0, &[[0.25; 8]]).unwrap();
        assert_eq!(slot.finish_read(initial, wrong), None);
        assert_eq!(slot.read(0, 0, 0), Some([0.25, 0.25]));
        slot.tag.store(u64::MAX, Ordering::Relaxed);
        assert!(slot.store(0, &[[0.; 8]]).is_err());
    }

    #[test]
    fn prepared_window_concurrent_eviction_never_returns_the_wrong_lane() {
        let slot = Slot::new().unwrap();
        let one = [0.11, 0.12, 0.21, 0.22, 0.31, 0.32, 0.41, 0.42];
        slot.store(0, &[one]).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                for _ in 0..10000 {
                    slot.store(SLOTS, &[[-1.; 8]]).unwrap();
                    slot.store(0, &[one]).unwrap();
                }
            });
            for _ in 0..10000 {
                if let Some(pair) = slot.read(0, 0, 1) {
                    assert_eq!(pair, [0.21, 0.22]);
                }
                if let Some(pair) = slot.read(SLOTS, 0, 1) {
                    assert_eq!(pair, [-1., -1.]);
                }
            }
        });
    }
}
