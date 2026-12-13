use super::{HistoryEntry, Track, TrackSearch};
use drdjpro_ui_spike::analysis::keys::{CamelotKey, KeyMode};
use std::fmt::Write;

impl TrackSearch {
    pub(super) fn normalized_genre(&self) -> &str {
        self.genre_folded.as_deref().unwrap_or(&self.genre)
    }
    /// Keep field boundaries identical for both the candidate index and final matching.
    pub(super) fn fields(&self) -> impl Iterator<Item = &str> {
        [
            self.title.as_str(),
            self.artist.as_str(),
            self.album.as_str(),
            self.name.as_str(),
            self.path.as_str(),
            self.year_text.as_ref(),
            self.comment_text.as_ref(),
            self.normalized_genre(),
            self.moods.as_ref(),
        ]
        .into_iter()
        .chain(self.extra.split('\0'))
    }

    pub(super) fn matches(&self, normalized_query: &str) -> bool {
        normalized_query.is_empty() || self.fields().any(|field| field.contains(normalized_query))
    }
}

#[derive(Default)]
struct Fields(String);

impl Fields {
    fn text(&mut self, value: &str) {
        if !value.is_empty() {
            self.0.push_str(value);
            self.0.push('\0');
        }
    }

    fn value(&mut self, value: std::fmt::Arguments<'_>) {
        write!(self.0, "{value}\0").expect("writing to a String");
    }

    fn key(&mut self, key: CamelotKey) {
        self.value(format_args!("{key}"));
        self.text(&key.to_standard());
        if key.mode == KeyMode::Minor {
            for note in key.to_note().split('/') {
                self.value(format_args!("{note}m"));
            }
        }
        if let Some(open) = key.to_open_key() {
            self.text(&open);
        }
    }
}

/// One packed allocation for optional catalog metadata. Waveforms and beat arrays
/// stay in their native representation and are never traversed by a text search.
pub(super) fn metadata(track: &Track, history: Option<&HistoryEntry>) -> Box<str> {
    let m = &track.metadata;
    let mut fields = Fields::default();
    if let Some(date) = m.added_ms.and_then(chrono::DateTime::from_timestamp_millis) {
        fields.value(format_args!(
            "added {}",
            date.with_timezone(&chrono::Local).format("%Y-%m-%d")
        ));
    }
    if let Some(rgb) = m.color_rgb {
        fields.value(format_args!("#{rgb:06X}"));
    }
    // Planning keeps display spelling. Lowercase mood tags already match directly.
    if !m
        .moods
        .chars()
        .eq(m.moods.chars().flat_map(char::to_lowercase))
    {
        fields.text(&m.moods);
    }
    if let Some(error) = &m.error {
        fields.text(error);
    }
    if let Some(rating) = m.rating_percent {
        fields.value(format_args!("{rating}%"));
        fields.value(format_args!("{} stars", f32::from(rating) / 20.0));
    }
    if let Some(ms) = m.duration_ms {
        let (minutes, seconds, hundredths) = (ms / 60_000, ms / 1_000 % 60, ms / 10 % 100);
        let prefix = if m.duration_exact { "" } else { "~" };
        fields.value(format_args!("{ms} ms"));
        fields.value(format_args!("{minutes}:{seconds:02}"));
        fields.value(format_args!(
            "{prefix}{minutes:02}:{seconds:02}.{hundredths:02}"
        ));
    }
    if let Some(key) = m.music_labels.key() {
        fields.key(key);
    }
    if let Some((detected, _)) = track.detected_key() {
        if m.music_labels.key() != Some(detected) {
            fields.key(detected);
        }
    }
    if let Some(energy) = m.music_labels.energy() {
        fields.value(format_args!("energy {energy}"));
    }
    if let Some(bpm) = track.catalog_bpm() {
        fields.value(format_args!("{bpm:.1} bpm"));
        if track.grid.is_some() {
            fields.value(format_args!("{bpm:.2} bpm"));
        }
    }
    if let Some(class) = track.effective_tempo_class() {
        fields.text(class);
    }
    for cue in track.hot_cues.slots().iter().flatten() {
        fields.text(cue.name());
    }
    for saved in track.saved_loops.slots().iter().flatten() {
        fields.text(saved.name());
    }
    if let Some(entry) = history {
        fields.value(format_args!("{} plays", entry.play_count));
        fields.text(if entry.last_deck == 0 {
            "deck a"
        } else {
            "deck b"
        });
        if let Ok(ms) = i64::try_from(entry.last_played_ms) {
            if let Some(date) = chrono::DateTime::from_timestamp_millis(ms) {
                fields.value(format_args!(
                    "last played {}",
                    date.format("%Y-%m-%d %H:%M:%S")
                ));
                fields.value(format_args!(
                    "{}",
                    date.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M:%S %:z")
                ));
            }
        }
    }
    if let Some(a) = &m.analysis {
        if a.is_corrupt {
            fields.text("corrupt");
        } else {
            if a.gain > 0.0 {
                fields.value(format_args!("{:+.1} db", 20.0 * a.gain.log10()));
            }
            if let Some(v) = a.estimated_energy {
                fields.value(format_args!("energy {v}"));
            }
            if let Some(v) = a.energy_percent {
                fields.value(format_args!("energy {v}%"));
            }
            if let Some(v) = a.key_confidence_percent {
                fields.value(format_args!("key confidence {v}%"));
            }
            if let Some(v) = a.bpm_confidence_percent {
                fields.value(format_args!("bpm confidence {v}%"));
            }
            if let Some(date) = a
                .analyzed_at
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            {
                fields.value(format_args!(
                    "analyzed {}",
                    date.format("%Y-%m-%d %H:%M:%S")
                ));
            }
            use drdj_proto::DetectedMeter::*;
            fields.text(match a.detected_meter {
                Some(ThreeFour) => "3/4",
                Some(FourFour) => "4/4",
                Some(FiveFour) => "5/4",
                Some(SixEight) => "6/8",
                _ => "",
            });
        }
    }
    fields.0.to_lowercase().into_boxed_str()
}
