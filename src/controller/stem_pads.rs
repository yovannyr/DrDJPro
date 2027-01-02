//! Denon-specific hardware routing. No Shift gesture is assigned without
//! a verified controller trace. The UI explicitly selects this bank per deck.
use super::*;
use crate::{pad_mode::DenonPad, StemDialog};

impl AudioController {
    pub(super) fn wire_stem_pads(self: &Rc<Self>, ui: &AppWindow) {
        let d = ui.global::<StemDialog>();
        let weak = Rc::downgrade(self);
        d.on_toggle_mc(move |side| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let Ok(deck @ 0..=1) = usize::try_from(side) else {
                return;
            };
            let active = c.pad_routing.borrow().stems(deck);
            if !active {
                if !ui.get_mc4000_connected() {
                    return;
                }
                if c.hook_practice.borrow().owns_pads() {
                    ui.set_status("End hook practice and release its pads first.".into());
                    return;
                }
                if let Err(message) = c.release_deck_pads(deck, true) {
                    ui.set_status(message.into());
                    return;
                }
            }
            c.pad_routing.borrow_mut().set_stems(deck, !active);
            c.publish_pad_modes();
        });
        let weak = Rc::downgrade(self);
        d.on_mc_pad(move |side, slot, held, delete| {
            let Some(c) = weak.upgrade() else { return true };
            let Some(ui) = c.ui.upgrade() else {
                return true;
            };
            let (Ok(deck @ 0..=1), Ok(index @ 0..=3)) =
                (usize::try_from(side), usize::try_from(slot))
            else {
                return true;
            };
            let route = c.pad_routing.borrow_mut().denon_pad(
                deck,
                index,
                held,
                delete,
                ui.get_controller_shift(),
                c.midi_onset.get(),
            );
            match route {
                DenonPad::Forward => {
                    c.controller_pad(deck, index, held, delete, true);
                    true
                }
                DenonPad::Consume => true,
                DenonPad::Stem => {
                    if ui.get_mc4000_connected() {
                        c.stem_deck_action(side, slot);
                    }
                    true
                }
            }
        });
    }
}
