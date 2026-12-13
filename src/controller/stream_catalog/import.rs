use serde::Deserialize;
use std::{collections::HashSet, io::Read, path::Path, sync::Arc};
use url::Url;

const MAX_BYTES: u64 = 8 * 1024 * 1024;
pub(super) const MAX_TRACKS: usize = 12000;
#[derive(Clone)]
pub(super) struct Track {
    pub service: &'static str,
    pub url: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub seconds: Option<f64>,
    pub bpm: Option<f64>,
    pub key: String,
    pub playlist: Arc<str>,
    pub search: String,
    pub artwork: String,
    pub availability: String,
    pub blocked: bool,
    pub preview: bool,
}
fn address(raw: &str) -> Option<(&'static str, String)> {
    fn spotify(id: &str) -> Option<(&'static str, String)> {
        (id.len() == 22 && id.bytes().all(|c| c.is_ascii_alphanumeric()))
            .then(|| ("Spotify", format!("https://open.spotify.com/track/{id}")))
    }
    if let Some(id) = raw.strip_prefix("spotify:track:") {
        return spotify(id);
    }
    if raw.len() > 1000 {
        return None;
    }
    let u = Url::parse(raw.trim()).ok()?;
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
    {
        return None;
    }
    let segments = u.path().trim_matches('/').split('/').collect::<Vec<_>>();
    match (u.host_str()?, segments.as_slice()) {
        ("open.spotify.com", ["track", id]) => spotify(id),
        ("open.spotify.com", [locale, "track", id]) if locale.starts_with("intl-") => spotify(id),
        (
            "tidal.com" | "www.tidal.com" | "listen.tidal.com",
            ["track", id] | ["browse", "track", id],
        ) if !id.is_empty() && id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit()) => {
            Some(("TIDAL", format!("https://tidal.com/browse/track/{id}")))
        }
        ("soundcloud.com" | "www.soundcloud.com", [artist, title])
            if !matches!(
                *artist,
                "discover" | "you" | "stream" | "search" | "settings" | "pages"
            ) && [artist, title].iter().all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            }) =>
        {
            Some((
                "SoundCloud",
                format!("https://soundcloud.com/{artist}/{title}"),
            ))
        }
        _ => None,
    }
}
fn field(s: &str) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}
struct Import {
    playlist: Arc<str>,
    tracks: Vec<Track>,
    seen: HashSet<String>,
    skipped: usize,
}
impl Import {
    fn add(&mut self, raw: &str, metadata: Fields<'_>) -> Result<(), String> {
        let Fields {
            title,
            artist,
            album,
            genre,
            seconds,
            bpm,
            key,
        } = metadata;
        let Some((service, url)) = address(raw) else {
            self.skipped += 1;
            return Ok(());
        };
        if !self.seen.insert(url.clone()) {
            return Ok(());
        }
        if self.tracks.len() >= MAX_TRACKS {
            return Err("Streaming catalog is too large.".into());
        }
        let (title, artist, album, genre, key) = (
            field(title),
            field(artist),
            field(album),
            field(genre),
            field(key),
        );
        let title = if title.is_empty() { url.clone() } else { title };
        let search =
            format!("{title}\n{artist}\n{album}\n{}\n{service}", self.playlist).to_lowercase();
        self.tracks.push(Track {
            service,
            url,
            title,
            artist,
            album,
            genre,
            seconds: seconds.filter(|s| s.is_finite() && *s > 0.),
            bpm: bpm.filter(|n| n.is_finite() && *n > 0.),
            key,
            playlist: self.playlist.clone(),
            search,
            artwork: String::new(),
            availability: String::new(),
            blocked: false,
            preview: false,
        });
        Ok(())
    }
}
#[derive(Default)]
struct Fields<'a> {
    title: &'a str,
    artist: &'a str,
    album: &'a str,
    genre: &'a str,
    seconds: Option<f64>,
    bpm: Option<f64>,
    key: &'a str,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct SpotifyTrack {
    uri: String,
    track: String,
    artist: String,
    album: String,
}
#[derive(Deserialize)]
struct Library {
    tracks: Vec<SpotifyTrack>,
}
pub(super) fn read(path: &Path) -> Result<(Vec<Track>, usize), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Select a playlist file.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Streaming catalog is too large.".into());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "Select a UTF-8 playlist file.")?
        .trim_start_matches('\u{feff}');
    let name = field(&path.file_stem().unwrap_or_default().to_string_lossy());
    let mut c = Import {
        playlist: Arc::from(name),
        tracks: Vec::new(),
        seen: HashSet::new(),
        skipped: 0,
    };
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "json" => {
            let library: Library =
                serde_json::from_str(text).map_err(|_| "Expected a Spotify YourLibrary export.")?;
            for t in library.tracks {
                c.add(
                    &t.uri,
                    Fields {
                        title: &t.track,
                        artist: &t.artist,
                        album: &t.album,
                        ..Default::default()
                    },
                )?;
            }
        }
        "m3u8" | "m3u" => {
            let mut row = Fields::default();
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                if let Some(v) = line.strip_prefix("#EXTINF:") {
                    if let Some((d, label)) = v.split_once(',') {
                        row.seconds = d.parse().ok();
                        (row.artist, row.title) = label.split_once(" - ").unwrap_or(("", label));
                    }
                } else if let Some(v) = line.strip_prefix("#EXTGENRE:") {
                    row.genre = v
                } else if let Some(v) = line.strip_prefix("#EXTALB:") {
                    row.album = v
                } else if let Some(v) = line.strip_prefix("#EXTART:") {
                    row.artist = v
                } else if let Some(v) = line.strip_prefix("#EXTBPM:") {
                    row.bpm = v.trim().parse().ok()
                } else if let Some(v) = line.strip_prefix("#EXTKEY:") {
                    row.key = v
                } else if !line.starts_with('#') {
                    c.add(line, std::mem::take(&mut row))?;
                }
            }
        }
        _ => return Err("Select a playlist file.".into()),
    }
    if c.tracks.is_empty() {
        return Err("No supported streaming track links found.".into());
    }
    Ok((c.tracks, c.skipped))
}
