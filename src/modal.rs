//! Modal editor order for one application window.
use crate::{AppWindow, DialogPage};
use slint::{ComponentHandle, Model, VecModel};
use std::rc::Rc;

impl AppWindow {
    /// Capture the native owner on the GUI thread before sending the picker to a worker.
    pub fn file_dialog(&self) -> rfd::FileDialog {
        rfd::FileDialog::new().set_parent(&self.window().window_handle())
    }

    pub fn planning_dialog(&self) -> crate::PlanningDialog<'_> {
        self.global()
    }

    pub fn scene_dialog(&self) -> crate::SceneDialog<'_> {
        self.global()
    }

    pub fn crate_order_dialog(&self) -> crate::CrateOrderDialog<'_> {
        self.global()
    }

    pub fn hook_dialog(&self) -> crate::HookDialog<'_> {
        self.global()
    }

    pub fn hook_practice_dialog(&self) -> crate::HookPracticeDialog<'_> {
        self.global()
    }

    pub fn pad_pattern_dialog(&self) -> crate::PadPatternDialog<'_> {
        self.global()
    }

    pub fn passage_dialog(&self) -> crate::PassageDialog<'_> {
        self.global()
    }

    pub fn package_dialog(&self) -> crate::PackageDialog<'_> {
        self.global()
    }

    pub fn sampler_tools_dialog(&self) -> crate::SamplerToolsDialog<'_> {
        self.global()
    }

    pub fn timeline_dialog(&self) -> crate::TimelineDialog<'_> {
        self.global()
    }

    pub fn source_monitor_dialog(&self) -> crate::SourceMonitorDialog<'_> {
        self.global()
    }

    pub fn itunes_dialog(&self) -> crate::ItunesDialog<'_> {
        self.global()
    }

    pub fn crash_reports_dialog(&self) -> crate::CrashReportsDialog<'_> {
        self.global()
    }

    pub fn dvs_license_dialog(&self) -> crate::DvsLicenseDialog<'_> {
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
