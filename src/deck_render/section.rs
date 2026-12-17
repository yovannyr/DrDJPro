//! Extensions to the existing trigger and shared launch gate. The control
//! thread resolves musical positions; the callback only compares frame numbers.
use super::*;
use crate::playback::SectionJumpStatus;

#[derive(Default, Clone, Copy)]
pub(crate) struct Boundary {
    pub frame: u64,
    pub jump: bool,
    pub region: Option<FrameLoop>,
    pub stems: u32,
}

#[derive(Default)]
pub(super) struct Command {
    frame: AtomicU64,
    jump: AtomicBool,
    start: AtomicUsize,
    end: AtomicUsize,
    stems: AtomicU32,
    missed: AtomicU64,
}

impl Command {
    // All payload fields are published under the render settings sequence.
    pub(super) fn write(&self, action: Boundary) {
        self.frame.store(action.frame, Ordering::SeqCst);
        self.jump.store(action.jump, Ordering::SeqCst);
        self.start
            .store(action.region.map_or(0, |r| r.start), Ordering::SeqCst);
        self.end
            .store(action.region.map_or(0, |r| r.end), Ordering::SeqCst);
        self.stems.store(action.stems, Ordering::SeqCst);
    }

    pub(super) fn read(&self) -> Boundary {
        let frame = self.frame.load(Ordering::SeqCst);
        if frame == 0 {
            return Boundary::default();
        }
        let end = self.end.load(Ordering::SeqCst);
        Boundary {
            frame,
            jump: self.jump.load(Ordering::SeqCst),
            region: (end != 0).then(|| FrameLoop {
                start: self.start.load(Ordering::SeqCst),
                end,
            }),
            stems: self.stems.load(Ordering::SeqCst),
        }
    }

    pub(super) fn missed(&self, serial: u64) -> bool {
        self.missed.load(Ordering::Acquire) == serial
    }

    pub(super) fn mark_missed(&self, serial: u64) {
        self.missed.store(serial, Ordering::Release);
    }

    pub(super) fn frame_pending(&self) -> bool {
        self.frame.load(Ordering::SeqCst) != 0
    }
}

impl DeckRenderer {
    pub(super) fn trigger_due(&mut self, settings: Settings) -> bool {
        if settings.boundary.frame == 0 {
            return self.phase >= u128::from(settings.trigger_at);
        }
        let Some(clock) = self.clock.as_ref() else {
            return false;
        };
        let frame = clock.completed.load(Ordering::Acquire);
        if frame < settings.boundary.frame {
            return false;
        }
        if frame == settings.boundary.frame && self.control.command_version() == settings.sequence {
            return true;
        }
        // Never execute late, including a write that overlapped the deadline.
        self.applied_trigger = settings.trigger_serial;
        self.control.boundary.mark_missed(settings.trigger_serial);
        self.control
            .completed_trigger
            .store(settings.trigger_serial, Ordering::Release);
        false
    }
}

// One shared decision per stereo frame. The low nibble holds pause A/B
// (bits 0/1) and play A/B (bits 2/3). The upper bits identify the exact frame.
// A cancelled transition can never open the other deck on a later frame.
const FIRED: u64 = 1 << 63;
// Only a queue cut also moves the program gain. Ordinary section actions
// transfer transport alone and must never override the DJ's crossfader.
// Keep the mixer destination independent of the lower transport bits: a
// manual seek may consume either deck's play/pause override before UI adoption.
const CUT_A: u64 = 1 << 62;
const CUT_B: u64 = 1 << 61;
const CUT: u64 = CUT_A | CUT_B;
const MASK: u64 = 15;

impl BeatStart {
    fn involves(word: u64, deck: usize) -> bool {
        // A start on the opposite deck depends on both transports. A standalone
        // pause on the other deck does not belong to this deck's command.
        word & FIRED == 0 && word & (12 | 1 << deck) != 0
    }

    pub(super) fn cancel_transfer(&self, deck: usize) {
        let word = self.transfer.load(Ordering::Acquire);
        if Self::involves(word, deck) {
            let _ = self
                .transfer
                .compare_exchange(word, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    pub(super) fn drop_deck(&self, deck: usize) {
        self.cancel_transfer(deck);
        self.clear_override(deck);
    }

    fn clear_override(&self, deck: usize) {
        let word = self.transfer.load(Ordering::Acquire);
        if word & FIRED != 0 {
            let remaining = word & !(5 << deck);
            self.transfer.store(
                if remaining & (MASK | CUT) == 0 {
                    0
                } else {
                    remaining
                },
                Ordering::Release,
            );
        }
    }
}

impl Launch {
    pub(super) fn transfer_pending(&self) -> bool {
        BeatStart::involves(self.gates.transfer.load(Ordering::Acquire), self.deck)
    }

    fn override_from(&self, word: u64) -> Option<bool> {
        (word & FIRED != 0 && word & (5 << self.deck) != 0).then_some(word & (4 << self.deck) != 0)
    }

    pub(super) fn transport_override(&self) -> Option<bool> {
        self.override_from(self.gates.transfer.load(Ordering::Acquire))
    }

    pub(super) fn transfer_for_frame(&self) -> Option<bool> {
        let word = self.gates.transfer.load(Ordering::Acquire);
        if word == 0 || word & FIRED != 0 {
            return self.override_from(word);
        }
        let deadline = (word & !CUT) >> 4;
        let now = self.clock.completed.load(Ordering::Acquire);
        if now < deadline {
            return None;
        }
        let next = if now == deadline { word | FIRED } else { 0 };
        let actual = self
            .gates
            .transfer
            .compare_exchange(word, next, Ordering::AcqRel, Ordering::Acquire)
            .map_or_else(|actual| actual, |_| next);
        self.override_from(actual)
    }
}

pub(crate) struct TransportTicket {
    gates: Arc<BeatStart>,
    word: u64,
}

impl TransportTicket {
    // Called by the control writer after publishing the ordinary mixer state
    // and materializing both transports. No later ticket can be retired here.
    pub(crate) fn finish_cut(&self) {
        let word = self.gates.transfer.load(Ordering::Acquire);
        if self.word & CUT != 0 && word == ((self.word & !MASK) | FIRED) {
            let _ =
                self.gates
                    .transfer
                    .compare_exchange(word, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    // At an exact block boundary the control thread can observe EOF before
    // either deck is pulled again. Commit the same gate as the next pull.
    pub(crate) fn fire_cut_at(&self, completed: u64) {
        if self.word & CUT != 0 && (self.word & !CUT) >> 4 == completed {
            let _ = self.gates.transfer.compare_exchange(
                self.word,
                self.word | FIRED,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
    }

    pub(crate) fn status(&self) -> SectionJumpStatus {
        let word = self.gates.transfer.load(Ordering::Acquire);
        if word == self.word {
            SectionJumpStatus::Pending
        } else if word & FIRED != 0 && (word & !FIRED) >> 4 == self.word >> 4 {
            SectionJumpStatus::Executed
        } else {
            SectionJumpStatus::Cancelled
        }
    }

    pub(crate) fn cancel(&self) {
        let _ =
            self.gates
                .transfer
                .compare_exchange(self.word, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

impl RenderControl {
    pub(crate) fn cut_route(&self) -> Option<bool> {
        let launch = self.launch.get()?;
        let word = launch.gates.transfer.load(Ordering::Acquire);
        (word & FIRED != 0 && word & CUT != 0).then_some(word & (CUT_A >> launch.deck) != 0)
    }

    pub(crate) fn schedule_transport(
        &self,
        frame: u64,
        pause: bool,
        play_other: bool,
        cut: bool,
    ) -> Option<TransportTicket> {
        let launch = self.launch.get()?;
        if frame >= (CUT_B >> 4)
            || frame <= launch.clock.completed.load(Ordering::Acquire)
            || !(pause || play_other)
            || launch
                .gates
                .slots
                .iter()
                .any(|slot| slot.load(Ordering::Acquire) > 1)
        {
            return None;
        }
        let route = if cut { CUT_A >> (1 - launch.deck) } else { 0 };
        let word = (frame << 4)
            | route
            | (u64::from(pause) << launch.deck)
            | (u64::from(play_other) << (3 - launch.deck));
        launch
            .gates
            .transfer
            .compare_exchange(0, word, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(TransportTicket {
            gates: launch.gates.clone(),
            word,
        })
    }

    // Only the UI writer transfers completed overrides into ordinary controls.
    pub(crate) fn materialize_transport(&self) {
        let Some(launch) = self.launch.get() else {
            return;
        };
        let Some(playing) = launch.transport_override() else {
            return;
        };
        self.paused.store(!playing, Ordering::Release);
        self.output_enabled.store(playing, Ordering::Release);
        launch.slot().store(0, Ordering::Release);
        launch.gates.clear_override(launch.deck);
    }

    /// Keep a renderer-side change of loop bounds after the next control edit.
    pub(crate) fn commit_boundary(&self, serial: u64) -> Option<Option<FrameLoop>> {
        if self.completed_section_jump.load(Ordering::Acquire) != serial
            || self.trigger_serial.load(Ordering::SeqCst) != serial
            || self.trigger_at.load(Ordering::SeqCst) == 0
        {
            return None;
        }
        let command = self.boundary.read();
        if command.frame == 0 {
            return None;
        }
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.start
            .store(command.region.map_or(0, |r| r.start), Ordering::SeqCst);
        self.end
            .store(command.region.map_or(0, |r| r.end), Ordering::SeqCst);
        self.trigger_at.store(0, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
        Some(command.region)
    }
}
