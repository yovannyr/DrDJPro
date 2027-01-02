use super::*;
use crate::deck_render::{DeckRenderer, RenderControl, RenderFormat, SeekFrame};
use crate::looping::{FrameLoop, PcmSource};
use drdjpro_ui_spike::prepared_stems::PAGE_FRAMES as PAGE;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

struct Feed {
    visible: Arc<AtomicUsize>,
    scratch: Vec<[f32; 8]>,
}

impl Feed {
    fn new(visible: &Arc<AtomicUsize>) -> Self {
        Self {
            visible: visible.clone(),
            scratch: vec![[0.; 8]; PAGE],
        }
    }
}

impl window::Pages for Feed {
    fn available(&self) -> Result<usize, String> {
        let n = self.visible.load(Ordering::Acquire);
        if n == usize::MAX {
            return Err("revoked".into());
        }
        Ok(n)
    }
    fn load(&mut self, page: usize) -> Result<&[[f32; 8]], String> {
        if page >= self.available()? {
            return Err("read beyond prefix".into());
        }
        let value = (page + 1) as f32 / 128.;
        self.scratch
            .fill([value, -value, 0.125, -0.125, 0., 0., 0., 0.]);
        Ok(&self.scratch)
    }
}

fn wait(done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "worker failed to fill preview");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn setup() -> (Arc<RenderControl>, Arc<AtomicUsize>, Arc<AtomicBool>) {
    let control = RenderControl::new(
        RATE,
        true,
        None,
        SeekFrame {
            time: Duration::ZERO,
            frame: 0,
        },
        RenderFormat {
            source_rate: RATE,
            output_rate: RATE,
            frames: 80 * PAGE,
        },
    );
    let visible = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    control
        .stems
        .attach_pages(
            control.stems.generation(),
            80 * PAGE,
            Feed::new(&visible),
            cancel.clone(),
        )
        .unwrap();
    (control, visible, cancel)
}

fn solo(c: &Control) {
    let mut mix = Mix {
        enabled: true,
        cue: 1,
        ..Default::default()
    };
    mix.strips[0].solo = true;
    c.set(mix);
}

#[test]
fn growing_prefix_ramps_at_missing_suffix_then_follows_current_clock_without_heap() {
    let (render, visible, _cancel) = setup();
    let c = &render.stems;
    let mut r = Reader::new(RATE);
    solo(c);
    r.begin(c, 12., true);
    assert_eq!(r.blend, 0.);
    assert_eq!(c.cue_frame(), [0.; 2]);
    assert_eq!(c.preview_position(12., false), Some((0, false)));
    visible.store(1, Ordering::Release);
    wait(|| c.preview_position(12., false) == Some((PAGE, true)));
    let heap = crate::looping::measured_heap(|| {
        for i in 0..PAGE - 512 {
            r.begin(c, i as f64, true);
        }
        assert_eq!(r.blend, 1.);
        assert_eq!(r.frame, [1. / 128., -1. / 128.]);
        assert_eq!(r.frame, c.cue_frame());
        for i in PAGE - 512..PAGE {
            let last = r.blend;
            r.begin(c, i as f64, true);
            assert!(last >= r.blend && last - r.blend <= 0.005);
        }
        assert_eq!(r.blend, 0.);
        r.begin(c, PAGE as f64, true);
        assert_eq!(c.cue_frame(), [0.; 2]);
        assert_eq!(r.blend, 0.);
    });
    assert_eq!(
        (heap.allocations, heap.deallocations, heap.reallocations),
        (0, 0, 0)
    );
    assert_eq!(
        c.preview_position(PAGE as f64 - 0.5, false),
        Some((PAGE, false))
    );
    let pos = (70 * PAGE + 10) as f64;
    r.begin(c, pos, true);
    visible.store(75, Ordering::Release);
    wait(|| c.preview_position(pos, false) == Some((75 * PAGE, true)));
    for _ in 0..300 {
        r.begin(c, pos, true);
    }
    assert_eq!(r.blend, 1.);
    assert_eq!(r.frame, [71. / 128., -71. / 128.]);
    visible.store(usize::MAX, Ordering::Release);
    wait(|| c.failed());
    assert_eq!(c.cue_frame(), [0.; 2]);
    r.begin(c, pos, true);
    assert_eq!(r.blend, 0.);
    assert!(c.audio.get().is_none());
}

#[test]
fn growing_preview_dry_play_is_immediate_and_transport_invalidates_only_preview() {
    for op in 0..4 {
        let (ctl, visible, cancel) = setup();
        let c = &ctl.stems;
        let dry = [0.375, -0.25];
        let mut renderer = DeckRenderer::new(
            PcmSource::new(2, RATE, dry.repeat(PAGE * 80)),
            ctl.clone(),
            2,
            RATE,
        );
        assert_eq!(renderer.next(), Some(dry[0]));
        assert_eq!(renderer.next(), Some(dry[1]));
        visible.store(3, Ordering::Release);
        wait(|| {
            c.preview_position(4., false)
                .is_some_and(|(_, ready)| ready)
        });
        solo(c);
        for _ in 0..1024 {
            renderer.next().unwrap();
        }
        assert_eq!(renderer.next(), Some(1. / 128.));
        assert_eq!(renderer.next(), Some(-1. / 128.));
        let generation = c.generation();
        let seek = SeekFrame {
            time: Duration::ZERO,
            frame: 0,
        };
        ctl.publish(RATE, false, None, None);
        ctl.publish(RATE, true, None, None);
        assert_eq!(c.generation(), generation);
        match op {
            0 => ctl.publish(RATE, true, None, Some(seek)),
            1 => ctl.pad_seek(seek),
            2 => ctl.publish(
                RATE,
                true,
                Some(FrameLoop::new(0, 2 * PAGE, PAGE * 80).unwrap()),
                None,
            ),
            _ => cancel.store(true, Ordering::Release),
        }
        assert!(cancel.load(Ordering::Acquire));
        assert!(c.failed());
        assert_eq!(c.cue_frame(), [0.; 2]);
        assert!(c.preview_position(0., false).is_none());
        // The pad transport smooths the last rendered sample over 5 ms,
        // even after the speculative reader has been retired. Check the
        // full stereo envelope, not just a point partway through it.
        let fade = RATE / 200;
        for i in 0..fade {
            let weight = if op == 1 {
                (fade - 1 - i) as f32 / (fade - 1) as f32
            } else {
                0.
            };
            for (target, prior) in dry.into_iter().zip([1. / 128., -1. / 128.]) {
                let actual = renderer.next().unwrap();
                let expected = target + (prior - target) * weight;
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "op {op}, frame {i}: {actual} vs {expected}"
                );
            }
        }
        assert_eq!(renderer.next(), Some(dry[0]));
        assert_eq!(renderer.next(), Some(dry[1]));
    }
}

#[test]
fn cancelled_before_first_page_and_silent_mix_never_hide_original() {
    let c = Control::default();
    let generation = c.generation();
    c.invalidate_preview();
    let available = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(AtomicBool::new(false));
    assert!(c
        .attach_pages(generation, PAGE, Feed::new(&available), cancel.clone())
        .is_err());
    assert!(!c.has_samples());
    c.attach_pages(c.generation(), PAGE, Feed::new(&available), cancel)
        .unwrap();
    let mut mix = Mix {
        enabled: true,
        ..Default::default()
    };
    for s in &mut mix.strips {
        s.mute = true;
    }
    c.set(mix);
    let mut r = Reader::for_control(RATE, &c);
    r.begin(&c, 0., true);
    assert_eq!(r.blend, 0.);
    available.store(1, Ordering::Release);
    wait(|| c.preview_position(0., false) == Some((PAGE, true)));
    for _ in 0..300 {
        r.begin(&c, 0., true);
    }
    assert_eq!(r.blend, 1.);
    assert_eq!(r.frame, [0.; 2]);
}

#[test]
fn cancel_or_seek_silences_the_next_four_channel_pfl_frame() {
    use crate::cue_bus::{CueSend, DeckMixControl};
    let (_cache, audio) = super::tests::fixture();
    for deck_cue in [false, true] {
        for seek in [false, true] {
            for release in 0..3 {
                let (ctl, visible, cancel) = setup();
                visible.store(1, Ordering::Release);
                wait(|| ctl.stems.preview_position(0., false) == Some((PAGE, true)));
                let renderer = DeckRenderer::new(
                    PcmSource::new(2, RATE, [0.25, -0.25].repeat(PAGE * 80)),
                    ctl.clone(),
                    4,
                    RATE,
                );
                let fader = DeckMixControl::new();
                fader.set_cue(deck_cue);
                let mut output = CueSend::new(renderer, fader).with_render(ctl.clone());
                solo(&ctl.stems);
                let mut read = || -> [f32; 4] { std::array::from_fn(|_| output.next().unwrap()) };
                for _ in 0..400 {
                    read();
                }
                assert_eq!(read()[2..], [1. / 128., -1. / 128.]);
                if seek {
                    ctl.pad_seek(SeekFrame {
                        time: Duration::ZERO,
                        frame: 0,
                    });
                } else {
                    cancel.store(true, Ordering::Release);
                }
                if release > 0 {
                    ctl.stems.set(Mix::default());
                }
                if release == 2 {
                    assert!(ctl.stems.install(audio.clone()));
                }
                let next = read();
                assert_eq!(next[2..], [0.; 2]);
                if !seek {
                    assert_eq!(next[..2], [0.25, -0.25]);
                }
            }
        }
    }
}

#[test]
fn linked_grain_crosses_the_prefix_only_after_the_return_ramp() {
    let (ctl, visible, _) = setup();
    visible.store(2, Ordering::Release);
    wait(|| ctl.stems.preview_position((PAGE + 100) as f64, false) == Some((PAGE * 2, true)));
    assert_eq!(
        ctl.stems.preview_position((PAGE + 1500) as f64, true),
        Some((2 * PAGE, false))
    );
    assert_eq!(
        ctl.stems.preview_position((PAGE + 1500) as f64, false),
        Some((2 * PAGE, true))
    );
    solo(&ctl.stems);
    let mut r = Reader::new(RATE);
    for i in 0..2 * PAGE {
        let center = i as f64;
        let mut heads = ReadHeads::from(center);
        heads.linked = true;
        heads.taps[0] = (center, 0.5);
        heads.taps[1] = (center + 725., 0.5);
        let last = r.blend;
        r.begin(&ctl.stems, heads, true);
        assert!((r.blend - last).abs() <= 0.005);
        if i == PAGE {
            assert_eq!(r.blend, 1.);
        }
        if i + 725 >= PAGE * 2 {
            assert_eq!(r.blend, 0.);
        }
    }
}

#[test]
fn preview_worker_releases_its_source_on_cancel_or_committed_install() {
    let (_cache, audio) = super::tests::fixture();
    for op in 0..3 {
        let ctl = Control::default();
        let visible = Arc::new(AtomicUsize::new(1));
        let cancel = Arc::new(AtomicBool::new(false));
        ctl.attach_pages(0, audio.frames(), Feed::new(&visible), cancel.clone())
            .unwrap();
        wait(|| ctl.preview_position(0., false) == Some((PAGE, true)));
        solo(&ctl);
        match op {
            0 => cancel.store(true, Ordering::Release),
            1 => {
                assert!(!ctl.install(audio.clone()));
                assert!(ctl.cued() && ctl.active() && !ctl.failed());
                assert!(!cancel.load(Ordering::Acquire));
                ctl.set(Mix::default());
                assert!(ctl.install(audio.clone()));
            }
            _ => {
                ctl.invalidate_preview();
                assert!(!ctl.install(audio.clone()));
                assert!(ctl.failed() && ctl.audio.get().is_none());
                ctl.set(Mix::default());
                assert!(ctl.install(audio.clone()));
                assert!(!ctl.cued() && !ctl.active());
            }
        }
        wait(|| Arc::strong_count(&visible) == 1);
        assert!(cancel.load(Ordering::Acquire));
        assert!(ctl.preview.get().is_some());
    }
}

#[test]
fn preview_cue_release_during_gap_and_retirement_of_ejected_or_replaced_deck() {
    use crate::playback::{DeckId, DualDeckEngine};
    let song = crate::test_support::wav_samples(&vec![500; PAGE * 5], RATE, 1);
    let other = crate::test_support::wav_samples(&[8; 2000], RATE, 1);
    for eject in [false, true] {
        let (mixer, mut output) = rodio::mixer::mixer(4, RATE);
        let engine = DualDeckEngine::from_mixer(mixer, 4, RATE);
        engine.load_a(song.path()).unwrap();
        let id = DeckId::A;
        let c = engine.stem_control(id).unwrap();
        let visible = Arc::new(AtomicUsize::new(1));
        let cancel = Arc::new(AtomicBool::new(false));
        let generation = c.generation();
        c.attach_pages(generation, PAGE * 5, Feed::new(&visible), cancel.clone())
            .unwrap();
        wait(|| c.preview_position(0., false) == Some((PAGE, true)));
        let mut mix = Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        };
        engine.set_stem_mix(id, mix).unwrap();
        engine.play(id);
        output.by_ref().take((PAGE + 1200) * 4).for_each(drop);
        let position = engine.snapshot(id).position.as_secs_f64() * f64::from(RATE);
        assert!(position >= PAGE as f64, "{position}");
        assert_eq!(c.preview_position(position, false), Some((PAGE, false)));
        mix.cue = 2;
        assert!(engine.set_stem_mix(id, mix).is_err());
        mix.cue = 0;
        engine.set_stem_mix(id, mix).unwrap();
        visible.store(4, Ordering::Release);
        wait(|| c.preview_position(position, false) == Some((4 * PAGE, true)));
        output.by_ref().take(1000).for_each(drop);
        assert!(!c.cued() && c.monitor_frame().is_none());
        if eject {
            assert!(engine.eject(id));
        } else {
            engine.load_a(other.path()).unwrap();
        }
        assert!(cancel.load(Ordering::Acquire));
        assert_ne!(generation, c.generation());
    }
}

#[cfg(test)]
pub(crate) fn attach_test_prefix(
    control: &Control,
    frames: usize,
    cancel: Arc<AtomicBool>,
) -> Arc<AtomicUsize> {
    let n = Arc::new(AtomicUsize::new(0));
    control
        .attach_pages(control.generation(), frames, Feed::new(&n), cancel)
        .unwrap();
    n
}

#[test]
fn overload_ramps_only_the_last_master_sample_and_flushes_cue_and_seek() {
    use crate::cue_bus::{CueSend, DeckMixControl};
    for jump in [false, true] {
        let (ctl, visible, _cancel) = setup();
        visible.store(1, Ordering::Release);
        wait(|| ctl.stems.preview_position(0., false) == Some((PAGE, true)));
        let dry = [0.375, -0.25];
        let renderer = DeckRenderer::new(
            PcmSource::new(2, RATE, dry.repeat(PAGE * 80)),
            ctl.clone(),
            4,
            RATE,
        );
        let mut output = CueSend::new(renderer, DeckMixControl::new()).with_render(ctl.clone());
        solo(&ctl.stems);
        let mut read = || -> [f32; 4] { std::array::from_fn(|_| output.next().unwrap()) };
        for _ in 0..400 {
            read();
        }
        let mut previous = read();
        assert_eq!(previous, [1. / 128., -1. / 128., 1. / 128., -1. / 128.]);
        ctl.stems.stop_preview_for_audio();
        ctl.stems.set(Mix::default());
        let heap = crate::looping::measured_heap(|| {
            for i in 0..(RATE.div_ceil(200) + 1) {
                if jump && i == 80 {
                    ctl.publish(
                        RATE,
                        true,
                        None,
                        Some(SeekFrame {
                            time: Duration::ZERO,
                            frame: 0,
                        }),
                    );
                }
                let now = read();
                assert_eq!(now[2..], [0.; 2]);
                if jump && i >= 80 {
                    assert_eq!(now[..2], dry);
                } else {
                    assert!(now[0] >= previous[0] && now[0] - previous[0] < 0.002);
                    assert!(now[1] <= previous[1] && previous[1] - now[1] < 0.002);
                }
                previous = now;
            }
        });
        assert_eq!(previous[..2], dry);
        assert_eq!(
            (heap.allocations, heap.deallocations, heap.reallocations),
            (0, 0, 0)
        );
    }
}

#[test]
fn overload_after_view_acquisition_preserves_the_partial_ramp() {
    let (render, visible, _cancel) = setup();
    let c = &render.stems;
    visible.store(1, Ordering::Release);
    wait(|| c.preview_position(0., false) == Some((PAGE, true)));
    solo(c);
    let mut reader = Reader::new(RATE);
    for i in 0..110 {
        reader.begin(c, i as f64, true);
    }
    let previous = reader.blend;
    assert!((0.4..0.6).contains(&previous));
    let frame = reader.frame;
    let bits = c.bits.load(Ordering::Acquire);
    let snapshot = c.view();
    c.stop_preview_for_audio();
    c.set(Mix::default());
    reader.begin_view(c, 110.0.into(), true, bits, snapshot);
    assert_eq!(reader.blend, previous - reader.step);
    assert_eq!(reader.frame, frame);
    assert_eq!(c.monitor_frame(), Some((0, [0.; 2])));
    reader.begin(c, 111., true);
    assert_eq!(reader.blend, previous - reader.step - reader.step);
    let (_cache, audio) = super::tests::fixture();
    assert!(c.install(audio));
    reader.begin(c, 112., true);
    assert_eq!(reader.blend, 0.);
    assert_eq!(reader.frame, [0.; 2]);
}
