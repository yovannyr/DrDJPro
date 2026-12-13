//! Video uses the source clock of its matching DJ deck, including tempo changes.
//! The existing asynchronous loader owns decoding. Only one request per video
//! deck may wait for it, with a private cancellation token once started.
use super::{deck_id, AppWindow, AudioController, Deck, Instant, VideoMixer};
use crate::cancellation::Cancellation;
use std::{sync::Arc, time::Duration};

pub(super) struct LinkRequest {
    play: bool,
    replace: bool,
    job: Option<(u64, Cancellation)>,
}

fn toggle(ui: &AppWindow, i: usize) {
    if i == 0 {
        ui.invoke_toggle_left();
    } else {
        ui.invoke_toggle_right();
    }
}

fn seek_audio(c: &AudioController, i: usize, target: Duration) -> Result<(), String> {
    let id = deck_id(i);
    c.cancel_temporary_hold(id)?;
    c.engine.borrow().seek_position(id, target)?;
    c.cancel_nudge(id);
    c.refresh();
    Ok(())
}

impl Deck {
    pub(super) fn cancel_link(&mut self) {
        if let Some((_, cancel)) = self.linking.take().and_then(|req| req.job) {
            cancel.request();
        }
    }

    pub(super) fn loading_audio(&self) -> bool {
        self.linking.as_ref().is_some_and(|req| req.job.is_some())
    }

    pub(super) fn request_link(&mut self, play: bool, replace: bool) {
        self.audio_off = false;
        self.linking = Some(LinkRequest {
            play,
            replace,
            job: None,
        });
    }

    pub(super) fn poll_link(
        &mut self,
        c: &AudioController,
        ui: &AppWindow,
        i: usize,
        p: &VideoMixer<'_>,
        loader_owned: bool,
    ) -> bool {
        let Some(mut req) = self.linking.take() else {
            return false;
        };
        let Some(media) = &self.media else {
            return false;
        };
        let id = deck_id(i);
        if let Some((generation, cancel)) = &req.job {
            if cancel.is_cancelled() || c.load_generation.get() != *generation {
                p.set_status("Video audio is unlinked.".into());
                return false;
            }
            if c.pending.borrow().is_some() {
                self.linking = Some(req);
                return false;
            }
        } else if loader_owned
            || c.pending.borrow().is_some()
            || c.pending_import.borrow().is_some()
        {
            self.linking = Some(req);
            return false;
        }
        let snap = c.engine.borrow().snapshot(id);
        if snap.path.as_deref() != Some(media.path.as_path()) {
            if req.job.is_some() {
                p.set_status("Video audio could not be linked.".into());
                return false;
            }
            if snap.loaded && !req.replace {
                // Automatic play must leave an unrelated track untouched.
                self.running = Some(Instant::now());
                self.rate = 1.;
                p.set_status("Audio deck occupied. Playing video only.".into());
                return true;
            }
            if snap.playing {
                p.set_status("Pause deck before replacing its track".into());
                return false;
            }
            let path = media.path.clone();
            c.start_load(id, Arc::new(move || Some(path.clone())), 0.);
            if let Some(cancel) = c.pending_cancel.borrow().clone() {
                req.job = Some((c.load_generation.get(), cancel));
                self.linking = Some(req);
            } else {
                p.set_status("Video audio could not be linked.".into());
            }
            return false;
        }

        // A running audio deck is authoritative. Never rewind or toggle it
        // merely because the same video was attached to it.
        if !snap.playing {
            let at = Duration::from_secs_f64(self.clock(Instant::now()));
            if let Err(e) = seek_audio(c, i, at.min(snap.duration)) {
                p.set_status(e.into());
                return false;
            }
            self.audio_tail = at >= snap.duration && snap.duration.as_secs_f64() < media.duration;
            if req.play && self.audio_tail {
                self.position = at.as_secs_f64();
                self.running = Some(Instant::now());
            } else if req.play {
                toggle(ui, i);
            }
        }
        self.linked = true;
        p.set_status(Default::default());
        true
    }

    pub(super) fn jump(
        &mut self,
        c: &AudioController,
        ui: &AppWindow,
        i: usize,
        seconds: f64,
    ) -> Result<(), String> {
        let Some(media) = &self.media else {
            return Ok(());
        };
        let target = seconds.clamp(0., media.duration);
        if self.linked {
            let snap = c.engine.borrow().snapshot(deck_id(i));
            if snap.path.as_deref() == Some(media.path.as_path()) {
                let at = Duration::from_secs_f64(target);
                seek_audio(c, i, at.min(snap.duration))?;
                let resume = self.audio_tail && self.running.is_some() && !snap.playing;
                self.audio_tail =
                    at >= snap.duration && snap.duration.as_secs_f64() < media.duration;
                if resume && !self.audio_tail {
                    toggle(ui, i);
                }
            }
        }
        self.position = target;
        self.running = self.running.map(|_| Instant::now());
        Ok(())
    }

    pub(super) fn transport(
        &mut self,
        c: &AudioController,
        ui: &AppWindow,
        i: usize,
        p: &VideoMixer<'_>,
        delta: i32,
    ) -> Result<(), String> {
        let Some(media) = &self.media else {
            return Ok(());
        };
        let now = Instant::now();
        let pos = self.clock(now);
        if delta != 0 {
            return self.jump(c, ui, i, pos + f64::from(delta));
        }
        if self.linking.is_some() {
            self.cancel_link();
            p.set_status("Video audio is unlinked.".into());
            return Ok(());
        }
        if self.linked
            && c.engine.borrow().snapshot(deck_id(i)).path.as_deref() == Some(media.path.as_path())
        {
            if !self.audio_tail {
                toggle(ui, i);
                return Ok(());
            }
            if pos >= media.duration {
                self.jump(c, ui, i, 0.)?;
                if !c.engine.borrow().snapshot(deck_id(i)).playing {
                    toggle(ui, i);
                }
                return Ok(());
            }
        }
        self.position = if pos >= media.duration { 0. } else { pos };
        if self.running.is_some() {
            self.running = None;
        } else if !self.linked && media.audio && !self.audio_off {
            self.request_link(true, false);
            p.set_status("Loading video audio…".into());
        } else {
            self.running = Some(now);
            self.rate = 1.;
        }
        Ok(())
    }

    pub(super) fn follow_audio(
        &mut self,
        c: &AudioController,
        i: usize,
        p: &VideoMixer<'_>,
        now: Instant,
    ) -> bool {
        if !self.linked {
            return false;
        }
        let Some(media) = &self.media else {
            return false;
        };
        let snap = c.engine.borrow().snapshot(deck_id(i));
        if snap.path.as_deref() != Some(media.path.as_path()) {
            self.linked = false;
            self.audio_tail = false;
            self.position = self.clock(now);
            self.running = None;
            p.set_status("Video audio is unlinked.".into());
            return true;
        }
        let pos = snap.position.as_secs_f64().min(media.duration);
        // Keep a longer picture running silently. A subsequent audio seek
        // or restart takes over the clock again.
        if !snap.playing && snap.position >= snap.duration && pos < media.duration {
            if self.audio_tail {
                return false;
            }
            self.audio_tail = true;
            self.position = pos;
            self.running = self.running.map(|_| now);
            return true;
        }
        let rate = snap.effective_speed.max(0.);
        let changed = self.audio_tail
            || self.running.is_some() != snap.playing
            || self.rendered_clock.is_some_and(|(at, start, speed)| {
                let elapsed = now.saturating_duration_since(at).as_secs_f64();
                (pos - (start + elapsed * speed).min(media.duration)).abs() > 0.15
            })
            || (rate - self.rate).abs() > 0.002;
        self.audio_tail = false;
        self.position = pos;
        self.running = snap.playing.then_some(now);
        self.rate = rate;
        changed
    }
}
