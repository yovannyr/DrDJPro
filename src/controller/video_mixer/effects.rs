//! RGB24 effects for the video worker. The same scratch rows serve both decks and the master.
use super::graph::Effect;

#[derive(Default)]
pub(super) struct Effects {
    rows: Vec<u8>,
    sums: Vec<u16>,
}

impl Effects {
    pub(super) fn apply(&mut self, rgb: &mut [u8], width: usize, height: usize, effect: Effect) {
        if effect == Effect::default() || width == 0 || height == 0 {
            return;
        }
        let radius = effect.blur.clamp(0, 10) as usize;
        let colors = Effect { blur: 0, ..effect };
        if colors != Effect::default() {
            transform(rgb, colors);
        }
        if radius > 0 {
            self.blur(rgb, width, height, radius);
        }
    }

    // Keep only the horizontal averages still needed for a vertical sum.
    // At radius 10 the largest sum is 21 * 255, comfortably inside u16.
    fn blur(&mut self, rgb: &mut [u8], width: usize, height: usize, radius: usize) {
        let stride = width * 3;
        let capacity = 2 * radius + 1;
        self.rows.resize(capacity * stride, 0);
        self.sums.resize(stride, 0);
        self.sums.fill(0);
        let mut next = 0;
        for y in 0..height {
            if y > radius {
                let offset = (y - radius - 1) % capacity * stride;
                let old = &self.rows[offset..offset + stride];
                for (sum, &sample) in self.sums.iter_mut().zip(old) {
                    *sum -= u16::from(sample);
                }
            }
            while next < (y + radius + 1).min(height) {
                let offset = next % capacity * stride;
                let row = &mut self.rows[offset..offset + stride];
                horizontal(&rgb[next * stride..(next + 1) * stride], row, radius);
                for (sum, &sample) in self.sums.iter_mut().zip(row.iter()) {
                    *sum += u16::from(sample);
                }
                next += 1;
            }
            let count = (next - y.saturating_sub(radius)) as u32;
            let scale = (1u32 << 20).div_ceil(count);
            let out = &mut rgb[y * stride..(y + 1) * stride];
            for (dst, &sum) in out.iter_mut().zip(&self.sums) {
                *dst = (((u32::from(sum) + count / 2) * scale) >> 20) as u8;
            }
        }
    }
}

fn horizontal(src: &[u8], dst: &mut [u8], radius: usize) {
    let pixels = src.as_chunks::<3>().0;
    let mut sum = [0u32; 3];
    let mut next = 0;
    for (x, pixel) in dst.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        if x > radius {
            let old = pixels[x - radius - 1];
            for c in 0..3 {
                sum[c] -= u32::from(old[c]);
            }
        }
        while next < (x + radius + 1).min(pixels.len()) {
            for c in 0..3 {
                sum[c] += u32::from(pixels[next][c]);
            }
            next += 1;
        }
        let count = (next - x.saturating_sub(radius)) as u32;
        for c in 0..3 {
            pixel[c] = ((sum[c] + count / 2) / count) as u8;
        }
    }
}

// Keep intermediate values unclipped so the whole chain is affine. Rotate
// chroma around the BT.601 luma axis before tinting and inverting.
fn color(e: Effect, rgb: [f64; 3]) -> [f64; 3] {
    let brightness = (f64::from(e.brightness) - 100.) * 2.55;
    let contrast = f64::from(e.contrast) / 100.;
    let [r, g, b] = rgb.map(|v| (v - 127.5) * contrast + 127.5 + brightness);
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let saturation = f64::from(e.saturation) / 100. * (1. - f64::from(e.gray) / 100.);
    let (sin, cos) = f64::from(e.hue).to_radians().sin_cos();
    let cb = (b - y) / 1.772;
    let cr = (r - y) / 1.402;
    let r = y + 1.402 * saturation * (cr * cos + cb * sin);
    let b = y + 1.772 * saturation * (cb * cos - cr * sin);
    let g = (y - 0.299 * r - 0.114 * b) / 0.587;
    let sepia = f64::from(e.sepia) / 100.;
    let tint = [
        0.393 * r + 0.769 * g + 0.189 * b,
        0.349 * r + 0.686 * g + 0.168 * b,
        0.272 * r + 0.534 * g + 0.131 * b,
    ];
    let invert = f64::from(e.invert) / 100.;
    std::array::from_fn(|i| {
        let value = [r, g, b][i] * (1. - sepia) + tint[i] * sepia;
        value * (1. - 2. * invert) + 255. * invert
    })
}

// Evaluate the origin and three basis colors once per frame. Only fixed-point
// multiply/add and the final clip remain in the pixel loop.
fn transform(rgb: &mut [u8], effect: Effect) {
    const SHIFT: u32 = 16;
    const SCALE: f64 = (1 << SHIFT) as f64;
    let origin = color(effect, [0.; 3]);
    let bias = origin.map(|v| (v * SCALE).round() as i32 + (1 << (SHIFT - 1)));
    let mut matrix = [[0i32; 3]; 3];
    for (i, column) in matrix.iter_mut().enumerate() {
        let mut basis = [0.; 3];
        basis[i] = 255.;
        let sample = color(effect, basis);
        *column = std::array::from_fn(|c| ((sample[c] - origin[c]) * SCALE / 255.).round() as i32);
    }
    for pixel in rgb.as_chunks_mut::<3>().0 {
        let [r, g, b] = (*pixel).map(i32::from);
        for c in 0..3 {
            let v = matrix[0][c] * r + matrix[1][c] * g + matrix[2][c] * b + bias[c];
            pixel[c] = (v >> SHIFT).clamp(0, 255) as u8;
        }
    }
}
