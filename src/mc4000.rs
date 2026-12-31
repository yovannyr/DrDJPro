//! MC4000 input: no engine/UI access from the MIDI callback.
use std::sync::{
    atomic::{AtomicBool, AtomicU16, AtomicU8, Ordering},
    mpsc::{self, Receiver},
    Arc,
};
#[derive(Debug, PartialEq)]
pub enum Command {
    Toggle(usize),
    Keylock(usize),
    Cue(usize, bool),
    TrackStart(usize),
    Stutter(usize),
    HeadphoneCue(usize),
    SplitCue(bool),
    Sampler(usize, bool),
    SamplerVelocity(usize, u8),
    DeckPadVelocity(usize, usize, u8),
    SamplerLevel(u8),
    Monitor(usize, u8),
    Fader(usize, u8),
    Crossfader(u8),
    FxToggle(usize),
    FxSlot(usize, usize, u8, u8),
    FxKnob(usize, usize, u8),
    FxTimeStep(usize, i8),
    FxTap(usize, bool),
    Jog(usize, i8),
    PlatterTouch(usize, bool),
    Vinyl(usize),
    Censor(usize, bool),
    EqKnob(usize, usize, u8),
    Shift(bool),
    PitchRange(usize),
    PitchBend(usize, i8, bool),
    SeekHold(usize, i8, bool),
    PitchMsb(usize, u8),
    PitchLsb(usize, u8),
    PitchFader(usize, u16),
    Sync(usize, bool),
    Loop(usize, u8),
    HotCue(usize, usize, bool, bool),
    PadMode(usize, bool),
    Browse(i32),
    BrowserAction(u8),
    Load(usize),
}
pub fn decode(bytes: &[u8]) -> Option<Command> {
    if bytes.len() != 3 || bytes[1] > 127 || bytes[2] > 127 {
        return None;
    }
    let channel = bytes[0] & 15;
    match (bytes[0] & 0xf0, channel, bytes[1], bytes[2]) {
        (status @ (0x90 | 0x80), 10..=11, 127, value) => Some(Command::PadMode(
            (channel - 10) as usize,
            status == 0x90 && value != 0,
        )),
        (0xb0, 0..=1, 22..=26, value) => Some(Command::EqKnob(
            usize::from(channel),
            usize::from(bytes[1] - 22),
            value,
        )),
        (0xb0, 0..=1, 6, 1..=127) => Some(Command::Jog(
            channel as usize,
            if bytes[2] < 64 {
                bytes[2] as i8
            } else {
                (i16::from(bytes[2]) - 128) as i8
            },
        )),
        (0x90, 0..=1, 6, value) => Some(Command::PlatterTouch(channel as usize, value != 0)),
        (0x80, 0..=1, 6, _) => Some(Command::PlatterTouch(channel as usize, false)),
        (0x90, 0..=1, 7, 1..=127) => Some(Command::Vinyl(channel as usize)),
        (status @ (0x90 | 0x80), 0..=1, 16, value) => Some(Command::Censor(
            channel as usize,
            status == 0x90 && value != 0,
        )),
        (0x90, 8..=9, 0, 1..=127) => Some(Command::FxToggle((channel - 8) as usize)),
        (0x90, 8..=9, note @ 1..=2, 1..=127) => {
            Some(Command::FxSlot((channel - 8) as usize, note as usize, 0, 0))
        }
        (0x90, 8..=9, note @ 11..=13, 1..=127) => Some(Command::FxSlot(
            (channel - 8) as usize,
            (note - 11) as usize,
            1,
            0,
        )),
        (0xb0, 8..=9, knob @ 11..=13, value) => Some(Command::FxSlot(
            (channel - 8) as usize,
            (knob - 11) as usize,
            3,
            value,
        )),
        (status @ (0x90 | 0x80), 8..=9, 4, value) => Some(Command::FxTap(
            (channel - 8) as usize,
            status == 0x90 && value != 0,
        )),
        (0xb0, 8..=9, 0..=2, value) => Some(Command::FxKnob(
            (channel - 8) as usize,
            bytes[1] as usize,
            value,
        )),
        (0xb0, 8..=9, 3, 1..=127) => Some(Command::FxTimeStep(
            (channel - 8) as usize,
            if bytes[2] < 64 {
                bytes[2] as i8
            } else {
                (i16::from(bytes[2]) - 128) as i8
            },
        )),
        (0x90, 0..=1, 13, 1..=127) => Some(Command::Keylock(channel as usize)),
        (0x90, 0..=1, 0, 1..=127) => Some(Command::Toggle(channel as usize)),
        (0x90, 0..=1, 1, value) => Some(Command::Cue(channel as usize, value != 0)),
        (0x80, 0..=1, 1, _) => Some(Command::Cue(channel as usize, false)),
        (0x90, 0..=1, 5, 1..=127) => Some(Command::TrackStart(channel as usize)),
        (0x90, 0..=1, 4, 1..=127) => Some(Command::Stutter(channel as usize)),
        (0x90, 0..=1, 27, 1..=127) => Some(Command::HeadphoneCue(channel as usize)),
        (0xb0, 0..=1, 28, value) => Some(Command::Fader(channel as usize, value)),
        (0xb0, 15, 8, value) => Some(Command::Crossfader(value)),
        (0x90, 15, note @ 33..=36, velocity @ 1..=126) => {
            Some(Command::SamplerVelocity(usize::from(note - 33), velocity))
        }
        (0x90, 15, note @ 33..=36, 127) => Some(Command::Sampler(usize::from(note - 33), true)),
        (0x90, 15, note @ 40..=43, 1..=127) => {
            Some(Command::Sampler(usize::from(note - 40), false))
        }
        (0xb0, 15, 26, value) => Some(Command::SamplerLevel(value)),
        (0xb0, 15, 12..=13, value) => Some(Command::Monitor(usize::from(bytes[1] - 12), value)),
        // S2 modifier and pitch: SHIFT on channel16 (nibble15), range/bend on deck channels.
        (0x90, 15, 50, value) => Some(Command::Shift(value != 0)),
        (0x80, 15, 50, _) => Some(Command::Shift(false)),
        (status @ (0x90 | 0x80), 15, 28, value) => {
            Some(Command::SplitCue(status == 0x90 && value != 0))
        }
        (0x90, 0..=1, 14, 1..=127) => Some(Command::PitchRange(channel as usize)),
        (0x90, 0..=1, 11..=12, value) => Some(Command::PitchBend(
            channel as usize,
            if bytes[1] == 11 { 1 } else { -1 },
            value != 0,
        )),
        (0x80, 0..=1, 11..=12, _) => Some(Command::PitchBend(
            channel as usize,
            if bytes[1] == 11 { 1 } else { -1 },
            false,
        )),
        (status @ (0x90 | 0x80), 0..=1, note @ 32..=33, value) => Some(Command::SeekHold(
            channel as usize,
            if note == 32 { -1 } else { 1 },
            status == 0x90 && value != 0,
        )),
        (0xb0, 0..=1, 41, value) => Some(Command::PitchMsb(channel as usize, value)),
        (0xb0, 0..=1, 9, value) => Some(Command::PitchLsb(channel as usize, value)),
        (0xb0, 15, note @ 0..=1, value @ 1..=127) => {
            let step = if value < 64 {
                i32::from(value)
            } else {
                i32::from(value) - 128
            };
            Some(Command::Browse(step * if note == 1 { 10 } else { 1 }))
        }
        (0x90, 15, note @ (7 | 16 | 17 | 27 | 31), 1..=127) => Some(Command::BrowserAction(note)),
        (0x90, 15, note @ 2..=3, 1..=127) => Some(Command::Load(usize::from(note - 2))),
        (0x90, 0..=1, 2..=3, 1..=127) => Some(Command::Sync(channel as usize, bytes[1] == 2)),
        (0x90, 4..=5, note @ (50..=53 | 56..=57 | 63), 1..=127) => {
            Some(Command::Loop((channel - 4) as usize, note))
        }
        (0x90, 4..=5, note @ 20..=23, velocity @ 1..=126) => Some(Command::DeckPadVelocity(
            (channel - 4) as usize,
            usize::from(note - 20),
            velocity,
        )),
        (status @ (0x90 | 0x80), 4..=5, note @ (20..=23 | 28..=31), value) => {
            let delete = note >= 28;
            Some(Command::HotCue(
                (channel - 4) as usize,
                usize::from(note - if delete { 28 } else { 20 }),
                status == 0x90 && value != 0,
                delete,
            ))
        }
        _ => None,
    }
}
// Manufacturer MIDI table: coloured hot cues use value 1; ordinary LEDs use 127.
const LED_PATH: [[u8; 3]; 16] = [
    [0x94, 0x14, 1],
    [0x94, 0x15, 1],
    [0x94, 0x16, 1],
    [0x94, 0x17, 1],
    [0x9f, 0x21, 127],
    [0x9f, 0x22, 127],
    [0x9f, 0x23, 127],
    [0x9f, 0x24, 127],
    [0x95, 0x17, 1],
    [0x95, 0x16, 1],
    [0x95, 0x15, 1],
    [0x95, 0x14, 1],
    [0x91, 0, 127],
    [0x91, 1, 127],
    [0x90, 1, 127],
    [0x90, 0, 127],
];
const GREETING_STEPS: usize = LED_PATH.len() * 5;
const ALL_LEDS_OFF: [u8; 3] = [0xb0, 0x75, 0];
/// Five circuits in 5.2 seconds. Each step switches the previous LED off first.
struct Greeting {
    started: std::time::Instant,
    last: Option<usize>,
}
impl Greeting {
    fn messages(&mut self, now: std::time::Instant) -> Option<[[u8; 3]; 2]> {
        let step = (now.saturating_duration_since(self.started).as_millis() / 65)
            .min(GREETING_STEPS as u128) as usize;
        if self.last == Some(step) {
            return None;
        }
        let off = self
            .last
            .filter(|&last| last < GREETING_STEPS)
            .map_or(ALL_LEDS_OFF, |last| {
                let mut message = LED_PATH[last % LED_PATH.len()];
                message[2] = 0;
                message
            });
        self.last = Some(step);
        Some([
            off,
            if step < GREETING_STEPS {
                LED_PATH[step % LED_PATH.len()]
            } else {
                ALL_LEDS_OFF
            },
        ])
    }
}
const FEEDBACK_MESSAGES: usize = 36;
#[derive(Default)]
struct Feedback {
    last: Option<[[u8; 3]; FEEDBACK_MESSAGES]>,
}
impl Feedback {
    fn send(
        &mut self,
        messages: [[u8; 3]; FEEDBACK_MESSAGES],
        mut send: impl FnMut(&[u8; 3]) -> Result<(), String>,
    ) -> Result<(), String> {
        for (index, message) in messages.iter().enumerate() {
            if self
                .last
                .as_ref()
                .is_none_or(|last| last[index] != *message)
            {
                send(message)?;
            }
        }
        self.last = Some(messages);
        Ok(())
    }
}
fn meter_value(level: f32, clipped: bool, warning: bool) -> u8 {
    if clipped || warning || !level.is_finite() {
        return 127;
    }
    // Manufacturer table: seven segments, ranges 1..18, 19..36, ...109..127.
    let segments = (level.clamp(0., 1.) * 7.).ceil() as u8;
    if segments == 0 {
        0
    } else {
        1 + (segments - 1) * 18
    }
}
fn pad_color(tint: slint::Color) -> u8 {
    [(1, [0i32, 0, 255]), (2, [255, 0, 0]), (3, [128, 0, 128])]
        .into_iter()
        .min_by_key(|(_, rgb)| {
            [tint.red(), tint.green(), tint.blue()]
                .into_iter()
                .zip(rgb)
                .map(|(component, target)| (i32::from(component) - target).pow(2))
                .sum::<i32>()
        })
        .unwrap()
        .0
}
fn stem_leds(view: crate::StemDeckState) -> [u8; 4] {
    use crate::{StemLane, StemPhase};
    match view.phase {
        StemPhase::Ready => {
            [view.vocals, view.drums, view.bass, view.other].map(|lane| match lane {
                StemLane::On => 1,
                StemLane::Muted => 2,
                StemLane::Solo => 3,
                StemLane::Off => 0,
            })
        }
        // Progress uses a partial blue bar. A ready mix never has unlit
        // pads, so the two patterns stay distinct without a flashing timer.
        StemPhase::Checking | StemPhase::Preparing => {
            let count = 1 + (view.progress.clamp(0, 99) as usize * 3 / 100);
            std::array::from_fn(|i| u8::from(i < count))
        }
        _ => [0; 4],
    }
}
fn stem_modes(ui: &crate::AppWindow) -> [bool; 2] {
    use slint::ComponentHandle;
    let d = ui.global::<crate::StemDialog>();
    [d.get_mc_left(), d.get_mc_right()]
}
pub(crate) fn feedback_messages(ui: &crate::AppWindow) -> [[u8; 3]; FEEDBACK_MESSAGES] {
    use slint::Model;
    let decks = [
        (
            ui.get_left_playing(),
            ui.get_left_loaded(),
            ui.get_left_keylock(),
            ui.get_monitor_cue_a(),
            if ui.get_fx_chain_ready() {
                ui.get_fx_slot1_a()
            } else {
                ui.get_fx_active_a() && ui.get_fx_time_available_a()
            },
            ui.get_left_hot_cues(),
        ),
        (
            ui.get_right_playing(),
            ui.get_right_loaded(),
            ui.get_right_keylock(),
            ui.get_monitor_cue_b(),
            if ui.get_fx_chain_ready() {
                ui.get_fx_slot1_b()
            } else {
                ui.get_fx_active_b() && ui.get_fx_time_available_b()
            },
            ui.get_right_hot_cues(),
        ),
    ];
    use slint::ComponentHandle;
    let stems = ui.global::<crate::StemDialog>();
    let modes = stem_modes(ui);
    let mut messages = [[0; 3]; FEEDBACK_MESSAGES];
    for (deck, (playing, loaded, keylock, monitor, fx, cues)) in decks.into_iter().enumerate() {
        let channel = deck as u8;
        for (index, (status, note, active)) in [
            (0x90 | channel, 0, playing),
            (0x90 | channel, 1, loaded && !playing),
            (0x90 | channel, 13, keylock),
            (0x90 | channel, 27, monitor),
            (0x98 | channel, 0, fx),
        ]
        .into_iter()
        .enumerate()
        {
            messages[deck * 9 + index] = [status, note, if active { 127 } else { 0 }];
        }
        let colors = modes[deck].then(|| {
            stem_leds(if deck == 0 {
                stems.get_left_stems()
            } else {
                stems.get_right_stems()
            })
        });
        for slot in 0..4 {
            let color = if let Some(colors) = colors {
                colors[slot]
            } else if [ui.get_left_pad_sampler(), ui.get_right_pad_sampler()][deck] {
                ui.get_sampler_slots().row_data(slot).map_or(0, |sample| {
                    if !ui.get_sampler_ready() || sample.busy || !sample.loaded {
                        0
                    } else if sample.playing {
                        2
                    } else {
                        3
                    }
                })
            } else {
                cues.row_data(slot)
                    .filter(|cue| cue.occupied)
                    .map_or(0, |cue| pad_color(cue.tint))
            };
            messages[deck * 9 + 5 + slot] = [0x94 | channel, 0x14 + slot as u8, color];
        }
    }
    let meters = hardware_meters(ui);
    messages[18] = [0xbf, 0x44, meter_value(meters[0].0, false, meters[0].1)];
    messages[19] = [0xbf, 0x45, meter_value(meters[1].0, false, meters[1].1)];
    messages[20] = [0x90, 7, if ui.get_left_vinyl() { 127 } else { 0 }];
    messages[21] = [0x91, 7, if ui.get_right_vinyl() { 127 } else { 0 }];
    messages[22] = [0x90, 2, if ui.get_left_sync_active() { 127 } else { 0 }];
    messages[23] = [0x91, 2, if ui.get_right_sync_active() { 127 } else { 0 }];
    messages[24] = [0x94, 50, if ui.get_left_loop_active() { 127 } else { 0 }];
    messages[25] = [0x95, 50, if ui.get_right_loop_active() { 127 } else { 0 }];
    for (i, active) in [
        ui.get_fx_slot2_a(),
        ui.get_fx_slot3_a(),
        ui.get_fx_slot2_b(),
        ui.get_fx_slot3_b(),
    ]
    .into_iter()
    .enumerate()
    {
        messages[26 + i] = [
            0x98 + (i / 2) as u8,
            1 + (i % 2) as u8,
            if active { 127 } else { 0 },
        ];
    }
    for (deck, sampler) in [ui.get_left_pad_sampler(), ui.get_right_pad_sampler()]
        .into_iter()
        .enumerate()
    {
        messages[30 + deck] = [
            0x9a + deck as u8,
            127,
            if modes[deck] {
                2
            } else if sampler {
                3
            } else {
                1
            },
        ];
    }
    for slot in 0..4 {
        let ready = ui.get_sampler_ready()
            && ui
                .get_sampler_slots()
                .row_data(slot)
                .is_some_and(|s| s.loaded && !s.busy);
        messages[32 + slot] = [0x9f, 33 + slot as u8, if ready { 127 } else { 0 }];
    }
    messages
}
pub fn present() -> Result<bool, String> {
    let midi = midir::MidiInput::new("DrDJ discovery").map_err(|e| e.to_string())?;
    let names = midi
        .ports()
        .iter()
        .map(|port| midi.port_name(port).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(unique_port(&names)?.is_some())
}
// Keine Auswahl nach Listenreihenfolge: mehrere gleichnamige Controller sind mehrdeutig.
fn unique_port(names: &[String]) -> Result<Option<usize>, String> {
    let mut matching = names
        .iter()
        .enumerate()
        .filter(|(_, name)| name.trim().eq_ignore_ascii_case("MC4000"));
    let found = matching.next().map(|(index, _)| index);
    if matching.next().is_some() {
        return Err("Multiple MC4000 ports; connection is ambiguous".into());
    }
    Ok(found)
}
type TraceRecord = (u64, [u8; 3], usize);
// Auch bei unverändertem Portnamen alte Handles und Eingabequeues gezielt freigeben.
pub fn release_for_reconnect<T>(connection: &mut Option<T>, requested: bool) {
    if requested {
        *connection = None;
    }
}
struct InputTrace {
    receiver: Receiver<TraceRecord>,
    overflow: Arc<AtomicBool>,
}
/// Track only physical browser notes. Release packets are normally filtered by decode.
#[derive(Default)]
struct BrowserHolds(AtomicU8);
impl BrowserHolds {
    fn duplicate(&self, data: &[u8]) -> bool {
        let &[status, note, velocity] = data else {
            return false;
        };
        if !matches!(status, 0x8f | 0x9f) {
            return false;
        }
        let Some(i) = [7, 16, 17, 27, 31].iter().position(|v| *v == note) else {
            return false;
        };
        let bit = 1 << i;
        if status == 0x8f || velocity == 0 {
            self.0.fetch_and(!bit, Ordering::AcqRel);
            false
        } else {
            self.0.fetch_or(bit, Ordering::AcqRel) & bit != 0
        }
    }
}
/// Called only from the physical input drain, never from generic MIDI mappings.
pub fn route_visual(ui: &crate::AppWindow, cmd: &Command) -> bool {
    use slint::ComponentHandle;
    let v = ui.global::<crate::VisualManager>();
    if !v.get_controller() || !v.get_opened() {
        return false;
    }
    let action = match cmd {
        Command::Browse(delta) => {
            v.invoke_browse(*delta);
            return true;
        }
        Command::BrowserAction(31) => "preview",
        Command::BrowserAction(7) => "take",
        Command::BrowserAction(16) => "prev",
        Command::BrowserAction(17) => "next",
        Command::BrowserAction(27) => "auto",
        _ => return false,
    };
    v.invoke_act(action.into());
    true
}
#[test]
fn physical_visual_actions_are_opt_in_and_exclusive() {
    use slint::ComponentHandle;
    use std::{cell::RefCell, rc::Rc};
    i_slint_backend_testing::init_no_event_loop();
    let ui = crate::AppWindow::new().unwrap();
    let v = ui.global::<crate::VisualManager>();
    v.set_opened(true);
    let events = Rc::new(RefCell::new(Vec::new()));
    let out = events.clone();
    v.on_act(move |action| out.borrow_mut().push(action.to_string()));
    let out = events.clone();
    v.on_browse(move |d| out.borrow_mut().push(d.to_string()));
    assert!(!route_visual(&ui, &Command::Browse(10)));
    v.set_controller(true);
    assert!(route_visual(&ui, &Command::Browse(-10)));
    for note in [31, 7, 16, 17, 27] {
        assert!(route_visual(&ui, &Command::BrowserAction(note)))
    }
    assert!(!route_visual(&ui, &Command::Toggle(0)));
    v.set_opened(false);
    assert!(!route_visual(&ui, &Command::BrowserAction(7)));
    assert_eq!(
        *events.borrow(),
        ["-10", "preview", "take", "prev", "next", "auto"]
    );
}
#[test]
fn physical_visual_notes_are_edge_triggered() {
    let h = BrowserHolds::default();
    for n in [7, 16, 17, 27, 31] {
        assert!(!h.duplicate(&[0x9f, n, 1]));
        assert!(h.duplicate(&[0x9f, n, 127]));
        assert!(!h.duplicate(&[0x8f, n, 127]));
        assert!(!h.duplicate(&[0x9f, n, 127]));
        assert!(!h.duplicate(&[0x9f, n, 0]));
        assert_eq!(h.0.load(Ordering::Acquire), 0);
    }
}
pub struct Input {
    browser: Arc<BrowserHolds>,
    _connection: midir::MidiInputConnection<()>,
    output: Option<midir::MidiOutputConnection>,
    greeting: Greeting,
    feedback: Feedback,
    buttons: Receiver<(std::time::Instant, Command)>,
    accept_buttons_after: std::time::Instant,
    levels: Arc<[AtomicU8; 6]>,
    fx_levels: Arc<[AtomicU8; 6]>,
    eq_levels: Arc<[AtomicU8; 10]>,
    pitch_faders: Arc<[AtomicU16; 2]>,
    overflow: Arc<AtomicBool>,
    trace: Option<InputTrace>,
}
impl Input {
    pub fn browser_held(&self) -> bool {
        self.browser.0.load(Ordering::Acquire) != 0
    }
    pub fn connect(wake: crate::midi_wake::Wake) -> Result<Option<Self>, String> {
        let mut midi = midir::MidiInput::new("DrDJ MC4000").map_err(|e| e.to_string())?;
        midi.ignore(midir::Ignore::All);
        let ports = midi.ports();
        let names = ports
            .iter()
            .map(|port| midi.port_name(port).map_err(|e| e.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(index) = unique_port(&names)? else {
            return Ok(None);
        };
        let port = &ports[index];
        let (sender, buttons) = mpsc::sync_channel(128);
        let levels = Arc::new(std::array::from_fn(|_| AtomicU8::new(128)));
        let values = levels.clone();
        let fx_levels = Arc::new(std::array::from_fn(|_| AtomicU8::new(128)));
        let fx_values = Arc::clone(&fx_levels);
        let eq_levels = Arc::new(std::array::from_fn(|_| AtomicU8::new(128)));
        let eq_values = Arc::clone(&eq_levels);
        let pitch_partial_msb = Arc::new(std::array::from_fn(|_| AtomicU8::new(0)));
        let pitch_partial_msb_values = Arc::clone(&pitch_partial_msb);
        let pitch_partial_lsb = Arc::new(std::array::from_fn(|_| AtomicU8::new(0)));
        let pitch_partial_lsb_values = Arc::clone(&pitch_partial_lsb);
        let pitch_fresh = Arc::new(std::array::from_fn(|_| AtomicU8::new(0)));
        let pitch_fresh_values = Arc::clone(&pitch_fresh);
        let pitch_faders = Arc::new(std::array::from_fn(|_| AtomicU16::new(PITCH_FADER_NONE)));
        let pitch_fader_values = Arc::clone(&pitch_faders);
        let overflow = Arc::new(AtomicBool::new(false));
        let failed = overflow.clone();
        let trace_enabled = std::env::var_os("DRDJ_MIDI_TRACE").is_some_and(|v| v == "1");
        let (trace_sender, trace_receiver) = mpsc::sync_channel(128);
        let trace_overflow = Arc::new(AtomicBool::new(false));
        let trace_failed = trace_overflow.clone();
        let browser = Arc::new(BrowserHolds::default());
        let held = browser.clone();
        let connection = midi
            .connect(
                port,
                "DrDJ MC4000 input",
                move |timestamp, data, _| {
                    if trace_enabled {
                        let mut bytes = [0; 3];
                        let count = data.len().min(3);
                        bytes[..count].copy_from_slice(&data[..count]);
                        if trace_sender
                            .try_send((timestamp, bytes, data.len()))
                            .is_err()
                        {
                            trace_failed.store(true, Ordering::Release);
                        }
                    }
                    if held.duplicate(data) {
                        return;
                    }
                    if let Some(command) = decode(data) {
                        match command {
                            Command::EqKnob(deck, knob, value) => {
                                eq_values[deck * 5 + knob].store(value, Ordering::Release)
                            }
                            Command::FxKnob(deck, knob, value) => {
                                fx_values[deck * 3 + knob].store(value, Ordering::Release)
                            }
                            Command::Fader(deck, value) => {
                                values[deck].store(value, Ordering::Release)
                            }
                            Command::Crossfader(value) => values[2].store(value, Ordering::Release),
                            Command::SamplerLevel(value) => {
                                values[5].store(value, Ordering::Release)
                            }
                            Command::Monitor(index, value) => {
                                values[3 + index].store(value, Ordering::Release)
                            }
                            Command::PitchMsb(deck, value) => accumulate_pitch(
                                deck,
                                Half::Msb,
                                value,
                                &pitch_partial_msb_values,
                                &pitch_partial_lsb_values,
                                &pitch_fresh_values,
                                &pitch_fader_values,
                            ),
                            Command::PitchLsb(deck, value) => accumulate_pitch(
                                deck,
                                Half::Lsb,
                                value,
                                &pitch_partial_msb_values,
                                &pitch_partial_lsb_values,
                                &pitch_fresh_values,
                                &pitch_fader_values,
                            ),
                            command => {
                                if sender
                                    .try_send((std::time::Instant::now(), command))
                                    .is_err()
                                {
                                    failed.store(true, Ordering::Release);
                                }
                            }
                        }
                        wake.signal();
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        // Ein fehlender LED-Port darf den bereits geöffneten Eingang nicht verwerfen.
        let output = match open_output() {
            Ok(output) => output,
            Err(error) => {
                eprintln!("MC4000 LED output unavailable: {error}; retrying");
                None
            }
        };
        Ok(Some(Self {
            browser,
            output,
            feedback: Feedback::default(),
            greeting: Greeting {
                started: std::time::Instant::now(),
                last: None,
            },
            _connection: connection,
            buttons,
            accept_buttons_after: std::time::Instant::now(),
            levels,
            fx_levels,
            eq_levels,
            pitch_faders,
            overflow,
            trace: trace_enabled.then_some(InputTrace {
                receiver: trace_receiver,
                overflow: trace_overflow,
            }),
        }))
    }
    pub fn discard_buttons_before(&mut self, instant: std::time::Instant) {
        self.accept_buttons_after = self.accept_buttons_after.max(instant);
    }
    pub fn refresh_output(&mut self) -> Result<(), String> {
        let available = (|| {
            let midi = midir::MidiOutput::new("DrDJ LED discovery").map_err(|e| e.to_string())?;
            let names = midi
                .ports()
                .iter()
                .map(|port| midi.port_name(port).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(unique_port(&names)?.is_some())
        })();
        if reconcile_output(&mut self.output, available, open_output)? {
            self.feedback = Feedback::default();
            self.greeting = Greeting {
                started: std::time::Instant::now(),
                last: None,
            };
        }
        Ok(())
    }
    pub fn leds_connected(&self) -> bool {
        self.output.is_some()
    }
    pub fn sync_feedback(&mut self, ui: &crate::AppWindow) -> Result<(), String> {
        let Some(output) = &mut self.output else {
            return Ok(());
        };
        let now = std::time::Instant::now();
        let result = (|| {
            if self.greeting.last != Some(GREETING_STEPS) && stem_modes(ui).contains(&true) {
                self.greeting.last = Some(GREETING_STEPS);
                self.feedback = Feedback::default();
            }
            if self.greeting.last != Some(GREETING_STEPS) {
                if let Some(messages) = self.greeting.messages(now) {
                    for message in messages {
                        output.send(&message).map_err(|error| error.to_string())?;
                    }
                }
            }
            if self.greeting.last == Some(GREETING_STEPS) {
                self.feedback.send(feedback_messages(ui), |message| {
                    output.send(message).map_err(|error| error.to_string())
                })?;
            }
            Ok(())
        })();
        if result.is_err() {
            self.output = None;
            self.feedback = Feedback::default();
        }
        result
    }
    pub fn poll(&mut self, mut timed: impl FnMut(Command, std::time::Instant)) -> bool {
        let mut apply = |command| timed(command, std::time::Instant::now());
        if let Some(InputTrace { receiver, overflow }) = &self.trace {
            for _ in 0..128 {
                let Ok((timestamp, bytes, len)) = receiver.try_recv() else {
                    break;
                };
                eprintln!(
                    "MC4000 raw us={timestamp} len={len} prefix={bytes:02x?} decoded={:?}",
                    if len == 3 { decode(&bytes) } else { None }
                );
            }
            if overflow.swap(false, Ordering::AcqRel) {
                eprintln!("MC4000 diagnostic queue overflow: raw messages omitted");
            }
        }
        // Coalesced levels are applied before transport in this UI tick.
        for i in 0..6 {
            let value = self.levels[i].swap(128, Ordering::AcqRel);
            if value < 128 {
                apply(if i == 5 {
                    Command::SamplerLevel(value)
                } else if i >= 3 {
                    Command::Monitor(i - 3, value)
                } else if i == 2 {
                    Command::Crossfader(value)
                } else {
                    Command::Fader(i, value)
                });
            }
        }
        for index in 0..6 {
            let value = self.fx_levels[index].swap(128, Ordering::AcqRel);
            if value < 128 {
                apply(Command::FxKnob(index / 3, index % 3, value));
            }
        }
        poll_eq_knobs(&self.eq_levels, &mut apply);
        poll_pitch_faders(&self.pitch_faders, &mut apply);
        dispatch_buttons_timed(
            &self.buttons,
            &mut self.accept_buttons_after,
            &self.overflow,
            timed,
        )
    }
}
fn poll_eq_knobs(values: &[AtomicU8; 10], mut apply: impl FnMut(Command)) {
    for (index, value) in values.iter().enumerate() {
        let value = value.swap(128, Ordering::AcqRel);
        if value < 128 {
            apply(Command::EqKnob(index / 5, index % 5, value));
        }
    }
}
/// Sentinel for a pitch-fader slot with no complete 14-bit value yet.
const PITCH_FADER_NONE: u16 = u16::MAX;

/// Which 7-bit half of a 14-bit pitch-fader value a CC message carries.
#[derive(Clone, Copy)]
enum Half {
    Msb,
    Lsb,
}

// Freshness bits for a pitched deck: set when that half arrived, cleared when a
// complete pair is published. A pair is only published when both halves are fresh,
// so a poll landing between the halves of a new fader position never mixes them
// with a stale half of an earlier generation.
const HALF_MSB_FRESH: u8 = 0b01;
const HALF_LSB_FRESH: u8 = 0b10;

/// Accumulate one pitch-fader nibble in the MIDI callback and atomically publish a
/// complete 14-bit value only once both halves of the same fader generation are
/// fresh. A lone half is preserved (not dropped) until its pair arrives, so a poll
/// never sees a half tempo step or a value mixing different generations.
#[allow(clippy::too_many_arguments)]
fn accumulate_pitch(
    deck: usize,
    half: Half,
    value: u8,
    partial_msb: &[AtomicU8; 2],
    partial_lsb: &[AtomicU8; 2],
    fresh: &[AtomicU8; 2],
    published: &[AtomicU16; 2],
) {
    let stored = value + 1; // 1-based; 0 means none so literal 0..=127 all map >= 1.
    match half {
        Half::Msb => partial_msb[deck].store(stored, Ordering::Release),
        Half::Lsb => partial_lsb[deck].store(stored, Ordering::Release),
    }
    let fresh_bit = match half {
        Half::Msb => HALF_MSB_FRESH,
        Half::Lsb => HALF_LSB_FRESH,
    };
    let other_bit = match half {
        Half::Msb => HALF_LSB_FRESH,
        Half::Lsb => HALF_MSB_FRESH,
    };
    let mut state = fresh[deck].load(Ordering::Acquire);
    loop {
        if state & fresh_bit != 0 {
            // This half was already fresh (duplicate message); keep the stored value
            // but do not re-publish, so transient pairs never repeat.
            return;
        }
        let next = state | fresh_bit;
        match fresh[deck].compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                if next & other_bit != 0 {
                    // Both halves are fresh: publish the complete value and clear them.
                    let msb = partial_msb[deck].load(Ordering::Acquire);
                    let lsb = partial_lsb[deck].load(Ordering::Acquire);
                    published[deck].store(
                        (u16::from(msb - 1) << 7) | u16::from(lsb - 1),
                        Ordering::Release,
                    );
                    fresh[deck].store(0, Ordering::Release);
                }
                return;
            }
            Err(actual) => state = actual,
        }
    }
}

fn poll_pitch_faders(values: &[AtomicU16; 2], mut apply: impl FnMut(Command)) {
    for (deck, slot) in values.iter().enumerate() {
        let value = slot.swap(PITCH_FADER_NONE, Ordering::AcqRel);
        if value != PITCH_FADER_NONE {
            apply(Command::PitchFader(deck, value));
        }
    }
}

/// Map a 14-bit fader to pitch, with both central values at neutral tempo.
/// Each half covers its own bound, including asymmetric ranges such as Wide.
/// Physical direction and resolution still require a native MIDI recording.
pub fn pitch_fader_percent(value: u16, min: f32, max: f32) -> f32 {
    if value < 8191 {
        min * f32::from(8191 - value) / 8191.
    } else if value > 8192 {
        max * f32::from(value - 8192) / 8191.
    } else {
        0.
    }
}

fn centered_knob(value: u8, minimum: f32, maximum: f32) -> f32 {
    // Both central MIDI values are neutral; physical detents vary between 63 and 64.
    if value < 63 {
        minimum * f32::from(63 - value) / 63.
    } else if value > 64 {
        maximum * f32::from(value - 64) / 63.
    } else {
        0.
    }
}
fn reconcile_output<T>(
    output: &mut Option<T>,
    available: Result<bool, String>,
    open: impl FnOnce() -> Result<Option<T>, String>,
) -> Result<bool, String> {
    match available {
        Err(error) => {
            *output = None;
            Err(error)
        }
        Ok(false) => {
            *output = None;
            Ok(false)
        }
        Ok(true) if output.is_some() => Ok(false),
        Ok(true) => {
            *output = open()?;
            Ok(output.is_some())
        }
    }
}
fn open_output() -> Result<Option<midir::MidiOutputConnection>, String> {
    let midi = midir::MidiOutput::new("DrDJ MC4000 LEDs").map_err(|e| e.to_string())?;
    let ports = midi.ports();
    let names = ports
        .iter()
        .map(|port| midi.port_name(port).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(index) = unique_port(&names)? else {
        return Ok(None);
    };
    midi.connect(&ports[index], "DrDJ MC4000 LEDs")
        .map(Some)
        .map_err(|e| e.to_string())
}
#[cfg(test)]
fn dispatch_buttons(
    buttons: &Receiver<(std::time::Instant, Command)>,
    accept_after: &mut std::time::Instant,
    overflow: &AtomicBool,
    mut apply: impl FnMut(Command),
) -> bool {
    dispatch_buttons_timed(buttons, accept_after, overflow, |command, _| apply(command))
}
fn dispatch_buttons_timed(
    buttons: &Receiver<(std::time::Instant, Command)>,
    accept_after: &mut std::time::Instant,
    overflow: &AtomicBool,
    mut apply: impl FnMut(Command, std::time::Instant),
) -> bool {
    for _ in 0..128 {
        match buttons.try_recv() {
            Ok((received, command)) if received >= *accept_after => apply(command, received),
            Ok(_) => (),
            Err(_) => break,
        }
    }
    let lost = overflow.swap(false, Ordering::AcqRel);
    if lost {
        // The matching release may be lost: never replay a queued old touch after recovery.
        *accept_after = (*accept_after).max(std::time::Instant::now());
    }
    lost
}
impl Drop for Input {
    fn drop(&mut self) {
        if let Some(output) = &mut self.output {
            let _ = output.send(&ALL_LEDS_OFF);
        }
    }
}
// Device policy: both faders closed => deck pre-fader; otherwise master on
// both sides, except a selected, sounding cue deck with its own fader closed.
// Hardware uses current peak windows, never the GUI's persistent clip latch.
fn hardware_meters(ui: &crate::AppWindow) -> [(f32, bool); 2] {
    if !ui.get_controller_meter_live() {
        return [(0., false); 2];
    }
    let faders = [ui.get_channel_a(), ui.get_channel_b()];
    let sounding = [
        ui.get_left_playing() || ui.get_left_platter_touched(),
        ui.get_right_playing() || ui.get_right_platter_touched(),
    ];
    let cues = [ui.get_monitor_cue_a(), ui.get_monitor_cue_b()];
    let pre = [
        (
            ui.get_channel_a_peak_level(),
            ui.get_channel_a_peak_warning(),
        ),
        (
            ui.get_channel_b_peak_level(),
            ui.get_channel_b_peak_warning(),
        ),
    ];
    let master = (
        ui.get_controller_master_peak_level(),
        ui.get_controller_master_peak_warning(),
    );
    std::array::from_fn(|deck| {
        let use_pre = faders.iter().all(|value| *value == 0.)
            || (faders[deck] == 0. && cues[deck] && sounding[deck]);
        if use_pre {
            if sounding[deck] {
                pre[deck]
            } else {
                (0., false)
            }
        } else {
            master
        }
    })
}
pub fn apply(ui: &crate::AppWindow, command: Command) {
    use slint::ComponentHandle;
    let pad = match &command {
        Command::DeckPadVelocity(deck, slot, _) => Some((*deck, *slot, true, false)),
        Command::HotCue(deck, slot, held, delete) => Some((*deck, *slot, *held, *delete)),
        _ => None,
    };
    if let Some((deck, slot, held, delete)) = pad {
        ui.invoke_controller_cancel_load_gesture();
        let previous = ui.get_midi_pad_velocity();
        if let Command::DeckPadVelocity(_, _, v) = &command {
            ui.set_midi_pad_velocity(i32::from(*v));
        }
        let handled =
            ui.global::<crate::StemDialog>()
                .invoke_mc_pad(deck as i32, slot as i32, held, delete);
        ui.set_midi_pad_velocity(previous);
        if handled {
            return;
        }
    }
    apply_shared(ui, command)
}

/// Ordinary actions shared by the Denon and other mapped MIDI inputs.
/// Only the manufacturer's pad notes go through the Denon stem selector.
pub(crate) fn apply_mapped(ui: &crate::AppWindow, command: Command) {
    if let Command::PadMode(deck, held) = &command {
        // Mapped notes have their own edge detection and hold count. Never
        // change the physical Denon's debounce state on a generic release.
        if *held && !stem_modes(ui).get(*deck).copied().unwrap_or(false) {
            ui.invoke_controller_cancel_load_gesture();
            ui.invoke_pad_mode(*deck as i32, true, false);
        }
        return;
    }
    apply_shared(ui, command)
}
fn apply_shared(ui: &crate::AppWindow, command: Command) {
    if !matches!(&command, Command::Load(_)) {
        ui.invoke_controller_cancel_load_gesture();
    }
    if matches!(
        &command,
        Command::FxToggle(_)
            | Command::FxKnob(_, _, _)
            | Command::FxTimeStep(_, _)
            | Command::FxSlot(_, _, _, _)
    ) && !ui.get_quantize_preferences_ready()
    {
        return;
    }
    match command {
        Command::Sampler(slot, play) => {
            ui.invoke_sampler_action(slot as i32, if play { 0 } else { 1 }, true)
        }
        Command::SamplerVelocity(slot, velocity) => {
            ui.set_midi_pad_velocity(i32::from(velocity));
            ui.invoke_sampler_action(slot as i32, 0, true);
            ui.set_midi_pad_velocity(127);
        }
        Command::DeckPadVelocity(deck, slot, velocity) => {
            ui.set_midi_pad_velocity(i32::from(velocity));
            ui.invoke_controller_hot_cue(deck as i32, slot as i32, true, false);
            ui.set_midi_pad_velocity(127);
        }
        Command::SamplerLevel(value) => {
            ui.set_sampler_gain(f32::from(value) * 100. / 127.);
            ui.invoke_sampler_level();
        }
        Command::SplitCue(enabled) => {
            ui.set_monitor_split(enabled);
            ui.invoke_monitor_changed();
            ui.set_status(ui.get_monitor_status());
        }
        Command::EqKnob(deck, knob, value) => {
            if deck > 1 || knob > 4 || value > 127 {
                ui.set_status("Invalid MC4000 EQ control".into());
                return;
            }
            let parameter = match knob {
                0 => centered_knob(value, -12., 12.),
                4 => centered_knob(value, -1., 1.),
                _ => centered_knob(value, -24., 12.),
            };
            match (deck, knob) {
                (0, 0) => ui.set_eq_trim_a(parameter),
                (0, 1) => ui.set_eq_high_a(parameter),
                (0, 2) => ui.set_eq_mid_a(parameter),
                (0, 3) => ui.set_eq_low_a(parameter),
                (0, 4) => ui.set_eq_filter_a(parameter),
                (1, 0) => ui.set_eq_trim_b(parameter),
                (1, 1) => ui.set_eq_high_b(parameter),
                (1, 2) => ui.set_eq_mid_b(parameter),
                (1, 3) => ui.set_eq_low_b(parameter),
                (1, 4) => ui.set_eq_filter_b(parameter),
                _ => unreachable!(),
            }
            ui.invoke_eq_changed(deck as i32);
        }
        Command::Jog(deck, steps) => ui.invoke_controller_jog(deck as i32, i32::from(steps)),
        Command::PlatterTouch(deck, held) => ui.invoke_controller_platter_touch(deck as i32, held),
        Command::Vinyl(deck) => ui.invoke_controller_vinyl(deck as i32),
        Command::Censor(deck, held) => ui.invoke_controller_censor(deck as i32, held),
        Command::Monitor(index, value) => {
            match index {
                0 => ui.set_monitor_gain(f32::from(value) * 100. / 127.),
                1 => ui.set_monitor_mix(f32::from(value) * 100. / 127.),
                _ => return,
            }
            ui.invoke_monitor_changed();
        }
        Command::HeadphoneCue(0) => {
            ui.set_monitor_cue_a(!ui.get_monitor_cue_a());
            ui.invoke_monitor_cue_changed(0);
        }
        Command::HeadphoneCue(1) => {
            ui.set_monitor_cue_b(!ui.get_monitor_cue_b());
            ui.invoke_monitor_cue_changed(1);
        }
        Command::HeadphoneCue(_) => (),
        Command::FxToggle(deck) => {
            if ui.get_fx_chain_ready() {
                ui.invoke_fx_slot_action(deck as i32, 0, 0, 0.);
                return;
            }
            if deck == 0 {
                ui.set_fx_active_a(!ui.get_fx_active_a());
            } else {
                ui.set_fx_active_b(!ui.get_fx_active_b());
            }
            ui.invoke_fx_changed(deck as i32);
        }
        Command::FxKnob(deck, knob, value) => {
            if ui.get_fx_chain_ready() {
                let legacy = if deck == 0 {
                    ui.get_fx_legacy_a()
                } else {
                    ui.get_fx_legacy_b()
                };
                if !legacy {
                    ui.invoke_fx_slot_action(deck as i32, knob as i32, 2, f32::from(value) / 127.);
                    return;
                }
                ui.invoke_fx_slot_action(deck as i32, 0, 4, 0.);
            }
            let value = f32::from(value) / 127.;
            match (deck, knob) {
                (0, 0) => ui.set_fx_wet_a(value * 100.),
                (_, 0) => ui.set_fx_wet_b(value * 100.),
                (0, 1) => ui.set_fx_feedback_a(value * 85.),
                (_, 1) => ui.set_fx_feedback_b(value * 85.),
                (0, 2) => ui.set_fx_time_a(20. + value * 980.),
                (_, 2) => ui.set_fx_time_b(20. + value * 980.),
                _ => return,
            }
            if knob == 2 {
                ui.invoke_fx_manual_time(deck as i32);
            }
            ui.invoke_fx_changed(deck as i32);
        }
        Command::FxTimeStep(deck, step) => {
            if ui.get_quantize_preferences_ready() {
                ui.invoke_fx_beat_step(deck as i32, i32::from(step));
            }
        }
        Command::FxTap(deck, held) => ui.invoke_controller_fx_tap(deck as i32, held),
        Command::FxSlot(deck, slot, action, value) => ui.invoke_fx_slot_action(
            deck as i32,
            slot as i32,
            i32::from(action),
            f32::from(value) / 127.,
        ),
        Command::Keylock(0) => {
            ui.set_left_keylock(!ui.get_left_keylock());
            ui.invoke_keylock_left();
        }
        Command::Keylock(_) => {
            ui.set_right_keylock(!ui.get_right_keylock());
            ui.invoke_keylock_right();
        }
        Command::Toggle(0) => ui.invoke_toggle_left(),
        Command::Toggle(_) => ui.invoke_toggle_right(),
        Command::Cue(deck, held) => ui.invoke_temporary_cue(deck as i32, held, true),
        Command::TrackStart(0) => ui.invoke_reset_left(),
        Command::TrackStart(_) => ui.invoke_reset_right(),
        Command::Stutter(deck) => ui.invoke_stutter(deck as i32),
        Command::Fader(0, v) => {
            ui.set_channel_a(f32::from(v) / 127.0);
            ui.invoke_mixer_changed();
        }
        Command::Fader(_, v) => {
            ui.set_channel_b(f32::from(v) / 127.0);
            ui.invoke_mixer_changed();
        }
        Command::Crossfader(v) => {
            ui.set_crossfader(f32::from(v) / 127.0);
            ui.invoke_mixer_changed();
        }

        Command::Shift(held) => {
            let changed = ui.get_controller_shift() != held;
            ui.set_controller_shift(held);
            if changed {
                ui.invoke_controller_navigation_shift(held);
            }
        }
        Command::SeekHold(deck, direction, held) => {
            ui.invoke_controller_seek_hold(deck as i32, i32::from(direction), held)
        }
        Command::PitchRange(0) => ui.invoke_controller_pitch_range_left(),
        Command::PitchRange(_) => ui.invoke_controller_pitch_range_right(),
        Command::PitchBend(0, direction, held) => {
            ui.invoke_controller_bend_left(i32::from(direction), held)
        }
        Command::PitchBend(_, direction, held) => {
            ui.invoke_controller_bend_right(i32::from(direction), held)
        }
        Command::PitchFader(deck, value) => {
            ui.invoke_controller_pitch_fader(deck as i32, i32::from(value))
        }
        Command::PitchMsb(_, _) | Command::PitchLsb(_, _) => (),
        Command::Sync(deck, enabled) => ui.invoke_controller_sync(deck as i32, enabled),
        Command::Browse(delta) => ui.invoke_controller_browse(delta),
        Command::BrowserAction(action) => ui.invoke_controller_browser_action(i32::from(action)),
        Command::Load(deck) => ui.invoke_controller_browser_action(100 + deck as i32),
        Command::PadMode(deck, held) => ui.invoke_pad_mode(deck as i32, held, true),
        Command::HotCue(deck, slot, held, delete) => {
            ui.invoke_controller_hot_cue(deck as i32, slot as i32, held, delete)
        }
        Command::Loop(deck, note) => match (deck, note) {
            (0, 50) if ui.get_left_loop_active() => ui.invoke_loop_exit_left(),
            (1, 50) if ui.get_right_loop_active() => ui.invoke_loop_exit_right(),
            (0, 50) => ui.invoke_auto_loop_left(),
            (1, 50) => ui.invoke_auto_loop_right(),
            (0, 51) => ui.invoke_reloop_left(),
            (1, 51) => ui.invoke_reloop_right(),
            (0, 52) => ui.invoke_half_loop_left(),
            (1, 52) => ui.invoke_half_loop_right(),
            (0, 53) => ui.invoke_double_loop_left(),
            (1, 53) => ui.invoke_double_loop_right(),
            (_, 56) => ui.invoke_controller_loop_boundary(deck as i32, 1),
            (_, 57) => ui.invoke_controller_loop_boundary(deck as i32, 2),
            (_, 63) => ui.invoke_controller_four_bar_loop(deck as i32),
            _ => ui.set_status("Invalid MC4000 loop command".into()),
        },
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn split_cue_absolute_switch_and_hardware_meter_policy() {
        assert_eq!(decode(&[0x9f, 28, 127]), Some(Command::SplitCue(true)));
        assert_eq!(decode(&[0x9f, 28, 0]), Some(Command::SplitCue(false)));
        assert_eq!(decode(&[0x8f, 28, 64]), Some(Command::SplitCue(false)));
        assert_eq!(decode(&[0x90, 28, 127]), None);
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        ui.set_controller_meter_live(true);
        ui.set_channel_a(0.);
        ui.set_channel_b(0.);
        ui.set_left_playing(true);
        ui.set_right_playing(true);
        ui.set_channel_a_peak_level(0.5);
        ui.set_channel_b_peak_level(0.25);
        ui.set_controller_master_peak_level(0.1);
        assert_eq!(hardware_meters(&ui), [(0.5, false), (0.25, false)]);
        ui.set_channel_a(1.);
        assert_eq!(hardware_meters(&ui), [(0.1, false); 2]);
        ui.set_monitor_cue_b(true);
        assert_eq!(hardware_meters(&ui), [(0.1, false), (0.25, false)]);
        ui.set_right_playing(false);
        assert_eq!(hardware_meters(&ui), [(0.1, false); 2]);
        ui.set_right_platter_touched(true);
        assert_eq!(hardware_meters(&ui)[1], (0.25, false));
        ui.set_right_platter_touched(false);
        ui.set_channel_a(0.);
        ui.set_channel_a_clipped(true); // Old GUI clip latch must not latch hardware.
        assert_eq!(feedback_messages(&ui)[18], [0xbf, 0x44, 55]);
        ui.set_channel_a_peak_warning(true);
        assert_eq!(feedback_messages(&ui)[18], [0xbf, 0x44, 127]);
        ui.set_controller_meter_live(false);
        assert_eq!(feedback_messages(&ui)[18], [0xbf, 0x44, 0]);
        assert_eq!(feedback_messages(&ui)[19], [0xbf, 0x45, 0]);
    }
    #[test]
    fn advanced_navigation_search_decode_preserves_both_release_forms_and_channels() {
        for deck in 0..2 {
            for (note, direction) in [(32, -1), (33, 1)] {
                assert_eq!(
                    decode(&[0x90 | deck, note, 127]),
                    Some(Command::SeekHold(deck as usize, direction, true))
                );
                assert_eq!(
                    decode(&[0x90 | deck, note, 0]),
                    Some(Command::SeekHold(deck as usize, direction, false))
                );
                assert_eq!(
                    decode(&[0x80 | deck, note, 64]),
                    Some(Command::SeekHold(deck as usize, direction, false))
                );
            }
        }
        assert_eq!(decode(&[0x9f, 32, 127]), None);
        assert_eq!(decode(&[0xb0, 33, 127]), None);
    }
    use super::*;
    #[test]
    fn pad_decode_release_shift_and_palette() {
        for deck in 0..2 {
            for slot in 0..4 {
                assert_eq!(
                    decode(&[0x94 + deck, 20 + slot, 127]),
                    Some(Command::HotCue(deck as usize, slot as usize, true, false))
                );
                assert_eq!(
                    decode(&[0x84 + deck, 20 + slot, 127]),
                    Some(Command::HotCue(deck as usize, slot as usize, false, false))
                );
                assert_eq!(
                    decode(&[0x94 + deck, 28 + slot, 0]),
                    Some(Command::HotCue(deck as usize, slot as usize, false, true))
                );
            }
        }
        assert_eq!(pad_color(slint::Color::from_rgb_u8(255, 0, 0)), 2);
        assert_eq!(pad_color(slint::Color::from_rgb_u8(0, 0, 255)), 1);
        assert_eq!(pad_color(slint::Color::from_rgb_u8(128, 0, 128)), 3);
    }
    #[test]
    fn pitch_fader_percent_maps_endpoints_and_midpoint() {
        for (min, max) in [(-8., 8.), (-16., 16.), (-50., 50.), (-50., 100.)] {
            assert_eq!(pitch_fader_percent(0, min, max), min);
            assert_eq!(pitch_fader_percent(16383, min, max), max);
            assert_eq!(pitch_fader_percent(8191, min, max), 0.);
            assert_eq!(pitch_fader_percent(8192, min, max), 0.);
            assert!(pitch_fader_percent(4096, min, max) < 0.);
            assert!(pitch_fader_percent(12288, min, max) > 0.);
            for value in 1..=16383 {
                let previous = pitch_fader_percent(value - 1, min, max);
                let current = pitch_fader_percent(value, min, max);
                assert!(current >= previous);
                assert!(current - previous <= max.abs().max(min.abs()) / 8191. + 0.0001);
            }
        }
    }

    #[test]
    fn pitch_fader_pairs_order_lone_halves_and_abi_isolation() {
        let msb = std::array::from_fn(|_| AtomicU8::new(0));
        let lsb = std::array::from_fn(|_| AtomicU8::new(0));
        let published = std::array::from_fn(|_| AtomicU16::new(PITCH_FADER_NONE));
        let fresh = std::array::from_fn(|_| AtomicU8::new(0));
        let mut emitted = Vec::new();
        // A lone MSB is preserved, never published as a half tempo step.
        accumulate_pitch(0, Half::Msb, 41, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert!(emitted.is_empty());
        // The poll between halves must not drop the preserved MSB: the matching LSB
        // later completes a single coherent pair and yields the 14-bit value.
        accumulate_pitch(0, Half::Lsb, 9, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert_eq!(emitted, vec![Command::PitchFader(0, (41 << 7) | 9)]);
        emitted.clear();
        // No repeated emission without fresh MIDI after the pair is consumed.
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert!(emitted.is_empty());
        // Deck 1 pairs independently (A/B isolation) regardless of arrival order.
        accumulate_pitch(1, Half::Lsb, 1, &msb, &lsb, &fresh, &published);
        accumulate_pitch(1, Half::Msb, 1, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert_eq!(emitted, vec![Command::PitchFader(1, (1 << 7) | 1)]);
        emitted.clear();
        // A lone half published while the other deck's pair is unconsumed stays isolated.
        accumulate_pitch(0, Half::Msb, 100, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert!(emitted.is_empty());
        // Completing deck 0 emits only deck 0; deck 1 is not republished.
        accumulate_pitch(0, Half::Lsb, 3, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert_eq!(emitted, vec![Command::PitchFader(0, (100 << 7) | 3)]);
    }

    #[test]
    fn pitch_fader_poll_between_halves_never_mixes_generations() {
        let msb = std::array::from_fn(|_| AtomicU8::new(0));
        let lsb = std::array::from_fn(|_| AtomicU8::new(0));
        let published = std::array::from_fn(|_| AtomicU16::new(PITCH_FADER_NONE));
        let fresh = std::array::from_fn(|_| AtomicU8::new(0));
        let mut emitted = Vec::new();
        // Generation 1 completes and is consumed by the poll.
        accumulate_pitch(0, Half::Msb, 41, &msb, &lsb, &fresh, &published);
        accumulate_pitch(0, Half::Lsb, 9, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert_eq!(emitted, vec![Command::PitchFader(0, (41 << 7) | 9)]);
        emitted.clear();
        // Generation 2 sends only its MSB now; a poll in between must not surface
        // a partially-updated value (the stale LSB from gen 1 is preserved, not published).
        accumulate_pitch(0, Half::Msb, 80, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert!(emitted.is_empty());
        // Gen 2's LSB completes the pair; only the new coherent value is published.
        accumulate_pitch(0, Half::Lsb, 1, &msb, &lsb, &fresh, &published);
        poll_pitch_faders(&published, |c| emitted.push(c));
        assert_eq!(emitted, vec![Command::PitchFader(0, (80 << 7) | 1)]);
    }
    #[test]
    fn modifier_and_pitch_command_decode() {
        // SHIFT lives only on channel16 (nibble15): press (value>0), release by
        // NoteOn0 or NoteOff.
        assert_eq!(decode(&[0x9f, 50, 127]), Some(Command::Shift(true)));
        assert_eq!(decode(&[0x9f, 50, 0]), Some(Command::Shift(false)));
        assert_eq!(decode(&[0x8f, 50, 0]), Some(Command::Shift(false)));
        assert_ne!(decode(&[0x90, 50, 127]), Some(Command::Shift(true)));
        // Pitch range (Note14) and bend (Note11/12) on the two deck channels.
        assert_eq!(decode(&[0x90, 14, 1]), Some(Command::PitchRange(0)));
        assert_eq!(decode(&[0x91, 14, 127]), Some(Command::PitchRange(1)));
        assert_eq!(
            decode(&[0x90, 11, 127]),
            Some(Command::PitchBend(0, 1, true))
        );
        assert_eq!(
            decode(&[0x91, 12, 127]),
            Some(Command::PitchBend(1, -1, true))
        );
        assert_eq!(
            decode(&[0x80, 11, 0]),
            Some(Command::PitchBend(0, 1, false))
        );
        assert_eq!(
            decode(&[0x81, 12, 0]),
            Some(Command::PitchBend(1, -1, false))
        );
        assert_eq!(
            decode(&[0x80, 12, 0]),
            Some(Command::PitchBend(0, -1, false))
        );
        // 14-bit pitch: CC41 MSB and CC9 LSB on deck channels.
        assert_eq!(decode(&[0xb0, 41, 100]), Some(Command::PitchMsb(0, 100)));
        assert_eq!(decode(&[0xb1, 9, 50]), Some(Command::PitchLsb(1, 50)));
    }

    #[test]
    fn shift_state_applies_to_ui_property() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        assert!(!ui.get_controller_shift());
        apply(&ui, Command::Shift(true));
        assert!(ui.get_controller_shift());
        apply(&ui, Command::Shift(false));
        assert!(!ui.get_controller_shift());
        apply(&ui, Command::Shift(true));
        assert!(ui.get_controller_shift());
        // Lifecycle/overflow resets explicit state rather than leaving a stale hold.
        ui.set_controller_shift(false);
        assert!(!ui.get_controller_shift());
    }
    #[test]
    fn eq_knobs_decode_coalesce_and_map_neutral_and_endpoints() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        for deck in 0..=1 {
            for knob in 0..5 {
                assert_eq!(
                    decode(&[0xb0 | deck, 22 + knob, 64]),
                    Some(Command::EqKnob(deck as usize, knob as usize, 64))
                );
            }
        }
        assert_eq!(decode(&[0xb2, 22, 64]), None);
        assert_eq!(decode(&[0xbf, 26, 64]), Some(Command::SamplerLevel(64)));
        assert_eq!(decode(&[0x90, 22, 64]), None);
        let values = std::array::from_fn(|_| AtomicU8::new(128));
        values[0].store(0, Ordering::Release);
        values[0].store(127, Ordering::Release);
        values[9].store(0, Ordering::Release);
        let mut emitted = Vec::new();
        poll_eq_knobs(&values, |command| {
            if let Command::EqKnob(deck, knob, value) = command {
                apply(&ui, Command::EqKnob(deck, knob, value));
                emitted.push(Command::EqKnob(deck, knob, value));
            } else {
                panic!("Expected EQ command");
            }
        });
        assert_eq!(
            emitted,
            vec![Command::EqKnob(0, 0, 127), Command::EqKnob(1, 4, 0)]
        );
        poll_eq_knobs(&values, |_| panic!("No repeated control without new MIDI"));
        assert_eq!(ui.get_eq_trim_a(), 12.);
        assert_eq!(ui.get_eq_filter_b(), -1.);
        for value in [0, 63, 64, 127] {
            for deck in 0..2 {
                for knob in 0..5 {
                    apply(&ui, Command::EqKnob(deck, knob, value));
                }
            }
            let band = if value == 0 {
                -24.
            } else if value == 127 {
                12.
            } else {
                0.
            };
            let trim = if value == 0 {
                -12.
            } else if value == 127 {
                12.
            } else {
                0.
            };
            let filter = if value == 0 {
                -1.
            } else if value == 127 {
                1.
            } else {
                0.
            };
            assert_eq!(
                [
                    ui.get_eq_high_a(),
                    ui.get_eq_mid_a(),
                    ui.get_eq_low_a(),
                    ui.get_eq_high_b(),
                    ui.get_eq_mid_b(),
                    ui.get_eq_low_b()
                ],
                [band; 6]
            );
            assert_eq!([ui.get_eq_trim_a(), ui.get_eq_trim_b()], [trim; 2]);
            assert_eq!([ui.get_eq_filter_a(), ui.get_eq_filter_b()], [filter; 2]);
        }
    }
    #[test]
    fn explicit_reconnect_releases_old_handles_without_observed_absence() {
        let old = std::rc::Rc::new(());
        let weak = std::rc::Rc::downgrade(&old);
        let mut connection = Some(old);
        release_for_reconnect(&mut connection, false);
        assert!(weak.upgrade().is_some());
        release_for_reconnect(&mut connection, true);
        assert!(weak.upgrade().is_none());
        assert!(connection.is_none());
        assert!(
            reconcile_output(&mut connection, Ok(true), || Ok(Some(std::rc::Rc::new(())))).unwrap()
        );
        assert!(weak.upgrade().is_none());
    }
    #[test]
    fn hotplug_output_retries_failed_open_and_restarts_only_on_recovery() {
        let mut output = Some(1);
        assert!(!reconcile_output(&mut output, Ok(true), || panic!(
            "existing output must be retained"
        ))
        .unwrap());
        assert!(!reconcile_output(&mut output, Ok(false), || panic!(
            "missing output must not open"
        ))
        .unwrap());
        assert_eq!(output, None);
        assert!(reconcile_output(&mut output, Ok(true), || Err("busy".into())).is_err());
        assert_eq!(output, None);
        assert!(reconcile_output(&mut output, Ok(true), || Ok(Some(2))).unwrap());
        assert_eq!(output, Some(2));
        assert!(
            reconcile_output(&mut output, Err("ambiguous".into()), || panic!(
                "ambiguous output must not open"
            ))
            .is_err()
        );
        assert_eq!(output, None);
        assert!(reconcile_output(&mut output, Ok(true), || Ok(Some(3))).unwrap());
    }
    #[test]
    fn port_selection_rejects_duplicates_instead_of_selecting_by_order() {
        assert_eq!(unique_port(&["Other".into()]).unwrap(), None);
        assert_eq!(
            unique_port(&["Other".into(), " mc4000 ".into()]).unwrap(),
            Some(1)
        );
        assert!(unique_port(&["MC4000".into(), "mc4000".into()]).is_err());
    }
    #[test]
    fn commands_received_during_output_change_do_not_replay_after_commit() {
        let (tx, rx) = mpsc::sync_channel(128);
        let mut end = std::time::Instant::now();
        tx.send((
            end - std::time::Duration::from_millis(1),
            Command::Toggle(0),
        ))
        .unwrap();
        tx.send((end, Command::Toggle(1))).unwrap();
        let mut applied = Vec::new();
        dispatch_buttons(&rx, &mut end, &AtomicBool::new(false), |command| {
            applied.push(command)
        });
        assert_eq!(applied, vec![Command::Toggle(1)]);
    }
    #[test]
    fn overflow_invalidates_queued_touch_beyond_dispatch_limit() {
        let (tx, rx) = mpsc::sync_channel(256);
        let received = std::time::Instant::now();
        let mut cutoff = received;
        for _ in 0..128 {
            tx.send((received, Command::Jog(0, 1))).unwrap();
        }
        tx.send((received, Command::PlatterTouch(0, true))).unwrap();
        let overflow = AtomicBool::new(true);
        assert!(dispatch_buttons(&rx, &mut cutoff, &overflow, |_| {}));
        assert!(cutoff > received);
        let mut held = false; // main's forced-release state
        assert!(!dispatch_buttons(&rx, &mut cutoff, &overflow, |command| {
            if let Command::PlatterTouch(_, value) = command {
                held = value;
            }
        }));
        assert!(
            !held,
            "old touch must not rearm a deck after its release was lost"
        );
        tx.send((std::time::Instant::now(), Command::PlatterTouch(0, true)))
            .unwrap();
        dispatch_buttons(&rx, &mut cutoff, &overflow, |command| {
            if let Command::PlatterTouch(_, value) = command {
                held = value;
            }
        });
        assert!(held, "a fresh press remains usable after recovery");
    }
    #[test]
    fn headphone_cue_notes_are_deck_scoped_and_releases_do_not_toggle() {
        assert_eq!(decode(&[0xbf, 12, 0]), Some(Command::Monitor(0, 0)));
        assert_eq!(decode(&[0xbf, 13, 127]), Some(Command::Monitor(1, 127)));
        assert_eq!(decode(&[0xb0, 12, 127]), None);
        assert_eq!(decode(&[0x9f, 12, 127]), None);
        for deck in 0..=1 {
            assert_eq!(
                decode(&[0x90 | deck, 27, 127]),
                Some(Command::HeadphoneCue(usize::from(deck)))
            );
            assert_eq!(decode(&[0x90 | deck, 27, 0]), None);
            assert_eq!(decode(&[0x80 | deck, 27, 64]), None);
            assert_eq!(decode(&[0xb0 | deck, 27, 127]), None);
            assert_eq!(
                decode(&[0x90 | deck, 1, 127]),
                Some(Command::Cue(usize::from(deck), true))
            );
        }
        // Channel 16, note 27 is Load Prep, not either headphone selector.
        assert_eq!(decode(&[0x9f, 27, 127]), Some(Command::BrowserAction(27)));
        assert_eq!(decode(&[0x9f, 16, 127]), Some(Command::BrowserAction(16)));
        assert_eq!(decode(&[0x9f, 27, 0]), None);
        assert_eq!(decode(&[0x8f, 16, 64]), None);
        assert_eq!(decode(&[0x92, 27, 127]), None);
    }
    #[test]
    fn transport_press_release_sequences_dispatch_once_per_deck() {
        use std::{cell::Cell, rc::Rc};
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        let counts = Rc::new([Cell::new(0), Cell::new(0)]);
        let a = counts.clone();
        ui.on_toggle_left(move || a[0].set(a[0].get() + 1));
        let b = counts.clone();
        ui.on_toggle_right(move || b[1].set(b[1].get() + 1));
        for channel in 0..=1 {
            for message in [
                [0x90 | channel, 0, 127],
                [0x90 | channel, 0, 0],
                [0x80 | channel, 0, 64],
                [0x90 | channel, 0x32, 127], // unrelated note must not toggle transport
            ] {
                if let Some(command) = decode(&message) {
                    apply(&ui, command);
                }
            }
        }
        assert_eq!([counts[0].get(), counts[1].get()], [1, 1]);
    }
    #[test]
    fn platter_manufacturer_relative_mapping_and_release_messages() {
        for deck in 0..=1 {
            for (value, steps) in [(1, 1), (63, 63), (127, -1), (64, -64)] {
                assert_eq!(
                    decode(&[0xb0 | deck, 6, value]),
                    Some(Command::Jog(deck as usize, steps))
                );
            }
            assert_eq!(decode(&[0xb0 | deck, 6, 0]), None);
            assert_eq!(
                decode(&[0x90 | deck, 6, 127]),
                Some(Command::PlatterTouch(deck as usize, true))
            );
            for message in [
                [0x90 | deck, 6, 0],
                [0x80 | deck, 6, 0],
                [0x80 | deck, 6, 64],
            ] {
                assert_eq!(
                    decode(&message),
                    Some(Command::PlatterTouch(deck as usize, false))
                );
            }
            assert_eq!(
                decode(&[0x90 | deck, 7, 127]),
                Some(Command::Vinyl(deck as usize))
            );
            assert_eq!(decode(&[0x90 | deck, 7, 0]), None);
            assert_eq!(decode(&[0x80 | deck, 7, 0]), None);
        }
        for channel in 2..=15 {
            assert_eq!(decode(&[0xb0 | channel, 6, 1]), None);
            assert_eq!(decode(&[0x90 | channel, 6, 127]), None);
        }
    }
    #[test]
    fn fx_banks_decode_and_reach_separate_gui_parameters() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        ui.set_quantize_preferences_ready(true);
        assert_eq!(decode(&[0x98, 0, 127]), Some(Command::FxToggle(0)));
        assert_eq!(decode(&[0xb9, 3, 127]), Some(Command::FxTimeStep(1, -1)));
        assert_eq!(decode(&[0xb8, 3, 2]), Some(Command::FxTimeStep(0, 2)));
        assert_eq!(decode(&[0x98, 0, 0]), None);
        assert_eq!(decode(&[0x98, 11, 127]), Some(Command::FxSlot(0, 0, 1, 0)));
        apply(&ui, decode(&[0x98, 0, 127]).unwrap());
        assert!(ui.get_fx_active_a());
        assert!(!ui.get_fx_active_b());
        assert_eq!(feedback_messages(&ui)[4], [0x98, 0, 127]);
        ui.set_fx_time_available_a(false);
        assert_eq!(feedback_messages(&ui)[4], [0x98, 0, 0]);
        ui.set_fx_time_available_a(true);
        apply(&ui, decode(&[0xb9, 0, 127]).unwrap());
        assert_eq!(ui.get_fx_wet_b(), 100.);
        apply(&ui, decode(&[0xb8, 1, 127]).unwrap());
        assert_eq!(ui.get_fx_feedback_a(), 85.);
        apply(&ui, decode(&[0xb9, 2, 127]).unwrap());
        assert_eq!(ui.get_fx_time_b(), 1000.);
        let steps = std::rc::Rc::new(std::cell::Cell::new((0, 0)));
        let recorded = steps.clone();
        ui.on_fx_beat_step(move |deck, step| recorded.set((deck, step)));
        apply(&ui, decode(&[0xb9, 3, 127]).unwrap());
        assert_eq!(steps.get(), (1, -1));
        assert_eq!(ui.get_fx_time_b(), 1000.);
        for deck in 0..=1 {
            assert_eq!(
                decode(&[0x98 + deck, 4, 127]),
                Some(Command::FxTap(deck as usize, true))
            );
            assert_eq!(
                decode(&[0x98 + deck, 4, 0]),
                Some(Command::FxTap(deck as usize, false))
            );
            assert_eq!(
                decode(&[0x88 + deck, 4, 127]),
                Some(Command::FxTap(deck as usize, false))
            );
        }
        assert_eq!(decode(&[0x90, 4, 127]), Some(Command::Stutter(0)));
        assert_eq!(decode(&[0x98, 10, 127]), None);
        ui.set_quantize_preferences_ready(false);
        apply(&ui, Command::FxToggle(1));
        assert!(!ui.get_fx_active_b());
    }
    #[test]
    fn greeting_runs_five_circuits_then_releases_leds_to_feedback() {
        assert_eq!(LED_PATH[0], [0x94, 0x14, 1]);
        assert_eq!(LED_PATH[4], [0x9f, 0x21, 127]);
        assert_eq!(LED_PATH[8], [0x95, 0x17, 1]);
        let start = std::time::Instant::now();
        let mut greeting = Greeting {
            started: start,
            last: None,
        };
        let mut active = std::collections::HashSet::new();
        for step in 0..GREETING_STEPS {
            let time = start + std::time::Duration::from_millis(step as u64 * 65);
            let messages = greeting.messages(time).unwrap();
            for message in messages {
                if message[0] == 0xb0 {
                    active.clear();
                } else if message[2] == 0 {
                    active.remove(&(message[0], message[1]));
                } else {
                    active.insert((message[0], message[1]));
                }
            }
            assert_eq!(active.len(), 1);
            assert_eq!(messages[1], LED_PATH[step % LED_PATH.len()]);
            assert_eq!(greeting.messages(time), None);
        }
        let messages = greeting
            .messages(start + std::time::Duration::from_millis(5200))
            .unwrap();
        assert_eq!(messages[0][2], 0);
        assert_eq!(messages[1], ALL_LEDS_OFF);
        assert_eq!(
            greeting.messages(start + std::time::Duration::from_secs(10)),
            None
        );
        let mut late = Greeting {
            started: start,
            last: None,
        };
        assert_eq!(
            late.messages(start + std::time::Duration::from_secs(10)),
            Some([ALL_LEDS_OFF, ALL_LEDS_OFF])
        );
        for time in [11, 60, 3600, 86400] {
            assert_eq!(
                greeting.messages(start + std::time::Duration::from_secs(time)),
                None
            );
            assert_eq!(
                late.messages(start + std::time::Duration::from_secs(time)),
                None
            );
        }
    }
    #[test]
    fn meter_values_match_all_seven_manufacturer_ranges_and_gui_clip_hold() {
        assert_eq!(meter_value(0., false, false), 0);
        assert_eq!(meter_value(-1., false, false), 0);
        for segments in 1..=7 {
            let level = (segments as f32 - 0.5) / 7.;
            assert_eq!(meter_value(level, false, false), 1 + (segments - 1) * 18);
        }
        assert_eq!(meter_value(1., false, false), 109);
        assert_eq!(meter_value(2., false, false), 109);
        assert_eq!(meter_value(0., true, false), 127);
        assert_eq!(meter_value(0., false, true), 127);
        assert_eq!(meter_value(f32::NAN, false, false), 127);
        assert_eq!(meter_value(f32::INFINITY, false, false), 127);
    }
    #[test]
    fn pad_mode_manufacturer_channels_releases_and_authoritative_leds() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        let last = std::rc::Rc::new(std::cell::Cell::new((-1, false, false)));
        let capture = last.clone();
        ui.on_pad_mode(move |deck, held, hardware| capture.set((deck, held, hardware)));
        for deck in 0..2u8 {
            for (status, value, held) in [(0x9a, 127, true), (0x9a, 0, false), (0x8a, 127, false)] {
                let command = decode(&[status + deck, 127, value]).unwrap();
                assert_eq!(command, Command::PadMode(deck as usize, held));
                apply(&ui, command);
                assert_eq!(last.get(), (deck as i32, held, true));
            }
        }
        assert_eq!(decode(&[0x99, 127, 127]), None);
        assert_eq!(decode(&[0x9c, 127, 127]), None);
        assert_eq!(decode(&[0xba, 127, 127]), None);
        ui.set_left_pad_sampler(true);
        ui.set_sampler_ready(true);
        ui.set_sampler_slots(slint::ModelRc::new(slint::VecModel::from(vec![
            crate::SamplerRow {
                loaded: true,
                ..Default::default()
            },
            crate::SamplerRow {
                loaded: true,
                playing: true,
                ..Default::default()
            },
            crate::SamplerRow {
                loaded: true,
                busy: true,
                ..Default::default()
            },
            crate::SamplerRow::default(),
        ])));
        let messages = feedback_messages(&ui);
        assert_eq!(
            &messages[5..9],
            &[[0x94, 20, 3], [0x94, 21, 2], [0x94, 22, 0], [0x94, 23, 0]]
        );
        assert_eq!(
            &messages[14..18],
            &[[0x95, 20, 0], [0x95, 21, 0], [0x95, 22, 0], [0x95, 23, 0]]
        );
        assert_eq!(
            &messages[30..],
            &[
                [0x9a, 127, 3],
                [0x9b, 127, 1],
                [0x9f, 33, 127],
                [0x9f, 34, 127],
                [0x9f, 35, 0],
                [0x9f, 36, 0]
            ]
        );
        ui.set_sampler_ready(false);
        let messages = feedback_messages(&ui);
        assert!(messages[5..9].iter().all(|m| m[2] == 0));
        assert!(messages[32..].iter().all(|m| m[2] == 0));
    }

    #[test]
    fn feedback_uses_main_view_states_and_coalesces_unchanged_ticks() {
        use slint::ModelRc;
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        ui.set_controller_meter_live(true);
        ui.set_channel_a(0.);
        ui.set_channel_b(0.);
        ui.set_right_playing(true);
        ui.set_left_loaded(true);
        ui.set_left_playing(true);
        ui.set_right_loaded(true);
        ui.set_left_keylock(true);
        ui.set_monitor_cue_b(true);
        ui.set_fx_active_a(true);
        ui.set_channel_a_peak_level(0.5);
        ui.set_channel_b_peak_level(0.1);
        ui.set_left_hot_cues(ModelRc::new(slint::VecModel::from(vec![
            crate::HotCueRow {
                occupied: true,
                tint: slint::Color::from_rgb_u8(0, 0, 255),
                ..Default::default()
            },
            crate::HotCueRow::default(),
            crate::HotCueRow {
                occupied: true,
                tint: slint::Color::from_rgb_u8(255, 0, 0),
                ..Default::default()
            },
            crate::HotCueRow::default(),
        ])));
        let messages = feedback_messages(&ui);
        assert_eq!(
            &messages[..5],
            &[
                [0x90, 0, 127],
                [0x90, 1, 0],
                [0x90, 13, 127],
                [0x90, 27, 0],
                [0x98, 0, 127],
            ]
        );
        assert_eq!(
            &messages[5..9],
            &[
                [0x94, 0x14, 1],
                [0x94, 0x15, 0],
                [0x94, 0x16, 2],
                [0x94, 0x17, 0],
            ]
        );
        assert_eq!(
            &messages[9..14],
            &[
                [0x91, 0, 127],
                [0x91, 1, 0],
                [0x91, 13, 0],
                [0x91, 27, 127],
                [0x99, 0, 0],
            ]
        );
        assert_eq!(messages[18], [0xbf, 0x44, 55]);
        assert_eq!(messages[19], [0xbf, 0x45, 1]);
        assert_eq!(messages[20], [0x90, 7, 127]);
        assert_eq!(messages[21], [0x91, 7, 127]);
        let mut feedback = Feedback::default();
        let mut sent = Vec::new();
        feedback
            .send(messages, |message| {
                sent.push(*message);
                Ok(())
            })
            .unwrap();
        assert_eq!(sent.len(), FEEDBACK_MESSAGES);
        feedback
            .send(messages, |_| panic!("unchanged tick must not send"))
            .unwrap();

        ui.set_left_playing(false);
        ui.set_channel_a_peak_level(0.);
        ui.set_channel_b_clipped(true);
        ui.set_channel_b_peak_warning(true);
        let mut changed = Vec::new();
        feedback
            .send(feedback_messages(&ui), |message| {
                changed.push(*message);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            changed,
            vec![
                [0x90, 0, 0],
                [0x90, 1, 127],
                [0xbf, 0x44, 0],
                [0xbf, 0x45, 127],
            ]
        );
        ui.set_channel_b_clipped(false);
        ui.set_channel_b_peak_warning(false);
        let mut cleared = Vec::new();
        feedback
            .send(feedback_messages(&ui), |message| {
                cleared.push(*message);
                Ok(())
            })
            .unwrap();
        assert_eq!(cleared, vec![[0xbf, 0x45, 1]]);
    }
    #[test]
    fn feedback_failure_does_not_acknowledge_frame_and_reconnect_replays_state() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        let messages = feedback_messages(&ui);
        let mut feedback = Feedback::default();
        let mut count = 0;
        assert!(feedback
            .send(messages, |_| {
                count += 1;
                if count == 3 {
                    Err("disconnected".into())
                } else {
                    Ok(())
                }
            })
            .is_err());
        assert!(feedback.last.is_none());
        let mut count = 0;
        feedback
            .send(messages, |_| {
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, FEEDBACK_MESSAGES);
        feedback = Feedback::default();
        let start = std::time::Instant::now();
        let mut greeting = Greeting {
            started: start,
            last: None,
        };
        assert_eq!(greeting.messages(start).unwrap()[1], LED_PATH[0]);
        assert_ne!(greeting.last, Some(GREETING_STEPS));
        assert_eq!(
            greeting
                .messages(start + std::time::Duration::from_millis(5200))
                .unwrap()[1],
            ALL_LEDS_OFF
        );
        ui.set_right_playing(true);
        let messages = feedback_messages(&ui);
        let mut sent = Vec::new();
        feedback
            .send(messages, |message| {
                sent.push(*message);
                Ok(())
            })
            .unwrap();
        assert_eq!(sent.len(), FEEDBACK_MESSAGES);
        assert!(sent.contains(&[0x91, 0, 127]));
    }
    #[test]
    fn engine_tick_feedback_matches_main_view_after_gui_and_midi_transport() {
        use std::rc::Rc;
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        let (mixer, mut output) = rodio::mixer::mixer(1, 48_000);
        let clock = Rc::new(std::cell::Cell::new(std::time::Instant::now()));
        let read = Rc::clone(&clock);
        let engine = Rc::new(crate::playback::DualDeckEngine::from_mixer_with_clock(
            mixer,
            1,
            48_000,
            Box::new(move || read.get()),
        ));
        let track = crate::test_support::wav_file(8192, 48_000);
        engine.load_a(track.path()).unwrap();
        let controller = crate::controller::AudioController::wire(
            &ui,
            engine.clone(),
            Arc::new(|| None),
            Arc::new(|| None),
        );
        ui.invoke_toggle_left();
        output.by_ref().take(4096).for_each(drop);
        clock.set(clock.get() + std::time::Duration::from_millis(50));
        controller.tick();
        let messages = feedback_messages(&ui);
        assert_eq!(
            messages[0],
            [0x90, 0, if ui.get_left_playing() { 127 } else { 0 }]
        );
        assert_eq!(
            messages[18][2],
            meter_value(
                ui.get_output_peak_level(),
                false,
                ui.get_output_peak_warning(),
            )
        );
        assert!(ui.get_controller_meter_live());
        assert!(ui.get_channel_a_peak_level() > 0.);
        apply(&ui, Command::Toggle(0));
        controller.tick();
        assert!(!ui.get_left_playing());
        assert_eq!(feedback_messages(&ui)[0], [0x90, 0, 0]);
        clock.set(clock.get() + std::time::Duration::from_millis(101));
        controller.tick();
        assert_eq!(feedback_messages(&ui)[18], [0xbf, 0x44, 0]);
        controller.close_library().unwrap();
    }
    #[test]
    fn mapped_commands_reach_existing_gui_actions_and_mixer_values() {
        use std::{cell::Cell, rc::Rc};
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        let toggles = Rc::new(Cell::new(0));
        let count = toggles.clone();
        ui.on_toggle_left(move || count.set(count.get() + 1));
        let cues = Rc::new(Cell::new(0));
        let count = cues.clone();
        ui.on_temporary_cue(move |deck, held, hardware| {
            assert_eq!(deck, 1);
            assert!(held && hardware);
            count.set(count.get() + 1);
        });
        apply(&ui, decode(&[0x90, 0, 127]).unwrap());
        apply(&ui, decode(&[0x91, 1, 127]).unwrap());
        assert_eq!(toggles.get(), 1);
        assert_eq!(cues.get(), 1);
        apply(&ui, Command::Fader(0, 0));
        apply(&ui, Command::Fader(1, 127));
        apply(&ui, Command::Crossfader(127));
        assert_eq!(ui.get_channel_a(), 0.0);
        assert_eq!(ui.get_channel_b(), 1.0);
        assert_eq!(ui.get_crossfader(), 1.0);
    }
    #[test]
    #[ignore = "requires attached MC4000"]
    fn attached_mc4000_input_opens_and_closes() {
        let input = Input::connect(Default::default()).unwrap();
        assert!(input.is_some(), "MC4000 input missing");
        drop(input);
    }
    #[test]
    fn censor_decode_accepts_both_release_forms_on_deck_channels_only() {
        for deck in 0..=1u8 {
            assert_eq!(
                decode(&[0x90 + deck, 16, 127]),
                Some(Command::Censor(deck as usize, true))
            );
            assert_eq!(
                decode(&[0x90 + deck, 16, 0]),
                Some(Command::Censor(deck as usize, false))
            );
            assert_eq!(
                decode(&[0x80 + deck, 16, 127]),
                Some(Command::Censor(deck as usize, false))
            );
        }
        assert_eq!(decode(&[0x92, 16, 127]), None);
        assert_eq!(decode(&[0x9f, 16, 127]), Some(Command::BrowserAction(16)));
    }
    #[test]
    fn sampler_manufacturer_pads_stop_level_and_release_isolation() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = crate::AppWindow::new().unwrap();
        let last = std::rc::Rc::new(std::cell::Cell::new((-1, -1, false)));
        let capture = last.clone();
        ui.on_sampler_action(move |slot, action, hardware| capture.set((slot, action, hardware)));
        for slot in 0..4u8 {
            assert_eq!(
                decode(&[0x9f, 33 + slot, 127]),
                Some(Command::Sampler(slot as usize, true))
            );
            assert_eq!(
                decode(&[0x9f, 40 + slot, 127]),
                Some(Command::Sampler(slot as usize, false))
            );
            for note in [33 + slot, 40 + slot] {
                assert_eq!(decode(&[0x9f, note, 0]), None);
                assert_eq!(decode(&[0x8f, note, 127]), None);
            }
            apply(&ui, decode(&[0x9f, 33 + slot, 127]).unwrap());
            assert_eq!(last.get(), (i32::from(slot), 0, true));
            apply(&ui, decode(&[0x9f, 40 + slot, 127]).unwrap());
            assert_eq!(last.get(), (i32::from(slot), 1, true));
        }
        assert_eq!(decode(&[0x92, 33, 127]), None);
        assert_ne!(decode(&[0x90, 33, 127]), Some(Command::Sampler(0, true)));
        for value in [0, 64, 127] {
            apply(&ui, decode(&[0xbf, 26, value]).unwrap());
            assert!((ui.get_sampler_gain() - f32::from(value) * 100. / 127.).abs() < 1e-5);
        }
    }
    #[test]
    fn manufacturer_messages_ignore_release_shift_and_other_channels() {
        assert_eq!(decode(&[0x90, 0, 127]), Some(Command::Toggle(0)));
        assert_eq!(decode(&[0x91, 0, 127]), Some(Command::Toggle(1)));
        assert_eq!(decode(&[0x91, 1, 127]), Some(Command::Cue(1, true)));
        assert_eq!(decode(&[0x91, 4, 127]), Some(Command::Stutter(1)));
        assert_eq!(decode(&[0x91, 5, 127]), Some(Command::TrackStart(1)));
        assert_eq!(decode(&[0x81, 1, 127]), Some(Command::Cue(1, false)));
        assert_eq!(decode(&[0xb1, 28, 63]), Some(Command::Fader(1, 63)));
        assert_eq!(decode(&[0xbf, 8, 127]), Some(Command::Crossfader(127)));
        for data in [
            &[0x91, 0, 0][..],
            &[0x81, 0, 127],
            &[0x92, 0, 127],
            &[0xb2, 6, 1],
            &[0x91, 0],
            &[0xbf, 8, 128],
        ] {
            assert_eq!(decode(data), None);
        }
    }
}
