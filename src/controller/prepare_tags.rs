use super::*;
use crate::beatgrid::{BeatGrid, TempoComparison};
use crate::track_metadata::EditableTags;
use crate::{DialogPage, PrepareTagsDialog};
use drdjpro_ui_spike::analysis::keys::CamelotKey;

pub(super) struct Session {
    generation: u64,
    id: i32,
    path: PathBuf,
    original: EditableTags,
    grid: Option<BeatGrid>,
    key: Option<CamelotKey>,
    pending: Option<Pending>,
}

struct Pending {
    tags: EditableTags,
    grid: Option<BeatGrid>,
    key: Option<Option<CamelotKey>>,
    tags_changed: bool,
    reply: Receiver<Result<(), String>>,
}

impl Session {
    fn apply(&self, c: &AudioController, edit: &Pending) -> Result<(), String> {
        let mut library = c.library.borrow_mut();
        let track = library
            .track_by_id(self.id)
            .filter(|t| t.path == self.path && self.generation == c.library_generation.get())
            .ok_or("Track changed. Reopen its metadata editor.")?;
        let labels = track.metadata.music_labels;
        if (edit.grid.is_some() && track.grid != self.grid)
            || (edit.key.is_some() && labels.key() != self.key)
        {
            return Err("Track changed. Reopen its metadata editor.".into());
        }
        library.reflect_saved(|library| {
            library.apply_prepare_tags(self.id, &self.path, &self.original, &edit.tags)?;
            if let Some(grid) = edit.grid {
                library.set_grid(&self.path, Some(grid))?;
            }
            if let Some(key) = edit.key {
                library.set_music_labels(self.id, labels.with_key(key))?;
            }
            Ok::<_, String>(())
        })?;
        drop(library);
        if edit.tags_changed || edit.grid.is_some() {
            c.library_changed();
        }
        Ok(())
    }
}

impl AudioController {
    pub(super) fn wire_prepare_tags(self: &Rc<Self>, ui: &AppWindow) {
        let dialog = ui.global::<PrepareTagsDialog>();
        let weak = Rc::downgrade(self);
        dialog.on_open_editor(move || {
            let Some(controller) = weak.upgrade() else {
                return;
            };
            let Some(ui) = controller.ui.upgrade() else {
                return;
            };
            if let Err(error) = controller.open_prepare_tags(&ui) {
                ui.set_status(error.into());
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_dismiss(move || {
            if let Some(controller) = weak.upgrade() {
                if controller
                    .prepare_tags
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.pending.is_none())
                {
                    controller.close_prepare_tags();
                }
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_save(move || {
            let Some(controller) = weak.upgrade() else {
                return;
            };
            let Some(ui) = controller.ui.upgrade() else {
                return;
            };
            if let Err(error) = controller.save_prepare_tags(&ui) {
                ui.global::<PrepareTagsDialog>().set_status(error.into());
            }
        });
    }

    fn open_prepare_tags(&self, ui: &AppWindow) -> Result<(), String> {
        if self.prepare_tags.borrow().is_some() || ui.get_dialog_stack().row_count() != 0 {
            return Ok(());
        }
        if !self.storage_ready.get() {
            return Err("Wait for the library to finish loading.".into());
        }
        let library = self.library.borrow();
        let id = library.selected_id();
        let track = library
            .track_by_id(id)
            .filter(|_| ui.get_selected_track() == id)
            .ok_or("Select a library track first")?;
        let original = track.metadata.editable_tags();
        let dialog = ui.global::<PrepareTagsDialog>();
        dialog
            .set_track_color(crate::track_metadata::format_track_color(original.color_rgb).into());
        dialog.set_track_label(track.path.to_string_lossy().as_ref().into());
        dialog.set_title(original.title.as_str().into());
        dialog.set_artist(original.artist.as_str().into());
        dialog.set_album(original.album.as_str().into());
        dialog.set_genre(original.genre.as_str().into());
        dialog.set_year(original.year.as_str().into());
        dialog.set_comments(original.comments.as_str().into());
        dialog.set_moods(original.moods.as_str().into());
        // Only stored overrides go into the fields. Displaying an estimate
        // must never turn it into a manual confirmation on an unrelated edit.
        let key = track.metadata.music_labels.key();
        dialog.set_key(key.map(|k| k.to_string()).unwrap_or_default().into());
        dialog.set_key_hint(
            track
                .detected_key()
                .map_or_else(|| "8A / Am".into(), |(key, _)| key.to_string().into()),
        );
        dialog.set_bpm(
            track
                .grid
                .map(|grid| grid.bpm().to_string())
                .unwrap_or_default()
                .into(),
        );
        dialog.set_bpm_hint(
            track
                .catalog_bpm()
                .map_or_else(|| "40–240".into(), |bpm| format!("{bpm:.2}").into()),
        );
        let protection = track.grid.as_ref().and_then(TempoComparison::protection);
        dialog.set_bpm_editable(track.available && protection.is_none());
        dialog.set_bpm_notice(if track.available {
            protection.unwrap_or_default().into()
        } else {
            "The selected library track is missing".into()
        });
        dialog.set_original_stars(
            original
                .rating_percent
                .map_or(-1, |p| (i32::from(p) + 10) / 20),
        );
        dialog.set_rating_choice(0);
        dialog.set_rating_label(
            original
                .rating_percent
                .map_or_else(|| "—".into(), |value| format!("{value}%").into()),
        );
        dialog.set_status(Default::default());
        dialog.set_busy(false);
        *self.prepare_tags.borrow_mut() = Some(Session {
            generation: self.library_generation.get(),
            id,
            path: track.path.clone(),
            original,
            grid: track.grid,
            key,
            pending: None,
        });
        drop(library);
        ui.open_dialog(DialogPage::PrepareTags);
        Ok(())
    }

    fn save_prepare_tags(&self, ui: &AppWindow) -> Result<(), String> {
        let dialog = ui.global::<PrepareTagsDialog>();
        let mut state = self.prepare_tags.borrow_mut();
        let session = state.as_mut().ok_or("Reopen the metadata editor.")?;
        if session.pending.is_some() {
            return Ok(());
        }
        let library = self.library.borrow();
        let track = library
            .track_by_id(session.id)
            .filter(|t| {
                t.path == session.path
                    && self.library_generation.get() == session.generation
                    && self.storage_ready.get()
            })
            .ok_or("Track changed. Reopen its metadata editor.")?;
        let edited = EditableTags {
            rating_percent: match dialog.get_rating_choice() {
                0 => session.original.rating_percent,
                1 => None,
                choice @ 2..=7 => Some(((choice - 2) * 20) as u8),
                _ => return Err("Invalid track rating".into()),
            },
            color_rgb: crate::track_metadata::parse_track_color(dialog.get_track_color().as_str())?,
            moods: dialog.get_moods().to_string(),
            title: dialog.get_title().to_string(),
            artist: dialog.get_artist().to_string(),
            album: dialog.get_album().to_string(),
            genre: dialog.get_genre().to_string(),
            year: dialog.get_year().to_string(),
            comments: dialog.get_comments().to_string(),
        };
        let changes = edited.changed_fields(&session.original)?;
        let current = track.metadata.editable_tags();
        if (changes & 128 != 0 && current.color_rgb != session.original.color_rgb)
            || (changes & 256 != 0 && current.rating_percent != session.original.rating_percent)
            || current
                .values()
                .into_iter()
                .zip(session.original.values())
                .enumerate()
                .any(|(i, (now, before))| (changes & (1 << i)) != 0 && now != before)
        {
            return Err("Track changed. Reopen its metadata editor.".into());
        }
        let bpm = dialog.get_bpm();
        let grid = if bpm.trim()
            == session
                .grid
                .map(|grid| grid.bpm().to_string())
                .unwrap_or_default()
        {
            None
        } else {
            if track.grid != session.grid || !track.available {
                return Err("Track changed. Reopen its metadata editor.".into());
            }
            let candidate = super::tempo_comparison::catalog_grid(track, bpm.as_str())?;
            (Some(candidate) != session.grid).then_some(candidate)
        };
        let confirmation =
            crate::track_metadata::MusicLabels::parse(dialog.get_key().as_str(), "")?.key();
        let key = (confirmation != session.key).then_some(confirmation);
        if key.is_some() && track.metadata.music_labels.key() != session.key {
            return Err("Track changed. Reopen its metadata editor.".into());
        }
        let storage = self.persistence.borrow();
        let worker = storage.as_ref().ok_or("Library unavailable for saving")?;
        let reply = if grid.is_none() && key.is_none() {
            worker.begin_prepare_tags(session.id, &session.path, &session.original, &edited)?
        } else {
            worker.begin_prepare_metadata(
                session.id,
                &session.path,
                &session.original,
                &edited,
                grid.map(|candidate| (session.grid, candidate)),
                key.map(|value| {
                    (
                        session.key.map(|k| k.to_string()),
                        value.map(|k| k.to_string()),
                    )
                }),
            )?
        };
        session.pending = Some(Pending {
            tags: edited,
            grid,
            key,
            tags_changed: changes != 0 || key.is_some(),
            reply,
        });
        drop(library);
        drop(state);
        dialog.set_status(Default::default());
        dialog.set_busy(true);
        Ok(())
    }

    pub(super) fn close_prepare_tags(&self) {
        if self.prepare_tags.borrow_mut().take().is_some() {
            if let Some(ui) = self.ui.upgrade() {
                ui.close_dialog(DialogPage::PrepareTags);
            }
        }
    }

    pub(super) fn metadata_write_pending(&self) -> bool {
        self.prepare_tags
            .borrow()
            .as_ref()
            .is_some_and(|s| s.pending.is_some())
    }

    /// During shutdown the final library snapshot must include any just-committed
    /// override. Only the shutdown path waits on the existing storage worker.
    pub(super) fn finish_metadata_write(&self) -> Result<(), String> {
        let mut state = self.prepare_tags.borrow_mut();
        let Some(session) = state.as_mut() else {
            return Ok(());
        };
        let Some(edit) = session.pending.take() else {
            return Ok(());
        };
        edit.reply
            .recv()
            .map_err(|_| "Metadata storage worker stopped.")??;
        session.apply(self, &edit)
    }

    pub(super) fn poll_prepare_tags(&self) {
        let mut state = self.prepare_tags.borrow_mut();
        let Some(session) = state.as_mut() else {
            return;
        };
        if session.generation != self.library_generation.get() || !self.storage_ready.get() {
            drop(state);
            self.close_prepare_tags();
            return;
        }
        let Some(edit) = session.pending.as_ref() else {
            return;
        };
        let result = match edit.reply.try_recv() {
            Ok(result) => result.and_then(|()| session.apply(self, edit)),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Metadata storage worker stopped.".into()),
        };
        let grid_changed = edit.grid.is_some();
        let tags_changed = edit.tags_changed;
        session.pending = None;
        drop(state);
        let Some(ui) = self.ui.upgrade() else { return };
        match result {
            Ok(()) => {
                self.close_prepare_tags();
                self.publish_library();
                self.schedule_metadata_sync(grid_changed, tags_changed);
                ui.set_status("Catalog metadata saved.".into());
            }
            Err(error) => {
                let dialog = ui.global::<PrepareTagsDialog>();
                dialog.set_busy(false);
                dialog.set_status(error.into());
            }
        }
    }
}
