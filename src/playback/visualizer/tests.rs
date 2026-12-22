use super::{Producer, Reader, CAPACITY, MAX_AGE};
use std::{
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

#[test]
fn overflow_drops_whole_new_frames_and_backlog_age_includes_drops() {
    let mut producer = Producer::new(44_100);
    let now = Instant::now();
    let mut reader = Reader::claim(&producer.feed, now).unwrap();
    assert!(Reader::claim(&producer.feed, now).is_none());
    let stats = crate::test_alloc::measured_heap(|| {
        for value in 0..CAPACITY + 17 {
            producer.frame([value as f32, -(value as f32)]);
        }
    });
    assert_eq!(
        (stats.allocations, stats.reallocations, stats.deallocations),
        (0, 0, 0)
    );
    assert_eq!(producer.feed.dropped.load(Ordering::Acquire), 17);
    let mut pcm = Vec::new();
    reader.drain(now, &mut pcm);
    let start = CAPACITY + 17 - 4410;
    assert_eq!(pcm.len(), 2 * (CAPACITY - start));
    for (i, &pair) in pcm.as_chunks::<2>().0.iter().enumerate() {
        let value = (start + i) as f32;
        assert_eq!(pair, [value, -value]);
    }
    pcm.clear();
    producer.frame([0.75, -0.5]);
    reader.drain(now, &mut pcm);
    assert_eq!(pcm, [0.75, -0.5]);
}

#[test]
fn stale_input_and_previous_sessions_cannot_replay_after_a_stall() {
    let mut producer = Producer::new(44_100);
    let feed = Arc::downgrade(&producer.feed);
    let now = Instant::now();
    let mut reader = Reader::claim(&producer.feed, now).unwrap();
    let mut pcm = Vec::new();
    producer.frame([0.5, 0.75]);
    let later = now + 2 * MAX_AGE;
    reader.drain(later, &mut pcm);
    assert!(pcm.is_empty());
    producer.frame([0.25, 0.5]);
    drop(reader);
    let written = producer.written;
    producer.frame([1., 1.]);
    assert_eq!(producer.written, written);
    let mut next = Reader::claim(&producer.feed, later).unwrap();
    producer.frame([-0.25, -0.5]);
    next.drain(later, &mut pcm);
    assert_eq!(pcm, [-0.25, -0.5]);
    drop(producer);
    assert!(feed.upgrade().is_some());
    drop(next);
    assert!(feed.upgrade().is_none());
}

#[test]
fn consumer_preserves_rate_and_fractional_phase_across_irregular_batches() {
    let mut producer = Producer::new(48_000);
    let now = Instant::now();
    let mut reader = Reader::claim(&producer.feed, now).unwrap();
    let mut pcm = Vec::new();
    for i in 1..=4_800 {
        let sample = i as f32 / 4800.;
        producer.frame([sample, -sample]);
        if i % 73 == 0 {
            reader.drain(now, &mut pcm);
        }
    }
    reader.drain(now, &mut pcm);
    assert_eq!(pcm.len(), 2 * 4410);
    for (index, &pair) in pcm.as_chunks::<2>().0.iter().enumerate() {
        assert!((pair[0] - (index + 1) as f32 / 4410.).abs() < 1e-6);
        assert_eq!(pair[0], -pair[1]);
    }
}

#[test]
fn interrupted_input_resets_fractional_phase_before_fresh_audio() {
    let mut producer = Producer::new(48_000);
    let now = Instant::now();
    let mut reader = Reader::claim(&producer.feed, now).unwrap();
    let mut pcm = Vec::new();
    producer.frame([0.75, -0.5]);
    reader.drain(now, &mut pcm);
    reader.drain(now + MAX_AGE, &mut pcm);
    producer.frame([-0.25, 0.125]);
    reader.drain(now + 2 * MAX_AGE, &mut pcm);
    assert!(pcm.is_empty());
    producer.frame([-0.25, 0.125]);
    reader.drain(now + 2 * MAX_AGE, &mut pcm);
    assert_eq!(pcm, [-0.25, 0.125]);
}

#[test]
fn concurrent_wraps_publish_only_complete_ordered_stereo_pairs() {
    let mut producer = Producer::new(44_100);
    let now = Instant::now();
    let mut reader = Reader::claim(&producer.feed, now).unwrap();
    let mut pcm = Vec::new();
    for round in 0..4 {
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                for i in 0..4096 {
                    let value = (round * 4096 + i) as f32;
                    producer.frame([value, -value]);
                }
            });
            while !worker.is_finished() {
                reader.drain(now, &mut pcm);
                std::thread::yield_now();
            }
        });
        reader.drain(now, &mut pcm);
    }
    assert_eq!(pcm.len(), 2 * 4 * 4096);
    for (i, &pair) in pcm.as_chunks::<2>().0.iter().enumerate() {
        assert_eq!(pair, [i as f32, -(i as f32)]);
    }
}

mod engine {
    use crate::playback::{
        master_dynamics, DeckId, DualDeckEngine, MixerLevels, VisualizerCapture,
    };
    use std::{cell::RefCell, rc::Rc, sync::atomic::Ordering, time::Instant};

    type Owner = Rc<RefCell<Rc<DualDeckEngine>>>;

    fn setup(rate: u32) -> (Owner, impl Iterator<Item = f32>) {
        let (mixer, output) = rodio::mixer::mixer(4, rate);
        let engine = DualDeckEngine::from_mixer(mixer, 4, rate);
        let a = crate::test_support::wav_samples(&[4096, -8192].repeat(32_768), rate, 2);
        let b = crate::test_support::wav_samples(&[-16384, 12288].repeat(32_768), rate, 2);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        engine.set_headphone_cue(DeckId::B, true).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        (Rc::new(RefCell::new(Rc::new(engine))), output)
    }

    fn measure(output: &mut impl Iterator<Item = f32>, block: &mut [f32]) -> std::time::Duration {
        let start = Instant::now();
        let stats = crate::test_alloc::measured_heap(|| {
            for sample in block {
                *sample = output.next().unwrap();
            }
        });
        let elapsed = start.elapsed();
        assert_eq!(
            (stats.allocations, stats.reallocations, stats.deallocations),
            (0, 0, 0)
        );
        elapsed
    }

    #[test]
    fn real_master_is_transparent_after_faders_gain_and_limiter_and_excludes_cue() {
        for rate in [44_100, 48_000] {
            let (owner, mut output) = setup(rate);
            let engine = owner.borrow();
            let mut capture = VisualizerCapture::default();
            // Offline rendering and test scheduling have no relation to stream time.
            let now = Instant::now();
            let mut pcm = Vec::new();
            let mut actual = vec![0.; rate as usize / 100 * 4];
            let mut baseline = actual.clone();
            for (crossfader, gain, faders, expected) in [
                (0., 0.5, 1., [0.0625, -0.125]),
                (1., 1., 1., [-0.5, 0.375]),
                (0.5, 1., 1., [-0.1875, 0.0625]),
                (1., 0., 1., [0., 0.]),
                (0., 1., 0., [0., 0.]),
            ] {
                capture.update(Some(&owner), false, &mut pcm);
                engine.set_levels(MixerLevels {
                    crossfader,
                    channel_a: faders,
                    channel_b: faders,
                });
                engine.set_master_volume(gain);
                output.by_ref().take(4 * 1024).for_each(drop);
                let disabled = measure(&mut output, &mut baseline);
                capture.update_at(Some(&owner), true, &mut pcm, now);
                assert!(pcm.is_empty());
                let enabled = measure(&mut output, &mut actual);
                capture.update_at(Some(&owner), true, &mut pcm, now);
                eprintln!(
                    "{rate} Hz, 10 ms four-channel playback, idle {disabled:?}, active {enabled:?}"
                );
                assert!(actual
                    .iter()
                    .zip(&baseline)
                    .all(|(a, b)| a.to_bits() == b.to_bits()));
                for frame in actual.as_chunks::<4>().0 {
                    assert_eq!(&frame[..2], &expected);
                    assert_eq!(&frame[2..], &[-0.5, 0.375]);
                }
                assert_eq!(pcm.len(), 2 * 441);
                assert!(pcm.as_chunks::<2>().0.iter().all(|&pair| pair == expected));
                capture.update_at(Some(&owner), true, &mut pcm, now);
                assert!(pcm.is_empty());
            }

            engine.set_levels(MixerLevels {
                crossfader: 1.,
                ..Default::default()
            });
            engine.set_headphone_cue(DeckId::B, false).unwrap();
            engine.set_output_pair(1).unwrap();
            let mut profile = master_dynamics::DEFAULTS;
            profile[0] = 1.;
            profile[2] = 1.;
            profile[9] = -12.;
            engine.mastering.set(profile).unwrap();
            output.by_ref().take(4 * 1024).for_each(drop);
            capture.update_at(Some(&owner), true, &mut pcm, now);
            let physical: Vec<_> = output.by_ref().take(actual.len()).collect();
            capture.update_at(Some(&owner), true, &mut pcm, now);
            assert_eq!(pcm.len(), 2 * 441);
            let limited = -10_f32.powf(-12. / 20.);
            assert_eq!(physical[..2], [0., 0.]);
            assert!((physical[2] - limited).abs() < 1e-5);
            for frame in pcm.as_chunks::<2>().0 {
                assert!((frame[0] - physical[2]).abs() < 1e-5);
                assert!((frame[1] - physical[3]).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn switching_device_or_losing_output_drops_queued_audio_and_old_lease() {
        let (owner, mut old_output) = setup(48_000);
        let (new, mut new_output) = setup(44_100);
        let mut capture = VisualizerCapture::default();
        let now = Instant::now();
        let mut pcm = Vec::new();
        capture.update_at(Some(&owner), true, &mut pcm, now);
        old_output.by_ref().take(4 * 480).for_each(drop);
        let old = owner.replace(Rc::clone(&new.borrow()));
        capture.update_at(Some(&owner), true, &mut pcm, now);
        assert!(pcm.is_empty());
        assert_eq!(old.visualizer.session.load(Ordering::Acquire) & 1, 0);
        old_output.by_ref().take(4 * 480).for_each(drop);
        new_output.by_ref().take(4 * 441).for_each(drop);
        capture.update_at(Some(&owner), true, &mut pcm, now);
        assert_eq!(pcm.len(), 2 * 441);
        assert!(pcm.iter().any(|sample| *sample != 0.));
        new_output.by_ref().take(4 * 441).for_each(drop);
        owner.borrow().inject_output_failure();
        capture.update_at(Some(&owner), true, &mut pcm, now);
        assert!(pcm.is_empty());
        assert_eq!(
            owner.borrow().visualizer.session.load(Ordering::Acquire) & 1,
            0
        );
    }
}
