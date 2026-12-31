use super::{set_planning::Lane, *};
use crate::{
    cancellation::Cancellation,
    library_store::portable::Sets,
    portable_set::{self, Preview, Source},
};
use std::collections::HashSet;

#[cfg(test)]
mod acceptance;

#[derive(Clone, Copy)]
pub(super) struct EntryRange {
    pub(super) start: Duration,
    pub(super) end: Option<Duration>,
}
impl EntryRange {
    pub(super) fn apply(self, engine: &DualDeckEngine, id: DeckId) -> Result<(), String> {
        if let Some(end) = self.end {
            engine.restore_loop(id, self.start, end)?;
        } else {
            engine.set_loop_in(id, self.start)?;
        }
        engine.seek_position(id, self.start)
    }
}

enum ResultView {
    Message(String),
    Preview(Preview),
    Names(Vec<String>),
    Crate(Vec<Source>),
    Grid(PathBuf, Box<crate::beatgrid::BeatGrid>),
    Load(
        PathBuf,
        Vec<portable_set::Mark>,
        EntryRange,
        Option<DeckId>,
        bool,
    ),
}
#[derive(Default)]
pub(super) struct State {
    window: Option<AppWindow>,
    sources: Vec<Source>,
    preview: Option<Preview>,
    task: Lane<ResultView>,
    generation: u64,
    busy: bool,
}
fn items(list: impl Iterator<Item = String>) -> ModelRc<slint::SharedString> {
    ModelRc::new(VecModel::from(list.map(Into::into).collect::<Vec<_>>()))
}
fn seconds(ns: u64) -> String {
    format!("{:.6}", ns as f64 / 1e9)
}
impl State {
    fn inspect_manifest(
        &mut self,
        store: Sets,
        pick: impl FnOnce() -> Option<PathBuf> + Send + 'static,
    ) {
        self.submit(move |cancel| {
            let path = pick().ok_or("Open cancelled.")?;
            if path.file_name().and_then(|name| name.to_str()) != Some("set.json") {
                return Err("Choose the package’s set.json manifest.".into());
            }
            Ok(ResultView::Preview(portable_set::inspect(
                path.parent().ok_or("Invalid package folder.")?,
                |after| store.files(after),
                cancel,
            )?))
        });
    }

    fn refresh(&self) {
        let Some(v) = &self.window else {
            return;
        };
        v.package_dialog().set_busy(self.busy);
        v.package_dialog().set_imported(self.preview.is_some());
        if let Some(p) = &self.preview {
            v.package_dialog()
                .set_rows(items(p.set.manifest.entries.iter().zip(&p.issues).map(
                    |(e, status)| {
                        format!(
                            "{}   {} · {} cues · {}–{} s · {status}",
                            e.entry,
                            e.title,
                            e.cues.len(),
                            seconds(e.in_ns),
                            e.out_ns.map(seconds).unwrap_or_else(|| "end".into())
                        )
                    },
                )));
        } else {
            v.package_dialog()
                .set_rows(items(self.sources.iter().enumerate().map(|(i, s)| {
                    format!(
                        "{}   {} · {} cues · {}–{} s{}",
                        i + 1,
                        s.title,
                        s.cues.len(),
                        seconds(s.in_ns),
                        s.out_ns.map(seconds).unwrap_or_else(|| "end".into()),
                        if s.attach {
                            " · full original included"
                        } else {
                            ""
                        }
                    )
                })));
        }
    }
    fn submit(
        &mut self,
        work: impl FnOnce(&Cancellation) -> Result<ResultView, String> + Send + 'static,
    ) {
        self.busy = true;
        self.task.submit(Box::new(work));
        if let Some(v) = &self.window {
            v.package_dialog().set_busy(true);
            v.package_dialog().set_status("Working…".into());
        }
    }
}
impl AudioController {
    pub(super) fn close_package(&self) {
        let mut state = self.package.replace(State::default());
        state.task.cancel();
        if let Some(window) = state.window.take() {
            window.close_dialog(crate::DialogPage::Package);
        }
    }
    pub(super) fn open_package(self: &Rc<Self>) -> Result<(), String> {
        if let Some(v) = &self.package.borrow().window {
            v.open_dialog(crate::DialogPage::Package);
            return Ok(());
        }
        let v = self.ui.upgrade().ok_or("Main window closed.")?;
        // Slint globals outlive a closed draft. Never carry consent between sets.
        v.package_dialog().set_playable(false);
        v.package_dialog().set_prepared(false);
        v.package_dialog().set_selected(-1);
        v.package_dialog().set_imported(false);
        v.package_dialog().set_rows(ModelRc::default());

        let weak = Rc::downgrade(self);
        v.package_dialog().on_action(move |n| {
            if let Some(c) = weak.upgrade() {
                if let Err(e) = c.package_action(n) {
                    if let Some(v) = &c.package.borrow().window {
                        v.package_dialog().set_status(e.into());
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        v.package_dialog().on_select_entry(move |i| {
            if let Some(c) = weak.upgrade() {
                let p = c.package.borrow();
                if let (Some(v), Some(s)) = (&p.window, p.sources.get(i as usize)) {
                    v.package_dialog().set_entry_start(seconds(s.in_ns).into());
                    v.package_dialog()
                        .set_entry_end(s.out_ns.map(seconds).unwrap_or_default().into());
                }
            }
        });
        let weak = Rc::downgrade(self);
        v.package_dialog().on_recalled(move |name| {
            if let Some(c) = weak.upgrade() {
                let store = c.package_store();
                let mut p = c.package.borrow_mut();
                if p.busy {
                    return;
                }
                p.submit(move |_| {
                    let set = store?.read(name.to_string())?;
                    let issues = set
                        .paths
                        .iter()
                        .map(|p| {
                            if p.is_some() {
                                "saved file".into()
                            } else {
                                "missing; position retained".into()
                            }
                        })
                        .collect();
                    Ok(ResultView::Preview(Preview {
                        set,
                        issues,
                        damaged: false,
                        attachments: None,
                        matched: Default::default(),
                    }))
                });
            }
        });
        let weak = Rc::downgrade(self);
        v.package_dialog().on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.close_package();
            }
        });
        v.open_dialog(crate::DialogPage::Package);
        let mut state = self.package.borrow_mut();
        state.window = Some(v);
        state.generation = self.library_generation.get();
        drop(state);
        self.package_action(15)
    }
    fn package_store(&self) -> Result<Sets, String> {
        if !self.storage_ready.get() {
            return Err("Library is still opening.".into());
        }
        self.persistence
            .borrow()
            .as_ref()
            .map(|s| s.portable_sets())
            .ok_or_else(|| "Catalog storage unavailable.".into())
    }
    fn package_action(&self, n: i32) -> Result<(), String> {
        let mut state = self.package.borrow_mut();
        let v = state
            .window
            .as_ref()
            .ok_or("Window closed.")?
            .clone_strong();
        if n == 13 {
            state.task.cancel();
            state.busy = false;
            v.package_dialog().set_busy(false);
            v.package_dialog()
                .set_status("Cancellation requested.".into());
            return Ok(());
        }
        if state.busy {
            return Ok(());
        }
        let index = usize::try_from(v.package_dialog().get_selected()).ok();
        let name = v.package_dialog().get_set_name().to_string();
        match n {
            0 => {
                state.sources.clear();
                state.preview = None;
                v.package_dialog().set_playable(false);
                v.package_dialog().set_prepared(false);
                v.package_dialog().set_selected(-1);
                v.package_dialog().set_status(
                    "Choose tracks in the library. Repeated entries retain their positions.".into(),
                );
            }
            1 | 2 => {
                let lib = self.library.borrow();
                let ids = if n == 1 {
                    vec![lib.selected_id()]
                } else {
                    lib.prep_queue().to_vec()
                };
                if state.sources.len() + ids.len() > 2048 {
                    return Err("Set limit is 2048 entries.".into());
                }
                let sources = ids
                    .iter()
                    .map(|id| {
                        lib.track_by_id(*id)
                            .map(Source::from_track)
                            .ok_or("Choose an existing track.")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                state.sources.extend(sources);
                v.package_dialog().set_status("Set draft updated.".into());
            }
            17 => {
                let lib = self.library.borrow();
                let id = lib.active_crate();
                let selected = lib
                    .crates()
                    .entries
                    .iter()
                    .find(|c| c.id == id && c.smart_query.is_none())
                    .ok_or("Choose an ordinary crate.")?;
                if state.sources.len() + selected.tracks.len() > 2048 {
                    return Err("Set limit is 2048 entries.".into());
                }
                let sources: std::collections::HashMap<_, _> = selected
                    .tracks
                    .iter()
                    .filter_map(|id| lib.track_by_id(*id).map(|t| (*id, Source::from_track(t))))
                    .collect();
                let order = self
                    .persistence
                    .borrow()
                    .as_ref()
                    .ok_or("Storage unavailable.")?
                    .crate_orders();
                state.submit(move |_| {
                    let ids = order.crate_order(id)?;
                    if ids.len() != sources.len() {
                        return Err("Crate changed. Choose it again.".into());
                    }
                    Ok(ResultView::Crate(
                        ids.iter()
                            .map(|id| sources.get(id).cloned().ok_or("Crate changed."))
                            .collect::<Result<Vec<_>, _>>()?,
                    ))
                });
            }
            3..=5 => {
                let i = index
                    .filter(|i| *i < state.sources.len())
                    .ok_or("Select a set entry.")?;
                match n {
                    3 => {
                        state.sources.remove(i);
                        v.package_dialog().set_selected(-1);
                    }
                    4 => {
                        let s = &mut state.sources[i];
                        s.attach = !s.attach;
                    }
                    _ => {
                        let read = |s: &str| -> Result<u64, String> {
                            let v = s.trim().parse::<f64>().map_err(|_| "Enter seconds.")?;
                            if !(0.0..=604800.).contains(&v) {
                                return Err("Position outside the supported range.".into());
                            }
                            Ok((v * 1e9).round() as u64)
                        };
                        let start = read(&v.package_dialog().get_entry_start())?;
                        let end = if v.package_dialog().get_entry_end().trim().is_empty() {
                            None
                        } else {
                            Some(read(&v.package_dialog().get_entry_end())?)
                        };
                        if end.is_some_and(|end| end <= start) {
                            return Err("End must follow start.".into());
                        }
                        state.sources[i].in_ns = start;
                        state.sources[i].out_ns = end;
                    }
                }
            }
            6 | 7 => {
                let sources = state.sources.clone();
                let all = v.package_dialog().get_playable();
                let prepared = v.package_dialog().get_prepared();
                if sources.is_empty() {
                    return Err("Add at least one track.".into());
                }
                let dialog = v.file_dialog();
                state.submit(move |cancel| {
                    let cache = prepared
                        .then(drdjpro_ui_spike::prepared_stems::cache_directory)
                        .transpose()
                        .map_err(|e| e.to_string())?;
                    if n == 6 {
                        let (mut total, mut seen) = (0u64, HashSet::new());
                        for s in &sources {
                            cancel.check()?;
                            let md = std::fs::metadata(&s.path)
                                .map_err(|e| format!("{}: {e}", s.title))?;
                            if (all || s.attach) && seen.insert(&s.path) {
                                total = total.saturating_add(md.len());
                            }
                        }
                        if let Some(cache) = cache.as_deref() {
                            total = total
                                .checked_add(portable_set::measure_stems(&sources, cache, cancel)?)
                                .ok_or("Package size overflow")?;
                        }
                        return Ok(ResultView::Message(format!(
                            "{} entries · up to {:.1} MiB audio before content deduplication",
                            sources.len(),
                            total as f64 / 1048576.
                        )));
                    }
                    let target = dialog
                        .set_title(crate::message_text::native("Name a new package folder"))
                        .set_file_name("DJ Set.drdjpackage")
                        .save_file()
                        .ok_or("Export cancelled.")?;
                    if let Some(cache) = cache.as_deref() {
                        portable_set::export_prepared(
                            &sources, &name, &target, all, cache, cancel,
                        )?;
                    } else {
                        portable_set::export(&sources, &name, &target, all, cancel)?;
                    }
                    Ok(ResultView::Message(format!(
                        "Set exported to {}",
                        target.display()
                    )))
                });
            }
            8 => {
                let store = self.package_store()?;
                let dialog = v.file_dialog();
                state.inspect_manifest(store, move || {
                    dialog
                        .set_title(crate::message_text::native("Open set manifest"))
                        .add_filter(crate::message_text::native("Set manifest"), &["json"])
                        .pick_file()
                });
            }
            9..=12 | 14 | 18 => {
                let p = state.preview.as_ref().ok_or("Open a set first.")?.clone();
                let store = self.package_store()?;
                let dialog = v.file_dialog();
                state.submit(move |c| {
                    let mut p = p;
                    if n == 10 {
                        if p.damaged {
                            return Err("Repair the damaged package before import.".into());
                        }
                        p.set.manifest.name.clone_from(&name);
                        store.save_preview(name, &p, c)?;
                        return Ok(ResultView::Message("Set saved to this library.".into()));
                    }
                    let i = index
                        .filter(|i| *i < p.set.manifest.entries.len())
                        .ok_or("Choose an entry.")?;
                    if n == 9 {
                        let path = dialog
                            .set_title(crate::message_text::native(
                                "Choose matching local recording",
                            ))
                            .pick_file()
                            .ok_or("File choice cancelled.")?;
                        portable_set::resolve(&mut p.set, i, &path, c)?;
                        p.issues[i] = "manually matched by SHA-256".into();
                        p.damaged = p.issues.iter().any(|s| s.starts_with("damaged media"));
                        return Ok(ResultView::Preview(p));
                    }
                    let path = p.set.paths[i]
                        .clone()
                        .ok_or("This recording still needs a local file.")?;
                    portable_set::resolve(&mut p.set, i, &path, c)?;
                    let entry = &p.set.manifest.entries[i];
                    if n == 18 {
                        let grid = entry
                            .grid
                            .clone()
                            .ok_or("This set entry has no beatgrid.")?;
                        return Ok(ResultView::Grid(
                            path,
                            Box::new(crate::beatgrid::BeatGrid::try_from(grid)?),
                        ));
                    }
                    Ok(ResultView::Load(
                        path,
                        entry.cues.clone(),
                        EntryRange {
                            start: Duration::from_nanos(entry.in_ns),
                            end: entry.out_ns.map(Duration::from_nanos),
                        },
                        match n {
                            11 => Some(DeckId::A),
                            12 => Some(DeckId::B),
                            _ => None,
                        },
                        n == 14,
                    ))
                });
            }
            15 => {
                let store = self.package_store()?;
                state.submit(move |_| Ok(ResultView::Names(store.names()?)));
            }
            _ => return Err("Unknown package action.".into()),
        }
        state.refresh();
        Ok(())
    }
    pub(super) fn poll_package(&self) {
        let mut p = self.package.borrow_mut();
        let Some(v) = p.window.as_ref().map(|v| v.clone_strong()) else {
            return;
        };
        if p.generation != self.library_generation.get() {
            p.task.cancel();
            p.busy = false;
            p.sources.clear();
            p.preview = None;
            p.generation = self.library_generation.get();
            v.package_dialog().set_saved(ModelRc::default());
            v.package_dialog().set_playable(false);
            v.package_dialog().set_prepared(false);
            v.package_dialog().set_selected(-1);
            v.package_dialog()
                .set_status("Library changed. Reopen the package.".into());
            p.refresh();
        }
        let Some(result) = p.task.poll() else {
            return;
        };
        p.busy = false;
        match result {
            Err(e) => v.package_dialog().set_status(e.into()),
            Ok(ResultView::Message(s)) => v.package_dialog().set_status(s.into()),
            Ok(ResultView::Crate(entries)) => {
                p.sources.extend(entries);
                v.package_dialog()
                    .set_status("Crate added in set order.".into());
            }
            Ok(ResultView::Names(names)) => v.package_dialog().set_saved(items(names.into_iter())),
            Ok(ResultView::Preview(preview)) => {
                v.package_dialog()
                    .set_set_name(preview.set.manifest.name.clone().into());
                v.package_dialog().set_selected(-1);
                p.preview = Some(preview);
                v.package_dialog()
                    .set_status("Review each mapping before saving to the catalog.".into());
            }
            Ok(ResultView::Grid(path, grid)) => {
                let grid = *grid;
                let result = (|| {
                    let mut lib = self.library.borrow_mut();
                    let track = lib
                        .track_id_for_path(&path)
                        .and_then(|id| lib.track_by_id(id))
                        .ok_or("Import the matching track into the library first.")?;
                    if track.grid == Some(grid) {
                        return Ok("Beatgrid is already present.");
                    }
                    if track.grid.is_some() {
                        return Err(
                            "Existing beatgrid kept. Review the difference in Prepare.".to_owned()
                        );
                    }
                    if let Some(ms) = track
                        .metadata
                        .duration_ms
                        .filter(|_| track.metadata.duration_exact)
                    {
                        grid.validate_duration(Duration::from_millis(ms))?;
                    }
                    lib.set_grid(&path, Some(grid))?;
                    Ok("Beatgrid imported.")
                })();
                if matches!(result, Ok("Beatgrid imported.")) {
                    self.library_changed();
                    self.publish_library();
                }
                v.package_dialog()
                    .set_status(result.map(str::to_owned).unwrap_or_else(|e| e).into());
            }
            Ok(ResultView::Load(path, cues, range, deck, replace)) => {
                p.refresh();
                drop(p);
                if let Some(deck) = deck {
                    if self.pending.borrow().is_some()
                        || self.pending_import.borrow().is_some()
                        || self.engine.borrow().snapshot(deck).playing
                    {
                        v.package_dialog().set_status(
                            "Wait for the current load and pause the destination deck.".into(),
                        );
                        return;
                    }
                }
                let mut lib = self.library.borrow_mut();
                let added = lib.insert([path.clone()]);
                let existing = lib.hot_cues(&path);
                let mut changed = false;
                let mut conflicts = false;
                for cue in cues {
                    let Ok(value) = crate::hot_cues::HotCue::new(
                        Duration::from_nanos(cue.ns),
                        cue.label,
                        cue.rgb,
                    ) else {
                        continue;
                    };
                    let slot = cue.slot as usize;
                    if existing.slots()[slot].as_ref() == Some(&value) {
                        continue;
                    }
                    if !replace && existing.slots()[slot].is_some() {
                        conflicts = true;
                        continue;
                    }
                    if let Err(e) = lib.set_hot_cue(&path, slot, Some(value)) {
                        v.package_dialog().set_status(e.into());
                        return;
                    }
                    changed = true;
                }
                drop(lib);
                if changed || added != 0 {
                    self.library_changed();
                    self.publish_library();
                }
                if let Some(deck) = deck {
                    self.start_load_work(
                        deck,
                        Arc::new(move || Some(path.clone())),
                        false,
                        0.0,
                        Some(range),
                    );
                }
                v.package_dialog().set_status(if conflicts{"Existing cue slots kept. Use Apply cue slots to explicitly replace conflicts."}else{"Entry prepared."}.into());
                return;
            }
        }
        p.refresh();
    }
}
