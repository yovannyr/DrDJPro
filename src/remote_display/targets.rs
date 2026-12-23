//! Audience-only destinations. A fresh encoder channel belongs to each approval.
#[cfg(feature = "projectm")]
use super::dlna::Route;
use super::{manager::model, Session};
use crate::{AppWindow, VisualManager};
use drdj_visuals::lan::{Lan, Screen};
use slint::ComponentHandle;
#[cfg(feature = "projectm")]
use std::sync::mpsc;
use std::time::{Duration, Instant};
#[derive(Clone, PartialEq, Eq)]
enum Target {
    Monitor(slint::winit_030::winit::monitor::MonitorHandle),
    Browser(Screen),
    #[cfg(feature = "projectm")]
    Network(super::dlna::Device, Route),
}
impl Target {
    fn label(&self) -> String {
        match self {
            Self::Monitor(m) => {
                let p = m.position();
                let s = m.size();
                format!(
                    "{} · {}×{} ({}, {})",
                    m.name().unwrap_or_default(),
                    s.width,
                    s.height,
                    p.x,
                    p.y
                )
            }
            Self::Browser(s) => s.label.clone(),
            #[cfg(feature = "projectm")]
            Self::Network(d, Route::Direct) => d.label(),
            #[cfg(all(feature = "projectm", windows))]
            Self::Network(d, Route::Windows) => format!("Windows · {}", d.label()),
        }
    }
}
#[cfg(feature = "projectm")]
struct Encoder {
    tx: mpsc::SyncSender<(Vec<u8>, u32, u32)>,
    rx: mpsc::Receiver<Vec<u8>>,
    last: Instant,
    screen: Screen,
}
#[cfg(feature = "projectm")]
impl Encoder {
    fn new(screen: Screen) -> std::io::Result<Self> {
        let (tx, frames) = mpsc::sync_channel::<(Vec<u8>, u32, u32)>(0);
        let (done, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("visual-jpeg".into())
            .spawn(move || {
                while let Ok((bytes, w, h)) = frames.recv() {
                    let Some(img) = image::RgbImage::from_raw(w, h, bytes) else {
                        continue;
                    };
                    let f = (1280. / w as f32).min(720. / h as f32).min(1.);
                    let img = if f < 1. {
                        image::imageops::resize(
                            &img,
                            ((w as f32 * f) as u32).max(1),
                            ((h as f32 * f) as u32).max(1),
                            image::imageops::FilterType::Nearest,
                        )
                    } else {
                        img
                    };
                    let mut buf = vec![];
                    if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82)
                        .encode_image(&img)
                        .is_ok()
                        && done.send(buf).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            tx,
            rx,
            last: Instant::now(),
            screen,
        })
    }
}
#[derive(Default)]
pub(super) struct Targets {
    projection: Option<crate::RemoteDisplayWindow>,
    closed: std::rc::Rc<std::cell::Cell<bool>>,
    lan: Option<Lan>,
    #[cfg(feature = "projectm")]
    encoder: Option<Encoder>,
    #[cfg(feature = "projectm")]
    search: Option<super::dlna::Search>,
    #[cfg(feature = "projectm")]
    devices: Vec<super::dlna::Device>,
    #[cfg(feature = "projectm")]
    cast: Option<super::dlna::Cast>,
    list: Vec<Target>,
    selected: Option<Target>,
    sent: Option<Target>,
    last: Option<Instant>,
}
impl Targets {
    #[cfg(feature = "projectm")]
    pub fn size(&self, session: &Session) -> slint::PhysicalSize {
        if self.encoder.is_some() || self.cast.is_some() {
            return slint::PhysicalSize::new(1280, 720);
        }
        self.projection
            .as_ref()
            .unwrap_or(&session.view)
            .window()
            .size()
    }
    #[cfg(feature = "projectm")]
    pub fn frame(&mut self, picture: &slint::Image, bytes: &[u8], size: (u32, u32)) {
        if let Some(cast) = &mut self.cast {
            cast.frame(bytes, size)
        }
        if let Some(view) = &self.projection {
            view.set_visual(picture.clone())
        }
        if let (Some(enc), Some(lan)) = (&mut self.encoder, &self.lan) {
            if let Ok(jpg) = enc.rx.try_recv() {
                lan.publish(&enc.screen, jpg)
            }
            if enc.last.elapsed() >= Duration::from_millis(50) {
                enc.last = Instant::now();
                let _ = enc.tx.try_send((bytes.to_vec(), size.0, size.1));
            }
        }
    }
    pub fn poll(&mut self, ui: &AppWindow, session: Option<&Session>) {
        #[cfg(feature = "projectm")]
        {
            use mpsc::TryRecvError::{Disconnected, Empty};
            let v = ui.global::<VisualManager>();
            if let Some(rx) = &self.search {
                match rx.try_recv() {
                    Err(Empty) => {}
                    result => {
                        self.search = None;
                        v.set_searching(false);
                        match result {
                            Ok(Ok(devices)) => {
                                self.devices = devices;
                                v.set_device_count(self.devices.len() as i32);
                            }
                            Ok(Err(e)) => v.set_error(e.into()),
                            _ => v.set_error("Discovery stopped".into()),
                        }
                        self.refresh(ui, session);
                    }
                }
            }
            if let Some(cast) = &self.cast {
                match cast.events.try_recv() {
                    Ok(Ok(())) => {
                        if let Some(t) = &self.sent {
                            v.set_status(format!("Live · {}", t.label()).into())
                        }
                    }
                    Err(Empty) => {}
                    result => {
                        let reason = match result {
                            Ok(Err(e)) => e,
                            Err(Disconnected) => "Cast stopped".into(),
                            _ => unreachable!(),
                        };
                        self.disconnect(ui, session);
                        v.set_error(reason.into());
                    }
                }
            }
        }
        if self.closed.get() {
            self.disconnect(ui, session);
        }
        if self
            .last
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
            && (ui.global::<VisualManager>().get_opened() || self.sent.is_some())
        {
            self.refresh(ui, session)
        }
    }
    fn refresh(&mut self, ui: &AppWindow, session: Option<&Session>) {
        self.last = Some(Instant::now());
        let mut list = Vec::new();

        {
            use slint::winit_030::WinitWindowAccessor;
            ui.window()
                .with_winit_window(|w| list.extend(w.available_monitors().map(Target::Monitor)));
        }
        #[cfg(feature = "projectm")]
        {
            for device in &self.devices {
                #[cfg(windows)]
                if device.windows_cast_available() {
                    list.push(Target::Network(device.clone(), Route::Windows));
                }
                list.push(Target::Network(device.clone(), Route::Direct));
            }
            // A TV may no longer advertise while playing. Its HTTP connection
            // determines liveness, never a missed multicast response.
            if let Some(t @ Target::Network(..)) = &self.sent {
                if !list.contains(t) {
                    list.push(t.clone())
                }
            }
        }
        if let Some(lan) = &self.lan {
            list.extend(lan.screens().into_iter().map(Target::Browser))
        }
        if self.sent.as_ref().is_some_and(|s| !list.contains(s)) {
            self.disconnect(ui, session);
            ui.global::<VisualManager>()
                .set_error("Display disconnected".into())
        }
        if list != self.list {
            self.list = list;
            let v = ui.global::<VisualManager>();
            v.set_targets(model(self.list.iter().map(Target::label)));
            let i = self
                .list
                .iter()
                .position(|t| Some(t) == self.selected.as_ref());
            v.set_target(i.map_or(-1, |i| i as i32));
            if i.is_none() {
                self.selected = None
            }
        }
    }
    fn disconnect(&mut self, ui: &AppWindow, session: Option<&Session>) {
        #[cfg(feature = "projectm")]
        {
            self.cast = None;
            self.encoder = None;
        }
        if let Some(lan) = &self.lan {
            lan.choose(None);
        }
        if let Some(view) = self.projection.take() {
            view.set_visual(Default::default());
            let _ = view.hide();
        }
        self.closed = Default::default();
        let _ = (session, ui);
        self.sent = None;
        ui.global::<VisualManager>().set_status(Default::default());
    }
    #[cfg(feature = "projectm")]
    fn forget_network(&mut self, ui: &AppWindow) {
        self.devices.clear();
        let v = ui.global::<VisualManager>();
        v.set_device_count(-1);
        if matches!(self.selected, Some(Target::Network(..))) {
            self.selected = None;
            v.set_target(-1)
        }
    }
    pub fn stop(&mut self, ui: &AppWindow, session: &Session) {
        self.disconnect(ui, Some(session));
        self.lan = None;
        #[cfg(feature = "projectm")]
        {
            self.search = None;
            ui.global::<VisualManager>().set_searching(false);
            self.forget_network(ui);
            self.refresh(ui, Some(session));
        }
        ui.global::<VisualManager>().set_url(Default::default());
    }
    pub fn act(&mut self, ui: &AppWindow, s: Option<&Session>, a: &str) -> Result<(), String> {
        let v = ui.global::<VisualManager>();
        match a {
            "target" => self.selected = self.list.get(v.get_target() as usize).cloned(),
            "local" => self.refresh(ui, s),
            "refresh" => {
                self.refresh(ui, s);
                #[cfg(feature = "projectm")]
                if self.search.is_none() {
                    self.forget_network(ui);
                    self.refresh(ui, s);
                    self.search = Some(super::dlna::search()?);
                    v.set_searching(true)
                }
            }
            #[cfg(feature = "projectm")]
            "lan" if v.get_active() => {
                if self.lan.take().is_some() {
                    self.encoder = None;
                    if matches!(self.sent, Some(Target::Browser(_))) {
                        self.disconnect(ui, s)
                    }
                    v.set_url(Default::default())
                } else {
                    let lan = Lan::start().map_err(|e| e.to_string())?;
                    v.set_url(format!("http://{}", lan.address).into());
                    self.lan = Some(lan)
                }
                self.refresh(ui, s);
            }
            "disconnect" => self.disconnect(ui, s),
            #[cfg(feature = "projectm")]
            "send" if v.get_active() => {
                self.refresh(ui, s);
                let target = self.selected.clone().ok_or("Select display")?;
                if let Target::Network(device, _) = &target {
                    if self.search.is_some() || !self.devices.contains(device) {
                        return Err("Refresh displays".into());
                    }
                }
                let session = s.ok_or("Display closed")?;
                self.disconnect(ui, s);
                match &target {
                    Target::Monitor(m) => {
                        use slint::winit_030::{winit::window::Fullscreen, WinitWindowAccessor};
                        let view = crate::RemoteDisplayWindow::new().map_err(|e| e.to_string())?;
                        view.set_deck(3);
                        view.set_immersive(true);
                        let close = self.closed.clone();
                        view.on_leave_fullscreen(move || close.set(true));
                        let close = self.closed.clone();
                        view.on_dismiss(move || close.set(true));
                        let close = self.closed.clone();
                        view.window().on_close_requested(move || {
                            close.set(true);
                            slint::CloseRequestResponse::HideWindow
                        });
                        #[cfg(windows)]
                        super::swap::install_external(&view);
                        view.show().map_err(|e| e.to_string())?;
                        view.invoke_focus_display();
                        if view
                            .window()
                            .with_winit_window(|w| {
                                w.set_fullscreen(Some(Fullscreen::Borderless(Some(m.clone()))))
                            })
                            .is_none()
                        {
                            let _ = view.hide();
                            return Err("Display unavailable".into());
                        }
                        self.projection = Some(view);
                    }
                    Target::Network(device, route) => {
                        self.cast = Some(super::dlna::Cast::start(device.clone(), *route)?);
                    }
                    Target::Browser(screen) => {
                        let enc = Encoder::new(screen.clone()).map_err(|e| e.to_string())?;
                        if !self.lan.as_ref().is_some_and(|l| l.choose(Some(screen))) {
                            return Err("Display disconnected".into());
                        }
                        self.encoder = Some(enc);
                    }
                }
                let _ = session;
                v.set_status(
                    format!(
                        "{} · {}",
                        if self.cast.is_some() {
                            v.get_connecting().to_string()
                        } else {
                            "Live".into()
                        },
                        target.label()
                    )
                    .into(),
                );
                self.sent = Some(target);
            }
            _ => return Err(v.get_disabled().to_string()),
        }
        Ok(())
    }
}
