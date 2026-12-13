//! Application language, shared by every window on the UI thread.
use crate::AppWindow;
use slint::ComponentHandle;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU8, Ordering},
};

/// Supported interface languages, ordered as in the language selector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Language {
    #[default]
    German,
    Spanish,
    English,
}

impl Language {
    const ALL: [Self; 3] = [Self::German, Self::Spanish, Self::English];

    fn code(self) -> &'static str {
        match self {
            Self::German => "de",
            Self::Spanish => "es",
            Self::English => "en",
        }
    }

    fn parse(code: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|language| language.code() == code.trim())
            .unwrap_or_default()
    }
}

static ACTIVE: AtomicU8 = AtomicU8::new(Language::German as u8);
static LANGUAGE_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("DRDJPro-Rust/language"))
}

/// Read the persisted value, including any selection staged for next startup.
pub fn saved_code() -> Result<String, String> {
    saved_code_with_time().map(|(code, _)| code)
}

/// Read value and modification time from one handle even during atomic replacement.
pub fn saved_code_with_time() -> Result<(String, Option<i64>), String> {
    use std::io::Read;
    let path = config_path().ok_or("Language settings directory unavailable")?;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok((Language::default().code().to_owned(), None));
        }
        Err(e) => return Err(e.to_string()),
    };
    let modified = file
        .metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_millis()).ok())
        .filter(|value| *value > 0);
    let mut raw = String::new();
    file.take(65)
        .read_to_string(&mut raw)
        .map_err(|e| e.to_string())?;
    let value = Language::parse(&raw);
    if raw.len() > 64 || raw.trim() != value.code() {
        return Err("Invalid local language setting".into());
    }
    Ok((value.code().to_owned(), modified))
}

/// Stage a confirmed selection without touching Slint on a worker thread.
pub fn save_synced(expected: &str, incoming: &str) -> Result<(), String> {
    let _guard = LANGUAGE_WRITE
        .lock()
        .map_err(|_| "Language storage unavailable")?;
    let language = Language::parse(incoming);
    if incoming != language.code() || saved_code()? != expected {
        return Err("Language changed. Synchronize again.".into());
    }
    let path = config_path().ok_or("Language settings directory unavailable")?;
    save(&path, language).map_err(|e| e.to_string())
}

/// The language for native application content, including dialogs opened on workers.
pub fn current() -> Language {
    Language::ALL[ACTIVE.load(Ordering::Relaxed) as usize]
}

fn apply(ui: &AppWindow, language: Language) {
    // Explicit private-use bundle IDs keep Slint's system-locale detection from
    // overriding the app preference when bootstrapping the first component.
    slint::select_bundled_translation(&format!("x-drdj-{}", language.code()))
        .expect("application translation bundle is compiled into the executable");

    ui.set_language_index(language as i32);
    #[cfg(not(target_os = "windows"))]
    crate::handbook::wire(ui, language);
}

fn select(ui: &AppWindow, language: Language) {
    ACTIVE.store(language as u8, Ordering::Relaxed);
    apply(ui, language);
}

fn save(path: &Path, language: Language) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(file, "{}", language.code())?;
    file.persist(path)?;
    Ok(())
}

/// Restore the saved language and handle subsequent selections from Settings.
pub fn wire(ui: &AppWindow) {
    crate::message_text::wire(ui);
    let path = config_path();
    let language = path
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|s| Language::parse(&s))
        .unwrap_or_default();
    select(ui, language);
    let weak = ui.as_weak();
    ui.on_choose_language(move |index| {
        let (Some(ui), Some(&language)) = (weak.upgrade(), Language::ALL.get(index as usize))
        else {
            return;
        };
        select(&ui, language);
        let saved = LANGUAGE_WRITE
            .lock()
            .is_ok_and(|_guard| path.as_ref().is_some_and(|p| save(p, language).is_ok()));
        if !saved {
            ui.set_status(ui.invoke_language_save_error());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;

    #[test]
    fn changing_language_updates_open_windows_and_preserves_deck_state() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        let help = crate::WebBrowserWindow::new().unwrap();
        help.set_help_mode(true);
        crate::message_text::wire(&help);
        help.set_status("No track".into());
        ui.set_left_playing(true);
        ui.set_selected_track(12);
        ui.set_left_title("Archivo {0}.wav".into());
        ui.show().unwrap();
        help.show().unwrap();
        for (language, file_menu, back) in [
            (Language::Spanish, "Archivo", "Atrás en la web"),
            (Language::English, "File", "Web back"),
            (Language::German, "Datei", "Web zurück"),
        ] {
            apply(&ui, language);
            slint::platform::update_timers_and_animations();
            assert!(ElementHandle::find_by_accessible_label(&ui, file_menu)
                .next()
                .is_some());
            assert!(ElementHandle::find_by_accessible_label(&help, back)
                .next()
                .is_some());
            assert_eq!(ui.get_language_index(), language as i32);
            assert_eq!(ui.get_left_title().as_str(), "Archivo {0}.wav");
            assert!(ui.get_left_playing());
            assert_eq!(ui.get_selected_track(), 12);
            assert_eq!(help.get_status().as_str(), "No track");
        }
    }

    #[test]
    fn empty_deck_and_cue_use_spanish_while_real_track_title_is_verbatim() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = AppWindow::new().unwrap();
        ui.set_audio_enabled(true);
        ui.set_left_title("No track loaded".into());
        ui.set_left_hot_cues(slint::ModelRc::new(slint::VecModel::from(vec![
            crate::HotCueRow {
                description: "Set at current position".into(),
                ..Default::default()
            },
        ])));
        apply(&ui, Language::Spanish);
        ui.show().unwrap();
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "Sin pista cargada")
                .next()
                .is_some()
        );
        let pad = ElementHandle::find_by_accessible_label(&ui, "MESA A hot cue 1")
            .next()
            .unwrap();
        assert!(pad
            .accessible_description()
            .unwrap()
            .contains("Marcar en la posición actual"));
        ui.set_left_loaded(true);
        assert!(
            ElementHandle::find_by_accessible_label(&ui, "No track loaded")
                .next()
                .is_some()
        );
        ui.invoke_menu_dispatch(crate::MenuAction::Language);
        assert!(ElementHandle::find_by_accessible_label(&ui, "Idioma")
            .next()
            .is_some());
    }

    #[test]
    fn persisted_choice_replaces_previous_language_and_unknown_values_use_german() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences/language");
        for language in Language::ALL {
            save(&path, language).unwrap();
            assert_eq!(
                Language::parse(&fs::read_to_string(&path).unwrap()),
                language
            );
        }
        assert_eq!(Language::parse("unknown"), Language::German);
    }
}
