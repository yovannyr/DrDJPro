//! Additional offline tempo evidence from intervals between observed transients.
use super::ac_at;

/// Two-pole Butterworth low-pass applied to source PCM before RMS decimation.
pub(super) struct BassFilter {
    b0: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}
impl BassFilter {
    pub(super) fn new(rate: u32) -> Self {
        let rate = f64::from(rate.max(1));
        let w = std::f64::consts::TAU * 200.0_f64.min(rate * 0.45) / rate;
        let alpha = w.sin() * std::f64::consts::FRAC_1_SQRT_2;
        let norm = 1.0 / (1.0 + alpha);
        Self {
            b0: (1.0 - w.cos()) * 0.5 * norm,
            a1: -2.0 * w.cos() * norm,
            a2: (1.0 - alpha) * norm,
            z1: 0.0,
            z2: 0.0,
        }
    }
    pub(super) fn sample(&mut self, input: f64) -> f64 {
        let scaled = input * self.b0;
        let out = scaled + self.z1;
        self.z1 = 2.0 * scaled - self.a1 * out + self.z2;
        self.z2 = scaled - self.a2 * out;
        out
    }
}

struct Histogram {
    bins: Vec<f64>,
    previous_level: f64,
    previous_flux: f64,
    preceding_flux: f64,
    noise: f64,
    previous_peak: Option<(usize, f64)>,
    samples: usize,
    votes: usize,
    all_weight: f64,
    min_gap: usize,
    adaptation: f64,
}

#[derive(Clone, Copy)]
struct Cluster {
    bpm: f64,
    share: f64,
}

impl Histogram {
    fn new(rate: f64) -> Self {
        Self {
            bins: vec![0.0; (rate * 1.6).ceil() as usize + 3],
            previous_level: 0.0,
            previous_flux: 0.0,
            preceding_flux: 0.0,
            noise: 0.0,
            previous_peak: None,
            samples: 0,
            votes: 0,
            all_weight: 0.0,
            min_gap: (0.09 * rate).ceil() as usize,
            adaptation: 1.0 - (-1.0 / (rate * 0.4)).exp(),
        }
    }
    fn push(&mut self, rms: f64) {
        let level = (1.0 + 100.0 * rms).ln();
        let flux = (level - self.previous_level).max(0.0);
        let strength = self.previous_flux;
        if self.samples > 1
            && strength > self.preceding_flux
            && strength >= flux
            && strength > 0.018_f64.max(2.2 * self.noise)
        {
            let index = self.samples - 1;
            if self
                .previous_peak
                .is_none_or(|(prev, _)| index - prev >= self.min_gap)
            {
                if let Some((prev, earlier)) = self.previous_peak {
                    let gap = index - prev;
                    if let Some(bin) = self.bins.get_mut(gap) {
                        let vote = earlier.min(strength).min(2.0);
                        *bin += vote;
                        self.all_weight += vote;
                        self.votes += 1;
                    }
                }
                self.previous_peak = Some((index, strength));
            }
        }
        self.noise += self.adaptation * (flux - self.noise);
        self.preceding_flux = strength;
        self.previous_flux = flux;
        self.previous_level = level;
        self.samples += 1;
    }
    fn dominant(&self, rate: f64) -> Option<Cluster> {
        if self.all_weight <= 0.0
            || self.votes < 6
            || (self.votes as f64) < self.samples as f64 / rate * 0.2
        {
            return None;
        }
        let mut best: Option<Cluster> = None;
        let first = (rate * 60.0 / super::MAX_BPM).floor() as usize;
        let last = (rate * 60.0 / super::MIN_BPM).ceil() as usize;
        for center in first.max(1)..=last {
            let radius = (center as f64 * 0.025).ceil() as usize;
            let lo = center.saturating_sub(radius);
            let hi = (center + radius + 1).min(self.bins.len());
            let (mut sum, mut weighted) = (0.0, 0.0);
            for (lag, &votes) in self.bins[lo..hi].iter().enumerate() {
                sum += votes;
                weighted += (lag + lo) as f64 * votes;
            }
            if sum <= 0.0 || weighted <= 0.0 {
                continue;
            }
            let bpm = 60.0 * rate * sum / weighted;
            if !(39.75..=241.0).contains(&bpm) {
                continue;
            }
            let share = sum / self.all_weight;
            if share >= 0.45 && best.is_none_or(|c| share > c.share) {
                best = Some(Cluster {
                    bpm: bpm.clamp(super::MIN_BPM, super::MAX_BPM),
                    share,
                });
            }
        }
        best
    }
}

pub(super) struct TempoHistograms {
    bass: Histogram,
    broadband: Histogram,
}
impl TempoHistograms {
    pub(super) fn new(rate: f64) -> Self {
        Self {
            bass: Histogram::new(rate),
            broadband: Histogram::new(rate),
        }
    }
    pub(super) fn push(&mut self, broadband: f64, bass: f64) {
        self.bass.push(bass);
        self.broadband.push(broadband);
    }

    /// Return the selected physical pulse and an optional cap on uncalibrated confidence.
    pub(super) fn select(&self, rate: f64, ac: &[f64], prior_bpm: f64) -> (f64, Option<u8>) {
        let close = |a: f64, b: f64| (a / b).ln().abs() <= 0.035;
        let octave = |a: f64, b: f64| close(a, 2.0 * b) || close(2.0 * a, b);
        let bass = self.bass.dominant(rate);
        let wide = self.broadband.dominant(rate);
        let Some(chosen) = bass.or(wide) else {
            return (prior_bpm, None);
        };
        let disagree = bass.zip(wide).is_some_and(|(a, b)| !close(a.bpm, b.bpm));
        if disagree && !bass.zip(wide).is_some_and(|(a, b)| octave(a.bpm, b.bpm)) {
            return (prior_bpm, Some(0));
        }
        if close(chosen.bpm, prior_bpm) {
            return (prior_bpm, disagree.then_some(45));
        }
        // A broadband subdivision or a sparse kick alone cannot veto a stable unrelated pulse.
        let agreed = bass.zip(wide).is_some_and(|(a, b)| close(a.bpm, b.bpm));
        let related = octave(chosen.bpm, prior_bpm);
        let periodicity = |bpm: f64| {
            let lag = 60.0 * rate / bpm;
            0.75 * ac_at(ac, lag).max(0.0) + 0.25 * ac_at(ac, 2.0 * lag).max(0.0)
        };
        let candidate = periodicity(chosen.bpm);
        let prior_support = periodicity(prior_bpm);
        let stronger_pulse = chosen.share >= 0.7 && candidate > 1.25 * prior_support;
        if chosen.share < 0.6
            || candidate < 0.12
            || candidate < 0.65 * prior_support
            || !(related || agreed || stronger_pulse)
        {
            return (prior_bpm, Some(0));
        }
        (chosen.bpm, disagree.then_some(45))
    }
}
