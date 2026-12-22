//! Run with DRDJ_PROJECTM_LIBRARY pointing to a trusted native installation:
//! cargo test -p drdj-projectm --release --test native -- --ignored --nocapture
#![cfg(any(windows, target_os = "linux"))]

use drdj_projectm::{availability, Renderer};
use std::{f32::consts::TAU, path::Path, thread, time::Instant};

const ORBIT: &str = include_str!("../../../assets/projectm/DrDJ - Orbit.milk");
const BASS: &str = "[preset00]
fDecay=0
fWaveAlpha=0
ob_size=0.25
ob_r=1
ob_g=0
ob_b=0
per_frame_1=ob_a=above(bass,0.1);
";

#[test]
#[ignore = "requires projectM 4.1.8 and native OpenGL 3.3"]
fn native_projectm_restart_resize_audio_and_readback() -> Result<(), String> {
    availability()?;
    let pcm: Vec<f32> = (0..735)
        .flat_map(|i| {
            let sample = (TAU * 90.0 * i as f32 / 44100.0).sin();
            [sample, -sample]
        })
        .collect();
    let mut pixels = Vec::new();
    let dir = Path::new("");
    for pass in 0..3 {
        let mut renderer = Renderer::new()?;
        let concurrent = thread::spawn(|| Renderer::new().err()).join().unwrap();
        assert_eq!(
            concurrent.as_deref(),
            Some("A projectM renderer is already active")
        );
        let rejected = renderer.load("broken", dir).unwrap_err();
        assert!(
            rejected.starts_with("projectM rejected the preset"),
            "{rejected}"
        );
        assert!(renderer.render(321, 177, &pcm, &mut pixels).is_err());
        renderer.load(BASS, dir)?;
        assert!(renderer.render(321, 177, &[0.1], &mut pixels).is_err());
        renderer.render(321, 177, &pcm, &mut pixels)?;
        assert_eq!(pixels.len(), 321 * 177 * 3);
        assert!(pixels[0] > 128, "bass should make a red border");
        renderer.render(321, 177, &[], &mut pixels)?;
        assert!(pixels[0] < 16, "silence should clear the border");
        assert!(renderer
            .load("[preset00]\nper_frame_1=zoom=);", dir)
            .is_err());
        assert!(renderer.render(321, 177, &pcm, &mut pixels).is_err());
        renderer.load(ORBIT, dir)?;
        for _ in 0..5 {
            renderer.render(1920, 1080, &pcm, &mut pixels)?;
        }
        assert_eq!(pixels.len(), 1920 * 1080 * 3);
        assert!(pixels.iter().any(|&v| v > 32), "Orbit output is dark");
        if pass == 0 {
            let first = pixels.clone();
            let start = Instant::now();
            let mut timings = Vec::with_capacity(120);
            for _ in 0..120 {
                let before = Instant::now();
                renderer.render(1920, 1080, &pcm, &mut pixels)?;
                timings.push(before.elapsed());
            }
            let fps = 120.0 / start.elapsed().as_secs_f64();
            timings.sort_unstable();
            eprintln!(
                "Orbit 1080p + RGB readback, 120 frames: {fps:.1} fps, p99 {:?}, max {:?}",
                timings[118], timings[119]
            );
            assert!(first != pixels);
        }
        renderer.render(640, 360, &[], &mut pixels)?;
        assert_eq!(pixels.len(), 640 * 360 * 3);
        drop(renderer);
        #[cfg(windows)]
        if let Some(path) = std::env::var_os("DRDJ_PROJECTM_LIBRARY") {
            let path = std::path::absolute(path).unwrap();
            assert!(
                libloading::os::windows::Library::open_already_loaded(path).is_err(),
                "ordinary teardown must release the projectM module"
            );
        }
    }
    Ok(())
}
