//! Fixed-capacity, single-writer page cache for prepared stems. Render only
//! reads atomics and posts the latest desired position. It never waits, retries,
//! allocates, wakes a thread or releases a file handle.
use drdjpro_ui_spike::prepared_stems::{DeckPages, PAGE_FRAMES};
use std::sync::{
    atomic::{fence, AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc,
};

// Disk access and prefix polling are confined to the read-ahead thread.
// A missing suffix is normal for On Load. Only actual read errors retire it.
pub(super) trait Pages: Send + 'static {
    fn available(&self) -> Result<usize, String>;
    fn load(&mut self, page: usize) -> Result<&[[f32; 8]], String>;
}

impl Pages for DeckPages {
    fn available(&self) -> Result<usize, String> {
        Ok(self.count())
    }
    fn load(&mut self, page: usize) -> Result<&[[f32; 8]], String> {
        DeckPages::load(self, page).map_err(|e| e.to_string())
    }
}

#[cfg(feature = "ml-import")]
impl Pages for drdjpro_ui_spike::prepared_stems::ProgressivePages {
    fn available(&self) -> Result<usize, String> {
        self.available().map_err(|e| e.to_string())
    }
    fn load(&mut self, page: usize) -> Result<&[[f32; 8]], String> {
        self.load(page)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Stem preview unavailable".into())
    }
}

const SLOTS: usize = 48; // 6 MiB of sample data at most per deck
                         // On tracks larger than the window, reserve eight pages at each
                         // loop edge. Six preceding pages also cover the longest effect tap.
const EDGE: usize = 8;
const MOVING: usize = SLOTS - 2 * EDGE;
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
    demand_target: AtomicU64,
    moving: usize,
    edges: AtomicU64,
    stop: AtomicBool,
    failed: AtomicBool,
    available: AtomicUsize,
}

impl Buffer {
    fn new(count: usize) -> Result<Self, String> {
        if count == 0 || count > PAGE_MASK as usize {
            return Err("Invalid stem page count".into());
        }
        let slots = (0..count.min(SLOTS))
            .map(|_| Slot::new())
            .collect::<Result<_, _>>()?;
        Ok(Self {
            slots,
            wanted: 0.into(),
            demand_target: 0.into(),
            moving: if count > SLOTS { MOVING } else { count },
            edges: 0.into(),
            stop: false.into(),
            failed: false.into(),
            available: 0.into(),
        })
    }

    fn slot(&self, page: usize) -> &Slot {
        &self.slots[page % self.moving]
    }

    fn fill(&self, pages: &mut impl Pages, page: usize) -> Result<(), String> {
        Self::place(self.slot(page), pages, page)
    }

    fn place(slot: &Slot, pages: &mut impl Pages, page: usize) -> Result<(), String> {
        if slot.tag.load(Ordering::Relaxed) & PAGE_MASK != page as u64 + 1 {
            let samples = pages.load(page)?;
            slot.store(page, samples)?;
        }
        Ok(())
    }

    fn run(&self, mut pages: impl Pages, count: usize, cancel: Option<Arc<AtomicBool>>) {
        use std::{thread, time::Duration};
        let mut last = EMPTY;
        let mut pinned = 0;

        let stopped = || {
            self.stop.load(Ordering::Acquire)
                || cancel
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
        };
        while !stopped() {
            let available = match pages.available() {
                Ok(n) if n <= count => n,
                _ => {
                    self.failed.store(true, Ordering::Release);
                    return;
                }
            };
            if available != self.available.load(Ordering::Relaxed) {
                self.available.store(available, Ordering::Release);
                last = EMPTY;
                pinned = 0;
            }
            let current = self.wanted.load(Ordering::Acquire).min(count - 1);
            let edges = self.edges.load(Ordering::Acquire);
            if current == last && edges == pinned {
                thread::sleep(Duration::from_millis(4));
                continue;
            }
            last = current;
            let start = current.saturating_sub(HISTORY).min(count - self.moving);
            let end = start + self.moving;
            // The adjacent pair is needed for interpolation. Give FX history
            // priority over the rest of the forward read-ahead after a jump.
            let next = (current + 2).min(end);
            let mut fill = || -> Result<(), String> {
                for page in current..next.min(available) {
                    self.fill(&mut pages, page)?;
                }
                if edges != pinned {
                    // A partial replacement already invalidates the old pair.
                    // An A -> B -> A edit must refill any displaced A pages.
                    pinned = 0;
                    if edges != 0 {
                        for i in 0..2 {
                            let edge =
                                (((edges >> (32 * i)) & 0xffff_ffff) as usize - 1).min(count - 1);
                            let first = edge.saturating_sub(6).min(count - EDGE);
                            for page in (edge..first + EDGE).chain((first..edge).rev()) {
                                if stopped()
                                    || self.edges.load(Ordering::Acquire) != edges
                                    || self.wanted.load(Ordering::Acquire) != current
                                {
                                    last = EMPTY;
                                    return Ok(());
                                }
                                if page >= available {
                                    continue;
                                }
                                let slot = &self.slots[MOVING + i * EDGE + page % EDGE];
                                Self::place(slot, &mut pages, page)?;
                            }
                        }
                    }
                    pinned = edges;
                }
                for page in (start..current.min(available))
                    .rev()
                    .chain(next..end.min(available))
                {
                    if stopped()
                        || self.wanted.load(Ordering::Acquire) != current
                        || self.edges.load(Ordering::Acquire) != edges
                    {
                        last = EMPTY;
                        break;
                    }
                    self.fill(&mut pages, page)?;
                }
                Ok(())
            };
            if fill().is_err() {
                self.failed.store(true, Ordering::Release);
                return;
            }
        }
    }
}

pub(super) struct Window(Arc<Buffer>);

impl Window {
    #[cfg(test)]
    pub(super) fn single_resident_page(page: usize, frame: [f32; 8]) -> Self {
        let buffer = Arc::new(Buffer::new(page + 1).unwrap());
        buffer
            .slot(page)
            .store(page, &vec![frame; PAGE_FRAMES])
            .unwrap();
        Self(buffer)
    }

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
                .spawn(move || worker.run(pages, count, None))
                .map_err(|e| e.to_string())?;
        }
        Ok(Self(buffer))
    }

    #[cfg(any(test, feature = "ml-import"))]
    pub(super) fn growing(
        pages: impl Pages,
        frames: usize,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let count = frames.div_ceil(PAGE_FRAMES);
        let buffer = Arc::new(Buffer::new(count)?);
        let worker = Arc::clone(&buffer);
        std::thread::Builder::new()
            .name("stem-progressive-read".into())
            .spawn(move || worker.run(pages, count, Some(cancel)))
            .map_err(|e| e.to_string())?;
        Ok(Self(buffer))
    }

    #[cfg(any(test, feature = "ml-import"))]
    pub(super) fn demand(frames: usize, capacity: usize) -> Result<Self, String> {
        let pages = frames.div_ceil(PAGE_FRAMES);
        let count = pages.min(capacity / PAGE_FRAMES);
        if pages > PAGE_MASK as usize || count == 0 {
            return Err("Invalid demand window".into());
        }
        let mut buffer = Buffer::new(count)?;
        while buffer.slots.len() < count {
            buffer.slots.push(Slot::new()?);
        }
        // All slots participate in this ring. A transport discontinuity
        // retires the command, so no loop-edge reader is attached.
        buffer.moving = count;
        Ok(Self(Arc::new(buffer)))
    }

    #[cfg(any(test, feature = "ml-import"))]
    pub(super) fn reset_demand(&self, epoch: u64, frame: usize) {
        for slot in &self.0.slots {
            // Clear page identity only. Preserve the monotonic write epoch.
            slot.tag.fetch_and(!PAGE_MASK, Ordering::Release);
        }
        self.0.available.store(0, Ordering::Release);
        self.0.demand_target.store(
            (epoch << 16) | (frame / PAGE_FRAMES) as u64,
            Ordering::Release,
        );
    }

    pub(super) fn request_demand(&self, epoch: u64, frame: usize) {
        let target = &self.0.demand_target;
        let old = target.load(Ordering::Relaxed);
        let new = (epoch << 16) | (frame / PAGE_FRAMES) as u64;
        if old >> 16 == epoch && old != new {
            // A stale audio pull can never replace a new stream's request.
            let _ = target.compare_exchange(old, new, Ordering::Release, Ordering::Relaxed);
        }
    }

    #[cfg(any(test, feature = "ml-import"))]
    pub(super) fn wanted(&self) -> usize {
        (self.0.demand_target.load(Ordering::Acquire) & PAGE_MASK) as usize * PAGE_FRAMES
    }

    #[cfg(any(test, feature = "ml-import"))]
    pub(super) fn write_demand(&self, page: usize, data: &[[f32; 8]]) -> Result<(), String> {
        self.0.slot(page).store(page, data)?;
        self.0.available.store(page + 1, Ordering::Release);
        Ok(())
    }

    pub(super) fn stop(&self) {
        self.0.stop.store(true, Ordering::Release);
    }

    pub(super) fn available_frames(&self) -> usize {
        self.0.available.load(Ordering::Acquire) * PAGE_FRAMES
    }

    pub(super) fn request(&self, frame: usize, region: Option<(usize, usize)>) {
        if self.0.moving < self.0.slots.len() {
            let edges = region.map_or(0, |(a, b)| {
                ((a / PAGE_FRAMES + 1) as u64)
                    | (((b.saturating_sub(1) / PAGE_FRAMES + 1) as u64) << 32)
            });
            if self.0.edges.load(Ordering::Relaxed) != edges {
                self.0.edges.store(edges, Ordering::Release);
            }
        }
        let page = frame / PAGE_FRAMES;
        if page != self.0.wanted.load(Ordering::Relaxed) {
            self.0.wanted.store(page, Ordering::Release);
        }
    }

    pub(super) fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Acquire) || self.0.stop.load(Ordering::Acquire)
    }

    pub(super) fn read(&self, frame: usize, lane: usize) -> Option<[f32; 2]> {
        let page = frame / PAGE_FRAMES;
        let offset = frame % PAGE_FRAMES;
        let primary = self.0.slot(page).read(page, offset, lane);
        if primary.is_some() || self.0.edges.load(Ordering::Relaxed) == 0 {
            return primary;
        }
        let index = MOVING + page % EDGE;
        self.0.slots[index]
            .read(page, offset, lane)
            .or_else(|| self.0.slots[index + EDGE].read(page, offset, lane))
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
        assert_eq!(b.slot(p - MOVING).read(p - MOVING, 0, 0), None);
        b.slot(p - MOVING).store(p - MOVING, &[[0.75; 8]]).unwrap();
        assert_eq!(b.slot(p).read(p, 0, 0), None);
        assert_eq!(b.slot(p - MOVING).read(p - MOVING, 0, 3), Some([0.75; 2]));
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
