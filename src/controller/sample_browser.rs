//! Selecting a file only auditions it. Slot replacement uses the regular sampler loader on Assign.
mod catalog;
mod metadata;
use super::tempo_comparison::{PreviewJob, PreviewOwner};
use super::*;
use crate::{cancellation::Cancellation, playback::SamplePreviewCache};
use std::path::Path;

const MAX_FOLDER_FILES: usize = 4096;
const FOLDER: i32 = 0;
const FAVORITES: i32 = 1;
const RECENT: i32 = 2;
const ASSIGNED: i32 = 3;
const NO_ROUTE: &str =
    "No separate headphone output (3/4). You can still assign the selected file.";

struct SampleFile {
    path: PathBuf,
    search_name: String,
    details: Option<crate::sampler::info::Details>,
    bytes: Option<u64>,
}
impl SampleFile {
    fn new(path: PathBuf) -> Self {
        let search_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        Self {
            path,
            search_name,
            details: None,
            bytes: None,
        }
    }

    fn category<'a>(&'a self, catalog: &'a catalog::Catalog) -> &'a str {
        catalog
            .category(&self.path)
            .or_else(|| self.details.as_ref().map(|d| d.category.as_str()))
            .unwrap_or_default()
    }

    fn matches(&self, query: &str, category: &str, catalog: &catalog::Catalog) -> bool {
        self.search_name.contains(query)
            && (category.is_empty() || self.category(catalog).to_lowercase().contains(category))
    }
    fn row(&self, scanning: bool, catalog: &catalog::Catalog) -> crate::SampleBrowserRow {
        let details = self.details.as_ref();
        crate::SampleBrowserRow {
            name: self
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref()
                .into(),
            duration: details
                .and_then(|d| d.duration_ms)
                .map(|ms| format!("{}.{:03} s", ms / 1000, ms % 1000).into())
                .unwrap_or_default(),
            category: self.category(catalog).into(),
            favorite: catalog.favorite(&self.path),
            file_size: file_size(self.bytes),
            from_genre: catalog.category(&self.path).is_none()
                && details.is_some_and(|d| d.from_genre),
            pending: scanning && details.is_none(),
        }
    }
}

struct FolderJob {
    cancel: Cancellation,
    result: Receiver<Result<Option<Vec<SampleFile>>, String>>,
}

impl FolderJob {
    fn start(picker: LibraryFolderPicker) -> Result<Self, String> {
        let cancel = Cancellation::default();
        let worker = cancel.clone();
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("sample-folder".into())
            .spawn(move || {
                let found = picker().map(|p| list_audio_files(&p, &worker)).transpose();
                let _ = tx.send(found);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { cancel, result })
    }
}

fn list_audio_files(dir: &Path, cancel: &Cancellation) -> Result<Vec<SampleFile>, String> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        cancel.check()?;
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if crate::audio_formats::supported(&path)
            && entry.file_type().map_err(|e| e.to_string())?.is_file()
        {
            if files.len() == MAX_FOLDER_FILES {
                return Err(format!("This folder has more than {MAX_FOLDER_FILES} audio files. Choose a smaller folder."));
            }
            files.push(SampleFile::new(path));
        }
    }
    cancel.check()?;
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

pub(super) fn file_size(bytes: Option<u64>) -> slint::SharedString {
    bytes
        .map(|n| format!("{} KiB", n.div_ceil(1024)).into())
        .unwrap_or_default()
}

// Build one small alpha mask per load. Slint tints it using the current category.
pub(super) fn pad_waveform(peaks: &[f32]) -> slint::Image {
    const WIDTH: usize = 64;
    const MID: usize = 10;
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(WIDTH as u32, 20);
    let bytes = buffer.make_mut_bytes();
    for (x, peak) in peaks.iter().take(WIDTH).enumerate() {
        let half = (peak.clamp(0.0, 1.0) * MID as f32).round() as usize;
        for y in MID - half..MID + half {
            let start = (y * WIDTH + x) * 4;
            bytes[start..start + 4].fill(255);
        }
    }
    slint::Image::from_rgba8(buffer)
}

#[derive(Default)]
pub(super) struct Browser {
    pub(super) catalog: catalog::Catalog,
    pub(super) waveforms: [slint::Image; crate::sampler::SLOT_COUNT],
    pub(super) manual_load: Option<(usize, u64)>,
    collection: i32,
    folder_paths: Vec<PathBuf>,
    slot: Option<usize>,
    files: Vec<SampleFile>,
    visible: Vec<usize>,
    selected: Option<usize>,
    epoch: u64,
    wants_audio: bool,
    cache: SamplePreviewCache,
    folder: Option<FolderJob>,
    details: Option<metadata::Job>,
    choose_folder: bool,
}

impl Browser {
    pub(super) fn reset_catalog(&mut self, library: Option<&Path>) {
        self.folder_paths.clear();
        self.collection = FOLDER;
        self.manual_load = None;
        self.catalog.reset(
            library
                .filter(|p| p.is_absolute())
                .map(|p| crate::library_store::side_path(p, ".samples.sqlite3")),
        );
    }

    fn show_collection(&mut self, kind: i32, c: &AudioController, ui: &AppWindow) {
        if self.slot.is_none() || ui.get_samp_preview_busy() {
            return;
        }
        let paths = match kind {
            FOLDER => self.folder_paths.clone(),
            FAVORITES => self.catalog.favorites(),
            RECENT => self.catalog.recent(),
            ASSIGNED => {
                let mut paths = Vec::new();
                for path in c.sampler.borrow().preferences.paths.iter().flatten() {
                    if !paths.contains(path) {
                        paths.push(path.clone());
                    }
                }
                paths
            }
            _ => return,
        };
        self.clear_folder(c, ui);
        self.collection = kind;
        ui.set_samp_preview_collection(kind);
        self.files = paths.into_iter().map(SampleFile::new).collect();
        let status = if self.files.is_empty() {
            if kind == FOLDER {
                "Choose a folder to browse local samples."
            } else {
                "No samples in this collection"
            }
        } else {
            self.details = metadata::Job::start(&self.files).ok();
            if ui.get_samp_preview_route() {
                "Select a sample to audition on headphones."
            } else {
                NO_ROUTE
            }
        };
        ui.set_samp_preview_status(status.into());
        self.filter("", c, ui);
    }

    fn edit_selected(&mut self, value: Option<&str>, c: &AudioController, ui: &AppWindow) {
        if self.slot.is_none() || ui.get_samp_preview_busy() {
            return;
        }
        let Some(file) = self.selected.and_then(|i| self.files.get(i)) else {
            return;
        };
        let result = match value {
            Some(category) => self.catalog.set_category(&file.path, category),
            None => self.catalog.toggle(&file.path),
        };
        if let Err(error) = result {
            ui.set_samp_preview_status(error.into());
            return;
        }
        if value.is_some() {
            ui.set_samp_preview_override_category(
                self.catalog.category(&file.path).unwrap_or_default().into(),
            );
        } else if self.collection == FAVORITES {
            self.show_collection(FAVORITES, c, ui);
            return;
        }
        self.filter(ui.get_samp_preview_query().as_str(), c, ui);
    }

    fn poll_catalog(&mut self, c: &AudioController, ui: &AppWindow) {
        let loading = !self.catalog.ready();
        let result = self.catalog.poll();
        ui.set_samp_preview_catalog_ready(self.catalog.ready());
        if let Some(Err(error)) = result {
            if self.slot.is_some() {
                ui.set_samp_preview_status(error.into());
            } else {
                c.sampler_status(error);
            }
        } else if self.slot.is_some() && !ui.get_samp_preview_busy() {
            if loading && self.catalog.ready() {
                if let Some(file) = self.selected.and_then(|i| self.files.get(i)) {
                    ui.set_samp_preview_override_category(
                        self.catalog.category(&file.path).unwrap_or_default().into(),
                    );
                }
                self.filter(ui.get_samp_preview_query().as_str(), c, ui);
            }
            // Keep the list stable while the DJ auditions or edits a selected file.
            if result.is_some()
                && self.collection == RECENT
                && self.selected.is_none()
                && ui.get_samp_preview_query().is_empty()
                && ui.get_samp_preview_category().is_empty()
                && self
                    .files
                    .iter()
                    .map(|f| &f.path)
                    .ne(self.catalog.recent().iter())
            {
                self.show_collection(RECENT, c, ui);
            }
        }
    }

    fn stop(&mut self, c: &AudioController) {
        self.wants_audio = false;
        self.epoch = self.epoch.wrapping_add(1);
        c.cancel_preview_job(PreviewOwner::Sample);
        c.engine.borrow().stop_tempo_preview();
    }

    fn filter(&mut self, query: &str, c: &AudioController, ui: &AppWindow) {
        let query = query.trim().to_lowercase();
        let category = ui.get_samp_preview_category().trim().to_lowercase();
        self.visible.clear();
        let mut names = Vec::new();
        for (index, file) in self.files.iter().enumerate() {
            if file.matches(&query, &category, &self.catalog) {
                self.visible.push(index);
                names.push(file.row(self.details.is_some(), &self.catalog));
            }
        }
        let visible_selection = self
            .selected
            .and_then(|i| self.visible.binary_search(&i).ok());
        if self.selected.is_some() && visible_selection.is_none() {
            self.stop(c);
            self.selected = None;
            ui.set_samp_preview_path(Default::default());
            ui.set_samp_preview_override_category(Default::default());
            ui.set_samp_preview_status(if ui.get_samp_preview_route() {
                "Select a sample to audition on headphones.".into()
            } else {
                NO_ROUTE.into()
            });
        }
        ui.set_samp_preview_files(ModelRc::new(VecModel::from(names)));
        ui.set_samp_preview_index(visible_selection.map_or(-1, |i| i as i32));
    }

    fn clear_folder(&mut self, c: &AudioController, ui: &AppWindow) {
        self.stop(c);
        if let Some(job) = &self.folder {
            job.cancel.request();
        }
        self.choose_folder = false;
        self.details = None;
        self.files = Vec::new();
        self.visible = Vec::new();
        ui.set_samp_preview_query(Default::default());
        ui.set_samp_preview_category(Default::default());
        ui.set_samp_preview_path(Default::default());
        ui.set_samp_preview_override_category(Default::default());
        self.selected = None;
        self.cache.clear();
        ui.set_samp_preview_files(Default::default());
        ui.set_samp_preview_index(-1);
        ui.set_samp_preview_bytes(0);
        ui.set_samp_preview_busy(false);
    }

    fn poll_details(&mut self, c: &AudioController, ui: &AppWindow) {
        let Some(job) = &self.details else { return };
        let rows = ui.get_samp_preview_files();
        let category = ui.get_samp_preview_category().trim().to_lowercase();
        let query = ui.get_samp_preview_query().trim().to_lowercase();
        let mut finished = false;
        for _ in 0..metadata::ROWS_PER_TICK {
            match job.results.try_recv() {
                Ok((index, details, bytes)) => {
                    let Some(file) = self.files.get_mut(index) else {
                        continue;
                    };
                    file.details = Some(details);
                    file.bytes = bytes;
                    match self.visible.binary_search(&index) {
                        Ok(visible) => rows.set_row_data(visible, file.row(false, &self.catalog)),
                        Err(at)
                            if !category.is_empty()
                                && file.matches(&query, &category, &self.catalog) =>
                        {
                            if let Some(model) = rows
                                .as_any()
                                .downcast_ref::<VecModel<crate::SampleBrowserRow>>()
                            {
                                self.visible.insert(at, index);
                                model.insert(at, file.row(false, &self.catalog));
                                if let Some(i) = self
                                    .selected
                                    .and_then(|selected| self.visible.binary_search(&selected).ok())
                                {
                                    ui.set_samp_preview_index(i as i32);
                                }
                            }
                        }
                        Err(_) => (),
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.details = None;
            if self.files.iter().any(|file| file.details.is_none()) {
                self.filter(ui.get_samp_preview_query().as_str(), c, ui);
            }
        }
    }
    fn poll_folder(&mut self, c: &AudioController, ui: &AppWindow) {
        if let Some(job) = &self.folder {
            let finished = match job.result.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("Folder picker stopped.".into())),
            };
            if let Some(result) = finished {
                let cancelled = job.cancel.is_cancelled();
                self.folder = None;
                if !cancelled && self.slot.is_some() {
                    ui.set_samp_preview_busy(false);
                    let status = match result {
                        Ok(Some(files)) => {
                            self.clear_folder(c, ui);
                            self.folder_paths =
                                files.iter().map(|file| file.path.clone()).collect();
                            self.collection = FOLDER;
                            ui.set_samp_preview_collection(FOLDER);
                            self.details = if files.is_empty() {
                                None
                            } else {
                                metadata::Job::start(&files).ok()
                            };
                            self.files = files;
                            let count = self.files.len();
                            self.filter(ui.get_samp_preview_query().as_str(), c, ui);
                            if count == 0 {
                                "No supported audio files in this folder.".into()
                            } else if !ui.get_samp_preview_route() {
                                NO_ROUTE.into()
                            } else {
                                format!("{count} audio files. Select a sample to audition.")
                            }
                        }
                        Ok(None) => "Folder selection cancelled.".into(),
                        Err(e) => format!("Cannot list samples: {e}"),
                    };
                    ui.set_samp_preview_status(status.into());
                }
            }
        }
        if self.slot.is_some() && self.choose_folder && self.folder.is_none() {
            self.choose_folder = false;
            let picker = c.library_folder_picker.borrow().clone();
            match picker
                .ok_or_else(|| "Folder picker unavailable.".to_string())
                .and_then(FolderJob::start)
            {
                Ok(folder) => self.folder = Some(folder),
                Err(e) => {
                    ui.set_samp_preview_busy(false);
                    ui.set_samp_preview_status(e.into());
                }
            }
        }
    }
}

impl AudioController {
    pub(super) fn note_sample_use(&self, state: &crate::sampler::State, slot: usize) {
        let source = state.shared.tonal_source(slot).unwrap_or(slot);
        if let Some(path) = state.preferences.paths[source].as_deref() {
            self.sample_browser.borrow_mut().catalog.used(path);
        }
    }

    pub(super) fn wire_sample_browser(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.on_show_sample_collection(move |kind| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            c.sample_browser.borrow_mut().show_collection(kind, &c, &ui);
        });
        let weak = Rc::downgrade(self);
        ui.on_toggle_sample_favorite(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            c.sample_browser.borrow_mut().edit_selected(None, &c, &ui);
        });
        let weak = Rc::downgrade(self);
        ui.on_save_sample_category(move |value| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            c.sample_browser
                .borrow_mut()
                .edit_selected(Some(value.as_str()), &c, &ui);
        });
        let weak = Rc::downgrade(self);
        ui.on_open_sample_browser(move |slot| {
            if let Some(c) = weak.upgrade() {
                c.open_sample_browser(slot);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_close_sample_browser(move || {
            if let Some(c) = weak.upgrade() {
                c.close_sample_browser();
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_choose_sample_folder(move || {
            if let Some(c) = weak.upgrade() {
                c.choose_sample_folder();
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_filter_sample_preview(move |query| {
            if let Some(c) = weak.upgrade() {
                if let Some(ui) = c.ui.upgrade() {
                    let mut browser = c.sample_browser.borrow_mut();
                    if browser.slot.is_some()
                        && ui.get_samp_preview_open()
                        && !ui.get_samp_preview_busy()
                    {
                        ui.set_samp_preview_query(query.clone());
                        browser.filter(query.as_str(), &c, &ui);
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_select_sample_preview(move |index| {
            if let Some(c) = weak.upgrade() {
                c.select_sample_preview(index);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_assign_sample_preview(move || {
            if let Some(c) = weak.upgrade() {
                c.assign_sample_preview();
            }
        });
    }

    fn open_sample_browser(&self, slot: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !ui.get_sampler_open()
            || !self.storage_ready.get()
            || !(0..crate::sampler::SLOT_COUNT as i32).contains(&slot)
            || self.pending_device_switch.borrow().is_some()
        {
            return;
        }
        self.close_clip_check();
        self.close_comparison();
        self.close_reference_editor();
        self.close_sample_browser();
        let route = self.engine.borrow().preview_route_available();
        ui.set_samp_preview_slot(slot);
        ui.set_samp_preview_index(-1);
        ui.set_samp_preview_route(route);
        let mut b = self.sample_browser.borrow_mut();
        b.slot = Some(slot as usize);
        ui.set_samp_preview_catalog_ready(b.catalog.ready());
        let kind = b.collection;
        b.show_collection(kind, self, &ui);
        drop(b);
        ui.set_samp_preview_open(true);
    }

    pub(super) fn close_sample_browser(&self) {
        let mut b = self.sample_browser.borrow_mut();
        if b.slot.take().is_none() {
            return;
        }
        if let Some(ui) = self.ui.upgrade() {
            b.clear_folder(self, &ui);
            ui.set_samp_preview_open(false);
            ui.set_samp_preview_route(false);
            ui.set_samp_preview_status(Default::default());
        } else {
            b.stop(self);
            if let Some(job) = &b.folder {
                job.cancel.request();
            }
        }
    }

    fn choose_sample_folder(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut b = self.sample_browser.borrow_mut();
        if b.slot.is_none() || !ui.get_sampler_open() || ui.get_samp_preview_busy() {
            return;
        }
        // A cancelled picker keeps the selection and filters of the previous collection.
        b.stop(self);
        b.choose_folder = true;
        ui.set_samp_preview_busy(true);
        ui.set_samp_preview_status("Choosing a sample folder…".into());
        b.poll_folder(self, &ui);
    }

    fn select_sample_preview(&self, index: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut b = self.sample_browser.borrow_mut();
        if b.slot.is_none() || !ui.get_sampler_open() || ui.get_samp_preview_busy() {
            return;
        }
        let Some(i) = usize::try_from(index)
            .ok()
            .and_then(|i| b.visible.get(i))
            .copied()
        else {
            return;
        };
        b.stop(self);
        b.selected = Some(i);
        ui.set_samp_preview_path(b.files[i].path.to_string_lossy().as_ref().into());
        ui.set_samp_preview_override_category(
            b.catalog
                .category(&b.files[i].path)
                .unwrap_or_default()
                .into(),
        );
        ui.set_samp_preview_index(index);
        b.wants_audio = self.engine.borrow().preview_route_available()
            && self.pending_device_switch.borrow().is_none();
        ui.set_samp_preview_route(b.wants_audio);
        ui.set_samp_preview_status(
            if b.wants_audio {
                "Loading headphone preview…"
            } else {
                NO_ROUTE
            }
            .into(),
        );
        drop(b);
        self.poll_sample_browser();
    }

    fn assign_sample_preview(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !ui.get_sampler_open() || ui.get_samp_preview_busy() {
            return;
        }
        let b = self.sample_browser.borrow();
        let (Some(slot), Some(path)) = (
            b.slot,
            b.selected
                .and_then(|i| b.files.get(i))
                .map(|f| f.path.clone()),
        ) else {
            return;
        };
        drop(b);
        let result = self.load_sampler_slot(
            &mut self.sampler.borrow_mut(),
            slot,
            Arc::new(move || Some(path.clone())),
        );
        match result {
            Ok(()) => self.close_sample_browser(),
            Err(e) => ui.set_samp_preview_status(e.into()),
        }
    }

    pub(super) fn poll_sample_browser(&self) {
        let done = self.take_preview_result(PreviewOwner::Sample);
        let Some(ui) = self.ui.upgrade() else { return };
        if self.sample_browser.borrow().slot.is_some()
            && (!ui.get_sampler_open()
                || !ui.get_samp_preview_open()
                || self.pending_device_switch.borrow().is_some())
        {
            self.close_sample_browser();
        }
        let mut b = self.sample_browser.borrow_mut();
        b.poll_catalog(self, &ui);
        b.poll_folder(self, &ui);
        b.poll_details(self, &ui);
        if b.slot.is_none() {
            return;
        }
        let route = self.engine.borrow().preview_route_available();
        if route != ui.get_samp_preview_route() {
            ui.set_samp_preview_route(route);
            if route {
                ui.set_samp_preview_status("Select a sample to audition on headphones.".into());
            } else {
                b.stop(self);
                ui.set_samp_preview_status(NO_ROUTE.into());
            }
        }
        if !route || !b.wants_audio {
            return;
        }
        let Some(index) = b.selected else { return };
        if let Some((epoch, false, result)) = done {
            if b.epoch == epoch {
                b.wants_audio = false;
                match result.and_then(|clip| {
                    self.engine.borrow().play_sample_preview(&clip)?;
                    let path = b.files[index].path.clone();
                    b.cache.insert(path, clip);
                    Ok(())
                }) {
                    Ok(()) => {
                        ui.set_samp_preview_bytes(b.cache.bytes() as i32);
                        ui.set_samp_preview_status(
                            "Headphone preview. Assign to replace this slot.".into(),
                        );
                    }
                    Err(e) => ui.set_samp_preview_status(e.into()),
                }
                return;
            }
        }
        if self.preview_job.borrow().is_none() {
            let path = b.files[index].path.clone();
            let cached = b.cache.get(&path);
            match PreviewJob::sample(path, b.epoch, cached) {
                Ok(job) => *self.preview_job.borrow_mut() = Some(job),
                Err(e) => {
                    b.wants_audio = false;
                    ui.set_samp_preview_status(e.into());
                }
            }
        }
    }
}
