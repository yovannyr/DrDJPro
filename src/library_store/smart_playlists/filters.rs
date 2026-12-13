use rusqlite::{params, Connection};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Filters {
    pub genres: BTreeSet<String>,
    pub match_keys: bool,
    pub max_minutes: u16,
    pub recent_days: u16,
    pub refresh_on_open: bool,
}

impl Filters {
    fn refresh_table_exists(db: &Connection) -> rusqlite::Result<bool> {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='smart_playlist_refresh')",
            [], |row| row.get(0),
        )
    }

    pub(crate) fn valid(&self) -> bool {
        self.max_minutes <= 1440
            && self.recent_days <= 365
            && self
                .genres
                .iter()
                .all(|genre| !genre.trim().is_empty() && genre.chars().count() <= 512)
    }

    pub(super) fn read(db: &Connection, id: i64) -> rusqlite::Result<Self> {
        use rusqlite::OptionalExtension;
        let mut filters = db.query_row("SELECT match_keys,max_minutes,recent_days FROM smart_playlist_filters WHERE playlist_id=?1", [id], |r| Ok(Self{
            match_keys:r.get(0)?, max_minutes:r.get(1)?,recent_days:r.get(2)?,..Self::default()
        })).optional()?.unwrap_or_default();
        let mut stmt =
            db.prepare("SELECT genre FROM smart_playlist_filter_genres WHERE playlist_id=?1")?;
        filters.genres = stmt
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if Self::refresh_table_exists(db)? {
            filters.refresh_on_open = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM smart_playlist_refresh WHERE playlist_id=?1)",
                [id],
                |row| row.get(0),
            )?;
        }
        Ok(filters)
    }

    pub(super) fn set_refresh(db: &Connection, id: i64, enabled: bool) -> rusqlite::Result<()> {
        if enabled {
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS smart_playlist_refresh(
                playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE
            ) STRICT;",
            )?;
            db.execute(
                "INSERT OR IGNORE INTO smart_playlist_refresh(playlist_id) VALUES(?1)",
                [id],
            )?;
        } else if Self::refresh_table_exists(db)? {
            db.execute(
                "DELETE FROM smart_playlist_refresh WHERE playlist_id=?1",
                [id],
            )?;
        }
        Ok(())
    }

    pub(super) fn write(&self, db: &Connection, id: i64) -> rusqlite::Result<()> {
        Self::set_refresh(db, id, self.refresh_on_open)?;
        db.execute(
            "DELETE FROM smart_playlist_filters WHERE playlist_id=?1",
            [id],
        )?;
        if self != &Self::default() {
            db.execute("INSERT INTO smart_playlist_filters(playlist_id,match_keys,max_minutes,recent_days) VALUES(?1,?2,?3,?4)",params![id,self.match_keys,self.max_minutes,self.recent_days])?;
            let mut stmt = db.prepare(
                "INSERT INTO smart_playlist_filter_genres(playlist_id,genre) VALUES(?1,?2)",
            )?;
            for name in &self.genres {
                stmt.execute(params![id, name])?;
            }
        }
        Ok(())
    }
}

pub(in crate::library_store) fn schema(db: &Connection) -> Result<(), String> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS smart_playlist_filters(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE,
        match_keys INTEGER NOT NULL CHECK(match_keys IN (0,1)),
        max_minutes INTEGER NOT NULL CHECK(max_minutes BETWEEN 0 AND 1440),
        recent_days INTEGER NOT NULL CHECK(recent_days BETWEEN 0 AND 365)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS smart_playlist_filter_genres(
        playlist_id INTEGER NOT NULL REFERENCES smart_playlist_filters(playlist_id) ON DELETE CASCADE,
        genre TEXT NOT NULL CHECK(length(genre) BETWEEN 1 AND 512),
        PRIMARY KEY(playlist_id,genre)
    ) STRICT;").map_err(|e|e.to_string())
}
