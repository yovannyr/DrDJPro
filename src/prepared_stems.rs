//! Worker-only content-addressed four-stem cache. Up to 100 completed sets
//! share a byte budget. One staged set is bounded separately on the same drive.
mod bundle;
#[cfg(feature = "ml-import")]
pub use bundle::ProgressivePages;
pub use bundle::{DeckIndex, DeckPages, IndexedDeck, Meter as StemMeter, PAGE_FRAMES};
mod catalog;
#[cfg(feature = "ml-import")]
mod demand;
#[cfg(feature = "ml-import")]
pub use demand::{DemandStream, Segment, DEMAND_CAPACITY};
mod maintenance;
pub use maintenance::{pin_playlist, pinned_playlists, CacheLease};
mod stage;
mod transfer;
#[cfg(feature = "ml-import")]
use crate::media::stems::StemCache;
use crate::media::stems::{StemMixState, VoiceCategory};
pub use catalog::{
    budget as cache_budget, cache_directory, cache_usage, clear_cache, CatalogTrack, PackageKey,
    StemCatalog, StemIdentity, StemProfile,
};
#[cfg(feature = "ml-import")]
use drdj_ml::stem_tracking::Separator;
#[cfg(all(test, feature = "ml-import"))]
use flate2::{write::ZlibEncoder, Compression};
use flate2::{Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
#[cfg(feature = "ml-import")]
use std::process::{Command, Stdio};
use std::{
    error::Error,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
pub use transfer::{StemImport, StemTransfer};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
// Keep existing sets readable if the user later lowers the write budget.
const MAX_SLOT: u64 = 512 << 20;
const MAX_FRAMES: u64 = 44_100 * 3600;
const LEGACY_MAGIC: &[u8; 8] = b"DRDJST02";
// Same packed PCM16 codec, but both the header and checksum now bind the profile.
const MAGIC: &[u8; 8] = b"DRDJST03";
const FRAMES_OFFSET: u64 = 40;
const PAYLOAD_OFFSET: u64 = FRAMES_OFFSET + 8 + 32;
#[cfg(feature = "ml-import")]
const STAGING: &str = "spleeter-preparation.partial";

fn reserve_writer(cache: &Path) -> Result<File> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(cache.join("spleeter-preparation.lock"))?;
    lock.try_lock()
        .map_err(|e| format!("could not reserve stem cache: {e}"))?;
    bundle::recover(cache)?;
    // The old fixed PCM16 temporary name cannot prove ownership. Leave any
    // such file untouched. Only the marked v4 stage is reused.
    Ok(lock)
}

struct SourceHashes {
    media: [u8; 32],
    legacy: [u8; 32],
}

// A source or slot replaced with a FIFO must not strand the Prepare worker.
fn open_input(path: &Path) -> Result<File> {
    let mut opts = File::options();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    let file = opts.open(path)?;
    if !file.metadata()?.is_file() {
        return Err("Expected a regular stem input".into());
    }
    Ok(file)
}

// Keep the hashed handle open while resolving the path again. A rename can leave
// the old handle readable, with exactly the same length and mtime as its successor.
#[cfg(unix)]
fn source_id(file: &File) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
#[derive(PartialEq, Eq)]
enum WindowsFileId {
    Native(u64, [u8; 16]),
    ExFat(u32, u64),
}

#[cfg(windows)]
fn source_id(file: &File) -> Result<WindowsFileId> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            GetVolumeInformationByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO,
        },
    };
    let handle = HANDLE(file.as_raw_handle() as isize);
    let mut info = FILE_ID_INFO::default();
    // SAFETY: file owns the live handle and info is writable for the supplied size.
    let native = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(std::io::Error::other);
    match native {
        Ok(()) if info.FileId.Identifier != [0; 16] => {
            return Ok(WindowsFileId::Native(
                info.VolumeSerialNumber,
                info.FileId.Identifier,
            ))
        }
        Ok(()) => return Err("Missing stem source file ID".into()),
        Err(err) => {
            // exFAT rejects FileIdInfo with ERROR_INVALID_PARAMETER. Do not
            // truncate native ReFS/NTFS IDs or mask failures on other volumes.
            let mut name = [0u16; 32];
            // SAFETY: the live file handle and writable slice outlive the call.
            unsafe {
                GetVolumeInformationByHandleW(handle, None, None, None, None, Some(&mut name))
            }?;
            if !name
                .iter()
                .copied()
                .take_while(|c| *c != 0)
                .eq("exFAT".encode_utf16())
            {
                return Err(err.into());
            }
        }
    }
    let mut basic = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: handle is still owned by file and basic is writable for this call.
    unsafe { GetFileInformationByHandle(handle, &mut basic) }?;
    let index = u64::from(basic.nFileIndexHigh) << 32 | u64::from(basic.nFileIndexLow);
    if index == 0 || index == u64::MAX {
        return Err("Missing exFAT file index".into());
    }
    // Compare only while both handles are open. Never persist this index or
    // substitute it for the original SHA-256 or per-page checks.
    Ok(WindowsFileId::ExFat(basic.dwVolumeSerialNumber, index))
}

/// Fingerprint a regular file on the decoder worker. Keep the handle alive
/// until decoding completes so a path replacement can be detected.
pub struct DecodeSource {
    file: File,
    digest: [u8; 32],
}

impl DecodeSource {
    /// Hash before decoding using bounded reads and the same cancellation as playback.
    pub fn capture(path: &Path, cancel: &dyn Fn() -> bool) -> Result<Self> {
        let mut file = open_input(path)?;
        let digest = hash_remaining(&mut file, Sha256::new(), None, cancel)?;
        Ok(Self { file, digest })
    }

    /// Reject a renamed or replaced input, even if its length and timestamp agree.
    pub fn finish(self, path: &Path) -> Result<[u8; 32]> {
        if source_id(&self.file)? != source_id(&open_input(path)?)? {
            return Err("Source changed during decoding".into());
        }
        Ok(self.digest)
    }
}

impl SourceHashes {
    // Both keys in one cancellable pass. Never trust a size/mtime match on its own.
    fn read(file: &mut File, cancel: &dyn Fn() -> bool) -> Result<Self> {
        let before = file.metadata()?;
        if !before.is_file() || before.len() == 0 {
            return Err("Missing or empty stem source".into());
        }
        file.rewind()?;
        let mut legacy = Sha256::new_with_prefix(LEGACY_MAGIC);
        let media = hash_remaining(file, Sha256::new(), Some(&mut legacy), cancel)?;
        let after = file.metadata()?;
        if after.len() != before.len() || before.modified().ok() != after.modified().ok() {
            return Err("Stem source changed during hashing".into());
        }
        Ok(Self {
            media,
            legacy: legacy.finalize().into(),
        })
    }

    fn versioned(&self, profile: &StemProfile<'_>) -> StemIdentity {
        StemIdentity {
            media_sha256: self.media,
            key: PackageKey::Versioned(profile.package_key(&self.media)),
        }
    }
}

impl PackageKey {
    fn header(self) -> (&'static [u8; 8], [u8; 32]) {
        match self {
            Self::Versioned(key) => (MAGIC, key),
            Self::Legacy(key) => (LEGACY_MAGIC, key),
        }
    }

    fn checksum(self, frames: u64) -> Sha256 {
        let mut hash = Sha256::new();
        if let Self::Versioned(key) = self {
            hash.update(MAGIC);
            hash.update(key);
        }
        hash.update(frames.to_le_bytes());
        hash
    }
}

fn hash_remaining(
    file: &mut File,
    mut hash: Sha256,
    mut legacy: Option<&mut Sha256>,
    cancel: &dyn Fn() -> bool,
) -> Result<[u8; 32]> {
    visit_remaining(file, cancel, |bytes| {
        hash.update(bytes);
        if let Some(other) = &mut legacy {
            other.update(bytes);
        }
    })?;
    Ok(hash.finalize().into())
}

fn visit_remaining(
    file: &mut File,
    cancel: &dyn Fn() -> bool,
    mut consume: impl FnMut(&[u8]),
) -> Result<()> {
    let mut chunk = [0; 65536];
    let end = file.metadata()?.len();
    let mut remaining = end
        .checked_sub(file.stream_position()?)
        .ok_or("Truncated stem input")?;
    loop {
        if cancel() {
            return Err("cancelled".into());
        }
        if remaining == 0 {
            break;
        }
        let n = remaining.min(chunk.len() as u64) as usize;
        file.read_exact(&mut chunk[..n])?;
        remaining -= n as u64;
        consume(&chunk[..n]);
    }
    if file.metadata()?.len() != end {
        return Err("Stem input changed during hashing".into());
    }
    Ok(())
}

// Hash exactly the compressed bytes passed to the decoder. Check the entire
// stream including its trailer, even when the advertised PCM is already full.
fn read_payload(
    file: &mut File,
    key: PackageKey,
    frames: u64,
    cancel: &dyn Fn() -> bool,
    mut consume: impl FnMut(&[[u8; 16]]) -> Result<()>,
) -> Result<[u8; 32]> {
    let size = file.metadata()?.len();
    if !(PAYLOAD_OFFSET + 1..=MAX_SLOT).contains(&size) || !(1..=MAX_FRAMES).contains(&frames) {
        return Err("Invalid stem cache size or frame count".into());
    }
    let mut hash = key.checksum(frames);
    let mut decoder = Decompress::new(true);
    let mut buffers = vec![0; 2 * 65536];
    let (input, output) = buffers.split_at_mut(65536);
    let mut remaining = size - PAYLOAD_OFFSET;
    let (mut start, mut end, mut filled) = (0, 0, 0);
    loop {
        if cancel() {
            return Err("cancelled".into());
        }
        if start == end && remaining > 0 {
            start = 0;
            end = remaining.min(input.len() as u64) as usize;
            file.read_exact(&mut input[..end])?;
            remaining -= end as u64;
            hash.update(&input[..end]);
        }
        let (before_in, before_out) = (decoder.total_in(), decoder.total_out());
        let status = decoder.decompress(
            &input[start..end],
            &mut output[filled..],
            FlushDecompress::None,
        )?;
        start += (decoder.total_in() - before_in) as usize;
        filled += (decoder.total_out() - before_out) as usize;
        if decoder.total_out() > frames * 16 {
            return Err("Invalid stem payload length".into());
        }
        // An input boundary may split a frame. Only hand off whole blocks or
        // the final aligned tail, so the visitor never drops partial samples.
        if filled == output.len() || (status == Status::StreamEnd && filled > 0) {
            let (block, tail) = output[..filled].as_chunks::<16>();
            if !tail.is_empty() {
                return Err("Invalid stem payload length".into());
            }
            consume(block)?;
            filled = 0;
        }
        if status == Status::StreamEnd {
            if decoder.total_out() != frames * 16
                || decoder.total_in() != size - PAYLOAD_OFFSET
                || file.metadata()?.len() != size
            {
                return Err("Invalid stem payload length".into());
            }
            return Ok(hash.finalize().into());
        }
        if decoder.total_in() == before_in && decoder.total_out() == before_out {
            return Err("Invalid or incomplete stem stream".into());
        }
    }
}

impl StemIdentity {
    /// Reopen the current path after a worker wait. Size and mtime cannot prove identity.
    pub fn verify_path(&self, path: &Path, cancel: &dyn Fn() -> bool) -> Result<()> {
        if cancel() {
            return Err("cancelled".into());
        }
        let mut source = open_input(path)?;
        self.verify_source(&mut source, cancel)?;
        if source_id(&source)? != source_id(&open_input(path)?)? {
            return Err("Stem source changed during preparation".into());
        }
        Ok(())
    }

    fn verify_source(&self, source: &mut File, cancel: &dyn Fn() -> bool) -> Result<()> {
        // This is on the deck startup path. Use the existing native SHA-256
        // implementation while still verifying the entire original.
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        visit_remaining(source, cancel, |bytes| digest.update(bytes))?;
        if digest.finish().as_ref() != self.media_sha256 {
            return Err("Stem source changed during preparation".into());
        }
        Ok(())
    }
}

/// Exact validated package behind a deck's PCM, including its payload checksum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StemSnapshot {
    identity: StemIdentity,
    checksum: [u8; 32],
}

/// Immutable proof sent to the catalog worker. Recheck the selected slot
/// after queue admission, without decompressing the same PCM a second time.
pub struct PackageProof {
    planar: bool,
    path: std::path::PathBuf,
    snapshot: StemSnapshot,
    frames: u64,
}

impl PackageProof {
    /// Media and profile verified by the preparation worker.
    pub fn identity(&self) -> StemIdentity {
        self.snapshot.identity
    }

    /// True for a four-file lossless package with independent pages.
    pub fn is_lossless(&self) -> bool {
        self.planar
    }

    /// Recheck the package, deriving seek data in the same validation pass.
    pub fn catalog_index(&self, cancel: &dyn Fn() -> bool) -> Result<Option<DeckIndex>> {
        if self.planar {
            return DeckIndex::build(
                &self.path,
                self.identity(),
                self.snapshot.checksum,
                false,
                cancel,
            )
            .map(Some);
        }
        self.verify(cancel)?;
        Ok(None)
    }

    /// Hash the bytes at the current path, including the legacy header checks.
    pub fn verify(&self, cancel: &dyn Fn() -> bool) -> Result<()> {
        if cancel() {
            return Err("cancelled".into());
        }
        if self.planar {
            let current = bundle::Bundle::open(&self.path, self.identity(), cancel)?;
            if current.snapshot() != self.snapshot {
                return Err("Stem payload changed after validation".into());
            }
            return Ok(());
        }
        let mut file = open_input(&self.path)?;
        let key = self.identity().key;
        let (magic, digest) = key.header();
        let mut header = [0; PAYLOAD_OFFSET as usize];
        file.read_exact(&mut header)?;
        if file.metadata()?.len() > MAX_SLOT
            || &header[..8] != magic
            || header[8..40] != digest
            || header[40..48] != self.frames.to_le_bytes()
            || header[48..] != self.snapshot.checksum
            || hash_remaining(&mut file, key.checksum(self.frames), None, cancel)?
                != self.snapshot.checksum
            || source_id(&file)? != source_id(&open_input(&self.path)?)?
        {
            return Err("Stem payload changed after validation".into());
        }
        Ok(())
    }
}

enum Data {
    Packed(File, CacheLease),
    Planar(Box<bundle::Bundle>, CacheLease),
}

/// Result of an explicit offline inspection. No state authorizes playback
/// without opening a fresh validated snapshot on the deck worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheStatus {
    Ready,
    Missing,
    Partial,
    Stale,
    Invalid,
}

/// Open snapshot of an atomically published cache entry.
pub struct PreparedStems {
    path: std::path::PathBuf,
    data: Data,
    frames: u64,
    snapshot: StemSnapshot,
}
impl PreparedStems {
    /// Validated media and actual package key, including explicit legacy provenance.
    pub fn identity(&self) -> StemIdentity {
        self.snapshot.identity
    }

    /// Capture the exact validated package for delayed catalog publication.
    pub fn proof(&self) -> PackageProof {
        PackageProof {
            planar: matches!(self.data, Data::Planar(..)),
            path: self.path.clone(),
            snapshot: self.snapshot,
            frames: self.frames,
        }
    }

    /// Compare this snapshot with already decoded audio before reusing a deck.
    pub fn snapshot(&self) -> StemSnapshot {
        self.snapshot
    }

    /// Read the existing versioned snapshot. This never prepares a replacement or loads inference models.
    pub fn cached(source: &mut File, cancel: impl Fn() -> bool) -> Result<Self> {
        Self::cached_profile(source, &cache_directory()?, None, &cancel)
    }

    /// Cache-only deck preload. Reopen the path after validating the package to
    /// catch replacements even when the original file handle is still valid.
    pub fn cached_path(source: &Path, cancel: impl Fn() -> bool) -> Result<Self> {
        let hashes = SourceHashes::read(&mut open_input(source)?, &cancel)?;
        Self::lookup_path(source, &cache_directory()?, &hashes, &cancel)?
            .ok_or_else(|| "No compatible prepared stems".into())
    }

    /// Inspect a playlist entry without invoking model discovery or inference.
    pub fn inspect_path(
        path: &Path,
        previous: Option<StemIdentity>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<CacheStatus> {
        let cache = cache_directory()?;
        let hashes = SourceHashes::read(&mut open_input(path)?, cancel)?;
        if Self::lookup_path(path, &cache, &hashes, cancel)?.is_some() {
            return Ok(CacheStatus::Ready);
        }
        let slot = bundle::path(&cache, &hashes.media);
        if slot.try_exists()? {
            return Ok(match bundle::inventory(&slot) {
                Ok((_, n)) if n < 5 => CacheStatus::Partial,
                _ => CacheStatus::Invalid,
            });
        }
        let packed = hashes.versioned(&StemProfile::CURRENT);
        if catalog::entry_path(&cache, packed.key).try_exists()?
            || catalog::entry_path(&cache, PackageKey::Legacy(hashes.legacy)).try_exists()?
        {
            return Ok(CacheStatus::Invalid);
        }
        if previous.is_some_and(|id| {
            id.media_sha256 != hashes.media
                || (id.key != packed.key
                    && id.key != PackageKey::Legacy(hashes.legacy)
                    && id.key != hashes.versioned(&StemProfile::LOSSLESS).key)
        }) {
            return Ok(CacheStatus::Stale);
        }
        Ok(CacheStatus::Missing)
    }

    /// Worker-only lookup for a specific profile. Rehash even for a known catalog ID.
    pub fn cached_for(
        source: &mut File,
        cache: &Path,
        profile: &StemProfile<'_>,
        cancel: impl Fn() -> bool,
    ) -> Result<Self> {
        Self::cached_profile(source, cache, Some(profile), &cancel)
    }

    fn cached_profile(
        source: &mut File,
        cache: &Path,
        profile: Option<&StemProfile<'_>>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Self> {
        if !cache.is_absolute() {
            return Err("stem cache must be an absolute directory".into());
        }
        let hashes = SourceHashes::read(source, &cancel)?;
        let hit = match profile {
            Some(profile) => Self::lookup(cache, &hashes, profile, cancel)?,
            None => Self::preferred(cache, &hashes, cancel)?,
        }
        .ok_or("No compatible prepared stems")?;
        source.rewind()?;
        hit.identity().verify_source(source, &cancel)?;
        Ok(hit)
    }

    fn lookup_path(
        source: &Path,
        cache: &Path,
        hashes: &SourceHashes,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        let hit = Self::preferred(cache, hashes, cancel)?;
        if let Some(hit) = &hit {
            hit.identity().verify_path(source, cancel)?;
        }
        Ok(hit)
    }

    // Implicit offline lookup prefers lossless. An explicit lossless request
    // must never silently select the old PCM16 profile.
    fn preferred(
        cache: &Path,
        hashes: &SourceHashes,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        match Self::lookup(cache, hashes, &StemProfile::LOSSLESS, cancel)? {
            Some(hit) => Ok(Some(hit)),
            None => Self::lookup(cache, hashes, &catalog::PCM16_V1, cancel),
        }
    }

    fn lookup(
        cache: &Path,
        hashes: &SourceHashes,
        profile: &StemProfile<'_>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<Self>> {
        if profile.channels != catalog::PCM16_V1.channels
            || profile.sample_rate != 44_100
            || profile.offset_frames != 0
        {
            return Err("Unsupported stem channel layout or timebase".into());
        }
        if profile == &StemProfile::LOSSLESS {
            let path = bundle::path(cache, &hashes.media);
            if !path.try_exists()? {
                return Ok(None);
            }
            let stop = std::cell::Cell::new(false);
            let hit = bundle::Bundle::open(&path, hashes.versioned(profile), &|| {
                stop.set(stop.get() || cancel());
                stop.get()
            });
            if stop.get() || cancel() {
                return Err("cancelled".into());
            }
            if hit.is_ok() {
                bundle::touch(&path);
            }
            return Ok(hit.ok());
        }
        let current = hashes.versioned(profile);
        let legacy = StemIdentity {
            media_sha256: hashes.media,
            key: PackageKey::Legacy(hashes.legacy),
        };
        let candidates = [
            (catalog::entry_path(cache, current.key), current),
            (catalog::entry_path(cache, legacy.key), legacy),
            (
                cache.join(format!("spleeter-v1-{}.stems", hashes.legacy[0] % 2)),
                legacy,
            ),
        ];
        // A corrupt candidate is a miss. Cancellation during validation must
        // survive the fallback loop and must never start model discovery.
        let stopped = std::cell::Cell::new(false);
        let cancelled = || {
            stopped.set(stopped.get() || cancel());
            stopped.get()
        };
        for (path, identity) in candidates {
            if identity == legacy && profile != &catalog::PCM16_V1 {
                break;
            }
            if cancelled() {
                return Err("cancelled".into());
            }
            let result = Self::open(&path, identity, &cancelled);
            if cancelled() {
                return Err("cancelled".into());
            }
            if let Ok(hit) = result {
                if identity == current {
                    if let Ok(file) = File::options().write(true).open(path) {
                        let _ = file.set_modified(std::time::SystemTime::now());
                    }
                }
                return Ok(Some(hit));
            }
        }
        Ok(None)
    }
    /// Number of complete synchronized stereo frames on the 44.1 kHz source clock.
    pub fn frame_count(&self) -> u64 {
        self.frames
    }
    /// Read all stems on a common sample clock. Stage any output until validation succeeds.
    pub fn visit_f32(
        self,
        cancel: impl Fn() -> bool,
        mut consume: impl FnMut(&[[f32; 8]]) -> Result<()>,
    ) -> Result<()> {
        match self.data {
            Data::Planar(mut b, _lease) => b.read(&cancel, consume),
            Data::Packed(mut file, _lease) => {
                let mut decoded = Vec::with_capacity(4096);
                let checksum = read_payload(
                    &mut file,
                    self.snapshot.identity.key,
                    self.frames,
                    &cancel,
                    |block| {
                        decoded.clear();
                        decoded.extend(block.iter().map(|frame| {
                            std::array::from_fn(|i| {
                                f32::from(i16::from_le_bytes([frame[2 * i], frame[2 * i + 1]]))
                                    / 32768.
                            })
                        }));
                        consume(&decoded)
                    },
                )?;
                if checksum != self.snapshot.checksum {
                    return Err("Stem payload changed after validation".into());
                }
                Ok(())
            }
        }
    }

    /// Compatibility adapter for the existing PCM16 WAV exporter and legacy deck buffer.
    pub fn visit_all(
        self,
        cancel: impl Fn() -> bool,
        mut consume: impl FnMut(&[[u8; 16]]) -> Result<()>,
    ) -> Result<()> {
        let mut pcm = Vec::with_capacity(4096);
        self.visit_f32(cancel, |block| {
            pcm.clear();
            for frame in block {
                let mut bytes = [0; 16];
                for (pair, x) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(frame) {
                    pair.copy_from_slice(&((x * 32768.).round() as i16).to_le_bytes());
                }
                pcm.push(bytes);
            }
            consume(&pcm)
        })
    }

    /// Use the offline cache even in builds without model inference.
    pub fn prepare(
        source: &Path,
        cancel: impl Fn() -> bool,
        progress: impl FnMut(u64),
    ) -> Result<Self> {
        if cancel() {
            return Err("cancelled".into());
        }
        // The payload check can outlast a move or a replacement of the source.
        // This extra check only vetoes hits. The full hash is always required.
        let stamp =
            || std::fs::metadata(source).map(|metadata| (metadata.len(), metadata.modified().ok()));
        let before = stamp()?;
        let hit = Self::prepare_source(source, &cancel, progress)?;
        if cancel() {
            return Err("cancelled".into());
        }
        if stamp()? != before {
            return Err("Stem source changed during preparation".into());
        }
        Ok(hit)
    }

    fn prepare_source(
        source: &Path,
        cancel: impl Fn() -> bool,
        mut progress: impl FnMut(u64),
    ) -> Result<Self> {
        #[cfg(not(feature = "ml-import"))]
        {
            let _ = &mut progress;
            match Self::cached_path(source, &cancel) {
                Ok(hit) => Ok(hit),
                Err(_) if cancel() => Err("cancelled".into()),
                Err(e) => Err(format!("Prepared stems unavailable ({e}). New extraction needs the ml-import build, local ONNX Runtime and four Spleeter models.").into()),
            }
        }
        #[cfg(feature = "ml-import")]
        {
            StemCache::prepare_file_progress(
                source,
                &cache_directory()?,
                installation,
                cancel,
                &mut progress,
            )
        }
    }
    /// Visit exactly the requested stereo interval on the source's 44.1 kHz stem clock.
    pub fn visit_window(
        self,
        category: VoiceCategory,
        start_ms: u64,
        length_ms: u64,
        cancel: impl Fn() -> bool,
        mut consume: impl FnMut(&[f32]) -> Result<()>,
    ) -> Result<()> {
        let offset = match category {
            VoiceCategory::Vocals => 0,
            VoiceCategory::Drums => 2,
            VoiceCategory::Bass => 4,
            VoiceCategory::Melody => 6,
            _ => return Err("Unsupported prepared stem category".into()),
        };
        let mut pcm = Vec::with_capacity(4096 * 2);
        self.visit_frames(start_ms, length_ms, cancel, |data| {
            pcm.clear();
            for frame in data {
                pcm.extend_from_slice(&frame[offset..offset + 2]);
            }
            consume(&pcm)
        })
    }
    /// Aggregate prepared vocal and accompanying stem power in 50-ms windows.
    /// Values use full-scale sample powers, per channel. The final bin may be shorter.
    pub fn vocal_evidence(
        self,
        start_ms: u64,
        length_ms: u64,
        cancel: impl Fn() -> bool,
    ) -> Result<Vec<(f64, f64)>> {
        let mut bins = Vec::new();
        let (mut vocal, mut other, mut n) = (0., 0., 0u32);
        self.visit_frames(start_ms, length_ms, cancel, |bytes| {
            for frame in bytes {
                for (i, sample) in frame.iter().enumerate() {
                    let power = f64::from(*sample).powi(2);
                    if i < 2 {
                        vocal += power;
                    } else {
                        other += power;
                    }
                }
                n += 1;
                if n == 2205 {
                    bins.push((vocal / (2. * f64::from(n)), other / (2. * f64::from(n))));
                    vocal = 0.;
                    other = 0.;
                    n = 0;
                }
            }
            Ok(())
        })?;
        if n > 0 {
            bins.push((vocal / (2. * f64::from(n)), other / (2. * f64::from(n))));
        }
        Ok(bins)
    }
    fn visit_frames(
        self,
        start_ms: u64,
        length_ms: u64,
        cancel: impl Fn() -> bool,
        mut consume: impl FnMut(&[[f32; 8]]) -> Result<()>,
    ) -> Result<()> {
        let start = start_ms.checked_mul(44100).ok_or("Invalid stem start")? / 1000;
        let end = start
            .checked_add(length_ms.checked_mul(44100).ok_or("Invalid stem length")? / 1000)
            .ok_or("Invalid stem interval")?;
        if end <= start || end > self.frames {
            return Err("Stem does not span the requested passage".into());
        }
        let mut pos = 0u64;
        self.visit_f32(cancel, |block| {
            let next = pos + block.len() as u64;
            let from = start.max(pos);
            let to = end.min(next);
            if from < to {
                consume(&block[(from - pos) as usize..(to - pos) as usize])?;
            }
            pos = next;
            Ok(())
        })
    }
    /// The CLI also accepts an offline cache hit without inference settings.
    #[cfg(feature = "ml-import")]
    pub fn configured(source: &Path, cancel: impl Fn() -> bool) -> Result<Self> {
        Self::prepare(source, cancel, |_| {})
    }

    fn open(path: &Path, identity: StemIdentity, cancel: &dyn Fn() -> bool) -> Result<Self> {
        let mut file = open_input(path)?;
        let lease = CacheLease::packed(path, identity.key)?;
        if source_id(&file)? != source_id(&open_input(path)?)? {
            return Err("Stem slot changed before lock".into());
        }
        let metadata = file.metadata()?;
        if metadata.len() <= PAYLOAD_OFFSET || metadata.len() > MAX_SLOT {
            return Err("Invalid stem cache size".into());
        }
        let mut header = [0; 48];
        file.read_exact(&mut header)?;
        let frames = u64::from_le_bytes(header[40..].try_into()?);
        let (magic, key) = identity.key.header();
        if &header[..8] != magic || header[8..40] != key || !(1..=MAX_FRAMES).contains(&frames) {
            return Err("stale or invalid stem cache".into());
        }
        let mut checksum = [0; 32];
        file.read_exact(&mut checksum)?;
        if read_payload(&mut file, identity.key, frames, cancel, |_| Ok(()))? != checksum {
            return Err("damaged stem payload".into());
        }
        file.seek(SeekFrom::Start(PAYLOAD_OFFSET))?;
        Ok(Self {
            path: path.to_owned(),
            data: Data::Packed(file, lease),
            frames,
            snapshot: StemSnapshot { identity, checksum },
        })
    }
}

#[cfg(feature = "ml-import")]
fn installation() -> Result<(std::path::PathBuf, std::path::PathBuf)> {
    let setting = |k| {
        std::env::var_os(k)
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| format!("Missing absolute {k}"))
    };

    Ok((setting("DRDJ_STEM_MODELS")?, setting("DRDJ_ORT_LIBRARY")?))
}

/// Retain only the fixed, verified local separator on a dedicated worker.
/// Decoder state and samples never cross job boundaries. Drop on invalidation.
#[cfg(feature = "ml-import")]
#[derive(Default)]
pub struct PreviewSession {
    separator: Option<Separator>,
}

#[cfg(feature = "ml-import")]
struct PreviewRequest<'a> {
    input: File,
    frames: u64,
    connect: &'a mut dyn FnMut(ProgressivePages) -> Result<()>,
    session: &'a mut PreviewSession,
    starting: &'a mut dyn FnMut(bool),
}

#[cfg(feature = "ml-import")]
impl PreviewSession {
    /// A valid cache hit invokes neither callback. On an actual miss, report
    /// whether the verified model was already loaded before opening the feed.
    /// The caller checks the selected mode and device grant before scheduling.
    pub fn prepare(
        &mut self,
        source: &Path,
        media: [u8; 32],
        frames: u64,
        cancel: impl Fn() -> bool,
        mut starting: impl FnMut(bool),
        mut connect: impl FnMut(ProgressivePages) -> Result<()>,
    ) -> Result<PreparedStems> {
        let result = cache_directory().and_then(|cache| {
            PreparedStems::preview_in(
                source,
                &cache,
                media,
                frames,
                &cancel,
                &mut connect,
                (self, &mut starting),
            )
        });
        if result.is_err() {
            self.separator = None;
        }
        result
    }
}

#[cfg(feature = "ml-import")]
impl PreparedStems {
    /// One-shot preparation without retaining a model between jobs.
    pub fn prepare_with_preview(
        source: &Path,
        media: [u8; 32],
        frames: u64,
        cancel: impl Fn() -> bool,
        connect: impl FnMut(ProgressivePages) -> Result<()>,
    ) -> Result<Self> {
        PreviewSession::default().prepare(source, media, frames, cancel, |_| {}, connect)
    }

    fn preview_hit(self, frames: u64) -> Result<Self> {
        if self.frame_count() != frames {
            return Err("Stem preview does not match the deck clock".into());
        }
        Ok(self)
    }

    fn preview_in(
        source: &Path,
        cache: &Path,
        media: [u8; 32],
        frames: u64,
        cancel: &dyn Fn() -> bool,
        connect: &mut dyn FnMut(ProgressivePages) -> Result<()>,
        (session, starting): (&mut PreviewSession, &mut dyn FnMut(bool)),
    ) -> Result<Self> {
        if cancel() || !cache.is_absolute() || !(1..=MAX_FRAMES).contains(&frames) {
            return Err("Invalid or cancelled stem preview".into());
        }
        // Hash and decode the same handle. On the currently supported
        // Windows CPU target also exclude writers and replacement throughout.
        #[cfg(windows)]
        let mut input = {
            use std::os::windows::fs::OpenOptionsExt;
            File::options().read(true).share_mode(1).open(source)?
        };
        #[cfg(not(windows))]
        let mut input = open_input(source)?;
        let hashes = SourceHashes::read(&mut input, cancel)?;
        if hashes.media != media {
            return Err("Source differs from loaded deck".into());
        }
        if let Some(hit) = Self::lookup_path(source, cache, &hashes, cancel)? {
            return hit.preview_hit(frames);
        }
        if cancel() {
            return Err("cancelled".into());
        }
        input.rewind()?;
        let (models, runtime) = installation()?;
        let preview = PreviewRequest {
            input,
            frames,
            connect,
            session,
            starting,
        };
        StemCache::prepare_cache_miss(
            source,
            cache,
            &hashes,
            (&models, &runtime),
            cancel,
            &mut |_| {},
            Some(preview),
        )
    }
}

#[cfg(feature = "ml-import")]
fn decoder(source: &Path, pinned: Option<File>) -> Result<std::process::Child> {
    let mut command = Command::new("ffmpeg");
    command.args([
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-threads",
        "1",
        "-protocol_whitelist",
    ]);
    if let Some(input) = pinned {
        // fd: keeps seekability for local containers and never reopens a path.
        command
            .args(["fd,pipe", "-fd", "0", "-i", "fd:"])
            .stdin(Stdio::from(input));
    } else {
        command.args(["file,pipe", "-i"]).arg(source);
    }
    Ok(command
        .args([
            "-map", "0:a:0", "-ac", "2", "-ar", "44100", "-f", "f32le", "-",
        ])
        .stdout(Stdio::piped())
        .spawn()?)
}

#[cfg(feature = "ml-import")]
impl StemCache {
    /// Prepare from the original file. A hit opens its existing snapshot before
    /// loading any model. Publish only after EOF, decoder success and a final
    /// source identity check. Competing writers never expose partial streams.
    pub fn prepare_file(
        source: &Path,
        cache: &Path,
        models: &Path,
        runtime: &Path,
        cancel: impl Fn() -> bool,
    ) -> Result<PreparedStems> {
        Self::prepare_file_progress(source, cache, || Ok((models, runtime)), cancel, |_| {})
    }
    fn prepare_file_progress<P: AsRef<Path>>(
        source: &Path,
        cache: &Path,
        installation: impl FnOnce() -> Result<(P, P)>,
        cancel: impl Fn() -> bool,
        mut progress: impl FnMut(u64),
    ) -> Result<PreparedStems> {
        if !cache.is_absolute() {
            return Err("stem cache must be an absolute directory".into());
        }
        let hashes = SourceHashes::read(&mut open_input(source)?, &cancel)?;
        if let Some(hit) = PreparedStems::lookup_path(source, cache, &hashes, &cancel)? {
            return Ok(hit);
        }
        if cancel() {
            return Err("cancelled".into());
        }
        // A hit needs neither inference settings nor a writable cache.
        let (models, runtime) = installation()?;
        Self::prepare_cache_miss(
            source,
            cache,
            &hashes,
            (models.as_ref(), runtime.as_ref()),
            &cancel,
            &mut progress,
            None,
        )
    }

    // Compile the separator pipeline once across worker, CLI and test callbacks.
    fn prepare_cache_miss(
        source: &Path,
        cache: &Path,
        hashes: &SourceHashes,
        (models, runtime): (&Path, &Path),
        cancel: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(u64),
        mut preview: Option<PreviewRequest<'_>>,
    ) -> Result<PreparedStems> {
        std::fs::create_dir_all(cache)?;
        let original = source.canonicalize()?;
        let resolved = cache.canonicalize()?;
        if original == resolved.join(STAGING)
            || original.starts_with(resolved.join(bundle::PARTIAL))
        {
            return Err("Source inside reserved stem staging area".into());
        }
        let _reservation = reserve_writer(cache)?;
        if let Some(hit) = PreparedStems::lookup_path(source, cache, hashes, cancel)? {
            return match preview {
                Some(request) => hit.preview_hit(request.frames),
                None => Ok(hit),
            };
        }
        if cancel() {
            return Err("cancelled".into());
        }
        // Only the writer probes. All components must pass before ORT or FFmpeg.
        let verified = Separator::probe(models, runtime, cancel)?;
        let budget = catalog::budget()?;
        let mut writer = bundle::Writer::new(cache, budget)?;
        // The probe above checks all four pinned graphs, rights, and the
        // loaded runtime identity even on warm runs. Never cache the grant.
        let warm = preview.as_mut().and_then(|request| {
            let model = request.session.separator.take();
            (request.starting)(model.is_some());
            model
        });
        let mut separator = match warm {
            Some(model) => {
                drop(verified);
                model
            }
            None => Separator::from_verified(verified, cancel)?,
        };
        if cancel() {
            return Err("cancelled".into());
        }
        let (pinned, session) = if let Some(request) = preview {
            let pages = writer.preview(request.frames)?;
            (request.connect)(pages)?;
            if cancel() {
                return Err("cancelled".into());
            }
            (Some(request.input), Some(request.session))
        } else {
            (None, None)
        };
        let mut child = decoder(source, pinned)?;
        let mut frames = 0u64;
        let result = separator.stream(
            child.stdout.take().expect("piped stdout"),
            |block| {
                frames = writer.push(block, cancel)?;
                progress(frames);
                Ok(())
            },
            cancel,
        );
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        if !status.success() || frames == 0 {
            return Err("incomplete stem decode".into());
        }
        let package = writer.publish(source, hashes.media, cancel)?;
        if let Some(session) = session {
            session.separator = Some(separator);
        }
        Ok(package)
    }

    #[cfg(test)]
    fn publish_file(
        mut temp: tempfile::NamedTempFile,
        cache: &Path,
        source: &Path,
        identity: StemIdentity,
        frames: u64,
        budget: u64,
        cancel: &dyn Fn() -> bool,
    ) -> Result<PreparedStems> {
        let PackageKey::Versioned(key) = identity.key else {
            return Err("Cannot write legacy stems".into());
        };
        temp.seek(SeekFrom::Start(PAYLOAD_OFFSET))?;
        let checksum = read_payload(temp.as_file_mut(), identity.key, frames, cancel, |_| Ok(()))?;
        temp.rewind()?;
        temp.write_all(MAGIC)?;
        temp.write_all(&key)?;
        temp.write_all(&frames.to_le_bytes())?;
        temp.write_all(&checksum)?;
        temp.flush()?;
        temp.as_file().sync_all()?;
        identity.verify_path(source, cancel)?;
        if cancel() {
            return Err("cancelled".into());
        }
        let slot = catalog::entry_path(cache, identity.key);
        let mut file = catalog::publish(temp, cache, &slot, budget)?;
        file.seek(SeekFrom::Start(PAYLOAD_OFFSET))?;
        Ok(PreparedStems {
            data: Data::Packed(file, CacheLease::packed(&slot, identity.key)?),
            path: slot,
            frames,
            snapshot: StemSnapshot { identity, checksum },
        })
    }
}

impl StemMixState {
    /// Stream a prepared master mix as stereo 44.1 kHz little-endian f32.
    pub fn render_prepared(&self, stems: PreparedStems, mut output: impl Write) -> Result<()> {
        let gains = [
            VoiceCategory::Vocals,
            VoiceCategory::Drums,
            VoiceCategory::Bass,
            VoiceCategory::Melody,
        ]
        .map(|c| {
            let polarity = if self.phase_invert.get(&c) == Some(&true) {
                -1.
            } else {
                1.
            };
            self.get_gain(c) * self.master_gain * polarity
        });
        let mut out = Vec::with_capacity(4096 * 8);
        stems.visit_f32(
            || false,
            |block| {
                out.clear();
                for frame in block {
                    for ch in 0..2 {
                        let sum: f32 = gains
                            .iter()
                            .enumerate()
                            .map(|(i, g)| frame[i * 2 + ch] * g)
                            .sum();
                        out.extend_from_slice(&sum.to_le_bytes());
                    }
                }
                output.write_all(&out)?;
                Ok(())
            },
        )
    }
}

/// CLI export with explicit per-stem gains in vocals/drums/bass/other order.
#[cfg(feature = "ml-import")]
pub fn mix_command(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let source = args.next().ok_or("expected source path and four gains")?;
    let mut state = StemMixState::new();
    for category in [
        VoiceCategory::Vocals,
        VoiceCategory::Drums,
        VoiceCategory::Bass,
        VoiceCategory::Melody,
    ] {
        let gain: f32 = args
            .next()
            .and_then(|s| s.into_string().ok())
            .ok_or("expected four gains")?
            .parse()?;
        if !(0.0..=1.0).contains(&gain) {
            return Err("each gain must be 0 through 1".into());
        }
        state.set_gain(category, gain);
    }
    if args.next().is_some() {
        return Err("unexpected stem mix argument".into());
    }
    let stems = PreparedStems::configured(Path::new(&source), || false)?;
    state.render_prepared(stems, std::io::stdout().lock())
}

#[cfg(all(test, feature = "ml-import"))]
mod tests {
    use super::*;

    fn compressed(pcm: &[u8]) -> Vec<u8> {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::none());
        z.write_all(pcm).unwrap();
        z.finish().unwrap()
    }

    // Deliberately independent of the publishing checks: even malformed streams
    // in these fixtures have a matching checksum over their compressed bytes.
    fn write_package(path: &Path, key: PackageKey, frames: u64, payload: &[u8]) {
        let (magic, digest) = key.header();
        let mut bytes = magic.to_vec();
        bytes.extend(digest);
        bytes.extend(frames.to_le_bytes());
        bytes.extend(key.checksum(frames).chain_update(payload).finalize());
        bytes.extend(payload);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn prepared_stems_rejects_checksummed_incomplete_or_extra_pcm_before_publication_or_hit() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let source = cache.join("source");
        std::fs::write(&source, b"source").unwrap();
        let hashes = SourceHashes::read(&mut open_input(&source).unwrap(), &|| false).unwrap();
        let identity = hashes.versioned(&StemProfile::CURRENT);
        let slot = catalog::entry_path(cache, identity.key);
        let exact = compressed(&[0; 32]);
        let mut trailing = exact.clone();
        trailing.push(1);
        for invalid in [
            compressed(&[0; 16]),
            compressed(&[0; 33]),
            exact[..exact.len() - 1].to_vec(),
            trailing,
            vec![1, 2, 3],
        ] {
            write_package(&slot, identity.key, 2, &invalid);
            assert!(PreparedStems::open(&slot, identity, &|| false).is_err());
            assert!(
                PreparedStems::lookup_path(&source, cache, &hashes, &|| false)
                    .unwrap()
                    .is_none()
            );
        }
        write_package(&slot, identity.key, 2, &exact);
        let _lock = reserve_writer(cache).unwrap();
        let mut temp = tempfile::NamedTempFile::new_in(cache).unwrap();
        temp.write_all(&[0; PAYLOAD_OFFSET as usize]).unwrap();
        temp.write_all(&compressed(&[0; 16])).unwrap();
        assert!(
            StemCache::publish_file(temp, cache, &source, identity, 2, MAX_SLOT, &|| false)
                .is_err()
        );
        assert_eq!(
            PreparedStems::open(&slot, identity, &|| false)
                .unwrap()
                .frame_count(),
            2
        );
    }

    #[test]
    fn prepared_stems_rechecks_identity_after_wait_and_cancels_between_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        let mut bytes = vec![3; 2 * 65536 + 1];
        std::fs::write(&path, &bytes).unwrap();
        let stamp = path.metadata().unwrap().modified().unwrap();
        let identity = SourceHashes::read(&mut open_input(&path).unwrap(), &|| false)
            .unwrap()
            .versioned(&StemProfile::CURRENT);
        identity.verify_path(&path, &|| false).unwrap();
        let polls = std::cell::Cell::new(0);
        let stopped = identity.verify_path(&path, &|| {
            polls.set(polls.get() + 1);
            polls.get() == 3
        });
        assert_eq!(stopped.unwrap_err().to_string(), "cancelled");
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        assert_eq!(path.metadata().unwrap().modified().unwrap(), stamp);
        assert_eq!(
            identity
                .verify_path(&path, &|| false)
                .unwrap_err()
                .to_string(),
            "Stem source changed during preparation"
        );
    }

    #[test]
    fn prepared_stems_reject_atomic_replacement_during_final_hash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        let replacement = dir.path().join("replacement");
        std::fs::write(&path, vec![1; 131072]).unwrap();
        let stamp = path.metadata().unwrap().modified().unwrap();
        std::fs::write(&replacement, vec![2; 131072]).unwrap();
        File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        let identity = SourceHashes::read(&mut open_input(&path).unwrap(), &|| false)
            .unwrap()
            .versioned(&StemProfile::CURRENT);
        let polls = std::cell::Cell::new(0);
        let result = identity.verify_path(&path, &|| {
            polls.set(polls.get() + 1);
            if polls.get() == 3 {
                // The first half has already been read from the original handle.
                std::fs::rename(&replacement, &path).unwrap();
            }
            false
        });
        assert!(!replacement.exists());
        assert_eq!(path.metadata().unwrap().modified().unwrap(), stamp);
        assert_eq!(
            result.unwrap_err().to_string(),
            "Stem source changed during preparation"
        );
    }

    #[test]
    fn prepared_stems_rehashes_replaced_path_during_package_validation() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"original").unwrap();
        let stamp = source.metadata().unwrap().modified().unwrap();
        let hashes = SourceHashes::read(&mut open_input(&source).unwrap(), &|| false).unwrap();
        let key = hashes.versioned(&StemProfile::CURRENT).key;
        let slot = catalog::entry_path(dir.path(), key);
        // More than eight input and output buffers. Replace after the single
        // source chunk and while the worker is still verifying the package.
        write_package(&slot, key, 65536, &compressed(&vec![7; 65536 * 16]));
        assert_eq!(
            StemCache::prepare_file(&source, dir.path(), dir.path(), dir.path(), || false)
                .unwrap()
                .frame_count(),
            65536
        );
        let polls = std::cell::Cell::new(0);
        let hit = StemCache::prepare_file_progress(
            &source,
            dir.path(),
            || -> Result<(std::path::PathBuf, std::path::PathBuf)> {
                panic!("source changes must not trigger inference")
            },
            || {
                polls.set(polls.get() + 1);
                if polls.get() == 8 {
                    std::fs::rename(&source, dir.path().join("previous")).unwrap();
                    std::fs::write(&source, b"replaced").unwrap();
                    File::options()
                        .write(true)
                        .open(&source)
                        .unwrap()
                        .set_modified(stamp)
                        .unwrap();
                }
                false
            },
            |_| unreachable!(),
        );
        assert!(polls.get() >= 8);
        assert_eq!(source.metadata().unwrap().modified().unwrap(), stamp);
        assert_eq!(std::fs::read(&source).unwrap(), b"replaced");
        assert_eq!(
            hit.err().unwrap().to_string(),
            "Stem source changed during preparation"
        );
    }

    #[test]
    fn prepared_stems_skips_corrupt_candidates_only_within_the_compatible_profile() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let source = cache.join("source");
        std::fs::write(&source, b"original").unwrap();
        let hashes = SourceHashes::read(&mut open_input(&source).unwrap(), &|| false).unwrap();
        let current = hashes.versioned(&StemProfile::CURRENT).key;
        let legacy = PackageKey::Legacy(hashes.legacy);
        let hashed = catalog::entry_path(cache, legacy);
        let two_slot = cache.join(format!("spleeter-v1-{}.stems", hashes.legacy[0] % 2));
        let lookup = |profile: &StemProfile<'_>| {
            PreparedStems::cached_for(&mut open_input(&source).unwrap(), cache, profile, || false)
        };
        let valid = compressed(&[7; 16]);
        write_package(&catalog::entry_path(cache, current), current, 2, &valid);
        write_package(&hashed, legacy, 1, &valid);
        assert_eq!(
            lookup(&StemProfile::CURRENT).unwrap().identity().key,
            legacy
        );
        std::fs::write(&hashed, b"broken").unwrap();
        write_package(&two_slot, legacy, 1, &valid);
        assert_eq!(
            lookup(&StemProfile::CURRENT).unwrap().identity().key,
            legacy
        );
        let other = StemProfile {
            quality: "different",
            ..StemProfile::CURRENT
        };
        let different = hashes.versioned(&other).key;
        write_package(&catalog::entry_path(cache, different), different, 2, &valid);
        assert!(lookup(&other).is_err());
        assert!(lookup(&StemProfile::LOSSLESS).is_err());

        // A one-shot cancellation during decoding must not continue to either
        // legacy candidate, even if a subsequent poll would return false.
        let polls = std::cell::Cell::new(0);
        let result = PreparedStems::lookup(cache, &hashes, &StemProfile::CURRENT, &|| {
            polls.set(polls.get() + 1);
            polls.get() == 2
        });
        assert_eq!(result.err().unwrap().to_string(), "cancelled");
    }

    #[test]
    fn prepared_stems_reopen_by_bytes_and_profile_without_inference() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path();
        let source = cache.join("source");
        let moved = cache.join("moved");
        let copy = cache.join("copy");
        let bytes = vec![3; 65_537];
        std::fs::write(&source, &bytes).unwrap();
        let hashes = SourceHashes::read(&mut File::open(&source).unwrap(), &|| false).unwrap();
        assert_eq!(hashes.media, <[u8; 32]>::from(Sha256::digest(&bytes)));
        let profile = StemProfile::CURRENT;
        let identity = hashes.versioned(&profile);
        let publish = |source: &Path, identity, sample| {
            let _lock = reserve_writer(cache).unwrap();
            let mut temp = tempfile::NamedTempFile::new_in(cache).unwrap();
            temp.write_all(&[0; PAYLOAD_OFFSET as usize]).unwrap();
            let mut z = ZlibEncoder::new(&mut temp, Compression::fast());
            z.write_all(&[sample; 16]).unwrap();
            z.finish().unwrap();
            StemCache::publish_file(temp, cache, source, identity, 1, MAX_SLOT, &|| false)
        };
        let check = |hit: PreparedStems, expected: StemIdentity, sample: u8| {
            assert_eq!(hit.identity(), expected);
            let mut frames = Vec::new();
            hit.visit_all(
                || false,
                |block| {
                    frames.extend_from_slice(block);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(frames, [[sample; 16]]);
        };
        check(publish(&source, identity, 1).unwrap(), identity, 1);
        std::fs::rename(&source, &moved).unwrap();
        std::fs::copy(&moved, &copy).unwrap();
        let mut installation_requests = 0;
        let mut prepare = |path: &Path| {
            StemCache::prepare_file_progress(
                path,
                cache,
                || -> Result<(std::path::PathBuf, std::path::PathBuf)> {
                    installation_requests += 1;
                    Err("no test installation".into())
                },
                || false,
                |_| panic!("unexpected inference"),
            )
        };
        for path in [&moved, &copy] {
            check(prepare(path).unwrap(), identity, 1);
        }

        let cached = |profile: &StemProfile<'_>| {
            PreparedStems::cached_for(&mut File::open(&moved).unwrap(), cache, profile, || false)
        };
        let mut variants = [profile; 8];
        variants[0].quality = "next";
        variants[1].decoder = "v2";
        variants[2].model = "v2";
        variants[3].weights_sha256.swap(1, 2);
        variants[4].parameters = "different";
        variants[5].channels = "RL";
        variants[6].sample_rate = 48_000;
        variants[7].offset_frames = 1;
        for changed in &variants {
            assert_ne!(hashes.versioned(changed), identity);
            assert!(cached(changed).is_err());
        }
        let next = variants[0];
        let updated = hashes.versioned(&next);
        let slot = catalog::entry_path(cache, updated.key);
        // Even editing a copied header to match the new name cannot transplant the payload.
        let mut transplanted = std::fs::read(catalog::entry_path(cache, identity.key)).unwrap();
        transplanted[8..40].copy_from_slice(&next.package_key(&hashes.media));
        std::fs::write(&slot, transplanted).unwrap();
        assert!(cached(&next).is_err());
        check(publish(&moved, updated, 2).unwrap(), updated, 2);
        check(cached(&next).unwrap(), updated, 2);
        check(cached(&profile).unwrap(), identity, 1);

        let mut changed = bytes;
        changed[65_536] ^= 1;
        std::fs::write(&moved, changed).unwrap();
        assert!(cached(&profile).is_err());
        assert!(cached(&next).is_err());
        // Only the changed source should reach the lazy installation lookup.
        assert_eq!(
            prepare(&moved).err().unwrap().to_string(),
            "no test installation"
        );
        check(prepare(&copy).unwrap(), identity, 1);
        assert_eq!(installation_requests, 1);
        assert!(publish(&moved, updated, 3).is_err());
        check(
            PreparedStems::cached_for(&mut File::open(&copy).unwrap(), cache, &next, || false)
                .unwrap(),
            updated,
            2,
        );
        assert!(!cache.join(STAGING).exists());
    }

    #[test]
    fn prepared_stems_protect_packed_slots_during_reads_and_after_deck_load() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        for key in [PackageKey::Legacy([1; 32]), PackageKey::Versioned([2; 32])] {
            let path = catalog::entry_path(cache, key);
            write_package(&path, key, 1, &compressed(&[7; 16]));
            let stems = PreparedStems::open(
                &path,
                StemIdentity {
                    media_sha256: [0; 32],
                    key,
                },
                &|| false,
            )?;
            maintenance::clear(cache)?;
            assert!(path.exists());
            let lease = stems.deck_lease();
            drop(stems);
            maintenance::clear(cache)?;
            assert!(path.exists());
            drop(lease);
            maintenance::clear(cache)?;
            assert!(!path.exists());
        }
        Ok(())
    }

    #[test]
    fn concurrent_preparations_share_one_recoverable_staging_file() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join(STAGING);
        std::fs::write(&old, b"unknown ownership").unwrap();
        let lock = reserve_writer(dir.path()).unwrap();
        let mut writer = bundle::Writer::new(dir.path(), 1 << 20).unwrap();
        writer.push(&[[0.25; 8]], &|| false).unwrap();
        let active = dir.path().join(bundle::PARTIAL).join("vocals.f32le");
        let before = std::fs::read(&active).unwrap();
        assert_eq!(before.len(), 8);
        assert!(reserve_writer(dir.path()).is_err());
        assert_eq!(std::fs::read(active).unwrap(), before);
        drop(writer);
        drop(lock);
        assert_eq!(std::fs::read(old).unwrap(), b"unknown ownership");
        assert!(reserve_writer(dir.path()).is_ok());
    }

    #[test]
    fn cached_stems_mix_by_category_without_loading_models() {
        use drdj_ml::stem_tracking::ProbeError;
        const CHILD: &str = "DRDJ_H1_02_CACHE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let song = cache_directory().unwrap().join("source");
            let hit = PreparedStems::configured(&song, || false).unwrap();
            assert_eq!(hit.frame_count(), 1);
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let song = dir.path().join("source");
        std::fs::write(&song, b"source identity").unwrap();
        let key: [u8; 32] = Sha256::digest(b"DRDJST02source identity").into();
        let slot = dir.path().join(format!("spleeter-v1-{}.stems", key[0] % 2));
        let mut f = File::create(&slot).unwrap();
        f.write_all(b"DRDJST02").unwrap();
        f.write_all(&key).unwrap();
        f.write_all(&1u64.to_le_bytes()).unwrap();
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        for sample in [4096i16, -4096, 2048, -2048, 1024, -1024, 512, -512] {
            z.write_all(&sample.to_le_bytes()).unwrap();
        }
        let compressed = z.finish().unwrap();
        let mut hash = Sha256::new_with_prefix(1u64.to_le_bytes());
        hash.update(&compressed);
        f.write_all(&hash.finalize()).unwrap();
        f.write_all(&compressed).unwrap();
        drop(f);
        let hit =
            StemCache::prepare_file(&song, dir.path(), dir.path(), dir.path(), || false).unwrap();
        let legacy = hit.identity();
        assert_eq!(legacy.key, PackageKey::Legacy(key));
        assert_eq!(
            legacy.media_sha256,
            <[u8; 32]>::from(Sha256::digest(b"source identity"))
        );
        let mut mix = StemMixState::new();
        mix.set_gain(VoiceCategory::Drums, 0.);
        mix.toggle_phase(VoiceCategory::Vocals);
        let mut output = Vec::new();
        mix.render_prepared(hit, &mut output).unwrap();
        let value = f32::from_le_bytes(output[..4].try_into().unwrap());
        assert_eq!(value, (-4096. + 1024. + 512.) / 32768.);
        assert_eq!(output.len(), 8);

        // Cover the CLI's actual settings lookup in a fresh process, without
        // changing the environment shared by the rest of the test suite.
        let current = catalog::entry_path(dir.path(), legacy.key);
        std::fs::rename(&slot, &current).unwrap();
        let different = StemProfile {
            quality: "prepare-v2",
            ..StemProfile::CURRENT
        };
        assert!(PreparedStems::cached_for(
            &mut File::open(&song).unwrap(),
            dir.path(),
            &different,
            || false
        )
        .is_err());
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "prepared_stems::tests::cached_stems_mix_by_category_without_loading_models",
            ])
            .env(CHILD, "1")
            .env("DRDJ_STEM_CACHE", dir.path())
            .env_remove("DRDJ_ML_FIXTURE")
            .env_remove("DRDJ_STEM_MODELS")
            .env_remove("DRDJ_ORT_LIBRARY")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&result.stderr)
        );

        assert!(!dir.path().join("spleeter-preparation.lock").exists());
        // A new profile must not silently evict an existing DRDJST02 snapshot.
        {
            let old = std::fs::read(&current).unwrap();
            let size = old.len() as u64;
            let target = catalog::entry_path(dir.path(), PackageKey::Versioned([9; 32]));
            let _lock = reserve_writer(dir.path()).unwrap();
            let mut temp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            temp.write_all(&old).unwrap();
            assert!(catalog::publish(temp, dir.path(), &target, size).is_err());
            assert_eq!(std::fs::read(&current).unwrap(), old);
            assert!(!target.exists());
        }
        let blocked = || {
            StemCache::prepare_file(&song, dir.path(), dir.path(), dir.path(), || false)
                .err()
                .unwrap()
                .downcast::<ProbeError>()
                .unwrap()
        };
        // Only Windows x64 may inspect the installation on a cache miss.
        let expected = |manifest_error| {
            if cfg!(all(windows, target_arch = "x86_64")) {
                manifest_error
            } else {
                ProbeError::Runtime
            }
        };
        std::fs::write(&song, b"changed").unwrap();
        assert_eq!(*blocked(), expected(ProbeError::Manifest));
        let changed = SourceHashes::read(&mut File::open(&song).unwrap(), &|| false).unwrap();
        assert!(
            !catalog::entry_path(dir.path(), changed.versioned(&StemProfile::CURRENT).key).exists()
        );
        assert!(!dir.path().join(STAGING).exists());

        std::fs::write(&song, b"source identity").unwrap();
        std::fs::rename(&current, &slot).unwrap();
        let mut damaged = std::fs::OpenOptions::new().write(true).open(&slot).unwrap();
        damaged.seek(SeekFrom::Start(PAYLOAD_OFFSET)).unwrap();
        damaged.write_all(&[0xff]).unwrap();
        drop(damaged);
        assert!(PreparedStems::open(&slot, legacy, &|| false).is_err());
        assert!(
            StemCache::prepare_file(&song, dir.path(), dir.path(), dir.path(), || true).is_err()
        );
        std::fs::write(
            dir.path().join("spleeter-4stems.manifest"),
            b"unknown-version",
        )
        .unwrap();
        assert_eq!(*blocked(), expected(ProbeError::Version));
        assert!(!current.exists());
        assert!(!dir.path().join(STAGING).exists());
    }
}
