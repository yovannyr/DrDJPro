use super::*;
use crate::{
    library_store::phrase_guide::{Action, GuideData, Options},
    phase_sync::Alignment,
    playback::{PendingSectionJump, SectionJumpStatus},
};
use std::{sync::mpsc::TrySendError, time::Instant};

#[cfg(test)]
mod startup_tests;

type Selection = (
    i32,
    Options,
    [Option<DeckContext>; 2],
    [(u64, bool, bool, bool); 2],
);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Route {
    #[default]
    Beat,
    Bar,
    Phrase,
}

fn timing(d: &Deck) -> Option<BeatGrid> {
    d.last_live_grid
        .or_else(|| d.context.and_then(|ctx| ctx.3))
        .or_else(|| d.map.as_ref().map(|map| map.grid))
}

// Each type of sync learns from its own confirmed operations. Eight prior observations
// keep one unusual transition from deciding the next set.
fn choose_route(
    data: &GuideData,
    o: Options,
    decks: &[Deck; 2],
    best: Option<ranking::Suggestion>,
) -> Route {
    match o.mode {
        0 => return Route::Beat,
        1 => return Route::Bar,
        2 => return Route::Phrase,
        _ => {}
    }
    let utility = |key: &str, prior: f32| {
        let (yes, n) = data.outcomes.get(key).copied().unwrap_or_default();
        (prior * 8. + yes as f32) / (8. + n as f32)
    };
    let bar_ok = decks.iter().all(|d| {
        timing(d).is_some_and(|grid| {
            grid.beats_per_bar() == 4
                && grid.meter_denominator() == 4
                && grid.meter_changes().is_empty()
        })
    });
    let mut route = Route::Beat;
    let mut score = utility("Beat", 0.53);
    if bar_ok {
        let bar = utility("Bar4", 0.61);
        if bar > score {
            route = Route::Bar;
            score = bar;
        }
    }
    if let Some(hit) = best.filter(|_| o.phrase) {
        let prior = 0.75 * hit.score + 0.25 * hit.smoothness;
        if utility(&ranking::pair(hit.a, hit.b), prior) > score {
            return Route::Phrase;
        }
    }
    route
}

struct Verification {
    section_revisions: Option<[u64; 2]>,
    grids: [BeatGrid; 2],
    estimated: [bool; 2],
    follower: DeckId,
    source: Duration,
    target: Duration,
    ticket: Option<PendingSectionJump>,
    alignment: Alignment,
    versions: [Option<u64>; 2],
    tokens: [Option<std::sync::Weak<crate::deck_render::RenderControl>>; 2],
    outcome: String,
    deadline: Instant,
    earliest_frame: u64,
    previous_speed: f64,
}
#[derive(Default)]
pub(super) struct Controls {
    generation: Option<u64>,
    ready: bool,
    data: GuideData,
    io: Option<Receiver<Result<GuideData, String>>>,
    failed: Option<Options>,
    outcome: Option<(String, bool)>,
    checking: Option<Verification>,
    last_draw: Option<Instant>,
    best: Option<ranking::Suggestion>,
    route: Route,
    selection: Option<Selection>,
}

impl Controls {
    pub(super) fn busy(&self) -> bool {
        self.checking.is_some() || self.outcome.is_some()
    }

    pub(super) fn reopen(&mut self) {
        self.failed = None;
    }
}

fn owns_command(engine: &crate::playback::DualDeckEngine, v: &Verification, deck: DeckId) -> bool {
    let ix = AudioController::grid_index(deck);
    engine.command_version(deck) == v.versions[ix]
        && engine
            .renderer_token(deck)
            .zip(v.tokens[ix].as_ref())
            .is_some_and(|(a, b)| a.ptr_eq(b))
}

fn options(p: &PhraseGuide<'_>) -> Options {
    Options {
        direction: p.get_direction().clamp(0, 1) as u8,
        mode: p.get_mode().clamp(0, 3) as u8,
        key: p.get_key_enabled(),
        phrase: p.get_phrase_enabled(),
        energy: p.get_energy_enabled(),
        global: p.get_global_tolerance().clamp(0, 100) as u8,
        key_tol: p.get_key_tolerance().clamp(0, 100) as u8,
        phrase_tol: p.get_phrase_tolerance().clamp(0, 100) as u8,
        energy_tol: p.get_energy_tolerance().clamp(0, 100) as u8,
    }
}
fn set_options(p: &PhraseGuide<'_>, o: Options) {
    p.set_direction(i32::from(o.direction));
    p.set_mode(i32::from(o.mode));
    p.set_key_enabled(o.key);
    p.set_phrase_enabled(o.phrase);
    p.set_energy_enabled(o.energy);
    p.set_global_tolerance(i32::from(o.global));
    p.set_key_tolerance(i32::from(o.key_tol));
    p.set_phrase_tolerance(i32::from(o.phrase_tol));
    p.set_energy_tolerance(i32::from(o.energy_tol));
}
fn send(
    c: &AudioController,
    action: Action,
) -> Result<Receiver<Result<GuideData, String>>, TrySendError<()>> {
    c.persistence
        .borrow()
        .as_ref()
        .ok_or(TrySendError::Disconnected(()))?
        .phrase_guide(action)
}
fn signature(state: &State, source: i32, o: Options) -> Selection {
    (
        source,
        o,
        std::array::from_fn(|i| state.decks[i].context),
        std::array::from_fn(|i| {
            let d = &state.decks[i];
            (
                d.epoch,
                d.structure.section_view,
                d.locked_pitch,
                d.measurements.ready(),
            )
        }),
    )
}
fn key_score(s: Option<f32>, tr: &dyn Fn(&str) -> String) -> String {
    s.map(|x| format!("{:.0}%", x * 100.))
        .unwrap_or_else(|| tr("Unknown"))
}

impl AudioController {
    pub(super) fn wire_phrase_controls(self: &Rc<Self>, panel: &PhraseGuide<'_>) {
        let weak = Rc::downgrade(self);
        panel.on_stop_following(move || {
            let Some(c) = weak.upgrade() else { return };
            if !c
                .sync_session
                .borrow()
                .as_ref()
                .is_some_and(|s| s.guide_estimates.is_some())
            {
                return;
            }
            let result = c.disable_sync();
            if let Some(ui) = c.ui.upgrade() {
                let view = ui.global::<PhraseGuide>();
                view.set_following(false);
                view.set_action_status(result.err().unwrap_or_default().into());
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_apply_best(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(v) = c.ui.upgrade() {
                    let p = v.global::<PhraseGuide>();
                    if let Err(err) = c.apply_phrase(&p) {
                        p.set_action_status(err.into());
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_cancel_pending(move || {
            if let Some(c) = weak.upgrade() {
                let mut state = c.phrase_guide.borrow_mut();
                if let Some(v) = state.controls.checking.take() {
                    let engine = c.engine.borrow();
                    let owns = owns_command(&engine, &v, v.follower);
                    if v.ticket.as_ref().is_some_and(|t| {
                        t.status() == SectionJumpStatus::Pending
                            && t.cancel_if_pending() == SectionJumpStatus::Cancelled
                    }) {
                        if owns {
                            let _ = engine.set_speed(v.follower, v.previous_speed);
                        }
                        if let Some(ui) = c.ui.upgrade() {
                            let p = ui.global::<PhraseGuide>();
                            p.set_pending(false);
                            p.set_action_status("Phrase sync cancelled.".into());
                        }
                    } else {
                        state.controls.checking = Some(v);
                    }
                }
            }
        });
    }

    fn apply_phrase(&self, p: &PhraseGuide<'_>) -> Result<(), String> {
        let mut s = self.phrase_guide.borrow_mut();
        if !s.open
            || !s.controls.ready
            || s.controls.checking.is_some()
            || s.controls.outcome.is_some()
        {
            return Err("Wait for the current sync operation.".into());
        }
        let o = options(p);
        let direction = p.get_direction();
        let ix = usize::from(direction == 1);
        if s.controls.selection != Some(signature(&s, direction, o))
            || s.decks
                .iter()
                .any(|d| d.map.is_some() && d.structure.section_view != p.get_section_mode())
        {
            return Err("Refresh the phrase suggestions.".into());
        }
        let follower = if ix == 0 { DeckId::B } else { DeckId::A };
        self.section_ready(DeckId::A)?;
        self.section_ready(DeckId::B)?;
        let grids = [
            timing(&s.decks[0])
                .ok_or("Phrase analysis needs an analyzed waveform and a downbeat grid.")?,
            timing(&s.decks[1])
                .ok_or("Phrase analysis needs an analyzed waveform and a downbeat grid.")?,
        ];
        let factor = self.match_target_with_grids(follower, Some(&grids))?;
        if self.keylock_requested(follower) && !self.keylock_active(follower) {
            return Err("Wait for initial Keylock preparation".into());
        }
        let engine = self.engine.borrow();
        let decks = [engine.snapshot(DeckId::A), engine.snapshot(DeckId::B)];
        let lib = self.library.borrow();
        if (0..2).any(|i| {
            let id = decks[i]
                .path
                .as_deref()
                .and_then(|path| lib.track_id_for_path(path));
            id.unwrap_or(0) != s.decks[i].context.map_or(0, |ctx| ctx.2)
                || !decks[i]
                    .path
                    .as_ref()
                    .zip(s.decks[i].last_path.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                || s.decks[i].context.is_none_or(|ctx| {
                    ctx.0 != self.library_generation.get() || ctx.1 != lib.revision()
                })
        }) {
            return Err("Refresh the phrase suggestions.".into());
        }
        let prior = decks[1 - ix].requested_speed;
        if !decks.iter().all(|d| d.playing) {
            return Err("Play both decks before phase sync".into());
        }
        let use_phrase = s.controls.route == Route::Phrase;
        if use_phrase && !o.phrase {
            return Err("Enable phrase matching to use phrase sync.".into());
        }
        let (ticket, source, target, id, alignment, timeout) = if use_phrase {
            let hit = s.controls.best.ok_or("No matching phrase suggestions.")?;
            let source = Duration::from_millis(hit.a.start);
            let target = Duration::from_millis(hit.b.start);
            let t = engine.schedule_phrase_alignment(follower, source, target, factor, &grids)?;
            let wait = source.saturating_sub(decks[ix].position).as_secs_f64()
                / decks[ix].effective_speed.max(0.1);
            (
                Some(t),
                source,
                target,
                ranking::pair(hit.a, hit.b),
                Alignment::Beat,
                Duration::from_secs_f64(wait + 2.),
            )
        } else {
            let align = if s.controls.route == Route::Beat {
                Alignment::Beat
            } else {
                Alignment::Bar4
            };
            engine.phase_sync_with_grids(follower, align, &grids)?;
            (
                None,
                Duration::ZERO,
                Duration::ZERO,
                format!("{align:?}"),
                align,
                Duration::from_secs(2),
            )
        };
        let versions = [
            engine.command_version(DeckId::A),
            engine.command_version(DeckId::B),
        ];
        let tokens = [
            engine.renderer_token(DeckId::A),
            engine.renderer_token(DeckId::B),
        ];
        self.reset_pitch_pickup(follower);
        let section_revisions =
            (use_phrase && p.get_section_mode()).then(|| s.decks.each_ref().map(|d| d.epoch));
        s.controls.checking = Some(Verification {
            section_revisions,
            grids,
            estimated: [decks[0].grid.is_none(), decks[1].grid.is_none()],
            follower,
            source,
            target,
            ticket,
            alignment,
            versions,
            tokens,
            outcome: id,
            deadline: Instant::now() + timeout,
            earliest_frame: engine.rendered_frames(),
            previous_speed: prior,
        });
        p.set_action_status("Waiting for renderer confirmation.".into());
        p.set_can_apply(false);
        p.set_pending(true);
        Ok(())
    }

    // Continue from the confirmed renderer position. Acquiring ordinary Sync again
    // would perform a second seek and could undo the chosen phrase boundary.
    fn follow_confirmed(&self, engine: &DualDeckEngine, v: &Verification) -> Option<()> {
        if self.sync_session.borrow().is_some() || self.pending_sync.borrow().is_some() {
            return None;
        }
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        let mut session = SyncSession {
            guide_estimates: Some(v.estimated),
            target: v.follower,
            original_speed: v.previous_speed,
            tempo_only: false,
            sources: [a.detail?, b.detail?],
            grids: v.grids,
            versions: [v.versions[0]?, v.versions[1]?],
            factor: 1.,
            last_frame: engine.rendered_frames(),
            last_good: engine.control_now(),
            alignment: v.alignment,
        };
        if !session.grid_matches(0, a.grid)
            || !session.grid_matches(1, b.grid)
            || !a.playing
            || !b.playing
            || a.loop_active
            || b.loop_active
        {
            return None;
        }
        if v.ticket.is_some()
            && v.grids.iter().all(|grid| {
                grid.beats_per_bar() == 4
                    && grid.meter_denominator() == 4
                    && grid.meter_changes().is_empty()
            })
        {
            session.alignment = Alignment::Bar4;
        }
        *self.sync_session.borrow_mut() = Some(session);
        Some(())
    }

    pub(in crate::controller) fn poll_phrase_controls(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let panel = ui.global::<PhraseGuide>();
        let mut s = self.phrase_guide.borrow_mut();
        let open = s.open;
        let revisions = s.decks.each_ref().map(|d| d.epoch);
        let c = &mut s.controls;
        let following = self
            .sync_session
            .borrow()
            .as_ref()
            .is_some_and(|s| s.guide_estimates.is_some());
        if panel.get_following() != following {
            panel.set_following(following);
            if !following {
                panel.set_action_status(Default::default());
            }
        }
        if !open
            && c.checking.is_none()
            && c.outcome.is_none()
            && c.io.is_none()
            && (!c.ready || options(&panel) == c.data.options || c.failed == Some(options(&panel)))
        {
            return;
        }
        let generation = self.library_generation.get();
        if c.generation != Some(generation) {
            if let Some(t) = c.checking.take().and_then(|v| v.ticket) {
                t.cancel_if_pending();
            }
            *c = Controls {
                generation: Some(generation),
                ..Default::default()
            };
            panel.set_ready(false);
            panel.set_pending(false);
            panel.set_can_apply(false);
            panel.set_suggestions(Default::default());
        }
        if let Some(rx) = &c.io {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Phrase settings storage unavailable.".into()))
                }
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                c.io = None;
                match result {
                    Ok(data) => {
                        c.failed = None;
                        if !c.ready {
                            set_options(&panel, data.options);
                            c.ready = true;
                            panel.set_ready(true);
                            panel.set_action_status(Default::default());
                        }
                        c.data = data;
                    }
                    Err(err) => {
                        c.failed = Some(options(&panel));
                        panel.set_action_status(err.into());
                    }
                }
            }
        }
        if c.io.is_none() {
            let o = options(&panel);
            let action = if !c.ready && c.failed.is_none() && self.storage_ready.get() {
                Some(Action::Load)
            } else if c.ready && c.outcome.is_some() {
                c.outcome.take().map(|(key, ok)| Action::Outcome(key, ok))
            } else if c.ready && o != c.data.options && c.failed != Some(o) {
                Some(Action::Save(o))
            } else {
                None
            };
            if let Some(action) = action {
                let loading = matches!(action, Action::Load);
                match send(self, action) {
                    Ok(rx) => c.io = Some(rx),
                    // Retry only unaccepted reads on the next poll. An accepted
                    // request stays in io until the worker replies.
                    Err(TrySendError::Full(())) if loading => {}
                    Err(err) => {
                        c.failed = Some(o);
                        let message = match err {
                            TrySendError::Full(()) => "Command queue full",
                            TrySendError::Disconnected(()) => {
                                "Phrase settings storage unavailable."
                            }
                        };
                        panel.set_action_status(message.into());
                    }
                }
            }
        }
        if let Some(v) = &c.checking {
            let engine = self.engine.borrow();
            let unchanged = v
                .section_revisions
                .is_none_or(|expected| expected == revisions)
                && [DeckId::A, DeckId::B]
                    .iter()
                    .all(|&id| owns_command(&engine, v, id));
            let timeout = Instant::now() >= v.deadline;
            let status = v
                .ticket
                .as_ref()
                .map(|t| t.status())
                .unwrap_or(SectionJumpStatus::Executed);
            let result = if !unchanged || status == SectionJumpStatus::Cancelled || timeout {
                Some(false)
            } else if status == SectionJumpStatus::Pending {
                None
            } else if v.ticket.is_some() {
                engine
                    .phrase_time_error(v.follower, v.source, v.target)
                    .map(|err| err <= 0.010)
            } else {
                engine
                    .sync_observation_with_grids(v.follower, v.alignment, Some(&v.grids))
                    .filter(|(_, frame, _)| *frame > v.earliest_frame)
                    .map(|(beats, _, _)| {
                        let snap = engine.snapshot(v.follower);
                        beats.abs() * 60.
                            / (v.grids[Self::grid_index(v.follower)].bpm() * snap.effective_speed)
                            <= 0.010
                    })
            };
            if let Some(ok) = result {
                if let Some(ticket) = &v.ticket {
                    let owns = owns_command(&engine, v, v.follower);
                    if ticket.cancel_if_pending() != SectionJumpStatus::Executed && owns {
                        let _ = engine.set_speed(v.follower, v.previous_speed);
                    }
                }
                let ok = ok && self.follow_confirmed(&engine, v).is_some();
                panel.set_following(ok);
                c.outcome = Some((v.outcome.clone(), ok));
                c.checking = None;
                panel.set_pending(false);
                panel.set_action_status(
                    if ok {
                        "Sync confirmed within 10 ms."
                    } else {
                        "Sync could not be confirmed."
                    }
                    .into(),
                );
            }
        }
        if !open
            || !c.ready
            || c.last_draw
                .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        c.last_draw = Some(Instant::now());
        let direction = panel.get_direction();
        let ix = usize::from(direction == 1);
        let o = options(&panel);
        let mut data = std::mem::take(&mut c.data);
        let stored = data.options;
        data.options = o;
        let engine = self.engine.borrow();
        let snaps = [engine.snapshot(DeckId::A), engine.snapshot(DeckId::B)];
        let follower = if ix == 0 { DeckId::B } else { DeckId::A };
        let grids = timing(&s.decks[0])
            .zip(timing(&s.decks[1]))
            .map(|(a, b)| [a, b]);
        let matched = grids
            .as_ref()
            .and_then(|pair| self.match_target_with_grids(follower, Some(pair)).ok());
        let ranked = if o.mode >= 2 {
            ranking::rank(
                &s.decks[ix],
                &s.decks[1 - ix],
                snaps[ix].position.as_millis() as u64,
                snaps[1 - ix].position.as_millis() as u64,
                &data,
                (
                    snaps[ix].effective_speed,
                    matched.unwrap_or(snaps[1 - ix].effective_speed),
                ),
            )
        } else {
            ranking::Ranked::default()
        };
        let hits = ranked.hits;
        panel.set_energy_gap(o.energy && ranked.energy_gap);
        let [key, energy, unknown, phrase, global] = ranked.rejected;
        panel.set_filtered(crate::message_text::detail(|tr| {
            if ranked.rejected.iter().sum::<usize>() == 0 {
                return String::new();
            }
            format!(
                "{} · {} {key} · {} {energy} · {} {unknown} · {} {phrase} · {} {global}",
                tr("Filtered"),
                tr("Key"),
                tr("Energy"),
                tr("Unknown energy"),
                tr("Phrase"),
                tr("Global")
            )
        }));
        data.options = stored;
        let sig = signature(&s, direction, o);
        let route = choose_route(&data, o, &s.decks, hits.first().copied());
        let State {
            controls: c, decks, ..
        } = &mut *s;
        c.route = route;
        c.data = data;
        c.selection = Some(sig);
        c.best = hits.first().copied();
        let average = if hits.is_empty() {
            None
        } else {
            Some(hits.iter().map(|h| h.score).sum::<f32>() / hits.len() as f32)
        };
        let (yes, total) = c
            .data
            .outcomes
            .values()
            .fold((0u64, 0u64), |(a, b), &(y, t)| {
                (a + u64::from(y), b + u64::from(t))
            });
        panel.set_metrics(crate::message_text::detail(|tr| {
            format!(
                "{} {} · {} {} · {} {yes}/{total} ({})",
                tr("Suggestions"),
                hits.len(),
                tr("Mean confidence"),
                average.map_or_else(|| "—".into(), |v| format!("{:.0}%", v * 100.)),
                tr("Confirmed syncs"),
                if total == 0 {
                    "—".into()
                } else {
                    format!("{:.0}%", 100. * yes as f64 / total as f64)
                }
            )
        }));
        let suggestions = hits.iter().map(|h| crate::message_text::detail(|tr| {
            let shift = if h.energy_warning {
                format!(" · {}", tr("Dramatic energy shift"))
            } else { String::new() };
            let levels = h.levels.map_or_else(|| tr("Unknown"), |(from,to)| {
                format!("{:.0}→{:.0}% (Δ {:+.0} · {:.0}%)",
                    100.*from,100.*to,100.*h.energy_delta,100.*h.energy)
            });
            let keys = h.keys.map(|key| key.map_or_else(||tr("Unknown"), |k|k.describe(tr)));
            let source = &decks[ix];
            let target = &decks[1-ix];
            let name = |d: &Deck, phrase: analysis::Phrase| {
                if d.structure.section_view {
                    if let Some(section) = d.structure.list.iter().find(|e| e.start == phrase.start) {
                        return if section.label == section.kind { tr(&section.kind) } else { section.label.clone() };
                    }
                }
                tr(label(phrase.kind))
            };
            format!("{} {:.3} s → {} {:.3} s · {:.0}% · {} · {} {levels}{shift}\n{} {} → {} ({}) · {} → {} LUFS · {} {:.0}% · {} {:.0}%",
                name(source,h.a), h.a.start as f64 / 1000.,
                name(target,h.b), h.b.start as f64 / 1000., 100. * h.score,
                tr(h.description), tr("Energy"), tr("Key"), keys[0], keys[1], key_score(h.key, tr),
                measurements::passage_level(source,h.a.start.saturating_sub(1)),
                measurements::passage_level(target,h.b.start),
                tr("Phrase alignment"), 100. * h.alignment, tr("Blend smoothness"), 100. * h.smoothness)
        })).collect::<Vec<_>>();
        panel.set_suggestions(ModelRc::new(VecModel::from(suggestions)));
        panel.set_route(
            match route {
                Route::Phrase => "Phrase sync",
                Route::Beat => "Beat sync",
                Route::Bar => "Bar sync",
            }
            .into(),
        );
        panel.set_can_apply(
            c.checking.is_none()
                && c.outcome.is_none()
                && snaps.iter().all(|d| d.playing)
                && matched.is_some()
                && self.sync_session.borrow().is_none()
                && self.pending_sync.borrow().is_none()
                && (route != Route::Phrase || c.best.is_some()),
        );
    }
}
