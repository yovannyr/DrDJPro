//! Stereo timecode correction on the decoder worker. All state belongs to one input.

use crate::Observation;

/// Per-input calibration applied before decoding. The default passes PCM through unchanged.
#[derive(Clone, Copy, Debug, Default)]
pub struct Calibration {
    /// Estimate level, channel balance and quadrature error from a rotating signal.
    pub automatic: bool,
    /// Manual gain or trim on top of automatic calibration, limited to ±24 dB.
    pub gain_db: f32,
    /// Right-channel quadrature error to remove, limited to ±45 degrees.
    pub phase_deg: f32,
}

#[derive(Default)]
struct Window {
    frames: u32,
    sum: [f64; 2],
    power: [f64; 2],
    peak: [f64; 2],
    product: f64,
    rotation: f64,
    movement: f64,
    previous: [f64; 2],
    clipped: u32,
}

impl Window {
    fn push(&mut self, left: f64, right: f64, clipped: bool) {
        self.frames += 1;
        self.clipped += u32::from(clipped);
        for (i, value) in [left, right].into_iter().enumerate() {
            self.sum[i] += value;
            self.power[i] += value * value;
            self.peak[i] = self.peak[i].max(value.abs());
        }
        self.product += left * right;
        // A rotating quadrature pair sweeps consistently signed areas in either direction.
        let area = self.previous[0] * right - self.previous[1] * left;
        self.rotation += area;
        self.movement += area.abs();
        self.previous = [left, right];
    }

    fn measure(&self) -> (f64, f64, f64) {
        let n = f64::from(self.frames);
        let rms = |i: usize| {
            (self.power[i] / n - (self.sum[i] / n).powi(2))
                .max(0.0)
                .sqrt()
        };
        let left = rms(0);
        let right = rms(1);
        let covariance = self.product / n - self.sum[0] * self.sum[1] / (n * n);
        let correlation = (covariance / (left * right).max(1.0)).clamp(-1.0, 1.0);
        let coherence = self.rotation.abs() / self.movement.max(1.0);
        let balance = left.min(right) / left.max(right).max(1.0);
        let level = (left.min(right) / 128.0).min(1.0);
        let headroom = (1.0 - 8.0 * f64::from(self.clipped) / n).max(0.0);
        let quality = 100.0
            * level
            * coherence
            * headroom
            * (balance * (1.0 - correlation * correlation)).sqrt();
        (
            quality,
            (left / right.max(1.0)).clamp(0.5, 2.0),
            correlation.asin(),
        )
    }
}

// For R = sin(angle + error) and L = cos(angle), recover sin(angle) by
// subtracting L * sin(error) from the balanced right channel before rescaling.
fn matrix(gain: f64, balance: f64, phase: f64) -> [f64; 3] {
    [gain, gain * balance / phase.cos(), -gain * phase.tan()]
}

pub(crate) struct Processor {
    rate: u32,
    calibration: Calibration,
    trim: f64,
    phase: f64,
    coefficients: [f64; 3],
    target: [f64; 3],
    window: Window,
    acquired: bool,
    previous: Option<Observation>,
    quality: f64,
    accuracy: f64,
}

impl Processor {
    pub(crate) fn new(rate: u32, calibration: Calibration) -> Self {
        let finite = |value: f32, limit: f32| {
            if value.is_finite() {
                f64::from(value.clamp(-limit, limit))
            } else {
                0.0
            }
        };
        let trim = 10.0_f64.powf(finite(calibration.gain_db, 24.0) / 20.0);
        let phase = finite(calibration.phase_deg, 45.0).to_radians();
        let coefficients = matrix(trim, 1.0, phase);
        Self {
            rate: rate.max(1),
            calibration,
            trim,
            phase,
            coefficients,
            target: coefficients,
            window: Window::default(),
            acquired: false,
            previous: None,
            quality: 0.0,
            accuracy: 0.0,
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new(self.rate, self.calibration);
    }

    pub(crate) fn process(&mut self, pcm: &mut [i16]) {
        let bypass = !self.calibration.automatic && self.trim == 1.0 && self.phase == 0.0;
        let slew = (200.0 / f64::from(self.rate)).min(1.0);
        for pair in pcm.as_chunks_mut::<2>().0 {
            let left = f64::from(pair[0]);
            let right = f64::from(pair[1]);
            if !bypass {
                for (value, target) in self.coefficients.iter_mut().zip(self.target) {
                    *value += slew * (target - *value);
                }
                let [a, b, c] = self.coefficients;
                pair[0] = (left * a).round() as i16;
                pair[1] = (right * b + left * c).round() as i16;
            }
            let clipped = left.abs().max(right.abs()) >= 32767.0
                || pair[0].unsigned_abs().max(pair[1].unsigned_abs()) >= 32767;
            self.window.push(left, right, clipped);
            if self.window.frames >= self.rate / 25 {
                self.update();
            }
        }
    }

    // One measurement per 40 ms of input, independent of capture block boundaries.
    fn update(&mut self) {
        let window = std::mem::take(&mut self.window);
        let (quality, balance, phase) = window.measure();
        self.quality = quality;
        if !self.calibration.automatic {
            return;
        }
        // Avoid amplifying noise, silence or a reversal while acquiring.
        let usable = quality >= 15.0 && window.rotation.abs() >= 0.7 * window.movement;
        if !usable && window.clipped == 0 {
            if quality < 1.0 {
                self.target = matrix(self.trim, 1.0, self.phase);
                self.acquired = false;
            }
            return;
        }

        let limit = 60_f64.to_radians();
        let phase = (phase + self.phase).clamp(-limit, limit);
        let [_, b, c] = matrix(1.0, balance, phase);
        let peak = window.peak[0].max(b * window.peak[1] + c.abs() * window.peak[0]);
        let ceiling = 32767.0 / peak.max(1.0);
        let desired = (0.65 * ceiling * self.trim).min(0.90 * ceiling);
        let gain = if usable {
            desired
        } else {
            desired.min(self.target[0])
        };
        let next = matrix(gain.clamp(0.0631, 15.8489), balance, phase);
        // Acquire quickly, then follow drift over two seconds. Coefficients
        // move continuously with a separate 5 ms ramp in process().
        let fast = window.clipped > 0 || !self.acquired || self.target[0] > 0.90 * ceiling;
        let tau = if fast { 0.05 } else { 2.0 };
        let weight = if fast && !self.acquired {
            1.0
        } else {
            1.0 - (-0.04_f64 / tau).exp()
        };
        for (value, goal) in self.target.iter_mut().zip(next) {
            *value += weight * (goal - *value);
        }
        self.acquired = usable && window.clipped == 0;
    }

    /// Estimate tracking confidence from signed motion between fresh absolute stamps.
    /// This measures consistency with the reported velocity, not absolute positioning error.
    pub(crate) fn observe(&mut self, sample: Option<Observation>, frames: usize) {
        if frames == 0 {
            return;
        }
        let dt = frames as f64 / f64::from(self.rate);
        let fresh = sample.filter(|s| (0.0..=crate::MAX_STAMP_AGE).contains(&s.stamp_age_seconds));
        let target = match (self.previous, fresh) {
            (Some(p), Some(s)) => {
                let expected = (s.speed + p.speed) * 0.5 * dt;
                let gap = s.position_seconds - p.position_seconds;
                let error = ((gap - expected).abs() - 0.001).max(0.0);
                let confidence = (1.0 - error / dt.max(0.002)).max(0.0);
                let agreement = if gap * expected < 0.0 { 0.25 } else { 1.0 };
                self.quality * confidence * agreement
            }
            _ => 0.0,
        };
        self.previous = fresh;
        let tau = if target > self.accuracy { 0.12 } else { 0.04 };
        self.accuracy += (target - self.accuracy) * (1.0 - (-dt / tau).exp());
    }

    /// Input quality and tracking confidence in percent, current gain in dB, tracking lock.
    pub(crate) fn stats(&self) -> (f32, f32, f32, bool) {
        let calibrated = (!self.calibration.automatic || self.acquired)
            && self.previous.is_some()
            && self.quality >= 50.0
            && self.accuracy >= 50.0;
        (
            self.quality as f32,
            self.accuracy as f32,
            (20.0 * self.coefficients[0].log10()) as f32,
            calibrated,
        )
    }
}
