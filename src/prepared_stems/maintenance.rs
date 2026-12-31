//! Cache maintenance, always off the audio thread. The writer lock serializes
//! pin changes, recovery, removal and publication across processes.
use super::{
    bundle, catalog, open_input, reserve_writer, source_id, PackageKey, PreparedStems, Result,
    SourceHashes, StemProfile, LEGACY_MAGIC, MAGIC,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const PINS: &str = "stem-playlist-pins-v1.json";
const MAX_PINS_BYTES: u64 = 8 << 20;
type Pins = BTreeMap<String, BTreeSet<[u8; 32]>>;

/// Shared OS lock. Held by prepared audio until the deck releases its buffer.
/// Never acquire, clone or inspect a lease in the render callback.
#[derive(Clone)]
pub struct CacheLease {
    _hold: Arc<File>,
}

impl CacheLease {
    pub(super) fn acquire(path: &Path) -> Result<Self> {
        let file = open_input(path)?;
        file.try_lock_shared()?;
        if source_id(&file)? != source_id(&open_input(path)?)? {
            return Err("Cache entry replaced while acquiring read lease".into());
        }
        Ok(Self {
            _hold: Arc::new(file),
        })
    }
}

// Windows byte-range locks would also deny ordinary writes to the
// packed PCM. Use a bounded set of shared sidecars for writable caches.
// On read-only media no sidecar is required or created.
fn packed_lock(path: &Path, key: PackageKey) -> Result<File> {
    let slot = path
        .parent()
        .ok_or("Missing stem cache")?
        .join(format!(".drdj-packed-{:02x}.lock", key.header().1[0]));
    match File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&slot)
    {
        Ok(lock) => Ok(lock),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let m = fs::symlink_metadata(&slot)?;
            if !m.is_file() || bundle::linked(&m) || m.len() != 0 {
                return Err("Invalid stem lease file".into());
            }
            open_input(&slot)
        }
        Err(_) => open_input(path),
    }
}

impl CacheLease {
    pub(super) fn packed(path: &Path, key: PackageKey) -> Result<Self> {
        let lock = packed_lock(path, key)?;
        lock.try_lock_shared()?;
        Ok(Self {
            _hold: Arc::new(lock),
        })
    }
}

impl PreparedStems {
    /// Keep a deck's backing set protected after the loader consumes the PCM.
    pub fn deck_lease(&self) -> CacheLease {
        match &self.data {
            super::Data::Planar(_, lease) | super::Data::Packed(_, lease) => lease.clone(),
        }
    }
}

fn pins(cache: &Path) -> Result<Pins> {
    let path = cache.join(PINS);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Pins::new()),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() || bundle::linked(&meta) {
        return Err("Invalid stem pin file".into());
    }
    let mut bytes = Vec::new();
    open_input(&path)?
        .take(MAX_PINS_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_PINS_BYTES {
        return Err("Stem pin file too large".into());
    }
    let content = bytes
        .strip_prefix(b"DrDJPro/playlist-pins/v1\n")
        .ok_or("Unknown stem pins file")?;
    Ok(serde_json::from_slice(content)?)
}

fn update_pins(cache: &Path, playlist: &str, keys: BTreeSet<[u8; 32]>) -> Result<()> {
    let _guard = reserve_writer(cache)?;
    let mut all = pins(cache)?;
    let name = playlist.to_owned();
    if keys.is_empty() {
        all.remove(&name);
    } else {
        all.insert(name, keys);
    }
    let bytes = serde_json::to_vec(&all)?;
    if bytes.len() as u64 + 64 > MAX_PINS_BYTES {
        return Err("Stem pin file too large".into());
    }
    let mut temp = tempfile::NamedTempFile::new_in(cache)?;
    temp.write_all(b"DrDJPro/playlist-pins/v1\n")?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(cache.join(PINS))?;
    Ok(())
}

fn pin_prefix(library: &Path) -> Result<String> {
    if !library.is_absolute() {
        return Err("Missing library path".into());
    }
    Ok(format!(
        "{:x}/",
        Sha256::digest(library.as_os_str().as_encoded_bytes())
    ))
}

/// Return protected local playlist numbers even after their catalog rows are deleted.
pub fn pinned_playlists(library: &Path) -> Result<Vec<i64>> {
    let prefix = pin_prefix(library)?;
    let mut ids: Vec<i64> = pins(&catalog::cache_directory()?)?
        .keys()
        .filter_map(|s| s.strip_prefix(&prefix)?.parse().ok())
        .filter(|&id| id > 0)
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

/// Protect a playlist snapshot or release its pin with an empty list.
/// Only the library path digest, local playlist number and package keys are stored.
pub fn pin_playlist(
    library: &Path,
    id: i64,
    tracks: &[PathBuf],
    cancel: &dyn Fn() -> bool,
) -> Result<()> {
    if id <= 0 {
        return Err("Missing stem playlist identity".into());
    }
    let playlist = format!("{}{id}", pin_prefix(library)?);
    let cache = catalog::cache_directory()?;
    fs::create_dir_all(&cache)?;
    let root = cache.canonicalize()?;
    let mut keys = BTreeSet::new();
    for path in tracks {
        let input = path.canonicalize()?;
        if input.starts_with(root.join(bundle::PARTIAL)) || input == root.join(PINS) {
            return Err("Reserved cache path cannot be a playlist source".into());
        }
        let hashes = SourceHashes::read(&mut open_input(path)?, cancel)?;
        keys.extend([
            hashes.legacy,
            StemProfile::CURRENT.package_key(&hashes.media),
            StemProfile::LOSSLESS.package_key(&hashes.media),
        ]);
    }
    if cancel() {
        return Err("cancelled".into());
    }
    update_pins(&cache, &playlist, keys)
}

fn protected(cache: &Path) -> Result<BTreeSet<[u8; 32]>> {
    Ok(pins(cache)?.into_values().flatten().collect())
}

/// Only a directory whose manifest agrees with its content-addressed name
/// is eligible. Keep the exclusive lock until the last payload is removed.
struct Victim {
    root: PathBuf,
    lock: File,
}
impl Victim {
    fn reserve(root: &Path, pins: &BTreeSet<[u8; 32]>) -> Result<Option<Self>> {
        let Ok(key) = bundle::owned_key(root, false) else {
            return Ok(None);
        };
        if pins.contains(&key) {
            return Ok(None);
        }
        let path = root.join(bundle::MANIFEST);
        let lock = open_input(&path)?;
        if lock.try_lock().is_err() {
            return Ok(None);
        }
        if source_id(&lock)? != source_id(&open_input(&path)?)? {
            return Err("Stem manifest replaced".into());
        }
        Ok(Some(Self {
            root: root.to_owned(),
            lock,
        }))
    }
    fn remove(self) -> Result<()> {
        bundle::remove_files(&self.root, false)?;
        drop(self.lock);
        fs::remove_dir(&self.root)?;
        Ok(())
    }
}

fn remove_packed(cache: &Path, path: &Path, pins: &BTreeSet<[u8; 32]>) -> Result<()> {
    let mut file = open_input(path)?;
    let mut header = [0; 40];
    if file.read_exact(&mut header).is_err() {
        return Ok(());
    }
    let key: [u8; 32] = header[8..].try_into()?;
    if pins.contains(&key) {
        return Ok(());
    }
    let kind = if &header[..8] == MAGIC {
        PackageKey::Versioned(key)
    } else if &header[..8] == LEGACY_MAGIC {
        PackageKey::Legacy(key)
    } else {
        return Ok(());
    };
    let old = cache.join(format!("spleeter-v1-{}.stems", key[0] % 2));
    if catalog::entry_path(cache, kind) != path
        && !(matches!(kind, PackageKey::Legacy(_)) && path == old)
    {
        return Ok(());
    }
    let lock = packed_lock(path, kind)?;
    if lock.try_lock().is_ok()
        && file.try_lock().is_ok()
        && source_id(&file)? == source_id(&open_input(path)?)?
    {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub(super) fn clear(cache: &Path) -> Result<()> {
    let _guard = reserve_writer(cache)?;
    let pins = protected(cache)?;
    for (_, path, _) in catalog::entries(cache)? {
        if path.is_dir() {
            if let Some(victim) = Victim::reserve(&path, &pins)? {
                victim.remove()?;
            }
        } else {
            remove_packed(cache, &path, &pins)?;
        }
    }
    Ok(())
}

#[cfg(feature = "ml-import")]
pub(super) struct Space {
    victims: Vec<Victim>,
    damaged: Option<Victim>,
}

#[cfg(feature = "ml-import")]
impl Space {
    pub(super) fn plan(
        cache: &Path,
        target: &Path,
        bytes: u64,
        budget: u64,
        lru: bool,
        source: &Path,
    ) -> Result<Self> {
        let mut entries = catalog::entries(cache)?;
        let pins = protected(cache)?;
        let mut victims = Vec::new();
        let original = source.canonicalize()?;
        let mut damaged = None;
        if target.try_exists()? {
            if original.starts_with(target.canonicalize()?) {
                return Err("Source inside stem slot".into());
            }
            // Caller verified a miss under the writer lock. Only repair known
            // incomplete packages. Never displace a complete slot on an I/O error.
            if bundle::inventory(target)?.1 == 5 {
                return Err("Stem target exists".into());
            }
            damaged = Some(Victim::reserve(target, &pins)?.ok_or("Protected stem target")?);
            entries.retain(|e| e.1 != target);
        }
        let mut count = entries.len() + 1;
        let mut total = entries
            .iter()
            .try_fold(bytes, |sum, e| sum.checked_add(e.2))
            .ok_or("Stem cache overflow")?;
        entries.sort_by_key(|e| e.0);
        for (_, path, size) in entries {
            if !lru || (total <= budget && count <= 100) {
                break;
            }
            if !path.is_dir() || original.starts_with(path.canonicalize()?) {
                continue;
            }
            if let Some(victim) = Victim::reserve(&path, &pins)? {
                victims.push(victim);
                total -= size;
                count -= 1;
            }
        }
        if total > budget || count > 100 {
            return Err("Stem cache full. Increase the budget or release unprotected sets.".into());
        }
        Ok(Self { victims, damaged })
    }

    pub(super) fn repair(&mut self) -> Result<()> {
        if let Some(damaged) = self.damaged.take() {
            damaged.remove()?;
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<()> {
        for victim in self.victims {
            victim.remove()?;
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "ml-import"))]
mod tests {
    use super::*;
    use bundle::Writer;
    const BUDGET: u64 = 1 << 20;
    fn put(cache: &Path, name: &str) -> Result<PreparedStems> {
        let source = cache.join(name);
        fs::write(&source, name)?;
        let mut writer = Writer::new(cache, BUDGET)?;
        writer.push(&[[0.125; 8]; 120], &|| false)?;
        writer.publish(&source, Sha256::digest(name.as_bytes()).into(), &|| false)
    }

    #[test]
    fn indexed_plays_update_lru_after_deck_release() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let played = put(cache, "played")?;
        let index = played.proof().catalog_index(&|| false)?.unwrap();
        let recent = played.path;
        drop(played.data);
        let older = put(cache, "idle")?.path;
        for (root, seconds) in [(&recent, 1_600_000_000), (&older, 1_700_000_000)] {
            File::options()
                .write(true)
                .open(root.join(bundle::MANIFEST))?
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))?;
        }
        let total = catalog::entries(cache)?.iter().map(|e| e.2).sum();
        drop(bundle::IndexedDeck::open(
            cache,
            index.media,
            &index.bytes,
            &|| false,
        )?);
        Space::plan(
            cache,
            &cache.join("future"),
            1,
            total,
            true,
            &cache.join("idle"),
        )?
        .finish()?;
        assert!(recent.exists() && !older.exists());
        Ok(())
    }

    #[test]
    fn protected_sets_survive_pressure_clear_and_overlapping_playlists() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let live = put(cache, "live")?;
        let live_path = live.path.clone();
        let deck = live.deck_lease();
        drop(live);
        let pin = put(cache, "pin")?;
        let pinned = pin.path.clone();
        let PackageKey::Versioned(key) = pin.identity().key else {
            unreachable!()
        };
        drop(pin);
        for id in ["A", "B"] {
            update_pins(cache, id, [key].into())?;
        }
        update_pins(cache, "A", BTreeSet::new())?;
        let old = put(cache, "old")?.path;
        let new = put(cache, "new")?.path;
        File::options()
            .write(true)
            .open(old.join(bundle::MANIFEST))?
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1700000000))?;
        let total: u64 = catalog::entries(cache)?.iter().map(|e| e.2).sum();
        let plan = |budget, lru| {
            Space::plan(
                cache,
                &cache.join("future"),
                1,
                budget,
                lru,
                &cache.join("new"),
            )
        };
        assert!(plan(total, false).is_err());
        assert!(plan(1, true).is_err());
        assert!(old.exists() && new.exists());
        plan(total, true)?.finish()?;
        assert!(!old.exists() && new.exists());
        clear(cache)?;
        assert!(live_path.exists() && pinned.exists() && !new.exists());
        drop(deck);
        update_pins(cache, "B", BTreeSet::new())?;
        clear(cache)?;
        assert!(!live_path.exists() && !pinned.exists());
        for name in ["live", "pin", "old", "new"] {
            assert_eq!(fs::read(cache.join(name))?, name.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn abandoned_staging_is_reclaimed_only_after_owner_exits() -> Result<()> {
        const CHILD: &str = "DRDJ_H105_CRASH_SIMULATION";
        if let Some(cache) = std::env::var_os(CHILD) {
            let cache = PathBuf::from(cache);
            let _guard = reserve_writer(&cache)?;
            let mut writer = Writer::new(&cache, BUDGET)?;
            writer.push(&[[0.75; 8]; 4], &|| false)?;
            // Bypass destructors to simulate abrupt termination after a partial block.
            std::process::exit(33);
        }
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let status=std::process::Command::new(std::env::current_exe()?)
            .args(["--exact","prepared_stems::maintenance::tests::abandoned_staging_is_reclaimed_only_after_owner_exits"])
            .env(CHILD,cache).status()?;
        assert_eq!(status.code(), Some(33));
        let staging = cache.join(bundle::PARTIAL);
        assert!(staging.exists() && catalog::entries(cache)?.is_empty());
        {
            let _guard = reserve_writer(cache)?;
            assert!(!staging.exists());
            let _writer = Writer::new(cache, BUDGET)?;
            assert!(reserve_writer(cache).is_err());
            assert!(staging.exists());
        }
        assert!(!staging.exists());
        let _guard = reserve_writer(cache)?;
        assert_eq!(put(cache, "restarted")?.frame_count(), 120);
        Ok(())
    }

    #[test]
    fn incomplete_slot_repaired_and_unknown_files_preserved() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let slot = put(cache, "original")?.path;
        fs::remove_file(slot.join("bass.f32le"))?;
        assert_eq!(catalog::entries(cache)?.len(), 1);
        assert_eq!(put(cache, "original")?.frame_count(), 120);
        assert!(slot.join("bass.f32le").exists());
        fs::write(slot.join("unrelated"), b"keep")?;
        let fake = cache.join("spleeter-v1-1.stems");
        fs::write(&fake, b"unrelated media")?;
        clear(cache)?;
        assert_eq!(fs::read(fake)?, b"unrelated media");
        assert_eq!(fs::read(slot.join("unrelated"))?, b"keep");
        let partial = cache.join(bundle::PARTIAL);
        fs::create_dir(&partial)?;
        fs::write(partial.join("unrelated"), b"keep")?;
        assert!(reserve_writer(cache).is_err());
        assert_eq!(fs::read(partial.join("unrelated"))?, b"keep");
        Ok(())
    }

    #[test]
    fn disk_reserve_budget_and_cancel_fail_closed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let original = put(cache, "kept")?.path;
        let before = fs::read(original.join(bundle::MANIFEST))?;
        assert_eq!(
            super::super::stage::reserve(cache, u64::MAX)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::StorageFull
        );
        assert!(Writer::new(cache, 1024)?
            .push(&[[0.; 8]], &|| false)
            .is_err());
        assert!(Writer::new(cache, BUDGET)?
            .push(&[[0.; 8]], &|| true)
            .is_err());
        assert!(!cache.join(bundle::PARTIAL).exists());
        assert_eq!(fs::read(original.join(bundle::MANIFEST))?, before);
        Ok(())
    }

    #[test]
    fn cancellation_after_rename_never_exposes_uncommitted_stems() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let source = cache.join("input");
        fs::write(&source, b"input")?;
        let media = Sha256::digest(b"input").into();
        let slot = bundle::path(cache, &media);
        let mut writer = Writer::new(cache, BUDGET)?;
        writer.push(&[[0.25; 8]], &|| false)?;
        let observed = std::cell::Cell::new(false);
        let result = writer.publish(&source, media, &|| {
            if !slot.exists() {
                return false;
            }
            observed.set(true);
            assert!(PreparedStems::cached_for(
                &mut File::open(&source).unwrap(),
                cache,
                &StemProfile::LOSSLESS,
                || false
            )
            .is_err());
            true
        });
        assert!(observed.get() && result.is_err());
        assert!(!slot.exists());
        fs::create_dir(&slot)?;
        let malformed = cache.join(format!("stems-v4-{}", "1".repeat(64)));
        fs::create_dir(&malformed)?;
        fs::write(malformed.join(bundle::MANIFEST), b"foreign")?;
        clear(cache)?;
        assert!(!slot.exists());
        assert!(malformed.join(bundle::MANIFEST).exists());
        assert_eq!(put(cache, "input")?.frame_count(), 120);
        Ok(())
    }

    #[test]
    fn recovery_never_treats_an_unmarked_source_as_staging_or_pins() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = dir.path();
        let path = cache.join(PINS);
        fs::write(&path, b"{}")?;
        assert!(update_pins(cache, "A", [[1; 32]].into()).is_err());
        assert_eq!(fs::read(path)?, b"{}");
        let partial = cache.join(bundle::PARTIAL);
        fs::create_dir(&partial)?;
        let original = partial.join(bundle::MANIFEST);
        fs::write(&original, b"original")?;
        assert!(reserve_writer(cache).is_err());
        assert_eq!(fs::read(original)?, b"original");
        Ok(())
    }
}
