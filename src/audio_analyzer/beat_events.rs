//! Native beat events come from observed rises in the offline RMS envelope.
use super::AnalyzerError;
use crate::cancellation::Cancellation;
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug)]
pub(crate) struct BeatMarker {
    pub time_ms: u32,
    pub strength_percent: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BeatIntervalStats {
    pub intervals: u32,
    pub mean_ms: f64,
    pub variance_ms2: f64,
    pub mean_strength_percent: f64,
}

#[derive(Debug)]
struct BeatData {
    bytes: Vec<u8>,
    stats: OnceLock<(u32, Option<BeatIntervalStats>)>,
}

#[derive(Clone, Debug)]
pub(crate) struct DetectedBeats(Arc<BeatData>);

impl PartialEq for DetectedBeats {
    fn eq(&self, other: &Self) -> bool {
        self.same_source(other) || self.bytes() == other.bytes()
    }
}

impl Serialize for DetectedBeats {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD_NO_PAD.encode(self.bytes()))
    }
}
impl<'de> Deserialize<'de> for DetectedBeats {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value.len() > drdj_proto::MAX_DETECTED_BEATS * 4 {
            return Err(serde::de::Error::custom("Too many detected beats"));
        }
        let bytes = STANDARD_NO_PAD
            .decode(value)
            .map_err(serde::de::Error::custom)?;
        Self::from_bytes(bytes).map_err(serde::de::Error::custom)
    }
}

impl DetectedBeats {
    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Result<Self, &'static str> {
        if !drdj_proto::valid_detected_beats(&bytes, 3_600_000) {
            return Err("Invalid detected beat events");
        }
        Ok(Self(Arc::new(BeatData {
            bytes,
            stats: OnceLock::new(),
        })))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0.bytes
    }
    pub(crate) fn same_source(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub(crate) fn len(&self) -> usize {
        self.bytes().len() / 3
    }
    fn at(&self, index: usize) -> BeatMarker {
        let b = &self.bytes()[index * 3..][..3];
        let value = u32::from_le_bytes([b[0], b[1], b[2], 0]);
        BeatMarker {
            time_ms: (value >> 4) * 5,
            strength_percent: (((value & 15) * 100 + 7) / 15) as u8,
        }
    }
    pub(crate) fn marker(&self, index: usize) -> Option<BeatMarker> {
        (index < self.len()).then(|| self.at(index))
    }

    fn lower_bound(&self, ms: u32) -> usize {
        let (mut lo, mut hi) = (0, self.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.at(mid).time_ms < ms {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Resolve a click against the packed events, including beats sharing an overview pixel.
    pub(crate) fn nearest_index(&self, ms: u32) -> Option<usize> {
        if self.len() == 0 {
            return None;
        }
        let next = self.lower_bound(ms);
        if next == 0 {
            return Some(0);
        }
        if next == self.len() || ms - self.at(next - 1).time_ms <= self.at(next).time_ms - ms {
            Some(next - 1)
        } else {
            Some(next)
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = BeatMarker> + '_ {
        (0..self.len()).map(|index| self.at(index))
    }
    pub(crate) fn visible(
        &self,
        from_ms: u32,
        to_ms: u32,
    ) -> impl Iterator<Item = BeatMarker> + '_ {
        (self.lower_bound(from_ms)..self.len())
            .map(|i| self.at(i))
            .take_while(move |m| m.time_ms <= to_ms)
            .take(192)
    }
    pub(crate) fn interval_stats(&self, bpm: f32) -> Option<BeatIntervalStats> {
        let calculate = || {
            let period = 60_000.0 / f64::from(bpm);
            let mut last = None;
            let mut beat_count = 0u32;
            let mut total_strength = 0u32;
            let (mut n, mut mean, mut m2) = (0u32, 0.0, 0.0);
            for marker in self.iter() {
                beat_count += 1;
                total_strength += u32::from(marker.strength_percent);
                if let Some(previous) = last {
                    let dt = f64::from(marker.time_ms - previous);
                    // A missing event cannot become a single long beat interval.
                    if (0.72 * period..=1.28 * period).contains(&dt) {
                        n += 1;
                        let residual = dt - mean;
                        mean += residual / f64::from(n);
                        m2 += residual * (dt - mean);
                    }
                }
                last = Some(marker.time_ms);
            }
            (n >= 3).then(|| BeatIntervalStats {
                intervals: n,
                mean_ms: mean,
                variance_ms2: m2 / f64::from(n),
                mean_strength_percent: f64::from(total_strength) / f64::from(beat_count),
            })
        };
        let (cached_bpm, stats) = self.0.stats.get_or_init(|| (bpm.to_bits(), calculate()));
        if *cached_bpm == bpm.to_bits() {
            *stats
        } else {
            calculate()
        }
    }
}

fn is_peak(onsets: &[f64], i: usize) -> bool {
    onsets[i] >= 0.018
        && (i == 0 || onsets[i] > onsets[i - 1])
        && (i + 1 == onsets.len() || onsets[i] >= onsets[i + 1])
}

/// Estimate the local pulse from adjacent transients. An isolated fill or
/// missing kick must not move an entire block to half or double tempo.
fn local_period(onsets: &[f64], from: usize, to: usize, rate: f64, reference: f64) -> f64 {
    // One-percent bins relative to the track pulse, bounded to its nearest octave.
    let mut bins = [(0_u32, 0.0_f64); 144];
    let mut previous = None;
    let mut gaps = 0;
    let refractory = (rate * 0.09).ceil() as usize;
    for i in from..to {
        if !is_peak(onsets, i) {
            continue;
        }
        let Some(last) = previous else {
            previous = Some(i);
            continue;
        };
        let gap = i - last;
        if gap < refractory {
            continue;
        }
        previous = Some(i);
        gaps += 1;
        let mut ratio = gap as f64 / reference;
        if ratio < std::f64::consts::FRAC_1_SQRT_2 {
            ratio *= 2.0;
        } else if ratio > std::f64::consts::SQRT_2 {
            ratio *= 0.5;
        }
        if (0.70..=1.42).contains(&ratio) {
            let (count, sum) = &mut bins[(100.0 * ratio).round() as usize];
            *count += 1;
            *sum += ratio;
        }
    }

    let mut best = reference;
    let mut support = 0;
    for cluster in bins[68..].windows(7) {
        let votes = cluster.iter().map(|b| b.0).sum::<u32>();
        if votes < 4 || votes * 2 < gaps || votes < support {
            continue;
        }
        let candidate = reference * cluster.iter().map(|b| b.1).sum::<f64>() / f64::from(votes);
        if votes > support || (candidate - reference).abs() < (best - reference).abs() {
            support = votes;
            best = candidate;
        }
    }
    best.clamp(60.0 * rate / super::MAX_BPM, 60.0 * rate / super::MIN_BPM)
}

/// Phase is fitted over neighboring pulses. Only measured local peaks are emitted.
pub(super) fn detect(
    onsets: &[f64],
    rate: f64,
    bpm: f32,
    end_ms: u32,
    cancel: &Cancellation,
) -> Result<Option<DetectedBeats>, AnalyzerError> {
    if !(40.0..=240.0).contains(&bpm) || !rate.is_finite() || rate <= 0.0 {
        return Ok(None);
    }
    const BINS: usize = 32;
    let reference = 60.0 * rate / f64::from(bpm);
    let block = (reference * 12.0).round() as usize;
    if block == 0 || onsets.len() < (reference * 4.0) as usize {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    let mut last_index = None;
    let mut aligned = Vec::with_capacity(28);
    let padding = (reference * 3.0).ceil() as usize;
    for from in (0..onsets.len()).step_by(block) {
        if cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        let to = from.saturating_add(block).min(onsets.len());
        let left = from.saturating_sub(padding);
        let right = to.saturating_add(padding).min(onsets.len());
        let period = local_period(onsets, left, right, rate, reference);
        let peak = |i: usize| is_peak(onsets, i);
        let mut hist = [0.0; BINS];
        let mut max_onset = 0.0f64;
        // Indexing is required: peak(i) compares onsets[i] with its neighbours.
        #[allow(clippy::needless_range_loop)]
        for i in left..right {
            if peak(i) {
                let phase = ((i as f64 / period).fract() * BINS as f64) as usize % BINS;
                hist[phase] += onsets[i];
                max_onset = max_onset.max(onsets[i]);
            }
        }
        if max_onset == 0.0 {
            continue;
        }
        let smooth =
            |bin: usize| hist[(bin + BINS - 1) % BINS] + hist[bin] + hist[(bin + 1) % BINS];
        let Some(best) = (0..BINS).max_by(|&a, &b| smooth(a).total_cmp(&smooth(b))) else {
            continue;
        };
        let best_sum = smooth(best);
        let competitor = (0..BINS)
            .filter(|b| {
                let d = b.abs_diff(best);
                d > 4 && BINS - d > 4
            })
            .map(smooth)
            .fold(0.0, f64::max);
        // Equally strong offbeats and a diffuse noise floor do not establish pulse phase.
        if best_sum < 0.25 * hist.iter().sum::<f64>() || competitor >= 0.88 * best_sum {
            continue;
        }
        let phase = (best as f64 + 0.5) * period / BINS as f64;
        let radius = 0.12 * period;
        let mut center = phase + (((left as f64 - phase) / period).floor()) * period;
        aligned.clear();
        while center - radius < right as f64 {
            let start = (center - radius).ceil().max(left as f64) as usize;
            let end = ((center + radius).floor() as isize + 1).max(0) as usize;
            if let Some(i) = (start..end.min(right))
                .filter(|&i| peak(i) && onsets[i] >= 0.10 * max_onset)
                .max_by(|&a, &b| onsets[a].total_cmp(&onsets[b]).then_with(|| b.cmp(&a)))
            {
                aligned.push(i);
            }
            center += period;
        }
        if aligned.len() < 3 {
            continue;
        }
        for i in aligned.iter().copied().filter(|i| (from..to).contains(i)) {
            if last_index.is_some_and(|last: usize| ((i - last) as f64) < 0.70 * period) {
                continue;
            }
            let tick = ((i as f64 / rate) * 200.0).round() as u32;
            if tick * 5 >= end_ms {
                continue;
            }
            let strength = (15.0 * onsets[i] / max_onset).round().clamp(1.0, 15.0) as u32;
            let word = (tick << 4) | strength;
            if bytes.len() / 3 >= drdj_proto::MAX_DETECTED_BEATS {
                return Ok(None);
            }
            bytes.extend_from_slice(&word.to_le_bytes()[..3]);
            last_index = Some(i);
        }
    }
    Ok(DetectedBeats::from_bytes(bytes).ok())
}
