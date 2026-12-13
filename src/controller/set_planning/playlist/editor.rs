//! A manual order is a draft. Only an explicit save replaces the stored revision.
use super::*;
use drdjpro_ui_spike::analysis::keys::CamelotKey;

const STALE: &str = "The saved set or its membership changed. Generate a fresh preview.";
const INVALID: &str = "Invalid playlist criteria or selection length.";

fn current(storage: &Storage) -> Result<&Draft, String> {
    storage
        .draft
        .as_ref()
        .or_else(|| storage.opened.as_ref().map(|saved| &saved.draft))
        .ok_or_else(|| STALE.into())
}

/// Accept only a permutation or a subset of the displayed snapshot. A missing
/// file can be removed in several edits without binding its ID to a new file.
pub(super) fn replace_order(
    storage: &mut Storage,
    panel: &crate::PlanningDialog<'_>,
    library: &crate::library::Library,
    mut entries: Vec<Entry>,
) -> Result<(), String> {
    if storage.busy() || panel.get_auto_active() {
        return Err(STALE.into());
    }
    let original = current(storage)?;
    if entries.is_empty() || entries.len() > original.entries.len() {
        return Err(INVALID.into());
    }
    let mut members = original
        .entries
        .iter()
        .map(|entry| (entry.track_id, entry))
        .collect::<BTreeMap<_, _>>();
    for entry in &mut entries {
        let prior = members.remove(&entry.track_id).ok_or(STALE)?;
        if prior.path != entry.path || prior.live_track_id != entry.live_track_id {
            return Err(STALE.into());
        }
        let Some(track) = library.track_by_id(entry.track_id).filter(|track| {
            entry.live_track_id == Some(track.id) && track.available && track.path == entry.path
        }) else {
            continue;
        };
        // Saving snapshots current catalog tags. Show the same tags in the
        // editor and do not carry grouping metadata from the old sequence.
        entry.details = None;
        entry.generated_moods = None;
        entry.generated_genre = Some(track.metadata.genre.clone());
        entry.key = track.effective_key().map(|key| key.to_string());
        entry.energy = track
            .metadata
            .music_labels
            .energy()
            .or_else(|| track.estimated_energy())
            .filter(|level| (1..=10).contains(level))
            .map(|level| f32::from(level - 1) / 9.);
        entry.duration_ms = track
            .metadata
            .duration_ms
            .filter(|ms| *ms > 0)
            .or(entry.duration_ms);
        if let Some(row) = library.planning_track(entry.track_id) {
            entry.title = row.name;
            entry.bpm = row.bpm.unwrap_or(entry.bpm);
        }
    }
    let missing = deck_load::missing_rows(library, &entries);
    let problem = if missing.iter().any(|v| v) {
        Some("Remove unavailable tracks before saving the mix plan.")
    } else if entries.iter().any(|entry| {
        !(f64::from(original.min_bpm)..=f64::from(original.max_bpm)).contains(&entry.bpm)
    }) {
        Some(STALE)
    } else if original.filters.match_keys && !harmonic(&entries) {
        Some("Invalid harmonic sequence.")
    } else {
        None
    };

    let mut draft = if let Some(draft) = storage.draft.take() {
        draft
    } else {
        let saved = storage.opened.take().ok_or(STALE)?;
        storage.edit_target = Some((
            saved.summary.id,
            saved.summary.revision,
            saved.draft.source_crate_id,
        ));
        storage.history = saved.history;
        saved.draft
    };
    draft.sequence = Sequence::MixPrep;
    draft.entries = entries;
    let entries = &draft.entries;
    let transitions = transitions::with_history(library, entries, &storage.history);
    panel.set_playlist_analysis(track_details::analysis(library, entries, &transitions));
    panel.set_playlist_transitions(transitions);
    panel.set_playlist_details(track_details::rows(library, entries));
    panel.set_playlist_missing(missing);
    panel.set_playlist_rows(row_model(
        entries
            .iter()
            .enumerate()
            .map(|(i, e)| format!("{}. {}", i + 1, e.title)),
    ));
    panel.set_energy_levels(ModelRc::new(VecModel::from(
        entries
            .iter()
            .map(|e| e.energy.unwrap_or(-1.))
            .collect::<Vec<_>>(),
    )));
    storage.draft = Some(draft);
    storage.replacement_step_limited = false;
    panel.set_step_limited(false);
    panel.set_energy_limited(false);
    panel.set_harmonic_limited(false);
    panel.set_genre_coverage(Default::default());
    panel.set_saved_description(Default::default());
    panel.set_playlist_status(Default::default());
    panel.set_editing_playlist(storage.edit_target.is_some());
    panel.set_playlist_opened(false);
    panel.set_playlist_can_save(problem.is_none());
    panel.set_playlist_storage_status(
        problem
            .unwrap_or("Mix order changed. Save to use it for Automix.")
            .into(),
    );
    Ok(())
}

fn harmonic(entries: &[Entry]) -> bool {
    let mut previous: Option<CamelotKey> = None;
    for entry in entries {
        let Some(key) = entry.key.as_deref().and_then(CamelotKey::parse) else {
            return false;
        };
        if previous.is_some_and(|p| !p.harmonic_mix_with(key)) {
            return false;
        }
        previous = Some(key);
    }
    true
}

impl AudioController {
    pub(super) fn wire_editor(self: &Rc<Self>, view: &AppWindow) {
        let weak = Rc::downgrade(self);
        view.planning_dialog().on_edit_mix_row(move |from, to| {
            let Some(c) = weak.upgrade() else { return };
            let mut state = c.set_planning.borrow_mut();
            let state = &mut *state;
            let Some(session) = &state.session else {
                return;
            };
            if session.generation != c.library_generation.get() || c.auto_queue.borrow().is_some() {
                return;
            }
            let panel = session.view.planning_dialog();
            let storage = &mut state.stored_playlists;
            if storage.busy() || from == to {
                return;
            }
            let result = (|| -> Result<(), String> {
                let mut entries = current(storage)?.entries.clone();
                let from = usize::try_from(from).map_err(|_| INVALID)?;
                if from >= entries.len() || to < -1 || to >= entries.len() as i32 {
                    return Err(INVALID.into());
                }
                let entry = entries.remove(from);
                if to >= 0 {
                    entries.insert(to as usize, entry);
                }
                replace_order(storage, &panel, &c.library.borrow(), entries)
            })();
            if let Err(message) = result {
                panel.set_playlist_storage_status(message.into());
            }
        });
    }
}
