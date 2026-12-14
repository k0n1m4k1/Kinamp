//! Crossfeed bs2b (Bauer stereophonic-to-binaural, fórmulas de libbs2b): rama cruzada paso bajo
//! de un polo + shelf agudo complementario en la directa. Solo estéreo; otros canales: paso directo.

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, parse_f, Smoothed, DENORM};

pub const ID: &str = "crossfeed";

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Crossfeed (bs2b)",
        description: "Mezcla cruzada filtrada para auriculares: quita la sensación de sonido dentro de la cabeza en estéreo muy separado. Solo 2 canales.",
        settings: vec![
            float("level", "Atenuación del cruce", "Cuánto se atenúa la mezcla cruzada: menos = más efecto (bs2b: 4,5 dB por defecto). Pensado para auriculares; en altavoces solo estrecha la imagen.", (1.0, 15.0, 0.5), "dB", 4.5),
            float("fc", "Corte", "Frecuencia de corte del paso bajo de la rama cruzada.", (300.0, 2000.0, 50.0), "Hz", 700.0),
            float("mix", "Cantidad", "0 = original sin tocar, 1 = efecto completo.", (0.0, 1.0, 0.05), "", 1.0),
        ],
    }
}

#[derive(Clone, Copy, Default)]
struct Coefs {
    a0_lo: f64,
    b1_lo: f64,
    a0_hi: f64,
    a1_hi: f64,
    b1_hi: f64,
    gain: f64,
}

/// libbs2b `init()`: nivel en dB, corte en Hz. Polos por invariancia al impulso (exp(−2πf/fs)).
fn coefs(fs: f64, level: f64, fc_lo: f64) -> Coefs {
    let gb_lo = level * -5.0 / 6.0 - 3.0;
    let gb_hi = level / 6.0 - 3.0;
    let g_lo = 10f64.powf(gb_lo / 20.0);
    let g_hi = 1.0 - 10f64.powf(gb_hi / 20.0);
    let fc_hi = fc_lo * 2f64.powf((gb_lo - 20.0 * g_hi.log10()) / 12.0);
    let tau = 2.0 * std::f64::consts::PI;
    let x = (-tau * fc_lo / fs).exp();
    let (b1_lo, a0_lo) = (x, g_lo * (1.0 - x));
    let x = (-tau * fc_hi.min(0.45 * fs) / fs).exp();
    Coefs { a0_lo, b1_lo, a0_hi: 1.0 - g_hi * (1.0 - x), a1_hi: -x, b1_hi: x, gain: 1.0 / (1.0 - g_hi + g_lo) }
}

pub struct Crossfeed {
    fs: f64,
    ch: usize,
    level: Smoothed,
    fc: Smoothed,
    mix: Smoothed,
    k: Coefs,
    lo: [f64; 2],
    hi: [f64; 2],
    prev: [f64; 2],
}

impl Crossfeed {
    pub fn new() -> Self {
        Self { fs: 0.0, ch: 0, level: Smoothed::new(4.5), fc: Smoothed::new(700.0), mix: Smoothed::new(1.0), k: Coefs::default(), lo: [0.0; 2], hi: [0.0; 2], prev: [0.0; 2] }
    }
}

impl Default for Crossfeed {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Crossfeed {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "level" => parse_f(value, 1.0, 15.0).map(|v| self.level.set(v, fs)),
            "fc" => parse_f(value, 300.0, 2000.0).map(|v| self.fc.set(v, fs)),
            "mix" => parse_f(value, 0.0, 1.0).map(|v| self.mix.set(v, fs)),
            _ => None,
        };
        if fs <= 0.0 {
            return;
        }
        if !self.level.ramping() && !self.fc.ramping() {
            self.k = coefs(fs, self.level.get(), self.fc.get());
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
            if self.level.ramping() || self.fc.ramping() {
                self.k = coefs(self.fs, self.level.tick(), self.fc.tick());
            }
            let m = self.mix.tick();
            let k = &self.k;
            let (l, r) = (fr[0] + DENORM, fr[1] + DENORM);
            self.lo[0] = k.a0_lo * l + k.b1_lo * self.lo[0];
            self.lo[1] = k.a0_lo * r + k.b1_lo * self.lo[1];
            self.hi[0] = k.a0_hi * l + k.a1_hi * self.prev[0] + k.b1_hi * self.hi[0];
            self.hi[1] = k.a0_hi * r + k.a1_hi * self.prev[1] + k.b1_hi * self.hi[1];
            self.prev = [l, r];
            if m != 0.0 {
                let wl = (self.hi[0] + self.lo[1]) * k.gain;
                let wr = (self.hi[1] + self.lo[0]) * k.gain;
                fr[0] += m * (wl - fr[0]);
                fr[1] += m * (wr - fr[1]);
            }
        }
    }

    fn reset(&mut self) {
        self.level.snap();
        self.fc.snap();
        self.mix.snap();
        self.lo = [0.0; 2];
        self.hi = [0.0; 2];
        self.prev = [0.0; 2];
        if self.fs > 0.0 {
            self.k = coefs(self.fs, self.level.get(), self.fc.get());
        }
    }
}
