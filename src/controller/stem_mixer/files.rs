use super::*;
use std::io::{BufWriter, Write};
/// Reserve a new destination directory with create_dir. Only publish finished WAVs;
/// a failed export removes only the four files created by this invocation.
pub(super) fn export(
    source: &Path,
    parent: &Path,
    expected: [u8; 32],
    cancel: &impl Fn() -> bool,
    progress: &AtomicU8,
) -> Result<PathBuf, String> {
    let file = PreparedStems::cached(
        &mut std::fs::File::open(source).map_err(|e| e.to_string())?,
        cancel,
    )
    .map_err(|e| e.to_string())?;
    if file.identity().media_sha256 != expected {
        return Err("Source changed. Reload the deck before exporting stems.".into());
    }
    let identity = file.identity();
    let frames = file.frame_count();
    let need = frames * 16 + 176;
    if crate::recording::catalog::available(parent).map_err(|e| e.to_string())? < need + 1024 * 1024
    {
        return Err("Insufficient space for the four stem WAV files.".into());
    }
    let staging = tempfile::Builder::new()
        .prefix(".drdj-stems-")
        .tempdir_in(parent)
        .map_err(|e| e.to_string())?;
    let size = u32::try_from(frames * 4).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    for name in NAMES {
        let path = staging.path().join(format!("{name}.wav"));
        let mut writer =
            BufWriter::new(std::fs::File::create_new(path).map_err(|e| e.to_string())?);
        let mut header = Vec::with_capacity(44);
        header.extend(b"RIFF");
        header.extend((size + 36).to_le_bytes());
        header.extend(b"WAVEfmt ");
        header.extend(16u32.to_le_bytes());
        header.extend(1u16.to_le_bytes());
        header.extend(2u16.to_le_bytes());
        header.extend(RATE.to_le_bytes());
        header.extend((RATE * 4).to_le_bytes());
        header.extend(4u16.to_le_bytes());
        header.extend(16u16.to_le_bytes());
        header.extend(b"data");
        header.extend(size.to_le_bytes());
        writer.write_all(&header).map_err(|e| e.to_string())?;
        files.push(writer);
    }
    let mut written = 0u64;
    file.visit_all(cancel, |block| {
        for (i, w) in files.iter_mut().enumerate() {
            for bytes in block {
                w.write_all(&bytes[i * 4..i * 4 + 4])?;
            }
        }
        written += block.len() as u64;
        progress.store((99 * written / frames) as u8, Ordering::Relaxed);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    for mut w in files {
        w.flush()
            .and_then(|_| w.get_ref().sync_all())
            .map_err(|e| e.to_string())?;
    }
    if cancel() {
        return Err("Cancelled".into());
    }
    identity
        .verify_path(source, cancel)
        .map_err(|e| e.to_string())?;
    let base = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Track");
    let dest = parent.join(format!("{base}-stems"));
    std::fs::create_dir(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut moved = Vec::new();
    for name in NAMES {
        let name = format!("{name}.wav");
        let target = dest.join(&name);
        if let Err(e) = tempfile::TempPath::try_from_path(staging.path().join(name))
            .and_then(|path| path.persist_noclobber(&target).map_err(|error| error.error))
        {
            for item in moved {
                let _ = std::fs::remove_file(item);
            }
            let _ = std::fs::remove_dir(&dest);
            return Err(e.to_string());
        }
        moved.push(target);
    }
    Ok(dest)
}
pub(super) fn preset(
    db: &Path,
    name: &str,
    write: Option<[Strip; 4]>,
) -> Result<Option<[Strip; 4]>, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("Enter a preset name (1–80 characters).".into());
    }
    let conn = rusqlite::Connection::open(db).map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS stem_presets(name TEXT PRIMARY KEY, strips TEXT NOT NULL)",
    )
    .map_err(|e| e.to_string())?;
    if let Some(strips) = write {
        let json = serde_json::to_string(&strips).map_err(|e| e.to_string())?;
        conn.execute("INSERT INTO stem_presets VALUES (?1,?2) ON CONFLICT(name) DO UPDATE SET strips=excluded.strips",rusqlite::params![name,json]).map_err(|e|e.to_string())?;
        return Ok(None);
    }
    let json: String = conn
        .query_row(
            "SELECT strips FROM stem_presets WHERE name=?1 AND length(strips)<16384",
            [name],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let strips = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    if !(Mix {
        strips,
        ..Default::default()
    })
    .valid()
    {
        return Err("Invalid stem preset".into());
    }
    Ok(Some(strips))
}
