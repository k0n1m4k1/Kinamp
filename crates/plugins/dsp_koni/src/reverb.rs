//! Reverberación con red de retardos realimentada (FDN) de 8 líneas y matriz de Hadamard
//! (Jot y Chaigne, 1991), escrita para Kinamp. Sustituye a Freeverb (peines en paralelo, sin
//! modular: cola metálica).
//!
//!   entrada → paso alto → pre-retardo ─┬→ reflexiones tempranas (6 por lado) ──────────┐
//!                                      └→ 4 difusores allpass por lado → FDN → cola ──┴→ mezcla
//!
//! - Cada línea atenúa lo justo para que la cola caiga 60 dB en el tiempo pedido (RT60), y un polo
//!   por línea hace que a la frecuencia de «Amortiguación» dure la mitad.
//! - La lectura de cada línea oscila ±0,2 ms a su propio ritmo: rompe los modos que suenan a metal.
//! - Como en un espacio real, una cola más larga acumula más energía y suena más fuerte.
//!
//! La «Placa» no usa esta red, sino la placa de Dattorro de KoniSynth ([`crate::plate`]).
//!
//! Con más de 2 canales actúa sobre L/R.

use kinamp_core::{DspEffect, DspModuleInfo, SettingDef, SettingKind};

use crate::plate::Plate;
use crate::util::{float, parse_f, Smoothed, DENORM};

pub const ID: &str = "reverb";
const N: usize = 8;
/// Retardos de las líneas (ms) para la sala de conciertos.
const LINES_MS: [f64; N] = [37.1, 41.3, 47.9, 53.3, 59.7, 67.1, 73.9, 83.1];
/// Difusores de entrada (ms; los de la planta de Dattorro, 1997) y separación del lado derecho.
const DIFF_MS: [f64; 4] = [4.77, 3.60, 12.73, 9.31];
const DIFF_G: [f64; 4] = [0.75, 0.75, 0.625, 0.625];
const DIFF_SPREAD: f64 = 1.07;
/// Reflexiones tempranas (ms, ganancia) por lado, y la última de todas.
const EARLY: [[(f64, f64); 6]; 2] = [
    [(3.1, 0.80), (7.9, -0.62), (13.7, 0.50), (19.3, -0.41), (26.9, 0.33), (34.1, -0.26)],
    [(4.3, 0.78), (6.7, -0.64), (15.1, 0.48), (17.9, -0.43), (28.7, 0.31), (32.3, -0.28)],
];
const EARLY_MAX_MS: f64 = 34.1;
const MOD_MS: f64 = 0.2;
const PRE_MAX_MS: f64 = 100.0;
/// Nivel de la cola respecto al original con «Mezcla» = 1.
const LATE_LEVEL: f64 = 0.8;
/// Cuánto sube la cola con su duración a partir de 1 s: ×RT^0,3 (≈ 3 dB por cada ×3), lo medido
/// en la placa.
const LATE_GROWTH: f64 = 0.3;
/// −90 dBFS.
const TAIL_FLOOR: f64 = 3.162_277_660_168_379_5e-5;
const TAIL_BLOCK: usize = 1024;
const TAIL_MAX_S: f64 = 60.0;
/// Lo que puede tardar en asomar la cola: no se da por acabada antes.
const TAIL_MIN_S: f64 = 0.4;

struct Space {
    name: &'static str,
    /// Escala de las líneas y de las reflexiones tempranas.
    lines: f64,
    early: f64,
    early_gain: f64,
    /// RT60 (s) con duración 0 y 1.
    rt: (f64, f64),
    /// Pre-retardo propio (ms).
    pre: f64,
    /// Proporción de los coeficientes de difusión.
    diffusion: f64,
    low_cut: f64,
}

const SPACES: [Space; 4] = [
    // Placa: solo cuentan la duración, el pre-retardo y el paso alto.
    Space { name: "Placa", lines: 1.0, early: 0.0, early_gain: 0.0, rt: (0.9, 7.0), pre: 0.0, diffusion: 1.0, low_cut: 40.0 },
    Space { name: "Habitación", lines: 0.40, early: 0.6, early_gain: 0.55, rt: (0.2, 0.9), pre: 0.0, diffusion: 0.8, low_cut: 120.0 },
    Space { name: "Sala de conciertos", lines: 1.0, early: 1.6, early_gain: 0.35, rt: (0.9, 3.2), pre: 12.0, diffusion: 0.9, low_cut: 80.0 },
    Space { name: "Catedral", lines: 1.4, early: 2.2, early_gain: 0.20, rt: (3.0, 9.0), pre: 28.0, diffusion: 1.0, low_cut: 70.0 },
];
const PLATE: usize = 0;
const DEFAULT_SPACE: usize = PLATE;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Reverberación",
        description: "Pone la música en una placa de estudio, una habitación, una sala de conciertos o una catedral. Con más de 2 canales actúa sobre L/R.",
        settings: vec![
            SettingDef {
                key: "space",
                label: "Espacio",
                help: "Tipo de sala.",
                kind: SettingKind::Choice(SPACES.iter().map(|s| s.name.to_string()).collect()),
                default: SPACES[DEFAULT_SPACE].name.into(),
            },
            float("size", "Duración", "De la más corta a la más larga de ese espacio.", (0.0, 1.0, 0.05), "", 0.5),
            float("mix", "Mezcla", "0 = solo original (sin tocar); hasta 0,5 el original sigue a nivel completo; 1 = solo reverb.", (0.0, 1.0, 0.05), "", 0.2),
            float("predelay", "Pre-retardo", "Pausa entre el sonido y su reverberación: más = más claridad.", (0.0, PRE_MAX_MS, 5.0), "ms", 10.0),
            float("damping", "Amortiguación", "A partir de esta frecuencia la cola dura menos (más bajo = más oscura).", (500.0, 16000.0, 500.0), "Hz", 9000.0),
            float("width", "Anchura", "Anchura estéreo de la cola.", (0.0, 1.0, 0.05), "", 1.0),
        ],
    }
}

/// Línea de retardo circular.
#[derive(Default)]
struct Line {
    buf: Vec<f64>,
    w: usize,
}

impl Line {
    fn size(&mut self, frames: usize) {
        let n = frames.max(4);
        if self.buf.len() != n {
            self.buf = vec![0.0; n];
        }
    }
    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.w = 0;
    }
    #[inline]
    fn push(&mut self, x: f64) {
        self.w += 1;
        if self.w == self.buf.len() {
            self.w = 0;
        }
        self.buf[self.w] = x;
    }
    /// Muestra de hace `d` tramas (0 = la última escrita), con interpolación lineal.
    #[inline]
    fn read(&self, d: f64) -> f64 {
        let i = d as usize;
        let f = d - i as f64;
        let n = self.buf.len();
        let at = |k: usize| self.buf[if self.w >= k { self.w - k } else { self.w + n - k }];
        at(i) * (1.0 - f) + at(i + 1) * f
    }
}

/// Oscilador por rotación: sin senos por muestra.
#[derive(Clone, Copy, Default)]
struct Lfo {
    s: f64,
    c: f64,
    rs: f64,
    rc: f64,
}

impl Lfo {
    #[inline]
    fn tick(&mut self) -> f64 {
        (self.s, self.c) = (self.s * self.rc + self.c * self.rs, self.c * self.rc - self.s * self.rs);
        // Corrige la deriva de amplitud del redondeo (horas de reproducción).
        let k = 1.5 - 0.5 * (self.s * self.s + self.c * self.c);
        self.s *= k;
        self.c *= k;
        self.s
    }
}

pub struct Reverb {
    fs: f64,
    ch: usize,
    space: usize,
    /// Espacio pedido: se cambia con la reverberación en silencio.
    next: usize,
    duck: Smoothed,
    size: Smoothed,
    damping: Smoothed,
    predelay: Smoothed,
    width: Smoothed,
    mix: Smoothed,
    pre: [Line; 2],
    cut: [f64; 2],
    cut_k: f64,
    diff: [[Line; 4]; 2],
    diff_d: [[f64; 4]; 2],
    early: [[(f64, f64); 6]; 2],
    line: [Line; N],
    /// Retardo (tramas), polo, ganancia y estado del polo de cada línea.
    d: [f64; N],
    pole: [f64; N],
    gain: [f64; N],
    lp: [f64; N],
    lfo: [Lfo; N],
    depth: f64,
    late: f64,
    plate: Plate,
    zeros: Vec<f64>,
}

impl Reverb {
    pub fn new() -> Self {
        Self {
            fs: 0.0,
            ch: 0,
            space: DEFAULT_SPACE,
            next: DEFAULT_SPACE,
            duck: Smoothed::new(1.0),
            size: Smoothed::new(0.5),
            damping: Smoothed::new(9000.0),
            predelay: Smoothed::new(10.0),
            width: Smoothed::new(1.0),
            mix: Smoothed::new(0.2),
            pre: Default::default(),
            cut: [0.0; 2],
            cut_k: 0.0,
            diff: Default::default(),
            diff_d: Default::default(),
            early: Default::default(),
            line: Default::default(),
            d: [0.0; N],
            pole: [0.0; N],
            gain: [0.0; N],
            lp: [0.0; N],
            lfo: Default::default(),
            depth: 0.0,
            late: 0.0,
            plate: Plate::default(),
            zeros: Vec::new(),
        }
    }

    /// Geometría del espacio elegido y cola vacía. No reserva memoria.
    fn enter(&mut self) {
        self.space = self.next;
        let sp = &SPACES[self.space];
        let ms = self.fs / 1000.0;
        for (d, t) in self.d.iter_mut().zip(LINES_MS) {
            *d = t * sp.lines * ms;
        }
        for (e, src) in self.early.iter_mut().zip(&EARLY) {
            for (t, &(at, g)) in e.iter_mut().zip(src) {
                *t = (at * sp.early * ms, g * sp.early_gain);
            }
        }
        self.cut_k = 1.0 - (-2.0 * std::f64::consts::PI * sp.low_cut / self.fs).exp();
        self.pre.iter_mut().chain(self.diff.iter_mut().flatten()).chain(self.line.iter_mut()).for_each(Line::clear);
        self.cut = [0.0; 2];
        self.lp = [0.0; N];
        self.plate.clear();
        for (i, l) in self.lfo.iter_mut().enumerate() {
            let (w, ph) = (2.0 * std::f64::consts::PI * (0.5 + 0.07 * i as f64) / self.fs, i as f64 * 2.4);
            *l = Lfo { s: ph.sin(), c: ph.cos(), rs: w.sin(), rc: w.cos() };
        }
        self.coefs();
    }

    /// Atenuación y polo de cada línea para la duración y la amortiguación actuales.
    fn coefs(&mut self) {
        let (lo, hi) = SPACES[self.space].rt;
        let rt = lo * (hi / lo).powf(self.size.get());
        if self.space == PLATE {
            self.plate.set(self.fs, rt, self.damping.get());
            return;
        }
        let c = (2.0 * std::f64::consts::PI * self.damping.get().min(0.45 * self.fs) / self.fs).cos();
        let mut e = 0.0;
        for i in 0..N {
            let g = 10f64.powf(-3.0 * self.d[i] / (self.fs * rt));
            // Polo tal que |H| = g en la frecuencia de amortiguación: allí cae el doble de rápido.
            let g2 = g * g;
            let b = (1.0 - g2 * c) / (1.0 - g2);
            self.pole[i] = b - (b * b - 1.0).max(0.0).sqrt();
            self.gain[i] = g;
            e += g2;
        }
        self.late = LATE_LEVEL * rt.max(1.0).powf(LATE_GROWTH) * ((1.0 - e / N as f64) / (N / 2) as f64).sqrt();
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

/// Transformada de Walsh-Hadamard de 8 puntos, ortonormal.
#[inline]
fn hadamard(v: &mut [f64; N]) {
    let mut h = 1;
    while h < N {
        for i in (0..N).step_by(2 * h) {
            for j in i..i + h {
                (v[j], v[j + h]) = (v[j] + v[j + h], v[j] - v[j + h]);
            }
        }
        h *= 2;
    }
    v.iter_mut().for_each(|x| *x *= std::f64::consts::FRAC_1_SQRT_2 * 0.5);
}

impl DspEffect for Reverb {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        let ms = self.fs / 1000.0;
        let big = |f: fn(&Space) -> f64| SPACES.iter().map(f).fold(0.0, f64::max);
        let frames = |t: f64| (t * ms).ceil() as usize + 3;
        for p in &mut self.pre {
            p.size(frames(PRE_MAX_MS + big(|s| s.pre) + EARLY_MAX_MS * big(|s| s.early)));
        }
        for (side, (v, d)) in self.diff.iter_mut().zip(self.diff_d.iter_mut()).enumerate() {
            for ((l, d), t) in v.iter_mut().zip(d.iter_mut()).zip(DIFF_MS) {
                let t = t * if side == 1 { DIFF_SPREAD } else { 1.0 };
                *d = (t * ms).round().max(1.0);
                l.size(frames(t));
            }
        }
        for (l, t) in self.line.iter_mut().zip(LINES_MS) {
            l.size(frames(t * big(|s| s.lines) + MOD_MS));
        }
        self.depth = MOD_MS * ms;
        self.plate.prepare(self.fs);
        if self.zeros.len() != TAIL_BLOCK * channels {
            self.zeros = vec![0.0; TAIL_BLOCK * channels];
        }
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "space" => {
                if let Some(i) = SPACES.iter().position(|s| s.name == value.trim()) {
                    self.next = i;
                    if fs > 0.0 {
                        self.duck.set(if i == self.space { 1.0 } else { 0.0 }, fs);
                    }
                }
                return;
            }
            "size" => parse_f(value, 0.0, 1.0).map(|v| self.size.set(v, fs)),
            "damping" => parse_f(value, 500.0, 16000.0).map(|v| self.damping.set(v, fs)),
            "predelay" => parse_f(value, 0.0, PRE_MAX_MS).map(|v| self.predelay.set(v, fs)),
            "width" => parse_f(value, 0.0, 1.0).map(|v| self.width.set(v, fs)),
            "mix" => parse_f(value, 0.0, 1.0).map(|v| self.mix.set(v, fs)),
            _ => None,
        };
        if fs > 0.0 {
            self.coefs();
        }
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        let ch = self.ch;
        if ch == 0 || self.fs <= 0.0 {
            return;
        }
        let ms = self.fs / 1000.0;
        for fr in out[start..].chunks_exact_mut(ch) {
            if self.size.ramping() || self.damping.ramping() {
                self.size.tick();
                self.damping.tick();
                self.coefs();
            }
            let duck = self.duck.tick();
            if duck == 0.0 && self.next != self.space {
                self.enter();
                self.duck.set(1.0, self.fs);
            }
            let width = self.width.tick();
            let mix = self.mix.tick();
            let sp = &SPACES[self.space];
            let pd = (self.predelay.tick() + sp.pre) * ms;
            let x = [fr[0], fr[if ch >= 2 { 1 } else { 0 }]];
            let mut wet = [0.0; 2];
            let mut dif = [0.0; 2];
            for s in 0..2 {
                let v = x[s] + DENORM;
                self.cut[s] += (v - self.cut[s]) * self.cut_k;
                self.pre[s].push(v - self.cut[s]);
                if self.space == PLATE {
                    continue;
                }
                if sp.early_gain > 0.0 {
                    wet[s] = self.early[s].iter().map(|&(d, g)| g * self.pre[s].read(pd + d)).sum();
                }
                let mut v = self.pre[s].read(pd);
                for k in 0..4 {
                    let g = DIFF_G[k] * sp.diffusion;
                    let l = &mut self.diff[s][k];
                    let z = l.read(self.diff_d[s][k] - 1.0);
                    let w = v - g * z;
                    l.push(w + DENORM);
                    v = z + g * w;
                }
                dif[s] = v;
            }
            if self.space == PLATE {
                wet = self.plate.run(0.5 * (self.pre[0].read(pd) + self.pre[1].read(pd)));
            } else {
            let mut v = [0.0; N];
            for (i, v) in v.iter_mut().enumerate() {
                let z = self.line[i].read(self.d[i] - 1.0 + self.depth * self.lfo[i].tick()) + DENORM;
                self.lp[i] = z * (1.0 - self.pole[i]) + self.lp[i] * self.pole[i];
                *v = self.lp[i] * self.gain[i];
            }
            // Líneas pares a la izquierda, impares a la derecha, con signos alternos.
            wet[0] += self.late * (v[0] - v[2] + v[4] - v[6]);
            wet[1] += self.late * (v[1] - v[3] + v[5] - v[7]);
            hadamard(&mut v);
            for (i, (l, v)) in self.line.iter_mut().zip(v).enumerate() {
                l.push(v + dif[i % 2]);
            }
            }
            if mix == 0.0 {
                continue;
            }
            let (l, r) = (wet[0] * duck, wet[1] * duck);
            // La reverb se suma: el original no baja hasta pasar de la mitad.
            let (dg, wg) = ((2.0 - 2.0 * mix).min(1.0), (2.0 * mix).min(1.0));
            if ch >= 2 {
                let (w1, w2) = (width / 2.0 + 0.5, (1.0 - width) / 2.0);
                fr[0] = dg * fr[0] + wg * (l * w1 + r * w2);
                fr[1] = dg * fr[1] + wg * (r * w1 + l * w2);
            } else {
                fr[0] = dg * fr[0] + wg * 0.5 * (l + r);
            }
        }
    }

    /// Bloques de silencio hasta que el pico de un bloque caiga bajo −90 dBFS (máx. 60 s).
    fn tail(&mut self, out: &mut Vec<f64>) {
        if self.ch == 0 || self.fs <= 0.0 || self.mix.target() == 0.0 {
            return;
        }
        let z = std::mem::take(&mut self.zeros);
        let blocks = |s: f64| (s * self.fs / TAIL_BLOCK as f64) as usize;
        let (min, max) = (blocks(TAIL_MIN_S), blocks(TAIL_MAX_S));
        for i in 0..max {
            let s = out.len();
            self.process(&z, out);
            if i >= min && out[s..].iter().all(|v| v.abs() < TAIL_FLOOR) {
                break;
            }
        }
        self.zeros = z;
    }

    fn reset(&mut self) {
        for p in [&mut self.size, &mut self.damping, &mut self.predelay, &mut self.width, &mut self.mix] {
            p.snap();
        }
        self.duck = Smoothed::new(1.0);
        if self.fs > 0.0 {
            self.enter();
        }
    }
}
