use super::*;
use slint::{DataTransfer, Model, SharedString};

struct RowDrag {
    session: Rc<()>,
    source: i32,
    rows: ModelRc<SharedString>,
}

impl AudioController {
    pub(super) fn wire_row_drag(self: &Rc<Self>, view: &AppWindow) {
        let session = Rc::new(());
        let origin = Rc::clone(&session);
        let panel = view.planning_dialog();
        panel.on_mix_drag(move |source, rows| {
            let mut data = DataTransfer::default();
            data.set_user_data(Rc::new(RowDrag {
                session: Rc::clone(&origin),
                source,
                rows,
            }));
            data
        });
        panel.on_mix_drop_source(move |data, target, rows| {
            let Some(drag) = data.user_data().and_then(|d| d.downcast::<RowDrag>().ok()) else {
                return -1;
            };
            if !Rc::ptr_eq(&session, &drag.session)
                || drag.source == target
                || drag.source as usize >= rows.row_count()
                || target as usize >= rows.row_count()
                || !drag.rows.iter().eq(rows.iter())
            {
                return -1;
            }
            drag.source
        });
    }
}
