//! Two reusable render slots. The private slot yields to preparation and transitions.
use super::{
    manager::Manager,
    targets::Targets,
    visualizer::{Selection, Worker},
    Session,
};
use crate::{AppWindow, RemoteControls, VisualManager};
use drdj_remote::RequestId;
use drdj_visuals::*;
use slint::ComponentHandle;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
#[cfg(test)]
mod tests;
type Size = (u32, u32);
#[derive(Default)]
struct Slot {
    worker: Option<Worker>,
    serial: u64,
    active: bool,
    path: Option<PathBuf>,
    rgb: Vec<u8>,
    size: Size,
    last: Option<Instant>,
    pcm: Vec<f32>,
    oldest: Option<Instant>,
}
impl Slot {
    fn clear(&mut self) {
        if self.active {
            if let Some(w) = &mut self.worker {
                w.stop()
            }
        }
        self.active = false;
        self.last = None;
        self.rgb.clear();
        self.pcm.clear()
    }
    fn set(&mut self, path: Option<PathBuf>) {
        self.clear();
        self.serial = self.serial.wrapping_add(1);
        self.path = path;
        self.active = true;
    }
    fn feed(&mut self, input: &[f32]) {
        if self.active {
            if self
                .oldest
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(100))
            {
                self.pcm.clear();
            }
            if self.pcm.is_empty() {
                self.oldest = Some(Instant::now());
            }
            self.pcm.extend_from_slice(input);
            let extra = self.pcm.len().saturating_sub(8820);
            if extra > 0 {
                self.pcm.drain(..extra);
            }
        }
    }
    fn draw(&mut self, size: Size, preview: bool) -> Result<bool, String> {
        if !self.active || size.0 == 0 || size.1 == 0 {
            return Ok(false);
        }
        if self.worker.is_none() {
            self.worker = Some(Worker::start()?)
        }
        let w = self.worker.as_mut().unwrap();
        let mut changed = false;
        let id = RequestId {
            session: self.serial,
            request: u64::from(preview),
        };
        if let Some(frame) = w.poll()? {
            if frame.id == id && frame.size == size {
                frame.preset?;
                if frame.rgb.len() != size.0 as usize * size.1 as usize * 3 {
                    return Err("Invalid frame".into());
                }
                w.recycle(std::mem::replace(&mut self.rgb, frame.rgb));
                self.size = size;
                changed = true;
            }
        }
        if w.ready()
            && (!preview
                || self
                    .last
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs_f64(1. / 15.)))
        {
            self.last = Some(Instant::now());
            w.submit(
                id,
                size,
                Selection {
                    current: self.path.clone(),
                },
                std::mem::take(&mut self.pcm),
            )?;
        }
        Ok(changed)
    }
    fn valid(&self, size: Size) -> bool {
        self.active && self.size == size && !self.rgb.is_empty()
    }
}
fn image(bytes: &[u8], size: Size) -> slint::Image {
    slint::Image::from_rgb8(
        slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(bytes, size.0, size.1),
    )
}
#[derive(Clone)]
pub(super) enum Wish {
    Step(Step),
    Take(Option<Id>),
}
struct Pending {
    wish: Wish,
    id: Option<Id>,
    step: Step,
    immediate: bool,
    auto: bool,
    due: Instant,
    gate: Gate,
    revision: u64,
    fade: Option<(Instant, Duration)>,
}
#[derive(Default)]
pub(super) struct Stage {
    live: Slot,
    other: Slot,
    preview: Option<Id>,
    pending: Option<Pending>,
    queued: Option<Wish>,
    mix: Vec<u8>,
    last: Option<usize>,
    capturing: bool,
    preview_hold: Option<Instant>,
    last_frame: Option<Instant>,
    recovery: bool,
    pub black: bool,
    retry: Option<Wish>,
    deadline: Option<Instant>,
}
impl Stage {
    pub fn stop(&mut self) {
        self.live.clear();
        self.cancel();
        self.black = false;
        self.queued = None;
        self.deadline = None;
        self.retry = None;
        self.last_frame = None;
        self.recovery = false;
    }
    fn cancel(&mut self) {
        self.pending = None;
        self.other.clear();
        self.preview = None
    }
    pub fn retry(&mut self) {
        if let Some(w) = self.retry.take() {
            self.request(w)
        }
    }
    pub fn immediate(&mut self, ui: &AppWindow) {
        if let Some(p) = self
            .pending
            .as_mut()
            .filter(|p| !p.auto && p.fade.is_none())
        {
            p.immediate = true
        } else {
            let v = ui.global::<VisualManager>();
            v.set_immediate(!v.get_immediate())
        }
    }
    pub fn request(&mut self, w: Wish) {
        if self.pending.as_ref().is_some_and(|p| p.fade.is_none()) {
            self.cancel()
        }
        self.queued = Some(w)
    }
    fn start(&mut self, m: &mut Manager, ui: &AppWindow, wish: Wish, auto: bool, due: Instant) {
        let v = ui.global::<VisualManager>();
        let (id, step) = match &wish {
            Wish::Take(id) => (id.clone(), Step::Direct),
            Wish::Step(step) => {
                let Some(id) = m.order.candidates(*step).first().cloned() else {
                    if !auto || m.order.pool().is_empty() {
                        v.set_error(v.get_empty())
                    }
                    if auto {
                        m.stop(ui)
                    }
                    return;
                };
                (Some(id), *step)
            }
        };
        if let Some(i) = &id {
            if m.catalog.entry(i).is_none() || i.path(&m.p.roots).is_none() {
                v.set_error(v.get_disabled());
                return;
            }
        }
        self.cancel();
        v.set_preview(Default::default());
        v.set_next(
            id.as_ref()
                .map(|i| m.label(i))
                .unwrap_or_else(|| "Orbit".into())
                .into(),
        );
        let immediate = !auto && v.get_immediate();
        if !auto {
            v.set_immediate(false);
        }
        self.pending = Some(Pending {
            immediate,
            wish,
            id,
            step,
            auto,
            due,
            gate: Gate::default(),
            revision: m.revision,
            fade: None,
        });
    }
    fn ready(
        p: &mut Pending,
        m: &Manager,
        ui: &AppWindow,
        beats: &mut dyn FnMut() -> [Option<Beat>; 2],
        last: &mut Option<usize>,
        now: Instant,
    ) -> bool {
        if !m.p.quantize || p.immediate {
            return now >= p.due;
        }
        let beat = reference(beats(), m.p.beat, *last);
        let v = ui.global::<VisualManager>();
        if let Some((i, _)) = beat {
            *last = Some(i);
            v.set_phase(format!("{} · {}", v.get_waiting(), if i == 0 { "A" } else { "B" }).into())
        } else {
            v.set_phase(v.get_timed())
        }
        p.gate.ready(now, p.due, beat, Duration::from_millis(8))
    }
    fn preview(&mut self, m: &mut Manager, ui: &AppWindow) {
        let v = ui.global::<VisualManager>();
        let size = (480, 270);
        let paused = self.pending.is_some()
            || self
                .preview_hold
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        v.set_paused(m.preview.is_some() && paused);
        if self.pending.is_some() {
            return;
        }
        let desired = m.preview.clone().filter(|_| !paused);
        if self.preview != desired {
            self.other.clear();
            v.set_preview(Default::default());
            self.preview = desired;
            if let Some(path) = self.preview.as_ref().and_then(|i| i.path(&m.p.roots)) {
                if !cfg!(windows) && self.other.worker.is_none() {
                    self.other.worker = self.live.worker.take()
                }
                self.other.set(Some(path))
            }
        }
        if self.preview.is_some() {
            match self.other.draw(size, true) {
                Ok(true) => v.set_preview(image(&self.other.rgb, size)),
                Err(e) => {
                    self.cancel();
                    v.set_error(e.into());
                    v.set_previewing(false);
                    m.preview = None;
                    v.set_preview(Default::default())
                }
                _ => {}
            }
        }
    }
    fn failed(&mut self, m: &mut Manager, ui: &AppWindow, e: String) {
        let Some(p) = self.pending.take() else { return };
        self.other.clear();
        let v = ui.global::<VisualManager>();
        v.set_error(e.into());
        self.retry = Some(p.wish.clone());
        v.set_retry(true);
        if !cfg!(windows) {
            self.recovery = true;
        }
        if matches!(p.wish, Wish::Step(_)) {
            if let Some(id) = p.id {
                m.rejected.insert(id);
                m.pool(ui, false);
                if !p.auto || m.clock.due().is_some() {
                    self.start(m, ui, p.wish, p.auto, p.due)
                }
            }
        } else if p.auto {
            m.stop(ui)
        }
    }
    fn live_frame(&mut self, m: &mut Manager, ui: &AppWindow, size: Size) -> Result<bool, String> {
        if !self.black
            && !self.live.active
            && (cfg!(windows) || self.pending.is_none() || self.recovery)
        {
            let path = match m.order.current() {
                Some(i) => Some(i.path(&m.p.roots).ok_or("Preset offline")?),
                None => None,
            };
            if !cfg!(windows) && self.live.worker.is_none() {
                self.live.worker = self.other.worker.take()
            }
            self.live.set(path);
        }
        let changed = self.live.draw(size, false)?;
        if changed {
            self.recovery = false;
            self.deadline = None;
            if self
                .last_frame
                .is_some_and(|t| t.elapsed() > Duration::from_millis(65))
                && self.preview.is_some()
            {
                self.preview_hold = Some(Instant::now())
            }
            self.last_frame = Some(Instant::now());
            if ui.global::<VisualManager>().get_live_name().is_empty() {
                Self::label(m, ui);
                if m.clock.due().is_some() {
                    m.clock.start(Instant::now(), m.p.seconds)
                }
            }
        }
        Ok(changed)
    }
    fn label(m: &Manager, ui: &AppWindow) {
        let text = m
            .order
            .current()
            .map(|i| m.label(i))
            .unwrap_or_else(|| "DrDJ – Orbit".into());
        ui.global::<RemoteControls>()
            .set_detail(text.as_str().into());
        ui.global::<VisualManager>().set_live_name(text.into());
    }
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        ui: &AppWindow,
        session: Option<&Session>,
        m: &mut Manager,
        targets: &mut Targets,
        capture: &mut dyn FnMut(bool, &mut Vec<f32>),
        beats: &mut dyn FnMut() -> [Option<Beat>; 2],
    ) -> Result<(), String> {
        let v = ui.global::<VisualManager>();
        let now = Instant::now();
        let mut pcm = vec![];
        let active = session.is_some() || m.preview.is_some();
        if active || self.capturing {
            capture(active, &mut pcm);
            self.capturing = active
        }
        self.live.feed(&pcm);
        self.other.feed(&pcm);
        if self.pending.as_ref().is_some_and(|p| {
            p.fade.is_none()
                && ((p.auto && (m.clock.due() != Some(p.due) || p.revision != m.revision))
                    || p.id.as_ref().is_some_and(|i| {
                        i.path(&m.p.roots) != self.other.path && self.other.active
                    }))
        }) {
            self.cancel();
            m.upcoming(ui)
        }
        let Some(session) = session else {
            self.preview(m, ui);
            return Ok(());
        };
        let dims = targets.size(session);
        let size = (dims.width, dims.height);
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        if self.deadline.is_some_and(|t| now >= t) {
            return Err("projectM timeout".into());
        }
        let mut changed = self.live_frame(m, ui, size)?;
        if let Some(t) = m.clock.remaining(now) {
            v.set_remaining(t.as_secs_f64().ceil() as i32)
        }
        if self.pending.is_none() && (self.live.valid(size) || self.black) {
            if let Some(wish) = self.queued.take() {
                self.start(m, ui, wish, false, now)
            } else if let Some(due) = m.clock.due().filter(|d| *d <= now + Duration::from_secs(2)) {
                self.start(m, ui, Wish::Step(Step::Next), true, due)
            }
        }
        self.preview(m, ui);
        let mut mixed = false;
        if let Some(p) = &mut self.pending {
            if !self.other.active {
                if !cfg!(windows) {
                    if (self.recovery && !self.black)
                        || !Self::ready(p, m, ui, beats, &mut self.last, now)
                    {
                        if changed {
                            let frame = image(&self.live.rgb, size);
                            targets.frame(&frame, &self.live.rgb, size);
                            if v.get_opened() {
                                v.set_live(frame.clone())
                            }
                            session.view.set_visual(frame);
                        }
                        return Ok(());
                    }
                    self.deadline = Some(now + Duration::from_secs(10));
                    self.live.clear();
                    std::mem::swap(&mut self.live, &mut self.other);
                }
                self.other
                    .set(p.id.as_ref().and_then(|i| i.path(&m.p.roots)));
            }
            let update = match self.other.draw(size, false) {
                Ok(x) => x,
                Err(e) => {
                    self.failed(m, ui, e);
                    if self.black && self.pending.is_none() {
                        ui.global::<RemoteControls>().set_failed(true);
                        self.deadline = None;
                    }
                    return Ok(());
                }
            };
            if self.other.valid(size)
                && (p.fade.is_some()
                    || !cfg!(windows)
                    || Self::ready(p, m, ui, beats, &mut self.last, now))
            {
                let (start, length) = *p.fade.get_or_insert_with(|| {
                    let soft = cfg!(windows)
                        && m.p.soft
                        && self.live.valid(size)
                        && self
                            .last_frame
                            .is_some_and(|t| t.elapsed() < Duration::from_millis(80));
                    v.set_phase(if soft { v.get_fading() } else { v.get_cut() });
                    (
                        now,
                        if soft {
                            Duration::from_millis(m.p.fade_ms.into())
                        } else {
                            Duration::ZERO
                        },
                    )
                });
                if now - start >= length
                    || !self.live.valid(size)
                    || self
                        .last_frame
                        .is_none_or(|t| t.elapsed() > Duration::from_millis(125))
                {
                    std::mem::swap(&mut self.live, &mut self.other);
                    self.other.clear();
                    let p = self.pending.take().unwrap();
                    self.black = false;
                    self.deadline = None;
                    self.retry = None;
                    v.set_retry(false);
                    m.order.commit(p.id, p.step);
                    Self::label(m, ui);
                    m.upcoming(ui);
                    m.clock.restart_if_running(now, m.p.seconds);
                    self.last_frame = Some(now);
                    changed = true;
                    v.set_phase(Default::default());
                } else {
                    changed |= update;
                    if changed {
                        mixed = blend(
                            &self.live.rgb,
                            &self.other.rgb,
                            now - start,
                            length,
                            &mut self.mix,
                        )
                    }
                }
            }
        }
        if self.black && self.pending.is_none() {
            ui.global::<RemoteControls>().set_failed(true);
            self.deadline = None;
        }
        if changed {
            let bytes = if mixed { &self.mix } else { &self.live.rgb };
            let frame = image(bytes, size);
            targets.frame(&frame, bytes, size);
            if v.get_opened() {
                v.set_live(frame.clone())
            }
            session.view.set_visual(frame);
        }
        Ok(())
    }
}
