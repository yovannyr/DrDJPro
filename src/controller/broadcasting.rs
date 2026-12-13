mod history;
mod overlays;
use super::*;
use crate::message_text::native as tr;
use crate::{
    broadcast::{self, catalog, session::Job, Account, Config},
    BroadcastDialog, BroadcastHistory, BroadcastLine, DialogPage,
};
use std::time::Instant;
use zeroize::Zeroizing;

enum Reply {
    Profile(
        Box<Config>,
        catalog::History,
        Result<Option<overlays::Thumbnail>, String>,
    ),
    History(catalog::History),
    Logo(Option<overlays::Thumbnail>),
    Status(&'static str),
}
#[derive(Default)]
pub(super) struct State {
    profile: Option<PathBuf>,
    job: Option<Job>,
    request: Option<Receiver<Result<Reply, String>>>,
    refresh: Option<Instant>,
    target: u32,
    chat_count: u64,
    reload_history: bool,
}
fn read(d: &BroadcastDialog<'_>) -> Result<Config, String> {
    let layers = overlays::layers(d)?;
    let value = Config {
        platform: d.get_platform(),
        preset: d.get_preset(),
        server: d.get_server().to_string(),
        title: d.get_title().to_string(),
        description: d.get_description().to_string(),
        category: d.get_category().to_string(),
        tags: d.get_tags().to_string(),
        social: d.get_social().to_string(),
        logo: d.get_logo().to_string(),
        show_track: layers[0].visible,
        show_chat: layers[4].visible,
        show_viewers: layers[3].visible,
        x: layers[0].x,
        y: layers[0].y,
        size: layers[0].size,
        layers: Some(layers),
    };
    value.validate()?;
    Ok(value)
}
fn populate(d: &BroadcastDialog<'_>, c: Config) {
    overlays::populate(d, &c);
    d.set_platform(c.platform);
    d.set_preset(c.preset);
    d.set_server(c.server.into());
    d.set_title(c.title.into());
    d.set_description(c.description.into());
    d.set_category(c.category.into());
    d.set_tags(c.tags.into());
    d.set_social(c.social.into());
    d.set_logo(c.logo.into());
    reset_monitor(d);
}

fn reset_monitor(d: &BroadcastDialog<'_>) {
    d.set_messages(Default::default());
    d.set_audience(Default::default());
    d.set_last_line(Default::default());
    d.set_viewer_text(Default::default());
    d.set_rates(Default::default());
    d.set_metrics(Default::default());
    d.set_now_playing(Default::default());
    d.set_phase(Default::default());
    d.set_health(Default::default());
    d.set_quality(-1);
}
impl State {
    fn request(
        &mut self,
        dialog: &BroadcastDialog<'_>,
        work: impl FnOnce() -> Result<Reply, String> + Send + 'static,
    ) -> Result<(), String> {
        if self.request.is_some() {
            return Err("Broadcast settings busy".into());
        }
        let (send, reply) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("broadcast-profile".into())
            .spawn(move || {
                let _ = send.send(work());
            })
            .map_err(|e| e.to_string())?;
        self.request = Some(reply);
        dialog.set_busy(true);
        Ok(())
    }
}
impl AudioController {
    fn broadcast_path(&self) -> Result<PathBuf, String> {
        if !self.storage_ready.get() {
            return Err("Wait for the library to open".into());
        }
        self.assistant_library
            .borrow()
            .as_ref()
            .filter(|p| p.is_absolute())
            .map(|p| crate::library_store::side_path(p, ".broadcast.sqlite3"))
            .ok_or("Broadcast profile unavailable".into())
    }
    pub(super) fn wire_broadcast(self: &Rc<Self>, ui: &AppWindow) {
        overlays::wire(self, ui);
        let weak = Rc::downgrade(self);
        ui.global::<BroadcastHistory>().on_page(move |offset| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<BroadcastDialog>();
            let mut state = c.broadcasting.borrow_mut();
            let Some(path) = state.profile.clone() else {
                return;
            };
            if state.request.is_some() {
                return;
            }
            if let Err(e) = state.request(&d, move || {
                catalog::history(&path, offset.max(0) as usize).map(Reply::History)
            }) {
                d.set_status(tr(&e).into());
            }
        });
        let weak = Rc::downgrade(self);
        ui.global::<BroadcastDialog>().on_open_editor(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            ui.open_dialog(DialogPage::Broadcast);
            let d = ui.global::<BroadcastDialog>();
            let result = c.broadcast_path().and_then(|path| {
                let mut s = c.broadcasting.borrow_mut();
                if s.profile.as_ref() == Some(&path) || s.request.is_some() {
                    return Ok(());
                }
                populate(&d, Config::default());
                history::reset(&ui);
                d.set_status(tr("Loading…").into());
                s.request(&d, move || {
                    let (profile, history) = catalog::load(&path)?;
                    let image = (!profile.logo.is_empty())
                        .then(|| overlays::Thumbnail::load(profile.logo.clone()))
                        .transpose();
                    Ok(Reply::Profile(Box::new(profile), history, image))
                })
            });
            if let Err(e) = result {
                d.set_status(e.into());
            }
        });
        let close = ui.as_weak();
        ui.global::<BroadcastDialog>().on_dismiss(move || {
            if let Some(ui) = close.upgrade() {
                ui.global::<BroadcastDialog>().set_previewing(false);
                ui.close_dialog(DialogPage::Broadcast);
            }
        });
        let weak = Rc::downgrade(self);
        ui.global::<BroadcastDialog>()
            .on_action(move |op, value, secret, client, channel| {
                let Some(c) = weak.upgrade() else { return };
                let Some(ui) = c.ui.upgrade() else { return };
                let d = ui.global::<BroadcastDialog>();
                let result = c.broadcast_action(
                    &d,
                    op,
                    Zeroizing::new(value.to_string()),
                    Zeroizing::new(secret.to_string()),
                    client.to_string(),
                    channel.to_string(),
                );
                match result {
                    Ok(message) => d.set_status(tr(message).into()),
                    Err(e) => d.set_status(tr(&e).into()),
                }
            });
    }
    fn broadcast_action(
        &self,
        d: &BroadcastDialog<'_>,
        op: i32,
        value: Zeroizing<String>,
        token: Zeroizing<String>,
        client: String,
        channel: String,
    ) -> Result<&'static str, String> {
        let mut state = self.broadcasting.borrow_mut();
        if let Some(job) = state.job.as_ref() {
            return match op {
                5 => {
                    job.pause(!d.get_paused());
                    Ok("Changing stream state…")
                }
                6 => {
                    job.stop();
                    Ok("Stopping…")
                }
                7 => {
                    if value.trim().is_empty()
                        || value.len() > 450
                        || value.chars().any(char::is_control)
                    {
                        return Err("Enter a short, single-line chat message".into());
                    }
                    job.chat(value.to_string())?;
                    Ok("Chat message queued")
                }
                8 => {
                    job.metadata(read(d)?)?;
                    Ok("Channel update queued")
                }
                _ => Err("Stop the current stream first".into()),
            };
        }
        let path = self.broadcast_path()?;
        if state.request.is_some() {
            return Err("Wait for the current operation".into());
        }
        if state.profile.as_ref() != Some(&path) {
            return Err("Wait for the broadcast profile.".into());
        }
        let config = read(d)?;
        match op {
            1 => {
                state.request(d, move || {
                    catalog::save(&path, &config)?;
                    Ok(Reply::Status("Profile saved"))
                })?;
                Ok("Saving…")
            }
            2 => {
                state.request(d, move || {
                    broadcast::preflight(&config)?;
                    Ok(Reply::Status("Ingest reachable. Credentials not checked."))
                })?;
                Ok("Connecting…")
            }
            3 | 4 => {
                let engine = self.engine.borrow();
                if engine.output_failed()
                    || self.pending_device_switch.borrow().is_some()
                    || !self.ui.upgrade().is_some_and(|ui| ui.get_audio_enabled())
                {
                    return Err("A working audio output is required".into());
                }
                let rehearsal = op == 3;
                let account = (!rehearsal && !token.is_empty()).then_some(Account {
                    token,
                    client,
                    channel,
                });
                let linked = account.is_some();
                state.target = config.format().3 + 160;
                state.chat_count = 0;
                let job = Job::start(
                    config,
                    value,
                    account,
                    rehearsal,
                    path.clone(),
                    engine.output_rate(),
                    engine.broadcast_feed.clone(),
                )?;
                state.job = Some(job);
                state.profile = Some(path);
                state.refresh = None;
                d.set_rehearsal(rehearsal);
                d.set_sending(false);
                d.set_active(true);
                d.set_linked(linked);
                d.set_paused(false);
                reset_monitor(d);
                Ok("")
            }
            _ => Err("No stream is active".into()),
        }
    }
    pub(super) fn broadcasting_active(&self) -> bool {
        self.broadcasting.borrow().job.is_some()
    }
    pub(super) fn stop_broadcast(&self) {
        if let Some(job) = &self.broadcasting.borrow().job {
            job.stop();
        }
    }
    pub(super) fn close_broadcast_profile(&self) -> bool {
        if self.broadcasting_active() {
            if let Some(ui) = self.ui.upgrade() {
                ui.set_status("Stop broadcasting before switching libraries".into());
            }
            return false;
        }
        *self.broadcasting.borrow_mut() = State::default();
        if let Some(ui) = self.ui.upgrade() {
            ui.close_dialog(DialogPage::Broadcast);
            let d = ui.global::<BroadcastDialog>();
            d.set_busy(false);
            d.set_previewing(false);
            history::reset(&ui);
            populate(&d, Config::default());
        }
        true
    }
    fn current_broadcast_track(&self) -> String {
        let engine = self.engine.borrow();
        let library = self.library.borrow();
        let mut names = Vec::new();
        for id in [DeckId::A, DeckId::B] {
            let snap = engine.snapshot(id);
            if !snap.playing {
                continue;
            }
            let Some(path) = snap.path.as_deref() else {
                continue;
            };
            if let Some(row) = library
                .track_id_for_path(path)
                .and_then(|i| library.track_by_id(i))
            {
                names.push(row.display_title().to_string());
            } else if let Some(stem) = path.file_stem() {
                names.push(stem.to_string_lossy().into_owned());
            }
        }
        names.join("  /  ")
    }

    pub(super) fn poll_broadcast(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let d = ui.global::<BroadcastDialog>();
        let mut s = self.broadcasting.borrow_mut();
        if s.request.is_none() && s.job.is_none() && !d.get_previewing() && !s.reload_history {
            return;
        }
        let reply = s.request.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Broadcast worker disconnected".into())),
        });
        if let Some(reply) = reply {
            s.request = None;
            d.set_busy(false);
            match reply {
                Ok(Reply::Profile(profile, page, image)) => {
                    populate(&d, *profile);
                    s.profile = self.broadcast_path().ok();
                    history::show(&ui, page);
                    d.set_status(tr("Ready").into());
                    match image {
                        Ok(Some(image)) => image.apply(&d),
                        Ok(None) => {}
                        Err(e) => d.set_status(tr(&e).into()),
                    }
                }
                Ok(Reply::Logo(Some(image))) => {
                    image.apply(&d);
                    d.set_status(tr("Ready").into());
                }
                Ok(Reply::Logo(None)) => {}
                Ok(Reply::History(page)) => history::show(&ui, page),
                Ok(Reply::Status(text)) => d.set_status(tr(text).into()),
                Err(e) => d.set_status(tr(&e).into()),
            }
        }
        if s.reload_history && s.request.is_none() {
            s.reload_history = false;
            if let Some(path) = s.profile.clone() {
                if let Err(e) =
                    s.request(&d, move || catalog::history(&path, 0).map(Reply::History))
                {
                    d.set_status(tr(&e).into());
                }
            }
        }
        if s.refresh
            .is_some_and(|t| t.elapsed() < Duration::from_millis(300))
        {
            return;
        }
        s.refresh = Some(Instant::now());
        if s.job.is_none() && !d.get_previewing() {
            return;
        }
        let current = self.current_broadcast_track();
        if d.get_now_playing().as_str() != current.as_str() {
            d.set_now_playing(current.as_str().into());
        }
        let Some(job) = s.job.as_ref() else { return };
        let status = match job.status.try_lock() {
            Ok(status) => status.clone(),
            Err(_) => return,
        };
        if let Ok(mut track) = job.track.try_lock() {
            if *track != current {
                *track = current;
            }
        }
        // Copy the bounded chat backlog only on arrival. Build the UI model outside the lock.
        let audience = job.audience.try_lock().ok().map(|a| {
            let chat = (s.chat_count != a.count).then(|| (a.lines.clone(), a.colors.clone()));
            (a.viewers, a.peak, a.count, a.notice.clone(), chat)
        });
        if let Some((viewers, peak, count, notice, chat)) = audience {
            let viewers = viewers.map_or_else(|| "—".into(), |v| v.to_string());
            d.set_viewer_text(viewers.as_str().into());
            d.set_audience(
                format!(
                    "{} {}  ·  {} {}  ·  Chat {}  {}",
                    tr("Viewers"),
                    viewers,
                    tr("Peak viewers"),
                    peak.map_or_else(|| "—".into(), |v| v.to_string()),
                    count,
                    notice
                )
                .into(),
            );
            if let Some((lines, colors)) = chat {
                s.chat_count = count;
                let newest = lines.back().map(|line| line.as_str()).unwrap_or_default();
                let rows = lines
                    .iter()
                    .enumerate()
                    .map(|(index, line)| {
                        let (author, message) = line.split_once(" · ").unwrap_or(("", line));
                        let rgb = colors.get(index).copied().flatten().unwrap_or(0x74c9e8);
                        BroadcastLine {
                            author: author.into(),
                            message: message.into(),
                            tint: slint::Color::from_rgb_u8(
                                (rgb >> 16) as u8,
                                (rgb >> 8) as u8,
                                rgb as u8,
                            ),
                        }
                    })
                    .collect::<Vec<_>>();
                d.set_messages(Rc::new(VecModel::from(rows)).into());
                d.set_last_line(newest.into());
            }
        }
        d.set_paused(status.paused);
        d.set_sending(status.live && !status.done);
        d.set_phase(tr(&status.state).into());
        if status.paused || status.live {
            let current = d.get_status();
            if current.as_str() == tr("Changing stream state…").as_str() {
                d.set_status(Default::default());
            }
        }
        if !status.error.is_empty() {
            d.set_status(tr(&status.error).into());
        } else if status.done {
            d.set_status(tr("Stopped").into());
        }
        let seconds = status.uptime;
        d.set_metrics(
            format!(
                "{:02}:{:02}:{:02}  ·  {:.0} kb/s  ·  {:.1} fps  ·  {:.2} MiB  ·  {} {}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60,
                status.rate,
                status.fps,
                status.bytes as f64 / 1048576.,
                tr("Dropped frames"),
                status.drops
            )
            .into(),
        );
        d.set_health(tr(&status.health).into());
        d.set_quality(status.quality.map_or(-1, i32::from));
        let chart = status
            .history
            .iter()
            .map(|rate| *rate / s.target.max(1) as f32)
            .collect::<Vec<_>>();
        d.set_rates(Rc::new(VecModel::from(chart)).into());
        if status.done {
            s.job = None;
            d.set_active(false);
            d.set_linked(false);
            d.set_paused(false);
            s.reload_history = true;
        }
    }
}
