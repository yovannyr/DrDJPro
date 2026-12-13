use super::{label, Identity, Project};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
const MAX_BYTES: usize = 2 * 1024 * 1024;
const TOO_LARGE: &str = "Remix JSON exceeds 2 MiB.";

// Stop serialization as soon as the existing project limit is reached, even for
// a set of patterns with many independent slice labels and effect snapshots.
#[derive(Default)]
struct ProjectBytes(Vec<u8>);
impl Write for ProjectBytes {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > MAX_BYTES - self.0.len() {
            return Err(std::io::Error::other(TOO_LARGE));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn key(source: Identity) -> String {
    format!(
        "{}-{}-{}-{:016x}",
        source.rate, source.channels, source.frames, source.signature
    )
}
fn db(path: &Path) -> Result<Connection, String> {
    let c = Connection::open(path).map_err(|e| e.to_string())?;
    c.busy_timeout(std::time::Duration::from_secs(2))
        .map_err(|e| e.to_string())?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS remix_setups(source TEXT NOT NULL,name TEXT NOT NULL,summary TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(source,name))").map_err(|e|e.to_string())?;
    Ok(c)
}
fn encode(p: &Project) -> Result<Vec<u8>, String> {
    p.validate(p.source)?;
    let mut buffer = ProjectBytes::default();
    serde_json::to_writer(&mut buffer, p).map_err(|e| e.to_string())?;
    Ok(buffer.0)
}
fn decode(bytes: &[u8], source: Identity) -> Result<Project, String> {
    if bytes.len() > MAX_BYTES {
        return Err(TOO_LARGE.into());
    }
    let p: Project = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    p.validate(source)?;
    Ok(p)
}
pub fn write(path: &Path, p: &Project, workspace: bool) -> Result<(), String> {
    let name = if workspace {
        String::new()
    } else {
        label(&p.name)?
    };
    let json = String::from_utf8(encode(p)?).map_err(|e| e.to_string())?;
    db(path)?
        .execute(
            "INSERT INTO remix_setups(source,name,summary,data) VALUES(?1,?2,?3,?4)
        ON CONFLICT(source,name) DO UPDATE SET data=excluded.data,summary=excluded.summary",
            params![
                key(p.source),
                name,
                format!("{} · {}", p.track, p.description),
                json
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn load(path: &Path, source: Identity, name: &str) -> Result<Option<Project>, String> {
    let c = db(path)?;
    let data: Option<Option<String>> = c
        .query_row(
            "SELECT CASE WHEN length(CAST(data AS BLOB)) <= ?3 THEN data END
             FROM remix_setups WHERE source=?1 AND name=?2",
            params![key(source), name, MAX_BYTES as i64],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    data.map(|s| decode(s.ok_or(TOO_LARGE)?.as_bytes(), source))
        .transpose()
}
pub fn list(path: &Path, source: Identity) -> Result<Vec<(String, String)>, String> {
    let c = db(path)?;
    let mut q=c.prepare("SELECT name,summary FROM remix_setups WHERE source=?1 AND name<>'' ORDER BY name COLLATE NOCASE LIMIT 512").map_err(|e|e.to_string())?;
    let rows = q
        .query_map([key(source)], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}
pub fn import(path: &Path, source: Identity) -> Result<Project, String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    decode(&bytes, source)
}
pub fn export(path: &Path, p: &Project) -> Result<(), String> {
    let data = encode(p)?;
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing destination folder")?)
            .map_err(|e| e.to_string())?;
    tmp.write_all(&data)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path).map_err(|e| e.to_string())?;
    Ok(())
}
