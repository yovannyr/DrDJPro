//! Local queue automation on the control thread. The engine's output clock
//! drives the fade. Decoder jobs and SQLite operations stay off the audio thread.
mod browser;
mod crate_play;
pub(super) mod preferences;
mod sources;
pub(super) use browser::Browser;
mod transition;
use super::*;
use crate::playback::{
    section_actions::{Action, Ticket},
    SectionJumpStatus,
};
use crate::{library_store::smart_playlists::Vote, message_text::native, playback::DeckSnapshot};
use drdjpro_ui_spike::{compare_catalog_pair, PairFeatures};
use transition::Transition;

#[cfg(test)]
#[test]
fn p1_02_automix_guard_checks_bypass_and_hidden_solo() {
    use crate::playback::mixer_routing::Curve;
    i_slint_backend_testing::init_no_event_loop();
    let ui = AppWindow::new().unwrap();
    let (mixer, _output) = rodio::mixer::mixer(4, 48_000);
    let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 4, 48_000));
    let controller =
        AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
    ui.set_audio_enabled(true);
    ui.invoke_menu_dispatch(crate::MenuAction::FourSlots);
    controller.sync_mixer_mode(&engine, &ui);
    controller.mix_guard(&ui).unwrap();
    engine.set_crossfade(Curve::Linear, true);
    assert!(controller.mix_guard(&ui).unwrap_err().contains("bypass"));
    engine.set_crossfade(Curve::Linear, false);
    for slot in 0..2 {
        let mut channels = engine.extra_settings();
        channels[slot].strip.solo = true;
        engine.set_extra_settings(channels);
        assert!(controller.mix_guard(&ui).unwrap_err().contains("solo"));
        channels[slot].strip.solo = false;
        engine.set_extra_settings(channels);
        controller.mix_guard(&ui).unwrap();
    }
}

#[derive(PartialEq)]
pub(super) struct Item {
    pub id: i32,
    pub path: PathBuf,
    pub hint: f32,
}
#[derive(PartialEq)]
pub(super) enum Origin {
    Playlist((i64, i64)),
    Saved((i64, i64), String),
    Recommendations,
    Preparation(Vec<i32>),
    Manual,
    Crate(String),
}

#[derive(PartialEq)]
pub(super) struct Plan {
    pub generation: u64,
    pub origin: Origin,
    pub entries: Vec<Item>,
}
enum Phase {
    Starting,
    Loading,
    Ready,
    Fading { first_frame: u64, frames: u64 },
    LastTrack { stop: Duration, revision: u64 },
}

// Keep the incoming deck paused during preparation. Its intro and the full
// configured overlap remain available even when matching tempo takes time.
struct TempoRamp {
    from: f64,
    to: f64,
    start: u64,
    span: u64,
}

impl TempoRamp {
    fn factor(&self, rendered: u64, force: bool) -> f64 {
        let elapsed = rendered.saturating_sub(self.start);
        if force || elapsed >= self.span {
            return self.to;
        }
        let t = elapsed as f64 / self.span as f64;
        self.from + (self.to - self.from) * (t * t * (3. - 2. * t))
    }
}

pub(super) struct Run {
    plan: Plan,
    successor: Option<Plan>,
    load: u64,
    cancel_load: Option<crate::cancellation::Cancellation>,
    program: DeckId,
    index: usize,
    next: usize,
    options: crate::library_store::smart_playlists::MixPreferences,
    program_entry: Duration,
    transition: Option<Transition>,
    cut: Option<Ticket>,
    ramp: Option<TempoRamp>,
    fader: f32,
    source_version: Option<u64>,
    next_version: Option<u64>,
    source_token: Option<std::sync::Weak<crate::deck_render::RenderControl>>,
    next_token: Option<std::sync::Weak<crate::deck_render::RenderControl>>,
    phase: Phase,
    trigger: bool,
    chosen: bool,
    paused_at: Option<u64>,
}
fn same_renderer(
    engine: &DualDeckEngine,
    deck: DeckId,
    token: &Option<std::sync::Weak<crate::deck_render::RenderControl>>,
) -> bool {
    match (token.as_ref(), engine.renderer_token(deck)) {
        (Some(a), Some(b)) => a.ptr_eq(&b),
        (None, None) => true,
        _ => false,
    }
}
impl Run {
    fn boundary(&self) -> bool {
        self.index + 1 == self.plan.entries.len() && !matches!(self.phase, Phase::Starting)
    }

    fn incoming(&self) -> Result<&Item, String> {
        if self.boundary() {
            self.successor.as_ref().and_then(|p| p.entries.first())
        } else {
            self.plan.entries.get(self.next)
        }
        .ok_or_else(|| "No following track".into())
    }

    // The render thread can win the race with a manual command. In that case
    // leave the fired ticket in place until its gains and transport are adopted.
    fn cancel_cut(&mut self) -> bool {
        if let Some(ticket) = &self.cut {
            ticket.cancel();
            if ticket.status() == SectionJumpStatus::Executed {
                return false;
            }
            self.cut = None;
        }
        true
    }

    fn target(&self) -> DeckId {
        if self.program == DeckId::A {
            DeckId::B
        } else {
            DeckId::A
        }
    }
}
fn end(deck: DeckId) -> f32 {
    if deck == DeckId::A {
        0.
    } else {
        1.
    }
}
fn matches_track(s: &DeckSnapshot, item: &Item) -> bool {
    s.path.as_deref().is_some_and(|p| {
        p == item.path.as_path()
            || crate::library::identity(p) == crate::library::identity(&item.path)
    })
}
fn deck_bpm(s: &DeckSnapshot) -> Option<f64> {
    s.grid
        .map(|g| g.bpm_at_position(s.position))
        .or_else(|| s.tempo.map(|t| t.bpm))
        .filter(|bpm| bpm.is_finite() && *bpm > 0.)
}

fn features(t: &crate::library::Track, deck: Option<&DeckSnapshot>) -> PairFeatures {
    let analysis = t.metadata.analysis.as_ref().filter(|a| !a.is_corrupt);
    let genre = t.metadata.genre.trim();
    PairFeatures {
        bpm: deck
            .and_then(deck_bpm)
            .or_else(|| t.grid.map(|grid| grid.bpm()))
            .or_else(|| analysis.map(|a| f64::from(a.bpm)))
            .or_else(|| t.metadata.remote.as_ref()?.bpm),
        key: t.effective_key().map(|k| k.to_string()),
        energy: t
            .metadata
            .music_labels
            .energy()
            .or_else(|| t.estimated_energy())
            .filter(|v| (1..=10).contains(v))
            .map(|v| f64::from(v - 1) / 9.),
        genre: (!genre.is_empty()).then(|| genre.to_owned()),
    }
}

impl AudioController {
    pub(super) fn wire_auto_queue(self: &Rc<Self>, ui: &AppWindow) {
        self.wire_queue_browser(ui);
        let weak = Rc::downgrade(self);
        ui.planning_dialog().on_auto_action(move |op, index| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let panel = ui.planning_dialog();
            let result = match op {
                11 => c.start_crate_queue(),
                12 => c.toggle_crate_pause(&ui),
                1 => c.arm_mix(&ui, false),
                2 => c.trigger_mix(),
                3 => {
                    c.release_mix("Manual control");
                    Ok(())
                }
                4 => c.change_next(index, true),
                5 => c.preview_mix(&ui),
                6 => c.arm_mix(&ui, true),
                7 => c.edit_mix_points(&ui, false),
                8 => c.edit_mix_points(&ui, true),
                9 => c.change_next(index, false),
                10 => {
                    if !panel.get_auto_active() {
                        c.auto_queue_preview.borrow_mut().take();
                        panel.set_auto_order(Default::default());
                        panel.set_auto_status(Default::default());
                    }
                    Ok(())
                }
                _ => Err("Unknown Automix action".into()),
            };
            if let Err(message) = result {
                panel.set_auto_status(native(&message).into());
                if op == 11 || op == 12 {
                    ui.set_status(native(&message).into());
                }
            }
        });
    }
    fn mix_guard(&self, ui: &AppWindow) -> Result<(), String> {
        if self.engine.borrow().output_failed()
            || !ui.get_audio_enabled()
            || !self.storage_ready.get()
            || self.pending_device_switch.borrow().is_some()
            || self.pending_import.borrow().is_some()
            || self.sync_session.borrow().is_some()
            || self.pending_sync.borrow().is_some()
            || self.keylock_jobs.borrow().iter().any(Option::is_some)
            || self.pending_pitch.borrow().iter().any(Option::is_some)
            || self.grid_editors.borrow().iter().any(Option::is_some)
        {
            return Err("Finish loading or editing and release Sync before Automix".into());
        }
        let engine = self.engine.borrow();
        let (routing, four) = engine.mixer_routing();
        if routing.bypass {
            return Err("Disable crossfader bypass before using Automix.".into());
        }
        if four
            && engine
                .extra_settings()
                .iter()
                .any(|channel| channel.strip.solo)
        {
            return Err("Clear solo on C and D before using Automix.".into());
        }
        if ui.get_mixer_assign_a() != 0
            || ui.get_mixer_assign_b() != 2
            || ui.get_mixer_mute_a()
            || ui.get_mixer_mute_b()
            || ui.get_mixer_solo_a()
            || ui.get_mixer_solo_b()
            || ui.get_channel_a() <= 0.
            || ui.get_channel_b() <= 0.
            || (0..2).any(|i| engine.extra_playing(i))
        {
            return Err("Use A left and B right with both channels open. Pause C and D.".into());
        }
        for deck in [DeckId::A, DeckId::B] {
            let s = engine.snapshot(deck);
            if engine.pending_quantized_start(deck)
                || s.loop_active
                || s.nudge_direction != 0
                || engine.censoring(deck)
                || engine.platter_touched(deck)
                || engine.mix_timecode_speed(deck).is_some()
            {
                return Err("Release loops, nudge and Censor before Automix".into());
            }
        }
        Ok(())
    }
    fn arm_mix(&self, ui: &AppWindow, from_preview: bool) -> Result<(), String> {
        if self.auto_queue.borrow().is_some() || self.pending.borrow().is_some() {
            return Err("Another transition or load is in progress".into());
        }
        self.mix_guard(ui)?;
        let panel = ui.planning_dialog();
        let (plan, program, index) = self.resolve_queue(ui, from_preview)?;
        if from_preview
            && (self.auto_queue_preview.borrow().as_ref() != Some(&plan)
                || panel.get_auto_index() != index as i32)
        {
            return Err("Queue changed. Preview it again.".into());
        }
        let engine = self.engine.borrow();
        let options = preferences::selection(&panel);
        if options.auto_play && (engine.snapshot(program).effective_speed - 1.).abs() > 1e-6 {
            return Err("Reset the playing deck to original tempo before Auto Play.".into());
        }
        if (ui.get_crossfader() - end(program)).abs() > 0.001 {
            return Err(format!(
                "Move the crossfader fully to {program:?} before starting"
            ));
        }
        let manual = matches!(&plan.origin, Origin::Manual);
        let mut run = Run {
            plan,
            successor: None,
            load: 0,
            cancel_load: None,
            program,
            index,
            next: index + 1,
            options,
            program_entry: Duration::ZERO,
            transition: None,
            cut: None,
            ramp: None,
            fader: ui.get_crossfader(),
            source_version: engine.command_version(program),
            next_version: None,
            source_token: engine.renderer_token(program),
            next_token: None,
            phase: Phase::Loading,
            trigger: false,
            chosen: manual,
            paused_at: None,
        };
        drop(engine);
        self.preload_mix(&mut run)?;
        self.show_queue(ui, &run.plan, run.index);
        self.auto_queue_preview.borrow_mut().take();
        *self.auto_queue.borrow_mut() = Some(run);
        panel.set_auto_active(true);
        if !from_preview {
            panel.set_auto_source(0);
        }
        Ok(())
    }
    fn describe_mix_pair(&self, run: &Run, loaded: bool) -> Result<String, String> {
        let library = self.library.borrow();
        let lookup = |entry: &Item| {
            library
                .track_by_id(entry.id)
                .filter(|t| t.available && t.path == entry.path)
                .ok_or("Playlist track unavailable or changed")
        };
        // The playing renderer is already owned. A library edit must not
        // invalidate the frozen file that is currently audible.
        if matches!(run.plan.origin, Origin::Crate(_)) {
            return Ok(run
                .incoming()?
                .path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned());
        }
        let a = lookup(&run.plan.entries[run.index])?;
        let b = lookup(run.incoming()?)?;
        let engine = self.engine.borrow();
        let incoming = loaded.then(|| engine.snapshot(run.target()));
        let score = compare_catalog_pair(
            &features(a, Some(&engine.snapshot(run.program))),
            &features(b, incoming.as_ref()),
        );
        let mut warnings = Vec::new();
        if run.options.auto_play {
            return Ok(b.display_title().to_string());
        }
        if score.exceeds_tempo_limit {
            if !run.chosen {
                return Err(native("Tempo difference exceeds 10 BPM."));
            }
            warnings.push(native("Tempo difference exceeds 10 BPM."));
        }
        if run.options.same_genre && score.genre != Some(1.) {
            if !run.chosen {
                return Err(native("Automix requires matching genre tags."));
            }
            warnings.push(native("Automix requires matching genre tags."));
        }
        if score.key.is_none_or(|key| key < 0.8) {
            warnings.push(native("Check key compatibility."));
        }
        if score.bpm.is_none() {
            warnings.push(native("Tempo unknown."));
        }
        let percent = score.overall.map_or_else(
            || native("Unknown"),
            |score| format!("{:.0}%", score * 100.),
        );
        let mut label = format!("{} · {percent}", b.display_title());
        for warning in warnings {
            label.push_str(" · ");
            label.push_str(&warning);
        }
        Ok(label)
    }

    fn preload_mix(&self, run: &mut Run) -> Result<(), String> {
        let target = run.target();
        let next = run.incoming()?;
        if self.pending.borrow().is_some() || self.engine.borrow().snapshot(target).playing {
            return Err("Next track unavailable or deck in use".into());
        }
        let description = self.describe_mix_pair(run, false)?;
        let path = next.path.clone();
        self.start_load(target, Arc::new(move || Some(path.clone())), next.hint);
        if self
            .pending
            .borrow()
            .as_ref()
            .is_none_or(|(id, _)| *id != target)
        {
            return Err("Could not preload the next deck".into());
        }
        run.phase = Phase::Loading;
        run.ramp = None;
        run.transition = None;
        run.load = self.load_generation.get();
        run.cancel_load = self.pending_cancel.borrow().clone();
        run.next_version = self.engine.borrow().command_version(target);
        run.next_token = self.engine.borrow().renderer_token(target);
        run.trigger = false;
        if let Some(ui) = self.ui.upgrade() {
            let panel = ui.planning_dialog();
            panel.set_auto_ready(false);
            panel.set_auto_pair(Default::default());
            panel.set_auto_index(run.index as i32);
            panel.set_auto_next_index(if run.boundary() { -1 } else { run.next as i32 });
            panel.set_auto_status(format!("{target:?} · {description} · …").into());
        }
        Ok(())
    }
    pub(super) fn mix_loaded(&self, id: DeckId, success: bool) {
        let mut state = self.auto_queue.borrow_mut();
        let Some(run) = state.as_mut() else { return };
        if matches!(run.phase, Phase::Starting) {
            let result = self.finish_queue_start(run, id, success);
            drop(state);
            if let Err(message) = result {
                self.release_mix(&message);
            }
            return;
        }
        if !matches!(run.phase, Phase::Loading)
            || id != run.target()
            || self.load_generation.get() != run.load
        {
            return;
        }
        if !success {
            drop(state);
            self.release_mix("Automix stopped. Preload failed.");
            return;
        }
        let description = match self.describe_mix_pair(run, true) {
            Ok(description) => description,
            Err(message) => {
                drop(state);
                self.release_mix(&message);
                return;
            }
        };
        run.phase = Phase::Ready;
        run.cancel_load = None;
        run.next_version = self.engine.borrow().command_version(id);
        run.next_token = self.engine.borrow().renderer_token(id);
        if let Some(ui) = self.ui.upgrade() {
            ui.planning_dialog().set_auto_ready(run.paused_at.is_none());
            ui.planning_dialog()
                .set_auto_status(format!("{id:?} · {} · {description}", native("Ready")).into());
        }
    }
    fn trigger_mix(&self) -> Result<(), String> {
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        if run.paused_at.is_some() || !matches!(run.phase, Phase::Ready) {
            return Err("Wait for the next deck".into());
        }
        run.trigger = true;
        Ok(())
    }
    fn change_next(&self, index: i32, playlist_row: bool) -> Result<(), String> {
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        self.mix_guard(&ui)?;
        self.validate_mix_owner(run, &ui, &self.engine.borrow())?;
        let index = index as usize;
        if matches!(run.plan.origin, Origin::Crate(_))
            || (playlist_row && run.plan.origin != Origin::Playlist(self.open_mix_identity()?))
            || !matches!(run.phase, Phase::Ready)
            || index <= run.index
            || index >= run.plan.entries.len()
        {
            return Err("Choose a later row of the running playlist".into());
        }
        if index == run.next {
            return Ok(());
        }
        if !run.cancel_cut() {
            return Err("Wait for the next deck".into());
        }
        let before = run.next;
        let was_chosen = run.chosen;
        run.next = index;
        run.chosen = true;
        if let Err(e) = self.preload_mix(run) {
            run.next = before;
            run.chosen = was_chosen;
            return Err(e);
        }
        Ok(())
    }
    // A user fader gesture must revoke ownership even if it returns to the
    // previous value before the next timer tick.
    pub(super) fn manual_mix_change(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let changed = self.auto_queue.try_borrow().is_ok_and(|state| {
            state
                .as_ref()
                .is_some_and(|run| (ui.get_crossfader() - run.fader).abs() > 0.0001)
        });
        if changed {
            self.release_mix("Manual control");
        }
    }
    pub(super) fn release_mix(&self, message: &str) {
        let Some(mut run) = self.auto_queue.borrow_mut().take() else {
            return;
        };
        if !run.cancel_cut() {
            self.adopt_cut(&mut run);
        }
        // Hold the loader's own token. A subsequent manual request can
        // advance load_generation even while this worker is still decoding.
        if let Some(cancel) = run.cancel_load {
            cancel.request();
        }
        if let Some(ui) = self.ui.upgrade() {
            let panel = ui.planning_dialog();
            panel.set_auto_ready(false);
            panel.set_auto_active(false);
            panel.set_crate_active(false);
            panel.set_crate_paused(false);
            panel.set_queue_error(
                if matches!(
                    message,
                    "Queue finished" | "Manual control" | "Final track playing"
                ) {
                    Default::default()
                } else {
                    native(message).into()
                },
            );
            panel.set_queue_pending(Default::default());
            panel.set_queue_already_pending(false);
            panel.set_queue_name(Default::default());
            panel.set_queue_locked(false);
            panel.set_queue_starting(false);
            panel.set_auto_order(Default::default());
            panel.set_auto_pair(Default::default());
            panel.set_auto_status(native(message).into());
            ui.set_status(native(message).into());
        }
    }
    // Publish the ordinary endpoint before clearing the audio-side override.
    // A fader gesture after the cut has priority over the automatic endpoint.
    fn adopt_cut(&self, run: &mut Run) {
        let Some(ticket) = run.cut.take() else { return };
        let engine = self.engine.borrow();
        if let Some(ui) = self.ui.upgrade() {
            if (ui.get_crossfader() - run.fader).abs() <= 0.0001 {
                run.fader = end(run.target());
                ui.set_crossfader(run.fader);
            }
            engine.set_levels(MixerLevels {
                crossfader: ui.get_crossfader(),
                channel_a: ui.get_channel_a(),
                channel_b: ui.get_channel_b(),
            });
        }
        engine.accept_boundary(run.program, &ticket);
    }

    pub(super) fn poll_auto_queue(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let result = {
            let mut state = self.auto_queue.borrow_mut();
            let Some(run) = state.as_mut() else { return };
            self.advance_mix(run, &ui)
                .map(|finished| (finished, matches!(run.phase, Phase::LastTrack { .. })))
        };
        match result {
            Ok((true, true)) => self.release_mix("Queue finished"),
            Ok((true, false)) => self.release_mix("Final track playing"),
            Err(e) => self.release_mix(&e),
            Ok((false, _)) => {}
        }
    }
    fn prepare_mix_tempo(
        &self,
        run: &mut Run,
        incoming: &DeckSnapshot,
        lead: f64,
        factor: f64,
    ) -> Result<(), String> {
        let target = run.target();
        let engine = self.engine.borrow();
        let clock = engine.rendered_frames();
        if run.ramp.is_none() {
            let prepared = engine.keylock_factor(target);
            let locked = self.keylock_requested(target) || prepared.is_some();
            if locked && prepared.is_none_or(|value| (value - factor).abs() > 1e-10) {
                return Err("Prepare the matching Keylock tempo first".into());
            }
            self.reset_pitch_pickup(target);
            let span = if locked {
                // Keylock audio was prepared for just one playback rate.
                0
            } else {
                (lead.clamp(0., 1.5) * f64::from(engine.output_rate())).round() as u64
            };
            run.ramp = Some(TempoRamp {
                from: incoming.requested_speed,
                to: factor,
                start: clock,
                span,
            });
        }
        if let Some(ramp) = &run.ramp {
            let rate = ramp.factor(clock, run.trigger || lead <= 0.);
            if (rate - incoming.requested_speed).abs() > 1e-10 {
                engine.set_speed(target, rate)?;
                run.next_version = engine.command_version(target);
            }
        }
        Ok(())
    }

    fn validate_mix_owner(
        &self,
        run: &Run,
        ui: &AppWindow,
        engine: &DualDeckEngine,
    ) -> Result<(), String> {
        let target = run.target();
        if self.library_generation.get() != run.plan.generation
            || run.load != self.load_generation.get()
            || engine.command_version(run.program) != run.source_version
            || !same_renderer(engine, run.program, &run.source_token)
            || (ui.get_crossfader() - run.fader).abs() > 0.0001
            || !self.current_mix_order(run)
        {
            return Err("Manual control · playlist automation released".into());
        }
        if engine.command_version(target) != run.next_version
            || !same_renderer(engine, target, &run.next_token)
        {
            return Err("Next deck changed. Manual control.".into());
        }
        Ok(())
    }

    fn advance_mix(&self, run: &mut Run, ui: &AppWindow) -> Result<bool, String> {
        self.mix_guard(ui)?;
        let engine = self.engine.borrow();
        self.validate_mix_owner(run, ui, &engine)?;
        if run.paused_at.is_some() {
            return Ok(false);
        }
        let target = run.target();
        let source = engine.snapshot(run.program);
        let incoming = engine.snapshot(target);
        if matches!(run.phase, Phase::Starting) {
            return if self.pending.borrow().is_some() && !source.playing && !incoming.playing {
                Ok(false)
            } else {
                Err("Automix preload interrupted".into())
            };
        }
        if !matches_track(&source, &run.plan.entries[run.index]) {
            return Err("Manual control · playlist automation released".into());
        }
        if let Phase::LastTrack { mut stop, revision } = run.phase {
            if incoming.playing || (!source.playing && source.position < source.duration) {
                return Err("Transport changed. Manual control.".into());
            }
            let current = self.track_section_revision(run.program);
            if revision != current {
                stop = self.final_stop(run, &source);
                run.phase = Phase::LastTrack {
                    stop,
                    revision: current,
                };
            }
            if source.position >= stop {
                if source.playing {
                    engine.pause(run.program);
                }
                return Ok(true);
            }
            if run.successor.is_some() && self.pending.borrow().is_none() {
                drop(engine);
                self.preload_mix(run)?;
            }
            return Ok(false);
        }
        if matches!(run.phase, Phase::Loading) {
            if self.pending.borrow().is_none() || !source.playing || incoming.playing {
                return Err("Automix preload interrupted".into());
            }
            return Ok(false);
        }
        if !matches_track(&incoming, run.incoming()?) {
            return Err("Next deck changed. Manual control.".into());
        }
        if let Some(ticket) = &run.cut {
            let replan = run
                .transition
                .is_some_and(|p| p.revisions != self.mix_revisions(run));
            if run.trigger || replan {
                ticket.cancel();
            } else if let Ticket::Transport(t) = ticket {
                t.fire_cut_at(engine.rendered_frames());
            }
            match ticket.status() {
                SectionJumpStatus::Pending => return Ok(false),
                SectionJumpStatus::Cancelled if replan || run.trigger => run.cut = None,
                SectionJumpStatus::Cancelled => {
                    return Err("Transport changed. Manual control.".into())
                }
                SectionJumpStatus::Executed => {
                    self.adopt_cut(run);
                    run.phase = Phase::Fading {
                        first_frame: engine.rendered_frames(),
                        frames: 0,
                    };
                    self.record_history(target);
                    ui.planning_dialog().set_auto_ready(false);
                }
            }
        }
        if matches!(run.phase, Phase::Ready) {
            if (!source.playing && source.position < source.duration) || incoming.playing {
                return Err("Transport changed. Manual control.".into());
            }
            let plan = match run.transition {
                Some(plan) if plan.revisions == self.mix_revisions(run) => plan,
                Some(plan) if plan.manual => {
                    return Err("Structure changed. Manual control.".into())
                }
                _ => {
                    let plan = self.plan_transition(run, ui, &source, &incoming, None)?;
                    run.transition = Some(plan);
                    plan
                }
            };
            let speed = source.effective_speed.max(0.01);
            let lead = plan.exit.saturating_sub(source.position).as_secs_f64() / speed;
            if !run.trigger && plan.seconds == 0. && lead > 0. {
                // Reuse the section clock. A newly started renderer may not
                // have published a coherent stamp yet. Retry on the next poll.
                // Planning may just have sought past leading silence.
                let prepared = engine.snapshot(target);
                if prepared.position.abs_diff(plan.entry) > Duration::from_millis(2) {
                    return Err("Check both mix points.".into());
                }
                if let Ok((ticket, _)) =
                    engine.schedule_boundary(run.program, plan.exit, Action::AutoCut, 0, None)
                {
                    run.cut = Some(ticket);
                }
                return Ok(false);
            }
            let preparation = if plan.factor.is_some() { 1.5 } else { 0. };
            if !run.trigger && lead > preparation {
                return Ok(false);
            }
            if let Some(factor) = plan.factor {
                self.prepare_mix_tempo(run, &incoming, lead, factor)?;
            }
            if !run.trigger && lead > 0. {
                return Ok(false);
            }
            // Metadata and target position may have changed since preload.
            self.describe_mix_pair(run, true)?;
            let prepared = engine.snapshot(target);
            let available = plan
                .next_end
                .saturating_sub(prepared.position)
                .as_secs_f64()
                / prepared.effective_speed.max(0.01);
            let left = plan.end.saturating_sub(source.position).as_secs_f64() / speed;
            let seconds = plan.seconds.min(left);
            if available <= seconds
                || prepared.position.abs_diff(plan.entry) > Duration::from_millis(2)
            {
                return Err("Next track is too short for this fade".into());
            }
            engine.play(target);
            if !engine.snapshot(target).playing {
                return Err("Next deck did not start".into());
            }
            run.next_version = engine.command_version(target);
            run.next_token = engine.renderer_token(target);
            run.phase = Phase::Fading {
                first_frame: engine.rendered_frames(),
                frames: (seconds * f64::from(engine.output_rate())).round() as u64,
            };
            self.record_history(target);
            ui.planning_dialog().set_auto_ready(false);
            ui.planning_dialog().set_auto_status(
                format!(
                    "{:?} {:.3} s → {target:?} {:.3} s · {seconds:.2} s",
                    run.program,
                    source.position.as_secs_f64(),
                    prepared.position.as_secs_f64()
                )
                .into(),
            );
            if run.boundary() {
                ui.planning_dialog().set_queue_locked(true);
            }
            if seconds > 0. {
                return Ok(false);
            }
        }
        let Phase::Fading {
            first_frame,
            frames,
        } = run.phase
        else {
            return Ok(false);
        };
        if !engine.snapshot(target).playing
            || (frames != 0 && !source.playing && source.position < source.duration)
        {
            return Err("Transport changed. Manual control.".into());
        }
        let elapsed = engine.rendered_frames().saturating_sub(first_frame);
        let amount = if frames == 0 || !source.playing {
            1.
        } else {
            (elapsed as f64 / frames as f64).min(1.) as f32
        };
        run.fader = if target == DeckId::B {
            amount
        } else {
            1. - amount
        };
        ui.set_crossfader(run.fader);
        self.apply_levels();
        if amount < 1. {
            return Ok(false);
        }
        engine.pause(run.program);
        run.source_version = engine.command_version(target);
        run.source_token = engine.renderer_token(target);
        run.next_version = engine.command_version(run.program);
        run.next_token = engine.renderer_token(run.program);
        drop(engine);
        if run.chosen {
            let from = &run.plan.entries[run.index];
            let to = &run.plan.entries[run.next];
            let vote = Vote {
                source: from.id,
                source_path: from.path.clone(),
                target: to.id,
                target_path: to.path.clone(),
                accepted: true,
            };
            if let Some(worker) = self.persistence.borrow().as_ref() {
                if let Err(e) = worker.smart_playlists().begin_feedback(Some(vote)) {
                    ui.set_status(format!("Could not save Automix preference: {e}").into());
                }
            }
        }
        run.program = target;
        run.program_entry = run.transition.take().ok_or("Check both mix points.")?.entry;
        if run.boundary() {
            run.plan = run.successor.take().ok_or("No following track")?;
            run.index = 0;
            ui.planning_dialog().set_queue_pending(Default::default());
            ui.planning_dialog().set_queue_already_pending(false);
            ui.planning_dialog().set_queue_locked(false);
            self.show_queue(ui, &run.plan, 0);
        } else {
            run.index = run.next;
        }
        run.next = run.index + 1;
        run.chosen = false;
        self.continue_queue(run, ui)
    }

    fn continue_queue(&self, run: &mut Run, ui: &AppWindow) -> Result<bool, String> {
        if matches!(run.plan.origin, Origin::Crate(_)) {
            self.skip_stale_crate_entries(run, ui);
        }
        if run.boundary() {
            let source = self.engine.borrow().snapshot(run.program);
            let stop = self.final_stop(run, &source);
            if !run.options.auto_play && stop >= source.duration {
                return Ok(true);
            }
            run.phase = Phase::LastTrack {
                stop,
                revision: self.track_section_revision(run.program),
            };
            let panel = ui.planning_dialog();
            panel.set_auto_index(run.index as i32);
            panel.set_auto_next_index(-1);
            panel.set_auto_ready(false);
            panel.set_auto_pair(Default::default());
            panel.set_auto_status(native("Final track playing").into());
        } else {
            self.preload_mix(run)?;
        }
        Ok(false)
    }
}
