//! Lossless, aligned offline packages. All parsing, hashing and disk access is worker-only.
mod index;
mod pages;
#[cfg(feature = "ml-import")]
mod progressive;
use super::{
    open_input, source_id, PackageKey, PreparedStems, Result, StemIdentity, StemProfile,
    StemSnapshot, MAX_FRAMES,
};
pub use index::{DeckIndex, IndexedDeck, Meter};
pub use pages::{DeckPages, PAGE_FRAMES};
#[cfg(feature = "ml-import")]
pub use progressive::ProgressivePages;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek},
    path::{Path, PathBuf},
};

const ROLES: [&str; 4] = ["vocals", "drums", "bass", "other"];
pub(super) const PARTIAL: &str = ".drdj-stems-v4.partial";
pub(super) const MANIFEST: &str = "manifest.json";
// Creating the empty marker is a single operation. No crash can leave a
// half-written claim that makes the staging directory unrecoverable.
pub(super) const PENDING: &str = ".drdjpro-v4-4stems-publishing";
// A single marker gates all directories renamed from PENDING to IMPORTED.
// Only the cache writer creates/removes it. A crash leaves the whole set hidden.
pub(super) const IMPORTING: &str = ".drdjpro-v4-import-pending";
pub(super) const IMPORTED: &str = ".drdjpro-v4-import-member";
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

pub(super) fn filename(i: usize) -> String {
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

// Keep the LRU stamp separate from payload times used for fast opens.
// Read-only media are usable even when updating the stamp is impossible.
pub(super) fn touch(root: &Path) {
    if let Ok(file) = File::options().write(true).open(root.join(MANIFEST)) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

pub(super) fn path(cache: &Path, media: &[u8; 32]) -> PathBuf {
    let key = PROFILE.package_key(media);
    let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    cache.join(format!("stems-v4-{hex}"))
}

pub(super) fn directory_size(root: &Path, pending: bool) -> Result<u64> {
    let (size, count) = inspect(root, pending)?;
    if count != 5 {
        return Err("Incomplete package".into());
    }
    Ok(size)
}

pub(super) fn inventory(root: &Path) -> Result<(u64, usize)> {
    inspect(root, false)
}

fn inspect(root: &Path, pending: bool) -> Result<(u64, usize)> {
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || linked(&meta) {
        return Err("Invalid package directory".into());
    }
    let mut marker = false;
    let mut total = 0u64;
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == IMPORTED {
            let m = fs::symlink_metadata(entry.path())?;
            if !m.is_file()
                || linked(&m)
                || m.len() != 0
                || pending
                || root
                    .parent()
                    .ok_or("Missing cache")?
                    .join(IMPORTING)
                    .try_exists()?
            {
                return Err("Stem import is not published".into());
            }
            continue;
        }
        if pending && name == PENDING {
            let m = fs::symlink_metadata(entry.path())?;
            if !m.is_file() || linked(&m) || m.len() != 0 {
                return Err("Unrecognized stem staging marker".into());
            }
            marker = true;
            continue;
        }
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
    if pending != marker {
        return Err("Missing stem staging marker".into());
    }
    Ok((total, count))
}

pub(super) fn linked(m: &fs::Metadata) -> bool {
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

fn decode(i: usize, bytes: &[u8], frames: &mut [[f32; 8]]) -> Result<()> {
    for (frame, lr) in frames.iter_mut().zip(bytes.as_chunks::<8>().0) {
        for (ch, sample) in lr.as_chunks::<4>().0.iter().enumerate() {
            let x = f32::from_le_bytes(*sample);
            if !x.is_finite() {
                return Err("Non-finite stem sample".into());
            }
            frame[i * 2 + ch] = x;
        }
    }
    Ok(())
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
        Self::open_at(root, identity, cancel, false)
    }

    pub(super) fn open_at(
        root: &Path,
        identity: StemIdentity,
        cancel: &dyn Fn() -> bool,
        pending: bool,
    ) -> Result<PreparedStems> {
        let (bundle, lease, snapshot, ()) =
            Self::inspect_at(root, identity, cancel, pending, |bundle, _| {
                bundle.read(cancel, |_| Ok(()))
            })?;
        Ok(PreparedStems {
            path: root.to_owned(),
            frames: bundle.manifest.frames,
            data: super::Data::Planar(Box::new(bundle), lease),
            snapshot,
        })
    }

    // Common manifest, lease and replacement checks. Only the full scan
    // above constructs PreparedStems. The index path returns a page reader.
    fn inspect_at<T>(
        root: &Path,
        identity: StemIdentity,
        cancel: &dyn Fn() -> bool,
        pending: bool,
        verify: impl FnOnce(&mut Self, StemSnapshot) -> Result<T>,
    ) -> Result<(Self, super::CacheLease, StemSnapshot, T)> {
        if cancel() {
            return Err("cancelled".into());
        }
        directory_size(root, pending)?;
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
        let snapshot = StemSnapshot {
            identity,
            checksum: Sha256::digest(&bytes).into(),
        };
        let result = verify(&mut bundle, snapshot)?;
        if cancel() {
            return Err("cancelled".into());
        }
        for (i, file) in bundle.files.iter().enumerate() {
            if source_id(file)? != source_id(&open_input(&root.join(filename(i)))?)? {
                return Err("Stem file replaced".into());
            }
        }
        // The payload scan can take seconds. Never bind a stale manifest.
        directory_size(root, pending)?;
        let lease = super::CacheLease::acquire(&root.join(MANIFEST))?;
        if manifest_bytes(root)? != bytes {
            return Err("Stem manifest changed during validation".into());
        }
        Ok((bundle, lease, snapshot, result))
    }

    pub(super) fn read(
        &mut self,
        cancel: &dyn Fn() -> bool,
        consume: impl FnMut(&[[f32; 8]]) -> Result<()>,
    ) -> Result<()> {
        self.scan(cancel, consume, None)
    }

    fn scan(
        &mut self,
        cancel: &dyn Fn() -> bool,
        mut consume: impl FnMut(&[[f32; 8]]) -> Result<()>,
        mut pages: Option<&mut Vec<[u8; 32]>>,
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
            let mut digest = Sha256::new();
            for (i, file) in self.files.iter_mut().enumerate() {
                let bytes = &mut buf[..n * 8];
                file.read_exact(bytes)?;
                hashes[i].update(&*bytes);
                if pages.is_some() {
                    digest.update(&*bytes);
                }
                decode(i, bytes, &mut frames[..n])?;
            }
            if let Some(index) = &mut pages {
                index.push(digest.finalize().into());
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
    use crate::prepared_stems::stage;
    use std::io::Write;

    // Drop file handles before cleanup. Remove the ownership marker last,
    // including on cancellation, so a second interruption is recoverable.
    struct Pending {
        root: PathBuf,
        active: bool,
        preview: Option<progressive::Producer>,
    }
    impl Pending {
        fn path(&self) -> &Path {
            &self.root
        }
    }
    impl Drop for Pending {
        fn drop(&mut self) {
            if self.active {
                if let Some(preview) = &self.preview {
                    preview.revoke();
                }
                let _ = discard_pending(&self.root);
            }
        }
    }

    pub(in crate::prepared_stems) struct Writer {
        files: [File; 4],
        dir: Pending,
        hashes: [Sha256; 4],
        frames: u64,
        buf: Vec<u8>,
        budget: u64,
    }
    impl Writer {
        pub(in crate::prepared_stems) fn new(cache: &Path, budget: u64) -> Result<Self> {
            let dir = tempfile::Builder::new()
                .prefix(PARTIAL)
                .rand_bytes(0)
                .tempdir_in(cache)?;
            File::create_new(dir.path().join(PENDING))?.sync_all()?;
            let dir = Pending {
                root: dir.keep(),
                active: true,
                preview: None,
            };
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

        pub(in crate::prepared_stems) fn preview(
            &mut self,
            expected: u64,
        ) -> Result<ProgressivePages> {
            if self.frames != 0 || self.dir.preview.is_some() {
                return Err("Preview must start before preparation".into());
            }
            let (producer, reader) = progressive::Producer::start(self.dir.path(), expected)?;
            self.dir.preview = Some(producer);
            Ok(reader)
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
                let mut preview_hash = self.dir.preview.as_ref().map(|_| Sha256::new());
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
                    if let Some(hash) = &mut preview_hash {
                        hash.update(&self.buf);
                    }
                }
                if let (Some(producer), Some(hash)) = (&self.dir.preview, preview_hash) {
                    producer.append(chunk.len(), hash.finalize().into())?;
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
            let expected = Bundle::open_at(root, identity, cancel, true)?.snapshot();
            let target = path(cache, &media);
            let mut space = super::super::maintenance::Space::plan(
                cache,
                &target,
                directory_size(root, true)?,
                self.budget,
                std::env::var("DRDJ_STEM_LRU").as_deref() == Ok("1"),
                source,
            )?;
            identity.verify_path(source, cancel)?;
            if cancel() {
                return Err("cancelled".into());
            }
            space.repair()?;
            if let Some(preview) = &self.dir.preview {
                preview.rename(root, &target)?;
            } else {
                fs::rename(root, &target)?;
            }
            let mut pending = self.dir;
            pending.root = target;
            // The marker makes this directory invisible to normal lookups.
            // Removing it is the only commit point, after all fallible checks.
            let target = pending.path();
            let prepared = Bundle::open_at(target, identity, cancel, true)?;
            if prepared.snapshot() != expected {
                return Err("Stem package changed at publication".into());
            }
            if let Some(preview) = &pending.preview {
                preview.pin(prepared.deck_lease())?;
            }
            // Both the final scan and a pending preview read can outlast
            // cancellation or a same-size source replacement.
            identity.verify_path(source, cancel)?;
            if cancel() {
                return Err("cancelled".into());
            }
            space.finish()?;
            fs::remove_file(target.join(PENDING))?;
            pending.active = false;
            Ok(prepared)
        }
    }
}

/// Only admit packages whose manifest, name and media identity agree.
pub(super) fn owned_key(root: &Path, pending: bool) -> Result<[u8; 32]> {
    inspect(root, pending)?;
    let m: Manifest = serde_json::from_slice(&manifest_bytes(root)?)?;
    let expected = Manifest::new(
        m.media_sha256,
        m.frames,
        m.created_unix_ms,
        std::array::from_fn(|i| m.payloads[i].sha256),
    )?;
    if m != expected || path(root.parent().ok_or("Missing cache")?, &m.media_sha256) != root {
        return Err("Unrecognized stem cache directory".into());
    }
    Ok(m.package_key)
}

pub(super) fn remove_files(root: &Path, pending: bool) -> Result<()> {
    inspect(root, pending)?;
    for name in (0..4).map(filename).chain([MANIFEST.to_string()]) {
        match fs::remove_file(root.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub(super) fn discard_pending(root: &Path) -> Result<()> {
    remove_files(root, true)?;
    fs::remove_file(root.join(PENDING))?;
    fs::remove_dir(root)?;
    Ok(())
}

fn marked(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() == 0 && !linked(&m) => Ok(true),
        Ok(_) => Err("Invalid stem import marker".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn recover(cache: &Path) -> Result<()> {
    let gate = cache.join(IMPORTING);
    let interrupted = marked(&gate)?;
    for entry in fs::read_dir(cache)? {
        let entry = entry?;
        let root = entry.path();
        let name = entry.file_name();
        let partial = name == PARTIAL;
        if !partial
            && !name
                .to_str()
                .and_then(|s| s.strip_prefix("stems-v4-"))
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            continue;
        }
        let m = fs::symlink_metadata(&root)?;
        if !m.is_dir() || linked(&m) {
            continue;
        }
        let member = root.join(IMPORTED);
        if !partial && marked(&member)? {
            if interrupted {
                if root.join(PENDING).try_exists()? {
                    return Err("Conflicting stem staging markers".into());
                }
                fs::rename(member, root.join(PENDING))?;
            } else {
                // Publication succeeded but cleanup was interrupted.
                owned_key(&root, false)?;
                fs::remove_file(member)?;
            }
        }
        if fs::read_dir(&root)?.next().is_none() {
            // Interruption after unlinking the manifest or before creating the marker.
            fs::remove_dir(&root)?;
        } else if partial
            || (root.join(PENDING).try_exists()?
                && (matches!(inspect(&root, true), Ok((0, 0))) || owned_key(&root, true).is_ok()))
        {
            discard_pending(&root)?;
        }
    }
    if interrupted {
        fs::remove_file(gate)?;
    }
    Ok(())
}

#[cfg(all(test, feature = "ml-import"))]
mod tests;
