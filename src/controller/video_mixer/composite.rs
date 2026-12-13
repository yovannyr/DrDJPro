//! RGB compositing on the video worker. All buffers are owned by the renderer.
use super::graph::{Key, Plan};
use std::time::Instant;

const FULL: u16 = 256;

fn weight(cross: f64) -> u16 {
    (cross.clamp(0., 1.) * f64::from(FULL)).round() as u16
}

#[inline]
fn lerp(a: u8, b: u8, w: u16) -> u8 {
    ((u16::from(a) * (FULL - w) + u16::from(b) * w + 128) >> 8) as u8
}

fn fade(a: &[u8], b: &[u8], out: &mut [u8], w: u16) {
    match w {
        0 => out.copy_from_slice(a),
        FULL => out.copy_from_slice(b),
        _ => {
            for ((dst, &x), &y) in out.iter_mut().zip(a).zip(b) {
                *dst = lerp(x, y, w);
            }
        }
    }
}

// Hash by position, never by frame: a revealed pixel stays revealed.
#[inline]
fn dissolve(index: usize, threshold: u16) -> bool {
    let mut h = (index as u32).wrapping_mul(0x9E37_79B9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    (h & 0xFF) < u32::from(threshold)
}

struct Mask {
    key: Key,
    inner: f32,
    outer_sq: f32,
    scale: f32,
}

impl Mask {
    fn new(key: Key) -> Self {
        let unit = 255. * 3f32.sqrt() / 100.;
        let inner = key.tolerance.clamp(0, 100) as f32 * unit;
        let width = key.smooth.clamp(0, 100) as f32 * unit;
        Self {
            key,
            inner,
            outer_sq: (inner + width).powi(2),
            scale: if width > 0. { 256. / width } else { 0. },
        }
    }

    #[inline]
    fn alpha(&self, pixel: &[u8]) -> u32 {
        if !self.key.on {
            return 256;
        }
        let sq = |i: usize| (f32::from(pixel[i]) - f32::from(self.key.rgb[i])).powi(2);
        let distance_sq = sq(0) + sq(1) + sq(2);
        if distance_sq <= self.inner * self.inner || self.key.tolerance >= 100 {
            0
        } else if distance_sq >= self.outer_sq {
            256
        } else {
            ((distance_sq.sqrt() - self.inner) * self.scale).round() as u32
        }
    }
}

struct Mixer<'a> {
    a: &'a [u8],
    b: &'a [u8],
    masks: Option<[Mask; 2]>,
    width: usize,
    height: usize,
}

impl Mixer<'_> {
    #[inline]
    fn pixel(&self, i: usize, cross: u16) -> [u8; 3] {
        let a = &self.a[i * 3..][..3];
        let b = &self.b[i * 3..][..3];
        let Some([ka, kb]) = &self.masks else {
            return std::array::from_fn(|c| lerp(a[c], b[c], cross));
        };
        // Mix A-over-B with B-over-A. A hole in both layers exposes black.
        let (aa, ab) = (ka.alpha(a), kb.alpha(b));
        let t = u32::from(cross);
        let wa = (aa * (65536 - t * ab) + 32768) >> 16;
        let wb = (ab * (65536 - (256 - t) * aa) + 32768) >> 16;
        std::array::from_fn(|c| {
            ((u32::from(a[c]) * wa + u32::from(b[c]) * wb + 128) >> 8).min(255) as u8
        })
    }

    fn span(&self, start: usize, dst: &mut [u8], cross: u16) {
        if self.masks.is_none() {
            let range = start * 3..start * 3 + dst.len();
            fade(&self.a[range.clone()], &self.b[range], dst, cross);
        } else {
            for (i, dst) in dst.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                dst.copy_from_slice(&self.pixel(start + i, cross));
            }
        }
    }

    fn scaled(&self, out: &mut [u8], left: usize, top: usize, divisor: usize, cross: u16) {
        let w = self.width;
        let width = (w / divisor).max(1);
        let height = (self.height / divisor).max(1);
        for y in 0..height {
            let start = ((top + y) * w + left) * 3;
            let row = &mut out[start..start + width * 3];
            let src = y * self.height / height * w;
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                pixel.copy_from_slice(&self.pixel(src + x * w / width, cross));
            }
        }
    }

    fn layout(&self, out: &mut [u8], layout: i32) {
        let (w, h) = (self.width, self.height);
        match layout {
            1 => {
                for (y, row) in out.chunks_exact_mut(w * 3).enumerate() {
                    let (left, right) = row.split_at_mut((w / 2) * 3);
                    self.span(y * w + (w - w / 2) / 2, left, 0);
                    self.span(y * w + w / 4, right, FULL);
                }
            }
            2 => {
                self.span(0, out, 0);
                let x = w.saturating_sub(w / 3 + 16);
                let y = h.saturating_sub(h / 3 + 16);
                self.scaled(out, x, y, 3, FULL);
            }
            _ => {
                out.fill(0);
                let top = (h - h / 2) / 2;
                self.scaled(out, 0, top, 2, 0);
                self.scaled(out, w / 2, top, 2, FULL);
            }
        }
    }

    fn transition(&self, out: &mut [u8], style: i32, from: u16, to: u16, progress: f64) {
        let (w, h) = (self.width, self.height);
        let cut = (progress * w as f64).round() as usize;
        let threshold = weight(progress);
        match style {
            1 | 2 => {
                for (y, row) in out.chunks_exact_mut(w * 3).enumerate() {
                    let start = y * w;
                    if style == 1 {
                        let (incoming, outgoing) = row.split_at_mut(cut * 3);
                        self.span(start, incoming, to);
                        self.span(start + cut, outgoing, from);
                    } else {
                        let (outgoing, incoming) = row.split_at_mut((w - cut) * 3);
                        self.span(start + cut, outgoing, from);
                        self.span(start, incoming, to);
                    }
                }
            }
            3 => {
                // Expand the outgoing picture about the centre while fading to the new deck.
                let step = (65536. / (1. + progress)).round() as usize;
                let origin = |size: usize| (size - 1) * (65536 - step) / 2 + 32768;
                let (left, top) = (origin(w), origin(h));
                for (y, row) in out.chunks_exact_mut(w * 3).enumerate() {
                    let source = ((top + y * step) >> 16) * w;
                    for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        let old = self.pixel(source + ((left + x * step) >> 16), from);
                        let new = self.pixel(y * w + x, to);
                        for c in 0..3 {
                            pixel[c] = lerp(old[c], new[c], threshold);
                        }
                    }
                }
            }
            _ => {
                for (i, dst) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let cross = if dissolve(i, threshold) { to } else { from };
                    dst.copy_from_slice(&self.pixel(i, cross));
                }
            }
        }
    }
}

/// Mix two equally sized decoder buffers into a tightly packed RGB24 output.
/// The controller may start a transition at any manual fader position.
pub(super) fn mix(
    a: &[u8],
    b: &[u8],
    out: &mut [u8],
    width: usize,
    height: usize,
    plan: &Plan,
    now: Instant,
) {
    let masks = plan
        .key
        .iter()
        .any(|key| key.on)
        .then(|| plan.key.map(Mask::new));
    let mixer = Mixer {
        a,
        b,
        masks,
        width,
        height,
    };
    if (1..=3).contains(&plan.layout) {
        mixer.layout(out, plan.layout);
        return;
    }
    let Some(t) = plan.transition else {
        mixer.span(0, out, weight(plan.cross));
        return;
    };
    let cross = t.value(now);
    let delta = t.to - t.from;
    if t.style == 0 || delta.abs() < f64::EPSILON {
        mixer.span(0, out, weight(cross));
        return;
    }
    let progress = ((cross - t.from) / delta).clamp(0., 1.);
    mixer.transition(out, t.style, weight(t.from), weight(t.to), progress);
}
