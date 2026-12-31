use super::*;

pub(super) struct Work {
    pub op: i32,
    pub sources: Vec<Source>,
    pub loaded: Option<drdjpro_ui_spike::prepared_stems::StemSnapshot>,
    pub stamp: Option<crate::stem_control::DeckSource>,
    pub preset: Option<(PathBuf, String, [Strip; 4])>,
    pub picker: Option<rfd::FileDialog>,
}
impl Work {
    fn check_source(&self, path: &Path) -> Result<(), String> {
        if self.stamp.is_none()
            || self.stamp.map(|s| s.stamp) != crate::stem_control::disk_stamp(path)
        {
            return Err(
                "Source changed on disk. Reload the deck before using prepared stems.".into(),
            );
        }
        Ok(())
    }

    fn prepare(&self, signal: &Arc<AtomicBool>, percent: &AtomicU8) -> Result<Reply, String> {
        let cancel = &|| signal.load(Ordering::Acquire);
        let total = self.sources.len();
        let mut reply = Reply::default();
        let mut completed = 0;
        let mut measured_seconds = 0.;
        let mut source_seconds = 0.;
        let mut first_error = None;
        for (index, source) in self.sources.iter().enumerate() {
            let Source {
                path,
                seconds,
                binding,
            } = source;
            if cancel() {
                return Err("Cancelled".into());
            }
            if binding
                .as_ref()
                .is_some_and(|(_, db)| db.strong_count() == 0)
            {
                return Err("Stem catalog closed".into());
            }
            let live = self.op != 1;
            if live {
                self.check_source(path)?;
            }
            let started = std::time::Instant::now();
            let mut extracting = false;
            let file = if self.op == 9 {
                PreparedStems::cached_path(path, cancel)
            } else {
                #[cfg(all(test, feature = "ml-import"))]
                crate::controller::tests::STEM_JOBS.fetch_add(1, Ordering::Relaxed);
                PreparedStems::prepare(path, cancel, |frames| {
                    extracting = true;
                    let fraction = if *seconds > 0. {
                        (frames as f64 / (*seconds * f64::from(RATE))).min(1.)
                    } else {
                        0.
                    };
                    percent.store(
                        ((index as f64 + fraction * 0.94) * 100. / total as f64) as u8,
                        Ordering::Relaxed,
                    );
                })
            }
            .and_then(|file| {
                if live {
                    self.check_source(path)?;
                    // The renderer owns a OnceLock. Never bind a different
                    // package while that renderer still holds the old PCM.
                    if self.stamp.map(|s| s.media_sha256) != Some(file.identity().media_sha256)
                        || self.loaded.is_some_and(|loaded| loaded != file.snapshot()) {
                        return Err("Stem source or package changed. Reload the deck before using prepared stems.".into());
                    }
                    let frames = (*seconds * f64::from(RATE)).round() as u64;
                    if file.frame_count().abs_diff(frames) > 44 {
                        return Err(
                            "Stem duration differs from the loaded deck by more than 1 ms.".into(),
                        );
                    }
                }
                if let Some((id, catalog)) = binding {
                    catalog
                        .upgrade()
                        .ok_or("Stem catalog closed")?
                        .bind(*id, path, &file, signal)?;
                    reply.bound = live;
                }
                Ok(file)
            });
            match file {
                Ok(file) => {
                    if extracting {
                        measured_seconds += started.elapsed().as_secs_f64();
                        source_seconds += file.frame_count() as f64 / f64::from(RATE);
                    }
                    if live && self.loaded.is_none() {
                        reply.audio = Some(Arc::new(Audio::load(file, cancel)?));
                    }
                    if live {
                        self.check_source(path)?;
                    }
                    completed += 1;
                }
                Err(_) if self.op == 9 => {
                    reply.message =
                        "No usable cached stems. Choose Prepare stems to extract this track."
                            .into();
                    break;
                }
                Err(e) if live => return Err(e.to_string()),
                Err(e) => {
                    first_error.get_or_insert_with(|| format!("{}: {e}", path.display()));
                }
            }
            percent.store(((index + 1) * 99 / total) as u8, Ordering::Relaxed);
        }
        if cancel() {
            return Err("Cancelled".into());
        }
        if source_seconds > 0. {
            reply.ratio = Some(measured_seconds / source_seconds);
        }
        if reply.message.is_empty() {
            reply.message = format!("{completed}/{total} prepared");
        }
        if let Some(reason) = first_error {
            reply.message.push_str(&format!(" · {reason}"));
        }
        Ok(reply)
    }
    pub(super) fn run(
        mut self,
        cancel: &Arc<AtomicBool>,
        percent: &AtomicU8,
    ) -> Result<Reply, String> {
        let cancelled = || cancel.load(Ordering::Acquire);
        if cancelled() {
            return Err("Cancelled".into());
        }
        let mut reply = Reply::default();
        // Most libraries have no prepared stems. Avoid even opening a source
        // for its content hash when no cache entry could possibly match.
        if self.op == 9 && matches!(cache_usage(), Ok((0, _))) {
            reply.usage = Some((0, 0));
            reply.message =
                "No usable cached stems. Choose Prepare stems to extract this track.".into();
            return Ok(reply);
        }
        match self.op {
            0 | 1 | 9 => reply = self.prepare(cancel, percent)?,
            2 => {
                let parent = self
                    .picker
                    .take()
                    .and_then(|p| p.pick_folder())
                    .ok_or("Cancelled")?;
                let path = &self.sources.first().ok_or("No source selected")?.path;
                self.check_source(path)?;
                let dest = files::export(
                    path,
                    &parent,
                    self.stamp.ok_or("Missing source fingerprint")?.media_sha256,
                    &cancelled,
                    percent,
                )?;
                reply.message = dest.display().to_string();
            }
            3 => {
                clear_cache().map_err(|e| e.to_string())?;
                reply.message =
                    "Cleared unprotected stem sets. Active and pinned sets remain.".into();
            }
            4 | 5 => {
                let (db, name, strips) = self.preset.take().ok_or("No preset selected")?;
                reply.strips = files::preset(&db, &name, (self.op == 4).then_some(strips))?;
                reply.message = name;
            }
            6 => {}
            _ => return Err("Unknown stem operation".into()),
        }
        match cache_usage() {
            Ok(usage) => reply.usage = Some(usage),
            Err(e) => reply.message.push_str(&format!(" · Cache: {e}")),
        }
        Ok(reply)
    }
}
