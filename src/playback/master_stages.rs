//! Additional stereo mastering stages. State belongs to the audio consumer.
use super::master_dynamics::Extras;

/// A bilinear one-pole high-pass on the M/S side channel. The complementary
/// low-pass is subtracted gradually, leaving the mid channel and latency intact.
struct MonoBass {
    state: f32,
    coefficient: f32,
    target: f32,
    mix: f32,
    enabled: bool,
    step: f32,
}

impl MonoBass {
    fn new(rate: u32) -> Self {
        Self {
            state: 0.,
            coefficient: 0.,
            target: 0.,
            mix: 0.,
            enabled: false,
            step: 1. / (rate as f32 * 0.005).max(1.),
        }
    }

    fn configure(&mut self, hz: f32, rate: u32) {
        self.enabled = hz > 0.;
        if self.enabled {
            let g = (std::f32::consts::PI * (hz / rate.max(1) as f32).min(0.45)).tan();
            self.target = g / (1. + g);
            if self.mix == 0. {
                self.coefficient = self.target;
            }
        }
    }

    fn process(&mut self, side: f32) -> f32 {
        self.mix = (self.mix + if self.enabled { self.step } else { -self.step }).clamp(0., 1.);
        if self.mix == 0. {
            self.state = 0.;
            return side;
        }
        self.coefficient += (self.target - self.coefficient) * self.step;
        let delta = (side - self.state) * self.coefficient;
        let low = self.state + delta;
        self.state = low + delta;
        if self.state.abs() < 1e-20 {
            self.state = 0.;
        }
        side - self.mix * low
    }
}

pub(super) struct Tone {
    mono_bass: MonoBass,
    coefficients: [[f64; 5]; 3],
    from: [[f64; 5]; 3],
    target: [[f64; 5]; 3],
    transition: u32,
    ramp: u32,
    z: [[[f64; 2]; 2]; 3],
    lp: [[f32; 2]; 2],
    cutoff: [f32; 2],
    attack: [f32; 3],
    release: [f32; 3],
    threshold: [f32; 3],
    slope: [f32; 3],
    gain: [f32; 3],
    target_gain: [f32; 3],
    peaks: [f32; 3],
    exciter: f32,
    target_exciter: f32,
    multiband: bool,
}
impl Tone {
    pub(super) fn new(rate: u32) -> Self {
        let identity = [[1., 0., 0., 0., 0.]; 3];
        let cutoff = [250_f32, 4000.]
            .map(|f| 1. - (-std::f32::consts::TAU * (f / (rate as f32)).min(0.45)).exp());
        Self {
            mono_bass: MonoBass::new(rate),
            coefficients: identity,
            from: identity,
            target: identity,
            transition: 0,
            ramp: (rate / 200).max(1),
            z: [[[0.; 2]; 2]; 3],
            lp: [[0.; 2]; 2],
            cutoff,
            attack: [1.; 3],
            release: [1.; 3],
            threshold: [1.; 3],
            slope: [0.; 3],
            gain: [1.; 3],
            target_gain: [1.; 3],
            peaks: [0.; 3],
            exciter: 0.,
            target_exciter: 0.,
            multiband: false,
        }
    }
    pub(super) fn configure(&mut self, s: &[f32; 32], extras: Extras, rate: u32) {
        self.mono_bass.configure(extras.mono_bass_hz, rate);
        let target = std::array::from_fn(|b| {
            crate::mixer_dsp::biquad(
                b,
                f64::from(s[13 + 2 * b].min(rate as f32 * 0.45)),
                f64::from(s[14 + 2 * b]),
                rate,
            )
        });
        if target != self.target {
            self.from = self.coefficients;
            self.target = target;
            self.transition = self.ramp;
        }
        self.target_exciter = s[19] / 100.;
        self.multiband = false;
        for b in 0..3 {
            let i = 20 + 4 * b;
            self.threshold[b] = 10_f32.powf(s[i] / 20.);
            let enabled = extras.bands[b] && s[i + 1] > 1.;
            self.slope[b] = if enabled { 1. / s[i + 1] - 1. } else { 0. };
            if !enabled {
                self.target_gain[b] = 1.;
                self.peaks[b] = 0.;
            }
            self.attack[b] = 1. - (-1000. / (s[i + 2] * rate as f32)).exp();
            self.release[b] = 1. - (-1000. / (s[i + 3] * rate as f32)).exp();
            self.multiband |= enabled;
        }
    }
    pub(super) fn side(&mut self, side: f32) -> f32 {
        self.mono_bass.process(side)
    }
    pub(super) fn eq(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        if self.transition > 0 {
            self.transition -= 1;
            let weight = 1. - f64::from(self.transition) / f64::from(self.ramp);
            for b in 0..3 {
                for j in 0..5 {
                    self.coefficients[b][j] =
                        self.from[b][j] + (self.target[b][j] - self.from[b][j]) * weight;
                }
            }
        }
        for (c, state) in self.coefficients.iter().zip(&mut self.z) {
            for (v, z) in x.iter_mut().zip(state) {
                let i = f64::from(*v);
                let y = c[0] * i + z[0];
                z[0] = c[1] * i - c[3] * y + z[1];
                z[1] = c[2] * i - c[4] * y;
                *v = y as f32;
            }
        }
        x
    }
    pub(super) fn bands(&mut self, x: [f32; 2], tick: bool) -> [f32; 2] {
        let mut bands = [[0.; 2]; 3];
        for ch in 0..2 {
            for i in 0..2 {
                self.lp[i][ch] += self.cutoff[i] * (x[ch] - self.lp[i][ch]);
            }
            bands[0][ch] = self.lp[0][ch];
            bands[1][ch] = self.lp[1][ch] - self.lp[0][ch];
            bands[2][ch] = x[ch] - self.lp[1][ch];
        }
        if !self.multiband && self.gain.iter().all(|g| *g >= 1.) {
            return x;
        }
        // Sum only gain differences. A disabled band returns to unity over
        // at most 5 ms without changing its stored threshold or ratio.
        let mut out = x;
        for (b, band) in bands.iter().enumerate() {
            if self.slope[b] == 0. {
                self.gain[b] = (self.gain[b] + 1. / self.ramp as f32).min(1.);
            } else {
                self.peaks[b] = self.peaks[b].max(band[0].abs()).max(band[1].abs());
                if tick {
                    self.target_gain[b] = if self.peaks[b] > self.threshold[b] {
                        (self.peaks[b] / self.threshold[b]).powf(self.slope[b])
                    } else {
                        1.
                    };
                    self.peaks[b] = 0.;
                }
                let coefficient = if self.target_gain[b] < self.gain[b] {
                    self.attack[b]
                } else {
                    self.release[b]
                };
                self.gain[b] += (self.target_gain[b] - self.gain[b]) * coefficient;
            }
            for ch in 0..2 {
                out[ch] += band[ch] * (self.gain[b] - 1.);
            }
        }
        out
    }
    pub(super) fn excite(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.exciter += (self.target_exciter - self.exciter) / self.ramp as f32;
        if self.exciter < 1e-6 {
            return x;
        }
        // Blend a bounded odd-harmonic saturation curve into the program bus.
        x.map(|v| v + self.exciter * ((2. * v) / (1. + (2. * v).abs()) - v))
    }
}

pub(super) struct Limiter {
    ring: Box<[[f32; 2]]>,
    write: usize,
    delay: usize,
    target: usize,
    previous: usize,
    ramp: u32,
    remaining: u32,
    hold: usize,
    gain: f32,
    threshold: f32,
    ceiling: f32,
    release: f32,
}
impl Limiter {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            ring: vec![[0.; 2]; (rate as usize).div_ceil(200) + 1].into_boxed_slice(),
            write: 0,
            delay: 0,
            target: 0,
            previous: 0,
            ramp: (rate / 200).max(1),
            remaining: 0,
            hold: 0,
            gain: 1.,
            threshold: 1.,
            ceiling: 1.,
            release: 1. / (rate as f32 * 0.05).max(1.),
        }
    }
    pub(super) fn configure(&mut self, s: &[f32; 32], rate: u32) {
        let enabled = s[0] >= 0.5;
        self.threshold = if enabled { 10_f32.powf(s[9] / 20.) } else { 1. };
        self.ceiling = if enabled {
            10_f32.powf(s[10] / 20.)
        } else {
            1.
        };
        let release = if enabled { s[11] } else { 50. };
        self.release = 1. / (rate as f32 * release / 1000.).max(1.);
        // Keep the dry A/B comparison at the same time as the processed output.
        self.target = (rate as f32 * s[12] / 1000.).round() as usize;
    }
    pub(super) fn frame(&mut self, x: [f32; 2]) -> ([f32; 2], f32) {
        if self.remaining == 0 && self.delay != self.target {
            self.previous = self.delay;
            self.delay = self.target.min(self.ring.len() - 1);
            self.remaining = self.ramp;
        }
        self.ring[self.write] = x;
        let tap =
            |delay: usize| self.ring[(self.write + self.ring.len() - delay) % self.ring.len()];
        let mut y = if self.delay == 0 { x } else { tap(self.delay) };
        if self.remaining > 0 {
            let old = tap(self.previous);
            let mix = 1. - self.remaining as f32 / self.ramp as f32;
            y = std::array::from_fn(|i| old[i] + mix * (y[i] - old[i]));
            self.remaining -= 1;
        }
        self.write += 1;
        if self.write == self.ring.len() {
            self.write = 0;
        }
        let peak = x[0].abs().max(x[1].abs());
        let cap = self.ceiling.min(self.threshold);
        let required = if peak > cap { cap / peak } else { 1. };
        if required <= self.gain && required < 1. {
            self.gain = required;
            self.hold = self
                .delay
                .max(if self.remaining > 0 { self.previous } else { 0 });
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.gain = (self.gain + self.release).min(required);
        }
        let delayed = y[0].abs().max(y[1].abs());
        let gain = if delayed > cap {
            self.gain.min(cap / delayed)
        } else {
            self.gain
        };
        (y.map(|v| (v * gain).clamp(-1., 1.)), gain)
    }
}
