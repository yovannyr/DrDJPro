//! One rendering thread per slot. Its private context never touches Slint's GL state.
//! At most one frame is in flight. Control changes invalidate the old request immediately.
use crossbeam::queue::ArrayQueue;
use drdj_remote::RequestId;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

const ORBIT: &str = include_str!("../../assets/projectm/DrDJ - Orbit.milk");
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Default, Clone)]
pub(super) struct Selection {
    pub current: Option<PathBuf>,
}
impl Selection {
    fn load(
        &self,
        cancelled: &AtomicBool,
        mut load: impl FnMut(&str, &Path) -> Result<Result<(), String>, String>,
    ) -> Result<PathBuf, String> {
        if cancelled.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        let Some(path) = &self.current else {
            load(ORBIT, Path::new(""))??;
            return Ok("DrDJ - Orbit.milk".into());
        };
        drdj_visuals::check_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let data = read_preset(path)?;
        if cancelled.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        load(&data, path.parent().ok_or("Missing texture directory")?)??;
        Ok(path.clone())
    }
}

fn read_preset(path: &Path) -> Result<String, String> {
    let mut bytes = vec![];
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    if bytes.len() as u64 > MAX_BYTES
        || text.contains('\0')
        || !text
            .lines()
            .any(|l| l.trim().eq_ignore_ascii_case("[preset00]"))
        || !text.lines().any(|l| l.contains('='))
    {
        return Err("Invalid MilkDrop preset".into());
    }
    Ok(text.to_owned())
}

pub(super) struct Frame {
    pub id: RequestId,
    pub size: (u32, u32),
    pub rgb: Vec<u8>,
    pub preset: Result<PathBuf, String>,
    draw_time: Duration,
}

struct Job {
    cancelled: Arc<AtomicBool>,
    reply: mpsc::Sender<Frame>,
    id: RequestId,
    size: (u32, u32),
    selection: Selection,
    pcm: Vec<f32>,
    rgb: Vec<u8>,
}

trait Backend: Sized {
    fn create() -> Result<Self, String>;
    fn load_selection(
        &mut self,
        selection: &Selection,
        cancelled: &AtomicBool,
    ) -> Result<PathBuf, String>;
    fn draw(&mut self, job: &Job, rgb: &mut Vec<u8>) -> Result<(), String>;
}

#[cfg(all(feature = "projectm", windows))]
use drdj_projectm::IsolatedRenderer as NativeRenderer;
#[cfg(all(feature = "projectm", not(windows)))]
use drdj_projectm::Renderer as NativeRenderer;

#[cfg(feature = "projectm")]
impl Backend for NativeRenderer {
    fn create() -> Result<Self, String> {
        Self::new()
    }

    fn load_selection(
        &mut self,
        selection: &Selection,
        cancelled: &AtomicBool,
    ) -> Result<PathBuf, String> {
        selection.load(cancelled, |data, dir| {
            self.try_preset(data, dir)
                .map(|result| result.map_err(|e| e.0))
        })
    }

    fn draw(&mut self, job: &Job, rgb: &mut Vec<u8>) -> Result<(), String> {
        self.render(job.size.0, job.size.1, &job.pcm, rgb)
    }
}

pub(super) struct Worker {
    jobs: Arc<ArrayQueue<Option<Job>>>,
    wake: SyncSender<()>,
    pending: Option<(Arc<AtomicBool>, Receiver<Frame>)>,
    next: Instant,
    draw_average: Duration,
    spare: Vec<u8>,
}

impl Worker {
    #[cfg(feature = "projectm")]
    pub fn start() -> Result<Self, String> {
        Self::spawn::<NativeRenderer>()
    }

    fn spawn<B: Backend>() -> Result<Self, String> {
        let jobs = Arc::new(ArrayQueue::<Option<Job>>::new(1));
        let waiting = Arc::clone(&jobs);
        let (wake, input) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("projectM".into())
            .spawn(move || {
                let mut active: Option<(RequestId, B, PathBuf)> = None;
                while input.recv().is_ok() {
                    let Some(job) = waiting.pop() else { continue };
                    let Some(mut job) = job else {
                        active = None;
                        continue;
                    };
                    let cancelled = || job.cancelled.load(Ordering::Acquire);
                    if cancelled() {
                        continue;
                    }
                    let mut rgb = std::mem::take(&mut job.rgb);
                    let mut draw_time = Duration::ZERO;
                    let preset = (|| {
                        if active.as_ref().is_none_or(|(id, ..)| *id != job.id) {
                            active = None;
                            let mut backend = B::create()?;
                            let path = backend.load_selection(&job.selection, &job.cancelled)?;
                            active = Some((job.id, backend, path));
                        }
                        let (_, backend, path) = active.as_mut().ok_or("Missing renderer")?;
                        if cancelled() {
                            return Err("Cancelled".into());
                        }
                        let start = Instant::now();
                        backend.draw(&job, &mut rgb)?;
                        draw_time = start.elapsed();
                        Ok(path.clone())
                    })();
                    if preset.is_err() {
                        rgb.clear();
                        active = None;
                    }
                    if !cancelled() {
                        let _ = job.reply.send(Frame {
                            id: job.id,
                            size: job.size,
                            rgb,
                            preset,
                            draw_time,
                        });
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let now = Instant::now();
        Ok(Self {
            jobs,
            wake,
            pending: None,
            next: now,
            draw_average: Duration::ZERO,
            spare: Vec::new(),
        })
    }

    pub fn stop(&mut self) {
        if let Some((flag, _)) = self.pending.take() {
            flag.store(true, Ordering::Release);
        }
        self.jobs.force_push(None);
        let _ = self.wake.try_send(());
        self.next = Instant::now();
        self.draw_average = Duration::ZERO;
        self.spare = Vec::new();
    }

    pub fn recycle(&mut self, rgb: Vec<u8>) {
        self.spare = rgb;
    }

    pub fn ready(&self) -> bool {
        self.pending.is_none() && Instant::now() >= self.next
    }

    pub fn submit(
        &mut self,
        id: RequestId,
        size: (u32, u32),
        selection: Selection,
        pcm: Vec<f32>,
    ) -> Result<(), String> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (reply, result) = mpsc::channel();
        self.jobs.force_push(Some(Job {
            cancelled: Arc::clone(&cancelled),
            reply,
            id,
            size,
            selection,
            pcm,
            rgb: std::mem::take(&mut self.spare),
        }));
        if matches!(
            self.wake.try_send(()),
            Err(mpsc::TrySendError::Disconnected(_))
        ) {
            return Err("projectM worker stopped".into());
        }
        self.pending = Some((cancelled, result));
        // Keep the cadence anchored to the deadline. UI wakeup jitter must not
        // accumulate or cause a false GPU overload when waiting for VSync.
        let fps = if self.draw_average > Duration::from_millis(17) {
            30
        } else {
            60
        };
        let period = Duration::from_nanos(1_000_000_000 / fps);
        let now = Instant::now();
        self.next = if now >= self.next + period {
            now + period
        } else {
            self.next + period
        };
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Option<Frame>, String> {
        let Some((_, frames)) = &self.pending else {
            return Ok(None);
        };
        match frames.try_recv() {
            Ok(frame) => {
                self.pending = None;
                self.draw_average = (self.draw_average * 7 + frame.draw_time) / 8;
                Ok(Some(frame))
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("projectM worker stopped".into()),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
pub(super) fn preset_directory() -> tempfile::TempDir {
    // macOS may expose TMPDIR through /var -> /private/var. Resolve only
    // the fixture parent, leaving Selection::load's link checks intact.
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

#[cfg(test)]
mod tests;
