//! Exercise the real MIDI Learn, dispatch and feedback paths with in-memory
//! port feeds. No MIDI device, ML runtime or audio output is required.
use super::*;
use crate::{StemDialog, StemLane, StemPhase};
use profile::{Target, STEM_TARGETS};
use std::sync::Mutex;

fn feed() -> Arc<ports::Feed> {
    Arc::new(ports::Feed {
        queue: crossbeam::queue::ArrayQueue::new(32),
        dropped: Default::default(),
    })
}

fn send(feed: &ports::Feed, bytes: [u8; 3], time: Instant) {
    let (key, value, max) = Key::decode(&bytes).unwrap();
    assert!(feed
        .queue
        .push(ports::Packet {
            key,
            value,
            max,
            time
        })
        .is_ok());
}

fn binding(i: usize, deck: u8) -> Binding {
    Binding {
        key: Key {
            status: 0x9a + deck,
            number: 70 + i as u8,
        },
        deck,
        target: STEM_TARGETS[i],
        mode: Mode::Toggle,
        curve: Curve::Linear,
    }
}

#[test]
fn stem_controls_on_four_and_eight_pad_profiles() {
    use profile::CUE_PADS;
    assert_eq!(
        TARGETS[TARGETS.len() - STEM_TARGETS.len()..]
            .iter()
            .map(|(target, _)| *target)
            .collect::<Vec<_>>(),
        STEM_TARGETS
    );
    assert!(profile::reserved("Denon DN-MC4000"));
    let mut settings = profile::Settings::default();
    for (name, pads) in [("Numark Party Mix", 4), ("Pioneer DDJ-400", 8)] {
        let defaults = profile::bindings(name, None);
        assert_eq!(
            defaults
                .iter()
                .filter(|b| b.deck == 0 && CUE_PADS.contains(&b.target))
                .count(),
            pads
        );
        let device = settings.devices.entry(name.into()).or_default();
        for deck in [0, 1] {
            for (i, &cue) in CUE_PADS[..pads].iter().enumerate() {
                // Explicitly reassign only the selected performance row.
                let key = defaults
                    .iter()
                    .find(|b| b.target == cue && b.deck == deck)
                    .unwrap()
                    .key;
                device.custom.push(Binding {
                    key,
                    mode: Mode::Momentary,
                    ..binding(if i < 4 { i } else { i + 1 }, deck)
                });
            }
        }
        let mapped = profile::bindings(name, Some(device));
        assert_eq!(mapped.len(), defaults.len());
        for old in defaults {
            let mut rows = mapped.iter().filter(|b| b.key == old.key);
            let current = rows.next().unwrap();
            assert!(rows.next().is_none());
            if CUE_PADS.contains(&old.target) {
                assert!(current.target.stem_command().is_some());
                assert_eq!(current.mode, Mode::Toggle);
            } else {
                assert_eq!(current, &old);
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("midi.json");
    settings.write(&path, &Default::default()).unwrap();
    assert!(profile::Settings::read(&path).unwrap() == settings);
    let mut bad = settings.clone();
    let dev = bad.devices.values_mut().next().unwrap();
    dev.custom.push(dev.custom[0]);
    assert!(bad.write(&path, &settings).is_err());
    let mut bad = settings.clone();
    bad.devices.values_mut().next().unwrap().custom[0].key = Key {
        status: 0xe0,
        number: 0,
    };
    assert!(bad.write(&path, &settings).is_err());
}

#[test]
fn stem_midi_learn_reconnect_and_leds() {
    const CHILD: &str = "DRDJ_H205_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "controller::midi_mapping::stem_tests::stem_midi_learn_reconnect_and_leds",
            ])
            .env(CHILD, "1")
            .env("DRDJ_STEM_CACHE", dir.path())
            .env_remove("DRDJ_STEM_MODELS")
            .env_remove("DRDJ_ORT_LIBRARY")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let (mixer, _output) = rodio::mixer::mixer(2, 48000);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48000));
    let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    let d = ui.global::<StemDialog>();
    let p = ui.global::<MidiMapping>();
    let name = "Numark Party Mix";
    let input = feed();
    let mut catalog = ports::Catalog {
        writable: true,
        rev: 1,
        ..Default::default()
    };
    catalog.ports.push(ports::Port {
        name: name.into(),
        feed: Some(input.clone()),
        output: true,
    });
    let device = catalog.settings.devices.entry(name.into()).or_default();
    for deck in [0, 1] {
        for i in 0..STEM_TARGETS.len() {
            if (deck, i) != (0, 0) {
                device.custom.push(binding(i, deck));
            }
        }
    }
    let cc = Binding {
        key: Key {
            status: 0xb8,
            number: 91,
        },
        ..binding(2, 1)
    };
    device.custom.push(cc);
    let shared = Arc::new(Mutex::new(catalog));
    let (service, rx) = ports::Service::fixture(shared.clone());
    c.midi_mapping.borrow_mut().service = Some(service);
    let drain = || c.dispatch_midi_mapping(&Default::default());
    drain();
    p.invoke_open_editor();
    let learn = || {
        p.set_target(
            TARGETS
                .iter()
                .position(|(t, _)| *t == Target::StemVocals)
                .unwrap() as i32,
        );
        p.set_deck(0);
        p.set_mode(3);
        p.invoke_learn();
        assert!(p.get_learning());
    };
    learn();
    send(&input, [0x94, 20, 127], Instant::now());
    drain();
    assert!(!p.get_learning());
    assert!(p.get_status().starts_with("Already assigned"));
    assert!(rx.try_recv().is_err());
    send(&input, [0x94, 20, 127], Instant::now());
    drain();
    assert!(c.midi_mapping.borrow().holds.is_empty());
    send(&input, [0x84, 20, 127], Instant::now());
    drain();
    learn();
    let before = ui.get_channel_a();
    send(&input, [0xb0, 0x1c, 127], Instant::now());
    drain();
    send(&input, [0xb0, 0x1c, 0], Instant::now());
    drain();
    assert_eq!(
        ui.get_channel_a(),
        before,
        "rejected Learn must not close a channel"
    );
    learn();
    send(&input, [0xb0, 0x1c, 127], Instant::now());
    send(&input, [0xb0, 0x1c, 0], Instant::now());
    drain();
    assert!(c.midi_mapping.borrow().inputs[name]
        .release_guard
        .is_empty());
    learn();
    send(&input, [0xe0, 0, 64], Instant::now());
    send(&input, [0xb0, 0, 0], Instant::now());
    send(&input, [0x8a, 70, 100], Instant::now());
    drain();
    assert!(p.get_learning());
    send(&input, [0x9a, 70, 1], Instant::now());
    drain();
    let ports::Command::Save(serial, saved) = rx.try_recv().unwrap() else {
        panic!("expected Learn save")
    };
    assert_eq!(saved.devices[name].custom.last(), Some(&binding(0, 0)));
    {
        let mut view = shared.lock().unwrap();
        view.settings = saved;
        view.request = serial;
        view.rev += 1;
    }
    drain();
    p.invoke_dismiss();
    let lights = || feedback::Lights::capture(&ui, &c.midi_mapping.borrow().holds);
    assert_eq!(lights().active(&binding(0, 0)), Some(false));
    let file = crate::test_support::wav_file(8100, 4800);
    let path = file.path().canonicalize().unwrap();
    let cache = drdjpro_ui_spike::prepared_stems::cache_directory().unwrap();
    crate::portable_set::fixture_frames(&cache, &path, 4410);
    engine.load_a(&path).unwrap();
    engine.load_b(&path).unwrap();
    let wait = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            c.poll_stems();
            if d.get_left_stems().phase == StemPhase::Ready
                && d.get_right_stems().phase == StemPhase::Ready
            {
                break;
            }
            assert!(Instant::now() < deadline, "preload timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // Queued before the UI learned that the renderer is ready.
    send(&input, [0x8a, 70, 100], Instant::now());
    send(&input, [0x9a, 70, 127], Instant::now());
    wait();
    drain();
    assert!(!d.get_left_stems().edited);
    let press = |feed: &ports::Feed, b: Binding| {
        let k = b.key;
        for value in [0, 1, 100, 127] {
            send(feed, [k.status, k.number, value], Instant::now());
        }
        drain();
    };
    for deck in [0, 1] {
        for i in 0..4 {
            let b = binding(i, deck);
            assert_eq!(lights().active(&b), Some(true));
            press(&input, b);
            assert_eq!(lights().active(&b), Some(false));
            assert_eq!(lights().active(&binding(i, 1 - deck)), Some(true));
            press(&input, b);
            assert_eq!(lights().active(&b), Some(true));
        }
    }
    for i in 5..=8 {
        press(&input, binding(i, 1));
        let snapshot = lights();
        for pad in 0..4 {
            assert_eq!(snapshot.active(&binding(pad + 5, 1)), Some(pad == i - 5));
            assert_eq!(snapshot.active(&binding(pad, 1)), Some(pad == i - 5));
        }
        assert_eq!(snapshot.active(&binding(4, 1)), Some(false));
        press(&input, binding(i, 1));
    }
    for value in [63, 64, 127] {
        send(&input, [0xb8, 91, value], Instant::now());
    }
    drain();
    assert_eq!(d.get_right_stems().bass, StemLane::Muted);
    assert_eq!(lights().active(&cc), None);
    press(&input, binding(4, 1));
    assert_eq!(lights().active(&binding(4, 1)), Some(true));
    press(&input, binding(0, 0));
    assert_eq!(d.get_left_stems().vocals, StemLane::Muted);
    let next = feed();
    {
        let mut view = shared.lock().unwrap();
        view.ports[0].feed = Some(next.clone());
        view.rev += 1;
    }
    drain();
    send(&input, [0x9a, 70, 0], Instant::now());
    send(&next, [0x9a, 70, 100], Instant::now());
    drain();
    assert_eq!(d.get_left_stems().vocals, StemLane::Muted);
    press(&next, binding(0, 0));
    assert!(!d.get_left_stems().edited);
    send(&next, [0x8a, 70, 127], Instant::now());
    drain();
    next.dropped.fetch_add(1, Ordering::Relaxed);
    drain();
    send(&next, [0x9a, 70, 110], Instant::now());
    drain();
    assert!(!d.get_left_stems().edited);
    press(&next, binding(0, 0));
    assert!(d.get_left_stems().edited);
    c.poll_midi_mapping();
    let ports::Command::Led(frame) = rx.try_recv().unwrap() else {
        panic!("expected LED frame")
    };
    assert_eq!(frame.active(&binding(0, 0)), Some(false));
    c.poll_midi_mapping();
    assert!(rx.try_recv().is_err(), "no duplicate LED frame");
    send(&next, [0x8a, 70, 100], Instant::now());
    send(&next, [0x9a, 70, 100], Instant::now());
    engine.load_a(&path).unwrap();
    wait();
    drain();
    assert!(!d.get_left_stems().edited);
    assert!(c.midi_mapping.borrow().holds.is_empty());
    // The queued Cue release predates the new binding snapshot. The
    // control must still be released by reconciliation.
    send(&next, [0x90, 1, 127], Instant::now());
    drain();
    assert!(c
        .midi_mapping
        .borrow()
        .holds
        .contains_key(&(Target::Cue, 0)));
    send(&next, [0x80, 1, 127], Instant::now());
    {
        let mut view = shared.lock().unwrap();
        view.settings
            .devices
            .get_mut(name)
            .unwrap()
            .custom
            .retain(|b| b.key != cc.key);
        view.rev += 1;
    }
    drain();
    assert!(c.midi_mapping.borrow().holds.is_empty());
    // If the physical release is later instead, a repeating NoteOn
    // must not become a fresh cue after the settings change.
    send(&next, [0x90, 1, 127], Instant::now());
    drain();
    assert!(c
        .midi_mapping
        .borrow()
        .holds
        .contains_key(&(Target::Cue, 0)));
    {
        let mut view = shared.lock().unwrap();
        view.settings.devices.get_mut(name).unwrap().custom.push(cc);
        view.rev += 1;
    }
    drain();
    send(&next, [0x90, 1, 127], Instant::now());
    drain();
    assert!(c.midi_mapping.borrow().holds.is_empty());
    send(&next, [0x90, 1, 0], Instant::now());
    send(&next, [0x90, 1, 127], Instant::now());
    drain();
    assert!(c
        .midi_mapping
        .borrow()
        .holds
        .contains_key(&(Target::Cue, 0)));
    send(&next, [0x80, 1, 64], Instant::now());
    drain();
    assert!(c.midi_mapping.borrow().holds.is_empty());
    assert!(engine.eject(DeckId::B));
    c.poll_stems();
    assert_eq!(lights().active(&binding(4, 1)), Some(false));
}
