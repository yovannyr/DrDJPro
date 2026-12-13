//! Last explicit record selection only. A device or an ARM command is never restored.
use drdj_dvs::Record;
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
};

// Same order as the DVS setup selector. Persist stable keys, not indices.
pub(super) const EDITIONS: &[(Option<Record>, &str)] = &[
    (Some(Record::SeratoSecondEditionA), "serato_2a"),
    (Some(Record::SeratoSecondEditionB), "serato_2b"),
    (Some(Record::SeratoCd), "serato_cd"),
    (Some(Record::TraktorA), "traktor_a"),
    (Some(Record::TraktorB), "traktor_b"),
    (Some(Record::RekordboxA), "pioneer_a"),
    (Some(Record::RekordboxB), "pioneer_b"),
    (None, "auto"),
    (None, "learn_relative"),
];

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("DRDJPro-Rust/dvs-edition"))
}

pub(super) fn load() -> Option<i32> {
    let mut key = String::new();
    fs::File::open(path()?)
        .ok()?
        .take(64)
        .read_to_string(&mut key)
        .ok()?;
    EDITIONS
        .iter()
        .position(|&(_, name)| name == key)
        .map(|i| i as i32)
}

fn save(key: &str) -> io::Result<()> {
    let file = path().ok_or_else(|| io::Error::other("DVS configuration directory unavailable"))?;
    let dir = file
        .parent()
        .ok_or_else(|| io::Error::other("Invalid DVS settings path"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(key.as_bytes())?;
    tmp.persist(file).map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn remember(key: &'static str) -> io::Result<std::sync::mpsc::Receiver<io::Result<()>>> {
    static WRITER: Mutex<()> = Mutex::new(());
    static MOST_RECENT: AtomicU64 = AtomicU64::new(0);
    let generation = MOST_RECENT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("dvs-edition".into())
        .spawn(move || {
            let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
            if MOST_RECENT.load(Ordering::Relaxed) == generation {
                let _ = tx.send(save(key));
            }
        })?;
    Ok(rx)
}
