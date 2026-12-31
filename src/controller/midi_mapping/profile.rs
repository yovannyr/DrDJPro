use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Key {
    pub status: u8,
    pub number: u8,
}
impl Key {
    pub fn decode(bytes: &[u8]) -> Option<(Self, u16, u16)> {
        let &[status, a, b] = bytes else { return None };
        if a > 127 || b > 127 {
            return None;
        }
        let channel = status & 15;
        match status >> 4 {
            8 | 9 => Some((
                Self {
                    status: 0x90 | channel,
                    number: a,
                },
                if status >> 4 == 8 { 0 } else { u16::from(b) },
                127,
            )),
            11 => Some((Self { status, number: a }, u16::from(b), 127)),
            14 => Some((
                Self { status, number: 0 },
                (u16::from(b) << 7) | u16::from(a),
                16383,
            )),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum Mode {
    Toggle,
    Momentary,
    Absolute,
    Relative,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum Curve {
    Linear,
    Logarithmic,
    Exponential,
}
impl Curve {
    pub fn apply(self, x: f32) -> f32 {
        match self {
            Self::Linear => x,
            Self::Logarithmic => (1. + 9. * x).log10(),
            Self::Exponential => (10f32.powf(x) - 1.) / 9.,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum Target {
    Play,
    Cue,
    Sync,
    Keylock,
    Fader,
    Crossfader,
    Pitch,
    Headphones,
    Loop,
    Load,
    TrackStart,
    Stutter,
    HotCue1,
    HotCue2,
    HotCue3,
    HotCue4,
    Sampler1,
    Sampler2,
    Sampler3,
    Sampler4,
    MonitorGain,
    MonitorMix,
    Filter,
    EqHigh,
    EqMid,
    EqLow,
    ChannelGain,
    PhaseSync,
    MatchTempo,
    LoopIn,
    LoopOut,
    LoopHalf,
    LoopDouble,
    Reloop,
    ResetPitch,
    PitchRange,
    BrowsePrevious,
    BrowseNext,
    FxEnable,
    HotCue5,
    HotCue6,
    HotCue7,
    HotCue8,
    Sampler5,
    Sampler6,
    Sampler7,
    Sampler8,
    PadMode,
    SamplerLevel,
    Master,
    Mute,
    Solo,
    SplitCue,
    Quantize,
    Jog,
    PlatterTouch,
    Vinyl,
    Censor,
    PitchBendDown,
    PitchBendUp,
    SeekBack,
    SeekForward,
    FxKnob1,
    FxKnob2,
    FxKnob3,
    FxSlot1,
    FxSlot2,
    FxSlot3,
    FxTap,
    FxTimeDown,
    FxTimeUp,
    FourBarLoop,
    Shift,
    Browse,
    PerformancePad1,
    PerformancePad2,
    PerformancePad3,
    PerformancePad4,
    PerformancePad5,
    PerformancePad6,
    PerformancePad7,
    PerformancePad8,
    NextPerformanceMode,
    StemVocals,
    StemDrums,
    StemBass,
    StemOther,
    StemOriginal,
    StemSoloVocals,
    StemSoloDrums,
    StemSoloBass,
    StemSoloOther,
}
pub(super) const TARGETS: &[(Target, &str)] = &[
    (Target::Play, "Play / pause"),
    (Target::Cue, "Cue"),
    (Target::Sync, "Sync"),
    (Target::Keylock, "Keylock"),
    (Target::Fader, "Channel fader"),
    (Target::Crossfader, "Crossfader"),
    (Target::Pitch, "Pitch fader"),
    (Target::Headphones, "Headphone cue"),
    (Target::Loop, "Loop"),
    (Target::Load, "Load selected track"),
    (Target::TrackStart, "Track start"),
    (Target::Stutter, "Stutter"),
    (Target::HotCue1, "Hot cue 1"),
    (Target::HotCue2, "Hot cue 2"),
    (Target::HotCue3, "Hot cue 3"),
    (Target::HotCue4, "Hot cue 4"),
    (Target::Sampler1, "Sampler 1"),
    (Target::Sampler2, "Sampler 2"),
    (Target::Sampler3, "Sampler 3"),
    (Target::Sampler4, "Sampler 4"),
    (Target::MonitorGain, "Monitor gain"),
    (Target::MonitorMix, "Monitor mix"),
    (Target::Filter, "Filter"),
    (Target::EqHigh, "High EQ"),
    (Target::EqMid, "Mid EQ"),
    (Target::EqLow, "Low EQ"),
    (Target::ChannelGain, "Channel gain"),
    (Target::PhaseSync, "Phase sync"),
    (Target::MatchTempo, "Match tempo"),
    (Target::LoopIn, "Loop in"),
    (Target::LoopOut, "Loop out"),
    (Target::LoopHalf, "Halve loop"),
    (Target::LoopDouble, "Double loop"),
    (Target::Reloop, "Reloop"),
    (Target::ResetPitch, "Reset pitch"),
    (Target::PitchRange, "Pitch range"),
    (Target::BrowsePrevious, "Previous library track"),
    (Target::BrowseNext, "Next library track"),
    (Target::FxEnable, "Deck effects"),
    (Target::HotCue5, "Hot cue 5"),
    (Target::HotCue6, "Hot cue 6"),
    (Target::HotCue7, "Hot cue 7"),
    (Target::HotCue8, "Hot cue 8"),
    (Target::Sampler5, "Sampler 5"),
    (Target::Sampler6, "Sampler 6"),
    (Target::Sampler7, "Sampler 7"),
    (Target::Sampler8, "Sampler 8"),
    (Target::PadMode, "Deck pad mode"),
    (Target::SamplerLevel, "Sampler level"),
    (Target::Master, "Master volume"),
    (Target::Mute, "Channel mute"),
    (Target::Solo, "Channel solo"),
    (Target::SplitCue, "Split cue"),
    (Target::Quantize, "Global quantize"),
    (Target::Jog, "Jog wheel"),
    (Target::PlatterTouch, "Platter touch"),
    (Target::Vinyl, "Vinyl mode"),
    (Target::Censor, "Censor"),
    (Target::PitchBendDown, "Pitch bend down"),
    (Target::PitchBendUp, "Pitch bend up"),
    (Target::SeekBack, "Seek backward"),
    (Target::SeekForward, "Seek forward"),
    (Target::FxKnob1, "FX knob 1"),
    (Target::FxKnob2, "FX knob 2"),
    (Target::FxKnob3, "FX knob 3"),
    (Target::FxSlot1, "FX slot 1"),
    (Target::FxSlot2, "FX slot 2"),
    (Target::FxSlot3, "FX slot 3"),
    (Target::FxTap, "FX tap tempo"),
    (Target::FxTimeDown, "Shorter FX beat"),
    (Target::FxTimeUp, "Longer FX beat"),
    (Target::FourBarLoop, "Four-bar loop"),
    (Target::Shift, "Shift"),
    (Target::Browse, "Browse encoder"),
    (Target::PerformancePad1, "Performance pad 1"),
    (Target::PerformancePad2, "Performance pad 2"),
    (Target::PerformancePad3, "Performance pad 3"),
    (Target::PerformancePad4, "Performance pad 4"),
    (Target::PerformancePad5, "Performance pad 5"),
    (Target::PerformancePad6, "Performance pad 6"),
    (Target::PerformancePad7, "Performance pad 7"),
    (Target::PerformancePad8, "Performance pad 8"),
    (Target::NextPerformanceMode, "Next performance pad mode"),
    (Target::StemVocals, "Stem pad · Vocals"),
    (Target::StemDrums, "Stem pad · Drums"),
    (Target::StemBass, "Stem pad · Bass"),
    (Target::StemOther, "Stem pad · Other"),
    (Target::StemOriginal, "Stem mixer · Original"),
    (Target::StemSoloVocals, "Stem solo · Vocals"),
    (Target::StemSoloDrums, "Stem solo · Drums"),
    (Target::StemSoloBass, "Stem solo · Bass"),
    (Target::StemSoloOther, "Stem solo · Other"),
];

pub(super) const PERFORMANCE_PADS: [Target; 8] = [
    Target::PerformancePad1,
    Target::PerformancePad2,
    Target::PerformancePad3,
    Target::PerformancePad4,
    Target::PerformancePad5,
    Target::PerformancePad6,
    Target::PerformancePad7,
    Target::PerformancePad8,
];

// Appended targets preserve the existing MIDI editor indices. The command
// numbers are shared with StemDialog; 5 and 6 are reserved for open/cancel.
pub(super) const STEM_TARGETS: [Target; 9] = [
    Target::StemVocals,
    Target::StemDrums,
    Target::StemBass,
    Target::StemOther,
    Target::StemOriginal,
    Target::StemSoloVocals,
    Target::StemSoloDrums,
    Target::StemSoloBass,
    Target::StemSoloOther,
];

impl Target {
    pub(super) fn stem_command(self) -> Option<i32> {
        let i = STEM_TARGETS.iter().position(|&t| t == self)? as i32;
        Some(if i <= 4 { i } else { i + 2 })
    }
    pub(super) fn performance_control(self) -> bool {
        self == Self::NextPerformanceMode || PERFORMANCE_PADS.contains(&self)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Binding {
    pub key: Key,
    pub target: Target,
    pub deck: u8,
    pub mode: Mode,
    pub curve: Curve,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Settings {
    pub devices: BTreeMap<String, Device>,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Device {
    pub enabled: Option<bool>,
    #[serde(default)]
    pub feedback: Option<bool>,
    pub custom: Vec<Binding>,
    pub removed: Vec<Key>,
}
pub(super) fn model(name: &str) -> Option<&'static str> {
    let s = name.to_ascii_lowercase();
    if s.contains("ddj-400") {
        Some("Pioneer DDJ-400")
    } else if s.contains("ddj-sb3") {
        Some("Pioneer DDJ-SB3")
    } else if (s.contains("party mix") || s.contains("partymix"))
        && ![
            " iii", " ii", " mk", " 2", " 3", "mix2", "mix3", "live", "pro",
        ]
        .iter()
        .any(|v| s.contains(*v))
    {
        Some("Numark Party Mix")
    } else {
        None
    }
}
pub(super) fn reserved(name: &str) -> bool {
    name.to_ascii_lowercase().contains("mc4000")
}
pub(super) fn feedback_enabled(name: &str, device: Option<&Device>) -> bool {
    device
        .and_then(|d| d.feedback)
        .unwrap_or_else(|| model(name).is_some())
}

pub(super) const CUE_PADS: [Target; 8] = [
    Target::HotCue1,
    Target::HotCue2,
    Target::HotCue3,
    Target::HotCue4,
    Target::HotCue5,
    Target::HotCue6,
    Target::HotCue7,
    Target::HotCue8,
];

// Channel numbers below are MIDI status nibbles (zero based). The two
// Pioneer models use different pad channels.
fn add_pioneer(list: &mut Vec<Binding>, deck: u8, sb3: bool) {
    use Target::*;
    let mut add = |status, number, target, mode| {
        list.push(Binding {
            key: Key { status, number },
            target,
            deck,
            mode,
            curve: Curve::Linear,
        });
    };
    add(0x90 | deck, 84, Headphones, Mode::Toggle);
    add(0x90 | deck, 54, PlatterTouch, Mode::Momentary);
    for cc in [33, 34, 35] {
        add(0xb0 | deck, cc, Jog, Mode::Relative);
    }
    for (number, target) in [
        (0, Pitch),
        (4, ChannelGain),
        (7, EqHigh),
        (11, EqMid),
        (15, EqLow),
        (19, Fader),
    ] {
        add(0xb0 | deck, number, target, Mode::Absolute);
    }
    add(0xb6, 23 + deck, Filter, Mode::Absolute);
    add(0x96, 70 + deck, Load, Mode::Momentary);
    if deck == 0 {
        add(0xb6, 8, Master, Mode::Absolute);
        add(0xb6, 13, MonitorGain, Mode::Absolute);
        add(0xb6, 64, Browse, Mode::Relative);
        add(0xb6, 31, Crossfader, Mode::Absolute);
        if !sb3 {
            add(0xb6, 12, MonitorMix, Mode::Absolute);
        }
    }
    let pads = 0x97 + if sb3 { deck } else { deck * 2 };
    let samples = [
        Sampler1, Sampler2, Sampler3, Sampler4, Sampler5, Sampler6, Sampler7, Sampler8,
    ];
    for (i, (cue, sample)) in CUE_PADS.into_iter().zip(samples).enumerate() {
        add(pads, i as u8, cue, Mode::Momentary);
        add(pads, 48 + i as u8, sample, Mode::Momentary);
    }
    if sb3 {
        add(0x90 | deck, 23, Vinyl, Mode::Toggle);
        add(0x90 | deck, 20, Loop, Mode::Toggle);
        add(0x90 | deck, 18, LoopHalf, Mode::Momentary);
        add(0x90 | deck, 19, LoopDouble, Mode::Momentary);
        for (i, target) in [FxSlot1, FxSlot2, FxSlot3].into_iter().enumerate() {
            add(0x94 + deck, 71 + i as u8, target, Mode::Toggle);
        }
        for (i, target) in [FxKnob1, FxKnob2, FxKnob3].into_iter().enumerate() {
            add(0xb4 + deck, 2 + i as u8 * 2, target, Mode::Absolute);
        }
    } else {
        add(0x90 | deck, 16, LoopIn, Mode::Momentary);
        add(0x90 | deck, 17, LoopOut, Mode::Momentary);
        add(0x90 | deck, 77, Reloop, Mode::Momentary);
    }
}

pub(super) fn bindings(name: &str, dev: Option<&Device>) -> Vec<Binding> {
    // Transport addresses: Pioneer DDJ-400/SB3 MIDI message lists v1, and Mixxx Numark-Party-Mix.midi.xml.
    let mut list = Vec::new();
    for deck in 0..2u8 {
        let notes: &[(u8, Target, Mode)] = match model(name) {
            Some("Numark Party Mix") => &[
                (0, Target::Play, Mode::Toggle),
                (1, Target::Cue, Mode::Momentary),
                (2, Target::Sync, Mode::Toggle),
                (7, Target::Vinyl, Mode::Toggle),
                (27, Target::Headphones, Mode::Toggle),
            ],
            Some(_) => &[
                (11, Target::Play, Mode::Toggle),
                (12, Target::Cue, Mode::Momentary),
                (88, Target::Sync, Mode::Toggle),
            ],
            None => &[],
        };
        for &(number, target, mode) in notes {
            list.push(Binding {
                key: Key {
                    status: 0x90 | deck,
                    number,
                },
                target,
                deck,
                mode,
                curve: Curve::Linear,
            });
        }
        if model(name) == Some("Numark Party Mix") {
            let mut add = |status, number, target, mode| {
                list.push(Binding {
                    key: Key { status, number },
                    target,
                    deck,
                    mode,
                    curve: Curve::Linear,
                });
            };
            for (i, target) in CUE_PADS.into_iter().take(4).enumerate() {
                add(0x94 + deck, 0x14 + i as u8, target, Mode::Momentary);
            }
            add(0x9f, 2 + deck, Target::Load, Mode::Momentary);
            add(0xb0 | deck, 6, Target::Jog, Mode::Relative);
            if deck == 0 {
                add(0xbf, 0, Target::Browse, Mode::Relative);
            }
        }
        let controls: &[(u8, Target)] = match model(name) {
            Some("Numark Party Mix") => &[
                (9, Target::Pitch),
                (0x17, Target::ChannelGain),
                (0x18, Target::EqHigh),
                (0x19, Target::EqLow),
                (0x1c, Target::Fader),
            ],
            Some(name) => {
                add_pioneer(&mut list, deck, name == "Pioneer DDJ-SB3");
                &[]
            }
            None => {
                list.push(Binding {
                    key: Key {
                        status: 0xe0 | deck,
                        number: 0,
                    },
                    target: Target::Pitch,
                    deck,
                    mode: Mode::Absolute,
                    curve: Curve::Linear,
                });
                &[(7, Target::Fader), (74, Target::Filter)]
            }
        };
        for &(number, target) in controls {
            list.push(Binding {
                key: Key {
                    status: 0xb0 | deck,
                    number,
                },
                target,
                deck,
                mode: Mode::Absolute,
                curve: Curve::Linear,
            });
        }
    }
    if model(name) == Some("Numark Party Mix") {
        for (number, target) in [
            (8, Target::Crossfader),
            (12, Target::MonitorGain),
            (13, Target::MonitorMix),
        ] {
            list.push(Binding {
                key: Key {
                    status: 0xbf,
                    number,
                },
                target,
                deck: 0,
                mode: Mode::Absolute,
                curve: Curve::Linear,
            });
        }
    }
    if let Some(device) = dev {
        list.retain(|b| {
            !device.removed.contains(&b.key) && !device.custom.iter().any(|c| c.key == b.key)
        });
        list.extend(device.custom.iter().copied().map(|mut binding| {
            // A pad may switch into a hold mode at any time, including on imported profiles.
            if binding.target.performance_control() {
                binding.mode = Mode::Momentary;
            } else if binding.target.stem_command().is_some() {
                binding.mode = Mode::Toggle;
                binding.curve = Curve::Linear;
            }
            binding
        }));
    }
    list
}
impl Settings {
    fn validate(&self) -> Result<(), String> {
        let valid = |k: Key| {
            matches!(k.status >> 4, 9 | 11 | 14)
                && k.number < 128
                && (k.status >> 4 != 14 || k.number == 0)
        };
        if self.devices.len() > 128
            || self.devices.iter().any(|(n, d)| {
                n.len() > 512
                    || n.is_empty()
                    || d.custom.len() > 256
                    || d.removed.len() > 256
                    || d.custom.iter().any(|b| {
                        b.deck > 1
                            || !valid(b.key)
                            || b.target.stem_command().is_some()
                                && (b.key.status >> 4 == 14
                                    || d.custom.iter().filter(|x| x.key == b.key).count() != 1)
                    })
                    || d.removed.iter().any(|k| !valid(*k))
            })
        {
            return Err("Invalid MIDI mappings.".into());
        }
        Ok(())
    }
    pub fn read(path: &Path) -> Result<Self, String> {
        let f = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let mut bytes = Vec::new();
        f.take(262145)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 262144 {
            return Err("Invalid MIDI mappings.".into());
        }
        let s: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        s.validate()?;
        Ok(s)
    }
    pub fn write(&self, path: &Path, expected: &Settings) -> Result<(), String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > 262144 {
            return Err("Invalid MIDI mappings.".into());
        }
        let dir = path.parent().ok_or("Invalid MIDI mappings.")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(crate::library_store::side_path(path, ".lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|_| "MIDI mappings are being edited.".to_string())?;
        if Self::read(path)? != *expected {
            return Err("MIDI mappings changed on disk.".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}
