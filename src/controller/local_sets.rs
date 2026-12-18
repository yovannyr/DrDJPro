//! The picker and file probes run outside the UI. Publish local snapshots only
//! after the ordinary library worker acknowledges any newly assigned track IDs.
use super::*;
use crate::{
    library_store::smart_playlists::local_sets::LocalImport, local_playlist::LocalSet,
    message_text::native, track_metadata::TrackMetadata,
};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Parsed {
    sets: Vec<LocalSet>,
    meta: Vec<(PathBuf, TrackMetadata)>,
    failed: usize,
    problems: Vec<(String, String)>,
}
#[derive(Default)]
struct Counts {
    failed: usize,
    skipped: usize,
    details: String,
}
enum Phase {
    Reading(Receiver<Result<Option<Parsed>, String>>),
    Backup(Option<Box<Parsed>>, Option<Receiver<Result<(), String>>>),
    Waiting(LocalImport),
    Saving(Receiver<Result<usize, String>>),
}
#[derive(Default)]
pub(super) struct ImportState {
    generation: u64,
    phase: Option<Phase>,
    counts: Counts,
}
pub(crate) fn run_worker(paths: Vec<PathBuf>) -> Result<Parsed, String> {
    if paths.len() > 50 {
        return Err("Playlist too large".into());
    }
    let mut parsed = Parsed::default();
    let mut unique = HashSet::new();
    let mut total = 0;
    for path in paths {
        match crate::local_playlist::parse(&path) {
            Ok(set) => {
                total += set.paths.len();
                if total > 16384 {
                    return Err("Playlist too large".into());
                }
                unique.extend(set.paths.iter().cloned());
                parsed.sets.push(set);
            }
            Err(reason) => {
                parsed.failed += 1;
                parsed.problems.push((
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    reason,
                ));
            }
        }
    }
    let cancel = crate::cancellation::Cancellation::default();
    for path in unique {
        if let Ok((metadata, true)) = crate::track_metadata::probe_cancellable(&path, &cancel) {
            if metadata.validate() && crate::playback::decodable_start(&path, &cancel) {
                parsed.meta.push((path, metadata));
            }
        }
    }
    Ok(parsed)
}

impl Parsed {
    pub(crate) fn register(
        self,
        lib: &mut crate::library::Library,
    ) -> (LocalImport, usize, usize, bool) {
        let mut ids = HashMap::new();
        let mut changed = false;
        for (path, meta) in self.meta {
            if let Ok(added) = lib.import_source_track(path.clone(), true, meta, false) {
                changed |= added;
                if let Some(track) = lib
                    .track_id_for_path(&path)
                    .and_then(|id| lib.track_by_id(id))
                {
                    ids.insert(path, (track.id, track.path.clone()));
                }
            }
        }
        let mut skipped = 0;
        let mut failed = self.failed;
        let mut sets = Vec::new();
        for set in self.sets {
            let tracks: Vec<_> = set
                .paths
                .iter()
                .filter_map(|path| ids.get(path).cloned())
                .collect();
            skipped += set.skipped + set.paths.len() - tracks.len();
            if tracks.is_empty() {
                failed += 1;
            } else {
                sets.push((set.name, tracks));
            }
        }
        (sets, skipped, failed, changed)
    }
}
fn receive<T>(rx: &Receiver<Result<T, String>>) -> Result<Option<T>, String> {
    match rx.try_recv() {
        Ok(result) => result.map(Some),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err("Playlist storage unavailable.".into()),
    }
}
impl AudioController {
    /// Consume explicit command-line playlists once, after a successful
    /// catalog load. A failed restore or a library swap must not redirect them.
    pub(crate) fn request_startup_sets(&self, paths: Vec<PathBuf>) {
        if self.persistence.borrow().is_some() && !self.storage_ready.get() {
            *self.startup_sets.borrow_mut() = paths;
        }
    }
    pub(super) fn pick_local_sets(&self) {
        self.begin_local_sets(None);
    }
    pub(super) fn begin_local_sets(&self, paths: Option<Vec<PathBuf>>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let panel = ui.planning_dialog();
        if self.local_sets.borrow().phase.is_some()
            || !self.storage_ready.get()
            || self.persistence.borrow().is_none()
            || self.auto_queue.borrow().is_some()
            || self.pending_import.borrow().is_some()
            || self.import_review.borrow().is_some()
            || self.pending.borrow().is_some()
        {
            panel.set_local_status(native("Another transition or load is in progress").into());
            return;
        }
        let dialog = paths.is_none().then(|| {
            ui.file_dialog()
                .add_filter("M3U8 / M3U (UTF-8)", &["m3u8", "m3u"])
        });
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("local-set-import".into())
            .spawn(move || {
                let _ = tx.send(
                    paths
                        .or_else(|| dialog?.pick_files())
                        .map(run_worker)
                        .transpose(),
                );
            })
            .is_err()
        {
            panel.set_local_status(native("Playlist storage unavailable.").into());
            return;
        }
        *self.local_sets.borrow_mut() = ImportState {
            generation: self.library_generation.get(),
            phase: Some(Phase::Reading(rx)),
            counts: Counts::default(),
        };
        panel.set_local_busy(true);
        panel.set_local_status(native("Reading local playlists…").into());
    }
    fn advance_local_sets(&self, state: &mut ImportState) -> Result<Option<String>, String> {
        if state.generation != self.library_generation.get() || !self.storage_ready.get() {
            return Err("Library changed".into());
        }
        let Some(phase) = state.phase.as_mut() else {
            return Ok(None);
        };
        let saved = match phase {
            Phase::Reading(rx) => {
                let Some(result) = receive(rx)? else {
                    return Ok(None);
                };
                let Some(parsed) = result else {
                    return Ok(Some(String::new()));
                };
                if parsed.meta.is_empty() {
                    let errors = parsed
                        .problems
                        .iter()
                        .map(|(name, err)| format!(" · {name} ({})", native(err)))
                        .collect::<String>();
                    let skipped: usize =
                        parsed.sets.iter().map(|s| s.skipped + s.paths.len()).sum();
                    return Ok(Some(format!(
                        "{} {} · {} {}{}",
                        native("Skipped entries"),
                        skipped,
                        native("Failed lists"),
                        parsed.failed + parsed.sets.len(),
                        errors
                    )));
                }
                state.phase = Some(Phase::Backup(Some(Box::new(parsed)), None));
                return Ok(None);
            }
            Phase::Backup(data, backup) => {
                if backup.is_none() {
                    let store = self
                        .persistence
                        .borrow()
                        .as_ref()
                        .ok_or("Playlist storage unavailable.")?
                        .smart_playlists();
                    *backup = store.try_local_backup()?;
                    return Ok(None);
                }
                let Some(()) = receive(backup.as_ref().ok_or("Playlist storage unavailable.")?)?
                else {
                    return Ok(None);
                };
                let parsed = data.take().ok_or("Playlist storage unavailable.")?;
                if self.auto_queue.borrow().is_some()
                    || self.pending_import.borrow().is_some()
                    || self.import_review.borrow().is_some()
                    || self.save_failed.get()
                {
                    return Err("Another transition or load is in progress".into());
                }
                let details = parsed
                    .problems
                    .iter()
                    .map(|(name, err)| format!(" · {name} ({})", native(err)))
                    .collect::<String>();
                let (sets, skipped, failed, changed) =
                    parsed.register(&mut self.library.borrow_mut());
                state.counts = Counts {
                    skipped,
                    failed,
                    details,
                };
                if changed {
                    self.library_changed();
                    self.publish_library();
                }
                if !sets.is_empty() {
                    state.phase = Some(Phase::Waiting(sets));
                    return Ok(None);
                }
                0
            }
            Phase::Waiting(sets) => {
                if self.save_failed.get() {
                    return Err("Playlist storage unavailable.".into());
                }
                if self.dirty.get() || self.saving.get() {
                    return Ok(None);
                }
                let store = self
                    .persistence
                    .borrow()
                    .as_ref()
                    .ok_or("Playlist storage unavailable.")?
                    .smart_playlists();
                if let Some(rx) = store.try_import_sets(sets)? {
                    state.phase = Some(Phase::Saving(rx));
                }
                return Ok(None);
            }
            Phase::Saving(rx) => {
                let Some(n) = receive(rx)? else {
                    return Ok(None);
                };
                if let Some(ui) = self.ui.upgrade() {
                    self.list_queue_sets(&ui);
                }
                n
            }
        };
        Ok(Some(format!(
            "{} {} · {} {} · {} {}{}",
            native("New sets"),
            saved,
            native("Skipped entries"),
            state.counts.skipped,
            native("Failed lists"),
            state.counts.failed,
            state.counts.details
        )))
    }
    pub(super) fn poll_local_sets(&self) {
        let mut state = self.local_sets.borrow_mut();
        if state.phase.is_none() {
            return;
        }
        let status = match self.advance_local_sets(&mut state) {
            Ok(None) => return,
            Ok(Some(msg)) => msg,
            Err(msg) => native(&msg),
        };
        state.phase = None;
        if let Some(ui) = self.ui.upgrade() {
            let panel = ui.planning_dialog();
            panel.set_local_busy(false);
            panel.set_local_status(status.into());
        }
    }
}
