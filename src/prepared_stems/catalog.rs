use super::{PreparedStems, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
    time::SystemTime,
};

/// Inputs to the package key, independent of the catalog, filename and host.
/// The decoder version identifies the decoding contract, including stream selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StemProfile<'a> {
    pub decoder: &'a str,
    pub model: &'a str,
    pub weights_sha256: [&'a str; 4],
    pub quality: &'a str,
    pub parameters: &'a str,
    pub channels: &'a str,
    pub sample_rate: u32,
    pub offset_frames: i64,
}

// Frozen compatibility boundary for the old PCM16 reader. Keep the four graph
// pins in Separator::probe order, available even in builds without drdj-ml.
pub(super) const PCM16_V1: StemProfile<'static> = StemProfile {
    decoder: "ffmpeg-0:a:0-f32le-v1",
    model: "drdj-spleeter-4stems-fp16-v1 486643021f18a4d057d282fff1d11b89a30e9887",
    weights_sha256: [
        "db47148ab1c52709ce694893f532c91abfe3edc4d46238939570e036a22878ca",
        "7ae4002e5633634674f74dc3356d5875b0da894d59ce0f60e844bb8f9cb8aa92",
        "ba4c4949a27222492cca49859901a873b4b71461dc48c7c5a51f93d31eb11f55",
        "3cc59116cb7195946ab9596d8ca25984d09c0f8a70db8cf85d063132f97bc61d",
    ],
    quality: "prepare-cpu-pcm16-v1",
    parameters: "fft=4096,hop=1024,frames=512,bins=1024,left=32,block=448,mask=v1",
    channels: "vocals:LR,drums:LR,bass:LR,other:LR",
    sample_rate: 44_100,
    offset_frames: 0,
};

impl StemProfile<'_> {
    /// Frozen packed PCM16 profile for reading existing sets.
    pub const CURRENT: StemProfile<'static> = PCM16_V1;
    /// Lossless output of the manifest-checked separator.
    pub const LOSSLESS: StemProfile<'static> = StemProfile {
        quality: "prepare-cpu-f32le-v4",
        ..PCM16_V1
    };

    /// Stable binary encoding. Lengths delimit adjacent variable-sized fields.
    pub fn package_key(&self, media_sha256: &[u8; 32]) -> [u8; 32] {
        let mut hash = Sha256::new_with_prefix(super::MAGIC);
        hash.update(media_sha256);
        for field in [self.decoder, self.model]
            .into_iter()
            .chain(self.weights_sha256)
            .chain([self.quality, self.parameters, self.channels])
        {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field.as_bytes());
        }
        hash.update(self.sample_rate.to_le_bytes());
        hash.update(self.offset_frames.to_le_bytes());
        hash.finalize().into()
    }
}

/// An old snapshot proves the source and payload, but has no model provenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKey {
    Versioned([u8; 32]),
    Legacy([u8; 32]),
}

/// Identity of a validated cache snapshot. Multiple catalog IDs can share it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StemIdentity {
    pub media_sha256: [u8; 32],
    pub key: PackageKey,
}

/// Last verified binding. It is never sufficient evidence of a cache hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogTrack {
    pub id: i32,
    pub last_verified: Option<StemIdentity>,
}

/// Worker endpoint for one desktop library. A hit always requires fresh verification.
pub trait StemCatalog: Send + Sync {
    fn find(&self, path: &Path) -> Result<Option<CatalogTrack>>;
    /// Permit cancellation while waiting for the storage worker during an inspection.
    fn find_cancellable(
        &self,
        path: &Path,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<CatalogTrack>>;
    /// Return a local seek index only for this exact catalog binding.
    /// This hint cannot replace original and page verification.
    fn seek_index(&self, _id: i32, _path: &Path, _identity: StemIdentity) -> Option<Vec<u8>> {
        None
    }
    /// Recheck the source after queueing, even for an already recorded identity.
    fn bind(
        &self,
        id: i32,
        path: &Path,
        stems: &PreparedStems,
        cancel: &Arc<AtomicBool>,
    ) -> Result<()>;
}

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
const CURRENT_PREFIX: &str = "spleeter-v3-";

pub(super) fn entry_path(cache: &Path, key: PackageKey) -> PathBuf {
    let (prefix, key) = match key {
        PackageKey::Versioned(key) => (CURRENT_PREFIX, key),
        PackageKey::Legacy(key) => ("spleeter-", key),
    };
    let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    cache.join(format!("{prefix}{hex}.stems"))
}
pub(super) fn entries(cache: &Path) -> Result<Vec<(SystemTime, PathBuf, u64)>> {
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
        if name
            .strip_prefix("stems-v4-")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            && entry.file_type()?.is_dir()
        {
            if let Ok((size, _)) = super::bundle::inventory(&entry.path()) {
                list.push((
                    entry
                        .path()
                        .join(super::bundle::MANIFEST)
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH),
                    entry.path(),
                    size,
                ));
            }
            continue;
        }
        let legacy = matches!(name, "spleeter-v1-0.stems" | "spleeter-v1-1.stems");
        let generated = name
            .strip_prefix(CURRENT_PREFIX)
            .or_else(|| name.strip_prefix("spleeter-"))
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
/// Number of cache slots and on-disk bytes, including incomplete sets.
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
    super::maintenance::clear(&cache)
}
/// Configured storage limit in bytes, independent of inference availability.
pub fn budget() -> Result<u64> {
    let mib = match std::env::var("DRDJ_STEM_CACHE_MIB") {
        Ok(s) => s
            .trim()
            .parse::<u64>()
            .map_err(|_| "DRDJ_STEM_CACHE_MIB must be a number in MiB")?
            .clamp(128, 8192),
        Err(std::env::VarError::NotPresent) => 1024,
        Err(e) => return Err(e.into()),
    };
    Ok(mib << 20)
}

/// The writer lock covers both publication and eviction. Only a fully written,
/// successfully published file can displace an existing set.
#[cfg(all(test, feature = "ml-import"))]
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
    // Old, unversioned snapshots are read-only until explicitly cleared. Count
    // them against the budget, but never evict them during a profile upgrade.
    files.retain(|(_, path, _)| {
        path.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(CURRENT_PREFIX))
    });
    if count - files.len() >= 100 || size - files.iter().map(|f| f.2).sum::<u64>() > budget {
        return Err("Not enough space without deleting legacy stems".into());
    }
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
