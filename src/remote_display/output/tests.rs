use super::*;
use crate::{remote_display::wire_state, RemoteDisplayWindow};

fn open() -> (AppWindow, slint::Timer, SessionState, RemoteDisplayWindow) {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let (timer, state) = wire_state(&ui);
    let controls = ui.global::<RemoteControls>();
    assert!(!controls.get_opened());
    controls.invoke_select_mode(2);
    ui.invoke_show_remote_display();
    assert!(controls.get_opened());
    assert_eq!(controls.get_mode(), 0);
    let view = state.borrow().as_ref().unwrap().view.clone_strong();
    (ui, timer, state, view)
}

#[test]
fn unavailable_visualizer_cannot_replace_decks() {
    let (ui, _timer, _state, v) = open();
    let c = ui.global::<RemoteControls>();
    #[cfg(not(feature = "projectm"))]
    {
        assert!(!c.get_supported());
        assert!(!c.get_detail().is_empty());
    }
    c.set_supported(false);
    c.invoke_select_mode(2);
    c.invoke_select_mode(3);
    assert_eq!(c.get_mode(), 2);
    assert_eq!(v.get_deck(), 2);
    v.invoke_select_mode(1);
    assert_eq!(c.get_mode(), 1);
}

#[test]
fn audience_mode_hides_every_deck_and_rejects_late_updates() {
    use i_slint_backend_testing::ElementHandle;
    let (ui, _timer, state, v) = open();
    let c = ui.global::<RemoteControls>();
    c.set_supported(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.set_left_title("Private".into());
    c.invoke_select_mode(2);
    let late = super::super::tests::render_tick(&ui, state.borrow().as_ref().unwrap());
    v.set_track(false);
    use slint::platform::{Key, WindowEvent};
    v.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Tab.into(),
    });
    v.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Tab.into(),
    });
    c.invoke_toggle_fullscreen();
    c.invoke_select_mode(3);
    let id = state.borrow().as_ref().unwrap().id;
    let s = state.borrow();
    let session = s.as_ref().unwrap();
    session.present(late);
    assert!(!v.get_primary().loaded && !v.get_secondary().loaded);
    assert_eq!(v.get_visual().size().width, 0);
    assert_eq!(v.get_deck(), 3);
    for label in [
        "Remote deck",
        "Deck A Generic remote framebuffer",
        "Remote MIDI input",
    ] {
        assert!(ElementHandle::find_by_accessible_label(&v, label)
            .next()
            .is_none());
    }
    drop(s);
    assert!(v.get_immersive());
    v.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    v.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Escape.into(),
    });
    assert!(!v.get_immersive());
    assert_eq!(c.get_mode(), 3);
    c.invoke_select_mode(2);
    assert!(!v.get_track());
    assert_eq!(v.get_deck(), 2);
    assert_ne!(id, state.borrow().as_ref().unwrap().id);
    c.invoke_select_mode(3);
    v.invoke_dismiss();
    ui.invoke_show_remote_display();
    assert_eq!(c.get_mode(), 0);
    assert_ne!(id.session, state.borrow().as_ref().unwrap().id.session);
}

#[cfg(feature = "projectm")]
#[test]
fn graphics_error_stays_black_until_explicit_retry_or_mode_change() {
    let (ui, _timer, state, v) = open();
    let c = ui.global::<RemoteControls>();
    c.set_supported(true);
    c.invoke_select_mode(3);
    let id = state.borrow().as_ref().unwrap().id;
    v.set_visual(slint::Image::from_rgb8(slint::SharedPixelBuffer::new(1, 1)));
    state
        .borrow()
        .as_ref()
        .unwrap()
        .fail_visual(&ui, "test context loss".into());
    assert!(c.get_failed());
    assert_eq!(c.get_detail(), "test context loss");
    assert_eq!(v.get_visual().size().width, 0);
    assert_eq!(v.get_deck(), 3);
    c.invoke_preset_step(0);
    assert!(!c.get_failed());
    assert_ne!(state.borrow().as_ref().unwrap().id, id);
    assert_eq!(v.get_deck(), 3);
    c.invoke_select_mode(2);
    assert_eq!(v.get_deck(), 2);
}
