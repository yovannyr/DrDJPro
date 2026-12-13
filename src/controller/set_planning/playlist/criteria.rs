use super::*;
use crate::{library::PlanningCatalog, PlaylistGenreOption};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Genres {
    pub(super) selected: BTreeSet<String>,
    choices: Lane<BTreeMap<String, String>>,
}

impl Genres {
    pub(super) fn refresh(&mut self, catalog: PlanningCatalog) {
        self.choices.submit(Box::new(move |cancel| {
            let mut names = BTreeMap::new();
            for row in catalog.rows().filter(|row| row.in_scope) {
                cancel.check()?;
                let raw = row.genre.trim();
                if !raw.is_empty() {
                    names
                        .entry(raw.to_lowercase())
                        .or_insert_with(|| raw.to_owned());
                }
            }
            Ok(names)
        }));
    }

    pub(super) fn poll(&mut self, panel: &crate::PlanningDialog<'_>) {
        if let Some(result) = self.choices.poll() {
            match result {
                Ok(mut names) => {
                    for selected in &self.selected {
                        names
                            .entry(selected.clone())
                            .or_insert_with(|| selected.clone());
                    }
                    let options = names
                        .into_iter()
                        .map(|(key, name)| PlaylistGenreOption {
                            selected: self.selected.contains(&key),
                            key: key.into(),
                            name: name.into(),
                        })
                        .collect::<Vec<_>>();
                    panel.set_genre_options(ModelRc::new(VecModel::from(options)));
                }
                Err(error) => panel.set_playlist_status(error.into()),
            }
        }
    }

    pub(super) fn filters(&self, panel: &crate::PlanningDialog<'_>) -> Result<Filters, String> {
        let filters = Filters {
            genres: self.selected.clone(),
            match_keys: panel.get_match_keys(),
            refresh_on_open: panel.get_refresh_on_open(),
            max_minutes: panel
                .get_max_minutes()
                .try_into()
                .map_err(|_| "Invalid playlist criteria or selection length.")?,
            recent_days: panel
                .get_recent_days()
                .try_into()
                .map_err(|_| "Invalid playlist criteria or selection length.")?,
        };
        Ok(filters)
    }
}

impl AudioController {
    pub(super) fn wire_genre_criteria(self: &Rc<Self>, panel: &crate::PlanningDialog<'_>) {
        panel.set_genre_options(Default::default());
        let weak = Rc::downgrade(self);
        panel.on_list_genres(move || {
            if let Some(c) = weak.upgrade() {
                if let Ok(mut state) = c.set_planning.try_borrow_mut() {
                    state.refresh_playlist_genres(&c.library.borrow());
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_select_genre(move |index, selected| {
            if let Some(c) = weak.upgrade() {
                let mut state = c.set_planning.borrow_mut();
                let Some(session) = &state.session else {
                    return;
                };
                let model = session.view.planning_dialog().get_genre_options();
                let Ok(index) = usize::try_from(index) else {
                    return;
                };
                let Some(mut genre) = model.row_data(index) else {
                    return;
                };
                if selected {
                    state
                        .stored_playlists
                        .genres
                        .selected
                        .insert(genre.key.to_string());
                } else {
                    state
                        .stored_playlists
                        .genres
                        .selected
                        .remove(genre.key.as_str());
                }
                genre.selected = selected;
                model.set_row_data(index, genre);
                if !state.stored_playlists.busy() && state.stored_playlists.opened.is_none() {
                    state.clear_playlist("");
                }
            }
        });
    }
}

pub(super) fn generate(
    catalog: PlanningCatalog,
    mut criteria: PlaylistCriteria,
    filters: Filters,
    recent: BTreeSet<i32>,
    cancel: &Cancellation,
) -> Result<Preview, String> {
    if filters.max_minutes > 0 {
        criteria.max_duration_secs = Some(f64::from(filters.max_minutes) * 60.);
    }
    if filters.match_keys {
        criteria.key_mode = drdjpro_ui_spike::preparation::smart_playlist::KeyMode::Compatible;
    }
    let readable = std::cell::RefCell::new(BTreeMap::new());
    // Healthy libraries only probe tracks actually selected. If many files have moved,
    // probe the remaining eligible files in a single pass rather than repeatedly reranking.
    for pass in 0..=2 {
        let rows = catalog.rows().map(|mut row| {
            row.available &= (filters.max_minutes == 0 || row.duration_exact)
                && !recent.contains(&row.id)
                && (filters.genres.is_empty()
                    || filters.genres.contains(&row.genre.trim().to_lowercase()));
            if row.in_scope && row.available {
                let cached = readable.borrow().get(&row.id).copied();
                if let Some(ok) = cached {
                    row.available = ok;
                } else if pass == 2
                    && !row.avoid
                    && row
                        .bpm
                        .is_some_and(|b| (criteria.bpm_min..=criteria.bpm_max).contains(&b))
                {
                    row.available = playable(row.path, cancel);
                    readable.borrow_mut().insert(row.id, row.available);
                }
            }
            row
        });
        let mut preview = build_preview(rows, &criteria, cancel)?;
        let mut changed = false;
        for entry in &preview.entries {
            cancel.check()?;
            let ok = *readable
                .borrow_mut()
                .entry(entry.track_id)
                .or_insert_with(|| playable(&entry.path, cancel));
            changed |= !ok;
        }
        cancel.check()?;
        if !changed {
            preview.filters = filters;
            return Ok(preview);
        }
    }
    Err("A playlist track has changed. Generate a fresh preview.".into())
}

fn playable(path: &std::path::Path, cancel: &Cancellation) -> bool {
    if !crate::audio_formats::supported(path) || cancel.is_cancelled() {
        return false;
    }
    if crate::opus_audio::is_opus(path).unwrap_or(false) {
        return crate::opus_audio::metadata(path, cancel).is_ok();
    }
    let Ok((probe, _)) = crate::media_input::probe(path, &crate::track_metadata::header_options())
    else {
        return false;
    };
    probe.format.default_track().is_some_and(|track| {
        symphonia::default::get_codecs()
            .make(&track.codec_params, &Default::default())
            .is_ok()
    })
}
