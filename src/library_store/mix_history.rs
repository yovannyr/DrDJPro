use super::*;

#[derive(Clone)]
pub(crate) struct TrackLoad {
    pub sequence: u32,
    pub time_ms: i64,
    pub deck: usize,
    pub title: String,
    pub artist: String,
    pub genre: String,
    pub bpm: Option<f32>,
    pub key: String,
    pub path: String,
    pub energy: Option<u8>,
    pub phrase_markers: Vec<u32>,
}

#[derive(Clone)]
pub(crate) struct Handoff {
    pub sequence: u32,
    pub source: u32,
    pub destination: u32,
    pub time_ms: i64,
    pub duration_ms: i64,
    pub curve: Vec<(i64, f32)>,
    pub kind: &'static str,
    pub tempo_delta: Option<f64>,
    pub quality: Option<u8>,
    pub phrase_aligned: Option<bool>,
    pub overloaded: Option<bool>,
    pub balance_db: Option<f32>,
}

#[derive(Clone)]
pub(crate) struct SessionHeader {
    pub id: String,
    pub name: String,
    pub started_ms: i64,
    pub elapsed_ms: i64,
    pub ended_ms: Option<i64>,
    pub loads: u32,
    pub venue: Option<String>,
    pub listeners: Option<i32>,
    pub unsaved_tracks: Vec<TrackLoad>,
    pub plays: Vec<(u32, i64)>,
    pub recorded: bool,
    pub interrupted: bool,
    pub handoffs: Vec<Handoff>,
}

pub(super) fn event_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS mix_loads(
        session_id TEXT NOT NULL REFERENCES mix_sessions(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL, time_ms INTEGER NOT NULL, deck INTEGER NOT NULL CHECK(deck BETWEEN 0 AND 3),
        title TEXT NOT NULL, artist TEXT NOT NULL, genre TEXT NOT NULL, bpm REAL, key TEXT NOT NULL,
        path TEXT NOT NULL, energy INTEGER CHECK(energy BETWEEN 0 AND 100), first_play_ms INTEGER, PRIMARY KEY(session_id,seq)) STRICT;
        CREATE TABLE IF NOT EXISTS mix_recordings(session_id TEXT NOT NULL REFERENCES mix_sessions(id)
        ON DELETE CASCADE, path TEXT NOT NULL, PRIMARY KEY(session_id,path)) STRICT;
        CREATE TABLE IF NOT EXISTS mix_handoffs(session_id TEXT NOT NULL REFERENCES mix_sessions(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL, source INTEGER NOT NULL, destination INTEGER NOT NULL, time_ms INTEGER NOT NULL,
        duration_ms INTEGER NOT NULL, curve TEXT NOT NULL, kind TEXT NOT NULL,
        tempo_delta REAL, quality INTEGER CHECK(quality BETWEEN 0 AND 100),
        phrase_aligned INTEGER, overloaded INTEGER, balance_db REAL, PRIMARY KEY(session_id,seq)) STRICT;").map_err(|e| e.to_string())
}

pub(super) fn recording(store: &mut Store, id: &str, path: &Path) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Recording path must be absolute.".into());
    }
    let path = path
        .to_str()
        .ok_or("Recording path is not valid Unicode.")?;
    store
        .connection
        .execute(
            "INSERT INTO mix_recordings(session_id,path) SELECT id,?2 FROM mix_sessions WHERE id=?1
        ON CONFLICT(session_id,path) DO UPDATE SET path=excluded.path",
            [id, path],
        )
        .map_err(|e| e.to_string())
        .and_then(|n| {
            if n == 0 {
                Err("Recording session is no longer available.".into())
            } else {
                Ok(())
            }
        })?;
    store.backup_pending = true;
    Ok(())
}

pub(super) fn schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS mix_sessions(
        id TEXT PRIMARY KEY, name TEXT NOT NULL, started_ms INTEGER NOT NULL,
        elapsed_ms INTEGER NOT NULL CHECK(elapsed_ms>=0), ended_ms INTEGER,
        loads INTEGER NOT NULL CHECK(loads>=0), venue TEXT,
        listeners INTEGER CHECK(listeners BETWEEN 0 AND 2147483647),
        interrupted INTEGER NOT NULL DEFAULT 0 CHECK(interrupted IN (0,1))) STRICT;
        CREATE INDEX IF NOT EXISTS mix_sessions_time ON mix_sessions(started_ms DESC,id DESC);",
    )
    .map_err(|e| e.to_string())
}

pub(crate) type Cursor = (f64, String);

#[derive(Clone, Default)]
pub(crate) struct SessionQuery {
    pub from: String,
    pub until: String,
    pub genre: String,
    pub venue: String,
    pub min_tracks: i32,
    pub min_quality: i32,
    pub recording: i32,
    pub sort: i32,
    pub ascending: bool,
}
pub(crate) struct SessionListEntry {
    pub sort_value: f64,
    pub header: SessionHeader,
    pub average_bpm: Option<f64>,
    pub peak_energy: Option<u8>,
    pub top_genre: Option<String>,
    pub mean_quality: Option<f64>,
}
pub(crate) type PageReply = Result<(Vec<SessionListEntry>, i32), String>;
pub(crate) const PAGE_SIZE: usize = 8;

pub(super) fn delete_session(
    store: &mut Store,
    id: &str,
    recording_root: Option<&Path>,
    query: &SessionQuery,
) -> PageReply {
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let closed = tx
        .query_row(
            "SELECT ended_ms IS NOT NULL OR interrupted=1 FROM mix_sessions WHERE id=?1",
            [id],
            |r| r.get::<_, bool>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if closed != Some(true) {
        return Err("Only a completed session can be deleted.".into());
    }
    // Restoring references from JSON never grants ownership of files on this machine.
    let imported = super::mix_restore::imported(&tx, id)?;
    if let Some(root) = recording_root.filter(|_| !imported) {
        let prefs = crate::recording::preferences::Preferences::load(root)?;
        let roots = prefs.roots(root);
        let mut processed = 0;
        loop {
            let path: Option<String> = tx.query_row("SELECT path FROM mix_recordings r WHERE session_id=?1 AND NOT EXISTS
                (SELECT 1 FROM mix_recordings other WHERE replace(other.path,char(92),'/')=replace(r.path,char(92),'/') COLLATE NOCASE
                AND other.session_id<>?1) ORDER BY path LIMIT 1",[id],|row|row.get(0)).optional().map_err(|e|e.to_string())?;
            let Some(path) = path else { break };
            let file = Path::new(&path);
            let target = roots.iter().find(|candidate| {
                file.parent().and_then(Path::parent) == Some(candidate.as_path())
            });
            let result = target
                .ok_or_else(|| {
                    "The recording link is outside this profile's recording catalog.".to_string()
                })
                .and_then(|folder| {
                    prefs.available_root(root, folder)?;
                    crate::recording::catalog::delete_linked(folder, file)
                });
            if let Err(e) = result {
                tx.commit().map_err(|error| error.to_string())?;
                store.backup_pending |= processed > 0;
                return Err(format!(
                    "Session retained. Recording links removed: {processed}. {e}"
                ));
            }
            tx.execute(
                "DELETE FROM mix_recordings WHERE session_id=?1 AND path=?2",
                [id, &path],
            )
            .map_err(|e| e.to_string())?;
            processed += 1;
        }
    }
    tx.execute(
        "DELETE FROM mix_sessions WHERE id=?1 AND (ended_ms IS NOT NULL OR interrupted=1)",
        [id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending = true;
    page(store, query, None)
}

pub(crate) struct Totals {
    pub techniques: [i64; 6],
    pub quality_bands: [i64; 5],
    pub year: i32,
    pub first_year: i32,
    pub current_year: i32,
    pub months: Vec<MonthStats>,
    pub sessions: i64,
    pub duration_ms: i64,
    pub unique_tracks: i64,
    pub mean_quality: Option<f64>,
    pub last_week: i64,
    pub last_month: i64,
    pub genres: Vec<String>,
}

pub(crate) type TotalsReply = Result<Totals, String>;

pub(crate) struct MonthStats {
    pub month: String,
    pub sessions: i64,
    pub mean_ms: Option<f64>,
    pub plays: i64,
    pub distinct_tracks: i64,
    pub genre: Option<String>,
    pub quality: Option<f64>,
    pub rated: i64,
    pub technique_scores: [Option<f64>; 6],
}

fn monthly(db: &Connection, year: i32) -> Result<Vec<MonthStats>, String> {
    let mut statement=db.prepare("WITH RECURSIVE
        months(m) AS (SELECT date(?1) UNION ALL SELECT date(m,'+1 month') FROM months WHERE m<date(?1,'+11 months')),
        bounds(lo,hi) AS (SELECT 1000*unixepoch(?1,'utc'),1000*unixepoch(?1,'+1 year','utc')),
        sessions(m,n,ms) AS (SELECT date(started_ms/1000.0,'unixepoch','localtime','start of month'),count(*),avg(elapsed_ms)
          FROM mix_sessions,bounds WHERE started_ms>=lo AND started_ms<hi GROUP BY 1),
        played(m,path,genre) AS (SELECT date(first_play_ms/1000.0,'unixepoch','localtime','start of month'),path,genre
          FROM mix_loads,bounds WHERE first_play_ms>=lo AND first_play_ms<hi),
        variety(m,n,tracks) AS (SELECT m,count(*),count(DISTINCT path) FROM played GROUP BY m),
        genres(m,genre,n) AS (SELECT m,genre,count(*) FROM played WHERE genre<>'' GROUP BY m,genre COLLATE NOCASE),
        transitions(m,quality,n,fade,cut,overlap,echo,spin,brake) AS (SELECT date(time_ms/1000.0,'unixepoch','localtime','start of month'),
          avg(quality),count(quality),avg(quality) FILTER(WHERE kind='crossfade'),avg(quality) FILTER(WHERE kind='instant'),
          avg(quality) FILTER(WHERE kind='overlap'),avg(quality) FILTER(WHERE kind='echo'),
          avg(quality) FILTER(WHERE kind='spin'),avg(quality) FILTER(WHERE kind='brake')
          FROM mix_handoffs,bounds WHERE time_ms>=lo AND time_ms<hi GROUP BY 1)
        SELECT substr(months.m,1,7),coalesce(s.n,0),s.ms,coalesce(v.n,0),coalesce(v.tracks,0),
        (SELECT group_concat(tag,' · ') FROM (
            SELECT printf('%s %.0f%%',g.genre,100.0*g.n/v.n) AS tag FROM genres g
            WHERE g.m=months.m ORDER BY g.n DESC,g.genre COLLATE NOCASE LIMIT 3)),
        t.quality,coalesce(t.n,0),t.fade,t.cut,t.overlap,t.echo,t.spin,t.brake FROM months LEFT JOIN sessions s USING(m)
        LEFT JOIN variety v USING(m) LEFT JOIN transitions t USING(m)
        WHERE months.m<=date('now','localtime','start of month') ORDER BY months.m DESC").map_err(|e|e.to_string())?;
    let rows = statement
        .query_map([format!("{year:04}-01-01")], |r| {
            Ok(MonthStats {
                month: r.get(0)?,
                sessions: r.get(1)?,
                mean_ms: r.get(2)?,
                plays: r.get(3)?,
                distinct_tracks: r.get(4)?,
                genre: r.get(5)?,
                quality: r.get(6)?,
                rated: r.get(7)?,
                technique_scores: [
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                    r.get(13)?,
                ],
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub(super) fn totals(store: &Store, requested_year: i32) -> TotalsReply {
    use chrono::Datelike;
    let current_year = chrono::Local::now().year();
    let first_year:i32=store.connection.query_row("SELECT coalesce(CAST(strftime('%Y',min(started_ms)/1000.0,'unixepoch','localtime') AS INTEGER),?1) FROM mix_sessions",[current_year],|r|r.get(0)).map_err(|e|e.to_string())?;
    let first_year = first_year.clamp(1, current_year);
    let year = if requested_year == 0 {
        current_year
    } else {
        requested_year.clamp(first_year, current_year)
    };
    let mut total = store.connection.query_row("SELECT count(*),coalesce(sum(elapsed_ms),0),
        (SELECT count(DISTINCT path) FROM mix_loads WHERE first_play_ms IS NOT NULL),
        (SELECT avg(q) FROM (SELECT avg(quality) AS q FROM mix_handoffs GROUP BY session_id)),
        count(*) FILTER(WHERE started_ms>=1000*unixepoch('now','-7 days') AND started_ms<=1000*unixepoch('now')+999),
        count(*) FILTER(WHERE started_ms>=1000*unixepoch('now','-30 days') AND started_ms<=1000*unixepoch('now')+999)
        FROM mix_sessions", [], |row| Ok(Totals { sessions:row.get(0)?,duration_ms:row.get(1)?,
        unique_tracks:row.get(2)?,mean_quality:row.get(3)?,last_week:row.get(4)?,last_month:row.get(5)?,genres:Vec::new(),
        first_year,year,current_year,months:Vec::new(),techniques:[0;6],quality_bands:[0;5] })).map_err(|e|e.to_string())?;
    let mut distribution = store
        .connection
        .prepare(
            "SELECT kind,count(*),
            count(*) FILTER(WHERE quality>=85),
            count(*) FILTER(WHERE quality BETWEEN 70 AND 84),
            count(*) FILTER(WHERE quality BETWEEN 60 AND 69),
            count(*) FILTER(WHERE quality<60),
            count(*) FILTER(WHERE quality IS NULL)
         FROM mix_handoffs GROUP BY kind",
        )
        .map_err(|e| e.to_string())?;
    let mut counts = distribution.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = counts.next().map_err(|e| e.to_string())? {
        let kind: String = row.get(0).map_err(|e| e.to_string())?;
        if let Some(i) = ["crossfade", "instant", "overlap", "echo", "spin", "brake"]
            .iter()
            .position(|&s| s == kind)
        {
            total.techniques[i] = row.get(1).map_err(|e| e.to_string())?;
        }
        for (i, bucket) in total.quality_bands.iter_mut().enumerate() {
            *bucket += row.get::<_, i64>(i + 2).map_err(|e| e.to_string())?;
        }
    }
    let mut query = store.connection.prepare("SELECT genre,count(*) FROM mix_loads WHERE first_play_ms IS NOT NULL
        AND genre<>'' GROUP BY genre COLLATE NOCASE ORDER BY count(*) DESC,genre COLLATE NOCASE LIMIT 5").map_err(|e|e.to_string())?;
    let genres = query
        .query_map([], |r| {
            Ok(format!(
                "{} ({})",
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?
            ))
        })
        .map_err(|e| e.to_string())?;
    total.genres = genres
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    total.months = monthly(&store.connection, year)?;
    Ok(total)
}
pub(crate) struct TransitionDetails {
    pub genres: [String; 2],
    pub decks: [usize; 2],
    pub energies: [Option<u8>; 2],
    pub curve: Vec<(i64, f32)>,
    pub phrase_aligned: Option<bool>,
    pub overloaded: Option<bool>,
    pub balance_db: Option<f32>,
    pub sequence: u32,
    pub time_ms: i64,
    pub duration_ms: i64,
    pub kind: String,
    pub titles: [String; 2],
    pub artists: [String; 2],
    pub keys: [String; 2],
    pub bpms: [Option<f32>; 2],
    pub tempo_delta: Option<f64>,
    pub quality: Option<u8>,
}

pub(crate) enum TimelinePage {
    Loads(Vec<TrackLoad>),
    Transitions(Vec<TransitionDetails>),
}

#[derive(Clone, Copy)]
pub(crate) enum Breakdown {
    Genres,
    Techniques,
    Tracks,
}

pub(crate) struct BreakdownRow {
    pub label: String,
    pub uses: i64,
    pub percent: f64,
}
pub(crate) type BreakdownReply = Result<Vec<BreakdownRow>, String>;

pub(super) fn breakdown(store: &Store, id: &str, kind: Breakdown, offset: u32) -> BreakdownReply {
    let groups=match kind {
        Breakdown::Genres=>"SELECT genre AS label,count(*) AS n,min(seq) AS first_seq FROM mix_loads
            WHERE session_id=?1 AND first_play_ms IS NOT NULL GROUP BY genre COLLATE NOCASE",
        Breakdown::Techniques=>"SELECT kind AS label,count(*) AS n,min(seq) AS first_seq FROM mix_handoffs
            WHERE session_id=?1 GROUP BY kind",
        Breakdown::Tracks=>"SELECT (CASE WHEN artist='' THEN title ELSE artist || ' — ' || title END) AS label,
            count(*) AS n,min(seq) AS first_seq FROM mix_loads WHERE session_id=?1 AND first_play_ms IS NOT NULL GROUP BY path",
    };
    let sql = format!(
        "WITH groups AS ({groups}) SELECT label,n,100.0*n/sum(n) OVER () FROM groups
        ORDER BY n DESC,first_seq LIMIT ?2 OFFSET ?3"
    );
    let mut statement = store.connection.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(rusqlite::params![id, (PAGE_SIZE + 1) as i32, offset], |r| {
            Ok(BreakdownRow {
                label: r.get(0)?,
                uses: r.get(1)?,
                percent: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub(crate) struct ReplayPoint {
    pub energy: Option<f64>,
    pub quality: Option<f64>,
    pub first_load: Option<u32>,
    pub first_transition: Option<u32>,
    pub offset_ms: i64,
}
pub(crate) type ReplayReply = Result<Vec<ReplayPoint>, String>;

pub(super) fn replay(store: &Store, id: &str) -> ReplayReply {
    let mut query=store.connection.prepare("WITH RECURSIVE
        span AS (SELECT started_ms,max(1,elapsed_ms) AS duration FROM mix_sessions WHERE id=?1),
        bins(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM bins WHERE n<47),
        tracks(n,energy,first_seq) AS (
          SELECT min(47,max(0,CAST(48.0*(coalesce(first_play_ms,time_ms)-started_ms)/duration AS INTEGER))),
          avg(CASE WHEN first_play_ms IS NOT NULL THEN energy END),min(seq) FROM mix_loads,span WHERE session_id=?1 GROUP BY 1),
        shifts(n,quality,first_seq) AS (
          SELECT min(47,max(0,CAST(48.0*(time_ms-started_ms)/duration AS INTEGER))),avg(quality),min(seq)
          FROM mix_handoffs,span WHERE session_id=?1 GROUP BY 1)
        SELECT energy,quality,tracks.first_seq,shifts.first_seq,CAST(n*duration/48.0 AS INTEGER)
        FROM bins CROSS JOIN span LEFT JOIN tracks USING(n) LEFT JOIN shifts USING(n) ORDER BY n").map_err(|e|e.to_string())?;
    let rows = query
        .query_map([id], |r| {
            Ok(ReplayPoint {
                energy: r.get(0)?,
                quality: r.get(1)?,
                first_load: r.get(2)?,
                first_transition: r.get(3)?,
                offset_ms: r.get(4)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub(crate) type LoadReply = Result<TimelinePage, String>;

pub(super) fn loads(store: &Store, id: &str, after: u32, transitions: bool) -> LoadReply {
    if transitions {
        let mut query = store
            .connection
            .prepare(
                "SELECT h.seq,h.time_ms,h.duration_ms,h.kind,
            a.title,b.title,a.artist,b.artist,a.key,b.key,a.bpm,b.bpm,h.tempo_delta,h.quality,
            a.genre,b.genre,a.deck,b.deck,a.energy,b.energy,
            CASE WHEN length(h.curve)<=8192 THEN h.curve ELSE '[]' END,
            h.phrase_aligned,h.overloaded,h.balance_db
            FROM mix_handoffs h JOIN mix_loads a ON a.session_id=h.session_id AND a.seq=h.source
            JOIN mix_loads b ON b.session_id=h.session_id AND b.seq=h.destination
            WHERE h.session_id=?1 AND h.seq>?2 ORDER BY h.seq LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map(rusqlite::params![id, after, (PAGE_SIZE + 1) as i32], |r| {
                Ok(TransitionDetails {
                    genres: [r.get(14)?, r.get(15)?],
                    decks: [r.get(16)?, r.get(17)?],
                    energies: [r.get(18)?, r.get(19)?],
                    curve: serde_json::from_str::<Vec<(i64, f32)>>(&r.get::<_, String>(20)?)
                        .ok()
                        .filter(|points| points.len() <= 64)
                        .unwrap_or_default(),
                    phrase_aligned: r.get(21)?,
                    overloaded: r.get(22)?,
                    balance_db: r.get(23)?,
                    sequence: r.get(0)?,
                    time_ms: r.get(1)?,
                    duration_ms: r.get(2)?,
                    kind: r.get(3)?,
                    titles: [r.get(4)?, r.get(5)?],
                    artists: [r.get(6)?, r.get(7)?],
                    keys: [r.get(8)?, r.get(9)?],
                    bpms: [r.get(10)?, r.get(11)?],
                    tempo_delta: r.get(12)?,
                    quality: r.get(13)?,
                })
            })
            .map_err(|e| e.to_string())?;
        return rows
            .collect::<Result<Vec<_>, _>>()
            .map(TimelinePage::Transitions)
            .map_err(|e| e.to_string());
    }
    let mut statement = store
        .connection
        .prepare(
            "SELECT seq,time_ms,deck,title,artist,genre,bpm,key,path,energy
        FROM mix_loads WHERE session_id=?1 AND seq>?2 ORDER BY seq LIMIT ?3",
        )
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map(rusqlite::params![id, after, (PAGE_SIZE + 1) as i32], |r| {
            Ok(TrackLoad {
                sequence: r.get(0)?,
                time_ms: r.get(1)?,
                deck: r.get::<_, u8>(2)? as usize,
                title: r.get(3)?,
                artist: r.get(4)?,
                genre: r.get(5)?,
                bpm: r.get(6)?,
                key: r.get(7)?,
                path: r.get(8)?,
                energy: r.get(9)?,
                phrase_markers: Vec::new(),
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map(TimelinePage::Loads)
        .map_err(|e| e.to_string())
}

pub(super) fn retention_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS mix_history_settings(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1), keep_sessions INTEGER NOT NULL
        CHECK(keep_sessions BETWEEN 1 AND 10000)) STRICT;
        INSERT OR IGNORE INTO mix_history_settings VALUES(1,100);",
    )
    .map_err(|e| e.to_string())
}

fn prune(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM mix_sessions WHERE id IN (
        SELECT id FROM mix_sessions WHERE ended_ms IS NOT NULL OR interrupted=1 ORDER BY started_ms DESC,id DESC
        LIMIT -1 OFFSET (SELECT keep_sessions FROM mix_history_settings WHERE singleton=1))",
        [],
    )?;
    Ok(())
}

/// Opening the catalog holds its exclusive process lock. An unfinished row belongs to the previous run.
pub(super) fn recover_interrupted(store: &mut Store) -> Result<(), String> {
    let tx = store.connection.transaction().map_err(|e| e.to_string())?;
    let changed = tx
        .execute(
            "UPDATE mix_sessions SET interrupted=1 WHERE ended_ms IS NULL AND interrupted=0",
            [],
        )
        .map_err(|e| e.to_string())?;
    if changed > 0 {
        prune(&tx).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending |= changed > 0;
    Ok(())
}

pub(super) fn set_limit(store: &mut Store, limit: i32, query: &SessionQuery) -> PageReply {
    let tx = store.connection.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE mix_history_settings SET keep_sessions=?1 WHERE singleton=1",
        [limit],
    )
    .and_then(|_| prune(&tx))
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending = true;
    page(store, query, None)
}

pub(super) fn page(store: &Store, query: &SessionQuery, before: Option<Cursor>) -> PageReply {
    let columns =
        "SELECT id,name,started_ms,elapsed_ms,ended_ms,loads,venue,listeners,EXISTS(SELECT 1 FROM mix_recordings r WHERE r.session_id=mix_sessions.id) AS recorded,
        (SELECT avg(bpm) FROM mix_loads WHERE session_id=mix_sessions.id),
        (SELECT max(energy) FROM mix_loads WHERE session_id=mix_sessions.id),
        (SELECT genre FROM mix_loads WHERE session_id=mix_sessions.id AND genre<>'' GROUP BY genre COLLATE NOCASE ORDER BY count(*) DESC,min(seq) LIMIT 1),
        (SELECT avg(quality) FROM mix_handoffs WHERE session_id=mix_sessions.id) AS mean_quality,interrupted
        FROM mix_sessions";
    let order = match query.sort {
        1 => "elapsed_ms",
        2 if query.ascending => "coalesce(mean_quality,101)",
        2 => "coalesce(mean_quality,-1)",
        3 => "loads",
        _ => "started_ms",
    };
    let (direction, comparison) = if query.ascending {
        ("ASC", ">")
    } else {
        ("DESC", "<")
    };
    let sql = format!("WITH sessions AS ({columns})
        SELECT sessions.*, {order} FROM sessions WHERE
        (?1='' OR date(started_ms/1000.0,'unixepoch','localtime')>=?1)
        AND (?2='' OR date(started_ms/1000.0,'unixepoch','localtime')<=?2)
        AND (?3='' OR EXISTS(SELECT 1 FROM mix_loads l WHERE l.session_id=sessions.id AND l.genre=?3 COLLATE NOCASE))
        AND (?4='' OR instr(lower(venue),lower(?4))>0)
        AND loads>=?5 AND (?6=0 OR mean_quality>=?6)
        AND (?7=0 OR recorded=(?7=1))
        AND (?8 IS NULL OR ({order},id){comparison}(?8,?9))
        ORDER BY {order} {direction},id {direction} LIMIT {}",PAGE_SIZE+1);
    let mut statement = store.connection.prepare(&sql).map_err(|e| e.to_string())?;
    let mut rows = statement
        .query(rusqlite::params![
            query.from,
            query.until,
            query.genre,
            query.venue,
            query.min_tracks,
            query.min_quality,
            query.recording,
            before.as_ref().map(|cursor| cursor.0),
            before.as_ref().map(|cursor| &cursor.1)
        ])
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let decode = || -> rusqlite::Result<SessionHeader> {
            Ok(SessionHeader {
                id: row.get(0)?,
                name: row.get(1)?,
                started_ms: row.get(2)?,
                elapsed_ms: row.get(3)?,
                ended_ms: row.get(4)?,
                loads: row.get(5)?,
                venue: row.get(6)?,
                listeners: row.get(7)?,
                recorded: row.get(8)?,
                interrupted: row.get(13)?,
                unsaved_tracks: Vec::new(),
                plays: Vec::new(),
                handoffs: Vec::new(),
            })
        };
        result.push(SessionListEntry {
            sort_value: row.get(14).map_err(|e| e.to_string())?,
            header: decode().map_err(|e| e.to_string())?,
            average_bpm: row.get(9).map_err(|e| e.to_string())?,
            peak_energy: row.get(10).map_err(|e| e.to_string())?,
            top_genre: row.get(11).map_err(|e| e.to_string())?,
            mean_quality: row.get(12).map_err(|e| e.to_string())?,
        });
    }
    let keep = store
        .connection
        .query_row(
            "SELECT keep_sessions FROM mix_history_settings WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    Ok((result, keep))
}

pub(super) fn save(store: &mut Store, header: SessionHeader) -> Result<(), String> {
    let tx = store.connection.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO mix_sessions(id,name,started_ms,elapsed_ms,ended_ms,loads,venue,listeners) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,elapsed_ms=excluded.elapsed_ms,
         ended_ms=excluded.ended_ms,loads=excluded.loads,venue=excluded.venue,listeners=excluded.listeners WHERE mix_sessions.ended_ms IS NULL",
        rusqlite::params![header.id, header.name, header.started_ms, header.elapsed_ms, header.ended_ms, header.loads, header.venue, header.listeners],
    ).map_err(|e| e.to_string())?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO mix_loads(session_id,seq,time_ms,deck,title,artist,genre,bpm,key,path,energy)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) ON CONFLICT(session_id,seq) DO NOTHING",
            )
            .map_err(|e| e.to_string())?;
        for event in &header.unsaved_tracks {
            insert
                .execute(rusqlite::params![
                    header.id,
                    event.sequence,
                    event.time_ms,
                    event.deck as i32,
                    event.title,
                    event.artist,
                    event.genre,
                    event.bpm,
                    event.key,
                    event.path,
                    event.energy
                ])
                .map_err(|e| e.to_string())?;
        }
    }
    for (seq, time) in &header.plays {
        tx.execute("UPDATE mix_loads SET first_play_ms=?3 WHERE session_id=?1 AND seq=?2 AND first_play_ms IS NULL",
            rusqlite::params![header.id,seq,time]).map_err(|e|e.to_string())?;
    }
    for event in &header.handoffs {
        let curve = serde_json::to_string(&event.curve).map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO mix_handoffs(session_id,seq,source,destination,time_ms,duration_ms,curve,kind,tempo_delta,quality,phrase_aligned,overloaded,balance_db)
          VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) ON CONFLICT(session_id,seq) DO NOTHING",
          rusqlite::params![header.id,event.sequence,event.source,event.destination,event.time_ms,event.duration_ms,curve,event.kind,event.tempo_delta,event.quality,event.phrase_aligned,event.overloaded,event.balance_db]).map_err(|e| e.to_string())?;
    }
    if header.ended_ms.is_some() {
        prune(&tx).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending = true;
    Ok(())
}

impl Worker {
    pub(crate) fn restore_mix_archive(
        &self,
        archive: super::mix_restore::Archive,
    ) -> Result<mpsc::Receiver<super::MixRestoreReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixRestore(archive, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub(crate) fn mix_breakdown(
        &self,
        id: String,
        kind: Breakdown,
        offset: u32,
    ) -> Result<mpsc::Receiver<BreakdownReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixBreakdown(id, kind, offset, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn delete_mix_session(
        &self,
        id: String,
        recording_root: Option<PathBuf>,
        query: SessionQuery,
    ) -> Result<mpsc::Receiver<PageReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixDelete(id, recording_root, query, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn mix_replay(&self, id: String) -> Result<mpsc::Receiver<ReplayReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixReplay(id, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn mix_totals(&self, year: i32) -> Result<mpsc::Receiver<TotalsReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixTotals(year, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn mix_loads(
        &self,
        id: String,
        after: u32,
        transitions: bool,
    ) -> Result<mpsc::Receiver<LoadReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixLoads(id, after, transitions, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn link_mix_recording(&self, id: String, path: PathBuf) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .send(Command::MixRecording(id, path, reply))
            .map_err(|e| e.to_string())?;
        result.recv().map_err(|e| e.to_string())?
    }
    pub(crate) fn set_mix_limit(
        &self,
        limit: i32,
        query: SessionQuery,
    ) -> Result<mpsc::Receiver<PageReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixLimit(limit, query, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn mix_page(
        &self,
        query: SessionQuery,
        before: Option<Cursor>,
    ) -> Result<mpsc::Receiver<PageReply>, String> {
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::MixPage(query, before, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn save_mix_header(
        &self,
        header: SessionHeader,
        closing: bool,
    ) -> Result<mpsc::Receiver<Result<(), String>>, String> {
        let (reply, result) = mpsc::channel();
        let command = Command::MixHeader(header, reply);
        if closing {
            self.tx.send(command).map_err(|e| e.to_string())?;
        } else {
            self.tx.try_send(command).map_err(|e| e.to_string())?;
        }
        Ok(result)
    }
}
