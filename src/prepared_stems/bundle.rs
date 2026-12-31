//! Lossless, aligned offline packages. All parsing, hashing and disk access is worker-only.
use super::{
    open_input, source_id, PackageKey, PreparedStems, Result, StemIdentity, StemProfile,
    StemSnapshot, MAX_FRAMES,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek},
    path::{Path, PathBuf},
};

const ROLES: [&str; 4] = ["vocals", "drums", "bass", "other"];
const MANIFEST: &str = "manifest.json";
const MAX_MANIFEST: u64 = 16384;
const BLOCK: usize = 4096;
const PROFILE: StemProfile<'static> = StemProfile::LOSSLESS;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    role: String,
    file: String,
    bytes: u64,
    sha256: [u8; 32],
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    media_sha256: [u8; 32],
    package_key: [u8; 32],
    model: String,
    weights_sha256: [String; 4],
    decoder: String,
    parameters: String,
    profile: String,
    quality_status: String,
    created_unix_ms: i64,
    format: String,
    sample_rate: u32,
    channels_per_stem: u8,
    frames: u64,
    duration_us: u64,
    offset_frames: i64,
    payloads: [Payload; 4],
}

fn filename(i: usize) -> String {
    format!("{}.f32le", ROLES[i])
}

impl Manifest {
    fn new(media: [u8; 32], frames: u64, created: i64, hashes: [[u8; 32]; 4]) -> Result<Self> {
        if !(1..=MAX_FRAMES).contains(&frames) || created <= 0 {
            return Err("Invalid frame count or creation date".into());
        }
        Ok(Self {
            schema: 4,
            media_sha256: media,
            package_key: PROFILE.package_key(&media),
            model: PROFILE.model.into(),
            weights_sha256: PROFILE.weights_sha256.map(String::from),
            decoder: PROFILE.decoder.into(),
            parameters: PROFILE.parameters.into(),
            profile: PROFILE.quality.into(),
            quality_status: "unassessed".into(),
            created_unix_ms: created,
            format: "stereo-f32le".into(),
            sample_rate: PROFILE.sample_rate,
            channels_per_stem: 2,
            frames,
            duration_us: frames * 1_000_000 / u64::from(PROFILE.sample_rate),
            offset_frames: PROFILE.offset_frames,
            payloads: std::array::from_fn(|i| Payload {
                role: ROLES[i].into(),
                file: filename(i),
                bytes: frames * 8,
                sha256: hashes[i],
            }),
        })
    }
}

pub(super) fn path(cache: &Path, media: &[u8; 32]) -> PathBuf {
    let key = PROFILE.package_key(media);
    let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    cache.join(format!("stems-v4-{hex}"))
}

pub(super) fn directory_size(root: &Path) -> Result<u64> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || linked(&meta) {
        return Err("Invalid package directory".into());
    }
    let mut total = 0u64;
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if name != MANIFEST && !(0..4).any(|i| name == filename(i).as_str()) {
            return Err("Unexpected package entry".into());
        }
        let m = fs::symlink_metadata(entry.path())?;
        if !m.is_file() || linked(&m) {
            return Err("Invalid package entry".into());
        }
        total = total.checked_add(m.len()).ok_or("Package size overflow")?;
        count += 1;
    }
    if count != 5 {
        return Err("Incomplete package".into());
    }
    Ok(total)
}

fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    m.is_symlink()
}

fn manifest_bytes(root: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_input(&root.join(MANIFEST))?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err("Oversized stem manifest".into());
    }
    Ok(bytes)
}

pub(super) struct Bundle {
    files: [File; 4],
    manifest: Manifest,
}

impl Bundle {
    /// Never resolve a filename from untrusted JSON. Reject even reordered roles.
    pub(super) fn open(
        root: &Path,
        identity: StemIdentity,
        cancel: &dyn Fn() -> bool,
    ) -> Result<PreparedStems> {
        if cancel() {
            return Err("cancelled".into());
        }
        directory_size(root)?;
        let bytes = manifest_bytes(root)?;
        let manifest: Manifest = serde_json::from_slice(&bytes)?;
        let expected = Manifest::new(
            identity.media_sha256,
            manifest.frames,
            manifest.created_unix_ms,
            std::array::from_fn(|i| manifest.payloads[i].sha256),
        )?;
        if expected != manifest || identity.key != PackageKey::Versioned(expected.package_key) {
            return Err("Incompatible stem manifest".into());
        }
        let files = [0, 1, 2, 3].map(|i| open_input(&root.join(filename(i))));
        let [a, b, c, d] = files;
        let mut bundle = Self {
            files: [a?, b?, c?, d?],
            manifest,
        };
        bundle.read(cancel, |_| Ok(()))?;
        for (i, file) in bundle.files.iter().enumerate() {
            if source_id(file)? != source_id(&open_input(&root.join(filename(i)))?)? {
                return Err("Stem file replaced".into());
            }
        }
        // The payload scan can take seconds. Never bind a stale manifest.
        directory_size(root)?;
        if manifest_bytes(root)? != bytes {
            return Err("Stem manifest changed during validation".into());
        }
        let checksum = Sha256::digest(&bytes).into();
        Ok(PreparedStems {
            path: root.to_owned(),
            frames: bundle.manifest.frames,
            data: super::Data::Planar(Box::new(bundle)),
            snapshot: StemSnapshot { identity, checksum },
        })
    }

    pub(super) fn read(
        &mut self,
        cancel: &dyn Fn() -> bool,
        mut consume: impl FnMut(&[[f32; 8]]) -> Result<()>,
    ) -> Result<()> {
        for file in &mut self.files {
            if file.metadata()?.len() != self.manifest.frames * 8 {
                return Err("Invalid stem length".into());
            }
            file.rewind()?;
        }
        let mut hashes = [(); 4].map(|_| Sha256::new());
        let mut buf = vec![0u8; BLOCK * 8];
        let mut frames = vec![[0f32; 8]; BLOCK];
        let mut left = self.manifest.frames;
        while left > 0 {
            if cancel() {
                return Err("cancelled".into());
            }
            let n = left.min(BLOCK as u64) as usize;
            for (i, file) in self.files.iter_mut().enumerate() {
                let bytes = &mut buf[..n * 8];
                file.read_exact(bytes)?;
                hashes[i].update(&*bytes);
                for (frame, lr) in frames.iter_mut().zip(bytes.as_chunks::<8>().0) {
                    for (ch, sample) in lr.as_chunks::<4>().0.iter().enumerate() {
                        let x = f32::from_le_bytes(*sample);
                        if !x.is_finite() {
                            return Err("Non-finite stem sample".into());
                        }
                        frame[i * 2 + ch] = x;
                    }
                }
            }
            consume(&frames[..n])?;
            left -= n as u64;
        }
        if cancel() {
            return Err("cancelled".into());
        }
        for (i, hash) in hashes.into_iter().enumerate() {
            let payload = &self.manifest.payloads[i];
            if <[u8; 32]>::from(hash.finalize()) != payload.sha256
                || self.files[i].metadata()?.len() != payload.bytes
            {
                return Err("Stem payload changed after validation".into());
            }
        }
        Ok(())
    }
}

#[cfg(feature = "ml-import")]
pub(super) use writer::Writer;
#[cfg(feature = "ml-import")]
mod writer {
    use super::*;
    use crate::prepared_stems::{catalog, stage};
    use std::io::Write;

    pub(in crate::prepared_stems) struct Writer {
        files: [File; 4],
        dir: tempfile::TempDir,
        hashes: [Sha256; 4],
        frames: u64,
        buf: Vec<u8>,
        budget: u64,
    }
    impl Writer {
        pub(in crate::prepared_stems) fn new(cache: &Path, budget: u64) -> Result<Self> {
            let dir = tempfile::Builder::new()
                .prefix(".stems-v4-")
                .tempdir_in(cache)?;
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| File::create_new(dir.path().join(filename(i))));
            Ok(Self {
                files: [a?, b?, c?, d?],
                dir,
                hashes: [(); 4].map(|_| Sha256::new()),
                frames: 0,
                buf: Vec::with_capacity(BLOCK * 8),
                budget,
            })
        }

        pub(in crate::prepared_stems) fn push(
            &mut self,
            block: &[[f32; 8]],
            cancel: &dyn Fn() -> bool,
        ) -> Result<u64> {
            let next = self
                .frames
                .checked_add(block.len() as u64)
                .ok_or("Frame overflow")?;
            if next > MAX_FRAMES || next * 32 + MAX_MANIFEST > self.budget {
                return Err("Stem input exceeds time or cache limit".into());
            }
            stage::reserve(self.dir.path(), block.len() as u64 * 32 + MAX_MANIFEST)?;
            for chunk in block.chunks(BLOCK) {
                if cancel() {
                    return Err("cancelled".into());
                }
                for (i, file) in self.files.iter_mut().enumerate() {
                    self.buf.clear();
                    for frame in chunk {
                        for sample in &frame[i * 2..i * 2 + 2] {
                            if !sample.is_finite() {
                                return Err("Non-finite separator output".into());
                            }
                            self.buf.extend_from_slice(&sample.to_le_bytes());
                        }
                    }
                    self.hashes[i].update(&self.buf);
                    file.write_all(&self.buf)?;
                }
            }
            self.frames = next;
            Ok(next)
        }

        pub(in crate::prepared_stems) fn publish(
            self,
            source: &Path,
            media: [u8; 32],
            cancel: &dyn Fn() -> bool,
        ) -> Result<PreparedStems> {
            let root = self.dir.path();
            let cache = root.parent().ok_or("Missing cache")?;
            let manifest = Manifest::new(
                media,
                self.frames,
                chrono::Utc::now().timestamp_millis(),
                self.hashes.map(|h| h.finalize().into()),
            )?;
            for file in self.files {
                file.sync_all()?;
            }
            let mut out = File::create_new(root.join(MANIFEST))?;
            out.write_all(&serde_json::to_vec(&manifest)?)?;
            out.sync_all()?;
            drop(out);
            let identity = StemIdentity {
                media_sha256: media,
                key: PackageKey::Versioned(manifest.package_key),
            };
            // Windows denies directory renames while child files are open,
            // even with FILE_SHARE_DELETE. Release the staging handles first.
            let expected = Bundle::open(root, identity, cancel)?.snapshot();
            let target = path(cache, &media);
            let entries = catalog::entries(cache)?;
            let size = entries
                .iter()
                .try_fold(directory_size(root)?, |sum, e| sum.checked_add(e.2))
                .ok_or("Cache overflow")?;
            if entries.len() >= 100 || size > self.budget || target.try_exists()? {
                return Err("Cache full or target already exists".into());
            }
            identity.verify_path(source, cancel)?;
            if cancel() {
                return Err("cancelled".into());
            }
            fs::rename(root, &target)?;
            let _ = self.dir.keep();
            let prepared = Bundle::open(&target, identity, cancel)?;
            if prepared.snapshot() != expected {
                return Err("Stem package changed at publication".into());
            }
            // The final payload scan can outlast a same-size source replacement.
            identity.verify_path(source, cancel)?;
            Ok(prepared)
        }
    }
}

pub(super) fn remove(root: &Path) -> Result<()> {
    directory_size(root)?;
    for i in 0..4 {
        fs::remove_file(root.join(filename(i)))?;
    }
    fs::remove_file(root.join(MANIFEST))?;
    fs::remove_dir(root)?;
    Ok(())
}

#[cfg(all(test, feature = "ml-import"))]
mod tests;
