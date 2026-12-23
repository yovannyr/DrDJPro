//! Generic remote-window composition; all engine actions stay on the UI thread.
#[cfg(feature = "projectm")]
mod dlna;
mod manager;
mod output;
#[cfg(feature = "projectm")]
mod stage;
#[cfg(windows)]
mod swap;
mod targets;
#[cfg(any(test, feature = "projectm"))]
mod visualizer;
use crate::{
    remote_input::MidiPads, AppWindow, RemoteControls, RemoteDeckFrame, RemoteDisplayWindow,
};
use drdj_remote::{
    Config, Cue, DisplayBatch, DisplayWorker, Levels, PadEvent, PadProfile, PadState, RenderedDeck,
    RequestId, Resolution, Snapshot, VelocityCurve, Widgets,
};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayMode {
    DeckA = 0,
    DeckB = 1,
    Both = 2,
    Visualizer = 3,
}
impl DisplayMode {
    fn from_index(index: i32) -> Option<Self> {
        match index {
            0 => Some(Self::DeckA),
            1 => Some(Self::DeckB),
            2 => Some(Self::Both),
            3 => Some(Self::Visualizer),
            _ => None,
        }
    }

    fn capture(
        self,
        id: RequestId,
        ui: &AppWindow,
        view: &RemoteDisplayWindow,
    ) -> Option<DisplayBatch<Snapshot>> {
        let config = Config {
            resolution: if view.get_resolution() == 1 {
                Resolution::Half
            } else {
                Resolution::Full
            },
            transport_page: view.get_transport_page(),
            widgets: Widgets {
                track: view.get_track(),
                loops: view.get_loops(),
                cues: view.get_cues(),
                levels: view.get_levels(),
                eq: view.get_eq(),
                crossfader: view.get_crossfader(),
            },
        };
        let a = ui.get_channel_a_peak_level();
        let b = ui.get_channel_b_peak_level();
        let (primary, secondary) = match self {
            Self::Visualizer => return None,
            Self::DeckA => (
                snapshot(ui, Deck::A, config, Levels::Channels([a, b])),
                None,
            ),
            Self::DeckB => (
                snapshot(ui, Deck::B, config, Levels::Channels([a, b])),
                None,
            ),
            Self::Both => (
                snapshot(ui, Deck::A, config, Levels::Deck(a)),
                Some(snapshot(ui, Deck::B, config, Levels::Deck(b))),
            ),
        };
        Some(DisplayBatch {
            id,
            primary,
            secondary,
        })
    }
}

enum Deck {
    A,
    B,
}

fn snapshot(ui: &AppWindow, deck: Deck, config: Config, levels: Levels) -> Snapshot {
    let (title, artist, bpm, key, loaded, playing, position, duration, range, active, cues, eq) =
        if matches!(deck, Deck::A) {
            (
                ui.get_left_title(),
                ui.get_left_artist(),
                ui.get_left_platter_bpm(),
                ui.get_left_musical_key(),
                ui.get_left_loaded(),
                ui.get_left_playing(),
                ui.get_left_position(),
                ui.get_left_duration_seconds(),
                ui.get_left_loop_range(),
                ui.get_left_loop_active(),
                ui.get_left_hot_cues(),
                [ui.get_eq_low_a(), ui.get_eq_mid_a(), ui.get_eq_high_a()],
            )
        } else {
            (
                ui.get_right_title(),
                ui.get_right_artist(),
                ui.get_right_platter_bpm(),
                ui.get_right_musical_key(),
                ui.get_right_loaded(),
                ui.get_right_playing(),
                ui.get_right_position(),
                ui.get_right_duration_seconds(),
                ui.get_right_loop_range(),
                ui.get_right_loop_active(),
                ui.get_right_hot_cues(),
                [ui.get_eq_low_b(), ui.get_eq_mid_b(), ui.get_eq_high_b()],
            )
        };
    if !loaded {
        return Snapshot {
            config,
            levels,
            eq: eq.map(|v| (v + 24.) / 36.),
            crossfader: ui.get_crossfader(),
            ..Default::default()
        };
    }
    let duration = if duration.is_finite() {
        duration.clamp(0., 86400.)
    } else {
        0.
    };
    let position = if position.is_finite() {
        position.clamp(0., 100.) / 100.
    } else {
        0.
    };
    let time = |seconds: f32| {
        let t = seconds as u32;
        format!("{:02}:{:02}", t / 60, t % 60)
    };
    Snapshot {
        config,
        title: title.to_string(),
        artist: artist.to_string(),
        bpm: bpm.to_string(),
        key: key.to_string(),
        time: format!("{}/{}", time(position * duration), time(duration)),
        duration_seconds: duration,
        loaded,
        playing,
        position,
        loop_range: (active && range.valid).then_some((range.start / 100., range.end / 100.)),
        cues: std::array::from_fn(|i| {
            cues.row_data(i)
                .filter(|c| c.valid && c.occupied)
                .map_or(Cue::default(), |c| Cue {
                    position: c.position / 100.,
                    rgb: [c.tint.red(), c.tint.green(), c.tint.blue()],
                    occupied: true,
                    active: (c.position / 100. - position).abs() * duration < 0.075,
                })
        }),
        levels,
        eq: eq.map(|v| (v + 24.) / 36.),
        crossfader: ui.get_crossfader(),
        ..Default::default()
    }
}
fn route(ui: &AppWindow, event: PadEvent) {
    let (pad, held) = match event {
        PadEvent::Down { pad, .. } => (pad, true),
        PadEvent::Up { pad } => (pad, false),
        PadEvent::Pressure { .. } => return,
    };
    if pad >= 16 {
        return;
    }
    let a = pad < 8;
    if held
        && (!ui.get_audio_enabled()
            || ui.get_loading()
            || ui.get_audio_device_switching()
            || if a {
                !ui.get_left_loaded() || ui.get_left_busy()
            } else {
                !ui.get_right_loaded() || ui.get_right_busy()
            })
    {
        return;
    }
    // Input 15 is reserved for the independent remote pad session; MC4000 uses16.
    if a {
        ui.invoke_hold_hot_cue_left(i32::from(pad % 8), held, 15);
    } else {
        ui.invoke_hold_hot_cue_right(i32::from(pad % 8), held, 15);
    }
}
struct Pads {
    worker: Option<MidiPads>,
    mapper: Option<PadState>,
    epoch: u64,
    ports: Vec<String>,
    held_since: [Option<Instant>; 16],
    notice: Option<String>,
    last_status: Option<(u64, bool, String)>,
}
impl Pads {
    fn new() -> Self {
        Self {
            worker: None,
            mapper: None,
            epoch: 0,
            ports: Vec::new(),
            held_since: [None; 16],
            notice: None,
            last_status: None,
        }
    }
    fn release(&mut self, ui: &AppWindow) {
        if let Some(mapper) = &mut self.mapper {
            for event in mapper.release_all().into_iter().flatten() {
                route(ui, event);
            }
        }
        self.held_since.fill(None);
    }
    fn stop(&mut self, ui: &AppWindow) {
        self.release(ui);
        self.mapper = None;
        if let Some(worker) = &mut self.worker {
            if let Ok(epoch) = worker.stop() {
                self.epoch = epoch;
            }
        }
    }
    fn ensure_worker(&mut self) -> Result<&mut MidiPads, String> {
        if self.worker.is_none() {
            self.worker = Some(MidiPads::start().map_err(|e| e.to_string())?);
        }
        Ok(self.worker.as_mut().expect("worker initialized"))
    }
    fn open(&mut self, ui: &AppWindow, view: &RemoteDisplayWindow) -> Result<(), String> {
        self.notice = None;
        self.last_status = None;
        self.stop(ui);
        if let Some(worker) = &self.worker {
            for _ in 0..256 {
                if worker.events.pop().is_none() {
                    break;
                }
            }
        }
        let index =
            usize::try_from(view.get_pad_port()).map_err(|_| "Select a MIDI input first")?;
        let name = self
            .ports
            .get(index)
            .cloned()
            .ok_or("Selected MIDI input is stale")?;
        let profile = PadProfile {
            channel: u8::try_from(view.get_channel() - 1).map_err(|_| "Invalid channel")?,
            first_note: u8::try_from(view.get_first_note()).map_err(|_| "Invalid first note")?,
            curve: match view.get_curve() {
                1 => VelocityCurve::Exponential,
                2 => VelocityCurve::Logarithmic,
                _ => VelocityCurve::Linear,
            },
        };
        let mapper = PadState::new(profile).map_err(str::to_owned)?;
        self.epoch = self.ensure_worker()?.open(name)?;
        self.mapper = Some(mapper);
        Ok(())
    }
    fn poll(&mut self, ui: &AppWindow, view: &RemoteDisplayWindow) {
        let Some(worker) = &self.worker else {
            return;
        };
        let Some(status) = worker.snapshot() else {
            return;
        };
        if status.ports != self.ports {
            let selected = usize::try_from(view.get_pad_port())
                .ok()
                .and_then(|i| self.ports.get(i))
                .cloned();
            self.ports = status.ports;
            view.set_pad_port(
                selected
                    .and_then(|name| self.ports.iter().position(|n| n == &name))
                    .map_or(-1, |i| i as i32),
            );
            view.set_pad_ports(ModelRc::new(VecModel::from(
                self.ports
                    .iter()
                    .map(|n| n.as_str().into())
                    .collect::<Vec<_>>(),
            )));
        }
        if status.epoch != self.epoch {
            return;
        }
        let current_status = (status.epoch, status.connected, status.message.clone());
        if self.last_status.as_ref() != Some(&current_status) {
            if self.notice.is_none() {
                view.set_pad_status(status.message.clone().into());
            }
            self.last_status = Some(current_status);
        }
        if !status.connected || worker.overflow.load(Ordering::Acquire) {
            self.release(ui);
            return;
        }
        let now = Instant::now();
        if self
            .held_since
            .iter()
            .flatten()
            .any(|since| now.saturating_duration_since(*since) > Duration::from_secs(5))
        {
            self.stop(ui);
            self.notice = Some("Pad hold timeout; reopen explicitly".into());
            view.set_pad_status(self.notice.as_deref().unwrap_or_default().into());
            return;
        }
        let mut packets = Vec::with_capacity(64);
        for _ in 0..64 {
            match worker.events.pop() {
                Some(p) => packets.push(p),
                None => break,
            }
        }
        if packets.iter().any(|p| {
            p.epoch == self.epoch
                && now.saturating_duration_since(p.received) > Duration::from_millis(100)
        }) {
            self.stop(ui);
            self.notice = Some("Stale MIDI input; stopped, reopen explicitly".into());
            view.set_pad_status(self.notice.as_deref().unwrap_or_default().into());
            return;
        }
        for packet in packets {
            if packet.epoch != self.epoch {
                continue;
            }
            let Some(mapper) = &mut self.mapper else {
                continue;
            };
            for event in mapper
                .decode_message(&packet.bytes[..packet.len])
                .into_iter()
                .flatten()
            {
                match event {
                    PadEvent::Down { pad, velocity } => {
                        self.held_since[usize::from(pad)] = Some(now);
                        view.set_pad_status(
                            format!("Pad {} velocity {}", pad + 1, velocity).into(),
                        );
                    }
                    PadEvent::Pressure { pad, value } => {
                        view.set_pad_status(format!("Pad {} pressure {}", pad + 1, value).into());
                    }
                    PadEvent::Up { pad } => {
                        self.held_since[usize::from(pad)] = None;
                        view.set_pad_status(format!("Pad {} released", pad + 1).into());
                    }
                }
                route(ui, event);
            }
        }
    }
}
struct Session {
    view: RemoteDisplayWindow,
    display: DisplayWorker,
    pads: Rc<RefCell<Pads>>,
    closed: Rc<Cell<bool>>,
    id: RequestId,
    output: Rc<RefCell<output::Output>>,
    mode: DisplayMode,
    next_update: Instant,
}

fn deck_frame(RenderedDeck { frame, snapshot }: RenderedDeck) -> RemoteDeckFrame {
    let pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
        &frame.pixels,
        128,
        frame.height as u32,
    );
    RemoteDeckFrame {
        pixels: slint::Image::from_rgb8(pixels),
        loaded: snapshot.loaded,
        track_title: snapshot.title.into(),
        artist: snapshot.artist.into(),
        time: snapshot.time.into(),
        tempo_key: if snapshot.loaded {
            format!("{} BPM | {}", snapshot.bpm, snapshot.key).into()
        } else {
            Default::default()
        },
    }
}

impl Session {
    fn select_mode(&mut self, mode: DisplayMode) {
        if self.closed.get() || mode == self.mode {
            return;
        }
        self.id.request = self.id.request.wrapping_add(1);
        self.mode = mode;
        self.view.set_primary(Default::default());
        self.view.set_secondary(Default::default());
        self.view.set_deck(mode as i32);
        self.next_update = Instant::now();
    }

    fn present(&self, batch: DisplayBatch<RenderedDeck>) {
        if self.closed.get() || self.mode == DisplayMode::Visualizer || batch.id != self.id {
            return;
        }
        self.view.set_primary(deck_frame(batch.primary));
        if let Some(secondary) = batch.secondary {
            self.view.set_secondary(deck_frame(secondary));
        }
    }

    fn close(self, ui: &AppWindow) {
        self.output.borrow_mut().stop(ui, &self);
        ui.global::<RemoteControls>().set_opened(false);
        #[cfg(all(windows, feature = "projectm"))]
        ui.window().request_redraw();
        self.pads.borrow_mut().stop(ui);
        let _ = self.view.hide();
    }
}

/// Install the REMOTE action. No renderer, MIDI discovery or input starts until requested.
pub fn wire(ui: &AppWindow) -> Timer {
    wire_state(ui).0
}
type SessionState = Rc<RefCell<Option<Session>>>;
fn wire_state(ui: &AppWindow) -> (Timer, SessionState) {
    wire_inner(ui, output::Output::new(Box::new(|_, _| {})))
}

/// Connect a control-thread reader of the live stereo master to the external display.
#[cfg(feature = "projectm")]
pub fn wire_with_audio(
    ui: &AppWindow,
    capture: impl FnMut(bool, &mut Vec<f32>) + 'static,
) -> Timer {
    wire_inner(ui, output::Output::new(Box::new(capture))).0
}

/// Read beat snapshots on the UI thread, independently of the audio callback.
#[cfg(feature = "projectm")]
pub fn wire_with_beats(
    ui: &AppWindow,
    capture: impl FnMut(bool, &mut Vec<f32>) + 'static,
    beats: impl FnMut() -> [Option<drdj_visuals::Beat>; 2] + 'static,
) -> Timer {
    let mut o = output::Output::new(Box::new(capture));
    o.beats = Box::new(beats);
    wire_inner(ui, o).0
}
fn wire_inner(ui: &AppWindow, output: output::Output) -> (Timer, SessionState) {
    #[cfg(all(windows, feature = "projectm"))]
    // The library performance recorder owns Slint's single main-window
    // notifier in measurement mode. A second registration can replace it
    // even when the backend returns AlreadySet.
    if std::env::var_os("DRDJ_LIBRARY_PERF_PATH").is_none() {
        swap::install_main(ui);
    }
    let output = Rc::new(RefCell::new(output));
    let state = Rc::new(RefCell::new(None::<Session>));
    output::wire(ui, &state, &output);
    let polling = output.clone();
    let closing = Rc::clone(&state);
    let weak_close = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak_close.upgrade() {
            ui.invoke_close_itunes();
            ui.invoke_close_crash_reports();
            ui.invoke_close_web_browsers();
        }
        if let (Some(session), Some(ui)) = (closing.borrow_mut().take(), weak_close.upgrade()) {
            session.close(&ui);
        }
        // Independent auxiliary windows must not keep the app/audio alive.
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    let current = Rc::clone(&state);
    let weak = ui.as_weak();
    let next_session = Cell::new(0_u64);
    ui.on_show_remote_display(move || {
        if let Some(session) = current.borrow().as_ref().filter(|s| !s.closed.get()) {
            if let Some(ui) = weak.upgrade() {
                ui.global::<RemoteControls>().set_expanded(true);
            }
            let _ = session.view.show();
            if session.view.window().is_minimized() {
                session.view.window().set_minimized(false);
            }
            #[cfg(target_os = "windows")]
            {
                use slint::winit_030::WinitWindowAccessor;
                session
                    .view
                    .window()
                    .with_winit_window(|window| window.focus_window());
            }
            return;
        }
        // A close and a new open may arrive before the next timer tick.
        if let (Some(session), Some(ui)) = (current.borrow_mut().take(), weak.upgrade()) {
            session.close(&ui);
        }
        let session_id = next_session.get();
        next_session.set(session_id.wrapping_add(1));
        let result = (|| -> Result<Session, String> {
            let view = RemoteDisplayWindow::new().map_err(|e| e.to_string())?;
            #[cfg(windows)]
            swap::install_external(&view);
            crate::message_text::wire(&view);
            let display = DisplayWorker::start().map_err(|e| e.to_string())?;
            let pads = Rc::new(RefCell::new(Pads::new()));
            let closed = Rc::new(Cell::new(false));
            let leave = Rc::downgrade(&current);
            let owner = weak.clone();
            view.on_leave_fullscreen(move || {
                if let (Some(state), Some(ui)) = (leave.upgrade(), owner.upgrade()) {
                    if let Some(session) = state
                        .borrow()
                        .as_ref()
                        .filter(|s| s.id.session == session_id)
                    {
                        session.set_fullscreen(&ui, false);
                    }
                }
            });
            let owner = weak.clone();
            let state = Rc::downgrade(&current);
            view.on_select_mode(move |index| {
                if let (Some(state), Some(mode)) = (state.upgrade(), DisplayMode::from_index(index))
                {
                    if let Some(session) = state
                        .borrow_mut()
                        .as_mut()
                        .filter(|s| s.id.session == session_id)
                    {
                        if let Some(ui) = owner.upgrade() {
                            session.choose(&ui, mode);
                        }
                    }
                }
            });
            let flag = Rc::clone(&closed);
            view.on_dismiss(move || flag.set(true));
            let flag = Rc::clone(&closed);
            view.window().on_close_requested(move || {
                flag.set(true);
                slint::CloseRequestResponse::HideWindow
            });
            let p = Rc::clone(&pads);
            let v = view.as_weak();
            view.on_refresh_pads(move || {
                if let Some(v) = v.upgrade() {
                    let result = p.borrow_mut().ensure_worker().and_then(|w| w.refresh());
                    if let Err(e) = result {
                        p.borrow_mut().notice = Some(e.clone());
                        v.set_pad_status(e.into());
                    }
                }
            });
            let p = Rc::clone(&pads);
            let u = weak.clone();
            let v = view.as_weak();
            view.on_open_pads(move || {
                if let (Some(u), Some(v)) = (u.upgrade(), v.upgrade()) {
                    let result = p.borrow_mut().open(&u, &v);
                    if let Err(e) = result {
                        p.borrow_mut().notice = Some(e.clone());
                        v.set_pad_status(e.into());
                    }
                }
            });
            let p = Rc::clone(&pads);
            let u = weak.clone();
            let v = view.as_weak();
            view.on_stop_pads(move || {
                if let Some(u) = u.upgrade() {
                    let mut pads = p.borrow_mut();
                    pads.stop(&u);
                    pads.notice =
                        Some("MIDI pads stopped; reopen after configuration changes".into());
                    if let Some(v) = v.upgrade() {
                        v.set_pad_status(pads.notice.as_deref().unwrap_or_default().into());
                    }
                }
            });
            view.show().map_err(|e| e.to_string())?;
            Ok(Session {
                view,
                display,
                pads,
                closed,
                id: RequestId {
                    session: session_id,
                    request: 0,
                },
                output: Rc::clone(&output),
                mode: DisplayMode::DeckA,
                next_update: Instant::now(),
            })
        })();
        match result {
            Ok(session) => {
                if let Some(ui) = weak.upgrade() {
                    output.borrow_mut().open(&ui);
                }
                *current.borrow_mut() = Some(session);
            }
            Err(e) => {
                if let Some(u) = weak.upgrade() {
                    u.set_status(format!("Remote display: {e}").into());
                }
            }
        }
    });
    let timer = Timer::default();
    let weak = ui.as_weak();
    let timer_state = Rc::clone(&state);
    timer.start(TimerMode::Repeated, Duration::from_millis(2), move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let mut current = timer_state.borrow_mut();
        if let Some(session) = current.take_if(|s| s.closed.get()) {
            session.close(&ui);
            return;
        }
        let result = polling.borrow_mut().tick(&ui, current.as_ref());
        #[cfg(feature = "projectm")]
        if let (Err(e), Some(s)) = (result, current.as_ref()) {
            s.fail_visual(&ui, e)
        }
        #[cfg(not(feature = "projectm"))]
        let _ = result;
        let Some(session) = current.as_mut() else {
            return;
        };
        session.pads.borrow_mut().poll(&ui, &session.view);
        if session.mode == DisplayMode::Visualizer {
            return;
        }
        let now = Instant::now();
        if now < session.next_update {
            return;
        }
        let period = Duration::from_nanos(33_333_333);
        session.next_update += period;
        if session.next_update <= now {
            session.next_update = now + period;
        }
        if let Some(batch) = session.mode.capture(session.id, &ui, &session.view) {
            session.display.try_submit(batch);
        }
        if let Some(batch) = session.display.try_take() {
            session.present(batch);
        }
    });
    (timer, state)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ui() -> AppWindow {
        i_slint_backend_testing::init_no_event_loop();
        AppWindow::new().unwrap()
    }
    fn fake_pads() -> Pads {
        let mut p = Pads::new();
        p.worker = Some(MidiPads::fixture());
        p.epoch = 1;
        p.mapper = Some(
            PadState::new(PadProfile {
                channel: 0,
                first_note: 0,
                curve: VelocityCurve::Linear,
            })
            .unwrap(),
        );
        p
    }
    fn send(p: &Pads, epoch: u64, age: Duration) {
        send_message(p, epoch, age, [0x90, 0, 64]);
    }
    fn send_message(p: &Pads, epoch: u64, age: Duration, bytes: [u8; 3]) {
        assert!(p
            .worker
            .as_ref()
            .unwrap()
            .events
            .push(crate::remote_input::Packet {
                epoch,
                received: Instant::now() - age,
                bytes,
                len: 3
            })
            .is_ok());
    }

    pub(super) fn render_tick(ui: &AppWindow, session: &Session) -> DisplayBatch<RenderedDeck> {
        let timeout = Instant::now() + Duration::from_secs(3);
        while !session
            .display
            .try_submit(session.mode.capture(session.id, ui, &session.view).unwrap())
        {
            assert!(Instant::now() < timeout);
            std::thread::yield_now();
        }
        loop {
            if let Some(output) = session.display.try_take() {
                return output;
            }
            assert!(Instant::now() < timeout);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn both_decks_share_settings_but_render_independent_observations_in_four_slots() {
        use i_slint_backend_testing::ElementHandle;
        let ui = ui();
        ui.set_four_decks(true);
        ui.set_left_loaded(true);
        ui.set_right_loaded(true);
        let title = "Árbol 東京 ".repeat(20);
        ui.set_left_title(title.as_str().into());
        ui.set_right_title("Zwei".into());
        ui.set_left_artist("Léa".into());
        ui.set_right_artist("한결".into());
        ui.set_left_duration_seconds(120.);
        ui.set_right_duration_seconds(180.);
        ui.set_left_position(25.);
        ui.set_right_position(50.);
        ui.set_channel_a_peak_level(0.25);
        ui.set_channel_b_peak_level(0.75);
        ui.set_left_loop_active(true);
        ui.set_right_loop_active(true);
        let range = |start, end| crate::LoopRange {
            start,
            end,
            valid: true,
            ..Default::default()
        };
        ui.set_left_loop_range(range(20., 40.));
        ui.set_right_loop_range(range(45., 80.));
        let cue = |position, tint| {
            ModelRc::new(VecModel::from(vec![crate::HotCueRow {
                position,
                tint,
                occupied: true,
                valid: true,
                ..Default::default()
            }]))
        };
        ui.set_left_hot_cues(cue(25., slint::Color::from_rgb_u8(231, 13, 77)));
        ui.set_right_hot_cues(cue(60., slint::Color::from_rgb_u8(20, 200, 80)));
        let (_timer, state) = wire_state(&ui);
        ui.invoke_show_remote_display();
        let view = state.borrow().as_ref().unwrap().view.clone_strong();
        view.invoke_select_mode(2);
        let current = state.borrow();
        let session = current.as_ref().unwrap();
        view.set_eq(false);
        for (resolution, transport, height) in [(0, false, 64), (1, true, 32), (1, false, 32)] {
            view.set_resolution(resolution);
            view.set_transport_page(transport);
            let batch = render_tick(&ui, session);
            let a = &batch.primary;
            let b = batch.secondary.as_ref().unwrap();
            assert_eq!(a.snapshot.loop_range, Some((0.2, 0.4)));
            assert_eq!(b.snapshot.loop_range, Some((0.45, 0.8)));
            assert!(a.snapshot.cues[0].active);
            assert!(!b.snapshot.cues[0].active);
            for deck in [a, b] {
                assert_eq!(deck.frame.height, height);
                assert_eq!(deck.snapshot.config.transport_page, transport);
                assert!(!deck.snapshot.config.widgets.eq);
            }
            if height == 64 || transport {
                let base: usize = if height == 64 { 28 } else { 0 };
                let pixel = |deck: &RenderedDeck, x: usize, y: usize| {
                    let offset: usize = ((base + y) * 128 + x) * 3;
                    <[u8; 3]>::try_from(&deck.frame.pixels[offset..offset + 3]).unwrap()
                };
                assert_eq!(pixel(a, 0, 8), [231, 13, 77]);
                assert_eq!(pixel(b, 0, 8), [20, 200, 80]);
                assert_eq!(pixel(a, 30, 15), [95, 95, 95]);
                assert_eq!(pixel(b, 30, 15), [70, 225, 110]);
            }
            session.present(batch);
            let left = view.get_primary();
            let right = view.get_secondary();
            assert_eq!(left.track_title, title.as_str());
            assert_eq!(right.track_title, "Zwei");
            assert_eq!(left.artist, "Léa");
            assert_eq!(right.artist, "한결");
            assert_eq!(left.time, "00:30/02:00");
            assert_eq!(right.time, "01:30/03:00");
            let panel = |label| {
                ElementHandle::find_by_accessible_label(&view, label)
                    .next()
                    .unwrap()
            };
            let left = panel("Deck A Generic remote framebuffer");
            let right = panel("Deck B Generic remote framebuffer");
            assert!(left.accessible_description().unwrap().contains(&title));
            assert!(left.absolute_position().x < right.absolute_position().x);
            assert!(left.size().width > 0.);
            assert!((left.size().width - right.size().width).abs() <= 1.);
        }
        ui.set_right_loaded(false);
        session.present(render_tick(&ui, session));
        assert!(view.get_primary().loaded);
        assert!(!view.get_secondary().loaded);
        let empty =
            ElementHandle::find_by_accessible_label(&view, "Deck B Generic remote framebuffer")
                .next()
                .unwrap();
        assert_eq!(empty.accessible_description().unwrap().trim(), "No track");
    }

    #[test]
    fn repeated_open_preserves_mode_and_held_pads_and_stale_batches_never_return() {
        let ui = ui();
        ui.set_audio_enabled(true);
        ui.set_right_loaded(true);
        ui.set_left_loaded(true);
        ui.set_left_title("Old".into());
        let calls = Rc::new(RefCell::new(Vec::new()));
        let c = Rc::clone(&calls);
        ui.on_hold_hot_cue_right(move |slot, held, input| c.borrow_mut().push((slot, held, input)));
        let (_timer, state) = wire_state(&ui);
        ui.invoke_show_remote_display();
        let (view, pads, original) = {
            let current = state.borrow();
            let s = current.as_ref().unwrap();
            (s.view.clone_strong(), Rc::clone(&s.pads), s.id)
        };
        let previous = render_tick(&ui, state.borrow().as_ref().unwrap());
        let old = render_tick(&ui, state.borrow().as_ref().unwrap());
        *pads.borrow_mut() = fake_pads();
        send_message(&pads.borrow(), 1, Duration::ZERO, [0x90, 10, 64]);
        pads.borrow_mut().poll(&ui, &view);
        view.set_levels(false);
        view.invoke_select_mode(2);
        ui.invoke_show_remote_display();
        assert_eq!(view.get_deck(), 2);
        assert_eq!(
            state.borrow().as_ref().unwrap().id.session,
            original.session
        );
        assert!(!view.get_levels());
        view.invoke_select_mode(1);
        view.invoke_select_mode(0);
        assert_eq!(*calls.borrow(), vec![(2, true, 15)]);
        send_message(&pads.borrow(), 1, Duration::ZERO, [0x80, 10, 0]);
        pads.borrow_mut().poll(&ui, &view);
        assert_eq!(*calls.borrow(), vec![(2, true, 15), (2, false, 15)]);
        state.borrow().as_ref().unwrap().present(previous);
        assert!(!view.get_primary().loaded);
        view.invoke_dismiss();
        ui.invoke_show_remote_display();
        view.invoke_select_mode(2);
        let current = state.borrow();
        let session = current.as_ref().unwrap();
        assert_ne!(session.id.session, original.session);
        assert_eq!(session.id.request, old.id.request);
        assert_eq!(session.mode, DisplayMode::DeckA);
        session.present(old);
        assert!(!session.view.get_primary().loaded);
    }
    #[test]
    fn disconnect_overflow_and_old_epochs_cannot_leave_or_rearm_holds() {
        let ui = ui();
        for overflow in [false, true] {
            let view = RemoteDisplayWindow::new().unwrap();
            ui.set_audio_enabled(true);
            ui.set_left_loaded(true);
            let calls = Rc::new(RefCell::new(Vec::new()));
            let c = Rc::clone(&calls);
            ui.on_hold_hot_cue_left(move |_, held, _| c.borrow_mut().push(held));
            let mut p = fake_pads();
            send(&p, 0, Duration::ZERO);
            p.poll(&ui, &view);
            assert!(calls.borrow().is_empty());
            send(&p, 1, Duration::ZERO);
            p.poll(&ui, &view);
            assert_eq!(*calls.borrow(), vec![true]);
            if overflow {
                p.worker
                    .as_ref()
                    .unwrap()
                    .overflow
                    .store(true, Ordering::Release);
            } else {
                p.worker
                    .as_ref()
                    .unwrap()
                    .fixture_status(crate::remote_input::Status {
                        epoch: 1,
                        connected: false,
                        ..Default::default()
                    });
            }
            p.poll(&ui, &view);
            p.poll(&ui, &view);
            assert_eq!(*calls.borrow(), vec![true, false]);
        }
    }
    #[test]
    fn stale_packets_and_hold_timeout_stop_and_keep_explanation() {
        let ui = ui();
        for timeout in [false, true] {
            let view = RemoteDisplayWindow::new().unwrap();
            let mut p = fake_pads();
            if timeout {
                p.held_since[0] = Some(Instant::now() - Duration::from_secs(6));
            } else {
                send(&p, 1, Duration::from_millis(101));
            }
            p.poll(&ui, &view);
            assert!(p.mapper.is_none());
            let reason = view.get_pad_status();
            assert!(reason.contains(if timeout { "timeout" } else { "Stale" }));
            p.worker
                .as_ref()
                .unwrap()
                .fixture_status(crate::remote_input::Status {
                    epoch: 1,
                    connected: false,
                    message: "stopped".into(),
                    ..Default::default()
                });
            p.poll(&ui, &view);
            assert_eq!(view.get_pad_status(), reason);
        }
    }
    #[test]
    fn empty_deck_clears_track_data_but_keeps_live_mixer_state() {
        let ui = ui();
        let view = RemoteDisplayWindow::new().unwrap();
        let id = RequestId {
            session: 1,
            request: 1,
        };
        ui.set_right_loaded(true);
        ui.set_right_playing(true);
        ui.set_channel_b_peak_level(0.75);
        ui.set_eq_low_a(-6.);
        ui.set_crossfader(0.8);
        ui.set_left_title("Old track".into());
        let single = DisplayMode::DeckA.capture(id, &ui, &view).unwrap().primary;
        assert!(single.title.is_empty());
        assert!(matches!(single.levels, Levels::Channels([0., 0.75])));
        let pair = DisplayMode::Both.capture(id, &ui, &view).unwrap();
        assert!(matches!(pair.primary.levels, Levels::Deck(0.)));
        assert!(matches!(pair.secondary.unwrap().levels, Levels::Deck(0.75)));
        for deck in [single, pair.primary] {
            assert_eq!(deck.eq[0], 0.5);
            assert_eq!(deck.crossfader, 0.8);
        }
    }

    #[test]
    fn remote_snapshot_reads_actual_deck_and_widget_properties() {
        let ui = ui();
        let v = RemoteDisplayWindow::new().unwrap();
        ui.set_left_title("TITLE".into());
        ui.set_left_duration_seconds(120.);
        ui.set_left_position(25.);
        ui.set_left_loaded(true);
        ui.set_left_loop_active(true);
        ui.set_left_loop_range(crate::LoopRange {
            valid: true,
            start: 20.,
            end: 40.,
            ..Default::default()
        });
        let id = RequestId {
            session: 1,
            request: 0,
        };
        let s = DisplayMode::DeckA.capture(id, &ui, &v).unwrap().primary;
        assert_eq!(s.title, "TITLE");
        assert_eq!(s.time, "00:30/02:00");
        assert_eq!(s.loop_range, Some((0.2, 0.4)));
        v.set_resolution(1);
        v.set_track(false);
        let s = DisplayMode::DeckA.capture(id, &ui, &v).unwrap().primary;
        assert_eq!(s.config.resolution, Resolution::Half);
        assert!(!s.config.widgets.track);
        ui.set_right_loaded(true);
        ui.set_right_title("B".into());
        assert_eq!(
            DisplayMode::DeckB
                .capture(id, &ui, &v)
                .unwrap()
                .primary
                .title,
            "B"
        );
    }
    #[test]
    fn remote_pad_routes_all_cues_with_separate_ownership_and_busy_guards() {
        let ui = ui();
        ui.set_audio_enabled(true);
        ui.set_left_loaded(true);
        ui.set_right_loaded(true);
        let calls = Rc::new(RefCell::new(Vec::new()));
        let c = Rc::clone(&calls);
        ui.on_hold_hot_cue_left(move |slot, held, input| {
            c.borrow_mut().push((0, slot, held, input))
        });
        let c = Rc::clone(&calls);
        ui.on_hold_hot_cue_right(move |slot, held, input| {
            c.borrow_mut().push((1, slot, held, input))
        });
        for pad in 0..16 {
            route(&ui, PadEvent::Down { pad, velocity: 1 });
            route(&ui, PadEvent::Up { pad });
        }
        assert_eq!(calls.borrow().len(), 32);
        assert_eq!(calls.borrow()[30], (1, 7, true, 15));
        ui.set_loading(true);
        route(
            &ui,
            PadEvent::Down {
                pad: 0,
                velocity: 1,
            },
        );
        assert_eq!(calls.borrow().len(), 32);
        route(&ui, PadEvent::Up { pad: 0 });
        assert_eq!(calls.borrow().len(), 33);
    }
    #[test]
    fn release_clears_all_local_pad_holds_without_native_input() {
        let ui = ui();
        let mut pads = Pads::new();
        pads.mapper = Some(
            PadState::new(PadProfile {
                channel: 0,
                first_note: 0,
                curve: VelocityCurve::Linear,
            })
            .unwrap(),
        );
        pads.mapper.as_mut().unwrap().decode(&[0x90, 15, 127]);
        let count = Rc::new(Cell::new(0));
        let c = Rc::clone(&count);
        ui.on_hold_hot_cue_right(move |slot, held, input| {
            assert_eq!((slot, held, input), (7, false, 15));
            c.set(c.get() + 1);
        });
        pads.release(&ui);
        pads.release(&ui);
        assert_eq!(count.get(), 1);
    }
    #[test]
    fn remote_window_opens_closes_releases_and_reopens_without_native_input() {
        let ui = ui();
        ui.set_left_playing(true);
        ui.set_left_position(42.);
        let (_timer, state) = wire_state(&ui);
        assert!(state.borrow().is_none());
        ui.invoke_show_remote_display();
        {
            let current = state.borrow();
            let session = current.as_ref().unwrap();
            assert!(session.pads.borrow().worker.is_none());
            let mut pads = session.pads.borrow_mut();
            pads.mapper = Some(
                PadState::new(PadProfile {
                    channel: 0,
                    first_note: 0,
                    curve: VelocityCurve::Linear,
                })
                .unwrap(),
            );
            pads.mapper.as_mut().unwrap().decode(&[0x90, 0, 127]);
        }
        let count = Rc::new(Cell::new(0));
        let c = Rc::clone(&count);
        ui.on_hold_hot_cue_left(move |_, held, input| {
            assert!(!held);
            assert_eq!(input, 15);
            c.set(c.get() + 1);
        });
        state
            .borrow()
            .as_ref()
            .unwrap()
            .view
            .window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(3));
        slint::platform::update_timers_and_animations();
        assert!(state.borrow().is_none());
        assert_eq!(count.get(), 1);
        assert!(ui.get_left_playing());
        assert_eq!(ui.get_left_position(), 42.);
        ui.invoke_show_remote_display();
        assert!(state.borrow().is_some());
        state.borrow().as_ref().unwrap().view.invoke_dismiss();
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(3));
        slint::platform::update_timers_and_animations();
        assert!(state.borrow().is_none());
    }
}
