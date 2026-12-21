//! A crate is a frozen source for the ordinary A/B queue.
use super::*;

impl AudioController {
    pub(super) fn start_crate_queue(&self) -> Result<(), String> {
        let generation = self.library_generation.get();
        let library = self.library.borrow();
        let mut current = library.search_spec(generation);
        current.page_index = self.library_page.get();
        let ids = {
            let slot = self.search_worker.borrow();
            let worker = slot.as_ref().ok_or("Search unavailable")?;
            if worker.wanted.is_some() || worker.published.as_ref() != Some(&current) {
                return Err("Searching library…".into());
            }
            Arc::clone(&worker.published_ids)
        };
        if library.active_crate() <= 0 {
            return Err("No following track".into());
        }
        let name = library.crates().hierarchy_name(library.active_crate())?;
        let entries: Vec<Item> = ids
            .iter()
            .filter_map(|id| library.track_by_id(*id))
            .filter(|track| track.available)
            .map(Item::from)
            .collect();
        drop(library);
        let skipped = entries.len() < ids.len();
        if entries.is_empty() {
            return Err("No following track".into());
        }
        self.start_saved_queue(Plan {
            generation,
            origin: Origin::Crate(name),
            entries,
        })?;
        if skipped {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_status(native("Skipped unreadable track").into());
            }
        }
        Ok(())
    }

    pub(super) fn skip_stale_crate_entries(&self, run: &mut Run, ui: &AppWindow) {
        let library = self.library.borrow();
        let skipped = run.plan.entries[run.next..]
            .iter()
            .take_while(|item| {
                !library
                    .track_by_id(item.id)
                    .is_some_and(|track| track.available && track.path == item.path)
            })
            .count();
        drop(library);
        if skipped > 0 {
            run.plan.entries.drain(run.next..run.next + skipped);
            self.show_queue(ui, &run.plan, run.index);
            ui.set_status(native("Skipped unreadable track").into());
        }
    }

    pub(super) fn toggle_crate_pause(&self, ui: &AppWindow) -> Result<(), String> {
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        if !matches!(run.plan.origin, Origin::Crate(_)) || matches!(run.phase, Phase::Starting) {
            return Err("Wait for the next deck".into());
        }
        self.mix_guard(ui)?;
        let engine = self.engine.borrow();
        self.validate_mix_owner(run, ui, &engine)?;
        let target = run.target();
        if let Some(frame) = run.paused_at.take() {
            // The output clock keeps running while the transports are paused.
            if let Phase::Fading {
                ref mut first_frame,
                ..
            } = run.phase
            {
                *first_frame =
                    first_frame.saturating_add(engine.rendered_frames().saturating_sub(frame));
                engine.play(target);
            }
            engine.play(run.program);
        } else {
            if !engine.snapshot(run.program).playing || !run.cancel_cut() {
                return Err("Wait for the next deck".into());
            }
            run.paused_at = Some(engine.rendered_frames());
            engine.pause(run.program);
            if matches!(run.phase, Phase::Fading { .. }) {
                engine.pause(target);
            }
        }
        run.source_version = engine.command_version(run.program);
        run.next_version = engine.command_version(target);
        let panel = ui.planning_dialog();
        panel.set_crate_paused(run.paused_at.is_some());
        panel.set_auto_ready(run.paused_at.is_none() && matches!(run.phase, Phase::Ready));
        Ok(())
    }
}
