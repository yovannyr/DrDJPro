//! Parse local lists on an import worker. Never resolve URLs or UNC shares.
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub(crate) struct LocalSet {
    pub name: String,
    pub paths: Vec<PathBuf>,
    pub skipped: usize,
}
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

fn resolve(base: &Path, line: &str) -> Option<PathBuf> {
    // Dr. DJ Pro also exports canonical Windows disk paths with the long-path prefix.
    #[cfg(windows)]
    let line = line
        .strip_prefix(r"\\?\")
        .filter(|p| p.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(line);
    let path = Path::new(line);
    if line.starts_with(['\\', '/']) && (cfg!(windows) || line.starts_with("//"))
        || line.contains('\0')
    {
        return None;
    }
    if line.contains(':')
        && !(cfg!(windows)
            && path.is_absolute()
            && line.as_bytes().get(1) == Some(&b':')
            && !line[2..].contains(':'))
    {
        return None;
    }
    if !crate::audio_formats::supported(path) {
        return None;
    }
    let p = base.join(path).canonicalize().ok()?;
    #[cfg(windows)]
    if !matches!(p.components().next(),Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    if !p.is_file()
        || !crate::audio_formats::supported(&p)
        || crate::audio_formats::is_apple_double(&p)
    {
        return None;
    }
    Some(p)
}

pub(crate) fn parse(path: &Path) -> Result<LocalSet, String> {
    if !path.is_file()
        || !path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u"))
    {
        return Err("Select a playlist file.".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Playlist too large".into());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "Select a UTF-8 playlist file.")?
        .trim_start_matches('\u{feff}');
    let base = path.parent().ok_or("Select a playlist file.")?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or("Select a playlist file.")?
        .to_owned();
    let mut paths = Vec::new();
    let mut skipped = 0;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with('#') {
            skipped += usize::from(line.starts_with("# missing"));
            continue;
        }
        if paths.len() >= MAX_ENTRIES {
            return Err("Playlist too large".into());
        }
        match resolve(base, line) {
            Some(p) => paths.push(p),
            None => skipped += 1,
        }
    }
    Ok(LocalSet {
        name,
        paths,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_set_utf8_crlf_paths_and_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let track = tmp.path().join("It's · Über.m4a");
        std::fs::write(&track, b"placeholder").unwrap();
        let list = tmp.path().join("Über · Test.M3U8");
        std::fs::write(&list,format!("\u{feff}#EXTM3U\r\n#EXTINF:42,Song\r\nIt's · Über.m4a\r\n# missing | 2\r\n{}\r\n# comment\r\nhttps://example.invalid/a.m4a\r\nnot-here.opus\r\nfile.txt\r\n",track.display())).unwrap();
        let set = parse(&list).unwrap();
        assert_eq!(set.name, "Über · Test");
        assert_eq!(set.paths, vec![track.canonicalize().unwrap(); 2]);
        assert_eq!(set.skipped, 4);
        std::fs::write(&list, [255, 255]).unwrap();
        assert!(parse(&list).is_err());
    }
}
