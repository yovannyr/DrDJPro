use super::{reserve_writer, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};
/// Worker-side directory shared with the existing command-line preparation path.
pub fn cache_directory() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("DRDJ_STEM_CACHE") {
        let dir = PathBuf::from(dir);
        return if dir.is_absolute() {
            Ok(dir)
        } else {
            Err("DRDJ_STEM_CACHE must be absolute".into())
        };
    }
    dirs::cache_dir()
        .filter(|p| p.is_absolute())
        .map(|p| p.join("DrDJPro/stems"))
        .ok_or_else(|| "No stem cache directory available".into())
}
pub(super) fn entry_path(cache: &Path, key: &[u8; 32]) -> PathBuf {
    let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    cache.join(format!("spleeter-{hex}.stems"))
}
fn entries(cache: &Path) -> Result<Vec<(SystemTime, PathBuf, u64)>> {
    let mut list = Vec::new();
    let dir = match fs::read_dir(cache) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(list),
        Err(e) => return Err(e.into()),
    };
    for entry in dir {
        let entry = entry?;
        let file = entry.file_name();
        let Some(name) = file.to_str() else { continue };
        let legacy = matches!(name, "spleeter-v1-0.stems" | "spleeter-v1-1.stems");
        let generated = name
            .strip_prefix("spleeter-")
            .and_then(|n| n.strip_suffix(".stems"))
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()));
        if !(legacy || generated) || !entry.file_type()?.is_file() {
            continue;
        }
        let meta = entry.metadata()?;
        list.push((
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            entry.path(),
            meta.len(),
        ));
    }
    Ok(list)
}
/// Number of completed sets and compressed bytes currently retained.
pub fn cache_usage() -> Result<(usize, u64)> {
    let list = entries(&cache_directory()?)?;
    Ok((list.len(), list.iter().map(|r| r.2).sum()))
}
/// Delete only application-owned completed stem sets while holding the writer lease.
pub fn clear_cache() -> Result<()> {
    let cache = cache_directory()?;
    if !cache.exists() {
        return Ok(());
    }
    let _guard = reserve_writer(&cache)?;
    for (_, path, _) in entries(&cache)? {
        fs::remove_file(path)?;
    }
    Ok(())
}
#[cfg(feature = "ml-import")]
pub(super) fn budget() -> Result<u64> {
    let mib = match std::env::var("DRDJ_STEM_CACHE_MIB") {
        Ok(s) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| "DRDJ_STEM_CACHE_MIB must be a number in MiB")?
            .clamp(128, 8192),
        Err(std::env::VarError::NotPresent) => 256,
        Err(e) => return Err(e.into()),
    };
    Ok(mib << 20)
}

/// The writer lock covers both publication and eviction. Only a fully written,
/// successfully published file can displace an existing set.
#[cfg(feature = "ml-import")]
pub(super) fn publish(
    temp: tempfile::NamedTempFile,
    cache: &Path,
    slot: &Path,
    budget: u64,
) -> Result<fs::File> {
    let bytes = temp.as_file().metadata()?.len();
    if bytes <= super::PAYLOAD_OFFSET || bytes > budget.min(super::MAX_SLOT) {
        return Err("Invalid stem cache entry size".into());
    }
    let mut files = entries(cache)?;
    files.retain(|r| r.1 != slot);
    files.sort_by_key(|r| r.0);
    let mut count = files.len();
    let mut size = files
        .iter()
        .try_fold(bytes, |sum, r| sum.checked_add(r.2))
        .ok_or("Stem cache size overflow")?;
    let file = temp.persist(slot)?;
    for (_, path, n) in files {
        if count < 100 && size <= budget {
            break;
        }
        if let Err(e) = fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                drop(file);
                fs::remove_file(slot).map_err(|rollback| {
                    format!(
                        "Stem cache eviction failed ({e}). Could not undo publication: {rollback}"
                    )
                })?;
                return Err(format!("Cannot make room in the stem cache: {e}").into());
            }
        }
        count -= 1;
        size -= n;
    }
    Ok(file)
}
