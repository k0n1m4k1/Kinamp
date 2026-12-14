//! Convolución FIR por FFT: overlap-save particionado uniforme (UPOLS) y el
//! envoltorio de streaming [`FftEq`] con compensación de latencia.
//!
//! Coste por canal y bloque de B muestras: 1 rFFT + 1 irFFT de 2B y P·(B+1)
//! productos complejos, P = ⌈L/B⌉. Con L = 32767, B = 2048: P = 16 → ~16 MAC
//! complejos por muestra (calculado).
//!
//! Alineación: el FIR causal h tiene retardo de grupo D. Se descartan las D
//! primeras salidas, de modo que la muestra emitida n corresponde a la entrada n
//! (el motor lee D + B muestras por delante; en reproducción de fichero es gratis).
//! Invariante: `total_out ≤ total_in`; `finish` iguala ambos.

use std::collections::VecDeque;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::eq::{EqParams, design};

type C64 = Complex<f64>;

/// Tamaño de partición. 2048 muestras = 42,7 ms a 48 kHz: granularidad de los
/// cambios de filtro (cada cambio hace crossfade durante un bloque).
pub const BLOCK: usize = 2048;

struct Chan {
    /// Ventana de 2B muestras: [bloque anterior | bloque actual].
    win: Vec<f64>,
    /// Línea de retardo en frecuencia: espectros de los P últimos bloques.
    fdl: Vec<Vec<C64>>,
}

pub struct Upols {
    b: usize,
    parts: usize,
    fwd: Arc<dyn RealToComplex<f64>>,
    inv: Arc<dyn ComplexToReal<f64>>,
    h: Vec<Vec<C64>>,
    h_next: Option<Vec<Vec<C64>>>,
    head: usize,
    ch: Vec<Chan>,
    tw: Vec<f64>,
    acc: Vec<C64>,
    ya: Vec<f64>,
    yb: Vec<f64>,
}

impl Upols {
    pub fn new(b: usize, max_len: usize, channels: usize) -> Self {
        let n = 2 * b;
        let mut planner = RealFftPlanner::<f64>::new();
        let fwd = planner.plan_fft_forward(n);
        let inv = planner.plan_fft_inverse(n);
        let parts = max_len.div_ceil(b).max(1);
        let zero = vec![C64::new(0.0, 0.0); b + 1];
        Upols {
            b,
            parts,
            fwd,
            inv,
            h: vec![zero.clone(); parts],
            h_next: None,
            head: 0,
            ch: (0..channels)
                .map(|_| Chan { win: vec![0.0; n], fdl: vec![zero.clone(); parts] })
                .collect(),
            tw: vec![0.0; n],
            acc: zero,
            ya: vec![0.0; n],
            yb: vec![0.0; n],
        }
    }

    fn spectra(&mut self, taps: &[f64]) -> Vec<Vec<C64>> {
        assert!(taps.len() <= self.parts * self.b, "FIR más largo que las particiones");
        let n = 2 * self.b;
        (0..self.parts)
            .map(|p| {
                let mut t = vec![0.0; n];
                let lo = (p * self.b).min(taps.len());
                let hi = ((p + 1) * self.b).min(taps.len());
                t[..hi - lo].copy_from_slice(&taps[lo..hi]);
                let mut s = vec![C64::new(0.0, 0.0); self.b + 1];
                self.fwd.process(&mut t, &mut s).expect("rfft");
                // Normalización de la irFFT (1/N) incluida en el filtro.
                for c in s.iter_mut() {
                    *c /= n as f64;
                }
                s
            })
            .collect()
    }

    /// Filtro inmediato (sin crossfade): para el estado inicial.
    pub fn set_filter_now(&mut self, taps: &[f64]) {
        self.h = self.spectra(taps);
        self.h_next = None;
    }

    /// Filtro nuevo: el siguiente bloque hace crossfade de coseno alzado viejo → nuevo.
    pub fn set_filter(&mut self, taps: &[f64]) {
        self.h_next = Some(self.spectra(taps));
    }

    fn convolve(&mut self, c: usize, use_next: bool, out: &mut [f64]) {
        let parts = self.parts;
        let h = if use_next { self.h_next.as_ref().unwrap() } else { &self.h };
        self.acc.iter_mut().for_each(|a| *a = C64::new(0.0, 0.0));
        for p in 0..parts {
            let x = &self.ch[c].fdl[(self.head + parts - p) % parts];
            for ((a, xv), hv) in self.acc.iter_mut().zip(x).zip(&h[p]) {
                *a += xv * hv;
            }
        }
        self.acc[0].im = 0.0;
        let last = self.acc.len() - 1;
        self.acc[last].im = 0.0;
        self.inv.process(&mut self.acc, out).expect("irfft");
    }

    /// Procesa un bloque de B muestras por canal (planar).
    pub fn process(&mut self, input: &[Vec<f64>], output: &mut [Vec<f64>]) {
        let b = self.b;
        self.head = (self.head + 1) % self.parts;
        for c in 0..self.ch.len() {
            let chan = &mut self.ch[c];
            chan.win.copy_within(b.., 0);
            chan.win[b..].copy_from_slice(&input[c][..b]);
            self.tw.copy_from_slice(&chan.win);
            let head = self.head;
            self.fwd.process(&mut self.tw, &mut self.ch[c].fdl[head]).expect("rfft");
        }
        let xfade = self.h_next.is_some();
        for c in 0..self.ch.len() {
            let mut ya = std::mem::take(&mut self.ya);
            self.convolve(c, false, &mut ya);
            if xfade {
                let mut yb = std::mem::take(&mut self.yb);
                self.convolve(c, true, &mut yb);
                for i in 0..b {
                    let t = (i as f64 + 0.5) / b as f64;
                    let g = 0.5 - 0.5 * (std::f64::consts::PI * t).cos();
                    output[c][i] = ya[b + i] * (1.0 - g) + yb[b + i] * g;
                }
                self.yb = yb;
            } else {
                output[c][..b].copy_from_slice(&ya[b..]);
            }
            self.ya = ya;
        }
        if let Some(h) = self.h_next.take() {
            self.h = h;
        }
    }

    pub fn reset(&mut self) {
        for ch in &mut self.ch {
            ch.win.iter_mut().for_each(|v| *v = 0.0);
            for s in &mut ch.fdl {
                s.iter_mut().for_each(|v| *v = C64::new(0.0, 0.0));
            }
        }
        if let Some(h) = self.h_next.take() {
            self.h = h;
        }
    }
}

/// EQ FIR en streaming, entrelazado, con salida alineada a la entrada.
pub struct FftEq {
    fs: f64,
    channels: usize,
    params: EqParams,
    delay: usize,
    conv: Upols,
    block_in: Vec<Vec<f64>>,
    block_out: Vec<Vec<f64>>,
    filled: usize,
    dry: Vec<VecDeque<f64>>,
    wet: Vec<VecDeque<f64>>,
    discard: usize,
    total_in: u64,
    total_out: u64,
    wet_gain: f64,
}

impl FftEq {
    pub fn new(fs: f64, channels: usize, params: EqParams) -> Self {
        let channels = channels.max(1);
        let taps = design(&params, fs);
        let mut conv = Upols::new(BLOCK, taps.len(), channels);
        conv.set_filter_now(&taps);
        let delay = params.delay();
        FftEq {
            fs,
            channels,
            delay,
            conv,
            block_in: vec![vec![0.0; BLOCK]; channels],
            block_out: vec![vec![0.0; BLOCK]; channels],
            filled: 0,
            dry: vec![VecDeque::new(); channels],
            wet: vec![VecDeque::new(); channels],
            discard: delay,
            total_in: 0,
            total_out: 0,
            wet_gain: if params.enabled { 1.0 } else { 0.0 },
            params,
        }
    }

    pub fn params(&self) -> &EqParams {
        &self.params
    }
    pub fn sample_rate(&self) -> f64 {
        self.fs
    }
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Aplica parámetros. Devuelve `true` si hubo que reconstruir (fase/longitud):
    /// el estado se pierde y el llamante debe tratarlo como un seek.
    pub fn set_params(&mut self, p: EqParams) -> bool {
        if !p.same_structure(&self.params) {
            *self = FftEq::new(self.fs, self.channels, p);
            return true;
        }
        if !p.same_curve(&self.params) {
            let taps = design(&p, self.fs);
            self.conv.set_filter(&taps);
        }
        self.params = p;
        false
    }

    /// Frames entrados y aún no emitidos.
    pub fn pending_frames(&self) -> u64 {
        self.total_in - self.total_out
    }

    pub fn reset(&mut self) {
        self.conv.reset();
        self.filled = 0;
        for q in self.dry.iter_mut().chain(self.wet.iter_mut()) {
            q.clear();
        }
        self.discard = self.delay;
        self.total_in = 0;
        self.total_out = 0;
        self.wet_gain = if self.params.enabled { 1.0 } else { 0.0 };
    }

    fn push_frame(&mut self, frame: &[f64]) {
        for c in 0..self.channels {
            self.block_in[c][self.filled] = frame[c];
            self.dry[c].push_back(frame[c]);
        }
        self.filled += 1;
        if self.filled == BLOCK {
            self.conv.process(&self.block_in, &mut self.block_out);
            self.filled = 0;
            let skip = self.discard.min(BLOCK);
            self.discard -= skip;
            for c in 0..self.channels {
                self.wet[c].extend(&self.block_out[c][skip..]);
            }
        }
    }

    fn emit(&mut self, out: &mut Vec<f64>, limit: u64) {
        let avail = self.wet[0].len().min(self.dry[0].len()) as u64;
        let n = avail.min(limit - self.total_out) as usize;
        let target = if self.params.enabled { 1.0 } else { 0.0 };
        let step = 1.0 / BLOCK as f64;
        out.reserve(n * self.channels);
        for _ in 0..n {
            if self.wet_gain != target {
                self.wet_gain = if target > self.wet_gain {
                    (self.wet_gain + step).min(1.0)
                } else {
                    (self.wet_gain - step).max(0.0)
                };
            }
            let g = self.wet_gain;
            for c in 0..self.channels {
                let d = self.dry[c].pop_front().unwrap();
                let w = self.wet[c].pop_front().unwrap();
                // Rutas puras exactas: seco bit a bit con EQ apagado.
                out.push(if g == 0.0 {
                    d
                } else if g == 1.0 {
                    w
                } else {
                    d + (w - d) * g
                });
            }
        }
        self.total_out += n as u64;
    }

    /// Procesa frames entrelazados; añade a `out` los frames listos (pueden ser 0
    /// al principio, mientras se llena el lookahead de D + B).
    pub fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        for frame in input.chunks_exact(self.channels) {
            self.push_frame(frame);
        }
        self.total_in += (input.len() / self.channels) as u64;
        self.emit(out, self.total_in);
    }

    /// Fin de stream: vacía el lookahead. Tras esto `total_out == total_in`.
    pub fn finish(&mut self, out: &mut Vec<f64>) {
        let zero = vec![0.0; self.channels];
        while self.total_out < self.total_in {
            let before = self.total_out;
            for _ in 0..BLOCK {
                self.push_frame(&zero);
            }
            self.emit(out, self.total_in);
            debug_assert!(self.total_out > before || self.discard > 0 || self.filled != 0);
        }
        self.reset();
    }

    /// ¿Altera la señal? (para decidir dither en la salida).
    pub fn is_active(&self) -> bool {
        self.params.enabled || self.wet_gain > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{Band, Phase};

    fn lcg(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*seed >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }

    /// UPOLS = convolución directa en el dominio del tiempo.
    #[test]
    fn upols_matches_direct() {
        let b = 64;
        let mut seed = 1;
        let h: Vec<f64> = (0..300).map(|_| lcg(&mut seed)).collect();
        let x: Vec<f64> = (0..b * 12).map(|_| lcg(&mut seed)).collect();
        let mut u = Upols::new(b, h.len(), 1);
        u.set_filter_now(&h);
        let mut y = Vec::new();
        let mut out = vec![vec![0.0; b]];
        for blk in x.chunks(b) {
            u.process(&[blk.to_vec()], &mut out);
            y.extend_from_slice(&out[0]);
        }
        let mut maxe: f64 = 0.0;
        for n in 0..x.len() {
            let mut s = 0.0;
            for (k, hk) in h.iter().enumerate() {
                if n >= k {
                    s += hk * x[n - k];
                }
            }
            maxe = maxe.max((s - y[n]).abs());
        }
        println!("UPOLS vs directa: error máx = {maxe:.3e}");
        assert!(maxe < 1e-12);
    }

    /// EQ apagado: salida bit-exacta e igual longitud; con finish todo sale.
    #[test]
    fn bypass_is_bit_exact_and_aligned() {
        let mut seed = 7;
        let x: Vec<f64> = (0..2 * 50_000).map(|_| lcg(&mut seed) * 0.5).collect();
        let mut eq = FftEq::new(48000.0, 2, EqParams { taps: 8191, ..Default::default() });
        let mut y = Vec::new();
        for c in x.chunks(2 * 777) {
            eq.process(c, &mut y);
        }
        eq.finish(&mut y);
        assert_eq!(y.len(), x.len());
        assert!(x == y, "bypass no bit-exacto");
    }

    /// EQ activo plano con fase lineal: salida alineada (sin retardo) y error < 1e-9.
    #[test]
    fn flat_linear_is_aligned() {
        let mut seed = 9;
        let x: Vec<f64> = (0..40_000).map(|_| lcg(&mut seed) * 0.5).collect();
        let p = EqParams { enabled: true, taps: 8191, phase: Phase::Linear, ..Default::default() };
        let mut eq = FftEq::new(44100.0, 1, p);
        let mut y = Vec::new();
        eq.process(&x, &mut y);
        eq.finish(&mut y);
        assert_eq!(y.len(), x.len());
        let e = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        println!("plano lineal: error máx = {e:.3e}");
        assert!(e < 1e-9);
    }

    /// Ganancia de un seno a través del EQ = respuesta analógica en esa frecuencia.
    #[test]
    fn sine_gain_matches_target() {
        let fs = 48000.0;
        let mut p = EqParams { enabled: true, taps: 32767, ..Default::default() };
        p.bands = vec![Band::peak(1000.0, 9.0, 2.0)];
        for phase in [Phase::Linear, Phase::Minimum] {
            p.phase = phase;
            for f in [250.0, 800.0, 1000.0, 3000.0] {
                let x: Vec<f64> = (0..96_000).map(|n| (2.0 * std::f64::consts::PI * f * n as f64 / fs).sin() * 0.25).collect();
                let mut eq = FftEq::new(fs, 1, p.clone());
                let mut y = Vec::new();
                eq.process(&x, &mut y);
                eq.finish(&mut y);
                let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
                let g = 20.0 * (rms(&y[40_000..90_000]) / rms(&x[40_000..90_000])).log10();
                let t = p.magnitude_db(f);
                println!("{phase:?} {f:6} Hz: medido {g:+.4} dB, objetivo {t:+.4} dB");
                assert!((g - t).abs() < 0.01);
            }
        }
    }

    /// Cambio de curva en caliente: sin discontinuidad > salto de la propia señal.
    #[test]
    fn param_change_is_smooth() {
        let fs = 48000.0;
        let mut p = EqParams { enabled: true, taps: 8191, ..Default::default() };
        let mut eq = FftEq::new(fs, 1, p.clone());
        let x: Vec<f64> = (0..48_000).map(|n| (2.0 * std::f64::consts::PI * 100.0 * n as f64 / fs).sin() * 0.25).collect();
        let mut y = Vec::new();
        eq.process(&x[..24_000], &mut y);
        p.bands[1].gain_db = 12.0; // 170 Hz +12 dB
        assert!(!eq.set_params(p));
        eq.process(&x[24_000..], &mut y);
        eq.finish(&mut y);
        // Derivada máxima: un seno de 100 Hz con ganancia ≤ +12 dB tiene |Δ| ≤ 2π·100/48000·0.25·4 ≈ 0.0131.
        let d = y.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        println!("Δ máx tras cambio = {d:.5}");
        assert!(d < 0.0135);
    }

    /// Con la sonoridad apagada, mover `loudness_db` no rediseña ni hace crossfade.
    #[test]
    fn loudness_redesign_only_when_effective() {
        let p = EqParams { enabled: true, taps: 8191, ..Default::default() };
        let mut eq = FftEq::new(48000.0, 2, p.clone());
        assert!(!eq.set_params(EqParams { loudness_db: 20.0, ..p.clone() }));
        assert!(eq.conv.h_next.is_none());
        assert!(!eq.set_params(EqParams { loudness: true, loudness_db: 20.0, ..p.clone() }));
        assert!(eq.conv.h_next.is_some());
        assert!(eq.is_active());
    }

    #[test]
    fn throughput() {
        let fs = 48000.0;
        for taps in [32767usize, 131071] {
            let p = EqParams { enabled: true, taps, ..Default::default() };
            let mut eq = FftEq::new(fs, 2, p);
            let x = vec![0.1; 2 * 480_000]; // 10 s estéreo
            let mut y = Vec::with_capacity(x.len());
            let t = std::time::Instant::now();
            eq.process(&x, &mut y);
            let s = t.elapsed().as_secs_f64();
            println!("L={taps}: 10 s estéreo en {:.1} ms → ×{:.0} tiempo real", s * 1e3, 10.0 / s);
        }
    }
}
