//! Prepared stereo stems use the deck's existing source position and one atomic
//! control word per deck. Samples are installed on the control plane, never decoded on render.
mod quality;
use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemSnapshot};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, OnceLock,
};
/// Immutable source revision captured during worker-side deck decoding.
#[derive(Clone, Copy)]
pub(crate) struct DeckSource {
    pub stamp: (u64, std::time::SystemTime),
    pub media_sha256: [u8; 32],
}

/// Source revision observed by the decoder and later by the preparation worker.
pub(crate) fn disk_stamp(path: &std::path::Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = path.metadata().ok()?;
    Some((meta.len(), meta.modified().ok()?))
}
pub const RATE: u32 = 44_100;
pub const NAMES: [&str; 4] = ["Vocals", "Drums", "Bass", "Other"];
const MAX_LIVE_BYTES: u64 = 256 << 20;
pub struct Audio {
    _lease: drdjpro_ui_spike::prepared_stems::CacheLease,
    pub(crate) snapshot: StemSnapshot,
    pcm: Vec<[i16; 8]>,
    pub peaks: [[f32; 192]; 4],
    pub db: [f32; 4],
    pub clipped: [f32; 4],
    pub similar: [Option<u8>; 4],
}
impl Audio {
    pub fn load(file: PreparedStems, cancel: impl Fn() -> bool) -> Result<Self, String> {
        let lease = file.deck_lease();
        let snapshot = file.snapshot();
        let n = file.frame_count();
        if n > MAX_LIVE_BYTES / 16 {
            return Err("Prepared set exceeds the 256 MiB live memory limit. Individual WAV export is available.".into());
        }
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(n as usize)
            .map_err(|e| e.to_string())?;
        let mut peaks = [[0_f32; 192]; 4];
        let mut sum = [0_f64; 4];
        let mut clipped = [0u64; 4];
        let mut similarity = quality::Similarity::default();
        file.visit_all(cancel, |block| {
            for bytes in block {
                let frame: [i16; 8] =
                    std::array::from_fn(|i| i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
                if pcm.len() % 16 == 0 {
                    similarity.observe(&frame);
                }
                let bin = pcm.len() * 192 / n as usize;
                for i in 0..4 {
                    for &v in &frame[i * 2..i * 2 + 2] {
                        let f = f32::from(v) / 32768.;
                        peaks[i][bin] = peaks[i][bin].max(f.abs());
                        sum[i] += f64::from(f * f);
                        clipped[i] += u64::from(v == i16::MAX || v == i16::MIN);
                    }
                }
                pcm.push(frame);
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        Ok(Self {
            _lease: lease,
            snapshot,
            pcm,
            peaks,
            db: sum.map(|s| (10. * (s / (2. * n as f64)).max(1e-12).log10()) as f32),
            clipped: clipped.map(|c| 100. * c as f32 / (2. * n as f32)),
            similar: similarity.finish(),
        })
    }
    pub fn frames(&self) -> usize {
        self.pcm.len()
    }
    fn sample(&self, pos: f64, stem: usize) -> [f32; 2] {
        if pos < 0. || pos >= self.frames() as f64 {
            return [0.; 2];
        }
        let i = pos as usize;
        let frac = (pos - i as f64) as f32;
        let a = &self.pcm[i];
        let b = &self.pcm[(i + 1).min(self.frames() - 1)];
        std::array::from_fn(|ch| {
            let a = f32::from(a[2 * stem + ch]);
            let b = f32::from(b[2 * stem + ch]);
            (a + (b - a) * frac) / 32768.
        })
    }
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Strip {
    pub gain: u8,
    pub mute: bool,
    pub solo: bool,
    pub effect: u8,
    pub wet: u8,
}
impl Default for Strip {
    fn default() -> Self {
        Self {
            gain: 100,
            mute: false,
            solo: false,
            effect: 0,
            wet: 8,
        }
    }
}
#[derive(Clone, Copy, Default)]
pub struct Mix {
    pub strips: [Strip; 4],
    pub enabled: bool,
    pub cue: u8,
}
impl Mix {
    pub fn valid(self) -> bool {
        self.cue <= 4
            && self
                .strips
                .iter()
                .all(|s| s.gain <= 100 && s.effect <= 2 && s.wet <= 15)
    }
    fn packed(self) -> u64 {
        let mut bits = (u64::from(self.enabled) << 63) | (u64::from(self.cue) << 60);
        for (i, s) in self.strips.iter().enumerate() {
            bits |= (u64::from(s.gain)
                | (u64::from(s.mute) << 7)
                | (u64::from(s.solo) << 8)
                | (u64::from(s.effect) << 9)
                | (u64::from(s.wet) << 11))
                << (15 * i);
        }
        bits
    }
    fn decode(bits: u64) -> Self {
        Self {
            enabled: bits >> 63 != 0,
            cue: ((bits >> 60) & 7) as u8,
            strips: std::array::from_fn(|i| {
                let b = bits >> (15 * i);
                Strip {
                    gain: (b & 127) as u8,
                    mute: b & 128 != 0,
                    solo: b & 256 != 0,
                    effect: ((b >> 9) & 3) as u8,
                    wet: ((b >> 11) & 15) as u8,
                }
            }),
        }
    }
}
pub struct Control {
    pub audio: OnceLock<Arc<Audio>>,
    bits: AtomicU64,
    cue: AtomicU64,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            audio: OnceLock::new(),
            bits: Mix::default().packed().into(),
            cue: 0.into(),
        }
    }
}
impl Control {
    pub fn active(&self) -> bool {
        self.bits.load(Ordering::Acquire) >> 63 != 0
    }
    pub fn mix(&self) -> Mix {
        Mix::decode(self.bits.load(Ordering::Acquire))
    }
    pub fn set(&self, mix: Mix) {
        self.bits.store(mix.packed(), Ordering::Release);
    }
    /// One bounded update on the audio thread. A simultaneous manual edit wins.
    pub(crate) fn apply_section_mutes(&self, changes: u32) -> bool {
        let bits = self.bits.load(Ordering::Acquire);
        if changes == 0 || bits >> 63 == 0 {
            return false;
        }
        let mut mix = Mix::decode(bits);
        for (i, strip) in mix.strips.iter_mut().enumerate() {
            let edit = changes >> (4 * i);
            if edit & 1 != 0 {
                strip.mute = edit & 2 != 0;
            }
            if edit & 4 != 0 {
                strip.solo = edit & 8 != 0;
            }
        }
        self.bits
            .compare_exchange(bits, mix.packed(), Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    pub fn cued(&self) -> bool {
        let v = self.bits.load(Ordering::Acquire);
        v >> 63 != 0 && (v >> 60) & 7 != 0
    }
    pub fn cue_frame(&self) -> [f32; 2] {
        let a = self.cue.load(Ordering::Relaxed);
        [f32::from_bits(a as u32), f32::from_bits((a >> 32) as u32)]
    }
}
// Smooth both sends together. Retargeting starts at the current mix, even if a
// preset interrupts a transition between effects. Only begin() advances time.
#[derive(Clone, Copy, Default)]
struct EffectRamp {
    wet: [f32; 2],
    goal: [f32; 2],
    step: [f32; 2],
    left: u32,
}
impl EffectRamp {
    fn set_target(&mut self, strip: Strip, frames: u32) {
        let wet = f32::from(strip.wet) / 15.;
        let goal = match strip.effect {
            1 => [wet, 0.],
            2 => [0., wet],
            _ => [0.; 2],
        };
        if goal != self.goal {
            self.goal = goal;
            self.left = frames;
            self.step = std::array::from_fn(|i| (goal[i] - self.wet[i]) / frames as f32);
        }
    }

    fn advance(&mut self) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        if self.left == 0 {
            self.wet = self.goal;
        } else {
            self.wet[0] += self.step[0];
            self.wet[1] += self.step[1];
        }
    }

    fn signal(&self, audio: &Audio, i: usize, p: f64) -> [f32; 2] {
        const DELAY: &[(f64, f32)] = &[(0.20, 0.5), (0.40, 0.2)];
        const REVERB: &[(f64, f32)] = &[(0.019, 0.27), (0.037, 0.18), (0.063, 0.14), (0.113, 0.08)];
        let mut sample = audio.sample(p, i);
        for (wet, taps) in self.wet.into_iter().zip([DELAY, REVERB]) {
            if wet == 0. {
                continue;
            }
            for &(delay, gain) in taps {
                let echo = audio.sample(p - delay * f64::from(RATE), i);
                for ch in 0..2 {
                    sample[ch] += echo[ch] * wet * gain;
                }
            }
        }
        sample
    }
}

pub struct Reader {
    last: u64,
    mix: Mix,
    target: [f32; 4],
    gain: [f32; 4],
    effects: [EffectRamp; 4],
    effect_frames: u32,
    step: f32,
    pub blend: f32,
    pub frame: [f32; 2],
}
impl Reader {
    pub fn new(rate: u32) -> Self {
        let ramp_frames = (rate as f32 * 0.005).max(1.);
        Self {
            last: 0,
            mix: Mix::default(),
            target: [1.; 4],
            gain: [1.; 4],
            effects: [EffectRamp::default(); 4],
            effect_frames: ramp_frames.ceil() as u32,
            step: 1. / ramp_frames,
            blend: 0.,
            frame: [0.; 2],
        }
    }
    fn sum(&self, audio: &Audio, p: f64) -> ([f32; 2], [f32; 2]) {
        let mut out = [0.; 2];
        let mut pfl = [0.; 2];
        for i in 0..4 {
            let cue = self.mix.cue == i as u8 + 1;
            if self.gain[i] == 0. && !cue {
                continue;
            }
            let stem = self.effects[i].signal(audio, i, p);
            if cue {
                pfl = stem;
            }
            for ch in 0..2 {
                out[ch] += stem[ch] * self.gain[i];
            }
        }
        (out, pfl)
    }
    pub fn begin(&mut self, c: &Control, pos: f64, audible: bool) {
        let bits = c.bits.load(Ordering::Acquire);
        if bits >> 63 == 0 && self.blend == 0. {
            return;
        }
        if self.last != bits {
            self.last = bits;
            self.mix = Mix::decode(bits);
            for (ramp, strip) in self.effects.iter_mut().zip(self.mix.strips) {
                ramp.set_target(strip, self.effect_frames);
            }
            let solo = self.mix.strips.iter().any(|s| s.solo);
            self.target = self.mix.strips.map(|s| {
                if s.mute || solo && !s.solo {
                    0.
                } else {
                    f32::from(s.gain) / 100.
                }
            });
        }
        let Some(audio) = c.audio.get() else { return };
        self.blend = (self.blend
            + if self.mix.enabled {
                self.step
            } else {
                -self.step
            })
        .clamp(0., 1.);
        for i in 0..4 {
            self.effects[i].advance();
            self.gain[i] += (self.target[i] - self.gain[i]).clamp(-self.step, self.step);
        }
        let (frame, pfl) = if audible {
            self.sum(audio, pos)
        } else {
            ([0.; 2], [0.; 2])
        };
        self.frame = frame;
        if self.mix.cue != 0 {
            c.cue.store(
                u64::from(pfl[0].to_bits()) | (u64::from(pfl[1].to_bits()) << 32),
                Ordering::Relaxed,
            );
        }
    }
    pub fn outgoing(&self, c: &Control, p: f64, ch: usize, dry: f32) -> f32 {
        if self.blend == 0. || ch > 1 {
            return dry;
        }
        let Some(audio) = c.audio.get() else {
            return dry;
        };
        let sample = self.sum(audio, p).0[ch];
        dry + (sample - dry) * self.blend
    }
}
