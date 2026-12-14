//! Excitador: armónicos solo por encima de `fx`. Agudos (HP 4.º orden en fx) → saturación suave
//! normalizada por nivel e·tanh(2,5·x/e)/2,5 menos la parte limpia → HP en fx → suma a la señal.
//!
//! Corregido respecto al C#: la no linealidad corre sobremuestreada ×8 (tres halfband Kaiser
//! polifásicas en cascada, 143, 31 y 51 tomas, β = 10,06, ≥ 97 dB de rechazo calculado), con el
//! detector de envolvente también a 8·fs. Con ×4 el 19.º armónico de un seno de 10 kHz (190 kHz)
//! se plegaba ya a 4·fs directamente a 13,6 kHz (−90,0 dBFS medido a 0 dBFS, imposible de filtrar);
//! a 8·fs cae en banda eliminada. La cadena subir/bajar tiene un retardo entero de
//! `LATENCY` = 85 tramas, que se compensa retrasando la señal directa (latencia del módulo).
//! Con ≥ 6 canales el canal 3 (LFE) solo se retrasa.

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{float, kaiser_halfband, parse_f, Bq, BqCoefs, HbDown, HbUp, Smoothed, DENORM};

pub const ID: &str = "exciter";
/// Halfband base↔2x: 4·35+3 = 143 tomas, transición 0,2268…0,2732 (a 2·fs).
pub const STAGE2_I: usize = 35;
/// Halfband 2x↔4x: 4·7+3 = 31 tomas, transición 0,1366…0,3634 (a 4·fs).
pub const STAGE1_I: usize = 7;
/// Halfband 4x↔8x: 4·12+3 = 51 tomas, transición 0,1817…0,3183 (a 8·fs).
pub const STAGE0_I: usize = 12;
pub const KAISER_BETA: f64 = 10.06;
/// Retardos subir+bajar (2i+1 a la frecuencia baja de cada etapa): etapa 2 = 71 a fs, etapa 1 = 15
/// a 2·fs, etapa 0 = 25 a 4·fs. Se añade 1 muestra a 4·fs (→ 26 = 13 a 2·fs) y, si hace falta, 1 a
/// 2·fs (`PAD2`) para que el total sea entero a fs: 71 + (15 + 13 + 0)/2 = 71 + 14 = 85.
const D0_2X: usize = (2 * STAGE0_I + 2) / 2;
const PAD2: usize = (2 * STAGE1_I + 1 + D0_2X) % 2;
pub const LATENCY: usize = (2 * STAGE2_I + 1) + (2 * STAGE1_I + 1 + D0_2X + PAD2) / 2;
const Q: f64 = std::f64::consts::FRAC_1_SQRT_2;
const OUT_GAIN: f64 = 6.0;
const SHELF_DB: f64 = 6.0;
const EVEN: f64 = 1.0;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Excitador",
        description: "Añade armónicos por encima de una frecuencia (aire/presencia). Sobremuestreo ×8; latencia 85 tramas.",
        settings: vec![
            float("fx", "Desde", "Solo se generan armónicos por encima de esta frecuencia (máx. 0,4·fs).", (2000.0, 8000.0, 100.0), "Hz", 3000.0),
            float("amount", "Cantidad", "0 = original sin tocar (retrasado 85 tramas).", (0.0, 1.0, 0.05), "", 0.5),
        ],
    }
}

struct Chan {
    hpa: Bq,
    hpb: Bq,
    hpc: Bq,
    up2: HbUp,
    up1: HbUp,
    up0: HbUp,
    dn0: HbDown,
    dn1: HbDown,
    dn2: HbDown,
    env: f64,
    num: f64,
    den: f64,
    hpd: Bq,
    sh: Bq,
    d2: f64,
    d4: f64,
}

impl Chan {
    fn new(h2: &[f64], h1: &[f64], h0: &[f64]) -> Self {
        Self {
            hpa: Bq::default(),
            hpb: Bq::default(),
            hpc: Bq::default(),
            up2: HbUp::new(h2),
            up1: HbUp::new(h1),
            up0: HbUp::new(h0),
            dn0: HbDown::new(h0),
            dn1: HbDown::new(h1),
            dn2: HbDown::new(h2),
            env: 0.0,
            num: 0.0,
            den: 0.0,
            hpd: Bq::default(),
            sh: Bq::default(),
            d2: 0.0,
            d4: 0.0,
        }
    }
    fn clear(&mut self) {
        self.hpa.clear();
        self.hpb.clear();
        self.hpc.clear();
        self.up2.clear();
        self.up1.clear();
        self.up0.clear();
        self.dn0.clear();
        self.dn1.clear();
        self.dn2.clear();
        self.env = 0.0;
        self.num = 0.0;
        self.den = 0.0;
        self.hpd.clear();
        self.sh.clear();
        self.d2 = 0.0;
        self.d4 = 0.0;
    }
}

pub struct Exciter {
    fs: f64,
    ch: usize,
    fx: Smoothed,
    amount: Smoothed,
    k: BqCoefs,
    att: f64,
    atk: f64,
    rel: f64,
    h2: Vec<f64>,
    h1: Vec<f64>,
    h0: Vec<f64>,
    chans: Vec<Chan>,
    dry: Vec<f64>,
    dpos: usize,
    zeros: Vec<f64>,
}

impl Exciter {
    pub fn new() -> Self {
        Self {
            fs: 0.0,
            ch: 0,
            fx: Smoothed::new(3000.0),
            amount: Smoothed::new(0.5),
            k: BqCoefs::IDENT,
            att: 0.0,
            atk: 0.0,
            rel: 0.0,
            h2: kaiser_halfband(STAGE2_I, KAISER_BETA),
            h1: kaiser_halfband(STAGE1_I, KAISER_BETA),
            h0: kaiser_halfband(STAGE0_I, KAISER_BETA),
            chans: Vec::new(),
            dry: Vec::new(),
            dpos: 0,
            zeros: Vec::new(),
        }
    }

    fn coefs(&self, fx: f64) -> BqCoefs {
        BqCoefs::highpass(self.fs, fx.min(0.4 * self.fs), Q)
    }

    /// Saturación a 8·fs: devuelve solo los productos (sat − x).
    #[inline]
    fn nl(st: &mut Chan, kc: f64, (atk, rel): (f64, f64), w: f64) -> f64 {
        let a = w.abs() + DENORM;
        // Ataque casi instantáneo (0,3 ms) en vez de inmediato: una envolvente con esquinas
        // genera armónicos por encima de 4·fs que se pliegan (aliasing).
        st.env = if a > st.env { a + (st.env - a) * atk } else { a + (st.env - a) * rel };
        let e = st.env * 1.5 + 1e-7;
        let u = w / e;
        let sat = e * ((2.5 * u).tanh() / 2.5 + EVEN * u * u);
        // Quita la parte lineal (correlada con la entrada): solo quedan armónicos e intermodulación.
        st.num += (sat * w - st.num) * kc;
        st.den += (w * w + 1e-30 - st.den) * kc;
        sat - st.num / st.den * w
    }
}

impl Default for Exciter {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Exciter {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        if self.chans.len() != channels {
            self.chans = (0..channels).map(|_| Chan::new(&self.h2, &self.h1, &self.h0)).collect();
        }
        if self.dry.len() != LATENCY * channels {
            self.dry = vec![0.0; LATENCY * channels];
            self.zeros = vec![0.0; LATENCY * channels];
        }
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "fx" => parse_f(value, 2000.0, 8000.0).map(|v| self.fx.set(v, fs)),
            "amount" => parse_f(value, 0.0, 1.0).map(|v| self.amount.set(v, fs)),
            _ => None,
        };
        if fs > 0.0 && !self.fx.ramping() {
            self.k = self.coefs(self.fx.get());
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
        let lfe = if ch >= 6 { 3 } else { usize::MAX };
        let (att, rel) = (self.att, (self.atk, self.rel));
        for fr in buf.chunks_exact_mut(ch) {
            if self.fx.ramping() {
                let f = self.fx.tick();
                self.k = self.coefs(f);
            }
            let a = self.amount.tick();
            let k = self.k;
            let shk = BqCoefs::highshelf(self.fs, 2.0 * self.fx.get(), a * SHELF_DB);
            let d0 = self.dpos * ch;
            for (c, (x, st)) in fr.iter_mut().zip(self.chans.iter_mut()).enumerate() {
                let dry = std::mem::replace(&mut self.dry[d0 + c], *x);
                if c == lfe {
                    *x = dry;
                    continue;
                }
                let hp = st.hpb.run(&k, st.hpa.run(&k, *x));
                let (v0, v1) = st.up2.run(hp);
                let mut pair = [0.0; 2];
                for (p, v) in pair.iter_mut().zip([v0, v1]) {
                    let (w0, w1) = st.up1.run(v);
                    let mut quad = [0.0; 2];
                    for (q, w) in quad.iter_mut().zip([w0, w1]) {
                        let (s0, s1) = st.up0.run(w);
                        let y0 = Self::nl(st, att, rel, s0);
                        let y1 = Self::nl(st, att, rel, s1);
                        let u = st.dn0.run(y0, y1);
                        *q = std::mem::replace(&mut st.d4, u); // +1 muestra a 4x
                    }
                    let u = st.dn1.run(quad[0], quad[1]);
                    *p = if PAD2 == 1 { std::mem::replace(&mut st.d2, u) } else { u };
                }
                let z = st.dn2.run(pair[0], pair[1]);
                let harm = st.hpd.run(&k, st.hpc.run(&k, z));
                let lifted = st.sh.run(&shk, dry);
                *x = if a != 0.0 { lifted + a * OUT_GAIN * harm } else { dry };
            }
            self.dpos += 1;
            if self.dpos == LATENCY {
                self.dpos = 0;
            }
        }
    }

    fn latency_frames(&self) -> u64 {
        LATENCY as u64
    }

    fn tail(&mut self, out: &mut Vec<f64>) {
        if self.ch == 0 || self.fs <= 0.0 {
            return;
        }
        let z = std::mem::take(&mut self.zeros);
        self.process(&z, out);
        self.zeros = z;
    }

    fn reset(&mut self) {
        self.fx.snap();
        self.amount.snap();
        self.chans.iter_mut().for_each(Chan::clear);
        self.dry.fill(0.0);
        self.dpos = 0;
        if self.fs > 0.0 {
            self.k = self.coefs(self.fx.get());
            let f8 = 8.0 * self.fs;
            self.att = 1.0 - (-1.0 / (0.020 * f8)).exp();
            self.atk = (-1.0 / (0.0003 * f8)).exp();
            self.rel = (-1.0 / (0.050 * f8)).exp();
        }
    }
}
