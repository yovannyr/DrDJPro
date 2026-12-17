use super::*;
use crate::{
    library_store::track_structure::{Action, Overrides, Reply},
    track_structure::{self, Edit, Section, KINDS},
};

#[derive(Default)]
pub(super) struct Structure {
    id: Option<String>,
    pub(super) audio: Option<[u8; 32]>,
    pub(super) detected: Vec<Section>,
    pub(super) list: Vec<Section>,
    pub(super) redraw: bool,
    pub(super) section_view: bool,
    conflict: bool,
}

impl Structure {
    pub(super) fn changed_audio(&self, edits: &Overrides) -> bool {
        self.id
            .as_ref()
            .and_then(|id| edits.get(id))
            .and_then(|e| e.audio)
            .is_some_and(|saved| Some(saved) != self.audio)
    }

    pub(super) fn for_path(path: Option<&Path>) -> Self {
        Self {
            id: path.map(track_structure::identity),
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub(super) struct Editor {
    pub(super) edits: Overrides,
    generation: Option<u64>,
    io: Option<Receiver<Result<Reply, String>>>,
    loaded: bool,
    revision: u64,
    load_failed: bool,
    selection: Option<(usize, u64, usize)>,
    playhead_bar: Option<(usize, u64, usize, i32)>,
}

impl Editor {
    pub(super) fn reopen(&mut self) {
        self.load_failed = false;
        self.selection = None;
    }
}

pub(super) fn color(kind: &str) -> [u8; 3] {
    match kind {
        "Intro" => rgb(PhraseType::Intro),
        "Outro" => rgb(PhraseType::Outro),
        "Drop" => rgb(PhraseType::Drop),
        "Verse" => rgb(PhraseType::Verse),
        "Bridge" => rgb(PhraseType::Bridge),
        "Chorus" => rgb(PhraseType::Chorus),
        "Buildup" => rgb(PhraseType::Buildup),
        "Break" => rgb(PhraseType::Break),
        "Breakdown" => [68, 61, 166],
        "Groove" => [16, 149, 122],
        "Instrumental" => [126, 112, 62],
        "PreChorus" => [181, 75, 135],
        "PostChorus" => [169, 79, 63],
        "Trim" => [47, 49, 53],
        _ => rgb(PhraseType::Custom),
    }
}

// Structure groups supporting phrase evidence, retaining irregular lengths.
// Labels without enough evidence stay editable instead of forcing a genre.
pub(super) fn detect(map: &Map) -> Vec<Section> {
    let mut list: Vec<Section> = Vec::new();
    for (i, p) in map.phrases.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|j| map.phrases.get(j));
        let next = map.phrases.get(i + 1);
        let kind = match p.kind {
            PhraseType::Break if p.bars > 4 && p.energy < 0.4 => "Breakdown",
            PhraseType::Break => "Break",
            PhraseType::Custom
                if next.is_some_and(|n| n.kind == PhraseType::Chorus)
                    && prev.is_some_and(|n| n.kind == PhraseType::Verse) =>
            {
                "PreChorus"
            }
            PhraseType::Custom
                if prev.is_some_and(|n| n.kind == PhraseType::Chorus) && next.is_some() =>
            {
                "PostChorus"
            }
            PhraseType::Custom if p.energy > 0.45 && p.bars >= 4 => "Groove",
            PhraseType::Custom => "Unknown",
            _ => label(p.kind),
        };
        if let Some(last) = list
            .last_mut()
            .filter(|s| s.kind == kind && s.end == p.start && kind != "Unknown")
        {
            last.end = p.end;
        } else {
            list.push(Section::new(p.start, p.end, kind));
        }
    }
    // Silence is evidence only at a track edge. Never crop the source or move a cue.
    let bins = map.waveform.len() as u64;
    let active = |v: &f32| *v > 0.002;
    if let (Some(first), Some(last)) = (
        map.waveform.iter().position(active),
        map.waveform.iter().rposition(active),
    ) {
        let lo = first as u64 * map.duration / bins;
        let hi = ((last as u64 + 1) * map.duration).div_ceil(bins);
        if lo >= 250 {
            list.retain(|s| s.end > lo);
            if let Some(s) = list.first_mut() {
                s.start = s.start.max(lo);
            }
            list.insert(0, Section::new(0, lo, "Trim"));
        }
        if map.duration.saturating_sub(hi) >= 250 {
            list.retain(|s| s.start < hi);
            if let Some(s) = list.last_mut() {
                s.end = s.end.min(hi);
            }
            list.push(Section::new(hi, map.duration, "Trim"));
        }
    }
    for s in &mut list {
        s.project(map.grid);
    }
    list
}

pub(super) fn project(deck: &mut Deck, edits: &Overrides) {
    let Some(map) = &deck.map else { return };
    let s = &mut deck.structure;
    let stored = s.id.as_ref().and_then(|id| edits.get(id));
    let manual = stored
        .filter(|_| !s.changed_audio(edits))
        .and_then(|m| m.projected(map.grid, map.duration));
    s.conflict = stored.is_some() && manual.is_none();
    s.list = manual.unwrap_or_else(|| s.detected.clone());
    s.redraw = true;
    deck.epoch = deck.epoch.wrapping_add(1);
    deck.last_live = None;
}

fn deck_id(index: usize) -> DeckId {
    if index == 0 {
        DeckId::A
    } else {
        DeckId::B
    }
}

impl AudioController {
    pub(in crate::controller) fn saved_structure_revision(&self) -> u64 {
        self.phrase_guide.borrow().editor.revision
    }

    pub(in crate::controller) fn track_section_revision(&self, id: DeckId) -> u64 {
        self.phrase_guide.borrow().decks[Self::grid_index(id)].epoch
    }

    pub(in crate::controller) fn track_sections(&self, id: DeckId) -> Vec<Section> {
        let state = self.phrase_guide.borrow();
        let deck = &state.decks[Self::grid_index(id)];
        let snap = self.engine.borrow().snapshot(id);
        if deck.last_live_grid != snap.grid
            || !deck
                .last_path
                .as_ref()
                .zip(snap.path.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
        {
            return vec![];
        }
        deck.structure.list.clone()
    }

    pub(in crate::controller) fn library_sections(
        &self,
        track: &crate::library::Track,
    ) -> Vec<Section> {
        let a = track.metadata.analysis.as_ref().filter(|a| !a.is_corrupt);
        let Some(grid) = track.grid.or_else(|| a.and_then(analysis::stored_grid)) else {
            return vec![];
        };
        let duration = track
            .metadata
            .duration_ms
            .filter(|_| track.metadata.duration_exact)
            .or_else(|| a.and_then(|a| a.analyzed_ms.map(u64::from)));
        let Some(duration) = duration else {
            return vec![];
        };
        let state = self.phrase_guide.borrow();
        if !state.editor.edits.is_empty() {
            let id = track_structure::identity(&track.path);
            if state.decks.iter().any(|d| {
                d.structure.id.as_ref() == Some(&id)
                    && d.structure.changed_audio(&state.editor.edits)
            }) {
                return vec![];
            }
            if let Some(manual) = state
                .editor
                .edits
                .get(&id)
                .and_then(|edit| edit.projected(grid, duration))
            {
                return manual;
            }
        }
        drop(state);
        let Some(a) = a else { return vec![] };
        if a.analyzed_ms
            .is_some_and(|ms| u64::from(ms).abs_diff(duration) > 1)
        {
            return vec![];
        }
        let input = Input {
            duration,
            grid,
            measured: a.analyzed_ms.map(u64::from).unwrap_or(duration),
            peaks: a.waveform_overview.clone(),
            boundaries: a.phrase_boundaries_ms.clone(),
        };
        analysis::analyze(input, &crate::cancellation::Cancellation::default())
            .map(|m| detect(&m))
            .unwrap_or_default()
    }

    pub(super) fn wire_structure_editor(self: &Rc<Self>, panel: &PhraseGuide<'_>) {
        let weak = Rc::downgrade(self);
        panel.on_structure_action(move |op| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let p = ui.global::<PhraseGuide>();
            let result = c.structure_action(&p, op);
            p.set_edit_status(result.unwrap_or_else(|e| e).into());
        });
        let weak = Rc::downgrade(self);
        panel.on_select_section(move |index, position| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let panel = ui.global::<PhraseGuide>();
            let index = index.clamp(0, 1) as usize;
            let state = c.phrase_guide.borrow();
            let d = &state.decks[index];
            let Some(map) = &d.map else { return };
            let ms = (position.clamp(0., 1.) as f64 * map.duration as f64) as u64;
            if let Some(i) = d.structure.list.iter().position(|s| s.contains(ms)) {
                panel.set_edit_deck(index as i32);
                panel.set_edit_index(i as i32);
                panel.set_section_mode(true);
                panel.set_page(1);
            }
        });
    }

    pub(in crate::controller) fn poll_structures(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let p = ui.global::<PhraseGuide>();
        let mut state = self.phrase_guide.borrow_mut();
        let State {
            editor,
            decks,
            open,
            ..
        } = &mut *state;
        let mut invalidated = [false; 2];
        let generation = self.library_generation.get();
        if editor.generation != Some(generation) {
            for (i, d) in decks.iter_mut().enumerate() {
                invalidated[i] = d
                    .structure
                    .id
                    .as_ref()
                    .is_some_and(|id| editor.edits.contains_key(id));
            }
            *editor = Editor {
                generation: Some(generation),
                ..Editor::default()
            };
            for (i, deck) in decks.iter_mut().enumerate() {
                if invalidated[i] {
                    project(deck, &editor.edits);
                }
            }
            p.set_edit_status(Default::default());
        }
        if !editor.loaded && !editor.load_failed && editor.io.is_none() && self.storage_ready.get()
        {
            if let Some(worker) = self.persistence.borrow().as_ref() {
                match worker.track_structure(Action::Load) {
                    Ok(rx) => editor.io = Some(rx),
                    // The shared worker can be busy on startup. Only requeue reads,
                    // and only if the previous request was never accepted.
                    Err(std::sync::mpsc::TrySendError::Full(())) => {}
                    Err(std::sync::mpsc::TrySendError::Disconnected(())) => {
                        editor.load_failed = true;
                        p.set_edit_status("Structure storage unavailable.".into());
                    }
                }
            }
        }
        let reply = editor.io.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Disconnected) => Some(Err("Structure storage unavailable.".into())),
            Err(TryRecvError::Empty) => None,
        });
        if let Some(reply) = reply {
            editor.io = None;
            let changed = match reply {
                Ok(Reply::Loaded(edits, invalid)) => {
                    editor.edits = edits;
                    editor.loaded = true;
                    editor.revision = editor.revision.wrapping_add(1);
                    if invalid {
                        p.set_edit_status("Invalid saved sections were preserved.".into());
                    }
                    None
                }
                Ok(Reply::Changed(id, next)) => {
                    editor.revision = editor.revision.wrapping_add(1);
                    if let Some(edit) = next {
                        editor.edits.insert(id.clone(), edit);
                    } else {
                        editor.edits.remove(&id);
                    }
                    p.set_edit_status("Structure saved.".into());
                    Some(id)
                }
                Err(e) => {
                    p.set_edit_status(e.into());
                    p.set_can_edit(false);
                    editor.load_failed = !editor.loaded;
                    return;
                }
            };
            for (i, d) in decks.iter_mut().enumerate() {
                if d.map.is_some()
                    && d.structure.id.as_ref().is_some_and(|id| {
                        changed
                            .as_ref()
                            .map_or_else(|| editor.edits.contains_key(id), |key| id == key)
                    })
                {
                    project(d, &editor.edits);
                    if d.structure.changed_audio(&editor.edits) {
                        d.deferred_pcm = true;
                    }
                    invalidated[i] = true;
                }
            }
        }
        if invalidated.contains(&true) {
            drop(state);
            for (i, changed) in invalidated.into_iter().enumerate() {
                if changed {
                    self.cancel_section_actions(deck_id(i));
                }
            }
            return;
        }
        if !*open {
            return;
        }
        let ix = p.get_edit_deck().clamp(0, 1) as usize;
        let deck = &decks[ix];
        let count = deck.structure.list.len();
        let i = (p.get_edit_index().max(0) as usize).min(count.saturating_sub(1));
        p.set_can_edit(
            editor.loaded
                && editor.io.is_none()
                && deck.map.is_some()
                && deck.structure.id.is_some(),
        );
        p.set_edit_conflict(deck.structure.conflict);
        if editor.selection == Some((ix, deck.epoch, i)) {
            return;
        }
        editor.selection = Some((ix, deck.epoch, i));
        p.set_confirm_reset(false);
        p.set_section_names(ModelRc::new(VecModel::from(
            deck.structure
                .list
                .iter()
                .enumerate()
                .map(|(index, s)| {
                    let name = if s.kind == s.label {
                        crate::message_text::native(&s.kind)
                    } else {
                        s.label.clone()
                    };
                    format!(
                        "{} · {} · {:.2}–{:.2} s",
                        index + 1,
                        name,
                        s.start as f64 / 1000.,
                        s.end as f64 / 1000.
                    )
                    .into()
                })
                .collect::<Vec<slint::SharedString>>(),
        )));
        p.set_edit_index(i as i32);
        let s = deck.structure.list.get(i);
        let name = s
            .filter(|s| s.label != s.kind)
            .map_or("", |s| s.label.as_str());
        p.set_custom_name(name.into());
        p.set_kind_index(
            s.and_then(|s| KINDS.iter().position(|k| *k == s.kind))
                .unwrap_or(KINDS.len() - 1) as i32,
        );
        let bar = editor
            .playhead_bar
            .take()
            .filter(|v| (v.0, v.1, v.2) == (ix, deck.epoch, i))
            .map_or_else(|| s.map_or(1, |s| s.bar.max(1)) as i32, |v| v.3);
        p.set_edit_bar(bar);
    }

    fn structure_action(&self, p: &PhraseGuide<'_>, op: i32) -> Result<String, String> {
        let ix = p.get_edit_deck().clamp(0, 1) as usize;
        let id = deck_id(ix);
        let i = p.get_edit_index().max(0) as usize;
        let mut state = self.phrase_guide.borrow_mut();
        let State { decks, editor, .. } = &mut *state;
        let deck = &decks[ix];
        if editor.selection != Some((ix, deck.epoch, i)) || !self.guide_owns(id, deck) {
            return Err("Refresh the section selection.".into());
        }
        let map = deck.map.as_ref().ok_or("No reliable phrase boundaries.")?;
        let grid = map.grid;
        let list = &deck.structure.list;
        if op == 8 {
            let at = self.engine.borrow().snapshot(id).position.as_millis() as u64;
            let index = list
                .iter()
                .position(|s| s.contains(at))
                .ok_or("Outside analyzed phrase range")?;
            p.set_edit_index(index as i32);
            editor.selection = None;
            editor.playhead_bar = Some((
                ix,
                deck.epoch,
                index,
                track_structure::source_bar(grid, at).max(1) as i32,
            ));
            return Ok(String::new());
        }
        if op == 6 || op == 7 {
            self.section_ready(id)?;
            let snap = self.engine.borrow().snapshot(id);
            if snap.loop_active || self.engine.borrow().platter_touched(id) {
                return Err("Release scratch and loops first.".into());
            }
            let at = snap.position.as_millis() as u64;
            let bar = u32::try_from(track_structure::source_bar(grid, at))
                .map_err(|_| "Outside analyzed phrase range")?;
            let to = if op == 6 {
                bar.saturating_sub(1)
            } else {
                bar + 1
            };
            let (lo, hi) = bar_range(grid, bar)?;
            let (start, end) = bar_range(grid, to)?;
            let offset = at.saturating_sub(lo) as f64 / (hi - lo) as f64;
            let pos = Duration::from_millis(start + ((end - start) as f64 * offset).round() as u64);
            if pos >= snap.duration {
                return Err("Outside analyzed phrase range".into());
            }
            drop(state);
            self.cancel_section_actions(id);
            self.engine.borrow().seek_position(id, pos)?;
            return Ok(String::new());
        }
        if op <= 5 || op == 9 {
            let target = list.get(i).ok_or("Select a section.")?.clone();
            drop(state);
            if op < 4 || op == 9 {
                self.jump_to_section(id, target.start, target.end, if op == 9 { 4 } else { op })?;
            } else {
                self.align_section(ix, &target, op == 4)?;
            }
            return Ok("Section action applied.".into());
        }
        if !editor.loaded || editor.io.is_some() || !self.storage_ready.get() {
            return Err("Structure storage unavailable.".into());
        }
        let key = deck.structure.id.clone().ok_or("Load a track first")?;
        let previous = editor.edits.get(&key).cloned();
        let next = if op == 15 {
            if !p.get_confirm_reset() {
                return Err("Confirm reset first.".into());
            }
            None
        } else {
            if deck.structure.conflict {
                return Err("The recording changed. Saved edits were kept.".into());
            }
            let mut sections = list.clone();
            if sections.is_empty() {
                sections.push(Section::new(0, map.duration, "Unknown"));
            }
            let mut edit = Edit {
                duration: map.duration,
                audio: deck.structure.audio,
                sections,
            };
            if op == 16 {
                if !p.get_confirm_reset() {
                    return Err("Confirm reset first.".into());
                }
                restore_range(&mut edit, i, &deck.structure.detected)?;
            } else {
                apply_edit(&mut edit, i, grid, p, op)?;
            }
            // Projected coordinates never participate in a storage comparison.
            for s in &mut edit.sections {
                s.bar = 0;
                s.bars = 0;
            }
            edit.validate()?;
            Some(edit)
        };
        let request = Action::Change {
            id: key,
            previous,
            next,
        };
        editor.io = Some(
            self.persistence
                .borrow()
                .as_ref()
                .ok_or("Structure storage unavailable.")?
                .track_structure(request)
                .map_err(|e| e.to_string())?,
        );
        p.set_confirm_reset(false);
        Ok("Saving structure…".into())
    }

    fn guide_owns(&self, id: DeckId, deck: &Deck) -> bool {
        let snap = self.engine.borrow().snapshot(id);
        deck.last_path
            .as_ref()
            .zip(snap.path.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            && deck.last_live_grid == snap.grid
            && deck.analysis_revision == self.library.borrow().analysis_revision()
            && deck.context.is_some_and(|c| {
                c.0 == self.library_generation.get() && c.1 == self.library.borrow().revision()
            })
    }

    /// The selected deck is always the follower. A seek preserves the existing
    /// transport state, including when both decks are paused.
    fn align_section(&self, ix: usize, target: &Section, pre: bool) -> Result<(), String> {
        let id = deck_id(ix);
        let other = deck_id(1 - ix);
        self.section_ready(id)?;
        self.section_ready(other)?;
        if self.keylock_requested(id) && !self.keylock_active(id) {
            return Err("Wait for initial Keylock preparation".into());
        }
        let state = self.phrase_guide.borrow();
        if state.controls.busy() {
            return Err("Wait for the current sync operation.".into());
        }
        let grids = [0, 1].map(|i| state.decks[i].map.as_ref().map(|m| m.grid));
        let [Some(a), Some(b)] = grids else {
            return Err("No reliable phrase boundaries.".into());
        };
        let grids = [a, b];
        for (i, d) in state.decks.iter().enumerate() {
            let which = deck_id(i);
            if !self.guide_owns(which, d)
                || self.engine.borrow().snapshot(which).loop_active
                || self.engine.borrow().platter_touched(which)
                || self.engine.borrow().mix_timecode_speed(which).is_some()
            {
                return Err("Refresh both decks and release scratch and loops.".into());
            }
        }
        let factor = self.match_target_with_grids(id, Some(&grids))?;
        let lead = self.engine.borrow().snapshot(other);
        let own = self.engine.borrow().snapshot(id);
        let at = lead.position.as_millis() as u64;
        let source = state.decks[1 - ix]
            .structure
            .list
            .iter()
            .find(|s| s.contains(at))
            .ok_or("Outside analyzed phrase range")?;
        if source.bars == 0 || target.bars == 0 || lead.effective_speed <= 0. {
            return Err("No reliable phrase boundaries.".into());
        }
        let destination = if pre { target.start } else { target.end };
        let wait = Duration::from_millis(source.end)
            .saturating_sub(lead.position)
            .as_secs_f64()
            / lead.effective_speed;
        let position = destination as f64 / 1000. - wait * factor;
        if !position.is_finite()
            || position < -0.000_001
            || (!pre && position + 0.000_001 < target.start as f64 / 1000.)
        {
            return Err("Not enough lead-in for this section.".into());
        }
        let position = Duration::from_secs_f64(position.max(0.));
        if position >= own.duration {
            return Err("Outside analyzed phrase range".into());
        }
        let (bar, _, meter, phase) = grids[ix].monitor_position(position);
        let (lead_bar, _, lead_meter, lead_phase) = grids[1 - ix].monitor_position(lead.position);
        let difference = phase - lead_phase;
        let denominator = grids[ix].meter_denominator();
        let bar_length = f64::from(meter) * 4. / f64::from(denominator);
        if bar < 1
            || lead_bar < 1
            || meter != lead_meter
            || denominator != grids[1 - ix].meter_denominator()
            || !grids.iter().all(|grid| grid.meter_changes().is_empty())
            || (difference - (difference / bar_length).round() * bar_length).abs() > 0.01
        {
            return Err("Section boundaries do not align with the grids.".into());
        }
        drop(state);
        self.cancel_section_actions(id);
        let engine = self.engine.borrow();
        engine.set_speed(id, factor)?;
        if let Err(e) = engine.seek_position(id, position) {
            let _ = engine.set_speed(id, own.requested_speed);
            return Err(e);
        }
        self.reset_pitch_pickup(id);
        Ok(())
    }
}

fn bar_range(grid: BeatGrid, bar: u32) -> Result<(u64, u64), String> {
    grid.bar_start_ms(bar)
        .zip(grid.bar_start_ms(bar + 1))
        .filter(|(a, b)| b > a)
        .ok_or_else(|| "Outside analyzed phrase range".into())
}

/// Restore the selected interval only. Clipping prevents a detected region
/// from overwriting the user's adjacent sections or reintroducing a gap.
fn restore_range(edit: &mut Edit, i: usize, detected: &[Section]) -> Result<(), String> {
    let selected = edit.sections.get(i).ok_or("Select a section.")?;
    let mut at = selected.start;
    let mut restored = Vec::new();
    for s in detected
        .iter()
        .filter(|s| s.start < selected.end && s.end > selected.start)
    {
        if s.start > at {
            return Err("No matching section.".into());
        }
        let end = selected.end.min(s.end);
        restored.push(Section {
            start: at,
            end,
            ..s.clone()
        });
        at = end;
    }
    if at != selected.end {
        return Err("No matching section.".into());
    }
    edit.sections.splice(i..=i, restored);
    Ok(())
}

fn apply_edit(
    edit: &mut Edit,
    i: usize,
    grid: BeatGrid,
    p: &PhraseGuide<'_>,
    op: i32,
) -> Result<(), String> {
    let list = &mut edit.sections;
    let selected = list.get(i).ok_or("Select a section.")?.clone();
    let boundary = || {
        grid.bar_start_ms(p.get_edit_bar().max(1) as u32)
            .ok_or("Outside analyzed phrase range")
    };
    match op {
        10 => {
            let kind = *KINDS
                .get(p.get_kind_index() as usize)
                .ok_or("Unknown section type.")?;
            let custom = p.get_custom_name();
            list[i].kind = kind.into();
            list[i].label = if custom.trim().is_empty() {
                kind.into()
            } else {
                custom.trim().into()
            };
        }
        11 => {
            let at = boundary()?;
            if i == 0 || at <= list[i - 1].start || at >= selected.end {
                return Err("Choose a bar between the adjacent boundaries.".into());
            }
            list[i - 1].end = at;
            list[i].start = at;
        }
        12 => {
            let at = boundary()?;
            if at <= selected.start || at >= selected.end {
                return Err("Choose a bar inside the section.".into());
            }
            list[i].end = at;
            list.insert(
                i + 1,
                Section {
                    start: at,
                    ..selected
                },
            );
        }
        13 if i + 1 < list.len() => {
            let next = list.remove(i + 1);
            list[i].end = next.end;
        }
        14 if list.len() > 1 => {
            list.remove(i);
            if i == 0 {
                list[0].start = selected.start;
            } else {
                list[i - 1].end = selected.end;
            }
        }
        _ => return Err("Select another section.".into()),
    }
    Ok(())
}
