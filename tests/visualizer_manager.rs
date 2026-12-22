//! Production layout and localized control checks without audio, GPU or network.
use drdjpro_ui_spike::*;
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;

#[test]
fn manager_is_reachable_in_all_layouts_without_a_display() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    let manager = ui.global::<VisualManager>();
    let controls = ui.global::<RemoteControls>();
    let weak = ui.as_weak();
    controls.on_choose_folder(move || {
        weak.upgrade()
            .unwrap()
            .global::<VisualManager>()
            .set_opened(true)
    });
    for (lang, labels) in [
        (
            "x-drdj-de",
            [
                "Ordner hinzufügen…",
                "Presets suchen",
                "Display öffnen",
                "Vorschau starten",
            ],
        ),
        (
            "x-drdj-en",
            [
                "Add folder…",
                "Search presets",
                "Open display",
                "Start preview",
            ],
        ),
        (
            "x-drdj-es",
            [
                "Añadir carpeta…",
                "Buscar presets",
                "Abrir pantalla",
                "Iniciar vista previa",
            ],
        ),
    ] {
        slint::select_bundled_translation(lang).unwrap();
        for mode in [
            LayoutMode::Classic,
            LayoutMode::Modern,
            LayoutMode::Performance,
            LayoutMode::Fluid,
        ] {
            ui.set_view_mode(mode);
            for four in [false, true] {
                ui.set_four_decks(four);
                ui.invoke_menu_dispatch(MenuAction::Visualizer);
                assert!(manager.get_opened() && !controls.get_opened());
                for (width, height) in [(850., 600.), (1366., 900.)] {
                    ui.window().set_size(slint::LogicalSize::new(width, height));
                    slint::platform::update_timers_and_animations();
                    for label in labels {
                        let e = ElementHandle::find_by_accessible_label(&ui, label)
                            .next()
                            .unwrap_or_else(|| panic!("missing {label}"));
                        let pos = e.absolute_position();
                        let size = e.size();
                        assert!(
                            size.width > 0.
                                && size.height > 0.
                                && pos.x >= 0.
                                && pos.y >= 0.
                                && pos.x + size.width <= width + 1.
                                && pos.y + size.height <= height + 1.,
                            "{label} {pos:?} {size:?} at {width}×{height}"
                        );
                    }
                }
                manager.set_opened(false);
            }
        }
    }
}
