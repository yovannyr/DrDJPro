use super::*;

fn phrase_cuts(starts_ms: &[u64], rate: u32, frames: usize) -> Result<Option<Vec<usize>>, String> {
    let mut cuts = vec![0, frames];
    cuts.extend(starts_ms.iter().filter_map(|&ms| {
        let frame = (u128::from(ms) * u128::from(rate) + 500) / 1000;
        (frame > 0 && frame < frames as u128).then_some(frame as usize)
    }));
    cuts.sort_unstable();
    cuts.dedup();
    if cuts.len() > remix::MAX_SLICES + 1 {
        return Err("Too many phrase boundaries. Choose another slice mode.".into());
    }
    Ok((cuts.len() > 2).then_some(cuts))
}

// Preserve any unclassified lead-in or gap as its own slice. Project::apply_cuts
// validates the complete arrangement before replacing a previous edit.
fn section_cuts(
    project: &mut Project,
    sections: &[crate::track_structure::Section],
) -> Result<(), String> {
    if sections.is_empty() {
        return Err("No active section.".into());
    }
    let rate = project.source.rate;
    let frames = project.source.frames;
    let duration = frames as u128 * 1000 / u128::from(rate);
    let frame = |ms| crate::looping::frame_at(Duration::from_millis(ms), rate);
    let mut cuts = vec![0, frames];
    let mut labels = BTreeMap::new();
    for section in sections {
        let start = frame(section.start);
        let end = if u128::from(section.end) == duration {
            frames
        } else {
            frame(section.end)
        };
        if start >= end || end > frames {
            return Err("Invalid remix slice boundaries.".into());
        }
        cuts.extend([start, end]);
        labels.insert(start, section);
    }
    cuts.sort_unstable();
    cuts.dedup();
    project.apply_cuts(&cuts)?;
    for slice in &mut project.slices {
        if let Some(section) = labels.get(&slice.start) {
            let kind = crate::track_structure::KINDS
                .iter()
                .position(|&kind| kind == section.kind.as_str())
                .unwrap_or_default();
            slice.tint = (1 + kind % 7) as u8;
            project
                .labels
                .insert(slice.id, section.label.trim().chars().take(48).collect());
        }
    }
    Ok(())
}

fn next_id(p: &Project) -> Result<u32, String> {
    p.slices
        .iter()
        .map(|s| s.id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .filter(|id| *id <= i32::MAX as u32)
        .ok_or_else(|| "Slice ID limit reached.".into())
}
pub(super) fn move_before(e: &mut Editor, from: u32, to: u32) {
    if !e.selected.contains(&from) {
        e.selected.clear();
        e.selected.insert(from);
    }
    if e.selected.contains(&to) {
        return;
    }
    let rows = &mut e.project.slices;
    let moved: Vec<_> = rows
        .iter()
        .filter(|s| e.selected.contains(&s.id))
        .copied()
        .collect();
    rows.retain(|s| !e.selected.contains(&s.id));
    let at = rows.iter().position(|s| s.id == to).unwrap_or(rows.len());
    rows.splice(at..at, moved);
}
fn edit_rows(e: &mut Editor, action: i32) -> Result<(), String> {
    if e.selected.is_empty() {
        return Err("Select one or more slices.".into());
    }
    let rows = &mut e.project.slices;
    match action {
        3 => {
            if rows.len() + e.selected.len() > remix::MAX_SLICES {
                return Err("Slice limit reached.".into());
            }
            let mut id = rows.iter().map(|s| s.id).max().unwrap_or(0);
            if u64::from(id) + e.selected.len() as u64 > i32::MAX as u64 {
                return Err("Slice ID limit reached.".into());
            }
            let mut out = Vec::with_capacity(rows.len() + e.selected.len());
            let mut cloned = BTreeSet::new();
            for &s in rows.iter() {
                out.push(s);
                if e.selected.contains(&s.id) {
                    id += 1;
                    out.push(Slice { id, ..s });
                    if let Some(name) = e.project.labels.get(&s.id).cloned() {
                        e.project.labels.insert(id, name);
                    }
                    cloned.insert(id);
                }
            }
            *rows = out;
            e.selected = cloned;
        }
        4 => {
            let indices: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(_, s)| e.selected.contains(&s.id))
                .map(|(i, _)| i)
                .collect();
            if indices.len() < 2
                || indices.windows(2).any(|p| {
                    p[1] != p[0] + 1
                        || rows[p[0]].end != rows[p[1]].start
                        || rows[p[0]].fx != rows[p[1]].fx
                        || rows[p[0]].gain != rows[p[1]].gain
                        || rows[p[0]].fx.reverse
                })
            {
                return Err(
                    "Merge adjacent source slices in order with identical forward effects.".into(),
                );
            }
            let first = indices[0];
            let last = *indices.last().unwrap_or(&first);
            rows[first].end = rows[last].end;
            for removed in rows.drain(first + 1..=last) {
                e.project.labels.remove(&removed.id);
            }
            e.selected.clear();
            e.selected.insert(rows[first].id);
        }
        5 => {
            if rows.len() == e.selected.len() {
                return Err("Keep at least one slice.".into());
            }
            rows.retain(|s| !e.selected.contains(&s.id));
            e.project.labels.retain(|id, _| !e.selected.contains(id));
            e.selected.clear();
        }
        6 => {
            for i in 1..rows.len() {
                if e.selected.contains(&rows[i].id) && !e.selected.contains(&rows[i - 1].id) {
                    rows.swap(i - 1, i);
                }
            }
        }
        7 => {
            for i in (0..rows.len().saturating_sub(1)).rev() {
                if e.selected.contains(&rows[i].id) && !e.selected.contains(&rows[i + 1].id) {
                    rows.swap(i, i + 1);
                }
            }
        }
        _ => return Err("Unknown remix edit.".into()),
    }
    Ok(())
}
impl AudioController {
    pub(super) fn remix_action(&self, action: i32) -> Result<(), String> {
        let ui = self.ui.upgrade().ok_or("Window closed")?;
        let d = ui.global::<RemixDialog>();
        let mut state = self.remix.borrow_mut();
        if action == 2 && !state.editor.as_ref().is_some_and(|e| e.take.is_some()) {
            self.engine.borrow().remix_stop();
            if let Some(e) = state.editor.as_mut() {
                e.position = None;
            }
            state.playhead = None;
            d.set_cursor(-1.);
            d.set_progress(-1.);
            d.set_playing(0);
            return Ok(());
        }
        if state.pending.is_some() {
            return Err("Wait for the remix file operation.".into());
        }
        let e = state
            .editor
            .as_mut()
            .ok_or("Load a track on the source deck.")?;
        let action = if action == 2 { 9 } else { action };
        if e.take.is_some() && !matches!(action, 8 | 9 | 19 | 21 | 22) {
            return Err("Finish the remix take first.".into());
        }
        let engine = self.engine.borrow();
        if !engine.remix_matches(e.deck, &e.source) && !(action == 9 && e.take.is_some()) {
            return Err("Remix source changed.".into());
        }
        match action {
            0 => {
                if d.get_mode() == 3 {
                    if e.project.slices.len() >= remix::MAX_SLICES {
                        return Err("Slice limit reached.".into());
                    }
                    let frame = d
                        .get_marker()
                        .trim()
                        .parse::<usize>()
                        .map_err(|_| "Enter the exact source frame for this cut.")?;
                    let inside = |s: &&Slice| s.start < frame && frame < s.end;
                    let first = e
                        .project
                        .slices
                        .iter()
                        .filter(inside)
                        .find(|s| e.selected.contains(&s.id))
                        .or_else(|| e.project.slices.iter().find(inside))
                        .copied()
                        .ok_or("The cut must lie inside a slice.")?;
                    let id = next_id(&e.project)?;
                    let pos = e
                        .project
                        .slices
                        .iter()
                        .position(|s| s.id == first.id)
                        .ok_or("Slice is unavailable.")?;
                    if let Some(label) = e.project.labels.get(&first.id).cloned() {
                        e.project.labels.insert(id, label);
                    }
                    e.project.slices[pos].end = frame;
                    e.project.slices.insert(
                        pos + 1,
                        Slice {
                            id,
                            start: frame,
                            ..first
                        },
                    );
                } else if d.get_mode() == 4 {
                    self.refresh_phrase_guide(&ui, e.deck, &engine.snapshot(e.deck));
                    let sections = self.track_sections(e.deck);
                    section_cuts(&mut e.project, &sections)?;
                    d.set_status("Sliced at section boundaries.".into());
                } else {
                    let snap = engine.snapshot(e.deck);
                    let source = &e.source.identity;
                    let phrases = d.get_mode() == 2;
                    let detected = if phrases {
                        let starts = self.remix_phrase_starts(&ui, e.deck, &snap);
                        phrase_cuts(&starts, source.rate, source.frames)?
                    } else {
                        None
                    };
                    let (cuts, status) = if let Some(cuts) = detected {
                        (cuts, "Sliced at detected phrase boundaries.".to_string())
                    } else {
                        let grid = snap.grid.ok_or(if phrases {
                            "No phrase markers. Set a beatgrid to use the bar fallback."
                        } else {
                            "Set a beatgrid on this deck before automatic slicing."
                        })?;
                        let step = if phrases {
                            [16, 32][d.get_interval().clamp(0, 1) as usize]
                        } else {
                            [4, 8, 16][d.get_interval().clamp(0, 2) as usize]
                        };
                        let cuts = grid.remix_cuts(
                            d.get_mode() != 0,
                            step,
                            source.rate,
                            source.frames,
                            remix::MAX_SLICES,
                        )?;
                        let status = if phrases {
                            format!("No phrase markers. Used an approximate {step}-bar grid.")
                        } else {
                            String::new()
                        };
                        (cuts, status)
                    };
                    e.project.apply_cuts(&cuts)?;
                    d.set_status(status.into());
                }
                e.selected.clear();
                engine.remix_stop();
                e.position = None;
                state.generation = state.generation.wrapping_add(1);
            }
            1 => {
                let program = if d.get_repeat() {
                    Program::Loop(&e.project.slices)
                } else {
                    Program::Sequence(&e.project.slices)
                };
                e.position = Some(engine.remix_play(e.source.clone(), program)?);
                e.playback = Playback::Arrangement;
            }
            3..=7 => {
                edit_rows(e, action)?;
                engine.remix_stop();
                e.position = None;
                state.generation = state.generation.wrapping_add(1);
            }
            8 | 19 => {
                let fx = if action == 19 {
                    Fx::default()
                } else {
                    Fx {
                        reverse: d.get_reverse(),
                        pitch: d.get_pitch().clamp(-12, 12) as i8,
                        delay: d.get_delay().clamp(0, 100) as u8,
                        reverb: d.get_reverb().clamp(0, 100) as u8,
                        filter: d.get_filter().clamp(0, 100) as u8,
                        wet: d.get_wet().clamp(0, 100) as u8,
                        bypass: d.get_bypass(),
                    }
                };
                performance::apply_fx(
                    e,
                    fx,
                    (action == 8).then(|| d.get_gain().clamp(0, 200) as u16),
                )?;
                if matches!(e.playback, Playback::Arrangement) {
                    engine.remix_stop();
                    e.position = None;
                }
            }
            20 => performance::apply_details(e, &d)?,
            21 => e.selected = e.project.slices.iter().map(|s| s.id).collect(),
            22 => e.selected.clear(),
            9 => {
                if let Some(capture) = e.take.take() {
                    engine.remix_stop();
                    e.position = None;
                    let end = engine.rendered_frames().saturating_sub(capture.start);
                    let take = capture.finish(end);
                    if take.triggers.is_empty() {
                        drop(engine);
                        drop(state);
                        self.refresh_remix();
                        return Err("No slice triggers were rendered during this take.".into());
                    }
                    if end > u64::from(take.rate) * 86400 {
                        drop(engine);
                        drop(state);
                        self.refresh_remix();
                        return Err("Remix take exceeds 24 hours.".into());
                    }
                    e.project.take = Some(take);
                    drop(engine);
                    drop(state);
                    self.refresh_remix();
                    return self.remix_file(18);
                } else {
                    engine.remix_stop();
                    e.position = None;
                    e.take = Some(Capture {
                        started_at: chrono::Utc::now().timestamp(),
                        changes: 0,
                        start: engine.rendered_frames(),
                        rate: engine.output_rate(),
                        receipts: Vec::new(),
                    });
                }
            }
            10 => {
                let take = e.project.take.as_ref().ok_or("No recorded take.")?;
                e.position = Some(engine.remix_play(e.source.clone(), Program::Take(take))?);
                e.playback = Playback::Take;
            }
            11 => {
                let name = remix::label(d.get_name().as_str())?;
                let existing: usize = e
                    .project
                    .patterns
                    .iter()
                    .filter(|p| p.name != name)
                    .map(|p| p.slices.len())
                    .sum();
                if existing + e.project.slices.len() > 16_384 {
                    return Err("Pattern limit reached.".into());
                }
                let created_at = e
                    .project
                    .patterns
                    .iter()
                    .find(|p| p.name == name)
                    .map(|p| p.created_at)
                    .filter(|v| *v > 0)
                    .unwrap_or_else(|| chrono::Utc::now().timestamp());
                let p = Pattern {
                    created_at,
                    description: d.get_description().trim().chars().take(256).collect(),
                    labels: e.project.labels.clone(),
                    repeat: d.get_repeat(),
                    mode: d.get_mode().clamp(0, 4) as u8,
                    interval: d
                        .get_interval()
                        .clamp(0, if d.get_mode() == 2 { 1 } else { 2 })
                        as u8,
                    name: name.clone(),
                    slices: e.project.slices.clone(),
                };
                if let Some(i) = e.project.patterns.iter().position(|p| p.name == name) {
                    e.project.patterns[i] = p;
                    d.set_pattern_index(i as i32);
                } else {
                    if e.project.patterns.len() >= 32 {
                        return Err("Pattern limit reached.".into());
                    }
                    e.project.patterns.push(p);
                    d.set_pattern_index((e.project.patterns.len() - 1) as i32);
                }
                drop(engine);
                drop(state);
                self.refresh_remix();
                return self.remix_file(18);
            }
            12 => {
                let p = e
                    .project
                    .patterns
                    .get(d.get_pattern_index() as usize)
                    .ok_or("Choose a saved pattern.")?;
                e.project.slices = p.slices.clone();
                e.project.labels = p.labels.clone();
                d.set_name(p.name.as_str().into());
                d.set_description(p.description.as_str().into());
                d.set_mode(i32::from(p.mode));
                d.set_interval(i32::from(p.interval));
                d.set_repeat(p.repeat);
                e.selected.clear();
                engine.remix_stop();
                e.position = None;
                state.generation = state.generation.wrapping_add(1);
            }
            13..=16 => {
                drop(engine);
                drop(state);
                return self.remix_file(action);
            }
            _ => return Err("Unknown remix action.".into()),
        }
        drop(engine);
        drop(state);
        self.refresh_remix();
        Ok(())
    }
}
