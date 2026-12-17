//! A remix references the decoded deck PCM. Saved data contains source coordinates
//! and events only. Names, file paths and imported numbers never address the renderer unchecked.
pub(crate) mod render;
pub(crate) mod storage;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

pub const MAX_SLICES: usize = 2048;
pub const MAX_EVENTS: usize = 8192;
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn full_percent<T: From<u8>>() -> T {
    T::from(100)
}

fn is_full_percent<T: From<u8> + PartialEq>(value: &T) -> bool {
    *value == full_percent::<T>()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fx {
    pub reverse: bool,
    pub pitch: i8,
    pub delay: u8,
    pub reverb: u8,
    pub filter: u8,
    #[serde(default = "full_percent", skip_serializing_if = "is_full_percent")]
    pub wet: u8,
    #[serde(default, skip_serializing_if = "is_default")]
    pub bypass: bool,
}
impl Default for Fx {
    fn default() -> Self {
        Self {
            reverse: false,
            pitch: 0,
            delay: 0,
            reverb: 0,
            filter: 0,
            wet: 100,
            bypass: false,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Slice {
    pub id: u32,
    pub start: usize,
    pub end: usize,
    pub fx: Fx,
    #[serde(default = "full_percent", skip_serializing_if = "is_full_percent")]
    pub gain: u16,
    #[serde(default, skip_serializing_if = "is_default")]
    pub tint: u8,
    #[serde(default, skip_serializing_if = "is_default")]
    pub looped: bool,
}
impl Slice {
    fn new(id: u32, start: usize, end: usize) -> Self {
        Self {
            id,
            start,
            end,
            fx: Fx::default(),
            gain: 100,
            tint: 0,
            looped: false,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pattern {
    pub name: String,
    pub slices: Vec<Slice>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub repeat: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub mode: u8,
    #[serde(default, skip_serializing_if = "is_default")]
    pub interval: u8,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Trigger {
    pub frame: u64,
    pub slice: Slice,
    /// Parameter changes retain the playback phase of the preceding trigger.
    #[serde(default, skip_serializing_if = "is_default")]
    pub update: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Take {
    #[serde(default, skip_serializing_if = "is_default")]
    pub started_at: i64,
    pub rate: u32,
    pub end: u64,
    pub triggers: Vec<Trigger>,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub rate: u32,
    pub channels: u16,
    pub frames: usize,
    signature: u64,
}
#[derive(Clone)]
pub struct Material {
    pub pcm: Arc<Vec<f32>>,
    pub peaks: Arc<[f32]>,
    pub identity: Identity,
    pub title: String,
}
impl Material {
    pub fn new(
        pcm: Arc<Vec<f32>>,
        peaks: Arc<[f32]>,
        rate: u32,
        channels: u16,
        title: String,
    ) -> Self {
        // A cheap content guard for moved files, combined with exact rate, channels and length.
        // This is a sampled identity for preset application, not a cryptographic file hash.
        let mut signature = 14695981039346656037u64;
        if !pcm.is_empty() {
            for n in 0..1024_u64 {
                let i = ((pcm.len() - 1) as u64 * n / 1023) as usize;
                signature = (signature ^ u64::from(pcm[i].to_bits())).wrapping_mul(1099511628211);
            }
        }
        let identity = Identity {
            rate,
            channels,
            frames: pcm.len() / usize::from(channels),
            signature,
        };
        Self {
            pcm,
            peaks,
            identity,
            title,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Project {
    pub version: u8,
    pub name: String,
    pub description: String,
    pub track: String,
    pub source: Identity,
    #[serde(default)]
    pub mode: u8,
    #[serde(default)]
    pub interval: u8,
    pub slices: Vec<Slice>,
    // Keep strings out of renderer commands and snapshots of live parameter changes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub repeat: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub created_at: i64,
    pub patterns: Vec<Pattern>,
    pub take: Option<Take>,
}
pub fn label(name: &str) -> Result<String, String> {
    let s = name.trim();
    if s.is_empty() || s.chars().count() > 80 || s.chars().any(char::is_control) {
        return Err("Use a name with 1–80 printable characters.".into());
    }
    Ok(s.into())
}
fn validate_slice(s: Slice, source: Identity) -> bool {
    s.id > 0
        && s.id <= i32::MAX as u32
        && s.start < s.end
        && s.end <= source.frames
        && s.gain <= 200
        && s.tint <= 7
        && s.fx.wet <= 100
        && (-12..=12).contains(&s.fx.pitch)
        && s.fx.reverb <= 100
        && s.fx.delay <= 100
        && s.fx.filter <= 100
}
fn valid_timestamp(seconds: i64) -> bool {
    // Legacy projects omit dates and load with zero (unknown).
    seconds >= 0 && chrono::DateTime::from_timestamp(seconds, 0).is_some()
}

fn valid_arrangement(slices: &[Slice], labels: &BTreeMap<u32, String>, source: Identity) -> bool {
    if slices.is_empty() || slices.len() > MAX_SLICES || labels.len() > slices.len() {
        return false;
    }
    let mut ids = HashSet::with_capacity(slices.len());
    slices
        .iter()
        .all(|s| validate_slice(*s, source) && ids.insert(s.id))
        && labels.iter().all(|(id, text)| {
            ids.contains(id)
                && !text.trim().is_empty()
                && text.chars().count() <= 48
                && !text.chars().any(char::is_control)
        })
}

impl Take {
    fn valid(&self, source: Identity) -> bool {
        if !valid_timestamp(self.started_at)
            || !(8000..=768000).contains(&self.rate)
            || self.triggers.len() > MAX_EVENTS
            || self.end > u64::from(self.rate) * 86400
        {
            return false;
        }
        let mut previous = 0;
        let mut active = None;
        for event in &self.triggers {
            let slice = event.slice;
            if event.frame < previous || event.frame >= self.end || !validate_slice(slice, source) {
                return false;
            }
            let voice = (slice.id, slice.start, slice.end, slice.looped);
            if event.update && active != Some(voice) {
                return false;
            }
            active = Some(voice);
            previous = event.frame;
        }
        true
    }
}

impl Project {
    pub fn new(material: &Material) -> Self {
        Self {
            version: 1,
            mode: 0,
            interval: 0,
            name: String::new(),
            description: String::new(),
            track: material.title.clone(),
            source: material.identity,
            slices: vec![Slice::new(1, 0, material.identity.frames)],
            labels: BTreeMap::new(),
            repeat: false,
            created_at: chrono::Utc::now().timestamp(),
            patterns: Vec::new(),
            take: None,
        }
    }
    pub fn validate(&self, source: Identity) -> Result<(), String> {
        if self.version != 1 || self.source != source {
            return Err("This preset belongs to a different source or version.".into());
        }
        if self.mode > 4
            || self.interval > 2
            || !valid_timestamp(self.created_at)
            || self.description.chars().count() > 256
            || self.name.chars().count() > 80
            || self.track.chars().count() > 512
            || self.patterns.len() > 32
        {
            return Err("Invalid remix preset metadata.".into());
        }
        let mut names = HashSet::with_capacity(self.patterns.len());
        if !valid_arrangement(&self.slices, &self.labels, source)
            || self.patterns.iter().map(|p| p.slices.len()).sum::<usize>() > 16_384
            || self.patterns.iter().any(|p| {
                label(&p.name).is_err()
                    || !names.insert(p.name.trim())
                    || p.description.chars().count() > 256
                    || p.mode > 4
                    || p.interval > 2
                    || !valid_timestamp(p.created_at)
                    || !valid_arrangement(&p.slices, &p.labels, source)
            })
        {
            return Err("Invalid or oversized remix arrangement.".into());
        }
        if self.take.as_ref().is_some_and(|t| !t.valid(source)) {
            return Err("Invalid remix take timing.".into());
        }
        Ok(())
    }
    pub fn apply_cuts(&mut self, cuts: &[usize]) -> Result<(), String> {
        if cuts.len() < 2
            || cuts.len() > MAX_SLICES + 1
            || cuts[0] != 0
            || cuts.last() != Some(&self.source.frames)
            || cuts.windows(2).any(|p| p[0] >= p[1])
        {
            return Err("Invalid remix slice boundaries.".into());
        }
        self.slices = cuts
            .windows(2)
            .enumerate()
            .map(|(i, p)| Slice::new(i as u32 + 1, p[0], p[1]))
            .collect();
        self.labels.clear();
        Ok(())
    }
}
