//! Session library state. File inspection runs on the control worker, not the UI/audio thread.
pub(crate) mod cloud_tracks;
pub(crate) mod gigs;
use cloud_tracks::Document as CloudDocument;
pub(crate) mod import_review;
mod planning;
pub(crate) mod rules;
mod search_text;
pub(crate) use planning::PlanningCatalog;
pub mod protobuf;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub const MAX_IMPORT: usize = 5000;
const MAX_DIRECTORY_ENTRIES: usize = 100_000;
pub(crate) const MAX_TRACKS: usize = 250_000;
pub const MAX_HISTORY: usize = 5_000;
pub const HISTORY_SCOPE: i32 = -1;
pub const PREP_SCOPE: i32 = -2;
pub const MAX_PREP: usize = 5_000;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    #[serde(skip)]
    pub gigs: gigs::GigBook,
    pub version: u32,
    pub tracks: Vec<SavedTrack>,
    #[serde(skip)]
    pub crates: crate::crates::CrateCatalog,
    #[serde(skip)]
    pub history: Vec<HistoryEntry>,
    #[serde(skip)]
    pub prep_queue: Vec<i32>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub track_id: i32,
    pub last_played_ms: u64,
    pub play_count: u32,
    pub last_deck: u8,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTrack {
    pub id: i32,
    pub path: PathBuf,
    #[serde(skip)]
    pub metadata: crate::track_metadata::TrackMetadata,
    #[serde(skip)]
    pub grid: Option<crate::beatgrid::BeatGrid>,
    #[serde(skip)]
    pub hot_cues: crate::hot_cues::HotCues,
    #[serde(skip)]
    pub saved_loops: crate::saved_loops::SavedLoops,
}
pub struct CatalogDelta {
    pub(crate) edit_times: Vec<(CloudDocument, i64)>,
    pub(crate) cloud_edit: Option<cloud_tracks::Edit>,
    pub gigs: gigs::GigDelta,
    pub prep_queue: Option<Vec<i32>>,
    pub revision: u64,
    pub tracks: Vec<SavedTrack>,
    pub crates: Option<CrateDelta>,
    pub memberships: Vec<(i32, i32, bool)>,
    pub history: Vec<(i32, Option<HistoryEntry>)>,
}
pub type CrateDeltaEntry = (i32, Option<String>, Option<i32>, Option<String>);
pub struct CrateDelta {
    pub last_id: i32,
    pub entries: Vec<CrateDeltaEntry>,
    pub(crate) orders: Vec<(i32, Vec<i32>)>,
}
impl Catalog {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("Unsupported library version {}", self.version));
        }
        if self.tracks.len() > MAX_TRACKS {
            return Err("Library track limit exceeded".into());
        }
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        for track in &self.tracks {
            if track.id <= 0
                || !track.metadata.validate()
                || track.id == i32::MAX
                || !ids.insert(track.id)
                || !track.path.is_absolute()
                || !paths.insert(identity(&track.path))
                || !crate::audio_formats::supported(&track.path)
            {
                return Err("Invalid or duplicate library identity/path".into());
            }
        }
        if self.history.len() > self.tracks.len() {
            return Err("Playback history limit exceeded".into());
        }
        let mut history_ids = HashSet::new();
        validate_prep_queue(&self.prep_queue)?;
        if self.prep_queue.iter().any(|id| !ids.contains(id)) {
            return Err("Prep queue references an unknown track".into());
        }
        for entry in &self.history {
            if !ids.contains(&entry.track_id)
                || entry.last_played_ms > i64::MAX as u64
                || entry.play_count == 0
                || entry.last_deck > 1
                || !history_ids.insert(entry.track_id)
            {
                return Err("Invalid playback history entry".into());
            }
        }
        self.gigs.validate(&ids)?;
        self.crates.validate(&ids)
    }
}
pub(crate) fn validate_prep_queue(ids: &[i32]) -> Result<(), String> {
    let mut seen = HashSet::new();
    if ids.len() > MAX_PREP
        || ids
            .iter()
            .any(|id| *id <= 0 || *id == i32::MAX || !seen.insert(*id))
    {
        return Err("Invalid, duplicate or oversized prep queue".into());
    }
    Ok(())
}
pub struct ImportBatch {
    pub paths: Vec<PathBuf>,
    pub metadata: Vec<(PathBuf, crate::track_metadata::TrackMetadata)>,
    pub rejected: usize,
    pub(crate) review: ImportEvidence,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct ImportEvidence {
    pub findings: Vec<import_review::ImportFinding>,
    pub unavailable: Vec<(PathBuf, String)>,
    pub stamps: Vec<Option<import_review::Stamp>>,
    pub catalog_revision: Option<u64>,
}
#[cfg(test)]
pub fn inspect_paths(paths: Vec<PathBuf>) -> ImportBatch {
    inspect_paths_cancellable(paths, &crate::cancellation::Cancellation::default()).unwrap()
}
pub(crate) fn inspect_paths_cancellable(
    paths: Vec<PathBuf>,
    cancel: &crate::cancellation::Cancellation,
) -> Result<ImportBatch, String> {
    inspect_files(paths, cancel, true)
}

pub(crate) fn inspect_files(
    paths: Vec<PathBuf>,
    cancel: &crate::cancellation::Cancellation,
    importing: bool,
) -> Result<ImportBatch, String> {
    read_files(
        paths,
        cancel,
        if importing {
            Inspection::Import
        } else {
            Inspection::Maintenance
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inspection {
    Import,
    ReviewHeaders,
    Maintenance,
}

pub(crate) fn inspect_review_headers(
    paths: Vec<PathBuf>,
    cancel: &crate::cancellation::Cancellation,
) -> Result<ImportBatch, String> {
    read_files(paths, cancel, Inspection::ReviewHeaders)
}

fn read_files(
    paths: Vec<PathBuf>,
    cancel: &crate::cancellation::Cancellation,
    mode: Inspection,
) -> Result<ImportBatch, String> {
    let importing = mode != Inspection::Maintenance;
    cancel.check()?;
    let mut result = ImportBatch {
        paths: Vec::new(),
        metadata: Vec::new(),
        rejected: paths.len().saturating_sub(MAX_IMPORT),
        review: Default::default(),
    };
    for path in paths.into_iter().take(MAX_IMPORT) {
        cancel.check()?;
        let supported = crate::audio_formats::supported(&path);
        match std::fs::canonicalize(&path) {
            Ok(path) if supported && path.is_file() => {
                // AppleDouble enthält Finder-Metadaten, keine Audioquelle.
                if crate::audio_formats::is_apple_double(&path) {
                    result.rejected += 1;
                    continue;
                }
                let stamp = importing
                    .then(|| import_review::Stamp::at(&path).ok())
                    .flatten();
                let (mut metadata, readable) =
                    crate::track_metadata::probe_cancellable(&path, cancel)?;
                if importing && !readable {
                    result.review.unavailable.push((
                        path.clone(),
                        format!(
                            "No readable audio track: {}",
                            metadata.error.as_deref().unwrap_or("invalid media")
                        ),
                    ));
                }
                if mode == Inspection::Import && readable {
                    analyze_import_metadata(&path, &mut metadata, cancel)?;
                }
                result.metadata.push((path.clone(), metadata));
                result.review.stamps.push(stamp);
                result.paths.push(path);
            }
            _ => {
                result.rejected += 1;
                if supported && !crate::audio_formats::is_apple_double(&path) {
                    result
                        .review
                        .unavailable
                        .push((path, "Cannot open this path as a regular audio file".into()));
                }
            }
        }
    }
    cancel.check()?;
    Ok(result)
}
/// Only A2 or beat analysis opts a readable import into a full decode.
/// Stem preparation is a separate, explicit job.
pub(crate) fn analyze_import_metadata(
    path: &Path,
    metadata: &mut crate::track_metadata::TrackMetadata,
    cancel: &crate::cancellation::Cancellation,
) -> Result<(), String> {
    #[cfg(feature = "ml-import")]
    if crate::import_inference::configured().is_some()
        || std::env::var_os("DRDJ_BEAT_MODELS").is_some()
    {
        match crate::audio_analyzer::AudioAnalyzer::analyze_cancellable(path, cancel) {
            Ok(analysis) if analysis.validate() => metadata.analysis = Some(analysis),
            Err(crate::audio_analyzer::AnalyzerError::Cancelled) => {
                return Err("Operation cancelled".into())
            }
            _ => log::warn!("Optional analysis unavailable for imported track"),
        }
    }
    #[cfg(not(feature = "ml-import"))]
    let _ = (path, metadata, cancel);
    Ok(())
}

pub(crate) fn inspect_directory_cancellable(
    root: &Path,
    cancel: &crate::cancellation::Cancellation,
) -> Result<ImportBatch, String> {
    let root = std::fs::canonicalize(root)
        .map_err(|error| format!("Cannot open library folder {}: {error}", root.display()))?;
    if !root.is_dir() {
        return Err("Select a folder to import".into());
    }

    let mut pending = vec![root.clone()];
    let mut paths = Vec::new();
    let mut rejected = 0_usize;
    let mut visited = 0_usize;
    while let Some(directory) = pending.pop() {
        cancel.check()?;
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if directory == root => {
                return Err(format!(
                    "Cannot read library folder {}: {error}",
                    directory.display()
                ));
            }
            Err(_) => {
                rejected += 1;
                continue;
            }
        };
        let mut children = Vec::new();
        for entry in entries {
            cancel.check()?;
            visited += 1;
            if visited > MAX_DIRECTORY_ENTRIES {
                return Err(format!(
                    "Folder scan exceeds the {MAX_DIRECTORY_ENTRIES}-entry safety limit; choose a smaller folder"
                ));
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    rejected += 1;
                    continue;
                }
            };
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(_) => {
                    rejected += 1;
                    continue;
                }
            };
            let path = entry.path();
            if kind.is_dir() {
                children.push(path);
            } else if kind.is_file() {
                if crate::audio_formats::supported(&path) {
                    paths.push(path);
                    if paths.len() > MAX_IMPORT {
                        return Err(format!(
                            "Folder contains more than {MAX_IMPORT} supported audio files; choose a smaller folder"
                        ));
                    }
                } else {
                    rejected += 1;
                }
            } else {
                rejected += 1;
            }
        }
        children.sort();
        pending.extend(children.into_iter().rev());
    }
    paths.sort();
    let mut result = inspect_paths_cancellable(paths, cancel)?;
    result.rejected += rejected;
    Ok(result)
}

#[derive(Default)]
struct TrackSearch {
    genre_folded: Option<Box<str>>,
    year_text: Box<str>,
    comment_text: Box<str>,
    extra: Box<str>,
    moods: Box<str>,
    genre: Box<str>,
    title: String,
    artist: String,
    album: String,
    name: String,
    path: String,
    // Lower-case search text cannot reopen a case-sensitive or non-Unicode native path.
    native_path: Option<PathBuf>,
    /// Preserve display spelling when it differs from the normalized searchable text.
    planning_title: Option<Box<str>>,
}

// A bounded, lossy trigram index. Collisions and obsolete metadata bits can
// produce extra candidates; matches_query remains the authority for matches.
const SEARCH_BUCKETS: usize = 1024;
const SEARCH_WORDS: usize = MAX_TRACKS.div_ceil(64);

#[derive(Clone)]
struct SearchIndex {
    buckets: Vec<Vec<u64>>,
    disabled: bool,
}

impl Default for SearchIndex {
    fn default() -> Self {
        Self {
            buckets: (0..SEARCH_BUCKETS).map(|_| Vec::new()).collect(),
            disabled: false,
        }
    }
}

impl SearchIndex {
    fn bucket(gram: &[u8]) -> usize {
        let hash = gram.iter().fold(2166136261_u32, |hash, byte| {
            (hash ^ u32::from(*byte)).wrapping_mul(16777619)
        });
        hash as usize % SEARCH_BUCKETS
    }

    fn add(&mut self, index: usize, search: &TrackSearch) {
        if self.disabled {
            return;
        }
        let word = index / 64;
        debug_assert!(word < SEARCH_WORDS);
        for value in search.fields() {
            for gram in value.as_bytes().windows(3) {
                let bucket = &mut self.buckets[Self::bucket(gram)];
                if bucket.len() <= word {
                    let needed = word + 1 - bucket.len();
                    if bucket.try_reserve(needed).is_err() {
                        self.buckets.clear();
                        self.disabled = true;
                        return;
                    }
                    bucket.resize(word + 1, 0);
                }
                bucket[word] |= 1_u64 << (index % 64);
            }
        }
    }

    // Each byte trigram of a matching UTF-8 substring must occur in the
    // field too. Hash collisions are filtered by the exact predicate later.
    fn candidates(&self, query: &str, count: usize) -> Option<Vec<usize>> {
        if self.disabled || query.len() < 3 {
            return None;
        }
        let mut buckets = Vec::with_capacity(3);
        for gram in query.as_bytes().windows(3) {
            let bucket = Self::bucket(gram);
            if !buckets.contains(&bucket) {
                buckets.push(bucket);
            }
            if buckets.len() == 3 {
                break;
            }
        }
        let mut result = Vec::new();
        for word in 0..count.div_ceil(64) {
            let mut bits = u64::MAX;
            for &bucket in &buckets {
                bits &= self.buckets[bucket].get(word).copied().unwrap_or(0);
            }
            while bits != 0 {
                let index = word * 64 + bits.trailing_zeros() as usize;
                if index < count {
                    result.push(index);
                }
                bits &= bits - 1;
            }
        }
        Some(result)
    }
}

impl Track {
    /// Catalog tempo in display priority. A missing analysis estimate (0 BPM)
    /// must not mask a valid tempo from a synchronized track.
    pub(crate) fn catalog_bpm(&self) -> Option<f64> {
        fn valid(bpm: f64) -> Option<f64> {
            (bpm.is_finite() && bpm > 0.0).then_some(bpm)
        }
        self.grid
            .as_ref()
            .and_then(|grid| valid(grid.bpm()))
            .or_else(|| {
                let analysis = self.metadata.analysis.as_ref().filter(|a| !a.is_corrupt)?;
                valid(f64::from(analysis.bpm))
            })
            .or_else(|| valid(self.metadata.remote.as_ref()?.bpm?))
    }

    pub(crate) fn effective_tempo_class(&self) -> Option<&'static str> {
        if self.grid.is_none() && self.metadata.remote.is_none() {
            return self.metadata.analysis.as_ref()?.tempo_class();
        }
        crate::audio_analyzer::TrackAnalysisResult::classify_tempo(self.catalog_bpm()?)
    }

    /// Keep the source estimate independent from a DJ's confirmation.
    pub(crate) fn detected_key(
        &self,
    ) -> Option<(drdjpro_ui_spike::analysis::keys::CamelotKey, Option<u8>)> {
        use drdjpro_ui_spike::analysis::keys::CamelotKey;
        if let Some(analysis) = self.metadata.analysis.as_ref().filter(|a| !a.is_corrupt) {
            if let Some(key) = CamelotKey::parse(&analysis.musical_key) {
                return Some((key, analysis.key_confidence_percent));
            }
        }
        let remote = self.metadata.remote.as_ref()?.detected_key.as_deref()?;
        CamelotKey::parse(remote).map(|key| (key, None))
    }

    pub(crate) fn effective_key(&self) -> Option<drdjpro_ui_spike::analysis::keys::CamelotKey> {
        self.metadata
            .music_labels
            .key()
            .or_else(|| self.detected_key().map(|(key, _)| key))
    }

    /// A confirmed key is authoritative until reset. Never overwrite the measured score.
    pub(crate) fn effective_key_confidence(&self) -> Option<u8> {
        if self.metadata.music_labels.key().is_some() {
            Some(100)
        } else {
            self.detected_key()?.1
        }
    }

    pub(crate) fn estimated_energy(&self) -> Option<u8> {
        self.metadata
            .analysis
            .as_ref()
            .filter(|a| !a.is_corrupt)?
            .estimated_energy
    }

    fn refresh_search(&mut self, history: Option<&HistoryEntry>) {
        let path = self.path.to_string_lossy().to_lowercase();
        let title = self.metadata.title.to_lowercase();
        let name = self.name.to_lowercase();
        let normalized = if title.is_empty() { &name } else { &title };
        let planning_title =
            (normalized != self.display_title()).then(|| self.display_title().into());
        self.search = Arc::new(TrackSearch {
            genre_folded: {
                let folded = self.metadata.genre.to_lowercase();
                (folded != self.metadata.genre).then(|| folded.into_boxed_str())
            },
            year_text: self.metadata.year.as_str().into(),
            comment_text: self.metadata.comments.to_lowercase().into_boxed_str(),
            extra: search_text::metadata(self, history),
            moods: self.metadata.moods.as_str().into(),
            genre: self.metadata.genre.as_str().into(),
            title,
            artist: self.metadata.artist.to_lowercase(),
            album: self.metadata.album.to_lowercase(),
            name,
            planning_title,
            native_path: (self.path.as_os_str() != std::ffi::OsStr::new(&path))
                .then(|| self.path.clone()),
            path,
        });
    }

    fn matches_query(&self, query: &str) -> bool {
        self.search.matches(query)
    }
}

impl TrackSearch {
    /// Hash of the searchable text fields, used to detect text changes without
    /// comparing every field. Collisions only delay index reuse; correctness
    /// still comes from matches_query.
    fn text_key(&self) -> u64 {
        let mut hash = 1469598103934665603_u64;
        for value in self.fields() {
            for byte in value.as_bytes() {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(1099511628211);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(1099511628211);
        }
        hash
    }
}

// Immutable projection used by the background view worker. Text is shared
// with the library and remains valid when a newer metadata revision arrives.
#[derive(Clone)]
struct SearchRecord {
    added_ms: Option<i64>,
    color_rgb: Option<u32>,
    play_count: u32,
    last_played_ms: u64,
    id: i32,
    search: Arc<TrackSearch>,
    has_title: bool,
    format: String,
    duration: Option<u64>,
    bpm: Option<f32>,
    key: Option<(u8, bool)>,
    gain: Option<f32>,
    analysis_status: u8,
    energy: Option<u8>,
    planning: planning::PlanningData,
}

const SEARCH_RECORD_CHUNK: usize = 256;
type SearchRecordChunks = Arc<Vec<Arc<Vec<SearchRecord>>>>;

/// Shares immutable catalog chunks with a worker without copying every path on the UI thread.
#[derive(Clone)]
pub(crate) struct ImportCatalog {
    tracks: SearchRecordChunks,
    pub revision: u64,
}

impl ImportCatalog {
    pub fn references(&self) -> impl Iterator<Item = import_review::ImportReference> + '_ {
        self.tracks
            .iter()
            .flat_map(|chunk| chunk.iter())
            .map(|record| {
                let s = &record.search;
                import_review::ImportReference {
                    path: s
                        .native_path
                        .clone()
                        .unwrap_or_else(|| PathBuf::from(&s.path)),
                    title: s.title.clone(),
                    artist: s.artist.clone(),
                    duration_ms: record.duration,
                }
            })
    }
}

pub(crate) struct SearchProjection {
    scope_summary: OnceLock<(usize, usize, String)>,
    tracks: SearchRecordChunks,
    count: usize,
    members: Option<Arc<Vec<u64>>>,
    history_order: Option<Arc<HashMap<i32, usize>>>,
    index: Arc<OnceLock<SearchIndex>>,
    text_key: u64,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SearchSpec {
    pub generation: u64,
    pub revision: u64,
    pub analysis_revision: u64,
    pub scope: i32,
    pub query: String,
    pub smart_query: rules::Filter,
    pub filters: rules::Filter,
    pub field: i32,
    pub descending: bool,
    pub page_index: usize,
    pub reveal_track: Option<i32>,
}

impl SearchProjection {
    /// The immutable projection belongs to one crate revision. Filtering the table
    /// or moving between pages must keep the whole crate's duration visible.
    pub(crate) fn scope_summary(&self, spec: &SearchSpec) -> &(usize, usize, String) {
        self.scope_summary.get_or_init(|| {
            let mut milliseconds = 0_u128;
            let mut known = 0_usize;
            let mut total = 0_usize;
            let mut missing = 0_usize;
            for (index, track) in self
                .tracks
                .iter()
                .flat_map(|chunk| chunk.iter())
                .enumerate()
            {
                if self.in_scope(index) && spec.smart_query.matches(track) {
                    total += 1;
                    missing += usize::from(track.analysis_status == 2);
                    if let Some(duration) = track.duration.filter(|ms| *ms > 0) {
                        milliseconds += u128::from(duration);
                        known += 1;
                    }
                }
            }
            let seconds = milliseconds / 1000;
            let time = format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            );
            let duration = if spec.scope <= 0 {
                String::new()
            } else if known == 0 && total > 0 {
                "Playlist duration unavailable".into()
            } else if known == total {
                format!("Playlist duration: {time}")
            } else {
                format!("Known duration: {time} ({known}/{total})")
            };
            (total, missing, duration)
        })
    }

    #[cfg(test)]
    pub(crate) fn shares_index_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.index, &other.index)
    }

    pub(crate) fn share_index_from(&mut self, previous: &Self) {
        // The trigram index covers searchable text, which analysis results can
        // change (BPM/key/analyzed date) without bumping search_revision. Share
        // only when the searchable text content is unchanged; availability or
        // ordering changes keep the text identical and allow sharing.
        if self.count == previous.count && self.text_key == previous.text_key {
            self.index = Arc::clone(&previous.index);
        }
    }

    fn in_scope(&self, index: usize) -> bool {
        self.members.as_ref().is_none_or(|bits| {
            bits.get(index / 64)
                .is_some_and(|word| word & (1_u64 << (index % 64)) != 0)
        })
    }

    /// Compute the filtered duration on the search worker, before pagination.
    pub(crate) fn ordered_results(&self, spec: &SearchSpec) -> (Vec<i32>, Option<u64>) {
        if spec.scope <= 0 {
            return (self.search(spec), None);
        }
        let records = self.sorted_records(spec);
        let duration = records.iter().try_fold(0u64, |sum, t| {
            sum.checked_add(t.duration.filter(|&ms| ms > 0)?)
        });
        (records.into_iter().map(|t| t.id).collect(), duration)
    }

    pub(crate) fn search(&self, spec: &SearchSpec) -> Vec<i32> {
        self.sorted_records(spec)
            .into_iter()
            .map(|track| track.id)
            .collect()
    }

    /// Full ordered selection for background processing, including off-screen pages.
    pub(crate) fn cue_sources(
        &self,
        spec: &SearchSpec,
    ) -> impl ExactSizeIterator<Item = (i32, &Path)> {
        self.sorted_records(spec).into_iter().map(|record| {
            let text = &record.search;
            (
                record.id,
                text.native_path
                    .as_deref()
                    .unwrap_or_else(|| Path::new(&text.path)),
            )
        })
    }

    pub(crate) fn playlist_entries(
        &self,
        spec: &SearchSpec,
    ) -> impl ExactSizeIterator<Item = crate::playlist_export::EntryRef<'_>> {
        self.sorted_records(spec).into_iter().map(|record| {
            let text = &record.search;
            crate::playlist_export::EntryRef {
                path: text
                    .native_path
                    .as_deref()
                    .unwrap_or_else(|| Path::new(&text.path)),
                title: text
                    .planning_title
                    .as_deref()
                    .unwrap_or(if record.has_title {
                        &text.title
                    } else {
                        &text.name
                    }),
                duration_ms: record.duration,
            }
        })
    }

    fn sorted_records(&self, spec: &SearchSpec) -> Vec<&SearchRecord> {
        // Build the snapshot index only when the background search needs it.
        // Short queries cannot use trigrams and do not pay for construction.
        let literal = spec.smart_query.indexed_literal();
        let candidate_query = if spec.query.len() >= literal.len() {
            &spec.query
        } else {
            literal
        };
        let candidates = if candidate_query.len() < 3 {
            None
        } else {
            self.index
                .get_or_init(|| {
                    let mut index = SearchIndex::default();
                    for (position, track) in self
                        .tracks
                        .iter()
                        .flat_map(|chunk| chunk.iter())
                        .enumerate()
                    {
                        index.add(position, &track.search);
                    }
                    index
                })
                .candidates(candidate_query, self.count)
        };
        let mut matches: Vec<&SearchRecord> = match candidates {
            Some(indices) => indices
                .into_iter()
                .filter(|&i| self.in_scope(i))
                .map(|i| &self.tracks[i / SEARCH_RECORD_CHUNK][i % SEARCH_RECORD_CHUNK])
                .filter(|t| {
                    t.matches(&spec.query) && spec.smart_query.matches(t) && spec.filters.matches(t)
                })
                .collect(),
            None => self
                .tracks
                .iter()
                .flat_map(|chunk| chunk.iter())
                .enumerate()
                .filter(|(i, _)| self.in_scope(*i))
                .map(|(_, track)| track)
                .filter(|t| {
                    t.matches(&spec.query) && spec.smart_query.matches(t) && spec.filters.matches(t)
                })
                .collect(),
        };
        if let Some(history_order) = self.history_order.as_ref().filter(|_| spec.field == -1) {
            matches.sort_by_key(|track| {
                (
                    history_order.get(&track.id).copied().unwrap_or(usize::MAX),
                    track.id,
                )
            });
        } else {
            matches.sort_by(|a, b| a.compare(b, spec.field, spec.descending));
        }
        matches
    }
}

impl SearchRecord {
    fn compare(&self, other: &Self, field: i32, descending: bool) -> std::cmp::Ordering {
        fn optional<T>(
            a: Option<T>,
            b: Option<T>,
            descending: bool,
            compare: impl FnOnce(T, T) -> std::cmp::Ordering,
        ) -> std::cmp::Ordering {
            match (a, b) {
                (Some(a), Some(b)) => {
                    let order = compare(a, b);
                    if descending {
                        order.reverse()
                    } else {
                        order
                    }
                }
                (None, None) => std::cmp::Ordering::Equal,
                (None, _) => std::cmp::Ordering::Greater,
                (_, None) => std::cmp::Ordering::Less,
            }
        }
        let order = match field {
            21 => optional(self.added_ms, other.added_ms, descending, |a, b| a.cmp(&b)),
            20 => optional(self.color_rgb, other.color_rgb, descending, |a, b| {
                a.cmp(&b)
            }),
            18 => optional(
                (self.play_count > 0).then_some(self.play_count),
                (other.play_count > 0).then_some(other.play_count),
                descending,
                |a, b| a.cmp(&b),
            ),
            19 => optional(
                (self.play_count > 0).then_some(self.last_played_ms),
                (other.play_count > 0).then_some(other.last_played_ms),
                descending,
                |a, b| a.cmp(&b),
            ),
            13 | 15..=17 => {
                let (a, b): (&str, &str) = match field {
                    13 => (
                        self.search.normalized_genre(),
                        other.search.normalized_genre(),
                    ),
                    15 => (&self.search.moods, &other.search.moods),
                    16 => (&self.search.year_text, &other.search.year_text),
                    _ => (&self.search.comment_text, &other.search.comment_text),
                };
                optional(
                    (!a.is_empty()).then_some(a),
                    (!b.is_empty()).then_some(b),
                    descending,
                    |a, b| a.cmp(b),
                )
            }
            14 => optional(
                self.planning.rating_percent,
                other.planning.rating_percent,
                descending,
                |a, b| a.cmp(&b),
            ),
            12 => optional(self.energy, other.energy, descending, |a, b| a.cmp(&b)),
            5 => optional(self.duration, other.duration, descending, |a, b| a.cmp(&b)),
            7 => optional(self.bpm, other.bpm, descending, |a, b| a.total_cmp(&b)),
            8 => optional(self.key.as_ref(), other.key.as_ref(), descending, |a, b| {
                a.cmp(b)
            }),
            9 => optional(self.gain, other.gain, descending, |a, b| a.total_cmp(&b)),
            6 => {
                if descending {
                    other.id.cmp(&self.id)
                } else {
                    self.id.cmp(&other.id)
                }
            }
            10 => {
                let order = self.analysis_status.cmp(&other.analysis_status);
                if descending {
                    order.reverse()
                } else {
                    order
                }
            }
            _ => {
                let order = self.sort_key(field).0.cmp(other.sort_key(field).0);
                if descending {
                    order.reverse()
                } else {
                    order
                }
            }
        };
        order.then_with(|| {
            if descending {
                other.id.cmp(&self.id)
            } else {
                self.id.cmp(&other.id)
            }
        })
    }
    fn matches(&self, query: &str) -> bool {
        self.search.matches(query)
    }
    fn sort_key(&self, field: i32) -> (&str, Option<u64>, i32) {
        let key = match field {
            1 => self.format.as_str(),
            2 => self.search.path.as_str(),
            3 => self.search.artist.as_str(),
            4 => self.search.album.as_str(),
            5 => "",
            _ if self.has_title => self.search.title.as_str(),
            _ => self.search.name.as_str(),
        };
        (key, if field == 5 { self.duration } else { None }, self.id)
    }
}

pub struct Track {
    pub id: i32,
    pub path: PathBuf,
    pub name: String,
    pub format: String,
    pub available: bool,
    pub metadata: crate::track_metadata::TrackMetadata,
    pub grid: Option<crate::beatgrid::BeatGrid>,
    pub hot_cues: crate::hot_cues::HotCues,
    pub saved_loops: crate::saved_loops::SavedLoops,
    search: Arc<TrackSearch>,
}
impl Track {
    fn saved(&self) -> SavedTrack {
        SavedTrack {
            id: self.id,
            path: self.path.clone(),
            metadata: self.metadata.clone(),
            grid: self.grid,
            hot_cues: self.hot_cues.clone(),
            saved_loops: self.saved_loops.clone(),
        }
    }

    pub fn display_title(&self) -> &str {
        if self.metadata.title.is_empty() {
            &self.name
        } else {
            &self.metadata.title
        }
    }
    fn new(id: i32, path: PathBuf, available: bool) -> Self {
        let mut track = Self {
            id,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            format: path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_uppercase(),
            path,
            available,
            metadata: Default::default(),
            grid: None,
            hot_cues: Default::default(),
            saved_loops: Default::default(),
            search: Arc::new(TrackSearch::default()),
        };
        track.refresh_search(None);
        track
    }
}
#[derive(Default)]
pub struct Library {
    /// Jobs may hold the endpoint while waiting, but only this library owns the generation.
    pub(crate) stem_catalog: Option<Arc<dyn drdjpro_ui_spike::prepared_stems::StemCatalog>>,
    pub(crate) stem_generation: Arc<()>,
    edit_clock: cloud_tracks::EditClock,
    cloud_edit: Option<(u64, cloud_tracks::Edit)>,
    key_counts: [usize; 24],
    scope_count_cache: std::cell::Cell<Option<(u64, i32, usize)>>,
    active_rule: rules::Filter,
    filters: rules::Filter,
    gig_book: gigs::GigBook,
    gig_dirty: gigs::GigChanges,
    prep_queue: Vec<i32>,
    prep_members: HashSet<i32>,
    changed_prep: Option<u64>,
    revision: u64,
    search_revision: u64,
    changed_tracks: BTreeMap<usize, u64>,
    changed_crates: BTreeMap<i32, u64>,
    sync_orders: BTreeMap<i32, (u64, Vec<i32>)>,
    changed_memberships: BTreeMap<(i32, i32), (u64, bool)>,
    changed_history: BTreeMap<i32, (u64, Option<HistoryEntry>)>,
    history: HashMap<i32, HistoryEntry>,
    recent_plays: BTreeSet<(u64, i32)>,
    tracks: Vec<Track>,
    search_records: SearchRecordChunks,
    scope_bits: HashMap<i32, Arc<Vec<u64>>>,
    last_id: i32,
    keys: HashMap<PathBuf, usize>,
    id_indices: HashMap<i32, usize>,
    view_cache: std::cell::RefCell<Option<Vec<usize>>>,
    #[cfg(test)]
    search_index: SearchIndex,
    query: String,
    selected: Option<i32>,
    sort_field: i32,
    sort_requested: bool,
    crate_column_sort: bool,
    saved_order: Option<Arc<HashMap<i32, usize>>>,
    analysis_revision: u64,
    search_text_revision: u64,
    descending: bool,
    crates: crate::crates::CrateCatalog,
    active_crate: i32,
    missing_cache: std::cell::Cell<Option<usize>>,
}
pub(crate) fn identity(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}
impl Library {
    /// Effective keys across the whole catalog, including user corrections.
    pub(crate) fn key_distribution(&self) -> ([usize; 24], usize) {
        (self.key_counts, self.tracks.len())
    }

    fn refresh_track_search(&mut self, index: usize) {
        let previous_text = self.tracks[index].search.text_key();
        let track = &mut self.tracks[index];
        track.refresh_search(self.history.get(&track.id));
        // refresh_search always rebuilds the text, so compare the searchable
        // content: only real text changes may invalidate the trigram index.
        // Availability or ordering-only refreshes keep the same text, keeping
        // the index valid and shareable across projections.
        if previous_text != track.search.text_key() {
            self.search_text_revision = self
                .search_text_revision
                .checked_add(1)
                .expect("Search text revision overflow");
        }
        #[cfg(test)]
        self.search_index.add(index, &track.search);
        // The worker always sees new analysis data. Reuse an already displayed
        // page only if this record still belongs to the same scope and result.
        let before = self.search_membership(index);
        self.update_search_record(index);
        self.missing_cache.set(None);
        if matches!(self.sort_field, 7..=10 | 12) || before != self.search_membership(index) {
            self.scope_count_cache.set(None);
            *self.view_cache.get_mut() = None;
        }
    }

    fn search_membership(&self, index: usize) -> (bool, bool) {
        let row = &self.search_records[index / SEARCH_RECORD_CHUNK][index % SEARCH_RECORD_CHUNK];
        let in_rule = self.active_rule.matches(row);
        (
            in_rule,
            in_rule && row.matches(&self.query) && self.filters.matches(row),
        )
    }

    fn update_search_record(&mut self, index: usize) {
        let track = &self.tracks[index];
        let history = self.history.get(&track.id);
        let planning = planning::PlanningData::from_track(track);
        let record = SearchRecord {
            added_ms: track.metadata.added_ms,
            color_rgb: track.metadata.color_rgb,
            play_count: history.map_or(0, |h| h.play_count),
            last_played_ms: history.map_or(0, |h| h.last_played_ms),
            id: track.id,
            planning,
            search: Arc::clone(&track.search),
            has_title: !track.metadata.title.is_empty(),
            format: track.format.clone(),
            duration: track.metadata.duration_ms,
            bpm: (planning.bpm > 0.).then_some(planning.bpm),
            key: planning.key.map(|key| {
                (
                    key.number,
                    key.mode == drdjpro_ui_spike::analysis::keys::KeyMode::Major,
                )
            }),
            gain: track.metadata.analysis.as_ref().map(|a| a.gain),
            energy: track
                .metadata
                .music_labels
                .energy()
                .or_else(|| track.estimated_energy()),
            analysis_status: if !track.available {
                2
            } else {
                track
                    .metadata
                    .analysis
                    .as_ref()
                    .map_or(3, |a| if a.is_corrupt { 1 } else { 0 })
            },
        };
        let chunks = Arc::make_mut(&mut self.search_records);
        let chunk_index = index / SEARCH_RECORD_CHUNK;
        if chunk_index == chunks.len() {
            chunks.push(Arc::new(Vec::new()));
        }
        let chunk = Arc::make_mut(&mut chunks[chunk_index]);
        let offset = index % SEARCH_RECORD_CHUNK;
        let previous = chunk.get(offset).and_then(|row| row.planning.key);
        if previous != record.planning.key {
            if let Some(i) = previous.and_then(|key| key.wheel_index()) {
                self.key_counts[i] -= 1;
            }
            if let Some(i) = record.planning.key.and_then(|key| key.wheel_index()) {
                self.key_counts[i] += 1;
            }
        }
        if offset == chunk.len() {
            chunk.push(record);
        } else {
            chunk[offset] = record;
        }
    }
    fn mark_search_track(&mut self, index: usize) {
        self.update_search_record(index);
        self.bump_search_revision();
    }
    fn bump_search_revision(&mut self) {
        self.search_revision = self
            .search_revision
            .checked_add(1)
            .expect("Search revision overflow");
    }
    fn mark_track(&mut self, index: usize) {
        self.missing_cache.set(None);
        *self.view_cache.get_mut() = None;
        self.mark_track_dirty(index);
    }
    fn mark_track_dirty(&mut self, index: usize) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Library revision overflow");
        self.changed_tracks.insert(index, self.revision);
    }
    fn mark_crate(&mut self, id: i32) {
        self.mark_crate_row(id);
        self.edit_clock
            .record(CloudDocument::Playlist(id), self.revision);
    }

    // The local folder hierarchy is not part of a cloud playlist.
    fn mark_crate_row(&mut self, id: i32) {
        self.missing_cache.set(None);
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Library revision overflow");
        *self.view_cache.get_mut() = None;
        self.changed_crates.insert(id, self.revision);
    }
    fn mark_memberships(
        &mut self,
        crate_id: i32,
        tracks: impl IntoIterator<Item = i32>,
        present: bool,
    ) {
        self.missing_cache.set(None);
        *self.view_cache.get_mut() = None;
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Library revision overflow");
        self.search_revision = self
            .search_revision
            .checked_add(1)
            .expect("Search revision overflow");
        let mut tracks = tracks.into_iter().peekable();
        if tracks.peek().is_some() {
            self.edit_clock
                .record(CloudDocument::Playlist(crate_id), self.revision);
        }
        for track_id in tracks {
            let index = self.id_indices[&track_id];
            let words = Arc::make_mut(self.scope_bits.entry(crate_id).or_default());
            let word = index / 64;
            if present && words.len() <= word {
                words.resize(word + 1, 0);
            }
            if let Some(value) = words.get_mut(word) {
                if present {
                    *value |= 1_u64 << (index % 64);
                } else {
                    *value &= !(1_u64 << (index % 64));
                }
            }
            self.changed_memberships
                .insert((crate_id, track_id), (self.revision, present));
        }
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Monotonic counter that advances only when a track's stored analysis
    /// (including its detected beats) changes. Beat-grid edits, metadata edits
    /// and crate operations bump [`Self::revision`] but leave this untouched, so
    /// consumers that render source-derived beat markers can rebuild exactly
    /// when the analysis changed instead of on every library mutation.
    pub fn analysis_revision(&self) -> u64 {
        self.analysis_revision
    }
    pub fn has_changes(&self) -> bool {
        self.cloud_edit.is_some()
            || self.gig_dirty.has_changes()
            || self.changed_prep.is_some()
            || !self.changed_tracks.is_empty()
            || !self.changed_crates.is_empty()
            || !self.changed_memberships.is_empty()
            || !self.changed_history.is_empty()
    }
    pub fn acknowledge(&mut self, revision: u64) {
        self.edit_clock.acknowledge(revision);
        if self
            .cloud_edit
            .as_ref()
            .is_some_and(|(v, _)| *v <= revision)
        {
            self.cloud_edit = None;
        }
        self.gig_dirty.acknowledge(revision);
        if self.changed_prep.is_some_and(|changed| changed <= revision) {
            self.changed_prep = None;
        }
        self.changed_tracks.retain(|_, changed| *changed > revision);
        self.changed_memberships
            .retain(|_, (changed, _)| *changed > revision);
        self.changed_crates.retain(|_, changed| *changed > revision);
        self.sync_orders
            .retain(|_, (changed, _)| *changed > revision);
        self.changed_history
            .retain(|_, (changed, _)| *changed > revision);
    }
    pub fn changes(&self) -> CatalogDelta {
        CatalogDelta {
            edit_times: self.edit_clock.snapshot(),
            cloud_edit: self.cloud_edit.as_ref().map(|(_, edit)| edit.clone()),
            gigs: self.gig_dirty.delta(&self.gig_book),
            prep_queue: self.changed_prep.map(|_| self.prep_queue.clone()),
            revision: self.revision,
            tracks: self
                .changed_tracks
                .keys()
                .map(|index| self.tracks[*index].saved())
                .collect(),
            crates: (!self.changed_crates.is_empty()).then(|| CrateDelta {
                last_id: self.crates.last_id,
                orders: self
                    .sync_orders
                    .iter()
                    .map(|(&id, (_, order))| (id, order.clone()))
                    .collect(),
                entries: self
                    .changed_crates
                    .keys()
                    .map(|&id| {
                        let entry = self.crates.entries.iter().find(|c| c.id == id);
                        (
                            id,
                            entry.map(|c| c.name.clone()),
                            entry.and_then(|c| c.parent_id),
                            entry.and_then(|c| c.smart_query.clone()),
                        )
                    })
                    .collect(),
            }),
            memberships: self
                .changed_memberships
                .iter()
                .map(|(&(crate_id, track_id), &(_, present))| (crate_id, track_id, present))
                .collect(),
            history: self
                .changed_history
                .iter()
                .map(|(&id, (_, entry))| (id, entry.clone()))
                .collect(),
        }
    }

    fn mark_history(&mut self, id: i32, entry: Option<HistoryEntry>) {
        self.refresh_track_search(self.id_indices[&id]);
        self.bump_search_revision();
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Library revision overflow");
        self.changed_history.insert(id, (self.revision, entry));
    }

    pub fn record_play(
        &mut self,
        track_id: i32,
        played_at_ms: u64,
        deck: u8,
    ) -> Result<bool, String> {
        if played_at_ms > i64::MAX as u64 || deck > 1 {
            return Err("Invalid playback history value".into());
        }
        if !self.id_indices.contains_key(&track_id) {
            return Ok(false);
        }
        let previous = self.history.get(&track_id);
        if let Some(old) = previous {
            self.recent_plays.remove(&(old.last_played_ms, track_id));
        }
        let latest = previous.filter(|old| old.last_played_ms > played_at_ms);
        let entry = HistoryEntry {
            track_id,
            last_played_ms: latest.map_or(played_at_ms, |old| old.last_played_ms),
            play_count: previous.map_or(1, |old| old.play_count.saturating_add(1)),
            last_deck: latest.map_or(deck, |old| old.last_deck),
        };
        Self::index_recent_play(&mut self.recent_plays, &entry);
        self.history.insert(track_id, entry.clone());
        self.mark_history(track_id, Some(entry));
        self.fulfill_gig(track_id, played_at_ms);
        Ok(true)
    }

    fn index_recent_play(recent: &mut BTreeSet<(u64, i32)>, entry: &HistoryEntry) {
        recent.insert((entry.last_played_ms, entry.track_id));
        if recent.len() > MAX_HISTORY {
            recent.pop_first();
        }
    }

    fn in_recent_history(&self, id: i32) -> bool {
        self.history
            .get(&id)
            .is_some_and(|entry| self.recent_plays.contains(&(entry.last_played_ms, id)))
    }

    pub fn record_play_for_path(
        &mut self,
        path: &Path,
        played_at_ms: u64,
        deck: u8,
    ) -> Result<bool, String> {
        let Some(index) = self.keys.get(&identity(path)).copied() else {
            return Ok(false);
        };
        self.record_play(self.tracks[index].id, played_at_ms, deck)
    }

    pub fn saved_loops(&self, path: &Path) -> crate::saved_loops::SavedLoops {
        self.keys
            .get(&identity(path))
            .map(|i| self.tracks[*i].saved_loops.clone())
            .unwrap_or_default()
    }
    pub fn set_saved_loop(
        &mut self,
        path: &Path,
        slot: usize,
        value: Option<crate::saved_loops::SavedLoop>,
    ) -> Result<(), String> {
        let index = self
            .keys
            .get(&identity(path))
            .ok_or("Track is not in the library")?;
        let index = *index;
        let old = self.tracks[index]
            .saved_loops
            .slots()
            .get(slot)
            .and_then(Option::as_ref);
        let name_changed = old.map(|v| v.name()) != value.as_ref().map(|v| v.name());
        self.tracks[index].saved_loops.set(slot, value)?;
        if name_changed {
            self.refresh_track_search(index);
            self.bump_search_revision();
        }
        self.mark_track(index);
        Ok(())
    }

    pub(crate) fn add_selected_phrase_cues(&mut self) -> Result<usize, String> {
        let track = self
            .track_by_id(self.selected_id())
            .ok_or("Select a track first")?;
        let a = track
            .metadata
            .analysis
            .as_ref()
            .filter(|a| !a.is_corrupt)
            .ok_or("Analyze the track first")?;
        let duration = a
            .analyzed_ms
            .map(u64::from)
            .or_else(|| {
                track
                    .metadata
                    .duration_ms
                    .filter(|_| track.metadata.duration_exact)
            })
            .ok_or("Reanalyze the track to measure its duration")?;
        let (bpm, anchor) = if let Some(grid) = track.grid {
            if grid.beats_per_bar() != 4
                || grid.meter_denominator() != 4
                || !grid.meter_changes().is_empty()
                || !grid.tempo_changes().is_empty()
                || !grid.warp_markers().is_empty()
            {
                return Err("Phrase cues require a constant 4/4 grid".into());
            }
            (
                grid.bpm() as f32,
                Some(
                    u32::try_from(grid.anchor().as_millis())
                        .map_err(|_| "Grid anchor is too large")?,
                ),
            )
        } else {
            (a.bpm, a.beat_anchor_ms)
        };
        let proposals = drdjpro_ui_spike::preparation::phrases::detect_with_boundaries(
            &a.waveform_overview,
            duration,
            bpm,
            anchor,
            &a.phrase_boundaries_ms,
        );
        let path = track.path.clone();
        let existing = &track.hot_cues;
        let mut slots = existing
            .slots()
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.is_none().then_some(i));
        let mut additions = Vec::new();
        for (ms, kind) in proposals {
            let position = std::time::Duration::from_millis(ms);
            if existing
                .slots()
                .iter()
                .flatten()
                .any(|c| c.position().abs_diff(position) < std::time::Duration::from_millis(250))
            {
                continue;
            }
            let Some(slot) = slots.next() else { break };
            let label = if kind == drdjpro_ui_spike::preparation::phrases::PhraseType::Custom {
                "Section"
            } else {
                kind.name()
            };
            additions.push((
                slot,
                crate::hot_cues::HotCue::new(position, label.into(), 0x209ac4)?,
            ));
        }
        let count = additions.len();
        for (slot, cue) in additions {
            self.set_hot_cue(&path, slot, Some(cue))?;
        }
        Ok(count)
    }

    pub fn hot_cues(&self, path: &Path) -> crate::hot_cues::HotCues {
        self.keys
            .get(&identity(path))
            .map(|i| self.tracks[*i].hot_cues.clone())
            .unwrap_or_default()
    }
    fn cue_trim_index(
        &self,
        id: i32,
        path: &Path,
        change: &crate::hot_cues::CueTrimChange,
    ) -> Result<usize, String> {
        let index = *self
            .keys
            .get(&identity(path))
            .ok_or("Cue source is no longer in the library")?;
        let track = &self.tracks[index];
        if track.id != id {
            return Err("Cue source changed. Reopen the cue editor.".into());
        }
        change.check(&track.hot_cues, track.grid)?;
        Ok(index)
    }

    /// Check the draft against the in-memory track before submitting its guarded SQL update.
    pub(crate) fn validate_cue_trim(
        &self,
        id: i32,
        path: &Path,
        change: &crate::hot_cues::CueTrimChange,
    ) -> Result<(), String> {
        self.cue_trim_index(id, path, change).map(|_| ())
    }

    /// Reflect the committed position, retaining unrelated pending changes on this track.
    pub(crate) fn apply_committed_cue_trim(
        &mut self,
        id: i32,
        path: &Path,
        change: &crate::hot_cues::CueTrimChange,
    ) -> Result<(), String> {
        let index = self.cue_trim_index(id, path, change)?;
        if change.original.position() != change.position {
            self.tracks[index]
                .hot_cues
                .set(change.slot, Some(change.replacement()))?;
            *self.view_cache.get_mut() = None;
            self.update_planning_record(index);
            self.revision = self
                .revision
                .checked_add(1)
                .expect("Library revision overflow");
        }
        Ok(())
    }

    pub fn set_hot_cue(
        &mut self,
        path: &Path,
        slot: usize,
        cue: Option<crate::hot_cues::HotCue>,
    ) -> Result<(), String> {
        let index = self
            .keys
            .get(&identity(path))
            .ok_or("Track is not in the library")?;
        let index = *index;
        let old = self.tracks[index]
            .hot_cues
            .slots()
            .get(slot)
            .and_then(Option::as_ref);
        let name_changed = old.map(|v| v.name()) != cue.as_ref().map(|v| v.name());
        let changed = old != cue.as_ref();
        self.tracks[index].hot_cues.set(slot, cue)?;
        if name_changed {
            self.refresh_track_search(index);
            self.bump_search_revision();
        } else {
            self.update_planning_record(index);
        }
        self.mark_track(index);
        if changed {
            self.edit_clock
                .record(CloudDocument::Cues(self.tracks[index].id), self.revision);
        }
        Ok(())
    }

    pub fn grid(&self, path: &Path) -> Option<crate::beatgrid::BeatGrid> {
        self.keys
            .get(&identity(path))
            .and_then(|index| self.tracks[*index].grid)
    }
    pub fn set_grid(
        &mut self,
        path: &Path,
        grid: Option<crate::beatgrid::BeatGrid>,
    ) -> Result<(), String> {
        let index = self
            .keys
            .get(&identity(path))
            .ok_or("Track is not in the library")?;
        let index = *index;
        if self.tracks[index]
            .grid
            .is_some_and(|saved| saved.is_locked())
            && self.tracks[index].grid != grid
        {
            return Err("Beatgrid is locked; unlock it in Prepare".into());
        }
        let changed = self.tracks[index].grid != grid;
        let bpm_changed = self.tracks[index].grid.map(|g| g.bpm()) != grid.map(|g| g.bpm());
        self.tracks[index].grid = grid;
        if bpm_changed {
            self.refresh_track_search(index);
            self.bump_search_revision();
        } else {
            self.update_planning_record(index);
        }
        self.mark_track(index);
        let id = self.tracks[index].id;
        if changed {
            self.edit_clock
                .record(CloudDocument::Grid(id), self.revision);
        }
        if bpm_changed {
            self.edit_clock
                .record(CloudDocument::Library(id), self.revision);
        }
        Ok(())
    }
    /// Reflect an explicitly saved change of the grid lock in the catalog.
    pub fn set_grid_locked(&mut self, path: &Path, locked: bool) -> Result<(), String> {
        let index = *self
            .keys
            .get(&identity(path))
            .ok_or("Track is not in the library")?;
        let grid = self.tracks[index]
            .grid
            .ok_or("Save a beatgrid before locking it")?;
        if grid.is_locked() != locked {
            self.tracks[index].grid = Some(grid.with_locked(locked));
            self.mark_track(index);
        }
        Ok(())
    }
    pub fn crates(&self) -> &crate::crates::CrateCatalog {
        &self.crates
    }
    pub fn active_crate(&self) -> i32 {
        self.active_crate
    }
    /// A saved setlist orders the normal search projection, including filtered pages.
    pub(crate) fn use_playlist_order(&mut self) {
        self.crate_column_sort = false;
        *self.view_cache.get_mut() = None;
    }

    pub(crate) fn set_saved_order(&mut self, id: i32, order: Option<&[i32]>) -> bool {
        if id <= 0 || self.active_crate != id {
            return false;
        }
        let ranks = order.map(|items| {
            items
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, i))
                .collect::<HashMap<_, _>>()
        });
        if self.saved_order.as_deref() == ranks.as_ref() {
            return false;
        }
        self.saved_order = ranks.map(Arc::new);
        self.search_revision = self
            .search_revision
            .checked_add(1)
            .expect("Search revision overflow");
        *self.view_cache.get_mut() = None;
        true
    }
    pub fn prep_queue(&self) -> &[i32] {
        &self.prep_queue
    }
    fn mark_prep(&mut self) {
        self.prep_members = self.prep_queue.iter().copied().collect();
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Library revision overflow");
        self.search_revision = self
            .search_revision
            .checked_add(1)
            .expect("Search revision overflow");
        self.changed_prep = Some(self.revision);
        *self.view_cache.get_mut() = None;
        self.missing_cache.set(None);
    }
    /// Append once, preserving the user's curated order (including missing tracks).
    pub fn prep_add(&mut self, id: i32) -> Result<bool, String> {
        if !self.id_indices.contains_key(&id) {
            return Err("Select a library track first".into());
        }
        if self.prep_queue.contains(&id) {
            return Ok(false);
        }
        if self.prep_queue.len() == MAX_PREP {
            return Err("Prep queue limit reached (5000 tracks)".into());
        }
        self.prep_queue.push(id);
        self.mark_prep();
        Ok(true)
    }
    pub fn prep_remove(&mut self, id: i32) -> Result<(), String> {
        let index = self
            .prep_queue
            .iter()
            .position(|entry| *entry == id)
            .ok_or("Track is not in the prep queue")?;
        self.prep_queue.remove(index);
        self.mark_prep();
        Ok(())
    }
    pub fn prep_move(&mut self, id: i32, direction: i32) -> Result<(), String> {
        if direction != -1 && direction != 1 {
            return Err("Prep movement must be -1 or 1".into());
        }
        let index = self
            .prep_queue
            .iter()
            .position(|entry| *entry == id)
            .ok_or("Track is not in the prep queue")?;
        let target = (index as i32 + direction).clamp(0, self.prep_queue.len() as i32 - 1) as usize;
        if target != index {
            self.prep_queue.swap(index, target);
            self.mark_prep();
        }
        Ok(())
    }
    pub fn select_crate(&mut self, id: i32) -> Result<(), String> {
        if id != 0
            && id != HISTORY_SCOPE
            && id != PREP_SCOPE
            && !self.crates.entries.iter().any(|c| c.id == id)
        {
            return Err("Crate no longer exists".into());
        }
        if self.active_crate != id {
            self.active_rule = rules::Filter::saved(
                self.crates
                    .entries
                    .iter()
                    .find(|c| c.id == id)
                    .and_then(|c| c.smart_query.as_deref()),
            )?;
            self.active_crate = id;
            self.saved_order = None;
            self.crate_column_sort = false;
            self.missing_cache.set(None);
            *self.view_cache.get_mut() = None;
        }
        self.set_query(self.query.clone());
        Ok(())
    }
    pub fn create_crate(&mut self, name: &str) -> Result<i32, String> {
        let id = self.crates.create(name)?;
        self.mark_crate(id);
        Ok(id)
    }

    /// Direct SQLite reorder commands do not produce a catalog delta, but must
    /// invalidate any cloud snapshot prepared before the order was committed.
    pub(crate) fn playlist_order_committed(&mut self) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Library revision overflow");
    }

    /// Apply a resolved playlist as one catalog change, preserving its local
    /// identity and hierarchy. Persist order and membership in the same delta.
    pub(crate) fn apply_synced_crate(
        &mut self,
        target: Option<i32>,
        name: &str,
        query: Option<&str>,
        ids: Vec<i32>,
    ) -> Result<(), String> {
        let members: HashSet<_> = ids.iter().copied().collect();
        if members.len() != ids.len()
            || (query.is_some() && !members.is_empty())
            || members.iter().any(|id| !self.id_indices.contains_key(id))
        {
            return Err("Missing or repeated playlist tracks. Sync again.".into());
        }
        let others: usize = self
            .crates
            .entries
            .iter()
            .filter(|entry| Some(entry.id) != target)
            .map(|entry| entry.tracks.len())
            .sum();
        if others + members.len() > crate::crates::MAX_MEMBERSHIPS {
            return Err("Crate membership limit exceeded".into());
        }
        let (id, index, old) = if let Some(id) = target {
            let index = self
                .crates
                .entries
                .iter()
                .position(|entry| entry.id == id)
                .ok_or("The local playlist no longer exists")?;
            // A manual playlist may be replaced by a smart rule. The editor
            // accepts that conversion only after all manual members are gone.
            let old = std::mem::take(&mut self.crates.entries[index].tracks);
            if let Err(error) = self.edit_crate(id, name, query) {
                self.crates.entries[index].tracks = old;
                return Err(error);
            }
            (id, index, old)
        } else {
            let index = self.crates.entries.len();
            let id = match query {
                Some(rule) => self.create_smart_crate(name, rule)?,
                None => self.create_crate(name)?,
            };
            (id, index, HashSet::new())
        };
        if old != members {
            self.mark_memberships(id, old.difference(&members).copied(), false);
            self.mark_memberships(id, members.difference(&old).copied(), true);
        }
        self.crates.entries[index].tracks = members;
        if self.active_crate == id {
            self.use_playlist_order();
            self.set_saved_order(id, query.is_none().then_some(ids.as_slice()));
            self.set_query(self.query.clone());
        }
        self.sync_orders.insert(id, (self.revision, ids));
        Ok(())
    }
    pub fn create_crate_under(
        &mut self,
        parent_id: Option<i32>,
        name: &str,
    ) -> Result<i32, String> {
        let id = self.crates.create_under(parent_id, name)?;
        self.mark_crate(id);
        Ok(id)
    }
    pub fn create_smart_crate(&mut self, name: &str, query: &str) -> Result<i32, String> {
        let id = self.crates.create_smart(name, query)?;
        self.mark_crate(id);
        Ok(id)
    }
    pub fn move_crate(&mut self, id: i32, parent: Option<i32>) -> Result<(), String> {
        self.crates.move_under(id, parent)?;
        self.mark_crate_row(id);
        Ok(())
    }

    fn crate_name_changes(&self, id: i32, name: &str) -> bool {
        self.crates
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .is_some_and(|entry| {
                crate::crates::name_key(&entry.name) != crate::crates::name_key(name)
            })
    }

    fn mark_crate_edit(&mut self, id: i32, renamed: bool) {
        self.mark_crate(id);
        if renamed {
            self.edit_clock
                .record(CloudDocument::PlaylistName(id), self.revision);
        }
    }

    pub fn rename_crate(&mut self, id: i32, name: &str) -> Result<(), String> {
        let renamed = self.crate_name_changes(id, name);
        self.crates.rename(id, name)?;
        self.mark_crate_edit(id, renamed);
        Ok(())
    }
    pub fn edit_crate(
        &mut self,
        id: i32,
        name: &str,
        smart_query: Option<&str>,
    ) -> Result<(), String> {
        let renamed = self.crate_name_changes(id, name);
        self.crates.edit(id, name, smart_query)?;
        if self.active_crate == id {
            let next = rules::Filter::saved(self.active_smart_query())?;
            if self.active_rule != next {
                self.active_rule = next;
                self.search_revision = self
                    .search_revision
                    .checked_add(1)
                    .expect("Search revision overflow");
            }
        }
        self.mark_crate_edit(id, renamed);
        Ok(())
    }
    pub fn delete_crate(&mut self, id: i32) -> Result<(), String> {
        let parent_id = self
            .crates
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or("Crate no longer exists")?
            .parent_id;
        let children: Vec<_> = self
            .crates
            .entries
            .iter()
            .filter(|entry| entry.parent_id == Some(id))
            .map(|entry| entry.id)
            .collect();
        self.crates.delete(id)?;
        self.sync_orders.remove(&id);
        for child_id in children {
            self.mark_crate_row(child_id);
        }
        self.scope_bits.remove(&id);
        self.changed_memberships
            .retain(|(crate_id, _), _| *crate_id != id);
        self.mark_crate(id);
        if self.active_crate == id {
            self.select_crate(parent_id.unwrap_or(0))?;
        }
        Ok(())
    }
    pub fn add_selected_to_crate(&mut self, id: i32) -> Result<bool, String> {
        let track = self.selected.ok_or("Select a track first")?;
        let changed = self.crates.add(id, track)?;
        if changed {
            self.mark_memberships(id, [track], true);
        }
        Ok(changed)
    }
    pub fn add_paths_to_crate(&mut self, id: i32, paths: &[PathBuf]) -> Result<usize, String> {
        if id == 0 {
            return Ok(0);
        }
        let tracks: HashSet<_> = paths
            .iter()
            .filter_map(|p| self.keys.get(&identity(p)).map(|i| self.tracks[*i].id))
            .collect();
        let entry = self
            .crates
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or("Crate no longer exists")?;
        let added: Vec<_> = tracks.difference(&entry.tracks).copied().collect();
        let changed = self.crates.add_many(id, &tracks)?;
        if changed > 0 {
            self.mark_memberships(id, added, true);
        }
        Ok(changed)
    }
    pub fn remove_selected_from_crate(&mut self) -> Result<bool, String> {
        let track = self.selected.ok_or("Select a track first")?;
        let removed = self.crates.remove(self.active_crate, track)?;
        if removed {
            self.mark_memberships(self.active_crate, [track], false);
        }
        self.set_query(self.query.clone());
        Ok(removed)
    }

    pub(crate) fn edit_crate_memberships(
        &mut self,
        crate_id: i32,
        ids: &HashSet<i32>,
        add: bool,
    ) -> Result<usize, String> {
        if ids.iter().any(|id| !self.id_indices.contains_key(id)) {
            return Err("A marked track left the library.".into());
        }
        let entry = self
            .crates
            .entries
            .iter_mut()
            .find(|c| c.id == crate_id)
            .ok_or("Crate no longer exists")?;
        if entry.smart_query.is_some() {
            return Err("Smart crates use a saved query, not manual memberships".into());
        }
        let changed: Vec<_> = if add {
            let added = ids.difference(&entry.tracks).copied().collect();
            self.crates.add_many(crate_id, ids)?;
            added
        } else {
            ids.iter()
                .copied()
                .filter(|id| entry.tracks.remove(id))
                .collect()
        };
        let count = changed.len();
        if count > 0 {
            self.mark_memberships(crate_id, changed, add);
            if !add {
                self.set_query(self.query.clone());
            }
        }
        Ok(count)
    }
    /// Update user-owned musical labels without changing the source or analysis.
    pub fn set_music_labels(
        &mut self,
        id: i32,
        labels: crate::track_metadata::MusicLabels,
    ) -> Result<bool, String> {
        let index = *self
            .id_indices
            .get(&id)
            .ok_or("Select a library track first")?;
        if self.tracks[index].metadata.music_labels == labels {
            return Ok(false);
        }
        let key_changed = self.tracks[index].metadata.music_labels.key() != labels.key();
        let energy_changed = self.tracks[index].metadata.music_labels.energy() != labels.energy();
        self.tracks[index].metadata.music_labels = labels;
        self.refresh_track_search(index);
        if energy_changed {
            self.analysis_revision += 1;
        }
        // A confirmed key can change a filter, smart membership or sort order
        // even when neither the analysis nor the energy changed.
        self.bump_search_revision();
        self.mark_track(index);
        if key_changed {
            self.edit_clock
                .record(CloudDocument::Library(id), self.revision);
        }
        Ok(true)
    }
    /// Apply a committed field edit without overwriting a concurrent analysis, cue or tag refresh.
    pub(crate) fn apply_prepare_tags(
        &mut self,
        id: i32,
        path: &Path,
        expected: &crate::track_metadata::EditableTags,
        edited: &crate::track_metadata::EditableTags,
    ) -> Result<(), String> {
        let index = *self.id_indices.get(&id).ok_or("Track no longer exists")?;
        let track = &mut self.tracks[index];
        if track.path != path {
            return Err("Track changed. Reopen its metadata editor.".into());
        }
        let mask = edited.changed_fields(expected)?;
        if mask == 0 {
            return Ok(());
        }
        track
            .metadata
            .apply_fields(edited.values(), (mask & 127) as u8);
        if mask & 256 != 0 {
            track.metadata.rating_percent = edited.rating_percent;
            track.metadata.rating_manual = true;
        }
        if mask & 128 != 0 {
            track.metadata.color_rgb = edited.color_rgb;
        }
        self.refresh_track_search(index);
        self.bump_search_revision();
        self.mark_track(index);
        Ok(())
    }

    /// Fill values omitted by older iTunes imports while retaining ownership of DJ-edited fields.
    pub(crate) fn fill_imported_playlist_details(
        &mut self,
        path: &Path,
        genre: &str,
        rating: Option<u8>,
    ) -> bool {
        let Some(&index) = self.keys.get(&identity(path)) else {
            return false;
        };
        let metadata = &mut self.tracks[index].metadata;
        if !metadata.prefer_imported_tags {
            return false;
        }
        let genre = if metadata.manual_fields & 8 == 0 && metadata.genre.is_empty() {
            crate::track_metadata::text(genre)
        } else {
            String::new()
        };
        let fill_rating = !metadata.rating_manual
            && metadata.rating_percent.is_none()
            && rating.is_some_and(|r| r <= 100);
        if genre.is_empty() && !fill_rating {
            return false;
        }
        let genre_changed = !genre.is_empty();
        if genre_changed {
            metadata.genre = genre;
        }
        if fill_rating {
            metadata.rating_percent = rating;
        }
        self.refresh_track_search(index);
        self.bump_search_revision();
        self.mark_track(index);
        true
    }

    pub fn set_metadata(
        &mut self,
        path: &Path,
        mut metadata: crate::track_metadata::TrackMetadata,
    ) {
        if let Some(index) = self.keys.get(&identity(path)) {
            let index = *index;
            metadata.music_labels = self.tracks[index].metadata.music_labels;
            metadata.retain_imported_tags(&self.tracks[index].metadata);
            if metadata.analysis.is_none() {
                metadata.analysis = self.tracks[index].metadata.analysis.clone();
            }
            if self.tracks[index].metadata != metadata {
                let old = &self.tracks[index].metadata;
                let tags_changed = old.title != metadata.title
                    || old.artist != metadata.artist
                    || old.album != metadata.album
                    || old.duration_ms != metadata.duration_ms;
                self.tracks[index].metadata = metadata;
                self.refresh_track_search(index);
                self.bump_search_revision();
                self.mark_track(index);
                if tags_changed {
                    self.edit_clock
                        .record(CloudDocument::Library(self.tracks[index].id), self.revision);
                }
            }
        }
    }
    pub(crate) fn set_analysis(
        &mut self,
        track_id: i32,
        path: &Path,
        analysis: crate::audio_analyzer::TrackAnalysisResult,
    ) -> Result<bool, String> {
        let index = *self
            .id_indices
            .get(&track_id)
            .ok_or("Analysis track no longer exists")?;
        if self.tracks[index].path != path
            || analysis.file_path != path.to_string_lossy()
            || !analysis.validate()
        {
            return Err("Analysis track location changed or result is invalid".into());
        }
        if self.tracks[index].metadata.analysis.as_ref() == Some(&analysis)
            && self.tracks[index].metadata.remote_beats.is_none()
        {
            return Ok(false);
        }
        let track = &self.tracks[index];
        let old = track.metadata.analysis.as_ref();
        let beats_changed = track.metadata.remote_beats.is_some()
            || old.and_then(|a| a.detected_beats.as_ref()) != analysis.detected_beats.as_ref();
        let tags_changed = old.is_none_or(|a| {
            a.is_corrupt != analysis.is_corrupt
                || a.musical_key != analysis.musical_key
                || (track.grid.is_none() && a.bpm != analysis.bpm)
        });
        self.tracks[index].metadata.remote_beats = None;
        self.tracks[index].metadata.analysis = Some(analysis);
        self.refresh_track_search(index);
        self.analysis_revision += 1;
        self.mark_track_dirty(index);
        if beats_changed {
            self.edit_clock
                .record(CloudDocument::Grid(track_id), self.revision);
        }
        if tags_changed {
            self.edit_clock
                .record(CloudDocument::Library(track_id), self.revision);
        }
        Ok(true)
    }
    pub fn relocate_track(
        &mut self,
        track_id: i32,
        path: PathBuf,
        mut metadata: crate::track_metadata::TrackMetadata,
    ) -> Result<bool, String> {
        if !path.is_absolute()
            || !path.is_file()
            || !crate::audio_formats::supported(&path)
            || !metadata.validate()
        {
            return Err("Invalid replacement audio file".into());
        }
        let index = *self
            .id_indices
            .get(&track_id)
            .ok_or("Track is not in the library")?;
        let new_key = identity(&path);
        if self
            .keys
            .get(&new_key)
            .is_some_and(|existing| *existing != index)
        {
            return Err("Replacement file already belongs to another library track".into());
        }
        let track = &self.tracks[index];
        metadata.music_labels = track.metadata.music_labels;
        metadata.added_ms = track.metadata.added_ms;
        metadata.remote.clone_from(&track.metadata.remote);
        metadata
            .remote_beats
            .clone_from(&track.metadata.remote_beats);
        metadata.retain_manual_fields(&track.metadata);
        metadata.rating_percent = track.metadata.rating_percent;
        if track.path == path && track.available && track.metadata == metadata {
            return Ok(false);
        }
        let old_key = identity(&track.path);
        self.keys.remove(&old_key);
        self.keys.insert(new_key, index);
        let track = &mut self.tracks[index];
        track.name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        track.format = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase();
        track.path = path;
        track.available = true;
        track.metadata = metadata;
        self.refresh_track_search(index);
        self.bump_search_revision();
        self.mark_track(index);
        self.edit_clock
            .record(CloudDocument::Library(track_id), self.revision);
        Ok(true)
    }
    /// Called by the storage worker: availability checks never run in the UI tick.
    pub fn restore(catalog: Catalog) -> Result<Self, String> {
        catalog.validate()?;
        let mut recent_plays = BTreeSet::new();
        for entry in &catalog.history {
            Self::index_recent_play(&mut recent_plays, entry);
        }
        let mut library = Self {
            recent_plays,
            history: catalog
                .history
                .into_iter()
                .map(|entry| (entry.track_id, entry))
                .collect(),
            gig_book: catalog.gigs,
            prep_members: catalog.prep_queue.iter().copied().collect(),
            prep_queue: catalog.prep_queue,
            crates: catalog.crates,
            ..Default::default()
        };
        for saved in catalog.tracks {
            let available = saved.path.is_file();
            library
                .keys
                .insert(identity(&saved.path), library.tracks.len());
            let enriched = available && saved.metadata.needs_refresh(&saved.path);
            let metadata = if enriched {
                let mut metadata = crate::track_metadata::read(&saved.path);
                metadata.music_labels = saved.metadata.music_labels;
                metadata.retain_imported_tags(&saved.metadata);
                metadata.analysis = saved.metadata.analysis;
                metadata
            } else {
                saved.metadata
            };
            let mut track = Track::new(saved.id, saved.path, available);
            let changed = enriched && metadata.scanned;
            track.metadata = metadata;
            track.grid = saved.grid;
            track.hot_cues = saved.hot_cues;
            track.saved_loops = saved.saved_loops;
            track.refresh_search(library.history.get(&track.id));
            library.id_indices.insert(track.id, library.tracks.len());
            library.tracks.push(track);
            #[cfg(test)]
            let index = library.tracks.len() - 1;
            #[cfg(test)]
            library
                .search_index
                .add(index, &library.tracks[index].search);
            library.mark_search_track(library.tracks.len() - 1);
            if changed {
                library.mark_track(library.tracks.len() - 1);
            }
            library.last_id = library.last_id.max(saved.id);
        }
        for entry in &library.crates.entries {
            let mut words = Vec::new();
            for track_id in &entry.tracks {
                let index = library.id_indices[track_id];
                let word = index / 64;
                if words.len() <= word {
                    words.resize(word + 1, 0);
                }
                words[word] |= 1_u64 << (index % 64);
            }
            library.scope_bits.insert(entry.id, Arc::new(words));
        }
        Ok(library)
    }
    pub fn catalog(&self) -> Catalog {
        let mut history: Vec<_> = self.history.values().cloned().collect();
        history.sort_by_key(|entry| (std::cmp::Reverse(entry.last_played_ms), entry.track_id));
        Catalog {
            gigs: self.gig_book.clone(),
            prep_queue: self.prep_queue.clone(),
            version: 1,
            crates: self.crates.clone(),
            tracks: self.tracks.iter().map(Track::saved).collect(),
            history,
        }
    }
    pub fn missing_count(&self) -> usize {
        if let Some(count) = self.missing_cache.get() {
            return count;
        }
        let result = self
            .tracks
            .iter()
            .filter(|track| !track.available && self.in_active_scope(track))
            .count();
        self.missing_cache.set(Some(result));
        result
    }
    fn scope_members(&self) -> Option<&HashSet<i32>> {
        self.crates
            .entries
            .iter()
            .find(|c| c.id == self.active_crate)
            .map(|c| &c.tracks)
    }
    pub fn scope_len(&self) -> usize {
        if let Some((revision, scope, count)) = self.scope_count_cache.get() {
            if self.revision == revision && self.active_crate == scope {
                return count;
            }
        }
        if self.active_crate == PREP_SCOPE {
            self.prep_queue.len()
        } else if self.active_crate == HISTORY_SCOPE {
            self.recent_plays.len()
        } else if self.active_crate == 0 {
            self.len()
        } else if self.active_rule != rules::Filter::All {
            self.search_records
                .iter()
                .flat_map(|chunk| chunk.iter())
                .filter(|record| self.active_rule.matches(record))
                .count()
        } else {
            self.scope_members().map_or(0, HashSet::len)
        }
    }
    fn in_active_scope(&self, track: &Track) -> bool {
        if self.active_crate == PREP_SCOPE {
            self.prep_members.contains(&track.id)
        } else if self.active_crate == HISTORY_SCOPE {
            self.in_recent_history(track.id)
        } else if self.active_crate == 0 {
            true
        } else if self.active_rule != rules::Filter::All {
            self.active_rule.matches(self.record_for(track))
        } else {
            self.scope_members()
                .is_some_and(|members| members.contains(&track.id))
        }
    }
    /// Paths must already be inspected/canonicalized by the worker.
    pub fn insert(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> usize {
        let before = self.tracks.len();
        let added_ms = chrono::Utc::now().timestamp_millis();
        for path in paths {
            if let Some(&index) = self.keys.get(&identity(&path)) {
                if !self.tracks[index].available {
                    self.tracks[index].available = true;
                    self.update_search_record(index);
                    self.analysis_revision += 1;
                    self.scope_count_cache.set(None);
                    *self.view_cache.get_mut() = None;
                }
                self.missing_cache.set(None);
                continue;
            }
            if self.tracks.len() == MAX_TRACKS {
                continue;
            }
            let Some(id) = self.last_id.checked_add(1).filter(|id| *id < i32::MAX) else {
                break;
            };
            self.last_id = id;
            self.keys.insert(identity(&path), self.tracks.len());
            self.id_indices.insert(id, self.tracks.len());
            let mut track = Track::new(id, path, true);
            track.metadata.added_ms = Some(added_ms);
            track.refresh_search(None);
            self.tracks.push(track);
            let index = self.tracks.len() - 1;
            self.mark_search_track(index);
            #[cfg(test)]
            self.search_index.add(index, &self.tracks[index].search);
            self.mark_track(index);
            self.edit_clock
                .record(CloudDocument::Library(id), self.revision);
        }
        self.tracks.len() - before
    }
    pub fn len(&self) -> usize {
        self.tracks.len()
    }
    /// Import already-inspected source records without file access on the UI.
    /// An unchanged source leaves existing local metadata/analysis intact.
    pub(crate) fn import_source_track(
        &mut self,
        path: PathBuf,
        available: bool,
        metadata: crate::track_metadata::TrackMetadata,
        overwrite: bool,
    ) -> Result<bool, String> {
        if !path.is_absolute()
            || path.to_str().is_none()
            || !crate::audio_formats::supported(&path)
            || !metadata.validate()
        {
            return Err("Invalid imported local track".into());
        }
        let exists = self.keys.contains_key(&identity(&path));
        if !exists && self.len() >= MAX_TRACKS {
            return Err("Shared library limit250000 reached".into());
        }
        let before = self.revision;
        if !exists {
            self.insert([path.clone()]);
        }
        let index = *self
            .keys
            .get(&identity(&path))
            .ok_or("Cannot assign imported track identity")?;
        if self.tracks[index].available != available {
            self.tracks[index].available = available;
            self.mark_search_track(index);
            self.analysis_revision += 1;
            self.mark_track(index);
        }
        if !exists || overwrite {
            self.set_metadata(&path, metadata);
        }
        Ok(self.revision != before)
    }
    pub(crate) fn analysis_targets(&self, include_analyzed: bool) -> VecDeque<(i32, PathBuf)> {
        self.tracks
            .iter()
            .filter(|track| track.available && (include_analyzed || Self::needs_analysis(track)))
            .map(|track| (track.id, track.path.clone()))
            .collect()
    }
    pub(crate) fn has_available_tracks(&self) -> bool {
        self.tracks.iter().any(|t| t.available)
    }
    pub(crate) fn has_analysis_targets(&self) -> bool {
        self.tracks.iter().any(Self::needs_analysis)
    }
    fn needs_analysis(track: &Track) -> bool {
        track.available
            && track
                .metadata
                .analysis
                .as_ref()
                .is_none_or(|analysis| analysis.is_corrupt || analysis.estimated_energy.is_none())
    }
    pub fn set_query(&mut self, query: String) {
        let normalized = query.trim().to_lowercase();
        let prior_cache = self.view_cache.get_mut().take();
        let extends = self.tracks.len() < 50_000 && normalized.starts_with(&self.query);
        if self.query != normalized {
            self.query = normalized;
            if extends {
                if let Some(indices) = prior_cache {
                    let members = self.scope_members();
                    let filtered: Vec<usize> = indices
                        .into_iter()
                        .filter(|&i| self.matches_visible(&self.tracks[i], members))
                        .collect();
                    *self.view_cache.get_mut() = Some(filtered);
                }
            } else {
                *self.view_cache.get_mut() = None;
            }
        } else if let Some(indices) = prior_cache {
            *self.view_cache.get_mut() = Some(indices);
        }
        if self.selected.is_some_and(|id| !self.is_visible_id(id)) {
            self.selected = None;
        }
    }
    pub(crate) fn set_query_background(&mut self, query: String) {
        let normalized = query.trim().to_lowercase();
        if self.query != normalized {
            self.query = normalized;
            *self.view_cache.get_mut() = None;
        }
        if self.selected.is_some_and(|id| !self.is_visible_id(id)) {
            self.selected = None;
        }
    }
    pub(crate) fn table_sort(&self) -> (i32, bool) {
        (self.sort_field, self.descending)
    }

    pub(crate) fn restore_table_sort(&mut self, sort: (i32, bool)) {
        (self.sort_field, self.descending) = sort;
        // History and ordered crates open in their own sequence.
        self.sort_requested = false;
        self.crate_column_sort = false;
        *self.view_cache.get_mut() = None;
    }

    pub fn sort(&mut self, field: i32) {
        self.sort_requested = true;
        self.crate_column_sort = self.active_crate > 0;
        *self.view_cache.get_mut() = None;
        let field = if (12..crate::table_columns::COLUMN_COUNT as i32).contains(&field) {
            field
        } else {
            field.clamp(0, 10)
        };
        if field == self.sort_field {
            self.descending = !self.descending;
        } else {
            self.sort_field = field;
            self.descending = false;
        }
    }
    pub(crate) fn search_spec(&self, generation: u64) -> SearchSpec {
        SearchSpec {
            generation,
            // Ordering and snapshot freshness are independent under title sort.
            analysis_revision: self.analysis_revision,
            revision: self.search_revision
                + if matches!(self.sort_field, 7..=10 | 12) {
                    self.analysis_revision
                } else {
                    0
                },
            scope: self.active_crate,
            query: self.query.clone(),
            smart_query: self.active_rule.clone(),
            filters: self.filters.clone(),
            field: if self.active_crate == PREP_SCOPE
                || (self.saved_order.is_some() && !self.crate_column_sort)
                || (self.active_crate == HISTORY_SCOPE && !self.sort_requested)
            {
                -1
            } else {
                self.sort_field
            },
            descending: self.descending,
            page_index: 0,
            reveal_track: None,
        }
    }

    pub(crate) fn import_catalog(&self) -> ImportCatalog {
        ImportCatalog {
            tracks: Arc::clone(&self.search_records),
            revision: self.search_revision,
        }
    }

    pub(crate) fn search_projection(&self) -> SearchProjection {
        let (members, history_order) = if self.active_crate == PREP_SCOPE {
            let mut words = Vec::new();
            let mut order = HashMap::with_capacity(self.prep_queue.len());
            for (rank, id) in self.prep_queue.iter().enumerate() {
                order.insert(*id, rank);
                let index = self.id_indices[id];
                if words.len() <= index / 64 {
                    words.resize(index / 64 + 1, 0);
                }
                words[index / 64] |= 1_u64 << (index % 64);
            }
            (Some(Arc::new(words)), Some(Arc::new(order)))
        } else if self.active_crate == HISTORY_SCOPE {
            let mut words = Vec::new();
            let mut order = HashMap::with_capacity(self.recent_plays.len());
            let mut history: Vec<_> = self
                .recent_plays
                .iter()
                .map(|(_, id)| &self.history[id])
                .collect();
            history.sort_by_key(|entry| (std::cmp::Reverse(entry.last_played_ms), entry.track_id));
            for (rank, entry) in history.into_iter().enumerate() {
                order.insert(entry.track_id, rank);
                if let Some(index) = self.id_indices.get(&entry.track_id) {
                    let word = index / 64;
                    if words.len() <= word {
                        words.resize(word + 1, 0);
                    }
                    words[word] |= 1_u64 << (index % 64);
                }
            }
            (Some(Arc::new(words)), Some(Arc::new(order)))
        } else {
            (
                (self.active_crate != 0 && self.active_smart_query().is_none()).then(|| {
                    self.scope_bits
                        .get(&self.active_crate)
                        .cloned()
                        .unwrap_or_default()
                }),
                self.saved_order.clone(),
            )
        };
        SearchProjection {
            scope_summary: OnceLock::new(),
            text_key: self.search_text_revision,
            tracks: Arc::clone(&self.search_records),
            count: self.tracks.len(),
            members,
            history_order,
            index: Arc::new(OnceLock::new()),
        }
    }

    pub(crate) fn install_search_result(&mut self, ids: &[i32]) {
        *self.view_cache.get_mut() = Some(ids.iter().map(|id| self.id_indices[id]).collect());
    }

    pub(crate) fn install_scope_counts(&self, total: usize, missing: usize) {
        self.scope_count_cache
            .set(Some((self.revision, self.active_crate, total)));
        self.missing_cache.set(Some(missing));
    }

    pub(crate) fn track_history(&self, id: i32) -> Option<&HistoryEntry> {
        self.history.get(&id)
    }

    pub fn track_by_id(&self, id: i32) -> Option<&Track> {
        self.id_indices
            .get(&id)
            .and_then(|index| self.tracks.get(*index))
    }
    pub(crate) fn track_id_for_path(&self, path: &Path) -> Option<i32> {
        self.keys
            .get(&identity(path))
            .map(|index| self.tracks[*index].id)
    }
    pub(crate) fn cached_visible_ids(&self) -> Option<Vec<i32>> {
        self.view_cache
            .borrow()
            .as_ref()
            .map(|indices| indices.iter().map(|&i| self.tracks[i].id).collect())
    }
    #[cfg(test)]
    pub fn visible(&self) -> Vec<&Track> {
        let missing = self.view_cache.borrow().is_none();
        if missing {
            let id_indices = self
                .build_visible()
                .iter()
                .map(|track| self.id_indices[&track.id])
                .collect();
            *self.view_cache.borrow_mut() = Some(id_indices);
        }
        self.view_cache
            .borrow()
            .as_ref()
            .unwrap()
            .iter()
            .map(|&i| &self.tracks[i])
            .collect()
    }
    #[cfg(test)]
    pub(crate) fn reference_visible_ids(&self) -> Vec<i32> {
        self.build_visible().iter().map(|track| track.id).collect()
    }

    #[cfg(test)]
    fn build_visible(&self) -> Vec<&Track> {
        let members = self.scope_members();
        let candidates = self.search_index.candidates(&self.query, self.tracks.len());
        let mut tracks: Vec<&Track> = match candidates {
            Some(indices) => indices
                .into_iter()
                .map(|i| &self.tracks[i])
                .filter(|track| self.matches_visible(track, members))
                .collect(),
            None => self
                .tracks
                .iter()
                .filter(|track| self.matches_visible(track, members))
                .collect(),
        };

        if self.active_crate == PREP_SCOPE {
            let ranks: HashMap<_, _> = self
                .prep_queue
                .iter()
                .enumerate()
                .map(|(rank, id)| (*id, rank))
                .collect();
            tracks.sort_by_key(|track| ranks[&track.id]);
        } else if self.active_crate == HISTORY_SCOPE && !self.sort_requested {
            tracks.sort_by_key(|track| std::cmp::Reverse(self.history[&track.id].last_played_ms));
        } else {
            tracks.sort_by(|a, b| {
                let a_index = self.id_indices[&a.id];
                let b_index = self.id_indices[&b.id];
                self.search_records[a_index / SEARCH_RECORD_CHUNK][a_index % SEARCH_RECORD_CHUNK]
                    .compare(
                        &self.search_records[b_index / SEARCH_RECORD_CHUNK]
                            [b_index % SEARCH_RECORD_CHUNK],
                        self.sort_field,
                        self.descending,
                    )
            });
        }

        tracks
    }
    fn matches_visible(&self, track: &Track, members: Option<&HashSet<i32>>) -> bool {
        (self.active_crate == 0
            || (self.active_crate == PREP_SCOPE && self.prep_members.contains(&track.id))
            || (self.active_crate == HISTORY_SCOPE && self.in_recent_history(track.id))
            || (self.active_rule != rules::Filter::All
                && self.active_rule.matches(self.record_for(track)))
            || members.is_some_and(|set| set.contains(&track.id)))
            && (self.query.is_empty() || track.matches_query(&self.query))
            && (self.filters == rules::Filter::All || self.filters.matches(self.record_for(track)))
    }

    fn record_for(&self, track: &Track) -> &SearchRecord {
        let i = self.id_indices[&track.id];
        &self.search_records[i / SEARCH_RECORD_CHUNK][i % SEARCH_RECORD_CHUNK]
    }

    pub(crate) fn filter_expression(&self) -> &str {
        self.filters.expression()
    }

    pub(crate) fn set_filters(&mut self, value: &str) -> Result<(), String> {
        self.filters = if value.trim().is_empty() {
            rules::Filter::All
        } else {
            rules::Filter::parse(value, false)?
        };
        *self.view_cache.get_mut() = None;
        if self.selected.is_some_and(|id| !self.is_visible_id(id)) {
            self.selected = None;
        }
        Ok(())
    }

    fn active_smart_query(&self) -> Option<&str> {
        self.crates
            .entries
            .iter()
            .find(|entry| entry.id == self.active_crate)
            .and_then(|entry| entry.smart_query.as_deref())
    }

    fn is_visible_id(&self, id: i32) -> bool {
        self.track_by_id(id)
            .is_some_and(|track| self.matches_visible(track, self.scope_members()))
    }

    pub fn select(&mut self, id: i32) {
        self.selected = self.is_visible_id(id).then_some(id);
    }
    pub fn selected_id(&self) -> i32 {
        self.selected.unwrap_or(-1)
    }
    pub fn selected_path(&self) -> Option<PathBuf> {
        self.selected
            .and_then(|id| self.track_by_id(id))
            .map(|track| track.path.clone())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn itunes_shared_library_accepts_hundred_thousand_plus_missing_source_tracks() {
        let mut library = Library::default();
        let base = std::env::temp_dir();
        for id in 1..=100_001 {
            let metadata = crate::track_metadata::TrackMetadata {
                prefer_imported_tags: true,
                title: format!("Imported{id}"),
                scanned: true,
                ..Default::default()
            };
            assert!(library
                .import_source_track(base.join(format!("source-{id}.mp3")), false, metadata, true)
                .unwrap());
        }
        assert_eq!(library.len(), 100_001);
        assert!(library
            .tracks
            .iter()
            .all(|t| !t.available && t.metadata.prefer_imported_tags));
        library.catalog().validate().unwrap();
    }
    #[test]
    fn itunes_restore_header_refresh_keeps_imported_tag_ownership() {
        let file = crate::test_support::wav_file(1000, 48000);
        let mut library = Library::default();
        library.insert([file.path().to_path_buf()]);
        library.set_metadata(
            file.path(),
            crate::track_metadata::TrackMetadata {
                prefer_imported_tags: true,
                title: "Source title".into(),
                artist: "Source artist".into(),
                album: "Source album".into(),
                scanned: false,
                ..Default::default()
            },
        );
        let library = Library::restore(library.catalog()).unwrap();
        let metadata = &library.visible()[0].metadata;
        assert!(metadata.prefer_imported_tags);
        assert_eq!(metadata.title, "Source title");
        assert_eq!(metadata.artist, "Source artist");
        assert_eq!(metadata.album, "Source album");
        assert!(metadata.scanned);
        assert!(metadata.duration_ms.is_some());
    }
    #[test]
    fn prep_queue_order_filter_relocation_and_revision_ack() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        library.insert((1..=4).map(|i| dir.path().join(format!("track-{i}.wav"))));
        let initial = library.revision();
        library.acknowledge(initial);
        assert!(library.prep_add(3).unwrap());
        let first_save = library.changes();
        assert!(!library.prep_add(3).unwrap());
        assert_eq!(library.revision(), first_save.revision);
        library.prep_add(1).unwrap();
        library.acknowledge(first_save.revision);
        assert_eq!(library.changes().prep_queue, Some(vec![3, 1]));
        library.select_crate(PREP_SCOPE).unwrap();
        library.sort(0); // sort requests cannot change the curated queue order
        assert_eq!(
            library.search_projection().search(&library.search_spec(0)),
            vec![3, 1]
        );
        library.prep_move(1, -1).unwrap();
        assert_eq!(library.prep_queue(), &[1, 3]);
        library.set_query("track-3".into());
        assert_eq!(
            library.search_projection().search(&library.search_spec(0)),
            vec![3]
        );
        assert!(library.prep_add(999).is_err());
        assert!(library.prep_move(3, 2).is_err());
        library.prep_remove(1).unwrap();
        let catalog = library.catalog();
        let mut restored = Library::restore(catalog).unwrap();
        restored.select_crate(PREP_SCOPE).unwrap();
        assert_eq!(restored.prep_queue(), &[3]);
        assert_eq!(restored.missing_count(), 1);
        assert_eq!(restored.scope_len(), 1);
        assert!(!restored.has_changes());
        assert!(validate_prep_queue(&vec![1; MAX_PREP + 1]).is_err());
        assert!(validate_prep_queue(&[1, 1]).is_err());
        assert!(validate_prep_queue(&[0]).is_err());
    }
    use super::*;

    #[cfg(feature = "ml-import")]
    #[test]
    fn stem_models_alone_do_not_trigger_import_analysis() {
        use crate::audio_analyzer::stem_test;
        use std::{env, sync::atomic::Ordering};

        if env::var_os(stem_test::CHILD).is_none() {
            stem_test::run_isolated(
                "library::tests::stem_models_alone_do_not_trigger_import_analysis",
                stem_test::Config::ModelsOnly,
            );
            return;
        }

        assert!(env::var_os("DRDJ_STEM_MODELS").is_some());
        assert!(crate::import_inference::configured().is_none());
        assert!(env::var_os("DRDJ_BEAT_MODELS").is_none());
        let file = crate::test_support::wav_file(8192, 48_000);
        let batch = inspect_paths(vec![file.path().into()]);
        // Only a readable import reaches analyze_import_metadata.
        assert!(batch.review.unavailable.is_empty());
        assert_eq!(batch.paths, [file.path().canonicalize().unwrap()]);
        let metadata = &batch.metadata[0].1;
        assert!(metadata.scanned && metadata.error.is_none());
        assert_eq!(stem_test::CANCELLABLE_CALLS.load(Ordering::Relaxed), 0);
        assert!(metadata.analysis.is_none());
    }

    #[test]
    fn smart_crate_search_combines_saved_rule_and_user_query_and_tracks_metadata_changes() {
        let paths = [
            PathBuf::from("Blue Sunrise.wav"),
            PathBuf::from("Sunset.mp3"),
            PathBuf::from("Blue compilation.flac"),
        ];
        let mut library = Library::default();
        library.insert(paths.clone());
        library.set_metadata(
            &paths[0],
            crate::track_metadata::TrackMetadata {
                title: "Blue Sunrise".into(),
                artist: "Artist One".into(),
                album: "Warmup".into(),
                ..Default::default()
            },
        );
        library.set_metadata(
            &paths[1],
            crate::track_metadata::TrackMetadata {
                title: "Sunset".into(),
                artist: "Blue Artist".into(),
                album: "Live Set".into(),
                ..Default::default()
            },
        );
        library.set_metadata(
            &paths[2],
            crate::track_metadata::TrackMetadata {
                title: "Sunset".into(),
                artist: "Other".into(),
                album: "Blue compilation".into(),
                ..Default::default()
            },
        );
        let smart = library.create_smart_crate("Blue tracks", "blue").unwrap();
        library.select_crate(smart).unwrap();
        let projection = library.search_projection();
        assert_eq!(projection.search(&library.search_spec(1)), vec![1, 2, 3]);
        assert_eq!(library.scope_len(), 3);

        library.set_query("blue artist".into());
        let projection = library.search_projection();
        assert_eq!(projection.search(&library.search_spec(2)), vec![2]);

        library
            .edit_crate(smart, "Sunset tracks", Some("sunset"))
            .unwrap();
        library.set_query(String::new());
        let projection = library.search_projection();
        assert_eq!(projection.search(&library.search_spec(3)), vec![2, 3]);
        library.set_metadata(
            &paths[2],
            crate::track_metadata::TrackMetadata {
                title: "Noon".into(),
                artist: "Other".into(),
                album: "Quiet".into(),
                ..Default::default()
            },
        );
        let projection = library.search_projection();
        assert_eq!(projection.search(&library.search_spec(4)), vec![2]);
    }

    #[test]
    fn projection_index_builds_on_search_thread_and_preserves_snapshot() {
        let mut library = Library::default();
        let path = PathBuf::from("snapshot.wav");
        library.insert([path.clone()]);
        library.set_metadata(
            &path,
            crate::track_metadata::TrackMetadata {
                title: "Unsaved Original".into(),
                ..Default::default()
            },
        );
        library.set_query("original".into());
        let spec = library.search_spec(7);
        let projection = Arc::new(library.search_projection());
        assert!(projection.index.get().is_none());
        library.set_metadata(
            &path,
            crate::track_metadata::TrackMetadata {
                title: "Unsaved Replacement".into(),
                ..Default::default()
            },
        );
        let snapshot = Arc::clone(&projection);
        let old_results = std::thread::spawn(move || snapshot.search(&spec))
            .join()
            .unwrap();
        assert_eq!(old_results.len(), 1);
        assert!(projection.index.get().is_some());
        library.set_query("replacement".into());
        let current = library.search_projection();
        assert!(current.index.get().is_none());
        assert_eq!(current.search(&library.search_spec(7)).len(), 1);
        library.set_query("original".into());
        assert!(current.search(&library.search_spec(7)).is_empty());
        assert!(library.has_changes());
    }

    #[test]
    fn spec13_combined_filters_and_live_smart_rules() {
        use crate::track_metadata::{MusicLabels, TrackMetadata};
        let mut library = Library::default();
        let paths = [PathBuf::from("a.wav"), PathBuf::from("b.wav")];
        library.insert(paths.clone());
        let tags = |rating| TrackMetadata {
            genre: "House".into(),
            year: "2020".into(),
            rating_percent: Some(rating),
            prefer_imported_tags: true,
            ..Default::default()
        };
        library.set_metadata(&paths[0], tags(80));
        library
            .set_music_labels(1, MusicLabels::parse("8A", "").unwrap())
            .unwrap();
        let grid = crate::beatgrid::BeatGrid::new(120., std::time::Duration::ZERO).unwrap();
        library.set_grid(&paths[0], Some(grid)).unwrap();
        let results = |lib: &Library| lib.search_projection().search(&lib.search_spec(1));
        library
            .set_filters("bpm between 120..130 and genre = house and year = 2020 and rating = 4 and key = 8A")
            .unwrap();
        assert_eq!(results(&library), vec![1]);
        library.set_filters("").unwrap();
        assert_eq!(results(&library).len(), 2);

        let rule = format!(
            "{}genre = house and year = 2021 or rating = 4",
            crate::library::rules::PREFIX
        );
        let id = library.create_smart_crate("Test", &rule).unwrap();
        library.select_crate(id).unwrap();
        assert_eq!(results(&library), vec![1]);
        library.set_metadata(&paths[0], tags(60));
        assert!(results(&library).is_empty());
    }

    #[test]
    fn spec13_date_added_survives_refresh_and_sorts_unknowns_last() {
        use chrono::{Local, TimeZone};
        let dir = tempfile::tempdir().unwrap();
        let paths = ["a.mp3", "b.mp3", "c.mp3"].map(|name| dir.path().join(name));
        for path in &paths {
            std::fs::write(path, []).unwrap();
        }
        let mut library = Library::default();
        library.insert(paths.clone());
        let mut catalog = library.catalog();
        assert!(catalog.tracks.iter().all(|t| t.metadata.added_ms.is_some()));
        let later = Local.with_ymd_and_hms(2024, 3, 15, 0, 30, 0).unwrap();
        let earlier = Local.with_ymd_and_hms(2019, 1, 2, 23, 30, 0).unwrap();
        catalog.tracks[0].metadata.added_ms = Some(later.timestamp_millis());
        catalog.tracks[1].metadata.added_ms = Some(earlier.timestamp_millis());
        catalog.tracks[2].metadata.added_ms = None;
        let mut library = Library::restore(catalog).unwrap();
        library.set_metadata(&paths[0], Default::default());
        assert_eq!(
            library.track_by_id(1).unwrap().metadata.added_ms,
            Some(later.timestamp_millis())
        );
        let results = |lib: &Library| lib.search_projection().search(&lib.search_spec(1));
        library.sort(21);
        assert_eq!(results(&library), vec![2, 1, 3]);
        library.sort(21);
        assert_eq!(results(&library), vec![1, 2, 3]);
        library.set_query("2019-01-02".into());
        assert_eq!(results(&library), vec![2]);
        library.set_query("2024-03-15".into());
        assert_eq!(results(&library), vec![1]);
    }

    #[test]
    fn all_table_columns_sort_numeric_values_unknowns_and_analysis_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            dir.path().join("a.mp3"),
            dir.path().join("b.wav"),
            dir.path().join("c.flac"),
        ];
        for path in &paths {
            std::fs::write(path, b"fixture").unwrap();
        }

        let mut library = Library::default();
        library.insert(paths.clone());
        for (index, path) in paths.iter().enumerate() {
            let rank = [2, 1, 3][index];
            library.set_metadata(
                path,
                crate::track_metadata::TrackMetadata {
                    title: format!("Song {rank}"),
                    artist: format!("Artist {rank}"),
                    album: format!("Album {rank}"),
                    duration_ms: (index != 2).then_some(if index == 0 { 100_000 } else { 9_000 }),
                    ..Default::default()
                },
            );
        }
        for (index, path) in paths[..2].iter().enumerate() {
            library
                .set_analysis(
                    index as i32 + 1,
                    path,
                    crate::audio_analyzer::TrackAnalysisResult {
                        beat_anchor_ms: None,
                        analyzed_ms: None,
                        estimated_energy: Some(6),
                        key_confidence_percent: None,
                        pitch_class_profile: None,
                        energy_percent: None,
                        analyzed_at: None,
                        bpm_confidence_percent: None,
                        detected_beats: None,
                        detected_meter: None,
                        phrase_boundaries_ms: vec![],
                        file_path: path.to_string_lossy().into_owned(),
                        bpm: if index == 0 { 100. } else { 90. },
                        musical_key: if index == 0 { "10A" } else { "2A" }.into(),
                        gain: if index == 0 { 2. } else { 0.5 },
                        waveform_overview: vec![1],
                        is_corrupt: index == 1,
                    },
                )
                .unwrap();
        }
        library
            .set_music_labels(
                2,
                crate::track_metadata::MusicLabels::parse("12A", "10").unwrap(),
            )
            .unwrap();
        for (field, ascending, descending) in [
            (0, vec![2, 1, 3], vec![3, 1, 2]),
            (1, vec![3, 1, 2], vec![2, 1, 3]),
            (2, vec![1, 2, 3], vec![3, 2, 1]),
            (3, vec![2, 1, 3], vec![3, 1, 2]),
            (4, vec![2, 1, 3], vec![3, 1, 2]),
            (5, vec![2, 1, 3], vec![1, 2, 3]),
            (6, vec![1, 2, 3], vec![3, 2, 1]),
            // BPM/Key/Gain now compare via Option so unknown values sink to
            // the bottom in both directions (None last, tie-break by id).
            (7, vec![1, 2, 3], vec![1, 3, 2]),
            (8, vec![1, 2, 3], vec![2, 1, 3]),
            (9, vec![2, 1, 3], vec![1, 2, 3]),
            (10, vec![1, 2, 3], vec![3, 2, 1]),
            (12, vec![1, 2, 3], vec![2, 1, 3]),
        ] {
            library.sort(field);
            if library.descending {
                library.sort(field);
            }
            assert_eq!(
                library.search_projection().search(&library.search_spec(1)),
                ascending,
                "ascending {field}"
            );
            library.sort(field);
            assert_eq!(
                library.search_projection().search(&library.search_spec(1)),
                descending,
                "descending {field}"
            );
        }
        library.set_query("song".into());
        library.sort(7);
        if library.descending {
            library.sort(7);
        }
        let previous = library.search_projection();
        let spec = library.search_spec(1);
        assert_eq!(previous.search(&spec), vec![1, 2, 3]);
        let mut analysis = library
            .track_by_id(1)
            .unwrap()
            .metadata
            .analysis
            .clone()
            .unwrap();
        analysis.bpm = 80.;
        library.set_analysis(1, &paths[0], analysis).unwrap();
        let mut current = library.search_projection();
        current.share_index_from(&previous);
        assert!(
            !current.shares_index_with(&previous),
            "searchable BPM changed"
        );
        assert_ne!(library.search_spec(1).revision, spec.revision);
        assert_eq!(
            previous.search(&spec),
            vec![1, 2, 3],
            "in-flight snapshot remains immutable"
        );
        assert_eq!(current.search(&library.search_spec(1)), vec![1, 2, 3]);
        library.record_play_for_path(&paths[0], 1, 0).unwrap();
        library.record_play_for_path(&paths[1], 2, 0).unwrap();
        library.select_crate(HISTORY_SCOPE).unwrap();
        library.sort(6);
        if library.descending {
            library.sort(6);
        }
        assert_eq!(
            library.search_projection().search(&library.search_spec(1)),
            vec![1, 2],
            "explicit sort applies in History"
        );
    }

    #[test]
    fn reimporting_unchanged_missing_track_refreshes_analysis_sort_without_text_reindex() {
        let dir = tempfile::tempdir().unwrap();
        let healthy = dir.path().join("healthy.wav");
        let missing = dir.path().join("missing.wav");
        std::fs::write(&healthy, b"fixture").unwrap();
        let mut library = Library::default();
        library.insert([healthy.clone(), missing.clone()]);
        let mut restored = Library::restore(library.catalog()).unwrap();
        restored.sort(10);
        let previous = restored.search_projection();
        let spec = restored.search_spec(1);
        assert_eq!(
            previous.search(&spec),
            vec![2, 1],
            "Missing sorts before Pending"
        );
        std::fs::write(&missing, b"fixture").unwrap();
        let metadata = restored.track_by_id(2).unwrap().metadata.clone();
        assert_eq!(restored.insert([missing.clone()]), 0);
        restored.set_metadata(&missing, metadata);
        let mut current = restored.search_projection();
        current.share_index_from(&previous);
        assert!(current.shares_index_with(&previous));
        assert_ne!(restored.search_spec(1).revision, spec.revision);
        assert_eq!(
            current.search(&restored.search_spec(1)),
            vec![1, 2],
            "Both tracks now Pending"
        );
        assert_eq!(previous.search(&spec), vec![2, 1]);
    }

    #[test]
    fn analysis_targets_skip_healthy_results_and_retry_corrupt_after_restore() {
        let first = crate::test_support::wav_file(0, 48_000);
        let second = crate::test_support::wav_file(0, 48_000);
        let third = crate::test_support::wav_file(0, 48_000);
        let mut library = Library::default();
        library.insert([
            first.path().into(),
            second.path().into(),
            third.path().into(),
        ]);
        let mut healthy = crate::audio_analyzer::AudioAnalyzer::analyze_file(first.path()).unwrap();
        assert_eq!(healthy.bpm, 0., "unknown BPM is not an analysis failure");
        assert!(healthy.musical_key.is_empty());
        library
            .set_analysis(1, first.path(), healthy.clone())
            .unwrap();
        healthy.file_path = second.path().to_string_lossy().into_owned();
        healthy.is_corrupt = true;
        // The analyzer never pairs a corrupt result with an energy estimate.
        healthy.energy_percent = None;
        library.set_analysis(2, second.path(), healthy).unwrap();
        assert_eq!(
            library.analysis_targets(false),
            VecDeque::from([(2, second.path().into()), (3, third.path().into())])
        );
        assert!(library.has_analysis_targets());
        assert_eq!(library.analysis_targets(true).len(), 3);
        let mut restored = Library::restore(library.catalog()).unwrap();
        assert_eq!(
            restored.analysis_targets(false),
            library.analysis_targets(false)
        );
        restored.tracks[1].available = false;
        restored.tracks[2].available = false;
        assert!(restored.analysis_targets(false).is_empty());
        assert!(!restored.has_analysis_targets());
        assert_eq!(restored.analysis_targets(true).len(), 1);
        restored.tracks[0]
            .metadata
            .analysis
            .as_mut()
            .unwrap()
            .estimated_energy = None;
        assert_eq!(restored.analysis_targets(false).len(), 1);
    }

    #[test]
    fn search_revision_is_independent_of_persistence_ack_and_non_search_edits() {
        let mut library = Library::default();
        let path = PathBuf::from("independent-revision.wav");
        library.insert([path.clone()]);
        let baseline = library.search_spec(1).revision;
        let before = library.revision();
        library.set_grid(&path, None).unwrap();
        assert!(library.revision() > before);
        assert_eq!(library.search_spec(1).revision, baseline);
        library.acknowledge(library.revision());
        assert_eq!(library.search_spec(1).revision, baseline);
        library.set_metadata(
            &path,
            crate::track_metadata::TrackMetadata {
                title: "unsaved-change".into(),
                ..Default::default()
            },
        );
        let metadata_revision = library.search_spec(1).revision;
        assert!(metadata_revision > baseline);
        let id = library.create_crate("membership").unwrap();
        assert_eq!(library.search_spec(1).revision, metadata_revision);
        library.add_paths_to_crate(id, &[path]).unwrap();
        assert!(library.search_spec(1).revision > metadata_revision);
    }

    #[test]
    fn playback_history_is_unique_recent_first_searchable_and_restored() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            dir.path().join("first-track.wav"),
            dir.path().join("second-track.wav"),
            dir.path().join("never-played.wav"),
        ];
        let mut library = Library::default();
        library.insert(paths.clone());

        assert!(library.record_play_for_path(&paths[0], 100, 0).unwrap());
        assert!(library.record_play_for_path(&paths[1], 200, 1).unwrap());
        assert!(library.record_play_for_path(&paths[0], 300, 1).unwrap());
        assert!(!library
            .record_play_for_path(&dir.path().join("outside.wav"), 400, 0)
            .unwrap());
        library.select_crate(HISTORY_SCOPE).unwrap();
        assert_eq!(library.scope_len(), 2);
        assert_eq!(
            library.search_projection().search(&library.search_spec(1)),
            vec![1, 2]
        );
        assert_eq!(library.history[&1].play_count, 2);
        assert_eq!(library.history[&1].last_deck, 1);
        assert_eq!(library.history[&1].last_played_ms, 300);

        library.set_query("second-track".into());
        assert_eq!(
            library.search_projection().search(&library.search_spec(2)),
            vec![2]
        );

        let mut restored = Library::restore(library.catalog()).unwrap();
        restored.select_crate(HISTORY_SCOPE).unwrap();
        assert_eq!(
            restored
                .search_projection()
                .search(&restored.search_spec(3)),
            vec![1, 2]
        );
        assert_eq!(restored.history[&1].play_count, 2);
        assert!(!restored.history.contains_key(&3));
    }

    #[test]
    fn recent_history_is_bounded_and_track_counts_survive_eviction_and_restore() {
        let mut library = Library::default();
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..=MAX_HISTORY)
            .map(|index| dir.path().join(format!("history-{index}.wav")))
            .collect();
        library.insert(paths.clone());
        for (index, path) in paths.iter().enumerate() {
            library
                .record_play_for_path(path, index as u64 + 1, 0)
                .unwrap();
        }
        assert_eq!(library.recent_plays.len(), MAX_HISTORY);
        assert!(!library.in_recent_history(1));
        assert!(library.in_recent_history(MAX_HISTORY as i32 + 1));
        let mut restored = Library::restore(library.catalog()).unwrap();
        assert!(!restored.in_recent_history(1));
        assert_eq!(restored.track_history(1).unwrap().play_count, 1);
        restored.record_play(1, MAX_HISTORY as u64 + 2, 1).unwrap();
        assert!(restored.in_recent_history(1));
        assert!(!restored.in_recent_history(2));
        assert_eq!(restored.track_history(1).unwrap().play_count, 2);
    }

    #[test]
    fn relocating_track_preserves_id_crate_grid_cues_loops_and_history() {
        let dir = tempfile::tempdir().unwrap();
        let old_path = dir.path().join("missing-old.wav");
        let existing = crate::test_support::wav_file(100, 4_800);
        let replacement = crate::test_support::wav_file(200, 4_800);
        let existing_path = existing.path().to_owned();
        let replacement_path = std::fs::canonicalize(replacement.path()).unwrap();
        let catalog = Catalog {
            gigs: Default::default(),
            prep_queue: Vec::new(),
            version: 1,
            tracks: vec![
                SavedTrack {
                    id: 1,
                    path: old_path.clone(),
                    metadata: Default::default(),
                    grid: None,
                    hot_cues: Default::default(),
                    saved_loops: Default::default(),
                },
                SavedTrack {
                    id: 2,
                    path: existing_path.clone(),
                    metadata: Default::default(),
                    grid: None,
                    hot_cues: Default::default(),
                    saved_loops: Default::default(),
                },
            ],
            crates: Default::default(),
            history: vec![HistoryEntry {
                track_id: 1,
                last_played_ms: 500,
                play_count: 3,
                last_deck: 0,
            }],
        };
        let mut library = Library::restore(catalog).unwrap();
        let crate_id = library.create_crate("Favorites").unwrap();
        library.select(1);
        library.add_selected_to_crate(crate_id).unwrap();
        let grid = crate::beatgrid::BeatGrid::new(120., std::time::Duration::ZERO).unwrap();
        library.set_grid(&old_path, Some(grid)).unwrap();
        let cue = crate::hot_cues::HotCue::new(
            std::time::Duration::from_secs(1),
            "Intro".into(),
            0x112233,
        )
        .unwrap();
        library
            .set_hot_cue(&old_path, 0, Some(cue.clone()))
            .unwrap();
        let saved_loop = crate::saved_loops::SavedLoop::new(
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(2),
            "Chorus".into(),
        )
        .unwrap();
        library
            .set_saved_loop(&old_path, 0, Some(saved_loop.clone()))
            .unwrap();

        assert!(library
            .relocate_track(
                1,
                replacement_path.clone(),
                crate::track_metadata::TrackMetadata {
                    title: "Replacement".into(),
                    ..Default::default()
                },
            )
            .unwrap());
        assert_eq!(library.track_by_id(1).unwrap().path, replacement_path);
        assert_eq!(
            library.track_by_id(1).unwrap().metadata.title,
            "Replacement"
        );
        assert_eq!(library.track_by_id(1).unwrap().id, 1);
        assert_eq!(library.crates().entries[0].tracks, HashSet::from([1]));
        assert_eq!(library.grid(&replacement_path), Some(grid));
        assert_eq!(
            library.hot_cues(&replacement_path).slots()[0],
            Some(cue.clone())
        );
        assert_eq!(
            library.saved_loops(&replacement_path).slots()[0],
            Some(saved_loop.clone())
        );
        assert_eq!(library.catalog().history[0].play_count, 3);
        assert!(!library.keys.contains_key(&identity(&old_path)));

        assert!(library
            .relocate_track(1, existing_path, Default::default())
            .is_err());
        assert_eq!(library.track_by_id(1).unwrap().path, replacement_path);
        library.catalog().validate().unwrap();
    }

    #[test]
    fn chunked_snapshots_keep_old_data_and_share_unchanged_chunks() {
        let mut library = Library::default();
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..600)
            .map(|i| dir.path().join(format!("chunk-{i:04}.wav")))
            .collect();
        library.insert(paths.clone());
        let original = library.search_projection();
        let mut old_spec = library.search_spec(1);
        old_spec.query = "unique-replacement".into();
        library.set_metadata(
            &paths[300],
            crate::track_metadata::TrackMetadata {
                title: "unique-replacement".into(),
                ..Default::default()
            },
        );
        let updated = library.search_projection();
        assert_eq!(original.tracks.len(), 3);
        assert!(Arc::ptr_eq(&original.tracks[0], &updated.tracks[0]));
        assert!(!Arc::ptr_eq(&original.tracks[1], &updated.tracks[1]));
        assert!(Arc::ptr_eq(&original.tracks[2], &updated.tracks[2]));
        assert!(original.search(&old_spec).is_empty());
        assert_eq!(updated.search(&library.search_spec(1)).len(), 600);
        assert_eq!(updated.search(&old_spec), vec![301]);
        let crate_id = library.create_crate("scope").unwrap();
        library
            .add_paths_to_crate(crate_id, &[paths[300].clone()])
            .unwrap();
        library.select_crate(crate_id).unwrap();
        let scoped = library.search_projection();
        assert!(Arc::ptr_eq(&updated.tracks, &scoped.tracks));
        assert_eq!(scoped.search(&library.search_spec(1)), vec![301]);
        let scoped_spec = library.search_spec(1);
        library.select(301);
        assert!(library.remove_selected_from_crate().unwrap());
        let empty = library.search_projection();
        assert_eq!(scoped.search(&scoped_spec), vec![301]);
        assert!(empty.search(&library.search_spec(1)).is_empty());
        library
            .add_paths_to_crate(crate_id, &[paths[300].clone()])
            .unwrap();
        let catalog = library.catalog();
        let restored = Library::restore(catalog).unwrap();
        let snapshot = restored.search_projection();
        assert_eq!(snapshot.count, 600);
        assert_eq!(snapshot.search(&restored.search_spec(2)).len(), 600);
        let mut restored = restored;
        restored.select_crate(crate_id).unwrap();
        assert_eq!(
            restored
                .search_projection()
                .search(&restored.search_spec(2)),
            vec![301]
        );
    }

    #[test]
    fn trigram_index_preserves_exact_search_on_mutations_and_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        let paths: Vec<_> = (0..1000)
            .map(|n| dir.path().join(format!("track-{n:04}.wav")))
            .collect();
        library.insert(paths.clone());
        library.set_metadata(
            &paths[17],
            crate::track_metadata::TrackMetadata {
                title: "Éclair %_ sample".into(),
                ..Default::default()
            },
        );
        let crate_id = library.create_crate("Test").unwrap();
        library
            .add_paths_to_crate(crate_id, &[paths[17].clone(), paths[18].clone()])
            .unwrap();
        for scope in [0, crate_id] {
            library.select_crate(scope).unwrap();
            for query in ["", "é", "Écl", "%_", "track-001", "not-present", "sample"] {
                library.set_query(query.into());
                for field in 0..6 {
                    library.sort(field);
                    let indexed: Vec<_> = library.visible().iter().map(|t| t.id).collect();
                    library.search_index.disabled = true;
                    *library.view_cache.get_mut() = None;
                    let linear: Vec<_> = library.visible().iter().map(|t| t.id).collect();
                    assert_eq!(
                        indexed, linear,
                        "query {query:?}, field {field}, scope {scope}"
                    );
                    library.search_index.disabled = false;
                    *library.view_cache.get_mut() = None;
                }
            }
        }
        let candidates = library
            .search_index
            .candidates("éclair", library.len())
            .unwrap();
        assert!(candidates.contains(&17));
        assert!(candidates.len() < library.len());
        library.set_metadata(
            &paths[17],
            crate::track_metadata::TrackMetadata {
                title: "Neuer Titel".into(),
                ..Default::default()
            },
        );
        library.set_query("neuer titel".into());
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![18]
        );
        library.set_query("éclair".into());
        assert!(library.visible().is_empty());
        let mut restored = Library::restore(library.catalog()).unwrap();
        restored.select_crate(crate_id).unwrap();
        restored.set_query("neuer titel".into());
        assert_eq!(
            restored.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![18]
        );
        library.search_index.disabled = true;
        library.set_query("neuer titel".into());
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![18]
        );
    }

    #[test]
    fn test_missing_cache_behavior_on_real_library() {
        let dir = tempfile::tempdir().unwrap();

        let missing1 = dir.path().join("missing1.wav");
        let missing2 = dir.path().join("missing2.wav");

        let catalog = Catalog {
            gigs: Default::default(),
            prep_queue: Vec::new(),
            version: 1,
            tracks: vec![
                SavedTrack {
                    id: 1,
                    path: missing1.clone(),
                    metadata: crate::track_metadata::TrackMetadata::default(),
                    grid: None,
                    hot_cues: crate::hot_cues::HotCues::default(),
                    saved_loops: crate::saved_loops::SavedLoops::default(),
                },
                SavedTrack {
                    id: 2,
                    path: missing2.clone(),
                    metadata: crate::track_metadata::TrackMetadata::default(),
                    grid: None,
                    hot_cues: crate::hot_cues::HotCues::default(),
                    saved_loops: crate::saved_loops::SavedLoops::default(),
                },
            ],
            crates: crate::crates::CrateCatalog::default(),
            history: Vec::new(),
        };

        let mut library = Library::restore(catalog).unwrap();

        assert_eq!(library.missing_count(), 2);

        assert_eq!(library.missing_cache.get(), Some(2));
        library.set_query("anything".into());
        library.sort(0);
        assert_eq!(library.missing_cache.get(), Some(2));
        assert_eq!(library.missing_count(), 2);

        let crate_id = library.create_crate("Test Crate").unwrap();
        library
            .add_paths_to_crate(crate_id, std::slice::from_ref(&missing1))
            .unwrap();
        library.select_crate(crate_id).unwrap();

        assert_eq!(library.missing_count(), 1);
        std::fs::write(&missing1, b"fixture").unwrap();

        library.insert(vec![missing1.clone()]);
        assert_eq!(library.missing_cache.get(), None);

        assert_eq!(library.missing_count(), 0);

        library.select_crate(0).unwrap();
        assert_eq!(library.missing_count(), 1);

        library.select_crate(crate_id).unwrap();
        assert_eq!(library.missing_count(), 0);
        assert_eq!(library.missing_cache.get(), Some(0));

        library
            .add_paths_to_crate(crate_id, std::slice::from_ref(&missing2))
            .unwrap();

        assert_eq!(library.missing_cache.get(), None);
        assert_eq!(library.missing_count(), 1);

        library.set_query(String::new());
        library.select(2);

        library.remove_selected_from_crate().unwrap();

        assert_eq!(library.missing_cache.get(), None);
        assert_eq!(library.missing_count(), 0);

        let _ = library.missing_count();
        assert_eq!(library.missing_cache.get(), Some(0));

        library.delete_crate(crate_id).unwrap();

        assert_eq!(library.missing_cache.get(), None);
        assert_eq!(library.missing_count(), 1);
        let new_path = dir.path().join("new.wav");
        std::fs::write(&new_path, b"fixture").unwrap();
        library.insert([new_path]);
        assert_eq!(library.missing_cache.get(), None);
        assert_eq!(library.missing_count(), 1);
    }

    #[test]
    fn test_narrowing_unicode_prefix_query_with_crate_switch_and_member_invalidation() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();

        let track1_path = dir.path().join("Éclair.wav");
        let track2_path = dir.path().join("École.wav");
        let track3_path = dir.path().join("Beta.wav");

        library.insert(vec![
            track1_path.clone(),
            track2_path.clone(),
            track3_path.clone(),
        ]);

        library.set_metadata(
            &track1_path,
            crate::track_metadata::TrackMetadata {
                title: "Éclair".into(),
                ..Default::default()
            },
        );
        library.set_metadata(
            &track2_path,
            crate::track_metadata::TrackMetadata {
                title: "École".into(),
                ..Default::default()
            },
        );
        library.set_metadata(
            &track3_path,
            crate::track_metadata::TrackMetadata {
                title: "Beta".into(),
                ..Default::default()
            },
        );

        let crate_id = library.create_crate("Test Crate").unwrap();
        library
            .add_paths_to_crate(crate_id, &[track1_path.clone(), track2_path.clone()])
            .unwrap();

        library.select_crate(crate_id).unwrap();

        library.sort(0);

        library.set_query("É".into());
        let visible = library.visible();
        let visible_ids: Vec<i32> = visible.iter().map(|t| t.id).collect();

        assert!(library.view_cache.borrow().is_some());

        assert_eq!(visible_ids, vec![2, 1]);

        library.set_query("Éco".into());
        assert!(library.view_cache.borrow().is_some());
        let visible_narrow = library.visible();
        let visible_ids_narrow: Vec<i32> = visible_narrow.iter().map(|t| t.id).collect();

        assert!(library.view_cache.borrow().is_some());
        assert_eq!(visible_ids_narrow, vec![2]);

        library.select_crate(0).unwrap();
        assert!(library.view_cache.borrow().is_none());

        library.select_crate(crate_id).unwrap();
        assert_eq!(library.visible().len(), 1);
        assert!(library.view_cache.borrow().is_some());
        library
            .add_paths_to_crate(crate_id, std::slice::from_ref(&track3_path))
            .unwrap();

        assert!(library.view_cache.borrow().is_none());

        library.set_query("É".into());
        let visible_after_add = library.visible();
        let visible_ids_after_add: Vec<i32> = visible_after_add.iter().map(|t| t.id).collect();

        assert_eq!(visible_ids_after_add, vec![2, 1]);

        library.set_query("Éco".into());
        let visible_final = library.visible();
        let visible_ids_final: Vec<i32> = visible_final.iter().map(|t| t.id).collect();
        assert_eq!(visible_ids_final, vec![2]);
    }

    #[test]
    fn test_search_cache_and_metadata_invalidation() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();

        let alpha_path = dir.path().join("Zzalpha.wav");
        let alpine_path = dir.path().join("Zzalpine.wav");
        let beta_path = dir.path().join("Beta.mp3");

        library.insert(vec![
            alpha_path.clone(),
            alpine_path.clone(),
            beta_path.clone(),
        ]);

        library.set_query("Zzal".into());
        let visible = library.visible();

        assert!(library.view_cache.borrow().is_some());
        let visible_ids: Vec<i32> = visible.iter().map(|t| t.id).collect();
        assert_eq!(visible_ids, vec![1, 2]);

        library.set_query("Zzalp".into());
        assert!(library.view_cache.borrow().is_some());
        let visible_alp = library.visible();
        let visible_ids_alp: Vec<i32> = visible_alp.iter().map(|t| t.id).collect();
        assert_eq!(visible_ids_alp, vec![1, 2]); // Zzalpha and Zzalpine still match "Zzalp"

        library.set_query("Zzalpha".into());
        let visible_alpha = library.visible();
        let visible_ids_alpha: Vec<i32> = visible_alpha.iter().map(|t| t.id).collect();
        assert_eq!(visible_ids_alpha, vec![1]);

        library.set_query("Zzalphaz".into());
        let visible_alphaz = library.visible();
        assert!(visible_alphaz.is_empty());
        assert!(library.view_cache.borrow().is_some());

        library.set_query("Zzal".into());
        assert!(library.view_cache.borrow().is_none());
        let visible_al = library.visible();
        let visible_ids_al: Vec<i32> = visible_al.iter().map(|t| t.id).collect();
        assert_eq!(visible_ids_al, vec![1, 2]);

        let metadata = crate::track_metadata::TrackMetadata {
            title: "Zzalpine".into(),
            ..Default::default()
        };
        library.set_metadata(&beta_path, metadata);
        assert!(library.view_cache.borrow().is_none());

        library.set_query("Zzal".into());
        let visible_al_new = library.visible();
        let visible_ids_al_new: Vec<i32> = visible_al_new.iter().map(|t| t.id).collect();
        assert_eq!(visible_ids_al_new, vec![1, 3, 2]);

        library.set_query("nonexistent".into());
        assert!(library.visible().is_empty());

        library.set_query("α".into());
        assert!(library.visible().is_empty());
    }

    #[test]
    fn cancelled_import_does_not_inspect_or_return_partial_paths() {
        let cancel = crate::cancellation::Cancellation::default();
        cancel.request();
        assert!(
            inspect_paths_cancellable(vec![std::path::PathBuf::from("missing.wav")], &cancel)
                .err()
                .unwrap()
                .contains("cancelled")
        );
    }
    #[test]
    fn delta_snapshot_at_catalog_capacity_only_clones_changed_records_and_acks_exact_revision() {
        let profile = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        library.insert((0..MAX_TRACKS).map(|i| profile.path().join(format!("{i}.wav"))));
        library.set_query(format!("{}.wav", MAX_TRACKS - 1));
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![i32::try_from(MAX_TRACKS).unwrap()]
        );
        library.set_query(String::new());
        library.acknowledge(library.revision());
        assert!(!library.has_changes());
        let path = profile.path().join("0.wav");
        library
            .set_hot_cue(
                &path,
                0,
                Some(
                    crate::hot_cues::HotCue::new(
                        std::time::Duration::from_secs(1),
                        "Cue".into(),
                        0,
                    )
                    .unwrap(),
                ),
            )
            .unwrap();
        let mut patch = None;
        let start = std::time::Instant::now();
        let delta_alloc = crate::looping::counted_allocations(|| patch = Some(library.changes()));
        let delta_time = start.elapsed();
        let mut full = None;
        let start = std::time::Instant::now();
        let full_alloc = crate::looping::counted_allocations(|| full = Some(library.catalog()));
        let full_time = start.elapsed();
        let patch = patch.unwrap();
        assert_eq!(patch.tracks.len(), 1);
        assert!(patch.crates.is_none());
        assert!(full_alloc > 10000 && delta_alloc < 20);
        assert_eq!(full.unwrap().tracks.len(), MAX_TRACKS);
        let grid = crate::beatgrid::BeatGrid::new(120., std::time::Duration::ZERO).unwrap();
        library.set_grid(&path, Some(grid)).unwrap();
        library.acknowledge(patch.revision);
        let latest = library.changes();
        assert_eq!(latest.tracks.len(), 1);
        assert_eq!(latest.tracks[0].grid, Some(grid));
        assert!(latest.tracks[0].hot_cues.slots()[0].is_some());
        let crate_id = library.create_crate("New crate").unwrap();
        library.acknowledge(latest.revision);
        let remaining = library.changes();
        assert!(remaining.tracks.is_empty());
        assert_eq!(remaining.crates.unwrap().entries[0].0, crate_id);
        library.acknowledge(library.revision());
        assert!(!library.has_changes());
        println!("{MAX_TRACKS}-track snapshots: delta {delta_alloc} allocations {delta_time:?}; full {full_alloc} allocations {full_time:?}");
    }
    #[test]
    fn indexed_selection_matches_visible_scope_and_avoids_building_large_views() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        let size = 100_000;
        library.insert((0..size).map(|i| dir.path().join(format!("track-{i:06}.wav"))));
        assert!(library.view_cache.borrow().is_none());
        let allocations = crate::looping::counted_allocations(|| library.select(size));
        assert_eq!(allocations, 0);
        assert_eq!(library.selected_id(), size);
        assert!(library
            .selected_path()
            .unwrap()
            .ends_with("track-099999.wav"));
        assert!(library.view_cache.borrow().is_none());
        library.set_query("track-099999".into());
        assert_eq!(library.selected_id(), size);
        assert!(library.view_cache.borrow().is_none());
        library.set_query("track-000001".into());
        assert_eq!(library.selected_id(), -1);
        assert!(library.selected_path().is_none());
        assert!(library.view_cache.borrow().is_none());
        let crate_id = library.create_crate("Subset").unwrap();
        library
            .add_paths_to_crate(
                crate_id,
                &[
                    dir.path().join("track-000001.wav"),
                    dir.path().join("track-099999.wav"),
                ],
            )
            .unwrap();
        for scope in [0, crate_id] {
            library.select_crate(scope).unwrap();
            for query in ["", "track-000001", "track-099999", "missing"] {
                library.set_query(query.into());
                let visible: HashSet<i32> =
                    library.visible().iter().map(|track| track.id).collect();
                for id in [-1, 0, 1, 2, 99_999, 100_000, 100_001] {
                    library.select(id);
                    assert_eq!(
                        library.selected_id(),
                        if visible.contains(&id) { id } else { -1 },
                        "scope {scope}, query {query}, id {id}"
                    );
                }
            }
        }
        library.select_crate(0).unwrap();
        library.set_query("track-000001".into());
        library.select(2);
        assert_eq!(library.selected_id(), 2);
        library.set_query("absent".into());
        assert_eq!(library.selected_id(), -1);
        println!(
            "100,000-track direct selection: {allocations} allocations before view construction"
        );
    }

    #[test]
    fn normalized_library_search_matches_previous_filter_and_sort_semantics() {
        fn reference(library: &Library) -> Vec<i32> {
            let members = library.scope_members();
            let mut tracks: Vec<_> = library
                .tracks
                .iter()
                .filter(|track| {
                    (library.active_crate == 0
                        || members.is_some_and(|set| set.contains(&track.id)))
                        && (library.query.is_empty()
                            || track.metadata.title.to_lowercase().contains(&library.query)
                            || track
                                .metadata
                                .artist
                                .to_lowercase()
                                .contains(&library.query)
                            || track.metadata.album.to_lowercase().contains(&library.query)
                            || track.name.to_lowercase().contains(&library.query)
                            || track
                                .path
                                .to_string_lossy()
                                .to_lowercase()
                                .contains(&library.query))
                })
                .collect();
            tracks.sort_by_cached_key(|track| {
                (
                    match library.sort_field {
                        1 => track.format.clone(),
                        2 => track.path.to_string_lossy().to_lowercase(),
                        3 => track.metadata.artist.to_lowercase(),
                        4 => track.metadata.album.to_lowercase(),
                        5 => String::new(),
                        _ => track.display_title().to_lowercase(),
                    },
                    if library.sort_field == 5 {
                        track.metadata.duration_ms
                    } else {
                        None
                    },
                    track.id,
                )
            });
            if library.descending {
                tracks.reverse();
            }
            if library.sort_field == 5 {
                // Unknown durations remain last in both directions.
                tracks.sort_by_key(|track| track.metadata.duration_ms.is_none());
            }
            tracks.into_iter().map(|track| track.id).collect()
        }
        fn compare(library: &mut Library) {
            for query in ["", "MÜSICA", "İ", "alpha", "日本", "absent"] {
                library.set_query(query.into());
                for field in 0..=5 {
                    for _ in 0..2 {
                        library.sort(field);
                        let projection = library.search_projection();
                        assert_eq!(
                            projection.search(&library.search_spec(7)),
                            reference(library),
                            "background projection query {query}, field {field}, descending {}",
                            library.descending
                        );
                        assert_eq!(
                            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
                            reference(library),
                            "query {query}, field {field}, descending {}",
                            library.descending
                        );
                    }
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            "Éclair.wav",
            "Straße.mp3",
            "İstanbul.wav",
            "Alpha.WAV",
            "日本.mp3",
        ]
        .map(|name| dir.path().join(name));
        let mut library = Library::default();
        library.insert(paths.clone());
        for (i, path) in paths.iter().enumerate() {
            let metadata = crate::track_metadata::TrackMetadata {
                title: ["Música", "", "İzmir", "alpha", "音楽"][i].into(),
                artist: ["Ártist", "zeta", "İPEK", "BETA", "日本"][i].into(),
                album: ["LATE", "MÚSICA", "First", "", "alpha"][i].into(),
                duration_ms: [Some(1000), None, Some(5000), Some(1000), None][i],
                scanned: true,
                ..Default::default()
            };
            library.set_metadata(path, metadata);
        }
        let crate_id = library.create_crate("Subset").unwrap();
        library
            .add_paths_to_crate(
                crate_id,
                &[paths[0].clone(), paths[2].clone(), paths[4].clone()],
            )
            .unwrap();
        compare(&mut library);
        library.select_crate(crate_id).unwrap();
        compare(&mut library);
        let catalog = library.catalog();
        let mut restored = Library::restore(catalog).unwrap();
        restored.select_crate(crate_id).unwrap();
        compare(&mut restored);
        restored.set_metadata(
            &paths[0],
            crate::track_metadata::TrackMetadata {
                title: "REPLACED 日本".into(),
                scanned: true,
                ..Default::default()
            },
        );
        compare(&mut restored);
    }

    #[test]
    fn cached_library_view_reuses_order_and_invalidates_on_query_sort_metadata_and_crates() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        let size = 10_000;
        library.insert((0..size).map(|i| dir.path().join(format!("track-{i:05}.wav"))));
        let cold = crate::looping::counted_allocations(|| {
            std::hint::black_box(library.visible());
        });
        let cached = crate::looping::counted_allocations(|| {
            std::hint::black_box(library.visible());
        });
        assert!(cold < 100);
        assert!(cached <= 2);
        println!("10,000-track view: cold {cold} allocations; cached {cached}");
        assert_eq!(library.visible()[0].id, 1);
        library.set_query(" TRACK-00001 ".into());
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2]
        );
        library.set_query(String::new());
        library.sort(0);
        assert_eq!(library.visible()[0].id, size as i32);
        library.sort(0);
        let metadata = crate::track_metadata::TrackMetadata {
            title: "AAA first".into(),
            ..Default::default()
        };
        library.set_metadata(&dir.path().join("track-09999.wav"), metadata);
        assert_eq!(library.visible()[0].id, size as i32);
        library.set_query("AAA".into());
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![size as i32]
        );
        library.set_query(String::new());
        let crate_id = library.create_crate("Set").unwrap();
        let first = dir.path().join("track-00000.wav");
        let second = dir.path().join("track-00001.wav");
        library
            .add_paths_to_crate(crate_id, std::slice::from_ref(&first))
            .unwrap();
        library.select_crate(crate_id).unwrap();
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1]
        );
        library.add_paths_to_crate(crate_id, &[second]).unwrap();
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
        library.select(1);
        assert!(library.remove_selected_from_crate().unwrap());
        assert_eq!(
            library.visible().iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2]
        );
        library.delete_crate(crate_id).unwrap();
        assert_eq!(library.active_crate(), 0);
        assert_eq!(library.visible().len(), size);
        library.insert([dir.path().join("new.wav")]);
        assert_eq!(library.visible().len(), size + 1);
    }

    #[test]
    fn membership_deltas_survive_inflight_ack_and_coalesce_without_catalog_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("a.wav"), dir.path().join("b.wav")];
        let mut library = Library::default();
        assert_eq!(library.insert(paths.clone()), 2);
        let id = library.create_crate("Set").unwrap();
        library.acknowledge(library.revision());
        assert_eq!(library.add_paths_to_crate(id, &paths[..1]).unwrap(), 1);
        let inflight = library.changes();
        assert!(inflight.crates.is_none());
        assert_eq!(inflight.memberships, vec![(id, 1, true)]);
        library.select_crate(id).unwrap();
        library.select(1);
        assert!(library.remove_selected_from_crate().unwrap());
        assert_eq!(library.add_paths_to_crate(id, &paths[1..]).unwrap(), 1);
        library.acknowledge(inflight.revision);
        let latest = library.changes();
        assert!(latest.crates.is_none());
        assert_eq!(latest.memberships, vec![(id, 1, false), (id, 2, true)]);
        library.acknowledge(latest.revision);
        assert!(!library.has_changes());
        assert_eq!(library.add_paths_to_crate(id, &paths[1..]).unwrap(), 0);
        assert!(!library.has_changes());
        library.delete_crate(id).unwrap();
        let deleted = library.changes();
        assert!(deleted.crates.is_some());
        assert!(deleted.memberships.is_empty());
    }

    #[test]
    fn stable_identity_survives_sort_and_filter_never_loads_a_hidden_selection() {
        let mut library = Library::default();
        assert_eq!(
            library.insert([
                PathBuf::from("/music/Beta.wav"),
                PathBuf::from("/music/Alpha.mp3")
            ]),
            2
        );
        assert_eq!(library.insert([PathBuf::from("/music/Beta.wav")]), 0);
        library.select(1);
        library.sort(0);
        assert_eq!(
            library.selected_path(),
            Some(PathBuf::from("/music/Beta.wav"))
        );
        library.set_query("ALPHA".into());
        assert_eq!(library.visible().len(), 1);
        assert_eq!(library.selected_id(), -1);
        library.select(1);
        assert!(library.selected_path().is_none());
        library.select(2);
        assert!(library.selected_path().unwrap().ends_with("Alpha.mp3"));
        library.set_query("not found".into());
        assert!(library.visible().is_empty());
    }
    #[test]
    fn import_rejects_missing_unsupported_and_directory_entries() {
        let wav = crate::test_support::wav_file(1, 100);
        let other = crate::test_support::TempFile::new("txt", b"not music");
        let batch = inspect_paths(vec![
            wav.path().into(),
            other.path().into(),
            PathBuf::from("missing.wav"),
            std::env::temp_dir(),
        ]);
        assert_eq!(batch.paths.len(), 1);
        assert_eq!(batch.rejected, 3);
        let mut library = Library::default();
        library.insert(batch.paths);
        assert_eq!(library.len(), 1);
    }
    #[test]
    fn folder_import_recursively_finds_supported_audio_and_counts_skipped_files() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("nested").join("deeper");
        std::fs::create_dir_all(&nested).unwrap();
        let wav = crate::test_support::wav_file(1, 100);
        let audio_path = nested.join("track.wav");
        std::fs::copy(wav.path(), &audio_path).unwrap();
        std::fs::write(root.path().join("notes.txt"), b"not audio").unwrap();
        std::fs::write(nested.join("._sidecar.wav"), [0, 5, 22, 7, 0, 1, 0, 0]).unwrap();

        let batch = inspect_directory_cancellable(
            root.path(),
            &crate::cancellation::Cancellation::default(),
        )
        .unwrap();

        assert_eq!(
            batch.paths,
            vec![std::fs::canonicalize(audio_path).unwrap()]
        );
        assert_eq!(batch.metadata.len(), 1);
        assert_eq!(batch.rejected, 2);
    }

    #[test]
    fn folder_import_requires_a_directory_and_enforces_supported_file_limit() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("not-a-folder.txt");
        std::fs::write(&file, b"not a folder").unwrap();
        let cancel = crate::cancellation::Cancellation::default();
        assert!(matches!(
            inspect_directory_cancellable(&file, &cancel),
            Err(error) if error.contains("Select a folder")
        ));
        assert!(matches!(
            inspect_directory_cancellable(&root.path().join("missing"), &cancel),
            Err(error) if error.contains("Cannot open library folder")
        ));

        for index in 0..=MAX_IMPORT {
            std::fs::write(root.path().join(format!("{index:04}.wav")), []).unwrap();
        }
        assert!(matches!(
            inspect_directory_cancellable(root.path(), &cancel),
            Err(error) if error.contains("more than 5000 supported audio files")
        ));
    }
    #[test]
    fn import_filters_apple_double_signatures_without_rejecting_audio_names() {
        let dir = tempfile::tempdir().unwrap();
        let wav = crate::test_support::wav_file(1, 100);
        let audio = dir.path().join("._real.wav");
        std::fs::copy(wav.path(), &audio).unwrap();
        let mut paths = vec![audio.clone()];
        for (name, bytes) in [
            ("._sidecar.m4a", &[0, 5, 22, 7, 0, 2, 0, 0][..]),
            ("renamed.mp3", &[0, 5, 22, 7, 0, 1, 0, 0][..]),
            ("._short.m4a", &[0, 5, 22, 7][..]),
            ("._unknown.m4a", &[0, 5, 22, 7, 0, 3, 0, 0][..]),
            ("._ordinary.m4a", b"ordinary".as_slice()),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            paths.push(path);
        }
        let batch = inspect_paths(paths);
        assert_eq!(batch.rejected, 2);
        assert_eq!(batch.paths.len(), 4);
        assert_eq!(batch.metadata.len(), 4);
        assert_eq!(batch.paths[0], std::fs::canonicalize(&audio).unwrap());
        assert!(batch.metadata[0].1.error.is_none());
        assert!(batch.metadata[1..].iter().all(|(_, m)| m.error.is_some()));
        assert_eq!(
            std::fs::read(&audio).unwrap(),
            std::fs::read(wav.path()).unwrap()
        );
    }
    #[test]
    fn crate_filter_composes_with_search_and_removal_retains_global_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::default();
        library.insert([dir.path().join("Alpha.wav"), dir.path().join("Beta.mp3")]);
        let crate_id = library.create_crate("Set").unwrap();
        library.select(1);
        library.add_selected_to_crate(crate_id).unwrap();
        library.select(2);
        library.select_crate(crate_id).unwrap();
        assert_eq!(library.selected_id(), -1);
        assert_eq!(library.visible().len(), 1);
        library.set_query("beta".into());
        assert!(library.visible().is_empty());
        library.set_query(String::new());
        library.select(1);
        library.remove_selected_from_crate().unwrap();
        assert_eq!(library.selected_id(), -1);
        assert!(library.visible().is_empty());
        assert_eq!(library.len(), 2);
        library.delete_crate(crate_id).unwrap();
        assert_eq!(library.active_crate(), 0);
        assert_eq!(library.visible().len(), 2);
        assert!(library.catalog().validate().is_ok());
    }
}
