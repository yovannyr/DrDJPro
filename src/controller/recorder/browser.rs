//! Recording directories are resolved from the current profile on the catalog worker.
//! The UI can select an existing row but cannot supply an arbitrary source path.
use super::{catalog, Entry, Preferences};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct Located {
    pub token: String,
    pub root: Arc<Path>,
    pub entry: Entry,
}

pub(super) enum Task {
    Refresh,
    Manage {
        root: Arc<Path>,
        id: String,
        action: i32,
        name: String,
        picker: Option<rfd::FileDialog>,
    },
    Defaults {
        format: i32,
        quality: i32,
        split: bool,
        minutes: i32,
        source: i32,
        artist: String,
    },
    Choose(rfd::FileDialog),
    ResetFolder,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub entries: Vec<Located>,
    pub preferences: Preferences,
    pub active: PathBuf,
    pub offline: i32,
    pub ready: bool,
    pub low: bool,
    pub unfinished: u32,
    pub unreadable: u32,
    pub unfinished_bytes: u64,
    pub notice: Option<&'static str>,
}

pub(super) fn run(base: &Path, task: Task) -> Result<Catalog, String> {
    let mut prefs = Preferences::load(base)?;
    let mut notice = None;
    match task {
        Task::Refresh => {}
        Task::Manage {
            root,
            id,
            action,
            name,
            picker,
        } => {
            if !prefs
                .roots(base)
                .iter()
                .any(|path| path.as_path() == root.as_ref())
            {
                return Err("Invalid recording folder".into());
            }
            prefs.available_root(base, &root)?;
            match action {
                0 => catalog::rename(&root, &id, &name)?,
                1 => {
                    if let Some(path) = picker.and_then(|dialog| dialog.save_file()) {
                        catalog::export(&root, &id, &path)?;
                    }
                }
                2 => catalog::delete(&root, &id)?,
                _ => return Err("Invalid recording action".into()),
            }
        }
        Task::Defaults {
            format,
            quality,
            split,
            minutes,
            source,
            artist,
        } => {
            prefs.format = format;
            prefs.quality = quality;
            prefs.split = split;
            prefs.minutes = minutes;
            prefs.source = source;
            prefs.artist = if artist.trim().is_empty() {
                String::new()
            } else {
                catalog::text(&artist)?
            };
            prefs.save(base)?;
            notice = Some("Recording defaults saved.");
        }
        Task::Choose(picker) => {
            if let Some(folder) = picker.pick_folder() {
                prefs.choose(base, Some(&folder))?;
                prefs.save(base)?;
            }
        }
        Task::ResetFolder => {
            prefs.choose(base, None)?;
            prefs.save(base)?;
        }
    }

    let mut result = Catalog {
        active: prefs.active(base),
        notice,
        ..Default::default()
    };
    for root in prefs.roots(base) {
        let listing = prefs
            .available_root(base, &root)
            .and_then(|()| catalog::list(&root));
        let inventory = match listing {
            Ok(inventory) => inventory,
            Err(error) if root == base => return Err(error),
            Err(_) => {
                result.offline += 1;
                continue;
            }
        };
        if root == result.active {
            result.ready = true;
            result.low = inventory.low;
        }
        result.unfinished = result.unfinished.saturating_add(inventory.unfinished);
        result.unreadable = result.unreadable.saturating_add(inventory.unreadable);
        result.unfinished_bytes = result
            .unfinished_bytes
            .saturating_add(inventory.unfinished_bytes);
        let root: Arc<Path> = root.into();
        let prefix = folder_token(&root);
        result
            .entries
            .extend(inventory.entries.into_iter().map(|entry| Located {
                token: format!("{prefix}:{}", entry.id),
                root: root.clone(),
                entry,
            }));
    }
    result.preferences = prefs;
    Ok(result)
}

fn folder_token(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
}
