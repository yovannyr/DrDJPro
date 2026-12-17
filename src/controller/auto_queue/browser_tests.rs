#[test]
fn saved_queue_browse_replace_cancel_late_fade_and_continue() {
    use crate::library_store::smart_playlists::{Draft, Entry, Sequence};
    i_slint_backend_testing::init_no_event_loop();
    let dir = tempfile::tempdir().unwrap();
    let files = [
        wav_file(300, 48_000 * 12),
        wav_file(400, 48_000 * 24),
        wav_file(500, 48_000 * 24),
        wav_file(600, 48_000 * 24),
    ];
    let paths = files.each_ref().map(|f| f.path().canonicalize().unwrap());
    let ui = AppWindow::new().unwrap();
    let (mixer, mut sink) = rodio::mixer::mixer(1, 48_000);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48_000));
    let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    ui.set_audio_enabled(true);
    c.restore_library(Ok(dir.path().join("queue.sqlite")), paths.to_vec());
    finish_storage(&c);
    finish_import(&c);
    finish_storage(&c);
    let store = c.persistence.borrow().as_ref().unwrap().smart_playlists();
    for (name, indices) in [("First", [0, 1]), ("Second", [2, 3]), ("Alternate", [3, 0])] {
        let entries = indices
            .into_iter()
            .map(|i| {
                let path = paths[i].clone();
                let track_id = c.library.borrow().track_id_for_path(&path).unwrap();
                Entry {
                    track_id,
                    live_track_id: Some(track_id),
                    path,
                    title: format!("Test {i}"),
                    key: None,
                    generated_genre: None,
                    generated_moods: None,
                    details: None,
                    duration_ms: None,
                    bpm: 120.,
                    energy: None,
                }
            })
            .collect();
        store
            .begin_save(
                Draft {
                    name: name.into(),
                    generated_at: 1,
                    description: None,
                    source_crate_id: 0,
                    min_stars: 0,
                    filters: Default::default(),
                    min_bpm: 40,
                    max_bpm: 240,
                    limit: 8,
                    sequence: Sequence::MixPrep,
                    entries,
                },
                None,
            )
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
    }
    let p = ui.planning_dialog();
    let wait = |ready: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !ready() {
            c.tick();
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "{} / {} / {}",
                p.get_queue_error(),
                p.get_auto_status(),
                ui.get_status()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let choose = |name: &str| {
        let i = p
            .get_queue_sets()
            .iter()
            .position(|v| v.as_str() == name)
            .unwrap();
        p.invoke_queue_select(i as i32);
        wait(&|| p.get_queue_preview().row_count() == 2);
    };
    ui.invoke_library_tab_selected(6);
    wait(&|| p.get_queue_sets().row_count() == 3);
    choose("First");
    p.set_auto_play_seconds(10);
    p.set_auto_limit_seconds(0);
    p.set_auto_skip_trim(false);
    p.invoke_queue_commit(false);
    wait(&|| p.get_auto_ready());
    assert_eq!(p.get_queue_name(), "First");
    choose("Alternate");
    p.invoke_queue_commit(true);
    choose("Second");
    assert_eq!(p.get_queue_pending(), "Alternate");
    assert_eq!(p.get_auto_index(), 0);
    assert_eq!(
        engine.snapshot(DeckId::B).path.as_deref(),
        Some(paths[1].as_path())
    );
    p.invoke_queue_commit(true);
    assert_eq!(p.get_queue_pending(), "Second");
    p.invoke_queue_clear();
    assert!(p.get_queue_pending().is_empty());
    ui.invoke_library_tab_selected(0);
    let render = |sink: &mut dyn Iterator<Item = f32>, seconds: usize| {
        for _ in 0..seconds * 10 {
            for _ in 0..4800 {
                sink.next().unwrap();
            }
            c.poll_auto_queue();
        }
    };
    // The opening song runs two seconds before the ten-second overlap.
    render(&mut sink, 20);
    assert_eq!(p.get_auto_index(), 1, "{}", p.get_auto_status());
    assert!(engine.snapshot(DeckId::B).playing);
    ui.invoke_library_tab_selected(6);
    wait(&|| p.get_queue_sets().row_count() == 3);
    choose("Second");
    let before = engine.snapshot(DeckId::B).position;
    assert!(
        before.abs_diff(Duration::from_secs(18)) < Duration::from_millis(300),
        "{before:?}"
    );
    p.invoke_queue_commit(true);
    c.poll_auto_queue();
    assert!(p.get_queue_already_pending());
    let generation = c.load_generation.get();
    p.invoke_queue_commit(true);
    assert_eq!(generation, c.load_generation.get());
    assert!(!c.pending_cancel.borrow().as_ref().unwrap().is_cancelled());
    p.invoke_queue_clear();
    wait(&|| c.pending.borrow().is_none());
    assert!(p.get_auto_active());
    assert!(p.get_queue_pending().is_empty());
    p.invoke_queue_commit(true);
    wait(&|| engine.snapshot(DeckId::A).playing);
    assert_eq!(engine.snapshot(DeckId::B).position, before);
    let actual = engine.snapshot(DeckId::B).duration - before;
    let seconds = actual.as_secs_f64();
    assert!(
        p.get_auto_status().ends_with(&format!("· {seconds:.2} s")),
        "{}",
        p.get_auto_status()
    );
    render(&mut sink, 3);
    assert!(
        (0.42..0.58).contains(&ui.get_crossfader()),
        "{}",
        ui.get_crossfader()
    );
    render(&mut sink, 4);
    wait(&|| p.get_auto_ready());
    assert_eq!(p.get_queue_name(), "Second");
    assert_eq!(p.get_auto_index(), 0);
    assert_eq!(p.get_auto_next_index(), 1);
    assert!(p.get_queue_pending().is_empty());
    assert_eq!(
        engine.snapshot(DeckId::A).path.as_deref(),
        Some(paths[2].as_path())
    );
    assert_eq!(
        engine.snapshot(DeckId::B).path.as_deref(),
        Some(paths[3].as_path())
    );
    assert!(engine.snapshot(DeckId::A).position > Duration::from_secs(6));
    // Finish the successor normally, then verify Take over and stale start.
    render(&mut sink, 18);
    assert_eq!(p.get_auto_index(), 1);
    assert!(engine.snapshot(DeckId::B).playing);
    assert!(!engine.snapshot(DeckId::A).playing);
    render(&mut sink, 15);
    assert!(!p.get_auto_active());
    assert!(!engine.snapshot(DeckId::B).playing);
    p.invoke_queue_commit(false);
    p.invoke_auto_action(3, 0);
    wait(&|| c.pending.borrow().is_none());
    assert!(!engine.snapshot(DeckId::A).playing);
    p.invoke_queue_commit(false);
    wait(&|| p.get_auto_ready());
    p.invoke_auto_action(3, 0);
    assert!(!p.get_auto_active());
    assert!(engine.snapshot(DeckId::A).playing);
    p.invoke_queue_commit(false);
    assert!(!p.get_auto_active());
    assert!(engine.snapshot(DeckId::A).playing);
}
