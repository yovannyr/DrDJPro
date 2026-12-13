use super::{Config, Release, ReleaseChannel, UpdateCheckResult};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::{io::Read, time::Duration};

const PAGE_LIMIT: usize = 2 * 1024 * 1024;
#[derive(Deserialize)]
struct Asset {
    browser_download_url: String,
}
#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    name: Option<String>,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<Asset>,
}
pub(crate) fn version(tag: &str) -> Option<semver::Version> {
    if tag.len() > 160 {
        return None;
    }
    let tag = tag.strip_prefix("desktop-preview-").unwrap_or(tag);
    semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}
pub(crate) fn check(config: &Config, current: &str) -> UpdateCheckResult {
    let result = fetch(config, current);
    match result {
        Ok(release) => UpdateCheckResult {
            update_available: release.as_ref().is_some_and(|r| r.is_newer_than(current)),
            latest_release: release,
            current_version: current.into(),
            error: None,
        },
        Err(error) => UpdateCheckResult {
            update_available: false,
            latest_release: None,
            current_version: current.into(),
            error: Some(error),
        },
    }
}
fn fetch(config: &Config, current: &str) -> Result<Option<Release>, String> {
    if version(current).is_none() {
        return Err("Invalid installed version".into());
    }
    let base = url::Url::parse(&config.api_base_url).map_err(|_| "Invalid release endpoint")?;
    if base.scheme() != "https"
        || base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
    {
        return Err("Update checks require an HTTPS release endpoint".into());
    }
    let parts: Vec<_> = config.github_repo.split('/').collect();
    if parts.len() != 2
        || parts.iter().any(|p| {
            p.is_empty()
                || *p == "."
                || *p == ".."
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
    {
        return Err("Invalid repository for update checks".into());
    }
    let client = Client::builder()
        .user_agent("DrDJPro-Updater")
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut best = None;
    for page in 1..=4 {
        let endpoint = base
            .join(&format!(
                "/repos/{}/releases?per_page=25&page={page}",
                config.github_repo
            ))
            .map_err(|e| e.to_string())?;
        let reply = client
            .get(endpoint)
            .header("Accept", "application/vnd.github+json")
            .send()
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        reply
            .take(PAGE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > PAGE_LIMIT {
            return Err("GitHub release metadata exceeded its size limit".into());
        }
        let entries: Vec<Entry> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let count = entries.len();
        for e in entries {
            let Some(v) = version(&e.tag_name) else {
                continue;
            };
            let preview =
                e.prerelease || !v.pre.is_empty() || e.tag_name.starts_with("desktop-preview-");
            if e.draft || (preview && config.channel == ReleaseChannel::Stable) {
                continue;
            }
            if best
                .as_ref()
                .is_some_and(|(old, _): &(semver::Version, Release)| v.cmp_precedence(old).is_le())
            {
                continue;
            }
            let urls = e
                .assets
                .into_iter()
                .map(|a| a.browser_download_url)
                .filter(|s| {
                    s.starts_with(&format!(
                        "https://github.com/{}/releases/download/",
                        config.github_repo
                    ))
                })
                .collect();
            best = Some((
                v.clone(),
                Release {
                    version: v.to_string(),
                    name: e.name.unwrap_or(e.tag_name),
                    pre_release: preview,
                    body: e.body.map(|s| s.chars().take(8192).collect()),
                    download_urls: urls,
                    published_at: e.published_at,
                },
            ));
        }
        if count < 25 {
            return Ok(best.map(|(_, r)| r));
        }
    }
    // GitHub lists releases by recency, not SemVer. Never assert currency after an incomplete scan.
    Err("Release list exceeds the bounded update-check window".into())
}
