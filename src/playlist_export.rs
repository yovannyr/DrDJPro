//! UTF-8 playlist interchange for ordered local library tracks.
use crate::cancellation::Cancellation;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

pub(crate) struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub duration_ms: Option<u64>,
}

pub(crate) struct EntryRef<'a> {
    pub path: &'a Path,
    pub title: &'a str,
    pub duration_ms: Option<u64>,
}

impl Entry {
    pub fn as_ref(&self) -> EntryRef<'_> {
        EntryRef {
            path: &self.path,
            title: &self.title,
            duration_ms: self.duration_ms,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Format {
    M3u,
    Pls,
}

impl Format {
    pub fn from_pls(pls: bool) -> Self {
        if pls {
            Self::Pls
        } else {
            Self::M3u
        }
    }

    pub fn choose_and_save(
        self,
        picker: rfd::FileDialog,
        entries: &[Entry],
        cancel: &Cancellation,
    ) -> Result<Option<PathBuf>, String> {
        self.choose_and_write(picker, entries.iter().map(Entry::as_ref), cancel)
    }

    pub fn choose_and_write<'a>(
        self,
        picker: rfd::FileDialog,
        entries: impl ExactSizeIterator<Item = EntryRef<'a>>,
        cancel: &Cancellation,
    ) -> Result<Option<PathBuf>, String> {
        cancel.check()?;
        let picker = picker.set_file_name(format!("playlist.{}", self.extension()));
        let picker = match self {
            Self::M3u => picker.add_filter("M3U", &["m3u", "m3u8"]),
            Self::Pls => picker.add_filter("PLS", &["pls"]),
        };
        let Some(path) = picker.save_file() else {
            return Ok(None);
        };
        self.save(&path, entries, cancel)?;
        Ok(Some(path))
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::M3u => "m3u",
            Self::Pls => "pls",
        }
    }

    fn save<'a>(
        self,
        target: &Path,
        entries: impl ExactSizeIterator<Item = EntryRef<'a>>,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        cancel.check()?;
        let extension = target
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        if !extension.eq_ignore_ascii_case(self.extension())
            && !(matches!(self, Self::M3u) && extension.eq_ignore_ascii_case("m3u8"))
        {
            return Err("Choose a filename with the selected playlist extension.".into());
        }
        let mut file =
            tempfile::NamedTempFile::new_in(target.parent().ok_or("Missing export folder")?)
                .map_err(|error| error.to_string())?;
        {
            let mut out = BufWriter::new(file.as_file_mut());
            let header = match self {
                Self::M3u => "#EXTM3U".to_owned(),
                Self::Pls => format!("[playlist]\nNumberOfEntries={}", entries.len()),
            };
            writeln!(out, "{header}").map_err(|e| e.to_string())?;
            for (index, entry) in entries.enumerate() {
                cancel.check()?;
                let path = entry
                    .path
                    .to_str()
                    .filter(|s| !s.contains(['\n', '\r', '\0']))
                    .filter(|_| entry.path.is_absolute())
                    .ok_or("A track path cannot be represented in a text playlist.")?;
                let cleaned;
                let title = if entry.title.contains(['\n', '\r', '\0']) {
                    cleaned = entry.title.replace(['\n', '\r', '\0'], " ");
                    cleaned.as_str()
                } else {
                    entry.title
                };
                let seconds = entry.duration_ms.map_or(-1, |ms| (ms / 1000) as i64);
                let n = index + 1;
                match self {
                    Self::M3u => writeln!(out, "#EXTINF:{seconds},{title}\n{path}"),
                    Self::Pls => {
                        writeln!(out, "File{n}={path}\nTitle{n}={title}\nLength{n}={seconds}")
                    }
                }
                .map_err(|e| e.to_string())?;
            }
            if matches!(self, Self::Pls) {
                writeln!(out, "Version=2").map_err(|e| e.to_string())?;
            }
            out.flush().map_err(|e| e.to_string())?;
        }
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        cancel.check()?;
        file.persist(target).map_err(|error| error.to_string())?;
        Ok(())
    }
}

pub fn export_status(path: Option<PathBuf>) -> String {
    path.map_or_else(
        || "Playlist export cancelled.".to_owned(),
        |path| format!("Playlist exported to {}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_exact_m3u_and_pls_text_in_playlist_order() {
        let dir = tempfile::tempdir().unwrap();
        let entries = [
            Entry {
                path: dir.path().join("Überall.wav"),
                title: "Überall\nLive".into(),
                duration_ms: Some(2600),
            },
            Entry {
                path: dir.path().join("A.mp3"),
                title: "A".into(),
                duration_ms: None,
            },
        ];
        let first = entries[0].path.display();
        let second = entries[1].path.display();
        for (format, expected) in [
            (
                Format::M3u,
                format!("#EXTM3U\n#EXTINF:2,Überall Live\n{first}\n#EXTINF:-1,A\n{second}\n"),
            ),
            (
                Format::Pls,
                format!(
                    "[playlist]\nNumberOfEntries=2\n\
                     File1={first}\nTitle1=Überall Live\nLength1=2\n\
                     File2={second}\nTitle2=A\nLength2=-1\nVersion=2\n"
                ),
            ),
        ] {
            let target = dir.path().join("out").with_extension(format.extension());
            format
                .save(
                    &target,
                    entries.iter().map(Entry::as_ref),
                    &Cancellation::default(),
                )
                .unwrap();
            assert_eq!(std::fs::read_to_string(target).unwrap(), expected);
        }
    }
}
