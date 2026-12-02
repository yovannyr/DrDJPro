//! Pixel waveforms for the GUI thread: one image column per screen column with
//! three layered frequency bands (bass outside, mids, highs inside).
//!
//! Display only. Inputs are envelopes the loading worker already prepared
//! (peak per chunk and squared band energy per chunk); this module never sees
//! PCM, never runs in an audio callback and allocates only the output image.

use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::ops::Range;

/// Bass layer, drawn first and widest when bass dominates.
pub const LOW: [u8; 3] = [47, 109, 255];
/// Mid layer, drawn over the bass layer.
pub const MID: [u8; 3] = [255, 155, 61];
/// High layer, drawn last; transients and hats show as bright cores.
pub const HIGH: [u8; 3] = [243, 236, 224];

/// Aggregated envelope of one image column.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Column {
    /// Absolute sample peak, 0..=1 (clamped on use).
    pub peak: f32,
    /// Summed squared band samples for low, mid and high.
    pub bands: [f32; 3],
}

/// Layer heights as fractions of the half height. The strongest band reaches
/// the peak; the others scale by their RMS relative to it, so a kick shows a
/// wide bass body and a hi-hat a narrow bright core.
pub fn layer_heights(column: Column) -> [f32; 3] {
    let peak = column.peak.clamp(0.0, 1.0);
    let rms = column.bands.map(|energy| energy.max(0.0).sqrt());
    let strongest = rms.iter().copied().fold(0.0_f32, f32::max);
    if peak <= 0.0 || strongest <= f32::EPSILON {
        return [0.0; 3];
    }
    rms.map(|value| peak * value / strongest)
}

/// Render `chunks` envelope chunks into `width` columns. `column` aggregates a
/// chunk range; every column covers at least one chunk, so short ranges stretch
/// instead of leaving gaps. The background stays transparent.
pub fn render(
    width: u32,
    height: u32,
    chunks: usize,
    column: impl Fn(Range<usize>) -> Column,
) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let (w, h) = (width as usize, height as usize);
    if chunks == 0 || w == 0 || h < 2 {
        return buffer;
    }
    let center = h / 2;
    let reach = (center - 1) as f32;
    let pixels = buffer.make_mut_slice();
    for x in 0..w {
        let start = (x * chunks / w).min(chunks - 1);
        let end = ((x + 1) * chunks / w).clamp(start + 1, chunks);
        let heights = layer_heights(column(start..end));
        for (fraction, color) in heights.into_iter().zip([LOW, MID, HIGH]) {
            let extent = (fraction * reach).round() as usize;
            if extent == 0 {
                continue;
            }
            for y in center - extent..(center + extent).min(h) {
                // Slight depth: full colour at the layer core, 70 % at its edge.
                let edge = y.abs_diff(center) as f32 / extent as f32;
                let shade = 1.0 - 0.3 * edge * edge;
                pixels[y * w + x] = Rgba8Pixel::new(
                    (f32::from(color[0]) * shade) as u8,
                    (f32::from(color[1]) * shade) as u8,
                    (f32::from(color[2]) * shade) as u8,
                    255,
                );
            }
        }
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(buffer: &SharedPixelBuffer<Rgba8Pixel>, x: u32, y: u32) -> Rgba8Pixel {
        buffer.as_slice()[(y * buffer.width() + x) as usize]
    }

    #[test]
    fn silence_and_empty_input_stay_transparent() {
        let silent = render(32, 16, 8, |_| Column::default());
        assert!(silent.as_slice().iter().all(|p| p.a == 0));
        let empty = render(32, 16, 0, |_| unreachable!());
        assert_eq!((empty.width(), empty.height()), (32, 16));
        assert!(empty.as_slice().iter().all(|p| p.a == 0));
    }

    #[test]
    fn dominant_band_reaches_the_peak_and_weaker_bands_nest_inside() {
        let kick = Column {
            peak: 1.0,
            bands: [4.0, 1.0, 0.0],
        };
        assert_eq!(layer_heights(kick), [1.0, 0.5, 0.0]);
        let hat = Column {
            peak: 0.5,
            bands: [0.0, 0.0, 9.0],
        };
        assert_eq!(layer_heights(hat), [0.0, 0.0, 0.5]);
        let clipped = Column {
            peak: 3.0,
            bands: [1.0, 1.0, 1.0],
        };
        assert_eq!(layer_heights(clipped), [1.0; 3]);
    }

    #[test]
    fn layers_are_drawn_bass_outside_mids_then_highs_inside() {
        let buffer = render(4, 101, 4, |_| Column {
            peak: 1.0,
            bands: [9.0, 4.0, 1.0],
        });
        let center = 50;
        let core = at(&buffer, 1, center);
        assert_eq!([core.r, core.g, core.b], HIGH, "unshaded at the core");
        let mid = at(&buffer, 1, center - 25);
        assert!(
            mid.r > mid.b && mid.g > mid.b,
            "mid layer is amber: {mid:?}"
        );
        let outer = at(&buffer, 1, center - 45);
        assert!(
            outer.b > outer.r && outer.b > outer.g,
            "bass layer is blue: {outer:?}"
        );
        assert_eq!(at(&buffer, 1, 0).a, 0, "one pixel headroom at the edge");
    }

    #[test]
    fn every_column_covers_a_chunk_and_ranges_follow_the_columns() {
        let seen = std::cell::RefCell::new(Vec::new());
        render(5, 8, 2, |range| {
            seen.borrow_mut().push(range);
            Column::default()
        });
        assert_eq!(seen.into_inner(), vec![0..1, 0..1, 0..1, 1..2, 1..2]);

        let seen = std::cell::RefCell::new(Vec::new());
        render(2, 8, 7, |range| {
            seen.borrow_mut().push(range);
            Column::default()
        });
        assert_eq!(seen.into_inner(), vec![0..3, 3..7]);
    }
}
