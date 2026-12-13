//! Browser authorization on the catalog worker. Each provider has a distinct
//! registered loopback URI. Only the encrypted credential vault stores tokens.
use super::Service;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use url::{form_urlencoded, Url};
use zeroize::{Zeroize, Zeroizing};

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Token {
    access: String,
    refresh: Option<String>,
    expiry: u64,
}

impl Drop for Token {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
    }
}

impl Token {
    pub fn access(&self) -> &str {
        &self.access
    }

    pub fn expires_soon(&self) -> bool {
        self.expiry <= now().saturating_add(90)
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

struct Config {
    service: Service,
    id: String,
    secret: Option<Zeroizing<String>>,
    address: SocketAddrV4,
    redirect: String,
    authorize: &'static str,
    token_url: &'static str,
    scopes: &'static str,
}

fn required(name: &str) -> Result<String, String> {
    std::env::var(name)
        .ok()
        .filter(|s| !s.is_empty() && s.len() <= 4096 && !s.chars().any(char::is_whitespace))
        .ok_or_else(|| format!("Set {name} before connecting this service."))
}

impl Config {
    fn load(service: Service) -> Result<Self, String> {
        let (key, port, authorize, token_url, scopes) = match service {
            Service::Spotify => (
                "DRDJ_SPOTIFY_CLIENT_ID",
                43821,
                "https://accounts.spotify.com/authorize",
                "https://accounts.spotify.com/api/token",
                "user-read-private playlist-read-private playlist-read-collaborative",
            ),
            Service::SoundCloud => (
                "DRDJ_SOUNDCLOUD_CLIENT_ID",
                43822,
                "https://secure.soundcloud.com/authorize",
                "https://secure.soundcloud.com/oauth/token",
                "",
            ),
            Service::Tidal => (
                "DRDJ_TIDAL_CLIENT_ID",
                43823,
                "https://login.tidal.com/authorize",
                "https://auth.tidal.com/v1/oauth2/token",
                "user.read playlists.read collection.read",
            ),
        };
        let id = required(key)?;
        // SoundCloud also requires confidential client authentication with PKCE.
        let secret = if service == Service::SoundCloud {
            Some(Zeroizing::new(required("DRDJ_SOUNDCLOUD_CLIENT_SECRET")?))
        } else {
            None
        };
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        Ok(Self {
            service,
            id,
            secret,
            address,
            redirect: format!("http://{address}/callback"),
            authorize,
            token_url,
            scopes,
        })
    }
}

fn nonce() -> Result<String, String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut bytes[..]).map_err(|_| "Secure randomness is unavailable.")?;
    Ok(URL_SAFE_NO_PAD.encode(&bytes[..]))
}

pub(super) fn connect(service: Service, cancel: &AtomicBool) -> Result<Token, String> {
    let cfg = Config::load(service)?;
    let listener = TcpListener::bind(cfg.address)
        .map_err(|_| format!("Sign-in port {} is unavailable.", cfg.address.port()))?;
    listener
        .set_nonblocking(true)
        .map_err(|_| "Cannot open the sign-in listener.")?;
    let state = nonce()?;
    let verifier = Zeroizing::new(nonce()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse(cfg.authorize).map_err(|_| "Invalid sign-in address.")?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &cfg.id)
        .append_pair("redirect_uri", &cfg.redirect)
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    if !cfg.scopes.is_empty() {
        url.query_pairs_mut().append_pair("scope", cfg.scopes);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Sign-in cancelled.".into());
    }
    webbrowser::open(url.as_str()).map_err(|_| "Could not open your browser.")?;
    let code = Zeroizing::new(receive_code(listener, &state, cancel)?);
    if cancel.load(Ordering::Relaxed) {
        return Err("Sign-in cancelled.".into());
    }
    exchange(&cfg, Some((&code, &verifier)), None)
}

pub(super) fn refresh(service: Service, old: &Token) -> Result<Token, String> {
    exchange(&Config::load(service)?, None, Some(old))
}

fn client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Cannot start a secure connection.".into())
}

pub(super) fn revoke(service: Service, token: &Token) -> Result<(), String> {
    if service != Service::SoundCloud {
        return Ok(());
    }
    let response = client()?
        .post("https://api.soundcloud.com/disconnect")
        .header("Authorization", format!("OAuth {}", token.access()))
        .send()
        .map_err(|_| "Could not reach SoundCloud to revoke access.")?;
    if !response.status().is_success() {
        return Err("SoundCloud could not confirm revocation. Check your account settings.".into());
    }
    Ok(())
}

#[derive(Deserialize)]
struct Grant {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

fn exchange(
    cfg: &Config,
    code: Option<(&str, &str)>,
    old: Option<&Token>,
) -> Result<Token, String> {
    let mut body = form_urlencoded::Serializer::new(String::new());
    if let Some((code, verifier)) = code {
        body.append_pair("grant_type", "authorization_code")
            .append_pair("code", code)
            .append_pair("code_verifier", verifier)
            .append_pair("redirect_uri", &cfg.redirect);
    } else {
        let refresh = old
            .and_then(|t| t.refresh.as_deref())
            .ok_or("Session expired. Connect the service again.")?;
        body.append_pair("grant_type", "refresh_token")
            .append_pair("refresh_token", refresh);
    }
    if code.is_some() || cfg.service != Service::Tidal {
        body.append_pair("client_id", &cfg.id);
        if let Some(secret) = &cfg.secret {
            body.append_pair("client_secret", secret);
        }
    }

    let response = client()?
        .post(cfg.token_url)
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body.finish())
        .send()
        .map_err(|_| "Cannot reach the sign-in service. Check your connection.")?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let wait = response
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(60);
        return Err(format!("Sign-in rate limit. Retry in {wait} s."));
    }
    if !response.status().is_success() {
        return Err(format!(
            "Sign-in failed ({}). Reconnect this service.",
            response.status().as_u16()
        ));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    response
        .take(32769)
        .read_to_end(&mut bytes)
        .map_err(|_| "Sign-in interrupted.")?;
    if bytes.len() > 32768 {
        return Err("Sign-in response too large.".into());
    }
    let grant: Grant = serde_json::from_slice(&bytes).map_err(|_| "Invalid sign-in response.")?;
    if grant.expires_in == 0
        || grant.access_token.is_empty()
        || !grant.access_token.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err("Invalid sign-in response.".into());
    }
    Ok(Token {
        access: grant.access_token,
        refresh: grant
            .refresh_token
            .filter(|s| !s.is_empty())
            .or_else(|| old.and_then(|t| t.refresh.clone())),
        expiry: now().saturating_add(grant.expires_in),
    })
}

// Ignore malformed requests and stray browser requests rather than ending
// sign-in before the provider's redirect can arrive.
fn callback(head: &str, host: &str, expected: &str) -> Option<Result<String, String>> {
    let mut lines = head.split("\r\n");
    let request = lines.next()?.strip_prefix("GET /callback?")?;
    let query = request
        .strip_suffix(" HTTP/1.1")
        .or_else(|| request.strip_suffix(" HTTP/1.0"))?;
    if query.bytes().any(|b| !b.is_ascii_graphic() || b == b'#') {
        return None;
    }
    let mut found = false;
    for header in lines {
        let (key, value) = header.split_once(':')?;
        if key.eq_ignore_ascii_case("host") {
            if found || value.trim() != host {
                return None;
            }
            found = true;
        }
    }
    let (mut code, mut state, mut error) = (None, None, None);
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        let field = match name.as_ref() {
            "code" => &mut code,
            "state" => &mut state,
            "error" => &mut error,
            _ => continue,
        };
        if field.replace(value.into_owned()).is_some() {
            return None;
        }
    }
    if !found || state.as_deref() != Some(expected) {
        return None;
    }
    match (code, error) {
        (Some(c), None) if !c.is_empty() && c.len() <= 8192 => Some(Ok(c)),
        (None, Some(_)) => Some(Err("Authorization declined. Please retry.".into())),
        _ => None,
    }
}

fn read_callback(
    socket: &mut TcpStream,
    host: &str,
    state: &str,
    cancel: &AtomicBool,
) -> Option<Result<String, String>> {
    socket.set_nonblocking(true).ok()?;
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut buf = Zeroizing::new([0_u8; 10240]);
    let mut used = 0usize;
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        match socket.read(&mut buf[used..]) {
            Ok(0) => break,
            Ok(n) => {
                let start = used.saturating_sub(3);
                used += n;
                if let Some(i) = buf[start..used].windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = std::str::from_utf8(&buf[..start + i]).ok()?;
                    return callback(head, host, state);
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(_) => break,
        }
    }
    None
}

fn receive_code(listener: TcpListener, state: &str, cancel: &AtomicBool) -> Result<String, String> {
    let host = listener
        .local_addr()
        .map_err(|_| "Sign-in listener unavailable.")?
        .to_string();
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return Err("Sign-in cancelled.".into());
        }
        let (mut socket, peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }
            Err(_) => return Err("Sign-in listener interrupted.".into()),
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let result = read_callback(&mut socket, &host, state, cancel);
        let (status, page) = if result.is_some() {
            ("200 OK", "Return to Dr. DJ Pro. You may close this window.")
        } else {
            ("400 Bad Request", "Invalid request.")
        };
        let _ = write!(
            socket,
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: text/plain\r\n\
             Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\r\n{page}",
            page.len()
        );
        if let Some(result) = result {
            return result;
        }
    }
    Err("Sign-in timed out. Connect again to retry.".into())
}
