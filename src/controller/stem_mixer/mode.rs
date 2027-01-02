//! Controller-owned mode. Only the storage worker touches the local preference.
use super::*;

#[derive(Default)]
pub(super) struct Policy {
    pub(super) mode: StemMode,
    restoring: bool,
    saving: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
}

const MODES: [StemMode; 5] = [
    StemMode::Auto,
    StemMode::Off,
    StemMode::Prepared,
    StemMode::OnLoad,
    StemMode::OnDemand,
];

impl AudioController {
    pub(super) fn wire_stem_mode(self: &Rc<Self>, d: &StemDialog<'_>) {
        let weak = Rc::downgrade(self);
        d.on_choose_mode(move |index| {
            let Some(c) = weak.upgrade() else { return };
            let Some(&mode) = MODES.get(index as usize) else {
                return;
            };
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<StemDialog>();
            if c.stems.borrow().policy.restoring || c.stems.borrow().policy.saving.is_some() {
                return;
            }
            c.apply_stem_mode(mode);
            let saving = c
                .persistence
                .borrow()
                .as_ref()
                .and_then(|db| db.save_stem_mode(mode));
            d.set_mode_unsaved(saving.is_none());
            d.set_mode_pending(saving.is_some());
            c.stems.borrow_mut().policy.saving = saving;
        });
    }

    fn apply_stem_mode(&self, mode: StemMode) {
        let mut state = self.stems.borrow_mut();
        let changed = state.policy.mode != mode;
        state.policy.mode = mode;
        if changed {
            state.ready_since = [None; 2];
            self.cancel_stem_boundaries();
            if let Some(job) = &mut state.job {
                if matches!(job.op, 0 | 1 | 5 | 9) {
                    job.cancel.store(true, Ordering::Release);
                    // A UI cancel belongs to this renderer. A mode change
                    // invalidates the reply, including its cancellation status.
                    job.owner = std::sync::Weak::new();
                }
            }
            state.on_load.invalidate();
            state.preload = Default::default();
        }
        drop(state);
        if changed {
            self.invalidate_stem_probe();
        }
        if mode == StemMode::Off {
            let engine = self.engine.borrow();
            for id in [DeckId::A, DeckId::B] {
                if let Some(c) = engine.stem_control(id) {
                    let dry = c.mix().quick(crate::stem_control::QuickMix::Original);
                    if engine.set_stem_mix(id, dry).is_err() {
                        c.set(dry);
                    }
                }
            }
        }
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<StemDialog>();
            d.set_mode_index(MODES.iter().position(|&m| m == mode).unwrap_or(1) as i32);
            if changed {
                d.set_status("".into());
            }
        }
        self.refresh_stems();
    }

    pub(in crate::controller) fn begin_stem_restore(&self) {
        self.stems.borrow_mut().policy = Policy {
            restoring: true,
            ..Default::default()
        };
        self.apply_stem_mode(StemMode::Off);
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<StemDialog>();
            d.set_mode_pending(true);
            d.set_mode_unsaved(false);
        }
    }

    pub(in crate::controller) fn finish_stem_restore(&self, mode: Result<StemMode, String>) {
        self.stems.borrow_mut().policy.restoring = false;
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<StemDialog>();
            d.set_mode_pending(false);
            d.set_mode_unsaved(mode.is_err());
        }
        self.apply_stem_mode(mode.unwrap_or(StemMode::Off));
    }

    pub(in crate::controller) fn stem_storage_unavailable(&self) {
        if self.stems.borrow().policy.restoring {
            self.finish_stem_restore(Err("Storage unavailable".into()));
        }
    }

    /// Called after the catalog worker joins. An exit before the next tick
    /// must still report a failed write of a safety preference.
    pub(in crate::controller) fn finish_stem_mode_save(&self) -> Result<(), String> {
        if let Some(rx) = self.stems.borrow_mut().policy.saving.take() {
            if !matches!(rx.try_recv(), Ok(Ok(()))) {
                return Err("Stem mode was not saved".into());
            }
        }
        Ok(())
    }

    pub(super) fn poll_stem_mode(&self) {
        let mut state = self.stems.borrow_mut();
        let Some(rx) = &state.policy.saving else {
            return;
        };
        let ok = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            result => matches!(result, Ok(Ok(()))),
        };
        state.policy.saving = None;
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<StemDialog>();
            d.set_mode_pending(false);
            d.set_mode_unsaved(!ok);
        }
    }
}
