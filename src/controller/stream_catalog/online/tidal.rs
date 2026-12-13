//! TIDAL v2 JSON:API catalogue. Links handed to the UI are public track pages.
use super::{api, Item, Page, Playlist, Query, Service};
use serde_json::Value;
use std::collections::HashMap;
use url::Url;

const BASE: &str = "https://openapi.tidal.com/v2/";
type Index<'a> = HashMap<(&'a str, &'a str), &'a Value>;

fn endpoint(query: &Query, cursor: Option<&str>, country: Option<&str>) -> Result<Url, String> {
    let mut url = Url::parse(BASE).map_err(|_| "Invalid TIDAL endpoint")?;
    let (path, include) = match query {
        Query::Account => {
            return url
                .join("users/me")
                .map_err(|_| "Invalid TIDAL endpoint".into())
        }
        Query::Search(text) => {
            let term = text.trim();
            if matches!(term, "" | "." | "..") || term.len() > 512 {
                return Err("Enter a shorter TIDAL search term".into());
            }
            (
                ["searchResults", term, "relationships", "tracks"],
                "tracks,tracks.artists,tracks.albums,tracks.albums.coverArt",
            )
        }
        Query::Playlists => (
            ["userCollectionPlaylists", "me", "relationships", "items"],
            "items",
        ),
        Query::Tracks(id) => {
            if !playlist_id(id) {
                return Err("Invalid TIDAL playlist".into());
            }
            (
                ["playlists", id.as_str(), "relationships", "items"],
                "items,items.artists,items.albums,items.albums.coverArt",
            )
        }
    };
    url.path_segments_mut()
        .map_err(|_| "Invalid TIDAL path")?
        .pop_if_empty()
        .extend(path);
    if let Some(cc) = country {
        url.query_pairs_mut().append_pair("countryCode", cc);
    }
    url.query_pairs_mut().append_pair("include", include);
    if let Some(cursor) = cursor {
        url.query_pairs_mut().append_pair("page[cursor]", cursor);
    }
    Ok(url)
}

fn playlist_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

// Keep only the opaque cursor. Never follow a server-supplied URL with a bearer token.
fn next_cursor(doc: &Value) -> Option<String> {
    let link = &doc["links"]["next"];
    let raw = link.as_str().or_else(|| link["href"].as_str())?;
    let url = Url::parse(BASE).ok()?.join(raw).ok()?;
    url.query_pairs()
        .find(|(k, v)| k == "page[cursor]" && !v.is_empty() && v.len() <= 4096)
        .map(|(_, v)| v.into_owned())
}

fn field(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect()
}

fn duration(value: &Value) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return (number > 0.0 && number.is_finite()).then_some(number);
    }
    let mut rest = value.as_str()?.strip_prefix("PT")?;
    let mut total = 0.0;
    for (unit, multiplier) in [('H', 3600.0), ('M', 60.0), ('S', 1.0)] {
        if let Some((n, tail)) = rest.split_once(unit) {
            total += n.parse::<f64>().ok()? * multiplier;
            rest = tail;
        }
    }
    (rest.is_empty() && total > 0.0 && total.is_finite()).then_some(total)
}

fn resolve<'a>(index: &Index<'a>, reference: &Value) -> Option<&'a Value> {
    let key = (reference["type"].as_str()?, reference["id"].as_str()?);
    index.get(&key).copied()
}

fn related<'a>(index: &Index<'a>, record: &Value, rel: &str) -> Option<&'a Value> {
    let data = &record["relationships"][rel]["data"];
    resolve(index, data.get(0).unwrap_or(data))
}

fn cover(album: &Value, index: &Index<'_>) -> Option<String> {
    let art = related(index, album, "coverArt")?;
    let files = art["attributes"]["files"].as_array()?;
    files
        .iter()
        .filter_map(|file| {
            let u = Url::parse(file["href"].as_str()?).ok()?;
            (u.scheme() == "https"
                && u.host_str() == Some("resources.tidal.com")
                && u.username().is_empty()
                && u.password().is_none()
                && u.port().is_none()
                && u.query().is_none()
                && u.as_str().len() <= 1024)
                .then(|| (file["meta"]["width"].as_u64().unwrap_or(0).abs_diff(160), u))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, url)| url.to_string())
}

fn song(id: &str, track: &Value, index: &Index<'_>) -> Item {
    let attrs = &track["attributes"];
    let artist = track["relationships"]["artists"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| resolve(index, entry))
        .map(|artist| field(&artist["attributes"]["name"]))
        .filter(|name| !name.is_empty())
        .take(12)
        .collect::<Vec<_>>()
        .join(", ");
    let album = related(index, track, "albums");
    let available = attrs["availability"].as_array();
    let has = |kind: &str| available.is_some_and(|a| a.iter().any(|v| v.as_str() == Some(kind)));
    let preview = !has("STREAM") && (has("PREVIEW") || has("STREAM_PREVIEW"));
    let blocked = attrs.is_null() || (available.is_some() && !has("STREAM") && !preview);
    let title = field(&attrs["title"]);
    Item {
        id: id.into(),
        url: format!("https://tidal.com/browse/track/{id}"),
        title: if title.is_empty() {
            format!("TIDAL · {id}")
        } else {
            title
        },
        artist,
        album: album
            .map(|a| field(&a["attributes"]["title"]))
            .unwrap_or_default(),
        artwork: album.and_then(|a| cover(a, index)).unwrap_or_default(),
        genre: field(&attrs["genre"]),
        key: field(&attrs["key"]),
        seconds: duration(&attrs["duration"]),
        bpm: attrs["bpm"].as_f64().filter(|v| *v > 0.0 && *v <= 1000.0),
        availability: if blocked {
            "Unavailable in this region or for this account".into()
        } else if preview {
            "Preview only".into()
        } else {
            String::new()
        },
        preview,
        blocked,
        ..Default::default()
    }
}

pub(super) fn fetch(
    token: &str,
    query: &Query,
    offset: usize,
    cursor: Option<&str>,
) -> Result<Page, String> {
    let me = api::get(
        Service::Tidal,
        token,
        endpoint(&Query::Account, None, None)?,
    )?;
    let user = &me["data"];
    let attrs = &user["attributes"];
    if matches!(query, Query::Account) {
        let id = user["id"].as_str().ok_or("TIDAL account unavailable")?;
        let name = ["username", "displayName", "firstName"]
            .iter()
            .map(|k| field(&attrs[*k]))
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| format!("TIDAL · {id}"));
        return Ok(Page {
            account: name,
            ..Default::default()
        });
    }
    let country = attrs["countryCode"]
        .as_str()
        .or_else(|| attrs["country"].as_str())
        .filter(|s| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic()));
    let doc = api::get(Service::Tidal, token, endpoint(query, cursor, country)?)?;
    let data = doc["data"]
        .as_array()
        .ok_or("Invalid TIDAL catalogue response")?;
    let included: Index<'_> = doc["included"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| Some(((v["type"].as_str()?, v["id"].as_str()?), v)))
        .collect();
    let mut page = Page::default();
    // Relationship data preserves playlist ordering and intentional duplicates.
    for reference in data {
        let Some(id) = reference["id"].as_str() else {
            continue;
        };
        let item = resolve(&included, reference).unwrap_or(reference);
        match reference["type"].as_str() {
            Some("playlists") if matches!(query, Query::Playlists) && playlist_id(id) => {
                let name = field(&item["attributes"]["name"]);
                page.playlists.push(Playlist {
                    id: id.into(),
                    name: if name.is_empty() {
                        format!("TIDAL · {id}")
                    } else {
                        name
                    },
                });
            }
            Some("tracks")
                if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) =>
            {
                page.items.push(song(id, item, &included));
            }
            _ => {}
        }
    }
    page.cursor = next_cursor(&doc).filter(|c| Some(c.as_str()) != cursor);
    page.next = page.cursor.as_ref().and_then(|_| offset.checked_add(1));
    Ok(page)
}
