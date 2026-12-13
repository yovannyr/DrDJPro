//! Update UI state lives on the event loop; HTTPS, checksum and disk writes run in one worker.
use crate::AppWindow;
use drdjpro_ui_spike::providers::update::{
    self, Config, Release, ReleaseChannel, UpdateCheckResult, UpdateChecker,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    io::Write,
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

enum ResultEvent {
    Check(UpdateCheckResult),
    Package(Result<PathBuf, String>),
}
pub(crate) struct Updates {
    checkers: [Arc<UpdateChecker>; 2],
    release: RefCell<Option<Release>>,
    rx: RefCell<Option<mpsc::Receiver<ResultEvent>>>,
    cancel: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    last: Cell<u64>,
    user_checked: Cell<bool>,
}
fn log_event(message: &str) {
    eprintln!("Update: {message}");
    let Some(dir) = dirs::data_local_dir().map(|d| d.join("DrDJPro")) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("updates.log");
    let full = path.metadata().is_ok_and(|m| m.len() > 128 * 1024);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(full)
        .append(!full)
        .open(path)
    {
        let _ = writeln!(f, "{} {message}", chrono::Utc::now().to_rfc3339());
    }
}
impl Updates {
    pub(crate) fn wire(ui: &AppWindow) -> Rc<Self> {
        let this = Rc::new(Self {
            checkers: [ReleaseChannel::Stable, ReleaseChannel::Beta].map(|channel| {
                Arc::new(UpdateChecker::new(Config {
                    channel,
                    ..Default::default()
                }))
            }),
            release: RefCell::new(None),
            rx: RefCell::new(None),
            cancel: Arc::new(AtomicBool::new(false)),
            bytes: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
            last: Cell::new(0),
            user_checked: Cell::new(false),
        });
        ui.set_app_version(update::APP_VERSION.into());
        let weak = Rc::downgrade(&this);
        let window = ui.as_weak();
        ui.on_check_updates(move |beta| {
            if let (Some(s), Some(ui)) = (weak.upgrade(), window.upgrade()) {
                s.user_checked.set(true);
                s.check(&ui, beta as usize, true);
            }
        });
        let weak = Rc::downgrade(&this);
        let window = ui.as_weak();
        ui.on_stage_update(move || {
            if let (Some(s), Some(ui)) = (weak.upgrade(), window.upgrade()) {
                s.download(&ui);
            }
        });
        let weak = Rc::downgrade(&this);
        ui.on_cancel_update(move || {
            if let Some(s) = weak.upgrade() {
                s.cancel.store(true, Ordering::Release);
            }
        });
        let weak = Rc::downgrade(&this);
        let window = ui.as_weak();
        slint::Timer::single_shot(Duration::from_secs(3), move || {
            if let (Some(s), Some(ui)) = (weak.upgrade(), window.upgrade()) {
                if !s.user_checked.get() {
                    s.check(&ui, 0, false);
                }
            }
        });
        this
    }
    fn run(&self, ui: &AppWindow, job: impl FnOnce() -> ResultEvent + Send + 'static) {
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("release-update".into())
            .spawn(move || {
                let _ = tx.send(job());
            }) {
            Ok(_) => {
                *self.rx.borrow_mut() = Some(rx);
                ui.set_update_busy(true);
            }
            Err(e) => {
                ui.set_update_downloading(false);
                ui.set_update_message(e.to_string().into());
            }
        }
    }
    fn check(&self, ui: &AppWindow, channel: usize, manual: bool) {
        if self.rx.borrow().is_some() {
            return;
        }
        self.release.borrow_mut().take();
        ui.set_update_available(false);
        ui.set_update_notes("".into());
        ui.set_update_message("Checking GitHub Releases…".into());
        let checker = Arc::clone(&self.checkers[channel]);
        self.run(ui, move || {
            log_event(if channel == 0 {
                "Checking stable channel"
            } else {
                "Checking beta channel"
            });
            let result = if manual {
                checker.check_manual()
            } else {
                checker.check()
            };
            log_event(&result.status_message());
            ResultEvent::Check(result)
        });
    }
    fn download(&self, ui: &AppWindow) {
        if self.rx.borrow().is_some() {
            return;
        }
        let Some(release) = self.release.borrow().clone() else {
            return;
        };
        self.bytes.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.last.set(u64::MAX);
        self.cancel.store(false, Ordering::Release);
        ui.set_update_downloading(true);
        let bytes = Arc::clone(&self.bytes);
        let total = Arc::clone(&self.total);
        let cancel = Arc::clone(&self.cancel);
        self.run(ui, move || {
            log_event(&format!("Staging {}", release.version));
            let result = dirs::cache_dir()
                .ok_or_else(|| "Update cache unavailable".to_string())
                .and_then(|dir| {
                    update::stage(
                        &release.version,
                        &release.download_urls,
                        &dir.join("DrDJPro").join("updates"),
                        |n, max| {
                            total.store(max.unwrap_or(0), Ordering::Relaxed);
                            bytes.store(n, Ordering::Release);
                        },
                        || cancel.load(Ordering::Acquire),
                    )
                });
            log_event(
                result
                    .as_ref()
                    .map_or_else(|e| e.as_str(), |_| "Staged package checksum verified"),
            );
            ResultEvent::Package(result)
        });
    }
    pub(crate) fn poll(&self, ui: &AppWindow) {
        let result = match self.rx.borrow().as_ref() {
            Some(r) => r.try_recv(),
            None => return,
        };
        let event = match result {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Disconnected) => {
                ResultEvent::Package(Err("Update worker stopped".into()))
            }
            Err(mpsc::TryRecvError::Empty) => {
                if ui.get_update_downloading() {
                    let n = self.bytes.load(Ordering::Acquire);
                    let total = self.total.load(Ordering::Relaxed);
                    if self.last.replace(n) != n {
                        ui.set_update_message(
                            match (u128::from(n.min(total)) * 100).checked_div(u128::from(total)) {
                                Some(percent) => format!("{n} / {total} bytes · {percent}%"),
                                None => format!("{n} bytes"),
                            }
                            .into(),
                        );
                    }
                }
                return;
            }
        };
        self.rx.borrow_mut().take();
        ui.set_update_busy(false);
        ui.set_update_downloading(false);
        match event {
            ResultEvent::Check(result) => {
                ui.set_update_message(result.status_message().into());
                if result.error.is_none() && result.update_available {
                    if let Some(release) = result.latest_release {
                        ui.set_update_version(release.version.clone().into());
                        ui.set_update_notes(release.body.clone().unwrap_or_default().into());
                        ui.set_update_available(true);
                        *self.release.borrow_mut() = Some(release);
                    }
                }
            }
            ResultEvent::Package(Ok(path)) => {
                ui.set_update_message(format!("Checksum verified. Package saved at {}. Automatic installation requires a signed release.",path.display()).into());
            }
            ResultEvent::Package(Err(e)) => ui.set_update_message(e.into()),
        }
    }
}
impl Drop for Updates {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
