use super::*;
use crate::playback::{
    master_dynamics::{Extras, DEFAULTS, VENUES, VENUE_EXTRAS},
    mixer_routing::{PresetInfo, PresetText},
};
use crate::MasteringDesk;

impl AudioController {
    pub(super) fn wire_mastering(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_mastering_reorder(move |stage, position| {
            let Some(c) = weak.upgrade() else { return };
            let engine = c.engine.borrow();
            let mut values = engine.mastering.settings();
            let Some(code) = crate::playback::master_dynamics::move_stage(
                values[0],
                stage as u8,
                position as usize,
            ) else {
                return;
            };
            values[0] = code;
            if engine.mastering.set(values).is_ok() {
                drop(engine);
                c.publish_mastering();
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_mastering_edit(move |i, v| {
            let Some(c) = weak.upgrade() else { return };
            let engine = c.engine.borrow();
            let mut values = engine.mastering.settings();
            let mut extra = engine.mastering.extras();
            match i {
                0..=31 => values[i as usize] = v,
                32 => extra.mono_bass_hz = v,
                33..=35 => extra.bands[(i - 33) as usize] = v >= 0.5,
                _ => return,
            }
            if let Err(error) = engine.mastering.set_full(values, extra) {
                if let Some(ui) = c.ui.upgrade() {
                    ui.set_status(error.into());
                }
            }
            drop(engine);
            c.publish_mastering();
        });
        let desk = ui.global::<MasteringDesk>();
        let weak = Rc::downgrade(self);
        desk.on_choose(move |index| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            c.show_mastering_slot(&ui, index);
        });
        let weak = Rc::downgrade(self);
        desk.on_reset_meters(move || {
            if let Some(c) = weak.upgrade() {
                c.engine.borrow().master_meter.reset();
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_mastering_preset(move |index, save| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if let Err(message) = c.apply_mastering_preset(&ui, index, save) {
                ui.set_status(message.into());
            }
        });
        self.refresh_mastering_slots(ui);
        self.publish_mastering();
    }

    pub(super) fn refresh_mastering_slots(&self, ui: &AppWindow) {
        let desk = ui.global::<MasteringDesk>();
        let infos = self.engine.borrow().mastering_info.get();
        let names = infos
            .iter()
            .map(|p| slint::SharedString::from(p.name.as_str()))
            .collect::<Vec<_>>();
        desk.set_names(ModelRc::new(VecModel::from(names)));
        self.show_mastering_slot(ui, desk.get_slot());
    }

    fn show_mastering_slot(&self, ui: &AppWindow, index: i32) {
        let desk = ui.global::<MasteringDesk>();
        let engine = self.engine.borrow();
        let mut info = PresetInfo {
            venue: engine.mastering_venue.get(),
            ..Default::default()
        };
        if (7..=10).contains(&index) {
            let slot = (index - 7) as usize;
            if engine.mastering_presets.get()[slot].is_some() {
                info = engine.mastering_info.get()[slot];
            }
        }
        desk.set_name(info.name.as_str().into());
        desk.set_description(info.description.as_str().into());
        desk.set_venue(i32::from(info.venue));
    }

    fn apply_mastering_preset(&self, ui: &AppWindow, index: i32, save: bool) -> Result<(), String> {
        let engine = self.engine.borrow();
        if save {
            if !(7..=10).contains(&index)
                || !self.storage_ready.get()
                || !self.mixer_writable.get()
                || self.persistence.borrow().is_none()
            {
                return Err("Mastering preset storage unavailable".into());
            }
            let slot = (index - 7) as usize;
            let desk = ui.global::<MasteringDesk>();
            let mut presets = engine.mastering_presets.get();
            let mut info = engine.mastering_info.get();
            presets[slot] = Some(engine.mastering.settings());
            info[slot] = PresetInfo {
                name: PresetText::new(desk.get_name().as_str())?,
                description: PresetText::new(desk.get_description().as_str())?,
                venue: desk.get_venue().clamp(0, 6) as u8,
                extras: engine.mastering.extras(),
            };
            let old_values = engine.mastering_presets.replace(presets);
            let old_info = engine.mastering_info.replace(info);
            let old_venue = engine.mastering_venue.replace(info[slot].venue);
            drop(engine);
            if let Err(error) = self.flush_mixer_session() {
                let engine = self.engine.borrow();
                engine.mastering_presets.set(old_values);
                engine.mastering_info.set(old_info);
                engine.mastering_venue.set(old_venue);
                return Err(error);
            }
            self.refresh_mastering_slots(ui);
            ui.set_status("Mastering preset saved".into());
        } else {
            let (values, extras, venue) = match index {
                0 => (DEFAULTS, Extras::default(), 0),
                1..=6 => {
                    let i = (index - 1) as usize;
                    (VENUES[i], VENUE_EXTRAS[i], index as u8)
                }
                7..=10 => {
                    let i = (index - 7) as usize;
                    let info = engine.mastering_info.get()[i];
                    let values =
                        engine.mastering_presets.get()[i].ok_or("Empty mastering preset slot")?;
                    (values, info.extras, info.venue)
                }
                _ => return Err("Invalid mastering settings".into()),
            };
            engine.mastering.set_full(values, extras)?;
            engine.mastering_venue.set(venue);
            engine.master_meter.reset();
            drop(engine);
            self.show_mastering_slot(ui, index);
        }
        self.publish_mastering();
        Ok(())
    }
    pub(super) fn publish_mastering(&self) {
        if let Some(ui) = self.ui.upgrade() {
            let engine = self.engine.borrow();
            let settings = engine.mastering.settings();
            let order = crate::playback::master_dynamics::stage_order(settings[0]);
            let names = order.map(|stage| ["Comp", "EQ", "MB", "M/S", "Exc"][stage as usize]);
            ui.set_mastering_order(format!("{} → Lim", names.join(" → ")).into());
            let extra = engine.mastering.extras();
            let mut values = Vec::with_capacity(36);
            values.extend(settings);
            values.push(extra.mono_bass_hz);
            values.extend(extra.bands.map(|on| if on { 1. } else { 0. }));
            ui.set_mastering_values(ModelRc::new(VecModel::from(values)));
            let target = match engine.mastering_venue.get() {
                1 => -6,
                2 => -8,
                3 => -14,
                _ => 0,
            };
            ui.global::<MasteringDesk>().set_lufs_target(target);
        }
    }
    pub(super) fn poll_mastering(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let engine = self.engine.borrow();
        let [input, output, comp, lim] = engine.mastering.meters();
        if let Err(error) = engine.master_meter.select(ui.get_mastering_open()) {
            ui.set_mastering_meter(error.into());
            return;
        }
        if !ui.get_mastering_open() {
            return;
        }
        let level = |v: f32| {
            if v > 1e-6 {
                format!("{:.1}", 20. * v.log10())
            } else {
                "−∞".into()
            }
        };
        let reading = engine.master_meter.reading();
        let desk = ui.global::<MasteringDesk>();
        let db = |v: f32| 20. * v.max(1e-6).log10();
        let reduction = |v: f32| -db(1. - v);
        let loudness = reading.and_then(|m| m.lufs);
        let meter = |v: Option<f64>| v.map_or_else(|| "—".into(), |x| format!("{x:.1}"));
        desk.set_input(((db(input) + 60.) / 60.).clamp(0., 1.));
        desk.set_output(((db(output) + 60.) / 60.).clamp(0., 1.));
        desk.set_compression((reduction(comp) / 24.).clamp(0., 1.));
        desk.set_limiting((reduction(lim) / 24.).clamp(0., 1.));
        desk.set_momentary(((loudness.unwrap_or(-23.) as f32 + 23.) / 23.).clamp(0., 1.));
        desk.set_high_hz(engine.master_meter.high_hz() as i32);
        ui.set_mastering_loudness(
            format!(
                "M {}   S {}   I {} LUFS    RMS {} dBFS    TP {} dBTP",
                meter(loudness),
                meter(reading.and_then(|m| m.short_lufs)),
                meter(reading.and_then(|m| m.integrated_lufs)),
                meter(reading.and_then(|m| m.rms_db)),
                meter(reading.and_then(|m| m.peak))
            )
            .into(),
        );
        ui.set_mastering_overload(reading.is_some_and(|r| r.overload));
        let bands = reading.map_or([0.; crate::playback::master_meter::BANDS], |r| r.spectrum);
        let values = bands.map(|v| ((20. * v.max(1e-6).log10() + 80.) / 80.).clamp(0., 1.));
        if let Some(model) = ui
            .get_mastering_spectrum()
            .as_any()
            .downcast_ref::<VecModel<f32>>()
        {
            for (i, v) in values.iter().copied().enumerate() {
                if model.row_data(i) != Some(v) {
                    model.set_row_data(i, v);
                }
            }
        } else {
            ui.set_mastering_spectrum(ModelRc::new(VecModel::from(values.to_vec())));
        }
        ui.set_mastering_meter(
            format!(
                "IN {} dBFS   OUT {} dBFS   GR Comp {:.1} dB   GR Lim {:.1} dB",
                level(input),
                level(output),
                -20. * (1. - comp).max(1e-6).log10(),
                -20. * (1. - lim).max(1e-6).log10()
            )
            .into(),
        );
    }
}
