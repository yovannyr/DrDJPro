//! Production Slint contract tests, without devices or persistent user data.
use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use std::{cell::Cell, rc::Rc};

use drdjpro_ui_spike::*;

#[path = "support/deck_scroll.rs"]
mod deck_scroll;
use deck_scroll::scroll_decks;

fn click(ui: &impl i_slint_backend_testing::ElementRoot, label: &str) {
    let controls: Vec<_> = ElementHandle::find_by_accessible_label(ui, label)
        .filter(|item| {
            item.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
        })
        .collect();
    assert_eq!(controls.len(), 1, "unique action: {label}");
    controls[0].invoke_accessible_default_action();
}

fn chord(
    ui: &AppWindow,
    modifiers: &[slint::platform::Key],
    text: impl Into<slint::SharedString>,
    repeat: bool,
) {
    use slint::platform::WindowEvent;
    let text = text.into();
    for modifier in modifiers {
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: (*modifier).into(),
        });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    if repeat {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    for modifier in modifiers.iter().rev() {
        ui.window().dispatch_event(WindowEvent::KeyReleased {
            text: (*modifier).into(),
        });
    }
}

fn tap_key(ui: &AppWindow, key: slint::platform::Key) {
    chord(ui, &[], key, false);
}

#[test]
fn six_menus_and_quantize_fit_the_header_in_both_layouts() {
    use slint::platform::{Key, PointerEventButton};

    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_audio_enabled(true);
        ui.set_quantize_preferences_ready(true);
        ui.set_view_mode(mode);
        let imports = Rc::new(Cell::new(0));
        let observed = imports.clone();
        ui.on_import_library(move || observed.set(observed.get() + 1));
        ui.show().unwrap();

        let find = |label: &str| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        for width in [850., 1280.] {
            ui.window().set_size(slint::LogicalSize::new(width, 860.));
            let quantize = find("Global Quantize");
            let quantize_center = quantize.absolute_position().y + quantize.size().height / 2.;
            let mut previous_right = 0.;
            for label in [
                "Datei",
                "Bibliothek",
                "Set",
                "Ansicht",
                "Einstellungen",
                "Hilfe",
                "Global Quantize",
            ] {
                let element = find(label);
                let position = element.absolute_position();
                let size = element.size();
                assert!(size.width > 0. && size.height > 0., "{label}");
                assert!(
                    position.x >= previous_right - 0.5,
                    "{label} overlaps at {width}"
                );
                assert!(
                    position.y <= quantize_center && quantize_center <= position.y + size.height,
                    "{label} is outside header"
                );
                previous_right = position.x + size.width;
            }
            assert!(previous_right <= width + 0.5);

            let before = ui.get_quantize_enabled();
            quantize.mock_single_click(PointerEventButton::Left);
            assert_ne!(ui.get_quantize_enabled(), before);
            let before = imports.get();
            find("Datei").mock_single_click(PointerEventButton::Left);
            tap_key(&ui, Key::Escape);
            assert_eq!(imports.get(), before);
            find("Datei").mock_single_click(PointerEventButton::Left);
            tap_key(&ui, Key::DownArrow);
            tap_key(&ui, Key::Return);
            assert_eq!(imports.get(), before + 1);
        }
    }
}

#[test]
fn external_display_controls_require_a_session_and_restore_keyboard_shortcuts() {
    use slint::platform::{Key, PointerEventButton};
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1366., 900.));
    ui.show().unwrap();
    let _timer = remote_display::wire(&ui);
    let controls = ui.global::<RemoteControls>();
    ui.invoke_menu_dispatch(MenuAction::RemoteControls);
    assert!(!controls.get_expanded());
    ui.invoke_menu_dispatch(MenuAction::Remote);
    assert!(controls.get_opened() && controls.get_expanded());
    click(&ui, "Both decks");
    assert_eq!(controls.get_mode(), 2);
    let hide = ElementHandle::find_by_accessible_label(&ui, "Hide display controls")
        .next()
        .unwrap();
    hide.mock_single_click(PointerEventButton::Left);
    assert!(!controls.get_expanded());
    ui.invoke_menu_dispatch(MenuAction::Remote);
    assert!(controls.get_expanded());
    assert_eq!(controls.get_mode(), 2);
    chord(&ui, &[Key::Control, Key::Shift], "d", false);
    assert!(!controls.get_expanded());
    chord(&ui, &[Key::Control, Key::Shift], "d", false);
    assert!(controls.get_expanded());
    assert_eq!(controls.get_mode(), 2);
}

#[test]
fn menu_shortcuts_show_german_key_names_in_popups_and_overview() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.window().set_size(slint::LogicalSize::new(1280., 1400.));
    ui.show().unwrap();

    // Slint maps its logical Control binding to Command on macOS.
    let mac = cfg!(target_os = "macos");
    let items = [
        (
            "Datei",
            "Musikordner importieren…",
            if mac {
                "Umschalt+Befehl+O"
            } else {
                "Strg+Umschalt+O"
            },
        ),
        ("Bibliothek", "Auf Deck A laden", "Umschalt+←"),
        ("Bibliothek", "Auf Deck B laden", "Umschalt+→"),
        (
            "Set",
            "Set-Timeline öffnen…",
            if mac { "Befehl+T" } else { "Strg+T" },
        ),
        (
            "Ansicht",
            "Externes Display öffnen",
            if mac {
                "Option+Umschalt+D"
            } else {
                "Alt+Umschalt+D"
            },
        ),
        (
            "Einstellungen",
            "Alle Einstellungen…",
            if mac { "Befehl+," } else { "Strg+," },
        ),
        (
            "Hilfe",
            "Tastenkürzel anzeigen",
            if mac { "Befehl+F1" } else { "Strg+F1" },
        ),
    ];
    let separator = if cfg!(target_os = "windows") {
        "\t"
    } else {
        "   "
    };
    for (menu, title, shortcut) in items {
        click(&ui, menu);
        let label = format!("{title}{separator}{shortcut}");
        assert!(
            ElementHandle::find_by_accessible_label(&ui, &label)
                .next()
                .is_some(),
            "{menu} should show {label:?}"
        );
        tap_key(&ui, slint::platform::Key::Escape);
    }

    ui.invoke_menu_dispatch(MenuAction::Shortcuts);
    slint::platform::update_timers_and_animations();
    for (_, _, shortcut) in items {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, shortcut)
                .next()
                .is_some(),
            "shortcut overview should show {shortcut}"
        );
    }
}

#[test]
fn menu_shortcut_dispatches_once_and_leaves_focused_search_alone() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    let imports = Rc::new(Cell::new(0));
    let observed = imports.clone();
    ui.on_import_library(move || observed.set(observed.get() + 1));
    ui.window().set_size(slint::LogicalSize::new(1280., 860.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.invoke_focus_library_tracks();

    chord(&ui, &[Key::Control], "o", true);
    assert_eq!(imports.get(), 1);
    ElementHandle::find_by_accessible_label(&ui, "Library search")
        .next()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    assert!(ui.get_controller_search_focused());
    chord(&ui, &[Key::Control], "o", false);
    assert_eq!(imports.get(), 1);
    chord(&ui, &[], "x", false);
    assert!(ui.get_library_query().ends_with('x'));
}

#[test]
fn library_menu_shortcuts_respect_each_playing_deck_and_allow_prep() {
    use slint::platform::{Key, WindowEvent};

    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_selected_track(42);
    ui.set_left_loaded(true);
    ui.set_left_playing(true);
    let loads = Rc::new(Cell::new((0, 0)));
    let a = loads.clone();
    ui.on_load_library_left(move || a.set((a.get().0 + 1, a.get().1)));
    let b = loads.clone();
    ui.on_load_library_right(move || b.set((b.get().0, b.get().1 + 1)));
    let additions = Rc::new(Cell::new(0));
    let count = additions.clone();
    ui.on_prep_action(move |action| {
        assert_eq!(action, 0);
        count.set(count.get() + 1);
    });
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.invoke_focus_library_tracks();
    chord(&ui, &[Key::Shift], Key::LeftArrow, false);
    chord(&ui, &[Key::Shift], Key::RightArrow, true);
    assert_eq!(loads.get(), (0, 1));
    ui.set_library_busy(true);
    chord(&ui, &[Key::Shift], Key::RightArrow, false);
    assert_eq!(loads.get(), (0, 1));
    ui.set_library_busy(false);
    ui.set_right_loaded(true);
    ui.set_right_playing(true);
    chord(&ui, &[Key::Control], "p", false);
    assert_eq!(additions.get(), 1);
    assert!(ui.get_left_playing() && ui.get_right_playing());
}

#[test]
fn preparation_tools_are_reachable_in_both_layouts() {
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_modern_library_open(true);
        ui.set_library_tab(4);
        ui.set_selected_track(17);
        let invoked = Rc::new(Cell::new(""));
        let cue = invoked.clone();
        ui.on_open_cue_trim(move || cue.set("cue trim"));
        let planning = invoked.clone();
        ui.on_open_set_planning(move || planning.set("planning"));
        ui.show().unwrap();
        click(&ui, "BPM & Cues");
        click(&ui, "Fine-tune a hot cue");
        assert_eq!(invoked.get(), "cue trim");
        click(&ui, "Tools");
        click(&ui, "Open set planning");
        assert_eq!(invoked.get(), "planning");
    }
}

#[test]
fn phrase_guide_switches_both_frozen_counters_without_a_playback_tick() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    message_text::wire(&ui);
    slint::select_bundled_translation("x-drdj-en").unwrap();
    ui.show().unwrap();
    let guide = ui.global::<PhraseGuide>();
    let detail = message_text::detail(|tr| {
        format!("{} · 16.0 s · {} {}", tr("Intro"), tr("Energy"), tr("High"))
    });
    guide.set_left_live(detail.clone());
    guide.set_right_live(detail);
    guide.set_left_count(PhraseCount {
        current: 9,
        total: 16,
        remaining: 8,
    });
    guide.set_right_count(PhraseCount {
        current: 7,
        total: 7,
        remaining: 1,
    });
    let visible = |label: &str, width: f32, height: f32| {
        let item = ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap_or_else(|| panic!("missing {label}"));
        let (p, s) = (item.absolute_position(), item.size());
        assert!(
            p.x >= 0. && p.y >= 0. && s.width > 0. && s.height > 0.,
            "{label}"
        );
        assert!(
            p.x + s.width <= width && p.y + s.height <= height,
            "{label}"
        );
        item
    };
    for (four, w, h) in [
        (false, 1280., 860.),
        (false, 850., 600.),
        (true, 850., 600.),
    ] {
        ui.set_four_decks(four);
        ui.window().set_size(slint::LogicalSize::new(w, h));
        ui.open_dialog(DialogPage::PhraseGuide);
        slint::platform::update_timers_and_animations();
        let toggle = visible("Remaining bars", w, h);
        assert!(!guide.get_show_remaining_bars());
        visible("Deck A · Bar 9/16 · Intro · 16.0 s · Energy High", w, h);
        visible("Deck B · Bar 7/7 · Intro · 16.0 s · Energy High", w, h);
        toggle.invoke_accessible_default_action();
        assert!(guide.get_show_remaining_bars());
        visible("Deck A · Bars left −8 · Intro · 16.0 s · Energy High", w, h);
        visible("Deck B · Bars left −1 · Intro · 16.0 s · Energy High", w, h);
        guide.set_right_status("No reliable phrase boundaries.".into());
        visible("Deck B · No reliable phrase boundaries.", w, h);
        guide.set_right_status(Default::default());
        toggle.invoke_accessible_default_action();
        visible("Deck A · Bar 9/16 · Intro · 16.0 s · Energy High", w, h);
        ui.close_dialog(DialogPage::PhraseGuide);
    }

    // At minimum size, the longer translations must still fit beside the close button.
    ui.open_dialog(DialogPage::PhraseGuide);
    for (locale, label, close, row) in [
        (
            "x-drdj-de",
            "Resttakte",
            "Schließen",
            "Deck A · Resttakte −8 · Intro · 16.0 s · Energie Hoch",
        ),
        (
            "x-drdj-es",
            "Compases restantes",
            "Cerrar",
            "Mesa A · Compases restantes −8 · Introducción · 16.0 s · Energía Alta",
        ),
    ] {
        slint::select_bundled_translation(locale).unwrap();
        slint::platform::update_timers_and_animations();
        let toggle = visible(label, 850., 600.);
        let close = visible(close, 850., 600.);
        assert!(toggle.absolute_position().x + toggle.size().width <= close.absolute_position().x);
        toggle.invoke_accessible_default_action();
        assert!(guide.get_show_remaining_bars());
        visible(row, 850., 600.);
        toggle.invoke_accessible_default_action();
        assert!(!guide.get_show_remaining_bars());
    }
}

#[test]
fn nested_dialog_escape_only_closes_the_top_editor() {
    use slint::{platform::Key, Model};
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    let weak = ui.as_weak();
    ui.planning_dialog()
        .on_dismiss(move || weak.unwrap().close_dialog(DialogPage::Planning));
    let weak = ui.as_weak();
    ui.scene_dialog()
        .on_dismiss(move || weak.unwrap().close_dialog(DialogPage::Scene));
    ui.open_dialog(DialogPage::Planning);
    slint::platform::update_timers_and_animations();
    tap_key(&ui, Key::Escape);
    assert_eq!(
        ui.get_dialog_stack().row_count(),
        0,
        "Escape immediately after opening"
    );
    slint::platform::update_timers_and_animations();
    ui.open_dialog(DialogPage::Planning);
    slint::platform::update_timers_and_animations();
    ui.open_dialog(DialogPage::Scene);
    slint::platform::update_timers_and_animations();
    tap_key(&ui, Key::Escape);
    assert_eq!(
        ui.get_dialog_stack().iter().collect::<Vec<_>>(),
        [DialogPage::Planning]
    );
    slint::platform::update_timers_and_animations();
    tap_key(&ui, Key::Escape);
    assert_eq!(ui.get_dialog_stack().row_count(), 0);
}

#[test]
fn planning_window_routes_each_action_to_its_editor() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let invoked = Rc::new(Cell::new(""));
    macro_rules! action {
        ($callback:ident, $label:literal) => {{
            let invoked = invoked.clone();
            ui.planning_dialog().$callback(move || invoked.set($label));
        }};
    }
    action!(on_open_hook_marks, "Wordplay");
    action!(on_open_package, "Portable sets");
    action!(on_open_passages, "Passages");
    action!(on_open_project, "Timeline");
    action!(on_open_midi_scene, "MIDI scene editor");
    ui.show().unwrap();
    ui.open_dialog(DialogPage::Planning);
    slint::platform::update_timers_and_animations();
    for label in [
        "Wordplay",
        "Portable sets",
        "Passages",
        "Timeline",
        "MIDI scene editor",
    ] {
        click(&ui, label);
        assert_eq!(invoked.get(), label);
    }
}

#[test]
fn gig_planning_keeps_drafts_scoped_and_manual_loading_available_in_both_layouts() {
    use slint::platform::{update_timers_and_animations, Key, WindowEvent};
    use std::cell::RefCell;

    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_audio_enabled(true);
        ui.set_left_loaded(true);
        ui.set_left_playing(true);
        ui.set_selected_track(17);
        ui.set_library_tab(4);
        ui.set_gig_names(
            Rc::new(slint::VecModel::from(vec![
                "No active gig".into(),
                "Gig A".into(),
                "Gig B".into(),
            ]))
            .into(),
        );
        let avoid = GigRuleView {
            track_id: 17,
            status: "avoid".into(),
            reason: "Client request".into(),
            warning: "Gig A: avoid tonight".into(),
            ..Default::default()
        };
        ui.set_gig_selection_index(1);
        ui.set_gig_rule_view(avoid.clone());
        let target = ui.as_weak();
        let gig_a = avoid.clone();
        ui.on_select_gig(move |index| {
            let ui = target.unwrap();
            ui.set_gig_selection_index(index);
            ui.set_gig_rule_view(if index == 1 {
                gig_a.clone()
            } else {
                GigRuleView {
                    track_id: 17,
                    ..Default::default()
                }
            });
        });
        let created = Rc::new(RefCell::new(String::new()));
        let observed = created.clone();
        ui.on_create_gig(move |name| *observed.borrow_mut() = name.to_string());
        let saves = Rc::new(Cell::new(0));
        let observed = saves.clone();
        let target = ui.as_weak();
        ui.on_save_gig_rule(move |track_id, status, reason| {
            observed.set(observed.get() + 1);
            target.unwrap().set_gig_rule_view(GigRuleView {
                track_id,
                status,
                reason,
                ..Default::default()
            });
        });
        let played = Rc::new(Cell::new(false));
        let observed = played.clone();
        ui.on_toggle_left(move || observed.set(true));
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        let find = |label| ElementHandle::find_by_accessible_label(&ui, label).next();
        let key = |key: Key| {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
            update_timers_and_animations();
        };
        let open = || {
            click(&ui, "Tools");
            click(&ui, "Open gig planning");
            update_timers_and_animations();
        };
        let reason = || find("Gig rule reason").unwrap();
        let summary = || {
            find("Saved gig rule")
                .unwrap()
                .accessible_description()
                .unwrap()
        };
        open();
        assert_eq!(
            reason().accessible_value().as_deref(),
            Some("Client request")
        );
        find("New gig name")
            .unwrap()
            .set_accessible_value("Festival");
        click(&ui, "Create gig");
        assert_eq!(created.borrow().as_str(), "Festival");
        reason().set_accessible_value("Uncommitted A");
        key(Key::DownArrow);
        assert_eq!(ui.get_gig_selection_index(), 2);
        assert_eq!(reason().accessible_value().as_deref(), Some(""));
        assert_eq!(
            find("Save gig rule").unwrap().accessible_enabled(),
            Some(false)
        );

        click(&ui, "Mark as Must play");
        let long = "A long reason that stays readable. ".repeat(12);
        reason().set_accessible_value(&long);
        click(&ui, "Save gig rule");
        update_timers_and_animations();
        assert_eq!(ui.get_gig_rule_view().reason.as_str(), long);
        assert_eq!(summary(), "Must play · pending");
        ui.set_gig_rule_view(GigRuleView {
            fulfilled: true,
            ..ui.get_gig_rule_view()
        });
        assert_eq!(summary(), "Must play · fulfilled");
        let transport = if mode == LayoutMode::Classic {
            "DECK A play/pause"
        } else {
            "PAUSE"
        };
        assert!(ui.get_left_playing());
        click(&ui, transport);
        assert!(played.get());
        click(&ui, "Clear gig rule");
        update_timers_and_animations();
        assert_eq!(summary(), "No saved rule");
        click(&ui, "Mark as Request");
        reason().set_accessible_value("Only for track 17");
        ui.set_selected_track(18);
        click(&ui, "Save gig rule");
        assert_eq!(saves.get(), 2);
        ui.set_gig_rule_view(GigRuleView {
            track_id: 18,
            ..Default::default()
        });
        update_timers_and_animations();
        assert_eq!(reason().accessible_value().as_deref(), Some(""));
        key(Key::Escape);
        assert!(find("Gig planning").is_none());

        ui.set_selected_track(17);
        ui.set_gig_selection_index(1);
        ui.set_gig_rule_view(avoid.clone());
        ui.set_library_tab(0);
        let warning = "Gig warning for selected track";
        assert_eq!(
            find(warning).unwrap().accessible_description(),
            Some(avoid.warning)
        );
        assert_eq!(
            find("Load selected into deck A")
                .unwrap()
                .accessible_enabled(),
            Some(true)
        );
        ui.set_selected_track(18);
        assert!(find(warning).is_none());
        ui.set_library_tab(4);
        open();
        key(Key::UpArrow);
        assert_eq!(ui.get_gig_selection_index(), 0);
        assert_eq!(
            find("Save gig rule").unwrap().accessible_enabled(),
            Some(false)
        );
    }
}

#[test]
fn metadata_diagnosis_reads_every_source_and_routes_only_current_octave_matches() {
    use slint::platform::{Key, WindowEvent};
    use std::cell::RefCell;
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_audio_enabled(true);
        ui.set_view_mode(mode);
        ui.set_library_tab(4);
        ui.set_selected_track(17);
        ui.set_left_loaded(true);
        ui.set_left_playing(true);
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        let diagnosis = MetadataDiagnosisView {
            open: true,
            track_id: 17,
            compare: true,
            text: "BPM\nFile tag: 85\nLast analysis: missing\nCatalog: 170 (grid)\n\nKey\nFile tag: 8A\nLast analysis: unreadable\nCatalog: 9B (manual)\n\nCompare half and double tempo.".into(),
        };
        let events = Rc::new(RefCell::new(Vec::new()));
        let target = ui.as_weak();
        let document = diagnosis.clone();
        ui.on_open_metadata_diagnosis(move || {
            target.unwrap().set_metadata_diagnosis(document.clone())
        });
        let logged = events.clone();
        let target = ui.as_weak();
        ui.on_close_metadata_diagnosis(move || {
            logged.borrow_mut().push("close");
            target.unwrap().set_metadata_diagnosis(Default::default());
        });
        let logged = events.clone();
        ui.on_open_tempo_comparison(move || logged.borrow_mut().push("compare"));
        let button = "Hear tempo interpretations from diagnosis";
        let find = |label| ElementHandle::find_by_accessible_label(&ui, label).next();
        click(&ui, "Tools");
        click(&ui, "Open metadata diagnosis");
        let content = find("Tag, analysis and catalog values").unwrap();
        assert_eq!(content.accessible_read_only(), Some(true));
        content.set_accessible_value("overwrite");
        assert_eq!(content.accessible_value(), Some(diagnosis.text.clone()));
        let play = if mode == LayoutMode::Classic {
            "DECK A play/pause"
        } else {
            "PAUSE"
        };
        let requested = Rc::new(Cell::new(false));
        let observed = requested.clone();
        ui.on_toggle_left(move || observed.set(true));
        assert!(ui.get_left_playing());
        click(&ui, play);
        assert!(requested.get());
        click(&ui, button);
        assert_eq!(&*events.borrow(), &["close", "compare"]);

        click(&ui, "Open metadata diagnosis");
        ui.set_metadata_diagnosis(MetadataDiagnosisView {
            compare: false,
            ..diagnosis.clone()
        });
        assert!(find(button).is_none());
        for key in [Key::Tab, Key::Escape] {
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: key.into() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: key.into() });
            assert_eq!(ui.get_metadata_diagnosis().open, key == Key::Tab);
        }
        click(&ui, "Open metadata diagnosis");
        ui.set_selected_track(18);
        assert!(find(button).is_none());
        slint::platform::update_timers_and_animations();
        assert!(!ui.get_metadata_diagnosis().open);
        ui.set_selected_track(17);
        click(&ui, "Open metadata diagnosis");
        ui.set_library_tab(0);
        slint::platform::update_timers_and_animations();
        assert_eq!(
            &*events.borrow(),
            &["close", "compare", "close", "close", "close"]
        );
    }
}

#[test]
fn import_review_pages_large_batches_and_restores_transport_after_close() {
    #[derive(Default)]
    struct ImportRows {
        reads: Cell<usize>,
        skipped: Cell<Option<usize>>,
        notify: slint::ModelNotify,
    }
    impl slint::Model for ImportRows {
        type Data = ImportReviewRow;
        fn row_count(&self) -> usize {
            100_000
        }
        fn row_data(&self, index: usize) -> Option<ImportReviewRow> {
            if index >= self.row_count() {
                return None;
            }
            self.reads.set(self.reads.get() + 1);
            let (finding, evidence) = match index {
                0 => ("Exact copy", "identical bytes"),
                1 => ("Possible edit", "title and artist agree"),
                _ => ("Not checked", "file changed while reading"),
            };
            Some(ImportReviewRow {
                index: index as i32,
                selected: index < 99_999 && self.skipped.get() != Some(index),
                eligible: index < 99_999,
                path: format!("incoming/folder/track-{index}.mp3").into(),
                matches: finding.into(),
                reference: format!("existing/collection/file-{index}.mp3").into(),
                evidence: evidence.into(),
            })
        }
        fn model_tracker(&self) -> &dyn slint::ModelTracker {
            &self.notify
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_audio_enabled(true);
        ui.set_left_loaded(true);
        ui.set_left_playing(true);
        ui.set_view_mode(mode);
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        let rows = Rc::new(ImportRows::default());
        ui.set_import_review_rows(rows.clone().into());
        ui.set_import_review_open(true);
        ui.show().unwrap();
        let control = |label| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap()
        };
        let text = || {
            control("Import comparison details")
                .accessible_value()
                .unwrap()
        };
        let changed = rows.clone();
        ui.on_toggle_import_review(move |index| {
            let index = index as usize;
            let keep = changed.skipped.get() == Some(index);
            changed.skipped.set((!keep).then_some(index));
            changed.notify.row_changed(index);
        });
        assert!(text().contains("incoming/folder/track-0.mp3"));
        assert!(text().contains("Exact copy: existing/collection/file-0.mp3\nidentical bytes"));
        click(&ui, "Keep incoming file");
        assert_eq!(rows.skipped.get(), None);
        click(&ui, "Skip incoming file");
        click(&ui, "Skip incoming file");
        assert_eq!(rows.skipped.get(), Some(0));
        click(&ui, "Next import file");
        assert!(text()
            .contains("Possible edit: existing/collection/file-1.mp3\ntitle and artist agree"));
        click(&ui, "Previous import file");
        assert_eq!(
            control("Skip incoming file")
                .accessible_description()
                .as_deref(),
            Some("Excluded from import")
        );
        control("Import file number").set_accessible_value("100000");
        assert!(text().contains("incoming/folder/track-99999.mp3"));
        assert!(text().contains(
            "Not checked: existing/collection/file-99999.mp3\nfile changed while reading"
        ));
        assert_eq!(
            control("Keep incoming file").accessible_enabled(),
            Some(false)
        );
        click(&ui, "Previous import file");
        assert_eq!(
            control("Import file number").accessible_value().as_deref(),
            Some("99999")
        );
        assert!(text().contains("incoming/folder/track-99998.mp3"));
        let applied = Rc::new(Cell::new(0));
        let observed = applied.clone();
        ui.on_apply_import_review(move || observed.set(observed.get() + 1));
        click(&ui, "Apply reviewed import");
        let rescanned = Rc::new(Cell::new(false));
        let observed = rescanned.clone();
        ui.on_rescan_import_review(move || observed.set(true));
        click(&ui, "Rescan import files");
        assert!(rescanned.get());
        ui.set_import_review_checking(true);
        for label in [
            "Apply reviewed import",
            "Keep incoming file",
            "Skip incoming file",
            "Rescan import files",
        ] {
            assert_eq!(control(label).accessible_enabled(), Some(false));
        }
        click(&ui, "Apply reviewed import");
        assert_eq!(applied.get(), 1);
        let canceled = Rc::new(Cell::new(false));
        let observed = canceled.clone();
        ui.on_cancel_import_review(move || observed.set(true));
        click(&ui, "Cancel reviewed import");
        assert!(canceled.get());
        let play = Rc::new(Cell::new(false));
        let observed = play.clone();
        ui.on_toggle_left(move || observed.set(true));
        let transport_label = if mode == LayoutMode::Classic {
            "DECK A play/pause"
        } else {
            "PAUSE"
        };
        assert!(
            ElementHandle::find_by_accessible_label(&ui, transport_label)
                .next()
                .is_none()
        );
        assert!(ui.get_left_playing());
        let pane = control("Review library import");
        let cancel = control("Cancel reviewed import");
        assert!(
            cancel.absolute_position().y + cancel.size().height
                <= pane.absolute_position().y + pane.size().height
        );
        ui.set_import_review_open(false);
        click(&ui, transport_label);
        assert!(play.get());
        assert!(
            rows.reads.get() < 100,
            "only visited rows should be materialized"
        );
    }
}

#[test]
fn cover_labels_show_confirmed_catalog_values_in_both_layouts() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.window().set_size(slint::LogicalSize::new(850., 860.));
    ui.set_table_columns(
        Rc::new(slint::VecModel::from(vec![TableColumn {
            id: 11,
            title: "Cover".into(),
            width: 36.,
            visible: true,
            ..Default::default()
        }]))
        .into(),
    );
    ui.set_table_width(36.);
    let image = slint::Image::from_rgb8(slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(8, 4));
    let rows = [
        LibraryRow {
            id: 1,
            cover: image.clone(),
            cover_key: "12B".into(),
            cover_energy: "10".into(),
            ..Default::default()
        },
        LibraryRow {
            id: 2,
            cover_key: "8A".into(),
            ..Default::default()
        },
        LibraryRow {
            id: 3,
            key: "7B".into(),
            ..Default::default()
        },
    ];
    ui.set_library_rows(Rc::new(slint::VecModel::from(rows.to_vec())).into());
    let toggle = ui.as_weak();
    ui.on_toggle_cover_overlay(move || {
        let ui = toggle.unwrap();
        ui.set_cover_overlay_enabled(!ui.get_cover_overlay_enabled());
    });
    ui.show().unwrap();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        ui.set_view_mode(mode);
        for selected in [1, 2] {
            ui.set_selected_track(selected);
            let labels = |id| {
                ElementHandle::find_by_accessible_label(&ui, &format!("Track {id} cover labels"))
                    .next()
            };
            let badge = labels(1).unwrap();
            let desc = badge.accessible_description().unwrap();
            assert!(desc.starts_with("Camelot 12B, energy 10"));
            assert_eq!(desc.ends_with(", selected"), selected == 1);
            let bounds = |element: &ElementHandle| {
                let p = element.absolute_position();
                let size = element.size();
                assert!(size.width > 0. && size.height > 0., "{size:?}");
                (p.x, p.y, p.x + size.width, p.y + size.height)
            };
            let contains = |outer: (f32, f32, f32, f32), inner: (f32, f32, f32, f32)| {
                outer.0 <= inner.0 && outer.1 <= inner.1 && inner.2 <= outer.2 && inner.3 <= outer.3
            };
            let chips = badge
                .query_descendants()
                .match_type_name("CoverBadge")
                .find_all();
            assert_eq!(chips.len(), 2);
            for chip in &chips {
                let rect = bounds(chip);
                let caption = chip
                    .query_descendants()
                    .match_type_name("Text")
                    .find_first()
                    .unwrap();
                let ink = bounds(&caption);
                assert!(
                    contains(bounds(&badge), rect),
                    "Cover chip outside cell: {rect:?}"
                );
                assert!(
                    contains(rect, ink),
                    "Caption {ink:?} must fit its chip {rect:?}"
                );
            }
            let (first, second) = (bounds(&chips[0]), bounds(&chips[1]));
            assert!(
                first.2 <= second.0
                    || second.2 <= first.0
                    || first.3 <= second.1
                    || second.3 <= first.1,
                "Overlapping chips: {first:?}, {second:?}"
            );
            let second = labels(2).unwrap().accessible_description().unwrap();
            assert!(second.starts_with("Camelot 8A, energy unknown"));
            assert_eq!(second.ends_with(", selected"), selected == 2);
            assert!(labels(3).is_none(), "unconfirmed estimated key");
            assert!(
                ElementHandle::find_by_accessible_label(&ui, "Track 2 cover placeholder")
                    .next()
                    .is_some()
            );
            assert!(
                ElementHandle::find_by_accessible_label(&ui, "Track 1 cover placeholder")
                    .next()
                    .is_none()
            );
        }
        let picture = || {
            ElementHandle::find_by_accessible_label(&ui, "Track 1 cover art")
                .next()
                .unwrap()
                .size()
        };
        let original = picture();
        click(&ui, "Configure track columns");
        let toggle = ElementHandle::find_by_accessible_label(&ui, "Show key and energy on covers")
            .next()
            .unwrap();
        toggle.invoke_accessible_default_action();
        assert!(!ui.get_cover_overlay_enabled());
        click(&ui, "Close track columns");
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Track 1 cover labels")
                .next()
                .is_none()
        );
        assert_eq!(picture(), original);
        assert_eq!(ui.get_selected_track(), 2);
        click(&ui, "Configure track columns");
        ElementHandle::find_by_accessible_label(&ui, "Show key and energy on covers")
            .next()
            .unwrap()
            .invoke_accessible_default_action();
        assert!(ui.get_cover_overlay_enabled());
        click(&ui, "Close track columns");
    }
}

#[test]
fn chord_pair_pins_independent_tracks_and_confirms_the_selected_source_interval() {
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_modern_library_open(true);
        ui.set_library_tab(4);
        ui.set_selected_track(17);
        ui.set_library_rows(slint::ModelRc::from([
            LibraryRow {
                id: 29,
                available: true,
                name: "Second mix".into(),
                ..Default::default()
            },
            LibraryRow {
                id: 17,
                available: true,
                name: "First mix".into(),
                ..Default::default()
            },
        ]));
        let target = ui.as_weak();
        ui.on_select_library(move |id| target.unwrap().set_selected_track(id));
        let target = ui.as_weak();
        ui.on_open_chord_pair(move || {
            let ui = target.unwrap();
            ui.set_chord_pair_open(true);
            ui.set_chord_pair_a("First mix".into());
        });
        let target = ui.as_weak();
        ui.on_close_chord_pair(move || target.unwrap().set_chord_pair_open(false));
        let target = ui.as_weak();
        ui.on_use_chord_track(move |side| {
            let ui = target.unwrap();
            assert_eq!((side, ui.get_selected_track()), (1, 29));
            ui.set_chord_pair_b("Second mix".into());
        });
        let target = ui.as_weak();
        ui.on_compare_chord_pair(move |settings| {
            assert_eq!(settings.start_a.as_str(), "1.25");
            assert_eq!(settings.offset_b.as_str(), "0.5");
            assert_eq!(settings.pitch_b.as_str(), "2");
            let ui = target.unwrap();
            ui.set_chord_pair_rows(slint::ModelRc::from([
                ChordPairRow {
                    time: "0.0–0.5 s".into(),
                    a: "D:min".into(),
                    b: "—".into(),
                },
                ChordPairRow {
                    time: "0.5–2.0 s".into(),
                    a: "D:min".into(),
                    b: "A:maj".into(),
                },
            ]));
            ui.set_chord_pair_index(0);
        });
        let target = ui.as_weak();
        ui.on_select_chord_row(move |row| target.unwrap().set_chord_pair_index(row));
        let saves = Rc::new(Cell::new(0));
        let counter = saves.clone();
        let target = ui.as_weak();
        ui.on_confirm_chord_event(move |side, chord| {
            assert_eq!(
                (target.unwrap().get_chord_pair_index(), side, chord.as_str()),
                (1, 1, "Dm")
            );
            counter.set(counter.get() + 1);
        });
        let plays = Rc::new(Cell::new(0));
        let counter = plays.clone();
        ui.on_audition_chord_pair(move || counter.set(counter.get() + 1));
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        let control = |label| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap()
        };
        click(&ui, "Key");
        click(&ui, "Compare two chord passages");
        click(&ui, "Choose library track for B");
        slint::platform::update_timers_and_animations();
        let candidate = control("Library track 29");
        assert!(
            candidate.size().height > 0.
                && candidate.absolute_position().y + candidate.size().height <= 860.,
            "candidate {mode:?}: position={:?}, size={:?}",
            candidate.absolute_position(),
            candidate.size()
        );
        candidate.invoke_accessible_default_action();
        slint::platform::update_timers_and_animations();
        assert!(ui.get_chord_pair_visible());
        click(&ui, "Use selected track as B");
        control("A passage start seconds").set_accessible_value("1.25");
        control("B mix offset seconds").set_accessible_value("0.5");
        control("B pitch semitones").set_accessible_value("2");
        click(&ui, "Analyze both chord passages");
        click(&ui, "Next chord interval");
        control("Correct original source chord").set_accessible_value("Dm");
        click(&ui, "Confirm B source chord");
        assert_eq!(saves.get(), 1);
        click(&ui, "Audition chord pair in headphones");
        assert_eq!(plays.get(), 0);
        ui.set_chord_pair_route(true);
        click(&ui, "Audition chord pair in headphones");
        assert_eq!(plays.get(), 1);
        click(&ui, "Edit chord comparison timing");
        assert_eq!(
            control("A passage start seconds")
                .accessible_value()
                .as_deref(),
            Some("1.25")
        );
        ui.set_library_tab(0);
        slint::platform::update_timers_and_animations();
        assert!(!ui.get_chord_pair_open());
    }
}

#[test]
fn local_keys_query_both_positions_and_close_on_selection_change() {
    use slint::platform::WindowEvent;

    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_modern_library_open(true);
        ui.set_library_tab(4);
        ui.set_selected_track(17);
        let target = ui.as_weak();
        ui.on_open_local_keys(move || {
            let ui = target.unwrap();
            ui.set_local_keys_track(17);
            ui.set_local_keys_sections(slint::ModelRc::from([
                "0–8 s · 8B".into(),
                "8–16 s · 10B".into(),
            ]));
            ui.set_local_keys_open(true);
        });
        let target = ui.as_weak();
        ui.on_close_local_keys(move || target.unwrap().set_local_keys_open(false));
        let cues = Rc::new(Cell::new(0));
        let observed = cues.clone();
        ui.on_hold_hot_cue_left(move |_, _, _| observed.set(observed.get() + 1));
        let target = ui.as_weak();
        ui.on_select_local_key_times(move |start, end| {
            assert_eq!((start.as_str(), end.as_str()), ("4.25", "12"));
            let ui = target.unwrap();
            ui.set_local_keys_entry("8B".into());
            ui.set_local_keys_exit("10B".into());
        });
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        click(&ui, "Key");
        click(&ui, "Inspect local key changes");
        assert!(ui.get_local_keys_visible());
        slint::platform::update_timers_and_animations();
        assert!(ui.get_controller_search_focused());
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "1".into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "1".into() });
        assert_eq!(cues.get(), 0);
        let control = |label| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap()
        };
        control("Entry time in seconds").set_accessible_value("4.25");
        control("Exit time in seconds").set_accessible_value("12");
        ui.set_local_keys_busy(true);
        assert_eq!(
            control("Find keys at entry and exit").accessible_enabled(),
            Some(false)
        );
        ui.set_local_keys_busy(false);
        click(&ui, "Find keys at entry and exit");
        assert_eq!(
            control("Key at entry").accessible_description().as_deref(),
            Some("8B")
        );
        assert_eq!(
            control("Key at exit").accessible_description().as_deref(),
            Some("10B")
        );
        ui.set_selected_track(18);
        assert!(!ui.get_local_keys_visible());
        slint::platform::update_timers_and_animations();
        assert!(!ui.get_local_keys_open());
        assert!(!ui.get_controller_search_focused());
    }
}

#[test]
fn clipped_peak_inspection_exposes_matched_auditions_and_an_explicit_export() {
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_modern_library_open(true);
        ui.set_library_tab(4);
        ui.set_audio_enabled(true);
        ui.set_selected_track(17);
        let target = ui.as_weak();
        ui.on_open_clip_check(move || {
            let ui = target.unwrap();
            ui.set_clip_check_track(17);
            ui.set_clip_check_markers(slint::ModelRc::from(["2.0–3.5 s".into()]));
            ui.set_clip_check_index(0);
            ui.set_clip_check_open(true);
        });
        let target = ui.as_weak();
        ui.on_close_clip_check(move || target.unwrap().set_clip_check_open(false));
        let source = Rc::new(Cell::new(None));
        let seen = source.clone();
        ui.on_audition_clip_check(move |processed| seen.set(Some(processed)));
        let writes = Rc::new(Cell::new(0));
        let seen = writes.clone();
        ui.on_export_clip_check(move || seen.set(seen.get() + 1));
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        click(&ui, "Tools");
        click(&ui, "Find clipped peaks");
        assert!(ui.get_clip_check_visible());
        click(&ui, "Hear original passage");
        assert_eq!(source.get(), None);
        ui.set_clip_check_route(true);
        click(&ui, "Hear original passage");
        assert_eq!(source.get(), Some(false));
        click(&ui, "Hear loudness-matched processed passage");
        assert_eq!(source.get(), Some(true));
        assert_eq!(writes.get(), 0);
        click(&ui, "Export processed WAV copy");
        assert_eq!(writes.get(), 1);
        ui.set_selected_track(19);
        assert!(!ui.get_clip_check_visible());
        slint::platform::update_timers_and_animations();
        assert!(!ui.get_clip_check_open());
    }
}

#[test]
fn sampler_browser_keeps_selection_separate_from_assignment_in_both_layouts() {
    use slint::ModelRc;
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_audio_enabled(true);
        ui.set_sampler_ready(true);
        ui.set_sampler_slots(ModelRc::from([SamplerRow {
            name: "Original kick".into(),
            loaded: true,
            ..Default::default()
        }]));
        ui.set_samp_preview_files(ModelRc::from([
            SampleBrowserRow {
                name: "Clap.wav".into(),
                ..Default::default()
            },
            SampleBrowserRow {
                name: "Ride.wav".into(),
                ..Default::default()
            },
        ]));
        let target = ui.as_weak();
        ui.on_open_sample_browser(move |slot| {
            assert_eq!(slot, 0);
            target.unwrap().set_samp_preview_open(true);
        });
        let target = ui.as_weak();
        ui.on_select_sample_preview(move |index| target.unwrap().set_samp_preview_index(index));
        let assigns = Rc::new(Cell::new(0));
        let observed = assigns.clone();
        ui.on_assign_sample_preview(move || observed.set(observed.get() + 1));
        let target = ui.as_weak();
        ui.on_close_sample_browser(move || target.unwrap().set_samp_preview_open(false));
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        scroll_decks(&ui, -1000.);
        click(&ui, "Show sampler");
        slint::platform::update_timers_and_animations();
        click(&ui, "Browse samples for slot 1");
        let enabled = |label| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap()
                .accessible_enabled()
        };
        assert_eq!(enabled("Assign selected sample to slot"), Some(false));
        click(&ui, "Next sample");
        assert_eq!(ui.get_samp_preview_index(), 0);
        click(&ui, "Select sample Ride.wav");
        assert_eq!(ui.get_samp_preview_index(), 1);
        click(&ui, "Previous sample");
        assert_eq!(ui.get_samp_preview_index(), 0);
        assert_eq!(assigns.get(), 0);
        assert_eq!(enabled("Assign selected sample to slot"), Some(true));
        click(&ui, "Assign selected sample to slot");
        assert_eq!(assigns.get(), 1);
        click(&ui, "Close sample browser");
        assert!(ui.get_sampler_open() && !ui.get_samp_preview_open());
        click(&ui, "Browse samples for slot 1");
        slint::platform::update_timers_and_animations();
        tap_key(&ui, slint::platform::Key::Escape);
        assert!(ui.get_sampler_open());
        assert!(!ui.get_samp_preview_open());
        click(&ui, "Close sampler");
        slint::platform::update_timers_and_animations();
        assert!(!ui.get_samp_preview_open());
    }
}

#[test]
fn reference_piano_uses_the_selected_passage_and_requires_headphones_in_both_layouts() {
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_audio_enabled(true);
        ui.set_library_tab(4);
        ui.set_selected_track(7);
        ui.set_cover_label_editor(CoverLabelEditor {
            open: true,
            track_id: 7,
            key: "8A".into(),
            ..Default::default()
        });
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        let action = Rc::new(Cell::new(None));
        let received = action.clone();
        ui.on_audition_reference(move |id, key, start, chord| {
            assert_eq!((id, key.as_str(), start.as_str()), (7, "8A", "3.5"));
            received.set(Some(chord));
        });
        let element = |name| {
            ElementHandle::find_by_accessible_label(&ui, name)
                .next()
                .unwrap()
        };
        element("Passage start in seconds").set_accessible_value("3.5");
        assert_eq!(
            element("Audition reference root").accessible_enabled(),
            Some(false)
        );
        click(&ui, "Audition reference chord");
        assert_eq!(action.get(), None);
        ui.set_reference_route(true);
        click(&ui, "Audition reference root");
        assert_eq!(action.get(), Some(false));
        click(&ui, "Audition reference chord");
        assert_eq!(action.get(), Some(true));
        let stopped = Rc::new(Cell::new(false));
        let received = stopped.clone();
        ui.on_stop_reference(move || received.set(true));
        ui.set_reference_active(true);
        click(&ui, "Stop reference piano");
        assert!(stopped.get());
        let restored = Rc::new(Cell::new(0));
        let received = restored.clone();
        ui.on_reset_confirmed_key(move |id| received.set(id));
        click(&ui, "Restore analyzed key");
        assert_eq!(restored.get(), 7);
    }
}

#[test]
fn cover_label_editor_preserves_typed_values_and_cancels_on_track_change() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_library_tab(4);
    ui.set_selected_track(7);
    ui.show().unwrap();
    let target = ui.as_weak();
    ui.on_open_cover_labels(move || {
        target.unwrap().set_cover_label_editor(CoverLabelEditor {
            open: true,
            track_id: 7,
            key: "8A".into(),
            ..Default::default()
        })
    });
    click(&ui, "Key");
    click(&ui, "Edit confirmed cover labels");
    let control = |label| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .next()
            .unwrap()
    };
    control("Confirmed Camelot key").set_accessible_value("9B");
    control("Confirmed energy").set_accessible_value("11");
    let target = ui.as_weak();
    ui.on_save_cover_labels(move |id, key, energy| {
        assert_eq!((id, key.as_str(), energy.as_str()), (7, "9B", "11"));
        target.unwrap().set_cover_label_editor(CoverLabelEditor {
            open: true,
            track_id: id,
            key,
            energy,
            status: "Energy must be 1–10".into(),
        });
    });
    click(&ui, "Save cover labels");
    assert_eq!(
        control("Cover label status")
            .accessible_description()
            .as_deref(),
        Some("Energy must be 1–10")
    );
    assert_eq!(
        control("Confirmed energy").accessible_value().as_deref(),
        Some("11")
    );
    let target = ui.as_weak();
    ui.on_cancel_cover_labels(move || target.unwrap().set_cover_label_editor(Default::default()));
    ui.set_selected_track(8);
    assert_eq!(
        control("Save cover labels").accessible_enabled(),
        Some(false)
    );
    slint::platform::update_timers_and_animations();
    assert!(!ui.get_cover_label_editor().open);
}

#[test]
fn prepare_tempo_comparison_exposes_variants_and_protects_the_grid_in_both_layouts() {
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_library_tab(4);
        ui.set_selected_track(1);
        ui.set_audio_enabled(true);
        ui.window().set_size(slint::LogicalSize::new(850., 860.));
        ui.show().unwrap();
        let opened = Rc::new(Cell::new(false));
        let observed = opened.clone();
        ui.on_open_tempo_comparison(move || observed.set(true));
        click(&ui, "BPM & Cues");
        click(&ui, "Compare half and double tempo");
        assert!(opened.get());

        let mut comparison = TempoComparisonView {
            open: true,
            track_id: 1,
            slow_label: "85 BPM".into(),
            fast_label: "170 BPM".into(),
            can_toggle_lock: true,
            locked: true,
            status: "Grid locked".into(),
            anchor_label: "Anchor 1.000 s".into(),
            beats: Rc::new(slint::VecModel::from(vec![
                BeatLine {
                    downbeat: true,
                    ..Default::default()
                },
                BeatLine {
                    position: 0.5,
                    ..Default::default()
                },
            ]))
            .into(),
            ..Default::default()
        };
        ui.set_tempo_comparison(comparison.clone());
        let fast = Rc::new(Cell::new(None));
        let observed = fast.clone();
        ui.on_select_tempo_variant(move |value| observed.set(Some(value)));
        click(&ui, "Faster tempo interpretation");
        assert_eq!(fast.get(), Some(true));
        click(&ui, "Slower tempo interpretation");
        assert_eq!(fast.get(), Some(false));
        let apply_count = Rc::new(Cell::new(0));
        let observed = apply_count.clone();
        ui.on_apply_tempo_comparison(move || observed.set(observed.get() + 1));
        click(&ui, "Apply tempo interpretation");
        assert_eq!(apply_count.get(), 0);
        let lock = Rc::new(Cell::new(false));
        let observed = lock.clone();
        ui.on_toggle_tempo_grid_lock(move || observed.set(true));
        click(&ui, "Toggle tempo grid lock");
        assert!(lock.get());

        comparison.locked = false;
        comparison.can_apply = true;
        comparison.fast_label = "".into();
        ui.set_tempo_comparison(comparison);
        click(&ui, "Faster tempo interpretation");
        assert_eq!(fast.get(), Some(false));
        click(&ui, "Apply tempo interpretation");
        assert_eq!(apply_count.get(), 1);
        let beats = ElementHandle::find_by_accessible_label(&ui, "Tempo comparison beat marks")
            .next()
            .unwrap();
        assert_eq!(
            beats.accessible_description().as_deref(),
            Some("Anchor 1.000 s")
        );
        let mut marks = beats
            .query_descendants()
            .match_type_name("Rectangle")
            .find_all();
        marks.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
        assert_eq!(marks.len(), 2);
        assert!(marks[0].size().height > marks[1].size().height);
        assert!((marks[0].absolute_position().x - beats.absolute_position().x).abs() < 1.);
        let middle = beats.absolute_position().x + beats.size().width * 0.5;
        assert!((marks[1].absolute_position().x - middle).abs() <= 1.);
    }
}

#[test]
fn prepare_previews_close_when_the_user_leaves_the_workspace() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_view_mode(LayoutMode::Modern);
    ui.show().unwrap();
    let cancellations = Rc::new(Cell::new(0));
    let observed = cancellations.clone();
    let weak = ui.as_weak();
    ui.on_cancel_tempo_comparison(move || {
        observed.set(observed.get() + 1);
        weak.unwrap().set_tempo_comparison(Default::default());
    });
    for exit in 0..6 {
        ui.set_library_tab(4);
        ui.set_selected_track(1);
        ui.set_modern_library_open(true);
        slint::platform::update_timers_and_animations();
        ui.set_tempo_comparison(TempoComparisonView {
            open: true,
            track_id: 1,
            ..Default::default()
        });
        match exit {
            0 => click(&ui, "Cancel tempo comparison"),
            1 => ui.set_library_tab(0),
            2 => ui.set_modern_library_open(false),
            3 => ui.set_selected_track(2),
            4 => ui.invoke_menu_dispatch(MenuAction::Shortcuts),
            _ => ui.invoke_menu_dispatch(MenuAction::Settings),
        }
        slint::platform::update_timers_and_animations();
        assert_eq!(cancellations.get(), exit + 1);
        assert!(!ui.get_tempo_comparison().open);
        if exit == 4 {
            click(&ui, "Information schließen");
        }
    }
    click(&ui, "Back to decks");
    let weak = ui.as_weak();
    ui.on_close_cue_trim(move || weak.unwrap().set_cue_trim_open(false));
    ui.set_cue_trim_track(1);
    ui.set_cue_trim_open(true);
    slint::platform::update_timers_and_animations();
    assert!(ui.get_cue_trim_visible());
    ui.invoke_menu_dispatch(MenuAction::About);
    slint::platform::update_timers_and_animations();
    assert!(
        !ui.get_cue_trim_open(),
        "About must close the active preview"
    );
}

#[test]
fn settings_routes_preserve_playback_and_keep_live_shortcuts_out_of_setup() {
    use slint::platform::{Key, WindowEvent};
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.window().set_size(slint::LogicalSize::new(850., 860.));
    ui.set_left_loaded(true);
    ui.set_left_grid_active(true);
    ui.set_left_playing(true);
    ui.set_selected_track(9);
    let imported = Rc::new(Cell::new(false));
    let observed = imported.clone();
    ui.on_show_itunes(move || observed.set(true));
    let help_requests = Rc::new(Cell::new(0));
    let observed = help_requests.clone();
    ui.on_show_browser(move |help| {
        assert!(help);
        observed.set(observed.get() + 1);
    });
    let cues = Rc::new(Cell::new(0));
    let observed = cues.clone();
    ui.on_hold_hot_cue_left(move |_, _, _| observed.set(observed.get() + 1));
    ui.show().unwrap();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
    ] {
        ui.set_view_mode(mode);
        let dest = ElementHandle::find_by_accessible_label(&ui, "DECK B load track")
            .next()
            .unwrap()
            .absolute_position();
        assert_eq!(ui.invoke_external_drop_target(dest.x + 2., dest.y + 2.), 1);
        ui.invoke_menu_dispatch(MenuAction::Settings);
        click(&ui, "Settings: Decks");
        let loops = ElementHandle::find_by_accessible_label(&ui, "Deck A snap loops in settings")
            .next()
            .unwrap();
        assert!(loops.absolute_position().x + loops.size().width <= 850.);
        let before = ui.get_left_auto_loop_snap();
        loops.invoke_accessible_default_action();
        assert_eq!(ui.get_left_auto_loop_snap(), !before);
        assert_eq!(ui.invoke_external_drop_target(dest.x + 2., dest.y + 2.), -1);
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "1".into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "1".into() });
        assert_eq!(cues.get(), 0);
        click(&ui, "Settings: Audio");
        assert!(ui.get_audio_device_open());
        let audio_tab = ElementHandle::find_by_accessible_label(&ui, "Settings: Audio")
            .next()
            .unwrap();
        assert_eq!(
            audio_tab.accessible_description().as_deref(),
            Some("Ausgewählter Einstellungsbereich")
        );
        click(&ui, "Settings: Mixer");
        assert!(ui.get_monitor_open() && !ui.get_audio_device_open());
        click(&ui, "Settings: Controller");
        assert!(ui.get_usb_finder_open() && !ui.get_monitor_open());
        click(&ui, "Settings: Library & Ansicht");
        assert!(!ui.get_usb_finder_open());
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Performance layout")
                .next()
                .is_some()
        );
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        });
        assert_eq!(ui.invoke_external_drop_target(dest.x + 2., dest.y + 2.), 1);
        assert!(ui.get_left_playing());
        assert_eq!(ui.get_selected_track(), 9);
        let previous_help_requests = help_requests.get();
        click(&ui, "Hilfe");
        tap_key(&ui, Key::DownArrow);
        tap_key(&ui, Key::Return);
        if !cfg!(target_os = "windows") {
            assert!(ElementHandle::find_by_accessible_label(&ui, "Handbuch")
                .next()
                .is_some());
            click(&ui, "Information schließen");
        }
        assert_eq!(
            help_requests.get() - previous_help_requests,
            u32::from(cfg!(target_os = "windows")),
            "native help requests in {mode:?}"
        );
    }
    ui.set_library_tab(1);
    click(&ui, "Open iTunes Music XML library");
    assert!(imported.get());
    ui.hide().unwrap();
}

#[test]
fn layout_modes_preserve_deck_and_library_state_and_route_independently() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.set_left_title("A: supplied controller metadata".into());
    ui.set_right_title("B: supplied controller metadata".into());
    ui.set_left_position(23.5);
    ui.set_right_position(72.0);
    ui.set_left_pitch_percent(-3.0);
    ui.set_right_pitch_percent(6.0);
    ui.set_selected_track(17);
    ui.set_library_query("supplied query".into());
    ui.set_left_playing(true);
    ui.set_left_sync_active(true);
    ui.set_left_keylock(true);
    let a = Rc::new(Cell::new(0));
    let b = Rc::new(Cell::new(0));
    let count = a.clone();
    ui.on_toggle_left(move || count.set(count.get() + 1));
    let count = b.clone();
    ui.on_toggle_right(move || count.set(count.get() + 1));
    ui.show().unwrap();
    for _ in 0..3 {
        for (key, slots) in [("4", 4), ("2", 2)] {
            chord(&ui, &[slint::platform::Key::Alt], key, false);
            assert_eq!(ui.get_visible_layout_slots(), slots);
            assert_eq!(ui.get_supported_audio_deck_count(), 2);
            assert_eq!(ui.get_left_position(), 23.5);
            assert_eq!(ui.get_right_position(), 72.0);
            assert_eq!(ui.get_selected_track(), 17);
            assert_eq!(ui.get_library_query(), "supplied query");
            assert_eq!(ui.get_left_pitch_percent(), -3.0);
            assert_eq!(ui.get_right_pitch_percent(), 6.0);
            assert!(ui.get_left_playing());
            assert!(ui.get_left_sync_active());
            assert!(ui.get_left_keylock());
            assert_eq!(ui.get_right_title(), "B: supplied controller metadata");
            assert!(ui.get_deck_c_data().title.is_empty());
            assert!(ui.get_deck_d_data().title.is_empty());
        }
    }
    click(&ui, "DECK A play/pause");
    assert_eq!((a.get(), b.get()), (1, 0));
    click(&ui, "DECK B play/pause");
    assert_eq!((a.get(), b.get()), (1, 1));
    // Controls dispatch requests; they never optimistically change engine state.
    assert!(ui.get_left_playing());
    assert!(!ui.get_right_playing());
}

#[test]
fn production_layout_geometry_keeps_transport_and_waveforms_reachable() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_mc4000_connected(true);
    ui.show().unwrap();
    for (four, width, height) in [
        (false, 1280., 860.),
        (false, 850., 860.),
        (true, 850., 1020.),
    ] {
        ui.set_four_decks(four);
        ui.window().set_size(slint::LogicalSize::new(width, height));
        ui.set_deck_view_index(1);
        for label in [
            "DECK A play/pause",
            "DECK B play/pause",
            "Shared waveform area",
            "Track library area",
        ] {
            let item = ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap();
            let pos = item.absolute_position();
            let size = item.size();
            assert!(
                size.width > 0. && size.height > 0.,
                "{label} at {four}/{width}x{height}: position={pos:?}, size={size:?}"
            );
            assert!(pos.x >= 0. && pos.y >= 0., "{label}");
            assert!(pos.x + size.width <= width + 1., "{label} width");
            assert!(
                pos.y + size.height <= height + 1.,
                "{label} at {four}/{width}x{height}: position={pos:?}, size={size:?}"
            );
        }
        let wave = ElementHandle::find_by_accessible_label(&ui, "Shared waveform area")
            .next()
            .unwrap();
        for deck in ["DECK A", "DECK B"] {
            for suffix in [
                "virtual deck source time",
                "virtual deck BPM",
                "virtual deck pitch",
            ] {
                let label = format!("{deck} {suffix}");
                let item = ElementHandle::find_by_accessible_label(&ui, &label)
                    .next()
                    .unwrap();
                let pos = item.absolute_position();
                let size = item.size();
                assert!(
                    pos.y + size.height <= wave.absolute_position().y,
                    "{label} overlaps waveforms"
                );
            }
        }
    }
}

#[test]
fn narrow_performance_keeps_tempo_transport_and_library_actions_in_view() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_view_mode(LayoutMode::Performance);
    ui.set_modern_library_open(true);
    ui.set_audio_enabled(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.set_extra_rows(slint::ModelRc::from([
        ExtraMixerRow::default(),
        ExtraMixerRow::default(),
    ]));
    ui.set_left_platter_bpm("120.0".into());
    ui.set_right_platter_bpm("124.5".into());
    let caption = "Manual BPM: 120.0 / Current BPM: 124.5";
    ui.set_right_bpm_caption(caption.into());
    ui.set_section_status_left("Intro".into());
    ui.set_section_status_right("Outro".into());
    ui.set_section_mark_left(0.25);
    ui.set_section_mark_right(0.5);
    ui.show().unwrap();
    for (locale, library, deck, load, play, sync, quantize, actions) in [
        (
            "x-drdj-de",
            "Track-Bibliotheksbereich",
            "Deck",
            "Track laden",
            "PLAY",
            "SYNC",
            "QUANTIZE",
            [
                "Bibliothekssuche",
                "Bibliothekssuche löschen",
                "Automatische Cues, Vorhören und Titelauswahl",
                "Ausgewähltes in Deck A laden",
                "Ausgewähltes in Deck B laden",
            ],
        ),
        (
            "x-drdj-es",
            "Área de biblioteca de pistas",
            "Mesa",
            "cargar pista",
            "REPRODUCIR",
            "SINCRONIZAR",
            "CUANTIZAR",
            [
                "Búsqueda en la biblioteca",
                "Limpiar búsqueda de biblioteca",
                "Cues automáticos, preescucha y búsqueda",
                "Cargar seleccionado en el deck A",
                "Cargar seleccionado en el deck B",
            ],
        ),
        (
            "x-drdj-en",
            "Track library area",
            "Deck",
            "load track",
            "PLAY",
            "SYNC",
            "QUANTIZE",
            [
                "Library search",
                "Clear library search",
                "Automatic cues, headphone preview and matching",
                "Load selected into deck A",
                "Load selected into deck B",
            ],
        ),
    ] {
        slint::select_bundled_translation(locale).unwrap();
        for (width, height) in [(850., 600.), (1280., 860.)] {
            ui.window().set_size(slint::LogicalSize::new(width, height));
            for four in [false, true] {
                ui.set_four_decks(four);
                slint::platform::update_timers_and_animations();
                let find = |name: &str| {
                    ElementHandle::find_by_accessible_label(&ui, name)
                        .next()
                        .unwrap_or_else(|| panic!("missing {name}"))
                };
                let span = |e: &ElementHandle| {
                    let x = e.absolute_position().x;
                    let end = x + e.size().width;
                    assert!(
                        x >= 0. && end > x && end <= width + 1.,
                        "{:?} at {width}: {x}..{end}",
                        e.accessible_label()
                    );
                    (x, end)
                };
                let panel = find(library);
                let (left, right) = span(&panel);
                assert!(panel.size().height >= 244.);
                let mut last = left;
                for name in actions {
                    let item = find(name);
                    let (x, end) = span(&item);
                    assert!(
                        x >= last - 0.5 && end <= right + 1.,
                        "{name} at {width}: {x}..{end}"
                    );
                    assert!(item.absolute_position().y + item.size().height <= height);
                    last = end;
                }
                // Expose both deck pairs to Slint's visible-element search.
                // Keep the width unchanged when checking horizontal bounds.
                ui.window().set_size(slint::LogicalSize::new(width, 2100.));
                slint::platform::update_timers_and_animations();
                let decks = if four { "ABCD" } else { "AB" };
                for id in decks.chars() {
                    let tempo = find(&format!("{deck} {id} BPM"));
                    let (x, end) = span(&tempo);
                    assert!(end - x >= 65., "{id} BPM at {width}: {x}..{end}");
                    if id == 'B' {
                        assert_eq!(tempo.accessible_description().as_deref(), Some(caption));
                    }
                    span(&find(&format!("{} {id} {load}", deck.to_uppercase())));
                }
                for name in [play, sync, "KEYLOCK", quantize] {
                    let controls: Vec<_> = ElementHandle::find_by_accessible_label(&ui, name)
                        .filter(|item| {
                            item.accessible_role()
                                == Some(i_slint_backend_testing::AccessibleRole::Button)
                        })
                        .map(|e| span(&e))
                        .collect();
                    assert_eq!(controls.len(), decks.len(), "{name} at {width}");
                    for pair in controls.as_chunks::<2>().0 {
                        assert!(pair[0].1 <= pair[1].0, "{name} at {width}: {pair:?}");
                    }
                }
                ui.window().set_size(slint::LogicalSize::new(width, height));
            }
        }
    }
}

#[test]
fn performance_layout_stacks_waveforms_above_platter_free_decks() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.show().unwrap();
    chord(&ui, &[slint::platform::Key::Control], "3", false);
    assert_eq!(ui.get_view_mode(), LayoutMode::Performance);
    assert_eq!(ui.get_layout_index(), 2);
    let find = |label: &str| {
        let found: Vec<_> = ElementHandle::find_by_accessible_label(&ui, label).collect();
        assert_eq!(found.len(), 1, "unique visible {label}");
        found.into_iter().next().unwrap()
    };
    for width in [850., 1280.] {
        ui.window().set_size(slint::LogicalSize::new(width, 860.));
        for deck in ["A", "B"] {
            assert!(
                ElementHandle::find_by_accessible_label(
                    &ui,
                    &format!("Deck {deck} modern platter")
                )
                .next()
                .is_none(),
                "Performance shows no platter for {deck}"
            );
            let wave = find(&format!("Deck {deck} detail waveform"));
            let load = find(&format!("DECK {deck} load track"));
            let wave_bottom = wave.absolute_position().y + wave.size().height;
            assert!(
                wave.size().width > width * 0.9,
                "{deck} waveform spans the window at {width}"
            );
            assert!(
                wave_bottom <= load.absolute_position().y,
                "{deck} waveform above deck at {width}"
            );
            for label in [
                format!("DECK {deck} load track"),
                format!("Deck {deck} PFL"),
            ] {
                let item = find(&label);
                let pos = item.absolute_position();
                let size = item.size();
                assert!(size.width > 0. && size.height > 0., "{label}");
                assert!(
                    pos.x >= 0. && pos.x + size.width <= width + 1.,
                    "{label} x at {width}"
                );
                assert!(
                    pos.y >= 0. && pos.y + size.height <= 861.,
                    "{label} y at {width}"
                );
            }
        }
        assert_eq!(
            ElementHandle::find_by_accessible_label(&ui, "Crossfader").count(),
            1
        );
    }
    let actions = Rc::new(std::cell::RefCell::new(Vec::new()));
    let observed = actions.clone();
    ui.on_modern_action(move |deck, action| observed.borrow_mut().push((deck, action)));
    click(&ui, "DECK B load track");
    assert_eq!(actions.borrow().as_slice(), &[(1, DeckAction::Load)]);
    chord(&ui, &[slint::platform::Key::Control], "1", false);
    assert_eq!(ui.get_view_mode(), LayoutMode::Classic);
}

#[test]
fn unconnected_extra_slots_disable_load_and_editors_stay_reachable() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_four_decks(true);
    ui.set_audio_enabled(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.show().unwrap();
    for deck in ["DECK C", "DECK D"] {
        assert!(
            ElementHandle::find_by_accessible_label(&ui, &format!("{deck} play/pause"))
                .next()
                .is_none()
        );
        let load = ElementHandle::find_by_accessible_label(&ui, &format!("{deck} load track"))
            .next()
            .expect("existing deck load button");
        assert_eq!(load.accessible_enabled(), Some(false));
    }
    // Traverse the real tools action, including the new cue-editor page.
    for _ in 0..5 {
        click(&ui, "DECK A deck tools panel");
    }
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "DECK A edit hot cue")
            .next()
            .is_some()
    );
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "DECK A stutter")
            .next()
            .is_some()
    );
    ui.set_left_cue_editing(true);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "DECK A cue name")
            .next()
            .is_some()
    );
    ui.invoke_menu_dispatch(MenuAction::TwoDecks);
    assert_eq!(ui.get_visible_layout_slots(), 2);
    assert!(ui.get_left_cue_editing());
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "DECK A cue name")
            .next()
            .is_some()
    );
}

#[test]
fn modern_platter_accessible_data_binding() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.set_four_decks(true);
    ui.set_view_mode(LayoutMode::Modern);
    ui.show().unwrap();
    ui.set_left_platter_bpm("128.4".into());
    ui.set_right_platter_bpm("120.2".into());
    ui.set_left_platter_time("03:24".into());
    ui.set_right_platter_time("02:50".into());
    ui.set_left_platter_angle(45.0);
    ui.set_right_platter_angle(-30.0);
    ui.set_left_pitch_percent(5.5);
    ui.set_right_pitch_percent(-2.3);
    ui.set_left_position(25.0);
    ui.set_right_position(75.0);
    ui.set_left_playing(true);
    ui.set_right_playing(false);
    let a = ElementHandle::find_by_accessible_label(&ui, "Deck A modern platter").next();
    let b = ElementHandle::find_by_accessible_label(&ui, "Deck B modern platter").next();
    assert!(a.is_some(), "A");
    assert!(b.is_some(), "B");
    if let Some(ref item) = a {
        let desc = item.accessible_description().unwrap_or_default();
        let desc: &str = desc.as_str();
        assert!(desc.contains("128.4"), "A bpm");
        assert!(desc.contains("03:24"), "A time");
        assert!(desc.contains("pitch +5.5%"), "A pitch");
        assert!(desc.contains("25%"), "A pos");
        assert!(desc.contains("45"), "A angle");
        assert!(desc.contains("Playing"), "A play");
    }
    if let Some(ref item) = b {
        let desc = item.accessible_description().unwrap_or_default();
        let desc: &str = desc.as_str();
        assert!(desc.contains("120.2"), "B bpm");
        assert!(desc.contains("02:50"), "B time");
        assert!(desc.contains("-2.3%"), "B pitch");
        assert!(desc.contains("75%"), "B pos");
        assert!(desc.contains("-30"), "B angle");
        assert!(desc.contains("Paused"), "B paused");
    }
    ui.set_left_playing(false);
    if let Some(ref item) = a {
        let desc = item.accessible_description().unwrap_or_default();
        let desc: &str = desc.as_str();
        assert!(desc.contains("Paused"), "pause");
    }

    // Scroll to the second pair while the library stays pinned.
    scroll_decks(&ui, -510.);
    let c_item = ElementHandle::find_by_accessible_label(&ui, "Deck C modern platter").next();
    let d_item = ElementHandle::find_by_accessible_label(&ui, "Deck D modern platter").next();
    assert!(c_item.is_some(), "C platter exists in four-decks");
    assert!(d_item.is_some(), "D platter exists in four-decks");
}

#[test]
fn modern_scratch_releases_on_right_button_up_and_focus_loss() {
    use slint::platform::{PointerEventButton, WindowEvent};
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.set_audio_enabled(true);
    ui.set_left_loaded(true);
    ui.set_right_loaded(true);
    ui.set_view_mode(LayoutMode::Modern);
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));

    let begin_count = Rc::new(Cell::new(0));
    let release_count = Rc::new(Cell::new(0));
    let begin_count_r = begin_count.clone();
    let release_count_r = release_count.clone();
    ui.on_virtual_platter_pointer(move |_deck: i32, action: i32, _x: f32, _y: f32| {
        if action == 0 {
            begin_count_r.set(begin_count_r.get() + 1);
        } else if action == 2 {
            release_count_r.set(release_count_r.get() + 1);
        }
    });

    let platter_a = ElementHandle::find_by_accessible_label(&ui, "Deck A modern platter")
        .next()
        .expect("Deck A modern platter exists");
    let origin = platter_a.absolute_position();
    let size = platter_a.size();
    let center =
        slint::LogicalPosition::new(origin.x + size.width / 2.0, origin.y + size.height / 2.0);
    assert_eq!(begin_count.get(), 0);
    assert_eq!(release_count.get(), 0);

    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: center,
        button: PointerEventButton::Left,
    });
    assert_eq!(begin_count.get(), 1, "begin on left-button down");

    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: center,
        button: PointerEventButton::Right,
    });
    assert_eq!(release_count.get(), 1, "release on right-button up");
    assert_eq!(begin_count.get(), 1, "no double begin");

    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: center,
        button: PointerEventButton::Left,
    });
    assert_eq!(begin_count.get(), 2, "second begin");
    assert_eq!(release_count.get(), 1, "still waiting for release");

    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    assert_eq!(release_count.get(), 2, "release on focus loss");
    assert_eq!(begin_count.get(), 2, "no double begin on second attempt");
}

#[test]
fn mixer_faders_handle_pointer_keyboard_and_background_loading() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};

    i_slint_backend_testing::init_no_event_loop();
    for mode in [LayoutMode::Modern, LayoutMode::Performance] {
        let ui = AppWindow::new().unwrap();
        ui.set_view_mode(mode);
        ui.set_audio_enabled(true);
        ui.set_left_loaded(true);
        ui.set_left_playing(true);
        ui.show().unwrap();
        ui.window().set_size(slint::LogicalSize::new(1280., 900.));
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));

        let cross = ElementHandle::find_by_accessible_label(&ui, "Crossfader")
            .next()
            .expect("crossfader");
        let mut channels: Vec<_> =
            ElementHandle::find_by_accessible_label(&ui, "Channel volume").collect();
        channels.sort_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x));
        let [left, right] = channels.as_slice() else {
            panic!("expected two channel faders");
        };

        ui.set_channel_a(0.);
        ui.set_channel_b(0.);
        ui.set_crossfader(0.);
        for (fader, vertical, mixer_value) in [
            (
                left,
                true,
                AppWindow::get_channel_a as fn(&AppWindow) -> f32,
            ),
            (right, true, AppWindow::get_channel_b),
            (&cross, false, AppWindow::get_crossfader),
        ] {
            if !vertical {
                ui.set_right_busy(true);
                ui.set_loading(true);
            }
            let origin = fader.absolute_position();
            let size = fader.size();
            let thumb_center = |value: f32| {
                let (x, y) = if vertical {
                    (size.width / 2., 9. + (1. - value) * (size.height - 18.))
                } else {
                    (9. + value * (size.width - 18.), size.height / 2.)
                };
                slint::LogicalPosition::new(origin.x + x, origin.y + y)
            };
            let assert_value = |expected: f32| {
                let actual = mixer_value(&ui);
                assert!(
                    (actual - expected).abs() < 0.0001,
                    "{mode:?} at {origin:?}: expected {expected}, got {actual}"
                );
            };

            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: thumb_center(0.),
                button: PointerEventButton::Left,
            });
            assert_value(0.);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: thumb_center(0.75),
            });
            assert_value(0.75);
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: thumb_center(0.75),
                button: PointerEventButton::Left,
            });

            // Moving a thumb grabbed off centre must preserve that grab offset.
            let grabbed_at = |value| {
                let mut position = thumb_center(value);
                if vertical {
                    position.y += 5.;
                } else {
                    position.x += 5.;
                }
                position
            };
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: grabbed_at(0.75),
                button: PointerEventButton::Left,
            });
            assert_value(0.75);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: grabbed_at(0.5),
            });
            assert_value(0.5);
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: grabbed_at(0.5),
                button: PointerEventButton::Left,
            });

            tap_key(&ui, Key::Tab);
            chord(&ui, &[Key::Shift], Key::Tab, false);
            tap_key(
                &ui,
                if vertical {
                    Key::UpArrow
                } else {
                    Key::RightArrow
                },
            );
            assert_value(0.51);
            if !vertical {
                ui.set_audio_enabled(false);
                fader.set_accessible_value("0.2");
                assert_value(0.51);
            }
        }
    }
}

#[test]
fn escape_dismisses_each_centered_panel_from_the_keyboard() {
    use slint::platform::Key;
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    ui.set_audio_enabled(true);
    let creates = Rc::new(Cell::new(0));
    let observed = creates.clone();
    ui.on_new_crate(move || observed.set(observed.get() + 1));
    ElementHandle::find_by_accessible_label(&ui, "Configure track columns")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    slint::platform::update_timers_and_animations();
    chord(&ui, &[Key::Control], "n", false);
    assert_eq!(creates.get(), 0);
    tap_key(&ui, Key::Escape);
    slint::platform::update_timers_and_animations();
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Close track columns")
            .next()
            .is_none()
    );
    let weak = ui.as_weak();
    ui.on_cancel_crate_dialog(move || weak.unwrap().set_crate_editor_open(false));
    let weak = ui.as_weak();
    ui.on_cancel_import_review(move || weak.unwrap().set_import_review_open(false));
    ui.invoke_focus_library_tracks();
    ui.set_crate_editor_open(true);
    slint::platform::update_timers_and_animations();
    tap_key(&ui, Key::Escape);
    assert!(!ui.get_crate_editor_open());
    ui.set_import_review_open(true);
    slint::platform::update_timers_and_animations();
    tap_key(&ui, Key::Escape);
    assert!(!ui.get_import_review_open());
    ui.set_sampler_open(true);
    slint::platform::update_timers_and_animations();
    tap_key(&ui, Key::Escape);
    assert!(!ui.get_sampler_open());
}

#[test]
fn prepare_keeps_decks_in_place_and_scrolls_tools_and_tracks_independently() {
    i_slint_backend_testing::init_no_event_loop();
    for (width, height, mode) in [
        (850., 600., LayoutMode::Classic),
        (1280., 720., LayoutMode::Modern),
        (1920., 1080., LayoutMode::Performance),
        (1920., 1032., LayoutMode::Classic),
    ] {
        let ui = AppWindow::new().unwrap();
        message_text::wire(&ui);
        ui.set_view_mode(mode);
        ui.set_audio_enabled(true);
        ui.set_library_has_analysis_targets(true);
        ui.set_library_has_available_tracks(true);
        ui.set_selected_track(1);
        ui.set_analysis_title("Memorias".into());
        ui.set_analysis_marked_count(2);
        ui.set_library_query("Memorias".into());
        ui.set_left_playing(true);
        ui.set_library_rows(
            Rc::new(slint::VecModel::from(
                (1..=60)
                    .map(|id| LibraryRow {
                        id,
                        name: format!("Memorias {id}").into(),
                        artist: "Orquesta Azul".into(),
                        available: true,
                        analysis_marked: id == 2 || id == 4,
                        analysis_status: "Analyzed".into(),
                        bpm: "124".into(),
                        key: "8A".into(),
                        prepare_duration: "04:15".into(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            ))
            .into(),
        );
        let columns = [
            (0, "Title", 240.),
            (3, "Artist", 180.),
            (7, "BPM", 75.),
            (8, "Key", 75.),
            (5, "Duration", 100.),
            (10, "Analysis", 150.),
            (2, "Path", 1300.),
        ];
        ui.set_table_width(columns.iter().map(|c| c.2).sum());
        ui.set_table_columns(
            Rc::new(slint::VecModel::from(
                columns
                    .map(|(id, title, width)| TableColumn {
                        id,
                        title: title.into(),
                        sort_label: title.into(),
                        width,
                        visible: true,
                    })
                    .to_vec(),
            ))
            .into(),
        );
        let weak = ui.as_weak();
        ui.on_library_tab_selected(move |tab| weak.unwrap().set_library_tab(tab));
        let hits = Rc::new(Cell::new(0));
        let h = hits.clone();
        ui.on_toggle_left(move || h.set(h.get() + 1));
        ui.window().set_size(slint::LogicalSize::new(width, height));
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let find = |label: &str| {
            ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap_or_else(|| panic!("missing {label} at {width}"))
        };
        let geometry = |label: &str| {
            let item = find(label);
            (item.absolute_position(), item.size())
        };
        let library = geometry("Track library area");
        let deck = if mode == LayoutMode::Classic {
            "DECK A play/pause"
        } else {
            "Deck A BPM"
        };
        let transport = geometry(deck);
        let waveform = (height == 1032.).then(|| geometry("Shared waveform area"));
        click(&ui, "Prepare library tab");
        slint::platform::update_timers_and_animations();
        assert_eq!(geometry("Track library area"), library);
        assert_eq!(geometry(deck), transport);
        if let Some(waveform) = waveform {
            assert_eq!(geometry("Shared waveform area"), waveform);
        }
        let search = find("Library search");
        let clear = find("Clear library search");
        assert_eq!(search.size().height, clear.size().height);
        assert!((search.absolute_position().y - clear.absolute_position().y).abs() < 1.);
        let list = find("Track list");
        assert!(
            list.size().height >= if library.1.height >= 285. { 112. } else { 56. },
            "{width}: {:?}",
            list.size()
        );
        assert!(list.absolute_position().y + list.size().height <= height);
        assert!(list.absolute_position().x + list.size().width <= width);
        let mark = find("Mark Memorias 1 for batch analysis");
        let x = mark.absolute_position().x;
        assert!(
            mark.absolute_position().y + mark.size().height
                <= find("Library track 2").absolute_position().y + 0.5
        );
        let open_height = list.size().height;
        click(&ui, "Hide tools");
        assert!(list.size().height >= open_height + 2. * 28.);
        assert_eq!(geometry("Track library area"), library);
        click(&ui, "Show tools");
        assert_eq!(list.size().height, open_height);
        click(&ui, "Details");
        assert!(find("Library track 1").size().height >= 48.);
        click(&ui, "Details");
        assert_eq!(find("Library track 1").size().height, 28.);
        click(&ui, "Scroll track columns right");
        assert!(ui.get_table_scroll_x() < 0.);
        assert!(
            (x - find("Mark Memorias 1 for batch analysis")
                .absolute_position()
                .x)
                .abs()
                < 1.
        );
        click(&ui, "BPM & Cues");
        find("Manual BPM");
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Re-analyze selected track")
                .next()
                .is_none()
        );
        click(&ui, "Analysis");
        find("Re-analyze selected track");
        // A long analysis must scroll independently of the track viewport.
        ui.set_analysis_summary("Long analysis report\n".repeat(32).into());
        slint::platform::update_timers_and_animations();
        let tools = find("Prepare tools");
        let before = find("Prepare analysis results").absolute_position().y;
        let list_y = list.absolute_position().y;
        ui.window()
            .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                position: slint::LogicalPosition::new(
                    tools.absolute_position().x + 20.,
                    tools.absolute_position().y + 35.,
                ),
                delta_x: 0.,
                delta_y: -64.,
            });
        i_slint_backend_testing::testing_backend::mock_elapsed_time(100);
        assert!(find("Prepare analysis results").absolute_position().y < before);
        assert_eq!(list.absolute_position().y, list_y);
        assert_eq!(ui.get_library_scroll_y(), 0.);
        ui.invoke_library_scroll_page(true);
        assert!(ui.get_library_scroll_y() < 0.);
        click(&ui, "Library library tab");
        assert_eq!(geometry(deck), transport);
        assert_eq!(ui.get_library_tab(), 0);
        assert_eq!(ui.get_selected_track(), 1);
        assert_eq!(ui.get_analysis_marked_count(), 2);
        assert_eq!(ui.get_library_query(), "Memorias");
        assert!(ui.get_left_playing());
        assert_eq!(hits.get(), 0);
    }
}

#[test]
fn live_queue_fits_lower_library_and_preserves_decks() {
    i_slint_backend_testing::init_no_event_loop();
    for (width, height, mode, locale, tab, preview) in [
        (
            850.,
            600.,
            LayoutMode::Classic,
            "x-drdj-es",
            "Cola pestaña de biblioteca",
            "Vista previa",
        ),
        (
            1280.,
            720.,
            LayoutMode::Modern,
            "x-drdj-en",
            "Queue library tab",
            "Set preview",
        ),
        (
            1920.,
            1032.,
            LayoutMode::Modern,
            "x-drdj-de",
            "Warteschlange Bibliothek-Tab",
            "Set-Vorschau",
        ),
        (
            1920.,
            1032.,
            LayoutMode::Classic,
            "x-drdj-de",
            "Warteschlange Bibliothek-Tab",
            "Set-Vorschau",
        ),
    ] {
        let ui = AppWindow::new().unwrap();
        message_text::wire(&ui);
        slint::select_bundled_translation(locale).unwrap();
        ui.set_view_mode(mode);
        ui.set_audio_enabled(true);
        ui.set_left_playing(true);
        ui.set_library_query("Soul".into());
        ui.set_library_tab(4);
        let weak = ui.as_weak();
        ui.on_library_tab_selected(move |tab| weak.unwrap().set_library_tab(tab));
        let p = ui.planning_dialog();
        p.set_auto_play(true);
        p.set_auto_play_seconds(10);
        p.set_auto_active(true);
        p.set_auto_index(7);
        p.set_auto_next_index(-1);
        p.set_queue_name("01 – Ankommen mit Soul".into());
        let next = "02 – Der erste Groove";
        p.set_queue_pending(next.into());
        p.set_queue_sets(slint::ModelRc::new(slint::VecModel::from(
            vec![next.into()],
        )));
        p.set_queue_selection(0);
        let tracks = |items: &[&str]| {
            slint::ModelRc::new(slint::VecModel::from(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, title)| slint::SharedString::from(format!("{}. {title}", i + 1)))
                    .collect::<Vec<_>>(),
            ))
        };
        p.set_auto_order(tracks(&[
            "Sade – Smooth Operator",
            "Bill Withers – Lovely Day",
            "Al Green – Let's Stay Together",
            "Marvin Gaye – What's Going On",
            "Stevie Wonder – As",
            "Aretha Franklin – Respect",
            "Chris Rea – Josephine",
            "Dave Stewart & Candy Dulfer – Lily Was Here",
        ]));
        p.set_queue_preview(tracks(&[
            "Fugees – Killing Me Softly",
            "Shanice – I Love Your Smile",
            "Soul II Soul – Back To Life",
            "Jamiroquai – Virtual Insanity",
            "Chic – Good Times",
        ]));
        ui.window().set_size(slint::LogicalSize::new(width, height));
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let geometry = |label: &str| {
            let item = ElementHandle::find_by_accessible_label(&ui, label)
                .next()
                .unwrap_or_else(|| panic!("missing {label} at {width}"));
            (item.absolute_position(), item.size())
        };
        let header = geometry(tab);
        assert!(header.0.x + header.1.width <= width);
        click(&ui, tab);
        slint::platform::update_timers_and_animations();
        assert_eq!(ui.get_library_tab(), 6);
        assert_eq!(geometry(tab).0, header.0);
        let (fade, take_over) = match locale {
            "x-drdj-es" => ("Mezclar ahora", "Tomar control"),
            "x-drdj-de" => ("Jetzt überblenden", "Übernehmen"),
            _ => ("Fade now", "Take over"),
        };
        let (at, size) = geometry(fade);
        assert!(at.x >= 0. && size.width > 0. && size.height > 0.);
        // The global mixer also has a Take over button. Check the queue row.
        assert!(
            ElementHandle::find_by_accessible_label(&ui, take_over).any(|button| {
                let other = button.absolute_position();
                other.y == at.y
                    && other.x >= at.x + size.width
                    && other.x + button.size().width <= width
            })
        );
        let captured = Rc::new(Cell::new(None));
        let action = captured.clone();
        p.on_auto_action(move |op, index| action.set(Some((op, index))));
        click(&ui, fade);
        assert_eq!(captured.get(), None);
        p.set_auto_ready(true);
        click(&ui, fade);
        assert_eq!(captured.take(), Some((2, 0)));
        p.set_auto_ready(false);
        click(&ui, fade);
        assert_eq!(captured.get(), None);
        let list = geometry(preview);
        assert!(
            list.1.height >= 23. && list.0.y + list.1.height <= height + 1.,
            "{width}: {list:?}"
        );
        assert_eq!(ui.get_library_query(), "Soul");
        assert!(ui.get_left_playing());
        ui.invoke_library_tab_selected(4);
        assert_eq!(p.get_auto_index(), 7);
        assert_eq!(p.get_queue_pending(), next);
        ui.hide().unwrap();
    }
}

#[test]
fn fluid_bar_jump_fits_both_headers_at_compact_and_roomy_widths() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    slint::select_bundled_translation("x-drdj-en").unwrap();
    ui.invoke_menu_dispatch(MenuAction::Fluid);
    ui.show().unwrap();
    for width in [850., 1366., 1920.] {
        ui.window().set_size(slint::LogicalSize::new(width, 960.));
        for mode in [MenuAction::TwoDecks, MenuAction::FourSlots] {
            ui.invoke_menu_dispatch(mode);
            ui.set_section_mark_left(0.5);
            ui.set_section_status_left("Armed for next bar".into());
            slint::platform::update_timers_and_animations();
            for (deck, start) in [("A", 0.), ("B", width / 2.)] {
                let label = format!("Deck {deck} choose next-bar jump target");
                let button = ElementHandle::find_by_accessible_label(&ui, &label)
                    .find(|e| e.size().width > 0. && e.size().height > 0.)
                    .unwrap_or_else(|| panic!("missing {label} at {width} {mode:?}"));
                let pos = button.absolute_position();
                assert!(
                    pos.x >= start && pos.x + button.size().width <= start + width / 2.,
                    "{label} at {width} {mode:?} {pos:?}"
                );
            }
        }
    }
}

#[test]
fn fluid_round_trip_preserves_selection_mixer_and_deck_count() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    assert_eq!(ui.get_layout_index(), 0);
    ui.set_selected_track(42);
    ui.set_channel_a(0.75);
    ui.set_crossfader(0.25);
    for (count, four) in [(MenuAction::TwoDecks, false), (MenuAction::FourSlots, true)] {
        ui.invoke_menu_dispatch(count);
        for (index, action) in [
            MenuAction::Classic,
            MenuAction::Modern,
            MenuAction::Performance,
        ]
        .into_iter()
        .enumerate()
        {
            ui.invoke_menu_dispatch(action);
            ui.invoke_menu_dispatch(MenuAction::Fluid);
            assert_eq!(ui.get_layout_index(), 3);
            assert_eq!(ui.get_four_decks(), four);
            ui.invoke_menu_dispatch(action);
            assert_eq!(ui.get_layout_index(), index as i32);
            assert_eq!(ui.get_four_decks(), four);
            assert_eq!(ui.get_selected_track(), 42);
            assert_eq!(ui.get_channel_a(), 0.75);
            assert_eq!(ui.get_crossfader(), 0.25);
        }
    }
}

#[test]
fn fluid_extra_hot_cues_are_one_shot_across_layout_changes() {
    use std::cell::RefCell;
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    ui.on_performance_pad(move |deck, mode, slot, held| {
        sink.borrow_mut().push((deck, mode, slot, held));
    });
    ui.invoke_menu_dispatch(MenuAction::FourSlots);
    for deck in [2, 3] {
        ui.invoke_menu_dispatch(MenuAction::Fluid);
        ui.invoke_modern_hold_started(deck, HoldAction::HotCue, 1);
        ui.invoke_menu_dispatch(MenuAction::Classic);
        ui.invoke_modern_hold_canceled(deck, HoldAction::HotCue, 1);
    }
    assert_eq!(&*events.borrow(), &[(2, 0, 1, true), (3, 0, 1, true)]);
}

#[test]
fn crate_autoplay_footer_is_fixed_and_ignores_held_keys() {
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    i_slint_backend_testing::init_no_event_loop();
    for mode in [
        LayoutMode::Classic,
        LayoutMode::Modern,
        LayoutMode::Performance,
        LayoutMode::Fluid,
    ] {
        for decks in [MenuAction::TwoDecks, MenuAction::FourSlots] {
            let ui = AppWindow::new().unwrap();
            message_text::wire(&ui);
            slint::select_bundled_translation("x-drdj-en").unwrap();
            ui.set_audio_enabled(true);
            ui.invoke_menu_dispatch(decks);
            ui.set_view_mode(mode);
            ui.set_selected_crate(1);
            let panel = ui.planning_dialog();
            panel.set_crate_count(24);
            let events = Rc::new(Cell::new((0, 0)));
            let capture = events.clone();
            panel.on_auto_action(move |op, _| capture.set((op, capture.get().1 + 1)));
            ui.window().set_size(slint::LogicalSize::new(850., 860.));
            ui.show().unwrap();
            slint::platform::update_timers_and_animations();
            let button = |label: &str| {
                ElementHandle::find_by_accessible_label(&ui, label)
                    .find(|e| {
                        e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
                    })
                    .unwrap_or_else(|| panic!("missing {label} in {mode:?}"))
            };
            let start = button("Auto Play");
            let pos = start.absolute_position();
            assert!(
                pos.x < 50. && pos.y > 0. && pos.y + start.size().height <= 860.,
                "{mode:?} {pos:?}"
            );
            start.invoke_accessible_default_action();
            assert_eq!(events.get(), (11, 1));
            panel.set_crate_active(true);
            panel.set_auto_active(true);
            panel.set_queue_name("Party".into());
            slint::platform::update_timers_and_animations();
            let pause = button("Pause");
            let at = pause.absolute_position();
            assert_eq!(pos, at);
            assert!(
                ElementHandle::find_by_accessible_label(&ui, "Take over").any(|e| e
                    .absolute_position()
                    .y
                    == at.y
                    && e.absolute_position().x + e.size().width <= 850.)
            );
            let position = slint::LogicalPosition::new(at.x + 8., at.y + 8.);
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            });
            assert_eq!(events.get(), (12, 2));
            chord(&ui, &[], Key::Return, true);
            assert_eq!(events.get(), (12, 3));
            chord(&ui, &[], " ", true);
            assert_eq!(events.get(), (12, 4));
            ui.hide().unwrap();
        }
    }
}
