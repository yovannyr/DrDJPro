//! Prepared stereo stems use the deck's existing source position and one atomic
//! control word per deck. Samples are installed on the control plane, never decoded on render.
#[cfg(test)]
mod progressive_tests;
#[cfg(test)]
pub(crate) use progressive_tests::attach_test_prefix;
#[cfg(any(test, feature = "ml-import"))]
mod demand;
mod window;
use drdjpro_ui_spike::prepared_stems::{IndexedDeck, PreparedStems, StemMeter, StemSnapshot};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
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

    #[cfg(test)]
    pub fn frames(&self) -> usize {
        self.frames
    }

    pub(crate) fn failed(&self) -> bool {
        matches!(&self.pcm,Samples::Window(window) if window.failed())
    }
}

// The render view borrows either a committed package or this generation's
// growing samples. A preview has no cache identity or transferable metadata.
struct View<'a> {
    demand_epoch: Option<u64>,
    pcm: &'a Samples,
    frames: usize,
    preview: bool,
}

impl View<'_> {
    fn failed(&self) -> bool {
        matches!(self.pcm,Samples::Window(window) if window.failed())
    }

    // Leave room for the 5 ms return ramp at up to 2x transport speed.
    fn has_headroom(&self, frame: usize) -> bool {
        if !self.preview {
            return true;
        }
        let Samples::Window(window) = self.pcm else {
            return false;
        };
        let ahead = frame.saturating_add(512).min(self.frames - 1);
        window.read(ahead, 0).is_some()
    }
    fn supports(&self, heads: ReadHeads) -> bool {
        if !self.preview {
            return true;
        }
        if !heads.linked {
            return self.has_headroom(heads.center as usize);
        }
        // Cover the next overlapping 20 ms grains and Sync correction
        // before they acquire weight. Also check each actual leading tap.
        let guard = (heads.center as usize).saturating_add(3072);
        self.has_headroom(guard)
            && heads
                .taps
                .iter()
                .all(|&(p, weight)| weight == 0. || self.has_headroom(p as usize))
    }

    fn request(&self, pos: f64, region: Option<(usize, usize)>) {
        if let Samples::Window(window) = self.pcm {
            let frame = (pos as usize).min(self.frames - 1);
            if let Some(epoch) = self.demand_epoch {
                window.request_demand(epoch, frame);
            } else {
                window.request(frame, region);
            }
        }
    }

    fn sample(&self, pos: f64, stem: usize, region: Option<(usize, usize)>) -> Option<[f32; 2]> {
        if pos < 0. || pos >= self.frames as f64 {
            return Some([0.; 2]);
        }
        let i = pos as usize;
        let frac = (pos - i as f64) as f32;
        let pair = |index: usize| match self.pcm {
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
            Some((start, end)) if i + 1 >= end && start < self.frames => start,
            _ => (i + 1).min(self.frames - 1),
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
/// Temporary solo groups overlay the user's mutes. Original bypass
/// preserves all strip settings for later use.
#[derive(Clone, Copy)]
pub(crate) enum QuickMix {
    Acapella,
    Instrumental,
    Original,
}

impl Mix {
    pub(crate) fn quick(mut self, mode: QuickMix) -> Self {
        let mask = match mode {
            QuickMix::Acapella => [true, false, false, false],
            QuickMix::Instrumental => [false, true, true, true],
            QuickMix::Original => {
                self.enabled = false;
                self.cue = 0;
                return self;
            }
        };
        let restore = self.enabled && self.strips.map(|s| s.solo) == mask;
        for (strip, select) in self.strips.iter_mut().zip(mask) {
            strip.solo = select && !restore;
        }
        self.enabled = true;
        self
    }

    fn gains(self) -> [f32; 4] {
        let solo = self.strips.iter().any(|s| s.solo);
        self.strips.map(|s| {
            let audible = if solo { s.solo } else { !s.mute };
            if audible {
                f32::from(s.gain) / 100.
            } else {
                0.
            }
        })
    }

    // Monitoring and dry effect settings never replace the program signal.
    pub(crate) fn edited(self) -> bool {
        self.enabled
            && (self.gains() != [1.; 4] || self.strips.iter().any(|s| s.effect != 0 && s.wet != 0))
    }

    pub fn valid(self) -> bool {
        self.cue <= 4
            && self
                .strips
                .iter()
                .all(|s| s.gain <= 100 && s.effect <= 2 && s.wet <= 15)
    }
    pub(crate) fn releases_only(self, mut current: Self) -> bool {
        if current.cue == 0 || self.cue != 0 {
            return false;
        }
        current.cue = 0;
        self.packed() == current.packed()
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
struct Preview {
    smooth_stop: AtomicBool,
    demand: bool,
    writing: AtomicBool,
    generation: AtomicU64,
    frames: usize,
    pcm: Samples,
    cancel: Arc<AtomicBool>,
}

impl Preview {
    fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
        if !self.demand {
            if let Samples::Window(window) = &self.pcm {
                window.stop();
            }
        }
    }
}

pub struct Control {
    generation: AtomicU64,
    preview: OnceLock<Preview>,
    pub audio: OnceLock<Arc<Audio>>,
    bits: AtomicU64,
    cue: AtomicU64,
    cue_lane: AtomicU8,
    cue_epoch: AtomicU64,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            audio: OnceLock::new(),
            preview: OnceLock::new(),
            generation: 0.into(),
            bits: Mix::default().packed().into(),
            cue: 0.into(),
            cue_lane: 0.into(),
            cue_epoch: 0.into(),
        }
    }
}
impl Control {
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// May run at a scheduled audio boundary. No wakeups, ownership
    /// transfers or filesystem work. The reader thread observes the stop.
    pub(crate) fn invalidate_preview(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Some(preview) = self.preview.get() {
            preview.stop();
        }
    }

    /// Stop reading immediately. The renderer can still de-click its
    /// already produced master sample on this transport generation only.
    pub(crate) fn stop_preview_for_audio(&self) {
        if let Some(p) = self.preview.get() {
            if !p.cancel.load(Ordering::Acquire)
                && self.generation() == p.generation.load(Ordering::Acquire)
            {
                p.smooth_stop.store(true, Ordering::Release);
                p.stop();
            }
        }
    }

    fn fading_preview(&self) -> bool {
        self.audio.get().is_none()
            && self.preview.get().is_some_and(|p| {
                p.smooth_stop.load(Ordering::Acquire)
                    && p.generation.load(Ordering::Acquire) == self.generation()
            })
    }

    /// Install at most one speculative source per loaded recording. The
    /// caller runs on a worker; publication races are vetoed again by view().
    #[cfg(any(test, feature = "ml-import"))]
    fn attach_pages(
        &self,
        generation: u64,
        frames: usize,
        pages: impl window::Pages,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), String> {
        if self.generation() != generation || self.has_samples() || cancel.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        let pcm = Samples::Window(window::Window::growing(pages, frames, cancel.clone())?);
        self.preview
            .set(Preview {
                smooth_stop: false.into(),
                demand: false,
                writing: false.into(),
                generation: generation.into(),
                frames,
                pcm,
                cancel,
            })
            .map_err(|_| "Stem preview already installed")?;
        if self.generation() != generation || self.audio.get().is_some() || self.failed() {
            if let Some(p) = self.preview.get() {
                p.stop();
            }
            return Err("Cancelled".into());
        }
        Ok(())
    }

    #[cfg(feature = "ml-import")]
    pub(crate) fn attach_preview(
        &self,
        generation: u64,
        frames: usize,
        pages: drdjpro_ui_spike::prepared_stems::ProgressivePages,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), String> {
        self.attach_pages(generation, frames, pages, cancel)
    }

    /// Control plane only. Do not steal a playing preview's window:
    /// a newly opened cache reader might still be at the start of the
    /// song. A stale active mix must release its routing reservation first.
    pub(crate) fn install(&self, audio: Arc<Audio>) -> bool {
        if self.audio.get().is_some() {
            return false;
        }
        if let Some(preview) = self.preview.get() {
            if self.active() {
                return false;
            }
            let stale = self.failed();
            preview.stop();
            if stale {
                self.set(Mix::default());
            }
        }
        self.audio.set(audio).is_ok()
    }

    pub(crate) fn can_reserve_demand(&self) -> bool {
        !self.active()
            && self.audio.get().is_none()
            && self.preview.get().is_none_or(|p| {
                p.demand && !p.writing.load(Ordering::Acquire) && p.cancel.load(Ordering::Acquire)
            })
    }

    pub(crate) fn has_samples(&self) -> bool {
        self.audio.get().is_some() || self.preview.get().is_some()
    }

    fn view(&self) -> Option<View<'_>> {
        if let Some(audio) = self.audio.get() {
            return Some(View {
                demand_epoch: None,
                pcm: &audio.pcm,
                frames: audio.frames,
                preview: false,
            });
        }
        let preview = self.preview.get()?;
        let epoch = preview.generation.load(Ordering::Acquire);
        if epoch != self.generation() || preview.cancel.load(Ordering::Acquire) {
            return None;
        }
        Some(View {
            demand_epoch: preview.demand.then_some(epoch),
            pcm: &preview.pcm,
            frames: preview.frames,
            preview: true,
        })
    }

    pub(crate) fn failed(&self) -> bool {
        if let Some(a) = self.audio.get() {
            return a.failed();
        }
        self.preview.get().is_some() && self.view().is_none_or(|v| v.failed())
    }

    /// Producer progress alone cannot make the controls available. Require
    /// the current frame and the next interpolation point in resident memory.
    pub(crate) fn preview_position(&self, pos: f64, linked: bool) -> Option<(usize, bool)> {
        let v = self.view()?;
        if !v.preview || v.failed() || !pos.is_finite() || pos < 0. || pos >= v.frames as f64 {
            return None;
        }
        let Samples::Window(window) = v.pcm else {
            return None;
        };
        let frame = pos as usize;
        let ready = v.supports(ReadHeads {
            linked,
            ..ReadHeads::from(pos)
        }) && window.read(frame, 0).is_some()
            && window.read((frame + 1).min(v.frames - 1), 0).is_some();
        let visible = window.available_frames().min(v.frames);
        v.demand_epoch
            .is_none_or(|epoch| self.demand_current(epoch))
            .then_some((visible, ready))
    }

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
    // CueSend consumes the frame the renderer actually produced. A new
    // request between channels takes effect on the next stereo frame.
    fn publish_monitor(&self, lane: u8, frame: Option<[f32; 2]>, epoch: Option<u64>) {
        self.cue_epoch
            .store(epoch.unwrap_or_default(), Ordering::Relaxed);
        let pair = frame.unwrap_or_default();
        self.cue.store(
            u64::from(pair[0].to_bits()) | (u64::from(pair[1].to_bits()) << 32),
            Ordering::Relaxed,
        );
        self.cue_lane.store(
            if lane != 0 && frame.is_none() {
                u8::MAX
            } else {
                lane
            },
            Ordering::Release,
        );
    }

    fn demand_current(&self, epoch: u64) -> bool {
        self.generation() == epoch
            && self.audio.get().is_none()
            && self.preview.get().is_some_and(|p| {
                p.demand
                    && p.generation.load(Ordering::Acquire) == epoch
                    && !p.cancel.load(Ordering::Acquire)
            })
    }

    fn stale_cue(&self) -> bool {
        let epoch = self.cue_epoch.load(Ordering::Relaxed);
        epoch != 0 && !self.demand_current(epoch)
    }

    /// None releases the send. Lane zero means immediate silence on a
    /// paused or unavailable source, without replaying a previous frame.
    pub(crate) fn monitor_frame(&self) -> Option<(u8, [f32; 2])> {
        let lane = self.cue_lane.load(Ordering::Acquire);
        if lane == 0 {
            return None;
        }
        if lane == u8::MAX || self.failed() || self.stale_cue() {
            return Some((0, [0.; 2]));
        }
        Some((lane, self.cue_frame()))
    }

    pub fn cue_frame(&self) -> [f32; 2] {
        // Preserve the routing reservation until the controller releases it,
        // but never repeat a cached headphone frame on a failed reader.
        if self.failed() || self.stale_cue() {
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
        audio: &View<'_>,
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
    linked: bool,
    center: f64,
    region: Option<(usize, usize)>,
}
impl From<f64> for ReadHeads {
    fn from(center: f64) -> Self {
        Self {
            center,
            region: None,
            linked: false,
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
            linked: true,
            center,
            region: None,
        }
        .with_loop(source_rate, region)
    }
}
// A single linked scale preserves stereo balance if correlated lanes or
// effect sends exceed unity. The normal deck EQ and master limiter follow.
fn limited(pair: [f32; 2]) -> [f32; 2] {
    let peak = pair[0].abs().max(pair[1].abs());
    if peak > 1. {
        pair.map(|x| x / peak)
    } else {
        pair
    }
}

type StemFrame = ([f32; 2], Option<[f32; 2]>);

pub struct Reader {
    preview: bool,
    preview_sample: bool,
    sample_epoch: Option<u64>,
    demand_epoch: Option<u64>,
    last: u64,
    mix: Mix,
    target: [f32; 4],
    gain: [f32; 4],
    effects: [EffectRamp; 4],
    effect_frames: u32,
    step: f32,
    edited: bool,
    pub blend: f32,
    pub frame: [f32; 2],
    outgoing_frame: Option<[f32; 2]>,
}
impl Reader {
    pub fn new(rate: u32) -> Self {
        let ramp_frames = (rate as f32 * 0.005).max(1.);
        Self {
            preview: false,
            preview_sample: false,
            sample_epoch: None,
            demand_epoch: None,
            last: 0,
            mix: Mix::default(),
            target: [1.; 4],
            gain: [1.; 4],
            effects: [EffectRamp::default(); 4],
            effect_frames: ramp_frames.ceil() as u32,
            step: 1. / ramp_frames,
            edited: false,
            blend: 0.,
            frame: [0.; 2],
            outgoing_frame: None,
        }
    }
    fn sum(&self, audio: &View<'_>, heads: ReadHeads) -> Option<StemFrame> {
        if heads.taps[0].1 == 1. {
            return self.at(audio, heads.taps[0].0, heads.region);
        }
        let mut frame = [0.; 2];
        let mut pfl = Some([0.; 2]);
        for (p, gain) in heads.taps {
            if gain == 0. {
                continue;
            }
            let (signal, cue) = self.at(audio, p, heads.region)?;
            for ch in 0..2 {
                frame[ch] += gain * signal[ch];
            }
            pfl = pfl
                .zip(cue)
                .map(|(a, b)| std::array::from_fn(|i| a[i] + gain * b[i]));
        }
        Some((frame, pfl))
    }

    fn at(&self, audio: &View<'_>, p: f64, region: Option<(usize, usize)>) -> Option<StemFrame> {
        // Even all-muted mixes must fall back to dry at a missing page.
        if audio.failed() || (audio.preview && audio.sample(p, 0, region).is_none()) {
            return None;
        }
        let mut out = [0.; 2];
        let mut pfl = Some([0.; 2]);
        for i in 0..4 {
            let cue = self.mix.cue == i as u8 + 1;
            if (self.blend == 0. || self.gain[i] == 0.) && !cue {
                continue;
            }
            let Some(stem) = self.effects[i].signal(audio, i, p, region) else {
                if cue && (self.blend == 0. || self.gain[i] == 0.) {
                    // Cue-only history can be cold after a jump. Never unmute
                    // the original on master for a missing headphone tap.
                    pfl = None;
                    continue;
                }
                return None;
            };
            if cue {
                pfl = Some(limited(stem));
            }
            for ch in 0..2 {
                out[ch] += stem[ch] * self.gain[i];
            }
        }
        Some((limited(out), pfl))
    }
    /// Replacing the renderer on the same recording must not temporarily
    /// reintroduce muted stems during the transport handoff.
    pub(crate) fn for_control(rate: u32, control: &Control) -> Self {
        let mut reader = Self::new(rate);
        let view = control.view();
        let bits = control.bits.load(Ordering::Acquire);
        if let Some(view) = view {
            if view
                .demand_epoch
                .is_some_and(|epoch| !control.demand_current(epoch))
            {
                return reader;
            }
            reader.preview = view.preview;
            reader.demand_epoch = view.demand_epoch;
        } else if control.preview.get().is_some_and(|p| p.demand) {
            return reader;
        }
        if bits >> 63 != 0 {
            reader.update(bits);
            reader.blend = if reader.edited { 1. } else { 0. };
            reader.settle();
        }
        reader
    }

    fn settle(&mut self) {
        self.gain = self.target;
        for effect in &mut self.effects {
            if effect.left != 0 {
                effect.wet = effect.goal;
                effect.left = 0;
            }
        }
    }

    fn update(&mut self, bits: u64) {
        if self.last != bits {
            self.last = bits;
            self.mix = Mix::decode(bits);
            for (ramp, strip) in self.effects.iter_mut().zip(self.mix.strips) {
                ramp.set_target(strip, self.effect_frames);
            }
            self.target = self.mix.gains();
            self.edited = self.mix.edited();
        }
    }

    fn unavailable(&mut self, c: &Control, audible: bool) {
        // No access to revoked samples. Only ramp the last
        // rendered stereo value, and never carry it across a seek.
        if self.preview_sample
            && audible
            && self.blend > 0.
            && c.fading_preview()
            && self
                .sample_epoch
                .is_none_or(|epoch| c.generation() == epoch)
        {
            self.blend = (self.blend - self.step).max(0.);
        } else {
            self.preview_sample = false;
            self.blend = 0.;
            self.frame = [0.; 2];
        }
    }

    pub fn begin(&mut self, c: &Control, heads: impl Into<ReadHeads>, audible: bool) {
        // Observing a post-stop mix must also observe the preceding
        // cancellation when acquiring the preview, including for PFL.
        let bits = c.bits.load(Ordering::Acquire);
        self.begin_view(c, heads.into(), audible, bits, c.view());
    }

    fn begin_view(
        &mut self,
        c: &Control,
        heads: ReadHeads,
        audible: bool,
        bits: u64,
        source: Option<View<'_>>,
    ) {
        let pos = heads.center;
        let was_preview = self.preview;
        // The mix may have been cleared between an old control snapshot
        // and acquisition of a newly bound ring. Re-read under this epoch.
        let bits = if c.preview.get().is_some_and(|p| p.demand) {
            c.bits.load(Ordering::Acquire)
        } else {
            bits
        };
        let source = source.filter(|v| v.demand_epoch.is_none_or(|epoch| c.demand_current(epoch)));
        let old_epoch = self.demand_epoch;
        self.demand_epoch = source.as_ref().and_then(|v| v.demand_epoch);
        let rebound = self.demand_epoch.is_some()
            && self.demand_epoch != old_epoch
            && (was_preview || self.preview_sample);
        self.preview = source.as_ref().is_some_and(|v| v.preview);
        // Cancellation, release and a new prepared reader can all arrive
        // between two pulls. Flush preview state for one frame even when
        // the transient missing source was never observed here.
        let retired = rebound
            || (!self.preview && (was_preview || (self.preview_sample && source.is_some())));
        let Some(audio) = source.filter(|_| !retired) else {
            if retired {
                self.last = 0;
                self.mix = Mix::default();
                self.edited = false;
                self.target = [1.; 4];
                self.gain = self.target;
                self.effects = [EffectRamp::default(); 4];
                self.outgoing_frame = None;
            }
            self.unavailable(c, audible && !rebound);
            let bits = c.bits.load(Ordering::Acquire);
            let lane = if bits >> 63 != 0 {
                ((bits >> 60) & 7) as u8
            } else {
                0
            };
            let previous = c.cue_lane.load(Ordering::Relaxed);
            if lane != 0 || previous != 0 {
                // A concurrent UI release must still flush the prior PFL
                // frame before handing headphones back to ordinary deck cue.
                c.publish_monitor(
                    if previous == u8::MAX {
                        lane
                    } else {
                        lane.max(previous)
                    },
                    None,
                    None,
                );
            }
            return;
        };
        self.update(bits);
        if !self.edited && self.blend == 0. && (!self.mix.enabled || self.mix.cue == 0) {
            audio.request(pos, heads.region);
            if c.cue_lane.load(Ordering::Relaxed) != 0 {
                c.publish_monitor(0, None, None);
            }
            // Prime the next change from a stable neutral state.
            self.settle();
            return;
        }
        let previous_blend = self.blend;
        let wet = self.edited && audio.supports(heads);
        self.blend = (self.blend + if wet { self.step } else { -self.step }).clamp(0., 1.);
        for i in 0..4 {
            self.effects[i].advance();
            self.gain[i] += (self.target[i] - self.gain[i]).clamp(-self.step, self.step);
        }
        // Snapshot the incoming frame before a seek can evict the previous page.
        let rendered = if audible {
            self.sum(&audio, heads)
        } else {
            Some(([0.; 2], None))
        };
        audio.request(pos, heads.region);
        // The worker can reuse this ring after a seek between lane reads.
        let Some((frame, pfl)) = rendered.filter(|_| {
            audio
                .demand_epoch
                .is_none_or(|epoch| c.demand_current(epoch))
        }) else {
            // All lanes or none. Preserve the dry deck on a seek miss,
            // clear headphone audio and ramp up only at the new position.
            // The guard can also stop the window after we acquired the view.
            self.blend = previous_blend;
            self.unavailable(c, audible);
            c.publish_monitor(self.mix.cue, None, None);
            return;
        };
        self.preview_sample = self.preview && audible;
        self.sample_epoch = audio.demand_epoch;
        self.frame = frame;
        if self.mix.cue != 0 || c.cue_lane.load(Ordering::Relaxed) != 0 {
            c.publish_monitor(self.mix.cue, pfl, audio.demand_epoch);
        }
    }
    pub(crate) fn fading(&self) -> bool {
        self.blend > 0. || (self.mix.enabled && self.mix.cue != 0)
    }

    pub fn outgoing(
        &mut self,
        c: &Control,
        p: impl Into<ReadHeads>,
        ch: usize,
        dry: f32,
        incoming: f32,
    ) -> f32 {
        if !self.fading() || ch > 1 {
            return dry;
        }
        let Some(audio) = c.view() else {
            return dry;
        };
        if audio.demand_epoch != self.demand_epoch {
            return dry;
        }
        if ch == 0 {
            let frame = self.sum(&audio, p.into()).filter(|_| {
                audio
                    .demand_epoch
                    .is_none_or(|epoch| c.demand_current(epoch))
            });
            self.outgoing_frame = frame.map(|pair| pair.0);
            if let Some((lane, new)) = c.monitor_frame().filter(|(lane, _)| *lane != 0) {
                let mixed = frame.and_then(|pair| pair.1).map(|old| {
                    std::array::from_fn(|i| old[i] * (1. - incoming) + new[i] * incoming)
                });
                c.publish_monitor(lane, mixed, audio.demand_epoch);
            }
        }
        if self.blend == 0. {
            return dry;
        }
        let Some(frame) = self.outgoing_frame else {
            return dry;
        };
        let sample = frame[ch];
        dry + (sample - dry) * self.blend
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cue_bus::{CueSend, DeckMixControl},
        deck_render::{DeckRenderer, RenderControl, RenderFormat, SeekFrame},
        looping::PcmSource,
    };
    use drdjpro_ui_spike::prepared_stems::StemProfile;
    use std::time::Duration;

    pub(super) fn fixture() -> (tempfile::TempDir, Arc<Audio>) {
        let dir = tempfile::tempdir().unwrap();
        let recording = crate::test_support::wav_file(8100, 4800);
        crate::portable_set::fixture_frames(dir.path(), recording.path(), 4410);
        let hit = PreparedStems::cached_for(
            &mut std::fs::File::open(recording.path()).unwrap(),
            dir.path(),
            &StemProfile::LOSSLESS,
            || false,
        )
        .unwrap();
        let mut audio = Audio::load(hit, || false).unwrap();
        // Stationary, intentionally different from the dry deck. Exact binary
        // amplitudes expose unintentional summing and discontinuous switches.
        audio.pcm = Samples::Legacy(vec![
            [4096, -2048, 8192, -4096, 12288, -6144, 16384, -8192];
            4410
        ]);
        (dir, Arc::new(audio))
    }

    #[test]
    fn neutral_and_monitor_only_are_bit_exact_and_cue_stays_off_master() {
        let (_dir, audio) = fixture();
        let frames = audio.frames();
        let dry = [0.3125, -0.625];
        let ctl = RenderControl::new(
            RATE,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: RATE,
                output_rate: RATE,
                frames,
            },
        );
        assert!(ctl.stems.audio.set(audio).is_ok());
        let renderer = DeckRenderer::new(
            PcmSource::new(2, RATE, dry.repeat(frames)),
            ctl.clone(),
            4,
            RATE,
        );
        let fader = DeckMixControl::new();
        let mut send = CueSend::new(renderer, fader.clone()).with_render(ctl.clone());
        let mut mix = Mix {
            enabled: true,
            ..Default::default()
        };
        ctl.stems.set(mix);
        let heap = crate::looping::measured_heap(|| {
            let mut last = [0f32; 2];
            for i in 0..1800 {
                match i {
                    300 => {
                        mix.cue = 1;
                        ctl.stems.set(mix);
                    }
                    550 => {
                        mix.cue = 4;
                        ctl.stems.set(mix);
                    }
                    600 => {
                        mix.cue = 3;
                        ctl.stems.set(mix);
                    }
                    900 => fader.set_gain(0.),
                    1200 => {
                        mix.cue = 0;
                        ctl.stems.set(mix);
                    }
                    _ => {}
                }
                let [l, r, cl, cr]: [f32; 4] = std::array::from_fn(|_| send.next().unwrap());
                if i < 900 {
                    assert_eq!([l.to_bits(), r.to_bits()], dry.map(f32::to_bits));
                } else {
                    assert_eq!([l, r], [0.; 2]);
                }
                assert!((cl - last[0]).abs() < 0.005 && (cr - last[1]).abs() < 0.005);
                if (465..550).contains(&i) {
                    assert_eq!([cl, cr], [0.125, -0.0625]);
                }
                if (800..1200).contains(&i) {
                    assert_eq!([cl, cr], [0.375, -0.1875]);
                }
                if i > 1400 {
                    assert_eq!([cl, cr], [0.; 2]);
                }
                last = [cl, cr];
            }
        });
        assert_eq!(
            (heap.allocations, heap.reallocations, heap.deallocations),
            (0, 0, 0)
        );
    }

    #[test]
    fn release_keeps_headphone_gain_for_the_whole_tail_on_each_master_pair() {
        use crate::output_routing::{MonitorSettings, PairRouter};
        for pair in [0, 2] {
            for gain in [0., 0.25] {
                let (_dir, audio) = fixture();
                let frames = audio.frames();
                let ctl = RenderControl::new(
                    RATE,
                    true,
                    None,
                    SeekFrame {
                        time: Duration::ZERO,
                        frame: 0,
                    },
                    RenderFormat {
                        source_rate: RATE,
                        output_rate: RATE,
                        frames,
                    },
                );
                assert!(ctl.stems.audio.set(audio).is_ok());
                let mut mix = Mix {
                    enabled: true,
                    cue: 1,
                    ..Default::default()
                };
                ctl.stems.set(mix);
                let renderer = DeckRenderer::new(
                    PcmSource::new(2, RATE, [0.25, -0.5].repeat(frames)),
                    ctl.clone(),
                    6,
                    RATE,
                );
                let send = CueSend::new(renderer, DeckMixControl::new()).with_render(ctl.clone());
                let (mut output, route) = PairRouter::new(send);
                output.attach_test_stem_route();
                route.set_pair(pair).unwrap();
                route.set_monitor(MonitorSettings {
                    gain,
                    ..Default::default()
                });
                route.set_cue_enabled(true).unwrap();
                for _ in 0..500 * 6 {
                    output.next().unwrap();
                }
                mix.cue = 0;
                ctl.stems.set(mix);
                route.set_cue_enabled(false).unwrap();
                let mut last = 0.125 * gain;
                for i in 0..160 {
                    let f: [f32; 6] = std::array::from_fn(|_| output.next().unwrap());
                    assert!(f[2] <= last && f[2] >= 0.);
                    if i == 0 && gain > 0. {
                        assert!(f[2] > 0.03);
                    }
                    assert_eq!(f[3], -f[2] * 0.5);
                    let index = pair as usize * 2;
                    assert_eq!(f[index..index + 2], [0.25, -0.5]);
                    last = f[2];
                }
                assert_eq!(last, 0.);
            }
        }
    }

    #[test]
    fn missing_history_for_muted_pfl_cannot_unmute_the_master() {
        use drdjpro_ui_spike::prepared_stems::PAGE_FRAMES;
        let (_dir, mut audio) = fixture();
        let data = Arc::get_mut(&mut audio).unwrap();
        data.frames = 4 * PAGE_FRAMES;
        data.pcm = Samples::Window(window::Window::single_resident_page(
            3,
            [0.25, 0., 0.125, -0.125, 0., 0., 0., 0.],
        ));
        let ctl = Control::default();
        assert!(ctl.audio.set(audio).is_ok());
        let mut mix = Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        };
        mix.strips[0].effect = 1;
        mix.strips[0].wet = 15;
        mix.strips[0].mute = true;
        ctl.set(mix);
        let mut reader = Reader::for_control(RATE, &ctl);
        reader.begin(&ctl, (3 * PAGE_FRAMES) as f64, true);
        assert_eq!(reader.blend, 1.);
        assert_eq!(reader.frame, [0.125, -0.125]);
        assert_eq!(ctl.monitor_frame(), Some((0, [0.; 2])));
    }

    #[test]
    fn bypass_discards_old_delay_before_dry_solo() {
        let (_dir, mut audio) = fixture();
        let data = Arc::get_mut(&mut audio).unwrap();
        data.frames = 10000;
        let mut pcm = vec![[0; 8]; data.frames];
        pcm[180][0] = 16384;
        data.pcm = Samples::Legacy(pcm);
        let c = Control::default();
        assert!(c.audio.set(audio).is_ok());
        let mut mix = Mix {
            enabled: true,
            ..Default::default()
        };
        mix.strips[0].effect = 1;
        mix.strips[0].wet = 15;
        c.set(mix);
        let mut reader = Reader::for_control(RATE, &c);
        reader.begin(&c, 9000., true);
        assert_eq!(reader.frame, [0.25, 0.]);
        mix = mix.quick(QuickMix::Original);
        c.set(mix);
        for _ in 0..300 {
            reader.begin(&c, 9000., true);
        }
        mix.strips[0].effect = 0;
        c.set(mix);
        reader.begin(&c, 9000., true);
        c.set(mix.quick(QuickMix::Acapella));
        reader.begin(&c, 9000., true);
        assert_eq!(reader.frame, [0.; 2]);
    }

    #[test]
    fn rendered_cue_survives_late_request_and_has_real_delay_history() {
        let (_dir, mut audio) = fixture();
        let data = Arc::get_mut(&mut audio).unwrap();
        data.frames = 20000;
        data.pcm = Samples::Legacy(vec![[4096, 0, 8192, 0, 0, 0, 0, 0]; data.frames]);
        let control = Control::default();
        assert!(control.audio.set(audio).is_ok());
        let mut mix = Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        };
        mix.strips[0].effect = 1;
        mix.strips[0].wet = 15;
        mix.strips[0].gain = 50;
        mix.strips[0].solo = true;
        control.set(mix);
        let mut reader = Reader::for_control(RATE, &control);
        reader.begin(&control, 9000., true);
        assert_eq!(reader.frame, [0.09375, 0.]);
        mix.cue = 2;
        control.set(mix);
        assert_eq!(control.monitor_frame(), Some((1, [0.1875, 0.])));
        reader.begin(&control, 9000., true);
        assert_eq!(control.monitor_frame(), Some((2, [0.25, 0.])));
        mix.cue = 0;
        control.set(mix);
        reader.begin(&control, 9000., true);
        assert_eq!(control.monitor_frame(), None);
    }

    #[test]
    fn held_cue_follows_both_heads_of_a_scheduled_section_jump() {
        let (_dir, mut audio) = fixture();
        let data = Arc::get_mut(&mut audio).unwrap();
        if let Samples::Legacy(pcm) = &mut data.pcm {
            for frame in &mut pcm[2000..] {
                frame[0] = -4096;
            }
        }
        let frames = audio.frames();
        let ctl = RenderControl::new(
            RATE,
            true,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: RATE,
                output_rate: RATE,
                frames,
            },
        );
        assert!(ctl.stems.audio.set(audio).is_ok());
        ctl.stems.set(Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        });
        let mut render = DeckRenderer::new(
            PcmSource::new(2, RATE, vec![0.; 2 * frames]),
            ctl.clone(),
            2,
            RATE,
        );
        let ticket = ctl.schedule_section_jump(600, 2500);
        let fade = crate::deck_render::section_jump_fade_frames(RATE) as usize;
        for i in 0..600 + fade {
            assert_eq!(render.next(), Some(0.));
            assert_eq!(render.next(), Some(0.));
            let expected = 0.125 - 0.25 * i.saturating_sub(600) as f32 / (fade - 1) as f32;
            assert!((ctl.stems.cue_frame()[0] - expected).abs() < 1e-6);
        }
        assert_eq!(
            ctl.section_jump_status(ticket),
            crate::playback::SectionJumpStatus::Executed
        );
    }

    #[test]
    fn solo_groups_restore_mutes_and_section_changes_ramp_to_original() {
        let (_dir, audio) = fixture();
        let c = Control::default();
        assert!(c.audio.set(audio).is_ok());
        let mut reader = Reader::new(RATE);
        let mut mix = Mix {
            enabled: true,
            ..Default::default()
        };
        mix.strips[0].mute = true;
        mix.strips[3].mute = true;
        let mut previous = 0.25f32;
        let count = crate::looping::counted_allocations(|| {
            let mut settle = |expected: f32| {
                for _ in 0..250 {
                    reader.begin(&c, 100., true);
                    let value = 0.25 + reader.blend * (reader.frame[0] - 0.25);
                    assert!((value - previous).abs() < 0.02);
                    previous = value;
                }
                assert!(
                    (previous - expected).abs() < 1e-6,
                    "{previous} vs {expected}"
                );
            };
            c.set(mix);
            settle(0.625);
            c.set(c.mix().quick(QuickMix::Acapella));
            settle(0.125);
            c.set(c.mix().quick(QuickMix::Instrumental));
            settle(1.);
            c.set(c.mix().quick(QuickMix::Instrumental));
            settle(0.625);
            assert!(c.mix().strips[0].mute && c.mix().strips[3].mute);
            assert!(c.apply_section_mutes(1 | (1 << 12)));
            settle(0.25);
            let mut fx = c.mix();
            fx.strips[0].gain = 50;
            fx.strips[1].effect = 1;
            c.set(fx);
            settle(1.);
            c.set(c.mix().quick(QuickMix::Original));
            settle(0.25);
        });
        assert_eq!(count, 0);
        assert_eq!(reader.blend, 0.);
        assert_eq!(limited([1.5, -0.75]), [1., -0.5]);
        assert!(!c.active() && !c.cued());
    }
}
