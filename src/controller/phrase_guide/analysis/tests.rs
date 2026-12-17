use super::*;

// F3: 500 ms lead, seven bars at 120 BPM, thirteen bars at 100 BPM.
// A spectrally uniform signal isolates the detector's energy evidence.
fn f3(tail_ms: u64, tail_level: u8, last_bar: u8, bins: usize) -> Map {
    let measured = 45_700 + tail_ms;
    let peaks = (0..bins as u64)
        .map(|i| match i * measured / bins as u64 {
            0..500 => 0,
            500..14_500 => 25,
            14_500..43_300 => 150,
            43_300..45_700 => last_bar,
            _ => tail_level,
        })
        .collect();
    analyze(
        Input {
            grid: BeatGrid::new(120., Duration::from_millis(500))
                .unwrap()
                .with_tempo_change(28, 100.)
                .unwrap()
                .with_locked(true),
            duration: measured,
            measured,
            peaks,
            boundaries: vec![],
        },
        &Default::default(),
    )
    .unwrap()
}

fn intervals(map: &Map) -> Vec<(u64, u64, u32, u32)> {
    map.phrases
        .iter()
        .map(|p| (p.start, p.end, p.bar, p.bars))
        .collect()
}

#[test]
fn silent_and_sub_beat_tails_preserve_the_thirteen_bar_drop() {
    for (tail, level, bins) in [
        (0, 0, 914),
        (500, 0, 924),
        (500, 0, 2002),
        (500, 56, 924),
        (500, 150, 924),
        (5300, 0, 1020),
    ] {
        let map = f3(tail, level, 150, bins);
        assert_eq!(
            intervals(&map),
            [(500, 14_500, 1, 7), (14_500, 45_700, 8, 13)],
            "{tail} ms, {level}, {bins} bins"
        );
        assert_eq!(map.phrases[1].kind, PhraseType::Drop);
        assert!(map.at(45_699).is_some());
        assert!(map.at(45_700).is_none());
        assert_eq!(map.duration, 45_700 + tail);
        assert_eq!(map.bars.len(), map.energies.len());
        if tail != 0 {
            assert_eq!(map.bars[20], 45_700);
            assert_eq!(map.waveform.last().copied(), Some(level as f32 / 255.));
        }
    }
}

#[test]
fn a_real_one_bar_outro_survives_silence() {
    for tail in [0, 500, 2900] {
        let map = f3(tail, 0, 20, (45_700 + tail) as usize / 50);
        assert_eq!(
            intervals(&map),
            [
                (500, 14_500, 1, 7),
                (14_500, 43_300, 8, 12),
                (43_300, 45_700, 20, 1)
            ]
        );
        assert_eq!(map.phrases[2].kind, PhraseType::Outro);
    }
}

#[test]
fn a_whole_beat_at_the_new_tempo_is_retained() {
    let map = f3(600, 150, 150, 926);
    assert_eq!(
        intervals(&map),
        [(500, 14_500, 1, 7), (14_500, 46_300, 8, 14)]
    );
}

#[test]
fn silent_bars_at_either_edge_are_not_contrast_evidence() {
    for level in [0, 100] {
        let mut peaks = vec![0; 480];
        peaks[80..400].fill(level);
        let map = analyze(
            Input {
                grid: BeatGrid::new(120., Duration::ZERO).unwrap(),
                duration: 24_000,
                measured: 24_000,
                peaks,
                boundaries: vec![],
            },
            &Default::default(),
        )
        .unwrap();
        assert!(map.phrases.is_empty());
        assert_eq!(map.bars.len(), 12);
    }
}
