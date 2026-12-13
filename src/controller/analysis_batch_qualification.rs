#[test]
#[ignore = "timed headless qualification of an isolated 21-track library"]
fn measure_library_batch_21_tracks_keeps_ui_responsive() {
    use std::collections::BTreeSet;

    const TRACKS: usize = 21;
    const RATE: u32 = 16_000;
    let setup = Instant::now();
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
    let c = AudioController::wire(
        &ui,
        Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48_000)),
        Arc::new(|| None),
        Arc::new(|| None),
    );
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("library.sqlite3");
    let files: Vec<_> = (0..TRACKS)
        .map(|index| {
            let hz = (200 + 11 * index) as f64;
            let samples: Vec<_> = (0..RATE * 4)
                .map(|i| {
                    let phase = std::f64::consts::TAU * hz * f64::from(i) / f64::from(RATE);
                    (6000.0 * phase.sin()).round() as i16
                })
                .collect();
            crate::test_support::wav_samples(&samples, RATE, 1)
        })
        .collect();
    c.restore_library(Ok(db.clone()), vec![]);
    finish_storage(&c);
    c.import_paths(files.iter().map(|f| f.path().to_path_buf()).collect());
    finish_import(&c);
    finish_storage(&c);
    ui.show().unwrap();
    let analyze = control(&ui, "Analyze all library files");
    let library_tab = control(&ui, "Library library tab");
    let prepare_tab = control(&ui, "Prepare library tab");
    let checkpoints = [(1, 0), (7, 4), (13, 0), (19, 4)];
    let setup_time = setup.elapsed();

    let start = Instant::now();
    analyze.invoke_accessible_default_action();
    let dispatch = start.elapsed();
    assert_eq!(c.analysis_batch.borrow().as_ref().unwrap().total, TRACKS);
    let mut previous_tick = start;
    let mut longest_gap = Duration::ZERO;
    let mut tick_count = 0;
    let mut actions = Vec::with_capacity(checkpoints.len());
    while c.analysis_batch.borrow().is_some() {
        assert!(start.elapsed() < Duration::from_secs(90), "batch stalled");
        c.tick();
        let now = Instant::now();
        longest_gap = longest_gap.max(now.duration_since(previous_tick));
        previous_tick = now;
        tick_count += 1;
        let progress = c
            .analysis_batch
            .borrow()
            .as_ref()
            .map(|batch| batch.completed);
        if let (Some(done), Some(&(threshold, tab))) = (progress, checkpoints.get(actions.len())) {
            if done >= threshold {
                assert_eq!(done, threshold);
                assert!(done < TRACKS && c.pending_import.borrow().is_some());
                assert_ne!(ui.get_library_tab(), tab);
                let before = Instant::now();
                let button = if tab == 0 { &library_tab } else { &prepare_tab };
                button.invoke_accessible_default_action();
                assert_eq!(ui.get_library_tab(), tab);
                actions.push((done, tab, before.elapsed()));
                assert!(c.analysis_batch.borrow().is_some());
            }
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    let batch_time = start.elapsed();
    assert_eq!(actions.len(), checkpoints.len());
    assert_eq!(ui.get_library_tab(), 4);
    let flush = Instant::now();
    finish_storage(&c);
    c.close_library().unwrap();
    let flush_time = flush.elapsed();
    let db = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    let mut query = db
        .prepare(
            "SELECT t.id, t.path, a.result FROM tracks t JOIN track_analysis a ON a.track_id=t.id",
        )
        .unwrap();
    let mut rows = query.query([]).unwrap();
    let mut expected: BTreeSet<_> = files
        .iter()
        .map(|f| f.path().canonicalize().unwrap())
        .collect();
    let mut ids = BTreeSet::new();
    while let Some(row) = rows.next().unwrap() {
        let id: i32 = row.get(0).unwrap();
        let path: String = row.get(1).unwrap();
        let json: String = row.get(2).unwrap();
        let result: crate::audio_analyzer::TrackAnalysisResult =
            serde_json::from_str(&json).unwrap();
        let source = std::fs::canonicalize(path).unwrap();
        assert!(ids.insert(id) && expected.remove(&source));
        assert_eq!(std::fs::canonicalize(result.file_path).unwrap(), source);
        assert_eq!(result.analyzed_ms, Some(4000));
        assert!(!result.is_corrupt && !result.waveform_overview.is_empty());
    }
    assert_eq!(ids.len(), TRACKS);
    assert!(expected.is_empty());
    eprintln!(
        "SC-021-007 tracks={TRACKS} SQLite_ids={ids:?} setup={setup_time:?} dispatch={dispatch:?} batch={batch_time:?} flush={flush_time:?} ticks={tick_count} max_tick_gap={longest_gap:?} tab_actions_processed_tab_latency={actions:?}"
    );
    // A one-second test-backend stall is observable independently of total worker time.
    assert!(dispatch < Duration::from_secs(1));
    assert!(actions
        .iter()
        .all(|(_, _, latency)| *latency < Duration::from_secs(1)));
    assert!(longest_gap < Duration::from_secs(1));
}
