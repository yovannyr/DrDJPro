//! Offline bar grouping from measured beat accents and within-beat subdivisions.
use super::{beat_events::DetectedBeats, AnalyzerError};
use crate::cancellation::Cancellation;
use drdj_proto::DetectedMeter;

const WINDOW: usize = 24;
const METERS: [DetectedMeter; 4] = [
    DetectedMeter::ThreeFour,
    DetectedMeter::FourFour,
    DetectedMeter::SixEight,
    DetectedMeter::FiveFour,
];

/// Evaluate each possible downbeat phase against the strongest other position in the bar.
fn accent_score(beats: &[f64], bar: usize) -> f64 {
    let mut best = 0.0_f64;
    for phase in 0..bar {
        let cycles = beats[phase..].chunks_exact(bar);
        let count = cycles.len();
        if count < 3 {
            continue;
        }
        let mut totals = [0.0; 5];
        let mut supported = 0;
        for cycle in cycles {
            for (sum, accent) in totals.iter_mut().zip(cycle) {
                *sum += accent;
            }
            if cycle[1..].iter().all(|other| cycle[0] > *other) {
                supported += 1;
            }
        }
        if supported * 4 >= count * 3 && totals[0] > 0.0 {
            let rival = totals[1..bar].iter().copied().fold(0.0_f64, f64::max);
            best = best.max(1.0 - rival / totals[0]);
        }
    }
    best
}

#[derive(Default)]
struct Window {
    accents: [f64; WINDOW],
    len: usize,
    triple: usize,
    duration: f64,
}

impl Window {
    fn tally(&mut self, votes: &mut [f64; 4]) {
        if self.len >= 12 {
            let beats = &self.accents[..self.len];
            // A pair of strong beats alone also describes simple duple time. Require
            // onsets at both thirds of most measured pulses before suggesting 6/8.
            let simple = self.triple * 3 <= self.len;
            let compound = self.triple * 3 >= self.len * 2;
            // Triplet subdivisions can also accompany a longer accent cycle (e.g. 12/8).
            // Keep those groupings in the comparison so they can veto a 6/8 estimate.
            let candidates = [
                (3, simple || compound),
                (4, simple || compound),
                (2, compound),
                (5, simple || compound),
            ];
            let mut best = 0.0;
            let mut second = 0.0_f64;
            let mut winner = 0;
            for (index, (bar, allowed)) in candidates.into_iter().enumerate() {
                let score = if allowed {
                    accent_score(beats, bar)
                } else {
                    0.0
                };
                if score > best {
                    second = best;
                    best = score;
                    winner = index;
                } else {
                    second = second.max(score);
                }
            }
            if best >= 0.15
                && best - second >= 0.08
                && (!compound || METERS[winner] == DetectedMeter::SixEight)
            {
                votes[winner] += self.duration;
            }
        }
        self.len = 0;
        self.triple = 0;
        self.duration = 0.0;
    }
}

pub(super) fn detect(
    onsets: &[f64],
    rate: f64,
    bpm: f64,
    markers: Option<&DetectedBeats>,
    cancel: &Cancellation,
) -> Result<Option<DetectedMeter>, AnalyzerError> {
    let Some(markers) = markers else {
        return Ok(None);
    };
    if onsets.is_empty() || !bpm.is_finite() || bpm <= 0.0 || !rate.is_finite() || rate <= 0.0 {
        return Ok(None);
    }
    let period = rate * 60.0 / bpm;
    let mut votes = [0.0; 4];
    let mut window = Window::default();
    let mut previous = None;
    for marker in markers.iter() {
        if cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        let next = f64::from(marker.time_ms) * rate / 1000.0;
        let Some(start) = previous.replace(next) else {
            continue;
        };
        let gap = next - start;
        if !(period * 0.82..=period * 1.18).contains(&gap) || next >= onsets.len() as f64 {
            window.tally(&mut votes);
            continue;
        }
        let peak = |fraction: f64| {
            let center = start + gap * fraction;
            let radius = (gap * 0.045).clamp(1.0, (rate * 0.035).max(1.0));
            let left = (center - radius).round().max(0.0) as usize;
            let right = ((center + radius).round() as usize + 1).min(onsets.len());
            onsets[left..right].iter().copied().fold(0.0_f64, f64::max)
        };
        let accent = peak(0.0);
        let thirds = peak(1.0 / 3.0).min(peak(2.0 / 3.0));
        if thirds > 0.12 * accent && thirds > 1.35 * peak(0.5) {
            window.triple += 1;
        }
        window.accents[window.len] = accent;
        window.duration += gap;
        window.len += 1;
        if window.len == WINDOW {
            window.tally(&mut votes);
        }
    }
    window.tally(&mut votes);
    let classified: f64 = votes.iter().sum();
    for (index, support) in votes.into_iter().enumerate() {
        if support >= 0.60 * onsets.len() as f64 && support >= 0.90 * classified {
            return Ok(Some(METERS[index]));
        }
    }
    Ok(None)
}
