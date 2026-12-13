use super::*;
use crate::recording::preferences::Preferences;
use crate::{
    recording::{
        catalog::{self, Entry},
        writer::{self, Event, Job, Options},
    },
    DialogPage, RecordingDialog, RecordingRow,
};
use std::sync::atomic::Ordering;
mod browser;

struct Live {
    job: Job,
    session: Option<String>,
    rate: u32,
    bps: u64,
    split_seconds: u64,
    shown: Option<(u64, u64)>,
}
type CatalogReply = Result<browser::Catalog, String>;
#[derive(Default)]
pub(super) struct State {
    live: Option<Live>,
    pending: Option<Receiver<CatalogReply>>,
    reload: bool,
    entries: Rc<Vec<browser::Located>>,
    loaded: bool,
    destination: Option<PathBuf>,
    extra_bytes: u64,
}
struct Rows {
    entries: Rc<Vec<browser::Located>>,
    order: Vec<usize>,
}

// Sort indices only and format the rows requested by Slint's ListView.
impl slint::Model for Rows {
    type Data = RecordingRow;
    fn row_count(&self) -> usize {
        self.order.len()
    }
    fn row_data(&self, index: usize) -> Option<RecordingRow> {
        let row = self.entries.get(*self.order.get(index)?)?;
        let e = &row.entry;
        let date = chrono::DateTime::parse_from_rfc3339(&e.date)
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|_| e.date.clone());
        let bpm = e.bpm.map(|n| format!("{n} BPM")).unwrap_or_default();
        let details = [e.artist.as_str(), &e.genre, &bpm, &e.comments]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        Some(RecordingRow {
            id: row.token.as_str().into(),
            name: e.name.as_str().into(),
            artist: e.artist.as_str().into(),
            format: e.format.to_ascii_uppercase().into(),
            length: duration(e.frames / u64::from(e.rate)).into(),
            size: size(e.bytes).into(),
            date: date.into(),
            source: e.source.as_str().into(),
            detail: details.into(),
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn optional_text(input: &str) -> Result<String, String> {
    if input.trim().is_empty() {
        Ok(String::new())
    } else {
        catalog::text(input)
    }
}

fn duration(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}
fn size(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / 1048576.)
}

impl AudioController {
    pub(super) fn recording_active(&self) -> bool {
        self.recorder.borrow().live.is_some()
    }
    pub(super) fn reset_recording_profile(&self) -> bool {
        self.poll_recorder();
        let mut state = self.recorder.borrow_mut();
        if state.live.is_some() || state.pending.is_some() {
            drop(state);
            self.recording_status(
                "Finish the recording or recording catalog operation before switching profiles."
                    .into(),
            );
            return false;
        }
        *state = State::default();
        drop(state);
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<RecordingDialog>();
            d.set_settings_loaded(false);
            d.set_folder_ready(false);
            d.set_destination(Default::default());
            d.set_title(Default::default());
            d.set_artist(Default::default());
            d.set_bpm(Default::default());
            d.set_genre(Default::default());
            d.set_comments(Default::default());
            d.set_status(Default::default());
            d.set_offline(0);
            d.set_duration(Default::default());
            d.set_size(Default::default());
            ui.close_dialog(DialogPage::Recording);
            self.show_recordings();
        }
        true
    }
    pub(super) fn wire_recorder(self: &Rc<Self>, ui: &AppWindow) {
        let dialog = ui.global::<RecordingDialog>();
        let weak = Rc::downgrade(self);
        dialog.on_open_recorder(move || {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    ui.open_dialog(DialogPage::Recording);
                    c.request_recording_catalog(None);
                }
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_start(move || {
            if let Some(c) = weak.upgrade() {
                if let Err(error) = c.start_recording() {
                    c.recording_status(error);
                }
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_toggle_pause(move || {
            if let Some(c) = weak.upgrade() {
                let state = c.recorder.borrow();
                if let (Some(live), Some(ui)) = (state.live.as_ref(), c.ui.upgrade()) {
                    let d = ui.global::<RecordingDialog>();
                    if !d.get_stopping() {
                        let paused = !d.get_paused();
                        live.job.pause(paused);
                        d.set_paused(paused);
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_stop(move || {
            if let Some(c) = weak.upgrade() {
                c.stop_recording();
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_reload(move || {
            if let Some(c) = weak.upgrade() {
                c.show_recordings();
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_manage(move |action, id, name| {
            if let Some(c) = weak.upgrade() {
                c.request_recording_catalog(Some((action, id.to_string(), name.to_string())));
            }
        });
        let weak = ui.as_weak();
        dialog.on_dismiss(move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<RecordingDialog>().set_confirming(false);
                ui.close_dialog(DialogPage::Recording);
            }
        });
    }

    pub(super) fn recording_session_in_use(&self, id: &str) -> bool {
        self.recorder
            .borrow()
            .live
            .as_ref()
            .is_some_and(|s| s.session.as_deref() == Some(id))
    }

    pub(super) fn recording_root(&self) -> Result<PathBuf, String> {
        if !self.storage_ready.get() {
            return Err("Wait for the library to finish loading.".into());
        }
        self.assistant_library
            .borrow()
            .as_ref()
            .filter(|p| p.is_absolute())
            .map(|p| crate::library_store::side_path(p, ".recordings"))
            .ok_or_else(|| "Recording profile is unavailable.".into())
    }
    fn recording_status(&self, text: String) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<RecordingDialog>()
                .set_status(text.as_str().into());
            ui.set_status(text.into());
        }
    }
    fn start_recording(&self) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        if self.recorder.borrow().live.is_some() {
            return Err("A recording is already active.".into());
        }
        let d = ui.global::<RecordingDialog>();
        let engine = self.engine.borrow();
        if !ui.get_audio_enabled()
            || engine.output_failed()
            || self.pending_device_switch.borrow().is_some()
        {
            return Err("A working audio output is required.".into());
        }
        let source = match d.get_source() {
            0 => 3,
            1 => 1,
            2 => 2,
            _ => return Err("Invalid recording source".into()),
        };
        let format = match d.get_format() {
            0 => "wav",
            1 => "flac",
            2 => "mp3",
            _ => return Err("Invalid recording format".into()),
        };
        let bitrate = [128, 256, 320][d.get_quality().clamp(0, 2) as usize];
        let default_title = chrono::Local::now()
            .format("Mix %Y-%m-%d %H-%M")
            .to_string();
        let title = d.get_title();
        let artist = d.get_artist();
        let rate = engine.output_rate();
        let bpm = d.get_bpm();
        let bpm = if bpm.trim().is_empty() {
            None
        } else {
            Some(
                bpm.trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|n| (1..=999).contains(n))
                    .ok_or("Enter recording BPM from 1 to 999 or leave it blank.")?,
            )
        };
        let root = {
            let state = self.recorder.borrow();
            state
                .destination
                .clone()
                .filter(|_| state.pending.is_none())
                .ok_or("Choose an available recording folder.")?
        };
        let opts = Options {
            base: self.recording_root()?,
            root,
            genre: optional_text(d.get_genre().as_str())?,
            comments: optional_text(d.get_comments().as_str())?,
            bpm,
            title: catalog::text(if title.trim().is_empty() {
                &default_title
            } else {
                title.as_str()
            })?,
            artist: if artist.trim().is_empty() {
                String::new()
            } else {
                catalog::text(artist.as_str())?
            },
            rate,
            source,
            format,
            bitrate,
            split_minutes: if d.get_split() {
                d.get_split_minutes().clamp(15, 120) as u32
            } else {
                0
            },
        };
        let split_seconds = u64::from(opts.split_minutes) * 60;
        let job = writer::start(engine.recording_feed.clone(), opts)?;
        let bps = match format {
            "mp3" => u64::from(bitrate) * 1000,
            "flac" => 850_000,
            _ => 1_411_200,
        };
        self.recorder.borrow_mut().live = Some(Live {
            job,
            session: None,
            rate,
            bps,
            split_seconds,
            shown: None,
        });
        d.set_active(true);
        d.set_ready(false);
        d.set_stopping(false);
        d.set_paused(false);
        d.set_status("Starting recording…".into());
        Ok(())
    }
    pub(super) fn stop_recording(&self) {
        if let Some(live) = self.recorder.borrow().live.as_ref() {
            live.job.stop();
            if let Some(ui) = self.ui.upgrade() {
                ui.global::<RecordingDialog>().set_stopping(true);
            }
        }
    }
    pub(super) fn finish_recording(&self) -> Result<(), String> {
        let stopped = self
            .recorder
            .borrow_mut()
            .live
            .as_mut()
            .map_or(Ok(()), |live| live.job.finish());
        // Even after a timeout, preserve any already published split files
        // in mix history. The UI loop is over, so do not start a catalog reload.
        Self::combine_save_results(stopped, self.drain_recording_events())
            .map_err(|error| format!("Recording did not complete: {error}"))
    }
    fn drain_recording_events(&self) -> Result<(), String> {
        loop {
            let event = {
                let state = self.recorder.borrow();
                let Some(live) = &state.live else { break };
                match live.job.events.try_recv() {
                    Ok(e) => e,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        Event::End(Err("Recording worker stopped.".into()))
                    }
                }
            };
            match event {
                Event::Started => {
                    let session = self.mix_recording_started();
                    if let Some(live) = self.recorder.borrow_mut().live.as_mut() {
                        live.session = session;
                    }
                    if let Some(ui) = self.ui.upgrade() {
                        let d = ui.global::<RecordingDialog>();
                        d.set_ready(true);
                        d.set_status("Recording".into());
                    }
                }
                Event::Saved(path) => {
                    let session = self
                        .recorder
                        .borrow()
                        .live
                        .as_ref()
                        .and_then(|l| l.session.clone());
                    if let Some(id) = session {
                        self.mix_recording_saved(&id, &path);
                    }
                    self.recorder.borrow_mut().reload = true;
                }
                Event::End(result) => {
                    self.recorder.borrow_mut().reload = true;
                    let finished = self.recorder.borrow_mut().live.take();
                    if let Some(ui) = self.ui.upgrade() {
                        let d = ui.global::<RecordingDialog>();
                        d.set_active(false);
                        d.set_ready(false);
                        d.set_stopping(false);
                        d.set_paused(false);
                        d.set_countdown(Default::default());
                        if let Some(live) = finished {
                            d.set_duration(
                                duration(
                                    live.job.frames.load(Ordering::Acquire) / u64::from(live.rate),
                                )
                                .into(),
                            );
                            d.set_size(size(live.job.bytes.load(Ordering::Acquire)).into());
                        }
                    }
                    self.recording_status(match &result {
                        Ok(()) => "Recording stopped.".to_string(),
                        Err(error) => error.clone(),
                    });
                    return result;
                }
            }
        }
        Ok(())
    }

    pub(super) fn poll_recorder(&self) {
        // During playback the event handler itself displays any error.
        let _ = self.drain_recording_events();
        if let Some(ui) = self.ui.upgrade() {
            let mut state = self.recorder.borrow_mut();
            if let Some(live) = &mut state.live {
                let frames = live.job.frames.load(Ordering::Relaxed);
                let seconds = frames / u64::from(live.rate);
                let physical = live.job.bytes.load(Ordering::Relaxed);
                let estimate = if physical > 0 {
                    physical as f64
                } else {
                    frames as f64 * live.bps as f64 / (8. * f64::from(live.rate))
                };
                let tenths = (estimate * 10. / 1048576.) as u64;
                if live.shown != Some((seconds, tenths)) {
                    let d = ui.global::<RecordingDialog>();
                    d.set_duration(duration(seconds).into());
                    d.set_size(format!("{:.1} MiB", tenths as f64 / 10.).into());
                    d.set_countdown(if live.split_seconds > 0 {
                        duration(live.split_seconds - seconds % live.split_seconds).into()
                    } else {
                        Default::default()
                    });
                    live.shown = Some((seconds, tenths));
                }
            }
            let reply = state.pending.as_ref().and_then(|rx| match rx.try_recv() {
                Ok(v) => Some(v),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Recording catalog worker stopped.".into()))
                }
            });
            if let Some(result) = reply {
                state.pending = None;
                ui.global::<RecordingDialog>().set_busy(false);
                match result {
                    Ok(inventory) => {
                        let dialog = ui.global::<RecordingDialog>();
                        if !state.loaded {
                            let p = &inventory.preferences;
                            dialog.set_format(p.format);
                            dialog.set_source(p.source);
                            dialog.set_quality(p.quality);
                            dialog.set_split(p.split);
                            dialog.set_split_minutes(p.minutes);
                            dialog.set_artist(p.artist.as_str().into());
                            dialog.set_settings_loaded(true);
                            state.loaded = true;
                        }
                        if let Some(notice) = inventory.notice {
                            dialog.set_status(notice.into());
                        }
                        dialog.set_destination(inventory.active.to_string_lossy().as_ref().into());
                        dialog.set_offline(inventory.offline);
                        dialog.set_folder_ready(inventory.ready);
                        state.destination = inventory.ready.then_some(inventory.active);
                        state.entries = Rc::new(inventory.entries);
                        state.extra_bytes = inventory.unfinished_bytes;
                        dialog.set_unfinished(inventory.unfinished as i32);
                        dialog.set_unreadable(inventory.unreadable as i32);
                        dialog.set_low_space(inventory.low);
                        drop(state);
                        self.show_recordings();
                    }
                    Err(error) => {
                        drop(state);
                        self.recording_status(error);
                    }
                }
            } else {
                drop(state);
            }
            let needs_reload = {
                let mut s = self.recorder.borrow_mut();
                s.pending.is_none() && std::mem::take(&mut s.reload)
            };
            if needs_reload {
                self.request_recording_catalog(None);
            }
        }
    }

    fn request_recording_catalog(&self, action: Option<(i32, String, String)>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let root = match self.recording_root() {
            Ok(root) => root,
            Err(e) => {
                self.recording_status(e);
                return;
            }
        };
        let mut s = self.recorder.borrow_mut();
        if s.pending.is_some() {
            if action.is_none() {
                s.reload = true;
            }
            return;
        }
        let task = match action {
            None | Some((6, _, _)) => browser::Task::Refresh,
            Some((action @ 0..=2, token, name)) => {
                let Some(row) = s.entries.iter().find(|row| row.token == token) else {
                    return;
                };
                let entry = &row.entry;
                let picker = (action == 1).then(|| {
                    let safe: String = entry
                        .name
                        .chars()
                        .map(|ch| {
                            if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                                '_'
                            } else {
                                ch
                            }
                        })
                        .take(48)
                        .collect();
                    ui.file_dialog()
                        .set_file_name(format!("Mix-{safe}.{}", entry.format))
                });
                browser::Task::Manage {
                    root: row.root.clone(),
                    id: entry.id.clone(),
                    action,
                    name,
                    picker,
                }
            }
            Some((kind, _, _)) if s.live.is_none() && s.loaded => {
                let d = ui.global::<RecordingDialog>();
                match kind {
                    3 => browser::Task::Choose(ui.file_dialog()),
                    4 => browser::Task::ResetFolder,
                    5 => browser::Task::Defaults {
                        format: d.get_format(),
                        quality: d.get_quality(),
                        source: d.get_source(),
                        minutes: d.get_split_minutes(),
                        split: d.get_split(),
                        artist: d.get_artist().to_string(),
                    },
                    _ => return,
                }
            }
            _ => return,
        };
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("recording-catalog".into())
            .spawn(move || {
                let _ = tx.send(browser::run(&root, task));
            }) {
            Ok(_) => {
                s.pending = Some(rx);
                ui.global::<RecordingDialog>().set_busy(true);
            }
            Err(e) => {
                drop(s);
                self.recording_status(e.to_string());
            }
        }
    }
    fn show_recordings(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<RecordingDialog>();
        let state = self.recorder.borrow();
        let extra_bytes = state.extra_bytes;
        let entries = state.entries.clone();
        drop(state);
        let mut order: Vec<_> = (0..entries.len()).collect();
        let sort = d.get_sort();
        let descending = d.get_descending();
        order.sort_unstable_by(|&left, &right| {
            let a = &entries[left].entry;
            let b = &entries[right].entry;
            let cmp = match sort {
                0 => a.name.cmp(&b.name),
                1 => (u128::from(a.frames) * u128::from(b.rate))
                    .cmp(&(u128::from(b.frames) * u128::from(a.rate))),
                2 => a.bytes.cmp(&b.bytes),
                4 => a.source.cmp(&b.source),
                5 => a.format.cmp(&b.format),
                6 => a.artist.cmp(&b.artist),
                _ => a.date.cmp(&b.date),
            }
            .then_with(|| entries[left].token.cmp(&entries[right].token));
            if descending {
                cmp.reverse()
            } else {
                cmp
            }
        });
        let selected = d.get_selected();
        if !entries.iter().any(|e| e.token == selected.as_str()) {
            d.set_details(Default::default());
            d.set_selected(Default::default());
            d.set_edit_name(Default::default());
            d.set_confirming(false);
        }
        d.set_total(
            size(
                entries
                    .iter()
                    .fold(extra_bytes, |sum, e| sum.saturating_add(e.entry.bytes)),
            )
            .into(),
        );
        d.set_rows(Rc::new(Rows { entries, order }).into());
    }
}
