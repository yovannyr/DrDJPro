use super::*;
use crate::{
    beatgrid::{BeatGrid, GridDraft},
    TrackTap,
};
use std::{collections::VecDeque, time::Instant};

/// Keep only the most recent eight taps, on the GUI thread.
#[derive(Default)]
pub(super) struct Taps(VecDeque<(Instant, Option<Duration>)>);
impl Taps {
    fn expire(&mut self, now: Instant) -> bool {
        if self
            .0
            .back()
            .is_some_and(|(last, _)| now.duration_since(*last) >= Duration::from_secs(5))
        {
            self.0.clear();
            true
        } else {
            false
        }
    }
    pub(super) fn record(&mut self, now: Instant, source: Option<Duration>) -> Option<f64> {
        self.expire(now);
        if self.0.back().is_some_and(|(_, pos)| {
            pos.is_some() != source.is_some() || pos.zip(source).is_some_and(|(a, b)| b <= a)
        }) {
            self.0.clear();
        }
        if self.0.len() == 8 {
            self.0.pop_front();
        }
        self.0.push_back((now, source));
        if self.0.len() < 4 {
            return None;
        }
        let n = (self.0.len() - 1) as f64;
        // Measured track time accounts for deck pitch during playback. Paused input uses the wall clock.
        let interval = |(a, x): &(Instant, Option<Duration>),
                        (b, y): &(Instant, Option<Duration>)| {
            x.zip(*y)
                .map_or_else(|| b.duration_since(*a), |(from, to)| to - from)
                .as_secs_f64()
        };
        let mean = interval(&self.0[0], self.0.back()?) / n;
        if mean <= 0. {
            return None;
        }
        let variance = self
            .0
            .iter()
            .skip(1)
            .zip(&self.0)
            .map(|(b, a)| (interval(a, b) - mean).powi(2))
            .sum::<f64>()
            / n;
        let bpm = 60. / mean;
        (variance.sqrt() / mean <= 0.10 && (40.0..=240.0).contains(&bpm)).then_some(bpm)
    }
}
pub(super) struct Session {
    id: DeckId,
    source: Arc<crate::waveform::DetailPeaks>,
    path: Arc<std::path::Path>,
    grid: Option<BeatGrid>,
    base: Option<BeatGrid>,
    taps: Taps,
    anchor: Option<Duration>,
    generation: u64,
    applied: bool,
}
impl AudioController {
    pub(super) fn wire_track_tap(self: &Rc<Self>, ui: &AppWindow) {
        let p = ui.global::<TrackTap>();
        let weak = Rc::downgrade(self);
        p.on_open_track(move |index| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let p = ui.global::<TrackTap>();
                    p.set_count(0);
                    p.set_bpm(Default::default());
                    p.set_active(false);
                    p.set_status(Default::default());
                    p.set_title(Default::default());
                    c.track_tap.borrow_mut().take();
                    let id = if index == 1 { DeckId::B } else { DeckId::A };
                    let snap = c.engine.borrow().snapshot(id);
                    p.set_title(snap.title.into());
                    let result = (|| -> Result<(), String> {
                        let path = snap.path.ok_or("Load a track first")?;
                        let source = snap.detail.ok_or("Track waveform is unavailable")?;
                        let base = c.library.borrow().grid(&path);
                        if base.is_some() && base != snap.grid {
                            return Err("Track or grid changed. Reopen tap tempo.".into());
                        }
                        if base.is_some_and(|g| g.is_locked())
                            || snap.grid.is_some_and(|g| g.is_locked())
                        {
                            return Err("Beatgrid is locked; unlock it in Prepare".into());
                        }
                        if [base, snap.grid]
                            .into_iter()
                            .flatten()
                            .any(|g| !g.is_constant_tempo())
                        {
                            return Err("Use the grid editor for a variable-tempo track.".into());
                        }
                        if c.grid_editors.borrow()[Self::grid_index(id)].is_some() {
                            return Err("Finish the open grid draft first".into());
                        }
                        *c.track_tap.borrow_mut() = Some(Session {
                            id,
                            source,
                            path,
                            grid: snap.grid,
                            base,
                            taps: Default::default(),
                            anchor: None,
                            generation: c.library_generation.get(),
                            applied: false,
                        });
                        Ok(())
                    })();
                    p.set_active(result.is_ok());
                    if let Err(err) = result {
                        p.set_status(err.into());
                    }
                    ui.open_dialog(crate::DialogPage::TrackTap);
                }
            }
        });
        let weak = Rc::downgrade(self);
        p.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.track_tap.borrow_mut().take();
                if let Some(ui) = c.ui.upgrade() {
                    ui.close_dialog(crate::DialogPage::TrackTap);
                }
            }
        });
        let weak = Rc::downgrade(self);
        p.on_tap(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let p = ui.global::<TrackTap>();
                    if let Err(err) = c.record_track_tap(&p) {
                        p.set_active(false);
                        p.set_status(err.into());
                        c.track_tap.borrow_mut().take();
                    }
                }
            }
        });
    }
    fn record_track_tap(&self, p: &TrackTap<'_>) -> Result<(), String> {
        let mut state = self.track_tap.borrow_mut();
        let s = state.as_mut().ok_or("Load a track first")?;
        if s.applied {
            return Ok(());
        }
        let snap = self.engine.borrow().snapshot(s.id);
        if snap
            .detail
            .as_ref()
            .is_none_or(|d| !Arc::ptr_eq(d, &s.source))
            || snap.grid != s.grid
            || self.library_generation.get() != s.generation
            || self.library.borrow().grid(&s.path) != s.base
            || !self.can_control_deck(s.id)
        {
            return Err("Track or grid changed. Reopen tap tempo.".into());
        }
        let now = Instant::now();
        let bpm = s.taps.record(now, snap.playing.then_some(snap.position));
        if s.taps.0.len() == 1 {
            s.anchor = Some(snap.position);
        }
        p.set_count(s.taps.0.len() as i32);
        let Some(bpm) = bpm else { return Ok(()) };
        let value = format!("{bpm:.2}");
        let mut draft = GridDraft::new(
            s.grid,
            bpm,
            s.anchor.unwrap_or(snap.position),
            snap.duration,
        )?;
        draft.set_bpm(&value)?;
        let id = s.id;
        let path = s.path.clone();
        s.applied = true;
        drop(state);
        self.publish_deck_grid(id, path, draft.value())?;
        p.set_bpm(value.into());
        p.set_active(false);
        p.set_status("Tapped tempo applied to track.".into());
        Ok(())
    }
    pub(super) fn poll_track_tap(&self) {
        if let Some(s) = self.track_tap.borrow_mut().as_mut() {
            if !s.applied && s.taps.expire(Instant::now()) {
                s.anchor = None;
                if let Some(ui) = self.ui.upgrade() {
                    ui.global::<TrackTap>().set_count(0);
                }
            }
        }
    }
}
