use super::*;
use crate::{
    stem_control::{Audio, Control, Mix, Strip, NAMES, RATE},
    DialogPage, StemDialog, StemRow,
};
use drdjpro_ui_spike::prepared_stems::{cache_usage, clear_cache, PreparedStems};
use std::sync::{atomic::AtomicBool, Weak};
mod files;
mod preload;
mod worker;
#[derive(Default)]
struct Reply {
    message: String,
    audio: Option<Arc<Audio>>,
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
            sources.push((
                snap.path
                    .ok_or("Load a track on the source deck.")?
                    .to_path_buf(),
                snap.duration.as_secs_f64(),
            ));
        }
        if matches!(op, 0 | 9) && control.as_ref().is_some_and(|c| c.audio.get().is_some()) {
            return Ok(());
        }
        if op == 1 {
            let lib = self.library.borrow();
            for (&id, path) in self.analysis_marks.borrow().iter() {
                if let Some(t) = lib
                    .track_by_id(id)
                    .filter(|t| t.available && t.path == *path)
                {
                    sources.push((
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
        let generation = self.library_generation.get();
        let owner = control.as_ref().map(Arc::downgrade).unwrap_or_default();
        let estimate = sources
            .iter()
            .try_fold(0.0, |sum, (_, seconds)| {
                (*seconds > 0.0).then_some(sum + seconds)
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
        let stale = j.generation != self.library_generation.get()
            || matches!(j.op, 0 | 4 | 5 | 9)
                && !control
                    .as_ref()
                    .is_some_and(|c| j.owner.ptr_eq(&Arc::downgrade(c)));
        // A cancelled batch can also have published complete sets.
        if j.op == 1 {
            s.preload = preload::Preload::default();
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
