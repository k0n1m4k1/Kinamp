//! Nivelador de volumen: acerca la sonoridad de lo que suena a un objetivo, despacio, para no
//! tener que tocar el volumen entre canciones, locuciones y anuncios (radio) ni de noche.
//!
//! Mide la potencia con ponderación K (BS.1770, aproximada con biquads RBJ) en 0,4 s y mueve una
//! ganancia común a todos los canales: baja cuatro veces más rápido de lo que sube. En los
//! silencios y los pasajes mucho más flojos que el resto la ganancia se queda quieta: no sube el
//! ruido de fondo. Los picos los recoge el limitador del final de la cadena.

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, parse_f, Bq, BqCoefs, Smoothed};

pub const ID: &str = "leveler";
/// Ventana de medida (s) y memoria del nivel general (s).
const MEASURE_S: f64 = 0.4;
const LONG_S: f64 = 10.0;
/// Al empezar, la ganancia llega a su sitio en este tiempo (s) en vez de en `speed`.
const START_S: f64 = 0.1;
/// Por debajo de esta potencia (≈ −55 LUFS) o 15 dB bajo el nivel general: quieto.
const GATE_ABS: f64 = 3.7e-6;
const GATE_REL: f64 = 0.0316;
const MAX_CUT_DB: f64 = 24.0;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Nivelador de volumen",
        description: "Iguala despacio el volumen de canciones, locuciones y emisoras, sin el bombeo de un compresor.",
        settings: vec![
            float("target", "Objetivo", "Sonoridad a la que se acerca todo. Más alto = más fuerte.", (-30.0, -10.0, 1.0), "LUFS", -18.0),
            float("boost", "Subida máxima", "Cuánto puede subir lo que suena flojo.", (0.0, 24.0, 1.0), "dB", 12.0),
            float("speed", "Tiempo", "Lo que tarda en subir el volumen; bajarlo es cuatro veces más rápido.", (1.0, 30.0, 1.0), "s", 6.0),
            float("strength", "Intensidad", "0 = original sin tocar; 1 = iguala del todo.", (0.0, 1.0, 0.05), "", 1.0),
        ],
    }
}

pub struct Leveler {
    fs: f64,
    ch: usize,
    target: f64,
    boost: f64,
    speed: f64,
    strength: Smoothed,
    k: [BqCoefs; 2],
    st: Vec<[Bq; 2]>,
    /// Potencia en `MEASURE_S` y en `LONG_S`.
    short: f64,
    long: f64,
    gain_db: f64,
    n: f64,
}

impl Leveler {
    pub fn new() -> Self {
        Self { fs: 0.0, ch: 0, target: -18.0, boost: 12.0, speed: 6.0, strength: Smoothed::new(1.0), k: [BqCoefs::IDENT; 2], st: Vec::new(), short: 0.0, long: 0.0, gain_db: 0.0, n: 0.0 }
    }
}

impl Default for Leveler {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Leveler {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        self.k = [BqCoefs::highshelf(self.fs, 1682.0, 4.0), BqCoefs::highpass(self.fs, 38.0, 0.5)];
        self.st.resize(channels, Default::default());
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        match key {
            "target" => self.target = parse_f(value, -30.0, -10.0).unwrap_or(self.target),
            "boost" => self.boost = parse_f(value, 0.0, 24.0).unwrap_or(self.boost),
            "speed" => self.speed = parse_f(value, 1.0, 30.0).unwrap_or(self.speed),
            "strength" => {
                if let Some(v) = parse_f(value, 0.0, 1.0) {
                    self.strength.set(v, self.fs)
                }
            }
            _ => {}
        }
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        if self.ch == 0 || self.fs <= 0.0 {
            return;
        }
        let fs = self.fs;
        for fr in out[start..].chunks_exact_mut(self.ch) {
            let mut p = 0.0;
            for (x, s) in fr.iter().zip(self.st.iter_mut()) {
                let y = s[0].run(&self.k[0], *x);
                let y = s[1].run(&self.k[1], y);
                p += y * y;
            }
            self.n += 1.0;
            self.short += (p - self.short) / self.n.min(MEASURE_S * fs);
            if self.short > GATE_ABS {
                self.long += (self.short - self.long) / self.n.min(LONG_S * fs);
                if self.short > GATE_REL * self.long {
                    let lufs = -0.691 + 10.0 * self.short.log10();
                    let want = (self.target - lufs).clamp(-MAX_CUT_DB, self.boost);
                    let tau = if want < self.gain_db { self.speed / 4.0 } else { self.speed };
                    self.gain_db += (want - self.gain_db) / self.n.clamp(START_S * fs, tau * fs);
                }
            }
            let a = self.strength.tick();
            if a != 0.0 {
                let g = (a * self.gain_db * (std::f64::consts::LN_10 / 20.0)).exp();
                fr.iter_mut().for_each(|x| *x *= g);
            }
        }
    }

    fn reset(&mut self) {
        self.strength.snap();
        self.st.fill(Default::default());
        (self.short, self.long, self.gain_db, self.n) = (0.0, 0.0, 0.0, 0.0);
    }
}
