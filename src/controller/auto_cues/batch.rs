//! Read the complete filtered crate off-thread, project a bounded number of maps
//! per UI tick, then wait for explicit confirmation before committing one recipe.
use super::*;
use crate::library::SearchSpec;
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct Examples(BTreeMap<(usize, String, u32), Vec<u16>>);

impl Examples {
    fn observe(&mut self, manual: &HotCues, sections: &[Section]) -> usize {
        let mut count = 0;
        for (i, cue) in manual.slots().iter().enumerate() {
            let Some(cue) = cue else { continue };
            let ms = cue.position().as_millis() as u64;
            let Some(n) = sections.iter().position(|s| s.contains(ms)) else {
                continue;
            };
            let s = &sections[n];
            let occurrence = sections[..=n].iter().filter(|v| v.kind == s.kind).count();
            let offset = ((ms - s.start).saturating_mul(1000) / (s.end - s.start)).min(999);
            self.0
                .entry((i, s.kind.clone(), occurrence as u32))
                .or_default()
                .push(offset as u16);
            count += 1;
        }
        count
    }

    /// Majority section/occurrence per pad, stable lexical tie break, median offset.
    fn finish(self) -> Pattern {
        let mut counts = [0; SLOT_COUNT];
        let mut pattern = Pattern::default();
        for ((i, kind, occurrence), mut offsets) in self.0 {
            if offsets.len() > counts[i] {
                counts[i] = offsets.len();
                let middle = offsets.len() / 2;
                let offset = *offsets.select_nth_unstable(middle).1;
                pattern[i] = Some(Rule {
                    kind,
                    occurrence,
                    offset,
                });
            }
        }
        pattern
    }
}

pub(super) struct Proposal {
    spec: SearchSpec,
    playlist: Option<(i64, i64)>,
    revision: u64,
    analysis_revision: u64,
    structure_revision: u64,
    tracks: Vec<i32>,
    preset: Option<String>,
}

impl Proposal {
    fn current(&self, c: &AudioController) -> bool {
        let lib = c.library.borrow();
        self.revision == lib.revision()
            && self.analysis_revision == lib.analysis_revision()
            && self.structure_revision == c.saved_structure_revision()
            && self.spec.generation == c.library_generation.get()
            && match self.playlist {
                Some(id) => c.open_mix_identity().ok() == Some(id),
                None => self.spec == lib.search_spec(c.library_generation.get()),
            }
    }
}

type Sources = VecDeque<(i32, Option<String>)>;

pub(super) struct Batch {
    proposal: Proposal,
    learn: Option<Examples>,
    checks: Lane<Sources>,
    scanned: Arc<AtomicUsize>,
    total: usize,
    queue: Option<Sources>,
    report: Rc<VecModel<SharedString>>,
    report_ids: Vec<i32>,
}

impl Batch {
    fn start(
        c: &AudioController,
        p: &TrackTools<'_>,
        learn: bool,
        preset: Option<String>,
    ) -> Result<Self, String> {
        let playlist = p
            .get_saved_playlist()
            .then(|| c.open_mix_identity())
            .transpose()?;
        let saved = playlist.map(|_| c.playlist_cue_sources()).transpose()?;
        let library = c.library.borrow();
        let projection = saved.is_none().then(|| library.search_projection());
        let spec = library.search_spec(c.library_generation.get());
        let proposal = Proposal {
            playlist,
            spec: spec.clone(),
            revision: library.revision(),
            analysis_revision: library.analysis_revision(),
            structure_revision: c.saved_structure_revision(),
            tracks: Vec::new(),
            preset,
        };
        let report = Rc::new(VecModel::default());
        p.set_report(report.clone().into());
        let scanned = Arc::new(AtomicUsize::new(0));
        let progress = scanned.clone();
        let mut checks = Lane::default();
        checks.submit(Box::new(move |cancel| {
            cancel.check()?;
            let mut queue = VecDeque::new();
            let mut inspect = |id: i32, path: &Path| -> Result<(), String> {
                cancel.check()?;
                let missing = (id <= 0 || !path.is_file()).then(|| {
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
                queue.push_back((id, missing));
                progress.store(queue.len(), Ordering::Relaxed);
                Ok(())
            };
            if let Some(rows) = saved {
                for (id, path) in rows {
                    inspect(id, &path)?;
                }
            } else if let Some(projection) = projection {
                for (id, path) in projection.cue_sources(&spec) {
                    inspect(id, path)?;
                }
            }
            Ok(queue)
        }));
        Ok(Self {
            proposal,
            learn: learn.then(Examples::default),
            checks,
            scanned,
            total: 0,
            queue: None,
            report,
            report_ids: Vec::new(),
        })
    }

    fn advance(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
        recipe: Option<&Pattern>,
    ) -> Result<bool, String> {
        if self.queue.is_none() {
            let Some(result) = self.checks.poll() else {
                p.set_progress(format!("{} …", self.scanned.load(Ordering::Relaxed)).into());
                return Ok(false);
            };
            let queue = result?;
            self.total = queue.len();
            self.queue = Some(queue);
        }
        let Some(queue) = &mut self.queue else {
            return Ok(false);
        };
        let library = c.library.borrow();
        if self.proposal.revision != library.revision()
            || self.proposal.spec.generation != c.library_generation.get()
        {
            return Err("The library changed. Preview the list again.".into());
        }
        // Keep cancellation responsive even for a long playlist.
        for _ in 0..2 {
            let Some((id, missing)) = queue.pop_front() else {
                break;
            };
            if let Some(name) = missing {
                self.report_ids.push(0);
                self.report
                    .push(format!("{} · {name}", native("File missing")).into());
                continue;
            }
            let Some(track) = library.track_by_id(id) else {
                return Err("The library changed. Preview the list again.".into());
            };
            let detail = if !track.available {
                native("File missing")
            } else {
                let sections = c.library_sections(track);
                if let Some(examples) = self.learn.as_mut() {
                    let n = examples.observe(&track.hot_cues, &sections);
                    format!("{n} {}", native("Hot Cues"))
                } else {
                    let bank = project(&sections, recipe);
                    let hits = bank.slots().iter().flatten().count();
                    if hits > 0 || recipe.is_none() {
                        self.proposal.tracks.push(id);
                    }
                    if hits == 0 && recipe.is_some() {
                        native("No matching section.")
                    } else {
                        format!("{hits} ◆")
                    }
                }
            };
            self.report_ids.push(id);
            self.report
                .push(format!("{detail} · {}", track.display_title()).into());
        }
        p.set_progress(format!("{} / {}", self.total - queue.len(), self.total).into());
        Ok(queue.is_empty())
    }
}

impl State {
    pub(super) fn clear_report(&mut self, p: &TrackTools<'_>) {
        self.batch = None;
        self.proposal = None;
        self.report_ids.clear();
        p.set_report(Default::default());
        p.set_progress(Default::default());
    }

    pub(super) fn start_batch(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
        learn: bool,
    ) -> Result<(), String> {
        if self.io.is_some() || (!learn && (!self.ready || self.draft.is_some())) {
            return Err("Automatic cue storage is not ready.".into());
        }
        self.clear_report(p);
        self.batch = Some(Batch::start(c, p, learn, self.preset.clone())?);
        Ok(())
    }

    pub(super) fn poll_batch(
        &mut self,
        c: &AudioController,
        p: &TrackTools<'_>,
    ) -> Result<(), String> {
        let Some(mut work) = self.batch.take() else {
            return Ok(());
        };
        if !work.advance(c, p, self.pattern())? {
            self.batch = Some(work);
            return Ok(());
        }
        if !work.proposal.current(c) {
            return Err("The library changed. Preview the list again.".into());
        }
        self.report_ids = work.report_ids;
        if let Some(examples) = work.learn {
            let draft = examples.finish();
            if draft.iter().all(Option::is_none) {
                return Err("No matching section.".into());
            }
            self.draft = Some(draft);
            self.show_rules(p);
        } else if work.proposal.tracks.is_empty() {
            return Err("No matching section.".into());
        } else {
            self.proposal = Some(work.proposal);
        }
        Ok(())
    }

    pub(super) fn confirm_batch(&mut self, c: &AudioController) -> Result<(), String> {
        let proposal = self
            .proposal
            .take()
            .ok_or("Invalid automatic cue preset.")?;
        if !proposal.current(c) || proposal.preset != self.preset || self.draft.is_some() {
            return Err("The library changed. Preview the list again.".into());
        }
        self.request(c, Action::Assign(proposal.tracks, proposal.preset))
    }
}
