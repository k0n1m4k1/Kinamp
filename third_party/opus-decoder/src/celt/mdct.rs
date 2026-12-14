#![allow(dead_code, unused_variables, unused_assignments)]

//! CELT inverse MDCT primitives.
//!
//! Current scope is a decoder-oriented path for 48 kHz / 20 ms (`LM=3`), with
//! explicit overlap/window processing kept close to libopus flow.

use crate::celt::kiss_fft::{Complex32, FftPlan};

/// KINAMP: largest FFT used by CELT (N = 1920 → N/4 = 480).
const MAX_FFT: usize = 480;

/// Backward MDCT helper for CELT decode path.
#[derive(Debug, Clone)]
pub(crate) struct MdctBackward {
    n: usize,
    overlap: usize,
    fft: FftPlan,
    trig: Vec<f32>,
}

impl MdctBackward {
    /// Create backward MDCT state for fixed frame size.
    ///
    /// Params: `n` is MDCT size (e.g. 960), `overlap` is overlap length
    /// (e.g. 120).
    /// Returns: initialized state with runtime trig tables.
    pub fn new(n: usize, overlap: usize) -> Self {
        let n2 = n / 2;
        let mut trig = Vec::with_capacity(n2);
        for j in 0..n2 {
            let phase = 2.0_f64 * core::f64::consts::PI * (j as f64 + 0.125_f64) / n as f64;
            trig.push(phase.cos() as f32);
        }
        Self {
            n,
            overlap,
            fft: FftPlan::new(n / 4),
            trig,
        }
    }

    /// Return configured MDCT size.
    ///
    /// Params: none.
    /// Returns: MDCT size `N` for this instance.
    pub fn n(&self) -> usize {
        self.n
    }

    /// Return internal FFT size used by MDCT.
    ///
    /// Params: none.
    /// Returns: complex FFT size `N/4`.
    pub fn fft_len(&self) -> usize {
        self.fft.len()
    }

    /// Run `clt_mdct_backward`-style transform.
    ///
    /// Params: `input` contains `N/2` MDCT bins, `window` contains `overlap`
    /// samples, `out` has length at least `N/2 + overlap`.
    /// Returns: `Ok(())` on success, otherwise a static validation error.
    ///
    /// KINAMP: N/4-point complex FFT ([`FftPlan`], mixed radix, precomputed
    /// twiddles) between the pre- and post-rotation, as in libopus. The pre-rotation
    /// writes straight into the digit-reversed position, so there is no separate
    /// copy, and the work buffer lives on the stack (no allocation per call).
    /// Same arithmetic as 0.1.1 before and after the FFT; the debug/trace
    /// blocks (all disabled constants) were removed.
    pub fn backward(
        &self,
        input: &[f32],
        window: &[f32],
        out: &mut [f32],
    ) -> Result<(), &'static str> {
        let _kprof = crate::kprof::Scope::new(7);
        let n = self.n;
        let n2 = n >> 1;
        let n4 = n >> 2;
        let overlap = self.overlap;
        let required = n2 + overlap;
        if input.len() != n2 || out.len() < required {
            return Err("mdct backward length mismatch");
        }
        if window.len() != overlap {
            return Err("mdct backward window length mismatch");
        }
        if n4 > MAX_FFT {
            return Err("mdct backward size unsupported");
        }

        let t = &self.trig;
        let mut work = [Complex32::new(0.0, 0.0); MAX_FFT];
        let buf = &mut work[..n4];
        let bitrev = self.fft.bitrev();
        for i in 0..n4 {
            let xp1 = input[2 * i];
            let xp2 = input[n2 - 1 - 2 * i];
            // Match libopus clt_mdct_backward pre-rotation for float path.
            let yr = xp2 * t[i] + xp1 * t[n4 + i];
            let yi = xp1 * t[i] - xp2 * t[n4 + i];
            // Swap re/im like libopus (forward FFT used as an inverse one).
            buf[bitrev[i]] = Complex32::new(yi, yr);
        }
        self.fft.process_scattered(buf);

        let ov2 = overlap >> 1;
        for (k, c) in buf.iter().enumerate() {
            out[ov2 + 2 * k] = c.re;
            out[ov2 + 2 * k + 1] = c.im;
        }
        let mut p0 = ov2;
        let mut p1 = ov2 + n2 - 2;
        for i in 0..((n4 + 1) >> 1) {
            // We swap real/imag in reads because we use FFT instead of IFFT.
            let re = out[p0 + 1];
            let im = out[p0];
            let t0 = t[i];
            let t1 = t[n4 + i];
            let yr = re * t0 + im * t1;
            let yi = re * t1 - im * t0;

            // Read yp1 from the original buffer state, like libopus.
            let re2 = out[p1 + 1];
            let im2 = out[p1];
            out[p0] = yr;
            out[p1 + 1] = yi;

            let t2 = t[n4 - i - 1];
            let t3 = t[n2 - i - 1];
            let yr2 = re2 * t2 + im2 * t3;
            let yi2 = re2 * t3 - im2 * t2;
            out[p1] = yr2;
            out[p0 + 1] = yi2;

            p0 += 2;
            p1 -= 2;
        }

        for i in 0..(overlap / 2) {
            let x1 = out[overlap - 1 - i];
            let x2 = out[i];
            out[i] = x2 * window[overlap - 1 - i] - x1 * window[i];
            out[overlap - 1 - i] = x2 * window[i] + x1 * window[overlap - 1 - i];
        }
        Ok(())
    }

    /// Run direct inverse MDCT that returns raw IMDCT output.
    ///
    /// Params: `input` contains `N/2` MDCT bins, `out` has length `N`.
    /// Returns: `Ok(())` on success, otherwise a static validation error.
    pub fn backward_direct(
        &self,
        input: &[f32],
        _window: &[f32],
        out: &mut [f32],
    ) -> Result<(), &'static str> {
        let n = self.n;
        let n2 = n / 2;
        if input.len() != n2 || out.len() != n {
            return Err("mdct backward length mismatch");
        }

        for (i, out_i) in out.iter_mut().enumerate() {
            let mut sum = 0.0f64;
            for (k, &xk) in input.iter().enumerate() {
                let phase = core::f64::consts::PI / (n2 as f64)
                    * (i as f64 + 0.5 + n2 as f64 / 2.0)
                    * (k as f64 + 0.5);
                sum += xk as f64 * phase.cos();
            }
            *out_i = sum as f32;
        }
        if self.n == 1920 {
            let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
            debug_trace!(
                "raw imdct[0..4]: {:.6} {:.6} {:.6} {:.6}",
                out[0],
                out[1],
                out[2],
                out[3]
            );
            debug_trace!(
                "raw imdct[958..962]: {:.6} {:.6} {:.6} {:.6}",
                out[958],
                out[959],
                out[960],
                out[961]
            );
            debug_trace!("MDCT1920 raw rms: {:.6}", rms);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::MdctBackward;

    #[test]
    fn mdct_backward_validates_lengths() {
        let mdct = MdctBackward::new(960, 120);
        let input = vec![0.0f32; 480];
        let window = vec![1.0f32; 120];
        let mut out = vec![0.0f32; 960];
        assert!(mdct.backward(&input, &window, &mut out).is_ok());
        assert!(mdct.backward(&input[..479], &window, &mut out).is_err());
        assert!(mdct.backward(&input, &window[..119], &mut out).is_err());
    }

    /// KINAMP: `backward` (FFT mixed radix) frente al camino de 0.1.1 (DFT O(n²) en
    /// f64 entre las mismas rotaciones; aquí con π en f64, ver `dft_exact`), para los 4
    /// tamaños de CELT.
    #[test]
    fn mdct_backward_matches_0_1_1_reference() {
        use crate::celt::kiss_fft::dft_exact;
        for n in [1920usize, 960, 480, 240] {
            let (n2, n4, overlap) = (n / 2, n / 4, 120usize);
            let mdct = MdctBackward::new(n, overlap);
            let input: Vec<f32> = (0..n2).map(|i| ((i * 7919 % 1000) as f32 / 500.0 - 1.0) * 0.3).collect();
            let window: Vec<f32> = (0..overlap).map(|i| ((i as f32 + 0.5) / overlap as f32).sqrt()).collect();
            let init: Vec<f32> = (0..n2 + overlap).map(|i| ((i * 31 % 17) as f32 - 8.0) * 0.01).collect();
            let mut got = init.clone();
            mdct.backward(&input, &window, &mut got).unwrap();
            // Referencia 0.1.1.
            let t = &mdct.trig;
            let mut f2 = vec![0.0f32; n2];
            for i in 0..n4 {
                let xp1 = input[2 * i];
                let xp2 = input[n2 - 1 - 2 * i];
                f2[2 * i] = xp1 * t[i] - xp2 * t[n4 + i];
                f2[2 * i + 1] = xp2 * t[i] + xp1 * t[n4 + i];
            }
            let mut f2o = vec![0.0f32; n2];
            dft_exact(&f2, &mut f2o, n4);
            let mut want = init.clone();
            let ov2 = overlap / 2;
            want[ov2..ov2 + n2].copy_from_slice(&f2o);
            let (mut p0, mut p1) = (ov2, ov2 + n2 - 2);
            for i in 0..(n4 + 1) / 2 {
                let (re, im) = (want[p0 + 1], want[p0]);
                let (re2, im2) = (want[p1 + 1], want[p1]);
                want[p0] = re * t[i] + im * t[n4 + i];
                want[p1 + 1] = re * t[n4 + i] - im * t[i];
                let (t2, t3) = (t[n4 - i - 1], t[n2 - i - 1]);
                want[p1] = re2 * t2 + im2 * t3;
                want[p0 + 1] = re2 * t3 - im2 * t2;
                p0 += 2;
                p1 -= 2;
            }
            for i in 0..overlap / 2 {
                let (x1, x2) = (want[overlap - 1 - i], want[i]);
                want[i] = x2 * window[overlap - 1 - i] - x1 * window[i];
                want[overlap - 1 - i] = x2 * window[i] + x1 * window[overlap - 1 - i];
            }
            let peak = want.iter().fold(0.0f32, |a, x| a.max(x.abs()));
            let max = got.iter().zip(&want).fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
            assert!(max <= 2e-6 * peak, "n={n}: max {max} peak {peak}");
        }
    }
}
