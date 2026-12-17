//! Stage a release artifact for inspection; a matching checksum does not authorize execution.
use super::{github::version, GITHUB_REPO};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
const MAX: u64 = 384 * 1024 * 1024;
fn digest_ok(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())
}
pub(crate) fn verify_file(path: &Path, expected: &str) -> Result<bool, String> {
    if !digest_ok(expected) {
        return Ok(false);
    }
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX {
        return Err("Invalid update package file or size".into());
    }
    let mut digest = Sha256::new();
    let n = std::io::copy(&mut Read::by_ref(&mut file).take(MAX + 1), &mut digest)
        .map_err(|e| e.to_string())?;
    Ok(n <= MAX && format!("{:x}", digest.finalize()).eq_ignore_ascii_case(expected))
}
fn platform() -> Result<&'static str, String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("-Windows-x64.msi"),
        ("linux", "x86_64") => Ok("-Ubuntu-amd64.deb"),
        ("macos", "aarch64") => Ok("-macOS-Apple-Silicon.dmg"),
        ("macos", "x86_64") => Ok("-macOS-Intel.dmg"),
        _ => Err("No release package for this platform".into()),
    }
}
fn asset<'a>(urls: &'a [String], release: &semver::Version, name: &str) -> Result<&'a str, String> {
    let prefix = format!("https://github.com/{GITHUB_REPO}/releases/download/");
    let mut found = urls.iter().filter(|url| {
        url.strip_prefix(&prefix)
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(tag, file)| file == name && version(tag).as_ref() == Some(release))
    });
    let url = found
        .next()
        .ok_or_else(|| format!("Release asset missing: {name}"))?;
    if found.next().is_some() {
        return Err("Ambiguous release asset".into());
    }
    Ok(url)
}
/// Download the named repository release into an explicit cache directory. Reports confirmed
/// byte counts; returns an on-disk, checksum-verified package without launching an installer.
pub fn stage(
    release: &str,
    urls: &[String],
    dir: &Path,
    mut progress: impl FnMut(u64, Option<u64>),
    cancel: impl Fn() -> bool,
) -> Result<PathBuf, String> {
    let v = version(release).ok_or("Invalid release version")?;
    let name = format!(
        "Dr-DJ-Pro-{}.{}.{}{}",
        v.major,
        v.minor,
        v.patch,
        platform()?
    );
    let package = asset(urls, &v, &name)?;
    let sums = asset(urls, &v, "SHA256SUMS.txt")?;
    if package.rsplit_once('/').map(|s| s.0) != sums.rsplit_once('/').map(|s| s.0) {
        return Err("Package and checksum belong to different release tags".into());
    }
    let client = Client::builder()
        .https_only(true)
        .user_agent("DrDJPro-Updater")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() < 5
                && a.url().scheme() == "https"
                && matches!(
                    a.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                a.follow()
            } else {
                a.error("Unexpected release redirect")
            }
        }))
        .build()
        .map_err(|e| e.to_string())?;
    let get = |url: &str| {
        client
            .get(url)
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| e.without_url().to_string())
    };
    if cancel() {
        return Err("Download cancelled".into());
    }
    let mut manifest = String::new();
    get(sums)?
        .take(65537)
        .read_to_string(&mut manifest)
        .map_err(|e| e.to_string())?;
    if manifest.len() > 65536 {
        return Err("Checksum list too large".into());
    }
    let mut hashes = manifest.lines().filter_map(|line| {
        let (hash, file) = line.split_once(' ')?;
        (file.trim_start_matches([' ', '*']) == name && digest_ok(hash)).then_some(hash)
    });
    let expected = hashes.next().ok_or("Package checksum missing")?;
    if hashes.next().is_some() {
        return Err("Ambiguous package checksum".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let target = dir.join(format!("{release}-{name}"));
    if target.exists() {
        return if verify_file(&target, expected)? {
            Ok(target)
        } else {
            Err("Existing cached package has a different checksum".into())
        };
    }
    let mut stream = get(package)?;
    let total = stream.content_length();
    if total.is_some_and(|n| n > MAX) {
        return Err("Update package too large".into());
    }
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut bytes = 0u64;
    let mut buf = [0u8; 32 * 1024];
    loop {
        if cancel() {
            return Err("Download cancelled".into());
        }
        let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > MAX {
            return Err("Update exceeds package size limit".into());
        }
        temp.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        hash.update(&buf[..n]);
        progress(bytes, total);
    }
    if bytes == 0
        || total.is_some_and(|v| bytes != v)
        || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected)
    {
        return Err("Incomplete update or checksum mismatch".into());
    }
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist_noclobber(&target)
        .map_err(|e| e.error.to_string())?;
    Ok(target)
}

#[test]
fn stable_assets_require_the_canonical_repository_and_matching_tag() {
    let v = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
    let name = "SHA256SUMS.txt";
    let url = format!("https://github.com/yovannyr/DrDJPro/releases/download/v{v}/{name}");
    let urls = [url.clone()];
    assert_eq!(asset(&urls, &v, name).unwrap(), url);
    assert!(asset(&[url.replace("/DrDJPro/", "/other/")], &v, name).is_err());
    assert!(asset(&[url.replace(&format!("/v{v}/"), "/v99.99.99/")], &v, name).is_err());
}
