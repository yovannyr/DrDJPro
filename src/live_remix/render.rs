use super::{Material, Slice, Take};
use crate::render_bus::RenderClock;
use crossbeam::queue::ArrayQueue;
use rodio::Source;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};

pub struct Position {
    pub first: AtomicU64,
    pub cursor: AtomicU64,
    pub slice: AtomicU32,
    pub done: AtomicBool,
    progress: AtomicU32,
    trigger: Option<Slice>,
    rate: u32,
    changes: OnceLock<Box<Changes>>,
}

// Allocated on the UI thread only when a live trigger actually receives an edit.
struct Changes {
    pending: ArrayQueue<Parameters>,
    rendered: ArrayQueue<(u64, Slice)>,
    reserved: AtomicUsize,
}

impl Position {
    fn new(trigger: Option<Slice>, rate: u32) -> Arc<Self> {
        Arc::new(Self {
            first: u64::MAX.into(),
            cursor: 0.into(),
            slice: 0.into(),
            done: false.into(),
            progress: 0.into(),
            trigger,
            rate,
            changes: OnceLock::new(),
        })
    }

    /// Progress of the full program, returning to zero for each repeat.
    pub fn progress(&self) -> f32 {
        f32::from_bits(self.progress.load(Ordering::Relaxed))
    }

    /// Submit gain and effect changes without moving the trigger's playhead.
    pub fn update_slice(&self, slice: Slice) -> Result<(), String> {
        let Some(mut live) = self
            .trigger
            .filter(|s| s.id == slice.id && s.start == slice.start && s.end == slice.end)
        else {
            return Err("This slice is not playing as a live trigger.".into());
        };
        if self.done.load(Ordering::Acquire) {
            return Err("This slice is not playing as a live trigger.".into());
        }
        live.fx = slice.fx;
        live.gain = slice.gain;
        let changes = self.changes.get_or_init(|| {
            Box::new(Changes {
                pending: ArrayQueue::new(8),
                rendered: ArrayQueue::new(128),
                reserved: AtomicUsize::new(0),
            })
        });
        // Every submitted change already owns its receipt slot before rendering.
        if changes.reserved.fetch_add(1, Ordering::AcqRel) >= changes.rendered.capacity()
            || changes
                .pending
                .push(Parameters::new(live, self.rate))
                .is_err()
        {
            changes.reserved.fetch_sub(1, Ordering::AcqRel);
            return Err("Live slice edit limit reached. Trigger the slice again.".into());
        }
        Ok(())
    }

    /// Drain only acknowledged edits, in absolute output-frame order.
    pub fn edits(&self) -> Vec<(u64, Slice)> {
        let mut edits = Vec::new();
        if let Some(changes) = self.changes.get() {
            while let Some(event) = changes.rendered.pop() {
                edits.push(event);
                changes.reserved.fetch_sub(1, Ordering::AcqRel);
            }
        }
        edits
    }
}
struct Part {
    begin: u64,
    end: u64,
    origin: u64,
    period: u64,
    params: Parameters,
}
struct Parameters {
    slice: Slice,
    pitch_step: f64,
    alpha: f32,
}
impl Parameters {
    fn new(slice: Slice, rate: u32) -> Self {
        let cutoff = 16_000. * (0.01_f32).powf(f32::from(slice.fx.filter) / 100.);
        Self {
            slice,
            pitch_step: 2f64.powf(f64::from(slice.fx.pitch) / 12.) - 1.,
            alpha: 1. - (-std::f32::consts::TAU * cutoff / (rate as f32)).exp(),
        }
    }
}
fn scale(frames: u64, from: u32, to: u32) -> u64 {
    ((u128::from(frames) * u128::from(to) + u128::from(from / 2)) / u128::from(from)) as u64
}
pub enum Program<'a> {
    Sequence(&'a [Slice]),
    Loop(&'a [Slice]),
    Trigger(Slice),
    Take(&'a Take),
}
pub struct Voice {
    material: Material,
    parts: Vec<Part>,
    next: usize,
    frame: u64,
    end: u64,
    repeat: bool,
    channel: u16,
    channels: u16,
    rate: u32,
    clock: Arc<RenderClock>,
    position: Arc<Position>,
    stereo: [f32; 2],
    filter: [f32; 2],
    ratio: f64,
    grain: f64,
}
impl Voice {
    pub fn new(
        material: Material,
        program: Program<'_>,
        channels: u16,
        rate: u32,
        clock: Arc<RenderClock>,
    ) -> Result<(Self, Arc<Position>), String> {
        let mut parts = Vec::new();
        let source_rate = material.identity.rate;
        let trigger = match &program {
            Program::Trigger(slice) => Some(*slice),
            _ => None,
        };
        let repeat = matches!(&program, Program::Loop(_)) || trigger.is_some_and(|s| s.looped);
        let mut append = |begin: u64, end: u64, origin: u64, period: u64, slice: Slice| {
            if end > begin {
                parts.push(Part {
                    begin,
                    end,
                    origin,
                    period,
                    params: Parameters::new(slice, rate),
                });
            }
        };
        let end = match program {
            Program::Sequence(slices) | Program::Loop(slices) => {
                let mut source_frames = 0u64;
                let mut begin = 0;
                for &s in slices {
                    source_frames = source_frames
                        .checked_add((s.end - s.start) as u64)
                        .ok_or("Remix timeline overflow")?;
                    let end = scale(source_frames, source_rate, rate);
                    append(begin, end, begin, end - begin, s);
                    begin = end;
                }
                begin
            }
            Program::Trigger(slice) => {
                let end = scale((slice.end - slice.start) as u64, source_rate, rate);
                append(0, end, 0, end, slice);
                end
            }
            Program::Take(t) => {
                let mut origin = 0;
                for (i, trigger) in t.triggers.iter().enumerate() {
                    let begin = scale(trigger.frame, t.rate, rate);
                    if !trigger.update {
                        origin = begin;
                    }
                    let cut = scale(
                        t.triggers.get(i + 1).map_or(t.end, |v| v.frame),
                        t.rate,
                        rate,
                    );
                    let slice = trigger.slice;
                    let period = scale((slice.end - slice.start) as u64, source_rate, rate);
                    if period > 0 {
                        let end = if slice.looped {
                            cut
                        } else {
                            cut.min(origin + period)
                        };
                        append(begin, end, origin, period, slice);
                    }
                }
                scale(t.end, t.rate, rate)
            }
        };
        if parts.is_empty() || end == 0 {
            return Err("No playable remix slices.".into());
        }
        let position = Position::new(trigger, rate);
        Ok((
            Self {
                material,
                parts,
                frame: 0,
                end,
                repeat,
                next: 0,
                channel: 0,
                channels,
                rate,
                clock,
                position: position.clone(),
                stereo: [0.; 2],
                filter: [0.; 2],
                ratio: f64::from(source_rate) / f64::from(rate),
                grain: (f64::from(source_rate) * 0.024).max(8.),
            },
            position,
        ))
    }
    fn at(&self, s: Slice, t: f64) -> [f32; 2] {
        let len = (s.end - s.start) as f64;
        if t < 0. || t >= len {
            return [0.; 2];
        }
        let pos = if s.fx.reverse {
            (len - 1. - t).max(0.)
        } else {
            t
        };
        let a = s.start + pos.floor() as usize;
        let b = (a + 1).min(s.end - 1);
        let frac = pos.fract() as f32;
        let n = usize::from(self.material.identity.channels);
        std::array::from_fn(|ch| {
            let c = ch.min(n - 1);
            let x = self.material.pcm[a * n + c];
            x + (self.material.pcm[b * n + c] - x) * frac
        })
    }
    fn pitched(&self, p: &Parameters, t: f64) -> [f32; 2] {
        if t < 0. {
            return [0.; 2];
        }
        if p.slice.fx.pitch == 0 {
            return self.at(p.slice, t);
        }
        let grain = self.grain.min((p.slice.end - p.slice.start) as f64);
        let phase = (t / grain).fract();
        let weight = 1. - (2. * phase - 1.).abs();
        let second = (phase + 0.5).fract();
        let len = (p.slice.end - p.slice.start) as f64;
        let read = |window: f64| {
            self.at(
                p.slice,
                (t + (window - 0.5) * grain * p.pitch_step).rem_euclid(len),
            )
        };
        let a = read(phase);
        let b = read(second);
        std::array::from_fn(|i| a[i] * weight as f32 + b[i] * (1. - weight as f32))
    }
    fn render(&mut self) {
        if self.frame == 0 && self.position.first.load(Ordering::Relaxed) == u64::MAX {
            self.position.first.store(
                self.clock.completed.load(Ordering::Acquire),
                Ordering::Release,
            );
        }
        if self.frame.is_multiple_of(128) {
            let progress = self.frame as f32 / self.end as f32;
            self.position
                .progress
                .store(progress.to_bits(), Ordering::Relaxed);
        }
        // Consume at most one prepared edit at a frame boundary, before any channel is read.
        if let Some(changes) = self.position.changes.get() {
            if let Some(params) = changes.pending.pop() {
                let at = self.clock.completed.load(Ordering::Acquire);
                let _ = changes.rendered.push((at, params.slice));
                self.parts[0].params = params;
            }
        }
        if self.next < self.parts.len() && self.frame >= self.parts[self.next].end {
            self.next += 1;
        }
        self.stereo = [0.; 2];
        if let Some(part) = self.parts.get(self.next).filter(|p| self.frame >= p.begin) {
            // Automation parts retain the trigger's source offset and filter history.
            let offset = (self.frame - part.origin) % part.period;
            let t = offset as f64 * self.ratio;
            let p = &part.params;
            let wet = if p.slice.fx.bypass {
                0.
            } else {
                f32::from(p.slice.fx.wet) / 100.
            };
            if offset == 0 || p.slice.fx.filter == 0 || wet == 0. {
                self.filter = [0.; 2];
            }
            let mut mixed = if wet > 0. {
                self.pitched(p, t)
            } else {
                [0.; 2]
            };
            let sr = f64::from(self.material.identity.rate);
            if wet > 0. && p.slice.fx.delay > 0 {
                let echo = self.pitched(p, t - 0.22 * sr);
                for ch in 0..2 {
                    mixed[ch] += echo[ch] * 0.55 * f32::from(p.slice.fx.delay) / 100.;
                }
            }
            if wet > 0. && p.slice.fx.reverb > 0 {
                for (delay, gain) in [(0.017, 0.22), (0.031, 0.16), (0.053, 0.12), (0.079, 0.08)] {
                    let echo = self.pitched(p, t - delay * sr);
                    #[allow(clippy::needless_range_loop)]
                    for ch in 0..2 {
                        mixed[ch] += echo[ch] * gain * f32::from(p.slice.fx.reverb) / 100.;
                    }
                }
            }
            let processed = if wet > 0. && p.slice.fx.filter > 0 {
                #[allow(clippy::needless_range_loop)]
                for ch in 0..2 {
                    self.filter[ch] += p.alpha * (mixed[ch] - self.filter[ch]);
                }
                self.filter
            } else {
                mixed
            };
            let dry = if wet < 1. {
                let mut forward = p.slice;
                forward.fx.reverse = false;
                self.at(forward, t)
            } else {
                [0.; 2]
            };
            let gain = f32::from(p.slice.gain) / 100.;
            self.stereo =
                std::array::from_fn(|ch| gain * (dry[ch] * (1. - wet) + processed[ch] * wet));
            if self.frame == part.begin || offset == 0 || self.frame.is_multiple_of(128) {
                self.position.slice.store(p.slice.id, Ordering::Relaxed);
                let rel = (t as usize).min(p.slice.end - p.slice.start - 1);
                self.position.cursor.store(
                    (if p.slice.fx.reverse && wet > 0. {
                        p.slice.end - 1 - rel
                    } else {
                        p.slice.start + rel
                    }) as u64,
                    Ordering::Relaxed,
                );
            }
        } else {
            self.position.slice.store(0, Ordering::Relaxed);
        }
    }
}
impl Iterator for Voice {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.frame >= self.end {
            return None;
        }
        if self.channel == 0 {
            self.render();
        }
        let sample = if self.channels == 1 {
            (self.stereo[0] + self.stereo[1]) * 0.5
        } else {
            self.stereo
                .get(self.channel as usize)
                .copied()
                .unwrap_or(0.)
        };
        self.channel += 1;
        if self.channel == self.channels {
            self.frame += 1;
            self.channel = 0;
            if self.frame == self.end {
                if self.repeat {
                    self.frame = 0;
                    self.next = 0;
                } else {
                    self.position
                        .progress
                        .store(1f32.to_bits(), Ordering::Relaxed);
                    self.position.done.store(true, Ordering::Release);
                }
            }
        }
        Some(sample)
    }
}
impl Source for Voice {
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn total_duration(&self) -> Option<Duration> {
        (!self.repeat).then(|| Duration::from_secs_f64(self.end as f64 / f64::from(self.rate)))
    }
}

pub(crate) struct Layer<S, R>(pub S, pub R);
impl<S: Source, R: Source> Iterator for Layer<S, R> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.0
            .next()
            .map(|sample| sample + self.1.next().unwrap_or(0.))
    }
}
impl<S: Source, R: Source> Source for Layer<S, R> {
    fn channels(&self) -> u16 {
        self.0.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.0.sample_rate()
    }
    fn current_span_len(&self) -> Option<usize> {
        self.0.current_span_len()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.0.total_duration()
    }
}
