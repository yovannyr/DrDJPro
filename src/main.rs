#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use slint::{ModelRc, Timer, TimerMode, VecModel};
use std::{rc::Rc, time::Duration};

mod assistant_ui;
mod audio;
mod audio_analyzer;
mod audio_devices;
mod audio_formats;
mod audio_identity;
mod beatgrid;
mod broadcast;
mod cancellation;
mod chord_passage;
mod chord_timing;
mod clip_export;
mod controller;
mod cover_art;
mod cover_cache;
mod crate_order;
mod crates;
mod cue_bus;
mod deck_render;
mod delay_fx;
mod desktop_updates;
#[cfg(feature = "dvs-xwax")]
mod dvs_ui;
#[cfg(any(target_os = "windows", test))]
mod external_drop;
mod fx_chain;
mod fx_timing;
mod hot_cues;
#[cfg(feature = "ml-import")]
mod import_inference;
mod itunes_ui;
mod legacy_catalog;
mod library;
mod library_perf;
mod library_store;
mod live_remix;
mod local_harmony;
mod local_playlist;
mod looping;
mod mc4000;
mod media_input;
mod midi_file;
mod midi_scene;
mod midi_wake;
mod mixer_dsp;
#[cfg(windows)]
mod native_dialog_position;
mod opus_audio;
mod output_preferences;
mod output_routing;
mod pad_mode;
mod peak_meter;
mod phase_sync;
mod pitch_control;
mod playback;
mod playback_speed;
mod playlist_export;
mod portable_set;
mod preferences;
mod recording;
mod render_bus;
mod sampler;
mod saved_loops;
mod scene_bridge;
mod scene_transcription;
mod set_planner;
mod set_timeline;
mod source_monitor;
mod startup_layout;
mod stem_control;
mod stem_diagnostics;
mod sync_control;
mod table_columns;
mod tempo;
#[cfg(test)]
mod test_support;
mod track_metadata;
mod track_structure;
mod transport;
mod video_media;
mod waveform;
mod waveform_color;
mod waveform_layers;

use drdjpro_ui_spike::*;

/// Apply the desktop launch layout before wiring controllers or showing the
/// window. The View menu remains free to change it during the session.
fn desktop_window() -> Result<AppWindow, slint::PlatformError> {
    let ui = AppWindow::new()?;
    ui.set_view_mode(LayoutMode::Fluid);
    Ok(ui)
}

fn main() -> Result<(), slint::PlatformError> {
    #[cfg(all(windows, feature = "projectm"))]
    if drdj_projectm::run_if_helper() {
        return Ok(());
    }
    // Internal monitor/probe modes are dispatched before any UI/audio creation.
    if let Some(result) = crash_handler::internal_mode() {
        if let Err(error) = result {
            eprintln!("Crash subsystem failed: {error}");
            std::process::exit(70);
        }
        return Ok(());
    }
    if let Some(result) = stem_diagnostics::dispatch() {
        match result {
            Ok(report) => println!("{report}"),
            Err(error) => {
                eprintln!("Stem check failed: {error}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    #[cfg(feature = "ml-import")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--stem-mix")) {
        if let Err(e) = prepared_stems::mix_command(std::env::args_os().skip(2)) {
            eprintln!("Stem mix failed: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--analyze") {
        let Some(path) = std::env::args().nth(2) else {
            eprintln!("Usage: drdjpro-ui-spike --analyze <music.mp3|music.wav>");
            std::process::exit(2);
        };
        match audio::analyze_file(std::path::Path::new(&path)) {
            Ok(info) => {
                println!(
                    "rate={} Hz, channels={}, frames={}, duration={:.3}s, peak={:.4}, rms={:.4}",
                    info.sample_rate,
                    info.channels,
                    info.frames,
                    info.duration_seconds(),
                    info.peak,
                    info.rms
                );
                return Ok(());
            }
            Err(err) => {
                eprintln!("Could not decode {path}: {err}");
                std::process::exit(1);
            }
        }
    }
    if std::env::args().nth(1).as_deref() == Some("--play") {
        let Some(path) = std::env::args().nth(2) else {
            eprintln!("Usage: drdjpro-ui-spike --play <music.mp3|music.wav>");
            std::process::exit(2);
        };
        if let Err(err) = playback::play_file(std::path::Path::new(&path)) {
            eprintln!("Audio playback failed: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--mix") {
        let args: Vec<_> = std::env::args().collect();
        if args.len() != 4 {
            eprintln!("Usage: drdjpro-ui-spike --mix <deck-a.mp3> <deck-b.mp3>");
            std::process::exit(2);
        }
        if let Err(err) = playback::mix_files(
            std::path::Path::new(&args[2]),
            std::path::Path::new(&args[3]),
        ) {
            eprintln!("Audio mixing failed: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let gui_tracks = if std::env::args().nth(1).as_deref() == Some("--gui") {
        let args: Vec<_> = std::env::args().collect();
        if args.len() != 2 && args.len() != 4 {
            eprintln!("Usage: drdjpro-ui-spike --gui [<deck-a.mp3> <deck-b.mp3>]");
            std::process::exit(2);
        }
        if args.len() == 4 {
            Some((args[2].clone(), args[3].clone()))
        } else {
            None
        }
    } else {
        None
    };
    if std::env::var_os("DRDJ_LIBRARY_PERF_PATH").is_some()
        && std::env::args().nth(1).as_deref() == Some("--demo")
    {
        return Err(slint::PlatformError::Other(
            "Library performance measurement requires real audio, not --demo".into(),
        ));
    }
    let performance_output =
        library_perf::ReportFile::from_env().map_err(slint::PlatformError::Other)?;
    // Normal GUI/demo launches own capture before audio initialization. Internal
    // helpers and console decoder/playback commands have already returned above.
    let crash_startup = crash_handler::CrashStartup::start();
    let mut startup_audio_warning = String::new();
    let audio_engine = if std::env::args().nth(1).as_deref() != Some("--demo") {
        let startup = match library_store::default_path()
            .and_then(|path| library_store::read_startup_audio(&path))
        {
            Ok(value) => value,
            Err(error) => {
                startup_audio_warning =
                    format!("Startup preference unavailable: {error}; system default requested");
                Default::default()
            }
        };
        let opened =
            audio_devices::open_preferred(&startup, playback::DualDeckEngine::open_selected).map(
                |(engine, warning)| {
                    if let Some(warning) = warning {
                        startup_audio_warning = warning;
                    }
                    engine
                },
            );
        let engine = match opened {
            Ok(engine) => engine,
            Err(err) => {
                eprintln!("Cannot open default audio device: {err}");
                std::process::exit(1);
            }
        };
        if let Some((a, b)) = &gui_tracks {
            if let Err(err) = engine.load_a(std::path::Path::new(a)) {
                eprintln!("Cannot load deck A: {err}");
                std::process::exit(1);
            }
            if let Err(err) = engine.load_b(std::path::Path::new(b)) {
                eprintln!("Cannot load deck B: {err}");
                std::process::exit(1);
            }
        }
        engine.set_levels(playback::MixerLevels {
            crossfader: 0.5,
            channel_a: 1.0,
            channel_b: 1.0,
        });
        Some(Rc::new(engine))
    } else {
        None
    };
    #[cfg(target_os = "windows")]
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .select()?;
    let ui = desktop_window()?;
    ui.window().set_maximized(true);
    language::wire(&ui);
    startup_layout::wire(&ui);
    let updates = desktop_updates::Updates::wire(&ui);
    let weak = ui.as_weak();
    ui.on_quit_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        }
    });
    ui.set_audio_enabled(audio_engine.is_some());
    ui.set_audio_startup_warning(startup_audio_warning.into());
    let performance = if performance_output.is_some() {
        let recorder = Rc::new(std::cell::RefCell::new(library_perf::Recorder::new(
            std::time::Instant::now(),
        )));
        let rendered = Rc::clone(&recorder);
        ui.window()
            .set_rendering_notifier(move |state, _| {
                if matches!(state, slint::RenderingState::AfterRendering) {
                    rendered.borrow_mut().rendered(std::time::Instant::now());
                }
            })
            .map_err(|error| {
                slint::PlatformError::Other(format!(
                    "Library performance rendering measurement unavailable: {error}"
                ))
            })?;
        Some(recorder)
    } else {
        None
    };

    if audio_engine.is_none() {
        let waveform: Vec<f32> = (0..240)
            .map(|i| {
                let t = i as f32;
                let pulse = (t * 0.29).sin().abs();
                let texture = (t * 1.37).sin().abs() * 0.38;
                (0.12 + 0.62 * pulse + texture).min(1.0)
            })
            .collect();
        let model = ModelRc::new(Rc::new(VecModel::from(waveform)));
        ui.set_left_waveform(model.clone());
        ui.set_right_waveform(model);
    }

    let controller = if let Some(engine) = &audio_engine {
        ui.show()?;
        let audio_dialog = ui.file_dialog();
        let multi_dialog = audio_dialog.clone();
        let folder_dialog = audio_dialog.clone();
        let picker: controller::TrackPicker = std::sync::Arc::new(move || {
            audio_dialog
                .clone()
                .add_filter(
                    crate::message_text::native("Audio files"),
                    audio_formats::EXTENSIONS,
                )
                .pick_file()
        });
        ui.set_status("Select a track for either deck".into());
        let controller = controller::AudioController::wire(
            &ui,
            Rc::clone(engine),
            picker,
            std::sync::Arc::new(move || {
                multi_dialog
                    .clone()
                    .add_filter(
                        crate::message_text::native("Audio files"),
                        audio_formats::EXTENSIONS,
                    )
                    .pick_files()
            }),
        );
        controller.set_library_folder_picker(std::sync::Arc::new(move || {
            folder_dialog.clone().pick_folder()
        }));
        if let Some(performance) = &performance {
            controller.record_library_performance(Rc::clone(performance));
        }
        let initial_paths = gui_tracks
            .as_ref()
            .map_or_else(Vec::new, |(left, right)| vec![left.into(), right.into()]);
        controller.restore_library(library_store::default_path(), initial_paths);
        if std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--import-local-sets"))
        {
            controller.request_startup_sets(
                std::env::args_os()
                    .skip(2)
                    .map(std::path::PathBuf::from)
                    .collect(),
            );
        }
        Some(controller)
    } else {
        wire_decks(&ui);
        ui.set_status("Simulation: start without --demo for real audio".into());
        None
    };

    #[cfg(target_os = "windows")]
    let external_drop_timer = controller.as_ref().map(|controller| {
        let controller = Rc::downgrade(controller);
        let deactivated = controller.clone();
        let visuals_ui = ui.as_weak();
        external_drop::install(
            &ui,
            move || {
                if let Some(ui) = visuals_ui.upgrade() {
                    ui.global::<VisualManager>().set_controller(false);
                }
                if let Some(controller) = deactivated.upgrade() {
                    controller.handle_window_deactivated();
                }
            },
            move |key| {
                if let Some(controller) = controller.upgrade() {
                    controller.handle_global_hot_cue_key_released(key);
                }
            },
        )
    });

    #[cfg(not(windows))]
    {
        use slint::winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor};
        let weak = ui.as_weak();
        ui.window().on_winit_window_event(move |_, event| {
            if matches!(event, WindowEvent::Focused(false)) {
                if let Some(ui) = weak.upgrade() {
                    ui.global::<VisualManager>().set_controller(false)
                }
            }
            EventResult::Propagate
        });
    }
    let audio_owner = controller
        .as_ref()
        .map(|controller| controller.audio_owner());
    drop(audio_engine);
    let midi_relay = controller.as_ref().and_then(|_| {
        midi_wake::Relay::start(ui.as_weak())
            .map_err(|error| eprintln!("MIDI event relay unavailable, using timer: {error}"))
            .ok()
    });
    let wake = midi_relay
        .as_ref()
        .map(midi_wake::Relay::wake)
        .unwrap_or_default();
    let midi = if controller.is_some() {
        match mc4000::Input::connect(wake.clone()) {
            Ok(input) => {
                ui.set_mc4000_connected(input.is_some());
                if input.is_some() {
                    ui.set_status("MC4000 connected: transport and mixer enabled".into());
                }
                input
            }
            Err(error) => {
                ui.set_mc4000_connected(false);
                ui.set_status(format!("MC4000 input unavailable: {error}").into());
                None
            }
        }
    } else {
        None
    };
    let mut midi_discovery = std::time::Instant::now();
    if let Some(c) = &controller {
        c.start_midi_mapping(wake.clone());
    }
    let selected = controller.as_ref().map(Rc::downgrade);
    ai_settings_ui::wire(
        &ui,
        move || selected.as_ref()?.upgrade()?.selected_ai_metadata(),
        || {
            let file = library_store::default_path()?;
            ai_registry::AiRegistry::open(
                file.parent()
                    .ok_or("Kein Speicherort für KI-Einstellungen")?,
            )
        },
    );
    let _usb_finder_timer = usb_finder::wire(&ui);
    let _hid_finder_timer = hid_finder::wire(&ui);
    #[cfg(not(feature = "projectm"))]
    let _remote_display_timer = remote_display::wire(&ui);
    #[cfg(feature = "projectm")]
    let _remote_display_timer = {
        let mut capture = playback::VisualizerCapture::default();
        let audio = audio_owner.as_ref().map(Rc::downgrade);
        let view = ui.as_weak();
        let transport = audio.clone();
        remote_display::wire_with_beats(
            &ui,
            move |active, pcm| {
                capture.update(
                    audio.as_ref().and_then(std::rc::Weak::upgrade).as_ref(),
                    active,
                    pcm,
                );
            },
            move || {
                let (Some(ui), Some(owner)) = (
                    view.upgrade(),
                    transport.as_ref().and_then(std::rc::Weak::upgrade),
                ) else {
                    return [None, None];
                };
                let Ok(engine) = owner.try_borrow() else {
                    return [None, None];
                };
                if !ui.get_controller_meter_live() {
                    return [None, None];
                }
                engine.visual_beats(
                    [ui.get_channel_a_peak_level(), ui.get_channel_b_peak_level()],
                    [ui.get_right_sync_active(), ui.get_left_sync_active()],
                )
            },
        )
    };
    let crash_reports = crash_handler::wire_ui(&ui, &crash_startup);
    let _web_browser_timer = web_browser::wire(&ui);
    let _itunes_timer =
        controller
            .as_ref()
            .and_then(|controller| match library_store::default_path() {
                Ok(path) => Some(itunes_ui::wire(
                    &ui,
                    Rc::clone(controller),
                    path.with_extension("itunes.sqlite3"),
                )),
                Err(e) => {
                    ui.set_status(format!("iTunes source catalog: {e}").into());
                    None
                }
            });
    #[cfg(feature = "dvs-xwax")]
    let _dvs_timer = controller
        .as_ref()
        .map(|controller| dvs_ui::wire(&ui, Rc::clone(controller)));
    // Track the previously observed connection so holds are released only on the
    // transition to absent, not on every absent-discovery poll.
    let mut mc4000_was_connected = midi.is_some();
    let midi_trace = std::env::var_os("DRDJ_MIDI_TRACE").is_some_and(|v| v == "1");
    let midi_slot = Rc::new(std::cell::RefCell::new(midi));
    let view = ui.as_weak();
    let slot = Rc::downgrade(&midi_slot);
    ui.global::<VisualManager>().on_toggle_controller(move || {
        let (Some(ui), Some(slot)) = (view.upgrade(), slot.upgrade()) else {
            return;
        };
        let v = ui.global::<VisualManager>();
        ui.invoke_drain_midi();
        if v.get_controller() {
            v.set_controller(false);
            return;
        }
        let available = slot
            .try_borrow()
            .is_ok_and(|s| s.as_ref().is_some_and(|i| !i.browser_held()));
        if !available
            || !v.get_opened()
            || !ui.get_mc4000_connected()
            || ui.get_controller_editor_open()
            || ui.get_controller_search_focused()
            || v.get_editing()
            || v.get_busy()
            || ui.get_controller_reconnect_requested()
        {
            v.set_error(v.get_blocked());
            return;
        }
        v.set_error(Default::default());
        v.set_controller(true);
    });
    let visuals = Timer::default();
    if let Some(c) = &controller {
        let weak = Rc::downgrade(c);
        visuals.start(TimerMode::Repeated, Duration::from_millis(8), move || {
            if let Some(c) = weak.upgrade() {
                c.refresh_playback_positions();
            }
        });
        let weak = Rc::downgrade(c);
        let view = ui.as_weak();
        let slot = Rc::downgrade(&midi_slot);
        let again = wake.clone();
        ui.on_drain_midi(move || {
            let (Some(controller), Some(ui), Some(slot)) =
                (weak.upgrade(), view.upgrade(), slot.upgrade())
            else {
                return;
            };
            if !ui.get_controller_reconnect_requested() {
                let Ok(mut input) = slot.try_borrow_mut() else {
                    return;
                };
                if let Some(midi) = input.as_mut() {
                    midi.discard_buttons_before(controller.transport_accept_after());
                    if midi.poll(|command, received| {
                        if mc4000::route_visual(&ui, &command) {
                            return;
                        }
                        let transport =
                            midi_trace && matches!(&command, mc4000::Command::Toggle(_));
                        if transport {
                            let before = (ui.get_left_playing(), ui.get_right_playing());
                            eprintln!("MC4000 dispatch {command:?} playing_before={before:?}");
                        }
                        controller.with_midi_time(received, || mc4000::apply(&ui, command));
                        if transport {
                            eprintln!(
                                "MC4000 playing_after={:?}",
                                (ui.get_left_playing(), ui.get_right_playing())
                            );
                        }
                    }) {
                        ui.invoke_controller_platter_touch(0, false);
                        ui.invoke_controller_platter_touch(1, false);
                        controller.mc4000_release_holds();
                        ui.set_controller_shift(false);
                        ui.set_status(
                            "MC4000 input queue overflow; platter and pitch holds released safely"
                                .into(),
                        );
                    }
                }
            }
            controller.dispatch_midi_mapping(&again);
        });
    }
    let timer = Timer::default();
    let closing_controller = controller.clone();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(33), move || {
        if let Some(ui) = weak.upgrade() {
            updates.poll(&ui);
            if let Some(controller) = &controller {
                // Fallback for startup, failed event posts and diagnostics. Device
                // discovery and LED feedback stay on the maintenance timer.
                ui.invoke_drain_midi();
                let mut midi = midi_slot.borrow_mut();
                let reconnect = ui.get_controller_reconnect_requested();
                ui.set_controller_reconnect_requested(false);
                if reconnect {
                    ui.global::<VisualManager>().set_controller(false);
                    ui.invoke_controller_platter_touch(0, false);
                    ui.invoke_controller_platter_touch(1, false);
                    controller.mc4000_release_holds();
                    ui.set_controller_shift(false);
                }
                mc4000::release_for_reconnect(&mut midi, reconnect);
                if reconnect || midi_discovery.elapsed() >= Duration::from_secs(2) {
                    midi_discovery = std::time::Instant::now();
                    match mc4000::present() {
                        Ok(false) => {
                            *midi = None;
                            if mc4000_was_connected {
                                controller.mc4000_release_holds();
                                ui.set_controller_shift(false);
                            }
                            mc4000_was_connected = false;
                            ui.set_mc4000_connected(false);
                            ui.set_controller_status("MC4000 disconnected".into());
                        }
                        Ok(true) if midi.is_none() => match mc4000::Input::connect(wake.clone()) {
                            Ok(input) => {
                                *midi = input;
                                if midi.is_some() {
                                    mc4000_was_connected = true;
                                    ui.set_mc4000_connected(true);
                                    ui.set_status("MC4000 connected".into());
                                } else {
                                    ui.set_mc4000_connected(false);
                                    ui.set_controller_status("MC4000 disconnected".into());
                                }
                            }
                            Err(error) => {
                                ui.set_mc4000_connected(false);
                                ui.set_controller_status(
                                    format!("MC4000 connection failed: {error}").into(),
                                );
                            }
                        },
                        Err(error) => {
                            *midi = None;
                            if mc4000_was_connected {
                                controller.mc4000_release_holds();
                                ui.set_controller_shift(false);
                            }
                            mc4000_was_connected = false;
                            ui.set_mc4000_connected(false);
                            ui.set_controller_status(
                                format!("MC4000 discovery failed: {error}").into(),
                            );
                        }
                        _ => (),
                    }
                    if let Some(input) = midi.as_mut() {
                        let message = match input.refresh_output() {
                            Err(error) => format!("MC4000 input connected; LED retry: {error}"),
                            Ok(()) if input.leds_connected() => {
                                "MC4000 input + LEDs connected".into()
                            }
                            Ok(()) => "MC4000 input connected; LEDs unavailable (retrying)".into(),
                        };
                        ui.set_controller_status(message.into());
                    }
                }
                if midi.is_none() {
                    ui.global::<VisualManager>().set_controller(false);
                }
                drop(midi);
                controller.tick();
                if let Some(midi) = midi_slot.borrow_mut().as_mut() {
                    if let Err(error) = midi.sync_feedback(&ui) {
                        ui.set_controller_status(
                            format!("MC4000 LED feedback failed: {error}; retrying").into(),
                        );
                    }
                }
                return;
            }
            ui.set_left_position(transport::advance_position(
                ui.get_left_position(),
                ui.get_left_playing(),
            ));
            ui.set_right_position(transport::advance_position(
                ui.get_right_position(),
                ui.get_right_playing(),
            ));
        }
    });

    #[cfg(windows)]
    let _native_dialog_position = native_dialog_position::install()
        .map_err(|error| {
            eprintln!("Cannot center native file dialogs: {error}");
        })
        .ok();
    let result = ui.run();
    visuals.stop();
    drop(midi_relay);
    crash_reports.shutdown(); // Hide auxiliary window/cancel network before audio teardown.
    let performance_result = match (performance_output, performance) {
        (Some(output), Some(recorder)) => {
            if result.is_err() {
                recorder.borrow_mut().failed();
            }
            let report = recorder.borrow().report(std::time::Instant::now());
            let path = output.path.clone();
            output
                .finish(&report)
                .map(|()| {
                    println!(
                        "Library performance: {}; report: {}",
                        report.outcome,
                        path.display()
                    );
                })
                .map_err(|error| {
                    eprintln!("{error}");
                    slint::PlatformError::Other(error)
                })
        }
        _ => Ok(()),
    };
    #[cfg(target_os = "windows")]
    if let Some(timer) = external_drop_timer {
        timer.stop();
    }
    lifecycle_trace("GUI loop exited");
    timer.stop();
    lifecycle_trace("timer stopped");
    if let Some(controller) = closing_controller {
        lifecycle_trace("storage flush begin");
        if let Err(error) = controller.close_library() {
            return Err(slint::PlatformError::Other(format!(
                "Application shutdown failed: {error}"
            )));
        }
        lifecycle_trace("storage flush complete");
    }
    lifecycle_trace("MIDI/timer release begin");
    drop(timer);
    lifecycle_trace("MIDI/timer release complete");
    drop(ui);
    lifecycle_trace("UI released");
    drop(audio_owner);
    lifecycle_trace("audio released");
    result.and(performance_result)
}

fn lifecycle_trace(stage: &str) {
    if std::env::var_os("DRDJ_LIFECYCLE_TRACE").is_some() {
        eprintln!("DrDJ lifecycle: {stage}");
    }
}

fn wire_decks(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.on_toggle_left(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_left_playing(transport::toggle_playing(ui.get_left_playing()));
        }
    });
    let weak = ui.as_weak();
    ui.on_toggle_right(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_right_playing(transport::toggle_playing(ui.get_right_playing()));
        }
    });
    let weak = ui.as_weak();
    ui.on_reset_left(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_left_position(transport::cue_position());
        }
    });
    let weak = ui.as_weak();
    ui.on_reset_right(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_right_position(transport::cue_position());
        }
    });
}

#[cfg(test)]
mod ui_smoke_tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;

    #[test]
    fn desktop_launch_defaults_to_fluid_and_allows_layout_changes() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = desktop_window().unwrap();
        assert_eq!(ui.get_view_mode(), LayoutMode::Fluid);
        assert_eq!(ui.get_layout_index(), 3);
        assert!(!ui.get_four_decks());
        for (index, mode) in [
            LayoutMode::Classic,
            LayoutMode::Modern,
            LayoutMode::Performance,
        ]
        .into_iter()
        .enumerate()
        {
            ui.set_view_mode(mode);
            assert_eq!(ui.get_layout_index(), index as i32);
        }
        drop(ui);
        assert_eq!(desktop_window().unwrap().get_view_mode(), LayoutMode::Fluid);
    }

    #[test]
    fn play_pause_and_cue_are_connected_to_each_deck() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().expect("headless UI creation");
        wire_decks(&ui);

        fn activate(ui: &AppWindow, label: &str) {
            let controls: Vec<_> = ElementHandle::find_by_accessible_label(ui, label).collect();
            assert_eq!(
                controls.len(),
                1,
                "expected one accessible control: {label}"
            );
            controls[0].invoke_accessible_default_action();
        }

        assert!(!ui.get_left_playing());
        assert!(!ui.get_right_playing());
        activate(&ui, "DECK A play/pause");
        assert!(ui.get_left_playing());
        assert!(!ui.get_right_playing());
        activate(&ui, "DECK B play/pause");
        assert!(ui.get_right_playing());
        activate(&ui, "DECK A play/pause");
        assert!(!ui.get_left_playing());
        assert!(ui.get_right_playing());

        ui.set_left_position(55.0);
        ui.set_right_position(72.0);
        activate(&ui, "DECK A cue");
        assert_eq!(ui.get_left_position(), 0.0);
        assert_eq!(ui.get_right_position(), 72.0);
        activate(&ui, "DECK B cue");
        assert_eq!(ui.get_right_position(), 0.0);
    }
}

#[cfg(test)]
mod test_alloc;
