//! Excerpts are decoded on a replaceable worker lane. Only the existing
//! physical headphone preview bus can receive them. No deck is loaded or sought.
use super::*;

#[derive(Default)]
pub(super) struct Preview {
    lane: Lane<PreviewClip>,
    owner: Option<(std::rc::Weak<DualDeckEngine>, u64)>,
    duration: u64,
    highlight: u64,
}

fn available(c: &AudioController) -> bool {
    c.pending_device_switch.borrow().is_none() && c.engine.borrow().preview_route_available()
}

impl Preview {
    pub(super) fn stop(&mut self) {
        self.lane.cancel();
        if let Some((weak, epoch)) = self.owner.take() {
            if let Some(engine) = weak.upgrade().filter(|e| e.preview_epoch() == epoch) {
                engine.stop_tempo_preview();
            }
        }
    }

    fn poll(&mut self, c: &AudioController, p: &TrackTools<'_>) -> Result<(), String> {
        let route = available(c);
        p.set_can_preview(route);
        let engine = c.engine.borrow();
        if self.owner.as_ref().is_some_and(|(owner, epoch)| {
            !route
                || *epoch != engine.preview_epoch()
                || owner.upgrade().is_none_or(|old| !Rc::ptr_eq(&old, &engine))
        }) {
            self.stop();
        }
        if let Some(result) = self.lane.poll() {
            if let Some((_, epoch)) = self.owner.as_mut() {
                engine.play_sample_preview(&result?)?;
                *epoch = engine.preview_epoch();
            }
        }
        Ok(())
    }

    fn mark(&self, p: &TrackTools<'_>, at: u64) {
        p.set_position(format!("{:.3}", at as f64 / 1000.).into());
        p.set_marker(if self.duration == 0 {
            -1.
        } else {
            at as f32 / self.duration as f32
        });
    }
}

fn loaded_ids(c: &AudioController) -> [Option<i32>; 2] {
    let lib = c.library.borrow();
    let engine = c.engine.borrow();
    [DeckId::A, DeckId::B].map(|id| {
        engine
            .snapshot(id)
            .path
            .as_deref()
            .and_then(|path| lib.track_id_for_path(path))
    })
}

impl State {
    pub(super) fn select(&mut self, c: &AudioController, p: &TrackTools<'_>, id: i32) {
        self.preview.stop();
        self.selected = id;
        self.sections.clear();
        p.set_waveform(Default::default());
        p.set_highlight(Default::default());
        self.preview.duration = 0;
        self.preview.highlight = 0;
        let library = c.library.borrow();
        let track = library.track_by_id(id).filter(|t| t.available);
        p.set_has_track(track.is_some());
        if let Some(t) = track {
            p.set_title(t.display_title().into());
            self.sections = c.library_sections(t);
            let analysis = t.metadata.analysis.as_ref().filter(|a| !a.is_corrupt);
            let duration = t
                .metadata
                .duration_ms
                .filter(|&v| v > 0)
                .or_else(|| analysis.and_then(|a| a.analyzed_ms.map(u64::from)))
                .unwrap_or(0);
            self.preview.duration = duration;
            if let Some(a) = analysis {
                let bars = a
                    .waveform_overview
                    .chunks(a.waveform_overview.len().div_ceil(160).max(1))
                    .map(|w| f32::from(w.iter().copied().max().unwrap_or_default()) / 255.)
                    .collect::<Vec<_>>();
                p.set_waveform(Rc::new(VecModel::from(bars)).into());
            }
            let highlight = self
                .sections
                .iter()
                .filter(|s| s.kind != "Trim")
                .min_by_key(|s| match s.kind.as_str() {
                    "Drop" | "Chorus" => 0,
                    "Groove" | "Instrumental" => 1,
                    _ => 2,
                });
            let cue = t.hot_cues.slots().iter().flatten().next();
            let (at, caption) = if let Some(s) = highlight {
                (s.start, label(s))
            } else if let Some(cue) = cue {
                (cue.position().as_millis() as u64, cue.name().into())
            } else {
                let peak = analysis.and_then(|a| {
                    let peaks = &a.waveform_overview;
                    let (i, _) = peaks.iter().enumerate().max_by_key(|(_, peak)| **peak)?;
                    Some(duration.saturating_mul(i as u64) / peaks.len() as u64)
                });
                (peak.unwrap_or(0), native("Highlight"))
            };
            self.preview.highlight = if duration == 0 {
                at
            } else {
                at.min(duration.saturating_sub(3000))
            };
            p.set_highlight(
                format!("{caption} · {:.3} s", self.preview.highlight as f64 / 1000.).into(),
            );
        } else {
            p.set_title(Default::default());
        }
        self.preview.mark(p, self.preview.highlight);
        self.show_rules(p);
    }

    pub(super) fn listen(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
        highlight: bool,
        fraction: Option<f32>,
    ) -> Result<(), String> {
        self.preview.stop();
        if !available(c) {
            return Err("Select a separate headphone output first.".into());
        }
        let duration = self.preview.duration;
        let at = if highlight {
            self.preview.highlight
        } else if let Some(v) = fraction {
            if duration == 0 || !v.is_finite() {
                return Err("Invalid preview position.".into());
            }
            ((v.clamp(0., 1.) as f64 * duration as f64) as u64).min(duration - 1)
        } else {
            let seconds = p
                .get_position()
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && (0.0..604800.).contains(x))
                .ok_or("Invalid preview position.")?;
            (seconds * 1000.).round() as u64
        };
        if duration > 0 && at >= duration {
            return Err("Invalid preview position.".into());
        }
        let path = c
            .library
            .borrow()
            .track_by_id(self.selected)
            .filter(|t| t.available)
            .map(|t| t.path.clone())
            .ok_or("File missing")?;
        let engine = c.engine.borrow();
        engine.stop_tempo_preview();
        self.preview.owner = Some((Rc::downgrade(&engine), engine.preview_epoch()));
        self.preview.mark(p, at);
        self.preview.lane.submit(Box::new(move |cancel| {
            PreviewClip::open_sample(&path, Duration::from_millis(at), cancel)
        }));
        Ok(())
    }

    fn show_hits(&mut self, p: &TrackTools<'_>, hits: Vec<(i32, String)>) {
        self.hits = hits.iter().map(|(id, _)| *id).collect();
        p.set_results(strings(hits.into_iter().map(|(_, text)| text)));
    }

    pub(super) fn reset_results(&mut self, c: &AudioController, p: &TrackTools<'_>) {
        self.ranking.cancel();
        self.anchor = None;
        p.set_anchor(native("Library").into());
        let Some(ui) = c.ui.upgrade() else { return };
        let rows = ui.get_library_rows();
        let library = c.library.borrow();
        let hits = rows
            .as_any()
            .downcast_ref::<LibraryRows>()
            .into_iter()
            .flat_map(|model| model.rows.iter())
            .filter_map(|&id| library.track_by_id(id))
            .filter(|t| t.available)
            .map(|t| (t.id, t.display_title().into()))
            .collect();
        self.show_hits(p, hits);
    }

    pub(super) fn rank(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
        mode: i32,
    ) -> Result<(), String> {
        self.reset_results(c, p);
        if mode < 0 {
            self.select(c, p, c.library.borrow().selected_id());
            return Ok(());
        }
        let loaded = if mode == 0 { [None; 2] } else { loaded_ids(c) };
        let source = if mode == 0 {
            self.selected
        } else {
            loaded
                .get(mode as usize - 1)
                .copied()
                .flatten()
                .ok_or("Choose a deck with a library track.")?
        };
        let library = c.library.borrow();
        let track = library
            .track_by_id(source)
            .filter(|t| t.available)
            .ok_or("Choose a deck with a library track.")?;
        p.set_anchor(track.display_title().into());
        self.show_hits(p, vec![]);
        self.anchor = (mode != 0).then_some(loaded);
        self.ranking
            .submit(c.local_track_matches(source, mode == 0, loaded));
        p.set_status("Finding recommendations…".into());
        Ok(())
    }

    pub(super) fn pick(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
        index: i32,
    ) -> Result<(), String> {
        let id = *self.hits.get(index as usize).ok_or("File missing")?;
        self.select(c, p, id);
        Ok(())
    }

    pub(super) fn poll_browser(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
    ) -> Result<(), String> {
        let lib = c.library.borrow();
        let key = (
            lib.selected_id(),
            lib.revision(),
            lib.analysis_revision(),
            c.saved_structure_revision(),
        );
        if self.library_key != Some(key) {
            let changed = self.library_key.is_none_or(|prev| prev.0 != key.0);
            self.library_key = Some(key);
            if changed && self.draft.is_none() && self.proposal.is_none() && self.batch.is_none() {
                self.preset = self.catalog.assignments.get(&key.0).cloned();
                self.show_presets(p);
            }
            self.select(c, p, if changed { key.0 } else { self.selected });
            self.reset_results(c, p);
        }
        if self.anchor.is_some_and(|loaded| loaded != loaded_ids(c)) {
            self.reset_results(c, p);
            p.set_status("Choose a deck with a library track.".into());
        }
        if let Some(result) = self.ranking.poll() {
            let hits = result?;
            p.set_status(if hits.is_empty() {
                "No matches".into()
            } else {
                Default::default()
            });
            self.show_hits(p, hits);
        }
        self.preview.poll(c, p)
    }
}
