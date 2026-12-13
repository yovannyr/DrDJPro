use super::{set_planning::Lane, *};
use crate::library::import_review::{inspect_catalog, ImportFinding, MatchKind};
use crate::{DialogPage, DuplicateScanDialog, DuplicateScanRow};

struct Report {
    findings: Vec<ImportFinding>,
    by_kind: [Vec<usize>; 3],
}

struct ReportView {
    report: Rc<Report>,
    kind: Option<usize>,
}

// Slint asks for visible rows only. Native paths and evidence stay in the report
// until a row is displayed, even for catalogs where every file has a counterpart.
impl Model for ReportView {
    type Data = DuplicateScanRow;
    fn row_count(&self) -> usize {
        self.kind
            .map_or(self.report.findings.len(), |k| self.report.by_kind[k].len())
    }
    fn row_data(&self, index: usize) -> Option<Self::Data> {
        let index = match self.kind {
            Some(k) => *self.report.by_kind[k].get(index)?,
            None => index,
        };
        let row = self.report.findings.get(index)?;
        Some(DuplicateScanRow {
            path: row.path.to_string_lossy().as_ref().into(),
            reference: row
                .reference
                .as_ref()
                .map_or_else(Default::default, |p| p.to_string_lossy().as_ref().into()),
            kind: match row.kind {
                MatchKind::Exact => "Exact copy",
                MatchKind::Variant => "Possible edit",
                MatchKind::Unchecked => "Not checked",
            }
            .into(),
            detail: row.detail.as_str().into(),
        })
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[derive(Default)]
pub(super) struct State {
    open: bool,
    revision: Option<u64>,
    report: Option<Rc<Report>>,
    lane: Lane<Report>,
}

impl AudioController {
    pub(super) fn wire_duplicate_scan(self: &Rc<Self>, ui: &AppWindow) {
        let dialog = ui.global::<DuplicateScanDialog>();
        let weak = Rc::downgrade(self);
        dialog.on_scan(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if !c.storage_ready.get() {
                return;
            }
            let catalog = c.library.borrow().import_catalog();
            let mut state = c.duplicate_scan.borrow_mut();
            if !state.open {
                state.open = true;
                ui.open_dialog(DialogPage::DuplicateScan);
            }
            state.revision = Some(catalog.revision);
            state.report = None;
            state.lane.submit(Box::new(move |cancel| {
                let findings = inspect_catalog(&catalog, cancel)?;
                let mut report = Report {
                    findings,
                    by_kind: Default::default(),
                };
                for (i, row) in report.findings.iter().enumerate() {
                    cancel.check()?;
                    let k = match row.kind {
                        MatchKind::Exact => 0,
                        MatchKind::Variant => 1,
                        MatchKind::Unchecked => 2,
                    };
                    report.by_kind[k].push(i);
                }
                Ok(report)
            }));
            let dialog = ui.global::<DuplicateScanDialog>();
            dialog.set_rows(Default::default());
            dialog.set_complete(false);
            dialog.set_filter(0);
            dialog.set_busy(true);
            dialog.set_status("Checking library files…".into());
        });
        let weak = Rc::downgrade(self);
        dialog.on_filter_changed(move |filter| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let state = c.duplicate_scan.borrow();
            if let Some(report) = &state.report {
                let kind = match filter {
                    0 => None,
                    1..=3 => Some((filter - 1) as usize),
                    _ => return,
                };
                let dialog = ui.global::<DuplicateScanDialog>();
                dialog.set_filter(filter);
                dialog.set_rows(
                    Rc::new(ReportView {
                        report: Rc::clone(report),
                        kind,
                    })
                    .into(),
                );
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.close_duplicate_scan();
            }
        });
    }

    pub(super) fn close_duplicate_scan(&self) {
        let mut state = self.duplicate_scan.borrow_mut();
        if !state.open {
            return;
        }
        state.open = false;
        state.report = None;
        state.revision = None;
        state.lane.cancel();
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<DuplicateScanDialog>()
                .set_rows(Default::default());
            ui.close_dialog(DialogPage::DuplicateScan);
        }
    }

    pub(super) fn poll_duplicate_scan(&self) {
        let mut state = self.duplicate_scan.borrow_mut();
        if !state.open {
            let _ = state.lane.poll();
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let dialog = ui.global::<DuplicateScanDialog>();
        if state
            .revision
            .is_some_and(|r| r != self.library.borrow().import_catalog().revision)
        {
            state.lane.cancel();
            state.revision = None;
            state.report = None;
            dialog.set_busy(false);
            dialog.set_complete(false);
            dialog.set_rows(Default::default());
            dialog.set_status("Library changed. Run the duplicate scan again.".into());
        }
        let Some(result) = state.lane.poll() else {
            return;
        };
        dialog.set_busy(false);
        match result {
            Ok(report) => {
                dialog.set_status(Default::default());
                dialog.set_exact(report.by_kind[0].len() as i32);
                dialog.set_variants(report.by_kind[1].len() as i32);
                dialog.set_unchecked(report.by_kind[2].len() as i32);
                dialog.set_complete(true);
                let report = Rc::new(report);
                state.report = Some(Rc::clone(&report));
                dialog.set_rows(Rc::new(ReportView { report, kind: None }).into());
            }
            Err(error) => dialog.set_status(error.into()),
        }
    }
}
