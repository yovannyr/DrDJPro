use super::{
    gigs::GigStatus, Library, SearchRecord, SearchRecordChunks, Track, HISTORY_SCOPE, PREP_SCOPE,
    SEARCH_RECORD_CHUNK,
};
use crate::{
    hot_cues::HotCues,
    set_planner::{PlanningRef, PlanningTrack},
};
use drdjpro_ui_spike::analysis::keys::CamelotKey;
use std::{path::Path, sync::Arc, time::Duration};

const NO_CUE: u64 = u64::MAX;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PlanningData {
    duration_exact: bool,
    pub(super) rating_percent: Option<u8>,
    pub(super) key: Option<CamelotKey>,
    pub(super) bpm: f32,
    entry_bpm: f32,
    exit_bpm: f32,
    entry_ns: u64,
    exit_ns: u64,
}
impl PlanningData {
    pub(super) fn from_track(track: &Track) -> Self {
        let key = track.effective_key();
        let bpm = track.catalog_bpm().unwrap_or(0.0) as f32;
        let (entry, exit) = cue_points(&track.hot_cues);
        let local_bpm = |point: Option<Duration>| {
            point
                .and_then(|at| track.grid.as_ref().map(|g| g.bpm_at_position(at) as f32))
                .unwrap_or(bpm)
        };
        Self {
            duration_exact: track.metadata.duration_exact,
            rating_percent: track.metadata.rating_percent,
            key,
            bpm,
            entry_bpm: local_bpm(entry),
            exit_bpm: local_bpm(exit),
            entry_ns: entry.map_or(NO_CUE, |t| t.as_nanos() as u64),
            exit_ns: exit.map_or(NO_CUE, |t| t.as_nanos() as u64),
        }
    }
}

fn cue_points(cues: &HotCues) -> (Option<Duration>, Option<Duration>) {
    let mut entry = None;
    let mut exit = None;
    let mut earliest = None;
    let mut latest = None;
    for cue in cues.slots().iter().flatten() {
        let t = cue.position();
        let name = cue.name().trim();
        if ["intro", "entry", "in", "einstieg"]
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            entry = Some(entry.map_or(t, |p: Duration| p.min(t)));
        } else if ["outro", "exit", "out", "ausstieg"]
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
        {
            exit = Some(exit.map_or(t, |p: Duration| p.max(t)));
        } else {
            earliest = Some(earliest.map_or(t, |p: Duration| p.min(t)));
            latest = Some(latest.map_or(t, |p: Duration| p.max(t)));
        }
    }
    let entry = entry.or(earliest);
    (entry, exit.or_else(|| latest.filter(|p| entry != Some(*p))))
}

#[derive(Clone)]
pub(crate) struct PlanningCatalog {
    tracks: SearchRecordChunks,
    excluded: Arc<Vec<i32>>,
    members: Option<Arc<Vec<u64>>>,
    smart_query: super::rules::Filter,
}

impl SearchRecord {
    fn planning_ref(&self, avoid: bool, in_scope: bool) -> PlanningRef<'_> {
        let text = &self.search;
        let data = self.planning;
        let tempo = |v: f32| (v.is_finite() && v > 0.).then_some(f64::from(v));
        let cue = |v| (v != NO_CUE).then(|| Duration::from_nanos(v));
        PlanningRef {
            duration_exact: data.duration_exact,
            rating_percent: data.rating_percent,
            moods: &text.moods,
            genre: &text.genre,
            id: self.id,
            name: text.planning_title.as_deref().unwrap_or(if self.has_title {
                &text.title
            } else {
                &text.name
            }),
            path: text
                .native_path
                .as_deref()
                .unwrap_or_else(|| Path::new(&text.path)),
            key: data.key,
            bpm: tempo(data.bpm),
            duration_ms: self.duration,
            energy: self.energy,
            entry_bpm: tempo(data.entry_bpm),
            exit_bpm: tempo(data.exit_bpm),
            entry: cue(data.entry_ns),
            exit: cue(data.exit_ns),
            available: !matches!(self.analysis_status, 1 | 2),
            avoid,
            in_scope,
        }
    }
}
impl PlanningCatalog {
    pub(crate) fn rows(&self) -> impl Iterator<Item = PlanningRef<'_>> + Clone {
        self.tracks
            .iter()
            .flat_map(|chunk| chunk.iter())
            .enumerate()
            .map(|(index, record)| {
                let in_scope = self.members.as_ref().is_none_or(|bits| {
                    bits.get(index / 64)
                        .is_some_and(|w| w & (1u64 << (index % 64)) != 0)
                }) && self.smart_query.matches(record);
                record.planning_ref(self.excluded.binary_search(&record.id).is_ok(), in_scope)
            })
    }
}

impl Library {
    pub(super) fn update_planning_record(&mut self, index: usize) {
        let new = PlanningData::from_track(&self.tracks[index]);
        let chunk = index / SEARCH_RECORD_CHUNK;
        let offset = index % SEARCH_RECORD_CHUNK;
        if self.search_records[chunk][offset].planning != new {
            Arc::make_mut(&mut Arc::make_mut(&mut self.search_records)[chunk])[offset].planning =
                new;
        }
    }
    pub(crate) fn planning_track(&self, id: i32) -> Option<PlanningTrack> {
        let index = *self.id_indices.get(&id)?;
        let excluded = self
            .active_gig()
            .and_then(|gig| self.gig_rule(gig, id))
            .is_some_and(|r| r.status == GigStatus::Avoid);
        Some(
            self.search_records[index / SEARCH_RECORD_CHUNK][index % SEARCH_RECORD_CHUNK]
                .planning_ref(excluded, true)
                .owned(),
        )
    }
    /// Catalog records remain in shared 256-track chunks; snapshot only membership bits and active exclusions.
    pub(crate) fn planning_catalog(&self) -> PlanningCatalog {
        self.planning_catalog_in(self.active_crate, self.active_rule.clone())
    }

    /// Catalog history changes only after confirmed playback. Never-played tracks stay eligible.
    pub(crate) fn recent_for_playlist(&self, days: u16) -> std::collections::BTreeSet<i32> {
        if days == 0 {
            return Default::default();
        }
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let cutoff = now.saturating_sub(u64::from(days) * 86_400_000);
        self.history
            .values()
            .filter(|entry| entry.last_played_ms >= cutoff)
            .map(|entry| entry.track_id)
            .collect()
    }

    pub(crate) fn whole_planning_catalog(&self) -> PlanningCatalog {
        self.planning_catalog_in(0, super::rules::Filter::All)
    }

    pub(crate) fn recommendation_history(&self) -> std::collections::HashMap<i32, (u64, u32)> {
        self.history
            .iter()
            .map(|(&id, h)| (id, (h.last_played_ms, h.play_count)))
            .collect()
    }

    /// Snapshot a saved playlist's source without changing the displayed library scope.
    pub(crate) fn planning_catalog_for_crate(&self, id: i32) -> Option<PlanningCatalog> {
        if id == 0 {
            return Some(self.whole_planning_catalog());
        }
        let entry = self.crates.entries.iter().find(|entry| entry.id == id)?;
        Some(self.planning_catalog_in(
            id,
            super::rules::Filter::saved(entry.smart_query.as_deref()).ok()?,
        ))
    }

    fn planning_catalog_in(
        &self,
        scope: i32,
        smart_query: super::rules::Filter,
    ) -> PlanningCatalog {
        let mut excluded = Vec::new();
        if let Some(gig) = self.active_gig() {
            excluded.extend(
                self.gig_book
                    .rules
                    .range((gig, i32::MIN)..=(gig, i32::MAX))
                    .filter_map(|(&(_, id), rule)| (rule.status == GigStatus::Avoid).then_some(id)),
            );
        }
        let membership = |ids: &mut dyn Iterator<Item = &i32>| {
            let mut bits = vec![0u64; self.tracks.len().div_ceil(64)];
            for id in ids {
                if let Some(&i) = self.id_indices.get(id) {
                    bits[i / 64] |= 1u64 << (i % 64);
                }
            }
            Arc::new(bits)
        };
        let members = match scope {
            PREP_SCOPE => Some(membership(&mut self.prep_queue.iter())),
            HISTORY_SCOPE => Some(membership(&mut self.recent_plays.iter().map(|(_, id)| id))),
            id if id != 0 && smart_query == super::rules::Filter::All => {
                Some(self.scope_bits.get(&id).cloned().unwrap_or_default())
            }
            _ => None,
        };
        PlanningCatalog {
            tracks: Arc::clone(&self.search_records),
            excluded: Arc::new(excluded),
            members,
            smart_query,
        }
    }
}
