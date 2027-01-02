//! The UI projects existing control state. No file access or preparation here.
use super::*;
use crate::stem_control::QuickMix;

impl Job {
    fn for_deck(&self, control: &Control, generation: u64) -> bool {
        matches!(self.op, 0 | 9)
            && self.generation == generation
            && std::ptr::eq(self.owner.as_ptr(), control)
    }
}

fn lanes(mix: Mix) -> [StemLane; 4] {
    let solo = mix.enabled && mix.strips.iter().any(|s| s.solo);
    mix.strips.map(|s| {
        if !mix.enabled {
            StemLane::On
        } else if solo && s.solo {
            StemLane::Solo
        } else if solo || s.mute {
            StemLane::Muted
        } else {
            StemLane::On
        }
    })
}

impl State {
    fn bar(
        &self,
        index: usize,
        control: &Control,
        generation: u64,
        supported: bool,
        position: Option<(i32, bool)>,
    ) -> StemDeckState {
        let mut view = StemDeckState {
            can_open: self.job.is_none() || self.deck == index as i32,
            ..Default::default()
        };
        if self.policy.mode == StemMode::Off {
            view.phase = StemPhase::Disabled;
        } else if !supported {
            view.phase = StemPhase::Error;
            view.reason = CHANNEL_ERROR.into();
        } else if let Some(audio) = control.audio.get() {
            if audio.failed() {
                view.phase = StemPhase::Error;
                view.reason = READ_ERROR.into();
            } else {
                let mix = control.mix();
                view.phase = StemPhase::Ready;
                view.edited = mix.edited();
                [view.vocals, view.drums, view.bass, view.other] = lanes(mix);
            }
        } else if let Some((ready, start)) = self.on_load.demand.phase(index, control) {
            view.on_demand = true;
            view.pending_command = self.on_load.demand.command();
            view.model_start = start;
            view.phase = if ready {
                StemPhase::Ready
            } else {
                StemPhase::Preparing
            };
            if ready {
                let mix = control.mix();
                view.edited = mix.edited();
                [view.vocals, view.drums, view.bass, view.other] = lanes(mix);
            }
        } else if let Some((progress, ready)) = position {
            view.on_load = true;
            view.model_start = self.on_load.start_state(index, control);
            view.progress = progress;
            view.phase = if ready {
                StemPhase::Ready
            } else {
                StemPhase::Preparing
            };
            if ready {
                let mix = control.mix();
                view.edited = mix.edited();
                [view.vocals, view.drums, view.bass, view.other] = lanes(mix);
            }
        } else if let Some(job) = self
            .job
            .as_ref()
            .filter(|j| j.for_deck(control, generation))
        {
            view.phase = if job.cancel.load(Ordering::Acquire) {
                StemPhase::Cancelled
            } else if job.op == 0 {
                StemPhase::Preparing
            } else {
                StemPhase::Checking
            };
            view.progress = i32::from(job.percent.load(Ordering::Relaxed));
        } else {
            (view.phase, view.reason) = self.preload.lookup(index, control, generation);
            view.on_load = self.preload.automatic(index, control, generation);
        }
        view
    }
}

impl AudioController {
    pub(super) fn refresh_stem_bars(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<StemDialog>();
        let mut state = self.stems.borrow_mut();
        let engine = self.engine.borrow();
        for (index, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            let control = engine.stem_control(id);
            let owner = control.as_ref().map(Arc::downgrade).unwrap_or_default();
            if !state.displayed[index].ptr_eq(&owner) {
                state.ready_since[index] = None;
                state.displayed[index] = owner;
            }
            let view = control
                .as_ref()
                .map(|ctl| {
                    let mut view = state.bar(
                        index,
                        ctl,
                        self.library_generation.get(),
                        engine.stem_channels_supported(id),
                        state.on_load.position(index, ctl, &engine),
                    );
                    view.can_demand =
                        state.can_demand(index, ctl, self.library_generation.get(), &engine);
                    view
                })
                .unwrap_or_default();
            let previous = if index == 0 {
                d.get_left_stems()
            } else {
                d.get_right_stems()
            };
            let epoch = control
                .as_ref()
                .filter(|_| view.can_demand || view.on_demand)
                .map(|ctl| ctl.generation());
            if state.demand_epoch[index] != epoch {
                state.demand_epoch[index] = epoch;
                state.ready_since[index] = None;
            }
            if previous.can_demand != view.can_demand
                || previous.on_demand != view.on_demand
                || previous.phase != view.phase
            {
                state.ready_since[index] = None;
            }
            if view.phase == StemPhase::Ready || view.can_demand || view.on_demand {
                state.ready_since[index].get_or_insert_with(std::time::Instant::now);
            } else {
                state.ready_since[index] = None;
            }
            match index {
                0 if d.get_left_stems() != view => d.set_left_stems(view),
                1 if d.get_right_stems() != view => d.set_right_stems(view),
                _ => {}
            }
        }
    }

    /// Reject events queued for a renderer that has since been replaced.
    pub(in crate::controller) fn stem_deck_action(&self, side: i32, command: i32) {
        if !(0..=1).contains(&side) {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<StemDialog>();
        let index = side as usize;
        let id = deck(side);
        let Some(control) = self.engine.borrow().stem_control(id) else {
            return;
        };
        let mut state = self.stems.borrow_mut();
        if !std::ptr::eq(state.displayed[index].as_ptr(), Arc::as_ptr(&control)) {
            return;
        }
        // An event queued while the previous title was playing, or while
        // lookup was pending, cannot change a newly ready mix.
        if self.midi_onset.get().is_some_and(|at| {
            // A pending Original remains valid through this command's
            // handoff. A queued edit must still wait for a fresh onset.
            state.ready_since[index].is_none_or(|ready| at < ready)
                && !(command == 4 && state.on_load.demand.accepts_original(index, &control, at))
        }) {
            return;
        }
        let generation = self.library_generation.get();
        if command == 5 {
            if ui.get_dialog_stack().row_count() != 0 || state.job.is_some() && state.deck != side {
                return;
            }
            state.deck = side;
            if state.job.is_none() {
                d.set_status("".into());
            }
            drop(state);
            d.set_queue_view(false);
            d.invoke_open_editor();
            return;
        }
        if state.policy.mode == StemMode::Off {
            return;
        }
        if matches!(command, 4 | 6) && state.on_load.demand.stop(index, &control, command == 4) {
            if command == 6 {
                state.preload.failure(index, "Cancelled");
            }
            drop(state);
            self.engine.borrow().release_failed_stems();
            self.refresh_stems();
            return;
        }
        if command == 6 {
            if state.on_load.cancel(index, &control) {
                drop(state);
                self.poll_stems();
                self.refresh_stems();
                return;
            }
            if let Some(job) = state
                .job
                .as_ref()
                .filter(|j| j.for_deck(&control, generation))
            {
                job.cancel.store(true, Ordering::Release);
            } else {
                state.preload.cancel_lookup(index, &control, generation);
            }
            drop(state);
            self.refresh_stem_bars();
            return;
        }
        let preview = state
            .on_load
            .position(index, &control, &self.engine.borrow());
        let ready = control.audio.get().is_some_and(|a| !a.failed())
            || preview.is_some_and(|(_, ready)| ready || command == 4)
            || state
                .on_load
                .demand
                .phase(index, &control)
                .is_some_and(|(ready, _)| ready);
        if !ready
            && (command == 4
                || !state.can_demand(index, &control, generation, &self.engine.borrow()))
        {
            return;
        }
        let mut mix = if ready { control.mix() } else { Mix::default() };
        match command {
            0..=3 => {
                // Starting from dry, the first pad mutes exactly one lane. In
                // solo mode a pad edits the audible group, preserving prior mutes.
                if !mix.enabled {
                    for strip in &mut mix.strips {
                        strip.solo = false;
                        strip.mute = false;
                    }
                }
                let solo = mix.strips.iter().any(|s| s.solo);
                let strip = &mut mix.strips[command as usize];
                if solo {
                    strip.solo = !strip.solo;
                } else {
                    strip.mute = !strip.mute;
                }
                mix.enabled = true;
            }
            4 => mix = mix.quick(QuickMix::Original),
            11 => mix = mix.quick(QuickMix::Acapella),
            12 => mix = mix.quick(QuickMix::Instrumental),
            7..=10 => {
                if !mix.enabled {
                    for strip in &mut mix.strips {
                        strip.solo = false;
                    }
                }
                let strip = &mut mix.strips[(command - 7) as usize];
                strip.solo = !strip.solo;
                mix.enabled = true;
            }
            _ => return,
        }
        let result = if ready {
            self.engine.borrow().set_stem_mix(id, mix)
        } else {
            state.start_demand(self, index, &control, mix, command)
        };
        drop(state);
        if let Err(message) = result {
            self.stem_status(&message);
        }
        self.refresh_stems();
    }
}
