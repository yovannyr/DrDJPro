//! Explicitly accepted cloud edits. Paths supplied by another device are metadata only.
use super::{identity, Library};
use crate::track_metadata::{MusicLabels, RemoteInfo};
use std::path::PathBuf;
use std::sync::Arc;

/// One timestamp per independently synchronized document, keyed by local ID.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Document {
    Library(i32),
    Cues(i32),
    Grid(i32),
    Playlist(i32),
    PlaylistName(i32),
    Preference(&'static str),
}

impl Document {
    pub(crate) fn clock_key(self) -> String {
        match self {
            Self::Library(id) => format!("sync_edit_library_{id}"),
            Self::Cues(id) => format!("sync_edit_cues_{id}"),
            Self::Grid(id) => format!("sync_edit_grid_{id}"),
            Self::Playlist(id) => format!("sync_edit_playlist_{id}"),
            Self::PlaylistName(id) => format!("sync_edit_playlist_name_{id}"),
            Self::Preference(key) => format!("sync_edit_pref_{key}"),
        }
    }
}

/// Keep the mutation time across deferred saves, retries and in-flight acknowledgements.
#[derive(Default)]
pub(super) struct EditClock {
    entries: std::collections::BTreeMap<Document, (u64, i64)>,
    reflecting: bool,
}

impl EditClock {
    pub(super) fn record(&mut self, document: Document, revision: u64) {
        if !self.reflecting {
            self.entries
                .insert(document, (revision, chrono::Utc::now().timestamp_millis()));
        }
    }

    pub(super) fn snapshot(&self) -> Vec<(Document, i64)> {
        self.entries
            .iter()
            .map(|(&doc, &(_, ms))| (doc, ms))
            .collect()
    }

    pub(super) fn acknowledge(&mut self, revision: u64) {
        self.entries.retain(|_, (changed, _)| *changed > revision);
    }
}

#[derive(Clone)]
pub(crate) enum Edit {
    Tags(Vec<i32>),
    Grid(i32),
    Remove {
        id: i32,
        path: PathBuf,
        marker: Option<String>,
    },
}

impl Library {
    /// Apply an existing write without dating it a second time. This also covers
    /// derived changes, e.g. a received grid changes the projected catalog BPM.
    pub(crate) fn reflect_saved<T>(&mut self, apply: impl FnOnce(&mut Self) -> T) -> T {
        let previous = std::mem::replace(&mut self.edit_clock.reflecting, true);
        let result = apply(self);
        self.edit_clock.reflecting = previous;
        result
    }

    pub(crate) fn apply_cloud_grid(
        &mut self,
        id: i32,
        path: &std::path::Path,
        grid: Option<crate::beatgrid::BeatGrid>,
        beats: Option<crate::audio_analyzer::beat_events::DetectedBeats>,
    ) -> Result<(), String> {
        let index = *self.id_indices.get(&id).ok_or("Unknown track")?;
        self.set_grid(path, grid)?;
        self.tracks[index].metadata.remote_beats = beats;
        self.analysis_revision += 1;
        self.cloud_edit = Some((self.revision, Edit::Grid(id)));
        Ok(())
    }

    pub(crate) fn can_add_cloud_tracks(&self, count: usize) -> bool {
        count <= super::MAX_TRACKS - self.len()
            && self
                .last_id
                .checked_add(count as i32)
                .is_some_and(|id| id < i32::MAX)
    }

    pub(crate) fn apply_cloud_track(
        &mut self,
        id: Option<i32>,
        path: PathBuf,
        info: RemoteInfo,
        tags: [String; 3],
        key: Option<String>,
    ) -> Result<(), String> {
        if self.track_id_for_path(&path) != id {
            return Err("The recording changed. Synchronize again.".into());
        }
        let energy = id
            .and_then(|id| self.track_by_id(id))
            .and_then(|track| track.metadata.music_labels.energy())
            .map(u32::from);
        let labels = MusicLabels::from_stored(key.as_deref(), energy)?;
        if id.is_none() {
            self.import_source_track(path.clone(), false, Default::default(), false)?;
        }
        let index = *self.keys.get(&identity(&path)).ok_or("Missing track")?;
        let track = &mut self.tracks[index];
        let track_id = track.id;
        let m = &mut track.metadata;
        [m.title, m.artist, m.album] = tags;
        m.manual_fields |= 7;
        m.music_labels = labels;
        if id.is_none() {
            m.added_ms = info.added_ms;
        }
        if !m.duration_exact && info.duration_ms.is_some() {
            m.duration_ms = info.duration_ms;
        }
        m.remote = Some(Box::new(info));
        self.refresh_track_search(index);
        self.bump_search_revision();
        self.mark_track(index);
        if let Some((revision, Edit::Tags(ids))) = &mut self.cloud_edit {
            *revision = self.revision;
            ids.push(track_id);
        } else {
            self.cloud_edit = Some((self.revision, Edit::Tags(vec![track_id])));
        }
        Ok(())
    }

    /// Remove one catalog identity. The caller requires a clean library and paused decks.
    pub(crate) fn remove_synced_track(
        &mut self,
        id: i32,
        path: PathBuf,
        marker: Option<String>,
    ) -> Result<(), String> {
        if self.has_changes() || self.track_by_id(id).is_none_or(|t| t.path != path) {
            return Err("Library changed. Synchronize again.".into());
        }
        let index = self.id_indices.remove(&id).ok_or("Unknown recording")?;
        self.keys.remove(&identity(&path));
        let removed = self.tracks.swap_remove(index);
        if let Some(key) = removed.effective_key().and_then(|k| k.wheel_index()) {
            self.key_counts[key] -= 1;
        }
        let last = self.tracks.len();
        let chunks = Arc::make_mut(&mut self.search_records);
        let last_chunk = Arc::make_mut(&mut chunks[last / super::SEARCH_RECORD_CHUNK]);
        let moved = last_chunk
            .pop()
            .expect("search records parallel the library");
        if last_chunk.is_empty() {
            chunks.pop();
        }
        if index != last {
            self.id_indices.insert(moved.id, index);
            self.keys.insert(identity(&self.tracks[index].path), index);
            Arc::make_mut(&mut chunks[index / super::SEARCH_RECORD_CHUNK])
                [index % super::SEARCH_RECORD_CHUNK] = moved;
        }
        self.history.remove(&id);
        self.recent_plays.retain(|&(_, tid)| tid != id);
        self.gig_book.rules.retain(|&(_, tid), _| tid != id);
        self.prep_queue.retain(|&tid| tid != id);
        self.mark_prep();
        for entry in &mut self.crates.entries {
            entry.tracks.remove(&id);
            if let Some(bits) = self.scope_bits.get_mut(&entry.id) {
                let words = Arc::make_mut(bits);
                let moved = words
                    .get(last / 64)
                    .is_some_and(|w| w & (1 << (last % 64)) != 0);
                if let Some(word) = words.get_mut(last / 64) {
                    *word &= !(1 << (last % 64));
                }
                if let Some(word) = words.get_mut(index / 64) {
                    *word &= !(1 << (index % 64));
                    if moved && index != last {
                        *word |= 1 << (index % 64);
                    }
                }
            }
        }
        if self.selected == Some(id) {
            self.selected = None;
        }
        if let Some(order) = self.saved_order.as_mut() {
            Arc::make_mut(order).remove(&id);
        }
        self.scope_count_cache.set(None);
        self.search_text_revision += 1;
        self.analysis_revision += 1;
        self.cloud_edit = Some((self.revision, Edit::Remove { id, path, marker }));
        Ok(())
    }
}
