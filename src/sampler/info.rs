//! Shared source-header information for loading pads and browsing candidate samples.
use crate::cancellation::Cancellation;
use std::path::Path;
use symphonia::core::meta::{MetadataRevision, StandardTagKey};

// Bounds work for custom samples even when a folder also contains full-length recordings.
const MAX_HEADER_FILE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct Details {
    pub duration_ms: Option<u64>,
    pub category: String,
    pub from_genre: bool,
}

impl Details {
    pub(crate) fn read(path: &Path, cancel: &Cancellation) -> Self {
        let size = std::fs::metadata(path).ok().map(|m| m.len());
        if !size.is_some_and(|size| size <= MAX_HEADER_FILE_BYTES) || cancel.is_cancelled() {
            return Self::default();
        }
        if crate::opus_audio::is_opus(path).unwrap_or(false) {
            return crate::opus_audio::sample_browser_info(path, cancel)
                .map(|(duration_ms, category, from_genre)| Self {
                    duration_ms,
                    category,
                    from_genre,
                })
                .unwrap_or_default();
        }
        let Ok((mut probe, _)) =
            crate::media_input::probe(path, &crate::track_metadata::header_options())
        else {
            return Self::default();
        };
        let mut result = Self::default();
        if let Some(metadata) = probe.metadata.get() {
            if let Some(tags) = metadata.current() {
                result.read_category(tags);
            }
        }
        if let Some(tags) = probe.format.metadata().current() {
            result.read_category(tags);
        }
        if let Some(track) = probe.format.default_track() {
            let params = &track.codec_params;
            if let Some(frames) = params.n_frames.filter(|n| *n != 0) {
                let ratio = params
                    .time_base
                    .map(|tb| (tb.numer, tb.denom))
                    .or_else(|| params.sample_rate.map(|rate| (1, rate)));
                if let Some((num, den)) = ratio.filter(|(n, d)| *n > 0 && *d > 0) {
                    result.duration_ms = u64::try_from(
                        u128::from(frames) * 1000 * u128::from(num) / u128::from(den),
                    )
                    .ok();
                }
            }
        }
        result
    }

    fn read_category(&mut self, revision: &MetadataRevision) {
        for tag in revision.tags() {
            let is_category = matches!(tag.std_key, Some(StandardTagKey::ContentGroup))
                || ["CATEGORY", "TXXX:CATEGORY", "GROUPING"]
                    .iter()
                    .any(|key| tag.key.eq_ignore_ascii_case(key));
            let is_genre = tag.std_key == Some(StandardTagKey::Genre);
            if !is_category && (!is_genre || !self.category.is_empty()) {
                continue;
            }
            if let symphonia::core::meta::Value::String(value) = &tag.value {
                let value = crate::track_metadata::text(value);
                if !value.is_empty() {
                    self.category = value;
                    self.from_genre = !is_category;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct PadInfo {
    pub category: String,
    pub color: i32,
    pub generation: u64,
    pub duration_ms: u64,
    pub bytes: Option<u64>,
    pub peaks: Vec<f32>,
}

impl PadInfo {
    pub fn from_prepared(sample: &super::Prepared, category: String, generation: u64) -> Self {
        let duration_ms = (sample.samples.len() as u64 / 2) * 1000 / u64::from(sample.rate);
        let bytes = std::fs::metadata(&sample.path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map(|metadata| metadata.len());
        Self {
            duration_ms,
            bytes,
            peaks: Self::waveform_peaks(&sample.samples),
            color: Self::color_for(&category),
            category,
            generation,
        }
    }

    // Computed once on the preparation worker. Keep opposite-phase channels visible.
    fn waveform_peaks(stereo: &[f32]) -> Vec<f32> {
        const COLUMNS: usize = 64;
        let frames = stereo.len() / 2;
        let mut peaks = vec![0.0_f32; COLUMNS];
        if frames == 0 {
            return peaks;
        }
        let mut maximum = 0.0_f32;
        for (column, peak) in peaks.iter_mut().enumerate() {
            let start = column * frames / COLUMNS;
            let end = ((column + 1) * frames / COLUMNS).max(start + 1);
            *peak = stereo[start * 2..end * 2]
                .iter()
                .fold(0.0_f32, |level, value| level.max(value.abs()))
                .min(1.0);
            maximum = maximum.max(*peak);
        }
        if maximum > 0.0 {
            for peak in &mut peaks {
                *peak /= maximum;
            }
        }
        peaks
    }

    pub(crate) fn color_for(category: &str) -> i32 {
        let tag = category.trim().to_lowercase();
        match tag.as_str() {
            "" => 0,
            "drum" | "drums" | "kick" | "snare" | "batería" | "schlagzeug" => 1,
            "vocal" | "vocals" | "voice" | "gesang" | "voz" => 2,
            "fx" | "sfx" | "effects" | "effekte" | "efectos" => 3,
            "percussion" | "percusión" | "perkussion" => 4,
            _ => {
                5 + (tag.bytes().fold(0u32, |hash, byte| {
                    hash.wrapping_mul(31).wrapping_add(u32::from(byte))
                }) % 3) as i32
            }
        }
    }
}
