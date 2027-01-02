//! Bounded WSOLA correction around a worker-prepared tempo (at most +/-2%).
//! All state is inline. Search occurs once per 20-ms hop and shares anchors across channels.
pub struct MicroStretch {
    hop: u32,
    radius: i32,
    age: u32,
    old: f64,
    current: f64,
    active: bool,
    neutral_hops: u8,
}
impl MicroStretch {
    pub fn new(output_rate: u32) -> Self {
        Self {
            hop: (output_rate / 50).max(2),
            radius: (output_rate / 50).clamp(2, 3840) as i32,
            age: 0,
            old: 0.,
            current: 0.,
            active: false,
            neutral_hops: 0,
        }
    }
    pub fn reset(&mut self) {
        self.active = false;
        self.age = 0;
        self.neutral_hops = 0;
    }
    pub fn frame(
        &mut self,
        position: f64,
        neutral_step: f64,
        corrected: bool,
        channels: u16,
        sample: impl Fn(f64, u16) -> f32,
    ) -> [f32; 2] {
        self.head(position, neutral_step, corrected, channels, &sample)
            .read(channels, sample)
    }

    /// Compute one set of synchronized read positions for a complete output
    /// frame. All channels, including prepared stems, use the same anchors.
    pub fn head(
        &mut self,
        position: f64,
        neutral_step: f64,
        corrected: bool,
        channels: u16,
        sample: impl Fn(f64, u16) -> f32,
    ) -> Head {
        if !self.active && !corrected {
            return Head::direct(position);
        }
        if !self.active {
            self.old = position - f64::from(self.hop) * neutral_step;
            self.current = position;
            self.age = 0;
            self.active = true;
        }
        if self.age >= self.hop {
            self.old = self.current;
            self.current = if corrected {
                self.neutral_hops = 0;
                self.align(position, neutral_step, channels.min(2), &sample)
            } else {
                self.neutral_hops += 1;
                position
            };
            self.age = 0;
            if self.neutral_hops >= 2 {
                self.reset();
                return Head::direct(position);
            }
        }
        let old = self.old + f64::from(self.hop + self.age) * neutral_step;
        let new = self.current + f64::from(self.age) * neutral_step;
        let weight = self.age as f32 / self.hop as f32;
        self.age += 1;
        Head { old, new, weight }
    }

    fn align(
        &self,
        position: f64,
        step: f64,
        channels: u16,
        sample: &impl Fn(f64, u16) -> f32,
    ) -> f64 {
        let mut reference = [[0.; 2]; 16];
        let mut energy = 0_f64;
        for (i, pair) in reference.iter_mut().enumerate() {
            let frame =
                self.old + (f64::from(self.hop) + i as f64 * f64::from(self.hop) / 16.) * step;
            for c in 0..channels {
                pair[usize::from(c)] = sample(frame, c);
                energy += f64::from(pair[usize::from(c)]).powi(2);
            }
        }
        if energy < 1e-12 {
            return position;
        }
        let score = |delta: i32| {
            let mut error = energy * 0.0001 * (f64::from(delta) / f64::from(self.radius)).powi(2);
            for (i, pair) in reference.iter().enumerate() {
                let frame =
                    position + (f64::from(delta) + i as f64 * f64::from(self.hop) / 16.) * step;
                for c in 0..channels {
                    let d = f64::from(pair[usize::from(c)]) - f64::from(sample(frame, c));
                    error += d * d;
                }
            }
            error
        };
        let mut best = 0;
        let mut error = score(0);
        for delta in (-self.radius..=self.radius).step_by(8) {
            let candidate = score(delta);
            if candidate < error {
                best = delta;
                error = candidate;
            }
        }
        let coarse = best;
        for delta in (coarse - 7).max(-self.radius)..=(coarse + 7).min(self.radius) {
            let candidate = score(delta);
            if candidate < error {
                best = delta;
                error = candidate;
            }
        }
        position + f64::from(best) * step
    }
}

/// Two grains on one source clock. Weight applies to the second grain.
#[derive(Clone, Copy, Debug, Default)]
pub struct Head {
    pub old: f64,
    pub new: f64,
    pub weight: f32,
}
impl Head {
    /// An exact read with no time stretching.
    pub fn direct(position: f64) -> Self {
        Self {
            old: position,
            new: position,
            weight: 0.,
        }
    }
    /// Sample a stereo or mono source at the shared overlap positions.
    pub fn read(self, channels: u16, sample: impl Fn(f64, u16) -> f32) -> [f32; 2] {
        std::array::from_fn(|i| {
            if i >= usize::from(channels) {
                return 0.;
            }
            let a = sample(self.old, i as u16);
            if self.weight == 0. {
                return a;
            }
            a * (1. - self.weight) + sample(self.new, i as u16) * self.weight
        })
    }
}

/// Sparse worker-built WSOLA anchors. The master recording decides every
/// overlap, even when individual stems are muted or have no energy. Source
/// positions are always absolute, so arbitrary seeks need no decoder history.
#[derive(Default)]
pub(crate) struct GrainMap {
    anchors: Vec<f64>,
    attacks: Vec<(u32, u32)>,
    hop: usize,
}
impl GrainMap {
    pub(crate) fn build(
        input: &[f32],
        channels: u16,
        rate: u32,
        master: &[f32],
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, &'static str> {
        let stride = usize::from(channels);
        let source_frames = input.len() / stride;
        let output_frames = master.len() / stride;
        if output_frames == source_frames {
            return Ok(Self::default());
        }
        let mut stretch = MicroStretch::new(rate);
        let hop = stretch.hop as usize;
        let count = output_frames.div_ceil(hop);
        let mut anchors = Vec::new();
        anchors
            .try_reserve_exact(count)
            .map_err(|_| "Keylock map allocation failed")?;
        anchors.push(0.);
        let sample = |pos: f64, ch: u16| {
            if pos < 0. || pos >= source_frames as f64 {
                return 0.;
            }
            input[pos as usize * stride + usize::from(ch)]
        };
        for i in 1..count {
            if cancelled() {
                return Err("Keylock cancelled");
            }
            stretch.old = anchors[i - 1];
            let desired = ((i * hop) as f64 * source_frames as f64 / output_frames as f64).round();
            let next = stretch.align(desired, 1., channels, &sample);
            anchors.push(next.clamp(0., (source_frames - 1) as f64));
        }
        // A sparse transient can be missed by overlap correlation (in
        // particular at 2x), or duplicated by two different grains. Lock
        // every contributing grain to the same peak of the processed master.
        // Work in bounded 20 ms blocks and use the strongest channel, so
        // opposite polarity stereo does not cancel the onset detector.
        let mut attacks = Vec::new();
        attacks
            .try_reserve_exact(source_frames.div_ceil(hop))
            .map_err(|_| "Keylock attack map allocation failed")?;
        for (block, pcm) in input.chunks(hop * stride).enumerate() {
            if cancelled() {
                return Err("Keylock cancelled");
            }
            let mut energy = 0.;
            let mut peak = 0.;
            let mut index = 0;
            for (i, &sample) in pcm.iter().enumerate() {
                let power = f64::from(sample).powi(2);
                energy += power;
                if power > peak {
                    peak = power;
                    index = i / stride;
                }
            }
            // Require a large crest factor to avoid anchoring periodic tones.
            if peak < 1e-8 || peak * hop as f64 <= 32. * energy {
                continue;
            }
            let attack = block * hop + index;
            let nominal =
                (attack as f64 * output_frames as f64 / source_frames as f64).round() as usize;
            let from = nominal.saturating_sub(hop / 6);
            let until = (nominal + hop / 6 + 1).min(output_frames);
            let mut best = 0.;
            let mut target = nominal;
            for (n, v) in master[from * stride..until * stride].iter().enumerate() {
                if v.abs() > best {
                    best = v.abs();
                    target = from + n / stride;
                }
            }
            if best < 1e-6 {
                continue;
            }
            // Keep distinct, time-ordered landmarks. A nearby second
            // attack must never rewrite the first one's source coordinates.
            if let Some(&(last, previous)) = attacks.last() {
                let dx = attack - previous as usize;
                let dy = target.saturating_sub(last as usize);
                if dx < 16 || dy < 16 || dx * 4 < dy + 12 || dx + 8 > 3 * dy {
                    continue;
                }
            }
            attacks.push((target as u32, attack as u32));
        }
        Ok(Self {
            anchors,
            attacks,
            hop,
        })
    }

    // Constrain the read points between adjacent transients. For four
    // samples at an attack, move both at unit speed. Outside that interval
    // allow a widening range of WSOLA positions. Even a grain reaching
    // across a second onset cannot replay it ahead of the master.
    fn follow_attacks(&self, frame: f64, head: Head) -> Head {
        if self.attacks.is_empty() {
            return head;
        }
        // One entry per 20 ms of input at most, bounded by the clip limit.
        let i = self
            .attacks
            .partition_point(|&(target, _)| f64::from(target) <= frame);
        let bounds = |d: f64| {
            let tail = (d - 4.).max(0.);
            (d.min(4.) + tail * 0.25, d.min(4.) + tail * 3.)
        };
        let mut lo = f64::NEG_INFINITY;
        let mut hi = f64::INFINITY;
        if i > 0 {
            let (last, x) = self.attacks[i - 1];
            let (near, far) = bounds(frame - f64::from(last));
            lo = f64::from(x) + near;
            hi = f64::from(x) + far;
        }
        if let Some(&(next, x)) = self.attacks.get(i) {
            let (near, far) = bounds(f64::from(next) - frame);
            lo = lo.max(f64::from(x) - far);
            hi = hi.min(f64::from(x) - near);
        }
        Head {
            old: head.old.max(lo).min(hi),
            new: head.new.max(lo).min(hi),
            ..head
        }
    }

    pub(crate) fn head(&self, source: f64, source_frames: usize, output_frames: usize) -> Head {
        if self.anchors.is_empty()
            || source < 0.
            || source >= source_frames as f64
            || !source.is_finite()
        {
            return Head::direct(source);
        }
        let frame = source * output_frames as f64 / source_frames as f64;
        let slot = (frame as usize / self.hop).min(self.anchors.len() - 1);
        let phase = frame - (slot * self.hop) as f64;
        let head = if slot == 0 {
            Head::direct(phase)
        } else {
            Head {
                old: self.anchors[slot - 1] + self.hop as f64 + phase,
                new: self.anchors[slot] + phase,
                weight: (phase / self.hop as f64) as f32,
            }
        };
        self.follow_attacks(frame, head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn varying_sync_correction_retains_pitch_and_stereo() {
        let rate = 48000;
        let mut stretch = MicroStretch::new(rate);
        let mut position = f64::from(rate);
        let sample = |frame: f64, c: u16| {
            let value = (std::f64::consts::TAU * 440. * frame / f64::from(rate)).sin() as f32 * 0.2;
            if c == 0 {
                value
            } else {
                -value
            }
        };
        let mut crossings = 0;
        let mut previous = 0.;
        for frame in 0..rate * 3 {
            let factor = [1.02, 0.98, 1.005, 0.995, 1.][(frame / 1584) as usize % 5];
            let [a, b] = stretch.frame(position, 1., factor != 1., 2, sample);
            assert!(a.is_finite() && (a + b).abs() < 1e-6);
            if frame >= rate {
                crossings += usize::from(previous <= 0. && a > 0.);
            }
            previous = a;
            position += factor;
        }
        let hz = crossings as f64 / 2.;
        assert!((hz - 440.).abs() < 2., "Dynamic correction pitch: {hz}");
    }
    #[test]
    fn small_dynamic_corrections_preserve_tone_stereo_and_return_to_exact_neutral() {
        for rate in [44100, 48000, 96000] {
            for hz in [50., 110., 440., 1000.] {
                for ratio in [0.98, 1.02] {
                    let mut stretch = MicroStretch::new(rate);
                    let sample = |frame: f64, c: u16| {
                        let x = (std::f64::consts::TAU * hz * frame / f64::from(rate)).sin() as f32
                            * 0.2;
                        if c == 0 {
                            x
                        } else {
                            -x
                        }
                    };
                    let mut position = f64::from(rate);
                    let mut crossings = 0;
                    let mut previous = 0.;
                    let mut power = 0_f64;
                    for i in 0..rate * 3 {
                        let [a, b] = stretch.frame(position, 1., true, 2, sample);
                        assert!((a + b).abs() < 1e-6);
                        if i >= rate {
                            crossings += usize::from(previous <= 0. && a > 0.);
                            power += f64::from(a * a);
                        }
                        previous = a;
                        position += ratio;
                    }
                    let measured = crossings as f64 / 2.;
                    assert!(
                        (measured - hz).abs() < 2.,
                        "rate={rate} tone={hz} ratio={ratio} measured={measured}"
                    );
                    let rms = (power / f64::from(rate * 2)).sqrt();
                    assert!(rms > 0.1 && rms < 0.16, "rms={rms}");
                    for _ in 0..rate / 10 {
                        stretch.frame(position, 1., false, 2, sample);
                        position += 1.;
                    }
                    assert_eq!(
                        stretch.frame(position, 1., false, 2, sample),
                        [sample(position, 0), sample(position, 1)]
                    );
                }
            }
        }
    }
}
