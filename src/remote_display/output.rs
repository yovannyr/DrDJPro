//! Control-thread owner shared by the toolbar and the manager.
#[cfg(feature = "projectm")]
use super::stage::{Stage, Wish};
use super::{manager::Manager, targets::Targets, DisplayMode, Session, SessionState};
use crate::{AppWindow, RemoteControls, VisualManager};
use slint::ComponentHandle;
use std::{cell::RefCell, rc::Rc};
type Capture = Box<dyn FnMut(bool, &mut Vec<f32>)>;
#[cfg(feature = "projectm")]
type Probe = std::sync::mpsc::Receiver<Result<(), String>>;
pub(super) struct Output {
    capture: Capture,
    manager: Manager,
    targets: Targets,
    #[cfg(feature = "projectm")]
    pub beats: Box<dyn FnMut() -> [Option<drdj_visuals::Beat>; 2]>,
    #[cfg(feature = "projectm")]
    stage: Stage,
    #[cfg(feature = "projectm")]
    probe: Option<Probe>,
}
impl Output {
    pub fn new(capture: Capture) -> Self {
        Self {
            capture,
            manager: Manager::default(),
            targets: Targets::default(),
            #[cfg(feature = "projectm")]
            beats: Box::new(|| [None, None]),
            #[cfg(feature = "projectm")]
            stage: Stage::default(),
            #[cfg(feature = "projectm")]
            probe: None,
        }
    }
    pub fn open(&mut self, ui: &AppWindow) {
        let c = ui.global::<RemoteControls>();
        c.set_opened(true);
        c.set_expanded(true);
        c.set_mode(0);
        c.set_fullscreen(false);
        c.set_failed(false);
        self.manager.order.clear_session();
        if !c.get_supported() {
            self.probe(ui)
        }
    }
    fn probe(&mut self, ui: &AppWindow) {
        let c = ui.global::<RemoteControls>();
        #[cfg(feature = "projectm")]
        {
            if self.probe.is_some() {
                return;
            }
            c.set_supported(false);
            c.set_detail(Default::default());
            // Even a metadata lookup can block for a disconnected network path.
            // Each session owns a fresh reply channel, never a shared result.
            let (send, receive) = std::sync::mpsc::channel();
            self.probe = Some(receive);
            if let Err(e) = std::thread::Builder::new()
                .name("projectM-probe".into())
                .spawn(move || {
                    let _ = send.send(drdj_projectm::availability());
                })
            {
                self.probe = None;
                c.set_detail(e.to_string().into());
            }
        }
        #[cfg(not(feature = "projectm"))]
        {
            c.set_supported(false);
            c.set_detail(c.get_unavailable());
        }
    }

    #[cfg(feature = "projectm")]
    pub fn poll_probe(&mut self, ui: &AppWindow) {
        use std::sync::mpsc::TryRecvError;
        let Some(probe) = &self.probe else { return };
        let status = match probe.try_recv() {
            Ok(status) => status,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("projectM probe stopped".into()),
        };
        self.probe = None;
        let controls = ui.global::<RemoteControls>();
        controls.set_supported(status.is_ok());
        controls.set_detail(status.err().unwrap_or_default().into());
    }

    pub fn stop(&mut self, ui: &AppWindow, s: &Session) {
        self.targets.stop(ui, s);
        self.manager.stop(ui);
        (self.capture)(false, &mut Vec::new());
        #[cfg(feature = "projectm")]
        self.stage.stop();
        let v = ui.global::<VisualManager>();
        v.set_retry(false);
        v.set_immediate(false);
        v.set_live_name(Default::default());
        v.set_live(Default::default());
        v.set_phase(Default::default());
    }
    pub fn tick(&mut self, ui: &AppWindow, s: Option<&Session>) -> Result<(), String> {
        self.manager.poll(ui);
        self.targets.poll(ui, s);
        #[cfg(feature = "projectm")]
        {
            self.poll_probe(ui);
            self.stage.tick(
                ui,
                s.filter(|s| {
                    s.mode == DisplayMode::Visualizer && !ui.global::<RemoteControls>().get_failed()
                }),
                &mut self.manager,
                &mut self.targets,
                &mut self.capture,
                &mut self.beats,
            )?;
        }
        Ok(())
    }
}
impl Session {
    pub(super) fn set_fullscreen(&self, ui: &AppWindow, value: bool) {
        if value {
            self.view.invoke_focus_display();
        }
        self.view.window().set_fullscreen(value);
        self.view.set_immersive(value);
        ui.global::<RemoteControls>().set_fullscreen(value);
    }

    pub(super) fn choose(&mut self, ui: &AppWindow, mode: DisplayMode) {
        let c = ui.global::<RemoteControls>();
        if self.closed.get()
            || mode == self.mode
            || (mode == DisplayMode::Visualizer && !c.get_supported())
        {
            return;
        }
        self.output.borrow_mut().stop(ui, self);
        if mode == DisplayMode::Visualizer {
            self.output.borrow_mut().manager.init(ui);
            if !cfg!(windows) {
                self.output.borrow_mut().manager.preview = None;
                ui.global::<VisualManager>().set_previewing(false);
            }
        }
        if mode == DisplayMode::Visualizer {
            // Move focus before Slint destroys the deck controls and their key scopes.
            self.view.invoke_focus_display();
        }
        self.select_mode(mode);
        self.view.set_visual(Default::default());
        c.set_mode(mode as i32);
        c.set_failed(false);
        #[cfg(all(windows, feature = "projectm"))]
        ui.window().request_redraw();
        if c.get_supported() {
            c.set_detail(Default::default());
        }
    }

    #[cfg(feature = "projectm")]
    pub(super) fn fail_visual(&self, ui: &AppWindow, reason: String) {
        let c = ui.global::<RemoteControls>();
        self.output.borrow_mut().stop(ui, self);
        self.view.set_visual(Default::default());
        c.set_failed(true);
        c.set_expanded(true);
        c.set_detail(reason.as_str().into());
        ui.global::<VisualManager>().set_error(reason.into());
    }
}
fn action<T: 'static>(
    ui: &AppWindow,
    state: &SessionState,
    f: impl Fn(&AppWindow, &mut Session, T) + 'static,
) -> impl Fn(T) {
    let weak = ui.as_weak();
    let state = Rc::downgrade(state);
    move |value| {
        if let (Some(ui), Some(state)) = (weak.upgrade(), state.upgrade()) {
            if let Some(session) = state.borrow_mut().as_mut().filter(|s| !s.closed.get()) {
                f(&ui, session, value);
            }
        }
    }
}

pub(super) fn wire(ui: &AppWindow, state: &SessionState, output: &Rc<RefCell<Output>>) {
    let c = ui.global::<RemoteControls>();
    let v = ui.global::<VisualManager>();
    output.borrow_mut().probe(ui);
    c.on_select_mode(action(ui, state, |ui, s, i| {
        if let Some(mode) = DisplayMode::from_index(i) {
            s.choose(ui, mode)
        }
    }));
    let toggle = action(ui, state, |ui, s, ()| {
        s.set_fullscreen(ui, !s.view.window().is_fullscreen())
    });
    c.on_toggle_fullscreen(move || toggle(()));
    let weak = ui.as_weak();
    c.on_choose_folder(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<VisualManager>().invoke_act("open".into())
        }
    });
    let weak = ui.as_weak();
    c.on_preset_step(move |i| {
        if let Some(ui) = weak.upgrade() {
            ui.global::<VisualManager>().invoke_act(
                match i.signum() {
                    -1 => "prev",
                    1 => "next",
                    _ => "retry",
                }
                .into(),
            )
        }
    });
    let weak = ui.as_weak();
    c.on_use_default(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<VisualManager>().invoke_act("orbit".into())
        }
    });
    let weak = ui.as_weak();
    let out = Rc::downgrade(output);
    v.on_select_row(move |i| {
        if let (Some(ui), Some(o)) = (weak.upgrade(), out.upgrade()) {
            o.borrow_mut().manager.select(&ui, i)
        }
    });
    let weak = ui.as_weak();
    v.on_browse(move |d| {
        if let Some(ui) = weak.upgrade() {
            let v = ui.global::<VisualManager>();
            use slint::Model;
            let n = v.get_rows().row_count() as i32;
            if n > 0 {
                v.invoke_select_row(v.get_row().saturating_add(d).clamp(0, n - 1))
            }
        }
    });
    let weak = ui.as_weak();
    let owner = Rc::downgrade(output);
    let current = Rc::downgrade(state);
    v.on_act(move |action| {
        let (Some(ui), Some(o), Some(state)) = (weak.upgrade(), owner.upgrade(), current.upgrade())
        else {
            return;
        };
        let mut state = state.borrow_mut();
        let s = state.as_mut().filter(|s| !s.closed.get());
        let mut out = o.borrow_mut();
        let v = ui.global::<VisualManager>();
        let c = ui.global::<RemoteControls>();
        let a = action.as_str();
        v.set_error(Default::default());
        out.manager.init(&ui);
        match a {
            "open" => {
                v.set_opened(true);
                out.manager.refresh(&ui, false);
                if !c.get_supported() {
                    out.probe(&ui)
                }
                let _ = out.targets.act(&ui, s.as_deref(), "refresh");
            }
            "add" | "relink" => {
                if v.get_busy() {
                    return;
                }
                let old = if a == "relink" {
                    out.manager
                        .p
                        .roots
                        .get(v.get_folder() as usize)
                        .map(|r| r.id)
                } else {
                    None
                };
                let weak = weak.clone();
                let owner = owner.clone();
                v.set_busy(true);
                if let Err(e) = slint::spawn_local(async move {
                    let path = rfd::AsyncFileDialog::new().pick_folder().await;
                    if let (Some(ui), Some(o)) = (weak.upgrade(), owner.upgrade()) {
                        let v = ui.global::<VisualManager>();
                        v.set_busy(false);
                        if let Some(path) = path.filter(|_| v.get_opened()) {
                            o.borrow_mut()
                                .manager
                                .picked(&ui, old, path.path().to_owned())
                        }
                    }
                }) {
                    v.set_busy(false);
                    v.set_error(e.to_string().into())
                }
            }
            "send" | "lan" | "refresh" | "disconnect" | "target" => {
                if let Err(e) = out.targets.act(&ui, s.as_deref(), a) {
                    v.set_error(e.into())
                }
            }
            #[cfg(feature = "projectm")]
            "now" => out.stage.immediate(&ui),
            #[cfg(feature = "projectm")]
            "next" | "prev" | "retry" | "take" | "orbit" if v.get_active() => {
                use drdj_visuals::Step;
                let Some(s) = s else { return };
                let wish = match a {
                    "take" if v.get_online() => Wish::Take(out.manager.selected.clone()),
                    "take" => {
                        v.set_error(v.get_disabled());
                        return;
                    }
                    "orbit" => Wish::Take(None),
                    "next" => Wish::Step(Step::Next),
                    "prev" => Wish::Step(Step::Previous),
                    _ => {
                        s.id.request = s.id.request.wrapping_add(1);
                        c.set_failed(false);
                        out.manager.rejected.clear();
                        out.manager.pool(&ui, false);
                        out.stage.retry();
                        v.set_retry(false);
                        return;
                    }
                };
                if c.get_failed() {
                    c.set_failed(false);
                    out.stage.black = true;
                }
                out.stage.request(wish)
            }
            _ => out.manager.act(&ui, a),
        }
    });
}
#[cfg(test)]
mod tests;
