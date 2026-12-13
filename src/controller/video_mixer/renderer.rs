use super::graph::Plan;
use std::{
    io::Read,
    process::{Child, Stdio},
    sync::{mpsc, Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

pub(super) const W: usize = 1920;
pub(super) const H: usize = 1080;
type Buffers = (Vec<u8>, Vec<u8>);

pub(super) struct Frame {
    pub rgb: Vec<u8>,
    pub preview: Vec<u8>,
    recycle: mpsc::SyncSender<Buffers>,
}
impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.recycle.try_send((
            std::mem::take(&mut self.rgb),
            std::mem::take(&mut self.preview),
        ));
    }
}

type Output = (u64, Result<Arc<Frame>, String>);
type NextSlot = Arc<Mutex<Option<(u64, Plan, Arc<Controls>)>>>;

#[derive(Default)]
struct Controls {
    pending: Mutex<Pending>,
    changed: Condvar,
}

#[derive(Default)]
struct Pending {
    latest: Option<Plan>,
    decoded: Option<Vec<u8>>,
    spare: Vec<u8>,
    failed: bool,
    stopped: bool,
}

enum Step {
    Advance { changed: bool },
    Repaint,
    Failed,
}

impl Controls {
    // The decoder may block in read_exact. Keep one pair ahead and hand it
    // back the previous unmodified pair for reuse only at its display time.
    fn offer(&self, frame: Vec<u8>, active: bool) -> Option<Vec<u8>> {
        let mut slot = self.pending.lock().ok()?;
        if slot.stopped {
            return None;
        }
        slot.decoded = Some(frame);
        self.changed.notify_all();
        while active && !slot.stopped && slot.decoded.is_some() {
            slot = self.changed.wait(slot).ok()?;
        }
        (active && !slot.stopped).then(|| std::mem::take(&mut slot.spare))
    }

    fn next(
        &self,
        original: &mut Vec<u8>,
        plan: &mut Plan,
        due: Instant,
        transition_due: Option<Instant>,
    ) -> Option<Step> {
        let mut slot = self.pending.lock().ok()?;
        while !slot.stopped {
            if slot.failed {
                return Some(Step::Failed);
            }
            let now = Instant::now();
            let advance = slot.decoded.is_some() && now >= due;
            if advance {
                let frame = slot.decoded.take()?;
                slot.spare = std::mem::replace(original, frame);
                self.changed.notify_all();
            }
            let changed = slot.latest.is_some();
            if advance
                || (!original.is_empty() && (changed || transition_due.is_some_and(|t| t <= now)))
            {
                if let Some(new) = slot.latest.take() {
                    *plan = new;
                }
                return Some(if advance {
                    Step::Advance { changed }
                } else {
                    Step::Repaint
                });
            }
            let deadline = slot
                .decoded
                .as_ref()
                .map(|_| due)
                .into_iter()
                .chain(transition_due)
                .min();
            slot = match deadline {
                Some(t) => {
                    self.changed
                        .wait_timeout(slot, t.saturating_duration_since(now))
                        .ok()?
                        .0
                }
                None => self.changed.wait(slot).ok()?,
            };
        }
        None
    }

    fn set(&self, plan: Plan) {
        if let Ok(mut slot) = self.pending.lock() {
            slot.latest = Some(plan);
            self.changed.notify_all();
        }
    }

    fn stop(&self) {
        if let Ok(mut slot) = self.pending.lock() {
            slot.stopped = true;
        }
        self.changed.notify_all();
    }
}

fn publish(ui: &slint::Weak<crate::AppWindow>, output: &Mutex<Option<Output>>, value: Output) {
    let Ok(mut slot) = output.lock() else { return };
    let previous = slot.replace(value);
    drop(slot);
    // One event suffices for any burst of frames. The UI takes the newest one.
    if previous.is_none() {
        let _ = ui.upgrade_in_event_loop(|view| view.invoke_video_frame_ready());
    }
}

pub(super) struct Renderer {
    next: NextSlot,
    controls: Arc<Controls>,
    wake: mpsc::SyncSender<()>,
    output: Arc<Mutex<Option<Output>>>,
}
struct Running {
    child: Child,
    controls: Arc<Controls>,
    reader: Option<thread::JoinHandle<()>>,
    painter: Option<thread::JoinHandle<()>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.controls.stop();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(h) = self.reader.take() {
            let _ = h.join();
        }
        if let Some(h) = self.painter.take() {
            let _ = h.join();
        }
    }
}
impl Renderer {
    pub fn spawn(ui: slint::Weak<crate::AppWindow>) -> Result<Self, String> {
        let next: NextSlot = Arc::new(Mutex::new(None));
        let requests = next.clone();
        let output = Arc::new(Mutex::new(None));
        let frames = output.clone();
        let (wake, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("video-mixer".into())
            .spawn(move || {
                let mut active: Option<Running> = None;
                while rx.recv().is_ok() {
                    let Some((id, plan, controls)) =
                        requests.lock().ok().and_then(|mut lock| lock.take())
                    else {
                        continue;
                    };
                    drop(active.take());
                    match start(id, plan, frames.clone(), controls, ui.clone()) {
                        Ok(r) => active = Some(r),
                        Err(e) => publish(&ui, &frames, (id, Err(e))),
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            next,
            wake,
            output,
            controls: Arc::default(),
        })
    }

    pub fn request(&mut self, id: u64, plan: Plan) {
        self.controls = Arc::default();
        if let Ok(mut slot) = self.next.lock() {
            *slot = Some((id, plan, Arc::clone(&self.controls)));
        }
        let _ = self.wake.try_send(());
    }

    pub fn repaint(&self, plan: Plan) {
        self.controls.set(plan);
    }
    pub fn frame(&self) -> Option<Output> {
        self.output.lock().ok()?.take()
    }
}
fn start(
    id: u64,
    mut plan: Plan,
    output: Arc<Mutex<Option<Output>>>,
    controls: Arc<Controls>,
    ui: slint::Weak<crate::AppWindow>,
) -> Result<Running, String> {
    let active = plan.moving();
    let mut cmd = plan.command()?;
    let child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut running = Running {
        child,
        controls: controls.clone(),
        reader: None,
        painter: None,
    };
    let mut out = running.child.stdout.take().ok_or("Missing video stream.")?;
    let (w, h) = plan.size();
    let (w, h) = (w as usize, h as usize);
    let len = w * h * 3;
    let control = Arc::clone(&controls);
    running.reader = Some(
        thread::Builder::new()
            .name("video-mixer-frames".into())
            .spawn(move || {
                let mut pair = vec![0; len * 2];
                loop {
                    if out.read_exact(&mut pair).is_err() {
                        if let Ok(mut slot) = control.pending.lock() {
                            slot.failed = true;
                            control.changed.notify_all();
                        }
                        return;
                    }
                    let Some(next) = control.offer(pair, active) else {
                        return;
                    };
                    pair = next;
                    pair.resize(len * 2, 0);
                }
            })
            .map_err(|e| e.to_string())?,
    );
    running.painter = Some(
        thread::Builder::new()
            .name("video-mixer-paint".into())
            .spawn(move || {
                let mut original = Vec::new();
                let mut adjusted = Vec::new();
                let mut inset = if w == W && h == H {
                    Vec::new()
                } else {
                    vec![0; len]
                };
                let mut fx = super::effects::Effects::default();
                let (recycle, pool) = mpsc::sync_channel::<Buffers>(2);
                let clock = plan.clock;
                let mut serial = 0u64;
                let mut posted = None;
                loop {
                    let due = clock + Duration::from_secs_f64(serial as f64 / 30.);
                    let transition_due = posted
                        .filter(|_| !active && plan.transition.is_some())
                        .map(|t: Instant| t + Duration::from_secs_f64(1. / 30.));
                    match controls.next(&mut original, &mut plan, due, transition_due) {
                        None => break,
                        Some(Step::Failed) => {
                            publish(
                                &ui,
                                &output,
                                (id, Err("Video frame rendering failed.".into())),
                            );
                            break;
                        }
                        Some(Step::Advance { changed }) => {
                            // Only source frames advance the 30 Hz clock. Never discard an FX edit.
                            serial = serial.saturating_add(1);
                            if active
                                && !changed
                                && due.elapsed() > Duration::from_millis(60)
                                && posted.is_some_and(|p| p.elapsed() < Duration::from_millis(32))
                            {
                                continue;
                            }
                        }
                        Some(Step::Repaint) => {}
                    }
                    let now = Instant::now();
                    if let Some(t) = plan.transition {
                        if now.saturating_duration_since(t.at).as_secs_f64() >= t.duration {
                            plan.cross = t.to;
                            plan.transition = None;
                        }
                    }
                    // Repeated edits must start from untouched pixels even during playback.
                    let pair = if plan.fx[..2]
                        .iter()
                        .all(|effect| *effect == Default::default())
                    {
                        &original
                    } else {
                        adjusted.clone_from(&original);
                        let (a, b) = adjusted.split_at_mut(len);
                        fx.apply(a, w, h, plan.fx[0]);
                        fx.apply(b, w, h, plan.fx[1]);
                        &adjusted
                    };
                    let (a, b) = pair.split_at(len);
                    let (mut rgb, mut preview) = pool
                        .try_recv()
                        .unwrap_or_else(|_| (vec![0; W * H * 3], vec![0; 640 * 360 * 3]));
                    let dst = if inset.is_empty() {
                        &mut rgb
                    } else {
                        &mut inset
                    };
                    super::composite::mix(a, b, dst, w, h, &plan, now);
                    fx.apply(dst, w, h, plan.fx[2]);
                    if !inset.is_empty() {
                        // The pool belongs to this decoder, so the surrounding bars stay black.
                        let origin = ((H - h) / 2 * W + (W - w) / 2) * 3;
                        for (y, row) in inset.chunks_exact(w * 3).enumerate() {
                            let offset = origin + y * W * 3;
                            rgb[offset..offset + row.len()].copy_from_slice(row);
                        }
                    }
                    for y in 0..360 {
                        for x in 0..640 {
                            let src = (y * 3 * W + x * 3) * 3;
                            let dst = (y * 640 + x) * 3;
                            preview[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
                        }
                    }
                    let rendered = Arc::new(Frame {
                        rgb,
                        preview,
                        recycle: recycle.clone(),
                    });
                    publish(&ui, &output, (id, Ok(rendered)));
                    posted = Some(now);
                }
            })
            .map_err(|e| e.to_string())?,
    );
    Ok(running)
}
