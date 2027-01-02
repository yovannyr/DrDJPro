//! Control-thread backpressure for the sole separation slot. The audio
//! callback already publishes a frame count, including during silent output.
use super::*;
use std::time::{Duration, Instant, SystemTime};

const INTERVAL: Duration = Duration::from_millis(500);
const GAP: Duration = Duration::from_secs(2);
const BUSY: &str = "Playback has priority. Try again when the load drops.";
const PAUSE: &str = "Stem queue paused to protect playback.";
const PRESSURE: &str = "Separation stopped to protect playback. Retest the device.";
const MEMORY: &str = "Insufficient memory for separation. Retest the device.";
pub(super) const SUSPEND: &str = "Playback monitoring interrupted. Retest the device.";
const DEVICE: &str = "Audio setup changed. Retest the device.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Pause,
    Stop(&'static str),
}

#[derive(Clone, Copy)]
struct Tick {
    time: Instant,
    wall: SystemTime,
    frames: u64,
}

#[derive(Default)]
pub(super) struct Guard {
    last: Option<Tick>,
    pub(super) manual: Option<std::rc::Weak<DualDeckEngine>>,
    pub(super) pressure: bool,
    pub(super) cancelled: Option<&'static str>,
}

impl Guard {
    fn sample(
        &mut self,
        now: Tick,
        rate: u32,
        buffer: Option<u32>,
        memory: impl FnOnce() -> Option<u64>,
    ) -> Option<Action> {
        let late = self.last.and_then(|previous| {
            let elapsed = now.time.checked_duration_since(previous.time)?;
            Some((
                elapsed,
                now.wall.duration_since(previous.wall).ok(),
                previous.frames,
            ))
        });
        if let Some((elapsed, wall, _)) = late {
            if elapsed >= GAP || wall.is_none_or(|elapsed| elapsed >= GAP) {
                self.last = Some(now);
                self.pressure = false;
                return Some(Action::Stop(SUSPEND));
            }
            let period =
                Duration::from_secs_f64(f64::from(buffer.unwrap_or(4096)) / f64::from(rate.max(1)));
            if elapsed < INTERVAL.max(period) {
                return None;
            }
        }
        self.last = Some(now);
        // Allow two entire device blocks of jitter. This coarse deficit
        // detector is not a substitute for loopback or deadline measurements.
        let deficit = late.is_some_and(|(elapsed, _, previous)| {
            let expected = elapsed.as_secs_f64() * f64::from(rate);
            let actual = now.frames.saturating_sub(previous) as f64;
            actual == 0. || actual + 2. * f64::from(buffer.unwrap_or(4096)) < 0.8 * expected
        });
        let free = memory();
        if free.is_some_and(|m| m < 512) {
            self.pressure = true;
            return Some(Action::Stop(MEMORY));
        }
        let pressure = deficit || free.is_some_and(|m| m < 1024);
        let sustained = pressure && self.pressure;
        self.pressure = pressure;
        if sustained {
            Some(Action::Stop(PRESSURE))
        } else if pressure {
            Some(Action::Pause)
        } else {
            None
        }
    }

    pub(super) fn admit(&self, engine: &DualDeckEngine) -> Result<(), String> {
        if engine.output_failed() {
            return Err(DEVICE.into());
        }
        check_memory()?;
        if self.pressure {
            return Err(BUSY.into());
        }
        Ok(())
    }

    fn disarm(&mut self) {
        self.last = None;
        self.pressure = false;
    }
}

#[cfg(target_os = "windows")]
fn available_mib() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: a writable, correctly sized MEMORYSTATUSEX is live for this call.
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    Some(m.ullAvailPhys.min(m.ullAvailPageFile) >> 20)
}

#[cfg(not(target_os = "windows"))]
fn available_mib() -> Option<u64> {
    None
}

pub(super) fn check_memory() -> Result<(), String> {
    if available_mib().is_some_and(|m| m < 512) {
        Err(MEMORY.into())
    } else {
        Ok(())
    }
}

impl State {
    fn protect(&mut self, controller: &AudioController, action: Action) {
        let job = self.job.as_ref().filter(|j| matches!(j.op, 0 | 1));
        // First close the batch gate, even for an immediate hard stop.
        let paused = job
            .and_then(|j| j.batch.as_ref())
            .is_some_and(|q| q.pause_for_audio());
        let Action::Stop(reason) = action else {
            if paused {
                controller.stem_status(PAUSE);
            }
            return;
        };
        if let Some(job) = job {
            if !job.cancel.swap(true, Ordering::AcqRel) {
                self.guard.cancelled = Some(reason);
            }
        }
        let had_probe = self.probe.monitoring();
        self.on_load
            .stop_for_audio(controller, &mut self.preload, reason);
        self.probe.reset();
        controller.engine.borrow().release_failed_stems();
        if let Some(ui) = controller.ui.upgrade() {
            let d = ui.global::<StemDialog>();
            if had_probe {
                d.set_probe_key("".into());
                d.set_probe_details(if reason == DEVICE {
                    Default::default()
                } else {
                    reason.into()
                });
                d.set_probe_status(if reason == DEVICE { 9 } else { 11 });
            }
            if self.open {
                d.set_status(reason.into());
            }
        }
    }
}

impl AudioController {
    pub(super) fn check_stem_pressure(&self) {
        let mut state = self.stems.borrow_mut();
        let engine = self.engine.borrow();
        let watching = state.probe.monitoring()
            || state.on_load.monitoring()
            || state
                .job
                .as_ref()
                .is_some_and(|j| matches!(j.op, 0 | 1) && !j.cancel.load(Ordering::Acquire));
        if !watching {
            state.guard.disarm();
            return;
        }
        let replaced = state
            .guard
            .manual
            .as_ref()
            .is_some_and(|owner| !owner.ptr_eq(&Rc::downgrade(&engine)));
        let action = if replaced || engine.output_failed() || state.probe.changed(&engine) {
            Some(Action::Stop(DEVICE))
        } else if engine.stem_sample_format().is_some() {
            let now = Tick {
                time: Instant::now(),
                wall: SystemTime::now(),
                frames: engine.rendered_frames(),
            };
            state.guard.sample(
                now,
                engine.output_rate(),
                engine.stem_stream_config().0,
                available_mib,
            )
        } else {
            None
        };
        drop(engine);
        drop(state);
        if let Some(action) = action {
            self.apply_stem_pressure(action);
        }
    }

    pub(super) fn apply_stem_pressure(&self, action: Action) {
        let mut state = self.stems.borrow_mut();
        state.protect(self, action);
        let refresh = matches!(action, Action::Stop(_)) && state.open;
        drop(state);
        // An unrelated export dialog may still own the foreground slot.
        // Never wait for its response to clear the retired preview's UI.
        if refresh {
            self.refresh_stems();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backpressure_distinguishes_jitter_memory_suspend_and_persistent_stall() {
        let start = Instant::now();
        let tick = |ms: u64, frames| Tick {
            time: start + Duration::from_millis(ms),
            wall: SystemTime::UNIX_EPOCH + Duration::from_millis(ms),
            frames,
        };
        let mut g = Guard::default();
        let sample = |g: &mut Guard, at, free| g.sample(at, 48000, Some(512), || Some(free));
        assert_eq!(sample(&mut g, tick(0, 0), 2048), None);
        assert_eq!(
            g.sample(tick(100, 0), 48000, Some(512), || panic!("too early")),
            None
        );
        assert_eq!(sample(&mut g, tick(500, 23000), 2048), None);
        assert_eq!(sample(&mut g, tick(1000, 23000), 2048), Some(Action::Pause));
        assert_eq!(sample(&mut g, tick(1500, 47000), 2048), None);
        assert_eq!(sample(&mut g, tick(2000, 50000), 2048), Some(Action::Pause));
        assert_eq!(
            sample(&mut g, tick(2500, 51000), 2048),
            Some(Action::Stop(PRESSURE))
        );
        g.disarm();
        assert_eq!(sample(&mut g, tick(3000, 0), 1024), None);
        assert_eq!(sample(&mut g, tick(3500, 24000), 512), Some(Action::Pause));
        assert_eq!(
            sample(&mut g, tick(4000, 48000), 512),
            Some(Action::Stop(PRESSURE))
        );
        g.disarm();
        assert_eq!(
            sample(&mut g, tick(5000, 0), 511),
            Some(Action::Stop(MEMORY))
        );
        let jumped = Tick {
            wall: tick(20000, 0).wall,
            ..tick(5050, 2400)
        };
        assert_eq!(sample(&mut g, jumped, 2048), Some(Action::Stop(SUSPEND)));
        assert_eq!(
            sample(&mut g, tick(5100, 4800), 2048),
            Some(Action::Stop(SUSPEND))
        );
        assert_eq!(
            sample(&mut g, tick(7100, 100800), 2048),
            Some(Action::Stop(SUSPEND))
        );
    }

    #[test]
    fn manual_preparation_stops_on_engine_replacement_without_a_probe() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let engine = || {
            let (mixer, _out) = rodio::mixer::mixer(4, 48000);
            Rc::new(DualDeckEngine::from_mixer(mixer, 4, 48000))
        };
        let c = AudioController::wire(&ui, engine(), Arc::new(|| None), Arc::new(|| None));
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut s = c.stems.borrow_mut();
            assert!(!s.probe.monitoring());
            s.guard.manual = Some(Rc::downgrade(&c.engine.borrow()));
            s.job = Some(Job {
                rx,
                cancel: cancel.clone(),
                batch: None,
                op: 0,
                generation: c.library_generation.get(),
                owner: Weak::new(),
                started: Instant::now(),
                estimate: None,
                percent: Arc::new(AtomicU8::new(0)),
            });
        }
        c.check_stem_pressure();
        assert!(!cancel.load(Ordering::Acquire));
        c.engine.replace(engine());
        c.check_stem_pressure();
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(c.stems.borrow().guard.cancelled, Some(DEVICE));
        drop(tx);
        c.poll_stems();
        assert!(c.stems.borrow().guard.manual.is_none());
    }

    #[test]
    fn pause_precedes_cancellation_and_a_late_success_cannot_replace_the_reason() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let d = ui.global::<StemDialog>();
        let (mixer, _out) = rodio::mixer::mixer(4, 48000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 4, 48000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let q = Arc::new(queue::Batch::new(&[Source {
            path: "test.wav".into(),
            seconds: 1.,
            binding: None,
        }]));
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut s = c.stems.borrow_mut();
            s.open = true;
            s.batch = Some(q.clone());
            s.job = Some(Job {
                rx,
                cancel: cancel.clone(),
                batch: Some(q.clone()),
                generation: c.library_generation.get(),
                op: 1,
                owner: Weak::new(),
                started: Instant::now(),
                estimate: None,
                percent: Arc::new(AtomicU8::new(0)),
            });
            s.protect(&c, Action::Pause);
        }
        c.poll_stems();
        assert!(d.get_paused() && !cancel.load(Ordering::Acquire));
        assert_eq!(d.get_status(), PAUSE);
        c.stems.borrow_mut().guard.pressure = true;
        d.invoke_queue_control(1, 0);
        assert!(d.get_paused());
        c.stems.borrow_mut().protect(&c, Action::Stop(PRESSURE));
        assert!(cancel.load(Ordering::Acquire));
        let mut order = std::collections::VecDeque::from([0]);
        assert!(q.advance(&mut order, &cancel).is_err());
        assert_eq!(order.len(), 1);
        tx.send(Ok(Reply {
            message: "late".into(),
            ..Default::default()
        }))
        .unwrap();
        c.poll_stems();
        assert!(c.stems.borrow().job.is_none());
        assert!(!d.get_paused());
        assert_eq!(d.get_status(), PRESSURE);
        c.stems.borrow_mut().guard.pressure = true;
        for op in [0, 1] {
            assert_eq!(c.start_stem_action(op).unwrap_err(), BUSY);
        }
        c.stems.borrow_mut().guard.disarm();
        engine.inject_output_failure();
        for op in [0, 1] {
            assert_eq!(c.start_stem_action(op).unwrap_err(), DEVICE);
        }
        assert!(c.stems.borrow().job.is_none());
    }
}
