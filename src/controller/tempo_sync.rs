use super::*;
use crate::{playback::DeckSnapshot, TempoSync};
mod following;
pub(super) mod monitor;

fn effective_bpm(snap: &DeckSnapshot) -> Option<f64> {
    bpm_at(snap.grid, snap.position, snap.tempo, snap.effective_speed)
}

fn bpm_at(
    grid: Option<crate::beatgrid::BeatGrid>,
    position: Duration,
    tempo: Option<crate::tempo::TempoEstimate>,
    speed: f64,
) -> Option<f64> {
    let base = grid
        .map(|g| g.bpm_at_position(position))
        .or_else(|| tempo.map(|t| t.bpm))?;
    let bpm = base * speed;
    (bpm.is_finite() && bpm > 0.).then_some(bpm)
}

fn beat(snap: &DeckSnapshot) -> slint::SharedString {
    snap.grid.map_or_else(
        || "—".into(),
        |grid| {
            let (bar, beat) = grid.bar_beat_at_ms(snap.position.as_millis() as u64);
            format!("{bar} / {beat}").into()
        },
    )
}

impl AudioController {
    pub(super) fn wire_tempo_sync(self: &Rc<Self>, ui: &AppWindow) {
        let panel = ui.global::<TempoSync>();
        let weak = Rc::downgrade(self);
        panel.on_choose_master(move |choice| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let panel = ui.global::<TempoSync>();
            if !(0..=2).contains(&choice) {
                return;
            }
            match c.transfer_master(choice) {
                Ok(()) => {
                    panel.set_master(choice);
                    panel.set_status(Default::default());
                }
                Err(e) => {
                    panel.set_master(
                        c.engaged_follower()
                            .map_or(2, |f| i32::from(f == DeckId::A)),
                    );
                    panel.set_status(e.into());
                }
            }
            c.tempo_sync_drawn.set(None);
            c.update_beat_monitor();
            c.refresh_tempo_sync();
        });
        let weak = Rc::downgrade(self);
        panel.on_open_monitor(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    c.tempo_sync_open.set(true);
                    c.tempo_sync_drawn.set(None);
                    ui.global::<TempoSync>().set_status(Default::default());
                    c.refresh_tempo_sync();
                    ui.open_dialog(crate::DialogPage::TempoSync);
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.tempo_sync_open.set(false);
                if let Some(ui) = c.ui.upgrade() {
                    ui.close_dialog(crate::DialogPage::TempoSync);
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_toggle(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let p = ui.global::<TempoSync>();
                    let target = c
                        .engaged_follower()
                        .unwrap_or_else(|| c.selected_follower(p.get_master()));
                    let result = c.toggle_sync(target);
                    p.set_status(result.err().unwrap_or_default().into());
                    c.tempo_sync_drawn.set(None);
                    c.update_beat_monitor();
                    c.refresh_tempo_sync();
                }
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_tap(move |index| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let id = if index == 0 { DeckId::A } else { DeckId::B };
                    if let Err(status) = c.tap_grid_draft(&ui, id) {
                        ui.set_status(status.into());
                    }
                }
            }
        });
    }

    fn tap_grid_draft(&self, ui: &AppWindow, id: DeckId) -> Result<(), String> {
        let snap = self.engine.borrow().snapshot(id);
        let estimate = {
            let mut editors = self.grid_editors.borrow_mut();
            let e = editors[Self::grid_index(id)]
                .as_mut()
                .ok_or("Open Edit Grid first")?;
            if e.stored_base.is_some_and(|g| g.is_locked())
                || !snap
                    .detail
                    .as_ref()
                    .is_some_and(|source| Arc::ptr_eq(source, &e.source))
            {
                return Err("Grid draft is unavailable.".into());
            }
            e.taps.record(
                std::time::Instant::now(),
                snap.playing.then_some(snap.position),
            )
        };
        let text = format!("{:.2}", estimate.ok_or("Tap several steady beats.")?);
        match id {
            DeckId::A => ui.set_left_grid_draft_bpm(text.into()),
            DeckId::B => ui.set_right_grid_draft_bpm(text.into()),
        }
        self.change_grid_draft(id, GridAction::Tempo)?;
        ui.set_status("Tapped tempo applied to grid draft.".into());
        Ok(())
    }

    pub(super) fn refresh_tempo_sync(&self) {
        if !self.tempo_sync_open.get() {
            return;
        }
        let now = std::time::Instant::now();
        if self
            .tempo_sync_drawn
            .get()
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(80))
        {
            return;
        }
        self.tempo_sync_drawn.set(Some(now));
        let Some(ui) = self.ui.upgrade() else { return };
        let panel = ui.global::<TempoSync>();
        let engaged = self.engaged_follower();
        let target = engaged.unwrap_or_else(|| self.selected_follower(panel.get_master()));
        panel.set_engaged(engaged.is_some());
        panel.set_preparing(self.pending_sync.borrow().is_some());
        panel.set_quantize(ui.get_quantize_enabled());
        let unavailable = if engaged.is_some() {
            None
        } else {
            self.sync_start_ready(target).err()
        };
        panel.set_can_toggle(unavailable.is_none());
        panel.set_unavailable(unavailable.unwrap_or_default().into());
        let engine = self.engine.borrow();
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        panel.set_left_beat(beat(&a));
        panel.set_right_beat(beat(&b));
        let (own, reference) = if target == DeckId::A {
            (&a, &b)
        } else {
            (&b, &a)
        };
        let delta = effective_bpm(own)
            .zip(effective_bpm(reference))
            .map(|(x, y)| x - y);
        panel.set_delta(delta.map_or_else(|| "—".into(), |v| format!("{v:+.2}").into()));
        let phase = engine
            .sync_observation(target, crate::phase_sync::Alignment::Beat)
            .map(|(v, _, _)| v);
        panel.set_has_phase(phase.is_some());
        panel.set_phase(phase.unwrap_or_default().clamp(-0.5, 0.5) as f32);
        panel.set_phase_value(
            phase.map_or_else(|| "—".into(), |v| format!("{:+.1}°", v * 360.).into()),
        );
    }
}
