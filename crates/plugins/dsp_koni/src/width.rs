//! Ancho estéreo M/S + pseudo-estéreo de Lauridsen con detector de mono (sobre L/R; el resto
//! de canales pasa directo; con 1 canal no hace nada).
//!
//!   M = (L+R)/2, S = (L−R)/2, D = M retrasada 12 ms, a = cantidad, μ = estimación de mono (0..1)
//!   g_s = 1 + 1,5·a·(1−μ)      (ensanche: solo tiene sentido con fuente estéreo)
//!   g_c = 0,7·a·μ              (Lauridsen: solo con fuente mono)
//!   G   = 1 / (g_s + g_c)      (normalización)
//!   L' = G·(M + g_s·S + g_c·D),  R' = G·(M − g_s·S − g_c·D)
//!
//! Cota de pico (por diseño): si |L|,|R| ≤ 1 entonces |M| + |S| = max(|L|,|R|) ≤ 1 y |D| ≤ 1, así
//! que |L'| ≤ G·(g_s·(|M|+|S|) + g_c·|D|) ≤ G·(g_s + g_c) = 1. Se probó la compensación de energía
//! (g_m² + g_s² = 2), pero para g_s > 1 da g_s·√(2/(1+g_s²)) > 1, es decir, supera 0 dBFS; la cota de
//! pico es la que manda. Coste: el centro baja 20·log10(G) (a = 1 estéreo: −8,0 dB; mono: −4,6 dB).

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, parse_f, Smoothed, DENORM};

pub const ID: &str = "width";

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Ancho estéreo",
        description: "Ensancha el estéreo (M/S) y crea pseudo-estéreo Lauridsen si la fuente es mono. Nunca supera 0 dBFS.",
        settings: vec![float("amount", "Cantidad", "0 = original sin tocar, 1 = ancho máximo.", (0.0, 1.0, 0.05), "", 0.5)],
    }
}

pub struct Width {
    fs: f64,
    ch: usize,
    amount: Smoothed,
    dl: Vec<f64>,
    pos: usize,
    e_m: f64,
    e_s: f64,
    mono: f64,
    k_det: f64,
}

impl Width {
    pub fn new() -> Self {
        Self { fs: 0.0, ch: 0, amount: Smoothed::new(0.5), dl: Vec::new(), pos: 0, e_m: 0.0, e_s: 0.0, mono: 1.0, k_det: 0.0 }
    }
    /// Estimación actual de fuente mono (1 = mono).
    pub fn mono(&self) -> f64 {
        self.mono
    }
}

impl Default for Width {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Width {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        let d = ((0.012 * self.fs).round() as usize).max(1);
        if self.dl.len() != d {
            self.dl = vec![0.0; d];
        }
        // Detector con constante de 0,3 s (como el C#, pero por muestra: independiente del bloque).
        self.k_det = if self.fs > 0.0 { 1.0 - (-1.0 / (0.3 * self.fs)).exp() } else { 0.0 };
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        if key == "amount"
            && let Some(v) = parse_f(value, 0.0, 1.0)
        {
            self.amount.set(v, self.fs);
        }
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        let ch = self.ch;
        if ch < 2 || self.fs <= 0.0 || self.dl.is_empty() {
            return;
        }
        let buf = &mut out[start..];
        let k = self.k_det;
        let len = self.dl.len();
        for fr in buf.chunks_exact_mut(ch) {
            let (l, r) = (fr[0], fr[1]);
            let m = 0.5 * (l + r);
            let s = 0.5 * (l - r);
            self.e_m += (m * m + DENORM - self.e_m) * k;
            // Sesgo de S 1e10 veces menor que el de M: en silencio la razón tiende a 1e-10 (= mono).
            self.e_s += (s * s + DENORM * 1e-10 - self.e_s) * k;
            let ratio = self.e_s / self.e_m;
            let mono_t = (1.0 - (ratio - 0.0005) / 0.005).clamp(0.0, 1.0);
            self.mono += (mono_t - self.mono) * k;
            let d = self.dl[self.pos];
            self.dl[self.pos] = m;
            self.pos += 1;
            if self.pos == len {
                self.pos = 0;
            }
            let a = self.amount.tick();
            if a != 0.0 {
                let gs = 1.0 + 1.5 * a * (1.0 - self.mono);
                let gc = 0.7 * a * self.mono;
                let g = ((self.e_m + self.e_s) / (self.e_m * (1.0 + gc * gc) + gs * gs * self.e_s)).sqrt().clamp(1.0 / (gs + gc), 1.0);
                let so = g * (gs * s + gc * d);
                let mo = g * m;
                fr[0] = mo + so;
                fr[1] = mo - so;
            }
        }
    }

    fn tail(&mut self, out: &mut Vec<f64>) {
        if self.ch < 2 || self.dl.is_empty() {
            return;
        }
        // Vacía la copia retrasada de Lauridsen (12 ms).
        let z = [0.0; 8];
        let ch = self.ch;
        for _ in 0..self.dl.len() {
            if ch <= z.len() {
                self.process(&z[..ch], out);
            } else {
                let zz = vec![0.0; ch];
                self.process(&zz, out);
            }
        }
    }

    fn reset(&mut self) {
        self.amount.snap();
        self.dl.fill(0.0);
        self.pos = 0;
        self.e_m = 0.0;
        self.e_s = 0.0;
        self.mono = 1.0;
    }
}
