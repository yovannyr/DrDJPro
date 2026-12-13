use super::*;
use drdjpro_ui_spike::{compare_catalog_pair, PairFeatures};

impl State {
    pub(super) fn clear_comparison(&mut self) {
        self.comparison.cancel();
        if let Some(session) = &self.session {
            session.view.planning_dialog().set_pair_finished(false);
            session
                .view
                .planning_dialog()
                .set_pair_result(Default::default());
        }
    }
}

impl AudioController {
    pub(super) fn wire_comparison(self: &Rc<Self>, view: &AppWindow) {
        let weak = Rc::downgrade(self);
        view.planning_dialog().on_compare_pair(move || {
            if let Some(c) = weak.upgrade() {
                c.compare_pair();
            }
        });
    }

    fn compare_pair(&self) {
        self.poll_set_planning();
        let mut state = self.set_planning.borrow_mut();
        state.clear_comparison();
        let Some(s) = &state.session else { return };
        let panel = s.view.planning_dialog();
        let (Some(a), Some(b)) = (&s.anchor, &s.destination) else {
            panel.set_pair_result("Choose both A and C.".into());
            return;
        };
        if a.id == b.id {
            panel.set_pair_result("Choose two different tracks.".into());
            return;
        }
        panel.set_pair_key_relation(crate::KeyRelationView::between_keys(a.key, b.key));
        let library = self.library.borrow();
        let snapshot = |pin: &PlanningTrack| {
            let track = library
                .track_by_id(pin.id)
                .filter(|t| t.available && t.path == pin.path)?;
            let energy = track
                .metadata
                .music_labels
                .energy()
                .or_else(|| track.estimated_energy());
            Some((
                track.path.clone(),
                PairFeatures {
                    bpm: pin.bpm,
                    key: pin.key.map(|k| k.to_string()),
                    energy: energy
                        .filter(|e| (1..=10).contains(e))
                        .map(|e| f64::from(e - 1) / 9.0),
                    genre: None,
                },
            ))
        };
        let (Some((ap, mut a)), Some((bp, mut b))) = (snapshot(a), snapshot(b)) else {
            panel.set_pair_result("A selected recording is unavailable.".into());
            return;
        };
        panel.set_pair_result("Comparing…".into());
        state.comparison.submit(Box::new(move |cancel| {
            a.genre = crate::track_metadata::genre(&ap, cancel)?;
            b.genre = crate::track_metadata::genre(&bp, cancel)?;
            let scores = compare_catalog_pair(&a, &b);
            let percent = |value: Option<f64>| {
                value
                    .map(|v| format!("{:.0}%", 100. * v))
                    .unwrap_or_else(|| "unavailable".into())
            };
            let known = [scores.bpm, scores.key, scores.energy, scores.genre]
                .iter()
                .flatten()
                .count();
            let limit = if scores.exceeds_tempo_limit {
                " · Outside the Auto-Mix tempo limit"
            } else {
                ""
            };
            Ok(format!(
                "Compatibility {} ({known}/4) · BPM {} · Auto-Mix Key {} · Energy {} · Genre {}{limit}",
                percent(scores.overall),
                percent(scores.bpm),
                percent(scores.key),
                percent(scores.energy),
                percent(scores.genre)
            ))
        }));
    }
}
