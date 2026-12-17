//! Source-time song sections shared by preparation, playback and set planning.
//! Only deliberate edits are stored. Bar coordinates are projections of the active grid.
use crate::beatgrid::BeatGrid;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

pub(crate) const KINDS: [&str; 15] = [
    "Intro",
    "Outro",
    "Break",
    "Breakdown",
    "Buildup",
    "Drop",
    "Groove",
    "Verse",
    "PreChorus",
    "Chorus",
    "PostChorus",
    "Bridge",
    "Instrumental",
    "Trim",
    "Unknown",
];

pub(crate) fn identity(path: &Path) -> String {
    let path = crate::library::identity(path);
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}

/// Bounded guard against replacing a file with another recording of the same
/// length. Read at most 4 KiB of the decoded deck source on load. This is not
/// an integrity hash of the entire file and does not depend on tag edits.
pub(crate) fn audio_signature(pcm: &[f32], channels: usize, rate: u32) -> Option<[u8; 32]> {
    if pcm.is_empty() || channels == 0 || rate == 0 {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(b"drdj/sections/pcm/v1");
    digest.update((channels as u32).to_le_bytes());
    digest.update(rate.to_le_bytes());
    digest.update((pcm.len() as u64).to_le_bytes());
    let width = pcm.len().min(64);
    for i in 0..16 {
        let start = (pcm.len() - width) / 15 * i;
        for value in &pcm[start..start + width] {
            digest.update(value.to_le_bytes());
        }
    }
    Some(digest.finalize().into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Section {
    pub start: u64,
    pub end: u64,
    pub kind: String,
    pub label: String,
    #[serde(skip)]
    pub bar: u32,
    #[serde(skip)]
    pub bars: u32,
}

impl Section {
    pub fn new(start: u64, end: u64, kind: &str) -> Self {
        Self {
            start,
            end,
            kind: kind.into(),
            label: kind.into(),
            bar: 0,
            bars: 0,
        }
    }

    pub fn project(&mut self, grid: BeatGrid) {
        let first = source_bar(grid, self.start);
        let last = source_bar(grid, self.end.saturating_sub(1));
        self.bar = first.try_into().unwrap_or_default();
        self.bars = if self.bar == 0 || self.kind == "Trim" {
            0
        } else {
            (last - first + 1).try_into().unwrap_or_default()
        };
    }

    pub fn contains(&self, ms: u64) -> bool {
        self.start <= ms && ms < self.end
    }
}

/// Keep source-ms cuts consistent with the grid's rounded downbeats. A 121 BPM
/// downbeat may round down by a fraction of a millisecond on export.
pub(crate) fn source_bar(grid: BeatGrid, ms: u64) -> i64 {
    let bar = grid.bar_beat_at_ms(ms).0;
    if let Ok(next) = u32::try_from(bar + 1) {
        if next > 0 && grid.bar_start_ms(next) == Some(ms) {
            return i64::from(next);
        }
    }
    bar
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    pub duration: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<[u8; 32]>,
    pub sections: Vec<Section>,
}

impl Edit {
    pub fn validate(&self) -> Result<(), String> {
        if self.duration == 0 || self.sections.is_empty() || self.sections.len() > 256 {
            return Err("Invalid section count.".into());
        }
        let mut end = 0;
        for s in &self.sections {
            if s.start < end
                || s.end <= s.start
                || s.end > self.duration
                || !KINDS.contains(&s.kind.as_str())
                || s.label.trim().is_empty()
                || s.label.chars().count() > 64
                || s.label.chars().any(char::is_control)
            {
                return Err("Invalid section bounds or label.".into());
            }
            end = s.end;
        }
        Ok(())
    }

    /// Keep exact manual times across grid changes. A different recording length
    /// is an unresolved conflict, never an invitation to stretch the edits.
    pub fn projected(&self, grid: BeatGrid, duration: u64) -> Option<Vec<Section>> {
        if self.duration != duration || self.validate().is_err() {
            return None;
        }
        let mut list = self.sections.clone();
        for section in &mut list {
            section.project(grid);
        }
        Some(list)
    }
}
