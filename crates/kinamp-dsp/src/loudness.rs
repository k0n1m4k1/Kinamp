//! Sonoridad integrada ITU-R BS.1770-4 / EBU R128 y pico de muestra.
//!
//! Ponderación K (shelving + paso alto, coeficientes recalculados para cualquier fs
//! con las constantes de libebur128), bloques de 400 ms con solape del 75 %
//! (subbloques de 100 ms), puerta absoluta −70 LUFS y relativa −10 LU.
//! Pesos de canal: 1,0 (L, R, C), 0 (LFE), 1,41 (surround) en 5.1.
//!
//! El pico es de muestra, no *true peak* (sin sobremuestreo ×4): puede quedarse
//! corto hasta ≈ 0,7 dB en material con mucha energía cerca de fs/2.

/// Referencia ReplayGain 2.0.
pub const RG_REFERENCE_LUFS: f64 = -18.0;

#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 3],
    z1: f64,
    z2: f64,
}

impl Biquad {
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z1;
        self.z1 = self.b[1] * x - self.a[1] * y + self.z2;
        self.z2 = self.b[2] * x - self.a[2] * y;
        y
    }
}

fn k_filters(fs: f64) -> (Biquad, Biquad) {
    use std::f64::consts::PI;
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        a: [1.0, 2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        ..Default::default()
    };
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (PI * f0 / fs).tan();
    let d = 1.0 + k / q + k * k;
    let hp = Biquad { b: [1.0, -2.0, 1.0], a: [1.0, 2.0 * (k * k - 1.0) / d, (1.0 - k / q + k * k) / d], ..Default::default() };
    (shelf, hp)
}

/// Medidor en flujo: `push` con audio entrelazado, `integrated` al final.
pub struct Loudness {
    ch: usize,
    weights: Vec<f64>,
    filt: Vec<(Biquad, Biquad)>,
    sub_len: usize,
    sub_n: usize,
    sub_acc: f64,
    /// Energía ponderada (suma de canales) de cada subbloque de 100 ms.
    subs: Vec<f64>,
    peak: f64,
}

impl Loudness {
    pub fn new(fs: f64, ch: usize) -> Loudness {
        let ch = ch.max(1);
        let weights = (0..ch)
            .map(|c| if ch == 6 { [1.0, 1.0, 1.0, 0.0, 1.41, 1.41][c] } else { 1.0 })
            .collect();
        Loudness {
            ch,
            weights,
            filt: (0..ch).map(|_| k_filters(fs)).collect(),
            sub_len: (fs / 10.0).round().max(1.0) as usize,
            sub_n: 0,
            sub_acc: 0.0,
            subs: Vec::new(),
            peak: 0.0,
        }
    }

    pub fn push(&mut self, x: &[f64]) {
        for f in x.chunks_exact(self.ch) {
            let mut e = 0.0;
            for (c, &v) in f.iter().enumerate() {
                self.peak = self.peak.max(v.abs());
                let (s, h) = &mut self.filt[c];
                let y = h.run(s.run(v));
                e += self.weights[c] * y * y;
            }
            self.sub_acc += e;
            self.sub_n += 1;
            if self.sub_n == self.sub_len {
                self.subs.push(self.sub_acc / self.sub_len as f64);
                self.sub_acc = 0.0;
                self.sub_n = 0;
            }
        }
    }

    /// Pico de muestra lineal (1,0 = 0 dBFS).
    pub fn peak(&self) -> f64 {
        self.peak
    }

    /// Sonoridad integrada en LUFS; `None` si < 400 ms o todo bajo la puerta absoluta.
    pub fn integrated(&self) -> Option<f64> {
        if self.subs.len() < 4 {
            return None;
        }
        let blocks: Vec<f64> = self.subs.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).collect();
        let lufs = |z: f64| -0.691 + 10.0 * z.log10();
        let abs: Vec<f64> = blocks.into_iter().filter(|&z| z > 0.0 && lufs(z) > -70.0).collect();
        if abs.is_empty() {
            return None;
        }
        let rel = lufs(abs.iter().sum::<f64>() / abs.len() as f64) - 10.0;
        let gated: Vec<f64> = abs.into_iter().filter(|&z| lufs(z) > rel).collect();
        Some(lufs(gated.iter().sum::<f64>() / gated.len() as f64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seno de 1 kHz estéreo a `dbfs` (pico) durante `secs`.
    fn sine(out: &mut Vec<f64>, fs: f64, dbfs: f64, secs: f64) {
        let a = 10f64.powf(dbfs / 20.0);
        let start = out.len() / 2;
        for i in 0..(secs * fs) as usize {
            let v = a * (2.0 * std::f64::consts::PI * 1000.0 * (start + i) as f64 / fs).sin();
            out.push(v);
            out.push(v);
        }
    }

    fn measure(parts: &[(f64, f64)], fs: f64) -> f64 {
        let mut x = Vec::new();
        for &(d, s) in parts {
            sine(&mut x, fs, d, s);
        }
        let mut m = Loudness::new(fs, 2);
        m.push(&x);
        m.integrated().unwrap()
    }

    /// Casos de EBU Tech 3341 (tolerancia de la norma ±0,1 LU).
    #[test]
    fn ebu_3341() {
        for fs in [44100.0, 48000.0] {
            let cases: [(&[(f64, f64)], f64); 4] = [
                (&[(-23.0, 20.0)], -23.0),
                (&[(-33.0, 20.0)], -33.0),
                (&[(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)], -23.0),
                (&[(-26.0, 20.0), (-20.0, 20.1), (-26.0, 20.0)], -23.0),
            ];
            for (i, (parts, want)) in cases.iter().enumerate() {
                let l = measure(parts, fs);
                println!("fs {fs} caso {} → {l:.3} LUFS (esperado {want})", i + 1);
                assert!((l - want).abs() < 0.1, "caso {} fs {fs}: {l}", i + 1);
            }
        }
    }

    #[test]
    fn silence_is_none() {
        let mut m = Loudness::new(48000.0, 2);
        m.push(&vec![0.0; 96000]);
        assert!(m.integrated().is_none());
    }
}
