use super::*;

struct Request {
    path: Arc<Path>,
    write: bool,
    initial: f64,
    result: Receiver<Result<Option<f64>, String>>,
}
#[derive(Default)]
pub(super) struct State {
    paths: [Option<Arc<Path>>; 4],
    requests: [Option<Request>; 4],
}

impl AudioController {
    fn channel_trim(&self, slot: usize) -> f64 {
        let engine = self.engine.borrow();
        match slot {
            0 => engine.eq_settings(DeckId::A).trim,
            1 => engine.eq_settings(DeckId::B).trim,
            _ => engine.extra_settings()[slot - 2].eq[0],
        }
    }
    fn set_channel_trim(&self, slot: usize, trim: f64, ui: &AppWindow) {
        match slot {
            0 => {
                ui.set_eq_trim_a(trim as f32);
                self.apply_eq(DeckId::A);
            }
            1 => {
                ui.set_eq_trim_b(trim as f32);
                self.apply_eq(DeckId::B);
            }
            _ => {
                let e = self.engine.borrow();
                let mut channels = e.extra_settings();
                channels[slot - 2].eq[0] = trim;
                e.set_extra_settings(channels);
            }
        }
    }
    pub(super) fn wire_track_gain(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_save_track_gain(move |slot| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let Ok(i) = usize::try_from(slot) else { return };
            if i >= 4 {
                return;
            }
            let Some(path) = c.engine.borrow().mixer_track_identity(i) else {
                ui.set_status("Load a track first".into());
                return;
            };
            let trim = c.channel_trim(i);
            let worker = c.persistence.borrow();
            let Some(worker) = worker.as_ref().filter(|_| c.storage_ready.get()) else {
                ui.set_status("Library is not ready".into());
                return;
            };
            let mut state = c.track_gains.borrow_mut();
            if state.requests[i].as_ref().is_some_and(|job| job.write) {
                ui.set_status("Track gain save in progress".into());
                return;
            }
            match worker.track_gain(path.clone(), Some(trim)) {
                Ok(result) => {
                    state.paths[i] = Some(path.clone());
                    state.requests[i] = Some(Request {
                        path,
                        write: true,
                        initial: trim,
                        result,
                    });
                }
                Err(e) => ui.set_status(e.into()),
            }
        });
    }
    pub(super) fn poll_track_gains(&self) {
        if !self.storage_ready.get() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let binding = self.persistence.borrow();
        let Some(worker) = binding.as_ref() else {
            return;
        };
        let mut state = self.track_gains.borrow_mut();
        for slot in 0..4 {
            let current = self.engine.borrow().mixer_track_identity(slot);
            let done = state.requests[slot].as_ref().map(|r| r.result.try_recv());
            if let Some(result) = done.filter(|r| !matches!(r, Err(TryRecvError::Empty))) {
                let job = state.requests[slot].take().unwrap();
                match result.unwrap_or_else(|_| Err("Track gain worker stopped".into())) {
                    Ok(_) if job.write => ui.set_status("Track gain saved".into()),
                    Ok(Some(trim))
                        if current.as_ref().is_some_and(|p| Arc::ptr_eq(p, &job.path))
                            && self.channel_trim(slot) == job.initial =>
                    {
                        self.set_channel_trim(slot, trim, &ui)
                    }
                    Ok(_) => (),
                    Err(error) => ui.set_status(format!("Track gain: {error}").into()),
                }
            }
            if state.requests[slot].as_ref().is_some_and(|r| r.write) {
                continue;
            }
            let changed = match (&current, &state.paths[slot]) {
                (None, None) => false,
                (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                _ => true,
            };
            if changed {
                if let Some(path) = &current {
                    let Ok(result) = worker.track_gain(path.clone(), None) else {
                        continue;
                    };
                    state.requests[slot] = Some(Request {
                        path: path.clone(),
                        write: false,
                        initial: self.channel_trim(slot),
                        result,
                    });
                } else {
                    state.requests[slot] = None;
                }
                state.paths[slot] = current;
            }
        }
    }
    pub(super) fn finish_track_gain_saves(&self) -> Result<(), String> {
        let mut state = std::mem::take(&mut *self.track_gains.borrow_mut());
        let mut first = None;
        for job in state
            .requests
            .iter_mut()
            .filter_map(Option::take)
            .filter(|r| r.write)
        {
            if let Err(e) = job.result.recv().map_err(|e| e.to_string()).and_then(|r| r) {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }
}
