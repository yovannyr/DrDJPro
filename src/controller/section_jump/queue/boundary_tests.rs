use super::*;
use crate::test_support::wav_file;

#[test]
fn queued_jump_displays_only_the_outgoing_section_then_the_rendered_target() {
    i_slint_backend_testing::init_no_event_loop();
    let file = wav_file(4096, 48_000);
    for (looping, cancel) in [(false, false), (false, true), (true, false)] {
        let ui = AppWindow::new().unwrap();
        let (mixer, mut out) = rodio::mixer::mixer(2, 48_000);
        let engine = Rc::new(DualDeckEngine::from_mixer(mixer, 2, 48_000));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        let id = DeckId::A;
        engine.load_a(file.path()).unwrap();
        if looping {
            engine
                .restore_loop(id, Duration::ZERO, Duration::from_millis(200))
                .unwrap();
            engine.activate_loop(id).unwrap();
        }
        let mut q = Queue::default();
        q.sections.extend((0..4).map(|i| {
            let mut s = Section::new(i * 100, i * 100 + 100, "Intro");
            s.label = format!("part {i}");
            s.bar = i as u32 + 1;
            s.bars = 1;
            s
        }));
        q.revision = Some(c.track_section_revision(id));
        let cues = HotCues::default();
        let refresh =
            |q: &mut Queue, snap: &DeckSnapshot| q.refresh(&c, &ui, id, snap, true, &cues);
        let view = || ui.global::<SectionQueue>().get_left();
        let mut advance = |frames: usize| {
            assert_eq!(out.by_ref().take(frames * 2).count(), frames * 2);
        };
        engine.play(id);
        advance(48);
        let start = engine.snapshot(id);
        refresh(&mut q, &start);
        let target = q.sections[3].clone();
        q.edit(&c, id, &start, 3, 0, Some(Step::Jump(target)))
            .unwrap();
        refresh(&mut q, &start);
        let initial = view();
        assert_eq!(initial.active.as_str(), "part 0");
        assert!(initial.next.contains("part 3"));
        if looping {
            // A loop may span real section changes before its cursor wraps.
            advance(4_800);
            refresh(&mut q, &engine.snapshot(id));
            assert_eq!(view().active.as_str(), "part 1");
        } else {
            assert!(initial.boundary.contains("1–1"));
        }
        advance(4_800 - 48);
        let edge = engine.snapshot(id);
        refresh(&mut q, &edge);
        let pending = view();
        assert_eq!(
            pending.active.as_str(),
            if looping { "part 1" } else { "part 0" }
        );
        assert_eq!(pending.next, initial.next);
        assert_eq!(pending.boundary, initial.boundary);
        if cancel {
            q.cancel(&c, id, "Cancelled");
            refresh(&mut q, &edge);
            assert_eq!(view().active.as_str(), "part 1");
        }
        advance(1);
        // Simulate the audio thread completing between snapshot and poll.
        refresh(&mut q, &edge);
        let done = view();
        assert_eq!(
            done.active.as_str(),
            if cancel { "part 1" } else { "part 3" }
        );
        assert!(done.boundary.is_empty());
        assert_eq!(done.rows.row_count(), 0);
    }
}
