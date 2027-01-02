//! Explicit Prepare jobs share the existing single worker. Transport threads
//! never inspect this queue. Pause takes effect between tracks so a stalled
//! user interface cannot hold the cache writer or a live decoder open.
use super::*;
use crate::StemQueueRow;
use drdjpro_ui_spike::prepared_stems::CacheStatus;
use std::sync::atomic::AtomicUsize;

pub(super) const CHECK: i32 = 10;
pub(super) const PIN: i32 = 11;
pub(super) const RELEASE: i32 = 12;
pub(super) const RELEASE_SAVED: i32 = 13;

const QUEUED: u8 = 101;
const FAILED: u8 = 102;
const STALE: u8 = 103;
const MISSING: u8 = 104;
const PARTIAL: u8 = 105;
const STOPPED: u8 = 106;
const READY: u8 = 100;
const PAGE: usize = 6;
const NONE: usize = usize::MAX;

struct Row {
    title: String,
    state: AtomicU8,
}

pub(super) struct Batch {
    rows: Vec<Row>,
    paused: AtomicBool,
    pause_ms: std::sync::atomic::AtomicU64,
    next: AtomicUsize,
    dirty: AtomicBool,
}

impl Batch {
    pub fn new(sources: &[Source]) -> Self {
        Self {
            rows: sources
                .iter()
                .map(|s| Row {
                    title: s
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    state: AtomicU8::new(QUEUED),
                })
                .collect(),
            paused: AtomicBool::new(false),
            pause_ms: 0.into(),
            next: AtomicUsize::new(NONE),
            dirty: AtomicBool::new(true),
        }
    }

    pub(super) fn pause_for_audio(&self) -> bool {
        let changed = !self.paused.swap(true, Ordering::AcqRel);
        if changed {
            self.dirty.store(true, Ordering::Release);
        }
        changed
    }

    pub fn advance(
        &self,
        order: &mut std::collections::VecDeque<usize>,
        cancel: &AtomicBool,
    ) -> Result<usize, String> {
        while self.paused.load(Ordering::Acquire) {
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled".into());
            }
            let start = std::time::Instant::now();
            std::thread::sleep(std::time::Duration::from_millis(40));
            self.pause_ms
                .fetch_add(start.elapsed().as_millis() as u64, Ordering::Relaxed);
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        let priority = self.next.swap(NONE, Ordering::AcqRel);
        let index = if priority == NONE {
            None
        } else {
            order.iter().position(|v| *v == priority)
        };
        let selected = order.remove(index.unwrap_or(0)).ok_or("Empty stem queue")?;
        self.progress(selected, 0);
        Ok(selected)
    }

    pub(super) fn idle_seconds(&self) -> f64 {
        self.pause_ms.load(Ordering::Relaxed) as f64 / 1000.
    }
    fn prioritize(&self, index: usize) {
        if self
            .rows
            .get(index)
            .is_some_and(|r| r.state.load(Ordering::Acquire) == QUEUED)
        {
            self.next.store(index, Ordering::Release);
            self.dirty.store(true, Ordering::Release);
        }
    }
    pub fn progress(&self, index: usize, value: u8) {
        if self.rows[index].state.swap(value, Ordering::AcqRel) != value {
            self.dirty.store(true, Ordering::Release);
        }
    }
    pub fn finish(&self, index: usize, result: CacheStatus) {
        self.progress(
            index,
            match result {
                CacheStatus::Ready => READY,
                CacheStatus::Missing => MISSING,
                CacheStatus::Stale => STALE,
                CacheStatus::Partial => PARTIAL,
                CacheStatus::Invalid => FAILED,
            },
        );
    }
    pub fn stop(&self) {
        for row in &self.rows {
            if matches!(row.state.load(Ordering::Acquire), QUEUED | 0..=99) {
                row.state.store(STOPPED, Ordering::Release);
            }
        }
        self.paused.store(false, Ordering::Release);
        self.dirty.store(true, Ordering::Release);
    }

    fn visible(&self, filter: i32) -> impl Iterator<Item = (usize, &Row, u8)> {
        self.rows.iter().enumerate().filter_map(move |(i, row)| {
            let value = row.state.load(Ordering::Acquire);
            let show = match filter {
                1 => value == READY,
                2 => value == PARTIAL,
                3 => value == MISSING,
                4 => value == QUEUED,
                5 => value < READY,
                6 => value == FAILED,
                7 => value == STALE,
                8 => value == STOPPED,
                _ => true,
            };
            show.then_some((i, row, value))
        })
    }

    pub fn paint(&self, d: &StemDialog<'_>, force: bool) {
        if !self.dirty.swap(false, Ordering::AcqRel) && !force {
            return;
        }
        let filter = d.get_filter_index();
        let count = if filter == 0 {
            self.rows.len()
        } else {
            self.visible(filter).count()
        };
        let pages = count.div_ceil(PAGE).max(1);
        let page = (d.get_queue_page().max(0) as usize).min(pages - 1);
        let next = self.next.load(Ordering::Acquire);
        let rows = self
            .visible(filter)
            .skip(page * PAGE)
            .take(PAGE)
            .map(|(i, row, status)| StemQueueRow {
                index: i as i32,
                title: row.title.as_str().into(),
                status: status.into(),
                priority: i == next,
            })
            .collect::<Vec<_>>();
        d.set_queue_rows(slint::ModelRc::new(VecModel::from(rows)));
        d.set_queue_page(page as i32);
        d.set_queue_pages(pages as i32);
        d.set_matching(count as i32);
        d.set_paused(self.paused.load(Ordering::Acquire));
    }
}

impl AudioController {
    pub(super) fn wire_batch(self: &Rc<Self>, d: &StemDialog<'_>) {
        let weak = Rc::downgrade(self);
        d.on_queue_control(move |action, index| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let d = ui.global::<StemDialog>();
            if action == 0 {
                c.batch_preview(&d, true);
                return;
            }
            let s = c.stems.borrow();
            let Some(batch) = &s.batch else { return };
            match action {
                1 if s.job.as_ref().is_some_and(|j| j.op == 1) => {
                    if batch.paused.load(Ordering::Acquire) {
                        if let Err(reason) = s.guard.admit(&c.engine.borrow()) {
                            d.set_status(reason.into());
                            return;
                        }
                    }
                    batch.paused.fetch_xor(true, Ordering::AcqRel);
                }
                2 if s.job.as_ref().is_some_and(|j| j.op == 1) => batch.prioritize(index as usize),
                _ => {}
            }
            batch.paint(&d, true);
        });
    }

    pub(super) fn batch_preview(&self, d: &StemDialog<'_>, clear: bool) {
        let mut s = self.stems.borrow_mut();
        if s.job.is_some() {
            return;
        }
        if clear {
            s.batch = None;
            d.set_queue_rows(Default::default());
            d.set_matching(0);
            d.set_queue_page(0);
            d.set_queue_pages(1);
            d.set_filter_index(0);
            d.set_paused(false);
        }
        d.set_batch_estimate(
            match self.batch_sources(d.get_scope_index(), false) {
                Ok(sources) => forecast(&sources, s.ratio, s.capacity),
                Err(e) => e,
            }
            .into(),
        );
    }

    pub(super) fn batch_sources(&self, scope: i32, pinning: bool) -> Result<Vec<Source>, String> {
        let generation = self.library_generation.get();
        let lib = self.library.borrow();
        let entries: Vec<(i32, PathBuf)> = match scope {
            0 => self
                .analysis_marks
                .borrow()
                .iter()
                .map(|(&id, path)| (id, path.clone()))
                .collect(),
            1 => self.playlist_cue_sources()?,
            2 => {
                if lib.active_crate() <= 0 {
                    return Err("Select a crate in Library.".into());
                }
                let mut spec = lib.search_spec(generation);
                spec.page_index = self.library_page.get();
                let slot = self.search_worker.borrow();
                let worker = slot.as_ref().ok_or("Search unavailable")?;
                if worker.wanted.is_some() || worker.published.as_ref() != Some(&spec) {
                    return Err("Searching library…".into());
                }
                worker
                    .published_ids
                    .iter()
                    .filter_map(|&id| lib.track_by_id(id).map(|t| (id, t.path.clone())))
                    .collect()
            }
            _ => return Err("Unknown Prepare selection".into()),
        };
        let mut sources = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (id, path) in entries {
            let Some(track) = lib
                .track_by_id(id)
                .filter(|t| t.available && t.path == path)
            else {
                if pinning {
                    return Err("Resolve missing playlist tracks before pinning.".into());
                }
                continue;
            };
            if seen.insert(id) {
                sources.push(Source::new(
                    &lib,
                    path,
                    track.metadata.duration_ms.unwrap_or(0) as f64 / 1000.,
                ));
            }
        }
        if sources.is_empty() {
            return Err("Select available tracks first.".into());
        }
        Ok(sources)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Capacity {
    pub budget: u64,
    pub used: u64,
    pub free: Option<u64>,
}

pub(super) fn capacity(used: u64) -> Result<Capacity, String> {
    use drdjpro_ui_spike::prepared_stems::{cache_budget, cache_directory};
    let root = cache_directory().map_err(|e| e.to_string())?;
    let free = root
        .ancestors()
        .find_map(|p| crate::recording::catalog::available(p).ok());
    Ok(Capacity {
        used,
        free,
        budget: cache_budget().map_err(|e| e.to_string())?,
    })
}

pub(super) fn forecast(
    sources: &[Source],
    ratio: Option<f64>,
    capacity: Option<Capacity>,
) -> String {
    let mut seconds = 0.;
    let mut largest = 0.;
    for s in sources {
        if s.seconds <= 0. || !s.seconds.is_finite() {
            return format!("{} · duration and space unknown", sources.len());
        }
        seconds += s.seconds;
        largest = f64::max(largest, s.seconds);
    }
    let bytes = |time: f64| (time * f64::from(RATE) * 32.).ceil() as u64;
    let sets = bytes(seconds).saturating_add((sources.len() as u64).saturating_mul(16384));
    let stage = bytes(largest).saturating_add(16384);
    let mut value = format!(
        "{} · ≈ {:.0} s ({}) · ≤ {:.1} MiB + {:.1} MiB staging",
        sources.len(),
        seconds * ratio.unwrap_or(1.),
        if ratio.is_some() {
            "measured"
        } else {
            "1× estimate"
        },
        sets as f64 / 1048576.,
        stage as f64 / 1048576.
    );
    if let Some(cap) = capacity {
        if cap.used.saturating_add(sets) > cap.budget {
            value.push_str(" · cache limit");
        }
        if cap
            .free
            .is_some_and(|free| free < sets.saturating_add(stage).saturating_add(256 << 20))
        {
            value.push_str(" · low disk space");
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prep_queue_order_filter_relocation_cancellation_forecast_and_filters() {
        let samples: Vec<_> = (0..20)
            .map(|i| Source {
                path: format!("test{i}.wav").into(),
                seconds: 240.,
                binding: None,
            })
            .collect();
        let forecast = forecast(
            &samples,
            Some(0.5),
            Some(Capacity {
                budget: 1024 << 20,
                used: 0,
                free: Some(128 << 20),
            }),
        );
        assert!(
            forecast.contains("2400 s")
                && forecast.contains("cache limit")
                && forecast.contains("low disk space")
                && forecast.contains("323.0 MiB staging"),
            "{forecast}"
        );
        let q = Batch::new(&samples);
        let mut order = (0..20).collect();
        let flag = AtomicBool::new(false);
        q.prioritize(15);
        assert_eq!(q.advance(&mut order, &flag).unwrap(), 15);
        q.finish(15, CacheStatus::Ready);
        assert_eq!(q.advance(&mut order, &flag).unwrap(), 0);
        q.progress(0, 42);
        assert_eq!(q.visible(5).next().unwrap().2, 42);
        q.finish(0, CacheStatus::Partial);
        q.paused.store(true, Ordering::Release);
        flag.store(true, Ordering::Release);
        assert!(q.advance(&mut order, &flag).is_err());
        q.stop();
        assert_eq!(q.visible(8).count(), 18);
        assert_eq!(q.visible(2).count(), 1);
        assert_eq!(q.visible(1).count(), 1);
        assert_eq!(q.visible(4).count(), 0);
    }
}
