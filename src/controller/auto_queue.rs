//! Saved-playlist automation on the control thread. The engine's output clock
//! drives the fade. Decoder jobs and SQLite operations stay off the audio thread.
pub(super) mod preferences;
use super::*;
use crate::{library_store::smart_playlists::Vote, message_text::native, playback::DeckSnapshot};
use drdjpro_ui_spike::{compare_catalog_pair, PairFeatures};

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

pub(super) struct Item {
    pub id: i32,
    pub path: PathBuf,
    pub hint: f32,
}
pub(super) struct Plan {
    pub identity: (i64, i64),
    pub entries: Vec<Item>,
}
enum Phase {
    Loading,
    Ready,
    Fading { first_frame: u64, frames: u64 },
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
    generation: u64,
    load: u64,
    program: DeckId,
    index: usize,
    next: usize,
    length: u32,
    match_bpm: bool,
    same_genre: bool,
    ramp: Option<TempoRamp>,
    fader: f32,
    source_version: Option<u64>,
    next_version: Option<u64>,
    phase: Phase,
    trigger: bool,
    chosen: bool,
}
impl Run {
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
fn seconds_left(s: &DeckSnapshot) -> f64 {
    s.duration.saturating_sub(s.position).as_secs_f64() / s.effective_speed.max(0.01)
}
fn matches_track(s: &DeckSnapshot, item: &Item) -> bool {
    s.path
        .as_deref()
        .is_some_and(|p| crate::library::identity(p) == crate::library::identity(&item.path))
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
            .or_else(|| t.metadata.remote.as_ref()?.bpm.map(|b| b as f64)),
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
        let weak = Rc::downgrade(self);
        ui.planning_dialog().on_auto_action(move |op, index| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let panel = ui.planning_dialog();
            let result = match op {
                1 => c.arm_mix(&ui),
                2 => c.trigger_mix(),
                3 => {
                    c.release_mix("Manual control");
                    Ok(())
                }
                4 => c.change_next(index),
                _ => Err("Unknown Automix action".into()),
            };
            if let Err(message) = result {
                panel.set_auto_status(message.into());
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
            if s.loop_active || s.nudge_direction != 0 || engine.censoring(deck) {
                return Err("Release loops, nudge and Censor before Automix".into());
            }
        }
        Ok(())
    }
    fn arm_mix(&self, ui: &AppWindow) -> Result<(), String> {
        if self.auto_queue.borrow().is_some() || self.pending.borrow().is_some() {
            return Err("Another transition or load is in progress".into());
        }
        self.mix_guard(ui)?;
        let panel = ui.planning_dialog();
        let plan = self.playlist_mix_plan()?;
        let engine = self.engine.borrow();
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        let (program, playing) = match (a.playing, b.playing) {
            (true, false) => (DeckId::A, a),
            (false, true) => (DeckId::B, b),
            _ => return Err("Play one playlist track and pause the other deck".into()),
        };
        let index = plan
            .entries
            .iter()
            .position(|item| matches_track(&playing, item))
            .ok_or("The playing track is not in this playlist")?;
        if index + 1 >= plan.entries.len() {
            return Err("No following track".into());
        }
        if (ui.get_crossfader() - end(program)).abs() > 0.001 {
            return Err(format!(
                "Move the crossfader fully to {program:?} before starting"
            ));
        }
        let mut run = Run {
            plan,
            generation: self.library_generation.get(),
            load: 0,
            program,
            index,
            next: index + 1,
            length: panel.get_auto_seconds().clamp(15, 60) as u32,
            match_bpm: panel.get_auto_tempo(),
            same_genre: panel.get_auto_same_genre(),
            ramp: None,
            fader: ui.get_crossfader(),
            source_version: engine.command_version(program),
            next_version: None,
            phase: Phase::Loading,
            trigger: false,
            chosen: false,
        };
        drop(engine);
        self.preload_mix(&mut run)?;
        *self.auto_queue.borrow_mut() = Some(run);
        panel.set_auto_active(true);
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
        let a = lookup(&run.plan.entries[run.index])?;
        let b = lookup(&run.plan.entries[run.next])?;
        let engine = self.engine.borrow();
        let incoming = loaded.then(|| engine.snapshot(run.target()));
        let score = compare_catalog_pair(
            &features(a, Some(&engine.snapshot(run.program))),
            &features(b, incoming.as_ref()),
        );
        let mut warnings = Vec::new();
        if score.exceeds_tempo_limit {
            if !run.chosen {
                return Err(native("Tempo difference exceeds 10 BPM."));
            }
            warnings.push(native("Tempo difference exceeds 10 BPM."));
        }
        if run.same_genre && score.genre != Some(1.) {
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
        let next = &run.plan.entries[run.next];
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
        run.load = self.load_generation.get();
        run.next_version = None;
        run.trigger = false;
        if let Some(ui) = self.ui.upgrade() {
            let panel = ui.planning_dialog();
            panel.set_auto_ready(false);
            panel.set_auto_status(format!("{target:?} · {description} · …").into());
        }
        Ok(())
    }
    pub(super) fn mix_loaded(&self, id: DeckId, success: bool) {
        let mut state = self.auto_queue.borrow_mut();
        let Some(run) = state.as_mut() else { return };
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
        run.next_version = self.engine.borrow().command_version(id);
        if let Some(ui) = self.ui.upgrade() {
            ui.planning_dialog().set_auto_ready(true);
            ui.planning_dialog()
                .set_auto_status(format!("{id:?} · {} · {description}", native("Ready")).into());
        }
    }
    fn trigger_mix(&self) -> Result<(), String> {
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        if !matches!(run.phase, Phase::Ready) {
            return Err("Wait for the next deck".into());
        }
        run.trigger = true;
        Ok(())
    }
    fn change_next(&self, index: i32) -> Result<(), String> {
        let identity = self.open_mix_identity()?;
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        let index = index as usize;
        if run.plan.identity != identity
            || !matches!(run.phase, Phase::Ready)
            || index <= run.index
            || index >= run.plan.entries.len()
        {
            return Err("Choose a later row of the running playlist".into());
        }
        if index == run.next {
            return Ok(());
        }
        let before = run.next;
        let was_chosen = run.chosen;
        run.next = index;
        run.chosen = index != run.index + 1;
        if let Err(e) = self.preload_mix(run) {
            run.next = before;
            run.chosen = was_chosen;
            return Err(e);
        }
        Ok(())
    }
    pub(super) fn release_mix(&self, message: &str) {
        let Some(run) = self.auto_queue.borrow_mut().take() else {
            return;
        };
        if matches!(run.phase, Phase::Loading)
            && self.load_generation.get() == run.load
            && self
                .pending
                .borrow()
                .as_ref()
                .is_some_and(|(id, _)| *id == run.target())
        {
            if let Some(cancel) = self.pending_cancel.borrow().as_ref() {
                cancel.request();
            }
        }
        if let Some(ui) = self.ui.upgrade() {
            let panel = ui.planning_dialog();
            panel.set_auto_ready(false);
            panel.set_auto_active(false);
            panel.set_auto_status(message.into());
            ui.set_status(message.into());
        }
    }
    pub(super) fn poll_auto_queue(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let result = {
            let mut state = self.auto_queue.borrow_mut();
            let Some(run) = state.as_mut() else { return };
            self.advance_mix(run, &ui)
        };
        match result {
            Ok(true) => self.release_mix("Final track playing"),
            Err(e) => self.release_mix(&e),
            Ok(false) => {}
        }
    }
    fn prepare_mix_tempo(
        &self,
        run: &mut Run,
        source: &DeckSnapshot,
        incoming: &DeckSnapshot,
        lead: f64,
    ) -> Result<(), String> {
        let target = run.target();
        let engine = self.engine.borrow();
        let clock = engine.rendered_frames();
        if run.ramp.is_none() {
            let factor = if source.grid.is_some() && incoming.grid.is_some() {
                self.tempo_match_target(target)?
            } else {
                // Only tempo, never phase, can be inferred from a plain BPM estimate.
                if [source, incoming]
                    .iter()
                    .any(|s| s.grid.is_some_and(|grid| !grid.is_constant_tempo()))
                {
                    return Err("Tempo matching currently requires constant-tempo grids".into());
                }
                let (from, to) = deck_bpm(source).zip(deck_bpm(incoming)).ok_or_else(|| {
                    native("No reliable tempo. Disable Auto BPM or analyze both tracks.")
                })?;
                let factor = from * source.effective_speed / to;
                if !self.pitch_ranges.get()[Self::grid_index(target)].contains(factor) {
                    return Err("Widen the target pitch range before matching tempo".into());
                }
                factor
            };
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

    fn advance_mix(&self, run: &mut Run, ui: &AppWindow) -> Result<bool, String> {
        self.mix_guard(ui)?;
        let engine = self.engine.borrow();
        let target = run.target();
        let source = engine.snapshot(run.program);
        let incoming = engine.snapshot(target);
        if self.library_generation.get() != run.generation
            || run.load != self.load_generation.get()
            || engine.command_version(run.program) != run.source_version
            || (ui.get_crossfader() - run.fader).abs() > 0.0001
            || !matches_track(&source, &run.plan.entries[run.index])
        {
            return Err("Manual control · playlist automation released".into());
        }
        if matches!(run.phase, Phase::Loading) {
            if self.pending.borrow().is_none() || !source.playing {
                return Err("Automix preload interrupted".into());
            }
            return Ok(false);
        }
        if engine.command_version(target) != run.next_version
            || !matches_track(&incoming, &run.plan.entries[run.next])
        {
            return Err("Next deck changed. Manual control.".into());
        }
        if matches!(run.phase, Phase::Ready) {
            if !source.playing || incoming.playing {
                return Err("Transport changed. Manual control.".into());
            }
            let left = seconds_left(&source);
            let lead = left - f64::from(run.length);
            let preparation = if run.match_bpm { 1.5 } else { 0. };
            if !run.trigger && lead > preparation {
                return Ok(false);
            }
            if left < 1. {
                return Err("Too little time left to crossfade".into());
            }
            if run.match_bpm {
                self.prepare_mix_tempo(run, &source, &incoming, lead)?;
            }
            if !run.trigger && lead > 0. {
                return Ok(false);
            }
            // Metadata or the active tempo segment may have changed since preload.
            self.describe_mix_pair(run, true)?;
            let available = seconds_left(&engine.snapshot(target));
            let seconds = f64::from(run.length).min(left);
            if available <= seconds + 0.5 {
                return Err("Next track is too short for this fade".into());
            }
            engine.play(target);
            if !engine.snapshot(target).playing {
                return Err("Next deck did not start".into());
            }
            run.next_version = engine.command_version(target);
            run.phase = Phase::Fading {
                first_frame: engine.rendered_frames(),
                frames: (seconds * f64::from(engine.output_rate())).round().max(1.) as u64,
            };
            drop(engine);
            self.record_history(target);
            ui.planning_dialog().set_auto_ready(false);
            ui.planning_dialog()
                .set_auto_status(format!("{:?} → {target:?} · {seconds:.1} s", run.program).into());
            return Ok(false);
        }
        let Phase::Fading {
            first_frame,
            frames,
        } = run.phase
        else {
            return Ok(false);
        };
        if !incoming.playing || (!source.playing && source.position < source.duration) {
            return Err("Transport changed. Manual control.".into());
        }
        let elapsed = engine.rendered_frames().saturating_sub(first_frame);
        let amount = if !source.playing {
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
        run.index = run.next;
        run.next += 1;
        run.chosen = false;
        if run.next == run.plan.entries.len() {
            return Ok(true);
        }
        self.preload_mix(run)?;
        Ok(false)
    }
}
