pub(crate) mod beat_events;
mod meter;
mod phrase_spectrum;
mod tempo_histogram;
use crate::local_harmony::{peak_chroma, KEY_PEAK_CONCENTRATION};
use phrase_spectrum::PhraseSpectrum;

use drdj_spectrum::{HannSpectrum, FFT_SIZE as CHROMA_FFT_SIZE};
use ebur128::{EbuR128, Mode};
use std::fmt;
use std::io::ErrorKind;
use std::path::Path;
use symphonia::core::audio::{Channels, SampleBuffer, SignalSpec};
use symphonia::core::codecs::{CodecParameters, Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatReader;
use symphonia::core::meta::{Limit, MetadataOptions};

/// Ziel-Auflösung der Waveform (Anzahl Peak-Werte pro Track).
const WAVEFORM_BINS: u64 = 2000;
/// Maximale Anzahl Stream-Resets, bevor abgebrochen wird (verhindert Endlosschleifen).
const MAX_RESETS: u32 = 8;
/// Ab diesem Anteil fehlerhafter Pakete gilt die Datei als korrupt.
const CORRUPT_ERROR_RATIO: f64 = 0.10;
/// Ziel-Lautheit in LUFS (integrated), auf die der Gain normalisiert.
pub(crate) const TARGET_LUFS: f64 = -14.0;
/// Erlaubter Gain-Bereich (linear): ca. -20 dB bis +12 dB.
const MIN_GAIN: f64 = 0.1;
const MAX_GAIN: f64 = 4.0;

// --- BPM-Erkennung ---
/// Abtastrate der Energie-Hüllkurve (Werte pro Sekunde).
const ENV_RATE_HZ: u64 = 200;
/// Suchbereich für das Tempo.
const MIN_BPM: f64 = 40.0;
const MAX_BPM: f64 = 240.0;
/// Schwache Tempo-Vorliebe (Gauß in Oktaven um PRIOR_BPM), löst Oktav-Mehrdeutigkeiten auf.
const PRIOR_BPM: f64 = 125.0;
const PRIOR_SIGMA_OCTAVES: f64 = 0.8;
/// Mindestlänge der Hüllkurve in Sekunden, darunter wird kein BPM geschätzt.
const MIN_ANALYSIS_SECONDS: f64 = 8.0;

// --- Key-Erkennung ---
/// FFT-Größe und Schrittweite der Chroma-Analyse (bei 44,1 kHz: ca. 2,7 Hz pro Bin).
const CHROMA_HOP: usize = CHROMA_FFT_SIZE / 2;
/// Frames unterhalb dieses RMS-Pegels (ca. -60 dBFS) gelten als Stille und werden übersprungen.
const CHROMA_SILENCE_RMS: f32 = 1e-3;
/// Mindest-Korrelation, ab der ein Key akzeptiert wird.
const MIN_KEY_CORRELATION: f64 = 0.3;

/// Krumhansl-Kessler-Tonartprofile (Tonika an Index 0).
const KK_MAJOR: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const KK_MINOR: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];
/// Camelot-Nummer der Dur-Tonart je Tonika (C, C#, D, ..., B). Moll = Parallel-Dur (Tonika + 3).
const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackAnalysisResult {
    pub file_path: String,
    /// Geschätztes Tempo in BPM. `0.0` bedeutet "nicht bestimmbar" (zu kurz, Stille, kein Beat).
    pub bpm: f32,
    /// First model-supported downbeat of a stable 4/4 grid, in source milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_anchor_ms: Option<u32>,
    /// Observed peaks, independent of the manually editable timing grid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) detected_beats: Option<beat_events::DetectedBeats>,
    /// Decoded time span of the waveform overview; absent in older libraries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analyzed_ms: Option<u32>,
    /// Up to seven internal spectral changes, in source milliseconds before grid alignment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phrase_boundaries_ms: Vec<u32>,
    /// Offline estimate, independent of a DJ-confirmed energy rating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_energy: Option<u8>,
    /// Offline energy on the full preparation scale, before rounding to a DJ label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_percent: Option<u8>,
    /// UTC Unix seconds when this analysis finished. Absent for older results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analyzed_at: Option<i64>,
    /// Tonart in Camelot-Notation (z. B. "8A", "11B"). Leer bedeutet "nicht bestimmbar".
    pub musical_key: String,
    /// Uncalibrated separation of the two strongest global key profiles, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_confidence_percent: Option<u8>,
    /// Energy per pitch class, C through B, relative to the strongest bin (255).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_class_profile: Option<[u8; 12]>,
    /// Uncalibrated periodicity and distinctness of the estimated beat period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_confidence_percent: Option<u8>,
    /// Source-derived bar grouping, independent of the manually saved beatgrid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_meter: Option<drdj_proto::DetectedMeter>,
    pub gain: f32,
    pub waveform_overview: Vec<u8>,
    pub is_corrupt: bool,
}
impl TrackAnalysisResult {
    pub(crate) fn beat_interval_stats(&self) -> Option<beat_events::BeatIntervalStats> {
        self.detected_beats.as_ref()?.interval_stats(self.bpm)
    }

    /// Rhythm-based estimate on a 0–100 scale, derived from persisted beat evidence.
    pub(crate) fn danceability(&self) -> Option<u8> {
        let duration = f64::from(self.analyzed_ms?);
        let stats = self.beat_interval_stats()?;
        if self.is_corrupt || duration <= 0.0 || stats.intervals < 8 {
            return None;
        }
        let coverage = (f64::from(stats.intervals) * stats.mean_ms / duration).min(1.0);
        if coverage < 0.25 {
            return None;
        }
        let variation = stats.variance_ms2.sqrt() / stats.mean_ms;
        let regularity = (1.0 - variation / 0.28).clamp(0.0, 1.0);
        // Relative timing, observed pulse coverage and accent strength, in that order.
        Some(
            (55.0 * regularity + 25.0 * coverage + 0.20 * stats.mean_strength_percent).round()
                as u8,
        )
    }
    /// Classifies the detected BPM using the lower-inclusive ranges in Spec 3.
    pub(crate) fn tempo_class(&self) -> Option<&'static str> {
        if self.is_corrupt {
            return None;
        }
        Self::classify_tempo(f64::from(self.bpm))
    }

    pub(crate) fn classify_tempo(bpm: f64) -> Option<&'static str> {
        if !bpm.is_finite() || bpm < 60.0 {
            return None;
        }
        Some(match bpm {
            bpm if bpm < 90.0 => "Slow tempo",
            bpm if bpm < 120.0 => "Medium tempo",
            bpm if bpm < 160.0 => "Fast tempo",
            _ => "Very fast tempo",
        })
    }

    pub(crate) fn validate(&self) -> bool {
        self.estimated_energy.is_none_or(|n| (1..=10).contains(&n))
            && self
                .energy_percent
                .is_none_or(|n| n <= 100 && !self.is_corrupt)
            && self.detected_beats.as_ref().is_none_or(|beats| {
                !self.is_corrupt
                    && self.bpm > 0.0
                    && self
                        .analyzed_ms
                        .is_some_and(|ms| drdj_proto::valid_detected_beats(beats.bytes(), ms))
            })
            && self.detected_meter.is_none_or(|m| {
                m != drdj_proto::DetectedMeter::Unknown && self.detected_beats.is_some()
            })
            && self
                .bpm_confidence_percent
                .is_none_or(|n| n <= 100 && self.bpm > 0.0 && !self.is_corrupt)
            && self
                .key_confidence_percent
                .is_none_or(|n| n <= 100 && !self.musical_key.is_empty() && !self.is_corrupt)
            && self
                .pitch_class_profile
                .as_ref()
                .is_none_or(|bins| !self.is_corrupt && bins.contains(&255))
            && drdj_proto::valid_phrase_boundaries(&self.phrase_boundaries_ms, self.analyzed_ms)
            && self.analyzed_ms.is_none_or(|ms| {
                ms <= 3_600_000 && self.beat_anchor_ms.is_none_or(|anchor| anchor <= ms)
            })
            && self.bpm.is_finite()
            && (0.0..=240.0).contains(&self.bpm)
            && self
                .beat_anchor_ms
                .is_none_or(|ms| ms <= 3_600_000 && self.bpm >= 40. && !self.is_corrupt)
            && self.gain.is_finite()
            && (MIN_GAIN as f32..=MAX_GAIN as f32).contains(&self.gain)
            && (self.musical_key.is_empty()
                || (1..=12).any(|n| {
                    self.musical_key == format!("{n}A") || self.musical_key == format!("{n}B")
                }))
            && self.waveform_overview.len() <= 4096
            && self.file_path.chars().count() <= 32768
    }
}

#[derive(Debug)]
pub enum AnalyzerError {
    Cancelled,
    IoError(String),
    DecoderError(String),
    UnsupportedFormat(String),
}

impl fmt::Display for AnalyzerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnalyzerError::Cancelled => write!(f, "Operation cancelled"),
            AnalyzerError::IoError(msg) => write!(f, "I/O-Fehler: {msg}"),
            AnalyzerError::DecoderError(msg) => write!(f, "Decoder-Fehler: {msg}"),
            AnalyzerError::UnsupportedFormat(msg) => write!(f, "Format nicht unterstützt: {msg}"),
        }
    }
}

impl std::error::Error for AnalyzerError {}

pub struct AudioAnalyzer;

mod track_energy;
use track_energy::TrackEnergy;

/// Sammelt eine RMS-Hüllkurve des Mono-Mixdowns mit fester Rate (`env_rate`).
struct EnvelopeBuilder {
    hop: u64,
    env_rate: f64,
    bass_filter: tempo_histogram::BassFilter,
    bass_power: f64,
    histograms: tempo_histogram::TempoHistograms,
    acc: f64,
    count: u64,
    values: Vec<f32>,
}

impl EnvelopeBuilder {
    fn new(sample_rate: u32) -> Self {
        let hop = (sample_rate as u64 / ENV_RATE_HZ).max(1);
        Self {
            hop,
            env_rate: sample_rate as f64 / hop as f64,
            bass_filter: tempo_histogram::BassFilter::new(sample_rate),
            bass_power: 0.0,
            histograms: tempo_histogram::TempoHistograms::new(sample_rate as f64 / hop as f64),
            acc: 0.0,
            count: 0,
            values: Vec::new(),
        }
    }

    fn push_frame(&mut self, mono: f32) {
        self.acc += (mono as f64) * (mono as f64);
        let bass = self.bass_filter.sample(f64::from(mono));
        self.bass_power += bass * bass;
        self.count += 1;
        if self.count >= self.hop {
            let level = (self.acc / self.count as f64).sqrt();
            self.values.push(level as f32);
            self.histograms
                .push(level, (self.bass_power / self.count as f64).sqrt());
            self.bass_power = 0.0;
            self.acc = 0.0;
            self.count = 0;
        }
    }
}

/// Sammelt über den ganzen Track ein 12-dimensionales Chroma-Profil (Tonhöhenklassen C..B).
struct ChromaBuilder {
    spectrum: HannSpectrum,
    hz_per_bin: f32,
    buffer: Vec<f32>,
    chroma: [f64; 12],
    phrases: PhraseSpectrum,
}

impl ChromaBuilder {
    fn relative_profile(&self) -> Option<[u8; 12]> {
        let mut peak = 0.0_f64;
        for &energy in &self.chroma {
            if !energy.is_finite() || energy < 0.0 {
                return None;
            }
            peak = peak.max(energy);
        }
        (peak > 0.0).then(|| {
            self.chroma
                .map(|energy| (energy / peak * 255.0).round() as u8)
        })
    }

    fn new(sample_rate: u32) -> Self {
        Self {
            spectrum: HannSpectrum::default(),
            hz_per_bin: sample_rate as f32 / CHROMA_FFT_SIZE as f32,
            buffer: Vec::with_capacity(CHROMA_FFT_SIZE + CHROMA_HOP),
            chroma: [0.0; 12],
            phrases: PhraseSpectrum::new(sample_rate),
        }
    }

    fn push_frame(&mut self, mono: f32) {
        self.buffer.push(mono);
        if self.buffer.len() == CHROMA_FFT_SIZE {
            self.process_block();
            self.buffer.drain(..CHROMA_HOP);
        }
    }

    fn process_block(&mut self) {
        let Some(block) = self.buffer.first_chunk::<CHROMA_FFT_SIZE>() else {
            return;
        };
        let rms = (block.iter().map(|s| s * s).sum::<f32>() / CHROMA_FFT_SIZE as f32).sqrt();
        if rms < CHROMA_SILENCE_RMS {
            self.phrases.push(None);
            return;
        }

        let power = self.spectrum.power(block);
        self.phrases.push(Some(power));
        if let Some(frame) = peak_chroma(power, self.hz_per_bin, KEY_PEAK_CONCENTRATION) {
            for (sum, pitch) in self.chroma.iter_mut().zip(frame) {
                *sum += f64::from(pitch);
            }
        }
    }
}

pub(crate) struct PhraseEvidence {
    pub peaks: Vec<u8>,
    pub boundaries: Vec<u32>,
    pub key: Option<String>,
    pub rhythm: Option<(f32, drdj_proto::DetectedMeter, beat_events::DetectedBeats)>,
}

/// Worker-only analysis of a borrowed, interleaved deck buffer. The same FFT feeds
/// harmonic and structural analysis. A supplied grid skips pulse estimation entirely.
pub(crate) fn loaded_phrase_evidence(
    pcm: &[f32],
    channels: usize,
    rate: u32,
    need_grid: bool,
    cancel: &crate::cancellation::Cancellation,
) -> Result<PhraseEvidence, String> {
    cancel.check()?;
    if channels == 0
        || channels > 32
        || rate == 0
        || pcm.is_empty()
        || !pcm.len().is_multiple_of(channels)
    {
        return Err("Invalid PCM format or non-finite samples".into());
    }
    let frames = pcm.len() / channels;
    let duration = frames as u64 * 1000 / u64::from(rate);
    if !(1..=3_600_000).contains(&duration) {
        return Err("No reliable phrase boundaries.".into());
    }
    let mut chroma = ChromaBuilder::new(rate);
    let mut pulse = need_grid.then(|| EnvelopeBuilder::new(rate));
    let bucket = (rate as usize / 20).max(1);
    let mut peaks = Vec::with_capacity(frames.div_ceil(bucket));
    for window in pcm.chunks(bucket * channels) {
        cancel.check()?;
        let mut peak = 0.0_f32;
        for frame in window.chunks_exact(channels) {
            let mut mono = 0.0_f32;
            for &sample in frame {
                if !sample.is_finite() {
                    return Err("Invalid PCM format or non-finite samples".into());
                }
                mono += sample;
                peak = peak.max(sample.abs());
            }
            mono /= channels as f32;
            chroma.push_frame(mono);
            if let Some(envelope) = &mut pulse {
                envelope.push_frame(mono);
            }
        }
        peaks.push((peak.min(1.) * 255.).round() as u8);
    }
    let mut evidence = PhraseEvidence {
        peaks,
        key: estimate_key(&chroma.chroma),
        boundaries: chroma.phrases.boundaries(),
        rhythm: None,
    };
    if let Some(env) = pulse {
        let onsets = positive_onsets(&env.values, cancel).map_err(|e| e.to_string())?;
        if let Some((bpm, _)) =
            estimate_tempo(&onsets, env.env_rate, cancel, false, Some(&env.histograms))
                .map_err(|e| e.to_string())?
        {
            let beats = beat_events::detect(&onsets, env.env_rate, bpm, duration as u32, cancel)
                .map_err(|e| e.to_string())?;
            let meter = meter::detect(
                &onsets,
                env.env_rate,
                f64::from(bpm),
                beats.as_ref(),
                cancel,
            )
            .map_err(|e| e.to_string())?;
            evidence.rhythm = meter.zip(beats).map(|(meter, beats)| (bpm, meter, beats));
        }
    }
    cancel.check()?;
    Ok(evidence)
}

/// Pearson-Korrelation zweier Chroma-Vektoren; None bei fehlender Varianz.
fn pearson(a: &[f64; 12], b: &[f64; 12]) -> Option<f64> {
    let mean_a = a.iter().sum::<f64>() / 12.0;
    let mean_b = b.iter().sum::<f64>() / 12.0;
    let (mut num, mut var_a, mut var_b) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let x = a[i] - mean_a;
        let y = b[i] - mean_b;
        num += x * y;
        var_a += x * x;
        var_b += y * y;
    }
    let den = (var_a * var_b).sqrt();
    if den <= 1e-12 {
        None
    } else {
        Some(num / den)
    }
}

/// Camelot-Code für Tonika (0 = C) und Modus.
fn camelot(tonic: usize, minor: bool) -> String {
    if minor {
        format!("{}A", CAMELOT_MAJOR[(tonic + 3) % 12])
    } else {
        format!("{}B", CAMELOT_MAJOR[tonic % 12])
    }
}

/// Schätzt die Tonart durch Abgleich mit den 24 rotierten Krumhansl-Kessler-Profilen.
pub(crate) fn estimate_key(chroma: &[f64; 12]) -> Option<String> {
    estimate_key_with_confidence(chroma).map(|(key, _)| key)
}

fn estimate_key_with_confidence(chroma: &[f64; 12]) -> Option<(String, Option<u8>)> {
    let mut best: Option<(f64, usize, bool)> = None;
    let mut runner_up = f64::NEG_INFINITY;

    for tonic in 0..12 {
        for minor in [false, true] {
            let profile = if minor { &KK_MINOR } else { &KK_MAJOR };
            let mut rotated = [0.0_f64; 12];
            for i in 0..12 {
                rotated[i] = profile[(i + 12 - tonic) % 12];
            }
            if let Some(corr) = pearson(chroma, &rotated).filter(|c| c.is_finite()) {
                if best.is_none_or(|(b, _, _)| corr > b) {
                    if let Some((previous, _, _)) = best {
                        runner_up = previous;
                    }
                    best = Some((corr, tonic, minor));
                } else {
                    runner_up = runner_up.max(corr);
                }
            }
        }
    }

    let (corr, tonic, minor) = best?;
    if corr < MIN_KEY_CORRELATION {
        return None;
    }
    // Fraction of the remaining positive correlation range gained over the runner-up.
    // A tied profile retains the original winning key and has no confidence estimate.
    let second = runner_up.max(0.0);
    let best = corr.min(1.0);
    let confidence = (runner_up.is_finite() && best > second)
        .then(|| (100.0 * (best - second) / (1.0 - second)).round() as u8);
    Some((camelot(tonic, minor), confidence))
}

/// Wählt den ersten gültigen Audiotrack, baut den Decoder und bestimmt,
/// wie viele Frames in einen Waveform-Peak einfließen.
fn append_peak(peaks: &mut Vec<u8>, frames_per_peak: &mut u64, peak: u8) {
    peaks.push(peak);
    if peaks.len() == 4096 {
        for i in 0..2048 {
            peaks[i] = peaks[2 * i].max(peaks[2 * i + 1]);
        }
        peaks.truncate(2048);
        *frames_per_peak = frames_per_peak.saturating_mul(2);
    }
}
/// Convert stream timestamps to per-channel PCM frames in the declared sample rate.
fn decoded_length(params: &CodecParameters) -> Option<(u32, u64)> {
    let rate = params.sample_rate.filter(|r| *r > 0)?;
    let base = params.time_base?;
    let frames = (u128::from(params.n_frames?) * u128::from(base.numer) * u128::from(rate))
        .checked_div(u128::from(base.denom))?;
    let frames = u64::try_from(frames).ok().filter(|n| *n > 0)?;
    Some((rate, frames))
}

fn open_decoder(format: &dyn FormatReader) -> Result<(u32, Box<dyn Decoder>, u64), AnalyzerError> {
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| AnalyzerError::DecoderError("Kein gültiger Audiotrack gefunden".into()))?;

    let decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| AnalyzerError::DecoderError(e.to_string()))?;

    // Feste Waveform-Auflösung, wenn die Länge bekannt ist; sonst ca. 20 Peaks pro Sekunde.
    let frames_per_peak = match track.codec_params.n_frames {
        Some(n) if n > 0 => (n / WAVEFORM_BINS).max(1),
        _ => (track.codec_params.sample_rate.unwrap_or(44_100) as u64 / 20).max(1),
    };

    Ok((track.id, decoder, frames_per_peak))
}

/// Linear interpolierter Zugriff auf die Autokorrelation; außerhalb des Bereichs 0.
fn ac_at(ac: &[f64], x: f64) -> f64 {
    if x < 0.0 {
        return 0.0;
    }
    let i = x.floor() as usize;
    if i + 1 >= ac.len() {
        return 0.0;
    }
    let frac = x - i as f64;
    ac[i] * (1.0 - frac) + ac[i + 1] * frac
}

/// Schätzt das Tempo aus einer Energie-Hüllkurve (Onset-Flux + Autokorrelation).
///
/// Ablauf:
/// 1. Log-Kompression der Hüllkurve, positive Differenz = Onset-Stärke
/// 2. Mittelwert abziehen, normierte Autokorrelation für Lags bis 4x der längsten Periode
/// 3. Puls und Wiederholungen gegen Unterteilungen und schwache Tempo-Präferenz abwägen.
#[cfg(test)]
fn estimate_bpm(envelope: &[f32], env_rate: f64) -> Option<f32> {
    estimate_bpm_cancellable(
        envelope,
        env_rate,
        &crate::cancellation::Cancellation::default(),
    )
    .expect("uncancelled BPM estimate")
}
pub(crate) fn estimate_bpm_cancellable(
    envelope: &[f32],
    env_rate: f64,
    cancel: &crate::cancellation::Cancellation,
) -> Result<Option<f32>, AnalyzerError> {
    Ok(estimate_tempo(
        &positive_onsets(envelope, cancel)?,
        env_rate,
        cancel,
        false,
        None,
    )?
    .map(|(bpm, _)| bpm))
}

fn positive_onsets(
    envelope: &[f32],
    cancel: &crate::cancellation::Cancellation,
) -> Result<Vec<f64>, AnalyzerError> {
    let mut previous = envelope
        .first()
        .copied()
        .map_or(0.0, |v| (1.0 + 100.0 * f64::from(v)).ln());
    let mut values = Vec::with_capacity(envelope.len());
    for (index, &v) in envelope.iter().enumerate() {
        if index % 4096 == 0 && cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        let current = (1.0 + 100.0 * f64::from(v)).ln();
        values.push((current - previous).max(0.0));
        previous = current;
    }
    Ok(values)
}

/// Accumulate uncentred products only at nonzero onsets. Correct the two
/// overlapping window sums afterwards to avoid a second track-sized buffer.
fn onset_correlation(
    onsets: &[f64],
    max_lag: usize,
    cancel: &crate::cancellation::Cancellation,
) -> Result<Option<Vec<f64>>, AnalyzerError> {
    let n = onsets.len();
    let total = onsets.iter().sum::<f64>();
    let mean = total / n as f64;
    let mut ac = vec![0.0; max_lag + 1];
    for (i, &amplitude) in onsets.iter().enumerate() {
        if i % 512 == 0 && cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        if amplitude == 0.0 {
            continue;
        }
        let window = &onsets[i..(i + ac.len()).min(n)];
        for (sum, &sample) in ac.iter_mut().zip(window) {
            *sum += amplitude * sample;
        }
    }

    let mut overlap_sum = 2.0 * total;
    for (lag, value) in ac.iter_mut().enumerate() {
        if lag > 0 {
            overlap_sum -= onsets[lag - 1] + onsets[n - lag];
        }
        *value = (*value - mean * overlap_sum) / (n - lag) as f64 + mean * mean;
    }
    let energy = ac[0];
    if !energy.is_finite() || energy <= 1e-12 {
        return Ok(None);
    }
    for value in &mut ac {
        *value /= energy;
    }
    Ok(Some(ac))
}

/// Require energy at the proposed pulse itself. A pulse at half or a third
/// of this interval also repeats at this lag and can mask fast tempi.
fn select_periodic_tempo(ac: &[f64], rate: f64) -> Option<f64> {
    let mut best = None;
    let mut best_score = 0.06;
    for step in (MIN_BPM * 10.0) as u32..=(MAX_BPM * 10.0) as u32 {
        let bpm = f64::from(step) / 10.0;
        let lag = 60.0 * rate / bpm;
        let pulse = ac_at(ac, lag);
        if pulse <= 0.0 {
            continue;
        }
        let repetitions =
            0.5 * ac_at(ac, 2.0 * lag).max(0.0) + 0.25 * ac_at(ac, 4.0 * lag).max(0.0);
        let subdivision = ac_at(ac, lag * 0.5)
            .max(ac_at(ac, lag / 3.0))
            .clamp(0.0, 1.0);
        let octaves = (bpm / PRIOR_BPM).log2() / PRIOR_SIGMA_OCTAVES;
        let prior = 0.8 + 0.2 * (-0.5 * octaves * octaves).exp();
        let score = (pulse + repetitions.min(pulse)) * (1.0 - 0.5 * subdivision) * prior;
        if score > best_score {
            best_score = score;
            best = Some(bpm);
        }
    }
    best
}

fn estimate_tempo(
    positive_onsets: &[f64],
    env_rate: f64,
    cancel: &crate::cancellation::Cancellation,
    include_confidence: bool,
    histograms: Option<&tempo_histogram::TempoHistograms>,
) -> Result<Option<(f32, Option<u8>)>, AnalyzerError> {
    if cancel.is_cancelled() {
        return Err(AnalyzerError::Cancelled);
    }
    let n = positive_onsets.len();
    if !env_rate.is_finite() || env_rate <= 0.0 || (n as f64) < env_rate * MIN_ANALYSIS_SECONDS {
        return Ok(None);
    }

    // One extra sample makes interpolation possible at exactly 40 BPM.
    let max_lag = (4.0 * 60.0 * env_rate / MIN_BPM).ceil() as usize + 1;
    let Some(ac) = onset_correlation(positive_onsets, max_lag.min(n - 1), cancel)? else {
        return Ok(None);
    };
    let Some(best_bpm) = select_periodic_tempo(&ac, env_rate) else {
        return Ok(None);
    };
    let (best_bpm, cap) =
        histograms.map_or((best_bpm, None), |h| h.select(env_rate, &ac, best_bpm));
    let confidence = if include_confidence {
        tempo_confidence(&ac, env_rate, n, best_bpm).map(|p| cap.map_or(p, |limit| p.min(limit)))
    } else {
        None
    };
    Ok(Some((
        ((best_bpm * 10.0).round() / 10.0) as f32,
        confidence,
    )))
}

/// Evidence for the winning tempo, independent of the tempo prior that selected it.
fn tempo_confidence(ac: &[f64], rate: f64, samples: usize, bpm: f64) -> Option<u8> {
    let period = 60.0 * rate / bpm;
    let strength = |lag: f64| {
        if lag < 2.0 || 4.0 * lag > samples as f64 || 2.0 * lag >= (ac.len() - 1) as f64 {
            return None;
        }
        let fundamental = ac_at(ac, lag).clamp(0.0, 1.0);
        let recurrence = ac_at(ac, 2.0 * lag).clamp(0.0, 1.0);
        let midpoint = ac_at(ac, lag * 0.5).clamp(0.0, 1.0);
        let score = (0.75 * fundamental + 0.25 * recurrence) * (1.0 - 0.5 * midpoint);
        score.is_finite().then_some(score)
    };
    let best = strength(period)?;
    if best <= 0.0 {
        return None;
    }
    // Require enough observations for each octave alternative within the supported domain.
    let mut rival = 0.0_f64;
    for octave_bpm in [bpm * 0.5, bpm * 2.0] {
        if (MIN_BPM..=MAX_BPM).contains(&octave_bpm) {
            rival = rival.max(strength(60.0 * rate / octave_bpm)?);
        }
    }
    let same_peak = (period * 0.03).max(1.0);
    for step in (MIN_BPM * 10.0) as u32..=(MAX_BPM * 10.0) as u32 {
        let other = f64::from(step) / 10.0;
        let lag = 60.0 * rate / other;
        if (lag - period).abs() > same_peak {
            if let Some(score) = strength(lag) {
                rival = rival.max(score);
            }
        }
    }
    // Remaining headroom keeps weak periodic evidence weak even without a close rival.
    let confidence = if best > rival {
        (best - rival) / (1.0 - rival)
    } else {
        0.0
    };
    Some((100.0 * confidence).round() as u8)
}

impl AudioAnalyzer {
    #[cfg(test)]
    pub fn analyze_file<P: AsRef<Path>>(path: P) -> Result<TrackAnalysisResult, AnalyzerError> {
        Self::analyze_cancellable(path.as_ref(), &crate::cancellation::Cancellation::default())
    }
    // Only reachable from tests and the optional ml-import analysis path; keep the
    // default (no-feature) build clean without dropping the shared entry point.
    #[cfg_attr(not(any(test, feature = "ml-import")), allow(dead_code))]
    pub(crate) fn analyze_cancellable(
        path_ref: &Path,
        cancel: &crate::cancellation::Cancellation,
    ) -> Result<TrackAnalysisResult, AnalyzerError> {
        #[cfg(all(test, feature = "ml-import"))]
        stem_test::CANCELLABLE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self::analyze_with_progress(path_ref, cancel, |_| {})
    }

    /// Reports the decoded portion of a known source; result acceptance belongs to the caller.
    pub(crate) fn analyze_with_progress(
        path_ref: &Path,
        cancel: &crate::cancellation::Cancellation,
        mut report: impl FnMut(Option<u8>),
    ) -> Result<TrackAnalysisResult, AnalyzerError> {
        if cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        #[cfg(feature = "ml-import")]
        let mut inference =
            crate::import_inference::configured().map(crate::import_inference::Pass::new);
        let path_str = path_ref.to_string_lossy().to_string();

        let opus = crate::opus_audio::is_opus(path_ref).map_err(AnalyzerError::IoError)?;
        let mut warning = false;
        let mut source = if opus {
            None
        } else {
            let (probed, input_warning) = crate::media_input::probe(
                path_ref,
                &MetadataOptions {
                    limit_metadata_bytes: Limit::Maximum(512 * 1024),
                    limit_visual_bytes: Limit::Maximum(0),
                },
            )
            .map_err(|e| AnalyzerError::UnsupportedFormat(e.to_string()))?;
            warning = input_warning.is_some();
            let (track, decoder, frames_per_peak) = open_decoder(probed.format.as_ref())?;
            let length = probed
                .format
                .tracks()
                .iter()
                .find(|t| t.id == track)
                .and_then(|t| decoded_length(&t.codec_params));
            Some((probed.format, track, decoder, frames_per_peak, length))
        };
        let mut frames_per_peak = source.as_ref().map_or(48_000 / 20, |s| s.3);

        let mut peaks: Vec<u8> = Vec::with_capacity(WAVEFORM_BINS as usize + 1);
        let mut block_max: f32 = 0.0;
        let mut frames_in_block: u64 = 0;

        let mut sample_count: u64 = 0;

        // Lautheit (EBU R128) und BPM-Hüllkurve werden mit der Spec des ersten Pakets angelegt.
        // A format change cannot share the existing loudness/envelope state.
        let mut first_spec: Option<SignalSpec> = None;
        let mut meter: Option<EbuR128> = None;
        let mut envelope: Option<EnvelopeBuilder> = None;
        let mut energy = None;
        let mut chroma: Option<ChromaBuilder> = None;

        let mut packet_count: u64 = 0;
        let mut decode_errors: u64 = 0;
        let mut resets: u32 = 0;

        let mut sample_buf: Option<SampleBuffer<f32>> = None;
        let mut current_spec: Option<SignalSpec> = None;

        let mut last_percent = None;
        let mut consume = |spec: SignalSpec, samples: &[f32], length: Option<(u32, u64)>| {
            let channels = spec.channels.count();
            if channels == 0 || spec.rate == 0 || !samples.len().is_multiple_of(channels) {
                return Err(AnalyzerError::DecoderError("Invalid audio format".into()));
            }
            if first_spec.is_none() {
                last_percent = length
                    .filter(|&(rate, total)| rate == spec.rate && total > 0)
                    .map(|_| 0);
                report(last_percent);
                first_spec = Some(spec);
                meter = Some(
                    EbuR128::new(channels as u32, spec.rate, Mode::I | Mode::TRUE_PEAK)
                        .map_err(|e| AnalyzerError::DecoderError(e.to_string()))?,
                );
                envelope = Some(EnvelopeBuilder::new(spec.rate));
                chroma = Some(ChromaBuilder::new(spec.rate));
                energy = Some(TrackEnergy::new(spec.rate));
            }
            if first_spec != Some(spec) {
                return Err(AnalyzerError::DecoderError(
                    "Audio format changed during analysis".into(),
                ));
            }
            #[cfg(feature = "ml-import")]
            if let Some(pass) = inference.as_mut() {
                pass.samples(samples);
            }
            if let Some(m) = meter.as_mut() {
                m.add_frames_f32(samples)
                    .map_err(|e| AnalyzerError::DecoderError(e.to_string()))?;
            }
            for frame in samples.chunks_exact(channels) {
                let mut frame_peak: f32 = 0.0;
                let mut frame_sum: f32 = 0.0;
                for &s in frame {
                    if !s.is_finite() {
                        return Err(AnalyzerError::DecoderError(
                            "Non-finite audio sample".into(),
                        ));
                    }
                    frame_peak = frame_peak.max(s.abs());
                    frame_sum += s;
                }
                sample_count += channels as u64;
                if sample_count > spec.rate as u64 * channels as u64 * 60 * 60 {
                    return Err(AnalyzerError::DecoderError(
                        "Analysis limited to one hour per track".into(),
                    ));
                }
                let mono = frame_sum / channels as f32;
                if let Some(energy) = energy.as_mut() {
                    energy.push(mono, frame_peak);
                }
                if let Some(env) = envelope.as_mut() {
                    env.push_frame(mono);
                }
                if let Some(ch) = chroma.as_mut() {
                    ch.push_frame(mono);
                }
                block_max = block_max.max(frame_peak);
                frames_in_block += 1;
                if frames_in_block >= frames_per_peak {
                    append_peak(
                        &mut peaks,
                        &mut frames_per_peak,
                        (block_max.clamp(0.0, 1.0) * 255.0) as u8,
                    );
                    block_max = 0.0;
                    frames_in_block = 0;
                }
            }
            let decoded_frames = sample_count / channels as u64;
            let percent = length
                .filter(|&(rate, total)| rate == spec.rate && decoded_frames <= total && total > 0)
                .map(|(_, total)| (100 * decoded_frames / total).min(99) as u8);
            if percent != last_percent {
                report(percent);
                last_percent = percent;
            }
            Ok(())
        };

        if opus {
            let result = crate::opus_audio::decode_stream_with_length(
                path_ref,
                cancel,
                |channels, rate, samples, length| {
                    let layout = if channels == 1 {
                        Channels::FRONT_LEFT
                    } else {
                        Channels::FRONT_LEFT | Channels::FRONT_RIGHT
                    };
                    consume(
                        SignalSpec::new(rate, layout),
                        samples,
                        length.map(|n| (rate, n)),
                    )
                    .map(|()| false)
                    .map_err(|e| e.to_string())
                },
            );
            if cancel.is_cancelled() {
                return Err(AnalyzerError::Cancelled);
            }
            result.map_err(AnalyzerError::DecoderError)?;
        } else if let Some((format, track_id, decoder, _, length)) = source.as_mut() {
            loop {
                if cancel.is_cancelled() {
                    return Err(AnalyzerError::Cancelled);
                }
                let packet = match format.next_packet() {
                    Ok(packet) => packet,
                    // Reguläres Dateiende wird von Symphonia als UnexpectedEof gemeldet.
                    Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => break,
                    // Track-Liste hat sich geändert: Decoder komplett neu aufbauen.
                    Err(Error::ResetRequired) => {
                        resets += 1;
                        if resets > MAX_RESETS {
                            return Err(AnalyzerError::DecoderError(
                                "Zu viele Stream-Resets, Datei vermutlich defekt".into(),
                            ));
                        }
                        let (id, dec, _) = open_decoder(format.as_ref())?;
                        *length = None;
                        *track_id = id;
                        *decoder = dec;
                        sample_buf = None;
                        current_spec = None;
                        continue;
                    }
                    // Alle übrigen I/O-Fehler sind echte Fehler und kein Dateiende.
                    Err(Error::IoError(e)) => return Err(AnalyzerError::IoError(e.to_string())),
                    Err(e) => return Err(AnalyzerError::DecoderError(e.to_string())),
                };

                if packet.track_id() != *track_id {
                    continue;
                }
                packet_count += 1;

                match decoder.decode(&packet) {
                    Ok(decoded) => {
                        let spec = *decoded.spec();
                        let channels = spec.channels.count().max(1);
                        let needed = decoded.capacity() * channels;

                        // Puffer neu anlegen, wenn sich Spec ändert oder er zu klein ist.
                        let must_realloc = current_spec != Some(spec)
                            || sample_buf.as_ref().is_none_or(|b| b.capacity() < needed);
                        if must_realloc {
                            sample_buf =
                                Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
                            current_spec = Some(spec);
                        }

                        if let Some(buf) = sample_buf.as_mut() {
                            buf.copy_interleaved_ref(decoded);
                            consume(spec, buf.samples(), *length)?;
                        }
                    }
                    Err(Error::DecodeError(_)) => {
                        decode_errors += 1;
                        continue;
                    }
                    Err(e) => return Err(AnalyzerError::DecoderError(e.to_string())),
                }
            }
        }

        // Letzten, unvollständigen Block nicht verlieren.
        if frames_in_block > 0 {
            append_peak(
                &mut peaks,
                &mut frames_per_peak,
                (block_max.clamp(0.0, 1.0) * 255.0) as u8,
            );
        }

        // Silence has no integrated loudness; actual measurement failures propagate.
        let calculated_gain = if let Some(m) = meter.as_ref() {
            let lufs = m
                .loudness_global()
                .map_err(|e| AnalyzerError::DecoderError(e.to_string()))?;
            if lufs == f64::NEG_INFINITY {
                1.0
            } else {
                if !lufs.is_finite() {
                    return Err(AnalyzerError::DecoderError(
                        "Invalid integrated loudness".into(),
                    ));
                }
                let mut gain = 10f64.powf((TARGET_LUFS - lufs) / 20.0);

                // Clipping-Schutz: Gain so begrenzen, dass der True Peak 0 dBFS nicht überschreitet.
                let mut true_peak = 0.0_f64;
                for ch in 0..m.channels() {
                    let peak = m
                        .true_peak(ch)
                        .map_err(|e| AnalyzerError::DecoderError(e.to_string()))?;
                    if !peak.is_finite() || peak < 0.0 {
                        return Err(AnalyzerError::DecoderError("Invalid true peak".into()));
                    }
                    true_peak = true_peak.max(peak);
                }
                if true_peak > 0.0 {
                    gain = gain.min(1.0 / true_peak);
                }
                gain
            }
        } else {
            1.0
        };

        // Tempo aus der gesammelten Hüllkurve schätzen; 0.0 = nicht bestimmbar.
        let (onsets, env_rate, histograms) = match envelope {
            Some(e) => (
                positive_onsets(&e.values, cancel)?,
                e.env_rate,
                Some(e.histograms),
            ),
            None => (Vec::new(), 0.0, None),
        };
        let (bpm, bpm_confidence_percent) =
            estimate_tempo(&onsets, env_rate, cancel, true, histograms.as_ref())?
                .unwrap_or_default();

        // Tonart aus dem gesammelten Chroma-Profil schätzen; leer = nicht bestimmbar.
        let (musical_key, key_confidence_percent) = chroma
            .as_ref()
            .and_then(|c| estimate_key_with_confidence(&c.chroma))
            .unwrap_or_default();

        let error_ratio = if packet_count > 0 {
            decode_errors as f64 / packet_count as f64
        } else {
            0.0
        };
        let is_corrupt = sample_count == 0 || warning || error_ratio > CORRUPT_ERROR_RATIO;

        #[cfg(feature = "ml-import")]
        if let (Some(pass), Some(spec)) = (inference, first_spec) {
            if !is_corrupt && !peaks.is_empty() {
                if let Err(error) = pass.finish(spec, &peaks, cancel) {
                    log::warn!("Optional import inference skipped: {error}");
                }
            }
        }
        if cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        let analyzed_ms = first_spec.and_then(|s| {
            u32::try_from(sample_count * 1000 / (u64::from(s.rate) * s.channels.count() as u64))
                .ok()
        });
        #[cfg(feature = "ml-import")]
        let proposal = analyzed_ms
            .filter(|_| !is_corrupt)
            .and_then(|ms| crate::import_inference::beat_proposal(path_ref, ms, cancel));
        #[cfg(not(feature = "ml-import"))]
        let proposal: Option<(f32, u32)> = None;
        let bpm = proposal.map_or(bpm, |p| p.0);
        let detected_beats = if let Some(end_ms) = analyzed_ms.filter(|_| !is_corrupt) {
            beat_events::detect(&onsets, env_rate, bpm, end_ms, cancel)?
        } else {
            None
        };
        let detected_meter = if !is_corrupt {
            meter::detect(
                &onsets,
                env_rate,
                f64::from(bpm),
                detected_beats.as_ref(),
                cancel,
            )?
        } else {
            None
        };
        if cancel.is_cancelled() {
            return Err(AnalyzerError::Cancelled);
        }
        let energy = energy.filter(|_| !is_corrupt).and_then(TrackEnergy::levels);
        Ok(TrackAnalysisResult {
            file_path: path_str,
            bpm,
            detected_beats,
            detected_meter,
            bpm_confidence_percent: bpm_confidence_percent
                .filter(|_| !is_corrupt && proposal.is_none()),
            beat_anchor_ms: proposal.map(|p| p.1),
            analyzed_ms,
            estimated_energy: energy.map(|(level, _)| level),
            energy_percent: energy.map(|(_, percent)| percent),
            analyzed_at: Some(chrono::Utc::now().timestamp()),
            pitch_class_profile: chroma
                .as_ref()
                .filter(|_| !is_corrupt)
                .and_then(ChromaBuilder::relative_profile),
            phrase_boundaries_ms: chroma
                .filter(|_| !is_corrupt)
                .map_or_else(Vec::new, |c| c.phrases.boundaries()),
            musical_key,
            key_confidence_percent: key_confidence_percent.filter(|_| !is_corrupt),
            gain: calculated_gain.clamp(MIN_GAIN, MAX_GAIN) as f32,
            waveform_overview: peaks,
            is_corrupt,
        })
    }
}

#[cfg(all(test, feature = "ml-import"))]
pub(crate) mod stem_test {
    use std::{process::Command, sync::atomic::AtomicUsize};

    pub(crate) static CANCELLABLE_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub(crate) const CHILD: &str = "DRDJ_H1_01_TEST";

    #[derive(Debug)]
    pub(crate) enum Config {
        ModelsOnly,
        Standard,
        A2,
        Beat,
    }

    // A2 is a process-wide LazyLock. Isolate both its first access and the
    // worker counters from other tests, without changing the parent's environment.
    pub(crate) fn run_isolated(name: &str, config: Config) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
            .env("DRDJ_STEM_MODELS", root)
            .env_remove("DRDJ_STEM_CACHE")
            .env_remove("DRDJ_STEM_CACHE_MIB")
            .env_remove("DRDJ_ORT_LIBRARY")
            .env_remove("DRDJ_ML_IMPORT_CACHE")
            .env_remove("DRDJ_ML_FIXTURE")
            .env_remove("DRDJ_BEAT_MODELS");
        if !matches!(config, Config::ModelsOnly) {
            // Absolute settings reach the real cache writer. No weights or
            // runtime are installed, so a Prepare request must report failure.
            child
                .env("DRDJ_STEM_CACHE", root.join("stems"))
                .env("DRDJ_ORT_LIBRARY", root.join("missing-runtime"));
        }
        match config {
            Config::A2 => {
                child
                    .env("DRDJ_ML_IMPORT_CACHE", root.join("a2"))
                    .env("DRDJ_ML_FIXTURE", root.join("missing.onnx"));
            }
            Config::Beat => {
                child.env("DRDJ_BEAT_MODELS", root.join("beats"));
            }
            Config::ModelsOnly | Config::Standard => {}
        }
        let result = child.output().unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{config:?}: {stdout}{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "ml-import")]
    #[test]
    fn only_explicit_prepare_starts_a_stem_job() {
        if std::env::var_os(stem_test::CHILD).is_none() {
            stem_test::run_isolated(
                "audio_analyzer::tests::only_explicit_prepare_starts_a_stem_job",
                stem_test::Config::Standard,
            );
            return;
        }
        crate::controller::tests::check_explicit_stem_preparation();
    }

    #[cfg(feature = "ml-import")]
    #[test]
    fn a2_and_beat_imports_still_analyze_without_stem_jobs() {
        if std::env::var_os(stem_test::CHILD).is_none() {
            for config in [stem_test::Config::A2, stem_test::Config::Beat] {
                stem_test::run_isolated(
                    "audio_analyzer::tests::a2_and_beat_imports_still_analyze_without_stem_jobs",
                    config,
                );
            }
            return;
        }

        let file = crate::test_support::wav_file(8192, 48_000);
        let batch = crate::library::inspect_paths(vec![file.path().into()]);
        assert_eq!(
            stem_test::CANCELLABLE_CALLS.load(std::sync::atomic::Ordering::Relaxed),
            1
        );
        let analysis = batch.metadata[0].1.analysis.as_ref().unwrap();
        assert!(analysis.validate() && !analysis.is_corrupt);
        crate::controller::tests::assert_no_stem_jobs();
    }

    #[test]
    fn old_analysis_and_bounded_phrase_times_validate() {
        let mut analysis: TrackAnalysisResult = serde_json::from_str(r#"{"file_path":"old","bpm":120,"gain":1,"musical_key":"","waveform_overview":[],"is_corrupt":false}"#).unwrap();
        assert!(analysis.validate() && analysis.phrase_boundaries_ms.is_empty());
        analysis.analyzed_ms = Some(20_000);
        analysis.phrase_boundaries_ms = vec![2000, 9000];
        assert!(analysis.validate());
        for invalid in [vec![0], vec![2000, 2000], vec![20_000], (1..=8).collect()] {
            analysis.phrase_boundaries_ms = invalid;
            assert!(!analysis.validate());
        }
    }
    /// Compare chronological internal boundaries with annotator 1's SALAMI
    /// uppercase segments, matching each boundary at most once within 3 s.
    #[test]
    #[ignore = "requires DRDJ_PHRASE_FILES audio path list and adjacent SALAMI .txt references"]
    fn score_recorded_phrase_boundaries() {
        let files = std::env::var_os("DRDJ_PHRASE_FILES").unwrap();
        for path in std::env::split_paths(&files) {
            let a = AudioAnalyzer::analyze_file(&path).unwrap();
            assert!(a.validate() && !a.is_corrupt);
            let duration = a.analyzed_ms.unwrap();
            let internal = |ms: &u64| *ms > 3000 && *ms + 3000 < u64::from(duration);
            let text = std::fs::read_to_string(path.with_extension("txt")).unwrap();
            let mut reference: Vec<_> = text
                .lines()
                .map(|line| {
                    (line
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .parse::<f64>()
                        .unwrap()
                        * 1000.)
                        .round() as u64
                })
                .filter(internal)
                .collect();
            reference.dedup();
            assert!(!reference.is_empty());
            for (method, boundaries) in [
                ("amplitude", &[][..]),
                ("spectral", a.phrase_boundaries_ms.as_slice()),
            ] {
                let predicted: Vec<_> =
                    drdjpro_ui_spike::preparation::phrases::detect_with_boundaries(
                        &a.waveform_overview,
                        duration.into(),
                        a.bpm,
                        a.beat_anchor_ms,
                        boundaries,
                    )
                    .into_iter()
                    .map(|v| v.0)
                    .filter(internal)
                    .collect();
                let mut remaining = predicted.iter().copied().peekable();
                let mut hits = 0;
                for &ms in &reference {
                    while remaining.next_if(|p| *p + 3000 < ms).is_some() {}
                    hits += usize::from(remaining.next_if(|p| *p <= ms + 3000).is_some());
                }
                eprintln!(
                    "{:?} {method}: hits={hits} proposed={} reference={}",
                    path.file_stem().unwrap(),
                    predicted.len(),
                    reference.len()
                );
            }
        }
    }
    /// Use exactly the same decoded excerpt for the classical and neural comparison.
    #[test]
    #[ignore = "requires DRDJ_BEAT_EVAL_FILES path list of annotated audio excerpts"]
    fn report_classical_bpm_for_beat_evaluation() {
        let files = std::env::var_os("DRDJ_BEAT_EVAL_FILES").expect("set DRDJ_BEAT_EVAL_FILES");
        let paths: Vec<_> = std::env::split_paths(&files).collect();
        assert!(!paths.is_empty());
        for path in paths {
            let result = AudioAnalyzer::analyze_file(&path).unwrap();
            assert!(result.validate() && !result.is_corrupt);
            eprintln!(
                "classical {:?} BPM {}",
                path.file_name().unwrap(),
                result.bpm
            );
        }
    }

    #[test]
    fn analyzer_supports_library_formats_including_mono_and_stereo_opus() {
        let mut paths: Vec<_> = [
            "tone-9s.mp3",
            "format-aac.m4a",
            "format-alac.m4a",
            "format-flac.flac",
            "format-aiff.aiff",
            "format-vorbis.ogg",
            "format-opus.opus",
            "format-opus-mono.opus",
        ]
        .into_iter()
        .map(|name| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(name)
        })
        .collect();
        if let Some(path) = std::env::var_os("DRDJ_ANALYSIS_TEST_FILE") {
            paths.push(path.into());
        }
        for path in paths {
            let name = path.file_name().unwrap().to_string_lossy();
            let result =
                AudioAnalyzer::analyze_file(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(result.validate(), "{name}");
            assert!(!result.is_corrupt, "{name}");
            assert!(!result.waveform_overview.is_empty(), "{name}");
        }
    }

    #[test]
    fn opus_analysis_has_peaks_and_rejects_cancellation_and_truncation() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/format-opus.opus");
        let result = AudioAnalyzer::analyze_file(&path).unwrap();
        assert!(result.waveform_overview.iter().any(|&p| p > 0));
        let cancel = crate::cancellation::Cancellation::default();
        cancel.request();
        assert!(matches!(
            AudioAnalyzer::analyze_cancellable(&path, &cancel),
            Err(AnalyzerError::Cancelled)
        ));
        let truncated = tempfile::Builder::new().suffix(".opus").tempfile().unwrap();
        let mut bytes = std::fs::read(path).unwrap();
        bytes.truncate(bytes.len() / 2);
        std::fs::write(truncated.path(), bytes).unwrap();
        assert!(AudioAnalyzer::analyze_file(truncated.path()).is_err());
    }

    #[test]
    fn adaptive_waveform_stays_bounded_and_retains_peaks() {
        let mut peaks = Vec::new();
        let mut frames = 100;
        append_peak(&mut peaks, &mut frames, 255);
        for _ in 0..20_000 {
            append_peak(&mut peaks, &mut frames, 0);
            assert!(peaks.len() < 4096);
        }
        assert_eq!(peaks[0], 255);
        assert!(frames > 100);
    }
    #[test]
    fn existing_mp3_fixture_produces_valid_estimates_without_modifying_the_file() {
        let path = crate::test_support::fixture();
        let before = std::fs::read(&path).unwrap();
        let result = AudioAnalyzer::analyze_file(&path).unwrap();
        assert!(result.validate());
        assert!(!result.is_corrupt);
        assert!(!result.waveform_overview.is_empty());
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
    fn silence_file() -> tempfile::NamedTempFile {
        let mut file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
        let samples = 48_000u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&48_000u32.to_le_bytes());
        bytes.extend_from_slice(&96_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(samples * 2).to_le_bytes());
        bytes.resize(bytes.len() + samples as usize * 2, 0);
        std::io::Write::write_all(&mut file, &bytes).unwrap();
        file
    }
    #[test]
    fn wav_and_trimmed_opus_report_decoded_progress_before_acceptance() {
        let wav = silence_file();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for path in [
            wav.path().to_owned(),
            fixtures.join("format-opus.opus"),
            fixtures.join("format-opus-mono.opus"),
        ] {
            let mut observed = Vec::new();
            let cancel = crate::cancellation::Cancellation::default();
            AudioAnalyzer::analyze_with_progress(&path, &cancel, |progress| {
                observed.push(progress);
            })
            .unwrap();
            assert_eq!(observed.first(), Some(&Some(0)), "{path:?}");
            assert_eq!(observed.last(), Some(&Some(99)), "{path:?}");
            assert!(observed.len() > 2 && observed.windows(2).all(|p| p[0] < p[1]));
        }
    }

    #[test]
    fn real_silence_decode_has_honest_unknown_estimates_and_bounded_waveform() {
        let file = silence_file();
        let result = AudioAnalyzer::analyze_file(file.path()).unwrap();
        assert!(result.validate());
        assert_eq!(result.bpm, 0.);
        assert!(result.musical_key.is_empty());
        assert_eq!(result.gain, 1.);
        assert!(!result.is_corrupt);
        assert!(!result.waveform_overview.is_empty());
        assert!(result.waveform_overview.iter().all(|p| *p == 0));
    }
    #[test]
    fn cancelled_analysis_and_invalid_inputs_are_explicit_errors() {
        let file = silence_file();
        let cancel = crate::cancellation::Cancellation::default();
        cancel.request();
        assert!(matches!(
            AudioAnalyzer::analyze_cancellable(file.path(), &cancel),
            Err(AnalyzerError::Cancelled)
        ));
        assert!(AudioAnalyzer::analyze_file(file.path().with_extension("missing")).is_err());
        let invalid = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
        std::fs::write(invalid.path(), b"not audio").unwrap();
        assert!(AudioAnalyzer::analyze_file(invalid.path()).is_err());
        assert!(matches!(
            estimate_bpm_cancellable(&vec![0.; 2000], 200., &cancel),
            Err(AnalyzerError::Cancelled)
        ));
    }
    #[test]
    fn persisted_analysis_rejects_invalid_values_and_unknown_fields() {
        let mut value = AudioAnalyzer::analyze_file(silence_file().path()).unwrap();
        assert_eq!(value.estimated_energy, Some(1));
        for invalid in [0, 11] {
            value.estimated_energy = Some(invalid);
            assert!(!value.validate());
        }
        value.estimated_energy = None;
        value.energy_percent = None;
        assert!(value.validate());
        let json = serde_json::to_value(&value).unwrap();
        assert!(json.get("estimated_energy").is_none());
        let mut invalid = json.clone();
        invalid["unknown"] = true.into();
        assert!(serde_json::from_value::<TrackAnalysisResult>(invalid).is_err());
        value.bpm = f32::NAN;
        assert!(!value.validate());
        value.bpm = 120.;
        value.gain = 0.;
        assert!(!value.validate());
        value.gain = 1.;
        value.musical_key = "13A".into();
        assert!(!value.validate());
        value.musical_key.clear();
        value.waveform_overview = vec![0; 4097];
        assert!(!value.validate());
    }

    /// Synthetische Hüllkurve: Basispegel mit kurzen Pulsen im Abstand der BPM-Periode.
    fn click_envelope(bpm: f64, seconds: f64, env_rate: f64) -> Vec<f32> {
        let n = (seconds * env_rate) as usize;
        let period = 60.0 * env_rate / bpm;
        let mut env = vec![0.02_f32; n];
        let mut k = 0.0;
        loop {
            let idx = (k * period).round() as usize;
            if idx + 3 >= n {
                break;
            }
            env[idx] = 0.8;
            env[idx + 1] = 0.4;
            env[idx + 2] = 0.2;
            k += 1.0;
        }
        env
    }

    #[test]
    fn detects_120_bpm() {
        let env = click_envelope(120.0, 30.0, 200.0);
        let bpm = estimate_bpm(&env, 200.0).expect("BPM erwartet");
        assert!((bpm - 120.0).abs() < 1.0, "erkannt: {bpm}");
    }

    #[test]
    fn detects_128_bpm() {
        let env = click_envelope(128.0, 30.0, 200.0);
        let bpm = estimate_bpm(&env, 200.0).expect("BPM erwartet");
        assert!((bpm - 128.0).abs() < 1.0, "erkannt: {bpm}");
    }

    #[test]
    fn silence_has_no_bpm() {
        let env = vec![0.0_f32; 200 * 30];
        assert!(estimate_bpm(&env, 200.0).is_none());
    }

    #[test]
    fn too_short_has_no_bpm() {
        let env = click_envelope(120.0, 3.0, 200.0);
        assert!(estimate_bpm(&env, 200.0).is_none());
    }

    /// Chroma-Vektor, der exakt dem rotierten Tonartprofil entspricht.
    fn profile_chroma(profile: &[f64; 12], tonic: usize) -> [f64; 12] {
        let mut c = [0.0; 12];
        for i in 0..12 {
            c[i] = profile[(i + 12 - tonic) % 12];
        }
        c
    }

    #[test]
    fn camelot_mapping_is_correct() {
        assert_eq!(camelot(0, false), "8B"); // C-Dur
        assert_eq!(camelot(9, true), "8A"); // a-Moll
        assert_eq!(camelot(2, false), "10B"); // D-Dur
        assert_eq!(camelot(7, false), "9B"); // G-Dur
        assert_eq!(camelot(4, true), "9A"); // e-Moll
        assert_eq!(camelot(5, true), "4A"); // f-Moll
    }

    #[test]
    fn detects_key_from_profile() {
        assert_eq!(
            estimate_key(&profile_chroma(&KK_MAJOR, 0)).as_deref(),
            Some("8B")
        );
        assert_eq!(
            estimate_key(&profile_chroma(&KK_MAJOR, 2)).as_deref(),
            Some("10B")
        );
        assert_eq!(
            estimate_key(&profile_chroma(&KK_MINOR, 9)).as_deref(),
            Some("8A")
        );
        assert_eq!(
            estimate_key(&profile_chroma(&KK_MINOR, 5)).as_deref(),
            Some("4A")
        );
    }

    #[test]
    fn flat_chroma_has_no_key() {
        assert!(estimate_key(&[1.0; 12]).is_none());
    }

    #[test]
    fn global_chroma_rejects_broadband_impulses_across_rates() {
        for rate in [4_000, 22_050, 44_100, 48_000, 96_000] {
            let mut builder = ChromaBuilder::new(rate);
            for i in 0..4 * CHROMA_FFT_SIZE {
                builder.push_frame(if i % CHROMA_FFT_SIZE == CHROMA_HOP / 2 {
                    1.
                } else {
                    0.
                });
            }
            assert_eq!(estimate_key(&builder.chroma), None, "{rate} Hz");
        }
    }

    #[test]
    fn global_chroma_preserves_quiet_major_and_minor_cadences() {
        let rate = 44_100;
        // I–IV–V–I and i–iv–V–i, with a softer third and a second harmonic.
        for (root, third, sub_third, key) in [(60, 4, 4, "8B"), (57, 3, 3, "8A")] {
            let mut builder = ChromaBuilder::new(rate);
            for (step, middle, beats) in
                [(0, third, 2), (5, sub_third, 1), (7, 4, 1), (0, third, 2)]
            {
                let hz = [0, middle, 7].map(|interval| {
                    440. * 2_f64.powf(f64::from(root + step + interval - 69) / 12.)
                });
                for n in 0..beats * CHROMA_FFT_SIZE {
                    let phase = std::f64::consts::TAU * n as f64 / f64::from(rate);
                    let sample: f64 = hz
                        .iter()
                        .zip([1., 0.55, 0.8])
                        .map(|(f, gain)| gain * ((phase * f).sin() + 0.15 * (2. * phase * f).sin()))
                        .sum();
                    builder.push_frame((0.006 * sample) as f32);
                }
            }
            assert_eq!(estimate_key(&builder.chroma).as_deref(), Some(key));
        }
    }

    #[test]
    fn chroma_builder_finds_c_major_triad() {
        let sample_rate = 44_100_u32;
        let mut builder = ChromaBuilder::new(sample_rate);
        let freqs = [261.63_f64, 329.63, 392.00]; // C4, E4, G4
        for n in 0..(sample_rate as usize * 6) {
            let t = n as f64 / sample_rate as f64;
            let s: f64 = freqs
                .iter()
                .map(|f| (2.0 * std::f64::consts::PI * f * t).sin())
                .sum::<f64>()
                / 3.0;
            builder.push_frame(s as f32 * 0.5);
        }

        let mut idx: Vec<usize> = (0..12).collect();
        idx.sort_by(|&a, &b| builder.chroma[b].partial_cmp(&builder.chroma[a]).unwrap());
        let mut top3 = idx[..3].to_vec();
        top3.sort();
        assert_eq!(top3, vec![0, 4, 7], "Chroma: {:?}", builder.chroma);
    }
}
