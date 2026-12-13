//! Header/tag inspection on library/load workers; no PCM decode or tag writes.
pub(crate) mod diagnosis;
use drdjpro_ui_spike::analysis::keys::CamelotKey;
use std::path::Path;
use symphonia::core::meta::{Limit, MetadataOptions, MetadataRevision, StandardTagKey};

/// DJ-confirmed catalog values, independent of estimated key, loudness and source tags.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct MusicLabels {
    confirmed_key: Option<CamelotKey>,
    energy: Option<u8>,
}
impl MusicLabels {
    /// Blank inputs explicitly clear the corresponding label.
    pub fn parse(key: &str, energy: &str) -> Result<Self, String> {
        let key = key.trim();
        let confirmed_key = if key.is_empty() {
            None
        } else {
            Some(
                CamelotKey::parse_user_input(key)
                    .ok_or("Enter a Camelot key, Open Key or note name (e.g. 8A, 1m or Am).")?,
            )
        };
        let energy = energy.trim();
        let energy = if energy.is_empty() {
            None
        } else {
            Some(
                energy
                    .parse()
                    .map_err(|_| "Energy must be a whole number from 1 to 10")?,
            )
        };
        Self::with_energy(confirmed_key, energy)
    }
    pub(crate) fn from_stored(key: Option<&str>, energy: Option<u32>) -> Result<Self, String> {
        let confirmed_key = key
            .map(|value| {
                CamelotKey::parse(value)
                    .filter(|key| key.to_string() == value)
                    .ok_or("Use a Camelot key from 1A to 12B")
            })
            .transpose()?;
        Self::with_energy(confirmed_key, energy)
    }

    fn with_energy(confirmed_key: Option<CamelotKey>, energy: Option<u32>) -> Result<Self, String> {
        if energy.is_some_and(|e| !(1..=10).contains(&e)) {
            return Err("Energy must be a whole number from 1 to 10".into());
        }
        Ok(Self {
            confirmed_key,
            energy: energy.map(|e| e as u8),
        })
    }
    pub fn key(self) -> Option<CamelotKey> {
        self.confirmed_key
    }
    /// Change the DJ's confirmation without replacing a separately edited energy value.
    pub(crate) fn with_key(self, confirmed_key: Option<CamelotKey>) -> Self {
        Self {
            confirmed_key,
            ..self
        }
    }
    pub fn energy(self) -> Option<u8> {
        self.energy
    }
}
/// Read-only source information. Never use the sending computer's path for I/O.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct RemoteInfo {
    pub path: String,
    pub bpm: Option<f64>,
    pub detected_key: Option<String>,
    pub duration_ms: Option<u64>,
    pub added_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackMetadata {
    pub(crate) remote: Option<Box<RemoteInfo>>,
    pub(crate) remote_beats: Option<crate::audio_analyzer::beat_events::DetectedBeats>,
    /// UTC Unix milliseconds when this track first entered the catalog. Legacy imports may lack it.
    pub(crate) added_ms: Option<i64>,
    /// Optional DJ-owned RGB label, separate from cue colors and source-file tags.
    pub(crate) color_rgb: Option<u32>,
    /// Explicit mood tags or DJ-entered labels, separated by semicolons.
    pub moods: String,
    pub music_labels: MusicLabels,
    /// Explicit XML/API metadata wins over later passive file-tag inspection.
    pub prefer_imported_tags: bool,
    pub analysis: Option<crate::audio_analyzer::TrackAnalysisResult>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: String,
    pub comments: String,
    pub(crate) manual_fields: u8,
    /// Rating imported from the source library on its original 0–100 scale.
    pub(crate) rating_percent: Option<u8>,
    pub(crate) rating_manual: bool,
    pub duration_ms: Option<u64>,
    pub duration_exact: bool,
    pub scanned: bool,
    pub error: Option<String>,
}
pub const MAX_TEXT: usize = 512;
pub const MAX_DURATION_MS: u64 = 7 * 24 * 60 * 60 * 1000;

pub(crate) fn parse_track_color(input: &str) -> Result<Option<u32>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    let digits = input.strip_prefix('#').unwrap_or(input);
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Enter a six-digit RGB color or leave it blank.".into());
    }
    u32::from_str_radix(digits, 16)
        .map(Some)
        .map_err(|_| "Enter a six-digit RGB color or leave it blank.".into())
}

pub(crate) fn format_track_color(value: Option<u32>) -> String {
    value.map_or_else(String::new, |rgb| format!("#{rgb:06X}"))
}

/// Values shown in the catalog tag editor. An empty string explicitly clears a field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditableTags {
    pub(crate) rating_percent: Option<u8>,
    pub(crate) color_rgb: Option<u32>,
    pub moods: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: String,
    pub comments: String,
}

impl EditableTags {
    pub(crate) fn values(&self) -> [&str; 7] {
        [
            &self.title,
            &self.artist,
            &self.album,
            &self.genre,
            &self.year,
            &self.comments,
            &self.moods,
        ]
    }

    pub(crate) fn changed_fields(&self, before: &Self) -> Result<u16, String> {
        if self.color_rgb.is_some_and(|rgb| rgb > 0xFF_FFFF) {
            return Err("Enter a six-digit RGB color or leave it blank.".into());
        }
        let mut mask = if self.color_rgb != before.color_rgb {
            128
        } else {
            0
        };
        if self.rating_percent.is_some_and(|value| value > 100) {
            return Err("Invalid track rating".into());
        }
        if self.rating_percent != before.rating_percent {
            mask |= 256;
        }
        for (index, (value, old)) in self.values().into_iter().zip(before.values()).enumerate() {
            if value == old {
                continue;
            }
            if value.chars().count() > MAX_TEXT || value.contains('\0') {
                return Err("Metadata fields allow up to 512 characters and no NUL.".into());
            }
            if index == 4 && !value.is_empty() && !valid_year(value) {
                return Err("Enter a year from 1900 to 2100 or leave it blank.".into());
            }
            mask |= 1 << index;
        }
        Ok(mask)
    }
}

pub(crate) fn valid_year(value: &str) -> bool {
    value.len() == 4
        && value.bytes().all(|b| b.is_ascii_digit())
        && value
            .parse::<u16>()
            .is_ok_and(|year| (1900..=2100).contains(&year))
}

pub(crate) fn date_year(value: &str) -> Option<&str> {
    value.trim().get(..4).filter(|year| valid_year(year))
}

impl TrackMetadata {
    pub(crate) fn beat_markers(&self) -> Option<crate::audio_analyzer::beat_events::DetectedBeats> {
        self.remote_beats.clone().or_else(|| {
            self.analysis
                .as_ref()
                .and_then(|a| a.detected_beats.clone())
        })
    }

    pub(crate) fn editable_tags(&self) -> EditableTags {
        EditableTags {
            rating_percent: self.rating_percent,
            color_rgb: self.color_rgb,
            moods: self.moods.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            genre: self.genre.clone(),
            year: self.year.clone(),
            comments: self.comments.clone(),
        }
    }

    pub(crate) fn apply_fields(&mut self, values: [&str; 7], mask: u8) {
        for (index, (dest, source)) in [
            &mut self.title,
            &mut self.artist,
            &mut self.album,
            &mut self.genre,
            &mut self.year,
            &mut self.comments,
            &mut self.moods,
        ]
        .into_iter()
        .zip(values)
        .enumerate()
        {
            if mask & (1 << index) != 0 {
                source.clone_into(dest);
            }
        }
        self.manual_fields |= mask;
    }
    /// Passive header refresh must not revoke explicitly imported tag ownership.
    pub(crate) fn retain_imported_tags(&mut self, existing: &Self) {
        self.added_ms = existing.added_ms;
        self.remote.clone_from(&existing.remote);
        self.remote_beats.clone_from(&existing.remote_beats);
        if self.prefer_imported_tags && self.moods.is_empty() {
            self.moods.clone_from(&existing.moods);
        }
        if !self.prefer_imported_tags {
            self.rating_percent = existing.rating_percent;
        }
        if existing.prefer_imported_tags && !self.prefer_imported_tags {
            if !existing.genre.is_empty() {
                self.genre.clone_from(&existing.genre);
            }
            if !existing.title.is_empty() {
                self.title = existing.title.clone();
            }
            if !existing.artist.is_empty() {
                self.artist = existing.artist.clone();
            }
            if !existing.album.is_empty() {
                self.album = existing.album.clone();
            }
            self.prefer_imported_tags = true;
        }
        self.retain_manual_fields(existing);
    }

    pub(crate) fn retain_manual_fields(&mut self, existing: &Self) {
        if existing.rating_manual {
            self.rating_manual = true;
            self.rating_percent = existing.rating_percent;
        }
        self.color_rgb = existing.color_rgb;
        if existing.manual_fields != 0 {
            self.apply_fields(
                [
                    &existing.title,
                    &existing.artist,
                    &existing.album,
                    &existing.genre,
                    &existing.year,
                    &existing.comments,
                    &existing.moods,
                ],
                existing.manual_fields,
            );
        }
    }
    /// Retry supported legacy parser failures; successful warnings remain cached.
    pub(crate) fn needs_refresh(&self, path: &Path) -> bool {
        !self.scanned
            || (crate::audio_formats::supported(path)
                && matches!(
                    self.error.as_deref(),
                    Some("malformed stream: id3v2: invalid text encoding")
                        | Some("unsupported feature: id3v2: compressed frames are not supported")
                        | Some("unsupported feature: wav: unsupported wave format")
                        | Some(
                            "unsupported feature: core (probe): no suitable format reader found"
                        )
                ))
    }
    pub fn validate(&self) -> bool {
        self.analysis.as_ref().is_none_or(|a| a.validate())
            && self
                .added_ms
                .is_none_or(|ms| (0..=253_402_300_799_999).contains(&ms))
            && self.color_rgb.is_none_or(|rgb| rgb <= 0xFF_FFFF)
            && self.manual_fields <= 127
            && !self.moods.contains('\0')
            && self.rating_percent.is_none_or(|value| value <= 100)
            && (self.year.is_empty() || valid_year(&self.year))
            && [
                &self.title,
                &self.artist,
                &self.album,
                &self.genre,
                &self.comments,
                &self.moods,
            ]
            .iter()
            .all(|s| s.chars().count() <= MAX_TEXT)
            && self
                .error
                .as_ref()
                .is_none_or(|s| s.chars().count() <= MAX_TEXT)
            && self.duration_ms.is_none_or(|v| v <= MAX_DURATION_MS)
            && (!self.duration_exact || self.duration_ms.is_some())
    }
    pub fn duration_text(&self) -> String {
        self.duration_ms.map_or_else(
            || "—".into(),
            |ms| {
                format!(
                    "{}{:02}:{:02}",
                    if self.duration_exact { "" } else { "~" },
                    ms / 60000,
                    (ms / 1000) % 60
                )
            },
        )
    }
}
pub(crate) fn text(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect()
}
pub(crate) fn append_moods(output: &mut String, input: &str) {
    for raw in input.split([';', ',', '\0']) {
        let value = text(raw);
        if value.is_empty()
            || output
                .split(';')
                .any(|old| old.trim().eq_ignore_ascii_case(&value))
        {
            continue;
        }
        let size =
            output.chars().count() + value.chars().count() + if output.is_empty() { 0 } else { 2 };
        if size > MAX_TEXT {
            continue;
        }
        if !output.is_empty() {
            output.push_str("; ");
        }
        output.push_str(&value);
    }
}

fn tags(output: &mut TrackMetadata, revision: &MetadataRevision) {
    for tag in revision.tags() {
        if tag.std_key == Some(StandardTagKey::Mood) || tag.key.eq_ignore_ascii_case("MOOD") {
            append_moods(&mut output.moods, &tag.value.to_string());
            continue;
        }
        let target = match tag.std_key {
            Some(StandardTagKey::TrackTitle) => &mut output.title,
            Some(StandardTagKey::Artist) => &mut output.artist,
            Some(StandardTagKey::Album) => &mut output.album,
            Some(StandardTagKey::Genre) => &mut output.genre,
            Some(StandardTagKey::Comment) => &mut output.comments,
            Some(StandardTagKey::Date | StandardTagKey::ReleaseDate) => {
                if let Some(year) = date_year(&tag.value.to_string()) {
                    year.clone_into(&mut output.year);
                }
                continue;
            }
            _ => continue,
        };
        let value = text(&tag.value.to_string());
        if !value.is_empty() {
            *target = value;
        }
    }
}
pub(crate) fn header_options() -> MetadataOptions {
    MetadataOptions {
        limit_metadata_bytes: Limit::Maximum(512 * 1024),
        limit_visual_bytes: Limit::Maximum(0),
    }
}

/// Read only the genre tag for an explicit pair comparison, on the planning worker.
pub(crate) fn genre(
    path: &Path,
    cancel: &crate::cancellation::Cancellation,
) -> Result<Option<String>, String> {
    cancel.check()?;
    if crate::opus_audio::is_opus(path)? {
        return crate::opus_audio::genre(path, cancel);
    }
    let (mut probe, _) =
        crate::media_input::probe(path, &header_options()).map_err(|e| e.to_string())?;
    let genre = |revision: &MetadataRevision| {
        revision
            .tags()
            .iter()
            .filter(|tag| tag.std_key == Some(StandardTagKey::Genre))
            .map(|tag| text(&tag.value.to_string()))
            .find(|value| !value.is_empty())
    };
    let tagged = probe
        .format
        .metadata()
        .current()
        .and_then(genre)
        .or_else(|| {
            probe
                .metadata
                .get()
                .and_then(|tags| tags.current().and_then(genre))
        });
    cancel.check()?;
    Ok(tagged)
}

pub fn read(path: &Path) -> TrackMetadata {
    read_cancellable(path, &crate::cancellation::Cancellation::default())
        .expect("a fresh cancellation token cannot be cancelled")
}

pub(crate) fn read_cancellable(
    path: &Path,
    cancel: &crate::cancellation::Cancellation,
) -> Result<TrackMetadata, String> {
    probe_cancellable(path, cancel).map(|(metadata, _)| metadata)
}

/// Report whether an audio track was found separately from recoverable header warnings.
pub(crate) fn probe_cancellable(
    path: &Path,
    cancel: &crate::cancellation::Cancellation,
) -> Result<(TrackMetadata, bool), String> {
    cancel.check()?;
    if crate::opus_audio::is_opus(path).unwrap_or(false) {
        let result = crate::opus_audio::metadata(path, cancel);
        let readable = result.is_ok();
        let metadata = result.unwrap_or_else(|error| TrackMetadata {
            scanned: true,
            error: Some(text(&error)),
            ..Default::default()
        });
        cancel.check()?;
        return Ok((metadata, readable));
    }
    let result = (|| -> Result<TrackMetadata, Box<dyn std::error::Error>> {
        let (mut probed, warning) = crate::media_input::probe(path, &header_options())?;
        let mut output = TrackMetadata {
            scanned: true,
            error: warning,
            ..Default::default()
        };
        if let Some(metadata) = probed.metadata.get() {
            if let Some(revision) = metadata.current() {
                tags(&mut output, revision);
            }
        }
        if let Some(revision) = probed.format.metadata().current() {
            tags(&mut output, revision);
        }
        let track = probed
            .format
            .default_track()
            .ok_or("No default audio track")?;
        let params = &track.codec_params;
        if let (Some(frames), Some(rate)) = (params.n_frames, params.sample_rate) {
            if rate > 0 {
                output.duration_ms = frames
                    .checked_mul(1000)
                    .map(|v| v / u64::from(rate))
                    .filter(|v| *v <= MAX_DURATION_MS);
            }
        }
        Ok(output)
    })();
    let readable = result.is_ok();
    let metadata = result.unwrap_or_else(|e| TrackMetadata {
        scanned: true,
        error: Some(text(&e.to_string())),
        ..Default::default()
    });
    cancel.check()?;
    Ok((metadata, readable))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{tagged_mp3, tagged_wav, wav_file, TempFile};
    #[test]
    fn music_labels_validate_known_unknown_and_invalid_inputs() {
        let known = MusicLabels::parse(" 8b ", "10").unwrap();
        assert_eq!(known.key().unwrap().to_string(), "8B");
        assert_eq!(known.energy(), Some(10));
        for key in ["0A", "13B", "08A", "+1B", "major"] {
            assert!(MusicLabels::parse(key, "").is_err(), "{key}");
        }
        for energy in ["-1", "0", "11", "2.3"] {
            assert!(MusicLabels::parse("", energy).is_err(), "{energy}");
        }
        assert!(MusicLabels::parse(" ", "10").unwrap().key().is_none());
        assert!(MusicLabels::parse("8B", " ").unwrap().energy().is_none());
    }
    #[test]
    fn reads_utf8_mp3_tags_and_header_duration_without_pcm_decode() {
        let file = tagged_mp3("Canción 日本", "DJ Ñ", "Album 2026");
        let meta = read(file.path());
        assert_eq!(meta.title, "Canción 日本");
        assert_eq!(meta.artist, "DJ Ñ");
        assert_eq!(meta.album, "Album 2026");
        assert!(meta.error.is_none());
        assert!(meta.scanned);
        assert!((8900..9300).contains(&meta.duration_ms.unwrap()));
    }
    #[test]
    fn reads_wav_info_tags_and_handles_missing_tags_without_inventing_values() {
        let file = tagged_wav("WAV title", "WAV artist", "WAV album");
        let meta = read(file.path());
        assert_eq!(meta.title, "WAV title");
        assert_eq!(meta.artist, "WAV artist");
        assert_eq!(meta.album, "WAV album");
        assert_eq!(meta.duration_ms, Some(1000));
        assert!(meta.error.is_none());
        let blank = wav_file(1, 480);
        let meta = read(blank.path());
        assert_eq!(meta.title, "");
        assert_eq!(meta.artist, "");
        assert_eq!(meta.album, "");
        assert_eq!(meta.duration_ms, Some(10));
        assert!(meta.error.is_none());
    }
    #[test]
    fn invalid_or_missing_media_has_unknown_duration_and_explicit_error() {
        let file = TempFile::new("mp3", b"not audio");
        let meta = read(file.path());
        assert!(meta.error.is_some());
        assert_eq!(meta.duration_ms, None);
        assert_eq!(meta.duration_text(), "—");
        assert!(read(Path::new("missing-track.wav")).error.is_some());
    }
    #[test]
    fn text_and_duration_bounds_are_enforced_and_control_characters_are_removed() {
        let file = tagged_mp3(&format!("  {}\n", "É".repeat(600)), "", "");
        let meta = read(file.path());
        assert_eq!(meta.title.chars().count(), MAX_TEXT);
        assert!(meta.validate());
        let invalid = TrackMetadata {
            duration_ms: Some(u64::MAX),
            ..Default::default()
        };
        assert!(!invalid.validate());
        assert_eq!(text("  One\nTwo  "), "OneTwo");
    }
}
