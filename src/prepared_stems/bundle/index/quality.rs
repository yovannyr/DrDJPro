//! Worker-only estimate of strongly correlated audio between prepared stems.
//! Sample one frame in 16, grouping 138 observations into about 50 ms at 44.1 kHz.
const PAIRS: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];

#[derive(Default)]
pub(super) struct Similarity {
    samples: u32,
    sum: [f64; 4],
    power: [f64; 4],
    cross: [f64; 6],
    active: [u32; 4],
    shared: [u32; 4],
}

impl Similarity {
    pub(super) fn observe(&mut self, frame: &[i16; 8]) {
        for channel in 0..2 {
            let x: [f64; 4] = std::array::from_fn(|i| f64::from(frame[i * 2 + channel]));
            for (i, &v) in x.iter().enumerate() {
                self.sum[i] += v;
                self.power[i] += v * v;
            }
            for (k, (a, b)) in PAIRS.into_iter().enumerate() {
                self.cross[k] += x[a] * x[b];
            }
        }
        self.samples += 2;
        if self.samples == 276 {
            self.close_window();
        }
    }

    fn close_window(&mut self) {
        let n = f64::from(self.samples);
        let energy: [f64; 4] =
            std::array::from_fn(|i| self.power[i] - self.sum[i] * self.sum[i] / n);
        // Ignore quiet windows below roughly -60 dBFS and remove the DC mean.
        let active = energy.map(|power| power >= n * 33.0 * 33.0);
        let mut shared = [false; 4];
        for (k, (a, b)) in PAIRS.into_iter().enumerate() {
            if active[a] && active[b] {
                let covariance = self.cross[k] - self.sum[a] * self.sum[b] / n;
                if covariance.abs() >= 0.85 * (energy[a] * energy[b]).sqrt() {
                    shared[a] = true;
                    shared[b] = true;
                }
            }
        }
        for i in 0..4 {
            self.active[i] += u32::from(active[i]);
            self.shared[i] += u32::from(shared[i]);
        }
        self.samples = 0;
        self.sum = [0.; 4];
        self.power = [0.; 4];
        self.cross = [0.; 6];
    }

    pub(super) fn finish(mut self) -> [Option<u8>; 4] {
        if self.samples >= 64 {
            self.close_window();
        }
        std::array::from_fn(|i| {
            (100 * self.shared[i])
                .checked_div(self.active[i])
                .map(|v| v as u8)
        })
    }
}
