//! Freeverb (Jezar at Dreampoint, dominio público): 8 combs con amortiguación + 4 allpass por lado,
//! longitudes escaladas a fs. Corregido respecto al C#: amortiguación como frecuencia de corte en Hz
//! (polo = exp(−2π·f/fs), independiente de fs), tamaño, mezcla y anchura en rampa, buffers
//! reservados en `prepare`, anti-denormal y cola hasta −90 dBFS. Con >2 canales: reverb en L/R.

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, parse_f, Smoothed, DENORM};

pub const ID: &str = "reverb";
const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;
const FIXED_GAIN: f64 = 0.015;
/// −90 dBFS.
const TAIL_FLOOR: f64 = 3.162_277_660_168_379_5e-5;
const TAIL_BLOCK: usize = 1024;
const TAIL_MAX_S: f64 = 60.0;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Reverberación (Freeverb)",
        description: "Reverb de sala Freeverb: 8 combs + 4 allpass por lado. Con más de 2 canales actúa sobre L/R.",
        settings: vec![
            float("size", "Tamaño", "Tamaño de la sala (realimentación de los combs 0,70…0,98).", (0.0, 1.0, 0.05), "", 0.5),
            float("damping", "Amortiguación", "Corte del paso bajo dentro de los combs (más bajo = cola más oscura).", (500.0, 16000.0, 500.0), "Hz", 5000.0),
            float("width", "Anchura", "Anchura estéreo de la cola.", (0.0, 1.0, 0.05), "", 1.0),
            float("mix", "Mezcla", "0 = solo original (sin tocar); hasta 0,5 el original sigue a nivel completo; 1 = solo reverb.", (0.0, 1.0, 0.05), "", 0.25),
        ],
    }
}

#[derive(Default)]
struct Comb {
    buf: Vec<f64>,
    i: usize,
    store: f64,
}

impl Comb {
    #[inline]
    fn run(&mut self, x: f64, fb: f64, damp: f64) -> f64 {
        let y = self.buf[self.i];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.i] = x + self.store * fb;
        self.i += 1;
        if self.i == self.buf.len() {
            self.i = 0;
        }
        y
    }
}

#[derive(Default)]
struct Allpass {
    buf: Vec<f64>,
    i: usize,
}

impl Allpass {
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let bo = self.buf[self.i];
        self.buf[self.i] = x + bo * 0.5;
        self.i += 1;
        if self.i == self.buf.len() {
            self.i = 0;
        }
        bo - x
    }
}

pub struct Reverb {
    fs: f64,
    ch: usize,
    size: Smoothed,
    damping: Smoothed,
    width: Smoothed,
    mix: Smoothed,
    damp: f64,
    comb: [[Comb; 8]; 2],
    ap: [[Allpass; 4]; 2],
    zeros: Vec<f64>,
}

fn sz(n: usize, k: f64) -> usize {
    ((n as f64 * k).round() as usize).max(1)
}

impl Reverb {
    pub fn new() -> Self {
        Self {
            fs: 0.0,
            ch: 0,
            size: Smoothed::new(0.5),
            damping: Smoothed::new(5000.0),
            width: Smoothed::new(1.0),
            mix: Smoothed::new(0.25),
            damp: 0.0,
            comb: Default::default(),
            ap: Default::default(),
            zeros: Vec::new(),
        }
    }
    fn damp_of(&self, hz: f64) -> f64 {
        (-2.0 * std::f64::consts::PI * hz.min(0.45 * self.fs) / self.fs).exp()
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Reverb {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        let k = self.fs / 44100.0;
        for (side, spread) in [(0, 0), (1, STEREO_SPREAD)] {
            for (c, &n) in self.comb[side].iter_mut().zip(&COMB_TUNING) {
                let len = sz(n + spread, k);
                if c.buf.len() != len {
                    c.buf = vec![0.0; len];
                }
            }
            for (a, &n) in self.ap[side].iter_mut().zip(&ALLPASS_TUNING) {
                let len = sz(n + spread, k);
                if a.buf.len() != len {
                    a.buf = vec![0.0; len];
                }
            }
        }
        if self.zeros.len() != TAIL_BLOCK * channels {
            self.zeros = vec![0.0; TAIL_BLOCK * channels];
        }
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "size" => parse_f(value, 0.0, 1.0).map(|v| self.size.set(v, fs)),
            "damping" => parse_f(value, 500.0, 16000.0).map(|v| self.damping.set(v, fs)),
            "width" => parse_f(value, 0.0, 1.0).map(|v| self.width.set(v, fs)),
            "mix" => parse_f(value, 0.0, 1.0).map(|v| self.mix.set(v, fs)),
            _ => None,
        };
        if fs > 0.0 && !self.damping.ramping() {
            self.damp = self.damp_of(self.damping.get());
        }
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        let ch = self.ch;
        if ch == 0 || self.fs <= 0.0 {
            return;
        }
        let buf = &mut out[start..];
        for fr in buf.chunks_exact_mut(ch) {
            if self.damping.ramping() {
                let hz = self.damping.tick();
                self.damp = self.damp_of(hz);
            }
            let fb = 0.7 + 0.28 * self.size.tick();
            let width = self.width.tick();
            let mix = self.mix.tick();
            let damp = self.damp;
            let x = if ch >= 2 { (fr[0] + fr[1]) * FIXED_GAIN } else { fr[0] * 2.0 * FIXED_GAIN } + DENORM;
            let [cl, cr] = &mut self.comb;
            let (mut l, mut r) = (0.0, 0.0);
            for (a, b) in cl.iter_mut().zip(cr.iter_mut()) {
                l += a.run(x, fb, damp);
                r += b.run(x, fb, damp);
            }
            let [al, ar] = &mut self.ap;
            for (a, b) in al.iter_mut().zip(ar.iter_mut()) {
                l = a.run(l);
                r = b.run(r);
            }
            if mix == 0.0 {
                continue;
            }
            let w1 = width / 2.0 + 0.5;
            let w2 = (1.0 - width) / 2.0;
            if ch >= 2 {
                let (wl, wr) = (l * w1 + r * w2, r * w1 + l * w2);
                let (dg, wg) = ((2.0 - 2.0 * mix).min(1.0), (2.0 * mix).min(1.0));
                fr[0] = dg * fr[0] + wg * wl;
                fr[1] = dg * fr[1] + wg * wr;
            } else {
                let w = 0.5 * (l + r);
                fr[0] += mix * (w - fr[0]);
            }
        }
    }

    /// Bloques de silencio hasta que el pico de un bloque caiga bajo −90 dBFS (máx. 60 s).
    fn tail(&mut self, out: &mut Vec<f64>) {
        if self.ch == 0 || self.fs <= 0.0 || self.mix.target() == 0.0 {
            return;
        }
        let z = std::mem::take(&mut self.zeros);
        let max_blocks = (TAIL_MAX_S * self.fs / TAIL_BLOCK as f64) as usize;
        for _ in 0..max_blocks {
            let s = out.len();
            self.process(&z, out);
            if out[s..].iter().all(|v| v.abs() < TAIL_FLOOR) {
                break;
            }
        }
        self.zeros = z;
    }

    fn reset(&mut self) {
        self.size.snap();
        self.damping.snap();
        self.width.snap();
        self.mix.snap();
        for c in self.comb.iter_mut().flatten() {
            c.buf.fill(0.0);
            c.i = 0;
            c.store = 0.0;
        }
        for a in self.ap.iter_mut().flatten() {
            a.buf.fill(0.0);
            a.i = 0;
        }
        if self.fs > 0.0 {
            self.damp = self.damp_of(self.damping.get());
        }
    }
}
