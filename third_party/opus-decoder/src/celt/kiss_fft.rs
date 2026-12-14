#![allow(dead_code)]

//! Minimal CELT FFT primitives for decoder path.
//!
//! This module intentionally implements only the inverse transform behavior
//! needed by the decoder. It follows the libopus scaling convention where the
//! inverse FFT is unscaled and the forward path applies `1/N`.

use core::f32::consts::PI;

/// Complex number used by CELT FFT/MDCT primitives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Complex32 {
    /// Real component.
    pub re: f32,
    /// Imaginary component.
    pub im: f32,
}

impl Complex32 {
    /// Create a complex value from real and imaginary parts.
    ///
    /// Params: `re` is the real component, `im` is the imaginary component.
    /// Returns: a new `Complex32`.
    pub const fn new(re: f32, im: f32) -> Self {
        Self { re, im }
    }
}

/// Inverse-only FFT plan for CELT decoder usage.
#[derive(Debug, Clone)]
pub(crate) struct KissFft {
    nfft: usize,
    inv_twiddles: Vec<Complex32>,
}

impl KissFft {
    /// Build an inverse FFT plan with runtime twiddle generation.
    ///
    /// Params: `nfft` is the FFT size.
    /// Returns: a plan containing precomputed inverse twiddles.
    pub fn new(nfft: usize) -> Self {
        let mut inv_twiddles = Vec::with_capacity(nfft);
        for k in 0..nfft {
            let phase = 2.0 * PI * (k as f32) / (nfft as f32);
            inv_twiddles.push(Complex32::new(phase.cos(), phase.sin()));
        }
        Self { nfft, inv_twiddles }
    }

    /// Return FFT size configured in this plan.
    ///
    /// Params: none.
    /// Returns: number of points in the transform.
    pub fn len(&self) -> usize {
        self.nfft
    }

    /// Compute unscaled inverse FFT.
    ///
    /// Params: `input` is frequency-domain complex spectrum, `output` is
    /// destination time-domain buffer and must have length `self.len()`.
    /// Returns: `Ok(())` on success, otherwise a static validation error.
    pub fn ifft(&self, input: &[Complex32], output: &mut [Complex32]) -> Result<(), &'static str> {
        if input.len() != self.nfft || output.len() != self.nfft {
            return Err("kiss_fft length mismatch");
        }
        for out in output.iter_mut() {
            *out = Complex32::new(0.0, 0.0);
        }
        for (n, out) in output.iter_mut().enumerate() {
            let mut acc_re = 0.0f32;
            let mut acc_im = 0.0f32;
            for (k, xk) in input.iter().enumerate() {
                let tw = self.inv_twiddles[(k * n) % self.nfft];
                acc_re += xk.re * tw.re - xk.im * tw.im;
                acc_im += xk.re * tw.im + xk.im * tw.re;
            }
            *out = Complex32::new(acc_re, acc_im);
        }
        Ok(())
    }

    /// Compute unscaled forward FFT.
    ///
    /// Params: `input` is time-domain complex vector, `output` is destination
    /// frequency-domain buffer and must have length `self.len()`.
    /// Returns: `Ok(())` on success, otherwise a static validation error.
    pub fn fft(&self, input: &[Complex32], output: &mut [Complex32]) -> Result<(), &'static str> {
        if input.len() != self.nfft || output.len() != self.nfft {
            return Err("kiss_fft length mismatch");
        }
        for out in output.iter_mut() {
            *out = Complex32::new(0.0, 0.0);
        }
        for (n, out) in output.iter_mut().enumerate() {
            let mut acc_re = 0.0f32;
            let mut acc_im = 0.0f32;
            for (k, xk) in input.iter().enumerate() {
                let tw = self.inv_twiddles[(k * n) % self.nfft];
                // Conjugate inverse twiddle gives forward phase.
                acc_re += xk.re * tw.re + xk.im * tw.im;
                acc_im += -xk.re * tw.im + xk.im * tw.re;
            }
            *out = Complex32::new(acc_re, acc_im);
        }
        Ok(())
    }
}

/// KINAMP: mixed-radix (2, 3, 4, 5) forward FFT plan, unscaled, kiss_fft layout.
///
/// Decimation in time: the input is scattered once through [`FftPlan::bitrev`]
/// (digit reversal) and then transformed in place, stage by stage, from the
/// innermost factor to the outermost one. Twiddles `exp(-2πik/n)` are computed in
/// f64 once per plan and stored as f32. Cost O(n·Σfᵢ) instead of the O(n²) DFT
/// with `sin_cos` per term that 0.1.1 used.
#[derive(Debug, Clone)]
pub(crate) struct FftPlan {
    n: usize,
    /// Radices, outermost first (product = `n`).
    factors: Vec<usize>,
    /// `twiddles[k] = exp(-2πik/n)`.
    twiddles: Vec<Complex32>,
    /// Position in the work buffer where input sample `i` must be written.
    bitrev: Vec<usize>,
}

impl FftPlan {
    /// Build a plan for `n` points (`n ≥ 1`).
    pub fn new(n: usize) -> Self {
        assert!(n >= 1, "fft size must be at least 1");
        let mut factors = Vec::new();
        let mut rest = n;
        for p in [4usize, 2, 3, 5] {
            while rest % p == 0 {
                factors.push(p);
                rest /= p;
            }
        }
        // Any other prime goes through the generic O(p²) butterfly.
        let mut p = 7usize;
        while rest > 1 {
            while rest % p == 0 {
                factors.push(p);
                rest /= p;
            }
            p += 2;
        }
        let twiddles = (0..n)
            .map(|k| {
                let ph = -2.0 * core::f64::consts::PI * k as f64 / n as f64;
                Complex32::new(ph.cos() as f32, ph.sin() as f32)
            })
            .collect();
        let mut perm = vec![0usize; n];
        Self::build_perm(&mut perm, 0, 0, 1, &factors);
        let mut bitrev = vec![0usize; n];
        for (pos, &src) in perm.iter().enumerate() {
            bitrev[src] = pos;
        }
        Self {
            n,
            factors,
            twiddles,
            bitrev,
        }
    }

    /// `perm[pos] = source index` for the kiss_fft recursion (`kf_work`).
    fn build_perm(perm: &mut [usize], out: usize, src: usize, fstride: usize, factors: &[usize]) {
        let p = factors.first().copied().unwrap_or(1);
        let m: usize = factors.iter().skip(1).product();
        if factors.len() <= 1 {
            for j in 0..p {
                perm[out + j] = src + j * fstride;
            }
        } else {
            for q in 0..p {
                Self::build_perm(perm, out + q * m, src + q * fstride, fstride * p, &factors[1..]);
            }
        }
    }

    /// Number of points.
    pub fn len(&self) -> usize {
        self.n
    }

    /// Input permutation: write input sample `i` to `buf[bitrev()[i]]` before
    /// calling [`FftPlan::process_scattered`].
    pub fn bitrev(&self) -> &[usize] {
        &self.bitrev
    }

    /// Forward FFT of `input` (natural order) into `output`.
    pub fn forward(&self, input: &[Complex32], output: &mut [Complex32]) {
        assert!(input.len() == self.n && output.len() == self.n);
        for (x, &pos) in input.iter().zip(self.bitrev.iter()) {
            output[pos] = *x;
        }
        self.process_scattered(output);
    }

    /// In-place forward FFT of a buffer already scattered through `bitrev`.
    pub fn process_scattered(&self, buf: &mut [Complex32]) {
        let _kprof = crate::kprof::Scope::new(8);
        let buf = &mut buf[..self.n];
        let nf = self.factors.len();
        // fstride[s] = product of the factors outside stage s.
        let mut m = 1usize;
        for s in (0..nf).rev() {
            let p = self.factors[s];
            let fstride = self.n / (p * m);
            for block in buf.chunks_exact_mut(p * m) {
                match p {
                    2 => bfly2(block, m, fstride, &self.twiddles),
                    3 => bfly3(block, m, fstride, &self.twiddles),
                    4 => bfly4(block, m, fstride, &self.twiddles),
                    5 => bfly5(block, m, fstride, &self.twiddles),
                    _ => bfly_generic(block, p, m, fstride, &self.twiddles),
                }
            }
            m *= p;
        }
    }
}

#[inline(always)]
fn cmul(a: Complex32, b: Complex32) -> Complex32 {
    Complex32::new(a.re * b.re - a.im * b.im, a.re * b.im + a.im * b.re)
}

#[inline(always)]
fn add(a: Complex32, b: Complex32) -> Complex32 {
    Complex32::new(a.re + b.re, a.im + b.im)
}

#[inline(always)]
fn sub(a: Complex32, b: Complex32) -> Complex32 {
    Complex32::new(a.re - b.re, a.im - b.im)
}

fn bfly2(b: &mut [Complex32], m: usize, fstride: usize, tw: &[Complex32]) {
    let (lo, hi) = b.split_at_mut(m);
    for k in 0..m {
        let t = cmul(hi[k], tw[k * fstride]);
        hi[k] = sub(lo[k], t);
        lo[k] = add(lo[k], t);
    }
}

fn bfly3(b: &mut [Complex32], m: usize, fstride: usize, tw: &[Complex32]) {
    // Forward W3 = exp(-2πi/3): imaginary part -√3/2.
    let s3 = -(0.75f64.sqrt() as f32);
    for k in 0..m {
        let a0 = b[k];
        let a1 = cmul(b[k + m], tw[k * fstride]);
        let a2 = cmul(b[k + 2 * m], tw[2 * k * fstride]);
        let s = add(a1, a2);
        let d = sub(a1, a2);
        let h = Complex32::new(a0.re - 0.5 * s.re, a0.im - 0.5 * s.im);
        // ±i·s3·d
        let r = Complex32::new(-s3 * d.im, s3 * d.re);
        b[k] = add(a0, s);
        b[k + m] = add(h, r);
        b[k + 2 * m] = sub(h, r);
    }
}

fn bfly4(b: &mut [Complex32], m: usize, fstride: usize, tw: &[Complex32]) {
    for k in 0..m {
        let a0 = b[k];
        let a1 = cmul(b[k + m], tw[k * fstride]);
        let a2 = cmul(b[k + 2 * m], tw[2 * k * fstride]);
        let a3 = cmul(b[k + 3 * m], tw[3 * k * fstride]);
        let s02 = add(a0, a2);
        let d02 = sub(a0, a2);
        let s13 = add(a1, a3);
        let d13 = sub(a1, a3);
        // -i·d13
        let r = Complex32::new(d13.im, -d13.re);
        b[k] = add(s02, s13);
        b[k + m] = add(d02, r);
        b[k + 2 * m] = sub(s02, s13);
        b[k + 3 * m] = sub(d02, r);
    }
}

fn bfly5(b: &mut [Complex32], m: usize, fstride: usize, tw: &[Complex32]) {
    let c1 = (2.0 * core::f64::consts::PI / 5.0).cos() as f32;
    let c2 = (4.0 * core::f64::consts::PI / 5.0).cos() as f32;
    let s1 = (2.0 * core::f64::consts::PI / 5.0).sin() as f32;
    let s2 = (4.0 * core::f64::consts::PI / 5.0).sin() as f32;
    for k in 0..m {
        let a0 = b[k];
        let a1 = cmul(b[k + m], tw[k * fstride]);
        let a2 = cmul(b[k + 2 * m], tw[2 * k * fstride]);
        let a3 = cmul(b[k + 3 * m], tw[3 * k * fstride]);
        let a4 = cmul(b[k + 4 * m], tw[4 * k * fstride]);
        let s14 = add(a1, a4);
        let d14 = sub(a1, a4);
        let s23 = add(a2, a3);
        let d23 = sub(a2, a3);
        let ar1 = Complex32::new(a0.re + c1 * s14.re + c2 * s23.re, a0.im + c1 * s14.im + c2 * s23.im);
        let br1 = Complex32::new(s1 * d14.re + s2 * d23.re, s1 * d14.im + s2 * d23.im);
        let ar2 = Complex32::new(a0.re + c2 * s14.re + c1 * s23.re, a0.im + c2 * s14.im + c1 * s23.im);
        let br2 = Complex32::new(s2 * d14.re - s1 * d23.re, s2 * d14.im - s1 * d23.im);
        b[k] = add(a0, add(s14, s23));
        // X1 = A1 - i·B1, X4 = A1 + i·B1 (idem X2/X3 with A2, B2).
        b[k + m] = Complex32::new(ar1.re + br1.im, ar1.im - br1.re);
        b[k + 4 * m] = Complex32::new(ar1.re - br1.im, ar1.im + br1.re);
        b[k + 2 * m] = Complex32::new(ar2.re + br2.im, ar2.im - br2.re);
        b[k + 3 * m] = Complex32::new(ar2.re - br2.im, ar2.im + br2.re);
    }
}

fn bfly_generic(b: &mut [Complex32], p: usize, m: usize, fstride: usize, tw: &[Complex32]) {
    let n = tw.len();
    let mut a = vec![Complex32::new(0.0, 0.0); p];
    for k in 0..m {
        for (q, aq) in a.iter_mut().enumerate() {
            *aq = cmul(b[k + q * m], tw[(q * k * fstride) % n]);
        }
        for u in 0..p {
            let mut acc = Complex32::new(0.0, 0.0);
            for (q, aq) in a.iter().enumerate() {
                // W_p^{qu} = tw[(q·u·n/p) mod n]
                acc = add(acc, cmul(*aq, tw[(q * u * (n / p)) % n]));
            }
            b[k + u * m] = acc;
        }
    }
}

/// Forward DFT O(n²) in f64 on flat interleaved complex buffers.
///
/// KINAMP: this was the decoder's FFT in 0.1.1; kept only as the test reference
/// for [`FftPlan`].
///
/// Params: `input`/`output` are `[re0, im0, re1, im1, ...]` and `n` is the
/// number of complex samples.
/// Returns: nothing; writes the forward transform to `output`.
#[cfg(test)]
pub(crate) fn flat_fft_forward(input: &[f32], output: &mut [f32], n: usize) {
    assert!(input.len() >= 2 * n && output.len() >= 2 * n);
    for k in 0..n {
        let mut sum_re = 0.0f64;
        let mut sum_im = 0.0f64;
        for j in 0..n {
            let angle = -2.0 * PI as f64 * (k as f64) * (j as f64) / (n as f64);
            let (sin_a, cos_a) = angle.sin_cos();
            let re = input[2 * j] as f64;
            let im = input[2 * j + 1] as f64;
            sum_re += re * cos_a - im * sin_a;
            sum_im += re * sin_a + im * cos_a;
        }
        output[2 * k] = sum_re as f32;
        output[2 * k + 1] = sum_im as f32;
    }
}

/// KINAMP: exact DFT reference (f64 phase with `f64::consts::PI`, phase index
/// reduced mod n), for tests. 0.1.1's `flat_fft_forward` used `f32` π promoted to
/// f64 (relative error 2,8e-8), which adds a phase error proportional to k·j.
#[cfg(test)]
pub(crate) fn dft_exact(input: &[f32], output: &mut [f32], n: usize) {
    for k in 0..n {
        let (mut sr, mut si) = (0.0f64, 0.0f64);
        for j in 0..n {
            let ph = -2.0 * core::f64::consts::PI * ((k * j) % n) as f64 / n as f64;
            let (s, c) = ph.sin_cos();
            let (re, im) = (input[2 * j] as f64, input[2 * j + 1] as f64);
            sr += re * c - im * s;
            si += re * s + im * c;
        }
        output[2 * k] = sr as f32;
        output[2 * k + 1] = si as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::{Complex32, KissFft};
    use core::f32::consts::PI;

    /// Compute libopus-style forward DFT with `1/N` scaling for tests.
    ///
    /// Params: `input` is time-domain complex vector.
    /// Returns: scaled frequency-domain vector.
    fn forward_scaled(input: &[Complex32]) -> Vec<Complex32> {
        let n = input.len();
        let mut out = vec![Complex32::new(0.0, 0.0); n];
        for (k, yk) in out.iter_mut().enumerate() {
            let mut acc_re = 0.0f32;
            let mut acc_im = 0.0f32;
            for (n_idx, xn) in input.iter().enumerate() {
                let phase = -2.0 * PI * (k as f32) * (n_idx as f32) / (n as f32);
                let c = phase.cos();
                let s = phase.sin();
                acc_re += xn.re * c - xn.im * s;
                acc_im += xn.re * s + xn.im * c;
            }
            *yk = Complex32::new(acc_re / (n as f32), acc_im / (n as f32));
        }
        out
    }

    #[test]
    fn ifft_roundtrip_matches_input() {
        let n = 60usize;
        let fft = KissFft::new(n);
        let mut input = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / n as f32;
            input.push(Complex32::new(
                (2.0 * PI * 3.0 * t).sin(),
                (2.0 * PI * 5.0 * t).cos(),
            ));
        }
        let freq = forward_scaled(&input);
        let mut recon = vec![Complex32::new(0.0, 0.0); n];
        fft.ifft(&freq, &mut recon).expect("ifft must succeed");
        for (a, b) in input.iter().zip(recon.iter()) {
            assert!(
                (a.re - b.re).abs() < 2e-5,
                "re mismatch: {} vs {}",
                a.re,
                b.re
            );
            assert!(
                (a.im - b.im).abs() < 2e-5,
                "im mismatch: {} vs {}",
                a.im,
                b.im
            );
        }
    }

    /// KINAMP: FftPlan frente a una DFT exacta en f64, todos los tamaños CELT
    /// (60/120/240/480) más radices sueltos y un primo (7·11) por la vía genérica.
    /// Imprime también el error de la DFT de 0.1.1 (π en f32) frente a la exacta.
    #[test]
    fn fft_plan_matches_reference_dft() {
        use super::{FftPlan, dft_exact, flat_fft_forward};
        for n in [1usize, 2, 3, 4, 5, 8, 15, 60, 77, 120, 240, 480] {
            let plan = FftPlan::new(n);
            let input: Vec<Complex32> = (0..n)
                .map(|i| {
                    let t = i as f32;
                    Complex32::new((0.37 * t).sin() + 0.1 * (t * 1.7).cos(), (0.11 * t * t).cos())
                })
                .collect();
            let mut out = vec![Complex32::new(0.0, 0.0); n];
            plan.forward(&input, &mut out);
            let flat: Vec<f32> = input.iter().flat_map(|c| [c.re, c.im]).collect();
            let mut want = vec![0.0f32; 2 * n];
            dft_exact(&flat, &mut want, n);
            let mut old = vec![0.0f32; 2 * n];
            flat_fft_forward(&flat, &mut old, n);
            let scale = (n as f32).sqrt();
            let mut max = 0.0f32;
            let mut max_old = 0.0f32;
            for k in 0..n {
                max = max.max((out[k].re - want[2 * k]).abs()).max((out[k].im - want[2 * k + 1]).abs());
                max_old = max_old.max((old[2 * k] - want[2 * k]).abs()).max((old[2 * k + 1] - want[2 * k + 1]).abs());
            }
            println!("n={n}: err/√n FftPlan {:.2e}, DFT 0.1.1 {:.2e}", max / scale, max_old / scale);
            // Error relativo a la norma típica de salida (√n·|x|): < 1e-6 en f32.
            assert!(max / scale < 1e-6, "n={n}: max err {max}");
        }
    }
}
