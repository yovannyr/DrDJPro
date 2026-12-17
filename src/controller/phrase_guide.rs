//! Source-time phrase evidence for the two loaded decks. Analysis runs off the render thread.
use super::*;
use crate::{
    beatgrid::BeatGrid, playback::DeckSnapshot, PhraseBar, PhraseCount, PhraseGuide, PhraseRegion,
};
use drdjpro_ui_spike::preparation::phrases::PhraseType;
mod analysis;
mod controls;
mod editor;
mod measurements;
mod ranking;
mod timing;
#[cfg(test)]
mod tracksense_f2;
use analysis::{Input, Map};

type DeckContext = (u64, u64, i32, Option<BeatGrid>, u64);

#[derive(Default)]
struct Deck {
    deferred_pcm: bool,
    epoch: u64,
    last_path: Option<Arc<std::path::Path>>,
    last_live_grid: Option<BeatGrid>,
    analysis_revision: u64,
    evidence: Option<u64>,
    context: Option<DeckContext>,
    lane: set_planning::Lane<Map>,
    map: Option<Map>,
    key: Option<drdjpro_ui_spike::analysis::keys::CamelotKey>,
    manual_key: bool,
    locked_pitch: bool,
    origin: &'static str,
    structure: editor::Structure,
    measurements: measurements::Passages,
    status: String,
    last_live: Option<LiveSignature>,
}

#[derive(PartialEq)]
struct LiveSignature {
    interval: Option<usize>,
    bar: i64,
    seconds_tenths: Option<u64>,
    speed: u64,
    playing: bool,
    sections: bool,
}

#[derive(Default)]
pub(super) struct State {
    decks: [Deck; 2],
    open: bool,
    controls: controls::Controls,
    editor: editor::Editor,
    trace: timing::Trace,
}

// Grid and phrase bars are one-based. The current bar counts until the next downbeat.
fn phrase_count(current_bar: i64, first_bar: u32, bars: u32) -> PhraseCount {
    if bars == 0 {
        return PhraseCount::default();
    }
    let first = i64::from(first_bar);
    let last = first + i64::from(bars) - 1;
    let bar = current_bar.clamp(first, last);
    PhraseCount {
        current: (bar - first + 1) as i32,
        total: bars as i32,
        remaining: (last - bar + 1) as i32,
    }
}

fn label(kind: PhraseType) -> &'static str {
    match kind {
        PhraseType::Chorus => "Chorus",
        PhraseType::Break => "Break",
        PhraseType::Custom => "Unclassified section",
        other => other.name(),
    }
}
fn rgb(kind: PhraseType) -> [u8; 3] {
    match kind {
        PhraseType::Intro => [52, 130, 172],
        PhraseType::Verse => [78, 140, 75],
        PhraseType::Chorus => [194, 78, 108],
        PhraseType::Drop => [220, 89, 58],
        PhraseType::Break => [132, 87, 182],
        PhraseType::Buildup => [200, 144, 48],
        PhraseType::Bridge => [71, 161, 153],
        PhraseType::Outro => [62, 105, 149],
        PhraseType::Custom => [100, 106, 120],
    }
}
fn image(map: &Map, sections: Option<&[crate::track_structure::Section]>) -> slint::Image {
    const W: usize = 800;
    const H: usize = 100;
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(W as u32, H as u32);
    let pixels = buffer.make_mut_bytes();
    let xbar = |ms: u64| (ms as f64 / map.duration as f64 * W as f64).round() as usize;
    let mut marks = [false; W];
    for &bar in &map.bars {
        if let Some(pixel) = marks.get_mut(xbar(bar)) {
            *pixel = true;
        }
    }
    for (x, &mark) in marks.iter().enumerate() {
        let ms = x as u64 * map.duration / W as u64;
        let color = match sections {
            Some(list) => list
                .iter()
                .find(|s| s.contains(ms))
                .map_or([58, 64, 70], |s| editor::color(&s.kind)),
            None => map.at(ms).map_or([58, 64, 70], |(_, p)| rgb(p.kind)),
        };
        let amplitude = map
            .waveform
            .get(x * map.waveform.len() / W)
            .copied()
            .unwrap_or_default()
            * 46.;
        for y in 0..H {
            let wave = (y as f32 - 50.).abs() <= amplitude;
            let out = &mut pixels[(y * W + x) * 3..(y * W + x) * 3 + 3];
            for c in 0..3 {
                out[c] = if mark && y > 89 {
                    190
                } else if wave {
                    (u16::from(color[c]) + 45).min(255) as u8
                } else {
                    (u16::from(color[c]) * 2 / 5 + 12) as u8
                };
            }
        }
    }
    // Draw the same absolute energy scale on both decks. Actual bar times preserve
    // tempo changes and the silence before the first downbeat.
    let mut previous: Option<(usize, usize)> = None;
    for (&time, &energy) in map.bars.iter().zip(&map.energies) {
        let x = xbar(time).min(W - 1);
        let y = 85 - (energy.level() * 60.).round() as usize;
        if let Some((x0, y0)) = previous {
            let steps = x.abs_diff(x0).max(y.abs_diff(y0)).max(1);
            for i in 0..=steps {
                let px = (x0 * (steps - i) + x * i) / steps;
                let py = (y0 * (steps - i) + y * i) / steps;
                let offset = (py * W + px) * 3;
                pixels[offset..offset + 3].copy_from_slice(&[255, 208, 77]);
            }
        }
        previous = Some((x, y));
    }
    slint::Image::from_rgb8(buffer)
}

impl AudioController {
    pub(super) fn wire_phrase_guide(self: &Rc<Self>, ui: &AppWindow) {
        let panel = ui.global::<PhraseGuide>();
        self.wire_phrase_controls(&panel);
        self.wire_structure_editor(&panel);
        self.wire_guide_trace(&panel);
        let weak = Rc::downgrade(self);
        panel.on_open_guide(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(v) = c.ui.upgrade() {
                    let mut state = c.phrase_guide.borrow_mut();
                    state.open = true;
                    state.controls.reopen();
                    state.editor.reopen();
                    for d in &mut state.decks {
                        d.last_live = None;
                    }
                    v.open_dialog(crate::DialogPage::PhraseGuide);
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.phrase_guide.borrow_mut().open = false;
                if let Some(v) = c.ui.upgrade() {
                    v.close_dialog(crate::DialogPage::PhraseGuide);
                }
            }
        });
    }

    /// Prefer exact source markers. The guide rounds and thins markers for
    /// display, so finishing its background job must not move existing cuts.
    pub(super) fn remix_phrase_starts(
        &self,
        ui: &AppWindow,
        id: DeckId,
        snap: &DeckSnapshot,
    ) -> Vec<u64> {
        let library = self.library.borrow();
        if let Some(analysis) = snap
            .path
            .as_deref()
            .and_then(|path| library.track_id_for_path(path))
            .and_then(|id| library.track_by_id(id))
            .and_then(|track| track.metadata.analysis.as_ref())
            .filter(|analysis| !analysis.is_corrupt)
        {
            let starts: Vec<_> = analysis
                .phrase_boundaries_ms
                .iter()
                .copied()
                .map(u64::from)
                .filter(|&ms| ms > 0 && Duration::from_millis(ms) < snap.duration)
                .collect();
            if !starts.is_empty() {
                return starts;
            }
        }
        drop(library);
        // Discard any map from a previous load, grid or analysis.
        self.refresh_phrase_guide(ui, id, snap);
        let state = self.phrase_guide.borrow();
        state.decks[Self::grid_index(id)]
            .map
            .as_ref()
            .map(|map| map.phrases.iter().map(|p| p.start).collect())
            .unwrap_or_default()
    }

    pub(super) fn refresh_phrase_guide(&self, ui: &AppWindow, id: DeckId, snap: &DeckSnapshot) {
        let auto = self.automatic_cues_enabled(id);
        let mut state = self.phrase_guide.borrow_mut();
        let open = state.open;
        let State { decks, editor, .. } = &mut *state;
        let d = &mut decks[Self::grid_index(id)];
        let panel = ui.global::<PhraseGuide>();
        let left = id == DeckId::A;
        let library = self.library.borrow();
        let duration = snap.duration.as_millis() as u64;
        let source_changed = match (&d.last_path, &snap.path) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        let need_map = open || snap.grid.is_some() || auto;
        let load_pcm = need_map && d.deferred_pcm;
        if source_changed
            || load_pcm
            || d.last_live_grid != snap.grid
            || d.analysis_revision != library.analysis_revision()
            || d.context.is_none_or(|v| {
                v.0 != self.library_generation.get() || v.1 != library.revision() || v.4 != duration
            })
        {
            d.last_path = snap.path.clone();
            d.last_live_grid = snap.grid;
            d.analysis_revision = library.analysis_revision();
            let track = snap
                .path
                .as_deref()
                .and_then(|path| library.track_id_for_path(path))
                .and_then(|id| library.track_by_id(id));
            let a = track
                .and_then(|t| t.metadata.analysis.as_ref())
                .filter(|a| !a.is_corrupt);
            let grid = snap
                .grid
                .or_else(|| track.and_then(|t| t.grid))
                .or_else(|| a.and_then(analysis::stored_grid));
            let context = (
                self.library_generation.get(),
                library.revision(),
                track.map_or(0, |t| t.id),
                grid,
                snap.duration.as_millis() as u64,
            );
            let evidence = a.map(|a| {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                a.analyzed_ms.hash(&mut h);
                a.analyzed_at.hash(&mut h);
                a.waveform_overview.hash(&mut h);
                a.phrase_boundaries_ms.hash(&mut h);
                track
                    .and_then(|t| t.metadata.duration_ms.filter(|_| t.metadata.duration_exact))
                    .hash(&mut h);
                h.finish()
            });
            let key = track.and_then(|t| t.effective_key());
            let manual_key = track.is_some_and(|t| t.metadata.music_labels.key().is_some());
            if d.key != key || d.manual_key != manual_key {
                d.measurements.invalidate_display();
            }
            d.key = key;
            d.manual_key = manual_key;
            d.origin = match (snap.grid, track.and_then(|t| t.grid)) {
                (Some(g), _) if g.is_locked() => "Locked grid",
                (Some(_), _) => "Deck grid",
                (_, Some(g)) if g.is_locked() => "Locked grid",
                (_, Some(_)) => "Library grid",
                _ if a.is_some_and(|a| a.beat_anchor_ms.is_some()) && grid.is_some() => {
                    "Analysis anchor"
                }
                _ => "Measured grid",
            };
            let rebuild = source_changed
                || load_pcm
                || d.evidence != evidence
                || d.context.is_none_or(|v| {
                    (v.0, v.2, v.3, v.4) != (context.0, context.2, context.3, context.4)
                });
            d.context = Some(context);
            d.evidence = evidence;
            if rebuild {
                d.epoch = d.epoch.wrapping_add(1);
                d.deferred_pcm = false;
                d.map = None;
                d.structure = editor::Structure::for_path(snap.path.as_deref());
                let source = self.engine.borrow().waveform_source(id);
                d.structure.audio = source.as_ref().and_then(|(pcm, channels, rate)| {
                    crate::track_structure::audio_signature(pcm, *channels, *rate)
                });
                let replaced = d.structure.changed_audio(&editor.edits);
                d.measurements = measurements::Passages::default();
                if left {
                    panel.set_left_analysis(Default::default());
                } else {
                    panel.set_right_analysis(Default::default());
                }
                d.lane.cancel();
                d.last_live = None;
                d.status = "Phrase analysis needs an analyzed waveform and a downbeat grid.".into();
                let mut submitted = false;
                if let (Some(a), Some(grid)) = (
                    a.filter(|a| {
                        !replaced
                            && a.waveform_overview.len() >= 32
                            && a.analyzed_ms
                                .is_none_or(|ms| u64::from(ms).abs_diff(duration) <= 1)
                    }),
                    grid,
                ) {
                    if let Some(ms) = a.analyzed_ms.map(u64::from).or_else(|| {
                        track.and_then(|t| {
                            t.metadata.duration_ms.filter(|_| t.metadata.duration_exact)
                        })
                    }) {
                        let input = Input {
                            grid,
                            duration: context.4,
                            measured: ms,
                            peaks: a.waveform_overview.clone(),
                            boundaries: a.phrase_boundaries_ms.clone(),
                        };
                        d.lane
                            .submit(Box::new(move |cancel| analysis::analyze(input, cancel)));
                        submitted = true;
                        d.status = "Analyzing phrase structure…".into();
                    }
                }
                if !submitted && snap.path.is_some() && duration > 0 {
                    if !need_map && grid.is_none() {
                        d.deferred_pcm = true;
                    } else if let Some((pcm, channels, rate)) = source {
                        d.lane.submit(Box::new(move |cancel| {
                            analysis::analyze_loaded(pcm, channels, rate, duration, grid, cancel)
                        }));
                        d.status = "Analyzing phrase structure…".into();
                    }
                }
                if left {
                    panel.set_left_summary(Default::default());
                    panel.set_left_image(Default::default());
                    panel.set_left_regions(Default::default());
                    panel.set_left_bars(Default::default());
                    panel.set_left_live(Default::default());
                    panel.set_left_count(Default::default());
                    panel.set_left_status(d.status.as_str().into());
                } else {
                    panel.set_right_summary(Default::default());
                    panel.set_right_image(Default::default());
                    panel.set_right_regions(Default::default());
                    panel.set_right_bars(Default::default());
                    panel.set_right_live(Default::default());
                    panel.set_right_count(Default::default());
                    panel.set_right_status(d.status.as_str().into());
                }
            }
        }
        drop(library);
        if let Some(result) = d.lane.poll() {
            match result {
                Ok(map) => {
                    d.structure.detected = editor::detect(&map);
                    d.map = Some(map);
                    editor::project(d, &editor.edits);
                }
                Err(error) => {
                    d.status = error;
                    if left {
                        panel.set_left_status(d.status.as_str().into());
                    } else {
                        panel.set_right_status(d.status.as_str().into());
                    }
                }
            }
        }
        if !open || d.map.is_none() {
            return;
        }
        d.locked_pitch = self.keylock_active(id);
        measurements::update(self, id, d, &panel);
        let Some(map) = &d.map else { return };
        let sections = panel.get_section_mode();
        if d.structure.redraw || d.structure.section_view != sections {
            d.structure.redraw = false;
            d.structure.section_view = sections;
            d.last_live = None;
            let make_region =
                |start: u64, end: u64, name: &str, bar: u32, custom: bool| PhraseRegion {
                    start: start as f32 / map.duration as f32,
                    end: end as f32 / map.duration as f32,
                    label: name.into(),
                    bar: bar as i32,
                    custom,
                };
            let regions: Vec<_> = if sections {
                d.structure
                    .list
                    .iter()
                    .map(|s| make_region(s.start, s.end, &s.label, s.bar, s.label != s.kind))
                    .collect()
            } else {
                map.phrases
                    .iter()
                    .map(|p| make_region(p.start, p.end, label(p.kind), p.bar, false))
                    .collect()
            };
            d.status = if regions.is_empty() {
                "No reliable phrase boundaries.".into()
            } else {
                String::new()
            };
            let regions = ModelRc::new(VecModel::from(regions));
            let stride = map.bars.len().div_ceil(16).max(1);
            let bars = ModelRc::new(VecModel::from(
                map.bars
                    .iter()
                    .enumerate()
                    .step_by(stride)
                    .map(|(index, ms)| PhraseBar {
                        location: *ms as f32 / map.duration as f32,
                        number: index as i32 + 1,
                    })
                    .collect::<Vec<_>>(),
            ));
            let img = image(map, sections.then_some(d.structure.list.as_slice()));
            let summary = format!(
                "{}:{:02} · {:.2} BPM · {:.1} ms",
                duration / 60_000,
                duration / 1000 % 60,
                map.grid.bpm(),
                map.elapsed_ms
            );
            if left {
                panel.set_left_status(d.status.as_str().into());
                panel.set_left_summary(summary.into());
                panel.set_left_regions(regions);
                panel.set_left_bars(bars);
                panel.set_left_image(img);
            } else {
                panel.set_right_status(d.status.as_str().into());
                panel.set_right_summary(summary.into());
                panel.set_right_regions(regions);
                panel.set_right_bars(bars);
                panel.set_right_image(img);
            }
        }
        let ms = snap.position.as_millis() as u64;
        let progress = (ms as f64 / map.duration as f64).clamp(0., 1.) as f32;
        if left {
            panel.set_left_playhead(progress);
        } else {
            panel.set_right_playhead(progress);
        }
        let current = map.at(ms);
        let section = d
            .structure
            .list
            .iter()
            .enumerate()
            .find(|(_, s)| s.contains(ms));
        let current_bar = if sections {
            crate::track_structure::source_bar(map.grid, ms)
        } else {
            map.grid.bar_beat_at_ms(ms).0
        };
        let interval = if sections {
            section.map(|(i, s)| (i, s.end, s.bar, s.bars))
        } else {
            current.map(|(i, p)| (i, p.end, p.bar, p.bars))
        };
        let seconds_tenths = interval.and_then(|(_, end, _, _)| {
            let engine = self.engine.borrow();
            let speed = snap.effective_speed;
            if !speed.is_finite()
                || speed <= 0.
                || engine.platter_touched(id)
                || engine
                    .mix_timecode_speed(id)
                    .is_some_and(|s| !s.is_finite() || s <= 0.)
                || (snap.loop_active
                    && snap
                        .loop_out
                        .is_none_or(|out| out < Duration::from_millis(end)))
            {
                return None;
            }
            let remaining = Duration::from_millis(end)
                .saturating_sub(snap.position)
                .as_secs_f64()
                / speed;
            remaining
                .is_finite()
                .then(|| (remaining * 10.).round() as u64)
        });
        let signature = LiveSignature {
            interval: interval.map(|v| v.0),
            bar: current_bar,
            seconds_tenths,
            speed: snap.effective_speed.to_bits(),
            playing: snap.playing,
            sections,
        };
        if d.last_live.as_ref() == Some(&signature) {
            return;
        }
        d.last_live = Some(signature);
        let count = interval
            .map(|(_, _, bar, bars)| phrase_count(current_bar, bar, bars))
            .unwrap_or_default();
        let text = crate::message_text::detail(|tr| {
            let time =
                seconds_tenths.map_or_else(|| "—".into(), |v| format!("{}.{} s", v / 10, v % 10));
            if sections {
                return match section {
                    Some((index, s)) => {
                        let name = |s: &crate::track_structure::Section| {
                            if s.label == s.kind {
                                tr(&s.kind)
                            } else {
                                s.label.clone()
                            }
                        };
                        let next = d
                            .structure
                            .list
                            .get(index + 1)
                            .map_or_else(|| "—".into(), name);
                        format!(
                            "{} · {time} · {} {next} · {}",
                            name(s),
                            tr("Next section"),
                            tr(d.origin)
                        )
                    }
                    None => tr("Outside analyzed phrase range"),
                };
            }
            let Some((i, p)) = current else {
                return tr("Outside analyzed phrase range");
            };
            let next = map
                .phrases
                .get(i + 1)
                .map(|p| tr(label(p.kind)))
                .unwrap_or_else(|| "—".into());
            let level = match p.energy {
                v if v < 0.25 => "Low",
                v if v < 0.50 => "Medium",
                v if v < 0.75 => "High",
                _ => "Peak",
            };
            format!(
                "{} · {time} · {} {} · {} {:.0}% · {} {} · {} {}",
                tr(label(p.kind)),
                tr("Energy"),
                tr(level),
                tr("Boundary confidence"),
                p.confidence * 100.,
                tr("Next phrase"),
                next,
                map.phrases.len(),
                tr("phrases")
            )
        });
        if left {
            panel.set_left_count(count);
            panel.set_left_live(text);
        } else {
            panel.set_right_count(count);
            panel.set_right_live(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn phrase_count_includes_current_bar_and_uses_the_actual_length() {
        for (absolute, length, expected, remaining) in [
            (11, 16, 1, 16),
            (15, 16, 5, 12),
            (19, 16, 9, 8),
            (26, 16, 16, 1),
            (19, 17, 9, 9),
            (i64::MIN, 5, 1, 5),
            (i64::MAX, 12, 12, 1),
            (11, 0, 0, 0),
        ] {
            let count = phrase_count(absolute, 11, length);
            assert_eq!(
                (count.current, count.total, count.remaining),
                (expected, length as i32, remaining)
            );
        }
    }

    #[test]
    fn paused_guide_counts_across_a_meter_change_and_clears_outside_phrases() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _sink) = rodio::mixer::mixer(2, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
        let controller =
            AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let panel = ui.global::<PhraseGuide>();
        panel.invoke_open_guide();
        let grid = BeatGrid::new(120., Duration::from_secs(1))
            .unwrap()
            .with_time_signature_change(17, 3, 4)
            .unwrap();
        let phrase = |bar, bars| analysis::Phrase {
            kind: PhraseType::Verse,
            start: grid.bar_start_ms(bar).unwrap(),
            end: grid.bar_start_ms(bar + bars).unwrap(),
            bar,
            bars,
            energy: 0.6,
            confidence: 0.9,
        };
        let mut snap = engine.snapshot(DeckId::A);
        snap.duration = Duration::from_secs(48);
        snap.grid = Some(grid);
        controller.refresh_phrase_guide(&ui, DeckId::A, &snap);
        controller.phrase_guide.borrow_mut().decks[0].map = Some(Map {
            grid,
            phrases: vec![phrase(1, 16), phrase(17, 7)],
            duration: 48_000,
            bars: vec![],
            energies: vec![],
            waveform: vec![],
            detected_key: None,
            elapsed_ms: 0.,
        });
        panel.set_left_status(Default::default());
        for (ms, expected) in [
            (999, (0, 0, 0)),
            (1_000, (1, 16, 16)),
            (17_000, (9, 16, 8)),
            (32_999, (16, 16, 1)),
            (33_000, (1, 7, 7)),
            (34_500, (2, 7, 6)),
            (43_499, (7, 7, 1)),
            (43_500, (0, 0, 0)),
        ] {
            snap.position = Duration::from_millis(ms);
            controller.refresh_phrase_guide(&ui, DeckId::A, &snap);
            let count = panel.get_left_count();
            assert_eq!(
                (count.current, count.total, count.remaining),
                expected,
                "{ms}"
            );
        }
        assert_eq!(panel.get_left_live().en, "Outside analyzed phrase range");
        assert!(!engine.snapshot(DeckId::A).playing);
    }
}
