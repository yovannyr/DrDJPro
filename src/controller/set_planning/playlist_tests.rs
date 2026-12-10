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
    assert!(rows.iter().any(|name| name == "CrateOpener"));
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
    assert_ne!(rows[0], "CrateOpener");
    click("Preview active crate");
    c.library.borrow_mut().select_crate(0).unwrap();
    c.poll_set_planning();
    assert_eq!(panel.get_playlist_rows().row_count(), 0);
    click("Preview active crate");
    assert!(panel.get_playlist_status().contains("Choose a crate"));
    click("Close set planning");
}
