use super::*;
use crate::MidiMapping;
use std::{collections::BTreeMap, sync::atomic::Ordering, time::Instant};
mod dispatch;
mod feedback;
mod ports;
mod profile;
#[cfg(test)]
mod stem_tests;
use profile::{Binding, Curve, Key, Mode, TARGETS};
const MODES: [Mode; 4] = [
    Mode::Toggle,
    Mode::Momentary,
    Mode::Absolute,
    Mode::Relative,
];
const CURVES: [Curve; 3] = [Curve::Linear, Curve::Logarithmic, Curve::Exponential];
#[derive(Default)]
struct Inputs {
    edges: BTreeMap<Key, dispatch::Edge>,
    // A conflicting Learn or interrupted hold consumes the entire gesture,
    // even if its release arrives on a later wake or crosses a settings edit.
    release_guard: std::collections::BTreeSet<Key>,
    bindings: BTreeMap<Key, Binding>,
    dropped: u64,
    skip_until: Option<Instant>,
}
impl Inputs {
    fn release(&mut self, ui: &AppWindow, holds: &mut dispatch::Holds) {
        for (key, edge) in &self.edges {
            if edge.on {
                if let Some(b) = self
                    .bindings
                    .get(key)
                    .filter(|b| dispatch::held_target(b.target))
                {
                    dispatch::hold(ui, *b, false, holds);
                }
            }
        }
        self.edges.clear();
        self.skip_until = Some(Instant::now());
    }
}
struct Learn {
    device: String,
    binding: Binding,
    since: Instant,
    feed: std::sync::Weak<ports::Feed>,
}
#[derive(Default)]
pub(super) struct State {
    holds: dispatch::Holds,
    service: Option<ports::Service>,
    catalog: ports::Catalog,
    inputs: BTreeMap<String, Inputs>,
    open: bool,
    name: String,
    row: Option<Key>,
    learn: Option<Learn>,
    pending: Option<(u64, profile::Settings)>,
    serial: u64,
    lights: Option<feedback::Lights>,
    notice: String,
    activity: Option<(Key, u16, Instant)>,
}
fn list(strings: impl Iterator<Item = String>) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(
        strings.map(slint::SharedString::from).collect::<Vec<_>>(),
    ))
}
fn key_text(k: Key) -> String {
    let ty = match k.status >> 4 {
        9 => "Note",
        11 => "CC",
        _ => "Bend",
    };
    format!("Ch {} · {ty} {}", (k.status & 15) + 1, k.number)
}
fn form(p: &MidiMapping<'_>, key: Key) -> Option<Binding> {
    let target = TARGETS.get(p.get_target() as usize)?.0;
    if target.stem_command().is_some() {
        p.set_mode(0);
        p.set_curve(0);
    } else if target.performance_control() {
        p.set_mode(1);
    }
    Some(Binding {
        key,
        target,
        deck: u8::try_from(p.get_deck()).ok()?.min(1),
        mode: *MODES.get(p.get_mode() as usize)?,
        curve: *CURVES.get(p.get_curve() as usize)?,
    })
}
fn manual_key(p: &MidiMapping<'_>) -> Option<Key> {
    let message = p.get_message_type();
    let channel = p.get_channel();
    let number = p.get_number();
    if !(1..=16).contains(&channel) || !(0..=127).contains(&number) {
        return None;
    }
    let kind = match message {
        0 => 0x90,
        1 => 0xb0,
        2 => 0xe0,
        _ => return None,
    };
    Some(Key {
        status: kind | (channel - 1) as u8,
        number: if kind == 0xe0 { 0 } else { number as u8 },
    })
}
impl State {
    fn rows(&self) -> Vec<Binding> {
        if self.name.is_empty() {
            Vec::new()
        } else {
            profile::bindings(&self.name, self.catalog.settings.devices.get(&self.name))
        }
    }
    fn select(&mut self, p: &MidiMapping<'_>, key: Option<Key>) {
        self.row = key;
        if let Some((index, b)) = self
            .rows()
            .iter()
            .enumerate()
            .find(|(_, b)| Some(b.key) == key)
        {
            p.set_row_index(index as i32);
            p.set_target(
                TARGETS
                    .iter()
                    .position(|(t, _)| *t == b.target)
                    .unwrap_or_default() as i32,
            );
            p.set_deck(i32::from(b.deck));
            p.set_mode(MODES.iter().position(|m| *m == b.mode).unwrap_or_default() as i32);
            p.set_curve(
                CURVES
                    .iter()
                    .position(|c| *c == b.curve)
                    .unwrap_or_default() as i32,
            );
        } else {
            p.set_row_index(-1);
        }
    }
    fn draw(&self, p: &MidiMapping<'_>) {
        p.set_stem_start((TARGETS.len() - profile::STEM_TARGETS.len()) as i32);
        p.set_targets(list(
            TARGETS
                .iter()
                .map(|(_, label)| crate::message_text::native(label)),
        ));
        p.set_ports(list(self.catalog.ports.iter().map(|p| p.name.clone())));
        let ix = self.catalog.ports.iter().position(|v| v.name == self.name);
        p.set_port_index(ix.map_or(-1, |i| i as i32));
        let port = ix.map(|i| &self.catalog.ports[i]);
        p.set_connected(port.is_some_and(|p| p.feed.is_some()));
        p.set_output(port.is_some_and(|p| p.output));
        p.set_feedback_enabled(profile::feedback_enabled(
            &self.name,
            self.catalog.settings.devices.get(&self.name),
        ));
        p.set_model(
            if port.is_some() {
                profile::model(&self.name).unwrap_or("Generic MIDI")
            } else {
                ""
            }
            .into(),
        );
        p.set_writable(self.catalog.writable && self.pending.is_none());
        p.set_learning(self.learn.is_some());
        let rows = self.rows();
        p.set_rows(list(rows.iter().map(|b| {
            format!(
                "{}  →  {} · {}",
                key_text(b.key),
                if b.deck == 0 { "A" } else { "B" },
                crate::message_text::native(
                    TARGETS
                        .iter()
                        .find(|(t, _)| *t == b.target)
                        .map_or("", |(_, s)| s)
                )
            )
        })));
        p.set_row_index(
            rows.iter()
                .position(|b| Some(b.key) == self.row)
                .map_or(-1, |n| n as i32),
        );
        p.set_status(
            if self.notice.is_empty() {
                self.catalog.status.as_str()
            } else {
                &self.notice
            }
            .into(),
        );
    }
    fn edit(
        &mut self,
        key: Option<Key>,
        binding: Option<Binding>,
        connection: Option<bool>,
    ) -> Result<(), String> {
        if self.pending.is_some() || !self.catalog.writable || self.name.is_empty() {
            return Err("MIDI mapping storage unavailable.".into());
        }
        if binding.is_some_and(|b| b.target.stem_command().is_some() && b.key.status >> 4 == 14) {
            return Err("Stem buttons need a MIDI note or CC.".into());
        }
        let mut next = self.catalog.settings.clone();
        let device = next.devices.entry(self.name.clone()).or_default();
        if let Some(key) = key {
            device.custom.retain(|b| b.key != key);
            device.removed.retain(|k| *k != key);
            if let Some(b) = binding {
                device.custom.push(b);
            } else {
                device.removed.push(key);
            }
        }
        if let Some(enabled) = connection {
            device.enabled = Some(enabled);
        }
        self.save_settings(next)
    }

    fn save_settings(&mut self, next: profile::Settings) -> Result<(), String> {
        self.serial = self.serial.wrapping_add(1);
        self.service
            .as_ref()
            .ok_or("MIDI worker unavailable.")?
            .send(ports::Command::Save(self.serial, next.clone()))?;
        self.pending = Some((self.serial, next));
        self.notice = "Saving MIDI mapping…".into();
        Ok(())
    }
    fn reconcile(&mut self, ui: &AppWindow, next: ports::Catalog) {
        for (name, input) in &mut self.inputs {
            let old = self
                .catalog
                .ports
                .iter()
                .find(|p| p.name == *name)
                .and_then(|p| p.feed.as_ref());
            let new = next
                .ports
                .iter()
                .find(|p| p.name == *name)
                .and_then(|p| p.feed.as_ref());
            let changed = !old.zip(new).is_some_and(|(a, b)| Arc::ptr_eq(a, b));
            let bindings = profile::bindings(name, next.settings.devices.get(name))
                .into_iter()
                .map(|b| (b.key, b))
                .collect::<BTreeMap<_, _>>();
            let reset_queue = changed || input.bindings != bindings;
            input.edges.retain(|key, edge| {
                // A discarded packet could release any held control, including Cue and Shift.
                let keep = !changed
                    && bindings.get(key) == input.bindings.get(key)
                    && !(reset_queue
                        && bindings.get(key).is_some_and(|b| {
                            dispatch::held_target(b.target) || b.target.stem_command().is_some()
                        }));
                if !keep && edge.on {
                    if let Some(b) = input.bindings.get(key) {
                        if dispatch::held_target(b.target) {
                            if !changed && edge.down && matches!(key.status >> 4, 9 | 11) {
                                input.release_guard.insert(*key);
                            }
                            dispatch::hold(ui, *b, false, &mut self.holds);
                        }
                    }
                }
                keep
            });
            if changed {
                input.dropped = 0;
                input.release_guard.clear();
            }
            if reset_queue {
                input.skip_until = Some(Instant::now());
            }
            input.bindings = bindings;
        }
        self.inputs.retain(|name, _| {
            next.ports
                .iter()
                .any(|p| p.name == *name && p.feed.is_some())
        });
        for port in &next.ports {
            if port.feed.is_some() {
                self.inputs
                    .entry(port.name.clone())
                    .or_insert_with(|| Inputs {
                        bindings: profile::bindings(
                            &port.name,
                            next.settings.devices.get(&port.name),
                        )
                        .into_iter()
                        .map(|b| (b.key, b))
                        .collect(),
                        ..Default::default()
                    });
            }
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|(id, _)| *id == next.request)
        {
            let (_, expected) = self.pending.take().unwrap();
            self.notice = if let Some(err) = &next.save_error {
                err.clone()
            } else if next.settings == expected {
                "MIDI mapping saved.".into()
            } else if next.status.is_empty() {
                "MIDI mapping could not be saved.".into()
            } else {
                next.status.clone()
            };
        }
        if !next.ports.iter().any(|p| p.name == self.name) {
            if !self.name.is_empty() {
                self.notice = format!("{} · MIDI disconnected", self.name);
            }
            self.name = next
                .ports
                .first()
                .map_or_else(String::new, |p| p.name.clone());
            self.row = None;
            self.activity = None;
        }
        self.catalog = next;
    }
}
impl AudioController {
    #[cfg(any(target_os = "windows", test))]
    pub(super) fn release_mapped_midi(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = self.midi_mapping.borrow_mut();
        let State { inputs, holds, .. } = &mut *s;
        for input in inputs.values_mut() {
            input.release(&ui, holds);
        }
    }
    pub(crate) fn start_midi_mapping(&self, wake: crate::midi_wake::Wake) {
        let mut s = self.midi_mapping.borrow_mut();
        match crate::library_store::default_path().and_then(|p| {
            ports::Service::spawn(crate::library_store::side_path(&p, ".midi.json"), wake)
        }) {
            Ok(worker) => s.service = Some(worker),
            Err(err) => s.notice = err,
        }
    }
    pub(super) fn wire_midi_mapping(self: &Rc<Self>, ui: &AppWindow) {
        let p = ui.global::<MidiMapping>();
        let weak = Rc::downgrade(self);
        p.on_open_editor(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let mut s = c.midi_mapping.borrow_mut();
                    s.open = true;
                    s.draw(&ui.global::<MidiMapping>());
                    ui.open_dialog(crate::DialogPage::MidiMapping);
                }
            }
        });
        let weak = Rc::downgrade(self);
        p.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let mut s = c.midi_mapping.borrow_mut();
                    s.open = false;
                    s.learn = None;
                    ui.close_dialog(crate::DialogPage::MidiMapping);
                }
            }
        });
        let weak = Rc::downgrade(self);
        p.on_select_port(move |i| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let p = ui.global::<MidiMapping>();
                    let mut s = c.midi_mapping.borrow_mut();
                    let Some(name) = s.catalog.ports.get(i as usize).map(|p| p.name.clone()) else {
                        return;
                    };
                    s.name = name;
                    s.learn = None;
                    s.row = None;
                    s.activity = None;
                    s.notice.clear();
                    s.draw(&p);
                }
            }
        });
        let weak = Rc::downgrade(self);
        p.on_select_row(move |i| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let mut s = c.midi_mapping.borrow_mut();
                    let key = s.rows().get(i as usize).map(|b| b.key);
                    s.select(&ui.global::<MidiMapping>(), key);
                }
            }
        });
        for action in 0..7 {
            let weak = Rc::downgrade(self);
            let handle = move || {
                if let Some(c) = weak.upgrade() {
                    if let Some(ui) = c.ui.upgrade() {
                        let p = ui.global::<MidiMapping>();
                        let mut s = c.midi_mapping.borrow_mut();
                        let result = (|| -> Result<(), String> {
                            match action {
                                0 => {
                                    let enabled = !p.get_connected();
                                    s.learn = None;
                                    s.edit(None, None, Some(enabled))?;
                                }
                                1 => {
                                    let port = s
                                        .catalog
                                        .ports
                                        .iter()
                                        .find(|v| v.name == s.name)
                                        .and_then(|v| v.feed.as_ref())
                                        .ok_or("Connect the MIDI input first.")?;
                                    let binding = form(
                                        &p,
                                        Key {
                                            status: 0,
                                            number: 0,
                                        },
                                    )
                                    .ok_or("Invalid MIDI mappings.")?;
                                    s.learn = Some(Learn {
                                        device: s.name.clone(),
                                        since: Instant::now(),
                                        binding,
                                        feed: Arc::downgrade(port),
                                    });
                                    let name = s.name.clone();
                                    let State { inputs, holds, .. } = &mut *s;
                                    if let Some(input) = inputs.get_mut(&name) {
                                        input.release(&ui, holds);
                                    }
                                    s.notice = "Move a MIDI control within ten seconds.".into();
                                }
                                2 | 3 => {
                                    let key = s.row.ok_or("Select a MIDI assignment.")?;
                                    let binding = if action == 2 {
                                        Some(form(&p, key).ok_or("Invalid MIDI mappings.")?)
                                    } else {
                                        None
                                    };
                                    s.edit(Some(key), binding, None)?;
                                }
                                4 => {
                                    if s.learn.is_some() {
                                        return Ok(());
                                    }
                                    let key = manual_key(&p).ok_or("Invalid MIDI mappings.")?;
                                    if s.rows().iter().any(|b| b.key == key) {
                                        return Err(
                                            "Already assigned. Select the existing row to edit it."
                                                .into(),
                                        );
                                    }
                                    let binding = form(&p, key).ok_or("Invalid MIDI mappings.")?;
                                    s.edit(Some(key), Some(binding), None)?;
                                    s.row = Some(key);
                                }
                                6 => {
                                    if s.pending.is_some()
                                        || !s.catalog.writable
                                        || s.name.is_empty()
                                    {
                                        return Err("MIDI mapping storage unavailable.".into());
                                    }
                                    let mut next = s.catalog.settings.clone();
                                    next.devices.entry(s.name.clone()).or_default().feedback =
                                        Some(!p.get_feedback_enabled());
                                    s.save_settings(next)?;
                                }
                                _ => {
                                    s.learn = None;
                                    s.notice.clear();
                                }
                            };
                            Ok(())
                        })();
                        if let Err(err) = result {
                            s.notice = err;
                        }
                        s.draw(&p);
                    }
                }
            };
            match action {
                0 => p.on_connect_port(handle),
                1 => p.on_learn(handle),
                2 => p.on_update(handle),
                3 => p.on_remove(handle),
                4 => p.on_add_assignment(handle),
                6 => p.on_toggle_feedback(handle),
                _ => p.on_cancel_learn(handle),
            }
        }
    }
    pub(super) fn poll_midi_mapping(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = self.midi_mapping.borrow_mut();
        if s.service.is_none() {
            return;
        }
        let lights = if s.catalog.ports.iter().any(|p| p.output) {
            feedback::Lights::capture(&ui, &s.holds)
        } else {
            feedback::Lights::default()
        };
        if s.lights != Some(lights)
            && s.service
                .as_ref()
                .is_some_and(|w| w.send(ports::Command::Led(lights)).is_ok())
        {
            s.lights = Some(lights);
        }
        if s.open {
            ui.global::<MidiMapping>().set_activity(
                s.activity
                    .filter(|(_, _, t)| t.elapsed() < Duration::from_secs(1))
                    .map(|(k, v, _)| format!("{} = {v}", key_text(k)))
                    .unwrap_or_else(|| "—".into())
                    .into(),
            );
        }
    }

    pub(crate) fn dispatch_midi_mapping(&self, wake: &crate::midi_wake::Wake) {
        let Ok(mut s) = self.midi_mapping.try_borrow_mut() else {
            return;
        };
        let Some(worker) = &s.service else { return };
        let next = worker.changed(s.catalog.rev);
        let Some(ui) = self.ui.upgrade() else { return };
        let p = ui.global::<MidiMapping>();
        let mut redraw = next.is_some();
        if let Some(next) = next {
            s.reconcile(&ui, next);
        }
        if s.learn.as_ref().is_some_and(|l| {
            l.since.elapsed() >= Duration::from_secs(10)
                || !s.catalog.ports.iter().any(|p| {
                    p.name == l.device
                        && p.feed
                            .as_ref()
                            .is_some_and(|f| l.feed.ptr_eq(&Arc::downgrade(f)))
                })
        }) {
            s.learn = None;
            s.notice = "MIDI Learn ended.".into();
            redraw = true;
        }
        let mut learned = None;
        let State {
            holds,
            inputs,
            catalog,
            name,
            activity,
            learn,
            notice,
            ..
        } = &mut *s;
        for port in &catalog.ports {
            let (Some(feed), Some(input)) = (&port.feed, inputs.get_mut(&port.name)) else {
                continue;
            };
            let dropped = feed.dropped.load(Ordering::Relaxed);
            if dropped != input.dropped {
                for (key, edge) in &input.edges {
                    if edge.on {
                        if let Some(b) = input.bindings.get(key) {
                            if dispatch::held_target(b.target) {
                                dispatch::hold(&ui, *b, false, holds);
                            }
                        }
                    }
                }
                input.edges.clear();
                input.dropped = dropped;
                input.skip_until = Some(Instant::now());
                *notice = "MIDI input overflow. Held controls released.".into();
                redraw = true;
            }
            if feed.queue.is_empty() {
                continue;
            }
            let pioneer = profile::model(&port.name).is_some_and(|n| n.starts_with("Pioneer"));
            for _ in 0..128 {
                let Some(event) = feed.queue.pop() else { break };
                if &port.name == name {
                    *activity = Some((event.key, event.value, event.time));
                }
                if input.release_guard.contains(&event.key) {
                    if event.value == 0 || (event.key.status >> 4 == 11 && event.value < 64) {
                        input.release_guard.remove(&event.key);
                    }
                    continue;
                }
                if input.skip_until.is_some_and(|t| event.time <= t)
                    || event.time < self.transport_accept_after()
                {
                    continue;
                }
                if let Some(l) = learn.as_ref().filter(|l| l.device == port.name) {
                    if event.time >= l.since
                        && (event.key.status >> 4 != 9 || event.value > 0)
                        && (l.binding.target.stem_command().is_none()
                            || event.key.status >> 4 == 9
                            || (event.key.status >> 4 == 11 && event.value >= 64))
                        && learned.is_none()
                    {
                        let mut b = l.binding;
                        b.key = event.key;
                        if input.bindings.get(&event.key).is_some_and(|old| {
                            (old.target.stem_command().is_some()
                                || b.target.stem_command().is_some())
                                && (event.key.status >> 4 == 9 || event.value >= 64)
                        }) {
                            input.release_guard.insert(event.key);
                        }
                        learned = Some(b);
                    }
                    continue;
                }
                if let Some(b) = input.bindings.get(&event.key) {
                    let mut event = event;
                    if pioneer
                        && b.target == profile::Target::Jog
                        && b.mode == Mode::Relative
                        && event.key.status >> 4 == 11
                        && (33..=35).contains(&event.key.number)
                    {
                        // Pioneer uses 64 as the neutral point for wheel deltas.
                        event.value = (event.value + 64) & 127;
                    }
                    self.with_midi_time(event.time, || {
                        dispatch::apply(
                            &ui,
                            *b,
                            event,
                            input.edges.entry(event.key).or_default(),
                            holds,
                        )
                    });
                }
            }
            if !feed.queue.is_empty() {
                wake.signal();
            }
        }
        if let Some(b) = learned {
            s.learn = None;
            s.row = Some(b.key);
            // MIDI Learn must not silently displace a transport or performance
            // binding. Reassignment is available via an explicit row edit.
            if s.rows().iter().any(|old| {
                old.key == b.key
                    && (b.target.stem_command().is_some() || old.target.stem_command().is_some())
            }) {
                s.select(&p, Some(b.key));
                s.notice = "Already assigned. Select the existing row to edit it.".into();
            } else if let Err(e) = s.edit(Some(b.key), Some(b), None) {
                s.notice = e;
            }
            redraw = true;
        }
        if s.open && redraw {
            s.draw(&p);
        }
    }
}
