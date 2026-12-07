//! Modal editor order for one application window.
use crate::{AppWindow, DialogPage};
use slint::{ComponentHandle, Model, VecModel};
use std::rc::Rc;

impl AppWindow {
    pub fn planning_dialog(&self) -> crate::PlanningDialog<'_> {
        self.global()
    }

    pub fn scene_dialog(&self) -> crate::SceneDialog<'_> {
        self.global()
    }

    pub fn open_dialog(&self, page: DialogPage) {
        let stack = self.get_dialog_stack();
        if stack.iter().any(|entry| entry == page) {
            return;
        }
        if let Some(model) = stack.as_any().downcast_ref::<VecModel<DialogPage>>() {
            model.push(page);
        } else {
            self.set_dialog_stack(Rc::new(VecModel::from(vec![page])).into());
        }
    }

    pub fn close_dialog(&self, page: DialogPage) {
        let stack = self.get_dialog_stack();
        if let Some(model) = stack.as_any().downcast_ref::<VecModel<DialogPage>>() {
            if let Some(index) = model.iter().position(|entry| entry == page) {
                model.remove(index);
            }
        }
    }
}
