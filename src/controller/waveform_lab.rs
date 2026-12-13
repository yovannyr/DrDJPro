use super::*;
use crate::{beatgrid::BeatGrid, WaveformLab};
mod live;
mod markers;
mod render;
use render::{Frame, Input, Overlay, Plot, Style};

impl Style {
    fn read(p: &WaveformLab<'_>) -> Self {
        Self {
            palette: p.get_palette(),
            beats: p.get_show_beats(),
            bars: p.get_show_bars(),
            phrases: p.get_show_phrases(),
        }
    }
}

fn update_reading(panel: &WaveformLab<'_>, plot: &Plot, x: f32, y: f32) {
    let x = x.clamp(0., 1.);
    let y = y.clamp(0., 1.);
    let col = ((x * plot.width as f32) as usize).min(plot.width - 1);
    let row = ((y * render::H as f32) as usize).min(render::H - 1);
    let level = plot.levels[if plot.live_position.is_some() { 0 } else { col }];
    let seconds = plot.live_position.unwrap_or_else(|| {
        (plot.start as f64 + f64::from(x) * (plot.end - plot.start) as f64) / f64::from(plot.rate)
    });
    let cursor = if plot.live_position.is_some() {
        Some((20. * 1000f32.powf(x), col))
    } else if row >= render::WAVE {
        let exponent = (1. - y) * render::H as f32 / (render::H - render::WAVE) as f32;
        Some((
            20. * 1000f32.powf(exponent),
            (row - render::WAVE) * plot.width + col,
        ))
    } else {
        None
    };
    let spectrum = cursor
        .map(|(hz, index)| {
            let db = f32::from(plot.intensity[index]) * (90. / 255.) - 90.;
            format!(" · {hz:.0} Hz · {db:.1} dB")
        })
        .unwrap_or_default();
    let band = level
        .band
        .map(|i| {
            [
                "20–60 Hz",
                "60–250 Hz",
                "250–500 Hz",
                "500–2000 Hz",
                "2–4 kHz",
                "4–6 kHz",
                "6–20 kHz",
            ][i]
        })
        .unwrap_or("—");
    panel.set_band_levels(slint::ModelRc::new(slint::VecModel::from(
        level.energy.to_vec(),
    )));
    panel.set_reading(crate::message_text::detail(|tr| {
        format!(
            "{seconds:.2} s{spectrum} · {} {:.1}% · RMS {:.1}% · {} {band}",
            tr("Peak"),
            level.peak * 100.,
            level.rms * 100.,
            tr("Dominant band")
        )
    }));
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    deck: i32,
    mode: i32,
    width: usize,
    fft: usize,
}
impl View {
    fn read(p: &WaveformLab<'_>) -> Self {
        Self {
            deck: p.get_deck(),
            mode: p.get_mode(),
            width: 256usize << p.get_resolution().clamp(0, 3),
            fft: 1024usize << p.get_fft().clamp(0, 3),
        }
    }
    fn id(self) -> DeckId {
        if self.deck == 1 {
            DeckId::B
        } else {
            DeckId::A
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    open: bool,
    settings: Option<View>,
    source: Option<std::sync::Weak<Vec<f32>>>,
    grid: Option<BeatGrid>,
    library: (u64, u64),
    lane: set_planning::Lane<Frame>,
    save: set_planning::Lane<()>,
    plot: Option<Arc<Frame>>,
    live: Option<live::Live>,
    hover: Option<(f32, f32)>,
    range: Option<(usize, usize)>,
    busy: bool,
    exporting: bool,
}
impl State {
    fn move_head(&self, p: &WaveformLab<'_>, frame: usize) {
        if let Some(plot) = &self.plot {
            p.set_head(
                ((frame as f64 - plot.start as f64) / (plot.end - plot.start) as f64).clamp(0., 1.)
                    as f32,
            );
        }
    }

    fn clear_view(&mut self, p: &WaveformLab<'_>) {
        self.lane.cancel();
        self.live = None;
        self.plot = None;
        self.range = None;
        self.busy = false;
        p.set_ready(false);
        p.set_plot(Default::default());
        p.set_reading(Default::default());
        p.set_band_levels(Default::default());
    }

    fn display(&mut self, p: &WaveformLab<'_>, plot: Frame) {
        let mut pixels =
            slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(plot.width as u32, render::H as u32);
        pixels.make_mut_bytes().copy_from_slice(&plot.image);
        p.set_plot(slint::Image::from_rgb8(pixels));
        let (x, y) = self.hover.unwrap_or((0., 0.));
        update_reading(p, &plot, x, y);
        self.plot = Some(Arc::new(plot));
        p.set_ready(true);
        p.set_status(Default::default());
    }
}

fn range(view: View, frames: usize, rate: u32, pos: usize) -> (usize, usize) {
    if view.mode == 0 {
        return (0, frames);
    }
    let span = (rate as usize * 8).min(frames);
    let step = (rate as usize * 2).max(1);
    let start = ((pos / step * step).saturating_sub(span / 2)).min(frames - span);
    (start, start + span)
}
impl AudioController {
    pub(super) fn wire_waveform_lab(self: &Rc<Self>, ui: &AppWindow) {
        let panel = ui.global::<WaveformLab>();
        let weak = Rc::downgrade(self);
        panel.on_open_lab(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    c.waveform_lab.borrow_mut().open = true;
                    c.poll_waveform_lab();
                    ui.open_dialog(crate::DialogPage::WaveformLab);
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let mut s = c.waveform_lab.borrow_mut();
                    s.open = false;
                    s.hover = None;
                    s.clear_view(&ui.global::<WaveformLab>());
                    drop(s);
                    ui.close_dialog(crate::DialogPage::WaveformLab);
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_seek(move |x| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let p = ui.global::<WaveformLab>();
                    let v = View::read(&p);
                    let s = c.waveform_lab.borrow();
                    let Some(plot) = s.plot.as_ref() else { return };
                    if v.mode == 2 || s.settings != Some(v) || !c.lab_owns_source(&s, v) {
                        return;
                    }
                    let frame = plot.start as f64
                        + f64::from(x.clamp(0., 1.)) * (plot.end - plot.start) as f64;
                    let duration = c.engine.borrow().snapshot(v.id()).duration.as_secs_f64();
                    if duration <= 0. {
                        return;
                    }
                    let percent =
                        (100. * frame / f64::from(plot.rate) / duration).clamp(0., 100.) as f32;
                    drop(s);
                    match v.id() {
                        DeckId::A => ui.invoke_seek_left(percent),
                        DeckId::B => ui.invoke_seek_right(percent),
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_toggle_playback(move || {
            if let Some(ui) = weak.upgrade().and_then(|c| c.ui.upgrade()) {
                match View::read(&ui.global::<WaveformLab>()).id() {
                    DeckId::A => ui.invoke_toggle_left(),
                    DeckId::B => ui.invoke_toggle_right(),
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_hover(move |x, y| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let panel = ui.global::<WaveformLab>();
                    let mut s = c.waveform_lab.borrow_mut();
                    s.hover = Some((x, y));
                    if s.settings == Some(View::read(&panel)) {
                        if let Some(plot) = &s.plot {
                            update_reading(&panel, plot, x, y);
                        }
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_export_image(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let mut s = c.waveform_lab.borrow_mut();
                    let p = ui.global::<WaveformLab>();
                    let view = View::read(&p);
                    if s.exporting || s.settings != Some(view) || !c.lab_owns_source(&s, view) {
                        return;
                    }
                    let Some(plot) = s.plot.clone() else { return };
                    if plot.style != Style::read(&p) {
                        return;
                    }
                    let dialog = ui
                        .file_dialog()
                        .add_filter("PNG", &["png"])
                        .set_file_name("waveform.png");
                    let part = p.get_export_part();
                    s.exporting = true;
                    s.save.submit(Box::new(move |cancel| {
                        let path = dialog.save_file().ok_or("File operation cancelled.")?;
                        cancel.check()?;
                        let (top, height) = if view.mode == 2 || part == 0 {
                            (0, render::H)
                        } else if part == 1 {
                            (0, render::WAVE)
                        } else {
                            (render::WAVE, render::H - render::WAVE)
                        };
                        let start = top * plot.width * 3;
                        let end = start + height * plot.width * 3;
                        let mut temp = tempfile::NamedTempFile::new_in(
                            path.parent().ok_or("Invalid export path.")?,
                        )
                        .map_err(|e| e.to_string())?;
                        use image::ImageEncoder;
                        image::codecs::png::PngEncoder::new(temp.as_file_mut())
                            .write_image(
                                &plot.image[start..end],
                                plot.width as u32,
                                height as u32,
                                image::ExtendedColorType::Rgb8,
                            )
                            .map_err(|e| e.to_string())?;
                        cancel.check()?;
                        temp.persist(path).map_err(|e| e.to_string())?;
                        Ok(())
                    }));
                }
            }
        });
    }
    fn lab_owns_source(&self, s: &State, v: View) -> bool {
        self.engine
            .borrow()
            .waveform_source(v.id())
            .zip(s.source.as_ref())
            .is_some_and(|((pcm, _, _), old)| old.ptr_eq(&Arc::downgrade(&pcm)))
    }
    pub(super) fn refresh_waveform_position(
        &self,
        ui: &AppWindow,
        decks: &[crate::playback::DeckTiming; 2],
    ) {
        let Ok(s) = self.waveform_lab.try_borrow() else {
            return;
        };
        if !s.open {
            return;
        }
        let Some(plot) = &s.plot else { return };
        let p = ui.global::<WaveformLab>();
        let view = View::read(&p);
        if view.mode == 2 || s.settings != Some(view) || !self.lab_owns_source(&s, view) {
            return;
        }
        let deck = &decks[Self::grid_index(view.id())];
        p.set_playing(deck.playing);
        s.move_head(
            &p,
            (deck.position.as_secs_f64() * f64::from(plot.rate)) as usize,
        );
    }

    pub(super) fn poll_waveform_lab(&self) {
        let mut s = self.waveform_lab.borrow_mut();
        if !s.open && !s.exporting {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let p = ui.global::<WaveformLab>();
        if let Some(result) = s.save.poll() {
            s.exporting = false;
            p.set_status(result.err().unwrap_or_else(|| "PNG saved.".into()).into());
        }
        if !s.open {
            return;
        }
        let settings = View::read(&p);
        let style = Style::read(&p);
        let engine = self.engine.borrow();
        let Some((pcm, channels, rate)) = engine.waveform_source(settings.id()) else {
            if s.source.take().is_some() {
                s.clear_view(&p);
            }
            p.set_loaded(false);
            p.set_playing(false);
            p.set_status("Load a track first".into());
            return;
        };
        let snap = engine.snapshot(settings.id());
        let tap = if settings.mode == 2 {
            engine.spectrum_tap(settings.id())
        } else {
            None
        };
        drop(engine);
        p.set_loaded(true);
        p.set_playing(snap.playing);
        let key = Arc::downgrade(&pcm);
        if s.settings != Some(settings) || s.source.as_ref().is_none_or(|v| !v.ptr_eq(&key)) {
            s.clear_view(&p);
            s.settings = Some(settings);
            s.source = Some(key);
        }
        if settings.mode == 2 {
            if !snap.playing {
                if s.live.is_some() || s.plot.is_some() {
                    s.clear_view(&p);
                }
                p.set_status("Start playback for the live spectrum.".into());
                return;
            }
            let Some(tap) = tap else {
                if s.live.is_some() || s.plot.is_some() {
                    s.clear_view(&p);
                }
                p.set_status("Waveform analysis unavailable.".into());
                return;
            };
            if s.live.as_ref().is_none_or(|live| !live.uses(&tap)) {
                s.clear_view(&p);
                match live::Live::start(tap, settings.fft, settings.width) {
                    Ok(worker) => {
                        s.live = Some(worker);
                        p.set_status("Analyzing waveform…".into());
                    }
                    Err(e) => {
                        p.set_status(e.into());
                        return;
                    }
                }
            }
            let result = s
                .live
                .as_mut()
                .and_then(|live| live.poll(snap.position.as_secs_f64(), style));
            match result {
                Some(Ok(plot)) if plot.style == style => s.display(&p, plot),
                Some(Err(e)) => {
                    s.clear_view(&p);
                    p.set_status(e.into());
                }
                _ => {}
            }
            return;
        }
        if let Some(result) = s.lane.poll() {
            s.busy = false;
            match result {
                Ok(plot) => s.display(&p, plot),
                Err(e) => p.set_status(e.into()),
            }
        }
        let frame = (snap.position.as_secs_f64() * f64::from(rate)) as usize;
        let (start, end) = range(settings, pcm.len() / channels, rate, frame);
        let catalog = (
            self.library_generation.get(),
            self.library.borrow().revision(),
        );
        let new_range = s.range != Some((start, end));
        let repaint = s.grid != snap.grid
            || s.library != catalog
            || s.plot.as_ref().is_some_and(|plot| plot.style != style);
        if !s.busy && (new_range || repaint) {
            let lib = self.library.borrow();
            let track = snap
                .path
                .as_deref()
                .and_then(|path| lib.track_id_for_path(path))
                .and_then(|id| lib.track_by_id(id));
            let analysis = track
                .and_then(|t| t.metadata.analysis.as_ref())
                .filter(|a| !a.is_corrupt);
            let beats = track
                .and_then(|t| t.metadata.remote_beats.clone())
                .or_else(|| analysis.and_then(|a| a.detected_beats.clone()));
            let grid = snap.grid.or_else(|| {
                let a = analysis?;
                BeatGrid::new(
                    f64::from(a.bpm),
                    Duration::from_millis(u64::from(a.beat_anchor_ms?)),
                )
                .ok()
            });
            let overlay = Overlay { grid, beats };
            s.grid = snap.grid;
            s.library = catalog;
            s.busy = true;
            if new_range {
                let input = Input {
                    pcm,
                    detail: snap.detail,
                    channels,
                    rate,
                    start,
                    end,
                    width: settings.width,
                    fft: settings.fft,
                    live_position: None,
                };
                s.range = Some((start, end));
                if s.plot.is_none() {
                    p.set_status("Analyzing waveform…".into());
                }
                s.lane.submit(Box::new(move |cancel| {
                    render::analyze(input, style, overlay, cancel)
                }));
            } else if let Some(data) = s.plot.as_ref().map(|plot| Arc::clone(&plot.data)) {
                s.lane.submit(Box::new(move |cancel| {
                    cancel.check()?;
                    Ok(data.paint(style, overlay))
                }));
            } else {
                s.busy = false;
            }
        }
        s.move_head(&p, frame);
    }
}
