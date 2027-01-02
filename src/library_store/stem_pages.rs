//! Local derived metadata, never copied from the package or sent to the cloud.
//! Missing indexes always fall back to normal full package verification.
use super::{Connection, Duration, OpenFlags, Path, APPLICATION_ID, SCHEMA_VERSION};
use drdjpro_ui_spike::prepared_stems::DeckIndex;
use rusqlite::params;

pub(super) fn save(db: &Connection, index: &DeckIndex) -> Result<(), String> {
    db.execute(
        "INSERT OR REPLACE INTO stem_page_indexes(media,data) VALUES(?1,?2)",
        params![index.media.as_slice(), &index.bytes],
    )
    .map_err(|e| e.to_string())?;
    // Bound the derived table independently of library size. One index holds
    // 32 bytes per page, about 83 KiB per four-minute recording.
    db.execute(
        "DELETE FROM stem_page_indexes WHERE rowid IN
      (SELECT rowid FROM stem_page_indexes ORDER BY rowid DESC LIMIT -1 OFFSET 100)",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn matches(db: &Connection, index: &DeckIndex) -> bool {
    db.query_row(
        "SELECT data=?2 FROM stem_page_indexes WHERE media=?1",
        params![index.media.as_slice(), &index.bytes],
        |r| r.get(0),
    )
    .unwrap_or(false)
}

/// Short read-only lookup on the file worker, without delaying a library write.
pub(crate) fn read(path: &Path, media: &[u8; 32], track: Option<(i32, &Path)>) -> Option<Vec<u8>> {
    let (path, _) = super::paths(path).ok()?;
    let (id, original, key) = if let Some((id, source)) = track {
        (
            Some(id),
            Some(source.to_str()?),
            Some(super::library::identity(source)),
        )
    } else {
        (None, None, None)
    };
    let package = drdjpro_ui_spike::prepared_stems::StemProfile::LOSSLESS.package_key(media);
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    db.busy_timeout(Duration::from_millis(10)).ok()?;
    db.pragma_update(None, "trusted_schema", false).ok()?;
    db.query_row(
        "SELECT data FROM stem_page_indexes WHERE media=?1
        AND length(data) BETWEEN 1 AND 1300000
        AND (SELECT application_id FROM pragma_application_id)=?2
        AND (SELECT user_version FROM pragma_user_version)=?3
        AND (?4 IS NULL OR EXISTS(
           SELECT 1 FROM tracks t JOIN track_stems s ON t.id=s.track_id
           WHERE t.id=?4 AND t.path=?5 AND t.path_key=?6 AND s.media_sha256=?1
           AND s.package_key=?7 AND s.legacy=0))",
        params![
            media.as_slice(),
            APPLICATION_ID,
            SCHEMA_VERSION,
            id,
            original,
            key.as_deref().and_then(Path::to_str),
            package.as_slice()
        ],
        |row| row.get(0),
    )
    .ok()
}
