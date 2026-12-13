use super::*;
impl AudioController {
    pub(super) fn remix_file(&self, op: i32) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        let d = ui.global::<RemixDialog>();
        let db = self
            .assistant_library
            .borrow()
            .as_ref()
            .filter(|p| p.is_absolute())
            .map(|p| crate::library_store::side_path(p, ".remix.sqlite3"))
            .ok_or("Remix profile is unavailable.")?;
        let mut state = self.remix.borrow_mut();
        if state.pending.is_some() {
            return Err("Wait for the remix file operation.".into());
        }
        let e = state
            .editor
            .as_ref()
            .ok_or("Load a track on the source deck.")?;
        let source = e.source.identity;
        let mut project = e.project.clone();
        project.mode = d.get_mode().clamp(0, 3) as u8;
        project.interval = d
            .get_interval()
            .clamp(0, if project.mode == 2 { 1 } else { 2 }) as u8;
        project.repeat = d.get_repeat();
        if op == 13 || (op == 15 && !d.get_name().trim().is_empty()) {
            project.name = remix::label(d.get_name().as_str())?;
        }
        if op == 13 || op == 15 {
            project.description = d.get_description().chars().take(256).collect();
            if project.created_at == 0 || (op == 13 && project.name != e.project.name) {
                project.created_at = chrono::Utc::now().timestamp();
            }
        }
        let preset = if op == 14 {
            Some(
                e.presets
                    .get(d.get_preset_index() as usize)
                    .ok_or("Choose a saved preset.")?
                    .0
                    .clone(),
            )
        } else {
            None
        };
        let picker =
            matches!(op, 15 | 16).then(|| ui.file_dialog().add_filter("Remix JSON", &["json"]));
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("remix-presets".into())
            .spawn(move || {
                let result = (|| {
                    let mut apply = None;
                    match op {
                        13 => {
                            storage::write(&db, &project, false)?;
                            apply = Some(project);
                        }
                        14 => {
                            apply = Some(
                                storage::load(
                                    &db,
                                    source,
                                    preset.as_deref().ok_or("Choose a saved preset.")?,
                                )?
                                .ok_or("Preset no longer exists.")?,
                            );
                        }
                        15 => {
                            if let Some(path) =
                                picker.and_then(|p| p.set_file_name("Remix.json").save_file())
                            {
                                storage::export(&path, &project)?;
                            }
                        }
                        16 => {
                            if let Some(path) = picker.and_then(|p| p.pick_file()) {
                                apply = Some(storage::import(&path, source)?);
                            }
                        }
                        17 => {
                            apply = storage::load(&db, source, "")?;
                        }
                        18 => storage::write(&db, &project, true)?,
                        _ => return Err("Unknown remix file operation.".into()),
                    }
                    Ok(Reply {
                        apply,
                        presets: storage::list(&db, source)?,
                    })
                })();
                let _ = tx.send(result);
            })
            .map_err(|e| e.to_string())?;
        state.pending = Some(rx);
        d.set_busy(true);
        Ok(())
    }
    pub(super) fn poll_remix_file(&self) {
        let mut state = self.remix.borrow_mut();
        let Some(rx) = &state.pending else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Remix file worker stopped.".into()),
        };
        state.pending = None;
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<RemixDialog>().set_busy(false);
        }
        match result {
            Ok(reply) => {
                if let Some(e) = &mut state.editor {
                    e.presets = reply.presets;
                    if let Some(p) = reply.apply {
                        if p.source != e.source.identity {
                            return;
                        }
                        self.engine.borrow().remix_stop();
                        e.position = None;
                        e.selected.clear();
                        if let Some(ui) = self.ui.upgrade() {
                            let d = ui.global::<RemixDialog>();
                            d.set_mode(i32::from(p.mode));
                            d.set_interval(i32::from(p.interval));
                            d.set_repeat(p.repeat);
                            d.set_pattern_index(0);
                            d.set_preset_index(
                                e.presets
                                    .iter()
                                    .position(|(name, _)| name == &p.name)
                                    .unwrap_or_default() as i32,
                            );
                            d.set_name(p.name.as_str().into());
                            d.set_description(p.description.as_str().into());
                        }
                        e.project = p;
                        state.generation = state.generation.wrapping_add(1);
                    }
                }
                drop(state);
                self.remix_status("");
                self.refresh_remix();
            }
            Err(err) => {
                drop(state);
                self.remix_status(&err);
            }
        }
    }
}
