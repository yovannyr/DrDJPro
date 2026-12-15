use super::*;
use crate::library_store::phrase_guide::test_worker;

fn guide() -> (AppWindow, Rc<AudioController>) {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let (mixer, _output) = rodio::mixer::mixer(2, 24000);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 24000));
    let c = AudioController::wire(&ui, engine, Arc::new(|| None), Arc::new(|| None));
    ui.global::<PhraseGuide>().invoke_open_guide();
    (ui, c)
}

#[test]
fn full_queue_recovers_without_reopening_or_duplicate_loads() {
    let (ui, c) = guide();
    let panel = ui.global::<PhraseGuide>();
    let (worker, reply) = test_worker();
    let occupying = worker.phrase_guide(Action::Load).unwrap();
    c.persistence.replace(Some(worker));
    for _ in 0..3 {
        c.poll_phrase_controls();
        assert!(!panel.get_ready());
        assert!(panel.get_action_status().is_empty());
    }
    assert!(reply(Ok(GuideData::default())));
    assert!(occupying.try_recv().unwrap().is_ok());
    c.poll_phrase_controls();
    c.poll_phrase_controls();
    assert!(!panel.get_ready());
    let mut stored = GuideData::default();
    stored.options.key_tol = 73;
    assert!(reply(Ok(stored)));
    c.poll_phrase_controls();
    assert!(panel.get_ready());
    assert_eq!(panel.get_key_tolerance(), 73);
    assert!(panel.get_action_status().is_empty());
    c.poll_phrase_controls();
    assert!(!reply(Ok(GuideData::default())));
}

#[test]
fn failed_load_waits_for_reopen_and_clears_the_error_on_success() {
    let (ui, c) = guide();
    let panel = ui.global::<PhraseGuide>();
    let (worker, reply) = test_worker();
    c.persistence.replace(Some(worker));
    c.poll_phrase_controls();
    assert!(reply(Err("Invalid phrase guide settings.".into())));
    c.poll_phrase_controls();
    c.poll_phrase_controls();
    assert!(!panel.get_ready());
    assert_eq!(panel.get_action_status(), "Invalid phrase guide settings.");
    assert!(!reply(Ok(GuideData::default())));

    panel.invoke_dismiss();
    panel.invoke_open_guide();
    c.poll_phrase_controls();
    assert!(reply(Ok(GuideData::default())));
    c.poll_phrase_controls();
    assert!(panel.get_ready());
    assert!(panel.get_action_status().is_empty());
}

#[test]
fn disconnected_queue_does_not_retry_as_busy() {
    let (ui, c) = guide();
    let panel = ui.global::<PhraseGuide>();
    let (worker, reply) = test_worker();
    drop(reply);
    c.persistence.replace(Some(worker));
    c.poll_phrase_controls();
    assert!(!panel.get_ready());
    assert_eq!(
        panel.get_action_status(),
        "Phrase settings storage unavailable."
    );
    let (worker, reply) = test_worker();
    c.persistence.replace(Some(worker));
    c.poll_phrase_controls();
    assert!(!reply(Ok(GuideData::default())));
}
