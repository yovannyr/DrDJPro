mod import;
mod online;
use super::*;
use crate::{DialogPage, MusicLinkRow, MusicLinks};
use import::Track;

const PAGE: usize = 40;
type Loaded = Result<Option<(Vec<Track>, usize)>, String>;
#[derive(Default)]
pub(super) struct Catalog {
    online: online::Online,
    pending: Option<Receiver<Loaded>>,
    tracks: Vec<Track>,
    results: Vec<usize>,
    offset: usize,
}
impl Catalog {
    fn limits(d: &MusicLinks<'_>) -> Result<(Option<f64>, Option<f64>), String> {
        let number = |raw: slint::SharedString| -> Result<Option<f64>, String> {
            let raw = raw.trim();
            if raw.is_empty() {
                return Ok(None);
            }
            raw.replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0. && *v <= 1000.)
                .map(Some)
                .ok_or("Enter a BPM between 0 and 1000".into())
        };
        let min = number(d.get_lower())?;
        let max = number(d.get_upper())?;
        if min.zip(max).is_some_and(|(lo, hi)| lo > hi) {
            return Err("BPM limits are reversed".into());
        }
        Ok((min, max))
    }

    fn filter(&mut self, d: &MusicLinks<'_>) -> Result<(), String> {
        let (min, max) = match Self::limits(d) {
            Ok(limits) => limits,
            Err(error) => {
                self.results.clear();
                self.offset = 0;
                self.page(d);
                return Err(error);
            }
        };
        let genre = d.get_genre().trim().to_lowercase();
        let key = d.get_key_filter().trim().to_lowercase();
        let query = d.get_query().to_lowercase();
        let words = query.split_whitespace().collect::<Vec<_>>();
        let source = match d.get_source() {
            1 => Some("Spotify"),
            2 => Some("SoundCloud"),
            3 => Some("TIDAL"),
            _ => None,
        };
        self.results.clear();
        self.offset = 0;
        let online = d.get_online_view();
        self.results = self
            .visible_tracks()
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                (source.is_none_or(|s| s == t.service)
                    && (online || words.iter().all(|q| t.search.contains(*q)))
                    && (key.is_empty() || t.key.to_lowercase() == key)
                    && (genre.is_empty() || t.genre.to_lowercase().contains(&genre))
                    && min.is_none_or(|lo| t.bpm.is_some_and(|b| b >= lo))
                    && max.is_none_or(|hi| t.bpm.is_some_and(|b| b <= hi)))
                .then_some(i)
            })
            .collect();
        self.page(d);
        Ok(())
    }
    fn page(&mut self, d: &MusicLinks<'_>) {
        self.load_artwork();
        let rows = self
            .results
            .iter()
            .skip(self.offset)
            .take(PAGE)
            .filter_map(|i| {
                let t = self.visible_tracks().get(*i)?;
                let length = t
                    .seconds
                    .map(|seconds| {
                        let total = seconds as u64;
                        format!("{}:{:02}", total / 60, total % 60)
                    })
                    .unwrap_or_else(|| "—".into());
                let mut details = vec![
                    crate::message_text::native(&t.availability),
                    t.playlist.to_string(),
                    t.album.clone(),
                    t.genre.clone(),
                    length,
                    t.key.clone(),
                ];
                if let Some(bpm) = t.bpm {
                    details.push(format!("{bpm:.1} BPM"));
                }
                details.retain(|v| !v.is_empty());
                Some(MusicLinkRow {
                    id: *i as i32,
                    service: t.service.into(),
                    title: t.title.as_str().into(),
                    artist: t.artist.as_str().into(),
                    detail: details.join(" · ").into(),
                    url: t.url.as_str().into(),
                    artwork: self.online.artwork(t),
                    preview: t.preview,
                    blocked: t.blocked,
                })
            })
            .collect::<Vec<_>>();
        let end = self.offset + rows.len();
        d.set_counter(
            format!(
                "{}–{} / {}",
                if rows.is_empty() { 0 } else { self.offset + 1 },
                end,
                self.results.len()
            )
            .into(),
        );
        d.set_prev(self.offset > 0);
        d.set_more(end < self.results.len());
        d.set_rows(Rc::new(VecModel::from(rows)).into());
    }
    fn load(&mut self, ui: &AppWindow) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Import in progress".into());
        }
        let dialog = ui
            .file_dialog()
            .add_filter("M3U / Spotify YourLibrary", &["m3u", "m3u8", "json"]);
        let (send, reply) = mpsc::channel();
        std::thread::Builder::new()
            .name("music-link-import".into())
            .spawn(move || {
                let result = dialog
                    .pick_file()
                    .map(|path| import::read(&path))
                    .transpose();
                let _ = send.send(result);
            })
            .map_err(|e| e.to_string())?;
        self.pending = Some(reply);
        ui.global::<MusicLinks>().set_busy(true);
        Ok(())
    }
}
impl AudioController {
    pub(super) fn wire_music_links(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.global::<MusicLinks>().on_open_editor(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<MusicLinks>();
            let mut catalog = c.music_links.borrow_mut();
            catalog.online.restore(&d);
            d.set_busy(catalog.pending.is_some() || catalog.online.busy());
            d.set_confirm_disconnect(-1);
            catalog.page(&d);
            drop(catalog);
            ui.open_dialog(DialogPage::MusicLinks);
        });
        let close = ui.as_weak();
        let weak = Rc::downgrade(self);
        ui.global::<MusicLinks>().on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.music_links.borrow().online.cancel();
            }
            if let Some(ui) = close.upgrade() {
                ui.close_dialog(DialogPage::MusicLinks);
            }
        });
        let weak = Rc::downgrade(self);
        ui.global::<MusicLinks>().on_action(move |op, index| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<MusicLinks>();
            let result = c.link_action(&ui, op, index);
            d.set_status(
                result
                    .err()
                    .map_or_else(Default::default, |s| crate::message_text::native(&s).into()),
            );
        });
    }
    fn link_action(&self, ui: &AppWindow, op: i32, index: i32) -> Result<(), String> {
        let d = ui.global::<MusicLinks>();
        let mut c = self.music_links.borrow_mut();
        if c.pending.is_some() {
            return Err("Import in progress".into());
        }
        if matches!(op, 1 | 12..=16) {
            Catalog::limits(&d)?;
        }
        if op == 7 || op >= 10 {
            return c.online_action(&d, op, index);
        }
        if c.online.busy() {
            return Err("Wait for the current request".into());
        }
        match op {
            1 => {
                c.online_action(&d, 16, 0)?;
                return c.load(ui);
            }
            2 => return c.filter(&d),
            3 => c.offset = c.offset.saturating_sub(PAGE),
            4 if c.offset + PAGE < c.results.len() => c.offset += PAGE,
            5 | 6 => {
                let t = c
                    .visible_tracks()
                    .get(index as usize)
                    .ok_or("Link is no longer available")?;
                if op == 5 {
                    webbrowser::open(&t.url).map_err(|_| "Could not open your browser")?;
                } else {
                    let query = t.title.clone();
                    drop(c);
                    ui.close_dialog(DialogPage::MusicLinks);
                    ui.set_library_query(query.into());
                    self.publish_library();
                }
                return Ok(());
            }
            _ => return Err("Unknown playlist action".into()),
        }
        c.page(&d);
        Ok(())
    }
    pub(super) fn reset_music_links(&self) {
        *self.music_links.borrow_mut() = Catalog::default();
        if let Some(ui) = self.ui.upgrade() {
            let d = ui.global::<MusicLinks>();
            ui.close_dialog(DialogPage::MusicLinks);
            d.set_rows(Default::default());
            d.set_accounts(Default::default());
            d.set_connected(Default::default());
            d.set_playlists(Default::default());
            d.set_online_view(false);
            d.set_online_more(false);
            d.set_has_accounts(false);
            d.set_signing_in(false);
            d.set_confirm_disconnect(-1);
            d.set_separate_spotify(false);
            d.set_busy(false);
            d.set_query(Default::default());
            d.set_status(Default::default());
        }
    }
    pub(super) fn poll_music_links(&self) {
        let mut c = self.music_links.borrow_mut();
        if c.pending.is_none() {
            if let Some(ui) = self.ui.upgrade() {
                c.poll_online(&ui.global::<MusicLinks>());
            }
            return;
        }
        let Some(rx) = &c.pending else { return };
        let result = match rx.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Playlist import interrupted".into()),
        };
        c.pending = None;
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<MusicLinks>();
        d.set_busy(false);
        let message = match result {
            Ok(Some((tracks, skipped))) => {
                let n = tracks.len();
                if c.tracks.len() + n > import::MAX_TRACKS {
                    "Clear the list before importing more links".into()
                } else {
                    c.tracks.extend(tracks);
                    match c.filter(&d) {
                        Ok(()) => format!("{n} imported · {skipped} unsupported links"),
                        Err(e) => e,
                    }
                }
            }
            Ok(None) => String::new(),
            Err(e) => e,
        };
        d.set_status(message.into());
    }
}
