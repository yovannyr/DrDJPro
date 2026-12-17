//! Automatic banks are projections, never replacements for track-owned hot cues.
//! The deck cache is invalidated by the same map epoch as the phrase guide.
use super::set_planning::Lane;
use super::*;
use crate::{
    hot_cues::{HotCue, HotCues, SLOT_COUNT},
    library_store::auto_cues::{Action, Catalog, Pattern, Rule},
    message_text::native,
    playback::PreviewClip,
    track_structure::{Section, KINDS},
    DialogPage, TrackTools,
};
use slint::SharedString;

mod batch;
mod preview;

struct Bank {
    path: PathBuf,
    revision: [u64; 4],
    cues: HotCues,
}

struct Pending {
    result: Receiver<Result<Catalog, String>>,
    saved_name: Option<String>,
    loading: bool,
}

#[derive(Default)]
pub(super) struct State {
    automatic: [bool; 4],
    banks: [Option<Bank>; 4],
    catalog: Catalog,
    attempted: bool,
    ready: bool,
    io: Option<Pending>,
    open: bool,
    selected: i32,
    library_key: Option<(i32, u64, u64, u64)>,
    sections: Vec<Section>,
    preset: Option<String>,
    draft: Option<Pattern>,
    batch: Option<batch::Batch>,
    proposal: Option<batch::Proposal>,
    preview: preview::Preview,
    ranking: Lane<Vec<(i32, String)>>,
    anchor: Option<[Option<i32>; 2]>,
    hits: Vec<i32>,
    report_ids: Vec<i32>,
}

fn strings(rows: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    let rows = rows.into_iter().map(SharedString::from).collect::<Vec<_>>();
    Rc::new(VecModel::from(rows)).into()
}

fn label(section: &Section) -> String {
    if section.label == section.kind {
        native(&section.kind)
    } else {
        section.label.clone()
    }
}

/// All times are source milliseconds. An exact collision leaves the later pad
/// empty. Adjacent boundaries and different meters need no special handling.
fn project(sections: &[Section], recipe: Option<&Pattern>) -> HotCues {
    let mut cues = HotCues::default();
    let mut chronological = sections.iter().filter(|s| s.kind != "Trim");
    for slot in 0..SLOT_COUNT {
        let target = match recipe {
            Some(rules) => rules[slot].as_ref().and_then(|rule| {
                sections
                    .iter()
                    .filter(|s| s.kind == rule.kind)
                    .nth(rule.occurrence.saturating_sub(1) as usize)
                    .map(|s| (s, rule.offset))
            }),
            None => chronological.next().map(|s| (s, 0)),
        };
        let Some((section, offset)) = target else {
            continue;
        };
        let width = section.end.saturating_sub(section.start);
        if width == 0 {
            continue;
        }
        let ms = section.start + width.saturating_mul(u64::from(offset)) / 1000;
        let at = Duration::from_millis(ms);
        if cues
            .slots()
            .iter()
            .flatten()
            .any(|cue| cue.position() == at)
        {
            continue;
        }
        let color = match section.kind.as_str() {
            "Intro" | "Outro" => 0x31c3a2,
            "Break" | "Breakdown" | "Bridge" => 0x609cff,
            "Drop" | "Chorus" => 0xff6271,
            "Buildup" | "PreChorus" => 0xffb341,
            _ => 0xb18fff,
        };
        let name = format!("◆ {}", label(section)).chars().take(128).collect();
        if let Ok(cue) = HotCue::new(at, name, color) {
            let _ = cues.set(slot, Some(cue));
        }
    }
    cues
}

impl State {
    fn pattern(&self) -> Option<&Pattern> {
        self.draft.as_ref().or_else(|| {
            self.preset
                .as_ref()
                .and_then(|name| self.catalog.presets.get(name))
        })
    }

    fn show_rules(&self, p: &TrackTools<'_>) {
        let recipe = self.pattern();
        let hits = project(&self.sections, recipe);
        let default = native("Section order");
        p.set_assignment(
            self.catalog
                .assignments
                .get(&self.selected)
                .unwrap_or(&default)
                .as_str()
                .into(),
        );
        p.set_draft(self.draft.is_some());
        p.set_rules(strings(hits.slots().iter().enumerate().map(|(i, hit)| {
            let rule = recipe
                .and_then(|rules| rules[i].as_ref())
                .map(|r| {
                    format!(
                        "{} #{} +{:.1}%  ",
                        native(&r.kind),
                        r.occurrence,
                        f32::from(r.offset) / 10.
                    )
                })
                .unwrap_or_default();
            let result = hit
                .as_ref()
                .map(|c| format!("{}  {:.3} s", c.name(), c.position().as_secs_f64()))
                .unwrap_or_else(|| "—".into());
            format!("{}  {rule}{result}", i + 1)
        })));
    }

    fn show_presets(&self, p: &TrackTools<'_>) {
        let idx = self
            .preset
            .as_ref()
            .and_then(|name| self.catalog.presets.keys().position(|v| v == name))
            .map_or(0, |i| i + 1);
        p.set_presets(strings(
            std::iter::once(native("Section order")).chain(self.catalog.presets.keys().cloned()),
        ));
        p.set_preset(idx as i32);
        p.set_ready(self.ready);
        self.show_rules(p);
    }

    fn controls(&self, p: &TrackTools<'_>) {
        p.set_busy(self.io.is_some() || self.batch.is_some());
        p.set_scanning(self.batch.is_some());
        p.set_proposed(self.proposal.is_some());
        p.set_auto_a(self.automatic[0]);
        p.set_auto_b(self.automatic[1]);
        p.set_auto_c(self.automatic[2]);
        p.set_auto_d(self.automatic[3]);
    }

    fn request(&mut self, c: &AudioController, action: Action) -> Result<(), String> {
        let loading = matches!(action, Action::Load);
        if self.io.is_some() || !c.storage_ready.get() || (!loading && !self.ready) {
            return Err("Automatic cue storage is not ready.".into());
        }
        let saved_name = match &action {
            Action::Save(name, _) => Some(name.clone()),
            _ => None,
        };
        let result = c
            .persistence
            .borrow()
            .as_ref()
            .ok_or("Automatic cue storage is not ready.")?
            .auto_cues(action)?;
        self.io = Some(Pending {
            result,
            saved_name,
            loading,
        });
        Ok(())
    }

    fn poll_catalog(&mut self, c: &AudioController, p: &TrackTools<'_>) -> Result<(), String> {
        if !self.attempted && c.storage_ready.get() && c.persistence.borrow().is_some() {
            self.attempted = true;
            self.request(c, Action::Load)?;
        }
        let Some(pending) = &self.io else {
            return Ok(());
        };
        let result = match pending.result.try_recv() {
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => Err("Automatic cue storage is not ready.".into()),
            Ok(result) => result,
        };
        let Some(done) = self.io.take() else {
            return Ok(());
        };
        let catalog = result?;
        for (i, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            let Some(bank) = &self.banks[i] else { continue };
            if let Some(key) = c.library.borrow().track_id_for_path(&bank.path) {
                if self.catalog.assignments.get(&key) != catalog.assignments.get(&key) {
                    self.banks[i] = None;
                    if self.automatic[i] {
                        c.engine.borrow().cancel_scheduled_cue(id);
                    }
                }
            }
        }
        self.banks[2..].fill_with(|| None);
        self.catalog = catalog;
        self.ready = true;
        if let Some(name) = done.saved_name {
            self.preset = Some(name);
            self.draft = None;
        }
        if !done.loading {
            p.set_status("Saved".into());
        } else if self.draft.is_none() {
            self.preset = self.catalog.assignments.get(&self.selected).cloned();
        }
        self.show_presets(p);
        Ok(())
    }

    fn choose(&mut self, p: &TrackTools<'_>, index: i32) -> Result<(), String> {
        self.preset = if index <= 0 {
            None
        } else {
            Some(
                self.catalog
                    .presets
                    .keys()
                    .nth(index as usize - 1)
                    .ok_or("Invalid automatic cue preset.")?
                    .clone(),
            )
        };
        self.draft = None;
        self.clear_report(p);
        self.show_presets(p);
        Ok(())
    }

    fn edit(
        &mut self,
        p: &TrackTools<'_>,
        slot: i32,
        kind: i32,
        nth: i32,
        offset: i32,
    ) -> Result<(), String> {
        if !(1..=SLOT_COUNT as i32).contains(&slot) {
            return Err("Invalid automatic cue preset.".into());
        }
        let mut rules = self.pattern().cloned().unwrap_or_default();
        rules[slot as usize - 1] = if kind < 0 {
            None
        } else {
            Some(Rule {
                kind: (*KINDS
                    .get(kind as usize)
                    .ok_or("Invalid automatic cue preset.")?)
                .into(),
                occurrence: nth.clamp(1, 256) as u32,
                offset: (offset.clamp(0, 99) * 10) as u16,
            })
        };
        self.draft = Some(rules);
        self.clear_report(p);
        self.show_rules(p);
        Ok(())
    }

    fn save(&mut self, c: &AudioController, name: SharedString) -> Result<(), String> {
        let rules = self
            .pattern()
            .filter(|v| v.iter().any(Option::is_some))
            .ok_or("Set a rule or learn from a playlist first.")?
            .clone();
        let name = name.trim();
        if name.is_empty() || name == native("Section order") || name.chars().count() > 64 {
            return Err("Choose a new preset name.".into());
        }
        self.request(c, Action::Save(name.into(), Box::new(rules)))
    }

    fn apply(&mut self, c: &AudioController) -> Result<(), String> {
        if self.draft.is_some() || self.selected <= 0 {
            return Err("Invalid automatic cue preset.".into());
        }
        if self.preset.is_some()
            && project(&self.sections, self.pattern())
                .slots()
                .iter()
                .all(Option::is_none)
        {
            return Err("No matching section.".into());
        }
        self.request(c, Action::Assign(vec![self.selected], self.preset.clone()))
    }
}

impl AudioController {
    pub(super) fn wire_track_tools(self: &Rc<Self>, ui: &AppWindow) {
        let panel = ui.global::<TrackTools>();
        panel.set_kinds(strings(KINDS.into_iter().map(native)));
        let weak = Rc::downgrade(self);
        panel.on_open_tools(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let stack = ui.get_dialog_stack();
            let from_playlist = stack.iter().last() == Some(DialogPage::Planning);
            if !from_playlist && stack.row_count() != 0 {
                return;
            }
            let p = ui.global::<TrackTools>();
            p.set_saved_playlist(from_playlist);
            {
                let mut state = c.track_tools.borrow_mut();
                state.open = true;
                state.library_key = None;
                if !state.ready && state.io.is_none() {
                    state.attempted = false;
                }
                p.set_status(Default::default());
                state.show_presets(&p);
            }
            c.poll_track_tools();
            ui.open_dialog(DialogPage::TrackTools);
        });

        macro_rules! bind {
            ($event:ident, |$c:ident, $s:ident, $p:ident $(, $arg:ident)*| $action:expr) => {{
                let weak = Rc::downgrade(self);
                panel.$event(move |$($arg),*| {
                    let Some(controller) = weak.upgrade() else { return };
                    let Some(view) = controller.ui.upgrade() else { return };
                    let $c = &*controller;
                    let mut borrow = controller.track_tools.borrow_mut();
                    let $s = &mut *borrow;
                    if !$s.open { return }
                    let $p = &view.global::<TrackTools>();
                    $p.set_status(Default::default());
                    let result: Result<(), String> = $action;
                    if let Err(message) = result { $p.set_status(message.into()); }
                    $s.controls($p);
                });
            }};
        }
        let weak = Rc::downgrade(self);
        panel.on_toggle_bank(move |deck| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let p = ui.global::<TrackTools>();
            {
                let mut state = c.track_tools.borrow_mut();
                if (!state.open && ui.get_dialog_stack().row_count() != 0)
                    || !(0..4).contains(&deck)
                    || (deck >= 2 && !ui.get_four_decks())
                {
                    return;
                }
                if let Err(message) = c.toggle_auto_bank(&mut state, deck) {
                    if state.open {
                        p.set_status(message.into());
                    } else {
                        ui.set_status(message.into());
                    }
                    return;
                }
                p.set_four_decks(ui.get_four_decks());
                state.controls(&p);
            }
            c.refresh();
            c.publish_performance_pads();
        });
        bind!(on_choose_preset, |_c, s, p, index| s.choose(p, index));
        bind!(on_edit_rule, |_c, s, p, slot, kind, nth, offset| s
            .edit(p, slot, kind, nth, offset));
        bind!(on_save_preset, |c, s, p, name| s.save(c, name));
        bind!(on_apply_preset, |c, s, p| s.apply(c));
        bind!(on_batch, |c, s, p, learn| s.start_batch(c, p, learn));
        bind!(on_confirm_batch, |c, s, p| s.confirm_batch(c));
        bind!(on_cancel_batch, |_c, s, p| {
            s.clear_report(p);
            Ok(())
        });
        bind!(on_preview, |c, s, p, highlight| s
            .listen(c, p, highlight, None));
        bind!(on_listen_at, |c, s, p, fraction| s.listen(
            c,
            p,
            false,
            Some(fraction)
        ));
        bind!(on_stop, |_c, s, p| {
            s.preview.stop();
            Ok(())
        });
        bind!(on_matches, |c, s, p, mode| s.rank(c, p, mode));
        bind!(on_pick, |c, s, p, index| s.pick(c, p, index));
        bind!(on_pick_report, |c, s, p, index| {
            if let Some(&id) = s.report_ids.get(index as usize).filter(|&&id| id > 0) {
                s.select(c, p, id);
            }
            Ok(())
        });
        let weak = Rc::downgrade(self);
        panel.on_dismiss(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            {
                let mut s = c.track_tools.borrow_mut();
                s.open = false;
                s.preview.stop();
                s.ranking.cancel();
                s.clear_report(&ui.global::<TrackTools>());
            }
            ui.close_dialog(DialogPage::TrackTools);
        });
    }

    pub(super) fn poll_track_tools(&self) {
        let mut state = self.track_tools.borrow_mut();
        if !state.open && state.attempted && state.io.is_none() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let p = ui.global::<TrackTools>();
        if let Err(message) = state.poll_catalog(self, &p) {
            p.set_status(message.into());
        }
        if state.open {
            p.set_four_decks(ui.get_four_decks());
            if let Err(message) = state.poll_browser(self, &p) {
                p.set_status(message.into());
            }
            if let Err(message) = state.poll_batch(self, &p) {
                p.set_status(message.into());
            }
        }
        state.controls(&p);
    }

    pub(super) fn automatic_cues_enabled(&self, id: DeckId) -> bool {
        self.track_tools.borrow().automatic[Self::grid_index(id)]
    }

    pub(super) fn active_hot_cues(&self, id: DeckId, path: &Path) -> HotCues {
        let i = Self::grid_index(id);
        let mut state = self.track_tools.borrow_mut();
        let revision = [self.track_section_revision(id), 0, 0, 0];
        // Prepare the overlay on load, including when manual pads are selected.
        if state.banks[i]
            .as_ref()
            .is_none_or(|b| b.revision != revision || b.path != path)
        {
            let track = self.library.borrow().track_id_for_path(path);
            let pattern = track
                .and_then(|key| state.catalog.assignments.get(&key))
                .and_then(|name| state.catalog.presets.get(name));
            let cues = project(&self.track_sections(id), pattern);
            state.banks[i] = Some(Bank {
                path: path.into(),
                revision,
                cues,
            });
        }
        if state.automatic[i] {
            state.banks[i]
                .as_ref()
                .map(|b| b.cues.clone())
                .unwrap_or_default()
        } else {
            self.library.borrow().hot_cues(path)
        }
    }

    /// Extra decks have no live phrase editor. Use the same stored analysis
    /// as the library, refreshing on either editor's map or catalog revision.
    pub(super) fn extra_automatic_cues(&self, index: usize, path: &Path) -> Option<HotCues> {
        let i = index + 2;
        let mut state = self.track_tools.borrow_mut();
        if !*state.automatic.get(i)? {
            return None;
        }
        let library = self.library.borrow();
        let revision = [
            library.revision(),
            library.analysis_revision(),
            self.saved_structure_revision(),
            self.library_generation.get(),
        ];
        if let Some(bank) = &state.banks[i] {
            if bank.path == path && bank.revision == revision {
                return Some(bank.cues.clone());
            }
        }
        let cues = library
            .track_id_for_path(path)
            .and_then(|id| library.track_by_id(id))
            .map(|track| {
                let pattern = state
                    .catalog
                    .assignments
                    .get(&track.id)
                    .and_then(|name| state.catalog.presets.get(name));
                project(&self.library_sections(track), pattern)
            })
            .unwrap_or_default();
        state.banks[i] = Some(Bank {
            path: path.into(),
            revision,
            cues: cues.clone(),
        });
        Some(cues)
    }

    fn toggle_auto_bank(&self, state: &mut State, deck: i32) -> Result<(), String> {
        if (2..4).contains(&deck) {
            state.automatic[deck as usize] = !state.automatic[deck as usize];
            return Ok(());
        }
        let id = if deck == 0 { DeckId::A } else { DeckId::B };
        let i = Self::grid_index(id);
        if self.hot_cue_holds.borrow()[i].is_some() {
            return Err("Release the current hot cue before triggering another".into());
        }
        if self.cue_editors.borrow()[i].is_some() {
            return Err("Save or cancel the existing cue draft".into());
        }
        self.engine.borrow().cancel_scheduled_cue(id);
        state.automatic[i] = !state.automatic[i];
        Ok(())
    }

    pub(super) fn reset_track_tools(&self) {
        let mut state = self.track_tools.borrow_mut();
        state.preview.stop();
        *state = State::default();
        if let Some(ui) = self.ui.upgrade() {
            let p = ui.global::<TrackTools>();
            state.controls(&p);
            state.clear_report(&p);
            ui.close_dialog(DialogPage::TrackTools);
        }
    }
}
