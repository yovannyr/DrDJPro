//! Explicit DVS arming and input ownership; no native input calls on UI/audio.
use crate::message_text::native;
use crate::{
    controller::{AudioController, DvsLease},
    playback::DeckId,
    AppWindow,
};
use drdj_dvs::{
    Calibration, InputCapture, InputDevice, InputInventory, InputSnapshot, InputState, Record,
    Telemetry,
};

mod settings;
mod transport;

const FRESH: Duration = Duration::from_millis(50);
const RECOVERY: Duration = Duration::from_millis(500);
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

struct Gate {
    armed: Instant,
    epoch: Option<u64>,
    live: bool,
    last_seen: Instant,
}
enum Decision {
    Wait,
    Apply(f64, f64),
    Disarm(&'static str),
}
impl Gate {
    fn new() -> Self {
        Self {
            armed: Instant::now(),
            epoch: None,
            live: true,
            last_seen: Instant::now(),
        }
    }
    fn decide(&mut self, state: &InputSnapshot, now: Instant, offset: f64) -> Decision {
        if !self.live {
            return Decision::Wait;
        }
        self.last_seen = now;
        let reason = if (self.epoch.is_some() || matches!(state.state, InputState::Tracking(_)))
            && now.saturating_duration_since(state.observed_at) > Duration::from_millis(50)
        {
            Some("input observation expired")
        } else if self.epoch.is_none()
            && now.saturating_duration_since(self.armed) > Duration::from_secs(3)
        {
            Some("no valid timecode within 3 seconds")
        } else if self.epoch.is_some_and(|epoch| epoch != state.epoch) {
            Some("input discontinuity")
        } else {
            match state.state {
                InputState::Failed(_) | InputState::Stopped => Some("input stopped or failed"),
                InputState::SignalLost if self.epoch.is_some() => Some("timecode signal lost"),
                InputState::Starting | InputState::SignalLost
                    if now.saturating_duration_since(self.armed) > Duration::from_secs(3) =>
                {
                    Some("no valid timecode within 3 seconds")
                }
                _ => None,
            }
        };
        if let Some(reason) = reason {
            self.live = false;
            return Decision::Disarm(reason);
        }
        if let InputState::Tracking(observation) = state.state {
            let seconds = observation.position_seconds
                + offset
                + now
                    .saturating_duration_since(state.observed_at)
                    .as_secs_f64()
                    * observation.speed;
            if !seconds.is_finite() || !observation.speed.is_finite() {
                self.live = false;
                return Decision::Disarm("invalid timecode");
            }
            self.epoch = Some(state.epoch);
            return Decision::Apply(seconds, observation.speed);
        }
        Decision::Wait
    }
}
struct Session {
    capture: InputCapture,
    lease: Option<DvsLease>,
    gate: Gate,
    offset: f64,
    device: InputDevice,
    motion: transport::Motion,
    gap_since: Option<Instant>,
    last_display: Option<Instant>,
    automatic: bool,
    learn_relative: bool,
}
impl Session {
    fn advance(
        &mut self,
        controller: &AudioController,
        ui: &AppWindow,
        index: usize,
    ) -> Result<(), String> {
        let now = Instant::now();
        let Some((state, telemetry)) = self.capture.try_reading() else {
            if (self.gate.epoch.is_some() && self.gate.last_seen.elapsed() >= FRESH)
                || (self.gate.epoch.is_none() && self.gate.armed.elapsed() > Duration::from_secs(3))
            {
                return Err("input snapshot unavailable".into());
            }
            return Ok(());
        };
        if let InputState::Failed(error) = &state.state {
            ui.set_dvs_status(error.into());
            return Err("input stopped or failed".into());
        }
        if telemetry.ambiguous {
            return Err("Select a timecode edition manually".into());
        }
        if telemetry.hard_epoch != 0 || state.lost_frames != 0 {
            return Err("input discontinuity".into());
        }
        let Some(lease) = self.lease.as_mut() else {
            return Ok(());
        };
        if let Some(epoch) = self.gate.epoch {
            // A soft gap is only recoverable while the same input keeps sending
            // fresh PCM. An expired renderer, device switch or user action wins.
            if now.saturating_duration_since(state.observed_at) >= FRESH
                || now.saturating_duration_since(self.gate.last_seen) >= FRESH
            {
                return Err("input observation expired".into());
            }
            if self
                .gap_since
                .is_some_and(|t| now.saturating_duration_since(t) >= RECOVERY)
            {
                return Err("timecode signal lost".into());
            }
            match state.state {
                InputState::SignalLost => {
                    if self.gap_since.is_none() {
                        controller.dvs_hold(lease)?;
                        self.motion.hold(lease.position()?);
                        self.gap_since = Some(state.observed_at);
                        self.last_display = None;
                    }
                    self.gate.last_seen = now;
                    self.display(ui, index, now, &state, telemetry);
                    return Ok(());
                }
                InputState::Tracking(_) if self.gap_since.is_some() || epoch != state.epoch => {
                    // A loss and recovery can both fall between two UI ticks.
                    if self.gap_since.take().is_none() {
                        self.motion.hold(lease.position()?);
                    }
                    self.gate.epoch = Some(state.epoch);
                    self.last_display = None;
                }
                _ => {}
            }
        }
        match self.gate.decide(&state, now, self.offset) {
            Decision::Wait => {}
            Decision::Disarm(reason) => return Err(reason.into()),
            Decision::Apply(seconds, speed) => {
                let (position, rate) = self.motion.apply(now, seconds, speed);
                controller.dvs_apply(lease, position, rate)?;
            }
        }
        self.display(ui, index, now, &state, telemetry);
        Ok(())
    }

    fn display(
        &mut self,
        ui: &AppWindow,
        index: usize,
        now: Instant,
        state: &InputSnapshot,
        data: Telemetry,
    ) {
        if self
            .last_display
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(40))
        {
            return;
        }
        self.last_display = Some(now);
        meters(ui, index, data.quality, data.accuracy);
        let edition = match data.record {
            Some(Record::SeratoSecondEditionA) => "Serato 2A",
            Some(Record::SeratoSecondEditionB) => "Serato 2B",
            Some(Record::SeratoCd) => "Serato CD",
            Some(Record::TraktorA) => "Traktor Scratch A",
            Some(Record::TraktorB) => "Traktor Scratch B",
            Some(Record::RekordboxA) => "Rekordbox A",
            Some(Record::RekordboxB) => "Rekordbox B",
            None if self.learn_relative => "VINYL",
            None => "AUTO",
        };
        let calibration = if self.learn_relative && !data.relative_ready {
            "Learning reference speed"
        } else if !self.automatic {
            "Manual"
        } else if data.calibrated {
            "Calibrated"
        } else {
            "Calibrating"
        };
        let movement = match state.state {
            InputState::Tracking(observation) => {
                let speed = observation.speed;
                let unit = if data.record == Some(Record::SeratoCd) {
                    format!("{:.2}×", speed.abs())
                } else {
                    format!("{:.1} RPM", speed.abs() * (100.0 / 3.0))
                };
                format!(
                    "{} {} · {unit} · {:+.1}%",
                    if speed < 0.0 { "◀" } else { "▶" },
                    native(self.motion.gesture(now)),
                    (speed.abs() - 1.0) * 100.0
                )
            }
            _ if self.gap_since.is_some() => format!("■ {} · 0 RPM", native("Signal lost")),
            _ => native("Waiting for timecode"),
        };
        status(
            ui,
            index,
            format!(
                "{} · {edition} · {} · {movement} · {} {:+.1} dB",
                if index == 0 { "A" } else { "B" },
                self.motion.mode(),
                native(calibration),
                data.gain_db
            ),
        );
    }
}

fn armed(ui: &AppWindow, index: usize, value: bool) {
    if index == 0 {
        ui.set_dvs_a_armed(value);
    } else {
        ui.set_dvs_b_armed(value);
    }
}

fn meters(ui: &AppWindow, index: usize, quality: f32, accuracy: f32) {
    if index == 0 {
        ui.set_dvs_a_quality(quality);
        ui.set_dvs_a_accuracy(accuracy);
    } else {
        ui.set_dvs_b_quality(quality);
        ui.set_dvs_b_accuracy(accuracy);
    }
}
struct State {
    controller: Rc<AudioController>,
    devices: Vec<InputDevice>,
    scan: Option<mpsc::Receiver<Result<InputInventory, String>>>,
    sessions: [Option<Session>; 2],
    transport_timer: Timer,
    save: Option<mpsc::Receiver<std::io::Result<()>>>,
}
fn deck(index: usize) -> DeckId {
    if index == 0 {
        DeckId::A
    } else {
        DeckId::B
    }
}
fn status(ui: &AppWindow, index: usize, text: String) {
    if index == 0 {
        ui.set_dvs_a_status(text.into());
    } else {
        ui.set_dvs_b_status(text.into());
    }
}
impl State {
    fn refresh(&mut self, ui: &AppWindow) {
        if self.scan.is_some() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("dvs-input-list".into())
            .spawn(move || {
                let _ = tx.send(drdj_dvs::enumerate_inputs());
            }) {
            Ok(_) => {
                self.scan = Some(rx);
                ui.set_dvs_status("Reading input metadata…".into());
            }
            Err(error) => ui.set_dvs_status(format!("Input scan could not start: {error}").into()),
        }
    }
    fn stop(&mut self, index: usize, ui: &AppWindow) {
        armed(ui, index, false);
        meters(ui, index, 0.0, 0.0);
        if let Some(mut session) = self.sessions[index].take() {
            if let Some(lease) = session.lease.take() {
                self.controller.dvs_release(lease);
            }
            drop(session);
        }
        status(
            ui,
            index,
            format!("{}: stopped", if index == 0 { "A" } else { "B" }),
        );
    }
    fn arm(&mut self, index: usize, ui: &AppWindow) {
        let selected = usize::try_from(ui.get_dvs_input_choice())
            .ok()
            .and_then(|index| self.devices.get(index))
            .cloned();
        let Some(device) = selected else {
            ui.set_dvs_status("Refresh and select an input first".into());
            return;
        };
        if self.sessions[1 - index]
            .as_ref()
            .is_some_and(|session| session.device.name == device.name)
        {
            ui.set_dvs_status("This input is already assigned to the other deck".into());
            return;
        }
        let Some(&(record, key)) = settings::EDITIONS.get(ui.get_dvs_record_choice() as usize)
        else {
            return;
        };
        let calibration = Calibration {
            automatic: ui.get_dvs_auto_calibration(),
            gain_db: ui.get_dvs_gain_db() as f32,
            phase_deg: ui.get_dvs_phase_deg() as f32,
        };
        let learn_relative = key == "learn_relative";
        let relative = learn_relative || ui.get_dvs_mode() == 1;
        self.stop(index, ui);
        let result = (|| -> Result<Session, String> {
            let lease = self.controller.dvs_arm(deck(index))?;
            let offset = f64::from(ui.get_dvs_offset_ms()) / 1000.0;
            let position = (lease.position()? + offset).max(0.0);
            let automatic = calibration.automatic;
            let input = if learn_relative {
                InputCapture::learn_relative(device.clone(), ui.get_dvs_phono(), calibration)
            } else {
                InputCapture::configured(device.clone(), record, ui.get_dvs_phono(), calibration)
            };
            match input {
                Ok(capture) => Ok(Session {
                    capture,
                    lease: Some(lease),
                    gate: Gate::new(),
                    offset,
                    device,
                    motion: transport::Motion::new(relative, position, ui.get_dvs_pitch_range()),
                    gap_since: None,
                    last_display: None,
                    automatic,
                    learn_relative,
                }),
                Err(error) => {
                    self.controller.dvs_release(lease);
                    Err(error.to_string())
                }
            }
        })();
        match result {
            Ok(session) => {
                self.sessions[index] = Some(session);
                armed(ui, index, true);
                match settings::remember(key) {
                    Ok(rx) => self.save = Some(rx),
                    Err(_) => ui.set_dvs_status("Could not save DVS edition".into()),
                }
                status(
                    ui,
                    index,
                    format!(
                        "{}: armed — waiting for timecode",
                        if index == 0 { "A" } else { "B" }
                    ),
                );
            }
            Err(error) => status(ui, index, format!("DVS arm failed: {error}")),
        }
    }
    fn poll_setup(&mut self, ui: &AppWindow) {
        if let Some(rx) = &self.save {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                Ok(Ok(())) => self.save = None,
                _ => {
                    self.save = None;
                    ui.set_dvs_status("Could not save DVS edition".into());
                }
            }
        }
        if let Some(scan) = self.scan.as_ref() {
            let result = match scan.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Input enumeration worker stopped".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.scan = None;
                match result {
                    Ok(inventory) => {
                        let selected = usize::try_from(ui.get_dvs_input_choice())
                            .ok()
                            .and_then(|index| self.devices.get(index))
                            .cloned();
                        self.devices = inventory.devices;
                        let index = selected
                            .as_ref()
                            .and_then(|old| self.devices.iter().position(|device| device == old));
                        ui.set_dvs_input_names(ModelRc::new(VecModel::from(
                            self.devices
                                .iter()
                                .map(|device| {
                                    format!("{} — {} Hz, channels 1/2", device.name, device.rate)
                                        .into()
                                })
                                .collect::<Vec<_>>(),
                        )));
                        ui.set_dvs_input_choice(index.map_or(-1, |index| index as i32));
                        ui.set_dvs_status(
                            format!(
                                "{} inputs. {}",
                                self.devices.len(),
                                inventory.errors.join("; ")
                            )
                            .into(),
                        );
                    }
                    Err(error) => {
                        self.devices.clear();
                        ui.set_dvs_input_choice(-1);
                        ui.set_dvs_input_names(ModelRc::default());
                        ui.set_dvs_status(format!("Input scan failed: {error}").into());
                    }
                }
            }
        }
    }

    fn transport(&mut self, ui: &AppWindow) {
        for (index, slot) in self.sessions.iter_mut().enumerate() {
            let Some(session) = slot else { continue };
            if let Err(error) = session.advance(&self.controller, ui, index) {
                if let Some(lease) = session.lease.take() {
                    self.controller.dvs_release(lease);
                }
                armed(ui, index, false);
                meters(ui, index, 0.0, 0.0);
                let label = if index == 0 { "A" } else { "B" };
                status(ui, index, format!("{label}: {error}; ARM required"));
                *slot = None;
            }
        }
        if self.sessions.iter().all(Option::is_none) {
            self.transport_timer.stop();
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        for session in self.sessions.iter_mut().flatten() {
            if let Some(lease) = session.lease.take() {
                self.controller.dvs_release(lease);
            }
        }
    }
}
pub fn wire(ui: &AppWindow, controller: Rc<AudioController>) -> Timer {
    ui.set_dvs_available(true);
    if let Some(choice) = settings::load() {
        ui.set_dvs_record_choice(choice);
    }
    let weak = ui.as_weak();
    ui.on_dvs_license(move || {
        if let Some(ui) = weak.upgrade() {
            ui.dvs_license_dialog().set_license_text(format!("DVS decoder copyright (C) 2026 Mark Hills. GPL-3.0-only; no warranty.\nCombined DVS builds are distributed on GPLv3-compatible terms.\nSource and build instructions: https://github.com/yovannyr/DRDJPro-Rust\nPinned xwax source: be863572137929f70aa3ff0cef3b6b76f4973005\n\n{}\n\n{}",include_str!("../THIRD_PARTY_NOTICES.md"),include_str!("../crates/drdj-dvs/vendor/xwax/COPYING")).into());
            ui.open_dialog(crate::DialogPage::DvsLicense);
        }
    });
    let weak = ui.as_weak();
    ui.dvs_license_dialog().on_dismiss(move || {
        if let Some(ui) = weak.upgrade() {
            ui.close_dialog(crate::DialogPage::DvsLicense);
        }
    });
    let state = Rc::new(RefCell::new(State {
        controller,
        devices: vec![],
        scan: None,
        sessions: [None, None],
        transport_timer: Timer::default(),
        save: None,
    }));
    let weak = ui.as_weak();
    let refresh = Rc::clone(&state);
    ui.on_dvs_refresh(move || {
        if let Some(ui) = weak.upgrade() {
            refresh.borrow_mut().refresh(&ui);
        }
    });
    let weak = ui.as_weak();
    let arm = Rc::clone(&state);
    ui.on_dvs_arm(move |index| {
        if let (Ok(index), Some(ui)) = (usize::try_from(index), weak.upgrade()) {
            if index < 2 {
                let mut state = arm.borrow_mut();
                state.arm(index, &ui);
                if state.sessions[index].is_some() && !state.transport_timer.running() {
                    let owner = Rc::downgrade(&arm);
                    let window = ui.as_weak();
                    state.transport_timer.start(
                        TimerMode::Repeated,
                        Duration::from_millis(2),
                        move || {
                            if let (Some(owner), Some(ui)) = (owner.upgrade(), window.upgrade()) {
                                owner.borrow_mut().transport(&ui);
                            }
                        },
                    );
                }
            }
        }
    });
    let weak = ui.as_weak();
    let stop = Rc::clone(&state);
    ui.on_dvs_stop(move |index| {
        if let (Ok(index), Some(ui)) = (usize::try_from(index), weak.upgrade()) {
            if index < 2 {
                stop.borrow_mut().stop(index, &ui);
            }
        }
    });
    let timer = Timer::default();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
        if let Some(ui) = weak.upgrade() {
            state.borrow_mut().poll_setup(&ui);
        }
    });
    timer
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tracking(now: Instant, epoch: u64) -> InputSnapshot {
        InputSnapshot {
            revision: 1,
            epoch,
            state: InputState::Tracking(drdj_dvs::Observation {
                position_seconds: 2.0,
                speed: 0.95,
                stamp_age_seconds: 0.0,
            }),
            lost_frames: 0,
            observed_at: now,
        }
    }
    #[test]
    fn dvs_gate_extrapolates_fresh_stamps_and_never_rearms_after_loss() {
        let mut gate = Gate::new();
        let now = gate.armed;
        assert!(
            matches!(gate.decide(&tracking(now,1),now+Duration::from_millis(10),0.1),Decision::Apply(seconds,_) if (seconds-2.1095).abs()<1e-8)
        );
        let loss = tracking(now + Duration::from_millis(10), 2);
        assert!(matches!(
            gate.decide(&loss, loss.observed_at, 0.0),
            Decision::Disarm(_)
        ));
        assert!(matches!(
            gate.decide(&tracking(now, 2), now, 0.0),
            Decision::Wait
        ));
    }
    #[test]
    fn dvs_gate_rejects_stale_invalid_and_silent_signals_but_allows_bounded_initialization() {
        let mut gate = Gate::new();
        let now = gate.armed;
        let mut initial = tracking(now, 1);
        initial.state = InputState::Starting;
        assert!(matches!(
            gate.decide(&initial, now + Duration::from_millis(200), 0.0),
            Decision::Wait
        ));
        assert!(matches!(
            gate.decide(&tracking(now, 1), now + Duration::from_millis(60), 0.0),
            Decision::Disarm(_)
        ));
        let mut gate = Gate::new();
        let now = gate.armed;
        assert!(matches!(
            gate.decide(&initial, now + Duration::from_secs(4), 0.0),
            Decision::Disarm(_)
        ));
        let mut gate = Gate::new();
        let now = gate.armed;
        let mut bad = tracking(now, 1);
        if let InputState::Tracking(ref mut observation) = bad.state {
            observation.speed = f64::NAN;
        }
        assert!(matches!(gate.decide(&bad, now, 0.0), Decision::Disarm(_)));
        let mut gate = Gate::new();
        let now = gate.armed;
        gate.decide(&tracking(now, 1), now, 0.0);
        let mut loss = tracking(now, 1);
        loss.state = InputState::SignalLost;
        assert!(matches!(gate.decide(&loss, now, 0.0), Decision::Disarm(_)));
    }
}
