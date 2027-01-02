use super::{
    feedback::Lights,
    profile::{self, Binding, Key, Settings},
};
use crossbeam::queue::ArrayQueue;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) struct Packet {
    pub key: Key,
    pub value: u16,
    pub max: u16,
    pub time: Instant,
}
pub(super) struct Feed {
    pub queue: ArrayQueue<Packet>,
    pub dropped: AtomicU64,
}
#[derive(Clone)]
pub(super) struct Port {
    pub name: String,
    pub feed: Option<Arc<Feed>>,
    pub output: bool,
}
#[derive(Clone, Default)]
pub(super) struct Catalog {
    pub ports: Vec<Port>,
    pub status: String,
    pub writable: bool,
    pub settings: Settings,
    pub rev: u64,
    pub request: u64,
    pub save_error: Option<String>,
}
pub(super) enum Command {
    Save(u64, Settings),
    Led(Lights),
}
pub(super) struct Service {
    tx: mpsc::SyncSender<Command>,
    state: Arc<Mutex<Catalog>>,
}
struct Native {
    party_mix: bool,
    _input: midir::MidiInputConnection<()>,
    output: Option<midir::MidiOutputConnection>,
    feed: Arc<Feed>,
    bindings: Vec<Binding>,
    led: Option<Lights>,
}
impl Native {
    fn send_lights(&mut self, lights: Lights) -> Result<(), String> {
        let Some(output) = self.output.as_mut() else {
            return Ok(());
        };
        if self.led == Some(lights) {
            return Ok(());
        }
        for binding in &self.bindings {
            let Some(on) = lights.active(binding) else {
                continue;
            };
            if self.led.and_then(|last| last.active(binding)) == Some(on) {
                continue;
            }
            let key = binding.key;
            let status = if self.party_mix && !on {
                key.status - 0x10
            } else {
                key.status
            };
            output
                .send(&[status, key.number, if on { 127 } else { 0 }])
                .map_err(|e| e.to_string())?;
        }
        self.led = Some(lights);
        Ok(())
    }

    fn reset_lights(&mut self) {
        if self.send_lights(Lights::default()).is_err() {
            self.output = None;
        }
        self.led = None;
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        self.reset_lights();
    }
}
impl Service {
    #[cfg(test)]
    pub(super) fn fixture(state: Arc<Mutex<Catalog>>) -> (Self, mpsc::Receiver<Command>) {
        let (tx, rx) = mpsc::sync_channel(16);
        (Self { tx, state }, rx)
    }

    pub fn spawn(path: std::path::PathBuf, wake: crate::midi_wake::Wake) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel(16);
        let state = Arc::new(Mutex::new(Catalog::default()));
        let shared = state.clone();
        std::thread::Builder::new()
            .name("midi-mapping-ports".into())
            .spawn(move || {
                let mut view = Catalog::default();
                match Settings::read(&path) {
                    Ok(settings) => {
                        view.settings = settings;
                        view.writable = true;
                    }
                    Err(err) => view.status = err,
                }
                let mut handles = BTreeMap::new();
                let mut last_scan = None;
                let mut lights = Lights::default();
                loop {
                    if last_scan.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
                        let update = scan(&view.settings, view.writable, &mut handles, &wake);
                        match update {
                            Ok((ports, warn)) => {
                                view.ports = ports;
                                if view.writable {
                                    view.status = warn;
                                }
                            }
                            Err(err) => {
                                handles.clear();
                                view.ports.clear();
                                if view.writable {
                                    view.status = err;
                                }
                            }
                        }
                        view.rev = view.rev.wrapping_add(1);
                        if let Ok(mut state) = shared.lock() {
                            *state = view.clone();
                        }
                        // A new input can receive a packet before its feed is published.
                        wake.signal();
                        last_scan = Some(Instant::now());
                    }
                    for device in handles.values_mut() {
                        if let Err(error) = device.send_lights(lights) {
                            view.status = error;
                            device.output = None;
                            device.led = None;
                        }
                    }
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(Command::Save(serial, next)) => {
                            view.save_error = None;
                            match next.write(&path, &view.settings) {
                                Ok(()) => {
                                    view.settings = next;
                                    view.status.clear();
                                }
                                Err(err) => {
                                    if let Ok(saved) = Settings::read(&path) {
                                        view.settings = saved;
                                    }
                                    view.save_error = Some(err.clone());
                                    view.status = err;
                                }
                            }
                            view.request = serial;
                            view.rev = view.rev.wrapping_add(1);
                            if let Ok(mut x) = shared.lock() {
                                *x = view.clone();
                            }
                            last_scan = None;
                        }
                        Ok(Command::Led(next)) => lights = next,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { tx, state })
    }
    pub fn changed(&self, revision: u64) -> Option<Catalog> {
        let s = self.state.try_lock().ok()?;
        (s.rev != revision).then(|| s.clone())
    }
    pub fn send(&self, c: Command) -> Result<(), String> {
        self.tx
            .try_send(c)
            .map_err(|_| "MIDI worker unavailable.".to_string())
    }
}
fn scan(
    settings: &Settings,
    writable: bool,
    handles: &mut BTreeMap<String, Native>,
    wake: &crate::midi_wake::Wake,
) -> Result<(Vec<Port>, String), String> {
    let input = midir::MidiInput::new("DrDJ MIDI discovery").map_err(|e| e.to_string())?;
    let mut names = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    let mut warning = String::new();
    for port in input.ports() {
        let Ok(name) = input.port_name(&port) else {
            continue;
        };
        if profile::reserved(&name) {
            continue;
        }
        if !names.insert(name.clone()) {
            duplicates.insert(name);
        }
    }
    if !duplicates.is_empty() {
        warning = "Duplicate MIDI port names cannot be mapped safely.".into();
    }
    handles.retain(|name, _| {
        writable && names.contains(name) && !duplicates.contains(name) && enabled(settings, name)
    });
    let mut result = Vec::new();
    let mut model_counts = BTreeMap::new();
    for name in &names {
        if let Some(model) = profile::model(name) {
            *model_counts.entry(model).or_insert(0usize) += 1;
        }
    }
    for name in names {
        if duplicates.contains(&name) {
            continue;
        }
        if writable && enabled(settings, &name) && !handles.contains_key(&name) {
            if handles.len() >= 16 {
                warning = "MIDI port limit reached.".into();
            } else {
                match connect(&name, wake.clone()) {
                    Ok(h) => {
                        handles.insert(name.clone(), h);
                    }
                    Err(e) => warning = e,
                }
            }
        }
        if let Some(device) = handles.get_mut(&name) {
            let saved = settings.devices.get(&name);
            let bindings = profile::bindings(&name, saved);
            if bindings != device.bindings {
                device.reset_lights();
                device.bindings = bindings;
            }
            if !profile::feedback_enabled(&name, saved) {
                device.reset_lights();
                device.output = None;
            } else if device.output.is_none() {
                let unique = profile::model(&name).filter(|m| model_counts.get(m) == Some(&1));
                device.output = open_output(&name, unique);
                device.led = None;
            }
        }
        let h = handles.get(&name);
        result.push(Port {
            name,
            feed: h.map(|h| h.feed.clone()),
            output: h.is_some_and(|h| h.output.is_some()),
        });
    }
    Ok((result, warning))
}
fn enabled(s: &Settings, name: &str) -> bool {
    s.devices
        .get(name)
        .and_then(|d| d.enabled)
        .unwrap_or_else(|| profile::model(name).is_some())
}
fn connect(name: &str, wake: crate::midi_wake::Wake) -> Result<Native, String> {
    let mut input = midir::MidiInput::new("DrDJ mapped controller").map_err(|e| e.to_string())?;
    input.ignore(midir::Ignore::All);
    let matches = input
        .ports()
        .into_iter()
        .filter(|p| input.port_name(p).is_ok_and(|n| n == name))
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err("MIDI input changed during discovery.".into());
    }
    let feed = Arc::new(Feed {
        queue: ArrayQueue::new(2048),
        dropped: AtomicU64::new(0),
    });
    let events = feed.clone();
    let handle = input
        .connect(
            &matches[0],
            "DrDJ mapped MIDI input",
            move |_, bytes, _| {
                if let Some((key, value, max)) = Key::decode(bytes) {
                    if events
                        .queue
                        .push(Packet {
                            key,
                            value,
                            max,
                            time: Instant::now(),
                        })
                        .is_err()
                    {
                        events.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    wake.signal();
                }
            },
            (),
        )
        .map_err(|e| e.to_string())?;
    Ok(Native {
        party_mix: profile::model(name) == Some("Numark Party Mix"),
        _input: handle,
        output: None,
        feed,
        bindings: Vec::new(),
        led: None,
    })
}
fn open_output(name: &str, unique_model: Option<&str>) -> Option<midir::MidiOutputConnection> {
    let out = midir::MidiOutput::new("DrDJ controller LEDs").ok()?;
    let ports = out
        .ports()
        .into_iter()
        .filter_map(|p| out.port_name(&p).ok().map(|n| (n, p)))
        .collect::<Vec<_>>();
    let exact = ports.iter().filter(|(n, _)| n == name).collect::<Vec<_>>();
    let entry = match exact.as_slice() {
        [one] => *one,
        [] => {
            let model = unique_model?;
            let matches = ports
                .iter()
                .filter(|(n, _)| profile::model(n) == Some(model))
                .collect::<Vec<_>>();
            match matches.as_slice() {
                [one] => *one,
                _ => return None,
            }
        }
        _ => return None,
    };
    out.connect(&entry.1, "DrDJ mapped MIDI feedback").ok()
}
