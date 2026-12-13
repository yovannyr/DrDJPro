use crate::{
    audio_analyzer::beat_events::DetectedBeats, beatgrid::BeatGrid, cancellation::Cancellation,
};
use rustfft::{num_complex::Complex32, FftPlanner};
use std::sync::Arc;

pub(super) const H: usize = 224;
pub(super) const WAVE: usize = 72;
const ROWS: usize = H - WAVE;
const BANDS: [f32; 8] = [20., 60., 250., 500., 2000., 4000., 6000., 20000.];
const COLORS: [[u8; 3]; 7] = [
    [74, 94, 255],
    [53, 164, 255],
    [49, 218, 198],
    [92, 211, 97],
    [244, 211, 58],
    [255, 139, 43],
    [255, 74, 60],
];

pub(super) struct Input {
    pub pcm: Arc<Vec<f32>>,
    pub detail: Option<Arc<crate::waveform::DetailPeaks>>,
    pub channels: usize,
    pub rate: u32,
    pub start: usize,
    pub end: usize,
    pub width: usize,
    pub fft: usize,
    pub live_position: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Style {
    pub palette: i32,
    pub beats: bool,
    pub bars: bool,
    pub phrases: bool,
}

#[derive(Default)]
pub(super) struct Overlay {
    pub grid: Option<BeatGrid>,
    pub beats: Option<DetectedBeats>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Level {
    pub peak: f32,
    pub rms: f32,
    pub band: Option<usize>,
    pub energy: [f32; 7],
}

/// Preserve the measured data for palette and grid changes. The intensity
/// cache uses one byte per pixel over the displayed -90 to 0 dB range.
pub(super) struct Plot {
    pub width: usize,
    pub rate: u32,
    pub start: usize,
    pub end: usize,
    pub levels: Vec<Level>,
    pub live_position: Option<f64>,
    pub intensity: Vec<u8>,
}

pub(super) struct Frame {
    pub image: Vec<u8>,
    pub style: Style,
    pub data: Arc<Plot>,
}

impl std::ops::Deref for Frame {
    type Target = Plot;

    fn deref(&self) -> &Plot {
        &self.data
    }
}

fn band_at(hz: f32) -> usize {
    BANDS.partition_point(|&v| v <= hz).saturating_sub(1).min(6)
}

fn row_hz(row: f32) -> f32 {
    20. * 1000f32.powf(1. - row / ROWS as f32)
}

fn color(p: i32, band: usize, value: f32) -> [u8; 3] {
    let t = value.clamp(0., 1.);
    let shade = |x: f32| (255. * x.clamp(0., 1.)).round() as u8;
    match p {
        1 => COLORS[band].map(|v| (v as f32 * t) as u8),
        2 => [shade(t * t), shade(t.sqrt()), shade((1. - t) * t)],
        3 => {
            let base = COLORS[(band + 2) % 7];
            base.map(|v| shade((v as f32 / 255.).sqrt() * t))
        }
        4 => {
            let base = [[32, 100, 255], [240, 132, 52], [230, 235, 246]][(band / 3).min(2)];
            base.map(|v| shade(v as f32 / 255. * t))
        }
        5 => [
            shade(t * 2.),
            shade((t - 0.35) * 1.8),
            shade((t - 0.7) * 3.),
        ],
        6 => [shade(t * 0.45), shade(t), shade(t.sqrt())],
        7 => [shade(t); 3],
        _ => [
            shade((0.2 + band as f32 * 0.09) * t),
            shade(t * 0.83),
            shade(t * (1. - band as f32 * 0.07)),
        ],
    }
}
fn pixel(bytes: &mut [u8], w: usize, x: usize, y: usize, c: [u8; 3]) {
    let pos = (y * w + x) * 3;
    bytes[pos..pos + 3].copy_from_slice(&c);
}
fn db_level(power: f32) -> f32 {
    ((10. * power.max(1e-9).log10() + 90.) / 90.).clamp(0., 1.)
}
impl Plot {
    pub fn paint(self: &Arc<Self>, style: Style, overlay: Overlay) -> Frame {
        let w = self.width;
        let mut image = vec![0; H * w * 3];
        let palette = style.palette;
        if self.live_position.is_some() {
            for (x, &value) in self.intensity.iter().enumerate() {
                let hz = 20. * 1000f32.powf(x as f32 / (w - 1) as f32);
                let rgb = color(palette, band_at(hz), f32::from(value) / 255.);
                let height = (usize::from(value) * H).div_ceil(255);
                for y in H - height..H {
                    pixel(&mut image, w, x, y, rgb);
                }
            }
        } else {
            let lut: [[[u8; 3]; 256]; 7] = std::array::from_fn(|b| {
                std::array::from_fn(|i| color(palette, b, i as f32 / 255.))
            });
            for (x, level) in self.levels.iter().enumerate() {
                let gain = if palette == 2 {
                    level.rms.sqrt().min(1.)
                } else {
                    1.
                };
                let colors = &lut[level.band.unwrap_or(3)];
                for y in 0..WAVE {
                    let distance = ((2 * y + 1) as f32 / WAVE as f32 - 1.).abs();
                    let value = if distance <= level.rms {
                        255.
                    } else if distance <= level.peak {
                        161.
                    } else {
                        15.
                    };
                    pixel(&mut image, w, x, y, colors[(value * gain) as usize]);
                }
            }
            for (y, row) in self.intensity.chunks_exact(w).enumerate() {
                let colors = &lut[band_at(row_hz(y as f32 + 0.5))];
                for (x, &value) in row.iter().enumerate() {
                    pixel(&mut image, w, x, WAVE + y, colors[usize::from(value)]);
                }
            }
            if style.beats || style.bars || style.phrases {
                let marks = super::markers::columns(
                    overlay.grid,
                    overlay.beats.as_ref(),
                    self.start,
                    self.end,
                    self.rate,
                    w,
                );
                for (x, mark) in marks.into_iter().enumerate() {
                    let (height, rgb) = match mark {
                        4 if style.phrases => (22, [240, 177, 70]),
                        3..=4 if style.bars => (13, [205, 207, 220]),
                        1 if style.beats => (5, [85, 216, 197]),
                        2..=4 if style.beats => (4, [100, 133, 173]),
                        _ => continue,
                    };
                    for y in WAVE - height..WAVE {
                        pixel(&mut image, w, x, y, rgb);
                    }
                }
            }
        }
        Frame {
            image,
            style,
            data: Arc::clone(self),
        }
    }
}

pub(super) fn spectrum(
    pcm: Vec<f32>,
    channels: usize,
    rate: u32,
    fft: usize,
    width: usize,
    position: f64,
    style: Style,
) -> Result<Frame, String> {
    let input = Input {
        start: 0,
        end: pcm.len() / channels.max(1),
        pcm: Arc::new(pcm),
        detail: None,
        channels,
        rate,
        width,
        fft,
        live_position: Some(position),
    };
    analyze(input, style, Overlay::default(), &Cancellation::default())
}

pub(super) fn analyze(
    input: Input,
    style: Style,
    overlay: Overlay,
    cancel: &Cancellation,
) -> Result<Frame, String> {
    let Input {
        pcm,
        detail,
        channels,
        rate,
        start,
        end,
        width,
        fft: n,
        live_position,
    } = input;
    let frames = pcm.len() / channels.max(1);
    let span = end.saturating_sub(start);
    if channels == 0 || rate == 0 || span == 0 || end > frames {
        return Err("Load a track first".into());
    }
    let live = live_position.is_some();
    let columns = if live { 1 } else { width };
    let mut intensity = vec![0; if live { width } else { width * ROWS }];
    let mut levels = Vec::with_capacity(columns);
    // At most four configured FFT plans. Workers share plans without holding a lock during transforms.
    static PLANNER: std::sync::OnceLock<std::sync::Mutex<FftPlanner<f32>>> =
        std::sync::OnceLock::new();
    let fft = PLANNER
        .get_or_init(|| std::sync::Mutex::new(FftPlanner::new()))
        .lock()
        .map_err(|_| "Waveform analysis unavailable.")?
        .plan_fft_forward(n);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut work = vec![Complex32::default(); n];
    let window = (0..n)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())
        .collect::<Vec<_>>();
    let scale = (2. / window.iter().sum::<f32>()).powi(2) / channels as f32;
    let bins = n / 2 + 1;
    let mut powers = vec![0.; bins];
    let hz_per = rate as f32 / n as f32;
    // Aggregate every bin intersecting a log-scale pixel. At low frequencies
    // use the nearest non-DC bin. Frequencies above Nyquist remain empty.
    let limits = |lo: f32, hi: f32| {
        if lo > rate as f32 * 0.5 {
            return (bins, bins);
        }
        let first = ((lo / hz_per).round() as usize).clamp(1, bins);
        let last = ((hi / hz_per).round() as usize + 1).clamp(first, bins);
        (first, last)
    };
    let ranges = if live {
        let hz = |x: f32| 20. * 1000f32.powf((x / (width - 1) as f32).clamp(0., 1.));
        (0..width)
            .map(|x| limits(hz(x as f32 - 0.5), hz(x as f32 + 0.5)))
            .collect::<Vec<_>>()
    } else {
        (0..ROWS)
            .map(|y| limits(row_hz(y as f32 + 1.), row_hz(y as f32)))
            .collect::<Vec<_>>()
    };
    for x in 0..columns {
        cancel.check()?;
        let edge = |i: usize| start + (span as u64 * i as u64 / columns as u64) as usize;
        let a = edge(x);
        let b = edge(x + 1).max(a + 1).min(end);
        let mut sum = 0f64;
        let mut peak = detail
            .as_ref()
            .map_or(0., |d| d.interval_peak(&pcm, channels, a, b));
        for &s in &pcm[a * channels..b * channels] {
            if s.is_finite() {
                sum += f64::from(s) * f64::from(s);
                if detail.is_none() {
                    peak = peak.max(s.abs());
                }
            }
        }
        // Cover long overview columns with overlapping Hann windows. Average
        // channel powers, not waveforms, so antiphase stereo remains visible.
        powers.fill(0.);
        let passes = if live { 1 } else { (b - a).div_ceil(n / 2) };
        let norm = scale / passes as f32;
        for pass in 0..passes {
            cancel.check()?;
            let center =
                a + ((2 * pass + 1) as u64 * (b - a) as u64 / (2 * passes) as u64) as usize;
            for ch in 0..channels {
                for (i, (dest, &weight)) in work.iter_mut().zip(&window).enumerate() {
                    let sample = (center + i)
                        .checked_sub(n / 2)
                        .filter(|&f| f < frames)
                        .map_or(0., |f| pcm[f * channels + ch]);
                    *dest = Complex32::new(
                        if sample.is_finite() {
                            sample * weight
                        } else {
                            0.
                        },
                        0.,
                    );
                }
                fft.process_with_scratch(&mut work, &mut scratch);
                for (power, z) in powers.iter_mut().zip(&work) {
                    *power += z.norm_sqr() * norm;
                }
            }
        }
        powers[n / 2] *= 0.25;
        let mut band_energy = [0f32; 7];
        for (k, &power) in powers.iter().enumerate() {
            let hz = k as f32 * hz_per;
            if (20.0..=20000.0).contains(&hz) {
                band_energy[band_at(hz)] += power;
            }
        }
        let band = (0..7)
            .max_by(|&a, &b| band_energy[a].total_cmp(&band_energy[b]))
            .filter(|&i| band_energy[i] > 1e-12);
        levels.push(Level {
            peak,
            rms: (sum / ((b - a) * channels) as f64).sqrt() as f32,
            band,
            // Correct for the equivalent noise bandwidth of the Hann window.
            energy: band_energy.map(|power| db_level(power / 1.5)),
        });
        for (i, &(lo, hi)) in ranges.iter().enumerate() {
            let p = powers[lo..hi].iter().copied().fold(0., f32::max);
            let index = if live { i } else { i * width + x };
            intensity[index] = (db_level(p) * 255.).round() as u8;
        }
    }
    cancel.check()?;
    let data = Arc::new(Plot {
        width,
        rate,
        start,
        end,
        levels,
        live_position,
        intensity,
    });
    Ok(data.paint(style, overlay))
}
