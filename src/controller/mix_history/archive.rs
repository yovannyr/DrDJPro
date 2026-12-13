//! File selection and parsing run off the UI thread. The active library worker
//! applies the whole archive in one transaction on the original library generation.
use super::*;
use crate::library_store::{mix_restore, MixRestoreReply};

#[derive(Default)]
pub(super) struct Restore {
    picker: super::super::set_planning::Lane<Option<mix_restore::Archive>>,
    generation: u64,
    commit: Option<Receiver<MixRestoreReply>>,
    reload: bool,
}

impl AudioController {
    pub(super) fn wire_mix_restore(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_restore_mix_archive(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if !c.storage_ready.get() || ui.get_mix_export_busy() || ui.get_mix_page_busy() {
                return;
            }
            let mut capture = c.mix_capture.borrow_mut();
            if capture.deleting || capture.restore.commit.is_some() {
                return;
            }
            let picker = ui.file_dialog().add_filter("JSON", &["json"]);
            ui.set_mix_export_busy(true);
            capture.restore.generation = c.library_generation.get();
            capture.restore.picker.submit(Box::new(move |cancel| {
                cancel.check()?;
                let Some(path) = picker.pick_file() else {
                    return Ok(None);
                };
                cancel.check()?;
                mix_restore::read(&path, cancel).map(Some)
            }));
        });
    }

    pub(super) fn poll_mix_restore(&self, ui: &AppWindow) {
        let mut capture = self.mix_capture.borrow_mut();
        let restore = &mut capture.restore;
        if let Some(result) = restore.picker.poll() {
            match result {
                Ok(None) => ui.set_mix_export_busy(false),
                Ok(Some(archive)) => {
                    let queued = self
                        .persistence
                        .borrow()
                        .as_ref()
                        .filter(|_| {
                            self.storage_ready.get()
                                && restore.generation == self.library_generation.get()
                        })
                        .ok_or_else(|| "Library is not ready".to_string())
                        .and_then(|worker| worker.restore_mix_archive(archive));
                    match queued {
                        Ok(reply) => restore.commit = Some(reply),
                        Err(error) => {
                            ui.set_mix_export_busy(false);
                            ui.set_status(error.into());
                        }
                    }
                }
                Err(error) => {
                    ui.set_mix_export_busy(false);
                    ui.set_status(error.into());
                }
            }
        }
        if let Some(reply) = &restore.commit {
            let result = match reply.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
                Ok(done) => done,
            };
            restore.commit = None;
            ui.set_mix_export_busy(false);
            if restore.generation != self.library_generation.get() {
                return;
            }
            match result {
                Err(error) => ui.set_status(error.into()),
                Ok((added, unchanged)) => {
                    ui.set_status(
                        format!(
                            "Mix archive restored: {added} added, {unchanged} already present."
                        )
                        .into(),
                    );
                    restore.reload = added > 0;
                }
            }
        }
        if capture.restore.reload && capture.page.is_none() {
            capture.restore.reload = false;
            capture.page_visible = false;
            capture.totals = None;
            let totals = ui.get_mix_totals();
            if totals.ready {
                drop(capture);
                ui.invoke_request_mix_totals(totals.year);
            }
        }
    }
}
