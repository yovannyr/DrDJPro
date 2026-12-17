//! TS-01/F2: the guide must report playback seconds at the effective rate.
use super::*;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const WAV_SHA256: &str = "d6a80eba2cbcf7345d0a02164bac28fc7a522cbcc28a81e853fd8a81ca86c690";

// Two eight-bar phrases, with an amplitude step at 16 s and accents on each
// beat. Integer samples keep the WAV identical across platforms.
fn fixture() -> crate::test_support::TempFile {
    let beat = RATE / 2;
    let samples: Vec<i16> = (0..32 * RATE)
        .map(|i| {
            let mut amplitude = if i < 16 * RATE { 3_000 } else { 18_000 };
            if i % beat < RATE / 100 {
                amplitude += if (i / beat).is_multiple_of(4) {
                    4_000
                } else {
                    2_000
                };
            }
            if i % 240 < 120 {
                amplitude
            } else {
                -amplitude
            }
        })
        .collect();
    let file = crate::test_support::wav_samples(&samples, RATE, 1);
    let bytes = std::fs::read(file.path()).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), WAV_SHA256);
    // Export only on explicit request for a separate, native comparison.
    if let Some(path) = std::env::var_os("DRDJ_TRACKSENSE_F2_WAV") {
        use std::io::Write;
        std::fs::File::create_new(path)
            .unwrap()
            .write_all(&bytes)
            .unwrap();
    }
    file
}

fn seconds(text: &str) -> f64 {
    let value = text
        .split(" · ")
        .nth(1)
        .and_then(|part| part.strip_suffix(" s"))
        .and_then(|part| part.parse::<f64>().ok())
        .unwrap_or_else(|| panic!("missing phrase time in {text:?}"));
    assert!(value.is_finite() && value > 0.);
    value
}

#[test]
fn two_decks_at_independent_rates() {
    i_slint_backend_testing::init_no_event_loop();
    let file = fixture();
    println!(
        "TS-01/F2 base={} wav_sha256={WAV_SHA256}",
        env!("DRDJ_BUILD_COMMIT")
    );
    let ui = AppWindow::new().unwrap();
    let (mixer, mut output) = rodio::mixer::mixer(2, RATE);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, RATE));
    let controller =
        AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    engine.load_a(file.path()).unwrap();
    engine.load_b(file.path()).unwrap();
    let grid = BeatGrid::new(120., Duration::ZERO).unwrap();
    for (id, at) in [(DeckId::A, 6), (DeckId::B, 22)] {
        engine.set_grid(id, Some(grid)).unwrap();
        engine.seek_position(id, Duration::from_secs(at)).unwrap();
    }

    let panel = ui.global::<PhraseGuide>();
    panel.invoke_open_guide();
    panel.set_show_remaining_bars(true);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        controller.tick();
        if panel.get_left_count().total > 0 && panel.get_right_count().total > 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "F2 analysis timed out: A={} B={}",
            panel.get_left_status(),
            panel.get_right_status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    // Keep the guide open across rate changes. A reopen would reset its cache.
    let measure = |rate: f64, playing: bool, rendered: bool, target: f64| {
        controller.tick();
        let left = engine.snapshot(DeckId::A);
        let right = engine.snapshot(DeckId::B);
        let (a_ms, b_ms) = if rendered {
            (7_000, 22_800)
        } else {
            (6_000, 22_000)
        };
        for (snap, position, speed) in [(&left, a_ms, 1.), (&right, b_ms, rate)] {
            assert_eq!(snap.playing, playing);
            assert_eq!(snap.effective_speed, speed);
            assert_eq!(snap.sync_factor, 1.);
            assert!(
                snap.position.abs_diff(Duration::from_millis(position)) <= Duration::from_millis(1)
            );
        }
        assert!(panel.get_left_status().is_empty() && panel.get_right_status().is_empty());
        for count in [panel.get_left_count(), panel.get_right_count()] {
            assert_eq!((count.current, count.total, count.remaining), (4, 8, 5));
        }
        let a = seconds(&panel.get_left_live().en);
        let b = seconds(&panel.get_right_live().en);
        assert_eq!(a, if rendered { 9. } else { 10. });
        assert_eq!(
            b, target,
            "unexpected B display at {rate}x, playing={playing}"
        );
        println!(
            "F2 playing={playing} B_rate={:.2} A_ms={} B_ms={} A_s={a:.1} B_s={b:.1} B_target_s={target:.1} delta_s={:+.1}",
            right.effective_speed, left.position.as_millis(), right.position.as_millis(), b - target
        );
    };
    for (rate, target) in [(1., 10.), (0.8, 12.5), (1.25, 8.), (1., 10.)] {
        engine.set_speed(DeckId::B, rate).unwrap();
        measure(rate, false, false, target);
        for id in [DeckId::A, DeckId::B] {
            engine.play(id);
        }
        // The mixer has not yet consumed frames, so the positions are identical.
        measure(rate, true, false, target);
        for id in [DeckId::A, DeckId::B] {
            engine.pause(id);
        }
    }

    engine.set_speed(DeckId::B, 0.8).unwrap();
    engine.play(DeckId::A);
    engine.play(DeckId::B);
    let samples = 2 * RATE as usize;
    assert_eq!(output.by_ref().take(samples).count(), samples);
    measure(0.8, true, true, 11.5);
    for (id, at) in [(DeckId::A, 6), (DeckId::B, 22)] {
        engine.pause(id);
        engine.seek_position(id, Duration::from_secs(at)).unwrap();
    }
    measure(0.8, false, false, 12.5);

    // At 0.8x the remaining 400 ms take half an output second.
    // Cross the boundary with A still paused and sample the next UI tick.
    let b = DeckId::B;
    engine
        .seek_position(b, Duration::from_millis(15_600))
        .unwrap();
    engine.play(b);
    controller.tick();
    assert_eq!(seconds(&panel.get_right_live().en), 0.5);
    assert_eq!(panel.get_right_count().remaining, 1);
    let samples = 2 * (RATE as usize / 2 + 480);
    assert_eq!(output.by_ref().take(samples).count(), samples);
    controller.tick();
    let count = panel.get_right_count();
    assert_eq!((count.current, count.total, count.remaining), (1, 8, 8));
    assert_eq!(seconds(&panel.get_right_live().en), 20.);
    assert_eq!(seconds(&panel.get_left_live().en), 10.);
    println!(
        "F2 boundary B_ms={} B_s=20.0 remaining=8",
        engine.snapshot(b).position.as_millis()
    );
    engine.pause(b);
    engine.seek_position(b, Duration::from_secs(6)).unwrap();
    controller.tick();
    assert_eq!(seconds(&panel.get_right_live().en), 12.5);
    assert_eq!(panel.get_right_count().remaining, 5);

    let hidden = || {
        controller.tick();
        let text = panel.get_right_live().en;
        assert_eq!(text.split(" · ").nth(1), Some("—"), "{text}");
        assert_eq!(seconds(&panel.get_left_live().en), 10.);
    };
    engine.platter_touch(b, true).unwrap();
    hidden();
    engine.platter_touch(b, false).unwrap();
    controller.tick();
    assert_eq!(seconds(&panel.get_right_live().en), 12.5);
    engine
        .restore_loop(b, Duration::from_secs(6), Duration::from_secs(8))
        .unwrap();
    engine.reloop(b).unwrap();
    hidden();
    engine.exit_loop(b).unwrap();
    controller.tick();
    assert_eq!(seconds(&panel.get_right_live().en), 12.5);
    // The transport rejects invalid speed commands. Exercise the display
    // boundary directly to ensure a missing pause rate cannot leave stale text.
    let mut snapshot = engine.snapshot(b);
    for speed in [0., -1., f64::NAN, f64::INFINITY] {
        snapshot.effective_speed = speed;
        controller.refresh_phrase_guide(&ui, b, &snapshot);
        assert_eq!(panel.get_right_live().en.split(" · ").nth(1), Some("—"));
        assert_eq!(panel.get_right_count().remaining, 5);
    }
    controller.tick();
    assert_eq!(seconds(&panel.get_right_live().en), 12.5);
    println!("F2 rewind, scratch, loop and invalid pause rates passed");
}
