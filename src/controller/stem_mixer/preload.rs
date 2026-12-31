//! Cache-only deck loads. No source hashing or decompression on the UI or render thread.
use super::*;

#[derive(Default)]
struct Probe {
    owner: Weak<Control>,
    generation: u64,
    bound: bool,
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
        };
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
    pub(super) fn poll(&mut self, c: &AudioController) -> bool {
        let engine = c.engine.borrow();
        let generation = c.library_generation.get();
        let mut installed = false;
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
                        if let Some(audio) = reply.audio {
                            installed |= control.audio.set(audio).is_ok();
                        }
                    }
                    _ => {}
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
            if let Ok(job) = Job::spawn(work, generation, owner, None) {
                self.pending[index] = Some(job);
            }
        }
        installed
    }
}
