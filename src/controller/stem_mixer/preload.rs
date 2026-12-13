//! Cache-only deck loads. No source hashing or decompression on the UI or render thread.
use super::*;

#[derive(Default)]
pub(super) struct Preload {
    seen: [Weak<Control>; 2],
    pending: Option<(usize, Job)>,
}

impl Preload {
    /// An explicit cache lookup can take over an already running background job.
    pub(super) fn take(&mut self, owner: &Weak<Control>, generation: u64) -> Option<Job> {
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, job)| job.generation == generation && job.owner.ptr_eq(owner))
        {
            self.pending.take().map(|(_, job)| job)
        } else {
            None
        }
    }

    pub(super) fn cancel(&mut self) {
        if let Some((index, _)) = self.pending.take() {
            self.seen[index] = Weak::new();
        }
    }

    /// Probe each new renderer once. Cache misses leave normal playback alone.
    /// Returns true only if the visible mixer may need its plots refreshed.
    pub(super) fn poll(&mut self, c: &AudioController) -> bool {
        let engine = c.engine.borrow();
        let generation = c.library_generation.get();
        let mut installed = false;
        if let Some((index, job)) = &self.pending {
            let current = engine.stem_control(deck(*index as i32)).filter(|ctl| {
                job.owner.ptr_eq(&Arc::downgrade(ctl))
                    && job.generation == generation
                    && ctl.audio.get().is_none()
            });
            if let Some(control) = current {
                match job.rx.try_recv() {
                    Err(TryRecvError::Empty) => return false,
                    Ok(Ok(reply)) => {
                        if let Some(audio) = reply.audio {
                            installed = control.audio.set(audio).is_ok();
                        }
                    }
                    _ => {}
                }
                self.pending = None;
            } else {
                self.cancel();
            }
        }
        for (index, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            let Some(control) = engine.stem_control(id) else {
                continue;
            };
            if control.audio.get().is_some() || self.seen[index].as_ptr() == Arc::as_ptr(&control) {
                continue;
            }
            let owner = Arc::downgrade(&control);
            self.seen[index] = owner.clone();
            let Some(stamp) = engine.stem_disk_stamp(id) else {
                continue;
            };
            let snap = engine.snapshot(id);
            let Some(path) = snap.path else { continue };
            let work = worker::Work {
                op: 9,
                sources: vec![(path.to_path_buf(), snap.duration.as_secs_f64())],
                stamp: Some(stamp),
                preset: None,
                picker: None,
            };
            if let Ok(job) = Job::spawn(work, generation, owner, None) {
                self.pending = Some((index, job));
                break;
            }
        }
        installed
    }
}
