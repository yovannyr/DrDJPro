//! Automix settings are fetched once per library and saved on explicit request.
use crate::{
    controller::AudioController, library_store::smart_playlists::MixPreferences, AppWindow,
    PlanningDialog,
};
use std::{
    rc::Rc,
    sync::mpsc::{Receiver, TryRecvError},
};

#[derive(Default)]
pub(in crate::controller) struct State {
    generation: Option<u64>,
    pending: Option<Pending>,
}

struct Pending {
    submitted: MixPreferences,
    saving: bool,
    reply: Receiver<Result<MixPreferences, String>>,
}

pub(super) fn selection(panel: &PlanningDialog<'_>) -> MixPreferences {
    MixPreferences {
        seconds: panel.get_auto_seconds(),
        tempo: panel.get_auto_tempo(),
        same_genre: panel.get_auto_same_genre(),
        flow: panel.get_auto_flow(),
        auto_play: panel.get_auto_play(),
        skip_trim: panel.get_auto_skip_trim(),
        play_seconds: panel.get_auto_play_seconds(),
        limit_seconds: panel.get_auto_limit_seconds(),
    }
}

fn apply(panel: &PlanningDialog<'_>, settings: MixPreferences) {
    panel.set_auto_seconds(settings.seconds);
    panel.set_auto_tempo(settings.tempo);
    panel.set_auto_same_genre(settings.same_genre);
    panel.set_auto_flow(settings.flow);
    panel.set_auto_play(settings.auto_play);
    panel.set_auto_skip_trim(settings.skip_trim);
    panel.set_auto_play_seconds(settings.play_seconds);
    panel.set_auto_limit_seconds(settings.limit_seconds);
}

impl AudioController {
    pub(in crate::controller) fn wire_mix_preferences(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.planning_dialog().on_save_auto_settings(move || {
            let Some(controller) = weak.upgrade() else {
                return;
            };
            let Some(view) = controller.ui.upgrade() else {
                return;
            };
            let panel = view.planning_dialog();
            let mut state = controller.mix_preferences.borrow_mut();
            let submitted = selection(&panel);
            let submitted_reply = controller
                .persistence
                .borrow()
                .as_ref()
                .filter(|_| {
                    controller.storage_ready.get()
                        && state.generation == Some(controller.library_generation.get())
                })
                .and_then(|worker| {
                    worker
                        .smart_playlists()
                        .begin_mix_preferences(Some(submitted))
                        .ok()
                });
            // A save supersedes a pending read. Writes still run in FIFO order.
            if let Some(reply) = submitted_reply {
                state.pending = Some(Pending {
                    submitted,
                    saving: true,
                    reply,
                });
                panel.set_playlist_storage_status(Default::default());
            } else {
                panel.set_playlist_storage_status("Could not save Automix settings.".into());
            }
        });
    }

    pub(in crate::controller) fn poll_mix_preferences(&self) {
        if !self.storage_ready.get() {
            return;
        }
        let mut state = self.mix_preferences.borrow_mut();
        let generation = self.library_generation.get();
        if state.generation != Some(generation) {
            let store = self.persistence.borrow();
            let Some(worker) = store.as_ref() else { return };
            let Some(ui) = self.ui.upgrade() else { return };
            let panel = ui.planning_dialog();
            if state.generation.is_some() {
                apply(&panel, MixPreferences::default());
            }
            state.generation = Some(generation);
            state.pending = match worker.smart_playlists().begin_mix_preferences(None) {
                Ok(reply) => Some(Pending {
                    submitted: selection(&panel),
                    saving: false,
                    reply,
                }),
                Err(_) => {
                    panel.set_playlist_storage_status("Could not load Automix settings.".into());
                    None
                }
            };
            return;
        }
        let Some(pending) = state.pending.as_ref() else {
            return;
        };
        let result = match pending.reply.try_recv() {
            Ok(result) => result.ok(),
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) => return,
        };
        let saving = pending.saving;
        let submitted = pending.submitted;
        state.pending = None;
        drop(state);
        let Some(ui) = self.ui.upgrade() else { return };
        let panel = ui.planning_dialog();
        match result {
            None => panel.set_playlist_storage_status(if saving {
                "Could not save Automix settings.".into()
            } else {
                "Could not load Automix settings.".into()
            }),
            // A late reply must not replace newer edits or report those as saved.
            Some(_) if selection(&panel) != submitted => {}
            Some(_) if saving => {
                panel.set_playlist_storage_status("Automix settings saved.".into())
            }
            Some(settings) if !panel.get_auto_active() => apply(&panel, settings),
            Some(_) => {}
        }
    }
}
