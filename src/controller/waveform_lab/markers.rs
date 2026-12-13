use crate::{audio_analyzer::beat_events::DetectedBeats, beatgrid::BeatGrid};

/// Strongest marker per pixel of the half-open frame range, without sampling
/// away beats in long tracks. The renderer supplies the bounded raster width.
pub(super) fn columns(
    grid: Option<BeatGrid>,
    beats: Option<&DetectedBeats>,
    start: usize,
    end: usize,
    rate: u32,
    width: usize,
) -> Vec<u8> {
    let mut result = vec![0; width];
    if width == 0 || rate == 0 || end <= start {
        return result;
    }
    if let Some(grid) = grid.as_ref() {
        let boundary = |x: usize| {
            let frame = start as f64 + (end - start) as f64 * x as f64 / width as f64;
            grid.marker_boundary(frame / f64::from(rate))
        };
        let mut left = boundary(0);
        for (x, cell) in result.iter_mut().enumerate() {
            let right = boundary(x + 1);
            *cell = grid_marker(left, right);
            left = right;
        }
    }
    if let Some(beats) = beats {
        // Keep the millisecond timestamp exact until the final pixel division.
        let first = start as u128 * 1000;
        let limit = end as u128 * 1000;
        for (index, marker) in beats.iter().enumerate() {
            let frame = u128::from(marker.time_ms) * u128::from(rate);
            if frame < first {
                continue;
            }
            if frame >= limit {
                break;
            }
            let x = ((frame - first) * width as u128 / (limit - first)) as usize;
            // Without a grid, grouping is inferred from the track's first pulse,
            // never from the start of the current selection.
            let level = if grid.is_some() {
                1
            } else if index.is_multiple_of(16) {
                4
            } else if index.is_multiple_of(4) {
                3
            } else {
                1
            };
            result[x] = result[x].max(level);
        }
    }
    result
}

fn grid_marker((beat, bar): (i64, i64), (next_beat, next_bar): (i64, i64)) -> u8 {
    // Phrases start at bars 1, 5, 9, ... and extend backwards before the anchor.
    if (1 - bar).rem_euclid(4) < next_bar - bar {
        4
    } else if bar < next_bar {
        3
    } else if beat < next_beat {
        2
    } else {
        0
    }
}
