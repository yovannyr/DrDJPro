use super::*;
use crate::{
    video_media::{self, Media},
    VideoMixer,
};
use graph::{Effect, Key, Plan, Source, Transition};
use renderer::{Frame, Renderer, H, W};
use set_planning::Lane;
use std::time::Instant;
mod audio;
mod composite;
mod effects;
mod graph;
mod renderer;

#[derive(Default)]
struct Deck {
    media: Option<Arc<Media>>,
    load: Lane<Option<(Media, Vec<u8>)>>,
    position: f64,
    running: Option<Instant>,
    rate: f64,
    linked: bool,
    linking: Option<audio::LinkRequest>,
    audio_off: bool,
    audio_tail: bool,
    rendered_clock: Option<(Instant, f64, f64)>,
}
impl Deck {
    fn clock(&self, now: Instant) -> f64 {
        let duration = self.media.as_ref().map_or(0., |m| m.duration);
        (self.position
            + self.running.map_or(0., |start| {
                now.saturating_duration_since(start).as_secs_f64() * self.rate
            }))
        .clamp(0., duration)
    }
}
#[derive(Default)]
pub(super) struct State {
    decks: [Deck; 2],
    fx: [Effect; 3],
    keys: [Key; 2],
    renderer: Option<Renderer>,
    frame: Option<Arc<Frame>>,
    revision: u64,
    dirty: bool,
    decoder_aspect: i32,
    transition: Option<Transition>,
    save: Lane<bool>,
    saving: bool,
}
fn pixels(w: u32, h: u32, bytes: &[u8]) -> slint::Image {
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(w, h);
    buffer.make_mut_bytes().copy_from_slice(bytes);
    slint::Image::from_rgb8(buffer)
}
fn deck_id(i: usize) -> DeckId {
    if i == 0 {
        DeckId::A
    } else {
        DeckId::B
    }
}
fn select(p: &VideoMixer<'_>, s: &State, i: usize) {
    let Some(f) = s.fx.get(i) else { return };
    p.set_brightness(f.brightness);
    p.set_contrast(f.contrast);
    p.set_saturation(f.saturation);
    p.set_hue(f.hue);
    p.set_blur(f.blur);
    p.set_sepia(f.sepia);
    p.set_grayscale(f.gray);
    p.set_invert(f.invert);
    if let Some(k) = s.keys.get(i) {
        p.set_key_on(k.on);
        p.set_red(k.rgb[0].into());
        p.set_green(k.rgb[1].into());
        p.set_blue(k.rgb[2].into());
        p.set_tolerance(k.tolerance);
        p.set_smooth(k.smooth);
    }
}
impl AudioController {
    pub(super) fn wire_video_mixer(self: &Rc<Self>, ui: &AppWindow) {
        let p = ui.global::<VideoMixer>();
        let weak = Rc::downgrade(self);
        ui.on_video_frame_ready(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(view) = c.ui.upgrade() else { return };
            let Ok(mut state) = c.video_mixer.try_borrow_mut() else {
                return;
            };
            state.present(&view.global::<VideoMixer>());
        });
        macro_rules! bind {($on:ident, |$c:ident,$view:ident,$s:ident,$panel:ident $(,$arg:ident)*| $body:block) => {{
            let weak=Rc::downgrade(self);
            p.$on(move |$($arg),*| {
                let Some($c)=weak.upgrade() else{return};
                let Some($view)=$c.ui.upgrade() else{return};
                let $panel=$view.global::<VideoMixer>();
                let Ok(mut state)=$c.video_mixer.try_borrow_mut() else{return};
                let $s=&mut *state;
                $body
            });
        }}}
        bind!(on_open_mixer, |c, view, s, p| {
            if s.renderer.is_none() {
                match Renderer::spawn(view.as_weak()) {
                    Ok(r) => s.renderer = Some(r),
                    Err(e) => p.set_status(e.into()),
                }
            }
            s.dirty = true;
            view.open_dialog(crate::DialogPage::VideoMixer);
        });
        bind!(on_dismiss, |c, view, s, p| {
            for deck in &mut s.decks {
                deck.position = deck.clock(Instant::now());
                deck.running = None;
                deck.load.cancel();
                deck.cancel_link();
            }
            s.renderer = None;
            s.frame = None;
            s.transition = None;
            p.set_ready(false);
            p.set_preview(Default::default());
            view.close_dialog(crate::DialogPage::VideoMixer);
        });
        bind!(on_load, |c, view, s, _p, i| {
            let Some(d) = s.decks.get_mut(i as usize) else {
                return;
            };
            d.cancel_link();
            let picker = view
                .file_dialog()
                .add_filter("Video", &["mp4", "webm", "mov"]);
            d.load.submit(Box::new(move |cancel| {
                let Some(path) = picker.pick_file() else {
                    return Ok(None);
                };
                video_media::load(&path, cancel).map(Some)
            }));
        });
        bind!(on_select_fx, |c, view, s, p, i| {
            select(&p, s, i as usize);
        });
        bind!(on_apply_fx, |c, view, s, p| {
            let i = p.get_fx_owner() as usize;
            let Some(f) = s.fx.get_mut(i) else { return };
            *f = Effect {
                brightness: p.get_brightness(),
                contrast: p.get_contrast(),
                saturation: p.get_saturation(),
                hue: p.get_hue(),
                blur: p.get_blur(),
                sepia: p.get_sepia(),
                gray: p.get_grayscale(),
                invert: p.get_invert(),
            };
            if let Some(k) = s.keys.get_mut(i) {
                *k = Key {
                    on: p.get_key_on(),
                    rgb: [p.get_red() as u8, p.get_green() as u8, p.get_blue() as u8],
                    tolerance: p.get_tolerance(),
                    smooth: p.get_smooth(),
                };
            }
            s.submit(&p, Instant::now(), true);
        });
        bind!(on_configure, |c, view, s, p| {
            s.transition = None;
            s.submit(&p, Instant::now(), true);
        });
        bind!(on_transition, |c, view, s, p| {
            let from = f64::from(p.get_cross()) / 100.;
            p.set_layout_index(0);
            s.transition = Some(Transition {
                at: Instant::now(),
                from,
                to: if from < 0.5 { 1. } else { 0. },
                duration: f64::from(p.get_duration().clamp(5, 50)) / 10.,
                style: p.get_style(),
                easing: p.get_easing(),
            });
            s.submit(&p, Instant::now(), true);
        });
        bind!(on_audio, |c, view, s, p, i| {
            let Some(d) = s.decks.get_mut(i as usize) else {
                return;
            };
            if !d.media.as_ref().is_some_and(|media| media.audio) {
                return;
            }
            if d.linked || d.linking.is_some() {
                let now = Instant::now();
                d.cancel_link();
                d.linked = false;
                d.audio_off = true;
                d.audio_tail = false;
                d.position = d.clock(now);
                d.rate = 1.;
                d.running = d.running.map(|_| now);
                p.set_status("Video audio is unlinked.".into());
            } else {
                d.request_link(d.running.is_some(), true);
                p.set_status("Loading video audio…".into());
            }
            s.dirty = true;
        });
        bind!(on_seek, |c, view, s, p, i, v| {
            let Some(d) = s.decks.get_mut(i as usize) else {
                return;
            };
            let Some(m) = &d.media else { return };
            let seconds = f64::from(v.clamp(0., 1.)) * m.duration;
            match d.jump(&c, &view, i as usize, seconds) {
                Ok(()) => s.dirty = true,
                Err(e) => p.set_status(e.into()),
            }
        });
        bind!(on_transport, |c, view, s, p, i, delta| {
            let Some(d) = s.decks.get_mut(i as usize) else {
                return;
            };
            match d.transport(&c, &view, i as usize, &p, delta) {
                Ok(()) => s.dirty = true,
                Err(e) => p.set_status(e.into()),
            }
        });
        bind!(on_sample_key, |c, view, s, p, x, y| {
            let Some(f) = &s.frame else { return };
            let n = (((y.clamp(0., 1.) * (H - 1) as f32) as usize) * W
                + (x.clamp(0., 1.) * (W - 1) as f32) as usize)
                * 3;
            p.set_red(f.rgb[n].into());
            p.set_green(f.rgb[n + 1].into());
            p.set_blue(f.rgb[n + 2].into());
            p.set_key_on(true);
            if let Some(key) = s.keys.get_mut(p.get_fx_owner() as usize) {
                key.rgb.copy_from_slice(&f.rgb[n..n + 3]);
                key.on = true;
                s.submit(&p, Instant::now(), true);
            }
        });
        bind!(on_capture, |c, view, s, _p| {
            if s.saving {
                return;
            }
            let Some(frame) = s.frame.clone() else { return };
            let picker = view
                .file_dialog()
                .add_filter("PNG", &["png"])
                .set_file_name("drdj-video.png");
            s.saving = true;
            s.save.submit(Box::new(move |cancel| {
                use image::ImageEncoder;
                let Some(mut file) = picker.save_file() else {
                    return Ok(false);
                };
                if file.extension().is_none() {
                    file.set_extension("png");
                }
                if !file
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                {
                    return Err("Select a PNG file.".into());
                }
                let mut tmp =
                    tempfile::NamedTempFile::new_in(file.parent().ok_or("Invalid output path.")?)
                        .map_err(|e| e.to_string())?;
                image::codecs::png::PngEncoder::new(tmp.as_file_mut())
                    .write_image(
                        &frame.rgb,
                        W as u32,
                        H as u32,
                        image::ExtendedColorType::Rgb8,
                    )
                    .map_err(|e| e.to_string())?;
                cancel.check()?;
                tmp.persist(file).map_err(|e| e.error.to_string())?;
                Ok(true)
            }));
        });
    }
    pub(super) fn poll_video_mixer(&self) {
        let mut s = self.video_mixer.borrow_mut();
        if s.renderer.is_none() && !s.saving {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let p = ui.global::<VideoMixer>();
        if let Some(res) = s.save.poll() {
            s.saving = false;
            match res {
                Ok(true) => p.set_status("Frame saved.".into()),
                Err(e) => p.set_status(e.into()),
                _ => {}
            }
        }
        if s.renderer.is_none() {
            return;
        }
        let now = Instant::now();
        let mut changed = false;
        // Consume an existing load completion before another deck can advance
        // the shared load generation, independent of deck iteration order.
        let loader_owned = s.decks.iter().any(Deck::loading_audio);
        for (i, d) in s.decks.iter_mut().enumerate() {
            if let Some(res) = d.load.poll() {
                match res {
                    Ok(Some((media, rgb))) => {
                        let thumb = pixels(160, 90, &rgb);
                        let fps = if media.fps > 0. {
                            format!("{:.2}", media.fps)
                        } else {
                            "?".to_string()
                        };
                        let info = format!(
                            "{} · {}×{} · {} fps · {:.1} s · {} / {}",
                            media.path.file_name().unwrap_or_default().to_string_lossy(),
                            media.width,
                            media.height,
                            fps,
                            media.duration,
                            media
                                .path
                                .extension()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_ascii_uppercase(),
                            media.codec
                        );
                        if i == 0 {
                            p.set_thumb_a(thumb);
                            p.set_info_a(info.into());
                            p.set_audio_a(media.audio);
                        } else {
                            p.set_thumb_b(thumb);
                            p.set_info_b(info.into());
                            p.set_audio_b(media.audio);
                        }
                        d.cancel_link();
                        d.media = Some(Arc::new(media));
                        d.linked = false;
                        d.audio_off = false;
                        d.audio_tail = false;
                        d.position = 0.;
                        d.running = None;
                        d.rate = 1.;
                        changed = true;
                        p.set_status(Default::default());
                    }
                    Err(e) => p.set_status(e.into()),
                    Ok(None) => {}
                }
            }
            changed |= d.poll_link(self, &ui, i, &p, loader_owned);
            changed |= d.follow_audio(self, i, &p, now);
            let Some(m) = &d.media else { continue };
            let pos = d.clock(now);
            if pos >= m.duration && d.running.is_some() && (!d.linked || d.audio_tail) {
                d.position = m.duration;
                d.running = None;
                changed = true;
            }
            let fraction = (pos / m.duration) as f32;
            if i == 0 {
                p.set_position_a(fraction);
                p.set_playing_a(d.running.is_some());
                p.set_linked_a(d.linked);
                p.set_linking_a(d.linking.is_some());
            } else {
                p.set_position_b(fraction);
                p.set_playing_b(d.running.is_some());
                p.set_linked_b(d.linked);
                p.set_linking_b(d.linking.is_some());
            }
        }
        let mut repaint = false;
        if let Some(t) = s.transition {
            p.set_cross((t.value(now) * 100.) as f32);
            if now.saturating_duration_since(t.at).as_secs_f64() >= t.duration {
                s.transition = None;
                repaint = true;
            }
        }
        s.dirty |= changed;
        s.submit(&p, now, repaint);
        // Fallback when a notification arrived before the event loop was available.
        s.present(&p);
    }
}

impl State {
    fn submit(&mut self, p: &VideoMixer<'_>, now: Instant, repaint: bool) {
        let restart = self.dirty || self.decoder_aspect != p.get_aspect();
        if (restart || repaint) && self.decks.iter().any(|d| d.media.is_some()) {
            let plan = Plan {
                clock: now,
                sources: std::array::from_fn(|i| {
                    let d = &self.decks[i];
                    Source {
                        media: d.media.clone(),
                        position: d.clock(now),
                        rate: if d.running.is_some() { d.rate } else { 0. },
                    }
                }),
                fx: self.fx,
                key: self.keys,
                layout: p.get_layout_index(),
                ratio: p.get_aspect(),
                cross: f64::from(p.get_cross()) / 100.,
                transition: self.transition,
            };
            if restart {
                for (d, source) in self.decks.iter_mut().zip(&plan.sources) {
                    d.rendered_clock = Some((now, source.position, source.rate));
                }
                self.dirty = false;
                self.decoder_aspect = plan.ratio;
                self.revision = self.revision.wrapping_add(1);
                self.frame = None;
                p.set_ready(false);
                if let Some(r) = &mut self.renderer {
                    r.request(self.revision, plan);
                }
            } else if let Some(r) = &self.renderer {
                r.repaint(plan);
            }
        }
    }

    fn present(&mut self, p: &VideoMixer<'_>) {
        if let Some((_, result)) = self
            .renderer
            .as_ref()
            .and_then(Renderer::frame)
            .filter(|(rev, _)| *rev == self.revision)
        {
            match result {
                Ok(frame) => {
                    p.set_preview(pixels(640, 360, &frame.preview));
                    p.set_ready(true);
                    self.frame = Some(frame);
                }
                Err(e) => {
                    self.frame = None;
                    p.set_ready(false);
                    p.set_status(e.into());
                }
            }
        }
    }
}
