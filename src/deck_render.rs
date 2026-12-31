//! Fixed output-format PCM renderer. Controls are atomic; the audio path never waits for a writer.
use crate::looping::{FrameLoop, PcmSource};
use rodio::Source;
mod section;
pub(crate) use section::{Boundary, TransportTicket};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

#[derive(Clone, Copy)]
pub(crate) struct SeekFrame {
    pub time: Duration,
    pub frame: usize,
}
#[derive(Clone, Copy)]
pub(crate) struct RenderFormat {
    pub source_rate: u32,
    pub output_rate: u32,
    pub frames: usize,
}
impl RenderFormat {
    fn duration_ns(self) -> u64 {
        (self.frames as u128 * 1_000_000_000 / u128::from(self.source_rate)) as u64
    }
}
#[derive(Clone, Copy)]
struct Settings {
    pad: Option<FrameLoop>,
    pad_serial: u64,
    censor: bool,
    censor_serial: u64,
    sequence: u64,
    rate: u32,
    neutral_rate: u32,
    sync_until: u64,
    paused: bool,
    region: Option<FrameLoop>,
    seek_serial: u64,
    pad_seek_serial: u64,
    seek_ns: u64,
    seek_units: u64,
    trigger_serial: u64,
    trigger_at: u64,
    trigger_units: u64,
    boundary: Boundary,
    section_jump: bool,
    scratch: bool,
    scratch_serial: u64,
    scratch_target: u64,
    external: bool,
    external_step: i64,
    external_generation: u64,
    external_command_ns: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RenderStamp {
    pub phase_units: u64,
    pub output_frame: u64,
}

/// One shared A/B launch gate per engine. 0 is idle, 1 means the audio thread
/// has opened the gate, and higher values encode a completed-frame deadline + 2.
#[derive(Default)]
pub(crate) struct BeatStart {
    slots: [AtomicU64; 2],
    transfer: AtomicU64,
}

struct Launch {
    deck: usize,
    gates: Arc<BeatStart>,
    clock: Arc<crate::render_bus::RenderClock>,
}

impl Launch {
    fn slot(&self) -> &AtomicU64 {
        &self.gates.slots[self.deck]
    }

    fn cancel(slot: &AtomicU64) {
        let armed = slot.load(Ordering::Acquire);
        if armed > 1 {
            // A cancellation cannot retroactively pause a deck that already launched.
            let _ = slot.compare_exchange(armed, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }
}

pub(crate) struct RenderControl {
    launch: std::sync::OnceLock<Launch>,
    pub(crate) stems: Arc<crate::stem_control::Control>,
    pad_start: AtomicUsize,
    pad_end: AtomicUsize,
    pad_token: AtomicUsize,
    pad_serial: AtomicU64,
    censor: AtomicBool,
    censor_serial: AtomicU64,
    scratch: AtomicBool,
    scratch_serial: AtomicU64,
    scratch_target: AtomicU64,
    external: AtomicBool,
    external_step: AtomicI64,
    external_expired: AtomicU64,
    external_generation: AtomicU64,
    external_command_ns: AtomicU64,
    external_clock_base: std::time::Instant,
    #[cfg(test)]
    external_test_now: AtomicU64,
    format: RenderFormat,
    sequence: AtomicU64,
    rate: AtomicU32,
    neutral_rate: AtomicU32,
    sync_until: AtomicU64,
    expired_command: AtomicU64,
    paused: AtomicBool,
    start: AtomicUsize,
    end: AtomicUsize,
    seek_serial: AtomicU64,
    pad_seek_serial: AtomicU64,
    seek_ns: AtomicU64,
    applied_seek: AtomicU64,
    seek_units: AtomicU64,
    trigger_serial: AtomicU64,
    completed_trigger: AtomicU64,
    completed_section_jump: AtomicU64,
    trigger_at: AtomicU64,
    trigger_units: AtomicU64,
    boundary: section::Command,
    section_jump: AtomicBool,
    phase_units: AtomicU64,
    stamp_sequence: AtomicU64,
    stamp_phase: AtomicU64,
    stamp_frame: AtomicU64,
    stamp_command: AtomicU64,
    previous_stamp_phase: AtomicU64,
    previous_stamp_frame: AtomicU64,
    previous_stamp_command: AtomicU64,
    stamp_clock: std::sync::OnceLock<std::sync::Weak<crate::render_bus::RenderClock>>,
    // A paused deck can temporarily drive the same output chain for scratching.
    pub output_enabled: AtomicBool,
    pub stopped: AtomicBool,
    last_sample: Arc<[AtomicU32; 2]>,
}
impl RenderControl {
    #[cfg(test)]
    pub fn new(
        rate: u32,
        playing: bool,
        region: Option<FrameLoop>,
        seek: SeekFrame,
        format: RenderFormat,
    ) -> Arc<Self> {
        Self::new_with_history(rate, playing, region, seek, format, None)
    }
    pub fn new_with_history(
        rate: u32,
        playing: bool,
        region: Option<FrameLoop>,
        seek: SeekFrame,
        format: RenderFormat,
        previous: Option<&Self>,
    ) -> Arc<Self> {
        assert!(format.source_rate > 0 && format.output_rate > 0);
        assert!(format.frames as u128 * u128::from(format.output_rate) <= u128::from(u64::MAX));
        Arc::new(Self {
            launch: std::sync::OnceLock::new(),
            // The same recording survives Keylock renderer replacement,
            // including while paused. A different track always starts clean.
            stems: previous.map_or_else(Arc::default, |old| old.stems.clone()),
            pad_start: AtomicUsize::new(0),
            pad_end: AtomicUsize::new(0),
            pad_token: AtomicUsize::new(0),
            pad_serial: AtomicU64::new(0),
            censor: AtomicBool::new(false),
            censor_serial: AtomicU64::new(0),
            scratch: AtomicBool::new(false),
            scratch_serial: AtomicU64::new(0),
            scratch_target: AtomicU64::new(0),
            external: AtomicBool::new(false),
            external_step: AtomicI64::new(0),
            external_expired: AtomicU64::new(u64::MAX),
            external_generation: AtomicU64::new(0),
            external_command_ns: AtomicU64::new(0),
            external_clock_base: std::time::Instant::now(),
            #[cfg(test)]
            external_test_now: AtomicU64::new(u64::MAX),
            format,
            sequence: AtomicU64::new(0),
            rate: AtomicU32::new(rate),
            neutral_rate: AtomicU32::new(rate),
            sync_until: AtomicU64::new(0),
            expired_command: AtomicU64::new(u64::MAX),
            paused: AtomicBool::new(!playing),
            start: AtomicUsize::new(region.map_or(0, |r| r.start)),
            end: AtomicUsize::new(region.map_or(0, |r| r.end)),
            seek_serial: AtomicU64::new(1),
            pad_seek_serial: AtomicU64::new(0),
            seek_ns: AtomicU64::new(seek.time.as_nanos() as u64),
            seek_units: AtomicU64::new(
                (seek.frame as u128 * u128::from(format.output_rate)) as u64,
            ),
            applied_seek: AtomicU64::new(0),
            trigger_serial: AtomicU64::new(0),
            completed_trigger: AtomicU64::new(0),
            completed_section_jump: AtomicU64::new(0),
            trigger_at: AtomicU64::new(0),
            trigger_units: AtomicU64::new(0),
            boundary: section::Command::default(),
            section_jump: AtomicBool::new(false),
            phase_units: AtomicU64::new(0),
            stamp_sequence: AtomicU64::new(0),
            stamp_phase: AtomicU64::new(0),
            stamp_frame: AtomicU64::new(0),
            stamp_command: AtomicU64::new(0),
            previous_stamp_phase: AtomicU64::new(0),
            previous_stamp_frame: AtomicU64::new(0),
            previous_stamp_command: AtomicU64::new(0),
            stamp_clock: std::sync::OnceLock::new(),
            output_enabled: AtomicBool::new(playing),
            stopped: AtomicBool::new(false),
            last_sample: previous.map_or_else(
                || Arc::new([const { AtomicU32::new(0) }; 2]),
                |old| Arc::clone(&old.last_sample),
            ),
        })
    }
    pub(crate) fn attach_beat_start(
        &self,
        deck: usize,
        gates: Arc<BeatStart>,
        clock: Arc<crate::render_bus::RenderClock>,
    ) {
        gates.drop_deck(deck);
        gates.slots[deck].store(0, Ordering::Release);
        Launch::cancel(&gates.slots[1 - deck]);
        let _ = self.launch.set(Launch { deck, gates, clock });
    }

    pub(crate) fn arm_beat_start(&self, frame: u64) -> bool {
        let Some(launch) = self.launch.get() else {
            return false;
        };
        let Some(deadline) = frame.checked_add(2) else {
            return false;
        };
        if self.output_enabled.load(Ordering::Acquire)
            || launch.gates.transfer.load(Ordering::Acquire) != 0
            || launch.clock.completed.load(Ordering::Acquire) >= frame
        {
            return false;
        }
        launch
            .slot()
            .compare_exchange(0, deadline, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(crate) fn pending_beat_start(&self) -> bool {
        self.launch
            .get()
            .is_some_and(|l| l.slot().load(Ordering::Acquire) > 1)
    }

    pub(crate) fn cancel_beat_start(&self) {
        if let Some(launch) = self.launch.get() {
            Launch::cancel(launch.slot());
        }
    }

    fn invalidate_beat_start(&self) {
        if let Some(launch) = self.launch.get() {
            launch.gates.cancel_transfer(launch.deck);
            self.materialize_transport();
            for slot in &launch.gates.slots {
                Launch::cancel(slot);
            }
        }
    }

    /// Called once per output frame, ahead of the EQ, meter and cue chain.
    /// No source frames advance while armed. Never catch up a missed launch late.
    pub(crate) fn enabled_for_frame(&self) -> bool {
        if let Some(launch) = self.launch.get() {
            if let Some(playing) = launch.transfer_for_frame() {
                return playing;
            }
        }
        if self.output_enabled.load(Ordering::Acquire) {
            return true;
        }
        let Some(launch) = self.launch.get() else {
            return false;
        };
        let slot = launch.slot();
        let armed = slot.load(Ordering::Acquire);
        if armed < 2 {
            return armed == 1;
        }
        let frame = launch.clock.completed.load(Ordering::Acquire);
        if frame < armed - 2 {
            return false;
        }
        let open = frame == armed - 2;
        slot.compare_exchange(armed, u64::from(open), Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            && open
    }

    // Single control-plane writer (the engine is !Send/!Sync). All payload fields are atomic.
    pub fn publish(
        &self,
        rate: u32,
        playing: bool,
        region: Option<FrameLoop>,
        seek: Option<SeekFrame>,
    ) {
        self.publish_guarded(rate, playing, region, seek, None);
    }
    pub fn publish_sync(
        &self,
        rate: u32,
        neutral_rate: u32,
        until: u64,
        playing: bool,
        region: Option<FrameLoop>,
    ) {
        self.publish_guarded(rate, playing, region, None, Some((neutral_rate, until)));
    }
    /// Publish only a source-position change, retaining the rate and its sync expiry.
    pub(crate) fn pad_seek(&self, seek: SeekFrame) {
        self.stems.invalidate_preview();
        self.invalidate_beat_start();
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.pad_end.store(0, Ordering::SeqCst);
        self.trigger_at.store(0, Ordering::SeqCst);
        self.seek_ns
            .store(seek.time.as_nanos() as u64, Ordering::SeqCst);
        self.seek_units.store(
            seek.frame as u64 * u64::from(self.format.output_rate),
            Ordering::SeqCst,
        );
        let serial = self
            .seek_serial
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        self.pad_seek_serial.store(serial, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    pub fn cancel_trigger(&self) {
        self.invalidate_beat_start();
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.trigger_at.store(0, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    /// Currently held roll/slice on the control thread, or zero after cancellation or EOF.
    pub(crate) fn active_pad_token(&self) -> usize {
        if self.pad_end.load(Ordering::SeqCst) == 0
            || self.stopped.load(Ordering::Acquire)
            || self.current_units()
                >= self.format.frames as u128 * u128::from(self.format.output_rate)
        {
            return 0;
        }
        self.pad_token.load(Ordering::SeqCst)
    }

    pub(crate) fn held_pad(&self, token: usize, region: Option<FrameLoop>) {
        if region.is_none() && self.pad_token.load(Ordering::SeqCst) != token {
            return;
        }
        self.stems.invalidate_preview();
        if region.is_some() {
            self.invalidate_beat_start();
            if self.boundary.frame_pending() && self.trigger_pending() {
                self.cancel_trigger();
            }
        }
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.pad_token.store(token, Ordering::SeqCst);
        // A release and a new press can both land between two audio frames.
        if region.is_some() {
            self.pad_serial.fetch_add(1, Ordering::SeqCst);
        }
        self.pad_start
            .store(region.map_or(0, |r| r.start), Ordering::SeqCst);
        self.pad_end
            .store(region.map_or(0, |r| r.end), Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    /// Control-plane query. A consumed trigger is acknowledged once per execution;
    /// cancellation leaves no pending trigger even before the renderer observes it.
    pub fn trigger_pending(&self) -> bool {
        self.launch.get().is_some_and(Launch::transfer_pending)
            || self.trigger_at.load(Ordering::SeqCst) != 0
                && self.completed_trigger.load(Ordering::Acquire)
                    != self.trigger_serial.load(Ordering::SeqCst)
    }
    /// Single control-plane writer; signed source-time motion, no audio-thread allocation.
    pub fn scratch_touch(&self, held: bool) {
        self.stems.invalidate_preview();
        self.invalidate_beat_start();
        let target = if !held && self.scratching() && !self.external.load(Ordering::SeqCst) {
            self.scratch_target.load(Ordering::SeqCst)
        } else {
            self.current_units() as u64
        };
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.scratch.store(held, Ordering::SeqCst);
        self.pad_end.store(0, Ordering::SeqCst);
        self.external.store(false, Ordering::SeqCst);
        if held {
            self.external_generation.fetch_add(1, Ordering::SeqCst);
        }
        self.scratch_target.store(target, Ordering::SeqCst);
        self.scratch_serial.fetch_add(1, Ordering::SeqCst);
        self.trigger_at.store(0, Ordering::SeqCst);
        if !held {
            self.seek_units.store(target, Ordering::SeqCst);
            self.seek_ns.store(
                self.time_at(u128::from(target)).as_nanos() as u64,
                Ordering::SeqCst,
            );
            self.seek_serial.fetch_add(1, Ordering::SeqCst);
        }
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    /// Accumulate relative source time; clamp to the loaded PCM, not loop bounds.
    pub fn scratch_move(&self, source_seconds: f64) {
        let target = self.scratch_target.load(Ordering::SeqCst) as f64
            + source_seconds
                * f64::from(self.format.source_rate)
                * f64::from(self.format.output_rate);
        let end = self.format.frames as u64 * u64::from(self.format.output_rate);
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.scratch_target
            .store(target.clamp(0., end as f64) as u64, Ordering::SeqCst);
        self.scratch_serial.fetch_add(1, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    /// Control-plane touch state, independent of the transport pause flag.
    pub fn scratching(&self) -> bool {
        self.scratch.load(Ordering::SeqCst)
    }
    /// Absolute DVS anchor and continuous signed velocity; no source replacement.
    /// Called by the sole control-plane writer after validating DVS ownership.
    #[cfg(any(feature = "dvs-xwax", test))]
    pub fn external_position(&self, seconds: f64, speed: f64) {
        self.stems.invalidate_preview();
        let end = self.format.frames as u64 * u64::from(self.format.output_rate);
        let target =
            seconds * f64::from(self.format.source_rate) * f64::from(self.format.output_rate);
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.scratch_target
            .store(target.clamp(0., end as f64) as u64, Ordering::SeqCst);
        self.external.store(true, Ordering::SeqCst);
        self.pad_end.store(0, Ordering::SeqCst);
        self.external_command_ns
            .store(self.external_now(), Ordering::SeqCst);
        self.external_step.store(
            (speed * f64::from(self.format.source_rate)).round() as i64,
            Ordering::SeqCst,
        );
        self.scratch_serial.fetch_add(1, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    pub fn external_active(&self) -> bool {
        self.scratching() && self.external.load(Ordering::SeqCst)
    }
    #[cfg(any(feature = "dvs-xwax", test))]
    pub fn external_expired(&self) -> bool {
        self.external_active()
            && self.external_expired.load(Ordering::Acquire)
                == self.external_generation.load(Ordering::SeqCst)
    }
    #[cfg(feature = "dvs-xwax")]
    pub fn external_speed(&self) -> Option<f64> {
        (self.external_active() && !self.external_expired()).then(|| {
            self.external_step.load(Ordering::SeqCst) as f64 / f64::from(self.format.source_rate)
        })
    }
    fn external_now(&self) -> u64 {
        #[cfg(test)]
        {
            let now = self.external_test_now.load(Ordering::Relaxed);
            if now != u64::MAX {
                return now;
            }
        }
        self.external_clock_base
            .elapsed()
            .as_nanos()
            .min(u128::from(u64::MAX)) as u64
    }
    #[cfg(test)]
    pub fn test_external_time(&self, nanoseconds: u64) {
        self.external_test_now.store(nanoseconds, Ordering::Relaxed);
    }
    /// Stop only our external overlay, preserving a later manual takeover.
    #[cfg(any(feature = "dvs-xwax", test))]
    pub fn external_cancel(&self) {
        if self.external_active() {
            let target = self.current_units() as u64;
            self.sequence.fetch_add(1, Ordering::SeqCst);
            self.scratch.store(false, Ordering::SeqCst);
            self.scratch_target.store(target, Ordering::SeqCst);
            self.external.store(false, Ordering::SeqCst);
            self.paused.store(true, Ordering::SeqCst);
            self.scratch_serial.fetch_add(1, Ordering::SeqCst);
            self.trigger_at.store(0, Ordering::SeqCst);
            self.seek_units.store(target, Ordering::SeqCst);
            self.seek_ns.store(
                self.time_at(u128::from(target)).as_nanos() as u64,
                Ordering::SeqCst,
            );
            self.seek_serial.fetch_add(1, Ordering::SeqCst);
            self.sequence.fetch_add(1, Ordering::SeqCst);
        }
    }
    /// Momentary reverse overlay; the published source timeline keeps moving forward.
    pub fn censor(&self, held: bool) {
        if self.censoring() == held {
            return;
        }
        self.stems.invalidate_preview();
        self.invalidate_beat_start();
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.censor.store(held, Ordering::SeqCst);
        self.pad_end.store(0, Ordering::SeqCst);
        if held {
            self.censor_serial.fetch_add(1, Ordering::SeqCst);
        }
        self.trigger_at.store(0, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    pub fn censoring(&self) -> bool {
        self.censor.load(Ordering::SeqCst)
    }
    pub fn schedule_trigger(&self, at_frame: usize, target_frame: usize) {
        self.schedule_jump(at_frame, target_frame, false);
    }
    pub(crate) fn schedule_section_jump(&self, at_frame: usize, target_frame: usize) -> u64 {
        self.schedule_jump(at_frame, target_frame, true)
    }
    pub(crate) fn section_jump_status(&self, serial: u64) -> crate::playback::SectionJumpStatus {
        use crate::playback::SectionJumpStatus;
        if self.completed_section_jump.load(Ordering::Acquire) == serial {
            SectionJumpStatus::Executed
        } else if self.boundary.missed(serial) || self.stopped.load(Ordering::Acquire) {
            SectionJumpStatus::Cancelled
        } else if self.trigger_serial.load(Ordering::SeqCst) == serial
            && self.trigger_at.load(Ordering::SeqCst) != 0
        {
            SectionJumpStatus::Pending
        } else {
            SectionJumpStatus::Cancelled
        }
    }
    fn schedule_jump(&self, at_frame: usize, target_frame: usize, section: bool) -> u64 {
        self.schedule_action(at_frame, target_frame, section, Boundary::default())
    }

    pub(crate) fn schedule_action(
        &self,
        at_frame: usize,
        target_frame: usize,
        section: bool,
        boundary: Boundary,
    ) -> u64 {
        self.invalidate_beat_start();
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.boundary.write(boundary);
        self.section_jump.store(section, Ordering::SeqCst);
        self.pad_end.store(0, Ordering::SeqCst);
        self.trigger_at.store(
            at_frame as u64 * u64::from(self.format.output_rate),
            Ordering::SeqCst,
        );
        self.trigger_units.store(
            target_frame as u64 * u64::from(self.format.output_rate),
            Ordering::SeqCst,
        );
        let serial = self
            .trigger_serial
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        self.sequence.fetch_add(1, Ordering::SeqCst);
        serial
    }
    fn publish_guarded(
        &self,
        rate: u32,
        playing: bool,
        region: Option<FrameLoop>,
        seek: Option<SeekFrame>,
        expiry: Option<(u32, u64)>,
    ) {
        self.invalidate_beat_start();
        if seek.is_some()
            || self.start.load(Ordering::SeqCst) != region.map_or(0, |r| r.start)
            || self.end.load(Ordering::SeqCst) != region.map_or(0, |r| r.end)
        {
            self.stems.invalidate_preview();
        }
        let target = seek
            .map(|s| {
                (
                    s.time,
                    s.frame as u128 * u128::from(self.format.output_rate),
                )
            })
            .or_else(|| {
                let current = self.read(None).expect("Sole control-plane writer");
                if current.region == region {
                    return None;
                }
                let phase = self.current_units();
                let mapped = wrap_units(phase, region, self.format);
                (mapped != phase).then(|| (self.time_at(mapped), mapped))
            });
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.scratch.store(false, Ordering::SeqCst);
        self.external.store(false, Ordering::SeqCst);
        self.censor.store(false, Ordering::SeqCst);
        if !playing || region.is_some() || seek.is_some() {
            self.pad_end.store(0, Ordering::SeqCst);
        }
        self.trigger_at.store(0, Ordering::SeqCst);
        self.rate.store(rate, Ordering::SeqCst);
        self.neutral_rate
            .store(expiry.map_or(rate, |e| e.0), Ordering::SeqCst);
        self.sync_until
            .store(expiry.map_or(0, |e| e.1), Ordering::SeqCst);
        self.paused.store(!playing, Ordering::SeqCst);
        if let Some(launch) = self.launch.get() {
            // Transfer a completed launch back to the ordinary transport flags
            // on its next control command. The audio thread never writes them.
            if launch.slot().load(Ordering::Acquire) == 1 {
                self.output_enabled.store(playing, Ordering::Release);
                launch.slot().store(0, Ordering::Release);
            }
        }
        self.start
            .store(region.map_or(0, |r| r.start), Ordering::SeqCst);
        self.end
            .store(region.map_or(0, |r| r.end), Ordering::SeqCst);
        if let Some((time, units)) = target {
            self.seek_ns.store(time.as_nanos() as u64, Ordering::SeqCst);
            self.seek_units.store(units as u64, Ordering::SeqCst);
            self.seek_serial.fetch_add(1, Ordering::SeqCst);
        }
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    fn read(&self, previous: Option<u64>) -> Option<Settings> {
        let first = self.sequence.load(Ordering::SeqCst);
        if first & 1 != 0 || previous == Some(first) {
            return None;
        }
        let end = self.end.load(Ordering::SeqCst);
        let pad_end = self.pad_end.load(Ordering::SeqCst);
        let settings = Settings {
            pad_serial: self.pad_serial.load(Ordering::SeqCst),
            pad: (pad_end != 0).then(|| FrameLoop {
                start: self.pad_start.load(Ordering::SeqCst),
                end: pad_end,
            }),
            censor: self.censor.load(Ordering::SeqCst),
            censor_serial: self.censor_serial.load(Ordering::SeqCst),
            sequence: first,
            rate: self.rate.load(Ordering::SeqCst),
            neutral_rate: self.neutral_rate.load(Ordering::SeqCst),
            sync_until: self.sync_until.load(Ordering::SeqCst),
            paused: self.is_paused(),
            region: (end != 0).then(|| FrameLoop {
                start: self.start.load(Ordering::SeqCst),
                end,
            }),
            seek_serial: self.seek_serial.load(Ordering::SeqCst),
            pad_seek_serial: self.pad_seek_serial.load(Ordering::SeqCst),
            seek_ns: self.seek_ns.load(Ordering::SeqCst),
            seek_units: self.seek_units.load(Ordering::SeqCst),
            trigger_serial: self.trigger_serial.load(Ordering::SeqCst),
            trigger_at: self.trigger_at.load(Ordering::SeqCst),
            trigger_units: self.trigger_units.load(Ordering::SeqCst),
            boundary: self.boundary.read(),
            section_jump: self.section_jump.load(Ordering::SeqCst),
            scratch: self.scratch.load(Ordering::SeqCst),
            scratch_serial: self.scratch_serial.load(Ordering::SeqCst),
            scratch_target: self.scratch_target.load(Ordering::SeqCst),
            external: self.external.load(Ordering::SeqCst),
            external_step: self.external_step.load(Ordering::SeqCst),
            external_generation: self.external_generation.load(Ordering::SeqCst),
            external_command_ns: self.external_command_ns.load(Ordering::SeqCst),
        };
        // Do not spin on the real-time path: an overlapping command is retried next frame.
        (self.sequence.load(Ordering::SeqCst) == first).then_some(settings)
    }
    /// One bounded read: overlapping render publication or a pending command returns None.
    pub fn rendered_stamp(&self) -> Option<RenderStamp> {
        let first = self.stamp_sequence.load(Ordering::SeqCst);
        if first == 0 || first & 1 != 0 || self.stopped.load(Ordering::Acquire) {
            return None;
        }
        let latest = RenderStamp {
            phase_units: self.stamp_phase.load(Ordering::SeqCst),
            output_frame: self.stamp_frame.load(Ordering::SeqCst),
        };
        let latest_command = self.stamp_command.load(Ordering::SeqCst);
        let previous = RenderStamp {
            phase_units: self.previous_stamp_phase.load(Ordering::SeqCst),
            output_frame: self.previous_stamp_frame.load(Ordering::SeqCst),
        };
        let previous_command = self.previous_stamp_command.load(Ordering::SeqCst);
        if self.stamp_sequence.load(Ordering::SeqCst) != first
            || self.sequence.load(Ordering::SeqCst) != latest_command
        {
            return None;
        }
        let completed = self
            .stamp_clock
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map_or(latest.output_frame, |clock| {
                clock.completed.load(Ordering::Acquire)
            });
        if latest.output_frame <= completed {
            Some(latest)
        } else {
            (previous.output_frame != 0
                && previous.output_frame <= completed
                && previous_command == latest_command)
                .then_some(previous)
        }
    }
    /// An explicit seek to the end pauses output, but its final frame still needs a render stamp.
    pub(crate) fn pending_terminal_seek(&self) -> bool {
        let command = self.sequence.load(Ordering::SeqCst);
        let end = self.format.frames as u64 * u64::from(self.format.output_rate);
        command & 1 == 0
            && self.seek_units.load(Ordering::SeqCst) == end
            && self.seek_serial.load(Ordering::SeqCst) != self.applied_seek.load(Ordering::Acquire)
            && self.paused.load(Ordering::SeqCst)
            && self.sequence.load(Ordering::SeqCst) == command
    }
    pub fn stamped_position(&self, stamp: RenderStamp) -> Duration {
        self.time_at(u128::from(stamp.phase_units))
    }
    fn current_units(&self) -> u128 {
        let requested = self.seek_serial.load(Ordering::Acquire);
        let phase = if self.applied_seek.load(Ordering::Acquire) != requested {
            u128::from(self.seek_units.load(Ordering::Relaxed))
        } else {
            u128::from(self.phase_units.load(Ordering::Relaxed))
        };
        let region = self.read(None).and_then(|s| {
            if s.scratch {
                None
            } else if s.trigger_at != 0
                && s.boundary.frame != 0
                && self.completed_section_jump.load(Ordering::Acquire) == s.trigger_serial
            {
                s.boundary.region
            } else {
                s.region
            }
        });
        wrap_units(phase, region, self.format)
    }
    pub fn sync_expired(&self) -> bool {
        self.sync_until.load(Ordering::SeqCst) != 0
            && self.expired_command.load(Ordering::SeqCst) == self.sequence.load(Ordering::SeqCst)
    }
    pub fn command_version(&self) -> u64 {
        self.sequence.load(Ordering::SeqCst)
    }
    pub fn is_paused(&self) -> bool {
        if let Some(playing) = self.launch.get().and_then(Launch::transport_override) {
            return !playing;
        }
        self.paused.load(Ordering::SeqCst)
            && !self
                .launch
                .get()
                .is_some_and(|l| l.slot().load(Ordering::Acquire) == 1)
    }
    pub fn frame(&self) -> usize {
        (self.current_units() / u128::from(self.format.output_rate)) as usize
    }
    fn time_at(&self, units: u128) -> Duration {
        let ns = (units * 1_000_000_000)
            .div_ceil(u128::from(self.format.source_rate) * u128::from(self.format.output_rate));
        Duration::from_nanos((ns as u64).min(self.format.duration_ns()))
    }
    pub fn position(&self) -> Duration {
        if let Some(settings) = self.read(None) {
            if self.applied_seek.load(Ordering::Acquire) != settings.seek_serial {
                return Duration::from_nanos(settings.seek_ns);
            }
        }
        self.time_at(self.current_units())
    }
}

fn wrap_units(phase: u128, region: Option<FrameLoop>, format: RenderFormat) -> u128 {
    if let Some(region) = region {
        let start = region.start as u128 * u128::from(format.output_rate);
        let end = region.end as u128 * u128::from(format.output_rate);
        if phase < start {
            start
        } else if phase < end {
            phase
        } else {
            start + (phase - start) % (end - start)
        }
    } else {
        phase.min(format.frames as u128 * u128::from(format.output_rate))
    }
}

/// Interleaved PCM channels share a source position for the whole output frame.
#[derive(Default)]
struct PcmRead {
    frame: usize,
    next: usize,
    fraction: f64,
}

impl PcmRead {
    fn new(phase: u64, rate: u32, frames: usize, region: Option<FrameLoop>) -> Self {
        let frame = (phase / u64::from(rate)) as usize;
        let following = frame + 1;
        let next = match region {
            Some(region) if following >= region.end => region.start,
            Some(_) => following,
            None => following.min(frames - 1),
        };
        let fraction = (phase % u64::from(rate)) as f64 / f64::from(rate);
        Self {
            frame,
            next,
            fraction,
        }
    }

    fn sample(&self, samples: &PcmSource, channel: u16) -> f32 {
        let a = f64::from(samples.sample_at(self.frame, channel));
        let b = f64::from(samples.sample_at(self.next, channel));
        (a + (b - a) * self.fraction) as f32
    }
}

/// Both heads advance for 12 ms of output time. The first mixed frame is entirely
/// the outgoing passage, the last entirely the selected target.
pub(crate) fn section_jump_fade_frames(output_rate: u32) -> u32 {
    (u64::from(output_rate) * 12 / 1000).max(2) as u32
}

#[derive(Clone, Copy)]
struct SectionFade {
    phase: u128,
    elapsed: u32,
    frames: u32,
}
impl SectionFade {
    fn blend(self, outgoing: f32, incoming: f32) -> f32 {
        let weight = self.elapsed as f32 / (self.frames - 1) as f32;
        outgoing * (1. - weight) + incoming * weight
    }
    fn advance(&mut self, source_step: u32) -> bool {
        self.phase += u128::from(source_step);
        self.elapsed += 1;
        self.elapsed >= self.frames
    }
}

struct Handoff {
    previous: Arc<RenderControl>,
    offsets: [f32; 2],
    elapsed: u32,
    frames: u32,
    seek_serial: u64,
}
pub(crate) struct DeckRenderer {
    stem_reader: crate::stem_control::Reader,
    pad_phase: u128,
    pad_fade: u32,
    pad_seek_fading: bool,
    section_fade: Option<SectionFade>,
    censor_serial: u64,
    // Audible reverse head is private to the render thread. `phase` stays authoritative.
    reverse_phase: u128,
    reverse_exhausted: bool,
    scratch_serial: u64,
    scratch_remaining: u32,
    external_live: bool,
    external_clock_remaining: u8,
    external_anchor_ns: u64,
    external_frames: u64,
    external_error: i128,
    external_correction: u32,
    external_fade: u32,
    external_fade_frames: u32,
    external_offsets: [f32; 2],
    handoff: Option<Handoff>,
    keylock: Option<Arc<drdj_keylock::PreparedKeylock>>,
    keylock_rate: u32,
    micro: drdj_keylock::micro::MicroStretch,
    keylock_frame: [f32; 2],
    pcm_read: PcmRead,
    end_units: u128,
    samples: PcmSource,
    control: Arc<RenderControl>,
    settings: Settings,
    output_channels: u16,
    output_rate: u32,
    channel: u16,
    // Source-frame position * output_rate. Integer accumulation avoids repeated-rate drift.
    phase: u128,
    applied_seek: u64,
    applied_trigger: u64,
    clock: Option<Arc<crate::render_bus::RenderClock>>,
}
impl DeckRenderer {
    pub fn new(samples: PcmSource, control: Arc<RenderControl>, channels: u16, rate: u32) -> Self {
        assert!(channels > 0 && rate > 0);
        let settings = control
            .read(None)
            .expect("Renderer is constructed by the sole writer");
        assert_eq!(control.format.source_rate, samples.sample_rate());
        assert_eq!(control.format.output_rate, rate);
        assert_eq!(control.format.frames, samples.frames());
        Self {
            stem_reader: crate::stem_control::Reader::for_control(rate, &control.stems),
            censor_serial: 0,
            reverse_phase: 0,
            pad_phase: settings
                .pad
                .map_or(0, |r| r.start as u128 * u128::from(rate)),
            pad_fade: if settings.pad.is_some() {
                (rate / 200).max(2)
            } else {
                0
            },
            pad_seek_fading: false,
            reverse_exhausted: false,
            scratch_serial: 0,
            scratch_remaining: 0,
            external_live: false,
            external_clock_remaining: 0,
            external_anchor_ns: 0,
            external_frames: 0,
            external_error: 0,
            external_correction: 0,
            external_fade: 0,
            external_fade_frames: (rate / 200).max(2),
            external_offsets: [0.; 2],
            handoff: None,
            section_fade: None,
            keylock: None,
            keylock_rate: rate,
            micro: drdj_keylock::micro::MicroStretch::new(rate),
            keylock_frame: [0.; 2],
            pcm_read: PcmRead::default(),
            end_units: control.format.frames as u128 * u128::from(rate),
            samples,
            control,
            settings,
            output_channels: channels,
            output_rate: rate,
            channel: 0,
            phase: 0,
            applied_seek: 0,
            applied_trigger: 0,
            clock: None,
        }
    }
    /// Five-ms dezipper: retain the small old control, never its decoded PCM.
    pub fn with_handoff(mut self, previous: Option<Arc<RenderControl>>) -> Self {
        self.handoff = previous.map(|previous| Handoff {
            previous,
            offsets: [0.; 2],
            elapsed: 0,
            frames: (self.output_rate / 200).max(2),
            seek_serial: self.settings.seek_serial,
        });
        self
    }
    pub fn with_keylock(mut self, clip: Option<(Arc<drdj_keylock::PreparedKeylock>, u32)>) -> Self {
        if let Some((clip, rate)) = clip {
            self.keylock = Some(clip);
            self.keylock_rate = rate;
        }
        self
    }
    pub fn with_clock(mut self, clock: Arc<crate::render_bus::RenderClock>) -> Self {
        let _ = self.control.stamp_clock.set(Arc::downgrade(&clock));
        self.clock = Some(clock);
        self
    }
    fn publish_stamp(&self) {
        let Some(clock) = &self.clock else {
            return;
        };
        // The bus increments completed only after this full frame returns from its inner mixer.
        let frame = clock.completed.load(Ordering::Acquire).wrapping_add(1);
        self.control.stamp_sequence.fetch_add(1, Ordering::SeqCst);
        let previous_frame = self.control.stamp_frame.load(Ordering::SeqCst);
        if previous_frame != 0
            && previous_frame < frame
            && previous_frame <= clock.completed.load(Ordering::Acquire)
        {
            self.control.previous_stamp_phase.store(
                self.control.stamp_phase.load(Ordering::SeqCst),
                Ordering::SeqCst,
            );
            self.control
                .previous_stamp_frame
                .store(previous_frame, Ordering::SeqCst);
            self.control.previous_stamp_command.store(
                self.control.stamp_command.load(Ordering::SeqCst),
                Ordering::SeqCst,
            );
        }
        self.control
            .stamp_phase
            .store(self.phase as u64, Ordering::SeqCst);
        self.control.stamp_frame.store(frame, Ordering::SeqCst);
        self.control
            .stamp_command
            .store(self.settings.sequence, Ordering::SeqCst);
        self.control.stamp_sequence.fetch_add(1, Ordering::SeqCst);
    }
    fn wrap(&self, phase: u128) -> u128 {
        wrap_units(phase, self.settings.region, self.control.format)
    }
    fn publish_position(&self) {
        self.control
            .phase_units
            .store(self.phase as u64, Ordering::Relaxed);
        self.control
            .applied_seek
            .store(self.applied_seek, Ordering::Release);
    }
    fn prepare_frame(&mut self) {
        let prior_pad = self.settings.pad;
        let prior_pad_serial = self.settings.pad_serial;
        let prior_seek = self.applied_seek;
        let prior_paused = self.settings.paused;
        let prior_phase = self.phase;
        let prior_censor = self.settings.censor;
        let prior_external = self.settings.external;
        let prior_external_generation = self.settings.external_generation;
        // A scheduled launch opens the output gate without a UI command.
        let opening = self.settings.paused && !self.control.is_paused();
        let previous = (!opening).then_some(self.settings.sequence);
        if let Some(settings) = self.control.read(previous) {
            self.settings = settings;
        }
        let settings = self.settings;
        if settings.pad != prior_pad
            || (settings.pad.is_some() && settings.pad_serial != prior_pad_serial)
        {
            self.pad_phase = settings
                .pad
                .map_or(0, |r| r.start as u128 * u128::from(self.output_rate));
            self.pad_fade = self.external_fade_frames;
            self.pad_seek_fading = false;
            self.micro.reset();
        }
        // Only a direct pad seek owns this ramp. A newer seek may have overtaken
        // the command before the audio thread observed its target.
        if self.pad_seek_fading
            && (settings.seek_serial != prior_seek
                || settings.paused
                || settings.scratch
                || settings.censor
                || settings.external
                || settings.region.is_some())
        {
            self.pad_fade = 0;
            self.pad_seek_fading = false;
        }
        if settings.paused
            || settings.scratch
            || settings.external
            || settings.censor
            || settings.seek_serial != prior_seek
        {
            self.section_fade = None;
        }
        if settings.scratch_serial != self.scratch_serial {
            self.scratch_serial = settings.scratch_serial;
            if settings.external && settings.scratch {
                let now = self.control.external_now();
                let fresh_generation =
                    !prior_external || prior_external_generation != settings.external_generation;
                if fresh_generation {
                    self.external_anchor_ns = now;
                    self.external_frames = 0;
                }
                // Predict the incoming anchor at this output frame, including
                // frames rendered ahead in a large native output callback.
                let render_ns = i128::from(self.external_anchor_ns)
                    + i128::from(self.external_frames) * 1_000_000_000
                        / i128::from(self.output_rate);
                let delta_ns = render_ns - i128::from(settings.external_command_ns);
                let prediction =
                    (delta_ns as f64 * settings.external_step as f64 * f64::from(self.output_rate)
                        / 1_000_000_000.0)
                        .round() as i128;
                let end =
                    i128::from(self.control.format.frames as u64) * i128::from(self.output_rate);
                let target = (i128::from(settings.scratch_target) + prediction).clamp(0, end);
                let error = target - self.phase as i128;
                let jump_limit =
                    i128::from(self.control.format.source_rate) * i128::from(self.output_rate) / 40;
                let revoked = self.control.external_expired.load(Ordering::Acquire)
                    == settings.external_generation;
                self.external_live =
                    !revoked && now.saturating_sub(settings.external_command_ns) < 50_000_000;
                self.external_clock_remaining = 0;
                if !self.external_live {
                    self.control
                        .external_expired
                        .store(settings.external_generation, Ordering::Release);
                    self.external_correction = 0;
                    self.external_error = 0;
                } else if fresh_generation || error.abs() > jump_limit {
                    // Needle jumps seek directly; blend from the prior output
                    // sample rather than sweeping intervening track contents.
                    self.phase = target as u128;
                    self.external_error = 0;
                    self.external_correction = 0;
                    self.external_fade = self.external_fade_frames;
                } else {
                    self.external_error = error;
                    self.external_correction = (self.output_rate / 200).max(1);
                }
            } else {
                self.scratch_remaining = (self.output_rate / 30).max(1);
                self.external_live = false;
                self.external_fade = 0;
            }
        }
        if settings.external
            && settings.scratch
            && self.external_live
            && self.external_clock_remaining == 0
        {
            self.external_clock_remaining = 64;
            if self
                .control
                .external_now()
                .saturating_sub(settings.external_command_ns)
                >= 50_000_000
            {
                self.external_live = false;
                self.control
                    .external_expired
                    .store(settings.external_generation, Ordering::Release);
            }
        }
        if self.applied_seek != settings.seek_serial {
            if let Some(handoff) = &mut self.handoff {
                if settings.seek_serial != handoff.seek_serial {
                    handoff.elapsed = handoff.frames;
                }
            }
            if !settings.external || !settings.scratch {
                self.phase = u128::from(settings.seek_units);
            }
            if settings.seek_serial == settings.pad_seek_serial
                && !prior_paused
                && !settings.paused
                && !settings.scratch
                && !settings.external
                && !settings.censor
                && settings.pad.is_none()
                && settings.region.is_none()
                && self.phase < self.end_units
            {
                self.pad_fade = self.external_fade_frames;
                self.pad_seek_fading = true;
            }
            self.applied_seek = settings.seek_serial;
        }
        if !settings.paused
            && !settings.scratch
            && settings.trigger_at != 0
            && self.applied_trigger != settings.trigger_serial
            && self.trigger_due(settings)
        {
            if self.pad_seek_fading {
                self.pad_fade = 0;
                self.pad_seek_fading = false;
            }
            if settings.boundary.frame == 0
                || settings.boundary.jump
                || settings.boundary.region != self.settings.region
            {
                self.control.stems.invalidate_preview();
            }
            if settings.boundary.frame == 0 || settings.boundary.jump {
                self.section_fade = settings.section_jump.then_some(SectionFade {
                    phase: self.phase,
                    elapsed: 0,
                    frames: section_jump_fade_frames(self.output_rate),
                });
                self.phase = u128::from(settings.trigger_units);
            }
            let mut applied = true;
            if settings.boundary.frame != 0 {
                self.settings.region = settings.boundary.region;
                if settings.boundary.stems != 0 {
                    applied = self
                        .control
                        .stems
                        .apply_section_mutes(settings.boundary.stems)
                        || settings.boundary.jump;
                }
            }
            self.applied_trigger = settings.trigger_serial;
            self.publish_position();
            if !applied {
                self.control.boundary.mark_missed(settings.trigger_serial);
            } else if settings.section_jump {
                self.control
                    .completed_section_jump
                    .store(settings.trigger_serial, Ordering::Release);
            }
            self.control
                .completed_trigger
                .store(settings.trigger_serial, Ordering::Release);
        }
        if !settings.scratch {
            self.phase = self.wrap(self.phase);
        }
        if settings.censor != prior_censor || settings.censor_serial != self.censor_serial {
            self.censor_serial = settings.censor_serial;
            self.reverse_phase = self.phase;
            self.reverse_exhausted = false;
            self.micro.reset();
        }
        if self.phase != prior_phase || self.applied_seek != prior_seek {
            self.micro.reset();
            self.publish_position();
        }
    }
}
impl Iterator for DeckRenderer {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.channel == 0 {
            self.prepare_frame();
        }
        let expired = self.settings.sync_until != 0
            && self.clock.as_ref().is_some_and(|clock| {
                clock.completed.load(Ordering::Acquire) >= self.settings.sync_until
            });
        let applied_rate = if expired {
            self.control
                .expired_command
                .store(self.settings.sequence, Ordering::SeqCst);
            self.settings.neutral_rate
        } else {
            self.settings.rate
        };
        let end = self.end_units;
        let scratch = self.settings.scratch;
        let censor = self.settings.censor && !scratch;
        let pad = self.settings.pad.filter(|_| !scratch && !censor);
        let audible_phase = if pad.is_some() {
            self.pad_phase
        } else if censor {
            self.reverse_phase
        } else {
            self.phase
        };
        let scratch_moving = scratch
            && if self.settings.external {
                self.external_live
                    && self.settings.external_step != 0
                    && !(self.settings.external_step < 0 && self.phase == 0)
            } else {
                self.scratch_remaining > 0 && self.phase != u128::from(self.settings.scratch_target)
            };
        let paused = if scratch {
            !scratch_moving
        } else {
            self.settings.paused
        };
        let finished = (scratch || self.settings.region.is_none()) && self.phase >= end;
        if self.channel == 0 {
            let audible = !paused && !finished && !(censor && self.reverse_exhausted);
            let position = audible_phase as f64 / f64::from(self.output_rate);
            let region = pad.or(self.settings.region);
            let locked = self.keylock.as_ref().filter(|_| !scratch);
            let mut master = drdj_keylock::micro::Head::direct(position);
            if let Some(clip) = locked.filter(|_| audible && !censor) {
                let read = |frame: f64, channel| {
                    let frame = region.map_or(frame, |r| {
                        r.start as f64
                            + (frame - r.start as f64).rem_euclid((r.end - r.start) as f64)
                    });
                    clip.sample_at_source(frame, channel)
                };
                master = self.micro.head(
                    position,
                    f64::from(self.keylock_rate) / f64::from(self.output_rate),
                    applied_rate != self.keylock_rate,
                    self.samples.channels(),
                    read,
                );
                self.keylock_frame = master.read(self.samples.channels(), read);
            }
            if self.control.stems.has_samples() {
                let center = audible_phase as f64 * f64::from(crate::stem_control::RATE)
                    / (f64::from(self.output_rate) * f64::from(self.samples.sample_rate()));
                let heads = match locked {
                    Some(clip) if audible => crate::stem_control::ReadHeads::locked(
                        center,
                        master,
                        clip,
                        self.samples.sample_rate(),
                        if censor { None } else { region },
                    ),
                    _ => crate::stem_control::ReadHeads::from(center).with_loop(
                        self.samples.sample_rate(),
                        if scratch || censor { None } else { region },
                    ),
                };
                self.stem_reader.begin(&self.control.stems, heads, audible);
            }
        }
        let value = if paused || finished || (censor && self.reverse_exhausted) {
            0.
        } else {
            // Match Rodio's channel mapping: discard surplus inputs, duplicate mono to stereo,
            // and zero-fill other additional outputs. Device/headphone routing is separate.
            let input_channel = if self.channel < self.samples.channels() {
                Some(self.channel)
            } else if self.channel == 1 && self.samples.channels() == 1 {
                Some(0)
            } else {
                None
            };
            input_channel.map_or(0., |channel| {
                if let Some(clip) = self.keylock.as_ref().filter(|_| !scratch) {
                    if censor {
                        return clip.sample_at_source(
                            audible_phase as f64 / f64::from(self.output_rate),
                            channel,
                        );
                    }
                    return self.keylock_frame[usize::from(channel)];
                }
                if self.channel == 0 {
                    // The format bounds the normal, reverse and scratch heads to
                    // u64 units. Keep additions and loop overshoot in u128.
                    self.pcm_read = PcmRead::new(
                        audible_phase as u64,
                        self.output_rate,
                        self.control.format.frames,
                        if scratch {
                            None
                        } else {
                            pad.or(self.settings.region)
                        },
                    );
                }
                self.pcm_read.sample(&self.samples, channel)
            })
        };
        let mut value = value;
        if self.stem_reader.blend > 0. && self.channel < 2 {
            value += self.stem_reader.blend
                * (self.stem_reader.frame[usize::from(self.channel)] - value);
        }
        if let Some(fade) = self.section_fade {
            let inputs = self.samples.channels();
            let channel = if inputs == 1 && self.channel == 1 {
                0
            } else {
                self.channel
            };
            if channel < inputs {
                let pos = fade.phase as f64 / f64::from(self.output_rate);
                let i = pos as usize;
                let old = if i >= self.control.format.frames {
                    0.
                } else if let Some(clip) = &self.keylock {
                    clip.sample_at_source(pos, channel)
                } else {
                    let a = self.samples.sample_at(i, channel);
                    let b = self
                        .samples
                        .sample_at((i + 1).min(self.control.format.frames - 1), channel);
                    a + (b - a) * (pos - i as f64) as f32
                };
                let old = if self.stem_reader.fading() {
                    let center = pos * f64::from(crate::stem_control::RATE)
                        / f64::from(self.samples.sample_rate());
                    let heads = match &self.keylock {
                        Some(clip) => crate::stem_control::ReadHeads::locked(
                            center,
                            drdj_keylock::micro::Head::direct(pos),
                            clip,
                            self.samples.sample_rate(),
                            None,
                        ),
                        None => center.into(),
                    };
                    self.stem_reader.outgoing(
                        &self.control.stems,
                        heads,
                        usize::from(self.channel),
                        old,
                        fade.blend(0., 1.),
                    )
                } else {
                    old
                };
                value = fade.blend(old, value);
            }
        }
        let fade_remaining = if self.settings.external {
            self.external_fade
        } else {
            self.pad_fade
        };
        if fade_remaining > 0 && !paused && !finished {
            if let Some(offset) = self.external_offsets.get_mut(usize::from(self.channel)) {
                if fade_remaining == self.external_fade_frames {
                    let previous = self
                        .control
                        .last_sample
                        .get(usize::from(self.channel))
                        .map(|sample| f32::from_bits(sample.load(Ordering::Relaxed)))
                        .unwrap_or(0.);
                    *offset = previous - value;
                }
                let weight = (fade_remaining - 1) as f32 / (self.external_fade_frames - 1) as f32;
                value += *offset * weight;
            }
        }
        if let Some(handoff) = &mut self.handoff {
            if handoff.elapsed < handoff.frames && !paused && !finished && !scratch {
                if let Some(offset) = handoff.offsets.get_mut(usize::from(self.channel)) {
                    if handoff.elapsed == 0 {
                        let previous = f32::from_bits(
                            handoff.previous.last_sample[usize::from(self.channel)]
                                .load(Ordering::Relaxed),
                        );
                        *offset = previous - value;
                    }
                    let weight = 1. - handoff.elapsed as f32 / (handoff.frames - 1) as f32;
                    value += *offset * weight;
                }
            } else if paused || finished || scratch {
                // Silence is authoritative; never inject an old signal into a paused/EOF deck.
                handoff.elapsed = handoff.frames;
            }
        }
        if let Some(last) = self.control.last_sample.get(usize::from(self.channel)) {
            last.store(value.to_bits(), Ordering::Relaxed);
        }
        self.channel += 1;
        if self.channel == self.output_channels {
            if self
                .section_fade
                .as_mut()
                .is_some_and(|fade| fade.advance(applied_rate))
            {
                self.section_fade = None;
            }
            if let Some(handoff) = &mut self.handoff {
                handoff.elapsed = handoff.elapsed.saturating_add(1).min(handoff.frames);
            }
            self.channel = 0;
            self.external_fade = self.external_fade.saturating_sub(1);
            self.pad_fade = self.pad_fade.saturating_sub(1);
            self.pad_seek_fading &= self.pad_fade != 0;
            if let Some(region) = pad.filter(|_| !paused && !finished) {
                self.pad_phase += u128::from(applied_rate);
                let end = region.end as u128 * u128::from(self.output_rate);
                if self.pad_phase >= end {
                    let start = region.start as u128 * u128::from(self.output_rate);
                    self.pad_phase = start + (self.pad_phase - start) % (end - start);
                    self.pad_fade = self.external_fade_frames;
                    self.micro.reset();
                }
            }
            if scratch && self.settings.external {
                self.external_frames = self.external_frames.saturating_add(1);
                self.external_clock_remaining = self.external_clock_remaining.saturating_sub(1);
                if self.external_live {
                    let mut step = i128::from(self.settings.external_step);
                    if self.external_correction > 0 {
                        let correction = self.external_error / i128::from(self.external_correction);
                        step += correction;
                        self.external_error -= correction;
                        self.external_correction -= 1;
                    }
                    self.phase = (self.phase as i128 + step).clamp(0, end as i128) as u128;
                    self.publish_position();
                }
            } else if scratch {
                if self.scratch_remaining > 0 {
                    let target = u128::from(self.settings.scratch_target);
                    let remaining = u128::from(self.scratch_remaining);
                    if target >= self.phase {
                        self.phase += (target - self.phase).div_ceil(remaining);
                    } else {
                        self.phase -= (self.phase - target).div_ceil(remaining);
                    }
                    self.scratch_remaining -= 1;
                    self.publish_position();
                }
            } else if !self.settings.paused && !finished {
                if censor {
                    let step = u128::from(applied_rate);
                    if let Some(region) = self.settings.region {
                        let start = region.start as u128 * u128::from(self.output_rate);
                        let length =
                            (region.end - region.start) as u128 * u128::from(self.output_rate);
                        self.reverse_phase =
                            start + (self.reverse_phase - start + length - step % length) % length;
                    } else if self.reverse_phase >= step {
                        self.reverse_phase -= step;
                    } else {
                        self.reverse_phase = 0;
                        self.reverse_exhausted = true;
                    }
                }
                self.phase = self.wrap(self.phase + u128::from(applied_rate));
                self.publish_position();
            }
            self.publish_stamp();
        }
        // Keep EOF silent but installed: explicit seek/restart cannot race queue exhaustion.
        Some(value)
    }
}
impl Source for DeckRenderer {
    fn channels(&self) -> u16 {
        self.output_channels
    }
    fn sample_rate(&self) -> u32 {
        self.output_rate
    }
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_channels_match_wide_interpolation_across_rates_loop_wrap_and_eof() {
        const FRAMES: usize = 7;
        let rate = 48_000;
        for channels in [1_u16, 2, 3] {
            let pcm: Vec<_> = (0..FRAMES * usize::from(channels))
                .map(|i| {
                    if i == 0 {
                        -0.0
                    } else {
                        (i as f32 * 0.37).cos()
                    }
                })
                .collect();
            for step in [44_100, 96_000] {
                for region in [None, Some(FrameLoop { start: 1, end: 6 })] {
                    let control = RenderControl::new(
                        step,
                        true,
                        region,
                        SeekFrame {
                            time: Duration::ZERO,
                            frame: 0,
                        },
                        RenderFormat {
                            source_rate: 44_100,
                            output_rate: rate,
                            frames: FRAMES,
                        },
                    );
                    let mut renderer = DeckRenderer::new(
                        PcmSource::new(channels, 44_100, pcm.clone()),
                        control,
                        4,
                        rate,
                    );
                    let scale = u128::from(rate);
                    let mut phase = region.map_or(0, |r| r.start as u128 * scale);
                    for _ in 0..24 {
                        let frame = (phase / scale) as usize;
                        let fraction = (phase % scale) as f64 / f64::from(rate);
                        for channel in 0..4 {
                            let input = if channels == 1 && channel == 1 {
                                0
                            } else {
                                channel
                            };
                            let expected = if frame >= FRAMES || input >= channels {
                                0.
                            } else {
                                let next = match region {
                                    Some(r) if frame + 1 == r.end => r.start,
                                    _ => (frame + 1).min(FRAMES - 1),
                                };
                                let sample = |i| {
                                    f64::from(pcm[i * usize::from(channels) + usize::from(input)])
                                };
                                let a = sample(frame);
                                (a + (sample(next) - a) * fraction) as f32
                            };
                            assert_eq!(renderer.next().unwrap().to_bits(), expected.to_bits());
                        }
                        phase += u128::from(step);
                        if let Some(r) = region {
                            let start = r.start as u128 * scale;
                            phase = start + (phase - start) % ((r.end - r.start) as u128 * scale);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pcm_read_large_positions_and_wide_loop_overshoot_match_reference() {
        let output_rate = 48_000;
        let scale = u128::from(output_rate);
        let frames = usize::try_from(u64::MAX / u64::from(output_rate)).unwrap_or(usize::MAX);
        let end = frames as u128 * scale;
        let format = RenderFormat {
            source_rate: 44_100,
            output_rate,
            frames,
        };
        let region = FrameLoop {
            start: frames - 5,
            end: frames - 1,
        };
        let start = region.start as u128 * scale;
        let length = (region.end - region.start) as u128 * scale;
        for phase in [
            start - 1,
            start,
            start + 1,
            start + length - 1,
            start + length,
            end,
            u128::MAX,
        ] {
            let expected = if phase < start {
                start
            } else {
                start + (phase - start) % length
            };
            let wrapped = wrap_units(phase, Some(region), format);
            assert_eq!(wrapped, expected);
            assert_eq!(wrap_units(phase, None, format), phase.min(end));
            let read = PcmRead::new(
                u64::try_from(wrapped).unwrap(),
                output_rate,
                frames,
                Some(region),
            );
            let frame = (expected / scale) as usize;
            assert_eq!(read.frame, frame);
            assert_eq!(
                read.next,
                if frame + 1 == region.end {
                    region.start
                } else {
                    frame + 1
                }
            );
            assert_eq!(
                read.fraction,
                (expected % scale) as f64 / f64::from(output_rate)
            );
        }
    }

    #[test]
    fn d06_quantized_jump_blends_exactly_twelve_ms_and_cancels_without_seeking() {
        use crate::playback::SectionJumpStatus;
        let mut pcm = vec![0.5; 18_000];
        pcm[12_000..].fill(-0.5);
        let control = RenderControl::new(
            48_000,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48_000,
                output_rate: 48_000,
                frames: pcm.len(),
            },
        );
        let mut audio = DeckRenderer::new(
            PcmSource::new(1, 48_000, pcm),
            Arc::clone(&control),
            1,
            48_000,
        );
        let cancelled = control.schedule_section_jump(960, 12_000);
        control.cancel_trigger();
        assert_eq!(
            control.section_jump_status(cancelled),
            SectionJumpStatus::Cancelled
        );
        let ticket = control.schedule_section_jump(1_920, 12_000);
        assert!(audio.by_ref().take(1_920).all(|v| (v - 0.5).abs() < 0.0001));
        assert_eq!(
            control.section_jump_status(ticket),
            SectionJumpStatus::Pending
        );
        let mut signal = [0.; 577];
        let allocations = crate::looping::counted_allocations(|| {
            for v in &mut signal {
                *v = audio.next().unwrap();
            }
        });
        assert_eq!(allocations, 0);
        for (i, &v) in signal[..576].iter().enumerate() {
            assert!(
                (v - (0.5 - i as f32 / 575.)).abs() < 0.0001,
                "sample {i}, amplitude {v}"
            );
        }
        assert_eq!(signal[576], -0.5);
        assert_eq!(
            control.section_jump_status(ticket),
            SectionJumpStatus::Executed
        );
    }
    #[test]
    fn dvs_absolute_targets_seek_dezipper_and_preserve_manual_takeover_without_allocations() {
        let pcm = PcmSource::new(
            1,
            48000,
            (0..96000).map(|frame| frame as f32 / 96000.0).collect(),
        );
        let control = RenderControl::new(
            48000,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48000,
                output_rate: 48000,
                frames: 96000,
            },
        );
        let mut render = DeckRenderer::new(pcm, Arc::clone(&control), 1, 48000);
        control.test_external_time(0);
        render.next();
        control.scratch_touch(true);
        control.external_position(1.0, 1.0);
        let allocations = crate::looping::counted_allocations(|| {
            for _ in 0..240 {
                render.next();
            }
        });
        assert_eq!(allocations, 0);
        assert!((control.position().as_secs_f64() - 1.005).abs() < 0.0001);
        control.test_external_time(5_000_000);
        control.external_position(0.5, -1.0);
        let first = render.next().unwrap();
        let last = render.by_ref().take(239).last().unwrap();
        assert!(first > last);
        assert!((control.position().as_secs_f64() - 0.495).abs() < 0.0001);
        control.external_cancel();
        assert!(control.is_paused());
        assert!(!control.external_active());
        assert!(render.by_ref().take(240).all(|sample| sample == 0.0));
        control.scratch_touch(true); // manual owner
        control.external_cancel();
        assert!(
            control.scratching(),
            "DVS cleanup must preserve a manual hold"
        );
    }
    #[test]
    fn dvs_continuous_speed_survives_irregular_control_intervals_and_expires_silent() {
        for speed in [1.0, 0.95, -1.0] {
            let pcm = PcmSource::new(1, 48000, vec![0.5; 240000]);
            let control = RenderControl::new(
                48000,
                true,
                None,
                SeekFrame {
                    time: Duration::ZERO,
                    frame: 0,
                },
                RenderFormat {
                    source_rate: 48000,
                    output_rate: 48000,
                    frames: 240000,
                },
            );
            let mut render = DeckRenderer::new(pcm, Arc::clone(&control), 1, 48000);
            control.test_external_time(0);
            render.next();
            control.scratch_touch(true);
            let mut elapsed = 0;
            let allocations = crate::looping::counted_allocations(|| {
                for frames in [240, 480, 768, 432, 768, 240, 480, 768] {
                    control.test_external_time(elapsed as u64 * 1_000_000_000 / 48000);
                    control.external_position(1.0 + elapsed as f64 / 48000.0 * speed, speed);
                    for _ in 0..frames {
                        assert!(
                            render.next().unwrap() > 0.49,
                            "valid steady vinyl must not contain silence gaps"
                        );
                    }
                    elapsed += frames;
                    assert!(
                        (control.position().as_secs_f64()
                            - (1.0 + elapsed as f64 / 48000.0 * speed))
                            .abs()
                            < 0.0001
                    );
                    assert!(!control.external_expired());
                }
            });
            assert_eq!(allocations, 0);
            control.test_external_time(elapsed as u64 * 1_000_000_000 / 48000 + 60_000_000);
            render.by_ref().take(960).for_each(drop);
            assert!(control.external_expired());
            assert!(render.by_ref().take(480).all(|sample| sample == 0.0));
            control.external_position(1.0, speed);
            assert!(
                render.by_ref().take(240).all(|sample| sample == 0.0),
                "a late command cannot rearm an expired generation"
            );
        }
    }
    #[test]
    fn dvs_needle_jump_does_not_audibly_traverse_intervening_content() {
        let samples = (0..144000)
            .map(|frame| {
                if frame < 48000 {
                    0.0
                } else if frame < 96000 {
                    -1.0
                } else {
                    1.0
                }
            })
            .collect();
        let pcm = PcmSource::new(1, 48000, samples);
        let control = RenderControl::new(
            48000,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48000,
                output_rate: 48000,
                frames: 144000,
            },
        );
        let mut render = DeckRenderer::new(pcm, Arc::clone(&control), 1, 48000);
        control.test_external_time(0);
        render.next();
        control.scratch_touch(true);
        control.external_position(2.1, 1.0);
        assert_eq!(render.next(), Some(0.0));
        assert!(control.position() >= Duration::from_secs_f64(2.1));
        for _ in 0..239 {
            assert!(
                render.next().unwrap() >= 0.0,
                "middle section must not be played"
            );
        }
        assert_eq!(render.next(), Some(1.0));
    }
    #[test]
    fn dvs_large_native_output_bursts_do_not_expire_or_rewind_healthy_control() {
        let pcm = PcmSource::new(1, 48000, vec![0.5; 240000]);
        let control = RenderControl::new(
            48000,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48000,
                output_rate: 48000,
                frames: 240000,
            },
        );
        let mut render = DeckRenderer::new(pcm, Arc::clone(&control), 1, 48000);
        render.next();
        control.test_external_time(0);
        control.scratch_touch(true);
        control.external_position(1.0, 1.0);
        assert!(render.by_ref().take(2048).all(|sample| sample > 0.49));
        assert!(!control.external_expired());
        assert!((control.position().as_secs_f64() - (1.0 + 2048.0 / 48000.0)).abs() < 0.0001);
        // A fresh UI command can arrive while native output is rendered ahead.
        control.test_external_time(10_000_000);
        control.external_position(1.01, 1.0);
        assert!(render.by_ref().take(2048).all(|sample| sample > 0.49));
        assert!((control.position().as_secs_f64() - (1.0 + 4096.0 / 48000.0)).abs() < 0.0001);
        control.test_external_time(100_000_000);
        render.by_ref().take(64).for_each(drop);
        assert!(control.external_expired());
        assert!(render.by_ref().take(128).all(|sample| sample == 0.0));
    }
    #[test]
    fn dvs_render_processing_measurement_and_realtime_budget() {
        let pcm = PcmSource::new(1, 48000, vec![0.5; 240000]);
        let control = RenderControl::new(
            48000,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48000,
                output_rate: 48000,
                frames: 240000,
            },
        );
        let mut render = DeckRenderer::new(pcm, Arc::clone(&control), 1, 48000);
        control.scratch_touch(true);
        let mut times = Vec::with_capacity(300);
        let mut sum = 0.0;
        let start = std::time::Instant::now();
        let allocations = crate::looping::counted_allocations(|| {
            for _ in 0..300 {
                control
                    .external_position(1.0 + control.external_now() as f64 / 1_000_000_000.0, 1.0);
                let begin = std::time::Instant::now();
                for _ in 0..256 {
                    sum += render.next().unwrap();
                }
                times.push(begin.elapsed());
            }
        });
        let elapsed = start.elapsed();
        times.sort_unstable();
        assert!(sum > 0.0);
        assert_eq!(allocations, 0);
        assert!(elapsed < Duration::from_secs_f64(300.0 * 256.0 / 48000.0));
        println!("DVS raw renderer, 300x256 mono frames/48k: p50={:?}, p99={:?}; zero Rust allocations; no native output/UI latency",times[150],times[297]);
    }
    fn censor_renderer(
        rate: u32,
        step: u32,
        region: Option<FrameLoop>,
        start: usize,
    ) -> (Arc<RenderControl>, DeckRenderer) {
        let pcm = PcmSource::new(
            2,
            rate,
            (0..12000)
                .flat_map(|i| {
                    let v = i as f32 / 12000.;
                    [v, -v]
                })
                .collect(),
        );
        let control = RenderControl::new(
            step,
            true,
            region,
            SeekFrame {
                time: Duration::from_secs_f64(start as f64 / f64::from(rate)),
                frame: start,
            },
            RenderFormat {
                source_rate: rate,
                output_rate: 4800,
                frames: 12000,
            },
        );
        let renderer = DeckRenderer::new(pcm, control.clone(), 2, 4800);
        (control, renderer)
    }
    #[test]
    fn held_pad_wraps_independently_and_releases_to_the_rendered_transport() {
        let (control, mut renderer) = censor_renderer(4800, 4800, None, 4000);
        renderer.by_ref().take(2).for_each(drop);
        let started = control.frame();
        control.held_pad(
            1,
            Some(FrameLoop {
                start: 20,
                end: 100,
            }),
        );
        renderer.by_ref().take(2 * 91).for_each(drop);
        assert_eq!(renderer.pad_phase, 31 * 4800);
        assert_eq!(control.frame(), started + 91);
        control.held_pad(2, None);
        renderer.by_ref().take(2).for_each(drop);
        assert!(renderer.settings.pad.is_some());
        control.held_pad(1, None);
        renderer.by_ref().take(2).for_each(drop);
        assert!(renderer.settings.pad.is_none());
        assert_eq!(control.frame(), started + 93);
    }

    #[test]
    fn censor_exact_reverse_forward_timeline_and_frame_coherent_release() {
        for step in [2400, 3000, 3750] {
            let (control, mut renderer) = censor_renderer(3000, step, None, 4000);
            renderer.by_ref().take(2).for_each(drop);
            let start = control.current_units();
            control.censor(true);
            control.censor(true); // repeated NoteOn must not restart the reverse head
            for i in 0..64u128 {
                let expected = (start - u128::from(step) * i) as f64 / 4800. / 12000.;
                let a = renderer.next().unwrap();
                if i == 63 {
                    control.censor(false);
                } // mid-frame release keeps L/R coherent
                let b = renderer.next().unwrap();
                assert!((f64::from(a) - expected).abs() < 1e-7);
                assert_eq!(a, -b);
                assert_eq!(control.current_units(), start + u128::from(step) * (i + 1));
            }
            let resumed = control.current_units();
            let a = renderer.next().unwrap();
            renderer.next();
            assert!((f64::from(a) - resumed as f64 / 4800. / 12000.).abs() < 1e-7);
            control.censor(true);
            renderer.by_ref().take(10).for_each(drop);
            control.censor(false);
            control.censor(true); // new gesture between frames must start at the current timeline
            let restart = control.current_units();
            assert!(
                (f64::from(renderer.next().unwrap()) - restart as f64 / 4800. / 12000.).abs()
                    < 1e-7
            );
        }
    }
    #[test]
    fn censor_loop_boundaries_pause_seek_and_eof_are_authoritative() {
        let region = FrameLoop {
            start: 2000,
            end: 2010,
        };
        let (control, mut renderer) = censor_renderer(3000, 3750, Some(region), 2003);
        renderer.by_ref().take(2).for_each(drop);
        let start = control.current_units();
        control.censor(true);
        let base = 2000 * 4800u128;
        let length = 10 * 4800u128;
        for i in 0..80u128 {
            let reverse = base + (start - base + length - (i * 3750) % length) % length;
            let frame = reverse / 4800;
            let next = if frame == 2009 { 2000 } else { frame + 1 };
            let expected = (frame as f64
                + (next as f64 - frame as f64) * (reverse % 4800) as f64 / 4800.)
                / 12000.;
            assert!((f64::from(renderer.next().unwrap()) - expected).abs() < 1e-7);
            renderer.next();
            assert_eq!(
                control.current_units(),
                base + (start - base + (i + 1) * 3750) % length
            );
        }
        control.publish(3750, false, Some(region), None);
        let paused = control.current_units();
        assert!(!control.censoring());
        assert!(renderer.by_ref().take(40).all(|v| v == 0.));
        control.censor(false);
        assert_eq!(control.current_units(), paused);
        control.publish(
            4800,
            true,
            None,
            Some(SeekFrame {
                time: Duration::from_secs(1),
                frame: 3000,
            }),
        );
        renderer.by_ref().take(2).for_each(drop);
        assert_eq!(control.frame(), 3001);

        for (start, frames) in [(11995, 5), (1, 12)] {
            let (control, mut renderer) = censor_renderer(3000, 4800, None, start);
            control.censor(true);
            for _ in 0..frames {
                renderer.next();
                renderer.next();
            }
            if start == 11995 {
                assert_eq!(control.frame(), 12000);
            }
            assert!(renderer.by_ref().take(16).all(|v| v == 0.));
            control.censor(false);
            let normal = control.frame();
            assert_eq!(
                renderer.next().unwrap(),
                if normal == 12000 {
                    0.
                } else {
                    normal as f32 / 12000.
                }
            );
        }
    }
    #[test]
    fn censor_realtime_heap_and_optimized_deadline() {
        let pcm = PcmSource::new(2, 48000, vec![0.25; 48000 * 8]);
        let control = RenderControl::new(
            48000,
            true,
            None,
            SeekFrame {
                time: Duration::from_secs(2),
                frame: 96000,
            },
            RenderFormat {
                source_rate: 48000,
                output_rate: 48000,
                frames: 48000 * 4,
            },
        );
        let mut renderer = DeckRenderer::new(pcm, control.clone(), 2, 48000);
        renderer.by_ref().take(2).for_each(drop);
        control.censor(true);
        let start = std::time::Instant::now();
        let heap = crate::looping::measured_heap(|| {
            for i in 0..9600 {
                if i == 4000 {
                    control.censor(false);
                }
                if i == 6000 {
                    control.censor(true);
                }
                assert_eq!(renderer.next(), Some(0.25));
            }
        });
        let elapsed = start.elapsed();
        assert_eq!(
            (heap.allocations, heap.reallocations, heap.deallocations),
            (0, 0, 0)
        );
        if !cfg!(debug_assertions) {
            assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
        }
        eprintln!("Censor 100ms stereo/48kHz offline block: {elapsed:?}; heap {heap:?}");
    }
    #[test]
    fn platter_reverse_forward_boundaries_and_idle_are_allocation_free() {
        let rate = 3000;
        let pcm = PcmSource::new(
            2,
            rate,
            (0..6000)
                .flat_map(|i| {
                    let value = i as f32 / 6000.;
                    [value, -value]
                })
                .collect(),
        );
        let control = RenderControl::new(
            rate,
            false,
            Some(FrameLoop {
                start: 2000,
                end: 4000,
            }),
            SeekFrame {
                time: Duration::from_secs(1),
                frame: 3000,
            },
            RenderFormat {
                source_rate: rate,
                output_rate: rate,
                frames: 6000,
            },
        );
        let mut renderer = DeckRenderer::new(pcm, control.clone(), 2, rate);
        control.scratch_touch(true);
        assert!(renderer.by_ref().take(10).all(|v| v == 0.));
        let mut maximum = Duration::ZERO;
        let allocations = crate::looping::counted_allocations(|| {
            for (seconds, expected, ascending) in [(0.05, 3150, true), (-0.1, 2850, false)] {
                control.scratch_move(seconds);
                let mut previous = if ascending { 0. } else { 1. };
                let start = std::time::Instant::now();
                for _ in 0..100 {
                    let a = renderer.next().unwrap();
                    let b = renderer.next().unwrap();
                    assert!((a + b).abs() < 1e-6);
                    assert!(if ascending {
                        a >= previous
                    } else {
                        a <= previous
                    });
                    previous = a;
                }
                maximum = maximum.max(start.elapsed());
                assert_eq!(control.frame(), expected);
                assert!(renderer.by_ref().take(200).all(|v| v == 0.));
            }
            control.scratch_move(-100.);
            for _ in 0..200 {
                renderer.next();
            }
            assert_eq!(control.frame(), 0);
            control.scratch_move(100.);
            for _ in 0..200 {
                renderer.next();
            }
            assert_eq!(control.frame(), 6000);
            control.scratch_move(-0.05);
            for _ in 0..200 {
                renderer.next();
            }
            assert_eq!(control.frame(), 5850);
        });
        assert_eq!(allocations, 0);
        assert!(
            maximum < Duration::from_millis(33),
            "scratch block missed its audio deadline: {maximum:?}"
        );
        eprintln!(
            "scratch 100 stereo frames at 3kHz: maximum {maximum:?}, allocations {allocations}"
        );
        control.scratch_touch(false);
        assert!(control.is_paused());
        assert!(renderer.by_ref().take(200).all(|v| v == 0.));
    }
    #[test]
    fn platter_same_tick_release_commits_motion_and_transport_cancels_touch() {
        let pcm = PcmSource::new(1, 3000, vec![0.25; 6000]);
        let control = RenderControl::new(
            3000,
            true,
            None,
            SeekFrame {
                time: Duration::from_secs(1),
                frame: 3000,
            },
            RenderFormat {
                source_rate: 3000,
                output_rate: 3000,
                frames: 6000,
            },
        );
        let mut renderer = DeckRenderer::new(pcm, control.clone(), 1, 3000);
        control.scratch_touch(true);
        control.scratch_move(0.05);
        control.scratch_move(-0.02);
        control.scratch_touch(false);
        assert_eq!(control.frame(), 3090);
        assert!(!control.is_paused());
        assert_eq!(renderer.next(), Some(0.25));
        assert_eq!(control.frame(), 3091);
        control.scratch_touch(true);
        control.publish(3000, false, None, None);
        assert!(!control.scratching());
        assert_eq!(renderer.next(), Some(0.));
    }
    #[test]
    fn platter_never_executes_scheduled_cues_during_motion() {
        let pcm = PcmSource::new(1, 3000, vec![0.25; 6000]);
        let control = RenderControl::new(
            3000,
            true,
            None,
            SeekFrame {
                time: Duration::from_secs(1),
                frame: 3000,
            },
            RenderFormat {
                source_rate: 3000,
                output_rate: 3000,
                frames: 6000,
            },
        );
        let mut renderer = DeckRenderer::new(pcm, control.clone(), 1, 3000);
        control.scratch_touch(true);
        control.scratch_move(0.05);
        control.schedule_trigger(3030, 4500);
        for _ in 0..100 {
            renderer.next();
        }
        assert_eq!(control.frame(), 3150);
        control.scratch_touch(false);
        renderer.next();
        assert_eq!(control.frame(), 3151);
    }
    #[test]
    fn platter_keylock_bypass_cross_rate_preserves_pitch_and_pause_settings() {
        for (rate, output_rate) in [(44100, 48000), (48000, 44100)] {
            let data: Vec<_> = (0..rate * 2)
                .flat_map(|i| {
                    let value = i as f32 / (rate * 2) as f32;
                    [value, -value]
                })
                .collect();
            let clip =
                Arc::new(drdj_keylock::PreparedKeylock::prepare(&data, 2, rate, 1.).unwrap());
            let pcm = PcmSource::new(2, rate, data);
            let control = RenderControl::new(
                (rate as f64 * 1.1) as u32,
                true,
                None,
                SeekFrame {
                    time: Duration::from_secs(1),
                    frame: rate as usize,
                },
                RenderFormat {
                    source_rate: rate,
                    output_rate,
                    frames: (rate * 2) as usize,
                },
            );
            let mut renderer = DeckRenderer::new(pcm, control.clone(), 2, output_rate)
                .with_keylock(Some((clip, rate)));
            control.scratch_touch(true);
            control.scratch_move(-0.05);
            let count = output_rate / 30;
            let allocations = crate::looping::counted_allocations(|| {
                let mut previous = 0.5;
                for _ in 0..count {
                    let left = renderer.next().unwrap();
                    let right = renderer.next().unwrap();
                    assert!((left + right).abs() < 1e-6 && left <= previous);
                    previous = left;
                }
                assert!(renderer.by_ref().take(200).all(|v| v == 0.));
                control.scratch_touch(false);
                assert!(renderer.by_ref().take(200).all(f32::is_finite));
            });
            assert_eq!(allocations, 0);
            assert!(renderer.keylock.is_some());
            assert!(!control.is_paused());
            assert_eq!(control.read(None).unwrap().rate, (rate as f64 * 1.1) as u32);
        }
    }
    #[test]
    fn keylock_loop_retains_both_edges_beyond_the_moving_window() {
        use crate::stem_control::{Audio, Mix, ReadHeads, Reader};
        use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile};
        let rate = 44100;
        let frames = 225_000usize;
        let cache = tempfile::tempdir().unwrap();
        let song = crate::test_support::wav_file(8100, 4800);
        crate::portable_set::fixture_frames(cache.path(), song.path(), frames as u64);
        let hit = PreparedStems::cached_for(
            &mut std::fs::File::open(song.path()).unwrap(),
            cache.path(),
            &StemProfile::LOSSLESS,
            || false,
        )
        .unwrap();
        let control = crate::stem_control::Control::default();
        assert!(control
            .audio
            .set(Arc::new(Audio::load(hit, || false).unwrap()))
            .is_ok());
        let mut mix = Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        };
        mix.strips[0].solo = true;
        control.set(mix);
        let mut reader = Reader::for_control(rate, &control);
        let region = Some(FrameLoop::new(100, 220500, frames).unwrap());
        let clip =
            drdj_keylock::PreparedKeylock::prepare(&vec![0.1; frames], 1, rate, 0.8).unwrap();
        let locked = |pos| {
            ReadHeads::locked(
                pos,
                drdj_keylock::micro::Head::direct(pos),
                &clip,
                rate,
                region,
            )
        };
        let boundary = ReadHeads::from(220499.5).with_loop(rate, region);
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            reader.begin(&control, boundary, true);
            if reader.frame == [0.0625, 0.] {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "loop did not prefetch both edges"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let count = crate::looping::counted_allocations(|| {
            for _ in 0..300 {
                reader.begin(&control, boundary, true);
            }
            assert_eq!(control.cue_frame(), [0.0625, 0.]);
            for frame in 219000..220500 {
                reader.begin(&control, locked(frame as f64), true);
                assert_eq!(reader.blend, 1.);
            }
            for frame in 100..1500 {
                reader.begin(&control, locked(frame as f64), true);
                assert_eq!(reader.blend, 1.);
            }
        });
        assert_eq!(count, 0);
    }

    #[test]
    fn linked_stems_keep_impulses_aligned_across_transport_keylock_and_sync() {
        use crate::stem_control::{Audio, Mix};
        use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile};
        let rate = 44100;
        let frames = 14_000;
        let cache = tempfile::tempdir().unwrap();
        let song = crate::test_support::wav_file(8100, 4800);
        crate::portable_set::fixture_frames(cache.path(), song.path(), frames as u64);
        let hit = PreparedStems::cached_for(
            &mut std::fs::File::open(song.path()).unwrap(),
            cache.path(),
            &StemProfile::LOSSLESS,
            || false,
        )
        .unwrap();
        let audio = Arc::new(Audio::load(hit, || false).unwrap());
        for (tempo, output_rate) in [(0.8, 48000), (1., 44100), (1.25, 44100)] {
            let mut raw = vec![0.; frames * 2];
            raw[200] = 0.5;
            let clip =
                Arc::new(drdj_keylock::PreparedKeylock::prepare(&raw, 2, rate, tempo).unwrap());
            let speed = (f64::from(rate) * tempo).round() as u32;
            let mut reference = Vec::new();
            for lane in 0..4 {
                let pcm = PcmSource::new(2, rate, raw.clone());
                let start = SeekFrame {
                    time: Duration::ZERO,
                    frame: 0,
                };
                let control = RenderControl::new(
                    speed,
                    true,
                    None,
                    start,
                    RenderFormat {
                        source_rate: rate,
                        output_rate,
                        frames,
                    },
                );
                assert!(control.stems.audio.set(audio.clone()).is_ok());
                let mut mix = Mix {
                    enabled: true,
                    cue: 1,
                    ..Default::default()
                };
                mix.strips[lane].solo = true;
                control.stems.set(mix);
                let mut render = DeckRenderer::new(pcm, control.clone(), 2, output_rate)
                    .with_keylock(Some((clip.clone(), speed)));
                let mut original = vec![0.; 11500];
                let mut trace = vec![0.; 11500];
                let region = FrameLoop::new(0, 3200, frames).unwrap();
                let count = crate::looping::counted_allocations(|| {
                    for _ in 0..300 {
                        render.stem_reader.begin(&control.stems, 0., true);
                    }
                    for (i, sample) in trace.iter_mut().enumerate() {
                        match i {
                            2000 => control.publish(speed, true, Some(region), Some(start)),
                            6500 => control.publish(speed + speed / 100, true, None, Some(start)),
                            9100 => {
                                control.scratch_touch(true);
                                control.scratch_move(-0.02);
                            }
                            9700 => control.scratch_touch(false),
                            9800 => control.publish(speed, false, None, None),
                            10000 => control.publish(speed, true, None, Some(start)),
                            _ => {}
                        }
                        let left = render.next().unwrap();
                        let right = render.next().unwrap();
                        assert!(left.is_finite() && right.is_finite());
                        *sample = left / (lane + 1) as f32;
                        original[i] = render.keylock_frame[0];
                        if i < 9000 {
                            assert!((*sample - control.stems.cue_frame()[0]).abs() < 1e-5);
                        }
                    }
                });
                assert_eq!(count, 0);
                // Check the whole loop, including the final overlap of
                // the WSOLA grains. An early repeat is a second peak.
                let peaks = |wave: &[f32], threshold: f32| {
                    wave.windows(3)
                        .enumerate()
                        .filter(|(_, w)| {
                            w[1].abs() > threshold
                                && w[1].abs() > w[0].abs()
                                && w[1].abs() >= w[2].abs()
                        })
                        .map(|(i, _)| i + 1)
                        .collect::<Vec<_>>()
                };
                let played = peaks(&trace[2000..6500], 0.025);
                let master = peaks(&original[2000..6500], 0.13);
                assert!(!master.is_empty());
                assert_eq!(
                    played.len(),
                    master.len(),
                    "{tempo}: {played:?} vs {master:?}"
                );
                assert!(
                    played
                        .iter()
                        .zip(&master)
                        .all(|(&a, &b)| a.abs_diff(b) <= 1),
                    "{tempo}: {played:?} vs {master:?}"
                );
                for part in [
                    &trace[..1000],
                    &trace[2000..3200],
                    &trace[6500..7500],
                    &trace[10000..],
                ] {
                    assert!(part.iter().any(|x| x.abs() > 0.03));
                }
                if lane == 0 {
                    reference = trace;
                } else {
                    assert!(reference
                        .iter()
                        .zip(trace)
                        .all(|(a, b)| (a - b).abs() < 1e-5));
                }
            }
        }
    }

    #[test]
    fn keylock_micro_render_is_stereo_coherent_and_allocation_free() {
        for (rate, output_rate) in [(48000, 48000), (44100, 48000)] {
            let data: Vec<_> = (0..rate * 2)
                .flat_map(|i| {
                    let a = (std::f32::consts::TAU * 440. * i as f32 / rate as f32).sin() * 0.2;
                    [a, -a]
                })
                .collect();
            let clip =
                Arc::new(drdj_keylock::PreparedKeylock::prepare(&data, 2, rate, 1.).unwrap());
            let pcm = PcmSource::new(2, rate, data);
            let control = RenderControl::new(
                rate,
                true,
                None,
                SeekFrame {
                    time: Duration::ZERO,
                    frame: 0,
                },
                RenderFormat {
                    source_rate: rate,
                    output_rate,
                    frames: (rate * 2) as usize,
                },
            );
            let mut renderer = DeckRenderer::new(pcm, control.clone(), 2, output_rate)
                .with_keylock(Some((clip, rate)));
            let mut maximum = Duration::ZERO;
            let allocations = crate::looping::counted_allocations(|| {
                for block in 0..80 {
                    if block % 20 == 0 {
                        control.publish(
                            (f64::from(rate) * if block % 40 == 0 { 1.02 } else { 0.98 }).round()
                                as u32,
                            true,
                            None,
                            None,
                        );
                    }
                    let start = std::time::Instant::now();
                    for _ in 0..512 {
                        let a = renderer.next().unwrap();
                        let b = renderer.next().unwrap();
                        assert!(a.is_finite() && (a + b).abs() < 1e-6);
                    }
                    maximum = maximum.max(start.elapsed());
                }
            });
            assert_eq!(allocations, 0);
            println!("Keylock micro source={rate} output={output_rate}: 80 stereo blocks x512 frames; max block {maximum:?}; nominal budget {:.3}ms; allocations={allocations}", 512000. / f64::from(output_rate));
            control.publish(rate, false, None, None);
            assert!(renderer.by_ref().take(200).all(|v| v == 0.));
            control.publish(
                rate,
                true,
                None,
                Some(SeekFrame {
                    time: Duration::from_millis(500),
                    frame: (rate / 2) as usize,
                }),
            );
            assert!(renderer.by_ref().take(200).all(f32::is_finite));
        }
    }
    #[test]
    fn handoff_dezips_stereo_for_five_ms_and_respects_silence_and_seek() {
        fn renderer(values: [f32; 2], playing: bool) -> (Arc<RenderControl>, DeckRenderer) {
            let pcm = PcmSource::new(2, 2000, values.repeat(200));
            let control = RenderControl::new(
                2000,
                playing,
                None,
                SeekFrame {
                    time: Duration::ZERO,
                    frame: 0,
                },
                RenderFormat {
                    source_rate: 2000,
                    output_rate: 2000,
                    frames: 200,
                },
            );
            let render = DeckRenderer::new(pcm, control.clone(), 2, 2000);
            (control, render)
        }
        let (old, mut previous) = renderer([0.75, -0.75], true);
        assert_eq!(previous.next(), Some(0.75));
        assert_eq!(previous.next(), Some(-0.75));
        let (_, next) = renderer([-0.25, 0.25], true);
        let values: Vec<_> = next.with_handoff(Some(old.clone())).take(24).collect();
        for (frame, pair) in values.as_chunks::<2>().0.iter().enumerate() {
            let expected = 0.75 - (frame.min(9) as f32 / 9.);
            assert!((pair[0] - expected).abs() < 1e-6);
            assert!((pair[0] + pair[1]).abs() < 1e-6);
        }
        let (early_control, early) = renderer([-0.25, 0.25], true);
        let mut early = early.with_handoff(Some(old.clone()));
        early_control.publish(
            2000,
            true,
            None,
            Some(SeekFrame {
                time: Duration::from_millis(50),
                frame: 100,
            }),
        );
        assert_eq!(early.next(), Some(-0.25));
        assert_eq!(early.next(), Some(0.25));
        let (_, paused) = renderer([-0.25, 0.25], false);
        assert!(paused
            .with_handoff(Some(old.clone()))
            .take(24)
            .all(|s| s == 0.));
        let (control, next) = renderer([-0.25, 0.25], true);
        let mut next = next.with_handoff(Some(old));
        assert_eq!(next.next(), Some(0.75));
        assert_eq!(next.next(), Some(-0.75));
        control.publish(
            2000,
            true,
            None,
            Some(SeekFrame {
                time: Duration::from_millis(50),
                frame: 100,
            }),
        );
        assert_eq!(next.next(), Some(-0.25));
        assert_eq!(next.next(), Some(0.25));
    }
    #[test]
    fn scheduled_trigger_executes_once_at_frame_boundary_and_commands_cancel_it() {
        let pcm = PcmSource::new(2, 4, (0..16).map(|i| i as f32).collect());
        let control = RenderControl::new(
            4,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 4,
                output_rate: 4,
                frames: 8,
            },
        );
        let mut renderer = DeckRenderer::new(pcm, control.clone(), 2, 4);
        assert_eq!(renderer.next(), Some(0.0));
        control.schedule_trigger(2, 6);
        assert_eq!(renderer.next(), Some(1.0));
        assert_eq!(renderer.next(), Some(2.0));
        assert_eq!(renderer.next(), Some(3.0));
        assert_eq!(renderer.next(), Some(12.0));
        assert_eq!(renderer.next(), Some(13.0));
        assert_eq!(renderer.next(), Some(14.0));
        assert_eq!(renderer.next(), Some(15.0));
        control.publish(
            4,
            true,
            None,
            Some(SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            }),
        );
        renderer.next();
        control.schedule_trigger(2, 6);
        control.publish(4, true, None, None);
        assert_eq!(renderer.next(), Some(1.0));
        assert_eq!(renderer.next(), Some(2.0));
        assert_eq!(renderer.next(), Some(3.0));
        assert_eq!(renderer.next(), Some(4.0));
    }

    #[test]
    fn stamped_renderer_publication_adds_no_allocations_for_complete_stereo_frames() {
        let pcm = PcmSource::new(2, 44100, vec![0.125; 400000]);
        let control = RenderControl::new(
            44100,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 44100,
                output_rate: 48000,
                frames: 200000,
            },
        );
        let clock = Arc::new(crate::render_bus::RenderClock::default());
        let mut renderer =
            DeckRenderer::new(pcm, Arc::clone(&control), 2, 48000).with_clock(Arc::clone(&clock));
        let allocations = crate::looping::counted_allocations(|| {
            for frame in 0..50000 {
                assert_eq!(renderer.next(), Some(0.125));
                assert_eq!(renderer.next(), Some(0.125));
                clock.completed.store(frame + 1, Ordering::Release);
            }
        });
        assert_eq!(allocations, 0);
        let stamp = control.rendered_stamp().unwrap();
        assert_eq!(stamp.output_frame, 50000);
        assert_eq!(stamp.phase_units, 50000 * 44100);
        control.stamp_sequence.fetch_add(1, Ordering::SeqCst);
        assert!(
            control.rendered_stamp().is_none(),
            "in-progress publication must return without waiting"
        );
        control.stamp_sequence.fetch_add(1, Ordering::SeqCst);
    }
    #[test]
    fn explicit_frame_seeks_keep_canonical_nonintegral_nanosecond_boundaries() {
        for rate in [44100, 48000, 96000] {
            let pcm = PcmSource::new(1, rate, (0..100).map(|i| i as f32).collect());
            let format = RenderFormat {
                source_rate: rate,
                output_rate: rate,
                frames: 100,
            };
            let target = SeekFrame {
                time: crate::looping::frame_time(1, rate),
                frame: 1,
            };
            let control = RenderControl::new(rate, true, None, target, format);
            let mut renderer = DeckRenderer::new(pcm, Arc::clone(&control), 1, rate);
            assert_eq!(
                renderer.next(),
                Some(1.),
                "canonical frame1 must not become fractional"
            );
            assert_eq!(control.frame(), 2);
            assert_eq!(crate::looping::frame_at(control.position(), rate), 2);
            assert_eq!(control.position(), crate::looping::frame_time(2, rate));
            control.publish(
                rate,
                true,
                None,
                Some(SeekFrame {
                    time: crate::looping::frame_time(7, rate),
                    frame: 7,
                }),
            );
            assert_eq!(renderer.next(), Some(7.));
            assert_eq!(control.frame(), 8);
            assert_eq!(control.position(), crate::looping::frame_time(8, rate));
        }
    }
    #[test]
    fn frame_commands_stereo_pause_and_busy_writer_are_bounded_and_allocate_nothing() {
        let samples: Vec<_> = (0..10000).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let pcm = PcmSource::new(2, 48000, samples);
        let control = RenderControl::new(
            48000,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48000,
                output_rate: 48000,
                frames: 10000,
            },
        );
        let mut render = DeckRenderer::new(pcm, Arc::clone(&control), 2, 48000);
        assert_eq!(render.next(), Some(0.));
        assert_eq!(render.next(), Some(0.));
        assert_eq!(render.next(), Some(1.));
        control.publish(96000, true, None, None);
        assert_eq!(render.next(), Some(-1.));
        assert_eq!(render.next(), Some(2.));
        assert_eq!(render.next(), Some(-2.));
        assert_eq!(render.next(), Some(4.));
        assert_eq!(render.next(), Some(-4.));
        control.publish(48000, false, None, None);
        let position = control.position();
        for _ in 0..1000 {
            assert_eq!(render.next(), Some(0.));
        }
        assert_eq!(control.position(), position);
        control.publish(
            48000,
            true,
            Some(FrameLoop { start: 2, end: 8 }),
            Some(SeekFrame {
                time: Duration::from_micros(100),
                frame: 4,
            }),
        );
        // Emulate an in-progress writer. Audio continues using its last coherent state, not a spin.
        control.sequence.fetch_add(1, Ordering::SeqCst);
        let allocations = crate::looping::counted_allocations(|| {
            for _ in 0..1000 {
                assert!(render.next().is_some());
            }
        });
        assert_eq!(allocations, 0);
        control.sequence.fetch_add(1, Ordering::SeqCst);
        assert!(render.next().unwrap() > 0.);
        assert!(control.position() < Duration::from_millis(1));
        let allocations = crate::looping::counted_allocations(|| {
            for _ in 0..100000 {
                assert!(render.next().is_some());
            }
        });
        assert_eq!(allocations, 0);
    }
    #[test]
    fn concurrent_command_snapshots_never_mix_payload_fields() {
        let a = FrameLoop { start: 2, end: 10 };
        let b = FrameLoop { start: 20, end: 40 };
        let control = RenderControl::new(
            44100,
            true,
            Some(a),
            SeekFrame {
                time: Duration::from_nanos(100),
                frame: 2,
            },
            RenderFormat {
                source_rate: 44100,
                output_rate: 48000,
                frames: 100,
            },
        );
        let writer = Arc::clone(&control);
        let task = std::thread::spawn(move || {
            for _ in 0..10000 {
                writer.publish(
                    48000,
                    false,
                    Some(b),
                    Some(SeekFrame {
                        time: Duration::from_nanos(200),
                        frame: 20,
                    }),
                );
                writer.publish(
                    44100,
                    true,
                    Some(a),
                    Some(SeekFrame {
                        time: Duration::from_nanos(100),
                        frame: 2,
                    }),
                );
            }
        });
        let mut coherent = 0;
        for _ in 0..100000 {
            if let Some(s) = control.read(None) {
                if s.rate == 44100 {
                    assert!(!s.paused);
                    assert_eq!(s.region, Some(a));
                    assert_eq!(s.seek_ns, 100);
                    assert_eq!(s.seek_units, 2 * 48000);
                } else {
                    assert_eq!(s.rate, 48000);
                    assert!(s.paused);
                    assert_eq!(s.region, Some(b));
                    assert_eq!(s.seek_ns, 200);
                    assert_eq!(s.seek_units, 20 * 48000);
                }
                coherent += 1;
            }
        }
        task.join().unwrap();
        assert!(coherent > 0);
    }
}
