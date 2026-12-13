use std::io::Write;

const RATE: u32 = 8_000;
const MEASURE_FRAMES: u32 = 1_800 * RATE;
const CONTROL_FRAMES: u32 = 33 * RATE / 1_000;
const BPM_TENTHS: [u32; 2] = [1_200, 1_212];

/// Independent PCM ground truth: a 4 ms pulse on a single stereo channel at
/// each beat. Write one small block at a time; the prepared PCM is shared by
/// the two runs and the temporary source is removed after decoding.
fn prepare_click_track(channel: usize, bpm_tenths: u32) -> crate::playback::PreparedTrack {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
    let source = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile_in(target_dir)
        .unwrap();
    let frames = 1_830 * RATE; // Includes headroom for the faster follower.
    let bytes = frames * 2;
    let mut buffer = std::io::BufWriter::new(source.as_file());
    buffer.write_all(b"RIFF").unwrap();
    buffer.write_all(&(36 + bytes).to_le_bytes()).unwrap();
    buffer.write_all(b"WAVEfmt ").unwrap();
    buffer.write_all(&16_u32.to_le_bytes()).unwrap();
    buffer.write_all(&1_u16.to_le_bytes()).unwrap();
    buffer.write_all(&2_u16.to_le_bytes()).unwrap();
    buffer.write_all(&RATE.to_le_bytes()).unwrap();
    buffer.write_all(&(2 * RATE).to_le_bytes()).unwrap();
    buffer.write_all(&2_u16.to_le_bytes()).unwrap();
    buffer.write_all(&8_u16.to_le_bytes()).unwrap();
    buffer.write_all(b"data").unwrap();
    buffer.write_all(&bytes.to_le_bytes()).unwrap();
    let mut second = vec![128_u8; (RATE * 2) as usize];
    let mut phase = 0;
    for _ in 0..frames / RATE {
        for frame in second.as_chunks_mut::<2>().0 {
            frame[channel] = if phase < 32 * bpm_tenths { 224 } else { 128 };
            phase = (phase + bpm_tenths) % (RATE * 600);
        }
        buffer.write_all(&second).unwrap();
    }
    buffer.flush().unwrap();
    drop(buffer);
    crate::playback::PreparedTrack::open_cancellable_with_hint(
        source.path(),
        &crate::cancellation::Cancellation::default(),
        bpm_tenths as f32 / 10.,
    )
    .unwrap()
}

#[derive(Default)]
struct Errors {
    peak: f64,
    at_frame: u32,
    count: usize,
    outside: usize,
}

impl Errors {
    fn record(&mut self, frame: u32, milliseconds: f64) {
        assert!(milliseconds.is_finite());
        self.count += 1;
        if milliseconds.abs() > self.peak.abs() {
            self.peak = milliseconds;
            self.at_frame = frame;
        }
        self.outside += usize::from(milliseconds.abs() > 10.);
    }
}

/// Keep only frame indices. A bipolar filter tail must not create another
/// beat marker and actual missed or duplicated beats must remain visible.
fn matching_click_errors(reference: &[u32], follower: &[u32]) -> (Errors, usize) {
    let mut errors = Errors::default();
    let mut faults = 0;
    let mut previous = None;
    for &frame in reference.iter().take_while(|&&f| f < MEASURE_FRAMES) {
        let insertion = follower.partition_point(|&f| f < frame);
        let nearest = [insertion.checked_sub(1), Some(insertion)]
            .into_iter()
            .flatten()
            .filter_map(|index| follower.get(index).map(|&f| (index, f)))
            .min_by_key(|(_, f)| f.abs_diff(frame));
        if let Some((index, actual)) = nearest {
            if index != previous.map_or(0, |p| p + 1) {
                faults += 1;
            }
            previous = Some(index);
            errors.record(
                frame,
                (f64::from(actual) - f64::from(frame)) * 1000. / f64::from(RATE),
            );
        } else {
            faults += 1;
        }
    }
    (errors, faults)
}

#[test]
#[ignore = "30-minute offline PCM qualification in each sync direction"]
fn continuous_sync_thirty_minutes_pcm_within_ten_milliseconds() {
    i_slint_backend_testing::init_no_event_loop();
    let sources = [
        prepare_click_track(0, BPM_TENTHS[0]),
        prepare_click_track(1, BPM_TENTHS[1]),
    ];
    let mut passed = true;
    for target in [DeckId::A, DeckId::B] {
        let ui = AppWindow::new().unwrap();
        let (mixer, mut output) = rodio::mixer::mixer(2, RATE);
        let start = Instant::now();
        let clock = Rc::new(Cell::new(start));
        let audio_clock = clock.clone();
        let engine = Rc::new(DualDeckEngine::from_mixer_with_clock(
            mixer,
            2,
            RATE,
            Box::new(move || audio_clock.get()),
        ));
        let c = AudioController::wire(&ui, engine.clone(), Arc::new(|| None), Arc::new(|| None));
        for (index, id) in [DeckId::A, DeckId::B].into_iter().enumerate() {
            engine.try_install(id, sources[index].clone()).unwrap();
            engine
                .set_grid(
                    id,
                    Some(
                        crate::beatgrid::BeatGrid::new(
                            f64::from(BPM_TENTHS[index]) / 10.,
                            Duration::ZERO,
                        )
                        .unwrap(),
                    ),
                )
                .unwrap();
            engine.play(id);
        }
        c.refresh();
        for _ in 0..CONTROL_FRAMES * 2 {
            output.next().unwrap();
        }
        let acquired = start + Duration::from_millis(33);
        clock.set(acquired);
        c.refresh();
        c.toggle_sync(target).unwrap();
        let target_channel = usize::from(target == DeckId::B);
        let reference_channel = 1 - target_channel;
        let reference_bpm = f64::from(BPM_TENTHS[reference_channel]) / 10.;
        let mut ticks = Errors::default();
        let mut clicks = [Vec::new(), Vec::new()];
        let mut high = [false; 2];
        let mut cursor = 0;
        // A one-beat lookahead lets a late click at the 30-minute boundary
        // pair with the last reference beat inside the measured interval.
        while cursor < MEASURE_FRAMES + RATE {
            let boundary = if cursor < MEASURE_FRAMES {
                MEASURE_FRAMES
            } else {
                MEASURE_FRAMES + RATE
            };
            let end = (cursor + CONTROL_FRAMES).min(boundary);
            for frame in cursor..end {
                for channel in 0..2 {
                    let sample = output.next().unwrap();
                    assert!(sample.is_finite());
                    let active = sample > 0.02;
                    if active
                        && !high[channel]
                        && clicks[channel]
                            .last()
                            .is_none_or(|&prev| frame - prev > RATE / 10)
                    {
                        clicks[channel].push(frame);
                    }
                    high[channel] = active;
                }
            }
            cursor = end;
            clock.set(
                acquired
                    + Duration::from_nanos(u64::from(cursor) * 1_000_000_000 / u64::from(RATE)),
            );
            if cursor <= MEASURE_FRAMES {
                let (beats, _, _) = engine
                    .sync_observation(target, crate::phase_sync::Alignment::Beat)
                    .expect("fresh playing positions");
                ticks.record(cursor, beats * 60_000. / reference_bpm);
            }
            c.maintain_sync(clock.get());
            assert!(
                c.sync_session.borrow().is_some(),
                "sync stopped at frame {cursor}: {}",
                ui.get_status()
            );
        }
        let reference = &clicks[reference_channel];
        let follower = &clicks[target_channel];
        let (pcm, faults) = matching_click_errors(reference, follower);
        let expected = (reference_bpm * 30.).round() as usize;
        let nominal_interval = f64::from(RATE) * 60. / reference_bpm;
        let cadence_faults = reference
            .windows(2)
            .filter(|pair| (f64::from(pair[1] - pair[0]) - nominal_interval).abs() > 2.)
            .count();
        println!("SC-003 follower={target:?} rate={RATE} duration=1800s PCM beats={}/{} worst={:+.3}ms at {:.3}s outside={} pairing_faults={} master_cadence_faults={} grid_ticks={} worst_grid={:+.3}ms at {:.3}s outside_grid={}",pcm.count,expected,pcm.peak,f64::from(pcm.at_frame)/f64::from(RATE),pcm.outside,faults,cadence_faults,ticks.count,ticks.peak,f64::from(ticks.at_frame)/f64::from(RATE),ticks.outside);
        passed &= pcm.count == expected
            && faults == 0
            && cadence_faults == 0
            && pcm.outside == 0
            && ticks.outside == 0;
    }
    assert!(passed,"30-minute sync exceeded the accuracy or uninterrupted-playback criterion; inspect both reports");
}
