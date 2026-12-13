//! Prepare reads saved evidence without decoding audio or moving either playback deck.
use super::*;
use crate::{audio_analyzer::beat_events::DetectedBeats, library::Track, PrepareTimeline};

#[derive(Default)]
pub(super) struct Cache {
    identity: (u64, i32),
    duration_ms: u32,
    beats: Option<DetectedBeats>,
    selected: Option<usize>,
}

// Collapse only the raster display. Navigation uses the complete list, even for long tracks.
fn overview(beats: &DetectedBeats, duration: u32) -> slint::Image {
    const WIDTH: usize = 1536;
    const HEIGHT: usize = 24;
    let mut columns = [0u8; WIDTH];
    for marker in beats.iter().take_while(|m| m.time_ms <= duration) {
        let x = (u64::from(marker.time_ms) * (WIDTH - 1) as u64 / u64::from(duration)) as usize;
        columns[x] = columns[x].max(marker.strength_percent);
    }
    let mut buffer =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(WIDTH as u32, HEIGHT as u32);
    let pixels = buffer.make_mut_bytes();
    for (x, strength) in columns.into_iter().enumerate() {
        if strength == 0 {
            continue;
        }
        let height = 2 + usize::from(strength) * (HEIGHT - 2) / 100;
        for y in HEIGHT - height..HEIGHT {
            let at = (y * WIDTH + x) * 4;
            pixels[at..at + 4].copy_from_slice(&[80, 238, 199, 222]);
        }
    }
    slint::Image::from_rgba8(buffer)
}

fn time(ms: u32) -> String {
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

impl Cache {
    pub(super) fn publish(&mut self, ui: &AppWindow, track: Option<&Track>, generation: u64) {
        let view = ui.global::<PrepareTimeline>();
        let identity = (generation, track.map_or(-1, |t| t.id));
        let duration = track
            .and_then(|t| {
                t.metadata
                    .analysis
                    .as_ref()
                    .and_then(|a| a.analyzed_ms)
                    .or_else(|| u32::try_from(t.metadata.duration_ms?).ok())
            })
            .unwrap_or(0);
        let beats = track
            .filter(|_| duration != 0)
            .and_then(|t| t.metadata.beat_markers());
        let same = match (&beats, &self.beats) {
            (Some(a), Some(b)) => a.same_source(b),
            (None, None) => true,
            _ => false,
        };
        if self.identity != identity || self.duration_ms != duration || !same {
            self.identity = identity;
            self.duration_ms = duration;
            self.beats = beats;
            self.selected = None;
            view.set_track_id(identity.1);
            view.set_selected(-1);
            view.set_count(self.beats.as_ref().map_or(0, |b| b.len() as i32));
            view.set_markers(
                self.beats
                    .as_ref()
                    .map(|b| overview(b, duration))
                    .unwrap_or_default(),
            );
        }
        let mut rows = Vec::new();
        if let Some(track) = track.filter(|_| duration > 0) {
            for (slot, cue) in track.hot_cues.slots().iter().enumerate() {
                let Some(cue) = cue else { continue };
                let position = cue.position().as_secs_f64() * 1000. / f64::from(duration);
                if position > 1. {
                    continue;
                }
                let rgb = cue.rgb();
                rows.push(crate::PrepareCue {
                    slot: slot as i32,
                    position: position as f32,
                    name: cue.name().into(),
                    timestamp: time(cue.position().as_millis() as u32).into(),
                    tint: slint::Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
                });
            }
            if let Some(index) = self.selected {
                self.show(ui, track, index);
            }
        }
        view.set_cues(ModelRc::new(VecModel::from(rows)));
    }

    fn show(&mut self, ui: &AppWindow, track: &Track, index: usize) {
        let Some(marker) = self.beats.as_ref().and_then(|b| b.marker(index)) else {
            return;
        };
        let view = ui.global::<PrepareTimeline>();
        let estimate = track.metadata.analysis.as_ref().and_then(|a| {
            let anchor = Duration::from_millis(u64::from(a.beat_anchor_ms?));
            crate::beatgrid::BeatGrid::new(f64::from(a.bpm), anchor).ok()
        });
        let (bar, beat) = track
            .grid
            .as_ref()
            .or(estimate.as_ref())
            .map(|grid| detected_beats::bar_position(grid, marker.time_ms))
            .unwrap_or_default();
        self.selected = Some(index);
        view.set_selected(index as i32);
        view.set_position((marker.time_ms as f32 / self.duration_ms as f32).min(1.));
        view.set_timestamp(time(marker.time_ms).into());
        view.set_strength(i32::from(marker.strength_percent));
        view.set_estimated(track.grid.is_none() && beat > 0);
        view.set_bar(bar);
        view.set_beat(beat);
    }
}

impl AudioController {
    pub(super) fn wire_prepare_timeline(self: &Rc<Self>, ui: &AppWindow) {
        let view = ui.global::<PrepareTimeline>();
        let weak = Rc::downgrade(self);
        view.on_navigate(move |id, position, step| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let library = c.library.borrow();
            let Some(track) = library.track_by_id(id) else {
                return;
            };
            let mut cache = c.prepare_timeline.borrow_mut();
            if cache.identity != (c.library_generation.get(), id)
                || library.selected_id() != id
                || ui.get_library_tab() != 4
                || !position.is_finite()
            {
                return;
            }
            let Some(beats) = &cache.beats else { return };
            let index = match step {
                0 => beats.nearest_index(
                    (position.clamp(0., 1.) * cache.duration_ms as f32).round() as u32,
                ),
                -1 => cache
                    .selected
                    .map_or_else(|| beats.len().checked_sub(1), |i| i.checked_sub(1)),
                1 => Some(cache.selected.map_or(0, |i| i + 1)),
                _ => None,
            };
            if let Some(index) = index {
                cache.show(&ui, track, index);
            }
        });
        let weak = Rc::downgrade(self);
        view.on_trim(move |id, slot| {
            let Some(c) = weak.upgrade() else { return };
            let Ok(slot) = usize::try_from(slot) else {
                return;
            };
            if slot < crate::hot_cues::SLOT_COUNT
                && c.prepare_timeline.borrow().identity == (c.library_generation.get(), id)
                && c.library.borrow().selected_id() == id
            {
                c.open_cue_trim(Some(slot));
            }
        });
    }
}
