use super::{
    catalog::{self, Entry},
    Feed,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicU64, AtomicU8, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Options {
    pub base: PathBuf,
    pub root: PathBuf,
    pub title: String,
    pub artist: String,
    pub genre: String,
    pub comments: String,
    pub bpm: Option<u16>,
    pub rate: u32,
    pub source: u8,
    pub format: &'static str,
    pub bitrate: u32,
    pub split_minutes: u32,
}
pub(crate) enum Event {
    Started,
    Saved(PathBuf),
    End(Result<(), String>),
}
pub(crate) struct Job {
    mode: Arc<AtomicU8>,
    root: PathBuf,
    pub frames: Arc<AtomicU64>,
    pub bytes: Arc<AtomicU64>,
    pub events: mpsc::Receiver<Event>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Job {
    pub fn pause(&self, pause: bool) {
        // Compare-exchange keeps the retry semantics without the post-1.92
        // `try_update` rename (MSRV is 1.92) or the deprecated `fetch_update`.
        let mut current = self.mode.load(Ordering::Acquire);
        loop {
            if current >= 2 {
                return;
            }
            match self.mode.compare_exchange_weak(
                current,
                u8::from(pause),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(observed) => current = observed,
            }
        }
    }
    pub fn stop(&self) {
        self.mode.store(2, Ordering::Release);
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.stop();
        if let Some(worker) = self.thread.take() {
            // Allow the in-flight block, a bounded queue drain and encoder
            // finalization. Even a stalled filesystem must not pin the UI.
            let deadline = Instant::now() + Duration::from_secs(15);
            while !worker.is_finished() {
                if Instant::now() >= deadline {
                    return Err(format!(
                        "Recording worker did not finish within 15 seconds. Check .recording-* folders in {} for unfinished audio.",
                        self.root.display()
                    ));
                }
                thread::sleep(Duration::from_millis(5));
            }
            worker.join().map_err(|_| {
                format!(
                    "Recording worker failed. Check .recording-* folders in {} for unfinished audio.",
                    self.root.display()
                )
            })?;
        }
        Ok(())
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            log::error!("{error}");
        }
    }
}

pub(crate) fn start(feed: Arc<Feed>, options: Options) -> Result<Job, String> {
    let root = options.root.clone();
    let mode = Arc::new(AtomicU8::new(0));
    let frames = Arc::new(AtomicU64::new(0));
    let bytes = Arc::new(AtomicU64::new(0));
    let writer_bytes = bytes.clone();
    let (writer_mode, writer_frames) = (mode.clone(), frames.clone());
    let (tx, events) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("mix-recorder".into())
        .spawn(move || {
            let result = run(
                &feed,
                &options,
                &writer_mode,
                &writer_frames,
                &writer_bytes,
                &tx,
            );
            feed.close();
            let _ = tx.send(Event::End(result));
        })
        .map_err(|e| e.to_string())?;
    Ok(Job {
        mode,
        root,
        frames,
        bytes,
        events,
        thread: Some(thread),
    })
}

struct Segment {
    encoder: encoder::Encoder,
    dir: tempfile::TempDir,
    entry: Entry,
}
impl Segment {
    fn new(opt: &Options, part: u64) -> Result<Self, String> {
        let genre = opt.genre.trim();
        let comments = opt.comments.trim();
        if !catalog::valid_tags(genre, comments, opt.bpm) {
            return Err("Invalid recording metadata".into());
        }
        let id = format!("{:032x}", rand::random::<u128>());
        let date = chrono::Utc::now().to_rfc3339();
        let name = if opt.split_minutes > 0 {
            format!("{} · {part:03}", opt.title)
        } else {
            opt.title.clone()
        };
        let source = match opt.source {
            1 => "Deck A",
            2 => "Deck B",
            3 => "Master",
            _ => return Err("Invalid recording source".into()),
        };
        let dir = tempfile::Builder::new()
            .prefix(".recording-")
            .tempdir_in(&opt.root)
            .map_err(|e| e.to_string())?;
        let path = dir.path().join(format!("audio.{}", opt.format));
        let binary = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let executable = std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join(binary))
                    .find(|file| file.is_file())
            })
            .ok_or("Install FFmpeg on PATH to record WAV, FLAC or MP3.")?;
        let mut cmd = Command::new(executable);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-n",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-f",
            "f32le",
            "-ar",
        ])
        .arg(opt.rate.to_string())
        .args(["-ac", "2", "-i", "pipe:0", "-ar", "44100", "-ac", "2"]);
        match opt.format {
            "wav" => {
                cmd.args(["-c:a", "pcm_s16le", "-rf64", "auto"]);
            }
            "flac" => {
                cmd.args(["-c:a", "flac", "-sample_fmt", "s16"]);
            }
            "mp3" => {
                cmd.args(["-c:a", "libmp3lame", "-b:a"])
                    .arg(format!("{}k", opt.bitrate))
                    .args(["-id3v2_version", "3"]);
            }
            _ => return Err("Invalid recording format".into()),
        }
        if !genre.is_empty() {
            cmd.arg("-metadata").arg(format!("genre={genre}"));
        }
        // Keep tempo readable in the comment even for WAV readers that only
        // understand RIFF INFO. Each split also carries the original source.
        let mut comment = format!("Dr. DJ Pro · {source}");
        if let Some(bpm) = opt.bpm {
            if opt.format != "wav" {
                let field = if opt.format == "mp3" { "TBPM" } else { "BPM" };
                cmd.arg("-metadata").arg(format!("{field}={bpm}"));
            }
            comment.push_str(&format!(" · {bpm} BPM"));
        }
        if !comments.is_empty() {
            comment.push_str(" · ");
            comment.push_str(comments);
        }
        for tag in [
            format!("title={name}"),
            format!("artist={}", opt.artist),
            format!("date={date}"),
            format!("comment={comment}"),
        ] {
            cmd.arg("-metadata").arg(tag);
        }
        let encoder = encoder::Encoder::spawn(cmd.arg(path))?;
        let entry = Entry {
            id,
            name,
            artist: opt.artist.clone(),
            genre: genre.to_owned(),
            comments: comments.to_owned(),
            bpm: opt.bpm,
            source: source.into(),
            format: opt.format.into(),
            date,
            rate: opt.rate,
            frames: 0,
            bytes: 0,
        };
        Ok(Self {
            encoder,
            dir,
            entry,
        })
    }
    fn write(&mut self, bytes: &mut Vec<u8>, timeout: Duration) -> Result<(), String> {
        // Even a failed first write may have put some audio on disk.
        self.dir.disable_cleanup(true);
        self.encoder.write(bytes, timeout).map_err(|e| {
            format!(
                "{e} Unfinished recording folder: {}",
                self.dir.path().display()
            )
        })?;
        self.entry.frames += (bytes.len() / 8) as u64;
        Ok(())
    }
    fn save(mut self, root: &Path, tx: &mpsc::Sender<Event>) -> Result<u64, String> {
        self.encoder.finish().map_err(|e| {
            if self.entry.frames == 0 {
                e
            } else {
                format!(
                    "{e} Unfinished recording folder: {}",
                    self.dir.path().display()
                )
            }
        })?;
        if self.entry.frames == 0 {
            return Ok(0);
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.dir.path().join(format!("audio.{}", self.entry.format)))
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        self.entry.bytes = file.metadata().map_err(|e| e.to_string())?.len();
        drop(file);
        catalog::manifest(self.dir.path(), &self.entry)?;
        fs::rename(self.dir.path(), root.join(&self.entry.id)).map_err(|e| e.to_string())?;
        let _ = tx.send(Event::Saved(self.entry.path(root)));
        Ok(self.entry.bytes)
    }
}

mod encoder;
mod finalize;

fn run(
    feed: &Feed,
    opt: &Options,
    mode: &AtomicU8,
    count: &AtomicU64,
    measured: &AtomicU64,
    tx: &mpsc::Sender<Event>,
) -> Result<(), String> {
    let active = super::preferences::Preferences::load(&opt.base)?.ensure_active(&opt.base)?;
    if active != opt.root {
        return Err("Recording folder changed. Reopen the recorder.".into());
    }
    let _profile_lock = catalog::exclusive(&opt.root)?;
    let low = || {
        catalog::available(&opt.root)
            .map(|n| n < 500_000_000)
            .map_err(|e| e.to_string())
    };
    if low()? {
        return Err("Recording disk has less than 500 MB free.".into());
    }
    feed.close();
    while feed.frames.pop().is_some() {}
    feed.overflow.store(false, Ordering::Release);
    let limit = if opt.split_minutes == 0 {
        u64::MAX
    } else {
        u64::from(opt.rate) * 60 * u64::from(opt.split_minutes)
    };
    // Reserve the one finalization worker before opening the capture gate.
    // Unsplit recordings keep their original single-worker path.
    let mut finalizer = (opt.split_minutes != 0)
        .then(|| finalize::Finalizer::new(&opt.root, tx))
        .transpose()?;
    let mut failure = None;
    let mut part = 1;
    let mut segment = Some(Segment::new(opt, part)?);
    let _ = tx.send(Event::Started);
    let mut last_mode = 1;
    let mut check = Instant::now();
    let mut low_disk = false;
    let mut finalized_bytes = 0u64;
    let mut last_size = Instant::now();
    let mut bytes = Vec::with_capacity(4096 * 8);
    let mut drain_deadline = None;
    loop {
        if let Some(worker) = &mut finalizer {
            match worker.collect(false) {
                Ok(n) => finalized_bytes = finalized_bytes.saturating_add(n),
                Err(error) => failure = Some(error),
            }
        }
        if last_size.elapsed() >= Duration::from_millis(500) {
            let writing = segment
                .as_ref()
                .and_then(|stage| {
                    fs::metadata(stage.dir.path().join(format!("audio.{}", opt.format))).ok()
                })
                .map_or(0, |meta| meta.len());
            let retiring = finalizer
                .as_ref()
                .map_or(0, |worker| worker.pending_bytes());
            measured.fetch_max(
                finalized_bytes
                    .saturating_add(retiring)
                    .saturating_add(writing),
                Ordering::Relaxed,
            );
            last_size = Instant::now();
        }
        if check.elapsed() >= Duration::from_secs(2) {
            match low() {
                Ok(low) => low_disk |= low,
                Err(error) => failure = Some(error),
            }
            check = Instant::now();
        }
        let requested = if failure.is_some() || low_disk || feed.overflow.load(Ordering::Acquire) {
            2
        } else {
            mode.load(Ordering::Acquire)
        };
        if requested != last_mode {
            if requested == 0 {
                feed.select(opt.source)
            } else {
                feed.close();
                if requested == 2 {
                    drain_deadline = Some(Instant::now() + encoder::WRITE_TIMEOUT);
                }
            }
            last_mode = requested;
        }
        bytes.clear();
        let remaining = limit - segment.as_ref().map_or(0, |s| s.entry.frames);
        for _ in 0..remaining.min(4096) {
            let Some(frame) = feed.frames.pop() else {
                break;
            };
            for sample in frame {
                bytes.extend_from_slice(&sample.to_le_bytes());
            }
        }
        if bytes.is_empty() {
            if requested == 2 {
                break;
            }
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        if segment.is_none() {
            match Segment::new(opt, part) {
                Ok(next) => segment = Some(next),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        if let Some(active) = segment.as_mut() {
            let timeout = drain_deadline.map_or(encoder::WRITE_TIMEOUT, |deadline| {
                deadline.saturating_duration_since(Instant::now())
            });
            if let Err(error) = active.write(&mut bytes, timeout) {
                // A failed pipe write may contain a partial frame. Keep the
                // unfinished staging directory instead of publishing it.
                feed.close();
                segment.take();
                failure = Some(error);
                break;
            }
        }
        count.fetch_add((bytes.len() / 8) as u64, Ordering::Relaxed);
        if segment.as_ref().is_some_and(|s| s.entry.frames == limit) {
            if let Some(worker) = &mut finalizer {
                let estimate = measured
                    .load(Ordering::Relaxed)
                    .saturating_sub(finalized_bytes);
                if let Err(error) = worker.submit(&mut segment, estimate) {
                    failure = Some(error);
                    break;
                }
            }
            part += 1;
        }
    }
    // The gate must be closed before any blocking wait. Publish the last
    // part only after its predecessor and keep the profile lock until done.
    feed.close();
    if let Some(mut worker) = finalizer {
        match worker.collect(true) {
            Ok(n) => finalized_bytes = finalized_bytes.saturating_add(n),
            Err(error) => failure = Some(error),
        }
    }
    if let Some(stage) = segment {
        match stage.save(&opt.root, tx) {
            Ok(n) => finalized_bytes = finalized_bytes.saturating_add(n),
            Err(error) => failure = Some(error),
        }
    }
    measured.store(finalized_bytes, Ordering::Release);
    if let Some(error) = failure {
        Err(error)
    } else if feed.overflow.load(Ordering::Acquire) {
        Err("Recording saved up to the first audio buffer overflow.".into())
    } else if low_disk {
        Err("Recording saved and stopped: less than 500 MB free.".into())
    } else {
        Ok(())
    }
}
