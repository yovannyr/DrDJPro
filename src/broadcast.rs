//! Live encoder configuration. Stream keys and platform tokens are session-only.
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};
mod bridge;
pub(crate) mod catalog;
mod platform;
pub(crate) mod session;
pub(crate) use platform::Account;
pub(crate) const NAMES: [&str; 4] = ["Twitch", "YouTube Live", "Facebook Live", "Custom RTMP"];
const ENDPOINTS: [&str; 3] = [
    "rtmps://live.twitch.tv:443/app",
    "rtmps://a.rtmps.youtube.com:443/live2",
    "rtmps://live-api-s.facebook.com:443/rtmp",
];
/// Coordinates are relative to the output frame. Text size is a percentage of its height.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Placement {
    pub x: u32,
    pub y: u32,
    pub size: u32,
    pub opacity: u32,
    pub visible: bool,
}

impl Placement {
    pub fn valid(self) -> bool {
        self.x <= 95 && self.y <= 95 && (1..=12).contains(&self.size) && self.opacity <= 100
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Config {
    pub platform: i32,
    pub preset: i32,
    pub server: String,
    pub title: String,
    pub description: String,
    pub category: String,
    pub tags: String,
    pub social: String,
    pub logo: String,
    pub show_track: bool,
    pub show_viewers: bool,
    pub show_chat: bool,
    pub x: u32,
    pub y: u32,
    pub size: u32,
    pub layers: Option<[Placement; 5]>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            platform: 0,
            preset: 1,
            server: String::new(),
            title: String::new(),
            description: String::new(),
            category: String::new(),
            tags: String::new(),
            social: String::new(),
            logo: String::new(),
            show_track: true,
            show_viewers: false,
            show_chat: false,
            x: 4,
            y: 78,
            size: 4,
            layers: None,
        }
    }
}
impl Config {
    /// Old profiles had one shared label. Keep its origin and existing visibility choices.
    pub fn placement(&self, index: usize) -> Placement {
        if let Some(p) = self.layers.as_ref().and_then(|layers| layers.get(index)) {
            return *p;
        }
        let (x, y, visible) = match index {
            0 => (self.x, self.y, self.show_track),
            1 => (2, 2, true),
            2 => (
                self.x,
                self.y.saturating_add(self.size).saturating_add(2).min(95),
                true,
            ),
            3 => (76, 4, self.show_viewers),
            _ => (self.x, 62, self.show_chat),
        };
        Placement {
            x,
            y,
            size: self.size,
            opacity: 100,
            visible,
        }
    }

    pub fn format(&self) -> (u32, u32, u32, u32) {
        [
            (854, 480, 30, 1500),
            (1280, 720, 30, 3000),
            (1920, 1080, 30, 6000),
            (1920, 1080, 60, 9000),
        ][self.preset.clamp(0, 3) as usize]
    }
    pub fn endpoint(&self) -> Result<Url, String> {
        let raw = match self.platform {
            0..=2 => ENDPOINTS[self.platform as usize],
            3 => self.server.trim(),
            _ => return Err("Unknown streaming platform.".into()),
        };
        let url = Url::parse(raw).map_err(|_| "Invalid ingest server address.")?;
        let path = url.path().trim_matches('/');
        if raw.len() > 512
            || raw
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            || !matches!(url.scheme(), "rtmp" | "rtmps")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || path.is_empty()
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        {
            return Err(
                "Enter the RTMP(S) server and application only. Enter the key separately.".into(),
            );
        }
        Ok(url)
    }
    pub fn validate(&self) -> Result<(), String> {
        self.endpoint()?;
        if !(0..4).contains(&self.preset)
            || self.x > 95
            || self.y > 95
            || !(1..=12).contains(&self.size)
            || self
                .layers
                .is_some_and(|layers| layers.iter().any(|p| !p.valid()))
            || [
                &self.title,
                &self.description,
                &self.category,
                &self.tags,
                &self.social,
                &self.logo,
            ]
            .into_iter()
            .any(|s| s.len() > 2048 || s.chars().any(|c| c.is_control() && c != '\n'))
        {
            return Err("Invalid broadcast settings.".into());
        }
        Ok(())
    }
}
/// Shared bounds for the editor and FFmpeg. Called on a worker thread only.
pub(crate) fn logo_path(raw: &str) -> Result<&std::path::Path, String> {
    use std::{io::Read, path::Path};
    let path = Path::new(raw);
    let error = "Choose a local PNG logo under 4 MiB.";
    if !path.is_absolute()
        || raw.starts_with(r"\\")
        || raw.starts_with("//")
        || path
            .extension()
            .and_then(|s| s.to_str())
            .is_none_or(|s| !s.eq_ignore_ascii_case("png"))
        || path
            .symlink_metadata()
            .map_or(true, |m| !m.is_file() || m.len() > 4 << 20)
    {
        return Err(error.into());
    }
    let mut header = [0; 24];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|_| error)?;
    let width = u32::from_be_bytes(header[16..20].try_into().map_err(|_| error)?);
    let height = u32::from_be_bytes(header[20..24].try_into().map_err(|_| error)?);
    if &header[..8] != b"\x89PNG\r\n\x1a\n"
        || &header[12..16] != b"IHDR"
        || !(1..=16_777_216).contains(&width.saturating_mul(height))
    {
        return Err(error.into());
    }
    Ok(path)
}

/// Reach the ingest host without publishing a key or any media.
pub(crate) fn preflight(config: &Config) -> Result<(), String> {
    let url = config.endpoint()?;
    let host = url
        .host_str()
        .ok_or("Missing server")?
        .trim_matches(['[', ']']);
    let tls = url.scheme() == "rtmps";
    let port = url.port().unwrap_or(if tls { 443 } else { 1935 });
    let timeout = Duration::from_secs(3);
    let mut addrs = (host, port)
        .to_socket_addrs()
        .map_err(|_| "Ingest DNS lookup failed.")?;
    let socket = addrs
        .by_ref()
        .take(4)
        .find_map(|addr| TcpStream::connect_timeout(&addr, timeout).ok())
        .ok_or("Ingest connection failed.")?;
    if tls {
        socket
            .set_read_timeout(Some(timeout))
            .and_then(|_| socket.set_write_timeout(Some(timeout)))
            .map_err(|_| "Socket unavailable.")?;
        native_tls::TlsConnector::new()
            .map_err(|_| "TLS unavailable.")?
            .connect(host, socket)
            .map_err(|_| "Ingest TLS verification failed.")?;
    }
    Ok(())
}
