mod local;
mod provider;
use super::*;
use crate::playback::mixer_routing::Session;
use local::catalog::{Update, APP_SETTINGS, GRIDS, LAYOUT, LIBRARY, MIXER, SETTINGS};
use local::{Backend, State};
use std::{
    sync::mpsc::{self, SyncSender},
    time::Instant,
};
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
#[repr(u8)]
enum SyncStage {
    Idle,
    Scanning,
    Catalog,
    Mixer,
}

#[derive(Default)]
struct SyncProgress {
    stage: AtomicU8,
    committed: std::sync::atomic::AtomicUsize,
}
impl SyncProgress {
    fn stage(&self, stage: SyncStage) {
        self.stage.store(stage as u8, Ordering::Release);
    }

    fn committed(&self, count: usize) {
        self.committed.store(count, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Local,
    Interactive,
    FullSync,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Revision {
    catalog: u64,
    settings: u64,
}

enum Command {
    Toggle(i32),
    Collect(Revision, bool),
    Next(i64),
    Import(i64, Revision, crate::library_store::portable::Sets),
    Remove(i32, Revision),
    AddTracks(Revision),
    Code(String),
    Login(String, Zeroizing<String>, Session),
    Logout,
    Interval(i32),
    AfterEdit(bool),
    Capture(Session, i64),
    // An accelerated sync must still have the category selection it was scheduled for.
    Sync(Option<(Session, bool, i64)>, Option<i32>),
    Applied(Session),
    ListSets(Option<String>),
    PublishCrate {
        name: String,
        id: i32,
        orders: crate::library_store::crate_order::CrateOrders,
        sources: std::collections::HashMap<i32, crate::portable_set::Source>,
        cancel: crate::cancellation::Cancellation,
    },
    NamedSet(
        String,
        crate::library_store::portable::Sets,
        bool,
        crate::cancellation::Cancellation,
    ),
}
struct ResultEvent {
    operation: Operation,
    issue: Option<provider::NetworkIssue>,
    failed: bool,
    observed: Option<Revision>,
    update: Option<(Revision, Update)>,
    captured: Option<Session>,
    state: Option<State>,
    message: String,
    sets: Option<Vec<String>>,
}
struct Client {
    progress: Arc<SyncProgress>,
    retries: usize,
    observed: Option<Revision>,
    scan_at: Instant,
    cancel: crate::cancellation::Cancellation,
    path: PathBuf,
    tx: SyncSender<Command>,
    rx: Receiver<ResultEvent>,
    state: Option<State>,
    busy: bool,
    seen: Option<Session>,
    capture_at: Instant,
    next: Instant,
    edit_due: Option<Instant>,
    defer_edits: bool,
    set_cursor: Option<String>,
}
impl Drop for Client {
    fn drop(&mut self) {
        self.cancel.request();
    }
}
impl Client {
    fn schedule_sync(&mut self, interval: i32, transient: bool) -> Option<u64> {
        const RETRY_SECONDS: [u64; 6] = [15, 30, 60, 120, 240, 300];
        if transient && interval > 0 {
            if let Some(&delay) = RETRY_SECONDS.get(self.retries) {
                self.retries += 1;
                self.next = Instant::now() + Duration::from_secs(delay);
                return Some(delay);
            }
        }
        self.retries = 0;
        self.next = Instant::now() + Duration::from_secs(interval.max(1) as u64 * 60);
        None
    }
}
#[derive(Default)]
pub(super) struct Cloud {
    settings_revision: Cell<u64>,
    opened: Cell<bool>,
    probed: RefCell<Option<PathBuf>>,
    client: RefCell<Option<Client>>,
    failed: RefCell<Option<PathBuf>>,
}
fn worker(
    path: PathBuf,
    rx: Receiver<Command>,
    report: mpsc::Sender<ResultEvent>,
    cancel: crate::cancellation::Cancellation,
    progress: Arc<SyncProgress>,
) {
    let mut backend = match Backend::open(&path) {
        Ok(b) => b,
        Err(message) => {
            let _ = report.send(ResultEvent {
                operation: Operation::Interactive,
                issue: None,
                failed: true,
                observed: None,
                update: None,
                captured: None,
                state: None,
                message,
                sets: None,
            });
            return;
        }
    };
    let after = Cell::new(0);
    let send = |b: &Backend,
                operation: Operation,
                result: Result<String, String>,
                captured: Option<Session>,
                sets,
                observed,
                update|
     -> bool {
        let issue = b.provider.take_issue();
        let r = b.state(after.get());
        let failed = result.is_err() || r.is_err();
        let (state, message) = match r {
            Ok(state) => (Some(state), result.unwrap_or_else(|e| e)),
            Err(e) => (None, e),
        };
        report
            .send(ResultEvent {
                operation,
                issue,
                failed,
                observed,
                update,
                captured,
                state,
                message,
                sets,
            })
            .is_ok()
    };
    if !send(
        &backend,
        Operation::Interactive,
        Ok("Cloud sync ready".into()),
        None,
        None,
        None,
        None,
    ) {
        return;
    }
    while let Ok(command) = rx.recv() {
        if cancel.is_cancelled() {
            break;
        }
        let mut observed = None;
        let mut update = None;
        let operation = match &command {
            Command::Collect(..) | Command::Capture(..) => Operation::Local,
            Command::Sync(Some((_, true, _)), _) => Operation::Interactive,
            Command::Sync(..) => Operation::FullSync,
            _ => Operation::Interactive,
        };
        let captured = match &command {
            Command::Capture(s, _) | Command::Sync(Some((s, _, _)), _) => Some(*s),
            _ => None,
        };
        let mut sets = None;
        let result = match command {
            Command::Toggle(bit) => backend.toggle(bit).map(|()| {
                after.set(0);
                "Sync categories saved".into()
            }),
            Command::Next(revision) => {
                after.set(revision);
                Ok(String::new())
            }
            Command::AddTracks(version) => backend.new_tracks(&cancel).map(|value| {
                update = Some((version, value));
                String::new()
            }),
            Command::Remove(id, version) => backend.prepare_removal(id, &cancel).map(|value| {
                update = Some((version, value));
                String::new()
            }),
            Command::Import(revision, version, store) => backend
                .prepare_update(&path, revision, store, &cancel)
                .map(|pending| {
                    update = pending.map(|value| (version, value));
                    if update.is_some() {
                        String::new()
                    } else {
                        "Saved locally. Reopen set planning for smart playlists. Application settings take effect after restart.".into()
                    }
                }),
            Command::Collect(version, settings_only) => {
                backend.collect(&path, &cancel, settings_only).map(|skipped| {
                    observed = Some(version);
                    format!("Local changes recorded · {skipped} skipped")
                })
            }
            Command::Code(email) => backend
                .provider
                .send_code(&email)
                .map(|()| "Confirmation code requested".into()),
            Command::Login(email, code, session) => {
                after.set(0);
                backend.login(&email, &code, session).map(|()| {
                    if backend.persistent_credentials() {
                        "Account authenticated".into()
                    } else {
                        "Account authenticated for this session. Sign in again after restart."
                            .into()
                    }
                })
            }
            Command::Logout => backend
                .logout()
                .map(|()| "Signed out. Previous account queue retained.".into()),
            Command::Interval(v) => backend.interval(v).map(|()| "Sync interval saved".into()),
            Command::AfterEdit(enabled) => backend.set_sync_after_edit(enabled)
                .map(|()| "Sync after edits setting saved".into()),
            Command::Capture(s, stamp) => backend
                .capture(s, false, stamp)
                .map(|()| "Mixer settings queued locally".into()),
            Command::Sync(edit, expected_mask) => (|| {
                if let Some(expected) = expected_mask {
                    if !backend.sync_after_edit()? || backend.categories()? != expected {
                        return Err("Select a sync category".into());
                    }
                }
                if let Some((s, force, stamp)) = edit {
                    backend.capture(s, force, stamp)?;
                }
                backend.synchronize(
                    &path,
                    &cancel,
                    edit.is_some_and(|(_, force, _)| force),
                    &progress,
                )
            })(),
            Command::NamedSet(name, store, publish, cancel) => {
                backend.named_set(&name, store, publish, &cancel)
            }
            Command::ListSets(after) => backend.playlist_names(after.as_deref()).map(|names| {
                sets = Some(names);
                String::new()
            }),
            Command::PublishCrate {
                name,
                id,
                orders,
                mut sources,
                cancel,
            } => (|| {
                cancel.check()?;
                let order = orders.crate_order(id)?;
                if order.len() != sources.len() {
                    return Err("Crate changed. Choose it again.".into());
                }
                let tracks = order
                    .into_iter()
                    .map(|id| sources.remove(&id).ok_or("Crate changed. Choose it again."))
                    .collect::<Result<Vec<_>, _>>()?;
                let manifest = crate::portable_set::cloud_manifest(&tracks, name, &cancel)?;
                backend.publish_manifest(&manifest, &cancel)
            })(),
            Command::Applied(s) => backend
                .applied(s)
                .map(|()| "Incoming settings applied".into()),
        };
        let captured = captured.filter(|_| result.is_ok());
        progress.stage(SyncStage::Idle);
        if !send(
            &backend, operation, result, captured, sets, observed, update,
        ) {
            return;
        }
    }
}
impl AudioController {
    pub(super) fn wire_cloud(self: &Rc<Self>, ui: &AppWindow) {
        ui.global::<crate::CloudDialog>()
            .set_configured(provider::Provider::configured());
        let open = Rc::downgrade(self);
        ui.global::<crate::CloudDialog>().on_open_editor(move || {
            if let Some(c) = open.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    c.cloud.opened.set(true);
                    {
                        let library = c.library.borrow();
                        let selected = library.track_by_id(library.selected_id());
                        let dialog = ui.global::<crate::CloudDialog>();
                        dialog.set_track_id(selected.map_or(0, |t| t.id));
                        dialog.set_track_name(selected.map_or("", |t| t.display_title()).into());
                    }
                    c.cloud.failed.borrow_mut().take();
                    c.poll_cloud();
                    ui.open_dialog(crate::DialogPage::CloudSync);
                }
            }
        });
        let close = ui.as_weak();
        ui.global::<crate::CloudDialog>().on_dismiss(move || {
            if let Some(ui) = close.upgrade() {
                ui.close_dialog(crate::DialogPage::CloudSync);
            }
        });
        let weak = Rc::downgrade(self);
        ui.global::<crate::CloudDialog>()
            .on_action(move |action, email, code, value| {
                let Some(c) = weak.upgrade() else { return };
                let Some(ui) = c.ui.upgrade() else { return };
                let result = c.cloud_action(
                    action,
                    email.to_string(),
                    Zeroizing::new(code.to_string()),
                    value,
                );
                if let Err(e) = result {
                    ui.global::<crate::CloudDialog>().set_failed(true);
                    ui.global::<crate::CloudDialog>().set_status(e.into());
                }
            });
    }
    fn cloud_action(
        &self,
        action: i32,
        email: String,
        code: Zeroizing<String>,
        value: i32,
    ) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        if action == 0 {
            self.cloud.failed.borrow_mut().take();
            self.poll_cloud();
            return Ok(());
        }
        let mut borrow = self.cloud.client.borrow_mut();
        let client = borrow.as_mut().ok_or("Cloud sync is unavailable")?;
        if client.busy || !self.storage_ready.get() {
            return Err("Cloud sync or library busy".into());
        }
        let session = self.engine.borrow().mixer_session();
        let stamp = chrono::Utc::now().timestamp_millis();
        let mask = client.state.as_ref().map_or(0, |s| s.mask);
        if matches!(action, 6 | 7) && mask & MIXER == 0 {
            return Err("Enable mixer sync first".into());
        }
        if matches!(action, 5 | 14)
            && mask & APP_SETTINGS != 0
            && (self.startup_audio_saving.get() || self.sampler.borrow().saving)
        {
            return Err("Wait for device and sampler settings to be saved".into());
        }
        if (matches!(action, 14 | 16 | 17) || (action == 5 && mask & !MIXER != 0))
            && (self.library.borrow().has_changes() || self.saving.get() || self.dirty.get())
        {
            return Err("Wait for local changes to be saved".into());
        }
        let command = match action {
            18 => Command::AfterEdit(value == 1),
            17 => Command::AddTracks(self.cloud_revision(mask)),
            16 => {
                if mask & LIBRARY == 0 || value <= 0 || self.library.borrow().selected_id() != value
                {
                    return Err("Select the library recording again".into());
                }
                Command::Remove(value, self.cloud_revision(mask))
            }
            13 => Command::Toggle(value),
            14 | 15 => {
                let preview = client
                    .state
                    .as_ref()
                    .and_then(|s| s.preview.as_ref())
                    .ok_or("No pending changes")?;
                let revision = preview.revision;
                if action == 15 {
                    Command::Next(revision)
                } else {
                    if preview.removal_token != email {
                        return Err(
                            "Review the current change and confirm the removal again.".into()
                        );
                    }
                    Command::Import(
                        revision,
                        self.cloud_revision(mask),
                        self.persistence
                            .borrow()
                            .as_ref()
                            .ok_or("Library unavailable")?
                            .portable_sets(),
                    )
                }
            }
            1 => Command::Code(email),
            2 => Command::Login(email, code, session),
            3 => Command::Logout,
            4 => Command::Interval(value),
            5 | 6 => {
                Command::Sync(
                    (mask & MIXER != 0 && (action == 6 || client.seen != Some(session)))
                        .then_some((session, action == 6, stamp)),
                    None,
                )
            }
            7 => {
                self.guard_mixer_routing()?;
                let state = client.state.as_ref().ok_or("Sign in first")?;
                let incoming = state.incoming.ok_or("No incoming settings")?;
                if state.queued || state.baseline != Some(session) {
                    return Err("Local mixer changed; synchronize before applying".into());
                }
                let engine = self.engine.borrow();
                if [DeckId::A, DeckId::B]
                    .iter()
                    .any(|id| engine.snapshot(*id).playing)
                    || (0..2).any(|i| engine.extra_playing(i))
                    || (0..crate::sampler::SLOT_COUNT).any(|i| engine.sampler().active(i))
                {
                    return Err(
                        "Pause decks and samples before applying incoming mixer settings".into(),
                    );
                }
                drop(engine);
                let before = self.saved_mixer.get();
                self.persistence
                    .borrow()
                    .as_ref()
                    .ok_or("Library unavailable")?
                    .flush_mixer(before, incoming)?;
                self.restore_mixer_session(Ok(Some(incoming)));
                client.seen = Some(incoming);
                Command::Applied(incoming)
            }
            8 | 9 => Command::NamedSet(
                email,
                self.persistence
                    .borrow()
                    .as_ref()
                    .ok_or("Library unavailable")?
                    .portable_sets(),
                action == 8,
                client.cancel.clone(),
            ),
            10 => Command::ListSets(None),
            11 => Command::ListSets(Some(client.set_cursor.clone().ok_or("No more cloud sets")?)),
            12 => {
                let library = self.library.borrow();
                if library.has_changes() || self.saving.get() {
                    return Err(
                        "Library changes are being saved. Apply again when saving finishes.".into(),
                    );
                }
                let id = library.active_crate();
                let selected = library
                    .crates()
                    .entries
                    .iter()
                    .find(|row| row.id == id && row.smart_query.is_none())
                    .ok_or("Choose an ordinary crate.")?;
                if selected.tracks.is_empty()
                    || selected.tracks.len() > crate::crate_order::MAX_ENTRIES
                {
                    return Err("Choose 1–2048 entries and a set name.".into());
                }
                let sources = selected
                    .tracks
                    .iter()
                    .map(|id| {
                        library
                            .track_by_id(*id)
                            .map(|track| (*id, crate::portable_set::Source::from_track(track)))
                            .ok_or("Crate changed. Choose it again.")
                    })
                    .collect::<Result<_, _>>()?;
                let orders = self
                    .persistence
                    .borrow()
                    .as_ref()
                    .ok_or("Library unavailable")?
                    .crate_orders();
                let name = if email.trim().is_empty() {
                    selected.name.clone()
                } else {
                    email
                };
                Command::PublishCrate {
                    name,
                    id,
                    orders,
                    sources,
                    cancel: client.cancel.clone(),
                }
            }
            _ => return Err("Unknown cloud action".into()),
        };
        client
            .tx
            .try_send(command)
            .map_err(|_| "Cloud worker unavailable")?;
        client.busy = true;
        if action == 5 {
            client.edit_due = None;
        }
        let dialog = ui.global::<crate::CloudDialog>();
        dialog.set_busy(true);
        dialog.set_status("Working…".into());
        if matches!(action, 5 | 6) {
            dialog.set_stage(SyncStage::Scanning as i32);
            dialog.set_processed(0);
        }
        Ok(())
    }
    /// Coalesce committed edits. Sync still waits for the normal local-save
    /// barrier and runs on the existing worker, including its retry policy.
    pub(super) fn schedule_metadata_sync(&self, grid_changed: bool, tags_changed: bool) {
        let mut clients = self.cloud.client.borrow_mut();
        let Some(client) = clients.as_mut() else {
            return;
        };
        let Some(state) = &client.state else { return };
        // The library projection also includes the effective tempo.
        let relevant = (grid_changed && state.mask & (GRIDS | LIBRARY) != 0)
            || (tags_changed && state.mask & LIBRARY != 0);
        if relevant && state.sync_after_edit && state.interval > 0 && state.account.is_some() {
            client.edit_due = Some(Instant::now() + Duration::from_secs(1));
        }
    }

    pub(super) fn poll_cloud(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !ui.global::<crate::CloudDialog>().get_configured()
            || !self.storage_ready.get()
            || !self.mixer_writable.get()
        {
            return;
        }
        let Some(path) = self
            .persistence
            .borrow()
            .as_ref()
            .and_then(|w| w.cloud_library_path().ok())
        else {
            return;
        };
        let mut borrow = self.cloud.client.borrow_mut();
        if borrow.as_ref().is_some_and(|c| c.path != path) {
            borrow.take();
            ui.global::<crate::CloudDialog>()
                .set_cloud_sets(Default::default());
            ui.global::<crate::CloudDialog>().set_more_sets(false);
            ui.global::<crate::CloudDialog>().set_connected(false);
            ui.global::<crate::CloudDialog>().set_incoming(false);
        }
        if borrow.is_none() {
            if !self.cloud.opened.get() {
                if self.cloud.probed.borrow().as_ref() == Some(&path) {
                    return;
                }
                *self.cloud.probed.borrow_mut() = Some(path.clone());
                if !crate::library_store::side_path(&path, ".cloud.sqlite3").is_file() {
                    return;
                }
            }
            if self.cloud.failed.borrow().as_ref() == Some(&path) {
                return;
            }
            let (tx, rx) = mpsc::sync_channel(2);
            let (send, events) = mpsc::channel();
            let p = path.clone();
            let cancel = crate::cancellation::Cancellation::default();
            let worker_cancel = cancel.clone();
            let progress = Arc::new(SyncProgress::default());
            let worker_progress = Arc::clone(&progress);
            if let Err(e) = std::thread::Builder::new()
                .name("supabase-sync".into())
                .spawn(move || worker(p, rx, send, worker_cancel, worker_progress))
            {
                ui.global::<crate::CloudDialog>().set_failed(true);
                ui.global::<crate::CloudDialog>()
                    .set_status(e.to_string().into());
                *self.cloud.failed.borrow_mut() = Some(path);
                return;
            }
            *borrow = Some(Client {
                progress,
                retries: 0,
                cancel,
                observed: None,
                scan_at: Instant::now(),
                path,
                tx,
                rx: events,
                state: None,
                busy: true,
                seen: None,
                capture_at: Instant::now(),
                next: Instant::now(),
                edit_due: None,
                defer_edits: false,
                set_cursor: None,
            });
        }
        let c = borrow.as_mut().unwrap();
        let status = ui.global::<crate::CloudDialog>();
        if c.retries > 0 {
            let seconds = c.next.saturating_duration_since(Instant::now()).as_secs() as i32;
            if status.get_retry_seconds() != seconds {
                status.set_retry_seconds(seconds);
            }
        }
        match c.rx.try_recv() {
            Ok(event) => {
                if let Some(version) = event.observed {
                    c.observed = Some(version);
                }
                if let Some(sent) = event.captured {
                    c.seen = Some(sent);
                }
                status.set_stage(SyncStage::Idle as i32);
                if event.failed || event.operation != Operation::Local {
                    status.set_offline(event.issue == Some(provider::NetworkIssue::Offline));
                    status.set_failed(event.failed);
                    status.set_status(event.message.into());
                }
                status.set_busy(false);
                c.busy = false;
                let Some(state) = event.state else {
                    *self.cloud.failed.borrow_mut() = Some(c.path.clone());
                    borrow.take();
                    ui.global::<crate::CloudDialog>().set_connected(false);
                    ui.global::<crate::CloudDialog>().set_incoming(false);
                    return;
                };
                ui.global::<crate::CloudDialog>()
                    .set_connected(state.account.is_some());
                let dialog = ui.global::<crate::CloudDialog>();
                dialog.set_categories(
                    Rc::new(VecModel::from(
                        [1, 2, 4, 8, 16, 32, LAYOUT, APP_SETTINGS]
                            .map(|bit| state.mask & bit != 0)
                            .to_vec(),
                    ))
                    .into(),
                );
                dialog.set_pending(state.outgoing);
                dialog.set_downloads(state.downloads);
                dialog.set_removal_token(
                    state
                        .preview
                        .as_ref()
                        .map(|p| p.removal_token.clone())
                        .unwrap_or_default()
                        .into(),
                );
                dialog.set_preview(
                    state
                        .preview
                        .as_ref()
                        .map(|p| p.label.clone())
                        .unwrap_or_default()
                        .into(),
                );
                ui.global::<crate::CloudDialog>()
                    .set_device(state.device.clone().into());
                ui.global::<crate::CloudDialog>().set_incoming(
                    state.mask & MIXER != 0 && state.incoming.is_some() && !state.queued,
                );
                ui.global::<crate::CloudDialog>()
                    .set_queued(state.mask & MIXER != 0 && state.queued);
                ui.global::<crate::CloudDialog>()
                    .set_interval(state.interval);
                dialog.set_sync_after_edit(state.sync_after_edit);
                ui.global::<crate::CloudDialog>().set_last(
                    chrono::DateTime::from_timestamp_millis(state.last)
                        .filter(|_| state.last > 0)
                        .map(|t| t.to_rfc3339())
                        .unwrap_or_default()
                        .into(),
                );
                let interval_changed = c.state.as_ref().is_none_or(|old| {
                    old.interval != state.interval || old.account != state.account
                });
                if interval_changed
                    || !state.sync_after_edit
                    || c.state.as_ref().is_some_and(|old| old.mask != state.mask)
                {
                    c.edit_due = None;
                }
                if interval_changed || event.operation == Operation::FullSync {
                    c.defer_edits = event.operation == Operation::FullSync && event.failed;
                    let transient = event.operation == Operation::FullSync && event.issue.is_some();
                    let delay = c.schedule_sync(state.interval, transient);
                    status.set_retry_seconds(delay.unwrap_or(0) as i32);
                }
                if c.state
                    .as_ref()
                    .is_none_or(|old| old.account != state.account || old.mask != state.mask)
                {
                    c.observed = None;
                    c.scan_at = Instant::now() + Duration::from_secs(3);
                    c.seen = Some(self.engine.borrow().mixer_session());
                }
                if c.state
                    .as_ref()
                    .is_none_or(|old| old.account != state.account)
                {
                    c.seen = Some(self.engine.borrow().mixer_session());
                    c.set_cursor = None;
                    ui.global::<crate::CloudDialog>()
                        .set_cloud_sets(Default::default());
                    ui.global::<crate::CloudDialog>().set_more_sets(false);
                }
                if let Some(mut names) = event.sets {
                    let more = names.len() == 33;
                    names.truncate(32);
                    c.set_cursor = names.last().filter(|_| more).cloned();
                    let mut choices = vec![slint::SharedString::from("—")];
                    choices.extend(names.into_iter().map(slint::SharedString::from));
                    let dialog = ui.global::<crate::CloudDialog>();
                    dialog.set_cloud_sets(Rc::new(VecModel::from(choices)).into());
                    dialog.set_more_sets(more);
                }
                c.state = Some(state);
                if let Some((version, update)) = event.update {
                    drop(borrow);
                    let result = self.apply_cloud_update(version, update);
                    ui.global::<crate::CloudDialog>()
                        .set_failed(result.is_err());
                    ui.global::<crate::CloudDialog>()
                        .set_status(result.unwrap_or_else(|e| e).into());
                    return;
                }
            }
            Err(TryRecvError::Disconnected) => {
                *self.cloud.failed.borrow_mut() = Some(c.path.clone());
                borrow.take();
                status.set_stage(SyncStage::Idle as i32);
                status.set_failed(true);
                status.set_status("Cloud worker stopped. Reopen Cloud sync to reconnect.".into());
                ui.global::<crate::CloudDialog>().set_busy(false);
                ui.global::<crate::CloudDialog>().set_connected(false);
                ui.global::<crate::CloudDialog>().set_incoming(false);
                return;
            }
            Err(TryRecvError::Empty) => {}
        }
        if c.busy {
            let stage = i32::from(c.progress.stage.load(Ordering::Acquire));
            if stage != SyncStage::Idle as i32 {
                let count = c
                    .progress
                    .committed
                    .load(Ordering::Relaxed)
                    .min(i32::MAX as usize);
                if status.get_stage() != stage {
                    status.set_stage(stage);
                }
                if status.get_processed() != count as i32 {
                    status.set_processed(count as i32);
                }
            }
            return;
        }
        let Some(state) = &c.state else { return };
        if state.account.is_none() || state.mask == 0 {
            return;
        }
        let current = self.engine.borrow().mixer_session();
        let stamp = chrono::Utc::now().timestamp_millis();
        let ready = !self.saving.get()
            && !self.dirty.get()
            && !self.library.borrow().has_changes()
            && (state.mask & APP_SETTINGS == 0
                || (!self.startup_audio_saving.get() && !self.sampler.borrow().saving));
        let version = self.cloud_revision(state.mask);
        let now = Instant::now();
        let periodic = now >= c.next;
        let after_edit = state.sync_after_edit
            && !c.defer_edits
            && c.retries == 0
            && c.edit_due.is_some_and(|due| now >= due);
        if state.interval > 0 && (periodic || after_edit) && (ready || state.mask == MIXER) {
            if c.tx
                .try_send(Command::Sync(
                    (state.mask & MIXER != 0 && c.seen != Some(current))
                        .then_some((current, false, stamp)),
                    (!periodic).then_some(state.mask),
                ))
                .is_ok()
            {
                c.edit_due = None;
                c.next = now + Duration::from_secs(state.interval as u64 * 60);
                c.busy = true;
                status.set_stage(SyncStage::Scanning as i32);
                status.set_processed(0);
                ui.global::<crate::CloudDialog>().set_busy(true);
                ui.global::<crate::CloudDialog>()
                    .set_status("Synchronizing…".into());
            }
        } else if state.mask & MIXER != 0
            && Instant::now() >= c.capture_at
            && c.seen.is_some_and(|s| s != current)
            && c.tx.try_send(Command::Capture(current, stamp)).is_ok()
        {
            c.capture_at = Instant::now() + Duration::from_secs(1);
            c.busy = true;
            ui.global::<crate::CloudDialog>().set_busy(true);
        } else if ready
            && state.mask & !MIXER != 0
            && Instant::now() >= c.scan_at
            && (c.observed != Some(version) || state.mask & APP_SETTINGS != 0)
        {
            c.scan_at = Instant::now() + Duration::from_secs(30);
            let settings_only = c.observed.is_some_and(|old| old.catalog == version.catalog);
            if c.tx
                .try_send(Command::Collect(version, settings_only))
                .is_ok()
            {
                c.busy = true;
                ui.global::<crate::CloudDialog>().set_busy(true);
            }
        }
    }
    pub(super) fn cloud_settings_saved(&self) {
        let revision = &self.cloud.settings_revision;
        revision.set(revision.get().wrapping_add(1));
    }

    fn cloud_revision(&self, mask: i32) -> Revision {
        Revision {
            catalog: self.library.borrow().revision(),
            settings: if mask & SETTINGS != 0 {
                self.cloud.settings_revision.get()
            } else {
                0
            },
        }
    }

    fn apply_cloud_update(&self, version: Revision, update: Update) -> Result<String, String> {
        let mask = self
            .cloud
            .client
            .borrow()
            .as_ref()
            .and_then(|c| c.state.as_ref())
            .ok_or("Cloud account unavailable")?
            .mask;
        if self.saving.get()
            || self.dirty.get()
            || self.library.borrow().has_changes()
            || self.cloud_revision(mask) != version
        {
            return Err("Library changed. Sync before applying.".into());
        }
        let engine = self.engine.borrow();
        if [DeckId::A, DeckId::B]
            .iter()
            .any(|id| engine.snapshot(*id).playing)
            || (0..2).any(|i| engine.extra_playing(i))
            || (0..crate::sampler::SLOT_COUNT).any(|i| engine.sampler().active(i))
        {
            return Err("Pause decks and samples before applying changes".into());
        }
        drop(engine);
        if matches!(&update, Update::Playlist(_) | Update::Remove(..)) {
            self.prepare_playlist_apply()?;
        }
        if let Update::Remove(_, path, _) = &update {
            if self.deck_uses_library_path(path) || self.prepare_tags.borrow().is_some() {
                return Err("Eject the recording and close its editor before removal".into());
            }
        }
        let settings_only = matches!(&update, Update::Layout(_) | Update::Preferences(_));
        match update {
            Update::Layout(mut columns) => {
                let mut local = self.table_columns.borrow_mut();
                if self.saved_table_columns.borrow().as_ref() != Some(&*local) {
                    return Err("Save the current library view before applying changes".into());
                }
                columns.crate_icons.clone_from(&local.crate_icons);
                columns.collapsed_crates.clone_from(&local.collapsed_crates);
                columns.validate()?;
                let sort = columns.sort.unwrap_or_default();
                *local = columns;
                drop(local);
                self.library.borrow_mut().restore_table_sort(sort);
                self.publish_table_columns();
            }
            Update::Preferences(prefs) => {
                if self.quantize_preferences()? != self.saved_quantize.get() {
                    return Err("Preferences changed".into());
                }
                let saved = self.saved_quantize.get();
                self.restore_quantize_preferences(prefs);
                self.saved_quantize.set(saved);
            }
            update => {
                let removing = matches!(&update, Update::Remove(..));
                update.apply(&mut self.library.borrow_mut())?;
                if removing {
                    if let Some(ui) = self.ui.upgrade() {
                        ui.global::<crate::CloudDialog>().set_track_id(0);
                    }
                }
            }
        }
        if let Some(c) = self.cloud.client.borrow_mut().as_mut() {
            if !settings_only {
                c.observed = None;
            }
            c.scan_at = Instant::now();
        }
        self.library_changed();
        self.publish_library();
        self.save_library();
        Ok("Applied locally. Saving changes…".into())
    }
}
