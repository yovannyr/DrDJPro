//! Local video containers, bounded subprocess I/O and extraction for the native audio decks.
use crate::cancellation::Cancellation;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

pub(crate) fn demux(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" | "mov" => Some("mov"),
        "webm" => Some("matroska"),
        _ => None,
    }
}
pub(crate) fn tool(name: &str) -> Result<Command, String> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let path = std::env::var_os("PATH")
        .and_then(|v| {
            std::env::split_paths(&v)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(&exe))
                .find(|p| p.is_file())
        })
        .ok_or("FFmpeg and FFprobe are required for video mixing.")?;
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    Ok(cmd)
}
pub(crate) fn local_input(cmd: &mut Command, path: &Path) -> Result<(), String> {
    cmd.args([
        "-protocol_whitelist",
        "file,pipe",
        "-f",
        demux(path).ok_or("Choose MP4, MOV or WebM.")?,
        "-i",
    ])
    .arg(path);
    Ok(())
}
fn run<T: Send>(
    mut cmd: Command,
    cancel: &Cancellation,
    seconds: u64,
    read: impl FnOnce(ChildStdout) -> Result<T, String> + Send,
) -> Result<T, String> {
    cancel.check()?;
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = child.stdout.take().ok_or("Missing video stream.")?;
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || read(stdout));
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let status = loop {
            if cancel.is_cancelled() || Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Video operation cancelled or timed out.".into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(12)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e.to_string());
                }
            }
        };
        let result = reader.join().map_err(|_| "Video worker stopped.")??;
        if !status.success() {
            return Err("The installed decoder could not read this stream.".into());
        }
        Ok(result)
    })
}
fn bytes(cmd: Command, cancel: &Cancellation, limit: usize) -> Result<Vec<u8>, String> {
    run(cmd, cancel, 45, move |out| {
        let mut v = Vec::new();
        out.take(limit as u64 + 1)
            .read_to_end(&mut v)
            .map_err(|e| e.to_string())?;
        if v.len() > limit {
            return Err("Video decoder exceeded its output limit.".into());
        }
        Ok(v)
    })
}
#[derive(Clone)]
pub(crate) struct Media {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
    pub codec: String,
    pub audio: bool,
}
pub(crate) fn load(path: &Path, cancel: &Cancellation) -> Result<(Media, Vec<u8>), String> {
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err("Select a local video file.".into());
    }
    let mut probe = tool("ffprobe")?;
    probe.args([
        "-show_entries",
        "stream=codec_type,codec_name,width,height,avg_frame_rate,duration:format=duration",
        "-of",
        "json",
    ]);
    local_input(&mut probe, &path)?;
    let doc: serde_json::Value =
        serde_json::from_slice(&bytes(probe, cancel, 262144)?).map_err(|e| e.to_string())?;
    let streams = doc["streams"].as_array().ok_or("Missing video stream.")?;
    let stream = streams
        .iter()
        .find(|s| s["codec_type"] == "video")
        .ok_or("Missing video stream.")?;
    let duration = stream["duration"]
        .as_str()
        .and_then(|n| n.parse::<f64>().ok())
        .or_else(|| doc["format"]["duration"].as_str()?.parse().ok())
        .filter(|v| v.is_finite() && *v > 0. && *v <= 604800.)
        .ok_or("Video duration unavailable.")?;
    let fps = stream["avg_frame_rate"]
        .as_str()
        .and_then(|r| r.split_once('/'))
        .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
        .filter(|n| n.is_finite() && *n > 0.)
        .unwrap_or(0.);
    let size = |name: &str| {
        stream[name]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=8192).contains(n))
            .ok_or_else(|| "Unsupported video dimensions.".to_string())
    };
    let (width, height) = (size("width")?, size("height")?);
    if u64::from(width) * u64::from(height) > 33_177_600 {
        return Err("Unsupported video dimensions.".into());
    }
    let audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let mut cmd = tool("ffmpeg")?;
    cmd.args(["-nostdin", "-threads", "2"]);
    local_input(&mut cmd, &path)?;
    cmd.args([
        "-map",
        "0:v:0",
        "-frames:v",
        "1",
        "-vf",
        "scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2",
        "-pix_fmt",
        "rgb24",
        "-threads",
        "1",
        "-f",
        "rawvideo",
        "pipe:1",
    ]);
    let thumb = bytes(cmd, cancel, 160 * 90 * 3)?;
    if thumb.len() != 160 * 90 * 3 {
        return Err("Missing video thumbnail.".into());
    }
    Ok((
        Media {
            path,
            width,
            height,
            fps,
            duration,
            codec: stream["codec_name"].as_str().unwrap_or("").into(),
            audio,
        },
        thumb,
    ))
}
pub(crate) fn audio(
    path: &Path,
    limit: usize,
    cancel: &Cancellation,
) -> Result<(u16, u32, Vec<f32>), String> {
    let mut cmd = tool("ffmpeg")?;
    cmd.args(["-nostdin", "-threads", "2"]);
    local_input(&mut cmd, path)?;
    cmd.args([
        "-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "2", "-ar", "48000", "-f", "f32le", "pipe:1",
    ]);
    let pcm = run(cmd, cancel, 300, move |mut out| {
        let mut values = Vec::new();
        let mut buf = [0u8; 16384];
        let mut carry = 0;
        loop {
            let n = out.read(&mut buf[carry..]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let len = n + carry;
            let count = len / 4;
            if values.len() + count > limit {
                return Err("Video audio exceeds the deck PCM limit.".into());
            }
            let required = values.len() + count;
            if required > values.capacity() {
                let capacity = values.capacity().saturating_mul(2).max(required).min(limit);
                values
                    .try_reserve_exact(capacity - values.len())
                    .map_err(|_| "Insufficient memory for video audio.")?;
            }
            for b in buf[..count * 4].as_chunks::<4>().0 {
                let sample = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                values.push(if sample.is_finite() { sample } else { 0. });
            }
            carry = len % 4;
            buf.copy_within(count * 4..len, 0);
        }
        if carry != 0 || values.is_empty() || values.len() % 2 != 0 {
            return Err("No complete video audio frames.".into());
        }
        Ok(values)
    })?;
    Ok((2, 48000, pcm))
}
