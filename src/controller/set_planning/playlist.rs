use super::*;
use drdjpro_ui_spike::preparation::smart_playlist::{
    PlaylistCandidate, PlaylistCriteria, SmartPlaylistEngine,
};

use std::{cmp::Reverse, collections::BTreeMap};

pub(super) struct Preview {
    rows: Vec<String>,
    status: String,
}

impl State {
    pub(super) fn clear_playlist(&mut self, message: &str) {
        self.playlist.cancel();
        if let Some(session) = &self.session {
            let panel = session.view.planning_dialog();
            panel.set_playlist_rows(Default::default());
            panel.set_playlist_status(message.into());
        }
    }

    pub(super) fn poll_playlist(&mut self) {
        let Some(result) = self.playlist.poll() else {
            return;
        };
        let Some(session) = &self.session else { return };
        let panel = session.view.planning_dialog();
        match result {
            Ok(preview) => {
                panel.set_playlist_rows(row_model(preview.rows.into_iter()));
                panel.set_playlist_status(preview.status.into());
            }
            Err(error) => panel.set_playlist_status(error.into()),
        }
    }
}

impl AudioController {
    pub(super) fn wire_playlist(self: &Rc<Self>, view: &AppWindow) {
        let panel = view.planning_dialog();
        panel.set_playlist_rows(Default::default());
        panel.set_playlist_status(Default::default());
        let weak = Rc::downgrade(self);
        panel.on_invalidate_playlist(move || {
            if let Some(c) = weak.upgrade() {
                c.set_planning.borrow_mut().clear_playlist("");
            }
        });
        let weak = Rc::downgrade(self);
        panel.on_preview_playlist(move |min, max, limit| {
            if let Some(c) = weak.upgrade() {
                c.preview_playlist(min, max, limit);
            }
        });
    }

    fn preview_playlist(&self, min: i32, max: i32, limit: i32) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        state.clear_playlist("");
        let Some(session) = &state.session else {
            return;
        };
        let panel = session.view.planning_dialog();
        if session.crate_id <= 0 {
            panel.set_playlist_status("Choose a crate in the library first.".into());
            return;
        }
        if !(40..=240).contains(&min) || !(min..=240).contains(&max) || !(1..=100).contains(&limit)
        {
            panel.set_playlist_status(
                "Choose an ordered BPM range (40–240) and 1–100 tracks.".into(),
            );
            return;
        }
        let criteria = PlaylistCriteria {
            bpm_min: f64::from(min),
            bpm_max: f64::from(max),
            max_tracks: limit as usize,
            ..Default::default()
        };
        let catalog = self.library.borrow().planning_catalog();
        panel.set_playlist_status("Generating preview…".into());
        state.playlist.submit(Box::new(move |cancel| {
            build_preview(catalog.rows(), &criteria, cancel)
        }));
    }
}

fn build_preview<'a>(
    rows: impl Iterator<Item = crate::set_planner::PlanningRef<'a>>,
    criteria: &PlaylistCriteria,
    cancel: &Cancellation,
) -> Result<Preview, String> {
    let mut best = BTreeMap::new();
    let mut inspected = 0;
    let mut eligible = 0;
    for row in rows {
        cancel.check()?;
        if !row.in_scope {
            continue;
        }
        inspected += 1;
        if row.avoid || !row.available {
            continue;
        }
        let Some(bpm) = row.bpm else { continue };
        let track = PlaylistCandidate {
            id: row.id.to_string(),
            name: row.name.to_owned(),
            bpm,
            key: row.key.map(|key| key.to_string()).unwrap_or_default(),
            energy: row
                .energy
                .filter(|e| (1..=10).contains(e))
                .map(|e| f32::from(e - 1) / 9.0),
            duration_secs: row
                .duration_ms
                .filter(|ms| *ms > 0)
                .map(|ms| ms as f64 / 1000.),
            rating: None,
            genre: String::new(),
            moods: Vec::new(),
        };
        if let Some(score) = track.eligible_score(criteria) {
            eligible += 1;
            // Catalog IDs are unique. Non-negative score bits preserve numeric order.
            best.insert((Reverse(score.to_bits()), track.id.clone()), track);
            if best.len() > criteria.max_tracks {
                best.pop_last();
            }
        }
    }
    cancel.check()?;
    let tracks: Vec<_> = best.into_values().collect();
    let playlist = SmartPlaylistEngine::new().generate_from_candidates(
        String::new(),
        String::new(),
        criteria,
        &tracks,
    );
    cancel.check()?;
    let rows = playlist
        .track_list
        .into_iter()
        .map(|t| t.track_name)
        .collect::<Vec<_>>();
    let seconds = playlist.total_duration_secs.round() as u64;
    let duration = if playlist.duration_complete {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        "duration unavailable".into()
    };
    Ok(Preview {
        status: format!(
            "{} shown of {eligible} eligible · {duration} · {inspected} crate tracks checked.",
            rows.len()
        ),
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_visits_late_crate_members_and_reports_result_limit() {
        let rows = (1..=1_005).map(|id| crate::set_planner::PlanningRef {
            id,
            name: if id == 1_003 { "late first" } else { "another" },
            path: std::path::Path::new("source.wav"),
            bpm: Some(if id > 1_002 { 120. } else { 80. }),
            duration_ms: None,
            energy: None,
            key: None,
            entry: None,
            exit: None,
            entry_bpm: None,
            exit_bpm: None,
            avoid: false,
            available: true,
            in_scope: true,
        });
        let criteria = PlaylistCriteria {
            max_tracks: 1,
            ..Default::default()
        };
        let p = build_preview(rows.clone(), &criteria, &Cancellation::default()).unwrap();
        assert_eq!(p.rows, ["late first"]);
        assert!(
            p.status.contains("1 shown of 3 eligible")
                && p.status.contains("1005 crate tracks checked")
        );
        assert!(p.status.contains("duration unavailable"));
        let token = Cancellation::default();
        token.request();
        assert!(build_preview(rows, &criteria, &token).is_err());
    }
}
