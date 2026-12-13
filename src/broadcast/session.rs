use super::{
    catalog::Summary,
    platform::{Link, Message},
    *,
};
use crate::recording::Feed;
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Instant,
};
use zeroize::Zeroizing;
#[derive(Clone, Default)]
pub(crate) struct Status {
    pub state: String,
    pub error: String,
    pub rate: f64,
    pub fps: f64,
    pub drops: u64,
    pub bytes: u64,
    pub health: String,
    pub quality: Option<u8>,
    pub uptime: u64,
    pub history: Vec<f32>,
    pub done: bool,
    pub paused: bool,
    pub live: bool,
}
pub(crate) struct Job {
    pub status: Arc<Mutex<Status>>,
    pub audience: Arc<Mutex<platform::Audience>>,
    pub track: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
    link: Option<Link>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Job {
    pub fn pause(&self, v: bool) {
        self.pause.store(v, Ordering::Release)
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub fn chat(&self, s: String) -> Result<(), String> {
        self.message(Message::Send(s))
    }
    pub fn metadata(&self, c: Config) -> Result<(), String> {
        self.message(Message::Metadata(Box::new(c)))
    }
    fn message(&self, m: Message) -> Result<(), String> {
        self.link
            .as_ref()
            .ok_or("Connect a platform account for this session.")?
            .commands
            .try_send(m)
            .map_err(|_| "Platform command queue unavailable.".into())
    }
    pub fn start(
        config: Config,
        key: Zeroizing<String>,
        account: Option<Account>,
        rehearsal: bool,
        db: PathBuf,
        rate: u32,
        feed: Arc<Feed>,
    ) -> Result<Self, String> {
        config.validate()?;
        if !rehearsal
            && (key.is_empty()
                || key.len() > 2048
                || key
                    .bytes()
                    .any(|b| b.is_ascii_whitespace() || b.is_ascii_control()))
        {
            return Err("Enter a valid stream key.".into());
        }
        let link = match account {
            Some(a) if !rehearsal => Some(platform::connect(config.platform, a)?),
            _ => None,
        };
        let audience = link.as_ref().map(|l| l.data.clone()).unwrap_or_default();
        let status = Arc::new(Mutex::new(Status {
            state: "Starting…".into(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let pause = Arc::new(AtomicBool::new(false));
        let track = Arc::new(Mutex::new(String::new()));
        let mut job = Self {
            status: status.clone(),
            audience: audience.clone(),
            track: track.clone(),
            stop: stop.clone(),
            pause: pause.clone(),
            link,
            handle: None,
        };
        job.handle = Some(
            thread::Builder::new()
                .name("broadcast-session".into())
                .spawn(move || {
                    let session = Run {
                        config,
                        key,
                        db,
                        rate,
                        feed,
                        rehearsal,
                        track,
                        status: status.clone(),
                        audience,
                        stop,
                        pause,
                    };
                    let result = session.execute();
                    if let Ok(mut s) = status.lock() {
                        s.done = true;
                        s.live = false;
                        s.paused = false;
                        s.state = "Stopped".into();
                        if let Err(err) = result {
                            s.error = err;
                        }
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(job)
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop();
        if self.handle.as_ref().is_some_and(|h| h.is_finished()) {
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}
// Indices match the placement array in Config. The logo uses input 2, never drawtext.
#[derive(Clone, Copy)]
enum Label {
    Track = 0,
    Social = 2,
    Viewers = 3,
    Chat = 4,
}

struct LiveLabel {
    kind: Label,
    path: PathBuf,
    current: String,
}

impl LiveLabel {
    // FFmpeg can reopen a label at any time. Replace it atomically, retaining
    // the previous value for a later retry if the reader holds the file open.
    fn refresh(&mut self, run: &Run, dir: &Path) -> Result<(), String> {
        let Some(next) = run.overlay(self.kind) else {
            return Ok(());
        };
        if next != self.current {
            let mut file =
                tempfile::NamedTempFile::new_in(dir).map_err(|_| "Overlay unavailable.")?;
            file.write_all(next.as_bytes())
                .map_err(|_| "Overlay unavailable.")?;
            if file.persist(&self.path).is_ok() {
                self.current = next;
            }
        }
        Ok(())
    }
}

struct Run {
    config: Config,
    key: Zeroizing<String>,
    db: PathBuf,
    rate: u32,
    feed: Arc<Feed>,
    rehearsal: bool,
    track: Arc<Mutex<String>>,
    status: Arc<Mutex<Status>>,
    audience: Arc<Mutex<platform::Audience>>,
    stop: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
}
impl Run {
    fn state(&self, phase: &str, paused: bool) {
        if let Ok(mut s) = self.status.lock() {
            s.state = phase.into();
            s.paused = paused;
            s.live = false;
            s.rate = 0.;
            s.fps = 0.;
            s.health.clear();
            s.quality = None;
        }
    }
    // None means the source is busy. An empty value clears the on-air label.
    fn overlay(&self, kind: Label) -> Option<String> {
        let raw = match kind {
            Label::Track => self.track.try_lock().ok()?.clone(),
            Label::Social => self.config.social.clone(),
            Label::Viewers => self
                .audience
                .try_lock()
                .ok()?
                .viewers
                .map(|n| format!("Viewers: {n}"))
                .unwrap_or_default(),
            Label::Chat => self
                .audience
                .try_lock()
                .ok()?
                .lines
                .back()
                .cloned()
                .unwrap_or_default(),
        };
        let line: String = raw
            .chars()
            .take(640)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        // A space keeps the drawtext input nonempty without painting any glyphs.
        Some(if line.trim().is_empty() {
            " ".into()
        } else {
            line
        })
    }

    fn prepare_overlays(&self, dir: &Path, cmd: &mut Command) -> Result<Vec<LiveLabel>, String> {
        let (w, h, fps, _) = self.config.format();
        let mut graph = String::new();
        let logo = self.config.placement(1);
        if logo.visible && logo.opacity > 0 && !self.config.logo.is_empty() {
            let path = super::logo_path(&self.config.logo)?;
            cmd.args([
                "-protocol_whitelist",
                "file",
                "-f",
                "image2",
                "-pattern_type",
                "none",
                "-max_pixels",
                "16777216",
                "-c:v",
                "png",
                "-i",
            ])
            .arg(path);
            let width = w * 3 * logo.size / 100;
            let height = h / 2;
            let alpha = logo.opacity as f32 / 100.;
            let (x, y) = (logo.x, logo.y);
            graph = format!(
                "[2:v]scale={width}:{height}:force_original_aspect_ratio=decrease,\
                 format=rgba,colorchannelmixer=aa={alpha:.2}[logo];\
                 [1:v][logo]overlay=eof_action=repeat:repeatlast=1:\
                 x='clip(W*{x}/100,0,max(W-w,0))':y='clip(H*{y}/100,0,max(H-h,0))'"
            );
        }

        let mut labels = Vec::new();
        for kind in [Label::Track, Label::Social, Label::Viewers, Label::Chat] {
            let p = self.config.placement(kind as usize);
            let fixed = matches!(kind, Label::Social);
            if !p.visible || p.opacity == 0 || (fixed && self.config.social.trim().is_empty()) {
                continue;
            }
            // Only a generated filename and numeric placement enter the graph.
            let name = format!("label-{}.txt", kind as usize);
            let path = dir.join(&name);
            let current = self.overlay(kind).unwrap_or_else(|| " ".into());
            std::fs::write(&path, current.as_bytes()).map_err(|_| "Cannot prepare overlay.")?;
            if !fixed {
                labels.push(LiveLabel {
                    kind,
                    path,
                    current,
                });
            }
            let reload = if fixed { 0 } else { fps / 2 };
            let font = h * p.size / 100;
            let alpha = p.opacity as f32 / 100.;
            let (x, y) = (p.x, p.y);
            if graph.is_empty() {
                graph.push_str("[1:v]");
            } else {
                graph.push(',');
            }
            graph.push_str(&format!(
                "drawtext=textfile={name}:reload={reload}:expansion=none:\
                 fontcolor=white:alpha={alpha:.2}:borderw=1:bordercolor=black:fontsize={font}:\
                 x='clip(w*{x}/100,0,max(w-tw,0))':y='clip(h*{y}/100,0,max(h-th,0))'"
            ));
        }
        if graph.is_empty() {
            cmd.args(["-map", "1:v:0"]);
        } else {
            graph.push_str("[v]");
            cmd.args(["-filter_complex", &graph, "-map", "[v]"]);
        }
        Ok(labels)
    }
    fn execute(&self) -> Result<(), String> {
        catalog::save(&self.db, &self.config)?;
        if !self.rehearsal {
            self.state("Checking ingest connection…", false);
            preflight(&self.config)?;
        }
        let tmp = tempfile::Builder::new()
            .prefix("drdj-broadcast-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let mut summary = Summary {
            start: chrono::Utc::now().timestamp(),
            rehearsal: self.rehearsal,
            ..Default::default()
        };
        let mut failures = 0;
        let mut error = None;
        while !self.stop.load(Ordering::Acquire) {
            if self.pause.load(Ordering::Acquire) {
                self.state("Paused", true);
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            self.state(
                if failures == 0 {
                    "Connecting encoder…"
                } else {
                    "Reconnecting…"
                },
                false,
            );
            match self.attempt(tmp.path(), &mut summary) {
                Ok(()) => {}
                Err(e) => {
                    if self.stop.load(Ordering::Acquire) {
                        break;
                    }
                    if self.pause.load(Ordering::Acquire) {
                        continue;
                    }
                    if self.rehearsal || failures >= 3 {
                        error = Some(e);
                        break;
                    }
                    failures += 1;
                    summary.reconnect += 1;
                    self.state("Connection lost · retry pending", false);
                    let until = Instant::now() + Duration::from_secs(1 << failures);
                    while Instant::now() < until
                        && !self.stop.load(Ordering::Acquire)
                        && !self.pause.load(Ordering::Acquire)
                    {
                        thread::sleep(Duration::from_millis(80));
                    }
                }
            }
        }
        summary.elapsed = started.elapsed().as_secs();
        if let Ok(a) = self.audience.lock() {
            summary.peak = a.peak;
            summary.chat = a.count;
            summary.average = a.average();
        }
        catalog::finish(&self.db, &self.config, &summary)?;
        error.map_or(Ok(()), Err)
    }
    fn attempt(&self, dir: &Path, summary: &mut Summary) -> Result<(), String> {
        let lost = Arc::new(AtomicU64::new(0));
        let bridge = super::bridge::Bridge::start(self.feed.clone(), lost.clone())?;
        let (w, h, fps, kbps) = self.config.format();
        let mut cmd = crate::video_media::tool("ffmpeg")?;
        cmd.current_dir(dir)
            .env_remove("FFREPORT")
            .env_remove("http_proxy")
            .env_remove("HTTP_PROXY");
        cmd.args([
            "-nostats",
            "-progress",
            "pipe:1",
            "-stats_period",
            "1",
            "-f",
            "f32le",
            "-ar",
            &self.rate.to_string(),
            "-ac",
            "2",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-i",
            &bridge.url,
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=0x172535:s={w}x{h}:r={fps}"),
        ]);
        let mut labels = self.prepare_overlays(dir, &mut cmd)?;
        cmd.args([
            "-map",
            "0:a:0",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-threads",
            "2",
            "-tune",
            "zerolatency",
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            &format!("{kbps}k"),
            // Hold the preset rate even when the visual background is static.
            "-minrate",
            &format!("{kbps}k"),
            "-x264-params",
            "nal-hrd=cbr:force-cfr=1",
            "-maxrate",
            &format!("{kbps}k"),
            "-bufsize",
            &format!("{}k", 2 * kbps),
            "-g",
            &(2 * fps).to_string(),
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-ar",
            "48000",
            "-f",
            "flv",
            "-flvflags",
            "no_duration_filesize",
        ]);
        if self.rehearsal {
            cmd.arg("-y")
                .arg(if cfg!(windows) { "NUL" } else { "/dev/null" });
        } else {
            let endpoint = self.config.endpoint()?;
            if endpoint.scheme() == "rtmps" {
                cmd.args(["-tls_verify", "1"]);
            }
            cmd.args(["-rw_timeout", "8000000", "-/rtmp_playpath", "pipe:0"])
                .arg(endpoint.as_str());
        }
        let mut child = Encoder(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "Cannot start FFmpeg.")?,
        );
        if let Some(mut input) = child.0.stdin.take() {
            if !self.rehearsal {
                input
                    .write_all(self.key.as_bytes())
                    .map_err(|_| "Cannot pass the stream key to the encoder.")?;
            }
        }
        let pipe = child.0.stdout.take().ok_or("Missing encoder telemetry.")?;
        let (tx, rx) = mpsc::sync_channel(4);
        thread::Builder::new()
            .name("broadcast-telemetry".into())
            .spawn(move || {
                let mut tick = Tick::default();
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    if let Some((key, value)) = line.split_once('=') {
                        match key {
                            "total_size" => tick.bytes = value.trim().parse().unwrap_or(tick.bytes),
                            "fps" => tick.fps = value.trim().parse().unwrap_or(0.),
                            "drop_frames" => tick.drops = value.parse().unwrap_or(0),
                            "out_time_us" => tick.us = value.trim().parse().unwrap_or(0),
                            "progress" => {
                                let _ = tx.try_send(tick);
                            }
                            _ => {}
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let started = Instant::now();
        let mut last = Instant::now();
        let mut last_bytes = 0;
        let mut last_lost = 0;
        let mut recent = [1.0_f64; 3];
        let mut sample = 0;
        let mut stalled = false;
        let mut tick = Tick::default();
        let mut overlay_at = Instant::now();
        let mut err = None;
        while !self.stop.load(Ordering::Acquire) && !self.pause.load(Ordering::Acquire) {
            if child
                .0
                .try_wait()
                .map_err(|_| "Cannot inspect encoder.")?
                .is_some()
            {
                err = Some(
                    "Encoder stopped. Check local codecs, ingest URL, stream key and network."
                        .to_string(),
                );
                break;
            }
            if overlay_at.elapsed() >= Duration::from_secs(1) {
                overlay_at = Instant::now();
                for label in &mut labels {
                    label.refresh(self, dir)?;
                }
            }
            if let Ok(update) = rx.recv_timeout(Duration::from_millis(80)) {
                let elapsed = last.elapsed().as_secs_f64().max(0.001);
                let bitrate = update.bytes.saturating_sub(last_bytes) as f64 * 0.008 / elapsed;
                let dropped = update.drops.saturating_sub(tick.drops);
                let advancing = update.us > tick.us;
                if update.us > tick.us {
                    last = Instant::now();
                    last_bytes = update.bytes;
                    stalled = false;
                }
                tick = update;
                if advancing {
                    let lost_now = lost.load(Ordering::Relaxed);
                    let overrun = lost_now > last_lost;
                    last_lost = lost_now;
                    recent[sample] = (bitrate / f64::from(kbps + 160)).clamp(0., 1.);
                    sample = (sample + 1) % recent.len();
                    let rate_ratio = recent.iter().sum::<f64>() / recent.len() as f64;
                    let fps_ratio = if tick.fps > 0. {
                        tick.fps / f64::from(fps)
                    } else {
                        1.
                    };
                    let (quality, reason) = if overrun {
                        (25, "Audio capture overrun")
                    } else if dropped > 0 {
                        (if dropped > 1 { 35 } else { 70 }, "Dropped frames")
                    } else if fps_ratio < 0.9 {
                        ((fps_ratio * 100.) as u8, "Encoder behind target frame rate")
                    } else if rate_ratio < 0.85 {
                        ((rate_ratio * 100.) as u8, "Output bitrate below target")
                    } else {
                        (
                            (rate_ratio.min(fps_ratio) * 100.) as u8,
                            "Encoder progressing",
                        )
                    };
                    if let Ok(mut s) = self.status.lock() {
                        s.live = true;
                        s.state = if self.rehearsal {
                            "Local rehearsal"
                        } else {
                            "Sending"
                        }
                        .into();
                        s.rate = bitrate;
                        s.fps = tick.fps;
                        s.bytes = summary.bytes + tick.bytes;
                        s.drops = summary.drops + tick.drops;
                        s.health = reason.into();
                        s.quality = Some(quality);
                        s.uptime = summary.sent_secs + tick.us / 1_000_000;
                        if s.history.len() == 48 {
                            s.history.remove(0);
                        }
                        s.history.push(bitrate as f32);
                    }
                }
            }
            if !stalled && last.elapsed() > Duration::from_secs(3) {
                stalled = true;
                if let Ok(mut s) = self.status.lock() {
                    s.quality = Some(0);
                    s.health = "No output progress".into();
                    s.rate = 0.;
                    s.fps = 0.;
                }
            }
            if last.elapsed() > Duration::from_secs(18)
                && started.elapsed() > Duration::from_secs(18)
            {
                err = Some("Encoder timed out.".into());
                break;
            }
        }
        summary.bytes = summary.bytes.saturating_add(tick.bytes);
        summary.drops = summary.drops.saturating_add(tick.drops);
        summary.sent_secs += tick.us / 1_000_000;
        drop(child);
        drop(bridge);
        err.map_or(Ok(()), Err)
    }
}
#[derive(Clone, Copy, Default)]
struct Tick {
    bytes: u64,
    us: u64,
    fps: f64,
    drops: u64,
}
struct Encoder(Child);
impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
