use super::*;
mod criteria;
mod deck_load;
mod editor;
mod ordering;
mod recommendations;
mod row_drag;
mod track_details;
mod transitions;
use crate::library_store::smart_playlists::{
    Draft, Entry, Filters, Saved, Sequence, SmartPlaylists, Summary,
};
use drdjpro_ui_spike::preparation::smart_playlist::{
    PlaylistCandidate, PlaylistCriteria, PlaylistType, RequestedEnergyFlow, SmartPlaylistEngine,
};

use std::{cmp::Reverse, collections::BTreeMap};

#[derive(Default)]
pub(super) struct Storage {
    explicit_open: bool,
    history: crate::library_store::smart_playlists::history::History,
    order: Lane<ordering::Order>,
    edit_target: Option<(i64, i64, i32)>,
    recommendations: recommendations::Recommendations,
    genres: criteria::Genres,
    loading_deck: Option<DeckId>,
    confirm_delete: Option<(i64, i64)>,
    deleting: Option<Receiver<Result<(), String>>>,
    opened: Option<Saved>,
    export: Lane<Option<std::path::PathBuf>>,
    regeneration: Lane<(Draft, bool)>,
    replacement_step_limited: bool,
    draft: Option<Draft>,
    choices: Vec<Summary>,
    listing: Option<Receiver<Result<Vec<Summary>, String>>>,
    reading: Option<Receiver<Result<Saved, String>>>,
    saving: Option<Receiver<Result<Summary, String>>>,
}

fn take_reply<T>(pending: &mut Option<Receiver<Result<T, String>>>) -> Option<Result<T, String>> {
    let reply = match pending.as_ref()?.try_recv() {
        Ok(value) => value,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("Playlist storage disconnected.".into()),
    };
    *pending = None;
    Some(reply)
}

impl Storage {
    fn busy(&self) -> bool {
        self.order.next.is_some()
            || self.order.running.is_some()
            || self.export.next.is_some()
            || self.export.running.is_some()
            || self.confirm_delete.is_some()
            || self.deleting.is_some()
            || self.reading.is_some()
            || self.saving.is_some()
            || self.regeneration.next.is_some()
            || self.regeneration.running.is_some()
    }

    fn show_choices(&self, view: &AppWindow) {
        view.planning_dialog()
            .set_saved_playlists(row_model(self.choices.iter().map(|s| {
                let duration = s.duration_ms.map_or_else(
                    || "—".into(),
                    |ms| format!("{}:{:02}", ms / 60_000, ms / 1_000 % 60),
                );
                let bpm = s.mean_bpm.map_or_else(|| "—".into(), |v| format!("{v:.1}"));
                format!(
                    "{} {} · #{} · {} ♪ · {duration} · Ø {bpm} BPM",
                    s.type_icon, s.name, s.id, s.track_count
                )
            })));
    }
}

pub(super) struct Preview {
    history: crate::library_store::smart_playlists::history::History,
    filters: Filters,
    min_stars: u8,
    genre_coverage: Option<(usize, usize)>,
    rows: Vec<String>,
    status: String,
    entries: Vec<Entry>,
    generated_at: i64,
    min_bpm: i32,
    max_bpm: i32,
    limit: i32,
    sequence: Sequence,
    step_limited: bool,
}

impl State {
    pub(super) fn refresh_playlist_availability(&self, library: &crate::library::Library) {
        if let (Some(session), Some(saved)) = (&self.session, &self.stored_playlists.opened) {
            session
                .view
                .planning_dialog()
                .set_playlist_missing(deck_load::missing_rows(library, &saved.draft.entries));
            if saved
                .draft
                .entries
                .iter()
                .any(|entry| entry.details.is_none())
            {
                session
                    .view
                    .planning_dialog()
                    .set_playlist_transitions(transitions::with_history(
                        library,
                        &saved.draft.entries,
                        &saved.history,
                    ));
                let panel = session.view.planning_dialog();
                panel.set_playlist_analysis(track_details::analysis(
                    library,
                    &saved.draft.entries,
                    &panel.get_playlist_transitions(),
                ));
                session
                    .view
                    .planning_dialog()
                    .set_playlist_details(track_details::rows(library, &saved.draft.entries));
            }
        }
    }
    pub(super) fn invalidate_playlist_catalog(&mut self, message: &str) {
        self.stored_playlists.order.cancel();
        if self.stored_playlists.opened.is_some() {
            if self.stored_playlists.regeneration.next.is_some()
                || self.stored_playlists.regeneration.running.is_some()
            {
                self.stored_playlists.regeneration.cancel();
                if let Some(session) = &self.session {
                    session.view.planning_dialog().set_playlist_storage_status(
                        "The catalog changed. Regenerate again.".into(),
                    );
                }
            }
        } else if self.stored_playlists.reading.is_none() {
            self.clear_playlist(message);
        }
    }

    pub(super) fn refresh_playlist_genres(&mut self, library: &crate::library::Library) {
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.view.planning_dialog().get_filters_visible())
        {
            let source = self
                .stored_playlists
                .opened
                .as_ref()
                .map(|s| s.draft.source_crate_id)
                .or_else(|| self.stored_playlists.edit_target.map(|t| t.2));
            let catalog = match source {
                Some(id) => library.planning_catalog_for_crate(id),
                None if self
                    .session
                    .as_ref()
                    .is_some_and(|s| s.view.planning_dialog().get_whole_library()) =>
                {
                    Some(library.whole_planning_catalog())
                }
                None => Some(library.planning_catalog()),
            };
            if let Some(catalog) = catalog {
                self.stored_playlists.genres.refresh(catalog);
            }
        }
    }

    pub(super) fn clear_playlist(&mut self, message: &str) {
        self.stored_playlists.history = Default::default();
        self.stored_playlists.explicit_open = false;
        self.stored_playlists.order.cancel();
        self.stored_playlists.loading_deck = None;
        self.playlist.cancel();
        self.stored_playlists.draft = None;
        self.stored_playlists.reading = None;
        self.stored_playlists.opened = None;
        if let Some(session) = &self.session {
            let panel = session.view.planning_dialog();
            panel.set_playlist_storage_busy(self.stored_playlists.busy());
            panel.set_playlist_can_save(false);
            panel.set_step_limited(false);
            panel.set_energy_limited(false);
            panel.set_genre_coverage(Default::default());
            panel.set_harmonic_limited(false);
            panel.set_playlist_opened(false);
            panel.set_saved_description(Default::default());
            panel.set_playlist_details(Default::default());
            panel.set_playlist_transitions(Default::default());
            panel.set_energy_levels(Default::default());
            panel.set_playlist_missing(Default::default());
            panel.set_playlist_rows(Default::default());
            panel.set_playlist_status(message.into());
        }
    }

    pub(super) fn poll_playlist(&mut self, library: &crate::library::Library) {
        if let Some(session) = &self.session {
            self.stored_playlists
                .genres
                .poll(&session.view.planning_dialog());
        }
        let Some(result) = self.playlist.poll() else {
            return;
        };
        let Some(session) = &self.session else { return };
        let panel = session.view.planning_dialog();
        match result {
            Ok((source, preview)) => {
                panel.set_playlist_rows(row_model(
                    preview
                        .rows
                        .into_iter()
                        .enumerate()
                        .map(|(i, label)| format!("{}. {label}", i + 1)),
                ));
                panel.set_playlist_details(track_details::rows(library, &preview.entries));
                self.stored_playlists.history = preview.history;
                panel.set_playlist_transitions(transitions::with_history(
                    library,
                    &preview.entries,
                    &self.stored_playlists.history,
                ));
                panel.set_playlist_analysis(track_details::preview_analysis(
                    library,
                    &preview.entries,
                    &panel.get_playlist_transitions(),
                ));
                panel.set_energy_levels(ModelRc::new(VecModel::from(
                    preview
                        .entries
                        .iter()
                        .map(|e| e.energy.unwrap_or(-1.))
                        .collect::<Vec<_>>(),
                )));
                let status = if source == 0 {
                    preview
                        .status
                        .replace("crate tracks checked", "library tracks checked")
                } else {
                    preview.status
                };
                panel.set_playlist_status(status.into());
                panel.set_playlist_can_save(!preview.entries.is_empty());
                sequence_warning(&panel, preview.sequence, preview.step_limited);
                panel.set_genre_coverage(preview.genre_coverage.map_or_else(
                    Default::default,
                    |(tagged, total)| {
                        if preview.sequence == Sequence::Mood {
                            format!("Mood tags: {tagged} of {total} matching tracks.").into()
                        } else {
                            format!("Genre tags: {tagged} of {total} matching tracks.").into()
                        }
                    },
                ));
                self.stored_playlists.draft = Some(Draft {
                    name: String::new(),
                    description: None,
                    generated_at: preview.generated_at,
                    source_crate_id: source,
                    min_stars: preview.min_stars,
                    filters: preview.filters,
                    min_bpm: preview.min_bpm,
                    max_bpm: preview.max_bpm,
                    limit: preview.limit,
                    sequence: preview.sequence,
                    entries: preview.entries,
                });
            }
            Err(error) => panel.set_playlist_status(error.into()),
        }
    }
}

impl AudioController {
    fn export_saved_playlist(&self, pls: bool) {
        use crate::playlist_export::{Entry, Format};
        let mut state = self.set_planning.borrow_mut();
        if state.stored_playlists.busy() {
            return;
        }
        let Some(session) = &state.session else {
            return;
        };
        let Some(saved) = &state.stored_playlists.opened else {
            return;
        };
        let entries: Vec<_> = saved
            .draft
            .entries
            .iter()
            .map(|entry| Entry {
                path: entry.path.clone(),
                title: entry.title.clone(),
                duration_ms: entry.duration_ms,
            })
            .collect();
        let picker = session.view.file_dialog();
        session
            .view
            .planning_dialog()
            .set_playlist_storage_busy(true);
        state
            .stored_playlists
            .export
            .submit(Box::new(move |cancel| {
                Format::from_pls(pls).choose_and_save(picker, &entries, cancel)
            }));
    }

    fn request_playlist_delete(&self) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        if state.stored_playlists.busy() {
            return;
        }
        let Some(opened) = &state.stored_playlists.opened else {
            return;
        };
        let target = (opened.summary.id, opened.summary.revision);
        let Some(session) = &state.session else {
            return;
        };
        let view = session.view.clone_strong();
        view.planning_dialog()
            .set_delete_name(opened.summary.name.as_str().into());
        view.planning_dialog().set_playlist_storage_busy(true);
        state.stored_playlists.confirm_delete = Some(target);
        drop(state);
        view.open_dialog(crate::DialogPage::PlaylistDelete);
    }

    fn resolve_playlist_delete(&self, confirm: bool) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        let Some((id, revision)) = state.stored_playlists.confirm_delete.take() else {
            return;
        };
        let Some(session) = &state.session else {
            return;
        };
        let view = session.view.clone_strong();
        let panel = view.planning_dialog();
        panel.set_delete_name(Default::default());
        if confirm {
            match self
                .playlist_store()
                .and_then(|store| store.begin_delete(id, revision))
            {
                Ok(reply) => state.stored_playlists.deleting = Some(reply),
                Err(error) => panel.set_playlist_storage_status(error.into()),
            }
        }
        panel.set_playlist_storage_busy(state.stored_playlists.busy());
        drop(state);
        view.close_dialog(crate::DialogPage::PlaylistDelete);
    }

    fn regenerate_playlist(&self) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        let state = &mut *state;
        let Some(session) = &state.session else {
            return;
        };
        self.start_regeneration(&mut state.stored_playlists, &session.view.planning_dialog());
    }

    fn start_regeneration(&self, storage: &mut Storage, panel: &crate::PlanningDialog<'_>) {
        if storage.busy() {
            return;
        }
        let Some(saved) = &storage.opened else { return };
        let Some(catalog) = self
            .library
            .borrow()
            .planning_catalog_for_crate(saved.draft.source_crate_id)
        else {
            panel.set_playlist_storage_status(
                "The source crate is no longer available. Generate a fresh preview.".into(),
            );
            return;
        };
        let mut draft = saved.draft.clone();
        draft.entries.clear();
        let criteria = playlist_criteria(
            draft.min_bpm,
            draft.max_bpm,
            draft.limit,
            draft.sequence,
            draft.min_stars,
        );
        panel.set_playlist_storage_busy(true);
        panel.set_playlist_storage_status("Regenerating playlist…".into());
        let recent = self
            .library
            .borrow()
            .recent_for_playlist(draft.filters.recent_days);
        storage.regeneration.submit(Box::new(move |cancel| {
            let generated =
                criteria::generate(catalog, criteria, draft.filters.clone(), recent, cancel)?;
            if generated.entries.is_empty() {
                return Err("No tracks match the saved playlist criteria.".into());
            }
            draft.generated_at = generated.generated_at;
            draft.entries = generated.entries;
            Ok((draft, generated.step_limited))
        }));
    }

    fn playlist_store(&self) -> Result<SmartPlaylists, String> {
        self.persistence
            .borrow()
            .as_ref()
            .map(|store| store.smart_playlists())
            .ok_or_else(|| "Playlist storage unavailable.".into())
    }

    pub(super) fn list_saved_playlists(&self) {
        let mut state = self.set_planning.borrow_mut();
        let Some(session) = &state.session else {
            return;
        };
        let panel = session.view.planning_dialog();
        match self.playlist_store().and_then(|store| store.begin_list()) {
            Ok(rx) => {
                state.stored_playlists.listing = Some(rx);
            }
            Err(error) => panel.set_playlist_storage_status(error.into()),
        }
    }

    fn save_preview(&self, name: &str, description: &str) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        let Some(session) = &state.session else {
            return;
        };
        let panel = session.view.planning_dialog();
        if state.stored_playlists.busy() {
            return;
        }
        let desc = (!description.trim().is_empty()).then(|| description.trim().to_owned());
        let result = if let Some(mut draft) = state.stored_playlists.draft.clone() {
            draft.name = name.trim().to_owned();
            draft.description = desc;
            draft.filters.refresh_on_open = panel.get_refresh_on_open();
            let replace = state
                .stored_playlists
                .edit_target
                .map(|(id, rev, _)| (id, rev));
            self.playlist_store()
                .and_then(|store| store.begin_save(draft, replace))
        } else if let Some(saved) = &state.stored_playlists.opened {
            self.playlist_store().and_then(|store| {
                store.begin_edit(
                    saved.summary.id,
                    saved.summary.revision,
                    name.to_owned(),
                    desc,
                    panel.get_refresh_on_open(),
                )
            })
        } else {
            return;
        };
        match result {
            Ok(rx) => {
                panel.set_playlist_storage_status(Default::default());
                panel.set_playlist_storage_busy(true);
                state.stored_playlists.saving = Some(rx);
            }
            Err(error) => panel.set_playlist_storage_status(error.into()),
        }
    }

    fn open_saved_playlist(&self, index: i32) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        if state.stored_playlists.busy() {
            return;
        }
        let Some(choice) = usize::try_from(index)
            .ok()
            .and_then(|i| state.stored_playlists.choices.get(i))
        else {
            return;
        };
        let id = choice.id;
        state.stored_playlists.edit_target = None;
        state.clear_playlist("");
        let Some(session) = &state.session else {
            return;
        };
        let panel = session.view.planning_dialog();
        match self.playlist_store().and_then(|store| store.begin_read(id)) {
            Ok(rx) => {
                panel.set_playlist_storage_status(Default::default());
                panel.set_playlist_storage_busy(true);
                state.stored_playlists.reading = Some(rx);
                state.stored_playlists.explicit_open = true;
            }
            Err(error) => panel.set_playlist_storage_status(error.into()),
        }
    }

    pub(super) fn poll_playlist_storage(&self, state: &mut State) {
        let Some(session) = &state.session else {
            return;
        };
        let panel = session.view.planning_dialog();
        let storage = &mut state.stored_playlists;
        ordering::poll(storage, &panel, &self.library.borrow());
        if let Some(result) = storage.export.poll() {
            let status = result
                .map(crate::playlist_export::export_status)
                .unwrap_or_else(|error| error);
            panel.set_playlist_storage_status(status.into());
        }
        if let Some(result) = take_reply(&mut storage.deleting) {
            match result {
                Err(error) => {
                    panel.set_playlist_storage_status(error.into());
                    if let Ok(reply) = self.playlist_store().and_then(|store| store.begin_list()) {
                        storage.listing = Some(reply);
                    }
                }
                Ok(()) => {
                    self.library.borrow_mut().playlist_order_committed();
                    if let Some(deleted) = storage.opened.take() {
                        storage
                            .choices
                            .retain(|entry| entry.id != deleted.summary.id);
                    }
                    storage.show_choices(&session.view);
                    panel.set_playlist_storage_status("Playlist deleted.".into());
                    state.clear_playlist("");
                    return;
                }
            }
        }
        if let Some(generated) = storage.regeneration.poll() {
            let write = generated.and_then(|(draft, step_limited)| {
                let old = storage
                    .opened
                    .as_ref()
                    .ok_or("Reopen the saved playlist.")?;
                let reply = self
                    .playlist_store()?
                    .begin_save(draft, Some((old.summary.id, old.summary.revision)))?;
                storage.replacement_step_limited = step_limited;
                Ok(reply)
            });
            match write {
                Ok(reply) => storage.saving = Some(reply),
                Err(error) => panel.set_playlist_storage_status(error.into()),
            }
        }
        if let Some(result) = take_reply(&mut storage.listing) {
            match result {
                Ok(choices) => {
                    storage.choices = choices;
                    storage.show_choices(&session.view);
                }
                Err(error) => panel.set_playlist_storage_status(error.into()),
            }
        }
        if let Some(result) = take_reply(&mut storage.saving) {
            match result {
                Ok(saved) => {
                    self.library.borrow_mut().playlist_order_committed();
                    let id = saved.id;
                    let replaced = storage.opened.as_ref().is_some_and(|s| s.summary.id == id)
                        || storage.edit_target.is_some_and(|target| target.0 == id);
                    storage.edit_target = None;
                    panel.set_editing_playlist(false);
                    storage.choices.retain(|entry| entry.id != id);
                    storage.choices.insert(0, saved);
                    storage.show_choices(&session.view);
                    storage.draft = None;
                    panel.set_playlist_can_save(false);
                    panel.set_playlist_storage_status("Playlist saved.".into());
                    if replaced || storage.opened.is_none() {
                        if let Some(opened) = &storage.opened {
                            sequence_warning(
                                &panel,
                                opened.draft.sequence,
                                storage.replacement_step_limited,
                            );
                        }
                        match self.playlist_store().and_then(|store| store.begin_read(id)) {
                            Ok(reply) => storage.reading = Some(reply),
                            Err(error) => panel.set_playlist_storage_status(error.into()),
                        }
                    }
                }
                Err(error) => panel.set_playlist_storage_status(error.into()),
            }
        }
        if let Some(result) = take_reply(&mut storage.reading) {
            // A re-read after saving must never enqueue another regeneration.
            let explicit_open = std::mem::take(&mut storage.explicit_open);
            match result {
                Err(error) => panel.set_playlist_storage_status(error.into()),
                Ok(saved) => {
                    let library = self.library.borrow();
                    panel.set_editing_playlist(false);
                    panel.set_playlist_name(saved.summary.name.clone().into());
                    panel.set_whole_library(saved.draft.source_crate_id == 0);
                    panel.set_playlist_description(
                        saved.draft.description.clone().unwrap_or_default().into(),
                    );
                    panel.set_selected_min_bpm(saved.draft.min_bpm);
                    panel.set_selected_max_bpm(saved.draft.max_bpm);
                    panel.set_selected_limit(saved.draft.limit);
                    panel.set_min_stars(i32::from(saved.draft.min_stars));
                    panel.set_max_minutes(i32::from(saved.draft.filters.max_minutes));
                    panel.set_recent_days(i32::from(saved.draft.filters.recent_days));
                    panel.set_match_keys(saved.draft.filters.match_keys);
                    panel.set_refresh_on_open(saved.draft.filters.refresh_on_open);
                    storage
                        .genres
                        .selected
                        .clone_from(&saved.draft.filters.genres);
                    if panel.get_filters_visible() {
                        if let Some(catalog) =
                            library.planning_catalog_for_crate(saved.draft.source_crate_id)
                        {
                            storage.genres.refresh(catalog);
                        }
                    }
                    let mode = match saved.draft.sequence {
                        Sequence::MixPrep => 0,
                        Sequence::Bpm(step) => {
                            panel.set_selected_bpm_step(step);
                            1
                        }
                        Sequence::Energy(flow) => {
                            panel.set_selected_energy_pattern(flow.code());
                            2
                        }
                        Sequence::Harmonic => 3,
                        Sequence::Genre => 4,
                        Sequence::Mood => 5,
                    };
                    panel.set_selected_mode(mode);
                    let entries = &saved.draft.entries;
                    panel.set_playlist_missing(deck_load::missing_rows(&library, entries));
                    panel.set_playlist_details(track_details::rows(&library, entries));
                    panel.set_playlist_transitions(transitions::with_history(
                        &library,
                        entries,
                        &saved.history,
                    ));
                    panel.set_playlist_analysis(track_details::analysis(
                        &library,
                        entries,
                        &panel.get_playlist_transitions(),
                    ));
                    panel.set_playlist_rows(row_model(
                        entries
                            .iter()
                            .enumerate()
                            .map(|(i, entry)| format!("{}. {}", i + 1, entry.title)),
                    ));
                    panel.set_saved_description(saved_description(&saved));
                    panel.set_energy_levels(ModelRc::new(VecModel::from(
                        entries
                            .iter()
                            .map(|entry| entry.energy.unwrap_or(-1.0))
                            .collect::<Vec<_>>(),
                    )));
                    panel.set_playlist_opened(true);
                    let refresh = explicit_open && saved.draft.filters.refresh_on_open;
                    storage.opened = Some(saved);
                    drop(library);
                    if refresh && !panel.get_auto_active() {
                        self.start_regeneration(storage, &panel);
                    }
                }
            }
        }
        if panel.get_playlist_storage_busy() != storage.busy() {
            panel.set_playlist_storage_busy(storage.busy());
        }
    }

    pub(super) fn wire_playlist(self: &Rc<Self>, view: &AppWindow) {
        self.wire_playlist_load(view);
        self.wire_editor(view);
        self.wire_order(view);
        self.wire_row_drag(view);
        let panel = view.planning_dialog();
        self.wire_genre_criteria(&panel);
        self.wire_recommendation_feedback(&panel);
        panel.set_refresh_on_open(false);
        panel.set_whole_library(self.library.borrow().active_crate() <= 0);
        panel.set_editing_playlist(false);
        panel.set_recommendations_open(false);
        panel.set_recommendations(Default::default());
        panel.set_filters_visible(false);
        panel.set_saved_playlists(Default::default());
        panel.set_saved_description(Default::default());
        panel.set_energy_levels(Default::default());
        panel.set_playlist_missing(Default::default());
        panel.set_playlist_storage_status(Default::default());
        panel.set_playlist_storage_busy(false);
        panel.set_playlist_can_save(false);
        panel.set_playlist_opened(false);
        panel.set_step_limited(false);
        panel.set_energy_limited(false);
        panel.set_genre_coverage(Default::default());
        panel.set_harmonic_limited(false);
        panel.set_delete_name(Default::default());
        let weak = Rc::downgrade(self);
        panel.on_export_saved_playlist(move |pls| {
            if let Some(controller) = weak.upgrade() {
                controller.export_saved_playlist(pls);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_request_playlist_delete(move || {
            if let Some(c) = weak.upgrade() {
                c.request_playlist_delete();
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_resolve_playlist_delete(move |confirm| {
            if let Some(c) = weak.upgrade() {
                c.resolve_playlist_delete(confirm);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_regenerate_playlist(move || {
            if let Some(c) = weak.upgrade() {
                c.regenerate_playlist();
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_save_playlist(move |name, description| {
            if let Some(c) = weak.upgrade() {
                c.save_preview(&name, &description);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_new_playlist(move || {
            if let Some(c) = weak.upgrade() {
                let mut state = c.set_planning.borrow_mut();
                if state.stored_playlists.busy() {
                    return;
                }
                state.stored_playlists.edit_target = None;
                state.clear_playlist("");
                if let Some(session) = &state.session {
                    let panel = session.view.planning_dialog();
                    panel.set_editing_playlist(false);
                    panel.set_playlist_name(Default::default());
                    panel.set_playlist_description(Default::default());
                    panel.set_refresh_on_open(false);
                    panel.set_selected_min_bpm(panel.get_selected_min_bpm().clamp(80, 180));
                    panel.set_selected_max_bpm(panel.get_selected_max_bpm().clamp(80, 180));
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_open_saved_playlist(move |index| {
            if let Some(c) = weak.upgrade() {
                c.open_saved_playlist(index);
            }
        });
        panel.set_playlist_rows(Default::default());
        panel.set_playlist_status(Default::default());
        let weak = Rc::downgrade(self);
        panel.on_invalidate_playlist(move || {
            if let Some(c) = weak.upgrade() {
                let Ok(mut state) = c.set_planning.try_borrow_mut() else {
                    return;
                };
                if state.stored_playlists.opened.is_none()
                    && state.stored_playlists.reading.is_none()
                {
                    state.clear_playlist("");
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_playlist(move |min, max, limit| {
            if let Some(c) = weak.upgrade() {
                c.preview_playlist(min, max, limit, Sequence::MixPrep);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_bpm_progression(move |min, max, limit, step| {
            if let Some(c) = weak.upgrade() {
                c.preview_playlist(min, max, limit, Sequence::Bpm(step));
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_energy_flow(move |min, max, limit, code| {
            if let (Some(c), Some(flow)) = (weak.upgrade(), RequestedEnergyFlow::from_code(code)) {
                c.preview_playlist(min, max, limit, Sequence::Energy(flow));
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_harmonic(move |min, max, limit| {
            if let Some(c) = weak.upgrade() {
                c.preview_playlist(min, max, limit, Sequence::Harmonic);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_genres(move |min, max, limit| {
            if let Some(c) = weak.upgrade() {
                c.preview_playlist(min, max, limit, Sequence::Genre);
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_moods(move |min, max, limit| {
            if let Some(c) = weak.upgrade() {
                c.preview_playlist(min, max, limit, Sequence::Mood);
            }
        });
    }

    fn preview_playlist(&self, min: i32, max: i32, limit: i32, sequence: Sequence) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        if state.stored_playlists.busy() {
            return;
        }
        let target = state
            .stored_playlists
            .opened
            .as_ref()
            .map(|s| (s.summary.id, s.summary.revision, s.draft.source_crate_id))
            .or(state.stored_playlists.edit_target);
        state.stored_playlists.edit_target = target;
        state.clear_playlist("");
        let Some(session) = &state.session else {
            return;
        };
        let panel = session.view.planning_dialog();
        panel.set_editing_playlist(target.is_some());
        if target.is_none() && !panel.get_whole_library() && session.crate_id <= 0 {
            panel.set_playlist_status("Choose a crate in the library first.".into());
            return;
        }
        let range = if target.is_some() { 40..=240 } else { 80..=180 };
        if !range.contains(&min)
            || !range.contains(&max)
            || min > max
            || !(1..=200).contains(&limit)
        {
            panel.set_playlist_status(
                "Choose an ordered BPM range (80–180) and 1–200 tracks.".into(),
            );
            return;
        }
        if matches!(sequence, Sequence::Bpm(step) if !(1..=200).contains(&step)) {
            panel.set_playlist_status("Invalid BPM progression.".into());
            return;
        }
        let Ok(min_stars @ 0..=5) = u8::try_from(panel.get_min_stars()) else {
            panel.set_playlist_status("Invalid playlist criteria or selection length.".into());
            return;
        };
        let criteria = playlist_criteria(min, max, limit, sequence, min_stars);
        let filters = match state.stored_playlists.genres.filters(&panel) {
            Ok(filters) => filters,
            Err(error) => {
                panel.set_playlist_status(error.into());
                return;
            }
        };
        let recent = self
            .library
            .borrow()
            .recent_for_playlist(filters.recent_days);
        let source = target.map_or(
            if panel.get_whole_library() {
                0
            } else {
                session.crate_id
            },
            |t| t.2,
        );
        let catalog = if let Some((_, _, source)) = target {
            let Some(catalog) = self.library.borrow().planning_catalog_for_crate(source) else {
                panel.set_playlist_status(
                    "The source crate is no longer available. Generate a fresh preview.".into(),
                );
                return;
            };
            catalog
        } else if panel.get_whole_library() {
            self.library.borrow().whole_planning_catalog()
        } else {
            self.library.borrow().planning_catalog()
        };
        panel.set_playlist_status("Generating preview…".into());
        let store = self.playlist_store().ok();
        state.playlist.submit(Box::new(move |cancel| {
            let mut preview = criteria::generate(catalog, criteria, filters, recent, cancel)?;
            if let Some(store) = store.filter(|_| preview.entries.len() > 1) {
                cancel.check()?;
                preview.history = store.past_transitions(&preview.entries);
            }
            Ok((source, preview))
        }));
    }
}

fn sequence_warning(panel: &crate::PlanningDialog<'_>, sequence: Sequence, limited: bool) {
    panel.set_step_limited(limited && matches!(sequence, Sequence::Bpm(_)));
    panel.set_energy_limited(limited && matches!(sequence, Sequence::Energy(_)));
    panel.set_harmonic_limited(limited && sequence == Sequence::Harmonic);
}

fn playlist_criteria(
    min: i32,
    max: i32,
    limit: i32,
    sequence: Sequence,
    min_stars: u8,
) -> PlaylistCriteria {
    let mut criteria = PlaylistCriteria {
        bpm_min: f64::from(min),
        min_rating: (min_stars > 0).then_some(u32::from(min_stars) * 20),
        bpm_max: f64::from(max),
        max_tracks: limit as usize,
        ..Default::default()
    };
    match sequence {
        Sequence::MixPrep => {}
        Sequence::Bpm(step) => {
            criteria.playlist_type = PlaylistType::BpmProgression;
            criteria.max_bpm_step = f64::from(step);
        }
        Sequence::Energy(pattern) => {
            criteria.playlist_type = PlaylistType::EnergyFlow;
            criteria.requested_energy_flow = pattern;
        }
        Sequence::Harmonic => {
            criteria.playlist_type = PlaylistType::HarmonicMixing;
        }
        Sequence::Genre => {
            criteria.playlist_type = PlaylistType::GenreBased;
        }
        Sequence::Mood => {
            criteria.playlist_type = PlaylistType::MoodBased;
        }
    }
    criteria
}

/// Percentage of pairs of tagged playlist entries whose stored genres differ.
fn genre_diversity(entries: &[Entry]) -> (usize, Option<f64>) {
    let mut counts = BTreeMap::new();
    let mut tagged = 0_usize;
    let mut different_pairs = 0_usize;
    for genre in entries
        .iter()
        .filter_map(|entry| entry.details.as_ref())
        .map(|details| details.genre.trim())
        .filter(|genre| !genre.is_empty())
    {
        let count = counts.entry(genre.to_lowercase()).or_insert(0);
        different_pairs += tagged - *count;
        *count += 1;
        tagged += 1;
    }
    // At most 200 entries can be stored in a generated playlist.
    let percent = (tagged >= 2).then(|| {
        let pairs = tagged * (tagged - 1) / 2;
        100.0 * different_pairs as f64 / pairs as f64
    });
    (tagged, percent)
}

fn saved_description(saved: &Saved) -> crate::LocalizedDetail {
    let entries = &saved.draft.entries;
    let (tagged, diversity) = genre_diversity(entries);
    let energy_profile =
        drdjpro_ui_spike::preparation::smart_playlist::EnergyProfile::from_energies(
            entries.iter().map(|entry| entry.energy),
        );
    let duration = entries
        .iter()
        .try_fold(0_u64, |sum, e| sum.checked_add(e.duration_ms?));
    let duration = duration.map(|ms| {
        let seconds = ms / 1_000;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    });
    let profile = drdjpro_ui_spike::preparation::smart_playlist::BpmProfile::from_bpms(
        entries.iter().map(|entry| entry.bpm),
    );
    let timestamp = |seconds| {
        chrono::DateTime::from_timestamp(seconds, 0).map_or_else(
            || seconds.to_string(),
            |t| t.format("%Y-%m-%d %H:%M UTC").to_string(),
        )
    };
    crate::message_text::detail(|tr| {
        let duration = duration
            .clone()
            .unwrap_or_else(|| tr("Playlist duration unavailable"));
        let tempo = profile.map_or_else(
            || tr("Tempo unavailable"),
            |p| {
                format!(
                    "Ø {:.1} BPM · {:.1}–{:.1} BPM · {} {:.2} BPM²",
                    p.mean,
                    p.min,
                    p.max,
                    tr("Variance"),
                    p.variance
                )
            },
        );
        let energy = energy_profile.map_or_else(
            || tr("Energy unavailable"),
            |p| {
                let level = |e: f32| 1.0 + e * 9.0;
                format!(
                    "{} {:.0}–{:.0}/10 · Ø {:.1}/10 ({}/{})",
                    tr("Energy"),
                    level(p.min),
                    level(p.max),
                    level(p.mean),
                    p.measured,
                    entries.len()
                )
            },
        );
        let mode = match saved.draft.sequence {
            Sequence::MixPrep => tr("Mix preparation"),
            Sequence::Energy(pattern) => format!("{} · {}", tr("Energy flow"), tr(pattern.label())),
            Sequence::Bpm(step) => format!(
                "{} · {} {} BPM",
                tr("BPM progression"),
                tr("Maximum step"),
                step
            ),
            Sequence::Harmonic => tr("Harmonic mixing"),
            Sequence::Genre => tr("Genre groups"),
            Sequence::Mood => tr("Mood groups"),
        };
        let filters = &saved.draft.filters;
        let mut settings = Vec::new();
        if filters.match_keys {
            settings.push(tr("Match keys"));
        }
        if filters.max_minutes > 0 {
            settings.push(format!("{} {}", tr("Maximum minutes"), filters.max_minutes));
        }
        if filters.recent_days > 0 {
            settings.push(format!(
                "{} {}",
                tr("Exclude last played (days)"),
                filters.recent_days
            ));
        }
        if !filters.genres.is_empty() {
            settings.push(
                filters
                    .genres
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        let mode = std::iter::once(mode)
            .chain(settings)
            .collect::<Vec<_>>()
            .join(" · ");
        format!(
            "{} · {} · {} {} · {} · {} · {} · {} {} ({}/{}) · {} {} · {} {}/5 · {} {} · {} {}",
            format_args!("{} {}", saved.summary.type_icon, saved.summary.name),
            mode,
            entries.len(),
            tr("playlist tracks"),
            duration,
            tempo,
            energy,
            tr("Genre diversity"),
            diversity.map_or_else(|| tr("Unknown"), |pct| format!("{pct:.0}%")),
            tagged,
            entries.len(),
            tr("Generated at"),
            timestamp(saved.summary.generated_at),
            tr("Minimum stars"),
            saved.draft.min_stars,
            tr("Created"),
            timestamp(saved.summary.created_at),
            tr("Updated"),
            timestamp(saved.summary.updated_at)
        )
    })
}

fn candidate(row: &crate::set_planner::PlanningRef<'_>) -> Option<PlaylistCandidate> {
    if row.avoid || !row.available {
        return None;
    }
    Some(PlaylistCandidate {
        id: row.id.to_string(),
        name: row.name.to_owned(),
        bpm: row.bpm?,
        key: row.key.map(|key| key.to_string()).unwrap_or_default(),
        energy: row
            .energy
            .filter(|e| (1..=10).contains(e))
            .map(|e| f32::from(e - 1) / 9.0),
        duration_secs: row
            .duration_ms
            .filter(|ms| *ms > 0)
            .map(|ms| ms as f64 / 1000.),
        rating: row.rating_percent.map(u32::from),
        genre: row.genre.to_owned(),
        moods: drdjpro_ui_spike::preparation::smart_playlist::mood_labels(row.moods),
    })
}

fn build_preview<'a>(
    rows: impl Iterator<Item = crate::set_planner::PlanningRef<'a>> + Clone,
    criteria: &PlaylistCriteria,
    cancel: &Cancellation,
) -> Result<Preview, String> {
    let mut pools = BTreeMap::new();
    let mut inspected = 0;
    let mut eligible = 0;
    let mut step_limited = false;
    let progression = criteria.playlist_type == PlaylistType::BpmProgression;
    let energy_flow = criteria.playlist_type == PlaylistType::EnergyFlow;
    let harmonic = criteria.playlist_type == PlaylistType::HarmonicMixing;
    let genres = criteria.playlist_type == PlaylistType::GenreBased;
    let moods = criteria.playlist_type == PlaylistType::MoodBased;
    let group_key = |row: &crate::set_planner::PlanningRef<'_>| {
        if moods {
            drdjpro_ui_spike::preparation::smart_playlist::mood_labels(row.moods).join(";")
        } else {
            row.genre.trim().to_lowercase()
        }
    };
    let mut coverage = None;
    let mut genre_groups = BTreeMap::new();
    if genres || moods {
        let mut counts = BTreeMap::new();
        let mut total = 0;
        for row in rows.clone().filter(|row| row.in_scope) {
            cancel.check()?;
            if candidate(&row).is_some_and(|track| track.eligible_score(criteria).is_some()) {
                total += 1;
                let name = group_key(&row);
                if !name.is_empty() {
                    *counts.entry(name).or_default() += 1;
                    eligible += 1;
                }
            }
        }
        coverage = Some((eligible, total));
        let quotas = drdjpro_ui_spike::preparation::smart_playlist::genre_quotas(
            &counts,
            criteria.max_tracks,
        );
        for (index, (name, quota)) in quotas.into_iter().enumerate() {
            genre_groups.insert(name, (index, quota));
        }
    }
    // Keep only an ID and tempo per eligible track while locating bridges across the entire crate.
    let progression_ids = if progression {
        let mut tempos = Vec::new();
        for row in rows.clone().filter(|row| row.in_scope) {
            cancel.check()?;
            if let Some(track) =
                candidate(&row).filter(|track| track.eligible_score(criteria).is_some())
            {
                tempos.push((track.bpm, row.id));
            }
        }
        eligible = tempos.len();
        tempos.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let range = criteria.bpm_progression_range(&tempos, |track| track.0);
        step_limited = range.len() < eligible.min(criteria.max_tracks);
        Some(
            tempos[range]
                .iter()
                .take(criteria.max_tracks)
                .map(|t| t.1)
                .collect::<std::collections::BTreeSet<_>>(),
        )
    } else {
        None
    };
    for row in rows {
        cancel.check()?;
        if !row.in_scope {
            continue;
        }
        inspected += 1;
        if progression_ids
            .as_ref()
            .is_some_and(|ids| !ids.contains(&row.id))
        {
            continue;
        }
        let Some(track) = candidate(&row) else {
            continue;
        };
        if let Some(score) = track.eligible_score(criteria) {
            // The desktop scale has ten measured levels. Keep up to the requested count
            // per level, so ranking cannot remove a bridge needed by the energy sequencer.
            let (level, group_limit) = if genres || moods {
                let Some(&group) = genre_groups.get(&group_key(&row)) else {
                    continue;
                };
                group
            } else if harmonic {
                let Some(index) = row.key.and_then(|k| k.wheel_index()) else {
                    continue;
                };
                (index, criteria.max_tracks)
            } else if energy_flow {
                (
                    usize::from(row.energy.unwrap_or_default()),
                    criteria.max_tracks,
                )
            } else {
                (0, criteria.max_tracks)
            };
            let best = pools.entry(level).or_insert_with(BTreeMap::new);
            if !progression && !genres && !moods {
                eligible += 1;
            }
            // Catalog IDs are unique. Non-negative score bits preserve numeric order.
            best.insert(
                (Reverse(score.to_bits()), track.id.clone()),
                (
                    track,
                    row.id,
                    row.path,
                    row.moods,
                    row.duration_ms.filter(|ms| *ms > 0),
                ),
            );
            if best.len() > group_limit {
                best.pop_last();
            }
        }
    }
    cancel.check()?;
    let mut snapshots = BTreeMap::new();
    let tracks: Vec<_> = pools
        .into_values()
        .flat_map(BTreeMap::into_values)
        .map(|(track, id, path, raw_moods, duration_ms)| {
            snapshots.insert(
                track.id.clone(),
                Entry {
                    track_id: id,
                    live_track_id: Some(id),
                    path: path.to_owned(),
                    title: track.name.clone(),
                    key: (!track.key.is_empty()).then(|| track.key.clone()),
                    generated_genre: (!track.genre.is_empty()).then(|| track.genre.clone()),
                    generated_moods: moods.then(|| raw_moods.to_owned()),
                    details: None,
                    duration_ms,
                    bpm: track.bpm,
                    energy: track.energy,
                },
            );
            track
        })
        .collect();
    let playlist = SmartPlaylistEngine::new().generate_from_candidates(
        String::new(),
        String::new(),
        criteria,
        &tracks,
    );
    cancel.check()?;
    let entries = playlist
        .track_list
        .into_iter()
        .map(|t| {
            snapshots
                .remove(&t.track_id)
                .ok_or("Generated track is missing.")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let rows = entries
        .iter()
        .map(|entry| {
            if let Some(label) = if moods {
                entry.generated_moods.as_ref()
            } else if genres {
                entry.generated_genre.as_ref()
            } else {
                None
            } {
                return format!("{} · {}", label, entry.title);
            }
            if harmonic {
                if let Some(key) = &entry.key {
                    return format!("{} · {}", key, entry.title);
                }
            }
            entry.title.clone()
        })
        .collect::<Vec<_>>();
    let seconds = playlist.total_duration_secs.round() as u64;
    let duration = if playlist.duration_complete {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        "duration unavailable".into()
    };
    if energy_flow || harmonic {
        step_limited = rows.len() < eligible.min(criteria.max_tracks);
    }
    Ok(Preview {
        history: Default::default(),
        filters: Default::default(),
        min_stars: (criteria.min_rating.unwrap_or(0) / 20) as u8,
        genre_coverage: coverage,
        status: format!(
            "{} shown of {eligible} eligible · {duration} · {inspected} crate tracks checked.",
            rows.len()
        ),
        rows,
        entries,
        generated_at: i64::try_from(playlist.created_at)
            .map_err(|_| "Invalid playlist timestamp.")?,
        min_bpm: criteria.bpm_min as i32,
        max_bpm: criteria.bpm_max as i32,
        limit: criteria.max_tracks as i32,
        sequence: match criteria.playlist_type {
            PlaylistType::HarmonicMixing => Sequence::Harmonic,
            PlaylistType::GenreBased => Sequence::Genre,
            PlaylistType::MoodBased => Sequence::Mood,
            PlaylistType::BpmProgression => Sequence::Bpm(criteria.max_bpm_step as i32),
            PlaylistType::EnergyFlow => Sequence::Energy(criteria.requested_energy_flow),
            _ => Sequence::MixPrep,
        },
        step_limited,
    })
}

#[cfg(test)]
impl AudioController {
    /// Seed the storage reply in the real open Planning session for queue tests.
    pub(in crate::controller) fn test_stem_playlist(&self, paths: &[std::path::PathBuf]) {
        let library = self.library.borrow();
        let entries = paths
            .iter()
            .map(|path| {
                let id = library.track_id_for_path(path).unwrap();
                Entry {
                    track_id: id,
                    live_track_id: Some(id),
                    path: path.clone(),
                    title: format!("Track {id}"),
                    key: None,
                    generated_genre: None,
                    generated_moods: None,
                    details: None,
                    duration_ms: Some(100),
                    bpm: 120.,
                    energy: None,
                }
            })
            .collect();
        let mut state = self.set_planning.borrow_mut();
        let panel = state.session.as_ref().unwrap().view.planning_dialog();
        panel.set_playlist_opened(true);
        state.stored_playlists.opened = Some(Saved {
            summary: Summary {
                type_icon: "",
                id: 12,
                revision: 1,
                name: "Show".into(),
                generated_at: 0,
                created_at: 0,
                updated_at: 0,
                track_count: paths.len(),
                duration_ms: None,
                mean_bpm: None,
            },
            draft: Draft {
                name: "Show".into(),
                generated_at: 0,
                description: None,
                source_crate_id: 0,
                min_stars: 0,
                filters: Filters::default(),
                min_bpm: 40,
                max_bpm: 240,
                limit: 20,
                sequence: Sequence::MixPrep,
                entries,
            },
            history: Default::default(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_visits_late_crate_members_and_reports_result_limit() {
        let rows = (1..=1_005).map(|id| crate::set_planner::PlanningRef {
            duration_exact: true,
            rating_percent: None,
            moods: "",
            genre: "",
            id,
            name: if id == 1_003 { "late first" } else { "another" },
            path: std::path::Path::new("source.wav"),
            bpm: Some(if id > 1_002 { 120. } else { 80. }),
            duration_ms: None,
            energy: None,
            key: None,
            entry: None,
            exit: None,
            entry_bpm: None,
            exit_bpm: None,
            avoid: false,
            available: true,
            in_scope: true,
        });
        let criteria = PlaylistCriteria {
            max_tracks: 1,
            ..Default::default()
        };
        let p = build_preview(rows.clone(), &criteria, &Cancellation::default()).unwrap();
        assert_eq!(p.rows, ["late first"]);
        assert!(
            p.status.contains("1 shown of 3 eligible")
                && p.status.contains("1005 crate tracks checked")
        );
        assert!(p.status.contains("duration unavailable"));
        let token = Cancellation::default();
        token.request();
        assert!(build_preview(rows, &criteria, &token).is_err());
    }
}
