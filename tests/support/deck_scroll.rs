use drdjpro_ui_spike::AppWindow;
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;

pub(super) fn scroll_decks(ui: &AppWindow, delta_y: f32) {
    let library = ElementHandle::find_by_accessible_label(ui, "Track library area")
        .next()
        .unwrap();
    let top = library.absolute_position().y;
    ui.window()
        .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(12., top - 20.),
            delta_x: 0.,
            delta_y,
        });
    i_slint_backend_testing::testing_backend::mock_elapsed_time(50);
    assert_eq!(library.absolute_position().y, top);
}
