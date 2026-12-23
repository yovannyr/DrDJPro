//! Video-only H.264 / MPEG-TS, with a bounded in-memory HLS window.
//! Only completed audience RGB frames reach this worker. No screen capture.
use super::{client, Device, Protocol, Result};
use crossbeam::queue::ArrayQueue;
use std::{
    collections::VecDeque,
    io::{BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
mod native;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Direct,
    #[cfg(windows)]
    Windows,
}

type Frames = Arc<ArrayQueue<(Instant, Vec<u8>)>>;
type Stop = Arc<AtomicBool>;
type Segments = Arc<Mutex<VecDeque<(u64, Arc<Vec<u8>>)>>>;
const RATE: u32 = 25;
const FRAME: usize = 1280 * 720 * 3;
const LIMIT: usize = 2 * 1024 * 1024;
static SESSION: Mutex<()> = Mutex::new(());
pub(crate) struct Cast {
    frames: Frames,
    stop: Stop,
    last: Instant,
    pub events: mpsc::Receiver<Result<()>>,
}
impl Cast {
    pub fn start(device: Device, route: Route) -> Result<Self> {
        let frames = Arc::new(ArrayQueue::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, events) = mpsc::channel();
        let cast = Self {
            frames: frames.clone(),
            stop: stop.clone(),
            last: Instant::now(),
            events,
        };
        thread::Builder::new()
            .name("live-cast".into())
            .spawn(move || {
                let _guard = SESSION.lock().unwrap_or_else(|e| e.into_inner());
                if !stop.load(Ordering::Acquire) {
                    let result = match route {
                        Route::Direct => run(&device, frames, stop.clone(), &tx),
                        #[cfg(windows)]
                        Route::Windows => native::run(&device, frames, stop.clone(), &tx),
                    };
                    stop.store(true, Ordering::Release);
                    if let Err(e) = result {
                        let _ = tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(cast)
    }
    pub fn frame(&mut self, bytes: &[u8], size: (u32, u32)) {
        if size == (1280, 720)
            && bytes.len() == FRAME
            && self.last.elapsed() >= Duration::from_millis(28)
        {
            self.last = Instant::now();
            let _ = self.frames.force_push((self.last, bytes.to_owned()));
        }
    }
}
impl Drop for Cast {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}

fn program(name: &str) -> Result<Command> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let path = std::env::var_os("PATH")
        .and_then(|v| {
            std::env::split_paths(&v)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(&exe))
                .find(|p| p.is_file())
        })
        .or_else(|| {
            if cfg!(target_os = "macos") {
                ["/opt/homebrew/bin", "/usr/local/bin"]
                    .iter()
                    .map(|p| std::path::Path::new(p).join(&exe))
                    .find(|p| p.is_file())
            } else {
                None
            }
        })
        .ok_or_else(|| format!("{name} required in PATH"))?;
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn start_encoder(frames: Frames, stop: Stop, output: Stdio, route: Route) -> Result<Process> {
    let mut command = program("ffmpeg")?;
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        "1280x720",
        "-r",
        "25",
        "-i",
        "pipe:0",
        "-an",
        "-c:v",
        "libx264",
        "-threads",
        "2",
        "-preset",
        "ultrafast",
        "-tune",
        "zerolatency",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "25",
        "-sc_threshold",
        "0",
        "-b:v",
        "4000k",
        "-maxrate",
        "6000k",
        "-bufsize",
        "4000k",
        "-pat_period",
        "10",
        "-sdt_period",
        "10",
    ]);
    match route {
        Route::Direct => command.args(["-muxdelay", "0"]),
        // Windows probes both ends of a seekable MPEG-TS source. Keep its
        // buffer advancing even during black or very low motion passages.
        #[cfg(windows)]
        Route::Windows => command.args(["-muxdelay", "0.7", "-muxrate", "7500k"]),
    };
    let mut child = Process(
        command
            .args(["-f", "mpegts", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(output)
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let mut input = child.0.stdin.take().ok_or("ffmpeg stdin")?;
    let done = stop.clone();
    thread::Builder::new()
        .name("cast-rgb".into())
        .spawn(move || {
            let mut current = None;
            let mut next = Instant::now();
            while !done.load(Ordering::Acquire) {
                if let Some(frame) = frames
                    .pop()
                    .filter(|(at, _)| at.elapsed() < Duration::from_secs(2))
                {
                    current = Some(frame)
                }
                if let Some((at, data)) = &current {
                    if at.elapsed() > Duration::from_secs(2) || input.write_all(data).is_err() {
                        break;
                    }
                }
                next = (next + Duration::from_millis(1000 / u64::from(RATE))).max(Instant::now());
                thread::sleep(next.saturating_duration_since(Instant::now()));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(child)
}

fn encode(frames: Frames, segments: Segments, stop: Stop) -> Result<Process> {
    let mut child = start_encoder(frames, stop.clone(), Stdio::piped(), Route::Direct)?;
    let output = child.0.stdout.take().ok_or("ffmpeg stdout")?;
    thread::Builder::new()
        .name("cast-ts".into())
        .spawn(move || {
            // FFmpeg emits a PAT before each fixed one-second GOP. Keep the
            // original continuous timeline for DLNA and expose whole GOPs to HLS.
            let mut read = BufReader::new(output);
            let mut packet = [0u8; 188];
            let mut bytes = Vec::new();
            let mut seq = 0;
            let mut started = false;
            while !stop.load(Ordering::Acquire) && read.read_exact(&mut packet).is_ok() {
                if packet[0] != 0x47 || bytes.len() > LIMIT {
                    break;
                }
                if packet[1] & 0x5f == 0x40 && packet[2] == 0 {
                    if started {
                        let mut list = segments.lock().unwrap();
                        if list.len() == 6 {
                            list.pop_front();
                        }
                        list.push_back((seq, Arc::new(std::mem::take(&mut bytes))));
                        seq += 1;
                    }
                    started = true;
                }
                if started {
                    bytes.extend_from_slice(&packet)
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(child)
}
fn launch(device: &Device, url: &str, stop: &Stop) -> Result<()> {
    let c = client(device.local)?;
    match device.protocol {
        Protocol::Dlna { .. } => {
            device.set_uri(&c, url)?;
            if !stop.load(Ordering::Acquire) {
                device.action(&c, "Play", "<Speed>1</Speed>")?;
            }
        }
        Protocol::AirPlay(port) => {
            // Legacy video receivers only. Pairing challenges are never bypassed.
            let reply = c
                .post(format!("http://{}:{port}/play", device.peer))
                .header("Content-Type", "text/parameters")
                .header("User-Agent", "MediaControl/1.0")
                .body(format!(
                    "Content-Location: {url}\r\nStart-Position: 0.000000\r\n"
                ))
                .send()
                .map_err(|e| e.to_string())?;
            if !reply.status().is_success() {
                return Err(format!(
                    "AirPlay {} · use system screen mirroring",
                    reply.status()
                ));
            }
        }
        Protocol::GoogleCast => {
            let mut child = Process(
                program("catt")?
                    .args([
                        "-d",
                        &device.peer.to_string(),
                        "cast",
                        "--no-subs",
                        "--force-default",
                        "--stream-type",
                        "LIVE",
                        url,
                    ])
                    .spawn()
                    .map_err(|e| e.to_string())?,
            );
            let start = Instant::now();
            loop {
                if let Some(status) = child.0.try_wait().map_err(|e| e.to_string())? {
                    if !status.success() {
                        return Err("Google Cast: catt failed".into());
                    }
                    break;
                }
                if stop.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(15) {
                    return Err("Google Cast timeout".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}
fn run(device: &Device, frames: Frames, stop: Stop, tx: &mpsc::Sender<Result<()>>) -> Result<()> {
    let listener = TcpListener::bind((device.local, 0)).map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let segments = Segments::default();
    let mut encoder = encode(frames, segments.clone(), stop.clone())?;
    let hls = !matches!(device.protocol, Protocol::Dlna { .. });
    let path = format!("/{id:032x}/", id = rand::random::<u128>());
    let url = format!(
        "http://{address}{path}{}",
        if hls { "live.m3u8" } else { "live.ts" }
    );
    let ready = Instant::now();
    while segments.lock().unwrap().len() < if hls { 3 } else { 1 } {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if ready.elapsed() > Duration::from_secs(12)
            || encoder.0.try_wait().map_err(|e| e.to_string())?.is_some()
        {
            return Err("No video · check projectM and FFmpeg/libx264".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    device.verify()?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let service = Arc::new(Service {
        peer: device.peer,
        probe: matches!(device.protocol, Protocol::GoogleCast).then_some(device.local),
        path,
        segments,
        stop: stop.clone(),
        mime: device.mime,
        hls,
        seen: Mutex::new(None),
    });
    let srv = service.clone();
    thread::Builder::new()
        .name("cast-http".into())
        .spawn(move || srv.listen(listener))
        .map_err(|e| e.to_string())?;
    let result = launch(device, &url, &stop).and_then(|_| {
        let start = Instant::now();
        let mut live = false;
        while !stop.load(Ordering::Acquire) {
            if encoder.0.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("FFmpeg stopped".into());
            }
            if let Some(last) = *service.seen.lock().unwrap() {
                if last.elapsed() > Duration::from_secs(12) {
                    return Err("Display disconnected".into());
                }
                if !live {
                    live = true;
                    let _ = tx.send(Ok(()));
                }
            } else if start.elapsed() > Duration::from_secs(20) {
                return Err("No video request · check TV and firewall".into());
            }
            thread::sleep(Duration::from_millis(60));
        }
        Ok(())
    });
    stop.store(true, Ordering::Release);
    drop(encoder);
    if matches!(device.protocol, Protocol::Dlna { .. }) {
        if let Ok(c) = client(device.local) {
            device.release(&c, &url)
        }
    }
    result
}
struct Service {
    peer: Ipv4Addr,
    probe: Option<Ipv4Addr>,
    path: String,
    segments: Segments,
    stop: Stop,
    mime: &'static str,
    hls: bool,
    seen: Mutex<Option<Instant>>,
}
impl Service {
    fn listen(&self, listener: TcpListener) {
        while !self.stop.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, peer))
                    if peer.ip() == self.peer || self.probe.is_some_and(|ip| peer.ip() == ip) =>
                {
                    let _ = self.serve(&mut stream);
                }
                _ => thread::sleep(Duration::from_millis(12)),
            }
        }
    }
    fn serve(&self, s: &mut TcpStream) -> std::io::Result<()> {
        s.set_nonblocking(false)?;
        s.set_read_timeout(Some(Duration::from_secs(1)))?;
        s.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut buf = [0; 8192];
        let mut len = 0;
        let start = Instant::now();
        while !buf[..len].ends_with(b"\r\n\r\n") {
            if self.stop.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(2) {
                return Ok(());
            }
            let n = s.read(&mut buf[len..])?;
            if n == 0 {
                return Ok(());
            }
            len += n
        }
        let Ok(headers) = std::str::from_utf8(&buf[..len]) else {
            return Ok(());
        };
        let mut parts = headers
            .lines()
            .next()
            .unwrap_or_default()
            .split_whitespace();
        let method = parts.next().unwrap_or_default();
        let Some(file) = parts.next().and_then(|u| u.strip_prefix(&self.path)) else {
            return Ok(());
        };
        let head = method == "HEAD";
        if method == "OPTIONS" && self.hls {
            return s.write_all(b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Range, Content-Type\r\nConnection: close\r\n\r\n");
        }
        if !head && method != "GET" {
            return Ok(());
        }
        if self.hls {
            let (mime, bytes) = {
                let list = self.segments.lock().unwrap();
                if file == "live.m3u8" {
                    let Some((first, _)) = list.front() else {
                        return Ok(());
                    };
                    let mut body=format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{first}\n");
                    for (n, _) in list.iter() {
                        body.push_str(&format!("#EXTINF:1.000,\n{n}.ts\n"))
                    }
                    (self.mime, Arc::new(body.into_bytes()))
                } else if let Some((_, data)) = list.iter().find(|(i, _)| file == format!("{i}.ts"))
                {
                    ("video/mp2t", data.clone())
                } else {
                    drop(list);
                    return s.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
                }
            };
            write!(s,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len())?;
            if !head && !self.stop.load(Ordering::Acquire) {
                s.write_all(&bytes)?;
                if file != "live.m3u8" && s.peer_addr()?.ip() == self.peer {
                    *self.seen.lock().unwrap() = Some(Instant::now())
                }
            }
        } else if file == "live.ts" {
            write!(s,"HTTP/1.1 200 OK\r\nContent-Type: {}\r\nConnection: close\r\nAccept-Ranges: none\r\nCache-Control: no-store\r\ntransferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: DLNA.ORG_OP=00;DLNA.ORG_CI=1;DLNA.ORG_FLAGS=01700000000000000000000000000000\r\n\r\n",self.mime)?;
            if head {
                return Ok(());
            }
            let mut next = None;
            while !self.stop.load(Ordering::Acquire) {
                let item = {
                    let list = self.segments.lock().unwrap();
                    match next {
                        None => list.back().cloned(),
                        Some(sequence) => list.iter().find(|(n, _)| *n >= sequence).cloned(),
                    }
                };
                if let Some((n, bytes)) = item {
                    s.write_all(&bytes)?;
                    *self.seen.lock().unwrap() = Some(Instant::now());
                    next = Some(n + 1)
                } else {
                    thread::sleep(Duration::from_millis(12))
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
