use super::*;

fn live_track<'a>(
    library: &'a crate::library::Library,
    entry: &Entry,
) -> Option<&'a crate::library::Track> {
    let id = entry.live_track_id.filter(|id| *id == entry.track_id)?;
    library
        .track_by_id(id)
        .filter(|track| track.available && track.path == entry.path)
}

pub(super) fn missing_rows(library: &crate::library::Library, entries: &[Entry]) -> ModelRc<bool> {
    ModelRc::new(VecModel::from(
        entries
            .iter()
            .map(|entry| live_track(library, entry).is_none())
            .collect::<Vec<_>>(),
    ))
}

impl AudioController {
    pub(in crate::controller) fn opened_queue_name(&self) -> String {
        self.set_planning
            .borrow()
            .stored_playlists
            .opened
            .as_ref()
            .map(|saved| saved.summary.name.clone())
            .unwrap_or_default()
    }

    pub(in crate::controller) fn open_mix_identity(&self) -> Result<(i64, i64), String> {
        let state = self.set_planning.borrow();
        let storage = &state.stored_playlists;
        if state
            .session
            .as_ref()
            .is_none_or(|s| s.generation != self.library_generation.get())
            || storage.busy()
            || storage.confirm_delete.is_some()
            || storage.edit_target.is_some()
        {
            return Err("Finish editing and open a saved playlist".into());
        }
        let item = &storage
            .opened
            .as_ref()
            .ok_or("Open a saved playlist")?
            .summary;
        Ok((item.id, item.revision))
    }

    /// Keep unavailable entries in the report without reusing an ID for a
    /// different file. Unlike live playback a cue batch can skip such rows.
    pub(in crate::controller) fn playlist_cue_sources(
        &self,
    ) -> Result<Vec<(i32, std::path::PathBuf)>, String> {
        self.open_mix_identity()?;
        let state = self.set_planning.borrow();
        let saved = state
            .stored_playlists
            .opened
            .as_ref()
            .ok_or("Open a saved playlist")?;
        let library = self.library.borrow();
        Ok(saved
            .draft
            .entries
            .iter()
            .map(|entry| {
                let id = live_track(&library, entry).map_or(0, |track| track.id);
                (id, entry.path.clone())
            })
            .collect())
    }

    pub(in crate::controller) fn playlist_mix_plan(
        &self,
    ) -> Result<crate::controller::auto_queue::Plan, String> {
        use crate::controller::auto_queue::{Item, Origin, Plan};
        let identity = self.open_mix_identity()?;
        let state = self.set_planning.borrow();
        let saved = state
            .stored_playlists
            .opened
            .as_ref()
            .ok_or("Open a saved playlist")?;
        if saved.draft.entries.len() < 2 {
            return Err("Choose a playlist with at least two tracks".into());
        }
        let library = self.library.borrow();
        let entries = saved
            .draft
            .entries
            .iter()
            .map(|entry| {
                let t =
                    live_track(&library, entry).ok_or("Resolve missing tracks before Automix")?;
                Ok(Item::from(t))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Plan {
            generation: self.library_generation.get(),
            origin: Origin::Playlist(identity),
            entries,
        })
    }

    // Closing the dialog drops its storage, not the running queue. A new
    // revision or deletion observed in this session invalidates its snapshot.
    pub(in crate::controller) fn mix_playlist_current(&self, (id, revision): (i64, i64)) -> bool {
        let state = self.set_planning.borrow();
        let storage = &state.stored_playlists;
        if state.session.is_none() {
            return true;
        }
        let opened = storage.opened.as_ref().map(|saved| &saved.summary);
        if opened.is_some_and(|s| s.id == id && s.revision != revision) {
            return false;
        }
        if let Some(summary) = storage.choices.iter().find(|s| s.id == id) {
            return summary.revision == revision;
        }
        storage.listing.is_some() || opened.is_some_and(|s| s.id == id)
    }

    pub(super) fn wire_playlist_load(self: &Rc<Self>, view: &AppWindow) {
        let weak = Rc::downgrade(self);
        view.planning_dialog()
            .on_load_playlist_track(move |index, right| {
                if let Some(controller) = weak.upgrade() {
                    controller
                        .load_playlist_track(index, if right { DeckId::B } else { DeckId::A });
                }
            });
    }

    fn load_playlist_track(&self, index: i32, deck: DeckId) {
        let (view, path, bpm_hint) = {
            let state = self.set_planning.borrow();
            let Some(session) = &state.session else {
                return;
            };
            if session.generation != self.library_generation.get() {
                return;
            }
            let storage = &state.stored_playlists;
            let Some(saved) = &storage.opened else { return };
            if storage.busy() || storage.confirm_delete.is_some() {
                return;
            }
            let Some(entry) = usize::try_from(index)
                .ok()
                .and_then(|i| saved.draft.entries.get(i))
            else {
                return;
            };
            let panel = session.view.planning_dialog();
            let library = self.library.borrow();
            let Some(track) = live_track(&library, entry) else {
                panel.set_playlist_missing(missing_rows(&library, &saved.draft.entries));
                panel.set_playlist_storage_status("Missing".into());
                return;
            };
            if !self.storage_ready.get()
                || self.pending.borrow().is_some()
                || self.pending_import.borrow().is_some()
            {
                panel.set_playlist_storage_status("Another load is in progress.".into());
                return;
            }
            if self.engine.borrow().snapshot(deck).playing {
                panel.set_playlist_storage_status(
                    format!("Pause deck {deck:?} before replacing its track").into(),
                );
                return;
            }
            (
                session.view.clone_strong(),
                track.path.clone(),
                track.metadata.analysis.as_ref().map_or(0.0, |a| a.bpm),
            )
        };
        self.start_load(deck, Arc::new(move || Some(path.clone())), bpm_hint);
        let panel = view.planning_dialog();
        if self
            .pending
            .borrow()
            .as_ref()
            .is_some_and(|(id, _)| *id == deck)
        {
            self.set_planning.borrow_mut().stored_playlists.loading_deck = Some(deck);
            panel.set_playlist_storage_status(format!("Loading deck {deck:?}…").into());
        } else if let Some(ui) = self.ui.upgrade() {
            panel.set_playlist_storage_status(ui.get_status());
        }
    }

    pub(in crate::controller) fn finish_playlist_load(
        &self,
        deck: DeckId,
        status: slint::SharedString,
    ) {
        let mut state = self.set_planning.borrow_mut();
        if state.stored_playlists.loading_deck == Some(deck) {
            state.stored_playlists.loading_deck = None;
            if let Some(session) = &state.session {
                session
                    .view
                    .planning_dialog()
                    .set_playlist_storage_status(status);
            }
        }
    }
}
