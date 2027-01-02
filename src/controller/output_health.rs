//! WASAPI can stop pulling audio without ever reporting a stream error.
//! The fixed render bus advances even during silence. Sample its existing
//! counter on the UI timer, independently of transport and stem qualification.
use super::{AppWindow, AudioController, DualDeckEngine};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
mod denon;

const STALL: Duration = Duration::from_secs(2);
const MAX_GAP: Duration = Duration::from_millis(500);
const VERIFY: Duration = Duration::from_millis(200);
const TIMEOUT: Duration = Duration::from_secs(4);
pub(super) const AUTO_WINDOW: Duration = Duration::from_secs(15);

/// Only retry a known MC4000 endpoint. A failed retry stays latched until
/// explicit intervention. A good stream must settle before another retry.
#[derive(Clone, Copy, Default)]
pub(super) enum Recovery {
    #[default]
    Armed,
    Waiting(Instant),
    Opening(Instant),
    Settling {
        start: Instant,
        baseline: u64,
        last: Instant,
    },
    Manual,
}

impl Recovery {
    pub(super) fn settling(now: Instant, frames: u64) -> Self {
        Self::Settling {
            start: now,
            baseline: frames,
            last: now,
        }
    }

    pub(super) fn observe(&mut self, now: Instant, frames: u64, rate: u32) {
        let Self::Settling {
            start,
            baseline,
            last,
        } = self
        else {
            return;
        };
        let span = now.saturating_duration_since(*start);
        if now.saturating_duration_since(*last) > MAX_GAP || frames < *baseline {
            *self = Self::settling(now, frames);
        } else if span < Duration::from_secs(30) {
            *last = now;
        } else if frames - *baseline >= expected_frames(span, rate) * 3 / 4 {
            *self = Self::Armed;
        } else {
            *self = Self::settling(now, frames);
        }
    }

    pub(super) fn schedule(&mut self, engine: &DualDeckEngine) {
        let eligible = engine.watch_output_clock
            && engine.output_device_key().is_some_and(|key| {
                key.backend == "WASAPI" && key.endpoint_id.is_some() && mc4000(&key.name)
            });
        *self = if eligible && matches!(self, Self::Armed) {
            Self::Waiting(engine.control_now())
        } else {
            Self::Manual
        };
    }
}

fn mc4000(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with("(denon dj mc4000)")
}

impl AudioController {
    pub(super) fn try_recover_output(&self) {
        let Recovery::Waiting(start) = self.output_recovery.get() else {
            return;
        };
        let elapsed = self
            .engine
            .borrow()
            .control_now()
            .saturating_duration_since(start);
        // Do not reopen unexpectedly long after a blocked restore or edit.
        if elapsed > AUTO_WINDOW || self.save_failed.get() {
            self.output_recovery.set(Recovery::Manual);
            return;
        }
        if elapsed < Duration::from_millis(300)
            || self.device_scan.borrow().is_some()
            || self.startup_audio_saving.get()
            || self.device_switch_allowed().is_err()
        {
            return;
        }
        // Reuse the save barrier, exact identity match, silent verification
        // and paused handoff. Never apply the dropdown or system default.
        self.request_output_reopen();
        if self.pending_device_switch.borrow().is_some() {
            self.output_recovery.set(Recovery::Opening(start));
            if let Some(ui) = self.ui.upgrade() {
                ui.set_status("MC4000 audio interrupted. Checking the same output…".into());
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Watch {
    last: Option<(Instant, u64)>,
    since: Option<(Instant, u64)>,
}

impl Watch {
    pub(super) fn stalled(&mut self, now: Instant, frames: u64, rate: u32) -> bool {
        let last = self.last.replace((now, frames));
        if !last.is_some_and(|(at, n)| {
            n <= frames && now.checked_duration_since(at).is_some_and(|d| d <= MAX_GAP)
        }) {
            // A sleeping or blocked UI provides no evidence about the driver.
            self.since = Some((now, frames));
            return false;
        }
        let (start, baseline) = *self.since.get_or_insert((now, frames));
        let elapsed = now.duration_since(start);
        // A trickle of callbacks must not keep a frozen stream alive. Allow
        // substantial scheduling jitter before interrupting an active set.
        if frames > baseline && frames - baseline >= expected_frames(elapsed, rate) / 4 {
            self.since = Some((now, frames));
            return false;
        }
        elapsed >= STALL
    }
}

fn expected_frames(elapsed: Duration, rate: u32) -> u64 {
    (elapsed.as_secs_f64() * f64::from(rate)).round() as u64
}

pub(super) struct Candidate {
    engine: Rc<DualDeckEngine>,
    opened: Instant,
    last: (Instant, u64),
    advancing: Option<(Instant, u64, Instant, u8)>,
    #[cfg(target_os = "windows")]
    attempted: bool,
    #[cfg(target_os = "windows")]
    wake: Option<std::thread::JoinHandle<()>>,
}

impl Candidate {
    fn new(engine: DualDeckEngine) -> Self {
        let opened = engine.control_now();
        Self {
            last: (opened, engine.rendered_frames()),
            opened,
            advancing: None,
            #[cfg(target_os = "windows")]
            attempted: false,
            engine: Rc::new(engine),
            #[cfg(target_os = "windows")]
            wake: None,
        }
    }

    // Only the empty candidate renders. Never transfer deck state on open
    // alone or on the initial fill of a single driver buffer.
    fn ready(&mut self, _recovering: bool) -> Result<bool, String> {
        if self.engine.output_failed() {
            return Err("New audio output already reported a stream error".into());
        }
        if !self.engine.watch_output_clock {
            return Ok(true);
        }
        let now = self.engine.control_now();
        let elapsed = now.saturating_duration_since(self.opened);
        if elapsed >= TIMEOUT {
            return Err("No stable audio clock. Reconnect USB, then retry REOPEN CURRENT.".into());
        }
        let frames = self.engine.rendered_frames();
        let (last, previous) = std::mem::replace(&mut self.last, (now, frames));
        if now.saturating_duration_since(last) > MAX_GAP || frames < previous {
            self.advancing = None;
            return Ok(false);
        }
        if self.advancing.is_some_and(|(_, _, last_change, _)| {
            now.saturating_duration_since(last_change) > MAX_GAP
        }) {
            self.advancing = None;
        }
        #[cfg(target_os = "windows")]
        if _recovering {
            if let Some(worker) = &self.wake {
                if !worker.is_finished() {
                    self.advancing = None;
                    return Ok(false);
                }
            } else if !self.attempted
                && elapsed >= Duration::from_millis(800)
                && self.advancing.is_none()
                && frames == previous
            {
                self.attempted = true;
                self.wake = denon::try_wake(&self.engine);
            }
        }
        if frames == previous {
            return Ok(false);
        }
        let (start, baseline, last_change, count) =
            self.advancing.get_or_insert((now, frames, now, 0));
        *last_change = now;
        *count = count.saturating_add(1);
        let span = now.saturating_duration_since(*start);
        if span < VERIFY {
            return Ok(false);
        }
        // Require at least 75% of nominal throughput. A slow start may
        // qualify later, but only from fresh observations within TIMEOUT.
        if frames - *baseline < expected_frames(span, self.engine.output_rate()) * 3 / 4 {
            self.advancing = None;
            return Ok(false);
        }
        Ok(*count >= 3)
    }
}

impl AudioController {
    pub(super) fn poll_output_candidate(
        &self,
        ui: &AppWindow,
        old: &DualDeckEngine,
    ) -> Option<Result<Rc<DualDeckEngine>, String>> {
        let recovery = self.recovery_key.borrow();
        let candidate = self.output_candidate.borrow_mut().take();
        let mut candidate = match candidate {
            Some(candidate) => candidate,
            None => {
                let selection = self.pending_device_switch.borrow();
                let engine = match (self.device_opener)(selection.as_ref()?.device.as_ref()) {
                    Ok(engine) => engine,
                    Err(error) => return Some(Err(error)),
                };
                if recovery.as_ref().is_some_and(|expected| {
                    !engine
                        .output_device_key()
                        .is_some_and(|actual| expected.same_device(actual))
                }) {
                    return Some(Err("Output identity or channel shape changed; select the output explicitly instead".into()));
                }
                Candidate::new(engine)
            }
        };
        match candidate.ready(recovery.is_some() && old.output_failed()) {
            Err(error) => Some(Err(error)),
            Ok(false) => {
                self.output_candidate.replace(Some(candidate));
                ui.set_audio_device_status("Checking audio clock. Decks stay paused…".into());
                None
            }
            Ok(true) => {
                let engine = candidate.engine;
                Some((|| {
                    engine.inherit_paused_decks(old)?;
                    if recovery.is_some() {
                        engine.restore_prepared_mix(old)?;
                    }
                    if engine.output_failed() {
                        return Err("Output failed during deck transfer".into());
                    }
                    Ok(engine)
                })())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        output_preferences::OutputDeviceKey,
        playback::{DeckId, PreparedTrack},
    };
    use rodio::mixer::{mixer, MixerSource};
    use std::{
        cell::{Cell, RefCell},
        sync::Arc,
    };

    fn fake(clock: Rc<Cell<Instant>>) -> (DualDeckEngine, MixerSource) {
        let (input, output) = mixer(2, 48000);
        let mut engine =
            DualDeckEngine::from_mixer_with_clock(input, 2, 48000, Box::new(move || clock.get()))
                .with_output_device_key(OutputDeviceKey {
                    backend: "Test".into(),
                    name: "USB".into(),
                    endpoint_id: Some("one".into()),
                    channels: 2,
                });
        engine.watch_output_clock = true;
        (engine, output)
    }

    fn denon(clock: Rc<Cell<Instant>>) -> (DualDeckEngine, MixerSource) {
        let (engine, output) = fake(clock);
        (
            engine.with_output_device_key(OutputDeviceKey {
                backend: "WASAPI".into(),
                name: "Lautsprecher (Denon DJ MC4000)".into(),
                endpoint_id: Some("test-denon".into()),
                channels: 2,
            }),
            output,
        )
    }

    #[test]
    fn mc4000_stall_waits_for_storage_and_recovers_once_without_resuming() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let at = |ms| clock.set(start + Duration::from_millis(ms));
        let (old, _out) = denon(clock.clone());
        let old = Rc::new(old);
        let pending = Rc::new(RefCell::new(None));
        let sink = pending.clone();
        let time = clock.clone();
        let c = AudioController::wire_with_audio_services(
            &ui,
            old.clone(),
            Arc::new(|| None),
            Arc::new(|| None),
            Arc::new(|| Ok(vec![])),
            Rc::new(move |selection| {
                assert_eq!(
                    selection.unwrap().endpoint_id.as_deref(),
                    Some("test-denon")
                );
                let (engine, source) = denon(time.clone());
                assert!(sink.replace(Some(source)).is_none());
                Ok(engine)
            }),
        );
        let file = crate::test_support::wav_file(8192, 192000);
        old.load_a(file.path()).unwrap();
        old.play(DeckId::A);
        c.storage_ready.set(false);
        for n in 0..=25 {
            at(n * 100);
            c.handle_output_failure();
            c.poll_device_switch();
        }
        assert!(old.output_failed());
        assert!(!old.snapshot(DeckId::A).playing);
        assert!(pending.borrow().is_none());
        c.storage_ready.set(true);
        c.poll_device_switch();
        let mut output = pending.take().unwrap();
        assert!(ui.get_audio_device_switching());
        for ms in [2600, 2700, 2800] {
            at(ms);
            assert!(output.by_ref().take(9600).all(|sample| sample == 0.));
            c.poll_device_switch();
        }
        assert!(!ui.get_audio_device_switching());
        assert!(ui.get_audio_startup_warning().is_empty());
        assert!(ui.get_status().contains("clock stall"));
        let current = c.engine.borrow().clone();
        assert!(!Rc::ptr_eq(&old, &current));
        assert!(!current.snapshot(DeckId::A).playing);
        assert!(current.snapshot(DeckId::A).path.is_some());
        // No reopen loop if the replacement immediately fails again.
        current.inject_output_failure();
        c.handle_output_failure();
        at(4000);
        c.poll_device_switch();
        assert!(pending.borrow().is_none());
        assert!(ui.get_audio_startup_warning().contains("Stream error"));
    }

    #[test]
    fn mc4000_stream_error_does_not_retry_failure_or_fall_back_to_default() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (engine, _out) = denon(clock.clone());
        let old = Rc::new(engine);
        let opens = Rc::new(Cell::new(0));
        let count = opens.clone();
        let c = AudioController::wire_with_audio_services(
            &ui,
            old.clone(),
            Arc::new(|| None),
            Arc::new(|| None),
            Arc::new(|| Ok(vec![])),
            Rc::new(move |selector| {
                assert_eq!(selector.unwrap().endpoint_id.as_deref(), Some("test-denon"));
                count.set(count.get() + 1);
                Err("USB disconnected".into())
            }),
        );
        old.inject_output_failure();
        c.handle_output_failure();
        for ms in [0, 299, 300, 600, 20000, 60000] {
            clock.set(start + Duration::from_millis(ms));
            c.poll_device_switch();
            assert_eq!(opens.get(), if ms < 300 { 0 } else { 1 });
        }
        assert!(Rc::ptr_eq(&old, &c.engine.borrow()));
        assert!(ui.get_audio_device_status().contains("USB disconnected"));
        ui.invoke_audio_device_reopen();
        c.poll_device_switch();
        assert_eq!(opens.get(), 2);
    }

    #[test]
    fn automatic_recovery_requires_bound_mc4000_and_rearms_after_settling() {
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (other, _a) = fake(clock.clone());
        let (engine, _b) = denon(clock);
        let mut recovery = Recovery::Armed;
        recovery.schedule(&other);
        assert!(matches!(recovery, Recovery::Manual));
        recovery = Recovery::settling(start, 0);
        let wake = start + Duration::from_secs(60);
        recovery.observe(wake, 0, 48000);
        assert!(matches!(recovery, Recovery::Settling { .. }));
        for n in 1..=60 {
            recovery.observe(wake + MAX_GAP * n, 0, 48000);
        }
        for n in 1..=60 {
            assert!(matches!(recovery, Recovery::Settling { .. }));
            recovery.observe(wake + MAX_GAP * (60 + n), u64::from(n) * 24000, 48000);
        }
        recovery.schedule(&engine);
        assert!(matches!(recovery, Recovery::Waiting(_)));
        let mut key = engine.output_device_key().unwrap().clone();
        key.endpoint_id = None;
        recovery = Recovery::Armed;
        recovery.schedule(&engine.with_output_device_key(key));
        assert!(matches!(recovery, Recovery::Manual));
    }

    #[test]
    fn automatic_recovery_expires_behind_save_barrier() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (old, _out) = denon(clock.clone());
        let old = Rc::new(old);
        let c = AudioController::wire_with_audio_services(
            &ui,
            old.clone(),
            Arc::new(|| None),
            Arc::new(|| None),
            Arc::new(|| Ok(vec![])),
            Rc::new(|_| panic!("No late automatic open")),
        );
        old.inject_output_failure();
        c.handle_output_failure();
        clock.set(start + Duration::from_secs(1));
        c.saving.set(true);
        c.poll_device_switch();
        assert!(ui.get_audio_device_switching());
        clock.set(start + Duration::from_secs(16));
        c.saving.set(false);
        c.poll_device_switch();
        assert!(!ui.get_audio_device_switching());
        assert!(c.pending_device_switch.borrow().is_none());
        assert!(c.recovery_key.borrow().is_none());
        assert!(old.output_failed());
        assert!(ui.get_audio_device_status().contains("expired"));
    }

    #[test]
    fn silence_progress_and_a_suspended_ui_are_not_stalls() {
        let mut watch = Watch::default();
        let start = Instant::now();
        for n in 0..50 {
            assert!(!watch.stalled(start + Duration::from_millis(n * 100), n * 4800, 48000));
        }
        let wake = start + Duration::from_secs(3600);
        for n in 0..20 {
            assert!(!watch.stalled(wake + Duration::from_millis(n * 100), 49 * 4800, 48000));
        }
        assert!(!watch.stalled(wake + STALL, 69 * 4800, 48000));
        for n in 1..=4 {
            assert_eq!(
                watch.stalled(wake + STALL + MAX_GAP * n, 69 * 4800, 48000),
                n == 4
            );
        }
    }

    #[test]
    fn frozen_bus_without_error_pauses_all_decks_and_requires_fresh_progress() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let at = |ms| clock.set(start + Duration::from_millis(ms));
        let (old, mut output) = fake(clock.clone());
        let old = Rc::new(old);
        let pending = Rc::new(RefCell::new(None));
        let sink = pending.clone();
        let time = clock.clone();
        let controller = AudioController::wire_with_audio_services(
            &ui,
            old.clone(),
            Arc::new(|| None),
            Arc::new(|| None),
            Arc::new(|| Ok(vec![])),
            Rc::new(move |selection| {
                assert_eq!(selection.unwrap().endpoint_id.as_deref(), Some("one"));
                let (engine, source) = fake(time.clone());
                sink.replace(Some(source));
                Ok(engine)
            }),
        );
        let file = crate::test_support::wav_file(8192, 192000);
        old.load_a(file.path()).unwrap();
        old.load_b(file.path()).unwrap();
        old.set_extra_mode(true);
        for (i, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            old.play(id);
            old.extra_install(i, PreparedTrack::open(file.path()).unwrap(), Duration::ZERO)
                .unwrap();
            old.extra_play(i, true).unwrap();
        }
        assert!(output.by_ref().take(2048).any(|s| s != 0.));
        output.by_ref().take(1000).for_each(drop);
        for n in 0..=20 {
            at(n * 100);
            controller.handle_output_failure();
            assert_eq!(old.output_failed(), n == 20);
        }
        assert_eq!(old.output_error_reports(), 0);
        assert!(ui.get_audio_startup_warning().contains("clock stalled"));
        let position = old.snapshot(DeckId::A).position;
        for (i, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            old.play(id);
            assert!(!old.snapshot(id).playing);
            assert!(!old.extra_playing(i));
            assert!(old.extra_play(i, true).is_err());
        }
        // Finish a possible in-flight stereo frame before testing the gate.
        output.next();
        let frame = old.rendered_frames();
        assert!(output.by_ref().take(8192).all(|s| s == 0.));
        assert_eq!(old.rendered_frames(), frame);
        assert_eq!(old.snapshot(DeckId::A).position, position);
        ui.invoke_audio_device_reopen();
        controller.poll_device_switch();
        assert!(ui.get_audio_device_switching());
        let mut first = pending.take().unwrap();
        first.by_ref().take(24000).for_each(drop);
        for n in 1..=40 {
            at(2000 + n * 100);
            controller.poll_device_switch();
            assert!(Rc::ptr_eq(&controller.engine.borrow(), &old));
        }
        assert!(!ui.get_audio_device_switching());
        assert!(ui
            .get_audio_device_status()
            .contains("No stable audio clock"));
        assert!(controller.output_candidate.borrow().is_none());
        ui.invoke_audio_device_reopen();
        controller.poll_device_switch();
        let mut second = pending.take().unwrap();
        for n in 1..=3 {
            second.by_ref().take(9600).for_each(drop);
            at(6000 + n * 100);
            controller.poll_device_switch();
            assert_eq!(Rc::ptr_eq(&controller.engine.borrow(), &old), n < 3);
        }
        assert!(!ui.get_audio_device_switching());
        assert!(ui.get_audio_startup_warning().is_empty());
        let current = controller.engine.borrow().clone();
        assert!(!current.output_failed());
        assert_eq!(current.snapshot(DeckId::A).position, position);
        assert!(!current.snapshot(DeckId::A).playing);
        assert!(!current.snapshot(DeckId::B).playing);
        assert!(!current.extra_playing(0) && !current.extra_playing(1));
        assert!(second.by_ref().take(2048).all(|s| s == 0.));
        current.play(DeckId::A);
        assert!(second.by_ref().take(4096).any(|s| s != 0.));
    }

    #[test]
    fn sparse_callbacks_neither_verify_nor_keep_a_failed_output_alive() {
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (engine, mut output) = fake(clock.clone());
        let mut candidate = Candidate::new(engine);
        let mut watch = Watch::default();
        for ms in [100, 550, 1000, 1450, 1900, 2350] {
            clock.set(start + Duration::from_millis(ms));
            output.by_ref().take(4800).for_each(drop);
            assert!(!candidate.ready(false).unwrap());
            assert_eq!(
                watch.stalled(clock.get(), candidate.engine.rendered_frames(), 48000),
                ms == 2350
            );
        }
        for ms in [2450, 2550, 2650] {
            clock.set(start + Duration::from_millis(ms));
            output.by_ref().take(9600).for_each(drop);
            assert_eq!(candidate.ready(false).unwrap(), ms == 2650);
        }
    }

    #[test]
    fn candidate_does_not_accumulate_stale_progress_or_ignore_late_errors() {
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let (engine, mut output) = fake(clock.clone());
        let mut candidate = Candidate::new(engine);
        for ms in [50, 100, 800, 900] {
            clock.set(start + Duration::from_millis(ms));
            output.by_ref().take(9600).for_each(drop);
            assert!(!candidate.ready(false).unwrap());
        }
        candidate.engine.inject_output_failure();
        assert!(candidate.ready(false).unwrap_err().contains("stream error"));
    }

    #[test]
    fn prepared_mutes_survive_reopen_without_resuming_headphones() {
        use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile};
        let song = crate::test_support::wav_samples(&[3200; 12000], 44100, 1);
        let cache = tempfile::tempdir().unwrap();
        crate::portable_set::fixture_frames(cache.path(), song.path(), 12000);
        let hit = PreparedStems::cached_for(
            &mut std::fs::File::open(song.path()).unwrap(),
            cache.path(),
            &StemProfile::LOSSLESS,
            || false,
        )
        .unwrap();
        let audio = Arc::new(crate::stem_control::Audio::load(hit, || false).unwrap());
        let (input, _a) = mixer(4, 44100);
        let (output, _b) = mixer(4, 44100);
        let old = DualDeckEngine::from_mixer(input, 4, 44100);
        let new = DualDeckEngine::from_mixer(output, 4, 44100);
        old.load_a(song.path()).unwrap();
        assert!(old.stem_control(DeckId::A).unwrap().install(audio.clone()));
        let mut mix = crate::stem_control::Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        };
        mix.strips[0].mute = true;
        old.set_stem_mix(DeckId::A, mix).unwrap();
        old.retire_output();
        new.inherit_paused_decks(&old).unwrap();
        new.restore_prepared_mix(&old).unwrap();
        let control = new.stem_control(DeckId::A).unwrap();
        assert!(Arc::ptr_eq(control.audio.get().unwrap(), &audio));
        assert!(control.active() && control.mix().strips[0].mute && !control.cued());
    }
}
