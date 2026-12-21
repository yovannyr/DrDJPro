//! Freeze the reviewed order for the current run. IDs alone are insufficient
//! because a library swap can assign the same ID to a different file.
use super::*;
use crate::library::Track;

impl From<&Track> for Item {
    fn from(track: &Track) -> Self {
        Self {
            id: track.id,
            path: track.path.clone(),
            hint: track
                .metadata
                .analysis
                .as_ref()
                .filter(|a| !a.is_corrupt && a.bpm.is_finite())
                .map_or(0., |a| a.bpm),
        }
    }
}

impl AudioController {
    pub(super) fn resolve_queue(
        &self,
        ui: &AppWindow,
        from_preview: bool,
    ) -> Result<(Plan, DeckId, usize), String> {
        let panel = ui.planning_dialog();
        let engine = self.engine.borrow();
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        let (program, playing) = match (a.playing, b.playing) {
            (true, false) => (DeckId::A, a),
            (false, true) => (DeckId::B, b),
            _ => return Err("Play one playlist track and pause the other deck".into()),
        };
        let source = if from_preview {
            panel.get_auto_source()
        } else {
            0
        };
        if source == 0 {
            let plan = self.playlist_mix_plan()?;
            let index = plan
                .entries
                .iter()
                .position(|item| matches_track(&playing, item))
                .ok_or("The playing track is not in this playlist")?;
            if index + 1 == plan.entries.len() {
                return Err("No following track".into());
            }
            return Ok((plan, program, index));
        }

        let library = self.library.borrow();
        let current = playing
            .path
            .as_deref()
            .and_then(|path| library.track_id_for_path(path))
            .ok_or("Choose a deck with a library track.")?;
        let item = |id| {
            library
                .track_by_id(id)
                .filter(|track| track.available)
                .map(Item::from)
                .ok_or("Playlist track unavailable or changed")
        };
        let mut entries = vec![item(current)?];
        let origin = match source {
            1 => {
                // Consume only recommendations ranked for this playing deck.
                // Loading or history changes cannot silently re-rank a live run.
                let hits = panel.get_recommendations();
                let mut previous = features(
                    library
                        .track_by_id(current)
                        .ok_or("Choose a deck with a library track.")?,
                    Some(&playing),
                );
                for i in 0..hits.row_count() {
                    if let Some(hit) = hits
                        .row_data(i)
                        .filter(|hit| hit.source == current && hit.target != current)
                    {
                        // The ranking is anchored to the original track, but
                        // the audible transitions will be between neighbours.
                        let Some(track) = library.track_by_id(hit.target).filter(|t| t.available)
                        else {
                            continue;
                        };
                        let candidate = features(track, None);
                        let pair = compare_catalog_pair(&previous, &candidate);
                        if !panel.get_auto_play()
                            && (pair.exceeds_tempo_limit
                                || (panel.get_auto_same_genre() && pair.genre != Some(1.)))
                        {
                            continue;
                        }
                        previous = candidate;
                        entries.push(item(hit.target)?);
                    }
                }
                Origin::Recommendations
            }
            2 => {
                let queue = library.prep_queue();
                for id in queue.iter().copied().filter(|id| *id != current) {
                    entries.push(item(id)?);
                }
                Origin::Preparation(queue.to_vec())
            }
            3 => {
                let selected = library.selected_id();
                if selected <= 0 || selected != ui.get_selected_track() || selected == current {
                    return Err("Select another local track in the library.".into());
                }
                entries.push(item(selected)?);
                Origin::Manual
            }
            _ => return Err("Unknown Automix action".into()),
        };
        if entries.len() < 2 {
            return Err("No following track".into());
        }
        let plan = Plan {
            generation: self.library_generation.get(),
            origin,
            entries,
        };
        Ok((plan, program, 0))
    }

    pub(super) fn show_queue(&self, ui: &AppWindow, plan: &Plan, index: usize) {
        let panel = ui.planning_dialog();
        let library = self.library.borrow();
        panel.set_queue_name(match &plan.origin {
            Origin::Saved(_, name) | Origin::Crate(name) => name.as_str().into(),
            Origin::Playlist(_) => self.opened_queue_name().into(),
            _ => native("Queue").into(),
        });
        let order: Vec<slint::SharedString> = plan
            .entries
            .iter()
            .enumerate()
            .map(|(i, item)| browser::row(i, library.track_by_id(item.id)))
            .collect();
        panel.set_auto_order(ModelRc::new(VecModel::from(order)));
        panel.set_auto_index(index as i32);
        panel.set_auto_next_index(index as i32 + 1);
    }

    pub(super) fn preview_mix(&self, ui: &AppWindow) -> Result<(), String> {
        let panel = ui.planning_dialog();
        if panel.get_auto_active() {
            return Err("Another transition or load is in progress".into());
        }
        self.auto_queue_preview.borrow_mut().take();
        panel.set_auto_order(Default::default());
        let (plan, _, index) = self.resolve_queue(ui, true)?;
        self.show_queue(ui, &plan, index);
        *self.auto_queue_preview.borrow_mut() = Some(plan);
        panel.set_auto_status(native("Ready").into());
        Ok(())
    }

    pub(super) fn current_mix_order(&self, run: &Run) -> bool {
        match &run.plan.origin {
            Origin::Playlist(identity) => self.mix_playlist_current(*identity),
            Origin::Preparation(ids) => self.library.borrow().prep_queue() == ids.as_slice(),
            Origin::Crate(_) | Origin::Saved(..) | Origin::Manual | Origin::Recommendations => true,
        }
    }

    // Called after the worker reply, before replacing the deck's audio. A
    // manual seek or transport change may have landed during decoding.
    pub(in crate::controller) fn accept_mix_preload(&self, id: DeckId) -> bool {
        let state = self.auto_queue.borrow();
        let Some(run) = state
            .as_ref()
            .filter(|r| matches!(r.phase, Phase::Starting | Phase::Loading) && r.target() == id)
        else {
            return true;
        };
        let engine = self.engine.borrow();
        self.load_generation.get() == run.load
            && self.library_generation.get() == run.plan.generation
            && self.current_mix_order(run)
            && self.ui.upgrade().is_some_and(|ui| {
                (ui.get_crossfader() - run.fader).abs() <= 0.0001 && self.mix_guard(&ui).is_ok()
            })
            && same_renderer(&engine, id, &run.next_token)
            && same_renderer(&engine, run.program, &run.source_token)
            && engine.command_version(id) == run.next_version
            && engine.command_version(run.program) == run.source_version
            && !engine.snapshot(id).playing
            && engine.snapshot(run.program).playing
                == (run.paused_at.is_none() && !matches!(run.phase, Phase::Starting))
    }
}
