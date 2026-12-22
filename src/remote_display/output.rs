//! UI-side owner of the audience output. The renderer never receives a window handle.
#[cfg(feature = "projectm")]
use super::visualizer::{Direction, Selection, Worker};
use super::{DisplayMode, Session, SessionState};
use crate::{AppWindow, RemoteControls};
use slint::ComponentHandle;
use std::rc::Rc;

type Capture = Box<dyn FnMut(bool, &mut Vec<f32>)>;
#[cfg(feature = "projectm")]
type Probe = std::sync::mpsc::Receiver<Result<(), String>>;

pub(super) struct Output {
    capture: Capture,
    #[cfg(feature = "projectm")]
    worker: Option<Worker>,
    #[cfg(feature = "projectm")]
    selection: Selection,
    #[cfg(feature = "projectm")]
    probe: Option<Probe>,
}

impl Output {
    pub fn new(capture: Capture) -> Self {
        Self {
            capture,
            #[cfg(feature = "projectm")]
            worker: None,
            #[cfg(feature = "projectm")]
            selection: Selection::default(),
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
        #[cfg(feature = "projectm")]
        {
            self.selection = Selection::default();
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

    pub fn stop(&mut self) {
        (self.capture)(false, &mut Vec::new());
        #[cfg(feature = "projectm")]
        {
            self.selection.direction = Direction::Resume;
            if let Some(worker) = &mut self.worker {
                worker.stop();
            }
        }
    }

    #[cfg(feature = "projectm")]
    fn render(&mut self, ui: &AppWindow, session: &Session) -> Result<(), String> {
        let size = session.view.window().size();
        let size = (size.width, size.height);
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        if self.worker.is_none() {
            self.worker = Some(Worker::start()?);
        }
        let Some(worker) = self.worker.as_mut() else {
            return Ok(());
        };
        let mut picture = None;
        if let Some(frame) = worker.poll()? {
            if frame.id == session.id {
                let path = frame.preset?;
                if self.selection.current.as_ref() != Some(&path)
                    || self.selection.direction != Direction::Resume
                    || ui.global::<RemoteControls>().get_detail().is_empty()
                {
                    ui.global::<RemoteControls>()
                        .set_detail(path.to_string_lossy().as_ref().into());
                    self.selection.current = Some(path);
                    self.selection.direction = Direction::Resume;
                }
                if size == frame.size {
                    picture = Some(frame.rgb);
                }
            }
        }
        if worker.ready() {
            let mut pcm = Vec::new();
            (self.capture)(true, &mut pcm);
            worker.submit(session.id, size, self.selection.clone(), pcm)?;
        }
        if let Some(rgb) = picture {
            let buffer = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
                &rgb, size.0, size.1,
            );
            worker.recycle(rgb);
            session.view.set_visual(slint::Image::from_rgb8(buffer));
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
        self.output.borrow_mut().stop();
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
    fn restart(&mut self, ui: &AppWindow, direction: Direction) {
        let c = ui.global::<RemoteControls>();
        self.id.request = self.id.request.wrapping_add(1);
        self.view.set_visual(Default::default());
        let mut output = self.output.borrow_mut();
        output.stop();
        output.selection.direction = direction;
        c.set_failed(false);
        #[cfg(windows)]
        ui.window().request_redraw();
        c.set_detail(Default::default());
    }

    #[cfg(feature = "projectm")]
    pub(super) fn tick_visual(&self, ui: &AppWindow) {
        let c = ui.global::<RemoteControls>();
        if c.get_failed() {
            return;
        }
        let result = self.output.borrow_mut().render(ui, self);
        if let Err(reason) = result {
            self.fail_visual(ui, reason);
        }
    }

    #[cfg(feature = "projectm")]
    fn fail_visual(&self, ui: &AppWindow, reason: String) {
        let c = ui.global::<RemoteControls>();
        let mut output = self.output.borrow_mut();
        output.stop();
        output.worker = None;
        self.view.set_visual(Default::default());
        c.set_failed(true);
        #[cfg(windows)]
        ui.window().request_redraw();
        c.set_expanded(true);
        c.set_detail(reason.into());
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

pub(super) fn wire(ui: &AppWindow, state: &SessionState) {
    let c = ui.global::<RemoteControls>();
    c.on_select_mode(action(ui, state, |ui, s, i| {
        if let Some(mode) = DisplayMode::from_index(i) {
            s.choose(ui, mode);
        }
    }));
    let toggle = action(ui, state, |ui, s, ()| {
        s.set_fullscreen(ui, !s.view.window().is_fullscreen())
    });
    c.on_toggle_fullscreen(move || toggle(()));
    #[cfg(feature = "projectm")]
    {
        c.on_preset_step(action(ui, state, |ui, s, i: i32| {
            if s.mode == DisplayMode::Visualizer {
                s.restart(
                    ui,
                    match i.signum() {
                        -1 => Direction::Previous,
                        1 => Direction::Next,
                        _ => Direction::Resume,
                    },
                );
            }
        }));
        // A picker must not suspend MIDI polling or apply to a reopened window.
        let current = Rc::downgrade(state);
        let owner = ui.as_weak();
        let picker = Rc::new(std::cell::Cell::new(false));
        c.on_choose_folder(move || {
            let Some(state) = current.upgrade() else {
                return;
            };
            let Some(id) = state.borrow().as_ref().map(|session| session.id) else {
                return;
            };
            if picker.replace(true) {
                return;
            }
            let busy = picker.clone();
            let weak = owner.clone();
            let state = current.clone();
            if let Err(error) = slint::spawn_local(async move {
                let path = rfd::AsyncFileDialog::new().pick_folder().await;
                busy.set(false);
                if let (Some(ui), Some(state), Some(path)) = (weak.upgrade(), state.upgrade(), path)
                {
                    if let Some(s) = state
                        .borrow_mut()
                        .as_mut()
                        .filter(|s| !s.closed.get() && id == s.id)
                    {
                        s.set_folder(&ui, Some(path.path().to_owned()));
                    }
                }
            }) {
                picker.set(false);
                if let Some(ui) = owner.upgrade() {
                    ui.global::<RemoteControls>()
                        .set_detail(error.to_string().into());
                }
            }
        });
        let reset = action(ui, state, |ui, s, ()| s.set_folder(ui, None));
        c.on_use_default(move || reset(()));
    }
}

#[cfg(feature = "projectm")]
impl Session {
    fn set_folder(&mut self, ui: &AppWindow, folder: Option<std::path::PathBuf>) {
        let detail = folder
            .as_ref()
            .map(|p| p.to_string_lossy().as_ref().into())
            .unwrap_or_default();
        self.output.borrow_mut().selection = Selection {
            folder,
            ..Default::default()
        };
        if self.mode == DisplayMode::Visualizer {
            self.restart(ui, Direction::Resume);
        } else {
            self.id.request = self.id.request.wrapping_add(1);
            ui.global::<RemoteControls>().set_detail(detail);
        }
    }
}

#[cfg(test)]
mod tests;
