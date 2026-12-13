//! Adapt a small history page for the UI. Never synthesize missing audience data.
use crate::{broadcast::catalog, AppWindow, BroadcastHistory, BroadcastSessionRow};
use slint::{ComponentHandle, VecModel};
use std::rc::Rc;

pub(super) fn reset(ui: &AppWindow) {
    show(ui, catalog::History::default());
}

pub(super) fn show(ui: &AppWindow, page: catalog::History) {
    let panel = ui.global::<BroadcastHistory>();
    let end = page.offset + page.rows.len();
    let page_label = if page.total == 0 {
        String::new()
    } else {
        format!("{}–{} / {}", page.offset + 1, end, page.total)
    };
    let live = page.rows.iter().filter(|row| !row.rehearsal);
    let max_peak = live
        .clone()
        .filter_map(|row| row.peak)
        .max()
        .unwrap_or(0)
        .max(1);
    let max_rate = live.map(|row| row.bitrate).max().unwrap_or(0).max(1);
    let rows = page
        .rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let secs = row.elapsed;
            let duration = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
            BroadcastSessionRow {
                row_index: index as i32,
                started: row.started.into(),
                ended: row.ended.into(),
                title: row.title.into(),
                description: row.description.into(),
                platform: row.platform.into(),
                elapsed: duration.into(),
                volume: format!("{:.2} MiB", row.bytes as f64 / 1048576.).into(),
                drops: row.drops.to_string().into(),
                peak: row
                    .peak
                    .map_or_else(|| "—".into(), |n| n.to_string())
                    .into(),
                average: row
                    .average
                    .map_or_else(|| "—".into(), |n| format!("{n:.1}"))
                    .into(),
                chat: row.chat.to_string().into(),
                bitrate: format!("{} kb/s", row.bitrate).into(),
                reconnect: row.reconnect.to_string().into(),
                rehearsal: row.rehearsal,
                peak_fraction: row.peak.unwrap_or_default() as f32 / max_peak as f32,
                rate_fraction: row.bitrate as f32 / max_rate as f32,
            }
        })
        .collect::<Vec<_>>();
    // Chart order follows time from left to right. Strings are shared by Slint.
    let trend = rows
        .iter()
        .rev()
        .filter(|row| !row.rehearsal)
        .cloned()
        .collect::<Vec<_>>();
    panel.set_selected(0);
    panel.set_position(page_label.into());
    panel.set_previous(if page.offset > 0 {
        i32::try_from(page.offset - 1).unwrap_or(-1)
    } else {
        -1
    });
    panel.set_next(if end < page.total {
        i32::try_from(end).unwrap_or(-1)
    } else {
        -1
    });
    panel.set_rows(Rc::new(VecModel::from(rows)).into());
    panel.set_trend(Rc::new(VecModel::from(trend)).into());
}
