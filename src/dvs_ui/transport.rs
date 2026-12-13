//! Control-thread transport. Never integrate time spent waiting for new modulation.
use std::time::{Duration, Instant};

const GESTURE: Duration = Duration::from_millis(150);

pub(super) struct Motion {
    relative: bool,
    position: f64,
    pitch_range: f64,
    previous: Option<(Instant, f64, f64)>,
    speed: f64,
    reversal: Option<Instant>,
    jump: Option<Instant>,
}

impl Motion {
    pub(super) fn new(relative: bool, position: f64, range: i32) -> Self {
        Self {
            relative,
            position,
            pitch_range: match range {
                1 => 0.16,
                2 => 0.50,
                _ => 0.08,
            },
            previous: None,
            speed: 0.0,
            reversal: None,
            jump: None,
        }
    }

    pub(super) fn hold(&mut self, position: f64) {
        self.position = position;
        self.previous = None;
        self.reversal = None;
        self.jump = None;
        self.speed = 0.0;
    }

    fn recent(now: Instant, event: Option<Instant>) -> bool {
        event.is_some_and(|t| now.saturating_duration_since(t) < GESTURE)
    }

    /// The absolute position already includes the UI-tick extrapolation. Use the
    /// same clock in relative mode, without following absolute needle relocations.
    pub(super) fn apply(&mut self, now: Instant, seconds: f64, speed: f64) -> (f64, f64) {
        let mut dt = 0.0;
        if let Some((then, previous, velocity)) = self.previous {
            dt = now.saturating_duration_since(then).as_secs_f64();
            if speed.signum() != velocity.signum() {
                self.reversal = Some(now);
            }
            if (seconds - previous - velocity * dt).abs() > 0.080 {
                self.jump = Some(now);
            }
        }
        self.previous = Some((now, seconds, speed));

        // Limit normal forward pitch in REL only. Reverse, stopping and quick
        // changes of direction must follow hand movement at full speed.
        let rate =
            if self.relative && (0.5..=1.5).contains(&speed) && !Self::recent(now, self.reversal) {
                speed.clamp(1.0 - self.pitch_range, 1.0 + self.pitch_range)
            } else {
                speed
            };
        self.position = if self.relative {
            (self.position + dt * (self.speed + rate) * 0.5).max(0.0)
        } else {
            seconds
        };
        self.speed = rate;
        (self.position, rate)
    }

    pub(super) fn mode(&self) -> &'static str {
        if self.relative {
            "REL"
        } else {
            "ABS"
        }
    }

    pub(super) fn gesture(&self, now: Instant) -> &'static str {
        if Self::recent(now, self.jump) {
            "Needle jump"
        } else if self.speed < -1.35 {
            "Backspin"
        } else if Self::recent(now, self.reversal) {
            "Scratch"
        } else if self.speed < 0.0 {
            "Reverse"
        } else {
            "Forward"
        }
    }
}
