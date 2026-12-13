//! Control-thread ownership of the master, follower pitch and quantized transport.
use super::*;

fn other(id: DeckId) -> DeckId {
    match id {
        DeckId::A => DeckId::B,
        DeckId::B => DeckId::A,
    }
}

impl AudioController {
    pub(in crate::controller) fn tempo_only(&self) -> bool {
        self.ui
            .upgrade()
            .is_some_and(|ui| ui.global::<TempoSync>().get_sync_mode() == 1)
    }

    pub(super) fn selected_master(&self, choice: i32) -> Option<DeckId> {
        match choice {
            0 => Some(DeckId::A),
            1 => Some(DeckId::B),
            _ => self.first_playing.get(),
        }
    }

    pub(super) fn selected_follower(&self, choice: i32) -> DeckId {
        other(self.selected_master(choice).unwrap_or(DeckId::A))
    }

    pub(super) fn engaged_follower(&self) -> Option<DeckId> {
        self.sync_session
            .borrow()
            .as_ref()
            .map(|s| s.target)
            .or_else(|| {
                self.pending_sync
                    .borrow()
                    .as_ref()
                    .map(|p| p.session.target)
            })
    }

    pub(in crate::controller) fn update_beat_monitor(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let panel = ui.global::<TempoSync>();
        let engine = self.engine.borrow();
        let mut queued = -1;
        for id in [DeckId::A, DeckId::B] {
            if engine.pending_quantized_start(id) {
                if ui.get_quantize_enabled() && panel.get_snap_play() {
                    queued = Self::grid_index(id) as i32;
                } else {
                    engine.cancel_quantized_start(id);
                }
            }
        }
        let previous = panel.get_queued();
        if previous != queued {
            panel.set_queued(queued);
            if previous >= 0 {
                // A cancelled start is still paused, so record_history ignores it.
                self.record_history(if previous == 0 { DeckId::A } else { DeckId::B });
            }
        }
        let first = self
            .first_playing
            .get()
            .filter(|id| engine.beat_transport_playing(*id))
            .or_else(|| {
                [DeckId::A, DeckId::B]
                    .into_iter()
                    .find(|&id| engine.beat_transport_playing(id))
            });
        self.first_playing.set(first);
        let follower = self.engaged_follower();
        let master = follower
            .map(other)
            .or_else(|| self.selected_master(panel.get_master()));
        panel.set_resolved_master(master.map_or(-1, |id| Self::grid_index(id) as i32));
        self.beat_monitor
            .borrow_mut()
            .update(&ui, &engine, master, follower.is_some());
    }

    pub(super) fn transfer_master(&self, choice: i32) -> Result<(), String> {
        if self.pending_sync.borrow().is_some() {
            return Err("Wait for Keylock preparation before switching master".into());
        }
        let Some(previous) = self.engaged_follower() else {
            return Ok(());
        };
        let new_target = self.selected_follower(choice);
        if new_target == previous {
            return Ok(());
        }
        // Keep the new master's matched base rate. Only its temporary correction ends.
        self.sync_start_ready(new_target)?;
        self.engine.borrow().apply_sync_factor(previous, 1.)?;
        let prior = self
            .sync_session
            .borrow_mut()
            .take()
            .ok_or("Sync is unavailable")?;
        if let Err(e) = self.toggle_sync(new_target) {
            let mut session = prior;
            session.factor = 1.;
            session.versions[Self::grid_index(previous)] = self
                .engine
                .borrow()
                .command_version(previous)
                .unwrap_or_default();
            *self.sync_session.borrow_mut() = Some(session);
            return Err(e);
        }
        Ok(())
    }

    /// Explicit Sync Off restores the previous fader value, never a replaced track.
    pub(in crate::controller) fn disable_sync(&self) -> Result<(), String> {
        let saved = {
            let active = self.sync_session.borrow();
            let pending = self.pending_sync.borrow();
            active
                .as_ref()
                .or_else(|| pending.as_ref().filter(|s| s.prepared).map(|p| &p.session))
                .map(|session| {
                    let i = Self::grid_index(session.target);
                    (
                        session.target,
                        session.original_speed,
                        session.sources[i].clone(),
                        session.versions[i],
                    )
                })
        };
        let restore = saved.filter(|(id, _, source, version)| {
            let engine = self.engine.borrow();
            engine.command_version(*id) == Some(*version)
                && self.pending_pitch.borrow()[Self::grid_index(*id)].is_none()
                && engine
                    .snapshot(*id)
                    .detail
                    .is_some_and(|track| Arc::ptr_eq(&track, source))
        });
        self.stop_sync();
        if let Some((id, original, _, _)) = restore {
            self.reset_pitch_pickup(id);
            if self
                .engine
                .borrow()
                .keylock_factor(id)
                .is_some_and(|v| (v - original).abs() > 1e-10)
            {
                self.start_keylock(id, original)?;
            } else {
                self.engine.borrow().set_speed(id, original)?;
            }
        }
        Ok(())
    }

    pub(in crate::controller) fn active_master(&self, id: DeckId) -> bool {
        self.sync_session
            .borrow()
            .as_ref()
            .is_some_and(|s| s.target != id)
    }

    /// Respond only to a successful pitch edit. Do not mask seeks or manual follower input.
    pub(in crate::controller) fn master_speed_changed(
        &self,
        master: DeckId,
        before: Option<u64>,
    ) -> Result<(), String> {
        if !self.active_master(master) {
            return Ok(());
        }
        let Some(mut session) = self.sync_session.borrow_mut().take() else {
            return Ok(());
        };
        let id = session.target;
        let engine = self.engine.borrow();
        let index = Self::grid_index(id);
        let owned = engine.command_version(id) == Some(session.versions[index])
            && before == Some(session.versions[1 - index]);
        engine.apply_sync_factor(id, 1.)?;
        if !owned {
            return Err("Sync stopped after input, transport or freshness change".into());
        }
        for deck in [id, master] {
            let snap = engine.snapshot(deck);
            let i = Self::grid_index(deck);
            if !snap.playing
                || snap.loop_active
                || !session.grid_matches(i, snap.grid)
                || !snap
                    .detail
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &session.sources[i]))
            {
                return Err("Sync stopped after input, transport or freshness change".into());
            }
        }
        let nominal = self.match_target_with_grids(id, Some(&session.grids))?;
        if engine
            .keylock_factor(id)
            .is_some_and(|v| (v - nominal).abs() > 1e-10)
        {
            if session
                .guide_estimates
                .is_some_and(|est| est.contains(&true))
            {
                return Err("Prepare the matched Keylock tempo before phase Sync".into());
            }
            drop(engine);
            self.start_keylock(id, nominal)?;
            let mut prepared = self.capture_sync(id, self.engine.borrow().rendered_frames());
            prepared.original_speed = session.original_speed;
            *self.pending_sync.borrow_mut() = Some(PendingSync {
                session: prepared,
                tempo: nominal,
                prepared: false,
            });
            return Ok(());
        }
        engine.set_speed(id, nominal)?;
        self.reset_pitch_pickup(id);
        session.factor = 1.;
        session.last_frame = engine.rendered_frames();
        session.last_good = engine.control_now();
        session.versions[index] = engine.command_version(id).ok_or("Load both decks first")?;
        session.versions[1 - index] = engine
            .command_version(master)
            .ok_or("Load both decks first")?;
        *self.sync_session.borrow_mut() = Some(session);
        Ok(())
    }

    pub(in crate::controller) fn loop_boundary(&self, id: DeckId) -> Result<Duration, String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        let snap = self.engine.borrow().snapshot(id);
        let (snap_loop, step) = match id {
            DeckId::A => (ui.get_left_auto_loop_snap(), ui.get_left_quantize_step()),
            DeckId::B => (ui.get_right_auto_loop_snap(), ui.get_right_quantize_step()),
        };
        if !ui.get_quantize_enabled() || !(snap_loop || ui.global::<TempoSync>().get_snap_loops()) {
            return Ok(snap.position);
        }
        let rate = snap.detail.ok_or("Missing source details")?.sample_rate();
        let grid = snap.grid.ok_or("Set a beat grid first")?;
        let step = crate::beatgrid::QuantizeStep::try_from(step)?;
        let frame = grid.nearest_quantized_frame(snap.position, rate, step)?;
        let position = crate::looping::frame_time(frame, rate);
        if position > snap.duration {
            return Err("Nearest grid step is outside the playable track".into());
        }
        Ok(position)
    }
}
