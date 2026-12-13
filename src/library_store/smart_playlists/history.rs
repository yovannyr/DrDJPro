//! Directional evidence from recorded mixes, read on the catalog worker.
use rusqlite::{Connection, Result, ToSql};
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Evidence {
    pub(crate) mean: f64,
    pub(crate) count: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct History(HashMap<(i32, i32), Evidence>);

impl History {
    pub(crate) fn lookup(&self, source: i32, destination: i32) -> Option<Evidence> {
        self.0.get(&(source, destination)).copied()
    }
}

pub(super) fn load(db: &Connection, id: i64) -> Result<History> {
    aggregate(
        db,
        "SELECT track_id, original_path FROM smart_playlist_entries
         WHERE playlist_id = ?1 AND live_track_id = track_id",
        &[&id],
    )
}

/// Bind preview identities without staging paths or drafts in persistent tables.
pub(super) fn for_entries(db: &Connection, entries: &[(i32, PathBuf)]) -> Result<History> {
    let members = entries
        .iter()
        .filter_map(|(id, path)| Some((*id, path.to_str()?)))
        .collect::<Vec<_>>();
    if members.len() < 2 {
        return Ok(History::default());
    }
    let mut bindings: Vec<&dyn ToSql> = Vec::with_capacity(members.len() * 2);
    for (id, path) in &members {
        bindings.push(id);
        bindings.push(path);
    }
    let values = format!("VALUES {}", vec!["(?,?)"; members.len()].join(","));
    aggregate(db, &values, &bindings)
}

// Bound work before joining loads. Both event references are local to their
// session. Never infer identity from a title, basename or a reused catalog ID.
fn aggregate(db: &Connection, selection: &str, bindings: &[&dyn ToSql]) -> Result<History> {
    let mut query = db.prepare(&format!(
        "WITH selected(id, path) AS ({selection}),
              members AS MATERIALIZED (
                  SELECT DISTINCT t.id, t.path FROM selected s
                  JOIN tracks t ON t.id = s.id AND t.path = s.path
              ),
              recent AS (
                  SELECT session_id, source, destination, quality FROM mix_handoffs
                  ORDER BY rowid DESC LIMIT 4096
              )
         SELECT a.id, b.id, avg(h.quality), count(*)
         FROM recent h
         JOIN mix_loads x ON x.session_id = h.session_id AND x.seq = h.source
         JOIN mix_loads y ON y.session_id = h.session_id AND y.seq = h.destination
         JOIN members a ON a.path = x.path
         JOIN members b ON b.path = y.path
         WHERE h.quality IS NOT NULL AND a.id <> b.id
         GROUP BY a.id, b.id"
    ))?;
    let rows = query.query_map(bindings, |row| {
        let pair = (row.get(0)?, row.get(1)?);
        let evidence = Evidence {
            mean: row.get(2)?,
            count: row.get(3)?,
        };
        Ok((pair, evidence))
    })?;
    Ok(History(rows.collect::<Result<_>>()?))
}
