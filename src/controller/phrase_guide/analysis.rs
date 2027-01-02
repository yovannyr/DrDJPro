use crate::{beatgrid::BeatGrid, cancellation::Cancellation};
use drdjpro_ui_spike::analysis::keys::CamelotKey;
use drdjpro_ui_spike::preparation::phrases::PhraseType;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

pub(super) struct Input {
    pub grid: BeatGrid,
    pub duration: u64,
    pub measured: u64,
    pub peaks: Vec<u8>,
    pub boundaries: Vec<u32>,
}

#[derive(Clone, Copy)]
pub(super) struct Phrase {
    pub kind: PhraseType,
    pub start: u64,
    pub end: u64,
    pub bar: u32,
    pub bars: u32,
    pub energy: f32,
    pub confidence: f32,
}

/// Keep the original peak totals so a transition can compare unequal bar lengths exactly.
#[derive(Clone, Copy)]
pub(super) struct BarEnergy {
    sum: u64,
    count: u64,
}

impl BarEnergy {
    fn from_peaks(peaks: &[u8]) -> Self {
        // The envelope includes at least one bin, even for a partial last bar.
        debug_assert!(!peaks.is_empty());
        Self {
            sum: peaks.iter().map(|&v| u64::from(v)).sum(),
            count: peaks.len() as u64,
        }
    }

    pub(super) fn level(self) -> f32 {
        (self.sum as f64 / (255.0 * self.count as f64)) as f32
    }

    /// Compare the absolute difference in percentage points before rounding for display.
    pub(super) fn gap_cmp(self, other: Self, percent: u8) -> std::cmp::Ordering {
        let a = u128::from(self.sum) * u128::from(other.count);
        let b = u128::from(other.sum) * u128::from(self.count);
        let scale = 255 * u128::from(self.count) * u128::from(other.count);
        (100 * a.abs_diff(b)).cmp(&(u128::from(percent) * scale))
    }
}

pub(super) struct Map {
    pub phrases: Vec<Phrase>,
    pub grid: BeatGrid,
    pub bars: Vec<u64>,
    pub energies: Vec<BarEnergy>,
    pub detected_key: Option<CamelotKey>,
    pub waveform: Vec<f32>,
    pub duration: u64,
    pub elapsed_ms: f64,
}

impl Map {
    pub fn at(&self, ms: u64) -> Option<(usize, Phrase)> {
        let index = self
            .phrases
            .partition_point(|p| p.start <= ms)
            .checked_sub(1)?;
        let p = self.phrases[index];
        (ms < p.end).then_some((index, p))
    }
}

fn signature(peaks: &[u8]) -> [f64; 8] {
    let mut sig = [0.; 8];
    if peaks.len() < 8 {
        return sig;
    }
    for (i, s) in sig.iter_mut().enumerate() {
        let v = &peaks[i * peaks.len() / 8..(i + 1) * peaks.len() / 8];
        *s = v.iter().map(|&x| f64::from(x)).sum::<f64>() / v.len() as f64;
    }
    let mean = sig.iter().sum::<f64>() / 8.;
    for x in &mut sig {
        *x -= mean;
    }
    sig
}

fn similarity(a: &[f64; 8], b: &[f64; 8]) -> Option<f64> {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norms =
        (a.iter().map(|x| x * x).sum::<f64>() * b.iter().map(|x| x * x).sum::<f64>()).sqrt();
    if norms > 1. {
        Some(dot / norms)
    } else {
        None
    }
}

/// A metrical estimate alone does not establish a downbeat. Require repeated
/// accents at one phase and a stable pulse throughout the measured section.
/// A saved anchor is a measured 4/4 downbeat. Else require the same stable
/// accents as the live PCM fallback, even when a meter tag is present.
pub(super) fn stored_grid(a: &crate::audio_analyzer::TrackAnalysisResult) -> Option<BeatGrid> {
    if let Some(ms) = a.beat_anchor_ms {
        return BeatGrid::new(f64::from(a.bpm), Duration::from_millis(u64::from(ms))).ok();
    }
    measured_grid((a.bpm, a.detected_meter?, a.detected_beats.as_ref()?))
}

fn measured_grid(
    (bpm, meter, beats): (
        f32,
        drdj_proto::DetectedMeter,
        &crate::audio_analyzer::beat_events::DetectedBeats,
    ),
) -> Option<BeatGrid> {
    use drdj_proto::DetectedMeter;
    let (pulses, numerator, denominator) = match meter {
        DetectedMeter::ThreeFour => (3, 3, 4),
        DetectedMeter::FourFour => (4, 4, 4),
        DetectedMeter::FiveFour => (5, 5, 4),
        DetectedMeter::SixEight => (2, 6, 8),
        DetectedMeter::Unknown => return None,
    };
    if !bpm.is_finite() || bpm <= 0. || beats.len() < 4 * pulses {
        return None;
    }
    let period = 60_000. / f64::from(bpm);
    // Infer integer pulse numbers from adjacent measured events. Missing beats
    // must not change the metrical phase of every subsequent observation.
    let numbered = || {
        let mut previous = None;
        let mut number = 0usize;
        beats.iter().map(move |beat| {
            if let Some(last) = previous.replace(beat.time_ms) {
                let gap = f64::from(beat.time_ms - last);
                number += ((gap / period).round() as usize).max(1);
            }
            (number, beat)
        })
    };
    let mut totals = [0u64; 5];
    let mut counts = [0usize; 5];
    let (mut x, mut y, mut xx, mut xy) = (0., 0., 0., 0.);
    for (number, marker) in numbered() {
        let phase = number % pulses;
        totals[phase] += u64::from(marker.strength_percent);
        counts[phase] += 1;
        let index = number as f64;
        let ms = f64::from(marker.time_ms);
        x += index;
        y += ms;
        xx += index * index;
        xy += index * ms;
    }
    let mean = |i: usize| totals[i] as f64 / counts[i].max(1) as f64;
    let phase = (0..pulses).max_by(|&a, &b| mean(a).total_cmp(&mean(b)))?;
    let rival = (0..pulses)
        .filter(|&i| i != phase)
        .map(mean)
        .fold(0., f64::max);
    if counts[phase] < 4 || mean(phase) <= rival * 1.15 {
        return None;
    }
    let n = beats.len() as f64;
    let fitted = (n * xy - x * y) / (n * xx - x * x);
    let offset = (y - x * fitted) / n;
    if !fitted.is_finite() || (fitted / period - 1.).abs() > 0.02 {
        return None;
    }
    let mut aligned = 0;
    let mut anchor = None;
    for (number, marker) in numbered() {
        let predicted = offset + number as f64 * fitted;
        if (predicted - f64::from(marker.time_ms)).abs() <= (fitted * 0.06).min(30.) {
            aligned += 1;
            if number % pulses == phase && f64::from(marker.strength_percent) > rival {
                anchor.get_or_insert(marker.time_ms);
            }
        }
    }
    if aligned * 10 < beats.len() * 9 {
        return None;
    }
    let quarter_bpm = 60_000. / fitted * if denominator == 8 { 1.5 } else { 1. };
    BeatGrid::new(quarter_bpm, Duration::from_millis(u64::from(anchor?)))
        .and_then(|grid| grid.with_time_signature(numerator, denominator))
        .ok()
}

/// Analyze the exact active PCM on the existing background lane, without
/// reopening a path that may no longer correspond to the loaded track.
pub(super) fn analyze_loaded(
    pcm: Arc<Vec<f32>>,
    channels: usize,
    rate: u32,
    duration: u64,
    grid: Option<BeatGrid>,
    cancel: &Cancellation,
) -> Result<Map, String> {
    let timer = Instant::now();
    let data = crate::audio_analyzer::loaded_phrase_evidence(
        &pcm,
        channels,
        rate,
        grid.is_none(),
        cancel,
    )?;
    let measured = (pcm.len() / channels) as u64 * 1000 / u64::from(rate);
    let grid = grid
        .or_else(|| {
            data.rhythm
                .as_ref()
                .and_then(|(bpm, meter, beats)| measured_grid((*bpm, *meter, beats)))
        })
        .ok_or("Phrase analysis needs an analyzed waveform and a downbeat grid.")?;
    let mut map = analyze(
        Input {
            grid,
            duration,
            measured,
            peaks: data.peaks,
            boundaries: data.boundaries,
        },
        cancel,
    )?;
    map.detected_key = data.key.as_deref().and_then(CamelotKey::parse);
    map.elapsed_ms = timer.elapsed().as_secs_f64() * 1000.;
    Ok(map)
}

/// Only the phrase detector has an end of musical evidence. The source timeline,
/// waveform and per-bar levels (including partial bars) stay available to the deck.
fn phrase_end(grid: &BeatGrid, bars: &[u64], peaks: &[u8], measured: u64, span: u64) -> u64 {
    let Some(last) = peaks.iter().rposition(|&peak| peak != 0) else {
        return 0;
    };
    let bins = peaks.len() as u128;
    let audible = ((last + 1) as u128 * u128::from(measured)).div_ceil(bins) as u64;
    // Same 250 ms minimum as the section editor. A stored peak can straddle
    // the downbeat, so allow one bin of uncertainty at an otherwise silent edge.
    let mut end = span;
    if span.saturating_sub(audible) >= 250 {
        let next = bars.partition_point(|&ms| ms < audible);
        end = bars
            .get(next)
            .copied()
            .filter(|&ms| ms - audible <= measured.div_ceil(peaks.len() as u64))
            .unwrap_or(audible);
    }
    // A fragment shorter than one notated beat cannot establish another
    // bar. Use the exclusive end so a complete beat still counts.
    let count = bars.partition_point(|&ms| ms < end);
    if count > 1 && grid.bar_beat_at_ms(end) == (count as i64, 1) {
        return bars[count - 1];
    }
    end
}

/// Boundaries are measured spectral changes or sustained changes of envelope energy.
/// The grid only locates those observations; a uniform track does not imply a section.
pub(super) fn analyze(input: Input, cancel: &Cancellation) -> Result<Map, String> {
    let timer = Instant::now();
    let Input {
        grid,
        duration,
        measured,
        peaks,
        boundaries,
    } = input;
    let span = duration.min(measured);
    if span == 0 || peaks.len() < 32 {
        return Err("Phrase analysis needs an analyzed waveform and a downbeat grid.".into());
    }
    let mut bars = Vec::new();
    let last = grid.bar_beat_at_ms(span.saturating_sub(1)).0;
    if !(1..=8192).contains(&last) {
        return Err("No reliable phrase boundaries.".into());
    }
    for bar in 1..=last as u32 {
        cancel.check()?;
        if let Some(ms) = grid.bar_start_ms(bar).filter(|&t| t < span) {
            bars.push(ms);
        }
    }
    if bars.is_empty() {
        return Err("No reliable phrase boundaries.".into());
    }
    let bin = |ms: u64| {
        ((u128::from(ms) * peaks.len() as u128 / u128::from(measured)) as usize).min(peaks.len())
    };
    let envelope = |lo: u64, hi: u64| {
        let a = bin(lo).min(peaks.len() - 1);
        let b = bin(hi).max(a + 1).min(peaks.len());
        &peaks[a..b]
    };
    let mean = |xs: &[u8]| BarEnergy::from_peaks(xs).level();
    let energy: Vec<_> = bars
        .iter()
        .enumerate()
        .map(|(i, &t)| BarEnergy::from_peaks(envelope(t, bars.get(i + 1).copied().unwrap_or(span))))
        .collect();
    let end_ms = phrase_end(&grid, &bars, &peaks, measured, span);
    let count = bars.partition_point(|&ms| ms < end_ms);
    let first = energy[..count]
        .iter()
        .position(|e| e.sum > 0)
        .unwrap_or(count);
    let level = |index: usize| {
        if index + 1 == count {
            mean(envelope(bars[index], end_ms))
        } else {
            energy[index].level()
        }
    };
    let mut candidates = Vec::new();
    for i in first + 2..count {
        cancel.check()?;
        let next = bars.get(i + 1).copied().unwrap_or(end_ms).min(end_ms);
        let contrast = if i + 1 == count {
            // A real one-bar outro still has evidence on both sides of its start.
            (level(i) - level(i - 1)).abs()
        } else {
            ((level(i) + level(i + 1) - level(i - 1) - level(i - 2)) * 0.5).abs()
        };
        let nearest = boundaries.iter().any(|&t| {
            let t = u64::from(t);
            t >= (bars[i - 1] + bars[i]) / 2 && t < (bars[i] + next) / 2
        });
        if nearest || contrast >= 0.10 {
            candidates.push((
                i,
                (0.32 + contrast * 0.9 + if nearest { 0.36 } else { 0. }).min(0.99),
            ));
        }
    }
    candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut cuts: Vec<(usize, f32)> = Vec::new();
    for (i, c) in candidates {
        if cuts.iter().all(|(j, _)| i.abs_diff(*j) >= 3) {
            cuts.push((i, c));
            if cuts.len() == 31 {
                break;
            }
        }
    }
    // Preserve reliable beat/bar evidence for Smart even if no contrast
    // establishes distinct phrases. Never label the entire track by default.
    if !cuts.is_empty() {
        cuts.push((first, 0.5));
    }
    cuts.sort_by_key(|c| c.0);
    let mut signatures = Vec::new();
    let mut phrases = Vec::new();
    for (j, &(i, confidence)) in cuts.iter().enumerate() {
        cancel.check()?;
        let next = cuts.get(j + 1).map_or(count, |c| c.0);
        let end = bars.get(next).copied().unwrap_or(end_ms).min(end_ms);
        let segment = envelope(bars[i], end);
        signatures.push(signature(segment));
        phrases.push(Phrase {
            kind: PhraseType::Custom,
            start: bars[i],
            end,
            bar: i as u32 + 1,
            bars: (next - i) as u32,
            energy: mean(segment),
            confidence,
        });
    }
    let avg = phrases
        .first()
        .map_or(0., |p| mean(envelope(p.start, end_ms)));
    let n = phrases.len();
    for i in 0..n {
        let p = phrases[i];
        if [4, 8, 16, 32].contains(&p.bars) {
            phrases[i].confidence = (p.confidence + 0.04).min(0.99);
        }
        let idx = (p.bar - 1) as usize;
        let end = idx + p.bars as usize;
        let slope = level(end - 1) - level(idx);
        let prev = i.checked_sub(1).map(|j| phrases[j].energy);
        let repeat = (0..n).any(|j| {
            j != i
                && phrases[j].bars.abs_diff(p.bars) <= 1
                && (phrases[j].energy - p.energy).abs() < 0.12
                && similarity(&signatures[i], &signatures[j]).is_some_and(|s| s >= 0.81)
        });
        phrases[i].kind = if i == 0 && p.energy < avg * 0.90 {
            PhraseType::Intro
        } else if i + 1 == n && (p.energy < avg * 0.85 || slope < -0.15) {
            PhraseType::Outro
        } else if prev.is_some_and(|e| p.energy - e > 0.20) && p.energy > avg {
            PhraseType::Drop
        } else if slope > 0.13 && p.bars >= 4 {
            PhraseType::Buildup
        } else if prev.is_some_and(|e| e - p.energy > 0.18) && p.energy < avg {
            PhraseType::Break
        } else if repeat && p.energy >= avg {
            PhraseType::Chorus
        } else if repeat && p.bars >= 4 {
            PhraseType::Verse
        } else if i > 0
            && i + 1 < n
            && p.bars >= 4
            && (0..i).any(|j| phrases[j].kind == PhraseType::Chorus)
            && p.energy < avg
        {
            PhraseType::Bridge
        } else {
            PhraseType::Custom
        };
    }
    // The editor projects these bins uniformly onto source time. An undersized
    // last chunk would shift the displayed Trim boundary into audible material.
    let bins = peaks.len().div_ceil(peaks.len().div_ceil(800));
    let waveform = (0..bins)
        .map(|i| {
            let lo = i * peaks.len() / bins;
            let hi = ((i + 1) * peaks.len()).div_ceil(bins);
            f32::from(*peaks[lo..hi].iter().max().unwrap_or(&0)) / 255.
        })
        .collect();
    Ok(Map {
        phrases,
        grid,
        bars,
        energies: energy,
        detected_key: None,
        waveform,
        duration: span,
        elapsed_ms: timer.elapsed().as_secs_f64() * 1000.,
    })
}
