use super::queue::{Batch, CHECK, PIN, RELEASE};
use super::*;
use drdjpro_ui_spike::prepared_stems::{pin_playlist, CacheStatus};

pub(super) const CACHE_MISS: &str =
    "No usable cached stems. Choose Prepare stems to extract this track.";

pub(super) struct Work {
    pub op: i32,
    pub sources: Vec<Source>,
    pub pin: Option<i64>,
    pub library_path: Option<PathBuf>,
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

    /// Reuse only a locally built index of this exact recording and profile.
    /// A miss falls back to full inspection. Never create a catalog binding
    /// on the strength of the index, or wait for the UI or audio thread.
    fn indexed_preload(&self, signal: &Arc<AtomicBool>) -> Option<Reply> {
        use drdjpro_ui_spike::prepared_stems::{
            cache_directory, IndexedDeck, PackageKey, StemIdentity, StemProfile,
        };
        if self.op != 9 || self.loaded.is_some() || self.sources.len() != 1 {
            return None;
        }
        let source = &self.sources[0];
        let media = self.stamp?.media_sha256;
        let cancel = || signal.load(Ordering::Acquire);
        self.check_source(&source.path).ok()?;
        let identity = StemIdentity {
            media_sha256: media,
            key: PackageKey::Versioned(StemProfile::LOSSLESS.package_key(&media)),
        };
        let index = match &source.binding {
            Some((id, catalog)) => catalog.upgrade()?.seek_index(*id, &source.path, identity)?,
            None => {
                crate::library_store::stem_pages::read(self.library_path.as_deref()?, &media, None)?
            }
        };
        let deck = IndexedDeck::open(&cache_directory().ok()?, media, &index, &cancel).ok()?;
        if deck
            .frames
            .abs_diff((source.seconds * f64::from(RATE)).round() as u64)
            > 44
        {
            return None;
        }
        let audio = Audio::indexed(deck, &cancel).ok()?;
        identity.verify_path(&source.path, &cancel).ok()?;
        self.check_source(&source.path).ok()?;
        if cancel()
            || audio.failed()
            || source
                .binding
                .as_ref()
                .is_some_and(|(_, catalog)| catalog.strong_count() == 0)
        {
            return None;
        }
        Some(Reply {
            audio: Some(Arc::new(audio)),
            bound: source.binding.is_some(),
            message: "Prepared stems loaded from verified pages.".into(),
            ..Reply::default()
        })
    }

    fn prepare(
        &self,
        signal: &Arc<AtomicBool>,
        percent: &AtomicU8,
        batch: Option<&Batch>,
    ) -> Result<Reply, String> {
        let cancel = &|| signal.load(Ordering::Acquire);
        let total = self.sources.len();
        let mut reply = Reply::default();
        let mut completed = 0;
        let mut measured_seconds = 0.;
        let mut source_seconds = 0.;
        let mut first_error = None;
        // An opt-in LRU must not evict an earlier result of this same batch.
        let mut leases = std::collections::HashMap::new();
        let mut order: std::collections::VecDeque<_> = (0..total).collect();
        for index in 0..total {
            let item = match batch {
                Some(q) => q.advance(&mut order, signal)?,
                None => index,
            };
            let source = &self.sources[item];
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
            if self.op == CHECK {
                let previous = binding.as_ref().and_then(|(id, db)| {
                    db.upgrade()?
                        .find_cancellable(path, signal)
                        .ok()
                        .flatten()
                        .filter(|t| t.id == *id)?
                        .last_verified
                });
                let status = PreparedStems::inspect_path(path, previous, cancel)
                    .unwrap_or(CacheStatus::Invalid);
                if cancel() {
                    return Err("Cancelled".into());
                }
                completed += usize::from(status == CacheStatus::Ready);
                percent.store(((index + 1) * 99 / total) as u8, Ordering::Relaxed);
                if let Some(q) = batch {
                    q.finish(item, status);
                }
                continue;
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
                    if let Some(q)=batch {q.progress(item,(fraction*94.) as u8);}
                    percent.store(
                        ((index as f64 + fraction * 0.94) * 99. / total as f64) as u8,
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
            if cancel() {
                return Err("Cancelled".into());
            }
            let ready = file.is_ok();
            match file {
                Ok(file) => {
                    if !live {
                        leases
                            .entry(file.identity().media_sha256)
                            .or_insert_with(|| file.deck_lease());
                    }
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
                    reply.cache_miss = true;
                    reply.message = CACHE_MISS.into();
                    break;
                }
                Err(e) if live => return Err(e.to_string()),
                Err(e) => {
                    first_error.get_or_insert_with(|| format!("{}: {e}", path.display()));
                }
            }
            percent.store(((index + 1) * 99 / total) as u8, Ordering::Relaxed);
            // Publish the aggregate before the row's release-store. The UI
            // reads the row with Acquire before sampling the percentage.
            if let Some(q) = batch {
                q.finish(
                    item,
                    if ready {
                        CacheStatus::Ready
                    } else {
                        CacheStatus::Invalid
                    },
                );
            }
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
        batch: Option<&Batch>,
    ) -> Result<Reply, String> {
        let cancelled = || cancel.load(Ordering::Acquire);
        if cancelled() {
            return Err("Cancelled".into());
        }
        let mut reply = Reply::default();
        if let Some(hit) = self.indexed_preload(cancel) {
            percent.store(99, Ordering::Relaxed);
            return Ok(hit);
        }
        // Most libraries have no prepared stems. Avoid even opening a source
        // for its content hash when no cache entry could possibly match.
        if self.op == 9 && matches!(cache_usage(), Ok((0, _))) {
            reply.usage = Some((0, 0));
            reply.capacity = queue::capacity(0).ok();
            reply.pins = self
                .library_path
                .as_deref()
                .and_then(|db| drdjpro_ui_spike::prepared_stems::pinned_playlists(db).ok());
            reply.cache_miss = true;
            reply.message = CACHE_MISS.into();
            return Ok(reply);
        }
        match self.op {
            0 | 1 | 9 | CHECK => reply = self.prepare(cancel, percent, batch)?,
            PIN | RELEASE | queue::RELEASE_SAVED => {
                let db = self.library_path.as_deref().ok_or("Missing library")?;
                let id = self.pin.ok_or("Missing playlist identity")?;
                let paths: Vec<_> = self.sources.into_iter().map(|s| s.path).collect();
                if self.op == PIN && paths.is_empty() {
                    return Err("Empty playlist".into());
                }
                pin_playlist(db, id, &paths, &cancelled).map_err(|e| e.to_string())?;
                reply.message = if self.op == PIN {
                    "Playlist snapshot protected."
                } else {
                    "Playlist protection released."
                }
                .into();
            }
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
        if let Some(db) = self.library_path.as_deref() {
            match drdjpro_ui_spike::prepared_stems::pinned_playlists(db) {
                Ok(keys) => reply.pins = Some(keys),
                Err(e) => reply.message.push_str(&format!(" · Playlist pins: {e}")),
            }
        }
        match cache_usage() {
            Ok(usage) => {
                match queue::capacity(usage.1) {
                    Ok(c) => reply.capacity = Some(c),
                    Err(e) => reply.message.push_str(&format!(" · Cache: {e}")),
                }
                reply.usage = Some(usage);
            }
            Err(e) => reply.message.push_str(&format!(" · Cache: {e}")),
        }
        Ok(reply)
    }
}
