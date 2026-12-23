//! Startup view is independent of temporary View menu switches.
use crate::{AppWindow, LayoutMode};
use slint::ComponentHandle;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const MODES: [(&str, LayoutMode); 4] = [
    ("classic", LayoutMode::Classic),
    ("modern", LayoutMode::Modern),
    ("performance", LayoutMode::Performance),
    ("fluid", LayoutMode::Fluid),
];

fn load(path: Option<&Path>) -> usize {
    path.and_then(|path| fs::read_to_string(path).ok())
        .and_then(|value| MODES.iter().position(|(key, _)| *key == value.trim()))
        .unwrap_or(3)
}

fn save(path: &Path, index: i32) -> io::Result<()> {
    let (key, _) = MODES
        .get(index as usize)
        .ok_or(io::ErrorKind::InvalidInput)?;
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    writeln!(tmp, "{key}")?;
    tmp.persist(path)?;
    Ok(())
}

pub(super) fn wire(ui: &AppWindow) {
    let path = dirs::config_dir().map(|dir| dir.join("DRDJPro-Rust/startup-layout"));
    wire_path(ui, path);
}

fn wire_path(ui: &AppWindow, path: Option<std::path::PathBuf>) {
    let index = load(path.as_deref());
    ui.set_startup_layout(index as i32);
    ui.set_view_mode(MODES[index].1);
    let weak = ui.as_weak();
    ui.on_save_startup_layout(move |index| {
        let (Some(ui), Some(path)) = (weak.upgrade(), path.as_deref()) else {
            return false;
        };
        if save(path, index).is_err() {
            return false;
        }
        ui.set_startup_layout(index);
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_choice_survives_temporary_view_switches() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("startup-layout");
        let ui = AppWindow::new().unwrap();
        wire_path(&ui, Some(path.clone()));
        assert_eq!(ui.get_view_mode(), LayoutMode::Fluid);
        assert!(ui.invoke_save_startup_layout(1));
        assert_eq!(ui.get_view_mode(), LayoutMode::Fluid);
        ui.set_view_mode(LayoutMode::Classic);
        assert_eq!(ui.get_startup_layout(), 1);
        let reopened = AppWindow::new().unwrap();
        wire_path(&reopened, Some(path));
        assert_eq!(reopened.get_view_mode(), LayoutMode::Modern);
        assert_eq!(reopened.get_startup_layout(), 1);
        wire_path(&reopened, None);
        assert!(!reopened.invoke_save_startup_layout(0));
        assert_eq!(reopened.get_startup_layout(), 3);
    }

    #[test]
    fn fluid_fallback_and_persistent_choices() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings/startup-layout");
        assert_eq!(MODES[load(None)].1, LayoutMode::Fluid);
        assert_eq!(load(Some(&file)), 3);
        for index in [0, 1, 3, 2] {
            save(&file, index).unwrap();
            assert_eq!(load(Some(&file)), index as usize);
        }
        for index in [-1, 4] {
            assert!(save(&file, index).is_err());
            assert_eq!(load(Some(&file)), 2);
        }
        fs::write(&file, "unknown").unwrap();
        assert_eq!(load(Some(&file)), 3);
        assert!(save(&file.join("invalid"), 1).is_err());
    }
}
