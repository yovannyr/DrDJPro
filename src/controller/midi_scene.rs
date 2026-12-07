use super::{set_planning::Lane, *};
use crate::{
    cancellation::Cancellation,
    midi_file::Note,
    midi_scene::{Event, Groove, Role, Scene},
};
mod music;
mod scale;

enum Output {
    Loaded(Scene, PathBuf),
    Saved(PathBuf),
    Exported(PathBuf),
    Transcribed(Scene),
    Linked(Scene),
    Audio(crate::playback::PreviewClip),
    Loop(music::LoopAudio),
}
#[derive(Default)]
pub(super) struct State {
    view: Option<AppWindow>,
    draft: Scene,
    undo: Option<Scene>,
    selected: Option<usize>,
    scale: scale::ScaleState,
    work: Lane<Output>,
    owner: Option<(std::rc::Weak<DualDeckEngine>, u64)>,
    variants: Option<[Vec<Note>; 2]>,
    loop_control: Option<crate::playback::SceneLoopControl>,
    variant: u8,
}
fn role(i: i32) -> Option<Role> {
    match i {
        0 => Some(Role::Melody),
        1 => Some(Role::Accompaniment),
        2..=5 => Some(Role::Pad((i - 2) as u8)),
        _ => None,
    }
}
fn role_index(r: Role) -> i32 {
    match r {
        Role::Melody => 0,
        Role::Accompaniment => 1,
        Role::Pad(p) => i32::from(p) + 2,
    }
}
fn role_name(r: Role) -> String {
    match r {
        Role::Melody => "Melody".into(),
        Role::Accompaniment => "Accompaniment".into(),
        Role::Pad(i) => format!("Pad {}", i + 1),
    }
}
impl State {
    fn stop_audio(&mut self) {
        self.loop_control = None;
        if let Some((device, epoch)) = self.owner.take() {
            self.work.cancel();
            if let Some(e) = device.upgrade().filter(|e| e.preview_epoch() == epoch) {
                e.stop_tempo_preview();
            }
        }
    }
    fn replace(&mut self, draft: Scene, notice: &str) {
        if let Err(e) = draft.validate() {
            self.status(&e);
            return;
        }
        self.stop_audio();
        self.work.cancel();
        self.variants = None;
        self.undo = Some(std::mem::replace(&mut self.draft, draft));
        self.selected = self.selected.filter(|i| *i < self.draft.events.len());
        self.scale.reset(self.draft.key.as_deref());
        if let Some(v) = &self.view {
            let source = self.draft.source.as_ref();
            v.scene_dialog().set_source_start(
                (source.map_or(0, |s| s.start_ms) as f64 / 1000.)
                    .to_string()
                    .into(),
            );
            v.scene_dialog().set_source_length(
                (source.map_or(8000, |s| s.length_ms) as f64 / 1000.)
                    .to_string()
                    .into(),
            );
            v.scene_dialog()
                .set_source_kind(match source.map(|s| s.kind).unwrap_or_default() {
                    crate::midi_scene::SourceKind::Original => 0,
                    crate::midi_scene::SourceKind::Bass => 1,
                    crate::midi_scene::SourceKind::Vocals => 2,
                });
        }
        self.publish();
        self.status(notice);
    }
    fn undo(&mut self) {
        if let Some(old) = self.undo.take() {
            self.replace(old, "Original scene restored.");
            self.undo = None;
            self.publish();
        }
    }
    fn status(&self, s: &str) {
        if let Some(v) = &self.view {
            v.scene_dialog().set_status(s.into());
        }
    }
    fn publish(&self) {
        let Some(v) = &self.view else {
            return;
        };
        let t = self.draft.timing;
        v.scene_dialog().set_bpm(t.bpm.to_string().into());
        v.scene_dialog().set_numerator(t.numerator.into());
        v.scene_dialog().set_denominator(t.denominator.into());
        v.scene_dialog().set_bars(
            (u64::from(t.end_tick) * u64::from(t.denominator)
                / (u64::from(t.ppq) * 4 * u64::from(t.numerator)))
            .max(1) as i32,
        );
        v.scene_dialog()
            .set_key(self.draft.key.as_deref().unwrap_or("").into());
        v.scene_dialog().set_mask(self.draft.groove.mask.into());
        v.scene_dialog()
            .set_intensity(self.draft.groove.intensity.into());
        v.scene_dialog()
            .set_max_ms(self.draft.groove.window_ms.into());
        v.scene_dialog().set_source_label(
            self.draft
                .source
                .as_ref()
                .map(|s| {
                    format!(
                        "{} · {:.3}–{:.3} s",
                        s.path.display(),
                        s.start_ms as f64 / 1000.,
                        (s.start_ms + s.length_ms) as f64 / 1000.
                    )
                })
                .unwrap_or_default()
                .into(),
        );
        v.scene_dialog().set_variants_ready(self.variants.is_some());
        v.scene_dialog().set_can_undo(self.undo.is_some());
        v.scene_dialog()
            .set_selected(self.selected.map_or(-1, |i| i as i32));
        self.scale.publish(v);
        v.scene_dialog().set_rows(ModelRc::new(VecModel::from(
            self.draft
                .rendered()
                .iter()
                .enumerate()
                .map(|(i, e)| crate::SceneEventRow {
                    role: role_index(e.role),
                    note: e.note.pitch.into(),
                    tick: e.note.start.to_string().into(),
                    base: self.draft.events[i].note.start.to_string().into(),
                    duration: e.note.duration.to_string().into(),
                    velocity: e.note.velocity.into(),
                    uncertain: e.uncertain,
                    approved: e.approved,
                })
                .collect::<Vec<_>>(),
        )));
        if let Some(e) = self.selected.and_then(|i| self.draft.events.get(i)) {
            v.scene_dialog().set_role_index(role_index(e.role));
            v.scene_dialog()
                .set_start_tick(e.note.start.to_string().into());
            v.scene_dialog()
                .set_duration_tick(e.note.duration.to_string().into());
            v.scene_dialog().set_pitch(e.note.pitch.into());
            v.scene_dialog().set_velocity(e.note.velocity.into());
            v.scene_dialog().set_approved(e.approved);
        }
    }
}
fn filename(v: &AppWindow) -> Result<String, String> {
    let name = v.scene_dialog().get_scene_name();
    let n = name.trim();
    if n.is_empty()
        || n.chars().count() > 64
        || n.ends_with('.')
        || n.chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || n == "."
        || n == ".."
    {
        return Err("Use a simple scene filename of up to 64 characters.".into());
    }
    Ok(n.to_string())
}
impl AudioController {
    pub(super) fn open_midi_scene(self: &Rc<Self>) -> Result<(), String> {
        if self.scene.borrow().view.is_some() {
            return Ok(());
        }
        let v = self.ui.upgrade().ok_or("Main window closed.")?;
        self.wire_scene_scale(&v);
        self.wire_scene_music(&v);
        let w = Rc::downgrade(self);
        v.scene_dialog().on_undo_scene(move || {
            if let Some(c) = w.upgrade() {
                c.scene.borrow_mut().undo();
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_stop_scene(move || {
            if let Some(c) = w.upgrade() {
                c.scene.borrow_mut().stop_audio();
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_choose_event(move |i| {
            if let Some(c) = w.upgrade() {
                let mut s = c.scene.borrow_mut();
                s.selected = usize::try_from(i)
                    .ok()
                    .filter(|i| *i < s.draft.events.len());
                s.publish();
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_set_timing(move || {
            if let Some(c) = w.upgrade() {
                c.scene_timing();
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_edit_event(move |mode| {
            if let Some(c) = w.upgrade() {
                c.edit_scene_event(mode);
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_set_groove(move || {
            if let Some(c) = w.upgrade() {
                let mut s = c.scene.borrow_mut();
                if let Some(v) = &s.view {
                    let mut d = s.draft.clone();
                    d.groove = Groove {
                        mask: v.scene_dialog().get_mask() as u8,
                        intensity: v.scene_dialog().get_intensity() as u8,
                        window_ms: v.scene_dialog().get_max_ms() as u16,
                    };
                    s.replace(d, "Groove applied to selected pad lanes.");
                }
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_hear_groove(move || {
            if let Some(c) = w.upgrade() {
                let mut s = c.scene.borrow_mut();
                s.stop_audio();
                let e = c.engine.borrow();
                let result = s
                    .draft
                    .groove_pattern()
                    .and_then(|(p, b)| e.audition_phrase(&p, b));
                match result {
                    Ok(()) => {
                        s.owner = Some((Rc::downgrade(&e), e.preview_epoch()));
                        s.status("Sampler groove playing in headphones.");
                    }
                    Err(err) => s.status(&err),
                }
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_file(move |op| {
            if let Some(c) = w.upgrade() {
                c.scene_file(op);
            }
        });
        let w = Rc::downgrade(self);
        v.scene_dialog().on_dismiss(move || {
            if let Some(c) = w.upgrade() {
                c.close_scene();
            }
        });
        v.open_dialog(crate::DialogPage::Scene);
        let mut s = self.scene.borrow_mut();
        s.view = Some(v);
        let key = s.draft.key.clone();
        s.scale.reset(key.as_deref());
        s.publish();
        Ok(())
    }
    pub(super) fn close_scene(&self) {
        let mut s = self.scene.borrow_mut();
        s.stop_audio();
        s.work.cancel();
        if let Some(v) = s.view.take() {
            v.close_dialog(crate::DialogPage::Scene);
        }
    }
    fn scene_timing(&self) {
        let mut s = self.scene.borrow_mut();
        let Some(v) = &s.view else {
            return;
        };
        let mut d = s.draft.clone();
        let Ok(bpm) = v.scene_dialog().get_bpm().trim().parse::<f64>() else {
            s.status("Enter a BPM from 40 to 240.");
            return;
        };
        let n = v.scene_dialog().get_numerator() as u8;
        let den = v.scene_dialog().get_denominator() as u8;
        if den == 0 {
            return;
        }
        let key = v.scene_dialog().get_key();
        if key.trim().is_empty() {
            d.key = None;
        } else {
            let Some(k) = crate::chord_passage::canonical_chord(key.trim()) else {
                s.status("Enter a major or minor key, for example C:maj or Dm.");
                return;
            };
            d.key = Some(k);
        }
        d.timing.bpm = bpm;
        d.timing.numerator = n;
        d.timing.denominator = den;
        d.timing.end_tick =
            u32::from(d.timing.ppq) * 4 * u32::from(n) * v.scene_dialog().get_bars() as u32
                / u32::from(den);
        d.tempo_confirmed = true;
        s.replace(d, "Scene timing and key confirmed.");
    }
    fn edit_scene_event(&self, op: i32) {
        let mut s = self.scene.borrow_mut();
        let Some(v) = &s.view else {
            return;
        };
        let mut d = s.draft.clone();
        if op == 2 {
            if let Some(i) = s.selected {
                d.events.remove(i);
            } else {
                return;
            }
        } else {
            let Some(r) = role(v.scene_dialog().get_role_index()) else {
                return;
            };
            let (Ok(start), Ok(duration)) = (
                v.scene_dialog().get_start_tick().trim().parse(),
                v.scene_dialog().get_duration_tick().trim().parse(),
            ) else {
                s.status("Use whole MIDI ticks.");
                return;
            };
            let e = Event {
                role: r,
                note: Note {
                    start,
                    duration,
                    pitch: v.scene_dialog().get_pitch() as u8,
                    velocity: v.scene_dialog().get_velocity() as u8,
                    channel: match r {
                        Role::Melody => 0,
                        Role::Accompaniment => 1,
                        Role::Pad(_) => 9,
                    },
                },
                approved: v.scene_dialog().get_approved(),
                uncertain: false,
            };
            if op == 0 {
                d.events.push(e);
            } else if op == 1 {
                if let Some(i) = s.selected {
                    d.events[i] = e;
                } else {
                    return;
                }
            } else {
                return;
            }
        }
        s.replace(d, "Scene events updated.");
    }
    fn scene_file(&self, mode: i32) {
        let mut s = self.scene.borrow_mut();
        if mode == 0 {
            s.replace(Scene::default(), "New scene.");
            return;
        }
        let Some(v) = &s.view else {
            return;
        };
        let mut dialog = rfd::FileDialog::new()
            .set_parent(&v.window().window_handle())
            .add_filter("Dr. DJ Pro MIDI scene", &["drdjscene.json"]);
        if mode != 1 {
            match filename(v) {
                Ok(name) => dialog = dialog.set_file_name(format!("{name}.drdjscene.json")),
                Err(error) => {
                    s.status(&error);
                    return;
                }
            }
        }
        let draft = s.draft.clone();
        s.stop_audio();
        s.work.submit(Box::new(move |cancel| {
            let path = if mode == 1 {
                dialog.pick_file()
            } else {
                dialog.save_file()
            }
            .ok_or("File operation cancelled.")?;
            cancel.check()?;
            if mode == 1 {
                let scene = Scene::read(&path, cancel)?;
                Ok(Output::Loaded(scene, path))
            } else {
                draft.save(&path, cancel)?;
                Ok(Output::Saved(path))
            }
        }));
    }
    pub(super) fn poll_scene(&self) {
        let mut s = self.scene.borrow_mut();
        let result = s.work.poll();
        let Some(v) = s.view.as_ref().map(ComponentHandle::clone_strong) else {
            return;
        };
        let e = self.engine.borrow();
        let route = e.preview_route_available() && self.pending_device_switch.borrow().is_none();
        v.scene_dialog().set_route(route);
        if s.owner.as_ref().is_some_and(|(weak, epoch)| {
            !route
                || weak
                    .upgrade()
                    .is_none_or(|old| !Rc::ptr_eq(&old, &e) || old.preview_epoch() != *epoch)
        }) {
            s.stop_audio();
        }
        if let Some(result) = result {
            match result {
                Ok(Output::Loaded(draft, path)) => {
                    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                        v.scene_dialog()
                            .set_scene_name(name.trim_end_matches(".drdjscene.json").into());
                    }
                    s.replace(draft, "Scene opened.");
                }
                Ok(Output::Transcribed(d)) => s.replace(
                    d,
                    "Note draft ready. Inspect and approve the melody events.",
                ),
                Ok(Output::Linked(d)) => s.replace(d, "Source audio linked."),
                Ok(Output::Saved(p)) => s.status(&format!("Scene saved to {}", p.display())),
                Ok(Output::Exported(p)) => s.status(&format!("MIDI saved to {}", p.display())),
                Ok(Output::Audio(p)) if s.owner.is_some() => match e.play_sample_preview(&p) {
                    Ok(()) => {
                        s.owner = Some((Rc::downgrade(&e), e.preview_epoch()));
                        s.status("Playing in headphones.");
                    }
                    Err(err) => s.status(&err),
                },
                Ok(Output::Loop(p)) if s.owner.is_some() => {
                    match e.start_scene_loop(p.original, p.layers, p.rate, s.variant) {
                        Ok(handle) => {
                            s.owner = Some((Rc::downgrade(&e), e.preview_epoch()));
                            s.loop_control = Some(handle);
                            s.status("Loop playing. Switch accompaniment at the current musical position.");
                        }
                        Err(err) => s.status(&err),
                    }
                }
                Ok(_) => (),
                Err(err) => s.status(&err),
            }
        }
    }
}
