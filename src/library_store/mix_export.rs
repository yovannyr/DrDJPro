use super::*;
use crate::cancellation::Cancellation;
use drdjpro_ui_spike::analysis::keys::{CamelotKey, HarmonicRating};
use serde_json::{Map, Value};
use std::io::{self, BufWriter, Seek, Write};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Format {
    Json,
    Csv,
    Pdf,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Pdf => "pdf",
        }
    }
}

impl Worker {
    pub(crate) fn mix_export_paths(&self) -> Result<(PathBuf, PathBuf), String> {
        paths(&self.requested_path)
    }
}

const TABLES: [(&str,&str,&str,&str);4] = [
    ("sessions","mix_sessions","id AS session_id,name,started_ms,ended_ms,elapsed_ms,loads,venue,listeners,interrupted","started_ms,id"),
    ("loads","mix_loads","session_id,seq,time_ms,deck,title,artist,genre,bpm,key,path,energy,first_play_ms","session_id,seq"),
    ("transitions","mix_handoffs","session_id,seq,source,destination,time_ms,duration_ms,curve,kind,tempo_delta,quality,phrase_aligned,overloaded,balance_db,
        (SELECT key FROM mix_loads WHERE session_id=mix_handoffs.session_id AND seq=mix_handoffs.source) AS source_key,
        (SELECT key FROM mix_loads WHERE session_id=mix_handoffs.session_id AND seq=mix_handoffs.destination) AS target_key","session_id,seq"),
    ("recordings","mix_recordings","session_id,path","session_id,path")
];
const CSV_FIELDS: &[&str] = &[
    "record_type",
    "session_id",
    "name",
    "started_ms",
    "ended_ms",
    "elapsed_ms",
    "loads",
    "venue",
    "listeners",
    "interrupted",
    "seq",
    "time_ms",
    "deck",
    "title",
    "artist",
    "genre",
    "bpm",
    "key",
    "path",
    "energy",
    "first_play_ms",
    "source",
    "destination",
    "duration_ms",
    "curve",
    "kind",
    "tempo_delta",
    "quality",
    "phrase_aligned",
    "overloaded",
    "balance_db",
    "file_url",
    "key_compatible",
    "crossfader_percent",
];

fn transition_metrics(item: &mut Map<String, Value>) {
    let mut key = |name: &str| {
        item.remove(name)
            .and_then(|v| CamelotKey::parse(v.as_str()?))
    };
    let compatible = key("source_key")
        .zip(key("target_key"))
        .and_then(|(a, b)| a.relationship_to(b))
        .map(|r| matches!(r.rating, HarmonicRating::Perfect | HarmonicRating::Good));
    let position = item
        .get("curve")
        .and_then(Value::as_array)
        .and_then(|points| points.last())
        .and_then(|pair| pair.get(1))
        .and_then(Value::as_f64)
        .filter(|value| (0.0..=1.0).contains(value))
        .map(|value| value * 100.);
    item.insert("key_compatible".into(), Value::from(compatible));
    item.insert("crossfader_percent".into(), Value::from(position));
}

fn contains_location(text: &str) -> bool {
    let text = text.trim();
    text.contains("://")
        || text.contains('\\')
        || text.starts_with('/')
        || text.contains(":/")
        || text.starts_with("~/")
}

// Sessions are streamed first. Keep only the mapping needed by subsequent event rows.
#[derive(Default)]
struct Redactor {
    sessions: std::collections::HashMap<String, (usize, i64)>,
}

impl Redactor {
    fn apply(&mut self, group: &str, row: &mut Map<String, Value>) -> Result<(), String> {
        let id = row
            .get("session_id")
            .and_then(Value::as_str)
            .ok_or("Invalid mix session ID.")?;
        if group == "sessions" {
            let start = row
                .get("started_ms")
                .and_then(Value::as_i64)
                .ok_or("Invalid mix session timestamp.")?;
            self.sessions
                .insert(id.to_owned(), (self.sessions.len() + 1, start));
        }
        let &(alias, start) = self
            .sessions
            .get(id)
            .ok_or("Recording session is no longer available.")?;
        row.insert(
            "session_id".into(),
            Value::String(format!("session-{alias}")),
        );
        for field in ["started_ms", "ended_ms", "time_ms", "first_play_ms"] {
            if let Some(value) = row.get_mut(field) {
                if let Some(ms) = value.as_i64() {
                    *value = Value::from(ms.saturating_sub(start));
                }
            }
        }
        // A load without title tags inherits its file stem. Treat it as path data.
        if let Some(Value::String(path)) = row.remove("path") {
            let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
            let stem = Path::new(file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if row.get("title").and_then(Value::as_str).is_some_and(|t| {
                t.trim().eq_ignore_ascii_case(file) || t.trim().eq_ignore_ascii_case(stem)
            }) {
                row.remove("title");
            }
        }
        for key in ["name", "venue", "listeners", "file_url"] {
            row.remove(key);
        }
        for key in ["title", "artist", "genre", "key"] {
            if row
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(contains_location)
            {
                row.remove(key);
            }
        }
        Ok(())
    }
}

// Limit temporary disk usage while streaming a backup, before validating its contents.
struct ExportWriter<'a> {
    file: &'a mut std::fs::File,
    remaining: u64,
}

impl Write for ExportWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(io::Error::other(mix_restore::TOO_LARGE));
        }
        let n = self.file.write(bytes)?;
        self.remaining -= n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub(crate) fn choose_and_export(
    files: (PathBuf, PathBuf),
    session: Option<String>,
    format: Format,
    picker: rfd::FileDialog,
    cancel: &Cancellation,
    include_personal: bool,
) -> Result<Option<PathBuf>, String> {
    cancel.check()?;
    let ext = format.extension();
    let stem = if !include_personal {
        "mix-report"
    } else if session.is_some() {
        "mix-session"
    } else {
        "mix-archive"
    };
    let Some(target) = picker
        .set_file_name(format!("{stem}.{ext}"))
        .add_filter(ext, &[ext])
        .save_file()
    else {
        return Ok(None);
    };
    cancel.check()?;
    if !target
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    {
        return Err("Choose a filename with the selected export extension.".into());
    }
    let backup = format == Format::Json && include_personal;
    if backup {
        mix_restore::check_path(&target)?;
    }
    let canonical =
        |p: &Path| library::identity(&p.canonicalize().unwrap_or_else(|_| p.to_owned()));
    if [&files.0, &files.1]
        .into_iter()
        .any(|p| canonical(p) == canonical(&target))
    {
        return Err("Choose an export file outside the library database files.".into());
    }
    let mut db = Connection::open_with_flags(files.0, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    if let Some(id) = &session {
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM mix_sessions WHERE id=?1)",
                [id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Err("Recording session is no longer available.".into());
        }
    }
    let mut output =
        tempfile::NamedTempFile::new_in(target.parent().ok_or("Missing export folder")?)
            .map_err(|e| e.to_string())?;
    {
        let mut out = BufWriter::new(ExportWriter {
            file: output.as_file_mut(),
            remaining: if backup {
                mix_restore::MAX_BYTES
            } else {
                u64::MAX
            },
        });
        match format {
            Format::Pdf => pdf::write(
                &tx,
                session.as_deref().ok_or("Select a session first.")?,
                &mut out,
                include_personal,
            )?,
            _ => records(
                &tx,
                session.as_deref(),
                format,
                &mut out,
                cancel,
                include_personal,
            )?,
        }
        out.flush().map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    cancel.check()?;
    if backup {
        output.as_file_mut().rewind().map_err(|e| e.to_string())?;
        if let Err(error) = mix_restore::read_file(output.as_file_mut(), cancel) {
            cancel.check()?;
            return Err(format!(
                "Cannot save a restorable backup. {error} Check the data or export individual sessions."
            ));
        }
    }
    output.as_file().sync_all().map_err(|e| e.to_string())?;
    cancel.check()?;
    output.persist(&target).map_err(|e| e.to_string())?;
    Ok(Some(target))
}

fn records(
    db: &Connection,
    id: Option<&str>,
    format: Format,
    out: &mut impl Write,
    cancel: &Cancellation,
    include_personal: bool,
) -> Result<(), String> {
    let mut redactor = Redactor::default();
    if format == Format::Json {
        out.write_all(br#"{"version":1"#)
            .map_err(|e| e.to_string())?;
        if !include_personal {
            out.write_all(br#","redacted":true"#)
                .map_err(|e| e.to_string())?;
        }
    } else {
        writeln!(out, "{}\r", CSV_FIELDS.join(",")).map_err(|e| e.to_string())?;
    }
    for (group, table, columns, order) in TABLES {
        let key = if table == "mix_sessions" {
            "id"
        } else {
            "session_id"
        };
        let filter = if id.is_some() {
            format!(" WHERE {key}=?1")
        } else {
            String::new()
        };
        let sql = format!("SELECT {columns} FROM {table}{filter} ORDER BY {order}");
        let mut stmt = db.prepare(&sql).map_err(|e| e.to_string())?;
        let names: Vec<String> = stmt.column_names().map(str::to_owned).collect();
        let mut rows = stmt
            .query(rusqlite::params_from_iter(id))
            .map_err(|e| e.to_string())?;
        if format == Format::Json {
            write!(out, ",\"{group}\":[").map_err(|e| e.to_string())?;
        }
        let limit = if format == Format::Json && include_personal {
            match group {
                "sessions" => mix_restore::MAX_SESSIONS,
                "loads" => mix_restore::MAX_LOADS,
                "transitions" => mix_restore::MAX_TRANSITIONS,
                "recordings" => mix_restore::MAX_RECORDINGS,
                _ => return Err("Unknown mix archive section.".into()),
            }
        } else {
            usize::MAX
        };
        let mut count = 0usize;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            cancel.check()?;
            if count == limit {
                return Err(format!(
                    "Mix archive exceeds {limit} {group}. Export individual sessions instead."
                ));
            }
            count += 1;
            let mut item = Map::new();
            for (i, key) in names.iter().enumerate() {
                use rusqlite::types::ValueRef as Sql;
                let value = match row.get_ref(i).map_err(|e| e.to_string())? {
                    Sql::Null => Value::Null,
                    Sql::Integer(n)
                        if matches!(
                            key.as_str(),
                            "phrase_aligned" | "overloaded" | "interrupted"
                        ) =>
                    {
                        Value::Bool(n != 0)
                    }
                    Sql::Integer(n) => Value::from(n),
                    Sql::Real(n) => Value::from(n),
                    Sql::Text(raw) => {
                        let s = std::str::from_utf8(raw).map_err(|e| e.to_string())?;
                        if key == "curve" {
                            serde_json::from_str(s).map_err(|e| e.to_string())?
                        } else {
                            Value::from(s)
                        }
                    }
                    Sql::Blob(_) => return Err("Unexpected binary value in mix history.".into()),
                };
                item.insert(key.clone(), value);
            }
            if group == "transitions" {
                transition_metrics(&mut item);
            }
            if !include_personal {
                redactor.apply(group, &mut item)?;
            } else if group == "recordings" {
                if let Some(url) = item
                    .get("path")
                    .and_then(Value::as_str)
                    .and_then(|p| url::Url::from_file_path(p).ok())
                {
                    item.insert("file_url".into(), Value::String(url.into()));
                }
            }
            if format == Format::Json {
                if count > 1 {
                    out.write_all(b",").map_err(|e| e.to_string())?;
                }
                serde_json::to_writer(&mut *out, &item).map_err(|e| e.to_string())?;
            } else {
                item.insert("record_type".into(), Value::from(group));
                for (i, field) in CSV_FIELDS.iter().enumerate() {
                    if i > 0 {
                        out.write_all(b",").map_err(|e| e.to_string())?;
                    }
                    match item.get(*field) {
                        None | Some(Value::Null) => {}
                        Some(Value::String(s)) => {
                            let prefix = if s.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
                                "'"
                            } else {
                                ""
                            };
                            write!(out, "\"{prefix}{}\"", s.replace('"', "\"\""))
                                .map_err(|e| e.to_string())?;
                        }
                        Some(v) => write!(out, "\"{}\"", v.to_string().replace('"', "\"\""))
                            .map_err(|e| e.to_string())?,
                    }
                }
                out.write_all(b"\r\n").map_err(|e| e.to_string())?;
            }
        }
        if format == Format::Json {
            out.write_all(b"]").map_err(|e| e.to_string())?;
        }
    }
    if format == Format::Json {
        out.write_all(b"}\n").map_err(|e| e.to_string())?;
    }
    Ok(())
}

mod pdf;
