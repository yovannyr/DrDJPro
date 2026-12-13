use super::*;

impl Capture {
    pub(super) fn actions(&self) -> usize {
        self.receipts.len() + self.changes
    }

    /// Keep only edits consumed by the voice before the next trigger took over.
    pub(super) fn finish(self, end: u64) -> Take {
        let start = self.start;
        let mut triggers = Vec::with_capacity(self.actions());
        let mut played = self
            .receipts
            .into_iter()
            .filter_map(|(receipt, slice)| {
                let frame = receipt.first.load(Ordering::Acquire);
                (frame >= start && frame < start.saturating_add(end))
                    .then_some((frame, receipt, slice))
            })
            .peekable();
        while let Some((first, receipt, slice)) = played.next() {
            let until = played
                .peek()
                .map_or_else(|| start.saturating_add(end), |p| p.0);
            triggers.push(Trigger {
                frame: first - start,
                slice,
                update: false,
            });
            for (at, slice) in receipt.edits() {
                if at >= first && at < until {
                    triggers.push(Trigger {
                        frame: at - start,
                        slice,
                        update: true,
                    });
                }
            }
        }
        Take {
            started_at: self.started_at,
            rate: self.rate,
            end,
            triggers,
        }
    }
}

pub(super) fn color(index: u8) -> [u8; 3] {
    match index {
        1 => [227, 89, 92],
        2 => [237, 154, 67],
        3 => [241, 210, 92],
        4 => [87, 198, 155],
        5 => [82, 166, 236],
        6 => [168, 119, 234],
        7 => [232, 118, 175],
        _ => [136, 158, 185],
    }
}

pub(super) fn timeline(slices: &[Slice]) -> ModelRc<f32> {
    let len = |s: &Slice| (s.end - s.start) as f64;
    let total = slices.iter().map(len).sum::<f64>().max(1.);
    let mut at = 0.;
    let mut starts = Vec::with_capacity(slices.len() + 1);
    for slice in slices {
        starts.push((at / total) as f32);
        at += len(slice);
    }
    starts.push(1.);
    Rc::new(VecModel::from(starts)).into()
}

pub(super) fn preview(pattern: &Pattern, rate: u32) -> String {
    let duration = pattern
        .slices
        .iter()
        .map(|s| (s.end - s.start) as f64)
        .sum::<f64>()
        / f64::from(rate);
    let mut label = format!(
        "{} · {} × · {:.2} s{}",
        pattern.name,
        pattern.slices.len(),
        duration,
        if pattern.repeat { " ↻" } else { "" }
    );
    if !pattern.description.is_empty() {
        label.push_str(" · ");
        label.push_str(&pattern.description);
    }
    label
}

pub(super) fn apply_fx(e: &mut Editor, fx: Fx, gain: Option<u16>) -> Result<(), String> {
    if e.selected.is_empty() {
        return Err("Select one or more slices.".into());
    }
    let apply = |s: &mut Slice| {
        s.fx = fx;
        if let Some(value) = gain {
            s.gain = value;
        }
    };
    if let (Playback::Trigger(id), Some(position)) = (e.playback, &e.position) {
        if e.selected.contains(&id) && !position.done.load(Ordering::Acquire) {
            if let Some(mut slice) = e.project.slices.iter().find(|s| s.id == id).copied() {
                if e.take
                    .as_ref()
                    .is_some_and(|t| t.actions() >= remix::MAX_EVENTS)
                {
                    return Err("Take event limit reached. Finish the take.".into());
                }
                apply(&mut slice);
                position.update_slice(slice)?;
                if let Some(t) = &mut e.take {
                    t.changes += 1;
                }
            }
        }
    }
    for slice in &mut e.project.slices {
        if e.selected.contains(&slice.id) {
            apply(slice);
        }
    }
    Ok(())
}

pub(super) fn apply_details(e: &mut Editor, d: &RemixDialog<'_>) -> Result<(), String> {
    if e.selected.is_empty() {
        return Err("Select one or more slices.".into());
    }
    let label = d.get_slice_label();
    let label = label.trim();
    if label.chars().count() > 48 || label.chars().any(char::is_control) {
        return Err("Use up to 48 printable characters for a slice label.".into());
    }
    for slice in &mut e.project.slices {
        if !e.selected.contains(&slice.id) {
            continue;
        }
        slice.tint = d.get_tint().clamp(0, 7) as u8;
        slice.looped = d.get_looped();
        if label.is_empty() {
            e.project.labels.remove(&slice.id);
        } else {
            e.project.labels.insert(slice.id, label.to_owned());
        }
    }
    Ok(())
}
