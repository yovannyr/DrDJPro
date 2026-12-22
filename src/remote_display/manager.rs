//! UI-thread library snapshot. Scans and ordered profile writes run off the UI thread.
use crate::{AppWindow, VisualManager};
use drdj_visuals::*;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) fn model(items: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        items.into_iter().map(Into::into).collect::<Vec<_>>(),
    ))
}
#[derive(Default)]
struct Store {
    send: Option<mpsc::Sender<Profile>>,
    errors: Option<mpsc::Receiver<String>>,
    join: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Store {
    fn drop(&mut self) {
        self.send.take();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
impl Store {
    fn open(&mut self) -> Result<(Profile, Option<PathBuf>), String> {
        let path = dirs::config_local_dir()
            .ok_or("Profile directory unavailable")?
            .join("DrDJPro/visualizer.json");
        let result = Profile::load(&path).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel::<Profile>();
        let (err, errors) = mpsc::channel();
        self.join = Some(
            std::thread::Builder::new()
                .name("preset-profile".into())
                .spawn(move || {
                    while let Ok(p) = rx.recv() {
                        let latest = rx.try_iter().last().unwrap_or(p);
                        if let Err(e) = latest.save(&path) {
                            let _ = err.send(e.to_string());
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        self.send = Some(tx);
        self.errors = Some(errors);
        Ok(result)
    }
}
#[derive(Default)]
pub(super) struct Manager {
    pub p: Profile,
    pub order: Order,
    pub clock: Clock,
    pub selected: Option<Id>,
    pub catalog: Catalog,
    pub rejected: HashSet<Id>,
    pub preview: Option<Id>,
    pub revision: u64,
    rows: Vec<Id>,
    scan: Option<Scan>,
    store: Store,
    loaded: bool,
    progress: Option<Instant>,
}
impl Manager {
    pub fn init(&mut self, ui: &AppWindow) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let v = ui.global::<VisualManager>();
        match self.store.open() {
            Ok((p, backup)) => {
                self.p = p;
                if let Some(path) = backup {
                    v.set_error(path.display().to_string().into());
                }
            }
            Err(e) => v.set_error(e.into()),
        }
        self.refresh(ui, true);
        if !self.p.roots.is_empty() {
            self.scan(ui)
        }
    }
    pub fn save(&self, ui: &AppWindow) {
        if self
            .store
            .send
            .as_ref()
            .is_none_or(|s| s.send(self.p.clone()).is_err())
        {
            ui.global::<VisualManager>()
                .set_error("Cannot save visualizer profile".into())
        }
    }
    pub fn scan(&mut self, ui: &AppWindow) {
        let v = ui.global::<VisualManager>();
        self.scan = None;
        match Scan::start(self.p.roots.clone()) {
            Ok(s) => self.scan = Some(s),
            Err(e) => v.set_error(e.to_string().into()),
        }
        v.set_scanning(self.scan.is_some());
    }
    pub fn poll(&mut self, ui: &AppWindow) {
        let v = ui.global::<VisualManager>();
        if let Some(Ok(e)) = self.store.errors.as_ref().map(|r| r.try_recv()) {
            v.set_error(e.into())
        }
        let Some(scan) = &self.scan else { return };
        match scan.poll() {
            Err(mpsc::TryRecvError::Empty) => {
                if self
                    .progress
                    .is_none_or(|t| t.elapsed() > Duration::from_millis(100))
                {
                    self.progress = Some(Instant::now());
                    v.set_progress(scan.progress() as i32)
                }
                return;
            }
            Ok(Some(c)) => {
                self.catalog = c;
                self.rejected.clear();
                self.p.reconcile(&self.catalog);
                self.refresh(ui, false);
                self.save(ui);
            }
            _ => v.set_error("Scan interrupted".into()),
        }
        self.scan = None;
        v.set_scanning(false);
    }
    pub fn label(&self, id: &Id) -> String {
        let name = self
            .p
            .roots
            .iter()
            .find(|r| r.id == id.root)
            .map_or("?", |r| r.name.as_str());
        format!("{name} / {}", id.relative.display())
    }
    pub fn select(&mut self, ui: &AppWindow, index: i32) {
        let v = ui.global::<VisualManager>();
        self.selected = self.rows.get(index as usize).cloned();
        v.set_row(if self.selected.is_some() { index } else { -1 });
        let online = self
            .selected
            .as_ref()
            .is_some_and(|id| self.catalog.entry(id).is_some());
        v.set_online(online);
        v.set_name(
            self.selected
                .as_ref()
                .map(|i| self.label(i))
                .unwrap_or_default()
                .into(),
        );
        v.set_favorite(
            self.selected
                .as_ref()
                .is_some_and(|i| self.p.favorites.contains(i)),
        );
        v.set_overlap(
            self.selected
                .as_ref()
                .is_some_and(|i| self.order.pool().contains(i)),
        );
        if v.get_previewing() {
            self.preview = self.selected.clone().filter(|_| online);
            v.set_previewing(self.preview.is_some())
        }
    }
    pub fn filter(&mut self, ui: &AppWindow) {
        let v = ui.global::<VisualManager>();
        let query = v.get_query().to_lowercase();
        let filter = match v.get_filter_index() {
            1 => Source::Favorites,
            i if i >= 2 => self
                .p
                .roots
                .get((i - 2) as usize)
                .map_or(Source::All, |r| Source::Folder(r.id)),
            _ => Source::All,
        };
        self.rows = self.catalog.filtered(&self.p, filter);
        if filter == Source::Favorites {
            self.rows.extend(
                self.p
                    .favorites
                    .iter()
                    .filter(|id| self.catalog.entry(id).is_none())
                    .cloned(),
            )
        }
        self.rows.retain(|id| {
            query.is_empty()
                || self.catalog.entry(id).map_or_else(
                    || {
                        id.relative
                            .to_string_lossy()
                            .to_lowercase()
                            .contains(&query)
                    },
                    |e| e.search.contains(&query),
                )
        });
        v.set_rows(model(self.rows.iter().map(|i| {
            let star = if self.p.favorites.contains(i) {
                "★ "
            } else {
                ""
            };
            let offline = if self.catalog.entry(i).is_none() {
                v.get_offline()
            } else {
                Default::default()
            };
            format!("{star}{} {offline}", self.label(i))
        })));
        let pos = self
            .rows
            .iter()
            .position(|i| Some(i) == self.selected.as_ref())
            .unwrap_or_default();
        self.select(ui, pos as i32);
    }
    pub fn pool(&mut self, ui: &AppWindow, reset: bool) {
        self.revision = self.revision.wrapping_add(1);
        let mut pool = self.catalog.pool(&self.p);
        pool.retain(|id| !self.rejected.contains(id));
        if pool.is_empty() && self.clock.due().is_some() {
            self.stop(ui);
            ui.global::<VisualManager>()
                .set_error(ui.global::<VisualManager>().get_empty());
        }
        self.order.update(pool, self.p.shuffle, reset);
        self.upcoming(ui);
    }
    pub fn upcoming(&mut self, ui: &AppWindow) {
        let v = ui.global::<VisualManager>();
        v.set_live_star(
            self.order
                .current()
                .is_some_and(|i| self.p.favorites.contains(i)),
        );
        let next = self.order.candidates(Step::Next);
        v.set_next(
            next.first()
                .map(|i| self.label(i))
                .unwrap_or_default()
                .into(),
        )
    }
    pub fn refresh(&mut self, ui: &AppWindow, reset: bool) {
        let v = ui.global::<VisualManager>();
        let p = &self.p;
        let names: Vec<_> = p
            .roots
            .iter()
            .map(|r| {
                format!(
                    "{}{} · {}",
                    if self.catalog.online.contains(&r.id) {
                        String::new()
                    } else {
                        format!("{} · ", v.get_offline())
                    },
                    r.name,
                    r.path.display()
                )
            })
            .collect();
        v.set_sources(model(
            [v.get_all().to_string(), v.get_stars().to_string()]
                .into_iter()
                .chain(names.clone()),
        ));
        v.set_folders(model(names));
        v.set_source(match p.source {
            Source::All => 0,
            Source::Favorites => 1,
            Source::Folder(id) => {
                2 + p.roots.iter().position(|r| r.id == id).unwrap_or_default() as i32
            }
        });
        v.set_folder(if p.roots.is_empty() {
            -1
        } else {
            v.get_folder().clamp(0, p.roots.len() as i32 - 1)
        });
        self.folder(ui);
        v.set_progress(self.catalog.entries.len() as i32);
        v.set_errors(model(self.catalog.errors.clone()));
        v.set_seconds(match p.seconds {
            15 => 0,
            60 => 2,
            _ => 1,
        });
        v.set_fade(match p.fade_ms {
            500 => 0,
            2000 => 2,
            _ => 1,
        });
        v.set_beat(p.beat as i32);
        v.set_quantize(p.quantize);
        v.set_soft(p.soft && cfg!(windows));
        v.set_shuffle(p.shuffle);
        v.set_single(!cfg!(windows));
        self.pool(ui, reset);
        self.filter(ui);
    }
    fn folder(&self, ui: &AppWindow) {
        let v = ui.global::<VisualManager>();
        v.set_alias(
            self.p
                .roots
                .get(v.get_folder() as usize)
                .map(|r| r.name.as_str())
                .unwrap_or_default()
                .into(),
        )
    }
    pub fn picked(&mut self, ui: &AppWindow, old: Option<u64>, path: PathBuf) {
        let v = ui.global::<VisualManager>();
        let result = if let Some(id) = old {
            self.p.relocate(id, path).map(|_| id)
        } else {
            self.p.add(path)
        };
        match result {
            Err(e) => v.set_error(e.to_string().into()),
            Ok(id) => {
                self.stop(ui);
                self.p.source = Source::Folder(id);
                self.catalog.retain_roots(&self.p.roots);
                v.set_folder(
                    self.p
                        .roots
                        .iter()
                        .position(|r| r.id == id)
                        .unwrap_or_default() as i32,
                );
                self.preview = None;
                v.set_previewing(false);
                self.refresh(ui, true);
                self.save(ui);
                self.scan(ui);
            }
        }
    }
    pub fn stop(&mut self, ui: &AppWindow) {
        self.clock.stop();
        ui.global::<VisualManager>().set_running(false)
    }
    pub fn act(&mut self, ui: &AppWindow, a: &str) {
        let v = ui.global::<VisualManager>();
        let folder = v.get_folder() as usize;
        match a {
            "scan" => {
                if self.scan.take().is_some() {
                    v.set_scanning(false);
                    v.set_progress(self.catalog.entries.len() as i32)
                } else {
                    self.scan(ui)
                }
                return;
            }
            "search" => {
                self.filter(ui);
                return;
            }
            "folder" => {
                self.folder(ui);
                return;
            }
            "remove" => {
                if let Some(r) = self.p.roots.get(folder) {
                    let id = r.id;
                    self.stop(ui);
                    let moved = self.p.remove(id, &self.catalog);
                    self.order.remap(&moved);
                    self.catalog.retain_roots(&self.p.roots);
                    v.set_filter_index(0);
                    if let Some(new) = self.selected.as_ref().and_then(|i| moved.get(i)) {
                        self.selected = Some(new.clone())
                    }
                    self.scan(ui);
                }
            }
            "rename" => {
                if let Some(r) = self.p.roots.get_mut(folder) {
                    let name = v.get_alias().trim().to_owned();
                    if !name.is_empty() {
                        r.name = name
                    }
                }
            }
            "source" => {
                self.p.source = match v.get_source() {
                    0 => Source::All,
                    1 => Source::Favorites,
                    i => {
                        let Some(r) = self.p.roots.get((i - 2) as usize) else {
                            return;
                        };
                        Source::Folder(r.id)
                    }
                }
            }
            "favorite" | "star" => {
                let id = if a == "star" {
                    self.order.current()
                } else {
                    self.selected.as_ref()
                };
                if let Some(i) = id.filter(|i| i.path(&self.p.roots).is_some()) {
                    self.p.toggle(i.clone())
                } else {
                    v.set_error(v.get_disabled());
                    return;
                }
            }
            "shuffle" => self.p.shuffle = !self.p.shuffle,
            "soft" => self.p.soft = !self.p.soft,
            "quantize" => self.p.quantize = !self.p.quantize,
            "beat" => {
                self.p.beat = match v.get_beat() {
                    1 => BeatSource::A,
                    2 => BeatSource::B,
                    _ => BeatSource::Auto,
                }
            }
            "fade" => {
                self.p.fade_ms = match v.get_fade() {
                    0 => 500,
                    2 => 2000,
                    _ => 1000,
                }
            }
            "interval" => {
                self.p.seconds = match v.get_seconds() {
                    0 => 15,
                    2 => 60,
                    _ => 30,
                };
                self.clock
                    .restart_if_running(Instant::now(), self.p.seconds);
            }
            "auto" if v.get_active() => {
                if v.get_running() {
                    self.stop(ui)
                } else if self.order.pool().is_empty() {
                    v.set_error(v.get_empty())
                } else {
                    self.clock.start(Instant::now(), self.p.seconds);
                    v.set_running(true)
                }
                return;
            }
            "preview"
                if v.get_opened()
                    && ui.global::<crate::RemoteControls>().get_supported()
                    && !(v.get_single() && v.get_active()) =>
            {
                self.preview = if self.preview.is_some() {
                    None
                } else {
                    self.selected.clone().filter(|_| v.get_online())
                };
                v.set_previewing(self.preview.is_some());
                if !v.get_online() {
                    v.set_error(v.get_disabled())
                }
                return;
            }
            "close" => {
                v.set_opened(false);
                v.set_controller(false);
                v.set_editing(false);
                v.set_previewing(false);
                self.preview = None;
                v.set_preview(Default::default());
                v.set_live(Default::default());
                return;
            }
            _ => {
                v.set_error(v.get_disabled());
                return;
            }
        }
        self.refresh(ui, matches!(a, "source" | "shuffle"));
        self.save(ui)
    }
}
