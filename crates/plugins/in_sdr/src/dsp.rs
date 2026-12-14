//! Bloques de DSP: FIR de Kaiser, decimador polifásico y remuestreador fino de deriva.

use std::f64::consts::PI;

/// Bessel modificada de orden 0 (serie; 50 términos sobran para β ≤ 12).
fn i0(x: f64) -> f64 {
    let (mut s, mut t) = (1.0, 1.0);
    for k in 1..50 {
        t *= (x / 2.0 / k as f64).powi(2);
        s += t;
    }
    s
}

fn kaiser_beta(att: f64) -> f64 {
    if att > 50.0 {
        0.1102 * (att - 8.7)
    } else if att > 21.0 {
        0.5842 * (att - 21.0).powf(0.4) + 0.07886 * (att - 21.0)
    } else {
        0.0
    }
}

/// Paso bajo de fase lineal (ventana de Kaiser), ganancia en continua = 1.
/// `fc` = frecuencia de corte (−6 dB), `att` = rechazo en dB.
pub fn kaiser_lp(fc: f64, fs: f64, n: usize, att: f64) -> Vec<f32> {
    let beta = kaiser_beta(att);
    let m = (n - 1) as f64;
    let mut h: Vec<f64> = (0..n)
        .map(|i| {
            let x = i as f64 - m / 2.0;
            let s = if x == 0.0 { 2.0 * fc / fs } else { (2.0 * PI * fc / fs * x).sin() / (PI * x) };
            let r = if m > 0.0 { 2.0 * i as f64 / m - 1.0 } else { 0.0 };
            s * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta)
        })
        .collect();
    let g: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= g);
    h.iter().map(|&v| v as f32).collect()
}

/// Nº de coeficientes (impar) para `att` dB con banda de transición `df` Hz (fórmula de Kaiser).
pub fn ntaps(att: f64, df: f64, fs: f64) -> usize {
    (((att - 8.0) / (2.285 * 2.0 * PI * df / fs)).ceil() as usize).max(3) | 1
}

#[inline]
pub fn dot(h: &[f32], w: &[f32]) -> f32 {
    let mut acc = [0.0f32; 8];
    let ((hc, hr), (wc, wr)) = (h.as_chunks::<8>(), w.as_chunks::<8>());
    for (a, b) in hc.iter().zip(wc) {
        for k in 0..8 {
            acc[k] += a[k] * b[k];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (a, b) in hr.iter().zip(wr) {
        s += a * b;
    }
    s
}

/// FIR real con decimación por `m` (solo calcula las muestras de salida). Sin reservas
/// tras el primer bloque: el búfer interno se reutiliza.
pub struct Decim {
    h: Vec<f32>,
    buf: Vec<f32>,
    m: usize,
    phase: usize,
}

impl Decim {
    pub fn new(h: Vec<f32>, m: usize) -> Self {
        let n = h.len();
        Decim { h, buf: vec![0.0; n - 1], m: m.max(1), phase: 0 }
    }
    /// Retardo de grupo en muestras de entrada.
    pub fn delay(&self) -> f64 {
        (self.h.len() - 1) as f64 / 2.0
    }
    pub fn reset(&mut self) {
        let n = self.h.len();
        self.buf.clear();
        self.buf.resize(n - 1, 0.0);
        self.phase = 0;
    }
    pub fn run(&mut self, x: &[f32], out: &mut Vec<f32>) {
        let n = self.h.len();
        self.buf.extend_from_slice(x);
        let mut i = self.phase;
        while i + n <= self.buf.len() {
            out.push(dot(&self.h, &self.buf[i..i + n]));
            i += self.m;
        }
        let keep = self.buf.len() - (n - 1);
        self.phase = i - keep;
        self.buf.drain(..keep);
    }
}

/// Remuestreador de razón casi 1 (±`MAX_PPM`) para absorber la deriva entre el reloj del
/// dongle y el de la tarjeta de sonido. Sinc enventanado de 32 coeficientes y 256 fases
/// con interpolación lineal entre fases: respuesta plana ±0,01 dB hasta 15 kHz a 48 kHz y
/// rechazo ≥ 80 dB (Kaiser β = 8), muy por encima del ruido de la FM (≈ 70 dB de SINAD).
pub struct DriftResampler {
    ch: usize,
    table: Vec<f32>,
    /// Entrada pendiente (entrelazada), incluye `TAPS/2 − 1` frames de historia.
    buf: Vec<f32>,
    /// Posición fraccionaria (frames) dentro de `buf`, relativa al frame central.
    pos: f64,
}

const TAPS: usize = 32;
const PHASES: usize = 256;
pub const MAX_PPM: f64 = 200.0;

impl DriftResampler {
    pub fn new(ch: usize) -> Self {
        let beta = 8.0;
        let fc = 0.92; // fracción de Nyquist: 22 kHz a 48 kHz (el audio FM acaba en 15 kHz)
        let mut table = vec![0.0f32; (PHASES + 1) * TAPS];
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row = &mut table[p * TAPS..(p + 1) * TAPS];
            let mut sum = 0.0;
            let mut tmp = [0.0f64; TAPS];
            for (k, t) in tmp.iter_mut().enumerate() {
                // Coeficiente para la muestra x[i + k − (TAPS/2 − 1)] con la salida en i + frac.
                let x = k as f64 - (TAPS / 2 - 1) as f64 - frac;
                let s = if x.abs() < 1e-12 { fc } else { (PI * fc * x).sin() / (PI * x) };
                let r = x / (TAPS / 2) as f64;
                let w = if r.abs() <= 1.0 { i0(beta * (1.0 - r * r).sqrt()) / i0(beta) } else { 0.0 };
                *t = s * w;
                sum += *t;
            }
            for (o, t) in row.iter_mut().zip(tmp) {
                *o = (t / sum) as f32;
            }
        }
        let hist = (TAPS / 2 - 1) * ch;
        DriftResampler { ch, table, buf: vec![0.0; hist], pos: 0.0 }
    }

    /// Frames de entrada aún no consumidos.
    pub fn pending(&self) -> usize {
        (self.buf.len() / self.ch).saturating_sub(TAPS - 1).saturating_sub(self.pos as usize)
    }

    pub fn push(&mut self, x: &[f32]) {
        self.buf.extend_from_slice(x);
    }

    /// Produce hasta `max` frames avanzando `ratio` frames de entrada por frame de salida
    /// (1 = sin cambio). Devuelve los frames añadidos a `out`.
    pub fn run(&mut self, ratio: f64, max: usize, out: &mut Vec<f64>) -> usize {
        let ch = self.ch;
        let frames = self.buf.len() / ch;
        let mut n = 0;
        while n < max {
            let i = self.pos as usize;
            // Necesita x[i .. i + TAPS) disponibles.
            if i + TAPS > frames {
                break;
            }
            let frac = self.pos - i as f64;
            let fp = frac * PHASES as f64;
            let p = (fp as usize).min(PHASES - 1);
            let a = (fp - p as f64) as f32;
            let (h0, h1) = (&self.table[p * TAPS..(p + 1) * TAPS], &self.table[(p + 1) * TAPS..(p + 2) * TAPS]);
            for c in 0..ch {
                let mut s0 = 0.0f32;
                let mut s1 = 0.0f32;
                for k in 0..TAPS {
                    let v = self.buf[(i + k) * ch + c];
                    s0 += h0[k] * v;
                    s1 += h1[k] * v;
                }
                out.push((s0 + a * (s1 - s0)) as f64);
            }
            self.pos += ratio;
            n += 1;
        }
        // Descarta lo consumido conservando la historia.
        let drop = self.pos as usize;
        if drop > 4096 {
            self.buf.drain(..drop * ch);
            self.pos -= drop as f64;
        }
        n
    }

    pub fn reset(&mut self) {
        self.buf.clear();
        self.buf.resize((TAPS / 2 - 1) * self.ch, 0.0);
        self.pos = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decim_dc_gain_and_rate() {
        let mut d = Decim::new(kaiser_lp(20e3, 480e3, 101, 70.0), 10);
        let mut out = Vec::new();
        for _ in 0..7 {
            d.run(&[1.0; 1234], &mut out);
        }
        // 7·1234 = 8638 entradas con 100 ceros de historia inicial → ⌈8638/10⌉ salidas.
        assert_eq!(out.len(), 8638usize.div_ceil(10));
        assert!((out.last().unwrap() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn drift_resampler_is_transparent_at_ratio_one() {
        let mut r = DriftResampler::new(1);
        let x: Vec<f32> = (0..48000).map(|i| (2.0 * PI * 1000.0 * i as f64 / 48000.0).sin() as f32).collect();
        r.push(&x);
        let mut y = Vec::new();
        r.run(1.0, 100_000, &mut y);
        // Retardo de TAPS/2 − 1 = 15 frames: y[n] = x[n].
        let off = 0;
        let err = y.iter().enumerate().skip(64).take(40000).map(|(n, v)| (v - x[n + off] as f64).abs()).fold(0.0, f64::max);
        assert!(err < 2e-4, "error {err}");
    }

    #[test]
    fn drift_resampler_tone_at_15k_ratio_offset() {
        // 15 kHz con razón 1 + 200 ppm: amplitud dentro de ±0,01 dB.
        let mut r = DriftResampler::new(1);
        let x: Vec<f32> = (0..96000).map(|i| (2.0 * PI * 15000.0 * i as f64 / 48000.0).sin() as f32).collect();
        r.push(&x);
        let mut y = Vec::new();
        r.run(1.0002, 90_000, &mut y);
        let rms = (y[1000..80000].iter().map(|v| v * v).sum::<f64>() / 79000.0).sqrt();
        let db = 20.0 * (rms * 2f64.sqrt()).log10();
        assert!(db.abs() < 0.01, "{db} dB");
    }
}
