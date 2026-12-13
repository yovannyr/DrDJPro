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
    assert!(panel.get_pair_finished());
    assert_eq!(
        panel.get_pair_key_relation().rating,
        crate::KeyRating::Perfect
    );
    assert_eq!(panel.get_pair_key_relation().up, 0);
    let planned_label = || {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            &ui,
            "Planned key compatibility",
        )
        .next()
        .unwrap()
        .accessible_description()
        .unwrap()
    };
    assert!(planned_label().contains("Perfect"));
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
    assert!(!panel.get_pair_finished());
    let partial = compare();
    assert_eq!(
        panel.get_pair_key_relation().rating,
        crate::KeyRating::Unknown
    );
    assert!(planned_label().contains("Key unknown"));
    assert!(partial.contains("Genre unavailable"), "{partial}");
    assert!(!partial.contains("(4/4)"), "{partial}");
}

#[test]
fn live_deck_key_relation_follows_loaded_tracks_labels_and_layout() {
    use crate::{
        audio_analyzer::AudioAnalyzer, track_metadata::MusicLabels, KeyRating, LayoutMode,
    };
    use i_slint_backend_testing::ElementHandle;
    i_slint_backend_testing::init_no_event_loop();
    let db = tempfile::tempdir().unwrap();
    let files = [wav_file(200, 4096), wav_file(300, 4096)];
    let paths = files.each_ref().map(|f| f.path().canonicalize().unwrap());
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::LogicalSize::new(850., 860.));
    ui.show().unwrap();
    let (mixer, _sink) = rodio::mixer::mixer(2, 48_000);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
    let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    c.restore_library(Ok(db.path().join("live-keys.sqlite")), paths.to_vec());
    finish_storage(&c);
    finish_import(&c);
    finish_storage(&c);
    let ids = paths
        .each_ref()
        .map(|p| c.library.borrow().track_id_for_path(p).unwrap());
    let set_label = |index: usize, key: &str| {
        c.library
            .borrow_mut()
            .set_music_labels(ids[index], MusicLabels::parse(key, "").unwrap())
            .unwrap();
    };
    let mut analysis = AudioAnalyzer::analyze_file(&paths[1]).unwrap();
    analysis.musical_key = "2B".into();
    c.library
        .borrow_mut()
        .set_analysis(ids[1], &paths[1], analysis.clone())
        .unwrap();
    set_label(0, "8B");
    engine.load_a(&paths[0]).unwrap();
    c.refresh();
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Unknown);
    engine.load_b(&paths[1]).unwrap();
    c.refresh();
    assert_eq!(ui.get_right_musical_key(), "2B");
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Fair);
    assert_eq!(ui.get_deck_key_relation().up, 6);
    set_label(1, "9B");
    c.refresh();
    let current = ui.get_deck_key_relation();
    assert_eq!(ui.get_right_musical_key(), "9B");
    assert_eq!(
        (current.rating, current.up, current.down),
        (KeyRating::Perfect, 7, 5)
    );
    for layout in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        ui.set_view_mode(layout);
        for width in [850., 1050., 1280.] {
            ui.window().set_size(slint::LogicalSize::new(width, 860.));
            slint::platform::update_timers_and_animations();
            let el = ElementHandle::find_by_accessible_label(&ui, "Deck key compatibility")
                .next()
                .unwrap();
            assert!(el.accessible_description().unwrap().contains("Perfect"));
            let menu = ElementHandle::find_by_element_id(&ui, "AppWindow::menu-bar")
                .next()
                .unwrap();
            let quantize = ElementHandle::find_by_accessible_label(&ui, "Global Quantize")
                .next()
                .unwrap();
            let visible = |e: &ElementHandle| {
                e.size().width > 0.
                    && e.absolute_position().x >= 0.
                    && e.absolute_position().x + e.size().width <= width + 1.
            };
            assert!(
                visible(&el) && visible(&quantize) && visible(&menu),
                "header at {width}px"
            );
            assert!(el.size().width >= 136. && el.size().height >= 32.);
            let description = el.accessible_description().unwrap();
            assert!(description.contains("Perfect fifth · ↑7 / ↓5 semitones"), "{description}");
            assert!(
                menu.absolute_position().x + menu.size().width <= el.absolute_position().x + 1.
            );
            assert!(
                el.absolute_position().x + el.size().width <= quantize.absolute_position().x + 1.
            );
            let middle = el.absolute_position().y + el.size().height / 2.;
            for neighbor in [&menu, &quantize] {
                assert!((neighbor.absolute_position().y
                    ..=neighbor.absolute_position().y + neighbor.size().height)
                    .contains(&middle));
            }
        }
    }
    set_label(1, "");
    c.refresh();
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Fair);
    analysis.is_corrupt = true;
    // The analyzer never pairs a corrupt result with an energy estimate.
    analysis.energy_percent = None;
    c.library
        .borrow_mut()
        .set_analysis(ids[1], &paths[1], analysis)
        .unwrap();
    c.refresh();
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Unknown);
    set_label(1, "10B");
    c.refresh();
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Good);
    set_label(1, "3B");
    c.refresh();
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Poor);
    engine.eject(DeckId::A);
    c.refresh();
    assert_eq!(ui.get_deck_key_relation().rating, KeyRating::Unknown);
}
