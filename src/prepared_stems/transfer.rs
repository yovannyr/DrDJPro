//! Local-only v4 set attachments. Never deserialize paths into file operations.
//! The sole valid relative name is computed from the verified original bytes.
use super::{
    bundle, open_input, Data, PackageKey, PreparedStems, Result, StemIdentity, StemProfile,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// Portable reference to four aligned lossless tracks. The digest of the
/// manifest commits to the timebase, model profile and all four payload hashes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StemTransfer {
    media: [u8; 32],
    relative: String,
    manifest_sha256: [u8; 32],
    bytes: u64,
}

fn media_hex(media: &[u8; 32]) -> String {
    media.iter().map(|b| format!("{b:02x}")).collect()
}

impl StemTransfer {
    /// Original file SHA-256, independent of the catalog path.
    pub fn recording(&self) -> String {
        media_hex(&self.media)
    }

    /// Size of all four payloads plus the manifest, excluding filesystem overhead.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    fn directory(&self, root: &Path) -> Result<PathBuf> {
        let name = self.recording();
        if self.relative != format!("stems/{name}") {
            return Err("Invalid stem attachment path".into());
        }
        let parent = root.join("stems");
        let meta = fs::symlink_metadata(&parent)?;
        if !meta.is_dir() || bundle::linked(&meta) {
            return Err("Invalid stem attachment parent".into());
        }
        Ok(parent.join(name))
    }

    /// Check the entire attachment on the local I/O worker, without models.
    pub fn verify(&self, root: &Path, cancel: &dyn Fn() -> bool) -> Result<()> {
        let path = self.directory(root)?;
        if bundle::directory_size(&path, false)? != self.bytes {
            return Err("Stem attachment size mismatch".into());
        }
        self.check(&path, false, cancel)
    }

    /// The catalog key is derived locally, never taken from the sending catalog.
    pub fn identity(&self) -> StemIdentity {
        StemIdentity {
            media_sha256: self.media,
            key: PackageKey::Versioned(StemProfile::LOSSLESS.package_key(&self.media)),
        }
    }

    fn check(&self, path: &Path, pending: bool, cancel: &dyn Fn() -> bool) -> Result<()> {
        let verified = bundle::Bundle::open_at(path, self.identity(), cancel, pending)?;
        if verified.snapshot().checksum != self.manifest_sha256 {
            return Err("Stem attachment manifest changed".into());
        }
        Ok(())
    }
}

impl PreparedStems {
    /// Packed PCM16 sets have no portable, lossless four-file representation.
    pub fn transfer(&self) -> Result<StemTransfer> {
        if !matches!(self.data, Data::Planar(..)) {
            return Err("Prepare a lossless stem set first".into());
        }
        let media = self.identity().media_sha256;
        Ok(StemTransfer {
            media,
            relative: format!("stems/{}", media_hex(&media)),
            manifest_sha256: self.snapshot().checksum,
            bytes: bundle::directory_size(&self.path, false)?,
        })
    }

    /// Copy once into a caller-owned unpublished set. The caller must drop
    /// the entire staging directory on any error or cancellation.
    pub fn stage_transfer(&self, root: &Path, cancel: &dyn Fn() -> bool) -> Result<StemTransfer> {
        let transfer = self.transfer()?;
        let target = transfer.directory(root)?;
        super::stage::reserve(root, transfer.bytes)?;
        fs::create_dir(&target)?;
        copy_files(&self.path, &target, transfer.bytes, cancel)?;
        transfer.verify(root, cancel)?;
        Ok(transfer)
    }
}

fn copy_files(source: &Path, dest: &Path, bytes: u64, cancel: &dyn Fn() -> bool) -> Result<()> {
    if bundle::directory_size(source, false)? != bytes {
        return Err("Stem attachment changed".into());
    }
    let mut remaining = bytes;
    let mut buffer = vec![0u8; 65536];
    for name in (0..4)
        .map(bundle::filename)
        .chain([bundle::MANIFEST.to_owned()])
    {
        let mut input = open_input(&source.join(&name))?;
        let mut output = File::create_new(dest.join(name))?;
        loop {
            if cancel() {
                return Err("cancelled".into());
            }
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            remaining = remaining
                .checked_sub(n as u64)
                .ok_or("Stem attachment grew during copy")?;
            output.write_all(&buffer[..n])?;
        }
        output.sync_all()?;
    }
    if remaining != 0 || cancel() {
        return Err("Incomplete stem attachment".into());
    }
    Ok(())
}

/// A single writer reservation covers the entire import, including catalog commit.
/// No eviction or replacement is permitted during transfer. Pre-existing packages
/// must match the exact snapshot and are never included in rollback.
pub struct StemImport {
    added: Vec<(PathBuf, StemTransfer)>,
    reused: Vec<(PathBuf, StemTransfer)>,
    cache: PathBuf,
    _writer: File,
}

impl StemImport {
    /// Stage verified packages on the cache volume, off the UI and audio threads.
    pub fn stage(root: &Path, items: &[StemTransfer], cancel: &dyn Fn() -> bool) -> Result<Self> {
        if items.is_empty() || items.len() > 100 || cancel() {
            return Err("Invalid or cancelled stem batch (1–100 recordings)".into());
        }
        let cache = super::cache_directory()?;
        fs::create_dir_all(&cache)?;
        let mut batch = Self {
            added: Vec::new(),
            reused: Vec::new(),
            cache: cache.clone(),
            _writer: super::reserve_writer(&cache)?,
        };
        let existing = super::catalog::entries(&cache)?;
        let mut used = existing
            .iter()
            .try_fold(0u64, |sum, e| sum.checked_add(e.2))
            .ok_or("Cache size overflow")?;
        let limit = super::cache_budget()?;
        for item in items {
            let target = bundle::path(&cache, &item.media);
            let source = item.directory(root)?;
            if target.try_exists()? {
                item.verify(root, cancel)?;
                item.check(&target, false, cancel)?;
                batch.reused.push((target, item.clone()));
                continue;
            }
            used = used.checked_add(item.bytes).ok_or("Cache size overflow")?;
            if used > limit || existing.len() + batch.added.len() >= 100 {
                return Err(
                    "Stem import exceeds cache limit. Free space or increase the cache budget."
                        .into(),
                );
            }
            super::stage::reserve(&cache, item.bytes)?;
            // Crash recovery recognizes only the fixed partial directory or
            // complete, marked v4 directories with a matching key.
            let temp = tempfile::Builder::new()
                .prefix(bundle::PARTIAL)
                .rand_bytes(0)
                .tempdir_in(&cache)?;
            File::create_new(temp.path().join(bundle::PENDING))?.sync_all()?;
            copy_files(&source, temp.path(), item.bytes, cancel)?;
            item.check(temp.path(), true, cancel)?;
            fs::rename(temp.path(), &target)?;
            batch.added.push((target, item.clone()));
        }
        Ok(batch)
    }

    /// Recheck cache content on the importing worker before submitting the
    /// catalog change. A single unlink makes the whole group visible. A crash
    /// before it leaves no ready group, even after a durable catalog commit.
    pub fn publish(
        self,
        cancel: &dyn Fn() -> bool,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.publish_indexed(cancel, |_| commit())
    }

    /// Derive the target library's indexes from the verified destination
    /// files. The portable manifest itself cannot supply an index.
    pub fn publish_indexed(
        mut self,
        cancel: &dyn Fn() -> bool,
        commit: impl FnOnce(Vec<super::DeckIndex>) -> Result<()>,
    ) -> Result<()> {
        let mut indexes = Vec::new();
        for (items, pending) in [(&self.reused, false), (&self.added, true)] {
            for (root, item) in items {
                indexes.push(super::DeckIndex::build(
                    root,
                    item.identity(),
                    item.manifest_sha256,
                    pending,
                    cancel,
                )?);
            }
        }
        if cancel() {
            return Err("cancelled".into());
        }
        if self.added.is_empty() {
            return commit(indexes);
        }
        let gate = self.cache.join(bundle::IMPORTING);
        File::create_new(&gate)?.sync_all()?;
        for (root, _) in &self.added {
            fs::rename(root.join(bundle::PENDING), root.join(bundle::IMPORTED))?;
        }
        commit(indexes)?;
        fs::remove_file(&gate).map_err(|e| {
            format!("Catalog saved but stem cache unavailable. Import again under a new name: {e}")
        })?;
        for (root, _) in self.added.drain(..) {
            let _ = fs::remove_file(root.join(bundle::IMPORTED));
        }
        Ok(())
    }
}

impl Drop for StemImport {
    fn drop(&mut self) {
        if !self.added.is_empty() {
            // Recover only application-owned marked packages under our writer lock.
            let _ = bundle::recover(&self.cache);
        }
    }
}
