//! C/D use the same path-keyed cue, grid and saved loop data as A/B.
use super::*;
use crate::playback::extra_decks::PadAction;

impl AudioController {
    pub(in crate::controller) fn extra_pad(
        &self,
        index: usize,
        mode: i32,
        slot: usize,
        held: bool,
        clear: bool,
    ) -> Result<(), String> {
        if index >= 2 || slot >= crate::hot_cues::SLOT_COUNT {
            return Err("Invalid pad".into());
        }
        let engine = self.engine.borrow();
        if !held && !clear {
            return if matches!(mode, 4 | 5) {
                engine.extra_pad_action(
                    index,
                    PadAction::Release {
                        slot,
                        slice: mode == 5,
                    },
                )
            } else {
                Ok(())
            };
        }
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        if !self.storage_ready.get() {
            return Err("Wait for the library to finish restoring.".into());
        }
        if !ui.get_four_decks() {
            return Err("Switch to four-deck mode first".into());
        }
        if engine.output_failed() || self.pending_device_switch.borrow().is_some() {
            return Err("Audio output unavailable".into());
        }
        if ui
            .get_extra_rows()
            .row_data(index)
            .is_some_and(|row| row.busy)
        {
            return Err("Track is loading".into());
        }
        let path = engine
            .mixer_track_identity(index + 2)
            .ok_or("Load a track first")?;
        let mut inserted = false;
        match mode {
            0 => {
                if let Some(cues) = self.extra_automatic_cues(index, &path) {
                    if let (false, Some(cue)) = (clear, &cues.slots()[slot]) {
                        return engine.extra_pad_action(index, PadAction::Cue(cue.position()));
                    }
                    return Err("Switch to manual pads to edit a cue.".into());
                }
                let cues = self.library.borrow().hot_cues(&path);
                let value = match (&cues.slots()[slot], clear) {
                    (Some(cue), false) => {
                        return engine.extra_pad_action(index, PadAction::Cue(cue.position()));
                    }
                    (None, true) => return Err("Cue slot is empty".into()),
                    (Some(_), true) => None,
                    (None, false) => {
                        let (_, position, duration, _) =
                            engine.extra_view(index).ok_or("Load a track first")?;
                        if position >= duration {
                            return Err(
                                "A cue needs a playable position before the end of the track"
                                    .into(),
                            );
                        }
                        const COLORS: [u32; 8] = [
                            0xe74c3c, 0xf39c12, 0xf1c40f, 0x2ecc71, 0x1abc9c, 0x3498db, 0x9b59b6,
                            0xe84393,
                        ];
                        Some(crate::hot_cues::HotCue::new(
                            position,
                            format!("Cue {}", slot + 1),
                            COLORS[slot],
                        )?)
                    }
                };
                let mut library = self.library.borrow_mut();
                inserted = library.insert([path.to_path_buf()]) > 0;
                library.set_hot_cue(&path, slot, value)?;
            }
            3 => {
                let loops = self.library.borrow().saved_loops(&path);
                if let Some(entry) = &loops.slots()[slot] {
                    engine.cancel_extra_loop_capture(index);
                    let bounds = (entry.start(), entry.end());
                    if !clear || engine.extra_pad_state(index).1 == Some(bounds) {
                        engine
                            .extra_pad_action(index, PadAction::ToggleLoop(bounds.0, bounds.1))?;
                    }
                    if !clear {
                        return Ok(());
                    }
                    self.library
                        .borrow_mut()
                        .set_saved_loop(&path, slot, None)?;
                } else if clear {
                    if engine.pending_extra_loop(index) != Some(slot) {
                        return Err("Saved loop slot is empty".into());
                    }
                    engine.cancel_extra_loop_capture(index);
                    return Ok(());
                } else {
                    let Some((start, end)) = engine.capture_extra_loop(index, slot)? else {
                        return Ok(());
                    };
                    let saved = crate::saved_loops::SavedLoop::new(
                        start,
                        end,
                        format!("Loop {}", slot + 1),
                    )?;
                    let mut library = self.library.borrow_mut();
                    inserted = library.insert([path.to_path_buf()]) > 0;
                    library.set_saved_loop(&path, slot, Some(saved))?;
                    engine.cancel_extra_loop_capture(index);
                }
            }
            1 | 4 | 5 if !clear => {
                let grid = self
                    .library
                    .borrow()
                    .grid(&path)
                    .ok_or("Set a beat grid first")?;
                let action = if mode == 1 {
                    PadAction::Jump {
                        grid: &grid,
                        beats: [-32, -16, -8, -4, 4, 8, 16, 32][slot],
                    }
                } else {
                    PadAction::Hold {
                        grid: &grid,
                        slot,
                        slice: mode == 5,
                    }
                };
                return engine.extra_pad_action(index, action);
            }
            _ => return Err("Unknown pad mode".into()),
        }
        drop(engine);
        self.library_changed();
        if inserted {
            self.publish_library();
        } else if let Some(id) = self.library.borrow().track_id_for_path(&path) {
            self.notify_prepare_row(id);
        }
        Ok(())
    }
}
