use crate::audio_analyzer::beat_events::DetectedBeats;
use crate::beatgrid::BeatGrid;
use std::time::Duration;

pub(super) fn bar_position(grid: &BeatGrid, time_ms: u32) -> (i32, i32) {
    grid.nearest_notated_beat(time_ms)
}

pub(super) fn append(
    lines: &mut Vec<crate::BeatLine>,
    beats: Option<&DetectedBeats>,
    start: Duration,
    end: Duration,
    scale: f32,
    grid: Option<BeatGrid>,
) {
    let Some(beats) = beats else { return };
    if end <= start {
        return;
    }
    let start_ms = start.as_secs_f64() * 1000.0;
    let end_ms = end.as_secs_f64() * 1000.0;
    lines.extend(
        beats
            .visible(start_ms.ceil() as u32, end_ms.floor() as u32)
            .map(|marker| {
                let (bar, beat_in_bar) = grid
                    .as_ref()
                    .map_or((0, 0), |g| bar_position(g, marker.time_ms));
                crate::BeatLine {
                    position: ((f64::from(marker.time_ms) - start_ms) / (end_ms - start_ms)) as f32
                        * scale,
                    strength: i32::from(marker.strength_percent),
                    bar,
                    beat_in_bar,
                    ..Default::default()
                }
            }),
    );
}
