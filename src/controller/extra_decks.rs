use super::*;
use crate::{
    cancellation::Cancellation,
    playback::{extra_decks::Channel, mixer_routing::Assignment},
};

pub(super) struct Load {
    slot: usize,
    engine: std::rc::Weak<DualDeckEngine>,
    cancel: Cancellation,
    result: Receiver<Result<Option<PreparedTrack>, String>>,
}
impl Drop for Load {
    fn drop(&mut self) {
        self.cancel.request();
    }
}

impl AudioController {
    pub(super) fn wire_extra_decks(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_clear_mixer_solos(move || {
            if let Some(c) = weak.upgrade() {
                let engine = c.engine.borrow();
                let mut channels = engine.extra_settings();
                for channel in &mut channels {
                    channel.strip.solo = false;
                }
                engine.set_extra_settings(channels);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_extra_action(move |slot, action| {
            if let Some(c) = weak.upgrade() {
                if let Err(e) = c.extra_action(slot, action) {
                    if let Some(ui) = c.ui.upgrade() {
                        ui.set_status(e.into());
                    }
                }
                c.poll_extra_decks();
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_extra_mix(move |slot, control, value| {
            if let Some(c) = weak.upgrade() {
                c.edit_extra(slot, control, value);
                c.poll_extra_decks();
            }
        });
    }
    fn edit_extra(&self, slot: i32, control: i32, value: f32) {
        let Ok(i) = usize::try_from(slot) else { return };
        if !self.ui.upgrade().is_some_and(|ui| ui.get_four_decks()) || !value.is_finite() {
            return;
        }
        let engine = self.engine.borrow();
        let mut settings = engine.extra_settings();
        let Some(channel) = settings.get_mut(i) else {
            return;
        };
        match control {
            0 => channel.volume = value,
            1 => channel.strip.assignment = Assignment::from_index(value as i32),
            2 => channel.strip.muted = value != 0.,
            3 if value != 0. && self.auto_queue.borrow().is_some() => {
                self.release_mix("Manual control. Enable solo again if needed.");
                return;
            }
            3 => channel.strip.solo = value != 0.,
            4..=8 => channel.eq[(control - 4) as usize] = f64::from(value),
            _ => return,
        }
        engine.set_extra_settings(settings);
    }
    fn extra_action(&self, slot: i32, action: i32) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        if !ui.get_four_decks()
            || self.pending_device_switch.borrow().is_some()
            || self.engine.borrow().output_failed()
        {
            return Err("Four-deck mixer unavailable".into());
        }
        let i = usize::try_from(slot)
            .ok()
            .filter(|v| *v < 2)
            .ok_or("Unknown mixer channel")?;
        let engine = self.engine.borrow();
        match action {
            0 | 1 => {
                if !self.storage_ready.get() {
                    return Err("Wait for the library to finish restoring.".into());
                }
                if self.extra_load.borrow().is_some() {
                    return Err("Finish the current C/D load first".into());
                }
                if engine.extra_playing(i) {
                    return Err("Pause the deck before replacing its track".into());
                }
                let path = if action == 1 {
                    Some(
                        self.library
                            .borrow()
                            .selected_path()
                            .ok_or("Choose a library track first")?,
                    )
                } else {
                    None
                };
                let pick = self.picker.clone();
                let cancel = Cancellation::default();
                let token = cancel.clone();
                let (tx, result) = std::sync::mpsc::sync_channel(1);
                std::thread::Builder::new()
                    .name("mixer-deck-load".into())
                    .spawn(move || {
                        let work = (|| {
                            token.check()?;
                            let Some(path) = path.or_else(|| pick()) else {
                                return Ok(None);
                            };
                            token.check()?;
                            PreparedTrack::open_cancellable(&path, &token).map(Some)
                        })();
                        let _ = tx.send(work);
                    })
                    .map_err(|e| e.to_string())?;
                *self.extra_load.borrow_mut() = Some(Load {
                    slot: i,
                    engine: Rc::downgrade(&engine),
                    cancel,
                    result,
                });
            }
            2 => {
                if self
                    .extra_load
                    .borrow()
                    .as_ref()
                    .is_some_and(|load| load.slot == i)
                {
                    return Err("Track is loading".into());
                }
                engine.extra_play(i, !engine.extra_playing(i))?
            }
            3 => engine.extra_cue(i, !engine.extra_cued(i))?,
            4 => {
                let mut settings = engine.extra_settings();
                settings[i] = Channel::default();
                engine.set_extra_settings(settings);
                if engine.extra_cued(i) {
                    engine.extra_cue(i, false)?;
                }
            }
            5 => engine.clear_extra_clip(i),
            _ => return Err("Unknown mixer action".into()),
        }
        Ok(())
    }
    pub(super) fn poll_extra_decks(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let engine = self.engine.borrow();
        self.sync_mixer_mode(&engine, &ui);
        let mut pending = self.extra_load.borrow_mut();
        if pending.as_ref().is_some_and(|job| {
            !ui.get_four_decks()
                || self.pending_device_switch.borrow().is_some()
                || !job
                    .engine
                    .upgrade()
                    .is_some_and(|previous| Rc::ptr_eq(&previous, &engine))
        }) {
            if let Some(job) = pending.as_ref() {
                job.cancel.request();
            }
        }
        if let Some(result) = pending
            .as_ref()
            .map(|job| job.result.try_recv())
            .filter(|r| !matches!(r, Err(TryRecvError::Empty)))
        {
            let job = pending.take().expect("a completed mixer load");
            if !job.cancel.is_cancelled() {
                let result = result
                    .map_err(|_| "Mixer load worker stopped".to_string())
                    .and_then(|r| r)
                    .and_then(|track| {
                        if let Some(track) = track {
                            engine.extra_install(job.slot, track, Duration::ZERO)?;
                            if let Some((waveform, bpm, title)) = engine.extra_overview(job.slot) {
                                let model = ModelRc::new(VecModel::from(waveform.to_vec()));
                                let view = crate::DeckSlotData {
                                    title: title.into(),
                                    bpm: bpm.map(|v| format!("{v:.1}").into()).unwrap_or_default(),
                                    ..Default::default()
                                };
                                if job.slot == 0 {
                                    ui.set_deck_c_data(view);
                                    ui.set_deck_c_waveform(model);
                                } else {
                                    ui.set_deck_d_data(view);
                                    ui.set_deck_d_waveform(model);
                                }
                            }
                            self.note_extra_mix_install(job.slot);
                            Ok(())
                        } else {
                            Ok(())
                        }
                    });
                if let Err(e) = result {
                    ui.set_status(e.into());
                }
            }
        }
        if !ui.get_four_decks() {
            return;
        }
        let settings = engine.extra_settings();
        let any_solo =
            ui.get_mixer_solo_a() || ui.get_mixer_solo_b() || settings.iter().any(|c| c.strip.solo);
        let rows: Vec<_> = settings
            .into_iter()
            .enumerate()
            .map(|(i, c)| {
                let view = engine.extra_view(i);
                let loaded = view.is_some();
                let playing = engine.extra_playing(i);
                let (title, pos, duration, peak) = view.unwrap_or_default();
                let time = |d: Duration| format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60);
                crate::ExtraMixerRow {
                    title: title.into(),
                    time: if loaded {
                        format!("{} / {}", time(pos), time(duration)).into()
                    } else {
                        Default::default()
                    },
                    loaded,
                    playing,
                    active: playing && engine.extra_routed(i),
                    clipped: engine.extra_clipped(i),
                    solo_blocked: any_solo && !c.strip.solo,
                    master_muted: engine.master_volume() <= 0.,
                    busy: pending.as_ref().is_some_and(|j| j.slot == i),
                    peak: if peak.is_finite() { peak } else { 1. },
                    progress: if duration.is_zero() {
                        0.
                    } else {
                        (pos.as_secs_f64() / duration.as_secs_f64()).clamp(0., 1.) as f32
                    },
                    volume: c.volume,
                    assigned: match c.strip.assignment {
                        Assignment::Left => 0,
                        Assignment::Center => 1,
                        Assignment::Right => 2,
                    },
                    muted: c.strip.muted,
                    solo: c.strip.solo,
                    cued: engine.extra_cued(i),
                    cue_available: engine.preview_route_available(),
                    trim: c.eq[0] as f32,
                    low: c.eq[1] as f32,
                    mid: c.eq[2] as f32,
                    high: c.eq[3] as f32,
                    filter: c.eq[4] as f32,
                }
            })
            .collect();
        let old = ui.get_extra_rows();
        if let Some(model) = old
            .as_any()
            .downcast_ref::<VecModel<crate::ExtraMixerRow>>()
        {
            if model.row_count() == rows.len() {
                for (i, row) in rows.into_iter().enumerate() {
                    if model.row_data(i).as_ref() != Some(&row) {
                        model.set_row_data(i, row);
                    }
                }
                return;
            }
        }
        ui.set_extra_rows(ModelRc::new(VecModel::from(rows)));
    }
}
