//! Control-plane routing for the MC4000's four pads (no audio-thread state).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    HotCue,
    Sampler,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Cue { held: bool, delete: bool },
    Sample { play: bool },
}

#[derive(Default)]
pub struct Routing {
    // Only the Denon input uses this overlay. Generic mapped Hot Cues keep
    // using the previous Hot Cue/Sampler bank independently.
    stems: [StemPads; 2],
    modes: [Mode; 2],
    down: [u8; 2],
    denon_owned: [u8; 2],
    cues: [u8; 2],
    mode_down: [bool; 2],
}

#[derive(Default)]
struct StemPads {
    enabled: bool,
    switched: Option<std::time::Instant>,
    physical: u8,
    guarded: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DenonPad {
    Forward,
    Consume,
    Stem,
}

impl Routing {
    pub fn stems(&self, deck: usize) -> bool {
        self.stems[deck].enabled
    }

    pub fn denon_owns(&self, deck: usize, slot: usize) -> bool {
        slot < 4 && self.denon_owned[deck] & (1 << slot) != 0
    }

    pub fn stale_mode(&self, deck: usize, received: Option<std::time::Instant>) -> bool {
        received
            .zip(self.stems[deck].switched)
            .is_some_and(|(at, switch)| at < switch)
    }

    pub fn set_stems(&mut self, deck: usize, enabled: bool) {
        self.set_stems_at(deck, enabled, std::time::Instant::now());
    }

    pub fn set_stems_at(&mut self, deck: usize, enabled: bool, at: std::time::Instant) {
        let bank = &mut self.stems[deck];
        if bank.enabled == enabled {
            return;
        }
        bank.enabled = enabled;
        bank.switched = Some(at);
        // Keep both shifted and normal note numbers for a slot isolated
        // until all physical notes held across the switch have been released.
        bank.guarded |= (bank.physical | (bank.physical >> 4)) & 15;
        if enabled {
            self.down[deck] &= !self.denon_owned[deck];
            self.cues[deck] &= !self.denon_owned[deck];
            self.denon_owned[deck] = 0;
        }
    }

    pub fn reset_hardware(&mut self, practice: [u8; 2]) {
        let mut next = Self::default();
        for (deck, held) in practice.into_iter().enumerate() {
            let previous = &self.stems[deck];
            if previous.enabled || previous.guarded != 0 || held != 0 {
                let pads = &mut next.stems[deck];
                // An unplugged unit cannot release its old shifted alias.
                // Keep only the slot guard. One fresh release re-arms it.
                pads.guarded =
                    held | previous.guarded | ((previous.physical | (previous.physical >> 4)) & 15);
                pads.switched = Some(std::time::Instant::now());
            }
        }
        *self = next;
    }

    pub fn denon_pad(
        &mut self,
        deck: usize,
        slot: usize,
        held: bool,
        delete: bool,
        shift: bool,
        received: Option<std::time::Instant>,
    ) -> DenonPad {
        let bank = &mut self.stems[deck];
        let key = 1u8 << slot;
        let paired = key | (key << 4);
        let note = if delete { key << 4 } else { key };
        let was_down = bank.physical & paired != 0;
        let guarded = bank.guarded & key != 0;
        if !held {
            bank.physical &= !note;
            if bank.physical & paired == 0 {
                bank.guarded &= !key;
            }
            return if bank.enabled || guarded {
                DenonPad::Consume
            } else {
                DenonPad::Forward
            };
        }
        bank.physical |= note;
        if received
            .zip(bank.switched)
            .is_some_and(|(at, switch)| at < switch)
        {
            bank.guarded |= key;
            return DenonPad::Consume;
        }
        if guarded {
            return DenonPad::Consume;
        }
        if !bank.enabled {
            return DenonPad::Forward;
        }
        if delete || shift || was_down {
            return DenonPad::Consume;
        }
        DenonPad::Stem
    }

    pub fn mode(&self, deck: usize) -> Mode {
        self.modes[deck]
    }

    /// Toggle once per physical press, including NoteOn-zero releases.
    pub fn mode_edge(&mut self, deck: usize, held: bool) -> bool {
        let toggle = held && !self.mode_down[deck];
        self.mode_down[deck] = held;
        toggle
    }

    pub fn toggle(&mut self, deck: usize) {
        self.modes[deck] = match self.modes[deck] {
            Mode::HotCue => Mode::Sampler,
            Mode::Sampler => Mode::HotCue,
        };
        // Gedrueckte Pads bleiben gesperrt bis zum echten Release. Ein spaetes
        // NoteOff darf im neuen Modus keine andere Aktion ausloesen.
        self.cues[deck] = 0;
    }

    #[cfg(any(target_os = "windows", test))]
    pub fn cancel_cues(&mut self) {
        self.cues = [0; 2];
    }

    #[cfg(test)]
    fn pad(&mut self, deck: usize, slot: usize, held: bool, delete: bool) -> Option<Action> {
        self.pad_from(deck, slot, held, delete, true)
    }

    pub fn pad_from(
        &mut self,
        deck: usize,
        slot: usize,
        held: bool,
        delete: bool,
        denon: bool,
    ) -> Option<Action> {
        if deck >= 2 || slot >= 4 {
            return None;
        }
        let bit = 1 << (slot + if delete { 4 } else { 0 });
        if !held {
            if (self.denon_owned[deck] & bit != 0) != denon {
                return None;
            }
            self.down[deck] &= !bit;
            self.denon_owned[deck] &= !bit;
            let cue = self.cues[deck] & bit != 0;
            self.cues[deck] &= !bit;
            return cue.then_some(Action::Cue {
                held: false,
                delete,
            });
        }
        if self.down[deck] & bit != 0 {
            return None;
        }
        self.down[deck] |= bit;
        if denon {
            self.denon_owned[deck] |= bit;
        }
        match self.modes[deck] {
            Mode::HotCue => {
                self.cues[deck] |= bit;
                Some(Action::Cue { held: true, delete })
            }
            Mode::Sampler => Some(Action::Sample { play: !delete }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_shift_alias_releases_and_old_packets_cannot_cross_banks() {
        let mut r = Routing::default();
        let stale = std::time::Instant::now() - std::time::Duration::from_secs(1);
        for side in 0..2 {
            r.set_stems(side, true);
            assert_eq!(
                r.denon_pad(side, 0, true, false, false, Some(stale)),
                DenonPad::Consume
            );
            assert_eq!(
                r.denon_pad(side, 0, false, false, false, None),
                DenonPad::Consume
            );
            assert_eq!(
                r.denon_pad(side, 0, true, true, true, None),
                DenonPad::Consume
            );
            r.reset_hardware([0; 2]);
            r.reset_hardware([0; 2]);
            assert_eq!(
                r.denon_pad(side, 0, true, false, false, None),
                DenonPad::Consume
            );
            assert_eq!(
                r.denon_pad(side, 0, false, false, false, None),
                DenonPad::Consume
            );
            assert_eq!(
                r.denon_pad(side, 0, true, false, false, None),
                DenonPad::Forward
            );
            assert_eq!(
                r.denon_pad(side, 0, false, false, false, None),
                DenonPad::Forward
            );
        }
    }

    #[test]
    fn mode_edges_and_held_pads_require_real_release_across_both_modes() {
        let mut r = Routing::default();
        for deck in 0..2 {
            assert_eq!(r.mode(deck), Mode::HotCue);
            assert!(r.mode_edge(deck, true));
            assert!(!r.mode_edge(deck, true));
            assert!(!r.mode_edge(deck, false));
            for slot in 0..4 {
                assert_eq!(
                    r.pad(deck, slot, true, false),
                    Some(Action::Cue {
                        held: true,
                        delete: false
                    })
                );
            }
            r.toggle(deck);
            for slot in 0..4 {
                assert_eq!(r.pad(deck, slot, true, false), None);
                assert_eq!(r.pad(deck, slot, false, false), None);
                assert_eq!(
                    r.pad(deck, slot, true, false),
                    Some(Action::Sample { play: true })
                );
            }
            r.toggle(deck);
            for slot in 0..4 {
                assert_eq!(r.pad(deck, slot, true, false), None);
                assert_eq!(r.pad(deck, slot, false, false), None);
                assert_eq!(
                    r.pad(deck, slot, true, false),
                    Some(Action::Cue {
                        held: true,
                        delete: false
                    })
                );
                assert_eq!(
                    r.pad(deck, slot, false, false),
                    Some(Action::Cue {
                        held: false,
                        delete: false
                    })
                );
            }
        }
    }

    #[test]
    fn shifted_stop_is_one_shot_and_decks_are_independent() {
        let mut r = Routing::default();
        r.toggle(0);
        for slot in 0..4 {
            assert_eq!(
                r.pad(0, slot, true, true),
                Some(Action::Sample { play: false })
            );
            assert_eq!(r.pad(0, slot, false, true), None);
            assert_eq!(
                r.pad(1, slot, true, false),
                Some(Action::Cue {
                    held: true,
                    delete: false
                })
            );
        }
        r.cancel_cues();
        assert_eq!(r.pad(1, 0, true, false), None);
        assert_eq!(r.pad(1, 0, false, false), None);
        assert_eq!(r.pad(2, 0, true, false), None);
        assert_eq!(r.pad(0, 4, true, false), None);
    }
}
