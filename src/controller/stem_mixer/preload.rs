//! Cache-only deck loads. No source hashing or decompression on the UI or render thread.
use super::*;

#[derive(Default)]
struct Probe {
    owner: Weak<Control>,
    generation: u64,
    bound: bool,
    miss: bool,
    transport: Option<u64>,
    cancelled: bool,
    error: slint::SharedString,
}

#[derive(Default)]
pub(super) struct Preload {
    seen: [Probe; 2],
    pending: [Option<Job>; 2],
}

impl Preload {
    pub(super) fn bound(&self, index: usize, owner: &Weak<Control>, generation: u64) -> bool {
        let probe = &self.seen[index];
        probe.bound && probe.generation == generation && probe.owner.ptr_eq(owner)
    }

    pub(super) fn record(
        &mut self,
        index: usize,
        owner: Weak<Control>,
        generation: u64,
        bound: bool,
    ) {
        self.seen[index] = Probe {
            owner,
            generation,
            bound,
            ..Default::default()
        };
    }

    pub(super) fn missed(&self, index: usize, ctl: &Control, library: u64) -> bool {
        let p = &self.seen[index];
        p.miss
            && p.generation == library
            && std::ptr::eq(p.owner.as_ptr(), ctl)
            && self.pending[index].is_none()
    }
    #[cfg(feature = "ml-import")]
    pub(super) fn clear_failure(&mut self, index: usize) {
        self.seen[index].cancelled = false;
        self.seen[index].error = Default::default();
    }
    pub(super) fn finish(&mut self, index: usize, result: &Result<Reply, String>) {
        self.seen[index].miss = result.as_ref().is_ok_and(|r| r.cache_miss);
        if let Err(message) = result {
            self.failure(index, message);
        }
    }

    pub(super) fn automatic(&self, index: usize, ctl: &Control, generation: u64) -> bool {
        let p = &self.seen[index];
        p.generation == generation && std::ptr::eq(p.owner.as_ptr(), ctl) && p.transport.is_some()
    }

    pub(super) fn candidate(
        &mut self,
        index: usize,
        ctl: &Control,
        generation: u64,
    ) -> Option<u64> {
        let p = &mut self.seen[index];
        if self.pending[index].is_some()
            || p.generation != generation
            || !std::ptr::eq(p.owner.as_ptr(), ctl)
        {
            return None;
        }
        p.transport
            .take()
            .filter(|&t| t == ctl.generation() && !ctl.has_samples())
    }

    pub(super) fn failure(&mut self, index: usize, message: &str) {
        let p = &mut self.seen[index];
        p.transport = None;
        p.cancelled = message == "Cancelled";
        if !p.cancelled {
            p.error = message.into();
        }
    }

    pub(super) fn lookup(
        &self,
        index: usize,
        owner: &Control,
        generation: u64,
    ) -> (StemPhase, slint::SharedString) {
        let p = &self.seen[index];
        if p.generation == generation && std::ptr::eq(p.owner.as_ptr(), owner) {
            if p.cancelled {
                return (StemPhase::Cancelled, Default::default());
            }
            if self.pending[index].is_some() {
                return (StemPhase::Checking, Default::default());
            }
            if p.transport.is_some() {
                return (StemPhase::Preparing, Default::default());
            }
            if !p.error.is_empty() {
                return (StemPhase::Error, p.error.clone());
            }
        }
        (StemPhase::Unavailable, Default::default())
    }

    pub(super) fn cancel_lookup(&mut self, index: usize, owner: &Control, generation: u64) {
        if matches!(
            self.lookup(index, owner, generation).0,
            StemPhase::Checking | StemPhase::Preparing
        ) {
            self.pending[index] = None;
            self.seen[index].transport = None;
            self.seen[index].cancelled = true;
        }
    }

    /// An explicit cache lookup can take over an already running background job.
    pub(super) fn take(&mut self, owner: &Weak<Control>, generation: u64) -> Option<Job> {
        let slot = self.pending.iter_mut().find(|slot| {
            slot.as_ref()
                .is_some_and(|job| job.generation == generation && job.owner.ptr_eq(owner))
        })?;
        slot.take()
    }

    pub(super) fn cancel(&mut self) {
        for (index, slot) in self.pending.iter_mut().enumerate() {
            if slot.take().is_some() {
                self.seen[index] = Probe::default();
            }
        }
    }

    /// Probe each renderer once per catalog. A loaded deck can outlive its library.
    /// Returns true only if the visible mixer may need its plots refreshed.
    pub(super) fn poll(&mut self, c: &AudioController, eligible: bool) -> bool {
        let engine = c.engine.borrow();
        let generation = c.library_generation.get();
        let mut installed = false;
        for (i, p) in self.seen.iter_mut().enumerate() {
            if let Some(t) = p.transport {
                if !eligible || p.owner.upgrade().is_none_or(|ctl| ctl.generation() != t) {
                    p.transport = None;
                    if self.pending[i].is_none() {
                        p.cancelled = true;
                    }
                }
            }
        }
        // A slow cache miss on one deck must not hold up the other.
        for (index, slot) in self.pending.iter_mut().enumerate() {
            let Some(job) = slot else {
                continue;
            };
            let current = engine.stem_control(deck(index as i32)).filter(|ctl| {
                job.owner.ptr_eq(&Arc::downgrade(ctl)) && job.generation == generation
            });
            if let Some(control) = current {
                match job.rx.try_recv() {
                    Err(TryRecvError::Empty) => continue,
                    Ok(Ok(reply)) => {
                        self.seen[index].bound = reply.bound;
                        self.seen[index].miss = reply.cache_miss;
                        if !eligible || !reply.cache_miss {
                            self.seen[index].transport = None;
                        }
                        if let Some(audio) = reply.audio {
                            installed |= control.install(audio);
                        }
                    }
                    Ok(Err(message)) => {
                        self.seen[index].transport = None;
                        self.seen[index].error = message.into();
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.seen[index].transport = None;
                        self.seen[index].error = "Stem worker stopped.".into()
                    }
                }
            } else {
                self.seen[index] = Probe::default();
            }
            *slot = None;
        }
        for (index, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            let Some(control) = engine.stem_control(id) else {
                continue;
            };
            let probe = &self.seen[index];
            if probe.generation == generation && probe.owner.as_ptr() == Arc::as_ptr(&control) {
                continue;
            }
            let owner = Arc::downgrade(&control);
            self.record(index, owner.clone(), generation, false);
            let Some(stamp) = engine.stem_disk_stamp(id) else {
                self.failure(index, "Reload the deck.");
                continue;
            };
            let snap = engine.snapshot(id);
            let Some(path) = snap.path else { continue };
            let source = Source::new(
                &c.library.borrow(),
                path.to_path_buf(),
                snap.duration.as_secs_f64(),
            );
            let loaded = control.audio.get().map(|audio| audio.snapshot);
            if loaded.is_some() && source.binding.is_none() {
                continue;
            }
            let work = worker::Work {
                library_path: c.assistant_library.borrow().clone(),
                pin: None,
                op: 9,
                sources: vec![source],
                loaded,
                stamp: Some(stamp),
                preset: None,
                picker: None,
            };
            let transport = control.generation();
            match Job::spawn(work, generation, owner, None, None) {
                Ok(job) => {
                    if eligible && engine.stem_channels_supported(id) && loaded.is_none() {
                        self.seen[index].transport = Some(transport);
                    }
                    self.pending[index] = Some(job);
                }
                Err(message) => self.failure(index, &message),
            }
        }
        installed
    }
}
