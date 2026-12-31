//! User-triggered work only. One pending edit is scoped to one transport
//! generation. A slot stays occupied until the background worker returns.
use super::*;

#[derive(Default)]
pub(super) struct Slot(Option<Active>);

struct Active {
    started_at: std::time::Instant,
    index: usize,
    library: u64,
    epoch: u64,
    owner: Weak<Control>,
    stop: Arc<AtomicBool>,
    original: Arc<AtomicBool>,
    start: Arc<AtomicU8>,
    pending: Option<Mix>,
    command: i32,
    rx: Receiver<Result<(), String>>,
}

impl Active {
    fn matches(&self, index: usize, ctl: &Control) -> bool {
        self.index == index && std::ptr::eq(self.owner.as_ptr(), ctl)
    }

    fn retire(&self, original: bool) {
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        if original && self.pending.is_none() {
            self.original.store(true, Ordering::Release);
        }
        if let Some(ctl) = self
            .owner
            .upgrade()
            .filter(|ctl| ctl.generation() == self.epoch)
        {
            if self.pending.is_none() {
                ctl.stop_preview_for_audio();
            } else {
                ctl.invalidate_preview();
            }
        }
        self.stop.store(true, Ordering::Release);
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        self.retire(false);
    }
}

impl Slot {
    pub(super) fn busy(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn phase(&self, index: usize, ctl: &Control) -> Option<(bool, i32)> {
        let a = self.0.as_ref()?;
        (a.matches(index, ctl) && !a.stop.load(Ordering::Acquire) && ctl.generation() == a.epoch)
            .then(|| {
                (
                    a.pending.is_none(),
                    i32::from(a.start.load(Ordering::Acquire)),
                )
            })
    }

    pub(super) fn accepts_original(
        &self,
        index: usize,
        ctl: &Control,
        at: std::time::Instant,
    ) -> bool {
        self.phase(index, ctl).is_some() && self.0.as_ref().is_some_and(|a| at >= a.started_at)
    }

    pub(super) fn command(&self) -> i32 {
        self.0.as_ref().map_or(0, |a| a.command)
    }

    pub(super) fn invalidate(&mut self) {
        if let Some(a) = &self.0 {
            a.retire(false);
        }
    }

    pub(super) fn stop(&mut self, index: usize, ctl: &Control, original: bool) -> bool {
        let Some(a) = self.0.as_ref().filter(|a| {
            a.matches(index, ctl) && !a.stop.load(Ordering::Acquire) && ctl.generation() == a.epoch
        }) else {
            return false;
        };
        a.retire(original);
        true
    }

    pub(super) fn protect(&mut self, preload: &mut preload::Preload, reason: &str) {
        if let Some(a) = &self.0 {
            if !a.stop.load(Ordering::Acquire) {
                a.retire(false);
                if a.owner
                    .upgrade()
                    .is_some_and(|ctl| preload.missed(a.index, &ctl, a.library))
                {
                    preload.failure(a.index, reason);
                }
            }
        }
    }

    pub(super) fn poll(
        &mut self,
        c: &AudioController,
        preload: &mut preload::Preload,
        eligible: bool,
    ) -> bool {
        let Some(a) = self.0.as_mut() else {
            return false;
        };
        let engine = c.engine.borrow();
        let id = deck(a.index as i32);
        let current = engine
            .stem_control(id)
            .filter(|ctl| a.matches(a.index, ctl) && a.library == c.library_generation.get());
        let reply = match a.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Disconnected) => Some(Err("Stem worker stopped.".into())),
            Err(TryRecvError::Empty) => None,
        };
        let mut changed = false;
        if !a.stop.load(Ordering::Acquire) {
            let stale = !eligible
                || engine.demand_pcm(id).is_none()
                || current
                    .as_ref()
                    .is_none_or(|ctl| ctl.generation() != a.epoch || ctl.audio.get().is_some());
            if stale || reply.is_some() {
                if current.is_some() {
                    let reason = if stale {
                        "Cancelled"
                    } else {
                        reply
                            .as_ref()
                            .and_then(|r| r.as_ref().err())
                            .map_or(READ_ERROR, String::as_str)
                    };
                    preload.failure(a.index, reason);
                }
                a.retire(false);
                changed = true;
            } else if let Some(ctl) = current {
                let position = engine.display_timing(id).position.as_secs_f64() * f64::from(RATE);
                let ready = ctl
                    .preview_position(position, engine.keylock_factor(id).is_some())
                    .is_some_and(|(_, ready)| ready);
                if let Some(mix) = a.pending {
                    if ready {
                        // set_stem_mix checks the current renderer position a
                        // second time. Never enqueue an edit on a missing page.
                        if ctl.generation() != a.epoch || engine.demand_pcm(id).is_none() {
                            preload.failure(a.index, "Cancelled");
                            a.retire(false);
                        } else if let Err(reason) = engine.set_stem_mix(id, mix) {
                            preload.failure(a.index, &reason);
                            a.retire(false);
                        } else {
                            a.pending = None;
                        }
                        changed = true;
                    }
                } else if !ready || !ctl.active() {
                    if !ready {
                        preload.failure(a.index, READ_ERROR);
                    }
                    a.retire(ready);
                    changed = true;
                }
            }
        }
        if reply.is_some() {
            self.0 = None;
            changed = true;
        }
        if changed {
            engine.release_failed_stems();
        }
        changed
    }
}

impl State {
    pub(super) fn can_demand(
        &self,
        index: usize,
        ctl: &Control,
        generation: u64,
        engine: &Rc<DualDeckEngine>,
    ) -> bool {
        self.job.is_none()
            && !self.on_load.busy()
            && !self.probe.busy()
            && !self.guard.pressure
            && self.probe.allows_demand(engine, self.policy.mode)
            && self.preload.missed(index, ctl, generation)
            && !self.preload.automatic(index, ctl, generation)
            && ctl.can_reserve_demand()
            && engine.demand_pcm(deck(index as i32)).is_some()
    }

    #[cfg(not(feature = "ml-import"))]
    pub(super) fn start_demand(
        &mut self,
        _: &AudioController,
        _: usize,
        _: &Arc<Control>,
        _: Mix,
        _: i32,
    ) -> Result<(), String> {
        Err("Extraction unavailable".into())
    }

    #[cfg(feature = "ml-import")]
    pub(super) fn start_demand(
        &mut self,
        c: &AudioController,
        index: usize,
        ctl: &Arc<Control>,
        mix: Mix,
        command: i32,
    ) -> Result<(), String> {
        let engine = c.engine.borrow();
        let library = c.library_generation.get();
        let generation = self.demand_epoch[index].ok_or("Cancelled")?;
        if !self.can_demand(index, ctl, library, &engine) {
            return Err("Extraction unavailable".into());
        }
        self.guard.admit(&engine)?;
        let id = deck(index as i32);
        let pcm = engine.demand_pcm(id).ok_or("Extraction unavailable")?;
        let snap = engine.snapshot(id);
        let initial = (snap.position.as_secs_f64() * f64::from(RATE)) as usize;
        let stamp = engine.stem_disk_stamp(id).ok_or("Reload the deck.")?;
        let source = Source::new(
            &c.library.borrow(),
            snap.path.ok_or("Reload the deck.")?.to_path_buf(),
            snap.duration.as_secs_f64(),
        );
        let epoch = ctl.reserve_demand(generation)?;
        let stop = Arc::new(AtomicBool::new(false));
        let original = Arc::new(AtomicBool::new(false));
        let start = Arc::new(AtomicU8::default());
        let (tx, rx) = mpsc::channel();
        let active = Active {
            started_at: c.midi_onset.get().unwrap_or_else(std::time::Instant::now),
            index,
            library,
            epoch,
            owner: Arc::downgrade(ctl),
            stop: stop.clone(),
            original: original.clone(),
            start: start.clone(),
            command,
            pending: Some(mix),
            rx,
        };
        let work = Work {
            source,
            stamp,
            pcm,
            initial,
            epoch,
            stop,
            original,
            start,
            owner: Arc::downgrade(ctl),
        };
        self.on_load.worker.submit(move |session| {
            let result = work.run(session).map_err(|e| e.to_string());
            let keep = result.is_ok() && work.original.load(Ordering::Acquire);
            tx.send(result).is_ok() && keep
        })?;
        self.preload.clear_failure(index);
        self.on_load.demand.0 = Some(active);
        Ok(())
    }
}

#[cfg(feature = "ml-import")]
struct Work {
    source: Source,
    stamp: crate::stem_control::DeckSource,
    pcm: Arc<Vec<f32>>,
    initial: usize,
    epoch: u64,
    stop: Arc<AtomicBool>,
    original: Arc<AtomicBool>,
    start: Arc<AtomicU8>,
    owner: Weak<Control>,
}

#[cfg(feature = "ml-import")]
impl Work {
    fn run(&self, session: &mut model_worker::Session) -> Result<(), Box<dyn std::error::Error>> {
        use drdjpro_ui_spike::prepared_stems::CacheStatus;
        let ctl = self.owner.upgrade().ok_or("Cancelled")?;
        let cancelled = || {
            self.stop.load(Ordering::Acquire)
                || ctl.generation() != self.epoch
                || ctl.audio.get().is_some()
        };
        let path = &self.source.path;
        if cancelled() || crate::stem_control::disk_stamp(path) != Some(self.stamp.stamp) {
            return Err("Reload the deck.".into());
        }
        let previous = if let Some((id, weak)) = &self.source.binding {
            weak.upgrade()
                .ok_or("Stem catalog closed")?
                .find_cancellable(path, &self.stop)?
                .filter(|t| t.id == *id)
                .ok_or("Stem catalog closed")?
                .last_verified
        } else {
            None
        };
        if !matches!(
            PreparedStems::inspect_path(path, previous, &cancelled)?,
            CacheStatus::Missing
        ) {
            return Err("Reload the deck.".into());
        }
        let mut writer = ctl.demand_writer(self.epoch, self.pcm.len() / 2, self.initial)?;
        let mut stream = session.demand(&self.pcm, 2, RATE, &cancelled, |warm| {
            self.start
                .store(if warm { 2 } else { 1 }, Ordering::Release)
        })?;
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            while !cancelled() && writer.current() {
                match stream.pull(writer.wanted(), &cancelled)? {
                    Some(chunk) => {
                        if cancelled() {
                            break;
                        }
                        writer.publish(chunk.start, chunk.reset, &chunk.samples)?;
                    }
                    None => std::thread::sleep(std::time::Duration::from_millis(4)),
                }
            }
            Ok(())
        })();
        if result.is_err() {
            ctl.stop_preview_for_audio();
        }
        result?;
        if self.original.load(Ordering::Acquire) && ctl.generation() == self.epoch {
            stream.finish();
            return Ok(());
        }
        Err("Cancelled".into())
    }
}

#[cfg(all(test, feature = "ml-import"))]
pub(super) fn exercise() {
    use std::time::{Duration, Instant};
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let d = ui.global::<StemDialog>();
    let (mixer, mut out) = rodio::mixer::mixer(4, RATE);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 4, RATE));
    let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    let file = crate::test_support::wav_samples(&vec![4096; 2 * 16384], RATE, 2);
    let path = file.path().canonicalize().unwrap();
    let wait = |done: &dyn Fn() -> bool| {
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            c.poll_stems();
            if done() {
                break;
            }
            assert!(
                Instant::now() < until,
                "Timed out waiting for stem controller"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    d.invoke_choose_mode(4);
    engine.load_a(&path).unwrap();
    wait(&|| d.get_left_stems().phase == StemPhase::Unavailable);
    assert!(!d.get_left_stems().can_demand);
    d.invoke_deck_action(0, 0);
    assert!(!c.stems.borrow().on_load.busy());
    // Simulate only the controller-side decision. The isolated subprocess
    // has no ORT or model installation, and must fail closed on a real request.
    c.stems.borrow_mut().probe.simulate_demand(&engine);
    c.poll_stems();
    assert!(d.get_left_stems().can_demand);
    let at = Instant::now();
    engine.seek_percent(DeckId::A, 10.).unwrap();
    c.midi_onset.set(Some(at));
    d.invoke_deck_action(0, 0);
    c.poll_stems();
    d.invoke_deck_action(0, 0);
    c.midi_onset.set(None);
    assert!(!c.stems.borrow().on_load.busy());
    engine.play(DeckId::A);
    engine.censor(DeckId::A, true).unwrap();
    c.poll_stems();
    assert!(!d.get_left_stems().can_demand);
    engine.censor(DeckId::A, false).unwrap();
    c.poll_stems();
    d.invoke_deck_action(0, 0);
    assert!(d.get_left_stems().on_demand);
    assert_eq!(d.get_left_stems().phase, StemPhase::Preparing);
    wait(&|| !c.stems.borrow().on_load.busy());
    assert_eq!(d.get_left_stems().phase, StemPhase::Error);
    assert!(!engine.stem_control(DeckId::A).unwrap().active());
    for scenario in 0..8 {
        d.invoke_choose_mode(4);
        engine.load_a(&path).unwrap();
        c.stems.borrow_mut().probe.simulate_demand(&engine);
        wait(&|| d.get_left_stems().can_demand);
        let ctl = engine.stem_control(DeckId::A).unwrap();
        let epoch = ctl.reserve_demand(ctl.generation()).unwrap();
        let mut writer = ctl.demand_writer(epoch, 16384, 0).unwrap();
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let original = Arc::new(AtomicBool::new(false));
        let mut mix = Mix {
            enabled: true,
            ..Default::default()
        };
        mix.strips[1].mute = true;
        c.stems.borrow_mut().on_load.demand.0 = Some(Active {
            started_at: Instant::now(),
            index: 0,
            library: c.library_generation.get(),
            epoch,
            owner: Arc::downgrade(&ctl),
            stop: stop.clone(),
            original: original.clone(),
            start: Arc::new(AtomicU8::new(2)),
            command: 1,
            pending: Some(mix),
            rx,
        });
        c.poll_stems();
        assert!(d.get_left_stems().on_demand);
        assert_eq!(d.get_left_stems().model_start, 2);
        assert_eq!(d.get_left_stems().pending_command, 1);
        assert!(!ctl.active());
        d.invoke_deck_action(0, 2);
        assert!(!ctl.active());
        match scenario {
            0 => d.invoke_deck_action(0, 6),
            1 => ctl.invalidate_preview(),
            7 => {
                engine.play(DeckId::A);
                out.by_ref().take(4 * 17000).for_each(drop);
                assert!(engine.demand_pcm(DeckId::A).is_none());
            }
            2 => d.invoke_choose_mode(2),
            3 => {
                engine.eject(DeckId::A);
                engine.load_a(&path).unwrap();
            }
            _ => {
                let pending_onset = Instant::now();
                writer.publish(0, true, &vec![[0.125; 8]; 8192]).unwrap();
                c.poll_stems();
                assert!(ctl.active() && ctl.mix().strips[1].mute && !ctl.mix().strips[2].mute);
                assert_eq!(d.get_left_stems().phase, StemPhase::Ready);
                match scenario {
                    4 => {
                        c.midi_onset.set(Some(pending_onset));
                        d.invoke_deck_action(0, 2);
                        assert!(!ctl.mix().strips[2].mute);
                        d.invoke_deck_action(0, 4);
                        c.midi_onset.set(None);
                    }
                    5 => engine.set_extra_mode(true),
                    _ => ctl.invalidate_preview(),
                }
            }
        }
        c.poll_stems();
        assert!(stop.load(Ordering::Acquire));
        assert_eq!(original.load(Ordering::Acquire), scenario == 4);
        assert!(!writer.current());
        assert!(!engine.stem_control(DeckId::A).unwrap().active());
        drop(writer);
        tx.send(Ok(())).unwrap();
        c.poll_stems();
        assert!(!c.stems.borrow().on_load.busy());
        assert!(!engine.stem_control(DeckId::A).unwrap().active());
        engine.set_extra_mode(false);
        engine.eject(DeckId::A);
    }
}
