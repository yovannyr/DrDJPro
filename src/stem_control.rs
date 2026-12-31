//! Prepared stereo stems use the deck's existing source position and one atomic
//! control word per deck. Samples are installed on the control plane, never decoded on render.
mod window;
use drdjpro_ui_spike::prepared_stems::{IndexedDeck, PreparedStems, StemMeter, StemSnapshot};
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
// Packed PCM16 is sequentially compressed. It retains the old memory limit.
// The normal four-file path uses a bounded f32 window, including on long tracks.
const MAX_LEGACY_BYTES: u64 = 256 << 20;
enum Samples {
    Legacy(Vec<[i16; 8]>),
    Window(window::Window),
}

pub struct Audio {
    _lease: drdjpro_ui_spike::prepared_stems::CacheLease,
    pub(crate) snapshot: StemSnapshot,
    pcm: Samples,
    frames: usize,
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
        let mut meter = StemMeter::new(n);
        let pcm = if file.paged() {
            let pages = file
                .deck_pages(&cancel, |block| {
                    for frame in block {
                        meter.observe(frame);
                    }
                })
                .map_err(|e| e.to_string())?;
            Samples::Window(window::Window::start(pages, &cancel)?)
        } else {
            if n > MAX_LEGACY_BYTES / 16 {
                return Err(
                    "Legacy stems exceed 256 MiB. Prepare a lossless set to stream this track."
                        .into(),
                );
            }
            let mut pcm = Vec::new();
            pcm.try_reserve_exact(n as usize)
                .map_err(|e| e.to_string())?;
            file.visit_all(&cancel, |block| {
                for bytes in block {
                    let frame: [i16; 8] = std::array::from_fn(|i| {
                        i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]])
                    });
                    meter.observe(&frame.map(|v| f32::from(v) / 32768.));
                    pcm.push(frame);
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            Samples::Legacy(pcm)
        };
        if cancel() {
            return Err("Cancelled".into());
        }
        let levels = meter.finish().map_err(|e| e.to_string())?;
        Ok(Self {
            _lease: lease,
            snapshot,
            pcm,
            frames: n as usize,
            peaks: levels.peaks,
            db: levels.db,
            clipped: levels.clipped,
            similar: levels.similar,
        })
    }

    pub(crate) fn indexed(deck: IndexedDeck, cancel: &dyn Fn() -> bool) -> Result<Self, String> {
        let IndexedDeck {
            pages,
            lease,
            snapshot,
            frames,
            levels,
        } = deck;
        Ok(Self {
            _lease: lease,
            snapshot,
            pcm: Samples::Window(window::Window::start(pages, cancel)?),
            frames: frames as usize,
            peaks: levels.peaks,
            db: levels.db,
            clipped: levels.clipped,
            similar: levels.similar,
        })
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(&self.pcm,Samples::Window(window) if window.failed())
    }

    fn request(&self, pos: f64, region: Option<(usize, usize)>) {
        if let Samples::Window(window) = &self.pcm {
            window.request((pos as usize).min(self.frames - 1), region);
        }
    }

    fn sample(&self, pos: f64, stem: usize, region: Option<(usize, usize)>) -> Option<[f32; 2]> {
        if pos < 0. || pos >= self.frames() as f64 {
            return Some([0.; 2]);
        }
        let i = pos as usize;
        let frac = (pos - i as f64) as f32;
        let pair = |index: usize| match &self.pcm {
            Samples::Legacy(pcm) => Some(std::array::from_fn(|ch| {
                f32::from(pcm[index][2 * stem + ch]) / 32768.
            })),
            Samples::Window(window) => window.read(index, stem),
        };
        let a = pair(i)?;
        if frac == 0. {
            return Some(a);
        }
        let next = match region {
            Some((start, end)) if i + 1 >= end && start < self.frames() => start,
            _ => (i + 1).min(self.frames() - 1),
        };
        let b = pair(next)?;
        Some(std::array::from_fn(|ch| a[ch] + (b[ch] - a[ch]) * frac))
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
        // Preserve the routing reservation until the controller releases it,
        // but never repeat a cached headphone frame on a failed reader.
        if self.audio.get().is_some_and(|a| a.failed()) {
            return [0.; 2];
        }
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

    fn signal(
        &self,
        audio: &Audio,
        i: usize,
        p: f64,
        region: Option<(usize, usize)>,
    ) -> Option<[f32; 2]> {
        const DELAY: &[(f64, f32)] = &[(0.20, 0.5), (0.40, 0.2)];
        const REVERB: &[(f64, f32)] = &[(0.019, 0.27), (0.037, 0.18), (0.063, 0.14), (0.113, 0.08)];
        let mut sample = audio.sample(p, i, region)?;
        for (wet, taps) in self.wet.into_iter().zip([DELAY, REVERB]) {
            if wet == 0. {
                continue;
            }
            for &(delay, gain) in taps {
                let echo = audio.sample(p - delay * f64::from(RATE), i, None)?;
                for ch in 0..2 {
                    sample[ch] += echo[ch] * wet * gain;
                }
            }
        }
        Some(sample)
    }
}

/// One source clock for all lanes and PFL. A varying tempo correction
/// overlaps two master heads, each of which can overlap two source grains.
#[derive(Clone, Copy)]
pub(crate) struct ReadHeads {
    taps: [(f64, f32); 4],
    center: f64,
    region: Option<(usize, usize)>,
}
impl From<f64> for ReadHeads {
    fn from(center: f64) -> Self {
        Self {
            center,
            region: None,
            taps: [(center, 1.), (0., 0.), (0., 0.), (0., 0.)],
        }
    }
}
impl ReadHeads {
    pub(crate) fn with_loop(
        mut self,
        source_rate: u32,
        region: Option<crate::looping::FrameLoop>,
    ) -> Self {
        let index =
            |p: usize| (p as u64 * u64::from(RATE)).div_ceil(u64::from(source_rate)) as usize;
        self.region = region
            .map(|r| (index(r.start), index(r.end)))
            .filter(|&(a, b)| a < b);
        self
    }

    pub(crate) fn locked(
        center: f64,
        master: drdj_keylock::micro::Head,
        clip: &drdj_keylock::PreparedKeylock,
        source_rate: u32,
        region: Option<crate::looping::FrameLoop>,
    ) -> Self {
        let scale = f64::from(RATE) / f64::from(source_rate);
        let wrap = |p: f64| {
            region.map_or(p, |r| {
                r.start as f64 + (p - r.start as f64).rem_euclid((r.end - r.start) as f64)
            })
        };
        let mut taps = [(0., 0.); 4];
        for (i, (frame, gain)) in [
            (master.old, 1. - master.weight),
            (master.new, master.weight),
        ]
        .into_iter()
        .enumerate()
        {
            if gain == 0. {
                continue;
            }
            // Only the transport wraps. A grain overlapping an edge must
            // not retrigger the opposite edge before the master gets there.
            let pos = wrap(frame);
            let grain = clip.stem_head(pos);
            let local = |tap: f64| {
                let (start, end) = region.map_or((0., clip.source_frames() as f64), |r| {
                    (r.start as f64, r.end as f64)
                });
                let lower = start + (pos - start) * 0.125;
                let upper = end - (end - pos) * 0.125;
                tap.max(lower).min(upper) * scale
            };
            taps[2 * i] = (local(grain.old), gain * (1. - grain.weight));
            taps[2 * i + 1] = (local(grain.new), gain * grain.weight);
        }
        Self {
            taps,
            center,
            region: None,
        }
        .with_loop(source_rate, region)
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
    outgoing_frame: Option<[f32; 2]>,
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
            outgoing_frame: None,
        }
    }
    fn sum(&self, audio: &Audio, heads: ReadHeads) -> Option<([f32; 2], [f32; 2])> {
        if heads.taps[0].1 == 1. {
            return self.at(audio, heads.taps[0].0, heads.region);
        }
        let mut frame = [0.; 2];
        let mut pfl = [0.; 2];
        for (p, gain) in heads.taps {
            if gain == 0. {
                continue;
            }
            let (signal, cue) = self.at(audio, p, heads.region)?;
            for ch in 0..2 {
                frame[ch] += gain * signal[ch];
                pfl[ch] += gain * cue[ch];
            }
        }
        Some((frame, pfl))
    }

    fn at(
        &self,
        audio: &Audio,
        p: f64,
        region: Option<(usize, usize)>,
    ) -> Option<([f32; 2], [f32; 2])> {
        if audio.failed() {
            return None;
        }
        let mut out = [0.; 2];
        let mut pfl = [0.; 2];
        for i in 0..4 {
            let cue = self.mix.cue == i as u8 + 1;
            if self.gain[i] == 0. && !cue {
                continue;
            }
            let stem = self.effects[i].signal(audio, i, p, region)?;
            if cue {
                pfl = stem.map(|x| x.clamp(-1., 1.));
            }
            for ch in 0..2 {
                out[ch] += stem[ch] * self.gain[i];
            }
        }
        Some((out, pfl))
    }
    /// Replacing the renderer on the same recording must not temporarily
    /// reintroduce muted stems during the transport handoff.
    pub(crate) fn for_control(rate: u32, control: &Control) -> Self {
        let mut reader = Self::new(rate);
        let bits = control.bits.load(Ordering::Acquire);
        if bits >> 63 != 0 {
            reader.update(bits);
            reader.blend = 1.;
            reader.gain = reader.target;
            for effect in &mut reader.effects {
                effect.wet = effect.goal;
                effect.left = 0;
            }
        }
        reader
    }

    fn update(&mut self, bits: u64) {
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
    }

    pub fn begin(&mut self, c: &Control, heads: impl Into<ReadHeads>, audible: bool) {
        let heads = heads.into();
        let pos = heads.center;
        let Some(audio) = c.audio.get() else { return };
        let bits = c.bits.load(Ordering::Acquire);
        if bits >> 63 == 0 && self.blend == 0. {
            audio.request(pos, heads.region);
            return;
        }
        self.update(bits);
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
        // Snapshot the incoming frame before a seek can evict the previous page.
        let rendered = if audible {
            self.sum(audio, heads)
        } else {
            Some(([0.; 2], [0.; 2]))
        };
        audio.request(pos, heads.region);
        let Some((frame, pfl)) = rendered else {
            // All lanes or none. Preserve the dry deck on a seek miss,
            // clear headphone audio and ramp up only at the new position.
            self.blend = 0.;
            self.frame = [0.; 2];
            c.cue.store(0, Ordering::Relaxed);
            return;
        };
        self.frame = frame;
        if self.mix.cue != 0 {
            c.cue.store(
                u64::from(pfl[0].to_bits()) | (u64::from(pfl[1].to_bits()) << 32),
                Ordering::Relaxed,
            );
        }
    }
    pub fn outgoing(&mut self, c: &Control, p: impl Into<ReadHeads>, ch: usize, dry: f32) -> f32 {
        if self.blend == 0. || ch > 1 {
            return dry;
        }
        let Some(audio) = c.audio.get() else {
            return dry;
        };
        // The worker can replace a page between stereo channel pulls.
        // Resolve both channels from the same observation.
        if ch == 0 {
            self.outgoing_frame = self.sum(audio, p.into()).map(|pair| pair.0);
        }
        let Some(frame) = self.outgoing_frame else {
            return dry;
        };
        let sample = frame[ch];
        dry + (sample - dry) * self.blend
    }
}
