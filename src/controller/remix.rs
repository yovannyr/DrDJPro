use super::*;
use crate::{
    live_remix::{
        self as remix,
        render::{Position, Program},
        storage, Fx, Material, Pattern, Project, Slice, Take, Trigger,
    },
    DialogPage, RemixDialog, RemixRow,
};
use std::{collections::BTreeSet, sync::atomic::Ordering};
mod edit;
mod files;
mod performance;

#[derive(Clone, Copy)]
enum Playback {
    Arrangement,
    Trigger(u32),
    Take,
}

struct Capture {
    started_at: i64,
    changes: usize,
    start: u64,
    rate: u32,
    receipts: Vec<(Arc<Position>, Slice)>,
}
struct Editor {
    source: Material,
    deck: DeckId,
    project: Project,
    selected: BTreeSet<u32>,
    position: Option<Arc<Position>>,
    playback: Playback,
    take: Option<Capture>,
    presets: Vec<(String, String)>,
}
struct Reply {
    apply: Option<Project>,
    presets: Vec<(String, String)>,
}
#[derive(Default)]
pub(super) struct State {
    open: bool,
    editor: Option<Editor>,
    pending: Option<Receiver<Result<Reply, String>>>,
    generation: u64,
    playhead: Option<(u32, u64)>,
}
#[derive(Clone, Copy)]
struct Drag {
    epoch: u64,
    id: u32,
}
fn string_model(values: impl Iterator<Item = String>) -> ModelRc<slint::SharedString> {
    Rc::new(VecModel::from(values.map(Into::into).collect::<Vec<_>>())).into()
}
fn waveform(e: &Editor) -> slint::Image {
    const W: usize = 720;
    const H: usize = 78;
    let mut image = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(W as u32, H as u32);
    let bytes = image.make_mut_bytes();
    for x in 0..W {
        let n = e.source.peaks.len();
        let peak = if n == 0 {
            0.
        } else {
            e.source.peaks[x * n / W].abs().min(1.)
        };
        let half = (peak * (H / 2 - 2) as f32) as usize;
        for y in 0..H {
            let p = 3 * (y * W + x);
            bytes[p..p + 3].copy_from_slice(if y.abs_diff(H / 2) <= half {
                &[58, 166, 178]
            } else {
                &[22, 29, 39]
            });
        }
    }
    for slice in &e.project.slices {
        let tint = if e.selected.contains(&slice.id) {
            [255, 199, 92]
        } else {
            performance::color(slice.tint)
        };
        for at in [slice.start, slice.end] {
            let x = (at as u64 * (W - 1) as u64 / e.source.identity.frames.max(1) as u64) as usize;
            for y in 0..H {
                let p = 3 * (y * W + x);
                bytes[p..p + 3].copy_from_slice(&tint);
            }
        }
    }
    slint::Image::from_rgb8(image)
}

impl AudioController {
    pub(super) fn wire_remix(self: &Rc<Self>, ui: &AppWindow) {
        let d = ui.global::<RemixDialog>();
        let weak = Rc::downgrade(self);
        d.on_open_editor(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if ui.get_dialog_stack().row_count() != 0 {
                return;
            }
            c.remix.borrow_mut().open = true;
            ui.open_dialog(DialogPage::LiveRemix);
            let deck = if c.engine.borrow().snapshot(DeckId::A).loaded {
                0
            } else {
                1
            };
            c.remix_select_source(deck);
        });
        let weak = Rc::downgrade(self);
        d.on_use_deck(move |i| {
            if let Some(c) = weak.upgrade() {
                c.remix_select_source(i);
            }
        });
        let weak = Rc::downgrade(self);
        d.on_action(move |i| {
            if let Some(c) = weak.upgrade() {
                if let Err(err) = c.remix_action(i) {
                    c.remix_status(&err);
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.on_select(move |id| {
            if let Some(c) = weak.upgrade() {
                let mut state = c.remix.borrow_mut();
                if let Some(e) = &mut state.editor {
                    let id = id as u32;
                    if e.project.slices.iter().any(|s| s.id == id) && !e.selected.remove(&id) {
                        e.selected.insert(id);
                    }
                }
                drop(state);
                c.refresh_remix();
            }
        });
        let weak = Rc::downgrade(self);
        d.on_trigger(move |id| {
            if let Some(c) = weak.upgrade() {
                if let Err(err) = c.remix_trigger(id as u32) {
                    c.remix_status(&err);
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.on_point(move |fraction| {
            if let Some(c) = weak.upgrade() {
                let frames = c
                    .remix
                    .borrow()
                    .editor
                    .as_ref()
                    .map(|e| e.source.identity.frames);
                if let (Some(ui), Some(frames)) = (c.ui.upgrade(), frames) {
                    let value =
                        (f64::from(fraction).clamp(0., 1.) * frames as f64).round() as usize;
                    ui.global::<RemixDialog>()
                        .set_marker(value.to_string().into());
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.on_drag(move |id| {
            let mut data = slint::DataTransfer::default();
            if let Some(c) = weak.upgrade() {
                data.set_user_data(Rc::new(Drag {
                    epoch: c.remix.borrow().generation,
                    id: id as u32,
                }));
            }
            data
        });
        let weak = Rc::downgrade(self);
        d.on_accepts(move |data, to| {
            weak.upgrade()
                .is_some_and(|c| c.remix_drag(data, to).is_some())
        });
        let weak = Rc::downgrade(self);
        d.on_move(move |data, to| {
            let Some(c) = weak.upgrade() else {
                return false;
            };
            let Some(from) = c.remix_drag(data, to) else {
                return false;
            };
            {
                let mut state = c.remix.borrow_mut();
                if let Some(e) = &mut state.editor {
                    c.engine.borrow().remix_stop();
                    e.position = None;
                    edit::move_before(e, from, to as u32);
                    state.generation = state.generation.wrapping_add(1);
                }
            }
            c.refresh_remix();
            true
        });
        let weak = Rc::downgrade(self);
        d.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.dismiss_remix();
            }
        });
    }
    fn remix_status(&self, text: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<RemixDialog>().set_status(text.into());
        }
    }
    fn remix_drag(&self, data: slint::DataTransfer, to: i32) -> Option<u32> {
        let payload = data.user_data()?.downcast::<Drag>().ok()?;
        let s = self.remix.borrow();
        let e = s.editor.as_ref()?;
        (s.open
            && s.pending.is_none()
            && e.take.is_none()
            && payload.epoch == s.generation
            && payload.id != to as u32
            && e.project.slices.iter().any(|x| x.id == payload.id)
            && e.project.slices.iter().any(|x| x.id == to as u32))
        .then_some(payload.id)
    }
    fn remix_select_source(&self, index: i32) {
        let deck = if index == 1 { DeckId::B } else { DeckId::A };
        let mut state = self.remix.borrow_mut();
        if state.pending.is_some() || state.editor.as_ref().is_some_and(|e| e.take.is_some()) {
            return;
        }
        let engine = self.engine.borrow();
        let Some(source) = engine
            .remix_material(deck)
            .filter(|m| m.identity.frames > 0)
        else {
            self.remix_status("Load a track on the source deck.");
            return;
        };
        engine.remix_stop();
        drop(engine);
        state.generation = state.generation.wrapping_add(1);
        state.playhead = None;
        state.editor = Some(Editor {
            deck,
            project: Project::new(&source),
            source,
            selected: BTreeSet::new(),
            position: None,
            playback: Playback::Arrangement,
            take: None,
            presets: Vec::new(),
        });
        drop(state);
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<RemixDialog>();
            d.set_mode(0);
            d.set_interval(0);
            d.set_marker(Default::default());
            d.set_repeat(false);
            d.set_description(Default::default());
            d.set_name(Default::default());
            d.set_pattern_index(0);
            d.set_preset_index(0);
            d.set_status(Default::default());
        }
        self.refresh_remix();
        if let Err(e) = self.remix_file(17) {
            self.remix_status(&e);
        }
    }
    fn remix_trigger(&self, id: u32) -> Result<(), String> {
        let mut state = self.remix.borrow_mut();
        let e = state
            .editor
            .as_mut()
            .ok_or("Load a track on the source deck.")?;
        let slice = *e
            .project
            .slices
            .iter()
            .find(|s| s.id == id)
            .ok_or("Slice is unavailable.")?;
        if e.take
            .as_ref()
            .is_some_and(|t| t.actions() >= remix::MAX_EVENTS)
        {
            return Err("Take event limit reached. Finish the take.".into());
        }
        let engine = self.engine.borrow();
        if !engine.remix_matches(e.deck, &e.source) {
            return Err("Remix source changed.".into());
        }
        let pos = engine.remix_play(e.source.clone(), Program::Trigger(slice))?;
        e.playback = Playback::Trigger(id);
        if let Some(t) = &mut e.take {
            t.receipts.push((pos.clone(), slice));
        }
        e.position = Some(pos);
        Ok(())
    }
    pub(super) fn close_remix(&self) {
        let mut s = self.remix.borrow_mut();
        if !s.open {
            return;
        }
        self.engine.borrow().remix_stop();
        s.open = false;
        s.editor = None;
        s.pending = None;
        s.generation = s.generation.wrapping_add(1);
        s.playhead = None;
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<RemixDialog>();
            d.set_rows(Default::default());
            d.set_waveform(Default::default());
            d.set_boundaries(Default::default());
            d.set_progress(-1.);
            d.set_patterns(Default::default());
            d.set_presets(Default::default());
            d.set_track(Default::default());
            d.set_cursor(-1.);
            d.set_playing(0);
            d.set_recording(false);
            d.set_busy(false);
            d.set_take_events(0);
            d.set_take_length(Default::default());
            ui.close_dialog(DialogPage::LiveRemix);
        }
    }
    pub(super) fn dismiss_remix(&self) -> bool {
        let s = self.remix.borrow();
        if s.open && (s.pending.is_some() || s.editor.as_ref().is_some_and(|e| e.take.is_some())) {
            self.remix_status("Finish the remix take or file operation first.");
            return false;
        }
        drop(s);
        self.close_remix();
        true
    }
    pub(super) fn remix_in_use(&self) -> bool {
        self.remix.borrow().editor.as_ref().is_some_and(|e| {
            e.take.is_some()
                || e.position
                    .as_ref()
                    .is_some_and(|p| !p.done.load(Ordering::Acquire))
        })
    }
    pub(super) fn finish_remix(&self) {
        if self
            .remix
            .borrow()
            .editor
            .as_ref()
            .is_some_and(|e| e.take.is_some())
        {
            if let Err(err) = self.remix_action(9) {
                self.remix_status(&err);
            }
        }
        let pending = self.remix.borrow_mut().pending.take();
        if let Some(rx) = pending {
            if let Err(err) = rx
                .recv()
                .map_err(|e| e.to_string())
                .and_then(|r| r.map(|_| ()))
            {
                self.remix_status(&err);
            }
        }
        self.close_remix();
    }
    fn refresh_remix(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<RemixDialog>();
        let s = self.remix.borrow();
        let Some(e) = &s.editor else { return };
        d.set_track(e.source.title.as_str().into());
        d.set_deck(if e.deck == DeckId::A { 0 } else { 1 });
        d.set_busy(s.pending.is_some());
        d.set_waveform(waveform(e));
        d.set_boundaries(performance::timeline(&e.project.slices));
        if e.position.is_none() {
            d.set_progress(-1.);
            d.set_cursor(-1.);
            d.set_playing(0);
        }
        d.set_recording(e.take.is_some());
        d.set_rows(
            Rc::new(VecModel::from(
                e.project
                    .slices
                    .iter()
                    .enumerate()
                    .map(|(i, slice)| RemixRow {
                        id: slice.id as i32,
                        chosen: e.selected.contains(&slice.id),
                        tint: {
                            let [r, g, b] = performance::color(slice.tint);
                            slint::Color::from_rgb_u8(r, g, b)
                        },
                        label: format!(
                            "{} · {}{} · {:.3} – {:.3} s{}",
                            i + 1,
                            e.project
                                .labels
                                .get(&slice.id)
                                .cloned()
                                .unwrap_or_else(|| format!("#{:02}", slice.id)),
                            if slice.looped { " ↻" } else { "" },
                            slice.start as f64 / f64::from(e.source.identity.rate),
                            slice.end as f64 / f64::from(e.source.identity.rate),
                            if !slice.fx.bypass && slice.fx != Fx::default() {
                                " · FX"
                            } else {
                                ""
                            }
                        )
                        .into(),
                    })
                    .collect::<Vec<_>>(),
            ))
            .into(),
        );
        d.set_patterns(string_model(
            e.project
                .patterns
                .iter()
                .map(|p| performance::preview(p, e.source.identity.rate)),
        ));
        d.set_presets(string_model(
            e.presets.iter().map(|(n, desc)| format!("{n} · {desc}")),
        ));
        if let Some(slice) = e.project.slices.iter().find(|s| e.selected.contains(&s.id)) {
            let fx = slice.fx;
            d.set_slice_label(
                e.project
                    .labels
                    .get(&slice.id)
                    .map_or("", String::as_str)
                    .into(),
            );
            d.set_gain(i32::from(slice.gain));
            d.set_tint(i32::from(slice.tint));
            d.set_looped(slice.looped);
            d.set_wet(i32::from(fx.wet));
            d.set_bypass(fx.bypass);
            d.set_reverse(fx.reverse);
            d.set_pitch(i32::from(fx.pitch));
            d.set_filter(i32::from(fx.filter));
            d.set_delay(i32::from(fx.delay));
            d.set_reverb(i32::from(fx.reverb));
        } else {
            d.set_slice_label(Default::default());
            d.set_gain(100);
            d.set_tint(0);
            d.set_looped(false);
            d.set_wet(100);
            d.set_bypass(false);
            d.set_reverse(false);
            d.set_pitch(0);
            d.set_filter(0);
            d.set_delay(0);
            d.set_reverb(0);
        }
        if e.take.is_none() {
            d.set_take_events(
                e.project
                    .take
                    .as_ref()
                    .map_or(0, |t| t.triggers.len() as i32),
            );
            d.set_take_length(e.project.take.as_ref().map_or_else(Default::default, |t| {
                format!("{:.2} s", t.end as f64 / f64::from(t.rate)).into()
            }));
        }
    }
    pub(super) fn poll_remix(&self) {
        if !self.remix.borrow().open {
            return;
        }
        self.poll_remix_file();
        let mut state = self.remix.borrow_mut();
        let Some(e) = &state.editor else { return };
        let engine = self.engine.borrow();
        if !engine.remix_matches(e.deck, &e.source) {
            let taking = e.take.is_some();
            let pending = state.pending.is_some();
            drop(engine);
            drop(state);
            if taking {
                if let Err(err) = self.remix_action(9) {
                    self.remix_status(&err);
                }
                return;
            }
            if pending {
                return;
            }
            self.close_remix();
            if let Some(ui) = self.ui.upgrade() {
                ui.set_status("Remix source changed.".into());
            }
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<RemixDialog>();
        if let Some(t) = &e.take {
            let elapsed = engine.rendered_frames().saturating_sub(t.start);
            d.set_take_events(t.actions() as i32);
            d.set_take_length(format!("{:.1} s", elapsed as f64 / f64::from(t.rate)).into());
        }
        let pos = e
            .position
            .as_ref()
            .filter(|p| !p.done.load(Ordering::Acquire))
            .map(|p| {
                (
                    p.slice.load(Ordering::Relaxed),
                    p.cursor.load(Ordering::Relaxed),
                )
            });
        let length = e.source.identity.frames;
        d.set_progress(
            e.position
                .as_ref()
                .filter(|p| !p.done.load(Ordering::Acquire))
                .map_or(-1., |p| p.progress().clamp(0., 1.)),
        );
        if state.playhead != pos {
            state.playhead = pos;
            d.set_playing(pos.map_or(0, |p| p.0 as i32));
            d.set_cursor(
                pos.filter(|p| p.0 > 0)
                    .map_or(-1., |p| p.1 as f32 / length as f32),
            );
        }
    }
}
