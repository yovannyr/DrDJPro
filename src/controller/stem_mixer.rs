use super::*;
use crate::{
    stem_control::{Audio, Control, Mix, Strip, NAMES, RATE},
    DialogPage, StemDialog, StemRow,
};
use drdjpro_ui_spike::prepared_stems::{cache_usage, clear_cache, PreparedStems, StemCatalog};
use std::sync::{atomic::AtomicBool, Weak};
mod files;
mod preload;
mod worker;

struct Source {
    path: PathBuf,
    seconds: f64,
    binding: Option<(i32, Weak<dyn StemCatalog>)>,
}

impl Source {
    // Capture the ID at dispatch, using only the in-memory library index.
    // A queued job cannot keep a closed catalog alive or adopt its successor.
    fn new(library: &crate::library::Library, path: PathBuf, seconds: f64) -> Self {
        let binding = library.stem_catalog.as_ref().and_then(|catalog| {
            let id = library.track_id_for_path(&path)?;
            (library.track_by_id(id)?.path == path).then(|| (id, Arc::downgrade(catalog)))
        });
        Self {
            path,
            seconds,
            binding,
        }
    }
}
#[derive(Default)]
struct Reply {
    message: String,
    audio: Option<Arc<Audio>>,
    bound: bool,
    strips: Option<[Strip; 4]>,
    usage: Option<(usize, u64)>,
    ratio: Option<f64>,
}
struct Job {
    rx: Receiver<Result<Reply, String>>,
    cancel: Arc<AtomicBool>,
    percent: Arc<AtomicU8>,
    owner: Weak<Control>,
    generation: u64,
    op: i32,
    started: std::time::Instant,
    estimate: Option<f64>,
}
impl Job {
    fn spawn(
        work: worker::Work,
        generation: u64,
        owner: Weak<Control>,
        estimate: Option<f64>,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(AtomicU8::new(0));
        let job = Self {
            rx,
            cancel: cancel.clone(),
            percent: percent.clone(),
            owner,
            generation,
            op: work.op,
            started: std::time::Instant::now(),
            estimate,
        };
        std::thread::Builder::new()
            .name("stem-control-files".into())
            .spawn(move || {
                let _ = tx.send(work.run(&cancel, &percent));
            })
            .map_err(|e| e.to_string())?;
        Ok(job)
    }

    fn remaining(&self, percent: i32) -> i32 {
        if !matches!(self.op, 0 | 1) {
            return -1;
        }
        let elapsed = self.started.elapsed().as_secs_f64();
        let seconds = if percent > 0 && elapsed >= 1.0 {
            elapsed * f64::from(100 - percent) / f64::from(percent)
        } else if let Some(estimate) = self.estimate {
            estimate - elapsed
        } else {
            return -1;
        };
        seconds.ceil().max(1.0) as i32
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
#[derive(Default)]
pub(super) struct State {
    deck: i32,
    open: bool,
    batch_duration: Option<u64>,
    job: Option<Job>,
    preload: preload::Preload,
    owner: Weak<Control>,
    plots: Vec<slint::Image>,
    rows: Rc<VecModel<StemRow>>,
    ratio: Option<f64>,
}
fn deck(i: i32) -> DeckId {
    if i == 0 {
        DeckId::A
    } else {
        DeckId::B
    }
}
fn plot(peaks: &[f32; 192]) -> slint::Image {
    let mut image = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(192, 32);
    for (i, p) in image
        .make_mut_bytes()
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .enumerate()
    {
        p.copy_from_slice(
            if (i / 192).abs_diff(16) <= (peaks[i % 192] * 15.) as usize {
                &[58, 166, 178]
            } else {
                &[22, 29, 39]
            },
        );
    }
    slint::Image::from_rgb8(image)
}
impl AudioController {
    pub(super) fn wire_stems(self: &Rc<Self>, ui: &AppWindow) {
        let d = ui.global::<StemDialog>();
        let weak = Rc::downgrade(self);
        d.on_open_editor(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if ui.get_dialog_stack().row_count() != 0 {
                return;
            }
            let marks = c.analysis_marks.borrow();
            let library = c.library.borrow();
            let batch_duration = marks.iter().try_fold(0u64, |sum, (&id, path)| {
                let t = library
                    .track_by_id(id)
                    .filter(|t| t.available && t.path == *path)?;
                sum.checked_add(t.metadata.duration_ms?)
            });
            drop(library);
            drop(marks);
            {
                let mut state = c.stems.borrow_mut();
                state.open = true;
                state.batch_duration = batch_duration;
            }
            ui.open_dialog(DialogPage::StemMixer);
            ui.global::<StemDialog>()
                .set_rows(c.stems.borrow().rows.clone().into());
            c.refresh_stems();
            if c.stems.borrow().job.is_none() {
                c.stem_action(
                    if ui.global::<StemDialog>().get_track().is_empty()
                        || ui.global::<StemDialog>().get_ready()
                    {
                        6
                    } else {
                        9
                    },
                );
            }
        });
        let weak = Rc::downgrade(self);
        d.on_use_deck(move |i| {
            if let Some(c) = weak.upgrade() {
                if c.stems.borrow().job.is_none() {
                    c.stems.borrow_mut().deck = i.clamp(0, 1);
                    c.refresh_stems();
                    if c.engine.borrow().snapshot(deck(i)).loaded {
                        c.stem_action(9);
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.stems.borrow_mut().open = false;
                if let Some(ui) = c.ui.upgrade() {
                    ui.close_dialog(DialogPage::StemMixer);
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.on_action(move |op| {
            if let Some(c) = weak.upgrade() {
                c.stem_action(op);
            }
        });
        let weak = Rc::downgrade(self);
        d.on_adjust(move |i, field, v| {
            let Some(c) = weak.upgrade() else { return };
            let id = deck(c.stems.borrow().deck);
            let e = c.engine.borrow();
            let Some(control) = e.stem_control(id) else {
                return;
            };
            let mut mix = control.mix();
            let Some(s) = mix.strips.get_mut(i as usize) else {
                return;
            };
            match field {
                0 => s.gain = v.clamp(0, 100) as u8,
                1 => s.mute = v != 0,
                2 => s.solo = v != 0,
                3 => mix.cue = if v != 0 { i as u8 + 1 } else { 0 },
                4 => s.effect = v.clamp(0, 2) as u8,
                5 => s.wet = v.clamp(0, 15) as u8,
                _ => return,
            }
            let result = e.set_stem_mix(id, mix);
            drop(e);
            if let Err(err) = result {
                c.stem_status(&err);
            }
            c.refresh_stems();
        });
    }
    fn stem_status(&self, s: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<StemDialog>().set_status(s.into());
        }
    }
    pub(super) fn refresh_stems(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<StemDialog>();
        let mut state = self.stems.borrow_mut();
        if !state.open {
            return;
        }
        let id = deck(state.deck);
        let e = self.engine.borrow();
        let snap = e.snapshot(id);
        let control = e.stem_control(id);
        let audio = control.as_ref().and_then(|c| c.audio.get());
        let current = control.as_ref().map(Arc::downgrade).unwrap_or_default();
        if !state.owner.ptr_eq(&current) || (audio.is_some() && state.plots.is_empty()) {
            state.plots.clear();
            if let Some(a) = audio {
                state.plots = a.peaks.iter().map(plot).collect();
            }
            state.owner = current;
        }
        let mix = control.as_ref().map(|c| c.mix()).unwrap_or_default();
        d.set_deck(state.deck);
        d.set_ready(audio.is_some());
        d.set_mixing(mix.enabled);
        d.set_busy(state.job.is_some());
        d.set_marked(self.analysis_marks.borrow().len().min(i32::MAX as usize) as i32);
        d.set_track(if snap.loaded {
            snap.title.into()
        } else {
            "".into()
        });
        let estimate = if snap.duration.is_zero() {
            String::new()
        } else {
            let secs = (snap.duration.as_secs_f64() * state.ratio.unwrap_or(1.)).ceil() as u64;
            if state.ratio.is_some() {
                format!("≈ {secs} s · measured extraction rate")
            } else {
                format!("≈ {secs} s at 1× playback speed · uncalibrated")
            }
        };
        let estimate = match state.batch_duration.filter(|n| *n > 0) {
            Some(ms) => format!(
                "{estimate} · marked ≈ {} s ({})",
                ((ms as f64 / 1000.) * state.ratio.unwrap_or(1.)).ceil() as u64,
                if state.ratio.is_some() {
                    "measured rate"
                } else {
                    "1×, uncalibrated"
                }
            ),
            None => estimate,
        };
        d.set_estimate(estimate.into());
        for (i, s) in mix.strips.iter().enumerate() {
            let row = StemRow {
                plot: state.plots.get(i).cloned().unwrap_or_default(),
                level: audio
                    .map(|a| format!("{:.1} dBFS RMS · {:.3}% clip", a.db[i], a.clipped[i]))
                    .unwrap_or_default()
                    .into(),
                similar: audio.and_then(|a| a.similar[i]).map_or(-1, i32::from),
                gain: s.gain.into(),
                mute: s.mute,
                solo: s.solo,
                pfl: mix.cue == i as u8 + 1,
                effect: s.effect.into(),
                wet: s.wet.into(),
            };
            if state.rows.row_count() > i {
                state.rows.set_row_data(i, row)
            } else {
                state.rows.push(row)
            }
        }
    }
    pub(super) fn reset_stems(&self) {
        let mut s = self.stems.borrow_mut();
        if let Some(j) = &s.job {
            j.cancel.store(true, Ordering::Release);
        }
        s.preload = preload::Preload::default();
        s.open = false;
        s.plots.clear();
        s.owner = Weak::new();
        if let Some(ui) = self.ui.upgrade() {
            ui.close_dialog(DialogPage::StemMixer);
            ui.global::<StemDialog>().set_name("".into());
        }
    }
    fn stem_action(&self, op: i32) {
        if let Err(e) = self.start_stem_action(op) {
            self.stem_status(&e);
        }
        self.refresh_stems();
    }
    fn start_stem_action(&self, op: i32) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        let d = ui.global::<StemDialog>();
        let s = self.stems.borrow();
        let id = deck(s.deck);
        let e = self.engine.borrow();
        let control = e.stem_control(id);
        if op == 7 {
            if let Some(j) = &s.job {
                j.cancel.store(true, Ordering::Release);
            }
            return Ok(());
        }
        if op == 8 {
            let mut mix = control
                .as_ref()
                .ok_or("Load a track on the source deck.")?
                .mix();
            mix.enabled = !mix.enabled;
            return e.set_stem_mix(id, mix);
        }
        if s.job.is_some() {
            return Err("Wait for the running stem job.".into());
        }
        let mut sources = Vec::new();
        let snap = e.snapshot(id);
        if matches!(op, 0 | 2 | 9) {
            sources.push(Source::new(
                &self.library.borrow(),
                snap.path
                    .ok_or("Load a track on the source deck.")?
                    .to_path_buf(),
                snap.duration.as_secs_f64(),
            ));
        }
        let generation = self.library_generation.get();
        let owner = control.as_ref().map(Arc::downgrade).unwrap_or_default();
        let loaded = control
            .as_ref()
            .and_then(|c| c.audio.get())
            .map(|audio| audio.snapshot);
        if matches!(op, 0 | 9)
            && loaded.is_some()
            && (sources[0].binding.is_none()
                || s.preload.bound(s.deck as usize, &owner, generation))
        {
            return Ok(());
        }
        if op == 1 {
            let lib = self.library.borrow();
            for (&id, path) in self.analysis_marks.borrow().iter() {
                if let Some(t) = lib
                    .track_by_id(id)
                    .filter(|t| t.available && t.path == *path)
                {
                    sources.push(Source::new(
                        &lib,
                        path.clone(),
                        t.metadata.duration_ms.unwrap_or(0) as f64 / 1000.,
                    ));
                }
            }
            if sources.is_empty() {
                return Err("Mark available tracks in Prepare first.".into());
            }
        }
        let preset = if matches!(op, 4 | 5) {
            let c = control
                .as_ref()
                .filter(|c| c.audio.get().is_some())
                .ok_or("Prepare the source deck first.")?;
            let db = self
                .assistant_library
                .borrow()
                .as_ref()
                .filter(|p| p.is_absolute())
                .map(|p| crate::library_store::side_path(p, ".stem-presets.sqlite3"))
                .ok_or("Stem preset profile unavailable.")?;
            Some((db, d.get_name().to_string(), c.mix().strips))
        } else {
            None
        };
        let stamp = e.stem_disk_stamp(id);
        let picker = (op == 2).then(|| ui.file_dialog());
        let estimate = sources
            .iter()
            .try_fold(0.0, |sum, source| {
                (source.seconds > 0.0).then_some(sum + source.seconds)
            })
            .map(|seconds| seconds * s.ratio.unwrap_or(1.0));
        drop(e);
        drop(s);
        let mut state = self.stems.borrow_mut();
        let pending = if op == 9 {
            state.preload.take(&owner, generation)
        } else {
            None
        };
        state.preload.cancel();
        let job = match pending {
            Some(job) => job,
            None => Job::spawn(
                worker::Work {
                    op,
                    sources,
                    loaded,
                    stamp,
                    preset,
                    picker,
                },
                generation,
                owner,
                estimate,
            )?,
        };
        d.set_operation(op);
        d.set_remaining(job.remaining(0));
        state.job = Some(job);
        d.set_progress(0);
        Ok(())
    }
    pub(super) fn poll_stems(&self) {
        {
            let mut s = self.stems.borrow_mut();
            if s.job.is_none() {
                let loaded = s.preload.poll(self);
                if !s.open {
                    return;
                }
                if loaded {
                    drop(s);
                    self.refresh_stems();
                    return;
                }
            }
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<StemDialog>();
        let mut s = self.stems.borrow_mut();
        let id = deck(s.deck);
        let control = self.engine.borrow().stem_control(id);
        let Some(j) = s.job.as_ref() else {
            let changed = s.open
                && !s
                    .owner
                    .ptr_eq(&control.as_ref().map(Arc::downgrade).unwrap_or_default());
            drop(s);
            if changed {
                self.refresh_stems();
            }
            return;
        };
        let progress = i32::from(j.percent.load(Ordering::Relaxed));
        let remaining = j.remaining(progress);
        if d.get_remaining() != remaining {
            d.set_remaining(remaining);
        }
        if d.get_progress() != progress {
            d.set_progress(progress);
        }
        let reply = match j.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Stem worker stopped.".into()),
        };
        let reply = if matches!(j.op, 0 | 1 | 9) && j.cancel.load(Ordering::Acquire) {
            Err("Cancelled".into())
        } else {
            reply
        };
        let stale = j.generation != self.library_generation.get()
            || matches!(j.op, 0 | 4 | 5 | 9)
                && !control
                    .as_ref()
                    .is_some_and(|c| j.owner.ptr_eq(&Arc::downgrade(c)));
        // A cancelled batch can also have published complete sets.
        if j.op == 1 {
            s.preload = preload::Preload::default();
        } else if !stale && matches!(j.op, 0 | 9) {
            // A cancelled explicit attempt must not restart as an idle preload
            // on the next tick. A manual retry still needs a successful binding.
            let (index, owner, generation) = (s.deck as usize, j.owner.clone(), j.generation);
            s.preload.record(
                index,
                owner,
                generation,
                reply.as_ref().is_ok_and(|r| r.bound),
            );
        }
        s.job = None;
        if stale {
            drop(s);
            self.refresh_stems();
            return;
        }
        match reply {
            Ok(r) => {
                if let Some(ratio) = r.ratio {
                    s.ratio = Some(ratio);
                }
                if let Some((count, bytes)) = r.usage {
                    d.set_usage(
                        format!("{count} · {:.1} MiB", bytes as f64 / (1u64 << 20) as f64).into(),
                    );
                }
                let mut message = r.message;
                if let Some(c) = control {
                    if let Some(audio) = r.audio {
                        let _ = c.audio.set(audio);
                    }
                    if let Some(strips) = r.strips {
                        let change = Mix { strips, ..c.mix() };
                        if let Err(e) = self.engine.borrow().set_stem_mix(id, change) {
                            message = e;
                        }
                    }
                }
                d.set_status(message.into());
                d.set_progress(100);
            }
            Err(err) => d.set_status(err.into()),
        }
        drop(s);
        self.refresh_stems();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::library_store::{Event, StemQueueEvent, Worker};
    use drdjpro_ui_spike::prepared_stems::{
        cache_directory, PackageKey, StemIdentity, StemProfile,
    };
    use flate2::{write::ZlibEncoder, Compression};
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write, time::Instant};

    fn load_catalog(name: &str) -> (Worker, Library) {
        let worker = Worker::start(cache_directory().unwrap().join(name)).unwrap();
        let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
            panic!("failed to load test catalog")
        };
        (worker, loaded.library)
    }

    fn open_catalog(name: &str, paths: [PathBuf; 2]) -> (Worker, Library) {
        let (worker, mut library) = load_catalog(name);
        assert_eq!(library.insert(paths), 2);
        worker.save_delta(library.changes()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Saved(Ok(()))
        ));
        (worker, library)
    }

    fn verified(lib: &Library, path: &Path) -> Option<StemIdentity> {
        lib.stem_catalog
            .as_ref()
            .unwrap()
            .find(path)
            .unwrap()
            .unwrap()
            .last_verified
    }

    fn wait(c: &AudioController, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "stem worker stalled");
            c.poll_stems();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_for_queue(worker: &Worker, expected: StemQueueEvent) {
        let event = || {
            worker
                .stem_queue
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
        };
        let first = event();
        // The pause command itself can briefly occupy the pending slot.
        if first == StemQueueEvent::Full && expected == StemQueueEvent::Enqueued {
            assert_eq!(event(), expected);
        } else {
            assert_eq!(first, expected);
        }
    }

    fn package(source: &Path, frames: u64) -> StemIdentity {
        write_pcm(source, frames, 7)
    }

    fn write_pcm(source: &Path, frames: u64, sample: u8) -> StemIdentity {
        let media_sha256 = Sha256::digest(fs::read(source).unwrap()).into();
        let key = StemProfile::CURRENT.package_key(&media_sha256);
        let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&vec![sample; frames as usize * 16]).unwrap();
        let compressed = z.finish().unwrap();
        let mut bytes = b"DRDJST03".to_vec();
        bytes.extend(key);
        bytes.extend(4410u64.to_le_bytes());
        let sum = Sha256::new_with_prefix(&bytes)
            .chain_update(&compressed)
            .finalize();
        bytes.extend(sum);
        bytes.extend(compressed);
        fs::write(
            cache_directory()
                .unwrap()
                .join(format!("spleeter-v3-{hex}.stems")),
            bytes,
        )
        .unwrap();
        StemIdentity {
            media_sha256,
            key: PackageKey::Versioned(key),
        }
    }

    fn isolated_cache(name: &str) -> bool {
        // Isolate both the CLI and the real desktop jobs from the user's cache.
        const CHILD: &str = "DRDJ_H1_03_CONTROLLER_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(format!("controller::stem_mixer::tests::{name}"))
                .env(CHILD, "1")
                .env("DRDJ_STEM_CACHE", dir.path())
                .env_remove("DRDJ_STEM_MODELS")
                .env_remove("DRDJ_ORT_LIBRARY")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return false;
        }
        true
    }

    #[test]
    fn prep_queue_order_filter_relocation_wav_never_overwrites_or_publishes_cancelled_work() {
        if !isolated_cache(
            "prep_queue_order_filter_relocation_wav_never_overwrites_or_publishes_cancelled_work",
        ) {
            return;
        }
        let root = cache_directory().unwrap();
        let source = root.join("song.wav");
        fs::write(&source, b"original").unwrap();
        let expected = package(&source, 4410).media_sha256;
        let out = root.join("song-stems");
        let progress = AtomicU8::new(0);
        let result = files::export(
            &source,
            &root,
            expected,
            &|| progress.load(Ordering::Relaxed) > 0,
            &progress,
        );
        assert!(result.is_err() && !out.exists());
        progress.store(0, Ordering::Relaxed);
        let changed = std::cell::Cell::new(false);
        let result = files::export(
            &source,
            &root,
            expected,
            &|| {
                if progress.load(Ordering::Relaxed) == 99 && !changed.replace(true) {
                    fs::write(&source, b"replaced").unwrap();
                }
                false
            },
            &progress,
        );
        assert!(changed.get() && result.is_err() && !out.exists());
        fs::write(&source, b"original").unwrap();
        let other = root.join("export");
        fs::create_dir(&other).unwrap();
        let dest = files::export(&source, &other, expected, &|| false, &progress).unwrap();
        for name in NAMES {
            let bytes = fs::read(dest.join(format!("{name}.wav"))).unwrap();
            assert_eq!(&bytes[..4], b"RIFF");
            assert_eq!(bytes.len(), 44 + 4410 * 4);
            assert_eq!(&bytes[40..44], &(4410u32 * 4).to_le_bytes());
        }
        fs::create_dir(&out).unwrap();
        fs::write(out.join("Vocals.wav"), b"existing").unwrap();
        assert!(files::export(&source, &root, expected, &|| false, &progress).is_err());
        assert_eq!(fs::read(out.join("Vocals.wav")).unwrap(), b"existing");
        assert_eq!(fs::read_dir(out).unwrap().count(), 1);
        assert_eq!(fs::read(source).unwrap(), b"original");
    }
    #[test]
    fn prep_queue_order_filter_relocation_preload_and_prepare_use_own_catalog() {
        if !isolated_cache("prep_queue_order_filter_relocation_preload_and_prepare_use_own_catalog")
        {
            return;
        }
        let song = crate::test_support::wav_file(8192, 4800);
        let copy = crate::test_support::wav_file(8192, 4800);
        let path = song.path().canonicalize().unwrap();
        let duplicate = copy.path().canonicalize().unwrap();
        let identity = package(&path, 4410);
        let (worker_a, a) = open_catalog("a.sqlite3", [path.clone(), duplicate.clone()]);
        let (worker_b, b) = open_catalog("b.sqlite3", [duplicate.clone(), path.clone()]);
        assert_eq!(
            PreparedStems::prepare(&path, || false, |_| unreachable!())
                .unwrap()
                .identity(),
            identity
        );
        assert_eq!(verified(&a, &path), None);
        assert_eq!(verified(&b, &path), None);

        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48_000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let dialog = ui.global::<StemDialog>();
        let ready = || {
            engine
                .stem_control(DeckId::A)
                .unwrap()
                .audio
                .get()
                .is_some()
        };
        *c.library.borrow_mut() = a;
        // An external deck can use the same bytes without acquiring either ID.
        let external = crate::test_support::wav_file(8192, 4800);
        engine.load_b(external.path()).unwrap();
        wait(&c, || {
            engine
                .stem_control(DeckId::B)
                .unwrap()
                .audio
                .get()
                .is_some()
        });
        assert_eq!(verified(&c.library.borrow(), &path), None);
        assert_eq!(verified(&c.library.borrow(), &duplicate), None);
        // No manual retry or second deck load after a busy one-slot storage queue.
        let pause = worker_a.pause_storage(true);
        engine.load_a(&path).unwrap();
        c.poll_stems();
        wait_for_queue(&worker_a, StemQueueEvent::Full);
        assert!(!ready());
        drop(pause);
        wait(&c, ready);
        wait_for_queue(&worker_a, StemQueueEvent::Enqueued);
        assert_eq!(verified(&c.library.borrow(), &path), Some(identity));
        assert_eq!(verified(&c.library.borrow(), &duplicate), None);
        assert_eq!(verified(&b, &path), None);
        dialog.invoke_action(0);
        assert!(c.stems.borrow().job.is_none());

        let original = engine.stem_control(DeckId::A).unwrap();
        let delayed = Source::new(&c.library.borrow(), duplicate.clone(), 0.1);
        c.reset_stems();
        c.library_generation.set(c.library_generation.get() + 1);
        *c.library.borrow_mut() = b;
        let stale = Job::spawn(
            worker::Work {
                op: 1,
                sources: vec![delayed],
                loaded: None,
                stamp: None,
                preset: None,
                picker: None,
            },
            0,
            Weak::new(),
            None,
        )
        .unwrap();
        let reply = stale.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(reply.err().as_deref(), Some("Stem catalog closed"));
        assert_eq!(verified(&c.library.borrow(), &duplicate), None);

        // Explicit Prepare must bind B's ID without reloading the still-playing deck.
        assert!(ready());
        dialog.invoke_action(0);
        assert_eq!(c.stems.borrow().job.as_ref().unwrap().op, 0);
        let done = || c.stems.borrow().job.is_none();
        wait(&c, done);
        assert!(ready(), "{}", dialog.get_status());
        assert!(Arc::ptr_eq(
            &original,
            &engine.stem_control(DeckId::A).unwrap()
        ));
        assert_eq!(verified(&c.library.borrow(), &path), Some(identity));
        dialog.invoke_action(0);
        assert!(c.stems.borrow().job.is_none());

        // Correct compressed checksum, one missing PCM frame. The batch must
        // neither record the duplicate nor report it prepared until repaired.
        c.analysis_marks.borrow_mut().insert(1, duplicate.clone());
        for (frames, expected, message) in [
            (4409, None, "0/1 prepared"),
            (4410, Some(identity), "1/1 prepared"),
        ] {
            package(&duplicate, frames);
            dialog.invoke_action(1);
            assert_eq!(c.stems.borrow().job.as_ref().unwrap().op, 1);
            wait(&c, done);
            assert!(
                dialog.get_status().starts_with(message),
                "{}",
                dialog.get_status()
            );
            assert_eq!(verified(&c.library.borrow(), &duplicate), expected);
        }
        worker_a.close_delta(None).unwrap();
        worker_b.close_delta(None).unwrap();
    }

    #[test]
    fn prep_queue_order_filter_relocation_prepare_rechecks_queued_bindings() {
        if !isolated_cache("prep_queue_order_filter_relocation_prepare_rechecks_queued_bindings") {
            return;
        }
        let song = crate::test_support::wav_file(8192, 4800);
        let copy = crate::test_support::wav_file(8192, 4800);
        let path = song.path().canonicalize().unwrap();
        let duplicate = copy.path().canonicalize().unwrap();
        let identity = package(&path, 4410);
        let (worker_a, a) = open_catalog("a.sqlite3", [path.clone(), duplicate.clone()]);
        let (worker_b, b) = open_catalog("b.sqlite3", [duplicate.clone(), path.clone()]);
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48_000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let dialog = ui.global::<StemDialog>();
        *c.library.borrow_mut() = a;
        engine.load_a(&path).unwrap();
        let control = engine.stem_control(DeckId::A).unwrap();
        let done = || c.stems.borrow().job.is_none();
        let start = |worker: &Worker, full: bool| {
            let pause = worker.pause_storage(full);
            dialog.invoke_action(0);
            assert_eq!(c.stems.borrow().job.as_ref().unwrap().op, 0);
            wait_for_queue(
                worker,
                if full {
                    StemQueueEvent::Full
                } else {
                    StemQueueEvent::Enqueued
                },
            );
            pause
        };

        // The entire package and the original source have already passed verification.
        let stamp = crate::stem_control::disk_stamp(&path).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        let replace = |bytes: &[u8]| {
            fs::write(&path, bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(stamp.1)
                .unwrap();
            assert_eq!(crate::stem_control::disk_stamp(&path), Some(stamp));
        };
        // A changed source with its own valid package must not supply the
        // first PCM for a deck that decoded the previous revision.
        bytes[44] ^= 1;
        replace(&bytes);
        assert_ne!(write_pcm(&path, 4410, 5), identity);
        dialog.invoke_action(0);
        wait(&c, done);
        assert!(
            dialog.get_status().contains("Reload the deck"),
            "{}",
            dialog.get_status()
        );
        assert!(control.audio.get().is_none());
        assert_eq!(verified(&c.library.borrow(), &path), None);
        bytes[44] ^= 1;
        replace(&bytes);

        let pause = start(&worker_a, false);
        bytes[44] ^= 1;
        replace(&bytes);
        drop(pause);
        wait(&c, done);
        assert!(
            dialog.get_status().contains("source changed"),
            "{}",
            dialog.get_status()
        );
        assert!(control.audio.get().is_none());
        assert_eq!(verified(&c.library.borrow(), &path), None);
        bytes[44] ^= 1;
        replace(&bytes);

        // Cancellation must finish while storage is still blocked, both before
        // admission and after enqueue. The next read is a fence behind the write.
        for full in [true, false] {
            let pause = start(&worker_a, full);
            dialog.invoke_action(7);
            wait(&c, done);
            assert_eq!(dialog.get_status().as_str(), "Cancelled");
            c.poll_stems();
            assert!(c
                .stems
                .borrow_mut()
                .preload
                .take(&Arc::downgrade(&control), c.library_generation.get())
                .is_none());
            drop(pause);
            assert_eq!(verified(&c.library.borrow(), &path), None);
            assert!(control.audio.get().is_none());
        }

        // Invalidate only the library generation. Keep the job and endpoint alive
        // until storage drains to prove the queued command checks its own guard.
        let old_endpoint = c.library.borrow().stem_catalog.clone().unwrap();
        let pause = start(&worker_a, false);
        c.library_generation.set(c.library_generation.get() + 1);
        *c.library.borrow_mut() = b;
        drop(pause);
        worker_a.close_delta(None).unwrap();
        assert!(!c
            .stems
            .borrow()
            .job
            .as_ref()
            .unwrap()
            .cancel
            .load(Ordering::Acquire));
        drop(old_endpoint);
        wait(&c, done);
        assert!(control.audio.get().is_none());
        let (worker_a, a) = load_catalog("a.sqlite3");
        assert_eq!(verified(&a, &path), None);
        assert_eq!(verified(&c.library.borrow(), &path), None);

        // A different, well-formed stream replaces the verified PCM in place
        // while storage is waiting. The staged samples must never reach the deck.
        let pause = start(&worker_b, false);
        assert_eq!(write_pcm(&path, 4410, 9), identity);
        drop(pause);
        wait(&c, done);
        assert!(control.audio.get().is_none());
        assert!(
            dialog.get_status().contains("payload changed"),
            "{}",
            dialog.get_status()
        );
        assert_eq!(verified(&c.library.borrow(), &path), None);
        package(&path, 4410);

        // A batch has no renderer to catch a changed package during decode.
        c.analysis_marks.borrow_mut().insert(2, path.clone());
        let pause = worker_b.pause_storage(false);
        dialog.invoke_action(1);
        wait_for_queue(&worker_b, StemQueueEvent::Enqueued);
        write_pcm(&path, 4410, 11);
        drop(pause);
        wait(&c, done);
        assert!(
            dialog.get_status().starts_with("0/1 prepared"),
            "{}",
            dialog.get_status()
        );
        assert_eq!(verified(&c.library.borrow(), &path), None);
        package(&path, 4410);
        c.analysis_marks.borrow_mut().clear();

        // A fresh explicit Prepare installs the audio and binds only B's second ID.
        dialog.invoke_action(0);
        assert!(!done());
        wait(&c, done);
        let audio = control.audio.get().unwrap().clone();
        assert_eq!(verified(&c.library.borrow(), &path), Some(identity));
        assert_eq!(verified(&c.library.borrow(), &duplicate), None);

        // A second valid package, for different bytes with the same source
        // stamp and duration, cannot be bound to the existing renderer.
        bytes[44] ^= 1;
        replace(&bytes);
        let other = write_pcm(&path, 4410, 5);
        assert_ne!(other, identity);
        PreparedStems::cached_path(&path, || false).unwrap();
        c.library_generation.set(c.library_generation.get() + 1);
        *c.library.borrow_mut() = a;
        dialog.invoke_action(0);
        wait(&c, done);
        assert!(
            dialog.get_status().contains("Reload the deck"),
            "{}",
            dialog.get_status()
        );
        assert_eq!(verified(&c.library.borrow(), &path), None);
        assert!(Arc::ptr_eq(&audio, control.audio.get().unwrap()));
        bytes[44] ^= 1;
        replace(&bytes);

        // Idle preload must notice the new catalog even though the renderer
        // and its audio never changed and no explicit action was invoked.
        c.library_generation.set(c.library_generation.get() + 1);
        wait(&c, || {
            c.stems
                .borrow()
                .preload
                .bound(0, &Arc::downgrade(&control), c.library_generation.get())
        });
        assert_eq!(verified(&c.library.borrow(), &path), Some(identity));
        assert_eq!(verified(&c.library.borrow(), &duplicate), None);
        assert!(Arc::ptr_eq(&audio, control.audio.get().unwrap()));
        worker_a.close_delta(None).unwrap();
        worker_b.close_delta(None).unwrap();
    }
}
