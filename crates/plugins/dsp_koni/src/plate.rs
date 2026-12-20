//! Reverb de placa: la de KoniSynth (`Source/Effects/PlateReverb.h`, mismo autor y licencia),
//! con la topología de J. Dattorro, «Effect Design Part 1», J. AES 45(9), 1997 (figura 1 y tablas
//! 1 y 2). Longitudes publicadas a 29 761 Hz, escaladas a fs.
//!
//!   entrada mono → paso bajo (tono) → 4 difusores allpass → tanque en ocho: cada lado es
//!   allpass modulado → retardo → amortiguación → ×decay → allpass → retardo → el otro lado;
//!   salida = 7 tomas por canal, ×0,6.
//!
//! Una vuelta completa del ocho son 21 589 muestras de referencia (0,7254 s) y aplica decay⁴.
//! Calibración de KoniSynth (RT60 a 1 kHz, error de −7 a +2 % de 0,3 a 6 s): se compensa lo que la
//! amortiguación quita a 1 kHz, se restan 0,1 s que añade la difusión y se limitan los allpass
//! del tanque para que no tengan cola propia en las duraciones cortas.

use std::f64::consts::PI;

use crate::util::DENORM;

const REF_RATE: f64 = 29761.0;
const LOOP_S: f64 = 21589.0 / REF_RATE;
const INPUT: [(f64, f64); 4] = [(142.0, 0.750), (107.0, 0.750), (379.0, 0.625), (277.0, 0.625)];
const AP1: [f64; 2] = [672.0, 908.0];
const DEL1: [f64; 2] = [4453.0, 4217.0];
const AP2: [f64; 2] = [1800.0, 2656.0];
const DEL2: [f64; 2] = [3720.0, 3163.0];
/// Excursión del allpass modulado (muestras de referencia) y su ritmo (Hz).
const EXCURSION: f64 = 16.0;
const LFO_HZ: f64 = 1.0;
const TONE_HZ: f64 = 16000.0;
/// Tamaño del tanque (× longitudes publicadas): el de fábrica de KoniSynth.
const SIZE: f64 = 1.1;

/// Retardo circular de tamaño potencia de 2.
#[derive(Default)]
pub(crate) struct Ring {
    buf: Vec<f64>,
    w: usize,
}

impl Ring {
    pub(crate) fn size(&mut self, max: f64) {
        let n = (max.ceil() as usize + 8).next_power_of_two();
        if self.buf.len() != n {
            self.buf = vec![0.0; n];
        }
    }
    pub(crate) fn clear(&mut self) {
        self.buf.fill(0.0);
        self.w = 0;
    }
    #[inline]
    pub(crate) fn push(&mut self, x: f64) {
        let m = self.buf.len() - 1;
        self.buf[self.w & m] = x;
        self.w = (self.w + 1) & m;
    }
    /// La muestra escrita hace `d` (0 = la última).
    #[inline]
    pub(crate) fn at(&self, d: usize) -> f64 {
        self.buf[self.w.wrapping_sub(1 + d) & (self.buf.len() - 1)]
    }
    /// Fraccionaria de 4 puntos (Hermite): pierde muchos menos agudos que la lineal. `d` ≥ 1.
    #[inline]
    pub(crate) fn hermite(&self, d: f64) -> f64 {
        let i = d as usize;
        let f = d - i as f64;
        let (xm1, x0, x1, x2) = (self.at(i - 1), self.at(i), self.at(i + 1), self.at(i + 2));
        let c1 = 0.5 * (x1 - xm1);
        let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
        let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
        ((c3 * f + c2) * f + c1) * f + x0
    }
    /// Allpass en celosía: `z` = muestra retrasada, `g` con el signo de Dattorro.
    #[inline]
    pub(crate) fn allpass(&mut self, x: f64, g: f64, z: f64) -> f64 {
        let v = x - g * z + DENORM;
        self.push(v);
        z + g * v
    }
    #[inline]
    pub(crate) fn delay(&mut self, x: f64, len: usize) -> f64 {
        let z = self.at(len - 1);
        self.push(x);
        z
    }
}

#[derive(Default)]
pub struct Plate {
    scale: f64,
    input: [Ring; 4],
    ap1: [Ring; 2],
    del1: [Ring; 2],
    ap2: [Ring; 2],
    del2: [Ring; 2],
    tone: f64,
    band: f64,
    damp: [f64; 2],
    out: [f64; 2],
    phase: f64,
    step: f64,
    // Coeficientes de la duración y la amortiguación actuales.
    decay: f64,
    damping: f64,
    g1: [f64; 2],
    g2: [f64; 2],
}

impl Plate {
    pub fn prepare(&mut self, fs: f64) {
        let k = fs / REF_RATE;
        self.scale = k;
        for (r, (n, _)) in self.input.iter_mut().zip(INPUT) {
            r.size(n * k);
        }
        for s in 0..2 {
            self.ap1[s].size((AP1[s] * SIZE + 2.0 * EXCURSION) * k);
            self.del1[s].size(DEL1[s] * SIZE * k);
            self.ap2[s].size(AP2[s] * SIZE * k);
            self.del2[s].size(DEL2[s] * SIZE * k);
        }
        self.tone = 1.0 - (-2.0 * PI * TONE_HZ.min(0.45 * fs) / fs).exp();
        self.step = LFO_HZ / fs;
    }

    pub fn clear(&mut self) {
        self.input.iter_mut().chain(&mut self.ap1).chain(&mut self.del1).chain(&mut self.ap2).chain(&mut self.del2).for_each(Ring::clear);
        self.band = 0.0;
        self.damp = [0.0; 2];
        self.out = [0.0; 2];
        self.phase = 0.0;
    }

    pub fn set(&mut self, fs: f64, rt60: f64, damp_hz: f64) {
        let rt = (rt60 - 0.1).max(0.05);
        self.damping = (-2.0 * PI * damp_hz.min(0.45 * fs) / fs).exp();
        let (d, w) = (self.damping, 2.0 * PI * 1000.0 / fs);
        let mag = (1.0 - d) / (1.0 - 2.0 * d * w.cos() + d * d).sqrt();
        self.decay = (10f64.powf(-0.75 * LOOP_S * SIZE / rt) / mag.sqrt()).min(0.9999);
        let dd2 = (self.decay + 0.15).clamp(0.25, 0.50);
        let limit = |n: f64| 10f64.powf(-3.0 * n * SIZE / REF_RATE / rt);
        for s in 0..2 {
            self.g1[s] = -limit(AP1[s]).min(0.70);
            self.g2[s] = limit(AP2[s]).min(dd2);
        }
    }

    #[inline]
    pub fn run(&mut self, x: f64) -> [f64; 2] {
        let k = self.scale;
        let len = |n: f64| (n * k).round() as usize;
        let tank = |n: f64| (n * SIZE * k).round() as usize;
        self.band += self.tone * (x + DENORM - self.band);
        let mut x = self.band;
        for (r, (n, g)) in self.input.iter_mut().zip(INPUT) {
            let z = r.at(len(n) - 1);
            x = r.allpass(x, g, z);
        }
        self.phase = (self.phase + self.step).fract();
        let (sin, cos) = (2.0 * PI * self.phase).sin_cos();
        let feed = [x + self.decay * self.out[1], x + self.decay * self.out[0]];
        for s in 0..2 {
            let z = self.ap1[s].hermite((AP1[s] * SIZE + EXCURSION * (1.0 + [sin, cos][s])) * k - 1.0);
            let v = self.ap1[s].allpass(feed[s], self.g1[s], z);
            let v = self.del1[s].delay(v, tank(DEL1[s]));
            self.damp[s] = (1.0 - self.damping) * v + self.damping * self.damp[s];
            let z = self.ap2[s].at(tank(AP2[s]) - 1);
            let v = self.ap2[s].allpass(self.damp[s] * self.decay, self.g2[s], z);
            self.out[s] = self.del2[s].delay(v, tank(DEL2[s]));
        }
        let (a, b, c) = (&self.del1, &self.ap2, &self.del2);
        [
            0.6 * (a[1].at(tank(266.0)) + a[1].at(tank(2974.0)) - b[1].at(tank(1913.0)) + c[1].at(tank(1996.0)) - a[0].at(tank(1990.0)) - b[0].at(tank(187.0)) - c[0].at(tank(1066.0))),
            0.6 * (a[0].at(tank(353.0)) + a[0].at(tank(3627.0)) - b[0].at(tank(1228.0)) + c[0].at(tank(2673.0)) - a[1].at(tank(2111.0)) - b[1].at(tank(335.0)) - c[1].at(tank(121.0))),
        ]
    }
}
