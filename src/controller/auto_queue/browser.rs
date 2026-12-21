//! A read-only browser, separate from the editor and the frozen running queue.
use super::*;
use crate::library::Track;
use crate::library_store::smart_playlists::{local_sets::QueueSet as Saved, Summary};
use std::sync::mpsc::{Receiver, TryRecvError};

type Reply<T> = Option<Receiver<Result<T, String>>>;

enum Request {
    List,
    Read(i64),
}

#[derive(Default)]
pub(in crate::controller) struct Browser {
    generation: u64,
    waiting: Option<Request>,
    listing: Reply<Vec<Summary>>,
    reading: Reply<Saved>,
    choices: Vec<Summary>,
    selected: Option<Saved>,
}

fn reply<T>(pending: &mut Reply<T>) -> Option<Result<T, String>> {
    let result = match pending.as_ref()?.try_recv() {
        Ok(value) => value,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("Playlist storage unavailable.".into()),
    };
    *pending = None;
    Some(result)
}

pub(super) fn row(index: usize, track: Option<&Track>) -> slint::SharedString {
    let number = index + 1;
    match track {
        Some(t) if !t.metadata.artist.trim().is_empty() => {
            format!("{number}. {} – {}", t.metadata.artist, t.display_title()).into()
        }
        Some(t) => format!("{number}. {}", t.display_title()).into(),
        None => format!("{number}. —").into(),
    }
}

impl AudioController {
    pub(super) fn wire_queue_browser(self: &Rc<Self>, ui: &AppWindow) {
        let panel = ui.planning_dialog();
        let weak = Rc::downgrade(self);
        panel.on_import_local_sets(move || {
            if let Some(c) = weak.upgrade() {
                c.pick_local_sets();
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_queue_select(move |i| {
            if let Some(c) = weak.upgrade() {
                c.queue_result(c.select_queue_set(i));
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_queue_commit(move |enqueue| {
            if let Some(c) = weak.upgrade() {
                let result = c.queue_plan().and_then(|plan| {
                    if enqueue {
                        c.replace_successor(Some(plan))
                    } else {
                        c.start_saved_queue(plan)
                    }
                });
                c.queue_result(result);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_queue_clear(move || {
            if let Some(c) = weak.upgrade() {
                c.queue_result(c.replace_successor(None));
            }
        });
    }

    fn queue_result(&self, result: Result<(), String>) {
        if let Some(ui) = self.ui.upgrade() {
            ui.planning_dialog()
                .set_queue_error(result.err().map(|e| native(&e).into()).unwrap_or_default());
        }
    }

    pub(in crate::controller) fn list_queue_sets(&self, ui: &AppWindow) {
        let panel = ui.planning_dialog();
        let mut b = self.queue_browser.borrow_mut();
        *b = Browser {
            generation: self.library_generation.get(),
            ..Default::default()
        };
        panel.set_queue_preview(Default::default());
        panel.set_queue_selection(-1);
        panel.set_queue_sets(Default::default());
        b.waiting = Some(Request::List);
        self.queue_result(Ok(()));
    }

    // A busy catalog may still be saving the last deck load. Retain only
    // the most recent request until the worker has capacity for a read.
    fn submit_queue_read(&self, b: &mut Browser, request: Request) -> Result<(), String> {
        let store = self
            .persistence
            .borrow()
            .as_ref()
            .ok_or("Playlist storage unavailable.")?
            .smart_playlists();
        let accepted = match request {
            Request::List => {
                b.listing = store.try_queue_list()?;
                b.listing.is_some()
            }
            Request::Read(id) => {
                b.reading = store.try_queue_read(id)?;
                b.reading.is_some()
            }
        };
        if !accepted {
            b.waiting = Some(request);
        }
        Ok(())
    }

    fn select_queue_set(&self, i: i32) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Playlist storage unavailable.")?;
        let panel = ui.planning_dialog();
        let mut b = self.queue_browser.borrow_mut();
        b.reading = None;
        b.selected = None;
        panel.set_queue_preview(Default::default());
        let id = b.choices.get(i as usize).ok_or("Open a saved playlist")?.id;
        panel.set_queue_selection(i);
        b.waiting = Some(Request::Read(id));
        Ok(())
    }

    pub(in crate::controller) fn poll_queue_browser(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.get_library_tab() != 6 {
            return;
        }
        let panel = ui.planning_dialog();
        let can_start = self.pending.borrow().is_none() && self.queue_idle();
        if can_start != panel.get_queue_can_start() {
            panel.set_queue_can_start(can_start);
        }
        let mut b = self.queue_browser.borrow_mut();
        if b.generation != self.library_generation.get() {
            drop(b);
            self.list_queue_sets(&ui);
            return;
        }
        if let Some(request) = b.waiting.take() {
            if let Err(error) = self.submit_queue_read(&mut b, request) {
                self.queue_result(Err(error));
            }
            return;
        }
        if let Some(result) = reply(&mut b.listing) {
            match result {
                Ok(choices) => {
                    let names: Vec<slint::SharedString> =
                        choices.iter().map(|s| s.name.as_str().into()).collect();
                    panel.set_queue_sets(ModelRc::new(VecModel::from(names)));
                    b.choices = choices;
                    if !b.choices.is_empty() {
                        drop(b);
                        self.queue_result(self.select_queue_set(0));
                    } else {
                        self.queue_result(Err("Open a saved playlist".into()));
                    }
                }
                Err(e) => self.queue_result(Err(e)),
            }
            return;
        }
        if let Some(result) = reply(&mut b.reading) {
            let result = result.and_then(|saved| {
                let choice = b
                    .choices
                    .get(panel.get_queue_selection() as usize)
                    .ok_or("Open a saved playlist")?;
                if (choice.id, choice.revision) != (saved.summary.id, saved.summary.revision) {
                    return Err("Queue changed. Preview it again.".into());
                }
                let library = self.library.borrow();
                let rows: Vec<_> = saved
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        row(
                            i,
                            library.track_by_id(e.track_id).filter(|t| t.path == e.path),
                        )
                    })
                    .collect();
                panel.set_queue_preview(ModelRc::new(VecModel::from(rows)));
                panel.set_queue_already_pending(self.auto_queue.borrow().as_ref()
                    .and_then(|run| run.successor.as_ref())
                    .is_some_and(|p| matches!(&p.origin, Origin::Saved(id, _) if *id == (saved.summary.id, saved.summary.revision))));
                b.selected = Some(saved);
                Ok(())
            });
            self.queue_result(result);
        }
    }

    fn queue_plan(&self) -> Result<Plan, String> {
        let b = self.queue_browser.borrow();
        let saved = b.selected.as_ref().ok_or("Open a saved playlist")?;
        if b.generation != self.library_generation.get() || saved.entries.is_empty() {
            return Err("Queue changed. Preview it again.".into());
        }
        let library = self.library.borrow();
        let entries = saved
            .entries
            .iter()
            .filter_map(|e| {
                let item = library
                    .track_by_id(e.track_id)
                    .filter(|t| t.available && t.path == e.path && e.live_track_id == Some(t.id))
                    .map(Item::from);
                if saved.summary.id < 0 && item.is_none() {
                    return None;
                }
                Some(item.ok_or("Resolve missing tracks before Automix"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if entries.is_empty() {
            return Err("Resolve missing tracks before Automix".into());
        }
        Ok(Plan {
            generation: b.generation,
            origin: Origin::Saved(
                (saved.summary.id, saved.summary.revision),
                saved.summary.name.clone(),
            ),
            entries,
        })
    }

    /// Called only for a real decoder failure after the normal ownership and
    /// cancellation checks, never for a manual takeover or a rejected install.
    pub(in crate::controller) fn skip_failed_local_load(&self, id: DeckId) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let mut state = self.auto_queue.borrow_mut();
        let Some(run) = state.as_mut() else {
            return false;
        };
        let starting = matches!(run.phase, Phase::Starting);
        if run.target() != id || !(starting || matches!(run.phase, Phase::Loading)) {
            return false;
        }
        let boundary = run.boundary();
        let plan = if boundary {
            let Some(plan) = run.successor.as_mut() else {
                return false;
            };
            plan
        } else {
            &mut run.plan
        };
        if matches!(plan.origin, Origin::Crate(_)) {
            ui.set_status(native("Skipped unreadable track").into());
        } else if !matches!(plan.origin,Origin::Saved((key,_),_) if key<0) {
            return false;
        }
        let index = if starting || boundary { 0 } else { run.next };
        if index >= plan.entries.len() {
            return false;
        }
        plan.entries.remove(index);
        let panel = ui.planning_dialog();
        panel.set_local_status(native("Skipped unreadable track").into());
        ui.set_loading(false);
        if starting {
            let Some(item) = run.plan.entries.first() else {
                return false;
            };
            let path = item.path.clone();
            self.start_load(id, Arc::new(move || Some(path.clone())), item.hint);
            if self.pending.borrow().is_none() {
                return false;
            }
            run.load = self.load_generation.get();
            run.cancel_load = self.pending_cancel.borrow().clone();
            self.show_queue(&ui, &run.plan, 0);
            panel.set_auto_index(-1);
            panel.set_auto_next_index(0);
            return true;
        }
        if boundary {
            if run.successor.as_ref().is_some_and(|p| p.entries.is_empty()) {
                run.successor = None;
                panel.set_queue_pending(Default::default());
                panel.set_queue_already_pending(false);
                panel.set_queue_locked(false);
            }
        } else {
            self.show_queue(&ui, &run.plan, run.index);
        }
        run.cancel_load = None;
        run.chosen = false;
        if run.boundary() && run.successor.is_some() {
            self.preload_mix(run).is_ok()
        } else {
            matches!(self.continue_queue(run, &ui), Ok(false))
        }
    }

    fn queue_idle(&self) -> bool {
        let engine = self.engine.borrow();
        [DeckId::A, DeckId::B]
            .into_iter()
            .all(|id| !engine.beat_transport_playing(id) && !engine.pending_quantized_start(id))
    }

    pub(super) fn start_saved_queue(&self, plan: Plan) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Wait for the next deck")?;
        self.mix_guard(&ui)?;
        if self.auto_queue.borrow().is_some()
            || self.pending.borrow().is_some()
            || !self.queue_idle()
            || !self.session_restore_queue.borrow().is_empty()
        {
            return Err("Another transition or load is in progress".into());
        }
        let panel = ui.planning_dialog();
        let mut options = preferences::selection(&panel);
        options.auto_play = true;
        let crate_run = matches!(plan.origin, Origin::Crate(_));
        if crate_run {
            options.limit_seconds = 0;
            options.skip_trim = false;
        }
        let item = plan.entries.first().ok_or("No following track")?;
        let path = item.path.clone();
        let target = DeckId::A;
        let program = DeckId::B;
        self.start_load(target, Arc::new(move || Some(path.clone())), item.hint);
        if self.pending.borrow().is_none() {
            return Err("Could not preload the next deck".into());
        }
        let engine = self.engine.borrow();
        self.show_queue(&ui, &plan, 0);
        panel.set_auto_index(-1);
        panel.set_auto_next_index(0);
        panel.set_auto_active(true);
        panel.set_auto_ready(false);
        panel.set_queue_starting(true);
        panel.set_crate_active(crate_run);
        panel.set_queue_locked(true);
        panel.set_auto_status(native("Loading").into());
        self.auto_queue_preview.borrow_mut().take();
        *self.auto_queue.borrow_mut() = Some(Run {
            plan,
            successor: None,
            program,
            index: 0,
            next: 1,
            options,
            load: self.load_generation.get(),
            cancel_load: self.pending_cancel.borrow().clone(),
            program_entry: Duration::ZERO,
            transition: None,
            cut: None,
            ramp: None,
            fader: ui.get_crossfader(),
            source_version: engine.command_version(program),
            next_version: engine.command_version(target),
            source_token: engine.renderer_token(program),
            next_token: engine.renderer_token(target),
            phase: Phase::Starting,
            trigger: false,
            chosen: false,
            paused_at: None,
        });
        Ok(())
    }

    pub(super) fn finish_queue_start(
        &self,
        run: &mut Run,
        id: DeckId,
        success: bool,
    ) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Wait for the next deck")?;
        let engine = self.engine.borrow();
        if !success
            || id != run.target()
            || self.load_generation.get() != run.load
            || !self.queue_idle()
            || !matches_track(&engine.snapshot(id), &run.plan.entries[0])
        {
            return Err("Automix stopped. Preload failed.".into());
        }
        self.mix_guard(&ui)?;
        run.fader = end(id);
        ui.set_crossfader(run.fader);
        self.apply_levels();
        engine.play(id);
        if !engine.snapshot(id).playing {
            return Err("Next deck did not start".into());
        }
        self.record_history(id);
        run.cancel_load = None;
        run.program = id;
        run.source_version = engine.command_version(id);
        run.source_token = engine.renderer_token(id);
        run.next_version = engine.command_version(run.target());
        run.next_token = engine.renderer_token(run.target());
        run.phase = Phase::Ready;
        drop(engine);
        let panel = ui.planning_dialog();
        panel.set_queue_starting(false);
        panel.set_queue_locked(false);
        panel.set_auto_play(true);
        self.continue_queue(run, &ui).map(|_| ())
    }

    fn replace_successor(&self, next: Option<Plan>) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Wait for the next deck")?;
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        if matches!(run.plan.origin, Origin::Crate(_))
            || !run.options.auto_play
            || matches!(run.phase, Phase::Starting)
        {
            return Err("Wait for the next deck".into());
        }
        self.validate_mix_owner(run, &ui, &self.engine.borrow())?;
        // Repeat clicks and delayed accessibility actions must not restart a preload.
        if run.successor.as_ref().map(|plan| &plan.origin) == next.as_ref().map(|plan| &plan.origin)
        {
            return Ok(());
        }
        if run.boundary() {
            if matches!(run.phase, Phase::Fading { .. }) || !run.cancel_cut() {
                return Err("Wait for the next deck".into());
            }
            // Drain the cancelled reply through the ordinary loader before
            // issuing a replacement. Never detach a worker from its token.
            if let Some(cancel) = run.cancel_load.take() {
                cancel.request();
            }
            run.transition = None;
            run.trigger = false;
            self.continue_queue(run, &ui)?;
        }
        let name = match next.as_ref().map(|p| &p.origin) {
            Some(Origin::Saved(_, name)) => name.as_str(),
            _ => "",
        };
        ui.planning_dialog().set_queue_pending(name.into());
        ui.planning_dialog()
            .set_queue_already_pending(next.is_some());
        run.successor = next;
        Ok(())
    }
}
