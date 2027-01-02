//! Resolve tools only when starting a stream. Never search the working directory.
use std::path::PathBuf;

pub(super) fn resolve(name: &str) -> super::Result<PathBuf> {
    let path = std::env::var_os("PATH");
    let dirs = path.iter().flat_map(std::env::split_paths);
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        windows_tool(name, dirs, local.as_deref()).ok_or_else(|| match name {
            "ffmpeg" => "FFmpeg missing · install via WinGet or add to PATH".into(),
            _ => format!("{name} required in PATH"),
        })
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "macos")]
        let dirs = dirs.chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        find(name, dirs).ok_or_else(|| format!("{name} required in PATH"))
    }
}

fn find(exe: &str, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    dirs.filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(exe))
        .find(|path| path.is_file())
}

#[cfg(windows)]
fn windows_tool(
    name: &str,
    dirs: impl Iterator<Item = PathBuf>,
    local: Option<&std::path::Path>,
) -> Option<PathBuf> {
    // Desktop launchers can inherit a truncated PATH. WinGet maintains this
    // stable alias across upgrades, even when the package directory changes.
    let winget = local
        .filter(|dir| name == "ffmpeg" && dir.is_absolute())
        .map(|dir| dir.join(r"Microsoft\WinGet\Links"));
    find(&format!("{name}.exe"), dirs.chain(winget))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs, iter, path::Path};

    #[test]
    fn truncated_path_uses_winget_only_for_ffmpeg_and_preserves_path_priority() {
        let home = tempfile::tempdir().unwrap();
        let links = home.path().join(r"Microsoft\WinGet\Links");
        fs::create_dir_all(&links).unwrap();
        let alias = links.join("ffmpeg.exe");
        fs::write(&alias, []).unwrap();
        fs::write(links.join("catt.exe"), []).unwrap();
        let local = Some(home.path());
        assert_eq!(
            windows_tool("ffmpeg", iter::empty(), local),
            Some(alias.clone())
        );
        let custom = home.path().join("Custom Tools");
        fs::create_dir(&custom).unwrap();
        let lookup = || windows_tool("ffmpeg", iter::once(custom.clone()), local);
        assert_eq!(lookup(), Some(alias));
        let configured = custom.join("ffmpeg.exe");
        fs::write(&configured, []).unwrap();
        assert_eq!(lookup(), Some(configured));
        assert_eq!(windows_tool("catt", iter::empty(), local), None);
    }

    #[test]
    fn missing_or_non_absolute_locations_do_not_resolve() {
        assert_eq!(windows_tool("ffmpeg", iter::empty(), None), None);
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(r"Microsoft\WinGet\Links\ffmpeg.exe");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(
            windows_tool("ffmpeg", iter::empty(), Some(home.path())),
            None
        );
        assert_eq!(
            windows_tool(
                "ffmpeg",
                iter::once(PathBuf::from(".")),
                Some(Path::new("C:relative"))
            ),
            None
        );
    }
}
