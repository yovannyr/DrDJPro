//! Only automatic deck misses go through this single background slot.
//! Keep cancellation and renderer lifetime separate from foreground jobs.
use super::*;

struct Request {
    start: Arc<AtomicU8>,
    owner: Weak<Control>,
    library: u64,
    transport: u64,
    index: usize,
    frames: usize,
    cancel: Arc<AtomicBool>,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Request {
    fn matches(&self, index: usize, ctl: &Control) -> bool {
        self.index == index && std::ptr::eq(self.owner.as_ptr(), ctl)
    }

    fn current(&self, c: &AudioController) -> Option<Arc<Control>> {
        let engine = c.engine.borrow();
        engine.stem_control(deck(self.index as i32)).filter(|ctl| {
            self.library == c.library_generation.get() && self.matches(self.index, ctl)
        })
    }

    fn stale(&self, ctl: &Control) -> bool {
        self.cancel.load(Ordering::Acquire)
            || ctl.generation() != self.transport
            || ctl.audio.get().is_some()
    }
}

struct Task {
    request: Request,
    rx: Receiver<Result<Reply, String>>,
}

struct Published {
    request: Request,
    audio: Arc<Audio>,
}

#[derive(Default)]
pub(super) struct Scheduler {
    pub(super) demand: demand::Slot,
    pub(super) worker: model_worker::ModelWorker,
    running: Option<Task>,
    // A verified, pinned result can keep feeding an active preview. Never
    // replace its playing window by a cold cache reader at the file start.
    published: [Option<Published>; 2],
    last: [Option<(i32, bool)>; 2],
}

impl Scheduler {
    pub(super) fn busy(&self) -> bool {
        self.running.is_some() || self.demand.busy()
    }

    pub(super) fn monitoring(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|t| !t.request.cancel.load(Ordering::Acquire))
            || self.demand.busy()
            || self.published.iter().any(Option::is_some)
    }

    pub(super) fn stop_for_audio(
        &mut self,
        c: &AudioController,
        preload: &mut preload::Preload,
        reason: &str,
    ) {
        self.demand.protect(preload, reason);
        let engine = c.engine.borrow();
        for (i, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            if let Some(ctl) = engine.stem_control(id) {
                if self.request(i, &ctl).is_some()
                    || preload.automatic(i, &ctl, c.library_generation.get())
                {
                    ctl.stop_preview_for_audio();
                    preload.failure(i, reason);
                }
            }
        }
        self.invalidate();
    }

    pub(super) fn start_state(&self, index: usize, ctl: &Control) -> i32 {
        self.request(index, ctl).map_or(0, |request| {
            i32::from(request.start.load(Ordering::Acquire))
        })
    }

    pub(super) fn invalidate(&mut self) {
        self.demand.invalidate();
        self.worker.clear();
        if let Some(task) = &mut self.running {
            task.request.cancel.store(true, Ordering::Release);
            // Keep the worker slot until exit, but never let an obsolete
            // reply or a second Cancel target the successor lookup.
            task.request.owner = Weak::new();
        }
        self.published = Default::default();
    }

    fn request(&self, index: usize, ctl: &Control) -> Option<&Request> {
        self.running
            .as_ref()
            .map(|t| &t.request)
            .filter(|r| r.matches(index, ctl))
            .or_else(|| {
                self.published[index]
                    .as_ref()
                    .map(|p| &p.request)
                    .filter(|r| r.matches(index, ctl))
            })
    }

    pub(super) fn cancel(&self, index: usize, ctl: &Control) -> bool {
        if let Some(req) = self.request(index, ctl).filter(|r| !r.stale(ctl)) {
            req.cancel.store(true, Ordering::Release);
            return true;
        }
        false
    }

    pub(super) fn position(
        &self,
        index: usize,
        ctl: &Control,
        engine: &DualDeckEngine,
    ) -> Option<(i32, bool)> {
        let r = self.request(index, ctl)?;
        if r.stale(ctl) || ctl.failed() {
            return None;
        }
        let id = deck(index as i32);
        let pos = engine.display_timing(id).position.as_secs_f64() * f64::from(RATE);
        let (frames, ready) = ctl
            .preview_position(pos, engine.keylock_factor(id).is_some())
            .unwrap_or_default();
        let percent = if self.published[index].is_some() {
            100
        } else {
            (frames.saturating_mul(100) / r.frames.max(1)).min(99) as i32
        };
        Some((percent, ready))
    }

    fn receive(&mut self, c: &AudioController, preload: &mut preload::Preload, eligible: bool) {
        let Some(task) = self.running.as_ref() else {
            return;
        };
        let request = &task.request;
        let current = request.current(c);
        if !eligible || current.as_ref().is_none_or(|ctl| request.stale(ctl)) {
            request.cancel.store(true, Ordering::Release);
        }
        // The worker watches reader failure independently. Do not mask
        // an I/O failure or producer revocation as a user cancellation.
        if current
            .as_ref()
            .is_some_and(|ctl| !request.stale(ctl) && ctl.failed())
        {
            preload.failure(request.index, READ_ERROR);
        }
        let result = match task.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Stem worker stopped.".into()),
            Ok(result) => result,
        };
        let Some(Task { request, .. }) = self.running.take() else {
            return;
        };
        let Some(ctl) = current else {
            self.worker.clear();
            return;
        };
        let i = request.index;
        if request.stale(&ctl) || !eligible {
            self.worker.clear();
            if eligible && ctl.audio.get().is_none() {
                preload.failure(i, "Cancelled");
            }
            return;
        }
        if result.is_err() || ctl.failed() {
            self.worker.clear();
            ctl.stop_preview_for_audio();
        }
        if ctl.failed() {
            let reason = result
                .as_ref()
                .err()
                .filter(|e| !e.eq_ignore_ascii_case("cancelled"))
                .map_or(READ_ERROR, String::as_str);
            preload.failure(i, reason);
            return;
        }
        match result {
            Ok(Reply {
                audio: Some(audio),
                bound,
                ..
            }) => {
                preload.record(i, request.owner.clone(), request.library, bound);
                if !ctl.install(audio.clone()) && ctl.audio.get().is_none() {
                    self.published[i] = Some(Published { request, audio });
                }
            }
            Ok(_) => preload.failure(i, "Stem worker stopped."),
            Err(reason) => preload.failure(i, &reason),
        }
    }

    pub(super) fn poll(
        &mut self,
        c: &AudioController,
        preload: &mut preload::Preload,
        eligible: bool,
        dispatch: bool,
        allow_demand: bool,
    ) -> bool {
        if !eligible && !allow_demand {
            self.worker.clear();
        }
        let was_running = self.busy();
        self.receive(c, preload, eligible);
        let mut changed = self.demand.poll(c, preload, allow_demand) || was_running != self.busy();
        let engine = c.engine.borrow();
        for (i, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            let Some(ctl) = engine.stem_control(id) else {
                self.published[i] = None;
                self.last[i] = None;
                continue;
            };
            let generation = c.library_generation.get();
            if let Some(p) = &self.published[i] {
                if p.request.library != generation || !p.request.matches(i, &ctl) || !eligible {
                    self.published[i] = None;
                } else if p.request.cancel.load(Ordering::Acquire)
                    || p.request.transport != ctl.generation()
                {
                    preload.failure(i, "Cancelled");
                    self.published[i] = None;
                } else if ctl.failed() || p.audio.failed() {
                    ctl.stop_preview_for_audio();
                    preload.failure(i, READ_ERROR);
                    self.published[i] = None;
                } else if !ctl.active() && ctl.install(p.audio.clone()) {
                    self.published[i] = None;
                    changed = true;
                }
            }
            if !eligible {
                let _ = preload.candidate(i, &ctl, generation);
            } else if dispatch && !self.busy() {
                if let Some(transport) = preload.candidate(i, &ctl, generation) {
                    match Task::start(c, &engine, i, ctl.clone(), transport, &mut self.worker) {
                        Ok(task) => self.running = Some(task),
                        Err(reason) => preload.failure(i, &reason),
                    }
                }
            }
            let now = self.position(i, &ctl, &engine);
            changed |= now != self.last[i];
            self.last[i] = now;
        }
        if changed {
            // Dropping a failed request may invalidate a PFL between the
            // initial engine poll and this refresh. Release routing now.
            engine.release_failed_stems();
        }
        changed
    }
}

impl Task {
    fn start(
        c: &AudioController,
        engine: &DualDeckEngine,
        index: usize,
        ctl: Arc<Control>,
        transport: u64,
        worker: &mut model_worker::ModelWorker,
    ) -> Result<Self, String> {
        guard::check_memory()?;
        let id = deck(index as i32);
        let snap = engine.snapshot(id);
        let path = snap.path.ok_or("Reload the deck.")?;
        let stamp = engine.stem_disk_stamp(id).ok_or("Reload the deck.")?;
        let source = Source::new(
            &c.library.borrow(),
            path.to_path_buf(),
            snap.duration.as_secs_f64(),
        );
        let frames = (source.seconds * f64::from(RATE)).round() as usize;
        let request = Request {
            start: Arc::default(),
            owner: Arc::downgrade(&ctl),
            library: c.library_generation.get(),
            transport,
            index,
            frames,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (tx, rx) = mpsc::channel();
        let stop = request.cancel.clone();
        let owner = request.owner.clone();
        let start = request.start.clone();
        worker.submit(move |session| {
            let result = run(
                source,
                stamp,
                owner,
                transport,
                frames,
                stop.clone(),
                (session, &start),
            )
            .map_err(|e| e.to_string());
            let keep = result.is_ok() && !stop.load(Ordering::Acquire);
            tx.send(result).is_ok() && keep
        })?;
        Ok(Self { request, rx })
    }
}

#[cfg(not(feature = "ml-import"))]
fn run(
    _: Source,
    _: crate::stem_control::DeckSource,
    _: Weak<Control>,
    _: u64,
    _: usize,
    _: Arc<AtomicBool>,
    _: (&mut model_worker::Session, &AtomicU8),
) -> Result<Reply, String> {
    Err("Extraction unavailable".into())
}

#[cfg(feature = "ml-import")]
fn run(
    source: Source,
    stamp: crate::stem_control::DeckSource,
    owner: Weak<Control>,
    transport: u64,
    frames: usize,
    stop: Arc<AtomicBool>,
    (session, start): (&mut model_worker::Session, &AtomicU8),
) -> Result<Reply, Box<dyn std::error::Error>> {
    use drdjpro_ui_spike::prepared_stems::CacheStatus;
    let cancelled = || {
        stop.load(Ordering::Acquire)
            || owner.upgrade().is_none_or(|ctl| {
                ctl.generation() != transport || ctl.audio.get().is_some() || ctl.failed()
            })
    };
    let path = &source.path;
    let unchanged = || crate::stem_control::disk_stamp(path) == Some(stamp.stamp);
    if cancelled() || !unchanged() {
        return Err("Cancelled".into());
    }
    let catalog = source.binding;
    let previous = if let Some((id, weak)) = &catalog {
        let db = weak.upgrade().ok_or("Stem catalog closed")?;
        db.find_cancellable(path, &stop)?
            .filter(|t| t.id == *id)
            .ok_or("Stem catalog closed")?
            .last_verified
    } else {
        None
    };
    // A background cache lookup alone is NOT permission to repair or
    // replace anything. Distinguish invalid, partial and stale here.
    let file = match PreparedStems::inspect_path(path, previous, &cancelled)? {
        CacheStatus::Ready => PreparedStems::cached_path(path, cancelled)?,
        CacheStatus::Missing => session.prepare(
            path,
            stamp.media_sha256,
            frames as u64,
            cancelled,
            |warm| start.store(if warm { 2 } else { 1 }, Ordering::Release),
            |pages| {
                owner.upgrade().ok_or("Cancelled")?.attach_preview(
                    transport,
                    frames,
                    pages,
                    stop.clone(),
                )?;
                Ok(())
            },
        )?,
        _ => return Err("Stem read failed. Check the cache and reload the deck.".into()),
    };
    if cancelled()
        || !unchanged()
        || file.frame_count() != frames as u64
        || file.identity().media_sha256 != stamp.media_sha256
    {
        return Err("Reload the deck.".into());
    }
    if let Some((id, db)) = &catalog {
        db.upgrade()
            .ok_or("Stem catalog closed")?
            .bind(*id, path, &file, &stop)?;
    }
    let audio = Audio::load(file, cancelled)?;
    if cancelled() || !unchanged() {
        return Err("Cancelled".into());
    }
    Ok(Reply {
        audio: Some(Arc::new(audio)),
        bound: catalog.is_some(),
        ..Default::default()
    })
}

#[cfg(test)]
pub(super) fn exercise() {
    use drdjpro_ui_spike::prepared_stems::cache_directory;
    use std::time::{Duration, Instant};
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let d = ui.global::<StemDialog>();
    let (mixer, _out) = rodio::mixer::mixer(4, RATE);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 4, RATE));
    let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    let cache = cache_directory().unwrap();
    let file = crate::test_support::wav_file(8100, 4800);
    let path = file.path().canonicalize().unwrap();
    d.invoke_choose_mode(3);
    engine.load_a(&path).unwrap();
    c.poll_stems();
    let end = Instant::now() + Duration::from_secs(8);
    while d.get_left_stems().phase == StemPhase::Checking {
        assert!(Instant::now() < end);
        c.poll_stems();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(d.get_left_stems().phase, StemPhase::Unavailable);
    assert!(!c.stems.borrow().on_load.busy());
    // A owns the one production slot. A real cache miss on B must
    // remain visible and cancellable until that slot is released.
    {
        let ctl = engine.stem_control(DeckId::A).unwrap();
        let request = Request {
            start: Arc::default(),
            owner: Arc::downgrade(&ctl),
            library: c.library_generation.get(),
            transport: ctl.generation(),
            index: 0,
            frames: 4410,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let (tx, rx) = mpsc::channel();
        engine.load_b(&path).unwrap();
        let dispatch = || {
            let mut s = c.stems.borrow_mut();
            let State {
                on_load, preload, ..
            } = &mut *s;
            preload.poll(&c, true);
            on_load.poll(&c, preload, true, true, false);
            drop(s);
            c.refresh_stem_bars();
        };
        dispatch();
        assert_eq!(d.get_right_stems().phase, StemPhase::Checking);
        assert!(d.get_right_stems().on_load);
        d.invoke_deck_action(1, 5);
        assert!(c.stems.borrow().open && c.stems.borrow().job.is_none());
        d.invoke_dismiss();
        c.stems.borrow_mut().on_load.running = Some(Task { request, rx });
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            dispatch();
            if d.get_right_stems().phase == StemPhase::Preparing {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        d.invoke_deck_action(1, 6);
        assert_eq!(d.get_right_stems().phase, StemPhase::Cancelled);
        tx.send(Err("Cancelled".into())).unwrap();
        dispatch();
        dispatch();
        assert!(!c.stems.borrow().on_load.busy());
        assert_eq!(d.get_right_stems().phase, StemPhase::Cancelled);
        engine.eject(DeckId::B);
    }
    let folder = crate::portable_set::fixture_frames(&cache, &path, 4410);
    let read = || {
        let file = PreparedStems::cached_path(&path, || false).unwrap();
        Arc::new(Audio::load(file, || false).unwrap())
    };
    let poll = || {
        let mut s = c.stems.borrow_mut();
        let State {
            on_load, preload, ..
        } = &mut *s;
        on_load.poll(&c, preload, true, false, false);
        drop(s);
        c.refresh_stems();
    };
    for scenario in (0..7).chain([8, 7]) {
        if scenario == 3 {
            d.invoke_choose_mode(3);
        }
        if scenario != 0 {
            engine.eject(DeckId::A);
            engine.load_a(&path).unwrap();
        }
        let ctl = engine.stem_control(DeckId::A).unwrap();
        c.stems.borrow_mut().preload.record(
            0,
            Arc::downgrade(&ctl),
            c.library_generation.get(),
            false,
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let request = Request {
            start: Arc::default(),
            owner: Arc::downgrade(&ctl),
            library: c.library_generation.get(),
            transport: ctl.generation(),
            index: 0,
            frames: 4410,
            cancel: cancel.clone(),
        };
        c.stems.borrow_mut().on_load.running = Some(Task { request, rx });
        let visible = crate::stem_control::attach_test_prefix(&ctl, 4410, cancel.clone());
        let start = c
            .stems
            .borrow()
            .on_load
            .running
            .as_ref()
            .unwrap()
            .request
            .start
            .clone();
        for phase in [0, 1, 2] {
            start.store(phase, Ordering::Release);
            poll();
            assert_eq!(d.get_left_stems().model_start, i32::from(phase));
        }
        poll();
        let bar = d.get_left_stems();
        assert!(bar.on_load && bar.phase == StemPhase::Preparing);
        d.invoke_deck_action(0, 0);
        assert!(!ctl.active());
        if scenario == 6 {
            d.invoke_deck_action(0, 5);
            tx.send(Err("Stem worker stopped.".into())).unwrap();
            poll();
            assert!(!d.get_ready() && !ctl.active());
            assert_eq!(d.get_status(), "Stem worker stopped.");
            d.invoke_dismiss();
            continue;
        }
        visible.store(1, Ordering::Release);
        let end = Instant::now() + Duration::from_secs(3);
        while d.get_left_stems().phase != StemPhase::Ready {
            assert!(Instant::now() < end);
            poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(d.get_left_stems().on_load && d.get_left_stems().progress < 100);
        d.invoke_deck_action(0, 1);
        assert!(ctl.active() && ctl.mix().strips[1].mute);
        if scenario >= 4 {
            d.invoke_deck_action(0, 5);
            d.invoke_adjust(0, 3, 1);
            assert!(d.get_ready() && d.get_mixing() && ctl.cued());
            if scenario == 8 {
                tx.send(Ok(Reply {
                    audio: Some(read()),
                    ..Default::default()
                }))
                .unwrap();
                poll();
                assert!(d.get_left_stems().progress == 100 && ctl.cued());
                let (hold, rx) = mpsc::channel();
                c.stems.borrow_mut().job = Some(Job {
                    batch: None,
                    rx,
                    cancel: Default::default(),
                    percent: Default::default(),
                    owner: Arc::downgrade(&ctl),
                    generation: c.library_generation.get(),
                    op: 2,
                    started: Instant::now(),
                    estimate: None,
                });
                c.apply_stem_pressure(guard::Action::Stop(guard::SUSPEND));
                assert!(d.get_busy());
                assert!(!d.get_ready() && !d.get_mixing() && !ctl.active() && !ctl.cued());
                assert!(!d.get_rows().row_data(0).unwrap().pfl);
                assert_eq!(d.get_status(), guard::SUSPEND);
                assert!(!c
                    .stems
                    .borrow()
                    .job
                    .as_ref()
                    .unwrap()
                    .cancel
                    .load(Ordering::Acquire));
                hold.send(Err("Cancelled".into())).unwrap();
                c.poll_stems();
                d.invoke_dismiss();
                continue;
            }
            if scenario == 7 {
                engine.load_b(&path).unwrap();
                let prepared = engine.stem_control(DeckId::B).unwrap();
                assert!(prepared.install(read()));
                let mut mix = Mix {
                    enabled: true,
                    ..Default::default()
                };
                mix.strips[2].mute = true;
                engine.set_stem_mix(DeckId::B, mix).unwrap();
                engine.inject_output_failure();
                c.poll_stems();
                assert!(cancel.load(Ordering::Acquire));
                assert!(!ctl.cued() && !ctl.active() && !d.get_ready() && !d.get_mixing());
                assert_eq!(d.get_left_stems().phase, StemPhase::Error);
                assert_eq!(d.get_status(), "Audio setup changed. Retest the device.");
                assert!(prepared.active() && prepared.mix().strips[2].mute && !prepared.failed());
                tx.send(Ok(Reply {
                    audio: Some(read()),
                    ..Default::default()
                }))
                .unwrap();
                c.poll_stems();
                assert!(
                    ctl.audio.get().is_none() && !ctl.active() && !c.stems.borrow().on_load.busy()
                );
                d.invoke_dismiss();
                continue;
            }
            if scenario == 5 {
                visible.store(usize::MAX, Ordering::Release);
                let until = Instant::now() + Duration::from_secs(3);
                while !ctl.failed() {
                    assert!(Instant::now() < until);
                    std::thread::sleep(Duration::from_millis(1));
                }
                poll();
                assert_eq!(d.get_left_stems().phase, StemPhase::Error);
                assert_eq!(d.get_status(), READ_ERROR);
            }
            tx.send(Err("Stem worker stopped.".into())).unwrap();
            poll();
            assert!(!ctl.cued() && !ctl.active() && !d.get_mixing() && !d.get_ready());
            assert!(!d.get_rows().row_data(0).unwrap().pfl);
            assert_eq!(d.get_left_stems().phase, StemPhase::Error);
            assert_eq!(d.get_left_stems().reason, "Stem worker stopped.");
            assert_eq!(d.get_status(), "Stem worker stopped.");
            d.invoke_dismiss();
            continue;
        }
        match scenario {
            0 => d.invoke_deck_action(0, 6),
            1 => engine
                .seek_position(DeckId::A, Duration::from_millis(20))
                .unwrap(),
            2 => {
                d.invoke_choose_mode(2);
                c.poll_stems();
                assert_eq!(d.get_left_stems().phase, StemPhase::Checking);
                d.invoke_deck_action(0, 6);
                assert_eq!(d.get_left_stems().phase, StemPhase::Cancelled);
            }
            _ => {}
        }
        tx.send(Ok(Reply {
            audio: Some(read()),
            ..Default::default()
        }))
        .unwrap();
        poll();
        assert!(ctl.audio.get().is_none());
        if scenario == 3 {
            assert!(ctl.active() && !cancel.load(Ordering::Acquire));
            d.invoke_deck_action(0, 4);
            poll();
            assert!(ctl.audio.get().is_some() && !ctl.active());
        } else {
            assert!(cancel.load(Ordering::Acquire));
            engine.release_failed_stems();
            assert!(!ctl.active());
        }
    }
    #[cfg(feature = "ml-import")]
    {
        engine.eject(DeckId::A);
        engine.load_a(&path).unwrap();
        let ctl = engine.stem_control(DeckId::A).unwrap();
        let attempt = || {
            run(
                Source::new(&c.library.borrow(), path.clone(), 0.1),
                engine.stem_disk_stamp(DeckId::A).unwrap(),
                Arc::downgrade(&ctl),
                ctl.generation(),
                4410,
                Arc::new(AtomicBool::new(false)),
                (&mut model_worker::Session::default(), &AtomicU8::default()),
            )
        };
        assert!(attempt().unwrap().audio.is_some());
        std::fs::write(folder.join("bass.f32le"), [0; 16]).unwrap();
        assert!(attempt()
            .err()
            .unwrap()
            .to_string()
            .contains("Stem read failed"));
        assert!(!ctl.has_samples());
    }
    #[cfg(not(feature = "ml-import"))]
    drop(folder);
}
