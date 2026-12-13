//! Take one compact snapshot on the UI thread. Only the MIDI worker writes notes.
use super::{
    dispatch,
    profile::{self, Binding, Target},
};
use crate::AppWindow;
use slint::Model;

const SWITCHES: [Target; 16] = [
    Target::Play,
    Target::Sync,
    Target::Cue,
    Target::Headphones,
    Target::Loop,
    Target::Keylock,
    Target::FxEnable,
    Target::FxSlot1,
    Target::FxSlot2,
    Target::FxSlot3,
    Target::Vinyl,
    Target::SplitCue,
    Target::Mute,
    Target::Solo,
    Target::Quantize,
    Target::Censor,
];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lights([u32; 2]);

impl Lights {
    pub fn capture(ui: &AppWindow, holds: &dispatch::Holds) -> Self {
        let mut lights = Self::default();
        let samples = ui.get_sampler_slots();
        for (deck, cues) in [ui.get_left_hot_cues(), ui.get_right_hot_cues()]
            .into_iter()
            .enumerate()
        {
            let at_cue = if deck == 0 {
                ui.get_left_loaded() && !ui.get_left_playing()
            } else {
                ui.get_right_loaded() && !ui.get_right_playing()
            };
            for (index, target) in SWITCHES.into_iter().enumerate() {
                let held = holds.contains_key(&(target, deck as u8));
                let on = match target {
                    Target::Cue => at_cue || held,
                    Target::Censor => held,
                    _ => dispatch::target_value(ui, deck as u8, target) >= 0.5,
                };
                if on {
                    lights.0[deck] |= 1 << index;
                }
            }
            for (i, target) in profile::CUE_PADS.into_iter().enumerate() {
                if holds.contains_key(&(target, deck as u8))
                    || cues.row_data(i).is_some_and(|c| c.occupied)
                {
                    lights.0[deck] |= 1 << (SWITCHES.len() + i);
                }
            }
            let (mode, active_loop, token) = if deck == 0 {
                (
                    ui.get_left_performance_mode(),
                    ui.get_left_active_pad_loop(),
                    ui.get_left_performance_token(),
                )
            } else {
                (
                    ui.get_right_performance_mode(),
                    ui.get_right_active_pad_loop(),
                    ui.get_right_performance_token(),
                )
            };
            for (i, target) in profile::PERFORMANCE_PADS.into_iter().enumerate() {
                let slot = i as i32;
                let on = match mode {
                    0 => cues.row_data(i).is_some_and(|c| c.occupied),
                    2 => samples
                        .row_data(i)
                        .is_some_and(|s| s.playing || s.triggered),
                    3 => active_loop == slot,
                    4 => token == slot + 1,
                    5 => token == slot + 9,
                    _ => false,
                };
                if on || (mode < 4 && holds.contains_key(&(target, deck as u8))) {
                    lights.0[deck] |= 1 << (SWITCHES.len() + profile::CUE_PADS.len() + i);
                }
            }
        }
        lights
    }

    pub fn active(self, binding: &Binding) -> Option<bool> {
        if binding.key.status >> 4 != 9 {
            return None;
        }
        let bit = SWITCHES
            .iter()
            .chain(&profile::CUE_PADS)
            .chain(&profile::PERFORMANCE_PADS)
            .position(|t| *t == binding.target)?;
        Some(self.0[usize::from(binding.deck)] & (1 << bit) != 0)
    }
}
