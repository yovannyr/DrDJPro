//! Editable, bounded plans live on the UI thread. Only the next boundary is
//! published to the deck's existing trigger or shared transport gate.
use super::*;
use crate::{
    playback::section_actions::{Action, Ticket},
    track_structure::Section,
    SectionQueue, SectionQueueView,
};

const MAX_CHAIN: usize = 32;

#[cfg(test)]
mod boundary_tests;

fn display_name(s: &Section) -> String {
    if s.label == s.kind {
        crate::message_text::native(&s.kind)
    } else {
        s.label.clone()
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Step {
    Jump(Section),
    Cue(usize, Duration),
    Loop(Duration, Duration),
    Transport { pause: bool, play_other: bool },
    Stems,
}

impl Step {
    fn label(&self, id: DeckId) -> String {
        match self {
            Self::Jump(s) => format!(
                "{id:?} → {} · {:.3} s",
                display_name(s),
                s.start as f64 / 1000.
            ),
            Self::Cue(i, pos) => format!("{id:?} → Cue {} · {:.3} s", i + 1, pos.as_secs_f64()),
            Self::Loop(start, stop) => format!(
                "{id:?} ↻ {:.3}–{:.3} s",
                start.as_secs_f64(),
                stop.as_secs_f64()
            ),
            Self::Transport {
                pause: true,
                play_other: true,
            } => format!("{id:?} Ⅱ → {:?} ▶", opposite(id)),
            Self::Transport { pause: true, .. } => format!("{id:?} Ⅱ"),
            Self::Transport { .. } => format!("{id:?} → {:?} ▶", opposite(id)),
            Self::Stems => format!("{id:?}"),
        }
    }

    fn action(&self) -> Action {
        match self {
            Self::Jump(s) => Action::Jump(Duration::from_millis(s.start)),
            Self::Cue(_, at) => Action::Jump(*at),
            Self::Loop(start, stop) => Action::Loop(*start, *stop),
            Self::Transport { pause, play_other } => Action::Transport {
                pause: *pause,
                play_other: *play_other,
            },
            Self::Stems => Action::Stems,
        }
    }
}

fn opposite(id: DeckId) -> DeckId {
    if id == DeckId::A {
        DeckId::B
    } else {
        DeckId::A
    }
}

struct Pending {
    ticket: Ticket,
    boundary: Duration,
    frame: u64,
    in_loop: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    revision: Option<u64>,
    sections: Vec<Section>,
    current: Option<usize>,
    choices_dirty: bool,
    rows_dirty: bool,
    queue: VecDeque<Step>,
    // Stem edits are simultaneous with the first step, never a later section.
    stems: u32,
    armed: Option<Pending>,
    last: slint::SharedString,
    notice: slint::SharedString,
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(p) = self.armed.take() {
            p.ticket.cancel();
        }
    }
}

fn cue(cues: &HotCues, deck: &DeckSnapshot, slot: usize) -> Option<Duration> {
    cues.slots()
        .get(slot)?
        .as_ref()
        .map(|cue| cue.position())
        .filter(|&t| t < deck.duration)
}

fn fixed_end(deck: &DeckSnapshot, start: Duration, option: i32) -> Result<Duration, String> {
    let grid = deck.grid.ok_or("Set a beat grid first")?;
    let beats = *[2, 4, 8]
        .get(option as usize)
        .ok_or("Select a loop length.")?;
    // Check duration before the normal transport clamp can shorten this loop.
    let stop = grid.pad_jump(start, Duration::MAX, beats);
    if stop > deck.duration || stop <= start {
        return Err("Loop exceeds the end of the track.".into());
    }
    Ok(stop)
}

impl Queue {
    pub(super) fn pending(&self) -> bool {
        !self.queue.is_empty()
    }

    pub(super) fn marker(&self) -> Option<Duration> {
        match self.queue.front()? {
            Step::Jump(section) => Some(Duration::from_millis(section.start)),
            Step::Loop(start, _) | Step::Cue(_, start) => Some(*start),
            _ => None,
        }
    }

    pub(super) fn reset(&mut self, c: &AudioController, id: DeckId) {
        self.cancel(c, id, "");
        *self = Self::default();
    }

    fn clear(&mut self, message: &str) {
        if let Some(p) = self.armed.take() {
            p.ticket.cancel();
        }
        self.queue.clear();
        self.stems = 0;
        self.last = Default::default();
        self.notice = message.into();
        self.rows_dirty = true;
    }

    fn cancel(&mut self, c: &AudioController, id: DeckId, message: &str) {
        // The callback may have crossed the boundary since the last UI tick.
        // Cancellation must never roll an already audible loop back.
        if let Some(p) = self.armed.take() {
            p.ticket.cancel();
            if p.ticket.status() == SectionJumpStatus::Executed {
                c.engine.borrow().accept_boundary(id, &p.ticket);
                self.clear("Section jump executed.");
                return;
            }
        }
        self.clear(message);
    }

    fn boundary(&self, snap: &DeckSnapshot) -> Result<Duration, String> {
        if let Some(end) = snap.loop_out.filter(|_| snap.loop_active) {
            return Ok(end);
        }
        self.current
            .and_then(|i| self.sections.get(i))
            .map(|s| Duration::from_millis(s.end))
            .ok_or_else(|| "No active section.".into())
    }

    fn arm(
        &mut self,
        c: &AudioController,
        id: DeckId,
        snap: &DeckSnapshot,
        existing_frame: Option<u64>,
    ) -> Result<(), String> {
        let front = self.queue.front().ok_or("Empty section queue.")?;
        let boundary = self.boundary(snap)?;
        let (ticket, frame) = c.engine.borrow().schedule_boundary(
            id,
            boundary,
            front.action(),
            self.stems,
            existing_frame,
        )?;
        self.armed = Some(Pending {
            ticket,
            frame,
            boundary,
            in_loop: snap.loop_active,
        });
        self.last = Default::default();
        self.notice = Default::default();
        self.rows_dirty = true;
        Ok(())
    }

    fn edit(
        &mut self,
        c: &AudioController,
        id: DeckId,
        snap: &DeckSnapshot,
        op: i32,
        index: i32,
        addition: Option<Step>,
    ) -> Result<(), String> {
        let old = self.queue.front().cloned();
        let old_stems = self.stems;
        let slot = index as usize;
        if let Some(next) = addition {
            if self.queue.len() == MAX_CHAIN {
                return Err("Section queue is full.".into());
            }
            if self.queue.front() == Some(&Step::Stems) && !matches!(next, Step::Transport { .. }) {
                self.queue.pop_front();
            }
            if self.queue.is_empty()
                || (matches!(next, Step::Jump(_))
                    && self.queue.iter().all(|step| matches!(step, Step::Jump(_))))
            {
                self.queue.push_back(next);
            } else if let (
                Some(Step::Transport { pause, play_other }),
                Step::Transport {
                    pause: p,
                    play_other: q,
                },
            ) = (self.queue.front_mut(), &next)
            {
                if *pause == *p && *play_other == *q {
                    self.cancel(c, id, "Section jump cancelled.");
                    return Ok(());
                }
                if *p && *q {
                    *pause = true;
                    *play_other = true;
                } else {
                    *pause ^= *p;
                    *play_other ^= *q;
                }
            } else if self.queue.front() == Some(&next) {
                self.cancel(c, id, "Section jump cancelled.");
                return Ok(());
            } else {
                return Err("Cancel the pending action first.".into());
            }
        } else if (17..=20).contains(&op) {
            if slot >= 4 || matches!(self.queue.front(), Some(Step::Transport { .. })) {
                return Err("Select a stem and cancel pending transport changes.".into());
            }
            let shift = 4 * slot + if op >= 19 { 2 } else { 0 };
            let pair = if matches!(op, 17 | 19) { 3 } else { 1 };
            let value = if (self.stems >> shift) & 3 == pair {
                0
            } else {
                pair
            };
            self.stems = (self.stems & !(3 << shift)) | (value << shift);
            if self.stems == 0 && self.queue.front() == Some(&Step::Stems) {
                self.cancel(c, id, "Section jump cancelled.");
                return Ok(());
            }
            if self.queue.is_empty() {
                self.queue.push_back(Step::Stems);
            }
        } else {
            if slot >= self.queue.len() {
                return Err("Select a queued action.".into());
            }
            match op {
                30 if slot > 0 => self.queue.swap(slot, slot - 1),
                31 if slot + 1 < self.queue.len() => self.queue.swap(slot, slot + 1),
                32 => {
                    self.queue.remove(slot);
                    if slot == 0 {
                        self.stems = 0;
                    }
                }
                _ => return Err("Select a queued action.".into()),
            }
        }
        self.rows_dirty = true;
        if self.queue.is_empty() {
            self.cancel(c, id, "Section jump cancelled.");
            return Ok(());
        }
        if self.queue.front() == old.as_ref() && self.stems == old_stems {
            return Ok(());
        }
        let prior = self.armed.take();
        if let Some(p) = &prior {
            let pending = p.ticket.status() == SectionJumpStatus::Pending;
            p.ticket.cancel();
            if p.ticket.status() == SectionJumpStatus::Executed {
                c.engine.borrow().accept_boundary(id, &p.ticket);
                self.clear("Too late to arm this boundary.");
                return Err(self.notice.to_string());
            }
            if !pending {
                self.clear("Section jump cancelled by the deck.");
                return Err(self.notice.to_string());
            }
        }
        if let Err(error) = self.arm(c, id, snap, prior.map(|p| p.frame)) {
            self.clear(&error);
            return Err(error);
        }
        Ok(())
    }

    fn row(&self, id: DeckId, i: usize, step: &Step) -> String {
        let mut label = format!("{} · {}", i + 1, step.label(id));
        if i == 0 && self.stems != 0 {
            for (n, name) in crate::stem_control::NAMES.iter().enumerate() {
                let edit = self.stems >> (n * 4);
                if edit & 1 != 0 {
                    label.push_str(&format!(
                        " · {name} M{}",
                        if edit & 2 != 0 { "+" } else { "−" }
                    ));
                }
                if edit & 4 != 0 {
                    label.push_str(&format!(
                        " · {name} S{}",
                        if edit & 8 != 0 { "+" } else { "−" }
                    ));
                }
            }
        }
        label
    }

    fn rows(&self, id: DeckId) -> ModelRc<slint::SharedString> {
        let rows: Vec<slint::SharedString> = self
            .queue
            .iter()
            .enumerate()
            .map(|(i, step)| self.row(id, i, step).into())
            .collect();
        ModelRc::new(VecModel::from(rows))
    }

    fn section_at(&self, position: Duration) -> Option<usize> {
        let ms = position.as_millis() as u64;
        self.sections.iter().position(|s| s.contains(ms))
    }

    fn poll(
        &mut self,
        c: &AudioController,
        id: DeckId,
        snap: &DeckSnapshot,
        ready: bool,
        cues: &HotCues,
    ) {
        let Some(p) = self.armed.as_ref() else { return };
        match p.ticket.status() {
            SectionJumpStatus::Pending => {
                let changed = match self.queue.front() {
                    Some(Step::Cue(slot, at)) => cue(cues, snap, *slot) != Some(*at),
                    Some(Step::Transport {
                        play_other: true, ..
                    }) => c.section_ready(opposite(id)).is_err(),
                    _ => false,
                };
                let disabled = self.stems != 0
                    && !c
                        .engine
                        .borrow()
                        .stem_control(id)
                        .is_some_and(|control| control.active());
                if !ready
                    || (!snap.playing && c.engine.borrow().rendered_frames() < p.frame)
                    || changed
                    || disabled
                {
                    self.cancel(c, id, "Section jump cancelled by the deck.");
                } else if matches!(self.queue.front(), Some(Step::Jump(_)))
                    && ((!p.in_loop && snap.position >= p.boundary)
                        || c.engine.borrow().rendered_frames() >= p.frame)
                {
                    // The cursor already points past the last outgoing sample (or
                    // has wrapped). The jump takes effect on the next frame.
                    self.current =
                        self.section_at(p.boundary.saturating_sub(Duration::from_nanos(1)));
                }
            }
            SectionJumpStatus::Cancelled => self.clear("Section jump cancelled by the deck."),
            SectionJumpStatus::Executed => {
                let Some(p) = self.armed.take() else { return };
                let accepted = c.engine.borrow().accept_boundary(id, &p.ticket);
                if let Some(step) = self.queue.front() {
                    self.last = format!("✓ #{} · {}", p.frame, self.row(id, 0, step)).into();
                }
                if self.stems != 0 {
                    c.refresh_stems();
                }
                self.stems = 0;
                let step = self.queue.pop_front();
                self.rows_dirty = true;
                self.notice = Default::default();
                let Some(Step::Jump(section)) = step else {
                    return;
                };
                // The ticket can complete between the UI snapshot and this poll,
                // including on the last jump, where there is nothing to re-arm.
                let now = c.engine.borrow().snapshot(id);
                self.current = self.section_at(now.position);
                if self.queue.is_empty() {
                    return;
                }
                // A new seek or a UI stall lasting an entire section must
                // invalidate a chain instead of attaching it to a later cut.
                let at = now.position.as_millis() as u64;
                if !ready
                    || !accepted
                    || !now.playing
                    || at.saturating_add(1) < section.start
                    || at >= section.end
                {
                    self.clear("Section jump cancelled by the deck.");
                    return;
                }
                self.current = self.sections.iter().position(|s| s.start == section.start);
                let frame = c.engine.borrow().next_chain_frame(
                    id,
                    p.frame,
                    Duration::from_millis(section.start),
                    Duration::from_millis(section.end),
                );
                if let Err(error) = frame.and_then(|frame| self.arm(c, id, &now, Some(frame))) {
                    self.clear(&error);
                }
            }
        }
    }

    pub(super) fn refresh(
        &mut self,
        c: &AudioController,
        ui: &AppWindow,
        id: DeckId,
        snap: &DeckSnapshot,
        ready: bool,
        cues: &HotCues,
    ) {
        let revision = c.track_section_revision(id);
        let mut dirty = false;
        if self.revision != Some(revision) {
            if self.pending() {
                self.cancel(c, id, "Section jump cancelled. The target changed.");
            }
            self.revision = Some(revision);
            self.sections = c.track_sections(id);
            self.choices_dirty = true;
            self.rows_dirty = true;
            dirty = true;
        }
        let previous = self.current;
        self.current = self.section_at(snap.position);
        self.poll(c, id, snap, ready, cues);
        dirty |= self.current != previous;
        if !dirty && !self.rows_dirty && !self.choices_dirty {
            return;
        }
        let panel = ui.global::<SectionQueue>();
        let mut view: SectionQueueView = match id {
            DeckId::A => panel.get_left(),
            DeckId::B => panel.get_right(),
        };
        if self.choices_dirty {
            let rows: Vec<slint::SharedString> = self
                .sections
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    format!(
                        "{} · {} · {:.3} s",
                        i + 1,
                        display_name(s),
                        s.start as f64 / 1000.
                    )
                    .into()
                })
                .collect();
            view.choices = ModelRc::new(VecModel::from(rows));
            self.choices_dirty = false;
        }
        if self.rows_dirty {
            view.rows = self.rows(id);
            self.rows_dirty = false;
        }
        view.active = self
            .current
            .and_then(|i| self.sections.get(i))
            .map_or_else(|| "—".into(), |s| display_name(s).into());
        view.boundary = self.armed.as_ref().map_or_else(Default::default, |p| {
            let bars = self
                .current
                .and_then(|i| self.sections.get(i))
                .filter(|s| !p.in_loop && s.bar > 0 && s.bars > 0)
                .map(|s| format!("{}–{} · ", s.bar, s.bar.saturating_add(s.bars - 1)))
                .unwrap_or_default();
            let glyph = if p.in_loop { "↻" } else { "▸" };
            format!(
                "{id:?} {glyph} {bars}{:.3} s · #{}",
                p.boundary.as_secs_f64(),
                p.frame
            )
            .into()
        });
        view.next = self
            .queue
            .front()
            .map_or_else(|| self.last.clone(), |s| self.row(id, 0, s).into());
        view.status = self.notice.clone();
        match id {
            DeckId::A => panel.set_left(view),
            DeckId::B => panel.set_right(view),
        }
    }
}

impl AudioController {
    /// Only invalidate plans carrying a stem edit. Pending independent
    /// deck jumps and transport changes keep their original boundary.
    pub(in crate::controller) fn cancel_stem_boundaries(&self) {
        let mut states = self.section_jumps.borrow_mut();
        for id in [DeckId::A, DeckId::B] {
            let plan = &mut states[Self::grid_index(id)].queue;
            if plan.stems != 0 {
                plan.cancel(self, id, "Section jump cancelled.");
            }
        }
    }

    pub(in crate::controller) fn cancel_section_actions(&self, id: DeckId) {
        let mut decks = self.section_jumps.borrow_mut();
        let state = &mut decks[Self::grid_index(id)];
        state.finish("Section jump cancelled.");
        if state.queue.pending() {
            state.queue.cancel(self, id, "Section jump cancelled.");
        }
        let other = &mut decks[Self::grid_index(opposite(id))];
        if matches!(
            other.queue.queue.front(),
            Some(Step::Transport {
                play_other: true,
                ..
            })
        ) {
            other
                .queue
                .cancel(self, opposite(id), "Section jump cancelled.");
        }
    }

    pub(in crate::controller) fn jump_to_section(
        &self,
        id: DeckId,
        start: u64,
        end: u64,
        mode: i32,
    ) -> Result<(), String> {
        self.section_ready(id)?;
        self.refresh_section_now(id);
        let snap = self.engine.borrow().snapshot(id);
        let from = Duration::from_millis(start);
        let to = if u128::from(end) == snap.duration.as_millis() {
            snap.duration
        } else {
            Duration::from_millis(end)
        };
        if from >= to || to > snap.duration || self.engine.borrow().platter_touched(id) {
            return Err("Invalid section range or active scratch.".into());
        }
        let section = self.section_jumps.borrow()[Self::grid_index(id)]
            .queue
            .sections
            .iter()
            .find(|s| s.start == start && s.end == end)
            .cloned()
            .ok_or("Select a section.")?;
        match mode {
            0 | 2 => {
                self.cancel_section_actions(id);
                let engine = self.engine.borrow();
                if mode == 0 {
                    engine.seek_position(id, from)
                } else {
                    engine.restore_loop(id, from, to)?;
                    engine.reloop(id)
                }
            }
            1 | 4 => {
                let mut decks = self.section_jumps.borrow_mut();
                let state = &mut decks[Self::grid_index(id)];
                if state.pending.is_some() || state.queue.pending() {
                    return Err("Cancel the pending action first.".into());
                }
                let ticket = if mode == 4 {
                    let ui = self.ui.upgrade().ok_or("Window closed")?;
                    let step = crate::beatgrid::QuantizeStep::try_from(match id {
                        DeckId::A => ui.get_left_quantize_step(),
                        DeckId::B => ui.get_right_quantize_step(),
                    })?;
                    self.engine
                        .borrow()
                        .schedule_quantized_section(id, from, step)?
                } else {
                    self.engine.borrow().schedule_section_jump(id, from)?
                };
                state.pending = Some(ticket);
                state.selected = None;
                state.live_grid = snap.grid;
                state.notice = if mode == 4 {
                    "Section action pending"
                } else {
                    "Armed for the next bar."
                }
                .into();
                state.custom_target = Some((from, self.track_section_revision(id)));
                Ok(())
            }
            3 => {
                let mut decks = self.section_jumps.borrow_mut();
                let state = &mut decks[Self::grid_index(id)];
                if state.pending.is_some() {
                    return Err("Cancel the pending action first.".into());
                }
                state
                    .queue
                    .edit(self, id, &snap, mode, 0, Some(Step::Jump(section)))
            }
            _ => Err("Select a section.".into()),
        }
    }

    pub(super) fn wire_section_queue(self: &Rc<Self>, ui: &AppWindow) {
        let weak = Rc::downgrade(self);
        ui.global::<SectionQueue>()
            .on_action(move |index, op, arg| {
                let Some((c, id)) = weak.upgrade().zip(deck(index)) else {
                    return;
                };
                c.refresh_section_now(id);
                if let Err(error) = c.queue_action(id, op, arg) {
                    let mut states = c.section_jumps.borrow_mut();
                    let q = &mut states[Self::grid_index(id)].queue;
                    q.notice = error.into();
                    q.rows_dirty = true;
                }
                c.refresh_section_now(id);
            });
    }

    fn queue_action(&self, id: DeckId, op: i32, arg: i32) -> Result<(), String> {
        if op == 33 {
            self.cancel_section_actions(id);
            return Ok(());
        }
        self.section_ready(id)?;
        let snap = self.engine.borrow().snapshot(id);
        if op == 34 {
            self.cancel_section_actions(id);
            return self.engine.borrow().exit_loop(id);
        }
        if matches!(op, 0..=4) {
            let sections = self.track_sections(id);
            let section = sections.get(arg as usize).ok_or("Select a section.")?;
            return self.jump_to_section(id, section.start, section.end, op);
        }
        if op == 16 {
            let ui = self.ui.upgrade().ok_or("Window closed")?;
            // The remix editor implicitly inserts frame zero. Include it here
            // only if the active analysis explicitly starts the first phrase there.
            let first = self.section_jumps.borrow()[Self::grid_index(id)]
                .targets
                .iter()
                .any(|t| t.kind == TargetKind::Phrase && t.at.is_zero())
                .then_some(0);
            let start = self
                .remix_phrase_starts(&ui, id, &snap)
                .into_iter()
                .chain(first)
                .min_by_key(|t| t.abs_diff(snap.position.as_millis() as u64))
                .map(Duration::from_millis)
                .ok_or("No reliable phrase boundaries.")?;
            let stop = fixed_end(&snap, start, arg)?;
            self.cancel_section_actions(id);
            let engine = self.engine.borrow();
            engine.restore_loop(id, start, stop)?;
            return engine.reloop(id);
        }
        let mut states = self.section_jumps.borrow_mut();
        let state = &mut states[Self::grid_index(id)];
        if state.pending.is_some() {
            return Err("Cancel the pending action first.".into());
        }
        let q = &mut state.queue;
        let addition = match op {
            10 => Some(Step::Cue(
                arg as usize,
                cue(&state.cues, &snap, arg as usize).ok_or("Select a cue or phrase.")?,
            )),
            11..=13 => {
                if op != 11 {
                    self.section_ready(opposite(id))?;
                }
                Some(Step::Transport {
                    pause: op != 12,
                    play_other: op != 11,
                })
            }
            14 => {
                let next = q
                    .current
                    .and_then(|i| q.sections.get(i + 1))
                    .ok_or("No next section.")?;
                let end = if u128::from(next.end) == snap.duration.as_millis() {
                    snap.duration
                } else {
                    Duration::from_millis(next.end)
                };
                Some(Step::Loop(Duration::from_millis(next.start), end))
            }
            15 => {
                let start = q.boundary(&snap)?;
                Some(Step::Loop(start, fixed_end(&snap, start, arg)?))
            }
            _ => None,
        };
        q.edit(self, id, &snap, op, arg, addition)
    }
}
