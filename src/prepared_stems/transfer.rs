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
        let identity = StemIdentity {
            media_sha256: self.media,
            key: PackageKey::Versioned(StemProfile::LOSSLESS.package_key(&self.media)),
        };
        let verified = bundle::Bundle::open(&path, identity, cancel)?;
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
