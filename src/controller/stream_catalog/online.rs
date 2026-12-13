//! Native music service accounts and short-lived catalogue results.
mod api;
mod artwork;
mod auth;
mod tidal;
mod worker;

use super::{Catalog, MusicLinks, Track};
use std::sync::{mpsc::TryRecvError, Arc};
use worker::{Client, Task};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Service {
    Spotify,
    SoundCloud,
    Tidal,
}
const SERVICES: [Service; 3] = [Service::Spotify, Service::SoundCloud, Service::Tidal];

impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::Spotify => "Spotify",
            Self::SoundCloud => "SoundCloud",
            Self::Tidal => "TIDAL",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Query {
    Account,
    Search(String),
    Playlists,
    Tracks(String),
}

#[derive(Clone, Default)]
struct Page {
    account: String,
    items: Vec<Item>,
    playlists: Vec<Playlist>,
    next: Option<usize>,
    cursor: Option<String>,
}

#[derive(Clone)]
struct Playlist {
    id: String,
    name: String,
}

#[derive(Clone, Default)]
struct Item {
    id: String,
    title: String,
    artist: String,
    album: String,
    genre: String,
    key: String,
    url: String,
    artwork: String,
    availability: String,
    bpm: Option<f64>,
    seconds: Option<f64>,
    preview: bool,
    blocked: bool,
}

#[derive(Default)]
struct Lane {
    client: Option<Client>,
    pending: Option<Task>,
    connected: bool,
    persistent: bool,
    account: String,
    error: String,
    next: Option<Task>,
}

impl Lane {
    fn start(&mut self, service: Service, task: Task) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Wait for the current request".into());
        }
        if self.client.is_none() {
            self.client = Some(Client::spawn(service)?);
        }
        self.client
            .as_ref()
            .ok_or("Music service unavailable")?
            .send(task.clone())?;
        self.error.clear();
        self.pending = Some(task);
        Ok(())
    }

    fn poll(&mut self) -> Option<(Task, Option<Page>)> {
        self.pending.as_ref()?;
        let reply = self.client.as_ref()?.rx.try_recv();
        if matches!(reply, Err(TryRecvError::Empty)) {
            return None;
        }
        let task = self.pending.take()?;
        let Ok(reply) = reply else {
            self.client = None;
            self.connected = false;
            self.next = None;
            self.account.clear();
            self.error = "Service interrupted. Connect again.".into();
            return Some((task, None));
        };
        self.connected = reply.connected;
        self.persistent = reply.persistent;
        if !self.connected {
            self.account.clear();
            self.next = None;
        }
        match reply.result {
            Err(message) => {
                self.error = message;
                Some((task, None))
            }
            Ok(mut page) => {
                if !page.account.is_empty() {
                    self.account = std::mem::take(&mut page.account);
                }
                if let Task::Get(query, offset, cursor) = &task {
                    self.next = page
                        .next
                        .filter(|next| {
                            *next > *offset || (page.cursor.is_some() && page.cursor != *cursor)
                        })
                        .map(|next| Task::Get(query.clone(), next, page.cursor.take()));
                }
                Some((task, Some(page)))
            }
        }
    }

    fn label(&self, service: Service) -> String {
        let state = match self.pending {
            Some(Task::Connect) => "Waiting for sign-in…",
            Some(Task::Disconnect) => "Disconnecting…",
            Some(_) => "Loading…",
            None if !self.error.is_empty() => self.error.as_str(),
            None if !self.connected => "Disconnected",
            None if self.account.is_empty() => "Connected",
            None => self.account.as_str(),
        };
        let state = if !self.account.is_empty() && state == self.account.as_str() {
            self.account.clone()
        } else {
            crate::message_text::native(state)
        };
        let session = if self.connected && !self.persistent {
            format!(" · {}", crate::message_text::native("session only"))
        } else {
            String::new()
        };
        format!("{} · {state}{session}", service.name())
    }
}

#[derive(Default)]
pub(super) struct Online {
    lanes: [Lane; 3],
    playlists: Vec<(usize, Playlist)>,
    started: bool,
    showing: bool,
    tracks: Vec<Track>,
    covers: artwork::Covers,
}

impl Online {
    pub(super) fn restore(&mut self, d: &MusicLinks<'_>) {
        if !self.started {
            self.started = true;
            for (lane, service) in self.lanes.iter_mut().zip(SERVICES) {
                if worker::path(service).is_ok_and(|p| p.is_file()) {
                    if let Err(e) = lane.start(service, Task::Restore) {
                        lane.error = e;
                    }
                }
            }
        }
        self.publish(d);
    }

    pub(super) fn busy(&self) -> bool {
        self.lanes.iter().any(|lane| lane.pending.is_some())
    }

    pub(super) fn cancel(&self) {
        for lane in &self.lanes {
            if matches!(lane.pending, Some(Task::Connect)) {
                if let Some(client) = &lane.client {
                    client.cancel();
                }
            }
        }
    }

    fn publish(&self, d: &MusicLinks<'_>) {
        use slint::{ModelRc, SharedString, VecModel};
        use std::rc::Rc;
        let labels = self
            .lanes
            .iter()
            .zip(SERVICES)
            .map(|(lane, service)| SharedString::from(lane.label(service)))
            .collect::<Vec<_>>();
        let states = self
            .lanes
            .iter()
            .map(|lane| lane.connected)
            .collect::<Vec<_>>();
        d.set_accounts(ModelRc::new(VecModel::from(labels)));
        d.set_connected(ModelRc::new(VecModel::from(states)));
        d.set_signing_in(
            self.lanes
                .iter()
                .any(|l| matches!(l.pending, Some(Task::Connect))),
        );
        d.set_busy(self.busy());
        d.set_online_view(self.showing);
        d.set_online_more(self.lanes.iter().any(|l| l.next.is_some()));
        d.set_has_accounts(self.lanes.iter().any(|l| l.connected));
        let titles = self
            .playlists
            .iter()
            .map(|(i, playlist)| {
                SharedString::from(format!("{} · {}", SERVICES[*i].name(), playlist.name))
            })
            .collect::<Vec<_>>();
        d.set_playlists(Rc::new(VecModel::from(titles)).into());
    }

    pub(super) fn artwork(&self, row: &Track) -> slint::Image {
        self.covers.get(&row.artwork)
    }

    fn reset_pages(&mut self) {
        for lane in &mut self.lanes {
            lane.next = None;
        }
    }

    fn clear_tracks(&mut self) {
        self.showing = false;
        self.tracks.clear();
        self.covers = artwork::Covers::default();
    }

    fn sources(&self, source: i32) -> Result<Vec<usize>, String> {
        let mut selected = (0..SERVICES.len())
            .filter(|&i| (source == 0 || source == i as i32 + 1) && self.lanes[i].connected)
            .collect::<Vec<_>>();
        if selected.is_empty() {
            return Err("Connect a music service first".into());
        }
        // Public Spotify access excludes integration with other services.
        // Combined requests require the corresponding partner agreement.
        if selected.len() > 1
            && selected.contains(&0)
            && std::env::var("DRDJ_SPOTIFY_CROSS_SERVICE_APPROVED").as_deref() != Ok("1")
        {
            selected.retain(|i| *i != 0);
        }
        Ok(selected)
    }
}

impl Catalog {
    pub(super) fn visible_tracks(&self) -> &[Track] {
        if self.online.showing {
            &self.online.tracks
        } else {
            &self.tracks
        }
    }

    pub(super) fn online_action(
        &mut self,
        d: &MusicLinks<'_>,
        op: i32,
        index: i32,
    ) -> Result<(), String> {
        let state = &mut self.online;
        if op == 17 {
            state.cancel();
            return Ok(());
        }
        if state.busy() {
            return Err("Wait for the current request".into());
        }
        let selection = index as usize;
        let mut requests = Vec::new();
        match op {
            10 | 11 => {
                let lane = state.lanes.get(selection).ok_or("Select a service")?;
                if op == 10 && lane.connected {
                    d.set_confirm_disconnect(index);
                    return Ok(());
                }
                if op == 11 && (d.get_confirm_disconnect() != index || !lane.connected) {
                    return Err("Confirm the account to disconnect".into());
                }
                d.set_confirm_disconnect(-1);
                requests.push((
                    selection,
                    if op == 10 {
                        Task::Connect
                    } else {
                        Task::Disconnect
                    },
                ));
            }
            12 | 13 => {
                let text = d.get_query().trim().to_owned();
                if op == 12 && (text.is_empty() || text.chars().count() > 200) {
                    return Err("Enter a search term of up to 200 characters".into());
                }
                let selected = state.sources(d.get_source())?;
                let separate =
                    d.get_source() == 0 && state.lanes[0].connected && !selected.contains(&0);
                d.set_separate_spotify(separate);
                state.reset_pages();
                state.clear_tracks();
                state.showing = true;
                state.playlists.clear();
                d.set_playlist_index(-1);
                for i in selected {
                    let query = if op == 12 {
                        Query::Search(text.clone())
                    } else {
                        Query::Playlists
                    };
                    requests.push((i, Task::Get(query, 0, None)));
                }
            }
            14 => {
                let (i, chosen) = state.playlists.get(selection).ok_or("Select a playlist")?;
                requests.push((*i, Task::Get(Query::Tracks(chosen.id.clone()), 0, None)));
                state.reset_pages();
                state.clear_tracks();
                state.showing = true;
                d.set_query(Default::default());
            }
            15 => {
                for (i, lane) in state.lanes.iter().enumerate() {
                    if let Some(next) = &lane.next {
                        requests.push((i, next.clone()));
                    }
                }
            }
            7 | 16 => {
                state.reset_pages();
                state.clear_tracks();
                state.playlists.clear();
                d.set_separate_spotify(false);
                d.set_playlist_index(-1);
                if op == 7 {
                    self.tracks.clear();
                    for (i, lane) in state.lanes.iter().enumerate() {
                        if lane.client.is_some() {
                            requests.push((i, Task::Clear));
                        }
                    }
                }
            }
            _ => return Err("Unknown music service action".into()),
        }
        for (i, task) in requests {
            let lane = &mut state.lanes[i];
            if let Err(e) = lane.start(SERVICES[i], task) {
                lane.error = e;
            }
        }
        state.publish(d);
        self.filter(d)
    }

    pub(super) fn poll_online(&mut self, d: &MusicLinks<'_>) {
        let state = &mut self.online;
        let mut changed = false;
        let mut failure = None;
        let mut playlists = false;
        let mut received = false;
        for (i, service) in SERVICES.into_iter().enumerate() {
            let Some((task, page)) = state.lanes[i].poll() else {
                continue;
            };
            changed = true;
            if matches!(task, Task::Disconnect) && !state.lanes[i].connected {
                state.clear_tracks();
                state.playlists.clear();
                state.reset_pages();
                d.set_separate_spotify(false);
                d.set_playlist_index(-1);
            }
            let Some(page) = page else {
                failure = Some(state.lanes[i].label(service));
                continue;
            };
            let Task::Get(query, _, _) = task else {
                continue;
            };
            received = true;
            if query == Query::Playlists {
                playlists = true;
                for list in page.playlists {
                    if state.playlists.len() >= 1000 {
                        state.lanes[i].next = None;
                        failure = Some("Playlist limit reached".into());
                        break;
                    }
                    if !state
                        .playlists
                        .iter()
                        .any(|(s, p)| *s == i && p.id == list.id)
                    {
                        state.playlists.push((i, list));
                    }
                }
                continue;
            }
            let list: Arc<str> = match &query {
                Query::Tracks(id) => state
                    .playlists
                    .iter()
                    .find(|(s, list)| *s == i && list.id == *id)
                    .map_or("", |(_, p)| p.name.as_str())
                    .into(),
                _ => "".into(),
            };
            for item in page.items {
                if state.tracks.len() >= 2000 {
                    state.lanes[i].next = None;
                    failure = Some("Online track limit reached. Narrow the search.".into());
                    break;
                }
                if item.id.is_empty() || item.url.is_empty() {
                    continue;
                }
                let search = format!("{}\n{}\n{}\n{}", item.title, item.artist, item.album, list)
                    .to_lowercase();
                state.tracks.push(Track {
                    service: service.name(),
                    url: item.url,
                    title: item.title,
                    artist: item.artist,
                    album: item.album,
                    genre: item.genre,
                    seconds: item.seconds,
                    bpm: item.bpm,
                    key: item.key,
                    playlist: list.clone(),
                    search,
                    artwork: item.artwork,
                    availability: item.availability,
                    preview: item.preview,
                    blocked: item.blocked,
                });
            }
        }
        if changed {
            state.publish(d);
            let busy = state.busy();
            let empty = if playlists {
                state.playlists.is_empty()
            } else {
                state.tracks.is_empty()
            };
            let old_offset = self.offset;
            let filtered = self.filter(d);
            if old_offset > 0 && old_offset < self.results.len() {
                self.offset = old_offset;
                self.page(d);
            }
            let label = failure.or_else(|| filtered.err()).unwrap_or_else(|| {
                if received && !busy && (empty || (!playlists && self.results.is_empty())) {
                    "No results found".into()
                } else {
                    String::new()
                }
            });
            d.set_status(crate::message_text::native(&label).into());
        }
        if self.online.covers.poll() {
            self.page(d);
        }
    }

    pub(super) fn load_artwork(&mut self) {
        if !self.online.showing {
            return;
        }
        let rows = self
            .results
            .iter()
            .skip(self.offset)
            .take(super::PAGE)
            .filter_map(|&i| self.online.tracks.get(i))
            .map(|t| (t.service, t.artwork.as_str()));
        self.online.covers.request(rows);
    }
}
