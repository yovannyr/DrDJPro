//! Stereo program dynamics. One UI writer, one audio reader and fixed-size state.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

/// Additional controls kept separate from the original 32-value preset layout.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct Extras {
    /// Zero disables bass narrowing. Otherwise the cutoff is in Hz.
    pub mono_bass_hz: f32,
    /// Enable low, mid and high compression independently of their ratios.
    pub bands: [bool; 3],
}

impl Default for Extras {
    fn default() -> Self {
        Self {
            mono_bass_hz: 0.,
            bands: [true; 3],
        }
    }
}

impl Extras {
    pub(crate) fn valid(&self) -> bool {
        self.mono_bass_hz == 0. || (20.0..=250.0).contains(&self.mono_bass_hz)
    }
}

const fn profile(
    base: [f32; 9],
    limiter: [f32; 4],
    eq_and_exciter: [f32; 7],
    bands: [[f32; 4]; 3],
) -> [f32; 32] {
    let mut values = [0.; 32];
    let mut i = 0;
    while i < values.len() {
        values[i] = match i {
            0..=8 => base[i],
            9..=12 => limiter[i - 9],
            13..=19 => eq_and_exciter[i - 13],
            _ => bands[(i - 20) / 4][(i - 20) % 4],
        };
        i += 1;
    }
    values
}

pub(crate) const DEFAULTS: [f32; 32] = profile(
    [0., -18., 3., 12., 120., 4., 0., 100., 0.],
    [0., 0., 50., 0.],
    [120., 0., 1000., 0., 7000., 0., 0.],
    [[-18., 1., 12., 120.]; 3],
);
pub(crate) fn defaults() -> [f32; 32] {
    DEFAULTS
}
/// Absolute code 1..120 is the lexicographic rank of the five pre-limiter stages.
/// A negative value retains the order while bypassed; legacy/default zero means neutral.
pub(crate) fn stage_order(code: f32) -> [u8; 5] {
    let mut rank = (code.abs() as usize).saturating_sub(1).min(119);
    let mut order = [0, 1, 2, 3, 4];
    for (i, stride) in [24, 6, 2, 1].into_iter().enumerate() {
        let take = rank / stride;
        rank %= stride;
        order[i..=i + take].rotate_right(1);
    }
    order
}
pub(crate) fn move_stage(code: f32, stage: u8, position: usize) -> Option<f32> {
    if position >= 5 {
        return None;
    }
    let mut order = stage_order(code);
    let from = order.iter().position(|&s| s == stage)?;
    if from < position {
        order[from..=position].rotate_left(1);
    } else {
        order[position..=from].rotate_right(1);
    }
    (1..=120)
        .find(|rank| stage_order(*rank as f32) == order)
        .map(|rank| {
            if code > 0. {
                rank as f32
            } else {
                -(rank as f32)
            }
        })
}
pub(crate) fn valid(values: &[f32; 32]) -> bool {
    values[0].fract() == 0.
        && values
            .iter()
            .zip(LIMITS)
            .all(|(&v, (lo, hi))| (lo..=hi).contains(&v))
}
/// Starting points for venue tuning; output loudness depends on the source material.
pub(crate) const VENUES: [[f32; 32]; 6] = [
    // Club: compress the bass separately and retain the kick transient.
    profile(
        [1., -14., 3., 15., 100., 5., 5., 100., 0.],
        [-0.5, -0.5, 100., 2.],
        [85., 1.5, 380., -0.8, 8200., 0.6, 8.],
        [
            [-15., 5., 8., 180.],
            [-14., 2., 12., 200.],
            [-14., 2., 6., 160.],
        ],
    ),
    // Festival: wider image, presence and high shelf.
    profile(
        [1., -15., 2.5, 20., 150., 6., 4., 120., 0.5],
        [-0.8, -0.8, 120., 2.],
        [90., 0.5, 2400., 1.2, 9000., 1.5, 10.],
        [
            [-14., 2., 10., 250.],
            [-13., 1.5, 15., 220.],
            [-14., 2., 8., 180.],
        ],
    ),
    // Radio: fast bus compression, narrower image and more limiting.
    profile(
        [1., -19., 4., 5., 100., 6., 5., 95., 0.],
        [-2., -1., 90., 4.],
        [100., -1.2, 1700., 1.5, 7500., 0.8, 4.],
        [
            [-16., 3., 5., 150.],
            [-14., 2., 6., 120.],
            [-12., 2., 4., 100.],
        ],
    ),
    // Streaming: spare peak headroom before subsequent encoding.
    profile(
        [1., -16., 2., 15., 150., 6., 2.5, 100., 0.],
        [-1.5, -1.5, 160., 2.],
        [100., 0., 1500., 0.4, 8000., 0.6, 3.],
        [
            [-14., 1.5, 20., 300.],
            [-14., 1.5, 25., 260.],
            [-14., 1.8, 15., 240.],
        ],
    ),
    // Lounge: gentle, slow compression and no additional band processing.
    profile(
        [1., -12., 1.5, 35., 250., 8., 0., 100., 0.],
        [-1., -1., 200., 1.],
        [120., 1., 800., -0.5, 7000., -0.6, 3.],
        [
            [-16., 1.5, 30., 400.],
            [-15., 1.5, 35., 350.],
            [-14., 1.5, 25., 300.],
        ],
    ),
    // Outdoor: center low frequencies and preserve midrange intelligibility.
    profile(
        [1., -15., 2.5, 20., 160., 6., 3., 92., 0.],
        [-1., -1., 140., 3.],
        [90., 1., 2200., 1.4, 8500., 0.5, 6.],
        [
            [-15., 3., 8., 240.],
            [-14., 1.6, 12., 200.],
            [-14., 2., 8., 180.],
        ],
    ),
];

/// Companion controls in the same order as the six venue profiles.
pub(crate) const VENUE_EXTRAS: [Extras; 6] = [
    Extras {
        mono_bass_hz: 120.,
        bands: [true, false, false],
    },
    Extras {
        mono_bass_hz: 100.,
        bands: [true; 3],
    },
    Extras {
        mono_bass_hz: 150.,
        bands: [true, true, false],
    },
    Extras {
        mono_bass_hz: 90.,
        bands: [false, true, true],
    },
    Extras {
        mono_bass_hz: 0.,
        bands: [false; 3],
    },
    Extras {
        mono_bass_hz: 130.,
        bands: [true, true, false],
    },
];
pub(crate) const LIMITS: [(f32, f32); 32] = [
    (-120., 120.),
    (-60., 0.),
    (1., 20.),
    (0.1, 100.),
    (5., 1500.),
    (0., 24.),
    (-12., 24.),
    (0., 200.),
    (-18., 12.),
    (-24., 0.),
    (-12., 0.),
    (5., 1000.),
    (0., 5.),
    (20., 500.),
    (-18., 18.),
    (100., 10000.),
    (-18., 18.),
    (1000., 20000.),
    (-18., 18.),
    (0., 100.),
    (-60., 0.),
    (1., 20.),
    (0.1, 100.),
    (5., 1500.),
    (-60., 0.),
    (1., 20.),
    (0.1, 100.),
    (5., 1500.),
    (-60., 0.),
    (1., 20.),
    (0.1, 100.),
    (5., 1500.),
];

pub(crate) struct Controls {
    settings: [AtomicU32; 32],
    mono_bass_hz: AtomicU32,
    bands: [AtomicBool; 3],
    version: AtomicU32,
    // input/output sample peaks, compressor/limiter gain reduction in linear units
    meter: [AtomicU32; 4],
}
impl Controls {
    pub(crate) fn new() -> Arc<Self> {
        let extras = Extras::default();
        Arc::new(Self {
            settings: DEFAULTS.map(|v| AtomicU32::new(v.to_bits())),
            mono_bass_hz: AtomicU32::new(extras.mono_bass_hz.to_bits()),
            bands: extras.bands.map(AtomicBool::new),
            version: AtomicU32::new(0),
            meter: std::array::from_fn(|_| AtomicU32::new(0)),
        })
    }
    pub(crate) fn settings(&self) -> [f32; 32] {
        self.settings
            .each_ref()
            .map(|v| f32::from_bits(v.load(Ordering::SeqCst)))
    }
    pub(crate) fn extras(&self) -> Extras {
        Extras {
            mono_bass_hz: f32::from_bits(self.mono_bass_hz.load(Ordering::SeqCst)),
            bands: self.bands.each_ref().map(|b| b.load(Ordering::SeqCst)),
        }
    }
    pub(crate) fn set(&self, values: [f32; 32]) -> Result<(), String> {
        self.set_full(values, self.extras())
    }
    /// Publish an entire preset under the same version counter as slider edits.
    pub(crate) fn set_full(&self, values: [f32; 32], extras: Extras) -> Result<(), String> {
        if !valid(&values) || !extras.valid() {
            return Err("Invalid mastering settings".into());
        }
        self.version.fetch_add(1, Ordering::SeqCst);
        for (dst, v) in self.settings.iter().zip(values) {
            dst.store(v.to_bits(), Ordering::SeqCst);
        }
        self.mono_bass_hz
            .store(extras.mono_bass_hz.to_bits(), Ordering::SeqCst);
        for (dst, enabled) in self.bands.iter().zip(extras.bands) {
            dst.store(enabled, Ordering::SeqCst);
        }
        self.version.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    pub(crate) fn meters(&self) -> [f32; 4] {
        self.meter
            .each_ref()
            .map(|v| f32::from_bits(v.swap(0, Ordering::Relaxed)))
    }
}

pub(super) struct Dynamics {
    tone: super::master_stages::Tone,
    pub(super) limiter: super::master_stages::Limiter,
    order: [u8; 5],
    order_fade: u32,
    last: [f32; 2],
    offset: [f32; 2],
    pub(super) control: Arc<Controls>,
    settings: [f32; 32],
    version: u32,
    rate: f32,
    step: f32,
    block: u8,
    peak: f32,
    gain: f32,
    target: f32,
    attack: f32,
    release: f32,
    makeup: f32,
    width: f32,
    target_makeup: f32,
    target_width: f32,
    wet: f32,
    meter_count: u32,
    meter_window: u32,
    meter: [f32; 4],
}
impl Dynamics {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            tone: super::master_stages::Tone::new(rate),
            limiter: super::master_stages::Limiter::new(rate),
            order: [0, 1, 2, 3, 4],
            order_fade: 0,
            last: [0.; 2],
            offset: [0.; 2],
            control: Controls::new(),
            settings: DEFAULTS,
            version: u32::MAX,
            rate: rate as f32,
            step: 1. / (rate as f32 * 0.005).max(1.),
            block: 0,
            peak: 0.,
            gain: 1.,
            target: 1.,
            attack: 0.,
            release: 0.,
            makeup: 1.,
            width: 1.,
            target_makeup: 1.,
            target_width: 1.,
            wet: 0.,
            meter_count: 0,
            meter_window: (rate / 100).max(1),
            meter: [0.; 4],
        }
    }
    fn update(&mut self) {
        let version = self.control.version.load(Ordering::SeqCst);
        if version == self.version || version & 1 != 0 {
            return;
        }
        let values = self.control.settings();
        let extras = self.control.extras();
        if version != self.control.version.load(Ordering::SeqCst) {
            return;
        }
        self.version = version;
        self.settings = values;
        self.tone.configure(&values, extras, self.rate as u32);
        self.limiter.configure(&values, self.rate as u32);
        let order = stage_order(values[0]);
        if values[0] >= 0.5 && self.order != order {
            self.order = order;
            self.order_fade = (self.rate / 200.).max(1.) as u32;
        }
        self.attack = 1. - (-1000. / (values[3] * self.rate)).exp();
        self.release = 1. - (-1000. / (values[4] * self.rate)).exp();
        self.target_makeup = 10_f32.powf(values[6] / 20.);
        self.target_width = values[7] * 0.01 * 10_f32.powf(values[8] / 20.);
    }
    fn curve(&self, peak: f32) -> f32 {
        if peak <= 1e-8 {
            return 1.;
        }
        let above = 20. * peak.log10() - self.settings[1];
        let knee = self.settings[5];
        let compressed = if above <= -0.5 * knee {
            0.
        } else if knee > 0. && above < 0.5 * knee {
            (above + 0.5 * knee).powi(2) / (2. * knee)
        } else {
            above
        };
        10_f32.powf(-compressed * (1. - 1. / self.settings[2]) / 20.)
    }
    pub(super) fn process(&mut self, l: f32, r: f32) -> [f32; 2] {
        if self.block == 0 {
            self.update();
        }
        self.block = (self.block + 1) % 8;
        self.meter[0] = self.meter[0].max(l.abs()).max(r.abs());
        let enabled = self.settings[0] >= 0.5;
        self.wet = (self.wet + if enabled { self.step } else { -self.step }).clamp(0., 1.);
        if self.wet == 0. {
            self.gain = 1.;
            self.target = 1.;
            self.peak = 0.;
            self.last = [l, r];
            return [l, r];
        }
        self.width += (self.target_width - self.width) * self.step;
        self.makeup += (self.target_makeup - self.makeup) * self.step;
        let mut x = [l, r];
        for stage in self.order {
            x = match stage {
                0 => {
                    self.peak = self.peak.max(x[0].abs()).max(x[1].abs());
                    if self.block == 0 {
                        self.target = self.curve(self.peak);
                        self.peak = 0.;
                    }
                    self.gain += (self.target - self.gain)
                        * if self.target < self.gain {
                            self.attack
                        } else {
                            self.release
                        };
                    self.meter[2] = self.meter[2].max((1. - self.gain) * self.wet);
                    x.map(|v| v * self.gain * self.makeup)
                }
                1 => self.tone.eq(x),
                2 => self.tone.bands(x, self.block == 0),
                3 => {
                    let mid = x[0] * 0.5 + x[1] * 0.5;
                    let side = self.tone.side(x[0] * 0.5 - x[1] * 0.5) * self.width;
                    [mid + side, mid - side]
                }
                _ => self.tone.excite(x),
            };
        }
        let mut out = [l + (x[0] - l) * self.wet, r + (x[1] - r) * self.wet];
        if self.order_fade > 0 {
            let frames = (self.rate / 200.).max(1.) as u32;
            if self.order_fade == frames {
                self.offset = std::array::from_fn(|i| self.last[i] - out[i]);
            }
            #[allow(clippy::needless_range_loop)]
            for i in 0..2 {
                out[i] += self.offset[i] * self.order_fade as f32 / frames as f32;
            }
            self.order_fade -= 1;
        }
        self.last = out;
        out
    }
    pub(super) fn observe_output(&mut self, l: f32, r: f32, limiter: f32) {
        self.meter[1] = self.meter[1].max(l.abs()).max(r.abs());
        self.meter[3] = self.meter[3].max(1. - limiter);
        self.meter_count += 1;
        if self.meter_count >= self.meter_window {
            for (dst, value) in self.control.meter.iter().zip(self.meter) {
                dst.fetch_max(value.to_bits(), Ordering::Relaxed);
            }
            self.meter_count = 0;
            self.meter = [0.; 4];
        }
    }
}
