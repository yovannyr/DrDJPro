#[test]
fn modal_catalog_pair_compares_selected_tracks_and_reports_missing_components() {
    use crate::{
        beatgrid::BeatGrid, test_support::mp3_with_text_frames, track_metadata::MusicLabels,
    };
    i_slint_backend_testing::init_no_event_loop();
    let db = tempfile::tempdir().unwrap();
    let files = [
        mp3_with_text_frames(&[(b"TIT2", "MixAlpha"), (b"TCON", "Techno")]),
        mp3_with_text_frames(&[(b"TIT2", "MixBeta"), (b"TCON", "techno")]),
        wav_file(12, 2048),
    ];
    let paths = files.each_ref().map(|f| f.path().canonicalize().unwrap());
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1280., 800.));
    ui.show().unwrap();
    let (mixer, _sink) = rodio::mixer::mixer(2, 48_000);
    let c = AudioController::wire(
        &ui,
        Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000)),
        Arc::new(|| None),
        Arc::new(|| None),
    );
    c.restore_library(Ok(db.path().join("planning.sqlite")), paths.to_vec());
    finish_storage(&c);
    finish_import(&c);
    finish_storage(&c);
    let ids = paths
        .each_ref()
        .map(|p| c.library.borrow().track_id_for_path(p).unwrap());
    for i in 0..2 {
        let mut lib = c.library.borrow_mut();
        lib.set_music_labels(ids[i], MusicLabels::parse("8A", "7").unwrap())
            .unwrap();
        lib.set_grid(
            &paths[i],
            Some(BeatGrid::new(120., Duration::ZERO).unwrap()),
        )
        .unwrap();
    }
    finish_search(&c);
    let click = |label: &str| {
        slint::platform::update_timers_and_animations();
        let element = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing control {label}"));
        element.invoke_accessible_default_action();
    };
    ui.invoke_open_set_planning();
    click("Bridge tracks");
    let panel = ui.planning_dialog();
    let choose = |i: usize, dest: bool| {
        click("Choose a track in the library");
        let row = ui
            .get_library_rows()
            .iter()
            .find(|r| r.id == ids[i])
            .expect("imported picker row");
        click(&format!("{} · {}", row.name, row.artist));
        assert_eq!(ui.get_selected_track(), ids[i]);
        click(if dest {
            "Use selected library track as destination"
        } else {
            "Use selected library track as anchor"
        });
    };
    let compare = || {
        click("Compare A and C");
        let end = Instant::now() + Duration::from_secs(8);
        while panel.get_pair_result().as_str() == "Comparing…" {
            c.poll_set_planning();
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(2));
        }
        panel.get_pair_result().to_string()
    };
    choose(0, false);
    choose(1, true);
    let full = compare();
    for expected in [
        "100% (4/4)",
        "BPM 100%",
        "Key 100%",
        "Energy 100%",
        "Genre 100%",
    ] {
        assert!(full.contains(expected), "{full}");
    }
    choose(2, true);
    assert!(panel.get_pair_result().is_empty());
    let partial = compare();
    assert!(partial.contains("Genre unavailable"), "{partial}");
    assert!(!partial.contains("(4/4)"), "{partial}");
}
