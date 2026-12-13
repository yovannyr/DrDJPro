use super::*;
use crate::{DialogPage, LibraryFilterDialog};

impl AudioController {
    pub(super) fn wire_library_filters(self: &Rc<Self>, ui: &AppWindow) {
        let dialog = ui.global::<LibraryFilterDialog>();
        dialog.on_append_rule(|expression, field, op, value, or_group| {
            let fields = [
                "bpm", "key", "genre", "year", "rating", "title", "artist", "album", "comment",
            ];
            let operators = ["=", "contains", "between", ">", "<"];
            let (Some(field), Some(op)) = (fields.get(field as usize), operators.get(op as usize))
            else {
                return expression;
            };
            let value = value.trim();
            let value = if value.contains(|c: char| c.is_whitespace() || c == '"' || c == '\\') {
                serde_json::Value::String(value.to_owned()).to_string()
            } else {
                value.to_owned()
            };
            let connector = if expression.trim().is_empty() {
                ""
            } else if or_group {
                " or "
            } else {
                " and "
            };
            format!("{}{connector}{field} {op} {value}", expression.trim()).into()
        });
        let weak = Rc::downgrade(self);
        dialog.on_open_editor(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if !c.storage_ready.get() || ui.get_dialog_stack().row_count() != 0 {
                return;
            }
            let dialog = ui.global::<LibraryFilterDialog>();
            dialog.set_draft(c.library.borrow().filter_expression().into());
            dialog.set_error(Default::default());
            ui.open_dialog(DialogPage::LibraryFilter);
        });
        let weak = Rc::downgrade(self);
        dialog.on_apply(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let dialog = ui.global::<LibraryFilterDialog>();
            if !c.storage_ready.get() {
                return;
            }
            let result = c
                .library
                .borrow_mut()
                .set_filters(dialog.get_draft().as_str());
            match result {
                Ok(()) => {
                    ui.close_dialog(DialogPage::LibraryFilter);
                    c.publish_library();
                }
                Err(error) => dialog.set_error(error.into()),
            }
        });
        let weak = ui.as_weak();
        dialog.on_dismiss(move || {
            if let Some(ui) = weak.upgrade() {
                ui.close_dialog(DialogPage::LibraryFilter);
            }
        });
    }
}
