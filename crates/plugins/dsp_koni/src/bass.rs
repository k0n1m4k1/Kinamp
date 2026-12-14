//! Realce de graves psicoacústico ("fundamental ausente"): los graves bajo `fc` (de (L+R)/2) se
//! rectifican en onda completa, lo que crea 2f, 4f…; se quitan DC y fundamentales (HP de 4.º orden
//! en fc) y se limita a 5·fc. El resultado se suma a L y R (con 1 canal, a ese canal; nunca al
//! LFE ni a los demás canales).
//!
//! Ganancia compensada (en lugar del ×2,0 del C#): |sin| = 2/π − (4/π)·Σ cos(2kωt)/(4k²−1), así que el
//! 2.º armónico sale con amplitud 4/(3π) ≈ 0,424 de la del grave. G = 3π/4 ≈ 2,356 hace que con
//! cantidad 1 el 2.º armónico generado tenga la misma amplitud que el grave que lo origina.

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, parse_f, Bq, BqCoefs, Smoothed};

pub const ID: &str = "bass";
const Q: f64 = std::f64::consts::FRAC_1_SQRT_2;
const GAIN: f64 = 3.0 * std::f64::consts::PI / 4.0;
const SHELF_DB: f64 = 9.0;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Realce de graves",
        description: "Graves psicoacústicos: añade armónicos de los graves para oírlos en altavoces pequeños. Solo L/R.",
        settings: vec![
            float("fc", "Corte", "Graves por debajo de esta frecuencia: se realzan y generan armónicos.", (60.0, 160.0, 1.0), "Hz", 100.0),
            float("amount", "Cantidad", "0 = original sin tocar; 1 = +9 dB por debajo del corte y 2.º armónico al nivel del grave.", (0.0, 1.0, 0.05), "", 0.5),
        ],
    }
}

#[derive(Clone, Copy)]
struct Coefs {
    in_hp: BqCoefs,
    lp: BqCoefs,
    hp: BqCoefs,
    out_lp: BqCoefs,
}

fn coefs(fs: f64, fc: f64) -> Coefs {
    Coefs { in_hp: BqCoefs::highpass(fs, 25.0, Q), lp: BqCoefs::lowpass(fs, fc, Q), hp: BqCoefs::highpass(fs, fc, Q), out_lp: BqCoefs::lowpass(fs, 5.0 * fc, Q) }
}

pub struct Bass {
    fs: f64,
    ch: usize,
    fc: Smoothed,
    amount: Smoothed,
    k: Coefs,
    /// in_hp, lp1, lp2, hp1, hp2, out_lp
    st: [Bq; 6],
    sh: [Bq; 2],
    shk: BqCoefs,
    sh_key: (f64, f64),
}

impl Bass {
    pub fn new() -> Self {
        Self { fs: 0.0, ch: 0, fc: Smoothed::new(100.0), amount: Smoothed::new(0.5), k: coefs(48000.0, 100.0), st: [Bq::default(); 6], sh: [Bq::default(); 2], shk: BqCoefs::IDENT, sh_key: (-1.0, -1.0) }
    }
}

impl Default for Bass {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Bass {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "fc" => parse_f(value, 60.0, 160.0).map(|v| self.fc.set(v, fs)),
            "amount" => parse_f(value, 0.0, 1.0).map(|v| self.amount.set(v, fs)),
            _ => None,
        };
        if fs > 0.0 && !self.fc.ramping() {
            self.k = coefs(fs, self.fc.get());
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
        let n = ch.min(2);
        for fr in buf.chunks_exact_mut(ch) {
            if self.fc.ramping() {
                let f = self.fc.tick();
                self.k = coefs(self.fs, f);
            }
            let k = &self.k;
            let st = &mut self.st;
            let m = if n == 2 { 0.5 * (fr[0] + fr[1]) } else { fr[0] };
            let v = st[0].run(&k.in_hp, m);
            let v = st[1].run(&k.lp, v);
            let low = st[2].run(&k.lp, v);
            let h = low.abs(); // rectificador de onda completa: 2f, 4f… (+DC)
            let h = st[3].run(&k.hp, h);
            let h = st[4].run(&k.hp, h);
            let h = st[5].run(&k.out_lp, h);
            let a = self.amount.tick();
            let key = (a, self.fc.get());
            if key != self.sh_key {
                self.sh_key = key;
                self.shk = BqCoefs::lowshelf(self.fs, key.1, a * SHELF_DB);
            }
            let shk = self.shk;
            for (v, s) in fr[..n].iter_mut().zip(self.sh.iter_mut()) {
                let y = s.run(&shk, *v);
                if a != 0.0 {
                    *v = y + a * GAIN * h;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.fc.snap();
        self.amount.snap();
        self.st = [Bq::default(); 6];
        self.sh = [Bq::default(); 2];
        self.sh_key = (-1.0, -1.0);
        if self.fs > 0.0 {
            self.k = coefs(self.fs, self.fc.get());
        }
    }
}
