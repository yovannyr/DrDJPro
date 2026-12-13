//! Bounded post-master PCM tap. Loudness, true peak and FFT work run off the audio thread.
use crossbeam::queue::ArrayQueue;
use ebur128::{EbuR128, Mode};
use rustfft::{num_complex::Complex32, FftPlanner};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::Duration;

const FRAMES: usize = 256;
pub(crate) const BANDS: usize = 24;
struct Block {
    token: u64,
    sequence: u64,
    data: [f32; 2 * FRAMES],
}
#[derive(Clone, Copy)]
pub(crate) struct Reading {
    pub lufs: Option<f64>,
    pub short_lufs: Option<f64>,
    pub integrated_lufs: Option<f64>,
    pub rms_db: Option<f64>,
    pub peak: Option<f64>,
    pub spectrum: [f32; BANDS],
    pub overload: bool,
    at: std::time::Instant,
}
pub(crate) struct Feed {
    token: AtomicU64,
    spawned: AtomicBool,
    queue: ArrayQueue<Block>,
    reading: Mutex<Option<Reading>>,
    rate: u32,
    channels: u16,
}
impl Feed {
    pub(super) fn new(rate: u32, channels: u16) -> Arc<Self> {
        Arc::new(Self {
            token: AtomicU64::new(0),
            spawned: AtomicBool::new(false),
            queue: ArrayQueue::new(64),
            reading: Mutex::new(None),
            rate,
            channels: channels.clamp(1, 2),
        })
    }
    pub(crate) fn select(self: &Arc<Self>, on: bool) -> Result<(), String> {
        let current = self.token.load(Ordering::Acquire);
        if (current & 1 != 0) == on {
            return Ok(());
        }
        if on && !self.spawned.swap(true, Ordering::AcqRel) {
            let weak = Arc::downgrade(self);
            if let Err(e) = std::thread::Builder::new()
                .name("master-meter".into())
                .spawn(move || worker(weak))
            {
                self.spawned.store(false, Ordering::Release);
                return Err(e.to_string());
            }
        }
        self.token.store(current.wrapping_add(1), Ordering::Release);
        if let Ok(mut r) = self.reading.lock() {
            *r = None;
        }
        Ok(())
    }
    /// Begin a fresh measurement interval without changing the tap's enabled state.
    pub(crate) fn reset(&self) {
        let current = self.token.load(Ordering::Acquire);
        if current & 1 != 0 {
            // The UI is the only token writer. Old queued blocks are ignored by the worker.
            self.token.store(current.wrapping_add(2), Ordering::Release);
            if let Ok(mut display) = self.reading.lock() {
                *display = None;
            }
        }
    }

    /// Upper edge of the displayed spectrum for the current output device.
    pub(crate) fn high_hz(&self) -> u32 {
        (self.rate / 2).min(20_000)
    }

    pub(crate) fn reading(&self) -> Option<Reading> {
        self.reading
            .try_lock()
            .ok()
            .and_then(|r| *r)
            .filter(|r| r.at.elapsed() <= Duration::from_millis(300))
    }
}
pub(super) struct Tap {
    pub(super) feed: Arc<Feed>,
    block: [f32; 2 * FRAMES],
    used: usize,
    token: u64,
    sequence: u64,
}
impl Tap {
    pub(super) fn new(rate: u32, channels: u16) -> Self {
        Self {
            feed: Feed::new(rate, channels),
            block: [0.; 2 * FRAMES],
            used: 0,
            token: 0,
            sequence: 0,
        }
    }
    pub(super) fn frame(&mut self, l: f32, r: f32) {
        let token = self.feed.token.load(Ordering::Relaxed);
        if token != self.token {
            self.used = 0;
            self.sequence = 0;
            self.token = token;
        }
        if token & 1 == 0 {
            return;
        }
        self.block[self.used] = l;
        self.block[self.used + 1] = r;
        self.used += 2;
        if self.used == self.block.len() {
            let _ = self.feed.queue.push(Block {
                token,
                sequence: self.sequence,
                data: self.block,
            });
            self.used = 0;
            self.sequence = self.sequence.wrapping_add(1);
        }
    }
}
fn worker(weak: std::sync::Weak<Feed>) {
    let Some((rate, channels, high_hz)) = weak.upgrade().map(|f| (f.rate, f.channels, f.high_hz()))
    else {
        return;
    };
    // The gated integrated reading uses a histogram so its storage stays bounded over a set.
    let modes = Mode::M | Mode::S | Mode::I | Mode::HISTOGRAM | Mode::TRUE_PEAK;
    let new_meter = || EbuR128::new(u32::from(channels), rate, modes).ok();
    let Some(mut meter) = new_meter() else { return };
    let n = (rate as usize / 8).next_power_of_two().clamp(2048, 65536);
    let edges: [usize; BANDS + 1] = std::array::from_fn(|b| {
        let upper = f64::from(high_hz);
        let bins_per_hz = n as f64 / f64::from(rate);
        let bin = if b == BANDS {
            (upper * bins_per_hz).floor() as usize + 1
        } else {
            let hz = 20. * (upper / 20.).powf(b as f64 / BANDS as f64);
            (hz * bins_per_hz).ceil() as usize
        };
        bin.clamp(1, n / 2 + 1)
    });
    let momentary_frames = (rate as usize * 2).div_ceil(5);
    let mut powers = vec![0_f64; momentary_frames.div_ceil(FRAMES).max(1)];
    let mut power_index = 0;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut data = vec![Complex32::default(); n];
    let mut window = vec![[0.; 2]; n];
    let hann = (0..n)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())
        .collect::<Vec<_>>();
    let mut cursor = 0;
    let mut expected = 0;
    let mut previous_token = 0;
    let mut frames = 0usize;
    let mut since = 0usize;
    let mut max_peak = 0_f64;
    let mut overload = false;
    while let Some(feed) = weak.upgrade() {
        let selected = feed.token.load(Ordering::Acquire);
        let Some(block) = feed.queue.pop() else {
            drop(feed);
            std::thread::sleep(Duration::from_millis(if selected & 1 != 0 {
                3
            } else {
                40
            }));
            continue;
        };
        if selected != block.token || selected & 1 == 0 {
            continue;
        }
        if block.sequence != expected || block.token != previous_token {
            let Some(replacement) = new_meter() else {
                return;
            };
            meter = replacement;
            previous_token = block.token;
            frames = 0;
            since = 0;
            powers.fill(0.);
            power_index = 0;
            cursor = 0;
            max_peak = 0.;
            overload = false;
            if let Ok(mut display) = feed.reading.lock() {
                *display = None;
            }
        }
        expected = block.sequence.wrapping_add(1);
        let mono: [f32; FRAMES];
        let pcm = if channels == 1 {
            mono = std::array::from_fn(|i| block.data[2 * i]);
            &mono[..]
        } else {
            &block.data[..]
        };
        if meter.add_frames_f32(pcm).is_err() {
            previous_token = 0;
            continue;
        }
        // Average channel powers rather than summing the channels before squaring.
        powers[power_index] = pcm
            .iter()
            .map(|&v| f64::from(v) * f64::from(v))
            .sum::<f64>()
            / pcm.len() as f64;
        power_index = (power_index + 1) % powers.len();
        for ch in 0..u32::from(channels) {
            max_peak = max_peak.max(meter.prev_true_peak(ch).unwrap_or(0.));
        }
        overload |= max_peak > 1.;
        for stereo in block.data.as_chunks::<2>().0 {
            window[cursor] = [stereo[0], stereo[1]];
            cursor = (cursor + 1) % n;
        }
        frames = frames.saturating_add(FRAMES);
        // Carry the fractional frame period across block boundaries.
        since += FRAMES * 30;
        if since < rate as usize {
            continue;
        }
        since %= rate as usize;
        let mut bands = [0_f32; BANDS];
        if frames >= n {
            // Two real channels packed into one complex transform; average their power per bin.
            for i in 0..n {
                let s = window[(cursor + i) % n];
                data[i] = Complex32::new(s[0] * hann[i], s[1] * hann[i]);
            }
            fft.process_with_scratch(&mut data, &mut scratch);
            for (b, peak) in bands.iter_mut().enumerate() {
                for k in edges[b]..edges[b + 1] {
                    let magnitude = ((data[k].norm_sqr() + data[n - k].norm_sqr()) * 0.25).sqrt()
                        * 4.
                        / n as f32;
                    *peak = peak.max(magnitude);
                }
            }
        }
        let lufs = (frames >= momentary_frames)
            .then(|| meter.loudness_momentary().ok())
            .flatten()
            .filter(|v| v.is_finite());
        let short_lufs = (frames >= rate as usize * 3)
            .then(|| meter.loudness_shortterm().ok())
            .flatten()
            .filter(|v| v.is_finite());
        let integrated_lufs = (frames >= momentary_frames)
            .then(|| meter.loudness_global().ok())
            .flatten()
            .filter(|v| v.is_finite());
        // Re-sum the small 400 ms block ring so silence has no subtraction residue.
        let rms_db = (frames >= momentary_frames)
            .then(|| 10. * (powers.iter().sum::<f64>() / powers.len() as f64).log10())
            .filter(|v| v.is_finite());
        let reading = Reading {
            lufs,
            short_lufs,
            integrated_lufs,
            rms_db,
            peak: (max_peak > 0.).then(|| 20. * max_peak.log10()),
            spectrum: bands,
            overload,
            at: std::time::Instant::now(),
        };
        max_peak = 0.;
        if let Ok(mut display) = feed.reading.lock() {
            if feed.token.load(Ordering::Acquire) == selected {
                *display = Some(reading);
            }
        };
    }
}
