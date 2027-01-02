use super::*;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
    Arc,
};
use zeroize::Zeroizing;
pub(crate) struct Account {
    pub token: Zeroizing<String>,
    pub client: String,
    pub channel: String,
}
pub(super) enum Message {
    Send(String),
    Metadata(Box<Config>),
}
#[derive(Default, Clone)]
pub(crate) struct Audience {
    pub viewers: Option<u64>,
    pub peak: Option<u64>,
    pub lines: VecDeque<String>,
    pub colors: VecDeque<Option<u32>>,
    pub notice: String,
    pub count: u64,
    samples: u64,
    total: u128,
    ids: HashSet<Arc<str>>,
    recent: VecDeque<Arc<str>>,
}
impl Audience {
    /// Mean of actual audience samples, including measured zeroes.
    pub fn average(&self) -> Option<f64> {
        if self.samples > 0 {
            Some(self.total as f64 / self.samples as f64)
        } else {
            None
        }
    }

    fn sample(&mut self, viewers: Option<u64>) {
        self.viewers = viewers;
        if let Some(n) = viewers {
            self.peak = Some(self.peak.unwrap_or(0).max(n));
            self.samples += 1;
            self.total += u128::from(n);
        }
    }

    fn add(&mut self, id: &str, line: String, color: Option<u32>) {
        // Keep two pages of IDs even when only the last 100 messages are displayed.
        if !id.is_empty() && id.len() <= 512 {
            if self.ids.contains(id) {
                return;
            }
            if self.recent.len() == 400 {
                if let Some(old) = self.recent.pop_front() {
                    self.ids.remove(&old);
                }
            }
            let id: Arc<str> = id.into();
            self.ids.insert(id.clone());
            self.recent.push_back(id);
        }
        if self.lines.len() == 100 {
            self.lines.pop_front();
            self.colors.pop_front();
        }
        self.lines.push_back(single_line(&line, 640));
        self.colors.push_back(color);
        self.count += 1;
    }
}

fn single_line(text: &str, max: usize) -> String {
    text.chars()
        .take(max)
        .filter_map(|ch| match ch {
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
            '\u{2028}' | '\u{2029}' => Some(' '),
            ch if ch.is_control() => Some(' '),
            ch => Some(ch),
        })
        .collect()
}

fn chat_time(sent: Option<chrono::DateTime<chrono::Utc>>) -> String {
    sent.unwrap_or_else(chrono::Utc::now)
        .with_timezone(&chrono::Local)
        .format("%H:%M:%S")
        .to_string()
}

type Shared = Arc<std::sync::Mutex<Audience>>;
pub(super) struct Link {
    pub commands: SyncSender<Message>,
    pub data: Shared,
    stop: Arc<AtomicBool>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
pub(super) fn connect(platform: i32, account: Account) -> Result<Link, String> {
    if !matches!(platform, 0 | 1)
        || account.token.is_empty()
        || account.token.len() > 4096
        || account
            .token
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
        || account.channel.is_empty()
        || account.channel.len() > 96
        || !account
            .channel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("Enter a platform OAuth token and a channel login or YouTube video ID.".into());
    }
    if platform == 0
        && (account.client.is_empty()
            || account.client.len() > 128
            || !account.client.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return Err("Enter the Twitch client ID.".into());
    }
    let (tx, rx) = mpsc::sync_channel(16);
    let data = Shared::default();
    let stop = Arc::new(AtomicBool::new(false));
    let link = Link {
        commands: tx,
        data: data.clone(),
        stop: stop.clone(),
    };
    std::thread::Builder::new()
        .name("broadcast-account".into())
        .spawn(move || {
            let result = run(platform, account, &rx, &data, &stop);
            if let Err(e) = result {
                if let Ok(mut d) = data.lock() {
                    d.notice = e;
                    d.viewers = None;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(link)
}
fn request(req: reqwest::blocking::RequestBuilder) -> Result<Value, String> {
    let response = req.send().map_err(|_| "Platform API unavailable.")?;
    if !response.status().is_success() {
        return Err(format!("Platform API: HTTP {}", response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    response
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read platform reply.")?;
    if bytes.len() > 256 * 1024 {
        return Err("Platform reply too large.".into());
    }
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(|_| "Invalid platform reply.".into())
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").chars().take(512).collect()
}
fn run(
    platform: i32,
    a: Account,
    rx: &Receiver<Message>,
    data: &Shared,
    stop: &AtomicBool,
) -> Result<(), String> {
    let http = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Platform client unavailable.")?;
    let req = |method: reqwest::Method, url: &str, pairs: &[(&str, &str)]| -> Result<_, String> {
        let mut url = Url::parse(url).map_err(|_| "Invalid platform request.")?;
        if !pairs.is_empty() {
            url.query_pairs_mut().extend_pairs(pairs.iter().copied());
        }
        let r = http.request(method, url).bearer_auth(a.token.as_str());
        if platform == 0 {
            Ok(r.header("Client-Id", &a.client))
        } else {
            Ok(r)
        }
    };
    let mut broadcaster = String::new();
    let mut own_id = String::new();
    let mut _guard = None;
    if platform == 0 {
        let me = request(req(
            reqwest::Method::GET,
            "https://api.twitch.tv/helix/users",
            &[],
        )?)?;
        own_id = text(&me["data"][0]["id"]);
        let me_login = text(&me["data"][0]["login"]);
        let channel = request(req(
            reqwest::Method::GET,
            "https://api.twitch.tv/helix/users",
            &[("login", &a.channel)],
        )?)?;
        broadcaster = text(&channel["data"][0]["id"]);
        if own_id.is_empty()
            || own_id != broadcaster
            || me_login.is_empty()
            || !me_login
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("The token must belong to the selected broadcaster.".into());
        }
        let state = data.clone();
        let channel = a.channel.to_ascii_lowercase();
        let secret = a.token.clone();
        let child_stop = Arc::new(AtomicBool::new(false));
        let child_gate = child_stop.clone();
        _guard = Some(IrcGuard(child_stop));
        std::thread::Builder::new()
            .name("broadcast-twitch-chat".into())
            .spawn(move || {
                let mut delay = 2;
                while !child_gate.load(Ordering::Acquire) {
                    let start = std::time::Instant::now();
                    let Err(err) = irc(&me_login, &channel, &secret, &state, &child_gate) else {
                        break;
                    };
                    let retry = err != "Twitch chat registration failed.";
                    if let Ok(mut d) = state.lock() {
                        d.notice = err;
                    }
                    if !retry {
                        break;
                    }
                    if start.elapsed() >= Duration::from_secs(60) {
                        delay = 2;
                    }
                    for _ in 0..delay * 10 {
                        if child_gate.load(Ordering::Acquire) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    delay = (delay * 2).min(60);
                }
            })
            .map_err(|e| e.to_string())?;
    }
    loop_api(&a, platform, rx, data, stop, &req, &broadcaster, &own_id)
}
struct IrcGuard(Arc<AtomicBool>);
impl Drop for IrcGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release)
    }
}
#[allow(clippy::too_many_arguments)]
fn loop_api(
    a: &Account,
    p: i32,
    rx: &Receiver<Message>,
    data: &Shared,
    stop: &AtomicBool,
    req: &impl Fn(
        reqwest::Method,
        &str,
        &[(&str, &str)],
    ) -> Result<reqwest::blocking::RequestBuilder, String>,
    broadcaster: &str,
    own_id: &str,
) -> Result<(), String> {
    use reqwest::Method;
    use std::time::Instant;
    let mut next = Instant::now();
    let mut chat_next = next;
    let mut page = String::new();
    let mut chat_id = String::new();
    let mut video_owner = String::new();
    let mut verified_owner = String::new();
    let mut audience_error = None;
    let mut chat_error = None;
    while !stop.load(Ordering::Acquire) {
        if Instant::now() >= next {
            let result = if p == 0 {
                request(req(
                    Method::GET,
                    "https://api.twitch.tv/helix/streams",
                    &[("user_id", broadcaster)],
                )?)
                .map(|r| r["data"][0]["viewer_count"].as_u64())
            } else {
                request(req(
                    Method::GET,
                    "https://www.googleapis.com/youtube/v3/videos",
                    &[
                        ("part", "snippet,liveStreamingDetails"),
                        ("id", a.channel.as_str()),
                        ("fields", "items(snippet/channelId,liveStreamingDetails(activeLiveChatId,concurrentViewers))"),
                    ],
                )?).map(|r| {
                    let video = &r["items"][0];
                    video_owner = text(&video["snippet"]["channelId"]);
                    let details = &video["liveStreamingDetails"];
                    let id = text(&details["activeLiveChatId"]);
                    if chat_id != id {
                        chat_id = id;
                        page.clear();
                        chat_next = Instant::now();
                    }
                    details["concurrentViewers"].as_str().and_then(|v| v.parse().ok())
                })
            };
            if let Ok(mut audience) = data.lock() {
                match result {
                    Ok(viewers) => {
                        audience.sample(viewers);
                        if audience_error.take().as_ref() == Some(&audience.notice) {
                            audience.notice.clear();
                        }
                    }
                    Err(err) => {
                        audience.sample(None);
                        audience.notice = err.clone();
                        audience_error = Some(err);
                    }
                }
            }
            next = Instant::now() + Duration::from_secs(8);
        }
        if p == 1 && !chat_id.is_empty() && Instant::now() >= chat_next {
            let mut params = vec![
                ("part", "snippet,authorDetails"),
                ("liveChatId", chat_id.as_str()),
                ("maxResults", "200"),
                ("fields", "nextPageToken,pollingIntervalMillis,items(id,snippet(publishedAt,displayMessage),authorDetails(displayName,isChatOwner,isChatModerator,isChatSponsor,isVerified))"),
            ];
            if !page.is_empty() {
                params.push(("pageToken", page.as_str()));
            }
            match request(req(
                Method::GET,
                "https://www.googleapis.com/youtube/v3/liveChat/messages",
                &params,
            )?) {
                Ok(r) => {
                    page = r["nextPageToken"].as_str().unwrap_or_default().to_owned();
                    chat_next = Instant::now()
                        + Duration::from_millis(
                            r["pollingIntervalMillis"]
                                .as_u64()
                                .unwrap_or(5000)
                                .clamp(1000, 3_600_000),
                        );
                    if let Ok(mut d) = data.lock() {
                        if chat_error.take().as_ref() == Some(&d.notice) {
                            d.notice.clear();
                        }
                    }
                    if let Some(items) = r["items"].as_array() {
                        for item in items {
                            youtube_message(item, data);
                        }
                    }
                }
                Err(err) => {
                    // A stale token may be rejected after a prolonged disconnect.
                    if err == "Platform API: HTTP 400" {
                        page.clear();
                    }
                    chat_next = Instant::now() + Duration::from_secs(10);
                    if let Ok(mut d) = data.lock() {
                        d.notice = err.clone();
                        chat_error = Some(err);
                    }
                }
            }
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(message) => {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                let response = (|| -> Result<(), String> {
                    match message {
                        Message::Send(s) => {
                            if s.trim().is_empty() || s.chars().count() > 200 {
                                return Err("Chat messages require 1–200 characters.".into());
                            }
                            if p == 0 {
                                let r = request(
                                    req(
                                        Method::POST,
                                        "https://api.twitch.tv/helix/chat/messages",
                                        &[],
                                    )?
                                    .json(&json!({
                                        "broadcaster_id": broadcaster,
                                        "sender_id": own_id,
                                        "message": s,
                                    })),
                                )?;
                                if r["data"][0]["is_sent"] != true {
                                    return Err("Platform declined the chat message.".into());
                                }
                                if let Some(id) = r["data"][0]["message_id"]
                                    .as_str()
                                    .filter(|v| !v.is_empty())
                                {
                                    let line = format!(
                                        "{} {} [broadcaster] · {s}",
                                        chat_time(None),
                                        a.channel
                                    );
                                    if let Ok(mut audience) = data.lock() {
                                        audience.add(id, line, None);
                                    }
                                }
                            } else {
                                if chat_id.is_empty() {
                                    return Err("Live chat is unavailable.".into());
                                }
                                if video_owner.is_empty() {
                                    return Err("YouTube video unavailable.".into());
                                }
                                if video_owner != verified_owner {
                                    let channels = request(req(
                                        Method::GET,
                                        "https://www.googleapis.com/youtube/v3/channels",
                                        &[("part", "id"), ("mine", "true")],
                                    )?)?;
                                    if !channels["items"].as_array().is_some_and(|items| {
                                        items.iter().any(|item| {
                                            item["id"].as_str() == Some(video_owner.as_str())
                                        })
                                    }) {
                                        return Err(
                                            "The token must belong to the selected broadcaster."
                                                .into(),
                                        );
                                    }
                                    verified_owner.clone_from(&video_owner);
                                }
                                if stop.load(Ordering::Acquire) {
                                    return Ok(());
                                }
                                let sent = request(
                                    req(
                                        Method::POST,
                                        "https://www.googleapis.com/youtube/v3/liveChat/messages",
                                        &[("part", "snippet,authorDetails")],
                                    )?
                                    .json(&json!({
                                        "snippet": {
                                            "liveChatId": chat_id,
                                            "type": "textMessageEvent",
                                            "textMessageDetails": {"messageText": s},
                                        }
                                    })),
                                )?;
                                if sent["id"].as_str().is_some_and(|v| !v.is_empty())
                                    && sent["authorDetails"]["displayName"].is_string()
                                {
                                    youtube_message(&sent, data);
                                }
                            }
                        }
                        Message::Metadata(c) => {
                            if c.title.trim().is_empty() {
                                return Err("Enter a broadcast title.".into());
                            }
                            if p == 0 {
                                let mut body = json!({"title":c.title,"tags":c.tags.split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>()});
                                if !c.category.is_empty() {
                                    let r = request(req(
                                        Method::GET,
                                        "https://api.twitch.tv/helix/games",
                                        &[("name", c.category.as_str())],
                                    )?)?;
                                    body["game_id"] = r["data"][0]["id"].clone();
                                    if !body["game_id"].is_string() {
                                        return Err("Twitch category not found.".into());
                                    }
                                }
                                if stop.load(Ordering::Acquire) {
                                    return Ok(());
                                }
                                request(
                                    req(
                                        Method::PATCH,
                                        "https://api.twitch.tv/helix/channels",
                                        &[("broadcaster_id", broadcaster)],
                                    )?
                                    .json(&body),
                                )?;
                            } else {
                                let r = request(req(
                                    Method::GET,
                                    "https://www.googleapis.com/youtube/v3/videos",
                                    &[("part", "snippet"), ("id", a.channel.as_str())],
                                )?)?;
                                let snippet = &r["items"][0]["snippet"];
                                if !snippet.is_object() {
                                    return Err("YouTube video unavailable.".into());
                                }
                                let mut editable = json!({"title":c.title,"description":c.description,"categoryId":if c.category.is_empty(){text(&snippet["categoryId"])}else{c.category},"tags":c.tags.split(',').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>()});
                                for key in ["defaultLanguage", "defaultAudioLanguage"] {
                                    if let Some(value) = snippet.get(key) {
                                        editable[key] = value.clone();
                                    }
                                }
                                if stop.load(Ordering::Acquire) {
                                    return Ok(());
                                }
                                request(
                                    req(
                                        Method::PUT,
                                        "https://www.googleapis.com/youtube/v3/videos",
                                        &[("part", "snippet")],
                                    )?
                                    .json(&json!({"id":a.channel,"snippet":editable})),
                                )?;
                            }
                        }
                    }
                    Ok(())
                })();
                if let Ok(mut d) = data.lock() {
                    d.notice = response
                        .err()
                        .unwrap_or_else(|| "Platform update accepted.".into());
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
    }
    Ok(())
}
fn youtube_message(item: &Value, data: &Shared) {
    let snippet = &item["snippet"];
    let author = &item["authorDetails"];
    let message = text(&snippet["displayMessage"]);
    if message.trim().is_empty() {
        return;
    }
    let timestamp = chat_time(
        snippet["publishedAt"]
            .as_str()
            .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
            .map(|v| v.with_timezone(&chrono::Utc)),
    );
    let name = single_line(author["displayName"].as_str().unwrap_or("?"), 80).replace('·', "•");
    let mut label = String::new();
    for (field, badge) in [
        ("isChatOwner", " ★"),
        ("isChatModerator", " MOD"),
        ("isChatSponsor", " SUB"),
        ("isVerified", " ✓"),
    ] {
        if author[field] == true {
            label.push_str(badge);
        }
    }
    let badge = if label.is_empty() {
        label
    } else {
        format!(" [{}]", label.trim())
    };
    let line = format!("{timestamp} {name}{badge} · {message}");
    if let Ok(mut audience) = data.lock() {
        audience.add(item["id"].as_str().unwrap_or_default(), line, None);
    }
}

fn irc_tag<'a>(tags: &'a str, name: &str) -> &'a str {
    tags.split(';')
        .filter_map(|field| field.split_once('='))
        .find_map(|(key, value)| (key == name).then_some(value))
        .unwrap_or_default()
}

fn twitch_message(head: &str, body: &str, data: &Shared) {
    let Some((_, msg)) = body.split_once(" :") else {
        return;
    };
    let (tags, prefix) = head
        .strip_prefix('@')
        .and_then(|line| line.split_once(' '))
        .unwrap_or(("", head));
    let login = prefix
        .trim_start_matches(':')
        .split('!')
        .next()
        .unwrap_or("?");
    let display = irc_tag(tags, "display-name");
    let name = if display.is_empty() {
        single_line(login, 80)
    } else {
        single_line(display, 80)
            .replace("\\s", " ")
            .replace('·', "•")
    };
    let color = irc_tag(tags, "color")
        .strip_prefix('#')
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| u32::from_str_radix(s, 16).ok());
    let timestamp = chat_time(
        irc_tag(tags, "tmi-sent-ts")
            .parse::<i64>()
            .ok()
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis),
    );
    let badges = irc_tag(tags, "badges")
        .split(',')
        .filter_map(|b| b.split_once('/').map(|(key, _)| key))
        .filter(|key| !key.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join(", ");
    let label = if badges.is_empty() {
        badges
    } else {
        format!(" [{badges}]")
    };
    let line = format!("{timestamp} {name}{label} · {msg}");
    if let Ok(mut audience) = data.lock() {
        audience.add(irc_tag(tags, "id"), line, color);
    }
}

fn irc(
    login: &str,
    channel: &str,
    token: &str,
    data: &Shared,
    stop: &AtomicBool,
) -> Result<(), String> {
    let addr = ("irc.chat.twitch.tv", 6697)
        .to_socket_addrs()
        .map_err(|_| "Twitch chat DNS unavailable.")?
        .next()
        .ok_or("Twitch chat unavailable.")?;
    let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(4))
        .map_err(|_| "Twitch chat unavailable.")?;
    sock.set_read_timeout(Some(Duration::from_secs(4)))
        .and_then(|_| sock.set_write_timeout(Some(Duration::from_secs(4))))
        .map_err(|_| "Twitch chat unavailable.")?;
    let mut conn = native_tls::TlsConnector::new()
        .map_err(|_| "TLS unavailable.")?
        .connect("irc.chat.twitch.tv", sock)
        .map_err(|_| "Twitch chat TLS failed.")?;
    write!(
        conn,
        "CAP REQ :twitch.tv/commands twitch.tv/tags\r\nPASS oauth:{token}\r\nNICK {login}\r\nJOIN #{channel}\r\n"
    )
    .map_err(|_| "Twitch chat registration failed.")?;
    let mut reader = BufReader::new(conn);
    let mut line = Vec::with_capacity(2048);
    while !stop.load(Ordering::Acquire) {
        match (&mut reader)
            .take((8192 - line.len()) as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => return Err("Twitch chat disconnected.".into()),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(_) => return Err("Twitch chat disconnected.".into()),
            Ok(_) => {}
        }
        if line.len() >= 8192 {
            return Err("Oversized Twitch chat message.".into());
        }
        let s = String::from_utf8_lossy(&line);
        let s = s.trim_end();
        if let Some(ping) = s.strip_prefix("PING ") {
            write!(reader.get_mut(), "PONG {ping}\r\n").map_err(|_| "Twitch chat disconnected.")?;
        }
        let command = s
            .strip_prefix('@')
            .and_then(|line| line.split_once(' '))
            .map_or(s, |(_, command)| command);
        if command.starts_with(":tmi.twitch.tv RECONNECT") {
            return Err("Twitch chat disconnected.".into());
        }
        if command.starts_with(":tmi.twitch.tv NOTICE * :Login authentication failed")
            || command.starts_with(":tmi.twitch.tv NOTICE * :Improperly formatted auth")
        {
            return Err("Twitch chat registration failed.".into());
        }
        if command.starts_with(":tmi.twitch.tv 001 ") {
            if let Ok(mut audience) = data.lock() {
                if audience.notice.starts_with("Twitch chat ") {
                    audience.notice.clear();
                }
            }
        }
        if let Some((head, body)) = s.split_once(" PRIVMSG ") {
            if command.split_whitespace().nth(1) == Some("PRIVMSG") {
                twitch_message(head, body, data);
            }
        }
        line.clear();
    }
    Ok(())
}
