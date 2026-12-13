//! Relative playback from a measured stereo carrier. This path decodes no
//! record addresses. The operator supplies steady forward motion at zero pitch.

use std::f64::consts::TAU;

use crate::{Observation, MAX_BLOCK_FRAMES};

const CAL_SECONDS: f64 = 0.75;
const MIN_AMPLITUDE: f64 = 192.0;

#[derive(Default)]
struct Window {
    frames: u32,
    phase: f64,
    abs_phase: f64,
    step_power: f64,
    l2: f64,
    r2: f64,
    lr: f64,
    clipped: u32,
}

impl Window {
    fn push(&mut self, l: f64, r: f64, prev: [f64; 2]) {
        if l.abs().max(r.abs()) >= 32767.0 {
            self.clipped += 1;
        }
        // Argument of the current stereo vector times the conjugate of
        // the previous one. Amplitude modulation cancels in atan2.
        let dot = prev[0] * l + prev[1] * r;
        let cross = prev[0] * r - prev[1] * l;
        let advance = cross.atan2(dot);
        self.phase += advance;
        self.abs_phase += advance.abs();
        self.step_power += advance * advance;
        self.l2 += l * l;
        self.r2 += r * r;
        self.lr += l * r;
        self.frames += 1;
    }

    fn frequency(&self, rate: f64, learning: bool) -> Option<f64> {
        let n = f64::from(self.frames);
        let cycles = self.phase / TAU;
        if self.frames < 8
            || f64::from(self.clipped) > n * 0.02
            || self.step_power <= 0.0
            || cycles.abs() >= 0.47 * n
            || self.phase.abs() < 0.85 * self.abs_phase
        {
            return None;
        }
        // Near one for uniform rotation. Reject uncorrelated noise, phase
        // jumps and mono zero crossings even if their net phase is nonzero.
        let coherence = self.phase * self.phase / (self.step_power * n);
        let minimum = if learning { 0.80 } else { 0.55 };
        if coherence < minimum {
            return None;
        }
        if cycles.abs() >= 1.0 {
            // A quadrature pair has energy in both legs and little correlation.
            let balance = self.l2.min(self.r2) / self.l2.max(self.r2).max(1.0);
            let correlation = self.lr.abs() / (self.l2 * self.r2).sqrt().max(1.0);
            if balance < 0.15 || correlation > 0.55 {
                return None;
            }
        } else if learning || coherence < 0.70 {
            // A short arc during a slow scratch can be highly correlated.
            // Only permit it after learning from full rotations.
            return None;
        }
        Some(cycles * rate / n)
    }
}

/// Worker-owned, constant-space measurement over consecutive 4 ms windows.
/// Signed frequency retains both carrier rate and the learned forward direction.
pub(super) struct Relative {
    rate: f64,
    window_frames: u32,
    window: Window,
    previous: Option<[f64; 2]>,
    learning_frames: u32,
    learning_phase: f64,
    reference: Option<f64>,
    position: f64,
    speed: Option<f64>,
}

impl Relative {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate: f64::from(rate.max(1)),
            window_frames: (rate / 250).max(1),
            window: Window::default(),
            previous: None,
            learning_frames: 0,
            learning_phase: 0.0,
            reference: None,
            position: 0.0,
            speed: None,
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.reference.is_some()
    }

    /// A discontinuity must never teach a new nominal pitch or direction.
    pub(super) fn reset(&mut self) {
        self.previous = None;
        self.window = Window::default();
        self.learning_frames = 0;
        self.learning_phase = 0.0;
        self.speed = None;
    }

    fn finish_window(&mut self) {
        let window = std::mem::take(&mut self.window);
        let Some(hz) = window.frequency(self.rate, !self.ready()) else {
            self.reset();
            return;
        };
        let Some(reference) = self.reference else {
            // Require successive windows to agree on signed rate, using
            // accumulated phase so fractional cycles do not bias the mean.
            if self.learning_frames != 0 {
                let average =
                    self.learning_phase * self.rate / (TAU * f64::from(self.learning_frames));
                if (hz / average - 1.0).abs() > 0.05 {
                    self.learning_frames = 0;
                    self.learning_phase = 0.0;
                }
            }
            self.learning_frames += window.frames;
            self.learning_phase += window.phase;
            let elapsed = f64::from(self.learning_frames) / self.rate;
            if elapsed >= CAL_SECONDS {
                self.reference = Some(self.learning_phase / (TAU * elapsed));
            }
            return;
        };
        let speed = hz / reference;
        if !(0.01..=8.0).contains(&speed.abs()) {
            self.reset();
            return;
        }
        self.speed = Some(speed);
        self.position += speed * f64::from(window.frames) / self.rate;
    }

    pub(super) fn submit(&mut self, pcm: &[i16]) -> Option<Observation> {
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() / 2 > MAX_BLOCK_FRAMES {
            self.reset();
            return None;
        }
        for pair in pcm.as_chunks::<2>().0 {
            let l = f64::from(pair[0]);
            let r = f64::from(pair[1]);
            if l * l + r * r < MIN_AMPLITUDE * MIN_AMPLITUDE {
                self.reset();
                continue;
            }
            if let Some(previous) = self.previous.replace([l, r]) {
                self.window.push(l, r, previous);
                if self.window.frames == self.window_frames {
                    self.finish_window();
                }
            }
        }
        // Extrapolate only the unfinished part of the current measurement.
        // Never feed that projection back into the integrated position.
        let speed = self.speed?;
        let age = f64::from(self.window.frames) / self.rate;
        Some(Observation {
            position_seconds: self.position + speed * age,
            speed,
            stamp_age_seconds: age,
        })
    }
}
