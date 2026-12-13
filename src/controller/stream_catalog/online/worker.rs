//! One worker per service. Tokens never travel on UI channels.
use super::{api, auth, Page, Query, Service};
use drdjpro_ui_spike::providers::credentials::Vault;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const KEY: &str = "music.oauth.v1";
const TTL: Duration = Duration::from_secs(240);

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Task {
    Restore,
    Connect,
    Disconnect,
    Get(Query, usize, Option<String>),
    Clear,
}

pub(super) struct Reply {
    pub connected: bool,
    pub persistent: bool,
    pub result: Result<Page, String>,
}

pub(super) struct Client {
    tx: SyncSender<Task>,
    pub rx: Receiver<Reply>,
    cancel: Arc<AtomicBool>,
}

pub(super) fn path(service: Service) -> Result<PathBuf, String> {
    Ok(dirs::data_local_dir()
        .ok_or("Application data folder unavailable")?
        .join("DrDJPro")
        .join(format!("music-{}.sqlite3", service.name())))
}

impl Client {
    pub fn spawn(service: Service) -> Result<Self, String> {
        let (tx, requests) = mpsc::sync_channel(1);
        let (replies, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::Builder::new()
            .name(format!("music-{}", service.name()))
            .spawn(move || {
                let mut session = None;
                while let Ok(task) = requests.recv() {
                    let result = (|| {
                        if session.is_none() {
                            session = Some(Session::open(service)?);
                        }
                        session
                            .as_mut()
                            .ok_or("Credential store unavailable")?
                            .handle(task, &flag)
                    })();
                    let connected = session.as_ref().is_some_and(|s| s.token.is_some());
                    let persistent = session.as_ref().is_some_and(|s| s.vault.is_persistent());
                    if replies
                        .send(Reply {
                            connected,
                            persistent,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|_| "Cannot start music service")?;
        Ok(Self { tx, rx, cancel })
    }

    pub fn send(&self, task: Task) -> Result<(), String> {
        self.cancel.store(false, Ordering::Release);
        self.tx
            .try_send(task)
            .map_err(|_| "Music service not available".into())
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Session {
    service: Service,
    vault: Vault,
    token: Option<auth::Token>,
    cache: VecDeque<(Task, Instant, Page)>,
}

impl Session {
    fn open(service: Service) -> Result<Self, String> {
        let db = path(service)?;
        std::fs::create_dir_all(db.parent().ok_or("Invalid music directory")?)
            .map_err(|_| "Cannot open the music directory")?;
        Ok(Self {
            service,
            vault: Vault::open(db)?,
            token: None,
            cache: VecDeque::new(),
        })
    }

    fn keep(&mut self, next: auth::Token) -> Result<(), String> {
        let bytes =
            Zeroizing::new(serde_json::to_vec(&next).map_err(|_| "Cannot protect authorization")?);
        self.vault.store(KEY, bytes.as_slice())?;
        self.token = Some(next);
        Ok(())
    }

    fn handle(&mut self, task: Task, cancel: &AtomicBool) -> Result<Page, String> {
        match &task {
            Task::Restore => {
                let Some(bytes) = self.vault.retrieve(KEY)? else {
                    return Ok(Page::default());
                };
                let bytes = Zeroizing::new(bytes);
                self.token = Some(
                    serde_json::from_slice(bytes.as_slice())
                        .map_err(|_| "Cannot read authorization. Connect again.")?,
                );
            }
            Task::Connect => {
                let token = auth::connect(self.service, cancel)?;
                if cancel.load(Ordering::Acquire) {
                    return Err("Sign-in cancelled".into());
                }
                self.keep(token)?;
                self.cache.clear();
            }
            Task::Disconnect => {
                self.vault.delete(KEY)?;
                self.cache.clear();
                if let Some(old) = self.token.take() {
                    auth::revoke(self.service, &old)?;
                }
                return Ok(Page::default());
            }
            Task::Clear => {
                self.cache.clear();
                return Ok(Page::default());
            }
            Task::Get(query, offset, cursor) => {
                self.cache.retain(|(_, at, _)| at.elapsed() < TTL);
                if let Some((_, _, hit)) = self.cache.iter().find(|(key, _, _)| key == &task) {
                    return Ok(hit.clone());
                }
                let page = self.fetch(query, *offset, cursor.as_deref())?;
                if self.cache.len() >= 8 {
                    self.cache.pop_front();
                }
                self.cache.push_back((task, Instant::now(), page.clone()));
                return Ok(page);
            }
        }
        self.fetch(&Query::Account, 0, None)
    }

    fn current(&self) -> Result<&auth::Token, String> {
        self.token
            .as_ref()
            .ok_or_else(|| "Connect this service first".into())
    }

    fn fetch(
        &mut self,
        query: &Query,
        offset: usize,
        cursor: Option<&str>,
    ) -> Result<Page, String> {
        if self.current()?.expires_soon() {
            self.keep(auth::refresh(self.service, self.current()?)?)?;
        }
        let request = |session: &Self| {
            api::fetch(
                session.service,
                session.current()?.access(),
                query,
                offset,
                cursor,
            )
        };
        match request(self) {
            Err(e) if e == "unauthorized" => {
                self.keep(auth::refresh(self.service, self.current()?)?)?;
                request(self).map_err(|e| {
                    if e == "unauthorized" {
                        "Authorization expired. Disconnect and reconnect.".into()
                    } else {
                        e
                    }
                })
            }
            result => result,
        }
    }
}
