//! One bounded SPSC per master output stream. The engine retains the buffer until
//! its device has stopped. A reader can outlive that device without retaining it.
use super::DualDeckEngine;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

const CAPACITY: usize = 8192;
const MAX_AGE: Duration = Duration::from_millis(100);
const PROJECTM_RATE: u64 = 44_100;

#[derive(Default)]
struct Slot {
    session: AtomicU64,
    ordinal: AtomicU64,
    stereo: [AtomicU32; 2],
}

pub(super) struct Feed {
    // Odd while claimed. A frame already in progress when the reader detaches
    // carries its original generation, even across a rapid stop/start.
    session: AtomicU64,
    written: AtomicU64,
    read: AtomicU64,
    dropped: AtomicU64,
    ring: Box<[Slot]>,
    rate: u32,
}

/// Only MasterOutput owns a writer. There is no retry loop, even when full.
pub(super) struct Producer {
    pub(super) feed: Arc<Feed>,
    written: u64,
    dropped: u64,
}

impl Producer {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            feed: Arc::new(Feed {
                session: 0.into(),
                written: 0.into(),
                read: 0.into(),
                dropped: 0.into(),
                ring: (0..CAPACITY).map(|_| Slot::default()).collect(),
                rate,
            }),
            written: 0,
            dropped: 0,
        }
    }

    pub(super) fn frame(&mut self, frame: [f32; 2]) {
        let session = self.feed.session.load(Ordering::Acquire);
        if session & 1 == 0 {
            return;
        }
        let read = self.feed.read.load(Ordering::Acquire);
        if self.written.wrapping_sub(read) >= CAPACITY as u64 {
            self.dropped = self.dropped.wrapping_add(1);
            self.feed.dropped.store(self.dropped, Ordering::Release);
            return;
        }
        // Release publishes both lanes and their tags together. Only the reader
        // advances 'read', after finishing all accesses to the corresponding slots.
        let slot = &self.feed.ring[self.written as usize % CAPACITY];
        slot.session.store(session, Ordering::Relaxed);
        slot.ordinal
            .store(self.written.wrapping_add(self.dropped), Ordering::Relaxed);
        slot.stereo[0].store(frame[0].to_bits(), Ordering::Relaxed);
        slot.stereo[1].store(frame[1].to_bits(), Ordering::Relaxed);
        self.written = self.written.wrapping_add(1);
        self.feed.written.store(self.written, Ordering::Release);
    }
}

struct Reader {
    feed: Arc<Feed>,
    session: u64,
    last_poll: Instant,
    last_input: Instant,
    converter: Converter,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.feed
            .session
            .store(self.session.wrapping_add(1), Ordering::Release);
    }
}

impl Reader {
    fn claim(feed: &Arc<Feed>, now: Instant) -> Option<Self> {
        let previous = feed.session.load(Ordering::Acquire);
        let session = previous.wrapping_add(1);
        if previous & 1 != 0 {
            return None;
        }
        feed.session
            .compare_exchange(previous, session, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(Self {
            feed: Arc::clone(feed),
            session,
            last_poll: now,
            last_input: now,
            converter: Converter::default(),
        })
    }

    fn drain(&mut self, now: Instant, pcm: &mut Vec<f32>) {
        let end = self.feed.written.load(Ordering::Acquire);
        let mut read = self.feed.read.load(Ordering::Relaxed);
        // Age includes overflows. A full, stalled queue must never replay its
        // oldest 100 ms as if those samples had just reached the speakers.
        let clock = end.wrapping_add(self.feed.dropped.load(Ordering::Acquire));
        let max_frames = u64::from(self.feed.rate) / 10;
        if now.duration_since(self.last_poll) > MAX_AGE {
            // After a reader stall even a short queue could predate a device
            // outage. Discard it without asking the callback to read a timer.
            read = end;
        }
        self.last_poll = now;
        if now.duration_since(self.last_input) > MAX_AGE {
            self.converter = Converter::default();
        }
        while read != end {
            let slot = &self.feed.ring[read as usize % CAPACITY];
            read = read.wrapping_add(1);
            let ordinal = slot.ordinal.load(Ordering::Relaxed);
            if slot.session.load(Ordering::Relaxed) != self.session
                || clock.wrapping_sub(ordinal) > max_frames
            {
                continue;
            }
            let frame = slot
                .stereo
                .each_ref()
                .map(|s| f32::from_bits(s.load(Ordering::Relaxed)));
            self.converter.push(ordinal, frame, self.feed.rate, pcm);
            self.last_input = now;
        }
        self.feed.read.store(end, Ordering::Release);
    }
}

/// Integer phase preserves the exact rate ratio across arbitrary render batches.
/// Linear interpolation is only for visualization and never feeds the mixer.
#[derive(Default)]
struct Converter {
    next: Option<u64>,
    phase: u64,
    previous: [f32; 2],
}

impl Converter {
    fn push(&mut self, ordinal: u64, frame: [f32; 2], rate: u32, pcm: &mut Vec<f32>) {
        let rate = u64::from(rate);
        if rate == PROJECTM_RATE {
            pcm.extend_from_slice(&frame);
            return;
        }
        if self.next != Some(ordinal) {
            self.previous = frame;
            self.phase = 0;
        }
        self.next = Some(ordinal.wrapping_add(1));
        self.phase += PROJECTM_RATE;
        while self.phase >= rate {
            self.phase -= rate;
            let weight = self.phase as f32 / PROJECTM_RATE as f32;
            for (current, previous) in frame.into_iter().zip(self.previous) {
                pcm.push(current + (previous - current) * weight);
            }
        }
        self.previous = frame;
    }
}

/// The UI owns one subscription across render ticks. Losing the device, turning
/// visuals off or dropping the window releases the old session immediately.
#[derive(Default)]
pub(crate) struct VisualizerCapture {
    reader: Option<Reader>,
}

impl VisualizerCapture {
    /// Replace the caller's PCM with fresh interleaved stereo at 44.1 kHz.
    /// Empty output means there is no new signal. Never repeat the last batch.
    pub(crate) fn update(
        &mut self,
        audio: Option<&Rc<RefCell<Rc<DualDeckEngine>>>>,
        active: bool,
        pcm: &mut Vec<f32>,
    ) {
        self.update_at(audio, active, pcm, Instant::now());
    }

    fn update_at(
        &mut self,
        audio: Option<&Rc<RefCell<Rc<DualDeckEngine>>>>,
        active: bool,
        pcm: &mut Vec<f32>,
        now: Instant,
    ) {
        pcm.clear();
        let engine = audio
            .filter(|_| active)
            .and_then(|owner| owner.try_borrow().ok());
        let Some(engine) = engine.filter(|engine| !engine.output_failed()) else {
            self.reader = None;
            return;
        };
        if self
            .reader
            .as_ref()
            .is_none_or(|reader| !Arc::ptr_eq(&reader.feed, &engine.visualizer))
        {
            self.reader = Reader::claim(&engine.visualizer, now);
        }
        if let Some(reader) = self.reader.as_mut() {
            reader.drain(now, pcm);
        }
    }
}

/// Observe stamped source positions only on the control thread. No reader,
/// synchronization commands or allocation are added to the device callback.
#[cfg(feature = "projectm")]
impl DualDeckEngine {
    pub(crate) fn visual_beats(
        &self,
        levels: [f32; 2],
        leaders: [bool; 2],
    ) -> [Option<drdj_visuals::Beat>; 2] {
        use super::DeckId;
        use rodio::Source;
        if self.output_failed() {
            return [None, None];
        }
        let now = Instant::now();
        let gains = self.routed_gains();
        [DeckId::A, DeckId::B].map(|id| {
            let i = id.index();
            if !self.channel_routed(id) || !self.beat_transport_playing(id) || self.censoring(id) {
                return None;
            }
            let deck = self.decks[i].try_borrow().ok()?;
            let grid = deck.grid.as_ref()?;
            let render = deck.render.as_ref()?;
            if render.scratching() {
                return None;
            }
            let before = self.render_clock.completed.load(Ordering::Acquire);
            let stamp = render.rendered_stamp()?;
            let after = self.render_clock.completed.load(Ordering::Acquire);
            if !crate::render_bus::RenderClock::frame_is_fresh(
                stamp.output_frame,
                before,
                after,
                self.output_rate,
            ) {
                return None;
            }
            let pos = render.stamped_position(stamp);
            let speed = deck.actual_speed();
            let period =
                Duration::try_from_secs_f64(60. / (grid.bpm_at_position(pos) * speed)).ok()?;
            let rate = deck.track.as_ref()?.samples.sample_rate();
            let beat = grid.nearest_beat_frame(pos, rate).ok()? as f64 / f64::from(rate);
            let delta = (beat - pos.as_secs_f64()) / speed;
            if !delta.is_finite() || delta.abs() > 2. {
                return None;
            }
            let offset = Duration::from_secs_f64(delta.abs());
            let at = if delta >= 0. {
                now.checked_add(offset)?
            } else {
                now.checked_sub(offset)?
            };
            Some(drdj_visuals::Beat {
                at,
                period,
                level: levels[i] * gains[i] * self.master_volume(),
                leader: leaders[i],
            })
        })
    }
}
#[cfg(test)]
mod tests;
