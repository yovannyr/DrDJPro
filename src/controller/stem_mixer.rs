use super::*;
use crate::{
    stem_control::{Audio, Control, Mix, Strip, NAMES, RATE},
    DialogPage, StemDeckState, StemDialog, StemLane, StemPhase, StemRow,
};
use drdjpro_ui_spike::prepared_stems::{cache_usage, clear_cache, PreparedStems, StemCatalog};
use std::sync::{atomic::AtomicBool, Weak};
mod deck_bar;
mod demand;
mod files;
mod guard;
mod mode;
use crate::audio_devices::StemMode;
mod model_worker;
mod on_load;
mod preload;
mod probe;
mod queue;
mod worker;

const CHANNEL_ERROR: &str = "Stem mixing supports mono and stereo source tracks.";
const READ_ERROR: &str =
    "Stem read failed. Using the original. Check the cache and reload the deck.";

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
    cache_miss: bool,
    message: String,
    audio: Option<Arc<Audio>>,
    bound: bool,
    strips: Option<[Strip; 4]>,
    usage: Option<(usize, u64)>,
    capacity: Option<queue::Capacity>,
    pins: Option<Vec<i64>>,
    ratio: Option<f64>,
}
struct Job {
    batch: Option<Arc<queue::Batch>>,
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
        model: Option<&mut model_worker::ModelWorker>,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let percent = Arc::new(AtomicU8::new(0));
        let batch =
            matches!(work.op, 1 | queue::CHECK).then(|| Arc::new(queue::Batch::new(&work.sources)));
        let job = Self {
            batch: batch.clone(),
            rx,
            cancel: cancel.clone(),
            percent: percent.clone(),
            owner,
            generation,
            op: work.op,
            started: std::time::Instant::now(),
            estimate,
        };
        let execute = move || {
            let result = work.run(&cancel, &percent, batch.as_deref());
            if let Some(q) = batch {
                q.stop();
            }
            let _ = tx.send(result);
        };
        if let Some(worker) = model {
            // Explicit processing shares the inference slot. Release any
            // automatic session on that thread before starting a new model.
            worker.submit(move |session| {
                *session = Default::default();
                execute();
                false
            })?;
        } else {
            std::thread::Builder::new()
                .name("stem-control-files".into())
                .spawn(execute)
                .map_err(|e| e.to_string())?;
        }
        Ok(job)
    }

    fn remaining(&self, percent: i32) -> i32 {
        if !matches!(self.op, 0 | 1) {
            return -1;
        }
        let elapsed = self.started.elapsed().as_secs_f64()
            - self.batch.as_ref().map_or(0., |q| q.idle_seconds());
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
    policy: mode::Policy,
    guard: guard::Guard,
    probe: probe::DeviceTest,
    displayed: [Weak<Control>; 2],
    demand_epoch: [Option<u64>; 2],
    ready_since: [Option<std::time::Instant>; 2],
    deck: i32,
    open: bool,
    detached: bool,
    batch: Option<Arc<queue::Batch>>,
    capacity: Option<queue::Capacity>,
    pins: Vec<i64>,
    job: Option<Job>,
    preload: preload::Preload,
    on_load: on_load::Scheduler,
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
        self.wire_batch(&d);
        self.wire_stem_mode(&d);
        self.wire_stem_probe(&d);
        let bar = Rc::downgrade(self);
        d.on_deck_action(move |side, command| {
            if let Some(c) = bar.upgrade() {
                c.stem_deck_action(side, command);
            }
        });
        d.on_open_editor(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let stack = ui.get_dialog_stack();
            let playlist =
                stack.iter().last() == Some(DialogPage::Planning) && c.open_mix_identity().is_ok();
            if !playlist && stack.row_count() != 0 {
                return;
            }
            let d = ui.global::<StemDialog>();
            if playlist {
                d.set_scope_index(1);
                d.set_queue_view(true);
            } else if d.get_scope_index() == 1 {
                d.set_scope_index(0);
            }
            if c.stems.borrow().detached {
                d.set_batch_estimate(
                    "Running the previous selection. Check the current selection after completion."
                        .into(),
                );
            }
            c.stems.borrow_mut().open = true;
            c.batch_preview(&ui.global::<StemDialog>(), true);
            if let Some(q) = &c.stems.borrow().batch {
                q.paint(&ui.global::<StemDialog>(), true);
            }
            ui.open_dialog(DialogPage::StemMixer);
            ui.global::<StemDialog>()
                .set_rows(c.stems.borrow().rows.clone().into());
            c.refresh_stems();
            if c.stems.borrow().job.is_none() {
                c.stem_editor_lookup();
            }
        });
        let weak = Rc::downgrade(self);
        d.on_use_deck(move |i| {
            if let Some(c) = weak.upgrade() {
                if c.stems.borrow().job.is_none() {
                    c.stems.borrow_mut().deck = i.clamp(0, 1);
                    c.refresh_stems();
                    c.stem_editor_lookup();
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                {
                    let mut state = c.stems.borrow_mut();
                    state.open = false;
                    // The user can change marks, crate or playlist while the worker
                    // finishes its frozen snapshot. Never reuse that report as a preview.
                    state.detached = state.job.is_some();
                }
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
            if c.stems.borrow().policy.mode == StemMode::Off {
                return;
            }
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
    // Opening the mixer after a failure or cancellation must preserve
    // the reason. Only an explicit Check cache or Prepare retries that deck.
    fn stem_editor_lookup(&self) {
        if self.stems.borrow().policy.mode == StemMode::Off {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<StemDialog>();
        let view = if d.get_deck() == 0 {
            d.get_left_stems()
        } else {
            d.get_right_stems()
        };
        if view.on_load || view.on_demand || view.can_demand {
            return;
        }
        match view.phase {
            StemPhase::Error => d.set_status(view.reason),
            StemPhase::Cancelled => d.set_status("Cancelled".into()),
            StemPhase::Empty | StemPhase::Ready => self.stem_action(6),
            _ => self.stem_action(9),
        }
    }

    fn stem_status(&self, s: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<StemDialog>().set_status(s.into());
        }
    }
    pub(super) fn refresh_stems(&self) {
        self.refresh_stem_bars();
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
        let changed = !state.owner.ptr_eq(&current);
        if changed || (audio.is_some() && state.plots.is_empty()) {
            state.plots.clear();
            if let Some(a) = audio {
                state.plots = a.peaks.iter().map(plot).collect();
            }
            state.owner = current;
        }
        let mix = control.as_ref().map(|c| c.mix()).unwrap_or_default();
        d.set_deck(state.deck);
        let failed = audio.is_some_and(|a| a.failed());
        let supported = e.stem_channels_supported(id);
        let newly_failed = d.get_ready() && failed;
        let was_ready = d.get_ready();
        let preview_ready = control.as_ref().is_some_and(|ctl| {
            state
                .on_load
                .demand
                .phase(state.deck as usize, ctl)
                .is_some_and(|(ready, _)| ready)
                || state
                    .on_load
                    .position(state.deck as usize, ctl, &e)
                    .is_some_and(|(_, ready)| ready)
        });
        d.set_ready(
            state.policy.mode != StemMode::Off
                && (audio.is_some() || preview_ready)
                && !failed
                && supported,
        );
        // Keep job outcomes visible. A permanent deck restriction must not
        // overwrite a subsequent export, queue or cache operation's result.
        let status = d.get_status();
        let deck_status = matches!(status.as_str(), READ_ERROR | CHANNEL_ERROR);
        let bar = if state.deck == 0 {
            d.get_left_stems()
        } else {
            d.get_right_stems()
        };
        if audio.is_none()
            && supported
            && state.job.is_none()
            && bar.phase == StemPhase::Error
            && (changed || was_ready || status.is_empty() || deck_status)
        {
            // A partial reader has no committed Audio. Keep its failure in
            // the open editor and allow the producer to refine the reason.
            d.set_status(bar.reason);
        } else if changed || newly_failed || status.is_empty() || deck_status {
            if control.is_some() && !supported {
                d.set_status(CHANNEL_ERROR.into());
            } else if failed {
                d.set_status(READ_ERROR.into());
            } else if deck_status {
                d.set_status("".into());
            }
        }
        d.set_mixing(mix.enabled && !failed && supported);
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
                format!("Estimated {secs} s · measured extraction rate")
            } else {
                format!("Estimated {secs} s at 1× playback speed · uncalibrated")
            }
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
                pfl: !failed && mix.cue == i as u8 + 1,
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
        self.invalidate_stem_probe();
        let mut s = self.stems.borrow_mut();
        if let Some(j) = &s.job {
            j.cancel.store(true, Ordering::Release);
        }
        s.on_load.invalidate();
        s.preload = preload::Preload::default();
        s.open = false;
        s.plots.clear();
        s.batch = None;
        s.detached = false;
        s.capacity = None;
        s.pins.clear();
        s.owner = Weak::new();
        if let Some(ui) = self.ui.upgrade() {
            ui.close_dialog(DialogPage::StemMixer);
            let d = ui.global::<StemDialog>();
            d.set_name("".into());
            d.set_queue_rows(Default::default());
            d.set_scope_index(0);
            d.set_matching(0);
            d.set_paused(false);
            d.set_queue_view(false);
            d.set_pin_names(Default::default());
        }
    }
    fn stem_action(&self, op: i32) {
        if matches!(op, 14..=16) {
            if let Some(ui) = self.ui.upgrade() {
                let d = ui.global::<StemDialog>();
                let view = d.get_selected_stems();
                if view.on_demand || view.can_demand {
                    self.stem_deck_action(
                        d.get_deck(),
                        match op {
                            14 => 11,
                            15 => 12,
                            _ => 4,
                        },
                    );
                    return;
                }
            }
        }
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
        if matches!(op, 0 | 1) && s.probe.busy() {
            return Err("Wait for the running stem job.".into());
        }
        if (matches!(op, 0 | 1) && !s.policy.mode.permits_prepare())
            || (s.policy.mode == StemMode::Off && matches!(op, 4 | 5 | 8 | 9 | 14..=16))
        {
            return Ok(());
        }
        if matches!(op, 0 | 1) {
            s.guard.admit(&e)?;
        }
        if matches!(op, 8 | 14..=16) {
            use crate::stem_control::QuickMix;
            let mut mix = control
                .as_ref()
                .ok_or("Load a track on the source deck.")?
                .mix();
            match op {
                14 => mix = mix.quick(QuickMix::Acapella),
                15 => mix = mix.quick(QuickMix::Instrumental),
                16 => mix = mix.quick(QuickMix::Original),
                _ => mix.enabled = !mix.enabled,
            }
            return e.set_stem_mix(id, mix);
        }
        if s.job.is_some() || s.on_load.busy() {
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
        if matches!(op, 0 | 9)
            && control
                .as_ref()
                .and_then(|c| c.audio.get())
                .is_some_and(|a| a.failed())
        {
            return Err(READ_ERROR.into());
        }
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
        let mut pin = None;
        if matches!(op, queue::PIN | queue::RELEASE) {
            if d.get_scope_index() != 1 {
                return Err("Select an open playlist first.".into());
            }
            pin = Some(self.open_mix_identity()?.0);
        }
        if op == queue::RELEASE_SAVED {
            pin = Some(
                *s.pins
                    .get(d.get_pin_index() as usize)
                    .ok_or("Select a playlist pin.")?,
            );
        }
        let library_path = self.assistant_library.borrow().clone();
        if matches!(op, 1 | queue::CHECK | queue::PIN) {
            sources = self.batch_sources(d.get_scope_index(), op == queue::PIN)?;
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
                    library_path,
                    pin,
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
                matches!(op, 0 | 1).then_some(&mut state.on_load.worker),
            )?,
        };
        if matches!(op, 0 | 3) {
            state.batch = None;
            d.set_queue_rows(Default::default());
            d.set_matching(0);
            d.set_queue_page(0);
            d.set_queue_pages(1);
        }
        if let Some(batch) = &job.batch {
            d.set_queue_view(true);
            d.set_filter_index(0);
            d.set_queue_page(0);
            batch.paint(&d, true);
            state.batch = Some(batch.clone());
        }
        d.set_operation(op);
        d.set_remaining(job.remaining(0));
        state.guard.cancelled = None;
        state.guard.manual = matches!(op, 0 | 1).then(|| Rc::downgrade(&self.engine.borrow()));
        state.job = Some(job);
        d.set_progress(0);
        Ok(())
    }
    pub(super) fn poll_stems(&self) {
        self.poll_stem_mode();
        self.check_stem_pressure();
        self.poll_stem_probe();
        self.collect_stem_jobs();
        self.refresh_stem_bars();
    }
    fn collect_stem_jobs(&self) {
        self.engine.borrow().release_failed_stems();
        {
            let mut s = self.stems.borrow_mut();
            let eligible = s.probe.allows_on_load(&self.engine.borrow(), s.policy.mode);
            let allow_demand = s.probe.allows_demand(&self.engine.borrow(), s.policy.mode);
            let loaded =
                s.job.is_none() && s.policy.mode != StemMode::Off && s.preload.poll(self, eligible);
            let dispatch = s.job.is_none() && !s.probe.busy() && !s.guard.pressure;
            let State {
                on_load, preload, ..
            } = &mut *s;
            let changed = on_load.poll(self, preload, eligible, dispatch, allow_demand);
            if s.job.is_none() {
                if !s.open {
                    return;
                }
                if loaded || changed {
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
        if s.open
            && d.get_ready()
            && control
                .as_ref()
                .and_then(|c| c.audio.get())
                .is_some_and(|a| a.failed())
        {
            // Refresh once even if a playlist is still preparing. Continue
            // collecting that job on the next poll.
            drop(s);
            self.refresh_stems();
            return;
        }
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
        if j.generation != self.library_generation.get() {
            j.cancel.store(true, Ordering::Release);
        }
        if let Some(q) = &j.batch {
            if s.open {
                q.paint(&d, false);
            }
        }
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
        if let Some(q) = &j.batch {
            if reply.is_err() || j.cancel.load(Ordering::Acquire) {
                q.stop();
            }
            if s.open && j.generation == self.library_generation.get() {
                q.paint(&d, true);
            }
        }
        let reply =
            if matches!(j.op, 0 | 1 | 5 | 9 | queue::CHECK) && j.cancel.load(Ordering::Acquire) {
                Err(s.guard.cancelled.unwrap_or("Cancelled").into())
            } else {
                reply
            };
        let stale = j.generation != self.library_generation.get()
            || (s.policy.mode == StemMode::Off && matches!(j.op, 0 | 4 | 5 | 9))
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
            s.preload.finish(index, &reply);
        }
        s.job = None;
        s.guard.cancelled = None;
        s.guard.manual = None;
        let detached = std::mem::take(&mut s.detached);
        if detached || stale {
            s.batch = None;
        }
        if stale {
            drop(s);
            self.refresh_stems();
            return;
        }
        // A foreground request may take over an indexed preload. Publish
        // the audio first and fetch capacity and playlist pins separately.
        let refresh_inventory = s.open
            && reply
                .as_ref()
                .is_ok_and(|r| r.audio.is_some() && r.usage.is_none() && r.pins.is_none());
        match reply {
            Ok(r) => {
                if let Some(ratio) = r.ratio {
                    s.ratio = Some(ratio);
                }
                if let Some((count, bytes)) = r.usage {
                    s.capacity = r.capacity;
                    let mut value = format!("{count} · {:.1} MiB", bytes as f64 / 1048576.);
                    if let Some(cap) = r.capacity {
                        value.push_str(&format!(" / {} MiB", cap.budget >> 20));
                        if let Some(free) = cap.free {
                            value.push_str(&format!(" · {} MiB free", free >> 20));
                        }
                    }
                    d.set_usage(value.into());
                }
                if let Some(keys) = r.pins {
                    s.pins = keys;
                    d.set_pin_names(slint::ModelRc::new(VecModel::from(
                        s.pins
                            .iter()
                            .map(|id| slint::SharedString::from(format!("#{id}")))
                            .collect::<Vec<_>>(),
                    )));
                    d.set_pin_index(0);
                }
                let mut message = r.message;
                if s.policy.mode == StemMode::Prepared && message.starts_with(worker::CACHE_MISS) {
                    message.replace_range(..worker::CACHE_MISS.len(), "Not prepared");
                }
                if let Some(c) = control {
                    if let Some(audio) = r.audio {
                        c.install(audio);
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
        let open = s.open;
        drop(s);
        if open {
            self.batch_preview(&d, detached);
            if detached {
                d.set_status(format!("Previous selection · {}", d.get_status()).into());
            }
        }
        if refresh_inventory {
            self.stem_action(6);
        } else {
            self.refresh_stems();
        }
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

    #[cfg(feature = "ml-import")]
    #[test]
    fn demand_waits_for_current_audio_and_revokes_late_commands() {
        if isolated_cache("demand_waits_for_current_audio_and_revokes_late_commands") {
            super::demand::exercise();
        }
    }

    #[test]
    fn on_load_progress_is_position_bound_and_revoked_before_a_late_reply() {
        if isolated_cache("on_load_progress_is_position_bound_and_revoked_before_a_late_reply") {
            super::on_load::exercise();
        }
    }

    #[test]
    fn stem_probe_missing_backend_cancel_and_device_invalidation() {
        if !isolated_cache("stem_probe_missing_backend_cancel_and_device_invalidation") {
            return;
        }
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _out) = rodio::mixer::mixer(4, 48000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 4, 48000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let d = ui.global::<StemDialog>();
        for mode in [1, 2] {
            d.invoke_choose_mode(mode);
            d.invoke_check_device();
            assert_eq!(d.get_probe_status(), 0);
        }
        for mode in [0, 3, 4] {
            d.invoke_choose_mode(mode);
            d.invoke_check_device();
            assert_eq!(d.get_probe_status(), 1);
            for op in [0, 1] {
                assert_eq!(
                    c.start_stem_action(op).unwrap_err(),
                    "Wait for the running stem job."
                );
            }
            wait(&c, || d.get_probe_status() != 1);
            assert_eq!(d.get_probe_status(), 2);
            assert_eq!(d.get_probe_key().len(), 64);
            assert!(d.get_probe_details().contains("48000 Hz / ?"));
            assert!(c.stems.borrow().job.is_none());
        }
        engine.set_extra_mode(true);
        c.poll_stems();
        assert_eq!(d.get_probe_status(), 9);
        assert!(d.get_probe_key().is_empty());
        d.invoke_check_device();
        d.invoke_check_device();
        assert_eq!(d.get_probe_status(), 0);
        d.invoke_check_device();
        assert_eq!(d.get_probe_status(), 1);
        wait(&c, || !c.stems.borrow().probe.busy());
        assert_eq!(d.get_probe_status(), 2);
        d.invoke_check_device();
        d.invoke_choose_mode(2);
        wait(&c, || !c.stems.borrow().probe.busy());
        assert!(d.get_probe_key().is_empty());
        d.invoke_choose_mode(0);
        d.invoke_check_device();
        engine.inject_output_failure();
        c.poll_stems();
        assert_eq!(d.get_probe_status(), 9);
        wait(&c, || !c.stems.borrow().probe.busy());
        assert!(d.get_probe_key().is_empty());
    }

    #[test]
    fn stem_mode_restores_safety_settings_and_rejects_late_actions() {
        if !isolated_cache("stem_mode_restores_safety_settings_and_rejects_late_actions") {
            return;
        }
        let cache = cache_directory().unwrap();
        let db = cache.join("modes.sqlite3");
        let file = crate::test_support::wav_file(8100, 4800);
        let path = file.path().canonicalize().unwrap();
        crate::portable_set::fixture_frames(&cache, &path, 4410);
        i_slint_backend_testing::init_no_event_loop();
        for (initial, selected) in [(0, 2), (2, 1), (1, 3), (3, 4), (4, 0)] {
            let ui = AppWindow::new().unwrap();
            let (mixer, _output) = rodio::mixer::mixer(2, 48_000);
            let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
            let c =
                AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
            let d = ui.global::<StemDialog>();
            c.restore_library(Ok(db.clone()), vec![]);
            assert!(d.get_mode_pending());
            d.invoke_choose_mode(0);
            assert_eq!(d.get_mode_index(), 1);
            crate::controller::tests::finish_storage(&c);
            assert_eq!(d.get_mode_index(), initial);
            assert!(!d.get_mode_pending() && !d.get_mode_unsaved());
            engine.load_a(&path).unwrap();
            engine.load_b(&path).unwrap();
            c.poll_stems();
            if initial == 1 {
                assert_eq!(d.get_left_stems().phase, StemPhase::Disabled);
                assert!(engine
                    .stem_control(DeckId::A)
                    .unwrap()
                    .audio
                    .get()
                    .is_none());
            } else {
                wait(&c, || {
                    d.get_left_stems().phase == StemPhase::Ready
                        && d.get_right_stems().phase == StemPhase::Ready
                });
                for i in [0, 1] {
                    d.invoke_deck_action(i, 0);
                }
                assert!(d.get_left_stems().edited && d.get_right_stems().edited);
            }
            let delayed = (selected == 2).then(|| {
                let (tx, rx) = mpsc::channel();
                c.stems.borrow_mut().job = Some(Job {
                    batch: None,
                    rx,
                    cancel: Default::default(),
                    percent: Default::default(),
                    owner: Arc::downgrade(&engine.stem_control(DeckId::A).unwrap()),
                    generation: c.library_generation.get(),
                    op: 5,
                    started: Instant::now(),
                    estimate: None,
                });
                tx
            });
            d.invoke_choose_mode(selected);
            if let Some(tx) = delayed {
                tx.send(Ok(Reply {
                    strips: Some([Strip::default(); 4]),
                    ..Default::default()
                }))
                .unwrap();
                c.poll_stems();
                assert!(engine.stem_control(DeckId::A).unwrap().mix().strips[0].mute);
            }
            wait(&c, || !d.get_mode_pending());
            assert_eq!(d.get_mode_index(), selected);
            assert!(!d.get_mode_unsaved());
            d.invoke_choose_mode(99);
            assert_eq!(d.get_mode_index(), selected);
            if selected == 1 || selected == 2 {
                d.invoke_action(0);
                d.invoke_action(1);
                assert!(c.stems.borrow().job.is_none());
            }
            if selected == 1 {
                for i in [0, 1] {
                    d.invoke_deck_action(i, 0);
                    d.invoke_deck_action(i, 7);
                    let ctl = engine.stem_control(deck(i)).unwrap();
                    assert!(!ctl.mix().enabled && !ctl.cued());
                }
                d.invoke_adjust(0, 3, 1);
                d.invoke_action(14);
                assert!(!engine.stem_control(DeckId::A).unwrap().mix().enabled);
            } else {
                wait(&c, || d.get_left_stems().phase == StemPhase::Ready);
            }
            c.close_library().unwrap();
        }
        let connection = rusqlite::Connection::open(&db).unwrap();
        connection
            .execute(
                "UPDATE library_meta SET value='unknown' WHERE key='stem_mode_v1'",
                [],
            )
            .unwrap();
        connection.execute_batch("CREATE TRIGGER reject_mode BEFORE INSERT ON library_meta WHEN NEW.key='stem_mode_v1' BEGIN SELECT RAISE(ABORT,'write failure'); END;").unwrap();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(2, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
        let c = AudioController::wire(&ui, engine, Arc::new(|| None), Arc::new(|| None));
        let d = ui.global::<StemDialog>();
        c.restore_library(Ok(db.clone()), vec![]);
        crate::controller::tests::finish_storage(&c);
        assert!(d.get_mode_unsaved());
        assert_eq!(d.get_mode_index(), 1);
        d.invoke_choose_mode(2);
        wait(&c, || !d.get_mode_pending());
        assert!(d.get_mode_unsaved());
        assert_eq!(d.get_mode_index(), 2);
        connection
            .execute_batch("DROP TRIGGER reject_mode")
            .unwrap();
        d.invoke_choose_mode(2);
        wait(&c, || !d.get_mode_pending());
        assert!(!d.get_mode_unsaved());
        c.close_library().unwrap();
    }

    #[test]
    fn stem_mode_change_during_lookup_allows_new_cache_hit() {
        if !isolated_cache("stem_mode_change_during_lookup_allows_new_cache_hit") {
            return;
        }
        let cache = cache_directory().unwrap();
        let file = crate::test_support::wav_file(8100, 4800);
        let path = file.path().canonicalize().unwrap();
        crate::portable_set::fixture_frames(&cache, &path, 4410);
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(2, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let d = ui.global::<StemDialog>();
        engine.load_a(&path).unwrap();
        c.poll_stems();
        d.invoke_open_editor();
        assert_eq!(c.stems.borrow().job.as_ref().unwrap().op, 9);
        d.invoke_choose_mode(2);
        wait(&c, || d.get_left_stems().phase == StemPhase::Ready);
        assert!(d.get_ready());
    }

    #[test]
    fn stem_mode_fails_closed_before_storage_starts_and_reports_failed_close() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(2, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
        let c = AudioController::wire(&ui, engine, Arc::new(|| None), Arc::new(|| None));
        let d = ui.global::<StemDialog>();
        c.restore_library(Err("path unavailable".into()), vec![]);
        assert!(d.get_mode_unsaved() && !d.get_mode_pending());
        assert_eq!(d.get_mode_index(), 1);
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("mode.sqlite3");
        c.restore_library(Ok(db.clone()), vec![]);
        crate::controller::tests::finish_storage(&c);
        let connection = rusqlite::Connection::open(db).unwrap();
        connection.execute_batch("CREATE TRIGGER reject_mode BEFORE INSERT ON library_meta WHEN NEW.key='stem_mode_v1' BEGIN SELECT RAISE(ABORT,'write failure'); END;").unwrap();
        d.invoke_choose_mode(1);
        assert!(d.get_mode_pending());
        assert!(c.close_library().unwrap_err().contains("Stem mode"));
    }

    #[test]
    fn stem_pads_denon_banks_shift_velocity_and_return() {
        if !isolated_cache("stem_pads_denon_banks_shift_velocity_and_return") {
            return;
        }
        use crate::mc4000::{apply, apply_mapped, decode, feedback_messages, Command};
        i_slint_backend_testing::init_no_event_loop();
        let cache = cache_directory().unwrap();
        let file = crate::test_support::wav_file(8100, 4800);
        let path = file.path().canonicalize().unwrap();
        crate::portable_set::fixture_frames(&cache, &path, 4410);
        let ui = AppWindow::new().unwrap();
        let (mixer, _out) = rodio::mixer::mixer(2, 48000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        c.storage_ready.set(true);
        c.library.borrow_mut().insert([path.clone()]);
        c.library
            .borrow_mut()
            .set_hot_cue(
                &path,
                0,
                Some(
                    crate::hot_cues::HotCue::new(Duration::from_millis(10), "Cue".into(), 0x336699)
                        .unwrap(),
                ),
            )
            .unwrap();
        engine.load_a(&path).unwrap();
        engine.load_b(&path).unwrap();
        let d = ui.global::<StemDialog>();
        let midi = |bytes: [u8; 3]| apply(&ui, decode(&bytes).unwrap());
        d.invoke_toggle_mc(0);
        assert!(!d.get_mc_left());
        ui.set_mc4000_connected(true);
        ui.set_audio_enabled(true);
        c.poll_stems();
        d.invoke_toggle_mc(0);
        assert!(d.get_mc_left() && !d.get_mc_right());
        assert_eq!(
            &feedback_messages(&ui)[5..9],
            &[[0x94, 20, 1], [0x94, 21, 0], [0x94, 22, 0], [0x94, 23, 0]]
        );
        midi([0x94, 20, 100]);
        wait(&c, || {
            d.get_left_stems().phase == StemPhase::Ready
                && d.get_right_stems().phase == StemPhase::Ready
        });
        midi([0x94, 20, 127]);
        assert!(!d.get_left_stems().edited, "held while loading");
        midi([0x84, 20, 64]);
        ui.invoke_pad_mode(1, true, false);
        d.invoke_toggle_mc(1);
        assert!(d.get_mc_right());
        for side in [0u8, 1] {
            let channel = 0x94 + side;
            let base = 5 + 9 * side as usize;
            for (slot, velocity) in [1, 64, 126, 127].into_iter().enumerate() {
                let note = 20 + slot as u8;
                let before = feedback_messages(&ui);
                assert_eq!(before[base + slot], [channel, note, 1]);
                midi([channel, note, velocity]);
                midi([channel, note, 127]);
                let after = feedback_messages(&ui);
                assert_eq!(after[base + slot], [channel, note, 2]);
                assert_eq!(after[5 + 9 * (1 - side as usize) + slot][2], 1);
                midi([channel, note, 0]);
                midi([channel, note, 127]);
                midi([channel - 16, note, 111]);
                assert_eq!(feedback_messages(&ui)[base + slot][2], 1);
            }
            midi([0x9f, 50, 127]);
            midi([channel, 28, 127]);
            midi([channel, 20, 1]);
            midi([channel, 28, 0]);
            midi([0x8f, 50, 0]);
            midi([channel, 20, 127]);
            midi([channel - 16, 20, 0]);
            assert_eq!(feedback_messages(&ui)[base][2], 1);
            assert!(c.library.borrow().hot_cues(&path).slots()[0].is_some());
        }
        assert!(!engine.snapshot(DeckId::A).playing && !engine.snapshot(DeckId::B).playing);
        assert!(c.hot_cue_holds.borrow().iter().all(Option::is_none));
        assert!((0..4).all(|slot| !engine.sampler().active(slot)));
        d.invoke_deck_action(1, 7);
        let leds = feedback_messages(&ui);
        assert_eq!(
            &leds[14..18],
            &[[0x95, 20, 3], [0x95, 21, 2], [0x95, 22, 2], [0x95, 23, 2]]
        );
        assert_eq!(&leds[30..32], &[[0x9a, 127, 2], [0x9b, 127, 2]]);
        d.invoke_deck_action(1, 4);
        d.invoke_toggle_mc(1);
        assert!(ui.get_right_pad_sampler());
        assert_eq!(feedback_messages(&ui)[31], [0x9b, 127, 3]);
        // A generic controller's Hot Cue must not become a Denon stem event.
        apply_mapped(&ui, Command::DeckPadVelocity(0, 0, 99));
        assert!(engine.snapshot(DeckId::A).playing);
        apply_mapped(&ui, Command::HotCue(0, 0, false, false));
        assert!(!engine.snapshot(DeckId::A).playing && !d.get_left_stems().edited);
        apply_mapped(&ui, Command::PadMode(0, true));
        apply_mapped(&ui, Command::PadMode(0, false));
        assert!(d.get_mc_left());
        d.invoke_toggle_mc(0);
        apply_mapped(&ui, Command::HotCue(0, 0, true, false));
        d.invoke_toggle_mc(0);
        assert!(engine.snapshot(DeckId::A).playing);
        apply_mapped(&ui, Command::HotCue(0, 0, false, false));
        assert!(!engine.snapshot(DeckId::A).playing);
        let old = Instant::now() - Duration::from_secs(1);
        c.with_midi_time(old, || midi([0x9a, 127, 127]));
        apply_mapped(&ui, Command::PadMode(0, false));
        midi([0x9a, 127, 127]);
        midi([0x8a, 127, 0]);
        assert!(d.get_mc_left());
        let press = Instant::now();
        let hit = Instant::now();
        std::thread::sleep(Duration::from_millis(1));
        c.with_midi_time(press, || midi([0x9a, 127, 127]));
        c.with_midi_time(hit, || midi([0x94, 20, 127]));
        assert!(!d.get_mc_left() && engine.snapshot(DeckId::A).playing);
        midi([0x9a, 127, 0]);
        midi([0x94, 20, 0]);
        d.invoke_toggle_mc(0);
        // A guarded Denon note cannot own a mapped cue on the same slot.
        midi([0x94, 20, 127]);
        d.invoke_toggle_mc(0);
        apply_mapped(&ui, Command::HotCue(0, 0, true, false));
        d.invoke_toggle_mc(0);
        assert!(engine.snapshot(DeckId::A).playing);
        midi([0x94, 20, 0]);
        d.invoke_toggle_mc(0);
        midi([0x94, 20, 127]);
        midi([0x94, 20, 0]);
        assert!(engine.snapshot(DeckId::A).playing);
        apply_mapped(&ui, Command::HotCue(0, 0, false, false));
        assert!(!engine.snapshot(DeckId::A).playing);
        d.invoke_toggle_mc(0);
        d.invoke_deck_action(0, 4);
        // Return with pad down: no new cue, delete, or sample before release.
        midi([0x94, 20, 122]);
        d.invoke_toggle_mc(0);
        assert!(!d.get_mc_left());
        midi([0x94, 20, 127]);
        midi([0x94, 28, 127]);
        midi([0x94, 20, 0]);
        midi([0x94, 28, 0]);
        assert!(!engine.snapshot(DeckId::A).playing);
        assert!(c.library.borrow().hot_cues(&path).slots()[0].is_some());
        midi([0x94, 20, 127]);
        assert!(engine.snapshot(DeckId::A).playing);
        d.invoke_toggle_mc(0);
        assert!(!engine.snapshot(DeckId::A).playing);
        midi([0x94, 20, 127]);
        assert_eq!(d.get_left_stems().vocals, StemLane::Muted);
        midi([0x84, 20, 0]);
        midi([0x94, 20, 50]);
        c.mc4000_release_holds();
        c.mc4000_release_holds();
        assert!(!d.get_mc_left() && !ui.get_right_pad_sampler());
        midi([0x94, 20, 127]);
        assert!(!engine.snapshot(DeckId::A).playing);
        midi([0x84, 20, 127]);
        midi([0x94, 20, 127]);
        assert!(engine.snapshot(DeckId::A).playing);
        midi([0x84, 20, 0]);
        assert!(!engine.snapshot(DeckId::A).playing);
    }

    #[test]
    fn deck_bar_keyboard_mouse_status_and_translation_without_hardware() {
        use i_slint_backend_testing::ElementHandle;
        use slint::platform::{Key, WindowEvent};
        if !isolated_cache("deck_bar_keyboard_mouse_status_and_translation_without_hardware") {
            return;
        }
        let cache = cache_directory().unwrap();
        let files = [
            crate::test_support::wav_file(8100, 4800),
            crate::test_support::wav_file(8200, 4800),
        ];
        let paths = files.each_ref().map(|f| f.path().canonicalize().unwrap());
        for path in &paths {
            crate::portable_set::fixture_frames(&cache, path, 4410);
        }
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(2, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        ui.show().unwrap();
        ui.window().set_size(slint::LogicalSize::new(850., 600.));
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        let d = ui.global::<StemDialog>();
        engine.load_a(&paths[0]).unwrap();
        engine.load_b(&paths[1]).unwrap();
        c.poll_stems();
        assert_eq!(d.get_left_stems().phase, StemPhase::Checking);
        d.invoke_deck_action(0, 6);
        wait(&c, || d.get_right_stems().phase == StemPhase::Ready);
        assert_eq!(d.get_left_stems().phase, StemPhase::Cancelled);
        engine.load_a(&paths[0]).unwrap();
        wait(&c, || d.get_left_stems().phase == StemPhase::Ready);
        let key = |k: Key, shift: bool| {
            let press = |key: Key| {
                ui.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: key.into() })
            };
            let release = |key: Key| {
                ui.window()
                    .dispatch_event(WindowEvent::KeyReleased { text: key.into() })
            };
            if shift {
                press(Key::Shift)
            }
            press(k);
            ui.window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text: k.into() });
            release(k);
            if shift {
                release(Key::Shift)
            }
        };
        let button = |label: &str| {
            let mut matches = ElementHandle::find_by_accessible_label(&ui, label);
            let b = matches.next().unwrap_or_else(|| panic!("missing {label}"));
            assert!(matches.next().is_none(), "{label}");
            b
        };
        for layout in [
            crate::LayoutMode::Classic,
            crate::LayoutMode::Modern,
            crate::LayoutMode::Performance,
            crate::LayoutMode::Fluid,
        ] {
            ui.set_view_mode(layout);
            for (locale, deck_name, names) in [
                (
                    "x-drdj-de",
                    "Deck",
                    ["Gesang", "Schlagzeug", "Bass", "Übrige"],
                ),
                ("x-drdj-es", "Mesa", ["Voz", "Batería", "Bajo", "Otros"]),
                ("x-drdj-en", "Deck", ["Vocals", "Drums", "Bass", "Other"]),
            ] {
                slint::select_bundled_translation(locale).unwrap();
                let mut right = 0.;
                for side in ["A", "B"] {
                    for name in names.into_iter().chain(["Original"]) {
                        let label = format!("{deck_name} {side} · {name}");
                        let b = button(&label);
                        let pos = b.absolute_position();
                        let size = b.size();
                        assert!(
                            pos.x >= right - 0.5
                                && pos.y >= 0.
                                && pos.y + size.height <= 601.
                                && size.width >= 24.
                                && size.height >= 26.
                                && pos.x + size.width <= 851.,
                            "{label} {pos:?} {size:?} {right}"
                        );
                        right = pos.x + size.width;
                    }
                }
            }
            ui.invoke_focus_library_tracks();
            for k in [Key::F5, Key::F6, Key::F7, Key::F8] {
                key(k, false);
            }
            let left = d.get_left_stems();
            assert_eq!(
                [left.vocals, left.drums, left.bass, left.other],
                [StemLane::Muted; 4]
            );
            assert!(left.edited && !d.get_right_stems().edited);
            key(Key::F9, false);
            assert!(!d.get_left_stems().edited);
            key(Key::F6, true);
            assert_eq!(d.get_right_stems().drums, StemLane::Muted);
            assert!(!d.get_left_stems().edited);
            key(Key::F9, true);
            button("Deck A · Vocals").mock_single_click(slint::platform::PointerEventButton::Left);
            assert_eq!(d.get_left_stems().vocals, StemLane::Muted);
            assert_eq!(d.get_left_stems().drums, StemLane::On);
            button("Deck A · Original").invoke_accessible_default_action();
            assert!(!d.get_left_stems().edited);
        }
        ui.set_view_mode(crate::LayoutMode::Classic);
        for tab in [2, 3, 4] {
            ui.set_library_tab(tab);
            assert!(button("Track library area").size().height >= 245.);
        }
        ui.set_library_tab(0);
        ui.set_view_mode(crate::LayoutMode::Fluid);
        ui.window().set_size(slint::LogicalSize::new(1366., 900.));
        ui.set_four_decks(true);
        slint::platform::update_timers_and_animations();
        let strip = button("Deck A · Vocals");
        let library = button("Track library area");
        let rail = ElementHandle::find_by_accessible_label(&ui, "Crossfader")
            .find(|b| b.size().width >= 279. && b.size().height >= 31.)
            .expect("four-deck crossfader");
        assert!(
            rail.absolute_position().y + rail.size().height <= library.absolute_position().y
                && library.absolute_position().y + library.size().height
                    <= strip.absolute_position().y,
            "crossfader at {:?}, stem controls at {:?}",
            rail.absolute_position(),
            strip.absolute_position()
        );
        ui.set_four_decks(false);
        d.invoke_deck_action(1, 5);
        wait(&c, || c.stems.borrow().job.is_none());
        assert_eq!(d.get_deck(), 1);
        d.invoke_action(14);
        assert_eq!(d.get_right_stems().vocals, StemLane::Solo);
        key(Key::F9, true);
        assert!(d.get_right_stems().edited, "mixer blocks deck shortcuts");
        d.invoke_dismiss();
        ui.invoke_focus_library_tracks();
        key(Key::F5, true);
        // F9 bypassed B's drum mute without destroying it. Clearing
        // the final solo must restore exactly that previous mix.
        assert!(d.get_right_stems().edited);
        assert_eq!(d.get_right_stems().vocals, StemLane::On);
        assert_eq!(d.get_right_stems().drums, StemLane::Muted);
        d.invoke_deck_action(1, 5);
        wait(&c, || c.stems.borrow().job.is_none());
        d.invoke_action(15);
        assert_eq!(d.get_right_stems().vocals, StemLane::Muted);
        assert_eq!(d.get_right_stems().bass, StemLane::Solo);
        d.invoke_action(16);
        d.invoke_dismiss();
        assert!(!d.get_right_stems().edited);

        // A foreground request stays bound to its renderer, even with the editor closed.
        let missing = crate::test_support::wav_file(8300, 4800);
        engine.load_a(missing.path()).unwrap();
        d.invoke_deck_action(0, 0);
        assert!(!engine.stem_control(DeckId::A).unwrap().active());
        c.poll_stems();
        wait(&c, || d.get_left_stems().phase == StemPhase::Unavailable);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        c.stems.borrow_mut().job = Some(Job {
            batch: None,
            rx,
            cancel: cancel.clone(),
            percent: Arc::new(AtomicU8::new(42)),
            owner: Arc::downgrade(&engine.stem_control(DeckId::A).unwrap()),
            generation: c.library_generation.get(),
            op: 0,
            started: Instant::now(),
            estimate: None,
        });
        c.stems.borrow_mut().deck = 0;
        c.poll_stems();
        assert_eq!(d.get_left_stems().progress, 42);
        assert_eq!(d.get_left_stems().phase, StemPhase::Preparing);
        d.invoke_deck_action(1, 6);
        assert!(!cancel.load(Ordering::Acquire));
        let failure = "Prepared stems unavailable (cache). New extraction needs the ml-import build, local ONNX Runtime and four Spleeter models.";
        tx.send(Err(failure.into())).unwrap();
        c.poll_stems();
        assert_eq!(d.get_left_stems().phase, StemPhase::Error);
        assert_eq!(d.get_left_stems().reason.as_str(), failure);
        d.invoke_deck_action(0, 5);
        assert_eq!(d.get_status().as_str(), failure);
        assert!(!d.get_busy());
        crate::message_text::wire(&ui);
        for (locale, prefix) in [
            ("de", "Keine vorbereiteten Stems"),
            ("es", "No hay stems preparados"),
        ] {
            let text = ui
                .global::<crate::MessageText>()
                .invoke_lookup(d.get_status(), locale.into());
            assert!(
                text.starts_with(prefix) && text.contains("(cache)"),
                "{text}"
            );
        }
        d.invoke_dismiss();
        let multi = crate::test_support::wav_samples(&vec![4096; 4800 * 4], 48000, 4);
        engine.load_a(multi.path()).unwrap();
        let audio = engine
            .stem_control(DeckId::B)
            .unwrap()
            .audio
            .get()
            .unwrap()
            .clone();
        assert!(engine
            .stem_control(DeckId::A)
            .unwrap()
            .audio
            .set(audio)
            .is_ok());
        c.poll_stems();
        assert_eq!(d.get_left_stems().phase, StemPhase::Error);
        d.invoke_deck_action(0, 5);
        assert!(!d.get_ready());
        assert_eq!(d.get_status().as_str(), CHANNEL_ERROR);
        d.set_status("Stem cache cleared.".into());
        c.refresh_stems();
        assert_eq!(d.get_status().as_str(), "Stem cache cleared.");
        assert!(!d.get_ready());
        d.invoke_dismiss();
        assert!(engine.eject(DeckId::A));
        c.poll_stems();
        assert_eq!(d.get_left_stems().phase, StemPhase::Empty);
        assert_eq!(d.get_right_stems().phase, StemPhase::Ready);
    }

    #[test]
    fn prepared_window_migrates_rebuilds_and_preloads_both_decks_offline() {
        if !isolated_cache("prepared_window_migrates_rebuilds_and_preloads_both_decks_offline") {
            return;
        }
        let cache = cache_directory().unwrap();
        let db = cache.join("preload.sqlite3");
        let files = [
            crate::test_support::wav_file(8100, 4800),
            crate::test_support::wav_file(8200, 4800),
        ];
        let paths = files.each_ref().map(|f| f.path().canonicalize().unwrap());
        let (worker, library) = open_catalog("preload.sqlite3", paths.clone());
        drop(library);
        worker.close(None).unwrap();
        let sql = |query: &str| {
            rusqlite::Connection::open(&db)
                .unwrap()
                .execute_batch(query)
                .unwrap()
        };
        sql("DROP TABLE stem_page_indexes;PRAGMA user_version=50;");
        let (worker, library) = load_catalog("preload.sqlite3");
        let lookup = |path: &Path| {
            let media_sha256 = Sha256::digest(fs::read(path).unwrap()).into();
            let reply = worker::Work {
                library_path: Some(db.clone()),
                pin: None,
                op: 9,
                sources: vec![Source::new(&library, path.to_path_buf(), 0.1)],
                loaded: None,
                stamp: Some(crate::stem_control::DeckSource {
                    stamp: crate::stem_control::disk_stamp(path).unwrap(),
                    media_sha256,
                }),
                preset: None,
                picker: None,
            }
            .run(&Arc::default(), &AtomicU8::default(), None)
            .unwrap();
            assert!(reply.bound, "{}", reply.message);
            assert_eq!(reply.audio.unwrap().frames(), 4410);
            reply.message.contains("verified pages")
        };
        for path in &paths {
            crate::portable_set::fixture_frames(&cache, path, 4410);
            assert!(!lookup(path));
            assert!(lookup(path));
        }
        sql("UPDATE stem_page_indexes SET data=x'ff';");
        for path in &paths {
            assert!(!lookup(path));
            assert!(lookup(path));
        }
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48_000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        *c.library.borrow_mut() = library;
        *c.assistant_library.borrow_mut() = Some(db);
        let pause = worker.pause_storage(true);
        engine.load_a(&paths[0]).unwrap();
        engine.load_b(&paths[1]).unwrap();
        wait(&c, || {
            [DeckId::A, DeckId::B]
                .iter()
                .all(|&id| engine.stem_control(id).unwrap().audio.get().is_some())
        });
        drop(pause);
        // The dialog takes over A's in-flight indexed preload and must
        // still update capacity and pins after publishing the audio.
        engine.load_a(&paths[1]).unwrap();
        c.poll_stems();
        ui.global::<StemDialog>().invoke_open_editor();
        wait(&c, || c.stems.borrow().job.is_none());
        assert!(engine
            .stem_control(DeckId::A)
            .unwrap()
            .audio
            .get()
            .is_some());
        assert!(c.stems.borrow().capacity.is_some());
        worker.close(None).unwrap();
    }

    #[test]
    fn prep_queue_order_filter_relocation_twenty_offline_tracks() {
        if !isolated_cache("prep_queue_order_filter_relocation_twenty_offline_tracks") {
            return;
        }
        const REOPEN: &str = "DRDJ_H106_REOPEN";
        if std::env::var_os(REOPEN).is_some() {
            // Run in a fresh process. Cache data are the only shared state.
            let root = cache_directory().unwrap();
            assert!(std::env::var_os("DRDJ_STEM_MODELS").is_none());
            assert!(std::env::var_os("DRDJ_ORT_LIBRARY").is_none());
            for i in 0..20 {
                let hit = PreparedStems::prepare(
                    &root.join(format!("copy-{i}.wav")),
                    || false,
                    |_| panic!("unexpected extraction"),
                )
                .unwrap();
                assert_eq!(hit.frame_count(), 4410);
            }
            return;
        }
        let (worker, mut library) = load_catalog("twenty.sqlite3");
        let tracks: Vec<_> = (0..20)
            .map(|i| crate::test_support::wav_file(8100 + i, 4800))
            .collect();
        let paths: Vec<_> = tracks
            .iter()
            .map(|t| t.path().canonicalize().unwrap())
            .collect();
        assert_eq!(library.insert(paths.clone()), 20);
        worker.save_delta(library.changes()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Saved(Ok(()))
        ));
        for path in &paths {
            package(path, 4410);
        }
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(1, 48000);
        let c = AudioController::wire(
            &ui,
            Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48000)),
            Arc::new(|| None),
            Arc::new(|| None),
        );
        for path in &paths {
            let id = library.track_id_for_path(path).unwrap();
            c.analysis_marks.borrow_mut().insert(id, path.clone());
        }
        *c.library.borrow_mut() = library;
        let d = ui.global::<StemDialog>();
        let done = || c.stems.borrow().job.is_none();
        d.invoke_open_editor();
        wait(&c, done);
        assert_eq!(d.get_marked(), 20);
        let gate = worker.pause_storage(false);
        d.invoke_action(1);
        wait_for_queue(&worker, StemQueueEvent::Enqueued);
        d.invoke_queue_control(1, 0);
        d.invoke_queue_control(2, 19);
        assert!(d.get_paused());
        drop(gate);
        wait(&c, || {
            d.get_queue_rows()
                .row_data(0)
                .is_some_and(|r| r.status == 100)
        });
        assert!(d.get_busy());
        assert!(d.get_progress() > 0 && d.get_progress() < 100);
        d.set_filter_index(4);
        d.invoke_queue_control(3, 0);
        assert_eq!(d.get_matching(), 19);
        let gate = worker.pause_storage(false);
        d.invoke_queue_control(1, 0);
        wait_for_queue(&worker, StemQueueEvent::Enqueued);
        d.set_filter_index(5);
        d.invoke_queue_control(3, 0);
        assert_eq!(d.get_queue_rows().row_data(0).unwrap().index, 19);
        drop(gate);
        wait(&c, done);
        assert_eq!(d.get_progress(), 100);
        assert!(
            d.get_status().starts_with("20/20 prepared"),
            "{}",
            d.get_status()
        );
        d.set_filter_index(1);
        d.invoke_queue_control(3, 0);
        assert_eq!(d.get_matching(), 20);
        assert_eq!(d.get_queue_pages(), 4);
        for path in &paths {
            assert!(verified(&c.library.borrow(), path).is_some());
        }
        for (i, path) in paths.iter().enumerate() {
            fs::copy(
                path,
                cache_directory().unwrap().join(format!("copy-{i}.wav")),
            )
            .unwrap();
        }
        let reopened=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact","controller::stem_mixer::tests::prep_queue_order_filter_relocation_twenty_offline_tracks"])
            .env(REOPEN,"1").output().unwrap();
        assert!(
            reopened.status.success()
                && String::from_utf8_lossy(&reopened.stdout).contains("1 passed"),
            "{}{}",
            String::from_utf8_lossy(&reopened.stdout),
            String::from_utf8_lossy(&reopened.stderr)
        );
        let gate = worker.pause_storage(false);
        d.invoke_action(queue::CHECK);
        wait(&c, || {
            d.get_queue_rows()
                .row_data(0)
                .is_some_and(|r| r.status < 100)
        });
        d.invoke_dismiss();
        let removed = c.analysis_marks.borrow_mut().pop_last().unwrap();
        d.invoke_open_editor();
        assert!(d.get_batch_estimate().contains("previous selection"));
        drop(gate);
        wait(&c, done);
        assert_eq!(d.get_marked(), 19);
        assert_eq!(d.get_matching(), 0);
        assert_eq!(d.get_queue_rows().row_count(), 0);
        c.analysis_marks.borrow_mut().insert(removed.0, removed.1);
        let blocked = worker.pause_storage(true);
        d.invoke_action(queue::CHECK);
        wait(&c, || {
            d.get_queue_rows()
                .row_data(0)
                .is_some_and(|r| r.status < 100)
        });
        d.invoke_action(7);
        wait(&c, done);
        assert_eq!(d.get_status().as_str(), "Cancelled");
        drop(blocked);
        // A cache-only rescan must recheck the byte identity even after a binding.
        let mut bytes = fs::read(&paths[3]).unwrap();
        bytes[44] ^= 1;
        fs::write(&paths[3], bytes).unwrap();
        d.invoke_action(queue::CHECK);
        wait(&c, done);
        d.set_filter_index(7);
        d.invoke_queue_control(3, 0);
        assert_eq!(d.get_matching(), 1);
        d.set_filter_index(1);
        d.invoke_queue_control(3, 0);
        assert_eq!(d.get_matching(), 19);
        assert!(!d.get_ready());
    }

    #[test]
    fn prep_queue_order_filter_relocation_playlist_pins_and_crate() {
        if !isolated_cache("prep_queue_order_filter_relocation_playlist_pins_and_crate") {
            return;
        }
        let db = cache_directory().unwrap().join("show.sqlite3");
        let files = [
            crate::test_support::wav_file(8100, 4800),
            crate::test_support::wav_file(8200, 4800),
        ];
        let paths = files.each_ref().map(|f| f.path().canonicalize().unwrap());
        let (_worker, mut library) = open_catalog("show.sqlite3", paths.clone());
        for path in &paths {
            package(path, 4410);
        }
        let id = library.create_crate("Crate").unwrap();
        library.add_paths_to_crate(id, &paths[..1]).unwrap();
        library.select_crate(id).unwrap();
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let (mixer, _output) = rodio::mixer::mixer(1, 48000);
        let c = AudioController::wire(
            &ui,
            Rc::new(DualDeckEngine::from_mixer(mixer, 1, 48000)),
            Arc::new(|| None),
            Arc::new(|| None),
        );
        *c.library.borrow_mut() = library;
        *c.assistant_library.borrow_mut() = Some(db.clone());
        c.publish_library();
        wait(&c, || {
            c.poll_search();
            !c.search_in_progress()
        });
        let d = ui.global::<StemDialog>();
        let done = || c.stems.borrow().job.is_none();
        d.invoke_open_editor();
        wait(&c, done);
        d.set_scope_index(2);
        d.invoke_queue_control(0, 0);
        d.invoke_action(queue::CHECK);
        wait(&c, done);
        assert_eq!(d.get_matching(), 1, "{}", d.get_status());
        d.invoke_dismiss();
        ui.invoke_open_set_planning();
        c.test_stem_playlist(&paths);
        d.invoke_open_editor();
        wait(&c, done);
        assert_eq!(
            ui.get_dialog_stack().iter().last(),
            Some(DialogPage::StemMixer)
        );
        assert_eq!(d.get_scope_index(), 1);
        assert!(d.get_queue_view());
        d.invoke_action(1);
        wait(&c, done);
        assert_eq!(d.get_matching(), 2, "{}", d.get_status());
        d.invoke_action(queue::PIN);
        wait(&c, done);
        let list = || drdjpro_ui_spike::prepared_stems::pinned_playlists(&db).unwrap();
        assert_eq!(list(), [12]);
        d.invoke_action(3);
        wait(&c, done);
        assert_eq!(d.get_matching(), 0);
        assert_eq!(cache_usage().unwrap().0, 2);
        d.invoke_action(queue::RELEASE);
        wait(&c, done);
        assert!(list().is_empty());
        d.invoke_action(queue::PIN);
        wait(&c, done);
        d.invoke_dismiss();
        c.close_set_planning();
        d.invoke_open_editor();
        wait(&c, done);
        assert_eq!(d.get_pin_names().row_count(), 1);
        d.invoke_action(queue::RELEASE_SAVED);
        wait(&c, done);
        assert!(list().is_empty());
        d.invoke_action(3);
        wait(&c, done);
        assert_eq!(cache_usage().unwrap().0, 0);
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
                library_path: None,
                pin: None,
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
