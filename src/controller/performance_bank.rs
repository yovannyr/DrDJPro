use super::*;
mod extra;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Held {
    mode: i32,
    slot: usize,
    midi: bool,
}

#[derive(Default)]
pub(super) struct State {
    owners: Cell<[Option<Held>; 4]>,
    extra: RefCell<[Option<(crate::hot_cues::HotCues, crate::saved_loops::SavedLoops)>; 2]>,
}

impl AudioController {
    pub(super) fn wire_performance_bank(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_performance_pad(move |deck, mode, slot, held| {
            if let Some(c) = weak.upgrade() {
                c.run_pad(deck, mode, slot, held, None);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_mapped_performance_pad(move |deck, slot, held, velocity| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let mode = match deck {
                0 => ui.get_left_performance_mode(),
                1 => ui.get_right_performance_mode(),
                _ => return,
            };
            c.run_pad(deck, mode, slot, held, Some(velocity.clamp(1, 127)));
        });
        let weak = Rc::downgrade(self);
        ui.on_next_performance_mode(move |deck| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            c.release_bank(deck);
            match deck {
                0 => ui.set_left_performance_mode((ui.get_left_performance_mode() + 1) % 6),
                1 => ui.set_right_performance_mode((ui.get_right_performance_mode() + 1) % 6),
                _ => {}
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_cancel_performance_pad(move |deck| {
            if let Some(c) = weak.upgrade() {
                c.release_bank(deck);
                if (2..4).contains(&deck) {
                    c.engine
                        .borrow()
                        .cancel_extra_loop_capture(deck as usize - 2);
                    c.publish_performance_pads();
                }
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_clear_performance_pad(move |deck, mode, slot| {
            let Some(c) = weak.upgrade() else { return };
            if !(0..4).contains(&deck) || !(0..8).contains(&slot) || !matches!(mode, 0 | 3) {
                return;
            }
            let result = if deck >= 2 {
                c.extra_pad(deck as usize - 2, mode, slot as usize, true, true)
            } else {
                let id = if deck == 0 { DeckId::A } else { DeckId::B };
                if !c.can_control_deck(id) {
                    return;
                }
                if mode == 0 {
                    c.change_hot_cue(id, slot, true)
                } else {
                    c.saved_loop_at(id, 2, slot as usize, "").map(|_| ())
                }
            };
            if deck >= 2 {
                c.publish_performance_pads();
            }
            c.grid_feedback(result, "Pad cleared");
        });
    }

    fn release_bank(&self, deck: i32) {
        if let Some(Some(owner)) = self.performance.owners.get().get(deck as usize).copied() {
            self.run_pad(
                deck,
                owner.mode,
                owner.slot as i32,
                false,
                owner.midi.then_some(127),
            );
        }
    }

    fn run_pad(&self, deck: i32, mode: i32, slot: i32, held: bool, velocity: Option<i32>) {
        if !(0..4).contains(&deck) || !(0..8).contains(&slot) || !(0..6).contains(&mode) {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let index = deck as usize;
        let slot = slot as usize;
        let owner = Held {
            mode,
            slot,
            midi: velocity.is_some(),
        };
        let mut owners = self.performance.owners.get();
        if !held {
            // A late NoteOff or pointer release must not cut off a newer gesture.
            if owners[index] != Some(owner) {
                return;
            }
            owners[index] = None;
            self.performance.owners.set(owners);
        } else if ui.get_dialog_stack().row_count() != 0
            || !ui.get_audio_enabled()
            || self.pending_device_switch.borrow().is_some()
            || self.engine.borrow().output_failed()
            || (deck >= 2 && !ui.get_four_decks())
        {
            return;
        }
        let result = if mode == 2 {
            let previous = ui.get_midi_pad_velocity();
            ui.set_midi_pad_velocity(velocity.unwrap_or(127));
            let result = self.sampler_action(slot as i32, 0, velocity.is_some());
            ui.set_midi_pad_velocity(previous);
            self.publish_sampler();
            result
        } else if deck >= 2 {
            self.extra_pad(index - 2, mode, slot, held, false)
        } else {
            let id = if deck == 0 { DeckId::A } else { DeckId::B };
            self.performance_pad(id, mode, slot, held)
        };
        if let Err(error) = result {
            ui.set_status(error.into());
            return;
        }
        if held && mode >= 4 {
            owners[index] = Some(owner);
            self.performance.owners.set(owners);
        }
        // Do not republish waveforms or the full library on every pad edge.
        self.publish_performance_pads();
        let message = if index >= 2
            && mode == 3
            && self.engine.borrow().pending_extra_loop(index - 2) == Some(slot)
        {
            "Loop In set. Press the same pad for Out or right-click to cancel."
        } else if held {
            "Pad triggered"
        } else {
            "Pad released"
        };
        ui.set_status(message.into());
    }

    // Pad overlays preserve the underlying transport. Beat jumps preserve its beat phase.
    // Accept only this command's version so unrelated transport edits still break Sync.
    fn pad_transport_change(
        &self,
        id: DeckId,
        change: impl FnOnce(&DualDeckEngine) -> Result<(), String>,
    ) -> Result<(), String> {
        let engine = self.engine.borrow();
        let before = engine.command_version(id);
        change(&engine)?;
        let i = Self::grid_index(id);
        if let Some(session) = self.sync_session.borrow_mut().as_mut() {
            if before == Some(session.versions[i]) {
                if let Some(after) = engine.command_version(id) {
                    session.versions[i] = after;
                }
            }
        }
        Ok(())
    }

    fn performance_pad(
        &self,
        id: DeckId,
        mode: i32,
        slot: usize,
        held: bool,
    ) -> Result<(), String> {
        if held && !self.can_control_deck(id) {
            return Err("Finish loading the deck first".into());
        }
        match mode {
            4 | 5 => {
                let snap = if held && mode == 4 {
                    let ui = self.ui.upgrade().ok_or("Window closed")?;
                    let (enabled, step) = match id {
                        DeckId::A => (ui.get_left_auto_loop_snap(), ui.get_left_quantize_step()),
                        DeckId::B => (ui.get_right_auto_loop_snap(), ui.get_right_quantize_step()),
                    };
                    (enabled && ui.get_quantize_enabled())
                        .then(|| crate::beatgrid::QuantizeStep::try_from(step))
                        .transpose()?
                } else {
                    None
                };
                self.pad_transport_change(id, |engine| {
                    engine.hold_performance_pad(id, slot, mode == 5, held, snap)
                })
            }
            0 => self.change_hot_cue(id, slot as i32, false),
            1 => {
                let ui = self.ui.upgrade().ok_or("Window closed")?;
                let snap = if ui.get_quantize_enabled()
                    && ui.global::<crate::TempoSync>().get_snap_jumps()
                {
                    Some(crate::beatgrid::QuantizeStep::try_from(match id {
                        DeckId::A => ui.get_left_quantize_step(),
                        DeckId::B => ui.get_right_quantize_step(),
                    })?)
                } else {
                    None
                };
                self.pad_transport_change(id, |engine| engine.pad_jump(id, slot, snap))
            }
            3 => {
                let snapshot = self.engine.borrow().snapshot(id);
                let path = snapshot.path.ok_or("Load a track first")?;
                let loops = self.library.borrow().saved_loops(&path);
                let Some(saved) = &loops.slots()[slot] else {
                    return self.saved_loop_at(id, 0, slot, "").map(|_| ());
                };
                let engine = self.engine.borrow();
                if snapshot.loop_active
                    && snapshot.loop_in == Some(saved.start())
                    && snapshot.loop_out == Some(saved.end())
                {
                    return engine.exit_loop(id);
                }
                engine.restore_loop(id, saved.start(), saved.end())?;
                engine.reloop(id)
            }
            _ => Err("Unknown pad mode".into()),
        }
    }

    pub(super) fn publish_performance_pads(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let engine = self.engine.borrow();
        ui.set_left_performance_token(engine.active_pad_token(DeckId::A) as i32);
        ui.set_right_performance_token(engine.active_pad_token(DeckId::B) as i32);
        if !ui.get_four_decks() {
            return;
        }
        for i in 0..2 {
            let (token, region) = engine.extra_pad_state(i);
            let path = engine.mixer_track_identity(i + 2);
            let library = self.library.borrow();
            let cues = path
                .as_deref()
                .map(|p| {
                    self.extra_automatic_cues(i, p)
                        .unwrap_or_else(|| library.hot_cues(p))
                })
                .unwrap_or_default();
            let loops = path
                .as_deref()
                .map(|p| library.saved_loops(p))
                .unwrap_or_default();
            let pending = engine.pending_extra_loop(i).map_or(-1, |slot| {
                if loops.slots()[slot].is_some() {
                    // The same title may have been edited on another deck.
                    engine.cancel_extra_loop_capture(i);
                    -1
                } else {
                    slot as i32
                }
            });
            let active = region
                .and_then(|bounds| {
                    loops
                        .slots()
                        .iter()
                        .position(|v| v.as_ref().is_some_and(|v| (v.start(), v.end()) == bounds))
                })
                .map_or(-1, |slot| slot as i32);
            if i == 0 {
                ui.set_c_performance_token(token as i32);
                ui.set_c_active_pad_loop(active);
                ui.set_c_pending_pad_loop(pending);
            } else {
                ui.set_d_performance_token(token as i32);
                ui.set_d_active_pad_loop(active);
                ui.set_d_pending_pad_loop(pending);
            }
            let mut cache = self.performance.extra.borrow_mut();
            if cache[i]
                .as_ref()
                .is_some_and(|(a, b)| a == &cues && b == &loops)
            {
                continue;
            }
            let cue_rows = cues
                .slots()
                .iter()
                .map(|cue| {
                    let Some(cue) = cue else {
                        return crate::HotCueRow::default();
                    };
                    let rgb = cue.rgb();
                    crate::HotCueRow {
                        occupied: true,
                        valid: true,
                        name: cue.name().into(),
                        description: format!(
                            "{} · {:.3} s",
                            cue.name(),
                            cue.position().as_secs_f64()
                        )
                        .into(),
                        tint: slint::Color::from_rgb_u8(
                            (rgb >> 16) as u8,
                            (rgb >> 8) as u8,
                            rgb as u8,
                        ),
                        ..Default::default()
                    }
                })
                .collect::<Vec<_>>();
            let loop_rows = loops
                .slots()
                .iter()
                .map(|l| crate::SavedLoopRow {
                    occupied: l.is_some(),
                    description: l.as_ref().map_or("", |v| v.name()).into(),
                })
                .collect::<Vec<_>>();
            if i == 0 {
                ui.set_c_hot_cues(Rc::new(VecModel::from(cue_rows)).into());
                ui.set_c_saved_loops(Rc::new(VecModel::from(loop_rows)).into());
            } else {
                ui.set_d_hot_cues(Rc::new(VecModel::from(cue_rows)).into());
                ui.set_d_saved_loops(Rc::new(VecModel::from(loop_rows)).into());
            }
            cache[i] = Some((cues, loops));
        }
    }
}
