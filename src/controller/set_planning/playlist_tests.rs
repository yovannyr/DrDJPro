#[test]
fn modal_crate_playlist_preview_filters_real_files_and_invalidates_changed_catalog() {
    use crate::{beatgrid::BeatGrid, test_support::tagged_mp3, track_metadata::MusicLabels};
    use i_slint_backend_testing::ElementHandle;
    i_slint_backend_testing::init_no_event_loop();
    let db = tempfile::tempdir().unwrap();
    let files = [
        tagged_mp3("CrateOpener", "DJ", "Set"),
        wav_file(12, 48_000),
        wav_file(14, 96_000),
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
    c.restore_library(Ok(db.path().join("preview.sqlite")), paths.to_vec());
    finish_storage(&c);
    finish_import(&c);
    finish_storage(&c);
    let ids = paths
        .each_ref()
        .map(|path| c.library.borrow().track_id_for_path(path).unwrap());
    let mut lib = c.library.borrow_mut();
    let source = lib.create_crate("Preview source").unwrap();
    lib.add_paths_to_crate(source, &paths[..2]).unwrap();
    lib.select_crate(source).unwrap();
    for (i, path) in paths.iter().enumerate() {
        lib.set_metadata(path, crate::track_metadata::read(path));
        lib.set_grid(path, Some(BeatGrid::new(120., Duration::ZERO).unwrap()))
            .unwrap();
        if i != 1 {
            lib.set_music_labels(ids[i], MusicLabels::parse("8A", "7").unwrap())
                .unwrap();
        }
    }
    drop(lib);
    assert!(c
        .library
        .borrow()
        .track_by_id(ids[1])
        .unwrap()
        .estimated_energy()
        .is_none());
    c.publish_library();
    finish_search(&c);
    let click = |label: &str| {
        slint::platform::update_timers_and_animations();
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing control {label}"))
            .invoke_accessible_default_action();
    };
    click("Prepare library tab");
    finish_search(&c);
    click("Tools");
    click("Open set planning");
    click("Smart playlist");
    let panel = ui.planning_dialog();
    let generate = || {
        click("Preview active crate");
        let deadline = Instant::now() + Duration::from_secs(8);
        while panel.get_playlist_status().as_str() == "Generating preview…" {
            c.poll_set_planning();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        slint::platform::update_timers_and_animations();
        panel
            .get_playlist_rows()
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
    };
    let rows = generate();
    assert_eq!(rows.len(), 2, "{:?} {}", rows, panel.get_playlist_status());
    let title = |label: &String| label.split_once(". ").unwrap().1.to_owned();
    assert!(rows.iter().any(|name| title(name) == "CrateOpener"), "{rows:?}");
    for name in &rows {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, name)
                .next()
                .is_some(),
            "{name}"
        );
    }
    assert!(panel
        .get_playlist_status()
        .contains("2 shown of 2 eligible"));
    c.library
        .borrow_mut()
        .set_grid(
            &paths[0],
            Some(BeatGrid::new(150., Duration::ZERO).unwrap()),
        )
        .unwrap();
    c.poll_set_planning();
    assert_eq!(panel.get_playlist_rows().row_count(), 0);
    let rows = generate();
    assert_eq!(rows.len(), 1);
    assert_ne!(title(&rows[0]), "CrateOpener");
    click("Preview active crate");
    c.library.borrow_mut().select_crate(0).unwrap();
    c.poll_set_planning();
    assert_eq!(panel.get_playlist_rows().row_count(), 0);
    click("Preview active crate");
    assert!(panel.get_playlist_status().contains("Choose a crate"));
    click("Close set planning");
}

#[test]
#[ignore = "SC-024-001 desktop timing qualification with 1,000 imported WAV files"]
fn measure_modal_playlist_preview_with_1000_catalog_tracks() {
    use crate::beatgrid::BeatGrid;
    use i_slint_backend_testing::ElementHandle;
    use std::collections::HashSet;

    i_slint_backend_testing::init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("preview.sqlite");
    // 10 ms of 48 kHz mono PCM per file. Give every recording its own first sample.
    let mut wav = std::fs::read(wav_file(0, 480).path()).unwrap();
    let paths: Vec<_> = (0_i16..1000)
        .map(|i| {
            wav[44..46].copy_from_slice(&i.to_le_bytes());
            let path = dir.path().join(format!("preview-{i:04}.wav"));
            std::fs::write(&path, &wav).unwrap();
            path.canonicalize().unwrap()
        })
        .collect();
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
    c.restore_library(Ok(db.clone()), paths.clone());
    finish_storage(&c);
    finish_import(&c);
    finish_storage(&c);
    let mut library = c.library.borrow_mut();
    let crate_id = library.create_crate("Timing qualification").unwrap();
    assert_eq!(library.add_paths_to_crate(crate_id, &paths).unwrap(), 1000);
    library.select_crate(crate_id).unwrap();
    let mut ids = HashSet::new();
    let mut expected = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let id = library.track_id_for_path(path).unwrap();
        assert!(ids.insert(id));
        let metadata = crate::track_metadata::read(path);
        assert_eq!(metadata.duration_ms, Some(10));
        library.set_metadata(path, metadata);
        library
            .set_grid(
                path,
                Some(BeatGrid::new(110. + (i % 20) as f64, Duration::ZERO).unwrap()),
            )
            .unwrap();
        expected.push((
            id.to_string(),
            library.track_by_id(id).unwrap().display_title().to_owned(),
        ));
    }
    assert_eq!(ids.len(), 1000);
    assert_eq!(library.active_crate(), crate_id);
    drop(library);
    c.dirty.set(true);
    c.save_library();
    finish_storage(&c);
    let conn =
        rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let stored: i64 = conn.query_row("SELECT COUNT(DISTINCT t.id) FROM tracks t JOIN crate_tracks m ON m.track_id=t.id JOIN track_grids g ON g.track_id=t.id WHERE m.crate_id=?1", [crate_id], |r| r.get(0)).unwrap();
    assert_eq!(stored, 1000);
    drop(conn);
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    let expected: Vec<_> = expected
        .into_iter()
        .take(50)
        .map(|(_, name)| name)
        .collect();
    c.publish_library();
    finish_search(&c);
    let control = |label: &str| {
        slint::platform::update_timers_and_animations();
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("Missing control {label}"))
    };
    control("Prepare library tab").invoke_accessible_default_action();
    finish_search(&c);
    control("Tools").invoke_accessible_default_action();
    control("Open set planning").invoke_accessible_default_action();
    control("Smart playlist").invoke_accessible_default_action();
    let button = control("Preview active crate");
    let panel = ui.planning_dialog();
    let mut timings = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        button.invoke_accessible_default_action();
        assert_eq!(panel.get_playlist_status().as_str(), "Generating preview…");
        assert_eq!(panel.get_playlist_rows().row_count(), 0);
        while panel.get_playlist_status().as_str() == "Generating preview…" {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "preview timed out"
            );
            // Same controller tick interval as the desktop composition root.
            std::thread::sleep(Duration::from_millis(33));
            c.tick();
            slint::platform::update_timers_and_animations();
        }
        let rows: Vec<_> = panel
            .get_playlist_rows()
            .iter()
            .map(|name| name.to_string())
            .collect();
        let elapsed = start.elapsed();
        assert_eq!(rows, expected);
        assert_eq!(
            panel.get_playlist_status().as_str(),
            "50 shown of 1000 eligible · 0:01 · 1000 crate tracks checked."
        );
        timings.push(elapsed);
    }
    println!("SC-024-001: 1000 distinct SQLite crate tracks, 50 ordered results verified; click-to-model microseconds: {:?}", timings.iter().map(Duration::as_micros).collect::<Vec<_>>());
    assert!(timings.iter().all(|d| *d < Duration::from_secs(3)));
}
