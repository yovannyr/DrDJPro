//! One bounded inference on the deck's immutable decoded stereo clock.
//! Conversion and all model work happen on the background worker.
use super::{Result, Separator, BLOCK, HOP, LEFT, WINDOW};

fn context(pcm: &[f32], start: usize, cancel: &impl Fn() -> bool) -> Result<(Vec<u8>, usize)> {
    let frames = pcm.len() / 2;
    if !pcm.len().is_multiple_of(2) || start >= frames || !start.is_multiple_of(HOP) {
        return Err("Invalid stereo segment or unaligned start".into());
    }
    let from = start.saturating_sub(LEFT);
    let to = frames.min(start.saturating_add(WINDOW - LEFT));
    let mut bytes = Vec::with_capacity(WINDOW * 8);
    bytes.resize(LEFT.saturating_sub(start) * 8, 0);
    for block in pcm[from * 2..to * 2].chunks(8192) {
        if cancel() {
            return Err("cancelled".into());
        }
        for &value in block {
            if !value.is_finite() {
                return Err("Non-finite stereo segment".into());
            }
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    // window() supplies the missing right context at the end of the track.
    Ok((bytes, (frames - start).min(BLOCK)))
}

impl Separator {
    /// Evaluate up to BLOCK frames beginning at a hop-aligned source frame.
    /// Input must be the full immutable interleaved stereo track at 44.1 kHz.
    /// Both margins use actual neighbouring audio where available.
    pub fn segment(
        &mut self,
        pcm: &[f32],
        start: usize,
        cancel: impl Fn() -> bool,
    ) -> Result<Vec<[f32; 8]>> {
        let (bytes, count) = context(pcm, start, &cancel)?;
        let samples = self.window(&bytes, count, &cancel)?;
        if cancel() || samples.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Invalid or cancelled stem segment".into());
        }
        Ok(samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_context_preserves_channel_order_timing_and_both_track_edges() {
        let frames = WINDOW + LEFT + 123;
        let mut pcm = vec![0.; frames * 2];
        for i in [0, HOP, LEFT + HOP, frames - 1] {
            pcm[i * 2] = 0.75;
            pcm[i * 2 + 1] = -0.5;
        }
        for at in [0, HOP, LEFT + HOP, frames - 123 - HOP] {
            let (bytes, n) = context(&pcm, at, &|| false).unwrap();
            assert_eq!(n, BLOCK.min(frames - at));
            assert_eq!(bytes.len(), WINDOW.min(LEFT + frames - at) * 8);
            for (i, pair) in bytes.as_chunks::<8>().0.iter().enumerate() {
                let left = f32::from_le_bytes(pair[..4].try_into().unwrap());
                let right = f32::from_le_bytes(pair[4..].try_into().unwrap());
                let expected = (at + i)
                    .checked_sub(LEFT)
                    .map_or([0.; 2], |pos| [pcm[pos * 2], pcm[pos * 2 + 1]]);
                assert_eq!([left, right], expected);
            }
        }
    }
    #[test]
    fn invalid_or_cancelled_windows_do_not_reach_the_model() {
        for (samples, start) in [
            (&[][..], 0),
            (&[0.][..], 0),
            (&[0.; 4][..], 1),
            (&[0.; 4][..], 2),
            (&[f32::NAN, 0.][..], 0),
        ] {
            assert!(context(samples, start, &|| false).is_err());
        }
        assert!(context(&[0.; 4], 0, &|| true).is_err());
    }
}
