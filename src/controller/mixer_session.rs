use super::*;
use crate::playback::mixer_routing::{Assignment, Curve, Session};

#[cfg(test)]
#[test]
fn p1_01_layout_change_preserves_playing_extra_deck_and_cue() {
    i_slint_backend_testing::init_no_event_loop();
    let file = crate::test_support::wav_file(24_576, 48_000);
    let track = crate::playback::PreparedTrack::open(file.path()).unwrap();
    for slot in 0..2 {
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(4, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 4, 48_000));
        let controller =
            AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        ui.invoke_menu_dispatch(crate::MenuAction::FourSlots);
        controller.sync_mixer_mode(&engine, &ui);
        assert!(engine.mixer_routing().1);
        engine
            .extra_install(slot, track.clone(), Duration::ZERO)
            .unwrap();
        engine.extra_play(slot, true).unwrap();
        engine.extra_cue(slot, true).unwrap();
        let gains = engine.routed_gains();
        ui.invoke_menu_dispatch(crate::MenuAction::TwoDecks);
        assert!(ui.get_four_decks());
        assert!(ui.get_status().contains("Pause C and D"));
        assert!(engine.extra_playing(slot) && engine.extra_cued(slot));
        assert_eq!(engine.routed_gains(), gains);
        engine.extra_play(slot, false).unwrap();
        ui.invoke_menu_dispatch(crate::MenuAction::TwoDecks);
        controller.sync_mixer_mode(&engine, &ui);
        assert!(!ui.get_four_decks() && !engine.mixer_routing().1);
    }
}

impl AudioController {
    pub(super) fn wire_mixer_routing(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_block_deck_change(move |four| {
            let Some(c) = weak.upgrade() else { return true };
            let Some(ui) = c.ui.upgrade() else {
                return true;
            };
            let engine = c.engine.borrow();
            c.block_deck_change(&engine, &ui, four)
        });
        let weak = Rc::downgrade(self);
        ui.on_assign_mixer_channel(move |deck, channel| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if let Err(message) = c.guard_mixer_routing() {
                ui.set_status(message.into());
                return;
            }
            let engine = c.engine.borrow();
            let mut session = engine.mixer_session();
            let mut routing = session.routing;
            let four = session.four_decks;
            if four == ui.get_four_decks() && routing.assign(four, deck as usize, channel as usize)
            {
                session.reroute(routing, four);
                engine.install_channels(&session);
                Self::show_channels(&ui, &session);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_set_crossfade_shape(move |shape, bypass| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let curve = match shape {
                0 => Curve::Linear,
                1 => Curve::EqualPower,
                2 => Curve::Smooth,
                _ => return,
            };
            if bypass && c.auto_queue.borrow().is_some() {
                c.release_mix("Manual control. Enable crossfader bypass again if needed.");
                return;
            }
            c.engine.borrow().set_crossfade(curve, bypass);
            ui.set_mixer_curve(shape);
            ui.set_mixer_bypass(bypass);
        });
    }

    // Both layouts can have different permutations. Rerouting swaps complete
    // channel strips, including the side of the crossfader used by Automix.
    pub(super) fn guard_mixer_routing(&self) -> Result<(), &'static str> {
        if self.auto_queue.try_borrow().is_ok_and(|run| run.is_none()) {
            Ok(())
        } else {
            Err("Take over from Automix before changing deck count or mixer channels.")
        }
    }

    fn block_deck_change(&self, engine: &DualDeckEngine, ui: &AppWindow, four: bool) -> bool {
        if let Err(message) = self.guard_mixer_routing() {
            ui.set_status(message.into());
            return true;
        }
        if !four && (0..2).any(|i| engine.extra_playing(i)) {
            ui.set_status("Pause C and D before switching to two decks.".into());
            return true;
        }
        false
    }

    pub(super) fn sync_mixer_mode(&self, engine: &DualDeckEngine, ui: &AppWindow) {
        let (routing, four) = engine.mixer_routing();
        if four != ui.get_four_decks() {
            if self.block_deck_change(engine, ui, !four) {
                ui.set_four_decks(four);
                return;
            }
            let mut session = engine.mixer_session();
            session.reroute(routing, !four);
            engine.install_channels(&session);
            Self::show_channels(ui, &session);
        }
    }

    pub(super) fn restore_mixer_session(&self, saved: Result<Option<Session>, String>) {
        // Never save the default mixer over a session that could not be installed.
        self.mixer_writable.set(false);
        let Some(ui) = self.ui.upgrade() else { return };
        let session = match saved {
            Ok(Some(session)) => session,
            Ok(None) => {
                self.saved_mixer.set(None);
                self.mixer_writable.set(true);
                return;
            }
            Err(error) => {
                ui.set_status(format!("Mixer settings preserved: {error}").into());
                return;
            }
        };
        let engine = self.engine.borrow();
        if self.block_deck_change(&engine, &ui, session.four_decks) {
            ui.set_status(
                "Mixer in use. Saved settings preserved. Restart to restore and enable saving."
                    .into(),
            );
            return;
        }
        if let Err(error) = engine
            .mastering
            .set_full(session.mastering, session.mastering_extras)
        {
            ui.set_status(error.into());
            return;
        }
        engine.mastering_presets.set(session.mastering_presets);
        engine.mastering_info.set(session.mastering_info);
        engine.mastering_venue.set(session.mastering_venue);
        drop(engine);
        self.publish_mastering();
        self.refresh_mastering_slots(&ui);
        self.engine.borrow().install_channels(&session);
        self.engine.borrow().set_master_volume(session.master);
        ui.set_four_decks(session.four_decks);
        Self::show_channels(&ui, &session);
        self.saved_mixer.set(Some(session));
        self.mixer_writable.set(true);
    }

    fn show_channels(ui: &AppWindow, session: &Session) {
        let [a, b, c, d] = session.routing.order(session.four_decks).map(i32::from);
        ui.set_mixer_channel_a(a);
        ui.set_mixer_channel_b(b);
        ui.set_mixer_channel_c(c);
        ui.set_mixer_channel_d(d);
        ui.set_mixer_bypass(session.routing.bypass);
        ui.set_mixer_curve(match session.routing.curve {
            Curve::Linear => 0,
            Curve::EqualPower => 1,
            Curve::Smooth => 2,
        });
        let index = |route| match route {
            Assignment::Left => 0,
            Assignment::Center => 1,
            Assignment::Right => 2,
        };
        ui.set_mixer_assign_a(index(session.strips[0].assignment));
        ui.set_mixer_assign_b(index(session.strips[1].assignment));
        ui.set_mixer_mute_a(session.strips[0].muted);
        ui.set_mixer_mute_b(session.strips[1].muted);
        ui.set_mixer_solo_a(session.strips[0].solo);
        ui.set_mixer_solo_b(session.strips[1].solo);
        ui.set_mixer_master(session.master);
        ui.set_crossfader(session.levels.crossfader);
        ui.set_channel_a(session.levels.channel_a);
        ui.set_channel_b(session.levels.channel_b);
        let [a, b] = session.eq.map(Session::eq_settings);
        ui.set_eq_trim_a(a.trim as f32);
        ui.set_eq_trim_b(b.trim as f32);
        ui.set_eq_low_a(a.low as f32);
        ui.set_eq_low_b(b.low as f32);
        ui.set_eq_mid_a(a.mid as f32);
        ui.set_eq_mid_b(b.mid as f32);
        ui.set_eq_high_a(a.high as f32);
        ui.set_eq_high_b(b.high as f32);
        ui.set_eq_filter_a(a.filter as f32);
        ui.set_eq_filter_b(b.filter as f32);
    }

    pub(super) fn flush_mixer_session(&self) -> Result<(), String> {
        if !self.mixer_writable.get() {
            return Ok(());
        }
        let now = self.engine.borrow().mixer_session();
        let before = self.saved_mixer.get();
        if before != Some(now) {
            if let Some(worker) = self.persistence.borrow().as_ref() {
                worker.flush_mixer(before, now)?;
                self.saved_mixer.set(Some(now));
            }
        }
        Ok(())
    }
}
