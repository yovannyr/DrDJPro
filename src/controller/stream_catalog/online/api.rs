//! Read-only catalog requests. Only provider-controlled API hosts receive bearer credentials.
use super::{Item, Page, Playlist, Query, Service};
use reqwest::{blocking::Client, header, redirect::Policy, StatusCode};
use serde_json::Value;
use std::{io::Read, time::Duration};
use url::Url;

const MAX_BYTES: u64 = 4 * 1024 * 1024;

fn safe_origin(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

pub(super) fn get(service: Service, token: &str, url: Url) -> Result<Value, String> {
    let (host, scheme, accept) = match service {
        Service::Spotify => ("api.spotify.com", "Bearer", "application/json"),
        Service::SoundCloud => ("api.soundcloud.com", "OAuth", "application/json"),
        Service::Tidal => ("openapi.tidal.com", "Bearer", "application/vnd.api+json"),
    };
    if !safe_origin(&url) || url.host_str() != Some(host) {
        return Err("Invalid catalog endpoint".into());
    }
    if token.is_empty() {
        return Err("unauthorized".into());
    }
    let mut auth = header::HeaderValue::from_str(&format!("{scheme} {token}"))
        .map_err(|_| "Invalid access token")?;
    auth.set_sensitive(true);
    let response = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Could not initialize catalog connection")?
        .get(url)
        .header(header::AUTHORIZATION, auth)
        .header(header::ACCEPT, accept)
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                "Catalog request timed out"
            } else {
                "Catalog unavailable. Check your network connection."
            }
        })?;
    match response.status() {
        StatusCode::UNAUTHORIZED => return Err("unauthorized".into()),
        StatusCode::TOO_MANY_REQUESTS => {
            let delay = response
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok());
            return Err(match delay {
                Some(seconds) => format!("Rate limit reached. Retry in {seconds} s."),
                None => "Rate limit reached. Try again later.".into(),
            });
        }
        StatusCode::FORBIDDEN => {
            return Err("This account cannot access the requested catalog or playlist.".into())
        }
        StatusCode::NOT_FOUND => return Err("This catalog entry is unavailable.".into()),
        StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS => {
            return Err("Unavailable in this region.".into())
        }
        status if !status.is_success() => {
            return Err(format!("Catalog request failed (HTTP {})", status.as_u16()))
        }
        _ => {}
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Catalog connection interrupted")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Catalog page exceeds 4 MiB".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "Invalid catalog response".into())
}

fn field(row: &Value, key: &str) -> String {
    row[key]
        .as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

fn seconds(value: &Value) -> Option<f64> {
    value.as_f64().filter(|ms| *ms > 0.0).map(|ms| ms / 1000.0)
}

fn tempo(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|v| *v > 0.0 && *v <= 1000.0)
}

fn artwork(raw: &Value, provider: Service) -> String {
    let Some(mut url) = raw
        .as_str()
        .filter(|s| s.len() <= 2048)
        .and_then(|s| Url::parse(s).ok())
    else {
        return String::new();
    };
    let host = url.host_str().unwrap_or_default();
    let trusted = match provider {
        Service::Spotify => host == "i.scdn.co",
        Service::SoundCloud => host.ends_with(".sndcdn.com"),
        Service::Tidal => false,
    };
    if !safe_origin(&url) || !trusted {
        return String::new();
    }
    url.set_query(None);
    url.set_fragment(None);
    url.into()
}

fn spotify_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn spotify_item(track: &Value) -> Option<Item> {
    let id = field(track, "id");
    if !spotify_id(&id) || track["type"].as_str().is_some_and(|kind| kind != "track") {
        return None;
    }
    let album = &track["album"];
    let reason = field(&track["restrictions"], "reason");
    let blocked = track["is_playable"].as_bool() == Some(false) || !reason.is_empty();
    let preview = !blocked && track["preview_url"].as_str().is_some_and(|s| !s.is_empty());
    let availability = match reason.as_str() {
        "market" => "Unavailable in this region",
        "product" => "Subscription restriction",
        "explicit" => "Content restriction",
        _ if blocked => "Unavailable on Spotify",
        _ if preview => "30 s preview on Spotify",
        _ => "Open on Spotify",
    };
    let artists = track["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .take(12)
        .map(|artist| field(artist, "name"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(Item {
        url: format!("https://open.spotify.com/track/{id}"),
        id,
        title: field(track, "name"),
        artist: artists,
        album: field(album, "name"),
        artwork: artwork(&album["images"][0]["url"], Service::Spotify),
        genre: field(track, "genre"),
        seconds: seconds(&track["duration_ms"]),
        bpm: tempo(&track["tempo"]),
        key: field(track, "key"),
        preview,
        blocked,
        availability: availability.into(),
    })
}

fn sc_id(row: &Value, kind: &str) -> Option<String> {
    let prefix = format!("soundcloud:{kind}:");
    let id = row["urn"]
        .as_str()
        .and_then(|urn| urn.strip_prefix(&prefix))
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| row["id"].as_u64())?;
    Some(format!("{prefix}{id}"))
}

fn soundcloud_item(track: &Value) -> Option<Item> {
    let id = sc_id(track, "tracks")?;
    let mut url = Url::parse(track["permalink_url"].as_str()?).ok()?;
    // Private share links can contain a capability in a third path segment.
    if !safe_origin(&url)
        || url.host_str() != Some("soundcloud.com")
        || url.path().len() > 1024
        || url.path().trim_matches('/').split('/').count() != 2
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    let publisher = &track["publisher_metadata"];
    let artist = field(publisher, "artist");
    let access = track["access"].as_str();
    let preview = access == Some("preview");
    let blocked = access == Some("blocked")
        || (access.is_none() && track["streamable"].as_bool() == Some(false));
    let availability = if blocked {
        "Unavailable for this account or region"
    } else if preview {
        "Preview only on SoundCloud"
    } else {
        "Open on SoundCloud"
    };
    let key = field(track, "key_signature");
    Some(Item {
        id,
        url: url.into(),
        title: field(track, "title"),
        artist: if artist.is_empty() {
            field(&track["user"], "username")
        } else {
            artist
        },
        album: field(publisher, "album_title"),
        artwork: artwork(&track["artwork_url"], Service::SoundCloud),
        genre: field(track, "genre"),
        key: if key.is_empty() {
            field(publisher, "key")
        } else {
            key
        },
        seconds: seconds(&track["duration"]),
        bpm: tempo(&track["bpm"]),
        preview,
        blocked,
        availability: availability.into(),
    })
}

pub(super) fn fetch(
    service: Service,
    token: &str,
    query: &Query,
    offset: usize,
    cursor: Option<&str>,
) -> Result<Page, String> {
    match service {
        Service::Spotify => spotify(token, query, offset),
        Service::SoundCloud => soundcloud(token, query, offset, cursor),
        Service::Tidal => super::tidal::fetch(token, query, offset, cursor),
    }
}

fn spotify(token: &str, query: &Query, offset: usize) -> Result<Page, String> {
    let path = match query {
        Query::Account => "me".to_string(),
        Query::Search(_) => "search".to_string(),
        Query::Playlists => "me/playlists".to_string(),
        Query::Tracks(id) if spotify_id(id) => format!("playlists/{id}/items"),
        Query::Tracks(_) => return Err("Invalid Spotify playlist".into()),
    };
    let mut url = Url::parse(&format!("https://api.spotify.com/v1/{path}"))
        .map_err(|_| "Invalid Spotify request")?;
    let search = matches!(query, Query::Search(_));
    if let Query::Search(term) = query {
        if offset >= 1000 {
            return Ok(Page::default());
        }
        url.query_pairs_mut()
            .append_pair("type", "track")
            .append_pair("q", term);
    }
    if !matches!(query, Query::Account) {
        let limit = if search { 10.min(1000 - offset) } else { 40 };
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string())
            .append_pair("offset", &offset.to_string());
    }
    let value = get(Service::Spotify, token, url)?;
    let mut page = Page::default();
    if matches!(query, Query::Account) {
        page.account = field(&value, "display_name");
        if page.account.is_empty() {
            page.account = field(&value, "id");
        }
        return Ok(page);
    }
    let result = if search { &value["tracks"] } else { &value };
    let rows = result["items"]
        .as_array()
        .ok_or("Malformed Spotify catalog page")?;
    for row in rows {
        if matches!(query, Query::Playlists) {
            let id = field(row, "id");
            if spotify_id(&id) {
                page.playlists.push(Playlist {
                    id,
                    name: field(row, "name"),
                });
            }
        } else {
            // Playlist items wrap tracks. Search results already contain tracks.
            let track = if search {
                row
            } else {
                row.get("item").unwrap_or(&row["track"])
            };
            if let Some(item) = spotify_item(track) {
                page.items.push(item);
            }
        }
    }
    // Count removed tracks, local files and episodes when advancing the provider offset.
    let next = offset.saturating_add(rows.len());
    if !rows.is_empty() && result["next"].is_string() && (!search || next < 1000) {
        page.next = Some(next);
    }
    Ok(page)
}

fn soundcloud(
    token: &str,
    query: &Query,
    offset: usize,
    cursor: Option<&str>,
) -> Result<Page, String> {
    let path = match query {
        Query::Account => "me".into(),
        Query::Search(_) => "tracks".into(),
        Query::Playlists => "me/playlists".into(),
        Query::Tracks(urn) => {
            urn.strip_prefix("soundcloud:playlists:")
                .and_then(|n| n.parse::<u64>().ok())
                .ok_or("Invalid SoundCloud playlist")?;
            format!("playlists/{urn}/tracks")
        }
    };
    let mut url = Url::parse(&format!("https://api.soundcloud.com/{path}"))
        .map_err(|_| "Invalid SoundCloud request")?;
    if !matches!(query, Query::Account) {
        let mut params = url.query_pairs_mut();
        params
            .append_pair("linked_partitioning", "true")
            .append_pair("limit", "40");
        if let Some(cursor) = cursor {
            params.append_pair("cursor", cursor);
        } else if offset > 0 {
            params.append_pair("offset", &offset.to_string());
        }
        match query {
            Query::Search(term) => {
                params.append_pair("q", term);
            }
            Query::Playlists => {
                params.append_pair("show_tracks", "false");
            }
            _ => {}
        }
    }
    let value = get(Service::SoundCloud, token, url)?;
    let mut page = Page::default();
    if matches!(query, Query::Account) {
        page.account = field(&value, "username");
        if page.account.is_empty() {
            page.account = field(&value, "permalink");
        }
        return Ok(page);
    }
    let rows = value
        .get("collection")
        .unwrap_or(&value)
        .as_array()
        .ok_or("Malformed SoundCloud catalog page")?;
    if matches!(query, Query::Playlists) {
        page.playlists = rows
            .iter()
            .filter_map(|row| {
                Some(Playlist {
                    id: sc_id(row, "playlists")?,
                    name: field(row, "title"),
                })
            })
            .collect();
    } else {
        page.items = rows.iter().filter_map(soundcloud_item).collect();
    }
    // Rebuild every URL locally. Never follow provider links with credentials attached.
    if let Some(next) = value["next_href"]
        .as_str()
        .and_then(|s| Url::parse(s).ok())
        .filter(|url| safe_origin(url) && url.host_str() == Some("api.soundcloud.com"))
    {
        let candidate = next
            .query_pairs()
            .find(|(k, _)| k == "cursor")
            .map(|(_, v)| v.into_owned());
        if let Some(c) =
            candidate.filter(|v| !v.is_empty() && v.len() <= 2048 && Some(v.as_str()) != cursor)
        {
            page.cursor = Some(c);
            page.next = offset.checked_add(rows.len().max(1));
        } else {
            page.next = next
                .query_pairs()
                .find(|(k, _)| k == "offset")
                .and_then(|(_, v)| v.parse::<usize>().ok())
                .filter(|n| *n > offset);
        }
    }
    Ok(page)
}
