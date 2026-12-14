//! Analizador de espectro para la pantalla: FFT con ventana Hann y bandas log.

use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

pub struct Analyzer {
    n: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    buf: Vec<f32>,
    spec: Vec<realfft::num_complex::Complex<f32>>,
}

impl Analyzer {
    pub fn new(n: usize) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        let window = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos())
            .collect();
        Analyzer { n, spec: fft.make_output_vec(), buf: vec![0.0; n], fft, window }
    }

    pub fn len(&self) -> usize {
        self.n
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// `samples` (mono, longitud n) → `bands` niveles en dBFS (seno a 0 dBFS ≈ 0 dB),
    /// bandas logarítmicas entre 20 Hz y fs/2. Por banda se toma el máximo de bins.
    pub fn bands(&mut self, samples: &[f32], fs: f32, bands: usize, out: &mut Vec<f32>) {
        out.clear();
        if samples.len() < self.n || bands == 0 {
            out.resize(bands, -120.0);
            return;
        }
        for (b, (s, w)) in self.buf.iter_mut().zip(samples.iter().zip(&self.window)) {
            *b = s * w;
        }
        self.fft.process(&mut self.buf, &mut self.spec).ok();
        // Ganancia coherente de Hann = 0,5 → seno de amplitud 1 da |X| = n/4.
        let norm = 4.0 / self.n as f32;
        let lo = 20f32;
        let hi = fs / 2.0;
        let bin = |f: f32| ((f * self.n as f32 / fs) as usize).min(self.n / 2);
        for k in 0..bands {
            let f0 = lo * (hi / lo).powf(k as f32 / bands as f32);
            let f1 = lo * (hi / lo).powf((k + 1) as f32 / bands as f32);
            let (a, b) = (bin(f0), bin(f1).max(bin(f0) + 1));
            let m = self.spec[a..b.min(self.spec.len())].iter().map(|c| c.norm()).fold(0.0f32, f32::max);
            out.push(20.0 * (m * norm).max(1e-6).log10());
        }
    }
}
