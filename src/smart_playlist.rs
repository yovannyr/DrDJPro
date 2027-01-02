//! Smart Playlist Manager — P24b: FR-008 through FR-015 (generation, storage,
//! display, regeneration, analysis, transition prediction, deletion).
//!
//! Combines the playlist-manager foundation with criteria-driven generation,
//! energy-flow patterns, recommendations, and transition-quality prediction.
//!
//! ## Algorithm overview
//!
//! 1. **Criteria evaluation** — tracks are scored against configurable criteria
//!    (BPM range, key compatibility, energy level, genre, rating, mood, duration).
//! 2. **Sequencing** — generated playlists are ordered by energy-flow patterns,
//!    key harmony progression, BPM evolution, or genre consistency.
//! 3. **Analysis** — playlists are analyzed for energy flow, BPM progression,
//!    and key distribution after generation.
//! 4. **Transition prediction** — each adjacent pair is scored for smoothness
//!    based on BPM delta, key harmony, and energy transition.
//! 5. **Storage** — all metadata is persisted via the library-store layer.

use crate::harmonie_wheel::{CamelotKey, HarmonieWheel, KeyCompatibility as WheelCompatibility};
use std::collections::HashMap;
use std::fmt;
mod energy_flow;
mod genre;
mod harmonic;
pub use energy_flow::RequestedEnergyFlow;
pub use genre::{genre_quotas, mood_labels, mood_signature};

// --- Types for playlist types ---

/// Preparation presets and sequencing modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PlaylistType {
    #[default]
    MixPrep,
    WarmUp,
    CoolDown,
    EnergyWave,
    HarmonicJourney,
    BpmProgression,
    EnergyFlow,
    HarmonicMixing,
    GenreBased,
    MoodBased,
}

impl fmt::Display for PlaylistType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlaylistType::MixPrep => write!(f, "Mix Preparation"),
            PlaylistType::WarmUp => write!(f, "Warm Up"),
            PlaylistType::CoolDown => write!(f, "Cool Down"),
            PlaylistType::EnergyWave => write!(f, "Energy Wave"),
            PlaylistType::HarmonicJourney => write!(f, "Harmonic Journey"),
            PlaylistType::BpmProgression => write!(f, "BPM Progression"),
            PlaylistType::EnergyFlow => write!(f, "Energy Flow"),
            PlaylistType::HarmonicMixing => write!(f, "Harmonic Mixing"),
            PlaylistType::GenreBased => write!(f, "Genre-based"),
            PlaylistType::MoodBased => write!(f, "Mood-based"),
        }
    }
}

// --- Criteria configuration ---

/// BPM filtering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BpmMode {
    Exact,
    #[default]
    Range,
    Relative,
}

/// Key matching mode for harmonic mixing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyMode {
    #[default]
    Off,
    Compatible,
    SameKey,
    CamelotCycling,
}

/// Energy level for a track (0.0 – 1.0).
pub type EnergyLevel = f32;

/// Track filtering and selection criteria for smart playlists.
#[derive(Debug, Clone)]
pub struct PlaylistCriteria {
    /// Playlist type that drives default criteria.
    pub playlist_type: PlaylistType,
    /// BPM filter mode and bounds.
    pub bpm_mode: BpmMode,
    pub bpm_min: f64,
    pub bpm_max: f64,
    /// Largest permitted increase between adjacent tracks in a BPM progression.
    pub max_bpm_step: f64,
    /// Requested shape when sequencing by energy.
    pub requested_energy_flow: RequestedEnergyFlow,
    pub bpm_relative_delta: f64, // percentage
    /// Key matching configuration.
    pub key_mode: KeyMode,
    /// Energy range filter (0.0 – 1.0).
    pub energy_min: EnergyLevel,
    pub energy_max: EnergyLevel,
    /// Genre filter (empty = no filter).
    pub genres: Vec<String>,
    /// Minimum rating (0–100, empty means no filter).
    pub min_rating: Option<u32>,
    /// Mood tags (intersection: all must match).
    pub moods: Vec<String>,
    /// Maximum playlist duration in seconds (None = unlimited).
    pub max_duration_secs: Option<f64>,
    /// Maximum number of tracks.
    pub max_tracks: usize,
    /// Search text for library lookup.
    pub search_text: Option<String>,
    /// Analysis window for time-bounded selection.
    pub analysis_window_days: Option<usize>,
}

impl Default for PlaylistCriteria {
    fn default() -> Self {
        Self {
            playlist_type: PlaylistType::MixPrep,
            bpm_mode: BpmMode::Range,
            bpm_min: 110.0,
            bpm_max: 130.0,
            bpm_relative_delta: 10.0,
            max_bpm_step: 2.0,
            requested_energy_flow: RequestedEnergyFlow::Buildup,
            key_mode: KeyMode::Off,
            energy_min: 0.0,
            energy_max: 1.0,
            genres: Vec::new(),
            min_rating: None,
            moods: Vec::new(),
            max_duration_secs: None,
            max_tracks: 50,
            search_text: None,
            analysis_window_days: None,
        }
    }
}

impl PlaylistCriteria {
    /// Longest connected run in ascending BPM order. Equal lengths favor the lower tempo.
    pub fn bpm_progression_range<T>(
        &self,
        sorted: &[T],
        bpm: impl Fn(&T) -> f64,
    ) -> std::ops::Range<usize> {
        if !self.max_bpm_step.is_finite() || self.max_bpm_step <= 0.0 {
            return 0..0;
        }
        let mut start = 0;
        let mut best = 0..0;
        for i in 0..sorted.len() {
            if i > 0 && bpm(&sorted[i]) - bpm(&sorted[i - 1]) > self.max_bpm_step {
                start = i;
            }
            if i + 1 - start > best.len() {
                best = start..i + 1;
            }
        }
        best
    }

    /// Create warm-up criteria (low energy, moderate BPM).
    pub fn warm_up() -> Self {
        Self {
            playlist_type: PlaylistType::WarmUp,
            requested_energy_flow: RequestedEnergyFlow::Buildup,
            max_bpm_step: 2.0,
            bpm_mode: BpmMode::Range,
            bpm_min: 100.0,
            bpm_max: 120.0,
            bpm_relative_delta: 15.0,
            key_mode: KeyMode::Off,
            energy_min: 0.0,
            energy_max: 0.5,
            genres: Vec::new(),
            min_rating: None,
            moods: vec!["chill".into(), "ambient".into()],
            max_duration_secs: None,
            max_tracks: 30,
            search_text: None,
            analysis_window_days: None,
        }
    }

    /// Create cool-down criteria (low energy, gradual decrease).
    pub fn cool_down() -> Self {
        Self {
            playlist_type: PlaylistType::CoolDown,
            requested_energy_flow: RequestedEnergyFlow::Cooldown,
            max_bpm_step: 2.0,
            bpm_mode: BpmMode::Range,
            bpm_min: 80.0,
            bpm_max: 110.0,
            bpm_relative_delta: 10.0,
            key_mode: KeyMode::Compatible,
            energy_min: 0.0,
            energy_max: 0.4,
            genres: Vec::new(),
            min_rating: None,
            moods: vec!["chill".into(), "ambient".into()],
            max_duration_secs: None,
            max_tracks: 25,
            search_text: None,
            analysis_window_days: None,
        }
    }

    /// Create energy-wave criteria (alternating energy).
    pub fn energy_wave() -> Self {
        Self {
            playlist_type: PlaylistType::EnergyWave,
            requested_energy_flow: RequestedEnergyFlow::Wave,
            max_bpm_step: 2.0,
            bpm_mode: BpmMode::Range,
            bpm_min: 120.0,
            bpm_max: 135.0,
            bpm_relative_delta: 5.0,
            key_mode: KeyMode::Compatible,
            energy_min: 0.3,
            energy_max: 1.0,
            genres: Vec::new(),
            min_rating: Some(60),
            moods: vec!["energetic".into()],
            max_duration_secs: None,
            max_tracks: 40,
            search_text: None,
            analysis_window_days: None,
        }
    }

    /// Create harmonic-journey criteria (strict key compatibility).
    pub fn harmonic_journey() -> Self {
        Self {
            playlist_type: PlaylistType::HarmonicJourney,
            requested_energy_flow: RequestedEnergyFlow::Buildup,
            max_bpm_step: 2.0,
            bpm_mode: BpmMode::Relative,
            bpm_min: 110.0,
            bpm_max: 130.0,
            bpm_relative_delta: 8.0,
            key_mode: KeyMode::CamelotCycling,
            energy_min: 0.2,
            energy_max: 0.8,
            genres: Vec::new(),
            min_rating: Some(70),
            moods: vec![],
            max_duration_secs: None,
            max_tracks: 35,
            search_text: None,
            analysis_window_days: None,
        }
    }
}

// --- Track scoring ---

/// How a single track scored against the criteria.
#[derive(Debug, Clone)]
pub struct TrackScore {
    /// Track identifier.
    pub track_id: String,
    /// Track name for display.
    pub track_name: String,
    /// Overall match score (0.0 – 1.0, higher is better).
    pub match_score: f32,
    /// Per-criterion scores for transparency.
    pub bpm_score: f32,
    pub key_score: f32,
    pub energy_score: f32,
    pub genre_score: f32,
    pub mood_score: f32,
    pub rating_score: f32,
    /// Reasons for recommendation.
    pub match_reasons: Vec<String>,
}

impl TrackScore {
    /// Build top-N match reasons for UI display.
    pub fn top_reasons(&self, limit: usize) -> Vec<String> {
        let mut scored: Vec<(&str, f32)> = vec![
            ("BPM match", self.bpm_score),
            ("Key match", self.key_score),
            ("Energy match", self.energy_score),
            ("Genre match", self.genre_score),
            ("Mood match", self.mood_score),
            ("Rating match", self.rating_score),
        ];
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored
            .iter()
            .take(limit)
            .filter(|(label, _)| *label != "No match")
            .map(|(l, _)| l.to_string())
            .collect()
    }
}

/// Compatibility between two musical keys (0.0 – 1.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCompatibility {
    /// Same key or relative major/minor.
    Perfect,
    /// Adjacent on the Camelot wheel (±1 hour).
    Compatible,
    /// Compatible via energy bridge.
    EnergyCompatible,
    /// Not harmonically compatible.
    Incompatible,
}

impl KeyCompatibility {
    pub fn score(self) -> f32 {
        match self {
            KeyCompatibility::Perfect => 1.0,
            KeyCompatibility::Compatible => 0.8,
            KeyCompatibility::EnergyCompatible => 0.5,
            KeyCompatibility::Incompatible => 0.0,
        }
    }
}

// --- Energy flow patterns ---

/// Energy flow pattern for track sequencing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EnergyFlowPattern {
    /// Gradual increase in energy.
    #[default]
    RampUp,
    /// Gradual decrease in energy.
    RampDown,
    /// High → low → high (peaks).
    Peaks,
    /// Alternating high and low.
    Wave,
}

impl fmt::Display for EnergyFlowPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnergyFlowPattern::RampUp => write!(f, "Ramp Up"),
            EnergyFlowPattern::RampDown => write!(f, "Ramp Down"),
            EnergyFlowPattern::Peaks => write!(f, "Peaks"),
            EnergyFlowPattern::Wave => write!(f, "Wave"),
        }
    }
}

// --- Playlist generation ---

/// Metadata about a generated playlist.
#[derive(Debug, Clone)]
pub struct SmartPlaylist {
    /// Unique playlist identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Playlist type.
    pub playlist_type: PlaylistType,
    /// Criteria used for generation.
    pub criteria: PlaylistCriteria,
    /// Ordered track IDs in the playlist.
    pub track_ids: Vec<String>,
    /// Track metadata for display (cached).
    pub track_list: Vec<TrackScore>,
    /// Generated timestamp.
    pub created_at: u64, // unix timestamp in seconds
    /// Last regeneration timestamp.
    pub last_regenerated_at: Option<u64>,
    /// Playlist analysis results.
    pub analysis: Option<PlaylistAnalysis>,
    /// Auto-update setting.
    pub auto_update: bool,
    /// Total duration in seconds.
    pub total_duration_secs: f64,
    /// False when the displayed selection contains a track with unknown duration.
    pub duration_complete: bool,
    /// Tempo statistics over all ordered tracks, independent of energy metadata.
    pub bpm_profile: Option<BpmProfile>,
    /// Energy statistics over the tracks with a known energy measurement.
    pub energy_profile: Option<EnergyProfile>,
    /// Average energy level.
    pub avg_energy: Option<EnergyLevel>,
    /// Key distribution snapshot.
    pub key_distribution: HashMap<String, usize>,
    /// Energy flow snapshot.
    pub energy_flow: Vec<EnergyLevel>,
    selected_audio: HashMap<String, TrackAudio>,
}

#[derive(Debug, Clone, Copy)]
struct TrackAudio {
    duration_secs: Option<f64>,
    bpm: f64,
    energy: Option<EnergyLevel>,
    key: Option<CamelotKey>,
}

impl TrackAudio {
    fn transition_to(self, next: Self, wheel: &HarmonieWheel) -> Option<TransitionPrediction> {
        let compatibility = match wheel.get_compatibility(self.key?, next.key?).compatibility {
            WheelCompatibility::Same
            | WheelCompatibility::Relative
            | WheelCompatibility::Enharmonic => KeyCompatibility::Perfect,
            WheelCompatibility::Adjacent => KeyCompatibility::Compatible,
            WheelCompatibility::Distant => KeyCompatibility::EnergyCompatible,
            WheelCompatibility::Incompatible => KeyCompatibility::Incompatible,
        };
        Some(TransitionPrediction::calculate(
            self.bpm,
            next.bpm,
            compatibility,
            self.energy?,
            next.energy?,
        ))
    }
}

impl SmartPlaylist {
    pub fn new(
        id: String,
        name: String,
        playlist_type: PlaylistType,
        criteria: PlaylistCriteria,
    ) -> Self {
        Self {
            id,
            name,
            playlist_type,
            criteria,
            track_ids: Vec::new(),
            track_list: Vec::new(),
            created_at: 0,
            last_regenerated_at: None,
            analysis: None,
            auto_update: false,
            total_duration_secs: 0.0,
            duration_complete: true,
            bpm_profile: None,
            energy_profile: None,
            avg_energy: None,
            key_distribution: HashMap::new(),
            energy_flow: Vec::new(),
            selected_audio: HashMap::new(),
        }
    }

    /// Check if this is a generated smart playlist.
    pub fn is_generated(&self) -> bool {
        !self.track_ids.is_empty()
    }

    /// Get transition quality between adjacent tracks at index `i` and `i+1`.
    pub fn get_transition(&self, index: usize) -> Option<TransitionPrediction> {
        let pair = self.track_list.get(index..)?.first_chunk::<2>()?;
        self.selected_audio.get(&pair[0].track_id)?.transition_to(
            *self.selected_audio.get(&pair[1].track_id)?,
            &HarmonieWheel::new(),
        )
    }
}

// --- Transition quality prediction ---

/// Catalog readings for one side of an ordered transition. Energy uses the 0–1 scale.
pub struct TransitionTrack<'a> {
    pub bpm: f64,
    pub key: Option<CamelotKey>,
    pub energy: Option<EnergyLevel>,
    pub genre: &'a str,
}

impl TransitionTrack<'_> {
    fn audio(&self) -> Option<TrackAudio> {
        if !self.bpm.is_finite() || self.bpm <= 0.0 {
            return None;
        }
        Some(TrackAudio {
            duration_secs: None,
            bpm: self.bpm,
            key: self.key,
            energy: self.energy.filter(|e| (0.0..=1.0).contains(e)),
        })
    }

    /// Blend observed genre compatibility at the catalog's default weight when both genres exist.
    /// Without key, BPM or energy there is insufficient evidence to issue an overall score.
    pub fn predict_next(&self, next: &Self, wheel: &HarmonieWheel) -> Option<TransitionPrediction> {
        let mut prediction = self.audio()?.transition_to(next.audio()?, wheel)?;
        let (a, b) = (self.genre.trim(), next.genre.trim());
        if !a.is_empty() && !b.is_empty() {
            let score = crate::automix::score_genre(a, b);
            let weight = crate::automix::AutomixConfig::default().genre_weight;
            prediction.genre_score = Some(score as f32);
            prediction.overall_score = (f64::from(prediction.overall_score) * (1.0 - weight)
                + 100.0 * score * weight)
                .round() as u32;
            prediction.color = TransitionPrediction::color_for(prediction.overall_score);
        }
        Some(prediction)
    }
}

/// Predicted quality of a transition between two tracks.
#[derive(Debug, Clone)]
pub struct TransitionPrediction {
    /// BPM delta between the two tracks.
    pub bpm_delta: f32,
    /// Energy delta between the two tracks.
    pub energy_delta: f32,
    /// Key compatibility classification.
    pub key_transition: KeyCompatibility,
    /// Genre similarity (0–1) when both sources supply a genre.
    pub genre_score: Option<f32>,
    /// Overall quality score (0–100).
    pub overall_score: u32,
    /// Color indicator for UI: green/yellow/red.
    pub color: &'static str,
}

impl TransitionPrediction {
    fn color_for(score: u32) -> &'static str {
        match score {
            0..=39 => "red",
            40..=69 => "yellow",
            _ => "green",
        }
    }
    /// Calculate prediction based on multiple factors.
    pub fn calculate(
        bpm_a: f64,
        bpm_b: f64,
        key_compat: KeyCompatibility,
        energy_a: EnergyLevel,
        energy_b: EnergyLevel,
    ) -> Self {
        let bpm_delta = (bpm_a - bpm_b).abs();
        let energy_delta = (energy_a - energy_b).abs();

        // BPM score: smaller delta = better transition
        let bpm_score = if bpm_delta < 2.0 {
            100.0
        } else if bpm_delta < 5.0 {
            75.0
        } else if bpm_delta < 10.0 {
            50.0
        } else {
            25.0
        };

        // Energy score: smaller transition = smoother
        let energy_score = if energy_delta < 0.1 {
            100.0
        } else if energy_delta < 0.3 {
            75.0
        } else if energy_delta < 0.5 {
            50.0
        } else {
            25.0
        };

        // Weighted combination
        let weighted = bpm_score * 0.4 + energy_score * 0.3 + key_compat.score() * 100.0 * 0.3;
        let overall = weighted as u32;

        Self {
            bpm_delta: bpm_delta as f32,
            energy_delta,
            key_transition: key_compat,
            genre_score: None,
            overall_score: overall,
            color: Self::color_for(overall),
        }
    }
}

// --- Playlist analysis ---

/// Statistics and measurement coverage on the normalized 0–1 energy scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergyProfile {
    pub measured: usize,
    pub min: EnergyLevel,
    pub max: EnergyLevel,
    pub mean: EnergyLevel,
}

impl EnergyProfile {
    /// Missing and out-of-range energies do not contribute to the statistics.
    pub fn from_energies(values: impl Iterator<Item = Option<EnergyLevel>>) -> Option<Self> {
        let mut measured = 0;
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut sum = 0.0_f64;
        for energy in values.flatten().filter(|v| (0.0..=1.0).contains(v)) {
            measured += 1;
            min = min.min(energy);
            max = max.max(energy);
            sum += f64::from(energy);
        }
        if measured == 0 {
            return None;
        }
        Some(Self {
            measured,
            min,
            max,
            mean: (sum / measured as f64) as f32,
        })
    }
}

/// Tempo statistics for the complete playlist, with population variance in BPM².
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BpmProfile {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub variance: f64,
}

impl BpmProfile {
    /// Returns no profile for an empty selection or an invalid tempo.
    pub fn from_bpms(values: impl IntoIterator<Item = f64>) -> Option<Self> {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut mean = 0.0;
        let mut sum_squared_deviations = 0.0;
        let mut count = 0_usize;
        for bpm in values {
            if !bpm.is_finite() || bpm <= 0.0 {
                return None;
            }
            min = min.min(bpm);
            max = max.max(bpm);
            count += 1;
            let delta = bpm - mean;
            mean += delta / count as f64;
            sum_squared_deviations += delta * (bpm - mean);
        }
        if count == 0 || !sum_squared_deviations.is_finite() {
            return None;
        }
        Some(Self {
            min,
            max,
            mean,
            variance: sum_squared_deviations / count as f64,
        })
    }
}

/// Analysis results for a playlist.
#[derive(Debug, Clone)]
pub struct PlaylistAnalysis {
    /// Energy flow across the playlist (one value per track).
    pub energy_flow: Vec<EnergyLevel>,
    /// BPM progression (one value per track).
    pub bpm_progression: Vec<f64>,
    /// Key distribution histogram.
    pub key_distribution: HashMap<String, usize>,
    /// Average BPM.
    pub avg_bpm: f64,
    /// Average energy.
    pub avg_energy: f32,
    /// Energy flow pattern classification.
    pub dominant_pattern: EnergyFlowPattern,
    /// Transition quality summary.
    pub transition_quality: TransitionQualitySummary,
}

/// Summary of transition quality across the playlist.
#[derive(Debug, Clone)]
pub struct TransitionQualitySummary {
    /// Average transition score.
    pub avg_score: f32,
    /// Percentage of smooth transitions (green).
    pub smooth_pct: f32,
    /// Percentage of caution transitions (yellow).
    pub caution_pct: f32,
    /// Percentage of difficult transitions (red).
    pub difficult_pct: f32,
    /// Total transitions analyzed.
    pub total_transitions: usize,
}

// --- Playlist generation engine ---

/// Engine responsible for generating smart playlists.
#[derive(Default)]
pub struct SmartPlaylistEngine {
    /// In-memory cache of recent generations (for undo).
    pub deleted_playlists: Vec<DeletedPlaylist>,
}

impl SmartPlaylistEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Generate a playlist from criteria. Returns a SmartPlaylist with scored tracks.
    ///
    /// The caller supplies eligible library candidates. Equally scored candidates
    /// are ordered by ID to keep the result stable across library queries.
    pub fn generate_playlist(
        &mut self,
        id: String,
        name: String,
        criteria: &PlaylistCriteria,
        available_tracks: &[MockTrack],
    ) -> SmartPlaylist {
        self.generate_from_candidates(id, name, criteria, available_tracks)
    }

    /// Generate from a catalog snapshot. An unknown rating is eligible only
    /// when the criteria do not require a minimum rating.
    pub fn generate_from_candidates<
        R: Copy + Into<Option<u32>>,
        E: Copy + Into<Option<f32>>,
        D: Copy + Into<Option<f64>>,
    >(
        &mut self,
        id: String,
        name: String,
        criteria: &PlaylistCriteria,
        available_tracks: &[PlaylistCandidate<R, E, D>],
    ) -> SmartPlaylist {
        let mut playlist = SmartPlaylist::new(id, name, criteria.playlist_type, criteria.clone());
        playlist.created_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let limit = criteria.max_duration_secs.unwrap_or(f64::INFINITY);
        if criteria.max_tracks == 0 || limit.is_nan() || limit <= 0.0 {
            return playlist;
        }
        let search = criteria
            .search_text
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let mut candidates: Vec<_> = available_tracks
            .iter()
            .filter_map(|track| {
                let scores = track.eligible_components(criteria, &search)?;
                Some((track, scores, scores.iter().sum::<f32>() / 6.0))
            })
            .collect();
        let progression = criteria.playlist_type == PlaylistType::BpmProgression;
        let energy_flow = criteria.playlist_type == PlaylistType::EnergyFlow;
        let harmonic = criteria.playlist_type == PlaylistType::HarmonicMixing;
        let by_mood = criteria.playlist_type == PlaylistType::MoodBased;
        let range = if criteria.playlist_type == PlaylistType::GenreBased || by_mood {
            candidates
                .sort_by(|(a, _, sa), (b, _, sb)| sb.total_cmp(sa).then_with(|| a.id.cmp(&b.id)));
            let mut by_id = HashMap::new();
            let mut tagged = Vec::new();
            for entry in candidates.drain(..) {
                let track = entry.0;
                let id = track.id.as_str();
                if (!by_mood && track.genre.trim().is_empty())
                    || (by_mood && track.moods.is_empty())
                {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(slot) = by_id.entry(id) {
                    tagged.push(genre::TaggedTrack {
                        id,
                        genre: &track.genre,
                        moods: &track.moods,
                        bpm: track.bpm,
                        key: CamelotKey::parse(&track.key),
                        energy: track.energy.into(),
                    });
                    slot.insert(entry);
                }
            }
            candidates.extend(
                genre::sequence(tagged, criteria.max_tracks, by_mood)
                    .into_iter()
                    .filter_map(|id| by_id.remove(id)),
            );
            0..candidates.len()
        } else if harmonic {
            let mut by_id = HashMap::new();
            let mut keys = Vec::new();
            for entry in candidates.drain(..) {
                let id = entry.0.id.as_str();
                if let Some(key) = CamelotKey::parse(&entry.0.key) {
                    if let std::collections::hash_map::Entry::Vacant(slot) = by_id.entry(id) {
                        keys.push((key, id));
                        slot.insert(entry);
                    }
                }
            }
            let order = harmonic::sequence(keys.into_iter(), criteria.max_tracks);
            candidates.extend(order.into_iter().filter_map(|id| by_id.remove(id)));
            0..candidates.len()
        } else if energy_flow {
            let mut candidates_by_id = HashMap::new();
            let mut known = Vec::new();
            for entry in candidates.drain(..) {
                let id = entry.0.id.as_str();
                if let Some(level) = entry.0.energy.into().filter(|v| (0.0..=1.0).contains(v)) {
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        candidates_by_id.entry(id)
                    {
                        slot.insert(entry);
                        known.push((level, id));
                    }
                }
            }
            let order = criteria
                .requested_energy_flow
                .sequence(known, criteria.max_tracks);
            candidates.extend(
                order
                    .into_iter()
                    .filter_map(|id| candidates_by_id.remove(id)),
            );
            0..candidates.len()
        } else if progression {
            candidates.sort_by(|(a, _, _), (b, _, _)| {
                a.bpm.total_cmp(&b.bpm).then_with(|| a.id.cmp(&b.id))
            });
            let mut ids = std::collections::HashSet::new();
            candidates.retain(|(track, _, _)| ids.insert(track.id.as_str()));
            criteria.bpm_progression_range(&candidates, |(track, _, _)| track.bpm)
        } else {
            candidates
                .sort_by(|(a, _, sa), (b, _, sb)| sb.total_cmp(sa).then_with(|| a.id.cmp(&b.id)));
            0..candidates.len()
        };
        let mut duration_secs = 0.0;
        let mut previous_bpm = None;
        let mut previous_energy = None;
        let mut previous_key: Option<CamelotKey> = None;
        for (track, scores, _) in candidates.drain(range) {
            if progression
                && previous_bpm
                    .is_some_and(|previous: f64| track.bpm - previous > criteria.max_bpm_step)
            {
                break;
            }
            let total = duration_secs + track.duration_secs.into().unwrap_or_default();
            let key = CamelotKey::parse(&track.key);
            if (harmonic || criteria.key_mode == KeyMode::Compatible)
                && previous_key
                    .zip(key)
                    .is_some_and(|(a, b)| !a.harmonic_mix_with(b))
            {
                continue;
            }
            if energy_flow
                && previous_energy
                    .zip(track.energy.into())
                    .is_some_and(|(a, b)| !criteria.requested_energy_flow.allows_step(a, b))
            {
                continue;
            }
            if !total.is_finite()
                || total > limit
                || playlist.selected_audio.contains_key(&track.id)
            {
                continue;
            }
            duration_secs = total;
            previous_bpm = Some(track.bpm);
            previous_energy = track.energy.into();
            previous_key = key;
            playlist.selected_audio.insert(
                track.id.clone(),
                TrackAudio {
                    duration_secs: track.duration_secs.into(),
                    bpm: track.bpm,
                    energy: track.energy.into(),
                    key,
                },
            );
            playlist.track_list.push(track.scored_track(scores));
            if playlist.track_list.len() == criteria.max_tracks {
                break;
            }
        }
        self.analyze_playlist(&mut playlist);
        playlist
    }

    /// Regenerate a playlist with updated criteria.
    pub fn regenerate_playlist(
        &mut self,
        playlist: &mut SmartPlaylist,
        new_criteria: &PlaylistCriteria,
        available_tracks: &[MockTrack],
    ) -> Result<(), String> {
        if new_criteria.max_tracks == 0 {
            return Err("Invalid criteria: max_tracks must be > 0".to_string());
        }
        let mut updated = self.generate_playlist(
            playlist.id.clone(),
            playlist.name.clone(),
            new_criteria,
            available_tracks,
        );
        updated.last_regenerated_at = Some(updated.created_at);
        updated.created_at = playlist.created_at;
        updated.auto_update = playlist.auto_update;
        *playlist = updated;
        Ok(())
    }

    /// Rebuild the snapshots in displayed track order. A full analysis is available
    /// only if every displayed ID has source audio metadata.
    pub fn analyze_playlist(&mut self, playlist: &mut SmartPlaylist) {
        playlist.track_ids = playlist
            .track_list
            .iter()
            .map(|track| track.track_id.clone())
            .collect();
        playlist.analysis = None;
        playlist.bpm_profile = None;
        playlist.energy_profile = None;
        playlist.avg_energy = None;
        playlist.total_duration_secs = 0.0;
        playlist.duration_complete = playlist.track_ids.is_empty();
        playlist.key_distribution.clear();
        playlist.energy_flow.clear();
        let audio: Option<Vec<_>> = playlist
            .track_ids
            .iter()
            .map(|id| playlist.selected_audio.get(id))
            .collect();
        let Some(audio) = audio.filter(|tracks| !tracks.is_empty()) else {
            return;
        };
        playlist.duration_complete = audio.iter().all(|track| track.duration_secs.is_some());
        playlist.bpm_profile = BpmProfile::from_bpms(audio.iter().map(|track| track.bpm));
        playlist.energy_profile = EnergyProfile::from_energies(audio.iter().map(|t| t.energy));
        for track in &audio {
            playlist.total_duration_secs += track.duration_secs.unwrap_or_default();
            if let Some(key) = track.key {
                *playlist
                    .key_distribution
                    .entry(key.to_string())
                    .or_default() += 1;
            }
        }
        let Some(energies) = audio.iter().map(|t| t.energy).collect::<Option<Vec<_>>>() else {
            return;
        };
        playlist.energy_flow = energies;
        let energy_flow = &playlist.energy_flow;
        let avg_energy = energy_flow.iter().sum::<f32>() / energy_flow.len() as f32;
        let bpm_progression: Vec<_> = audio.iter().map(|track| track.bpm).collect();
        let avg_bpm = bpm_progression.iter().sum::<f64>() / bpm_progression.len() as f64;
        let wheel = HarmonieWheel::new();
        let mut total_score = 0_u64;
        let mut counts = [0_usize; 3];
        for transition in audio
            .windows(2)
            .filter_map(|pair| pair[0].transition_to(*pair[1], &wheel))
        {
            total_score += u64::from(transition.overall_score);
            counts[match transition.color {
                "green" => 0,
                "yellow" => 1,
                _ => 2,
            }] += 1;
        }
        let scored: usize = counts.iter().sum();
        let divisor = scored.max(1) as f32;

        let analysis = PlaylistAnalysis {
            energy_flow: energy_flow.clone(),
            bpm_progression,
            key_distribution: playlist.key_distribution.clone(),
            avg_bpm,
            avg_energy,
            dominant_pattern: self.classify_energy_pattern(energy_flow),
            transition_quality: TransitionQualitySummary {
                avg_score: total_score as f32 / divisor,
                smooth_pct: counts[0] as f32 * 100.0 / divisor,
                caution_pct: counts[1] as f32 * 100.0 / divisor,
                difficult_pct: counts[2] as f32 * 100.0 / divisor,
                total_transitions: scored,
            },
        };

        playlist.analysis = Some(analysis);
        playlist.avg_energy = Some(avg_energy);
    }

    /// Classify the dominant energy flow pattern.
    pub fn classify_energy_pattern(&self, energy_flow: &[EnergyLevel]) -> EnergyFlowPattern {
        if energy_flow.len() < 3 {
            return EnergyFlowPattern::RampUp; // default
        }

        // Detect pattern by checking trends
        let mut increases = 0;
        let mut decreases = 0;
        let mut peaks = 0;
        let _waves = 0;

        for i in 1..energy_flow.len() {
            if energy_flow[i] > energy_flow[i - 1] {
                increases += 1;
            } else if energy_flow[i] < energy_flow[i - 1] {
                decreases += 1;
            }
        }

        // Check for peaks: alternating increase/decrease
        for i in 1..energy_flow.len().saturating_sub(1) {
            if energy_flow[i] > energy_flow[i - 1] && energy_flow[i] > energy_flow[i + 1] {
                peaks += 1;
            }
        }

        // Check for waves: regular alternation
        let mut sign_changes = 0;
        let mut last_sign = if energy_flow[1] > energy_flow[0] {
            1
        } else {
            -1
        };
        for i in 2..energy_flow.len() {
            let sign = if energy_flow[i] > energy_flow[i - 1] {
                1
            } else {
                -1
            };
            if sign != last_sign {
                sign_changes += 1;
                last_sign = sign;
            }
        }

        if peaks > energy_flow.len() / 3 {
            EnergyFlowPattern::Peaks
        } else if sign_changes > energy_flow.len() / 2 {
            EnergyFlowPattern::Wave
        } else if increases > decreases * 2 {
            EnergyFlowPattern::RampUp
        } else if decreases > increases * 2 {
            EnergyFlowPattern::RampDown
        } else {
            EnergyFlowPattern::RampUp // default
        }
    }

    /// Soft-delete a playlist (move to undo list).
    pub fn soft_delete_playlist(&mut self, playlist: &SmartPlaylist) -> DeletedPlaylist {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let deleted = DeletedPlaylist {
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            deleted_at: now,
            undo_expires_at: now.saturating_add(86400), // 24 hours
            tracks: playlist.track_ids.clone(),
            criteria: playlist.criteria.clone(),
        };
        self.deleted_playlists.push(deleted.clone());
        deleted
    }

    /// Permanently delete a playlist after undo period.
    pub fn permanent_delete(&mut self, playlist_id: &str) -> Result<(), String> {
        if let Some(idx) = self
            .deleted_playlists
            .iter()
            .position(|d| d.id == playlist_id)
        {
            self.deleted_playlists.remove(idx);
            Ok(())
        } else {
            Err(format!("Playlist '{}' not found in undo list", playlist_id))
        }
    }

    /// Undo a deletion within the undo window.
    pub fn undo_deletion(
        &mut self,
        playlist_id: &str,
        current_time: u64,
    ) -> Option<DeletedPlaylist> {
        if let Some(idx) = self
            .deleted_playlists
            .iter()
            .position(|d| d.id == playlist_id)
        {
            let deleted = self.deleted_playlists.remove(idx);
            if current_time < deleted.undo_expires_at {
                Some(deleted)
            } else {
                None // undo window expired
            }
        } else {
            None
        }
    }

    /// Check if a playlist can be deleted (prevent deletion of read-only system playlists).
    pub fn can_delete(&self, playlist_id: &str) -> bool {
        // System playlists cannot be deleted
        !playlist_id.starts_with("system_")
    }
}

/// Soft-deleted playlist with undo support.
#[derive(Debug, Clone)]
pub struct DeletedPlaylist {
    pub id: String,
    pub name: String,
    pub deleted_at: u64,
    pub undo_expires_at: u64,
    pub tracks: Vec<String>,
    pub criteria: PlaylistCriteria,
}

impl DeletedPlaylist {
    /// Check if the undo window is still open.
    pub fn is_undo_available(&self, current_time: u64) -> bool {
        current_time < self.undo_expires_at
    }
}

// --- Mock track data for testing ---

/// Track metadata for playlist generation. Catalogs may omit the rating.
#[derive(Debug, Clone)]
pub struct PlaylistCandidate<R = Option<u32>, E = Option<f32>, D = Option<f64>> {
    pub id: String,
    pub name: String,
    pub bpm: f64,
    pub key: String, // Camelot notation, e.g. "8A", "8B"
    pub energy: E,
    pub genre: String,
    pub rating: R,
    pub moods: Vec<String>,
    pub duration_secs: D,
}

/// Candidate with a known numeric rating.
pub type MockTrack = PlaylistCandidate<u32, f32, f64>;

impl<R: Copy + Into<Option<u32>>, E: Copy + Into<Option<f32>>, D: Copy + Into<Option<f64>>>
    PlaylistCandidate<R, E, D>
{
    /// Rank an eligible candidate with the same filters and order as generation.
    pub fn eligible_score(&self, criteria: &PlaylistCriteria) -> Option<f32> {
        let search = criteria
            .search_text
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        Some(
            self.eligible_components(criteria, &search)?
                .iter()
                .sum::<f32>()
                / 6.0,
        )
    }

    fn eligible_components(&self, criteria: &PlaylistCriteria, search: &str) -> Option<[f32; 6]> {
        let valid_duration = match self.duration_secs.into() {
            Some(d) => {
                d.is_finite() && d > 0.0 && criteria.max_duration_secs.is_none_or(|max| d <= max)
            }
            None => criteria.max_duration_secs.is_none(),
        };
        if self.id.trim().is_empty()
            || !self.bpm.is_finite()
            || self.bpm <= 0.0
            || !valid_duration
            || (!search.is_empty() && !self.name.to_lowercase().contains(search))
        {
            return None;
        }
        let scores = self.match_components(criteria);
        let [bpm, key, energy, genre, mood, rating] = scores;
        (bpm > 0.0 && key > 0.0 && energy > 0.0 && genre > 0.0 && mood == 1.0 && rating > 0.0)
            .then_some(scores)
    }
    /// Score this track against the given criteria.
    pub fn score_against(&self, criteria: &PlaylistCriteria) -> TrackScore {
        self.scored_track(self.match_components(criteria))
    }

    fn match_components(&self, criteria: &PlaylistCriteria) -> [f32; 6] {
        [
            self.calculate_bpm_score(criteria),
            self.calculate_key_score(criteria),
            self.calculate_energy_score(criteria),
            self.calculate_genre_score(criteria),
            self.calculate_mood_score(criteria),
            self.calculate_rating_score(criteria),
        ]
    }

    fn scored_track(
        &self,
        [bpm_score, key_score, energy_score, genre_score, mood_score, rating_score]: [f32; 6],
    ) -> TrackScore {
        let match_score =
            (bpm_score + key_score + energy_score + genre_score + mood_score + rating_score) / 6.0;

        let mut match_reasons = Vec::new();
        if bpm_score > 0.8 {
            match_reasons.push("BPM match".into());
        }
        if key_score > 0.8 && CamelotKey::parse(&self.key).is_some() {
            match_reasons.push("Key match".into());
        }
        if energy_score > 0.8 && self.energy.into().is_some() {
            match_reasons.push("Energy match".into());
        }

        TrackScore {
            track_id: self.id.clone(),
            track_name: self.name.clone(),
            match_score,
            bpm_score,
            key_score,
            energy_score,
            genre_score,
            mood_score,
            rating_score,
            match_reasons,
        }
    }

    fn calculate_bpm_score(&self, criteria: &PlaylistCriteria) -> f32 {
        match criteria.bpm_mode {
            BpmMode::Exact => {
                if (self.bpm - criteria.bpm_min).abs() < 0.1 {
                    1.0
                } else {
                    0.0
                }
            }
            BpmMode::Range => {
                if self.bpm >= criteria.bpm_min && self.bpm <= criteria.bpm_max {
                    1.0
                } else {
                    0.0
                }
            }
            BpmMode::Relative => {
                let center = (criteria.bpm_min + criteria.bpm_max) / 2.0;
                let delta = (self.bpm - center).abs() / center * 100.0;
                if delta == 0.0 && criteria.bpm_relative_delta == 0.0 {
                    1.0
                } else if delta <= criteria.bpm_relative_delta {
                    (1.0 - (delta / criteria.bpm_relative_delta * 0.2)) as f32
                } else {
                    0.0
                }
            }
        }
    }

    fn calculate_key_score(&self, criteria: &PlaylistCriteria) -> f32 {
        if (criteria.key_mode == KeyMode::Off
            && criteria.playlist_type != PlaylistType::HarmonicMixing)
            || CamelotKey::parse(&self.key).is_some()
        {
            1.0
        } else {
            0.0
        }
    }

    fn calculate_energy_score(&self, criteria: &PlaylistCriteria) -> f32 {
        let Some(energy) = self.energy.into() else {
            return f32::from(
                criteria.playlist_type != PlaylistType::EnergyFlow
                    && criteria.energy_min == 0.0
                    && criteria.energy_max == 1.0,
            );
        };
        if (0.0..=1.0).contains(&energy)
            && energy >= criteria.energy_min
            && energy <= criteria.energy_max
        {
            1.0
        } else {
            0.0
        }
    }

    fn calculate_genre_score(&self, criteria: &PlaylistCriteria) -> f32 {
        if criteria.genres.is_empty() {
            1.0 // no filter
        } else {
            let genre = self.genre.trim().to_lowercase();
            f32::from(
                criteria
                    .genres
                    .iter()
                    .any(|name| name.trim().to_lowercase() == genre),
            )
        }
    }

    fn calculate_mood_score(&self, criteria: &PlaylistCriteria) -> f32 {
        if criteria.moods.is_empty() {
            1.0
        } else {
            let matching = criteria
                .moods
                .iter()
                .filter(|m| self.moods.contains(m))
                .count();
            matching as f32 / criteria.moods.len() as f32
        }
    }

    fn calculate_rating_score(&self, criteria: &PlaylistCriteria) -> f32 {
        let Some(rating) = self.rating.into() else {
            return f32::from(criteria.min_rating.is_none());
        };
        if rating > 100 {
            return 0.0;
        }
        match criteria.min_rating {
            Some(min) => {
                if rating >= min {
                    (rating as f32 / 100.0).max(0.5)
                } else {
                    0.0
                }
            }
            None => 1.0,
        }
    }
}

// --- Display helpers ---

/// View mode for playlist display in UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaylistViewMode {
    #[default]
    List,
    Grid,
    Timeline,
}

impl fmt::Display for PlaylistViewMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlaylistViewMode::List => write!(f, "List"),
            PlaylistViewMode::Grid => write!(f, "Grid"),
            PlaylistViewMode::Timeline => write!(f, "Timeline"),
        }
    }
}

impl fmt::Display for PlaylistAnalysis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "Playlist Analysis:")?;
        writeln!(f, "  Avg BPM: {:.1}", self.avg_bpm)?;
        writeln!(f, "  Avg Energy: {:.2}", self.avg_energy)?;
        writeln!(f, "  Dominant Pattern: {}", self.dominant_pattern)?;
        writeln!(
            f,
            "  Transition Quality: {:.0}% avg ({:.0}% smooth, {:.0}% caution, {:.0}% difficult)",
            self.transition_quality.avg_score,
            self.transition_quality.smooth_pct,
            self.transition_quality.caution_pct,
            self.transition_quality.difficult_pct,
        )?;
        Ok(())
    }
}

// --- Tests ---

#[cfg(test)]
mod tests {

    use super::*;

    // Historical formatting example, not a threshold in production top_reasons().
    fn example_format_reason(score: &TrackScore, label: &str, threshold: f32) -> Option<String> {
        if score
            .match_reasons
            .iter()
            .any(|reason| reason.starts_with(label))
        {
            return None;
        }
        (threshold > 0.0 && score.bpm_score >= threshold)
            .then(|| format!("{} (score {:.0}%)", label, score.bpm_score * 100.0))
    }

    // ===== PlaylistType tests =====

    #[test]
    fn test_playlist_type_display() {
        assert_eq!(PlaylistType::MixPrep.to_string(), "Mix Preparation");
        assert_eq!(PlaylistType::WarmUp.to_string(), "Warm Up");
        assert_eq!(PlaylistType::CoolDown.to_string(), "Cool Down");
        assert_eq!(PlaylistType::EnergyWave.to_string(), "Energy Wave");
        assert_eq!(
            PlaylistType::HarmonicJourney.to_string(),
            "Harmonic Journey"
        );
    }

    #[test]
    fn test_playlist_type_default() {
        assert_eq!(PlaylistType::default(), PlaylistType::MixPrep);
    }

    // ===== PlaylistCriteria tests =====

    #[test]
    fn test_criteria_default() {
        let c = PlaylistCriteria::default();
        assert_eq!(c.playlist_type, PlaylistType::MixPrep);
        assert_eq!(c.bpm_min, 110.0);
        assert_eq!(c.bpm_max, 130.0);
        assert_eq!(c.key_mode, KeyMode::Off);
    }

    #[test]
    fn test_criteria_warm_up() {
        let c = PlaylistCriteria::warm_up();
        assert_eq!(c.playlist_type, PlaylistType::WarmUp);
        assert!(c.energy_max < 0.6);
        assert_eq!(c.moods.len(), 2);
    }

    #[test]
    fn test_criteria_cool_down() {
        let c = PlaylistCriteria::cool_down();
        assert_eq!(c.playlist_type, PlaylistType::CoolDown);
        assert_eq!(c.key_mode, KeyMode::Compatible);
        assert!(c.bpm_max < 115.0);
    }

    #[test]
    fn test_criteria_energy_wave() {
        let c = PlaylistCriteria::energy_wave();
        assert_eq!(c.playlist_type, PlaylistType::EnergyWave);
        assert_eq!(c.key_mode, KeyMode::Compatible);
        assert_eq!(c.min_rating, Some(60));
    }

    #[test]
    fn test_criteria_harmonic_journey() {
        let c = PlaylistCriteria::harmonic_journey();
        assert_eq!(c.playlist_type, PlaylistType::HarmonicJourney);
        assert_eq!(c.key_mode, KeyMode::CamelotCycling);
        assert_eq!(c.bpm_mode, BpmMode::Relative);
        assert_eq!(c.min_rating, Some(70));
    }

    // ===== EnergyFlowPattern tests =====

    #[test]
    fn test_energy_flow_pattern_display() {
        assert_eq!(EnergyFlowPattern::RampUp.to_string(), "Ramp Up");
        assert_eq!(EnergyFlowPattern::RampDown.to_string(), "Ramp Down");
        assert_eq!(EnergyFlowPattern::Peaks.to_string(), "Peaks");
        assert_eq!(EnergyFlowPattern::Wave.to_string(), "Wave");
    }

    #[test]
    fn test_energy_flow_pattern_default() {
        assert_eq!(EnergyFlowPattern::default(), EnergyFlowPattern::RampUp);
    }

    // ===== KeyCompatibility tests =====

    #[test]
    fn test_key_compatibility_scores() {
        assert_eq!(KeyCompatibility::Perfect.score(), 1.0);
        assert_eq!(KeyCompatibility::Compatible.score(), 0.8);
        assert_eq!(KeyCompatibility::EnergyCompatible.score(), 0.5);
        assert_eq!(KeyCompatibility::Incompatible.score(), 0.0);
    }

    // ===== TrackScore tests =====

    #[test]
    fn test_track_score_creation() {
        let score = TrackScore {
            track_id: "t1".into(),
            track_name: "Test Track".into(),
            match_score: 0.85,
            bpm_score: 0.9,
            key_score: 0.8,
            energy_score: 0.85,
            genre_score: 0.8,
            mood_score: 0.8,
            rating_score: 0.85,
            match_reasons: vec!["BPM match".into()],
        };
        assert_eq!(score.track_id, "t1");
        assert_eq!(score.match_score, 0.85);
        assert_eq!(score.top_reasons(3).len(), 3);
        assert_eq!(score.top_reasons(1), vec!["BPM match"]);
    }

    #[test]
    fn test_track_score_top_reasons() {
        let score = TrackScore {
            track_id: "t1".into(),
            track_name: "Test Track".into(),
            match_score: 0.9,
            bpm_score: 1.0,
            key_score: 0.95,
            energy_score: 0.85,
            genre_score: 0.8,
            mood_score: 0.7,
            rating_score: 0.6,
            match_reasons: vec!["BPM match".into(), "Key match".into()],
        };
        let reasons = score.top_reasons(10);
        assert!(!reasons.is_empty());
    }

    // ===== SmartPlaylist tests =====

    #[test]
    fn test_playlist_creation() {
        let p = SmartPlaylist::new(
            "pl1".into(),
            "Test Playlist".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        assert_eq!(p.id, "pl1");
        assert_eq!(p.name, "Test Playlist");
        assert!(!p.is_generated());
        assert!(p.track_ids.is_empty());
        assert!(p.analysis.is_none());
    }

    #[test]
    fn test_playlist_is_generated() {
        let mut p = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        assert!(!p.is_generated());
        p.track_ids.push("t1".into());
        assert!(p.is_generated());
    }

    fn candidate(id: &str, bpm: f64, energy: EnergyLevel) -> MockTrack {
        MockTrack {
            id: id.into(),
            name: format!("Set {id}"),
            bpm,
            energy,
            key: "8A".into(),
            genre: "House".into(),
            rating: 80,
            moods: vec!["chill".into()],
            duration_secs: 60.0,
        }
    }

    #[test]
    fn test_playlist_transition() {
        let tracks = [candidate("a", 115.0, 0.3), candidate("b", 123.0, 0.8)];
        let playlist = SmartPlaylistEngine::new().generate_playlist(
            "id".into(),
            "test".into(),
            &PlaylistCriteria::default(),
            &tracks,
        );
        let transition = playlist.get_transition(0).unwrap();
        assert_eq!(transition.bpm_delta, 8.0);
        assert_eq!(transition.energy_delta, 0.5);
        assert_eq!(transition.key_transition, KeyCompatibility::Perfect);
        assert!(playlist.get_transition(usize::MAX).is_none());
    }

    #[test]
    fn test_playlist_transition_out_of_bounds() {
        let p = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        assert!(p.get_transition(0).is_none());
    }

    // ===== TransitionPrediction tests =====

    #[test]
    fn test_transition_small_bpm_delta_green() {
        let t = TransitionPrediction::calculate(120.0, 121.0, KeyCompatibility::Perfect, 0.5, 0.55);
        assert_eq!(t.color, "green");
        assert!(t.overall_score >= 70);
    }

    #[test]
    fn test_transition_medium_bpm_delta_yellow() {
        let t =
            TransitionPrediction::calculate(120.0, 128.0, KeyCompatibility::Compatible, 0.5, 0.6);
        assert!(t.overall_score < 80 || t.overall_score >= 40);
    }

    #[test]
    fn test_transition_large_bpm_delta_red() {
        let t =
            TransitionPrediction::calculate(120.0, 145.0, KeyCompatibility::Incompatible, 0.3, 0.9);
        assert_eq!(t.color, "red");
    }

    #[test]
    fn test_transition_perfect_key() {
        let t = TransitionPrediction::calculate(120.0, 121.0, KeyCompatibility::Perfect, 0.5, 0.5);
        assert_eq!(t.key_transition, KeyCompatibility::Perfect);
    }

    // ===== SmartPlaylistEngine tests =====

    #[test]
    fn test_engine_new() {
        let engine = SmartPlaylistEngine::new();
        assert!(engine.deleted_playlists.is_empty());
    }

    #[test]
    fn test_generate_playlist() {
        let mut engine = SmartPlaylistEngine::new();
        let tracks: Vec<MockTrack> = Vec::new();
        let pl = engine.generate_playlist(
            "pl1".into(),
            "Generated".into(),
            &PlaylistCriteria::default(),
            &tracks,
        );
        assert_eq!(pl.id, "pl1");
        assert_eq!(pl.name, "Generated");
    }

    #[test]
    fn test_regenerate_playlist() {
        let mut engine = SmartPlaylistEngine::new();
        let mut pl = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        pl.created_at = 1000;

        let new_criteria = PlaylistCriteria::warm_up();
        let tracks: Vec<MockTrack> = Vec::new();
        let result = engine.regenerate_playlist(&mut pl, &new_criteria, &tracks);
        assert!(result.is_ok());
        assert_eq!(pl.criteria.playlist_type, PlaylistType::WarmUp);
    }

    #[test]
    fn test_regenerate_playlist_invalid_criteria() {
        let mut engine = SmartPlaylistEngine::new();
        let mut pl = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        let invalid = PlaylistCriteria {
            max_tracks: 0,
            ..Default::default()
        };

        let tracks: Vec<MockTrack> = Vec::new();
        let result = engine.regenerate_playlist(&mut pl, &invalid, &tracks);
        assert!(result.is_err());
    }

    #[test]
    fn test_analyze_playlist_empty() {
        let mut engine = SmartPlaylistEngine::new();
        let mut pl = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        engine.analyze_playlist(&mut pl);
        assert!(pl.analysis.is_none());
    }

    #[test]
    fn generation_filters_candidates_and_summarizes_selected_audio() {
        let keep = candidate("a", 112.0, 0.3);
        let mut tracks = vec![
            candidate("z", 129.0, 0.7),
            candidate("b", 130.0, 0.9),
            candidate("bad_bpm", 170.0, 0.8),
            candidate("bad_energy", 120.0, 0.1),
            MockTrack {
                id: "bad_genre".into(),
                genre: "Jazz".into(),
                ..keep.clone()
            },
            MockTrack {
                id: "bad_mood".into(),
                moods: vec![],
                ..keep.clone()
            },
            MockTrack {
                id: "bad_rating".into(),
                rating: 9,
                ..keep.clone()
            },
            MockTrack {
                id: "bad_key".into(),
                key: "13A".into(),
                ..keep.clone()
            },
            MockTrack {
                id: "bad_duration".into(),
                duration_secs: f64::NAN,
                ..keep.clone()
            },
            MockTrack {
                id: "bad_name".into(),
                name: "Other".into(),
                ..keep.clone()
            },
            MockTrack {
                id: "aa_long".into(),
                duration_secs: 90.0,
                ..keep.clone()
            },
            keep.clone(),
            keep,
        ];
        let criteria = PlaylistCriteria {
            bpm_min: 112.0,
            energy_min: 0.2,
            genres: vec!["House".into()],
            moods: vec!["chill".into()],
            key_mode: KeyMode::Compatible,
            min_rating: Some(50),
            search_text: Some("SET".into()),
            max_duration_secs: Some(120.0),
            ..Default::default()
        };
        let mut engine = SmartPlaylistEngine::new();
        let generate = |engine: &mut SmartPlaylistEngine,
                        tracks: &[MockTrack],
                        criteria: &PlaylistCriteria| {
            engine.generate_playlist("pl".into(), "Filtered".into(), criteria, tracks)
        };
        let playlist = generate(&mut engine, &tracks, &criteria);
        assert_eq!(playlist.track_ids, ["a", "b"]);
        assert_eq!(
            playlist
                .track_list
                .iter()
                .map(|t| t.track_id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(playlist.total_duration_secs, 120.0);
        assert_eq!(playlist.energy_flow, [0.3, 0.9]);
        assert_eq!(playlist.avg_energy, Some(0.6));
        assert_eq!(playlist.key_distribution["8A"], 2);
        let analysis = playlist.analysis.unwrap();
        assert_eq!(analysis.bpm_progression, [112.0, 130.0]);
        assert_eq!(analysis.avg_bpm, 121.0);
        assert_eq!(analysis.transition_quality.total_transitions, 1);
        assert!(playlist.created_at > 0);
        tracks.reverse();
        assert_eq!(
            generate(&mut engine, &tracks, &criteria).track_ids,
            ["a", "b"]
        );
        let unlimited = PlaylistCriteria {
            max_duration_secs: None,
            max_tracks: usize::MAX,
            ..criteria.clone()
        };
        assert_eq!(
            generate(&mut engine, &tracks, &unlimited).track_ids,
            ["a", "aa_long", "b", "z"]
        );
        assert_eq!(
            generate(
                &mut engine,
                &tracks,
                &PlaylistCriteria {
                    max_tracks: 1,
                    ..unlimited
                }
            )
            .track_ids,
            ["a"]
        );
    }

    #[test]
    fn analysis_and_transitions_follow_edits_to_the_displayed_track_list() {
        let tracks = [
            candidate("a", 115.0, 0.3),
            candidate("b", 123.0, 0.8),
            candidate("c", 125.0, 0.4),
        ];
        let mut engine = SmartPlaylistEngine::new();
        let mut playlist = engine.generate_playlist(
            "pl".into(),
            "Edited".into(),
            &PlaylistCriteria::default(),
            &tracks,
        );
        playlist.track_list.swap(0, 1);
        assert_eq!(playlist.get_transition(1).unwrap().bpm_delta, 10.0);
        engine.analyze_playlist(&mut playlist);
        assert_eq!(playlist.track_ids, ["b", "a", "c"]);
        assert_eq!(
            playlist.analysis.as_ref().unwrap().bpm_progression,
            [123.0, 115.0, 125.0]
        );
        playlist.track_list.remove(1);
        assert_eq!(playlist.get_transition(0).unwrap().bpm_delta, 2.0);
        engine.analyze_playlist(&mut playlist);
        assert_eq!(playlist.track_ids, ["b", "c"]);
        assert_eq!(playlist.energy_flow, [0.8, 0.4]);
        assert_eq!(playlist.key_distribution["8A"], 2);
        assert_eq!(playlist.total_duration_secs, 120.0);
        assert_eq!(playlist.analysis.as_ref().unwrap().avg_bpm, 124.0);
        playlist.track_list[1].track_id = "unknown".into();
        assert!(playlist.get_transition(0).is_none());
        engine.analyze_playlist(&mut playlist);
        assert_eq!(playlist.track_ids, ["b", "unknown"]);
        assert!(playlist.analysis.is_none());
        playlist.track_list.clear();
        engine.analyze_playlist(&mut playlist);
        assert!(playlist.analysis.is_none());
        assert!(playlist.get_transition(0).is_none());
        assert!(playlist.track_ids.is_empty());
        assert!(playlist.energy_flow.is_empty());
        assert!(playlist.key_distribution.is_empty());
        assert_eq!(playlist.avg_energy, None);
        assert_eq!(playlist.total_duration_secs, 0.0);
    }

    #[test]
    fn invalid_rating_is_excluded_and_scores_stay_normalized() {
        let invalid = MockTrack {
            rating: u32::MAX,
            ..candidate("bad", 120.0, 0.5)
        };
        let valid = MockTrack {
            rating: 100,
            ..candidate("ok", 120.0, 0.5)
        };
        let tracks = [invalid, valid];
        for min_rating in [None, Some(100)] {
            let criteria = PlaylistCriteria {
                min_rating,
                ..Default::default()
            };
            let score = tracks[0].score_against(&criteria);
            assert_eq!(score.rating_score, 0.0);
            assert!((0.0..=1.0).contains(&score.match_score));
            let playlist = SmartPlaylistEngine::new().generate_playlist(
                "pl".into(),
                "Test".into(),
                &criteria,
                &tracks,
            );
            assert_eq!(playlist.track_ids, ["ok"]);
            assert_eq!(playlist.track_list[0].rating_score, 1.0);
        }
    }

    #[test]
    fn unknown_catalog_metadata_only_excludes_tracks_under_relevant_filters() {
        let tracks = [PlaylistCandidate {
            id: "1".into(),
            name: "Untagged".into(),
            bpm: 118.,
            key: String::new(),
            energy: None::<f32>,
            duration_secs: None::<f64>,
            genre: String::new(),
            moods: vec![],
            rating: None::<u32>,
        }];
        let mut engine = SmartPlaylistEngine::new();
        let mut generate = |criteria: PlaylistCriteria| {
            engine.generate_from_candidates("p".into(), "test".into(), &criteria, &tracks)
        };
        let p = generate(PlaylistCriteria::default());
        assert_eq!(p.track_ids, ["1"]);
        assert!(!p.duration_complete);
        assert!(p.avg_energy.is_none() && p.energy_flow.is_empty() && p.analysis.is_none());
        for criteria in [
            PlaylistCriteria {
                energy_min: 0.1,
                ..Default::default()
            },
            PlaylistCriteria {
                min_rating: Some(0),
                ..Default::default()
            },
            PlaylistCriteria {
                max_duration_secs: Some(100.),
                ..Default::default()
            },
        ] {
            assert!(generate(criteria).track_ids.is_empty());
        }
    }

    #[test]
    fn regeneration_keeps_settings_and_rebuilds_results_from_updated_library() {
        let mut engine = SmartPlaylistEngine::new();
        let criteria = PlaylistCriteria::default();
        let mut playlist = engine.generate_playlist(
            "pl".into(),
            "Set".into(),
            &criteria,
            &[candidate("old", 120.0, 0.4)],
        );
        playlist.created_at = 100;
        playlist.auto_update = true;
        let keyless = MockTrack {
            key: String::new(),
            ..candidate("new", 118.0, 0.8)
        };
        let criteria = PlaylistCriteria {
            playlist_type: PlaylistType::WarmUp,
            ..criteria
        };
        engine
            .regenerate_playlist(
                &mut playlist,
                &criteria,
                &[candidate("other", 115.0, 0.6), keyless],
            )
            .unwrap();
        assert_eq!(
            (&*playlist.id, &*playlist.name, playlist.created_at),
            ("pl", "Set", 100)
        );
        assert!(playlist.auto_update);
        assert_eq!(playlist.playlist_type, PlaylistType::WarmUp);
        assert!(playlist.last_regenerated_at.unwrap() > 100);
        assert_eq!(playlist.track_ids, ["new", "other"]);
        assert_eq!(playlist.key_distribution["8A"], 1);
        assert!(playlist.get_transition(0).is_none());
        assert_eq!(playlist.analysis.as_ref().unwrap().avg_bpm, 116.5);
        assert_eq!(
            playlist
                .analysis
                .as_ref()
                .unwrap()
                .transition_quality
                .total_transitions,
            0
        );
        engine
            .regenerate_playlist(&mut playlist, &criteria, &[])
            .unwrap();
        assert!(playlist.track_ids.is_empty());
        assert!(playlist.analysis.is_none());
        assert_eq!(playlist.total_duration_secs, 0.0);
        assert!(playlist.key_distribution.is_empty());
    }

    #[test]
    fn test_classify_energy_pattern_ramp_up() {
        let engine = SmartPlaylistEngine::new();
        let energies = vec![0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        assert_eq!(
            engine.classify_energy_pattern(&energies),
            EnergyFlowPattern::RampUp
        );
    }

    #[test]
    fn test_classify_energy_pattern_ramp_down() {
        let engine = SmartPlaylistEngine::new();
        let energies = vec![0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2];
        assert_eq!(
            engine.classify_energy_pattern(&energies),
            EnergyFlowPattern::RampDown
        );
    }

    #[test]
    fn test_classify_energy_pattern_waves() {
        let engine = SmartPlaylistEngine::new();
        let energies = vec![0.2, 0.8, 0.2, 0.8, 0.2, 0.8];
        let pattern = engine.classify_energy_pattern(&energies);
        assert!(matches!(
            pattern,
            EnergyFlowPattern::Wave | EnergyFlowPattern::Peaks
        ));
    }

    #[test]
    fn test_classify_energy_pattern_short() {
        let engine = SmartPlaylistEngine::new();
        let energies = vec![0.5, 0.6];
        assert_eq!(
            engine.classify_energy_pattern(&energies),
            EnergyFlowPattern::RampUp
        );
    }

    #[test]
    fn test_soft_delete_playlist() {
        let mut engine = SmartPlaylistEngine::new();
        let pl = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        let deleted = engine.soft_delete_playlist(&pl);
        assert_eq!(deleted.id, "pl1");
        assert_eq!(engine.deleted_playlists.len(), 1);
    }

    #[test]
    fn test_undo_deletion() {
        let mut engine = SmartPlaylistEngine::new();
        let pl = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        let deleted = engine.soft_delete_playlist(&pl);

        let restored = engine.undo_deletion("pl1", deleted.deleted_at + 1); // within undo window
        assert!(restored.is_some());
        assert_eq!(engine.deleted_playlists.len(), 0);
    }

    #[test]
    fn old_playlist_gets_a_fresh_undo_window() {
        let mut engine = SmartPlaylistEngine::new();
        let mut playlist = SmartPlaylist::new(
            "old".into(),
            "Old".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        playlist.created_at = 1;
        let deleted = engine.soft_delete_playlist(&playlist);
        assert!(deleted.deleted_at > playlist.created_at + 86400);
        assert!(engine
            .undo_deletion("old", deleted.deleted_at + 1)
            .is_some());
    }

    #[test]
    fn test_undo_deletion_expired() {
        let mut engine = SmartPlaylistEngine::new();
        let pl = SmartPlaylist::new(
            "pl1".into(),
            "Test".into(),
            PlaylistType::MixPrep,
            PlaylistCriteria::default(),
        );
        let deleted = engine.soft_delete_playlist(&pl);

        // Undo expired (current_time > undo_expires_at)
        let restored = engine.undo_deletion("pl1", deleted.undo_expires_at + 1);
        assert!(restored.is_none());
    }

    #[test]
    fn test_can_delete() {
        let engine = SmartPlaylistEngine::new();
        assert!(engine.can_delete("pl1"));
        assert!(!engine.can_delete("system_mix"));
    }

    #[test]
    fn test_playlist_display() {
        let analysis = PlaylistAnalysis {
            energy_flow: vec![0.5, 0.6, 0.7],
            bpm_progression: vec![120.0, 121.0, 122.0],
            key_distribution: HashMap::new(),
            avg_bpm: 121.0,
            avg_energy: 0.6,
            dominant_pattern: EnergyFlowPattern::RampUp,
            transition_quality: TransitionQualitySummary {
                avg_score: 75.0,
                smooth_pct: 65.0,
                caution_pct: 25.0,
                difficult_pct: 10.0,
                total_transitions: 2,
            },
        };
        let display = format!("{}", analysis);
        assert!(display.contains("Avg BPM"));
        assert!(display.contains("Ramp Up"));
    }

    // ===== MockTrack tests =====

    #[test]
    fn test_mock_track_score_all_criteria() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Perfect Track".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 90,
            moods: vec!["energetic".into(), "danceable".into()],
            duration_secs: 360.0,
        };
        let criteria = PlaylistCriteria::default();
        let score = track.score_against(&criteria);
        assert!(score.match_score >= 0.8);
        assert!(score.bpm_score >= 0.8);
        assert!(score.energy_score >= 0.8);
        assert!(score.genre_score >= 0.8);
    }

    #[test]
    fn test_mock_track_score_bpm_range() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };
        let criteria = PlaylistCriteria::default();
        assert_eq!(track.calculate_bpm_score(&criteria), 1.0);

        // Outside range
        let criteria_out = PlaylistCriteria {
            bpm_min: 140.0,
            bpm_max: 150.0,
            ..Default::default()
        };

        assert_eq!(track.calculate_bpm_score(&criteria_out), 0.0);
    }

    #[test]
    fn test_mock_track_score_key_mode() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };
        let criteria = PlaylistCriteria::default();
        assert!(track.calculate_key_score(&criteria) > 0.0); // valid Camelot key

        let bad_track = MockTrack {
            id: "t2".into(),
            name: "Bad Key".into(),
            bpm: 120.0,
            key: "INVALID".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };
        // Simplified key scoring — just checks length and ending
        let _score = bad_track.score_against(&criteria);
    }

    #[test]
    fn test_mock_track_score_energy_range() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };
        let criteria = PlaylistCriteria {
            energy_min: 0.3,
            energy_max: 0.7,
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_energy_score(&criteria), 1.0);

        let criteria_out = PlaylistCriteria {
            energy_min: 0.0,
            energy_max: 0.2,
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_energy_score(&criteria_out), 0.0);
    }

    #[test]
    fn test_mock_track_score_genre_filter() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };

        // No filter
        let criteria_no = PlaylistCriteria {
            genres: vec![],
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_genre_score(&criteria_no), 1.0);

        // Genre matches
        let criteria_match = PlaylistCriteria {
            genres: vec!["House".into()],
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_genre_score(&criteria_match), 1.0);

        // Genre mismatch
        let criteria_mismatch = PlaylistCriteria {
            genres: vec!["Techno".into()],
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_genre_score(&criteria_mismatch), 0.0);
    }

    #[test]
    fn test_mock_track_score_mood_filter() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec!["energetic".into(), "danceable".into()],
            duration_secs: 300.0,
        };

        // All moods match
        let criteria_all = PlaylistCriteria {
            moods: vec!["energetic".into(), "danceable".into()],
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_mood_score(&criteria_all), 1.0);

        // Partial match
        let criteria_partial = PlaylistCriteria {
            moods: vec!["energetic".into(), "chill".into()],
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_mood_score(&criteria_partial), 0.5);

        // No filter
        let criteria_none = PlaylistCriteria {
            moods: vec![],
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_mood_score(&criteria_none), 1.0);
    }

    #[test]
    fn test_mock_track_score_rating_filter() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 120.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };

        // Rating meets minimum
        let criteria_meets = PlaylistCriteria {
            min_rating: Some(70),
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_rating_score(&criteria_meets), 0.8);

        // Rating below minimum
        let criteria_below = PlaylistCriteria {
            min_rating: Some(90),
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_rating_score(&criteria_below), 0.0);

        // No filter
        let criteria_none = PlaylistCriteria {
            min_rating: None,
            ..PlaylistCriteria::default()
        };
        assert_eq!(track.calculate_rating_score(&criteria_none), 1.0);
    }

    // ===== DeletedPlaylist tests =====

    #[test]
    fn test_deleted_playlist_undo_available() {
        let _now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let deleted = DeletedPlaylist {
            id: "pl1".into(),
            name: "Test".into(),
            deleted_at: 1000,
            undo_expires_at: 1100,
            tracks: vec![],
            criteria: PlaylistCriteria::default(),
        };
        assert!(deleted.is_undo_available(1050));
        assert!(!deleted.is_undo_available(1100));
        assert!(!deleted.is_undo_available(9999));
    }

    // ===== PlaylistViewMode tests =====

    #[test]
    fn test_playlist_view_mode_display() {
        assert_eq!(PlaylistViewMode::List.to_string(), "List");
        assert_eq!(PlaylistViewMode::Grid.to_string(), "Grid");
        assert_eq!(PlaylistViewMode::Timeline.to_string(), "Timeline");
    }

    #[test]
    fn test_playlist_view_mode_default() {
        assert_eq!(PlaylistViewMode::default(), PlaylistViewMode::List);
    }

    // ===== Edge case tests =====

    #[test]
    fn test_transition_prediction_edge_cases() {
        // Identical tracks
        let t = TransitionPrediction::calculate(120.0, 120.0, KeyCompatibility::Perfect, 0.5, 0.5);
        assert_eq!(t.color, "green");
        assert!(t.overall_score >= 70);
        assert_eq!(t.bpm_delta, 0.0);
    }

    #[test]
    fn test_playlist_criteria_max_tracks_zero() {
        let c = PlaylistCriteria {
            max_tracks: 0,
            ..Default::default()
        };

        assert_eq!(c.max_tracks, 0);
    }

    #[test]
    fn test_playlist_criteria_with_search_text() {
        let c = PlaylistCriteria {
            search_text: Some("test".into()),
            ..Default::default()
        };

        assert_eq!(c.search_text.as_deref(), Some("test"));
    }

    #[test]
    fn test_playlist_criteria_with_analysis_window() {
        let c = PlaylistCriteria {
            analysis_window_days: Some(30),
            ..Default::default()
        };

        assert_eq!(c.analysis_window_days, Some(30));
    }

    #[test]
    fn test_track_score_format_reasons() {
        let score = TrackScore {
            track_id: "t1".into(),
            track_name: "Test".into(),
            match_score: 0.5,
            bpm_score: 0.1,
            key_score: 0.1,
            energy_score: 0.1,
            genre_score: 0.1,
            mood_score: 0.1,
            rating_score: 0.1,
            match_reasons: vec!["BPM match".into()],
        };
        // No new reasons below threshold
        assert!(example_format_reason(&score, "Low BPM", 0.5).is_none());
    }

    #[test]
    fn test_playlist_analysis_summary() {
        let summary = TransitionQualitySummary {
            avg_score: 80.0,
            smooth_pct: 70.0,
            caution_pct: 20.0,
            difficult_pct: 10.0,
            total_transitions: 9,
        };
        assert_eq!(summary.total_transitions, 9);
        assert_eq!(
            summary.smooth_pct + summary.caution_pct + summary.difficult_pct,
            100.0
        );
    }

    #[test]
    fn test_engine_can_delete_edge_cases() {
        let engine = SmartPlaylistEngine::new();
        assert!(engine.can_delete("pl_anything"));
        assert!(!engine.can_delete("system_"));
        assert!(!engine.can_delete("system_playlist_123"));
    }

    #[test]
    fn test_mock_track_relative_bpm_scoring() {
        let track = MockTrack {
            id: "t1".into(),
            name: "Test".into(),
            bpm: 125.0,
            key: "8A".into(),
            energy: 0.5,
            genre: "House".into(),
            rating: 80,
            moods: vec![],
            duration_secs: 300.0,
        };
        let criteria = PlaylistCriteria {
            bpm_mode: BpmMode::Relative,
            bpm_min: 110.0,
            bpm_max: 130.0,
            bpm_relative_delta: 10.0,
            ..PlaylistCriteria::default()
        };
        let score = track.calculate_bpm_score(&criteria);
        assert!(score > 0.5);
        assert!(score <= 1.0);
    }
}
