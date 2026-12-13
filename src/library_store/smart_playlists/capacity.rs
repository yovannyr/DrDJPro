//! Smart playlist limits for the current profile's catalog.
use rusqlite::Transaction;

/// Count inside the same immediate transaction as the insert. Legacy catalogs
/// above the limit retain all their playlists and can still edit or remove them.
pub(super) fn allow_creation(tx: &Transaction<'_>) -> super::StoreResult<()> {
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM smart_playlists", [], |r| r.get(0))?;
    if count >= 50 {
        return Err(
            "This library already contains 50 smart playlists. Delete one before creating another."
                .into(),
        );
    }
    Ok(())
}

/// Version 49 widens both CHECK constraints without disabling foreign keys.
/// Keep the headers and their IDs in place because sequencing settings and
/// filters reference them with ON DELETE CASCADE.
pub(in crate::library_store) fn migrate(tx: &Transaction<'_>) -> Result<(), String> {
    tx.execute_batch(
        "ALTER TABLE smart_playlists ADD COLUMN expanded_limit INTEGER NOT NULL
            DEFAULT 1 CHECK(expanded_limit BETWEEN 1 AND 200);
         UPDATE smart_playlists SET expanded_limit=track_limit;
         ALTER TABLE smart_playlists DROP COLUMN track_limit;
         ALTER TABLE smart_playlists RENAME COLUMN expanded_limit TO track_limit;
         DROP INDEX IF EXISTS smart_playlist_live_tracks;
         ALTER TABLE smart_playlist_entries RENAME TO playlist_entries_v48;
         ALTER TABLE smart_playlist_entry_details RENAME TO playlist_details_v48;",
    )
    .map_err(|e| e.to_string())?;

    super::schema(tx)?;
    super::entry_metadata_schema(tx)?;
    super::mood_schema(tx)?;
    tx.execute_batch(
        "INSERT INTO smart_playlist_entries(
            playlist_id,position,track_id,live_track_id,original_path,title,duration_ms,bpm,energy)
         SELECT playlist_id,position,track_id,live_track_id,original_path,title,duration_ms,bpm,energy
           FROM playlist_entries_v48;
         INSERT INTO smart_playlist_entry_details(
            playlist_id,position,artist,genre,musical_key,rating_percent,moods)
         SELECT playlist_id,position,artist,genre,musical_key,rating_percent,moods
           FROM playlist_details_v48;
         DROP TABLE playlist_details_v48;
         DROP TABLE playlist_entries_v48;",
    )
    .map_err(|e| e.to_string())
}
