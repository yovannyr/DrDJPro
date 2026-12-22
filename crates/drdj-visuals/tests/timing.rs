use drdj_visuals::*;
use std::time::{Duration, Instant};
#[test]
fn variable_grid_seek_pause_and_tie_breaks() {
    let now = Instant::now();
    for bpm in [90., 120., 150.] {
        let period = Duration::from_secs_f64(60. / bpm);
        let b = Beat {
            at: now + Duration::from_millis(233),
            period,
            level: 0.6,
            leader: false,
        };
        let both = [Some(b); 2];
        assert_eq!(reference(both, BeatSource::Auto, None).unwrap().0, 0);
        assert_eq!(reference(both, BeatSource::Auto, Some(1)).unwrap().0, 1);
        assert!(reference([None, Some(b)], BeatSource::A, None).is_none());
        assert!(reference(
            [Some(Beat { level: 0., ..b }), None],
            BeatSource::Auto,
            None
        )
        .is_none());
        for seconds in [15, 30, 60] {
            let mut clock = Clock::default();
            clock.start(now, seconds);
            let due = clock.due().unwrap();
            let mut gate = Gate::default();
            let expected =
                b.at + period * ((due - b.at).as_nanos().div_ceil(period.as_nanos()) as u32);
            let mut current = due - Duration::from_millis(70);
            let frame = Duration::from_millis(33);
            while !gate.ready(current, due, Some((0, b)), Duration::ZERO) {
                current += frame;
            }
            assert!(current >= expected && current - expected < frame);
            let mut seek = Gate::default();
            assert!(!seek.ready(due - frame, due, Some((0, b)), Duration::ZERO));
            let changed = Beat {
                at: due + Duration::from_millis(90),
                ..b
            };
            assert!(!seek.ready(due, due, Some((1, changed)), Duration::ZERO));
            assert!(seek.ready(changed.at, due, Some((1, changed)), Duration::ZERO));
            assert!(seek.ready(due, due, None, Duration::ZERO));
            clock.restart_if_running(current, seconds);
            assert_eq!(
                clock.remaining(current),
                Some(Duration::from_secs(seconds.into()))
            );
            clock.stop();
            clock.restart_if_running(current, seconds);
            assert!(clock.due().is_none());
        }
    }
}
