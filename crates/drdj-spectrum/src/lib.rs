//! Fixed-size, worker-owned transform shared by key and phrase analysis.

use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::sync::Arc;

/// Existing chroma resolution, about 2.7 Hz per bin at 44.1 kHz.
pub const FFT_SIZE: usize = 16_384;

/// One FFT plan and its reusable buffers for a single analysis worker.
/// Construction allocates and plans the transform outside the audio callback.
pub struct HannSpectrum {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    data: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: Vec<f32>,
}

impl Default for HannSpectrum {
    fn default() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(FFT_SIZE);
        let window = (0..FFT_SIZE)
            .map(|i| {
                let phase = std::f64::consts::TAU * i as f64 / (FFT_SIZE - 1) as f64;
                (0.5 - 0.5 * phase.cos()) as f32
            })
            .collect();
        Self {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            data: vec![Complex32::default(); FFT_SIZE],
            power: vec![0.; FFT_SIZE / 2 + 1],
            fft,
            window,
        }
    }
}

impl HannSpectrum {
    /// Apply a symmetric Hann window and return unnormalized squared magnitudes
    /// from DC through Nyquist. The next block reuses the same storage.
    pub fn power(&mut self, block: &[f32; FFT_SIZE]) -> &[f32] {
        for ((bin, sample), weight) in self.data.iter_mut().zip(block).zip(&self.window) {
            *bin = Complex32::new(sample * weight, 0.);
        }
        self.fft
            .process_with_scratch(&mut self.data, &mut self.scratch);
        for (power, bin) in self.power.iter_mut().zip(&self.data) {
            *power = bin.norm_sqr();
        }
        &self.power
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symmetric_hann_preserves_dc_and_nyquist_scale_without_stale_bins() {
        let mut spectrum = HannSpectrum::default();
        let mut block = [1.; FFT_SIZE];
        let expected = ((FFT_SIZE - 1) as f32 * 0.5).powi(2);
        let power = spectrum.power(&block);
        assert_eq!(power.len(), FFT_SIZE / 2 + 1);
        assert!((power[0] / expected - 1.).abs() < 1e-5);
        for sample in block.iter_mut().skip(1).step_by(2) {
            *sample = -1.;
        }
        let power = spectrum.power(&block);
        assert!((power[FFT_SIZE / 2] / expected - 1.).abs() < 1e-5);
        assert!(power[0] < 1e-6);
        block.fill(0.);
        assert!(spectrum.power(&block).iter().all(|&p| p == 0.));
    }
}
