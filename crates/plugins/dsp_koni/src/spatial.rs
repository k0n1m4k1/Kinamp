//! Virtualizador de auriculares: dos altavoces virtuales a ±ángulo; cada uno llega a ambos oídos
//! por el modelo de cabeza esférica de Brown–Duda (1998):
//!   H(s) = (1 + α(θ)·β·s) / (1 + β·s),  β = a/(2c),  α(θ) = 1,05 + 0,95·cos(θ/150°·180°)
//! más la diferencia interaural de tiempo T(θ) (a = 8,75 cm, c = 343 m/s).
//! Corregido respecto al C#: bilineal con prewarp en el polo (ω_p = 1/β ≈ 1248 Hz) y retardo
//! fraccional ITD con interpolación de Lagrange de 3.er orden, con el ángulo en rampa por muestra
//! (el retardo varía de forma continua: sin saltos al mover el ángulo). Solo 2 canales.

use std::f64::consts::{FRAC_PI_2, PI};

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, parse_f, Smoothed, DENORM};

pub const ID: &str = "spatial";
const HEAD_RADIUS: f64 = 0.0875;
const SOUND_SPEED: f64 = 343.0;
const BETA: f64 = HEAD_RADIUS / (2.0 * SOUND_SPEED);
const CONTRA: f64 = 0.5;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Espacial (auriculares)",
        description: "Altavoces virtuales a ±ángulo con sombra de cabeza Brown–Duda y retardo interaural. Solo 2 canales.",
        settings: vec![
            float("angle", "Ángulo", "Ángulo de cada altavoz virtual respecto al frente (±).", (10.0, 90.0, 1.0), "°", 30.0),
            float("mix", "Cantidad", "0 = original sin tocar, 1 = efecto completo.", (0.0, 1.0, 0.05), "", 1.0),
        ],
    }
}

/// Filtro de un polo/un cero (b0, b1, a1) para el ángulo θ entre la fuente y el eje del oído.
fn shadow(theta: f64, fs: f64) -> [f64; 3] {
    let alpha = 1.05 + 0.95 * (theta / (150.0 * PI / 180.0) * PI).cos();
    let wp = 1.0 / BETA;
    let k = wp / (wp / (2.0 * fs)).tan(); // prewarp: el polo cae exacto en ω_p
    let a0 = 1.0 + BETA * k;
    [(1.0 + alpha * BETA * k) / a0, (1.0 - alpha * BETA * k) / a0, (1.0 - BETA * k) / a0]
}

/// Brown–Duda T(θ) (s), relativo.
fn t_of(th: f64) -> f64 {
    if th < FRAC_PI_2 { -HEAD_RADIUS / SOUND_SPEED * th.cos() } else { HEAD_RADIUS / SOUND_SPEED * (th - FRAC_PI_2) }
}

/// ITD de la rama contralateral (muestras) para altavoces a ±φ.
fn itd(phi: f64, fs: f64) -> f64 {
    (t_of(FRAC_PI_2 + phi) - t_of(FRAC_PI_2 - phi)) * fs
}

#[derive(Clone, Copy, Default)]
struct OnePole {
    x1: f64,
    y1: f64,
}

impl OnePole {
    #[inline]
    fn run(&mut self, k: &[f64; 3], x: f64) -> f64 {
        let x = x + DENORM;
        let y = k[0] * x + k[1] * self.x1 - k[2] * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

pub struct Spatial {
    fs: f64,
    ch: usize,
    angle: Smoothed,
    mix: Smoothed,
    ki: [f64; 3],
    kc: [f64; 3],
    itd: f64,
    ip: [OnePole; 2],
    co: [OnePole; 2],
    /// Anillos de la rama contralateral (L, R), tamaño potencia de 2.
    dl: [Vec<f64>; 2],
    mask: usize,
    pos: usize,
}

impl Spatial {
    pub fn new() -> Self {
        Self {
            fs: 0.0,
            ch: 0,
            angle: Smoothed::new(30.0),
            mix: Smoothed::new(1.0),
            ki: [1.0, 0.0, 0.0],
            kc: [1.0, 0.0, 0.0],
            itd: 1.0,
            ip: [OnePole::default(); 2],
            co: [OnePole::default(); 2],
            dl: [Vec::new(), Vec::new()],
            mask: 0,
            pos: 0,
        }
    }

    fn update(&mut self, deg: f64) {
        let phi = deg.to_radians();
        self.ki = shadow(FRAC_PI_2 - phi, self.fs);
        self.kc = shadow(FRAC_PI_2 + phi, self.fs);
        self.itd = itd(phi, self.fs);
    }

    /// Lagrange 3.er orden: taps x[n−N−k], k = 0..3, d = D − N ∈ [1, 2).
    #[inline]
    fn read(&self, c: usize, d_total: f64) -> f64 {
        let n = d_total.floor() as usize - 1;
        let d = d_total - n as f64;
        let (dm1, dm2, dm3) = (d - 1.0, d - 2.0, d - 3.0);
        let h0 = -dm1 * dm2 * dm3 / 6.0;
        let h1 = d * dm2 * dm3 / 2.0;
        let h2 = -d * dm1 * dm3 / 2.0;
        let h3 = d * dm1 * dm2 / 6.0;
        let b = &self.dl[c];
        let m = self.mask;
        let p = self.pos.wrapping_sub(n);
        h0 * b[p & m] + h1 * b[p.wrapping_sub(1) & m] + h2 * b[p.wrapping_sub(2) & m] + h3 * b[p.wrapping_sub(3) & m]
    }
}

impl Default for Spatial {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Spatial {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        // ITD máximo (90°): a/c·(1 + π/2) ≈ 656 µs → 126 muestras a 192 kHz.
        let need = (itd(FRAC_PI_2, self.fs).ceil() as usize + 8).next_power_of_two();
        if self.dl[0].len() != need {
            self.dl = [vec![0.0; need], vec![0.0; need]];
        }
        self.mask = need - 1;
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "angle" => parse_f(value, 10.0, 90.0).map(|v| self.angle.set(v, fs)),
            "mix" => parse_f(value, 0.0, 1.0).map(|v| self.mix.set(v, fs)),
            _ => None,
        };
        if fs > 0.0 && !self.angle.ramping() {
            self.update(self.angle.get());
        }
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        if self.ch != 2 || self.fs <= 0.0 {
            return;
        }
        let buf = &mut out[start..];
        for fr in buf.as_chunks_mut::<2>().0 {
            if self.angle.ramping() {
                let a = self.angle.tick();
                self.update(a);
            }
            let m = self.mix.tick();
            let (l, r) = (fr[0], fr[1]);
            let il = self.ip[0].run(&self.ki, l);
            let ir = self.ip[1].run(&self.ki, r);
            let cl = self.co[0].run(&self.kc, l);
            let cr = self.co[1].run(&self.kc, r);
            self.pos = (self.pos + 1) & self.mask;
            self.dl[0][self.pos] = cl;
            self.dl[1][self.pos] = cr;
            let cld = self.read(0, self.itd);
            let crd = self.read(1, self.itd);
            if m != 0.0 {
                // Oído izq. = altavoz izq. (cerca) + altavoz der. (lejos); 0,5 conserva el nivel en mono a BF.
                let wl = (il + CONTRA * crd) / (1.0 + CONTRA);
                let wr = (ir + CONTRA * cld) / (1.0 + CONTRA);
                fr[0] += m * (wl - fr[0]);
                fr[1] += m * (wr - fr[1]);
            }
        }
    }

    fn tail(&mut self, out: &mut Vec<f64>) {
        if self.ch != 2 || self.fs <= 0.0 {
            return;
        }
        // Rama contralateral retenida en el anillo: ITD + 2 muestras del interpolador.
        let n = self.itd.ceil() as usize + 2;
        for _ in 0..n {
            let z = [0.0, 0.0];
            self.process(&z, out);
        }
    }

    fn reset(&mut self) {
        self.angle.snap();
        self.mix.snap();
        self.ip = [OnePole::default(); 2];
        self.co = [OnePole::default(); 2];
        self.dl.iter_mut().for_each(|d| d.fill(0.0));
        self.pos = 0;
        if self.fs > 0.0 {
            self.update(self.angle.get());
        }
    }
}
