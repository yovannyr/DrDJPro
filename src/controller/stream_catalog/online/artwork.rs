//! Fetch only public thumbnails. No provider credentials or files are involved.
use super::Service;
use std::{
    collections::VecDeque,
    io::Read,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    time::Duration,
};
use url::Url;

type Pixels = (u32, u32, Vec<u8>);
type Request = (Service, String);
type Response = (String, Option<Pixels>);

fn fetch(client: &reqwest::blocking::Client, service: Service, raw: &str) -> Option<Pixels> {
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    let trusted = match service {
        Service::Spotify => host == "i.scdn.co",
        Service::SoundCloud => host.ends_with(".sndcdn.com"),
        Service::Tidal => host == "resources.tidal.com",
    };
    if !trusted
        || url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let response = client.get(url).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    const LIMIT: u64 = 1024 * 1024;
    let mut data = Vec::new();
    response.take(LIMIT + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > LIMIT {
        return None;
    }
    crate::cover_art::decode(&data).ok()
}

struct Worker {
    tx: SyncSender<Request>,
    rx: Receiver<Response>,
}

impl Worker {
    fn start() -> Option<Self> {
        let (tx, requests) = mpsc::sync_channel::<Request>(1);
        let (replies, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("music-cover".into())
            .spawn(move || {
                let client = reqwest::blocking::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(5))
                    .build()
                    .ok();
                while let Ok((service, url)) = requests.recv() {
                    let pixels = client.as_ref().and_then(|c| fetch(c, service, &url));
                    if replies.send((url, pixels)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { tx, rx })
    }
}

#[derive(Default)]
pub(super) struct Covers {
    worker: Option<Worker>,
    waiting: bool,
    cache: VecDeque<(String, slint::Image)>,
}

impl Covers {
    pub fn get(&self, url: &str) -> slint::Image {
        if url.is_empty() {
            return Default::default();
        }
        self.cache
            .iter()
            .find(|(k, _)| k == url)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    pub fn request<'a>(&mut self, mut rows: impl Iterator<Item = (&'static str, &'a str)>) {
        if self.waiting {
            return;
        }
        let Some((name, url)) =
            rows.find(|(_, url)| !url.is_empty() && !self.cache.iter().any(|(key, _)| key == url))
        else {
            return;
        };
        let Some(service) = super::SERVICES.into_iter().find(|s| s.name() == name) else {
            return;
        };
        if self.worker.is_none() {
            self.worker = Worker::start();
        }
        if let Some(worker) = &self.worker {
            self.waiting = worker.tx.try_send((service, url.to_owned())).is_ok();
        }
    }

    pub fn poll(&mut self) -> bool {
        if !self.waiting {
            return false;
        }
        let Some(worker) = &self.worker else {
            return false;
        };
        match worker.rx.try_recv() {
            Ok((url, pixels)) => {
                let image = pixels
                    .map(|(w, h, bytes)| {
                        let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
                        buffer.make_mut_bytes().copy_from_slice(&bytes);
                        slint::Image::from_rgba8(buffer)
                    })
                    .unwrap_or_default();
                if self.cache.len() >= 80 {
                    self.cache.pop_front();
                }
                self.cache.push_back((url, image));
                self.waiting = false;
                true
            }
            Err(TryRecvError::Disconnected) => {
                self.waiting = false;
                self.worker = None;
                false
            }
            Err(TryRecvError::Empty) => false,
        }
    }
}
