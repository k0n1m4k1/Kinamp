//! Compresor feed-forward con rodilla suave, enlace entre TODOS los canales y lookahead.
//! Detector de pico (ataque instantáneo, liberación 60 ms) sobre la entrada; curva estática
//! (Giannoulis et al. 2012); ganancia suavizada en dB con ataque/liberación; la salida es la
//! entrada retrasada `lookahead` × ganancia. Makeup automático = (1 − 1/R)·(−T)/2 (C#) o manual.

use kinamp_core::{DspEffect, DspModuleInfo};

use crate::util::{boolean, float, parse_b, parse_f, Smoothed, DENORM, RAMP_S};

pub const ID: &str = "compressor";
const LA_MAX_MS: f64 = 10.0;
const DET_RELEASE_MS: f64 = 60.0;

pub fn info() -> DspModuleInfo {
    DspModuleInfo {
        id: ID,
        name: "Compresor",
        description: "Compresor con rodilla suave, canales enlazados y lookahead (latencia = lookahead).",
        settings: vec![
            float("threshold", "Umbral", "Nivel a partir del que comprime.", (-60.0, 0.0, 1.0), "dB", -18.0),
            float("ratio", "Relación", "1 = sin compresión.", (1.0, 20.0, 0.1), ":1", 3.0),
            float("attack", "Ataque", "Constante de tiempo al bajar la ganancia.", (0.1, 100.0, 0.1), "ms", 5.0),
            float("release", "Liberación", "Constante de tiempo al recuperar la ganancia.", (10.0, 2000.0, 10.0), "ms", 150.0),
            float("knee", "Rodilla", "Anchura de la rodilla suave (0 = dura).", (0.0, 12.0, 0.5), "dB", 6.0),
            boolean("auto_makeup", "Makeup automático", "Compensa tres cuartos de la reducción a 0 dBFS (el limitador final evita recortes).", true),
            float("makeup", "Makeup manual", "Ganancia de salida si el automático está apagado.", (0.0, 24.0, 0.5), "dB", 0.0),
            float("lookahead", "Lookahead", "Anticipación del detector; añade esta latencia.", (0.0, 10.0, 0.1), "ms", 5.0),
        ],
    }
}

fn coef(ms: f64, fs: f64) -> f64 {
    (-1.0 / (ms.max(0.01) * 0.001 * fs)).exp()
}

/// Reducción de ganancia estática (dB, ≤ 0).
#[inline]
fn static_gr(over: f64, ratio: f64, knee: f64) -> f64 {
    let slope = 1.0 / ratio - 1.0;
    if knee <= 1e-9 {
        if over > 0.0 { slope * over } else { 0.0 }
    } else if 2.0 * over < -knee {
        0.0
    } else if 2.0 * over.abs() <= knee {
        slope * (over + knee / 2.0) * (over + knee / 2.0) / (2.0 * knee)
    } else {
        slope * over
    }
}

pub struct Compressor {
    fs: f64,
    ch: usize,
    thr: Smoothed,
    ratio: Smoothed,
    knee: Smoothed,
    makeup: Smoothed,
    auto_makeup: bool,
    manual_makeup: f64,
    attack_ms: f64,
    release_ms: f64,
    att: f64,
    rel: f64,
    det_rel: f64,
    env: f64,
    gr: f64,
    /// Anillo entrelazado de `ring_frames` tramas.
    ring: Vec<f64>,
    ring_frames: usize,
    wpos: usize,
    la_ms: f64,
    la_target: usize,
    la_cur: usize,
    la_next: usize,
    xf: f64,
    xf_step: f64,
    zeros: Vec<f64>,
}

impl Compressor {
    pub fn new() -> Self {
        Self {
            fs: 0.0,
            ch: 0,
            thr: Smoothed::new(-18.0),
            ratio: Smoothed::new(3.0),
            knee: Smoothed::new(6.0),
            makeup: Smoothed::new(0.0),
            auto_makeup: true,
            manual_makeup: 0.0,
            attack_ms: 5.0,
            release_ms: 150.0,
            att: 0.0,
            rel: 0.0,
            det_rel: 0.0,
            env: 0.0,
            gr: 0.0,
            ring: Vec::new(),
            ring_frames: 0,
            wpos: 0,
            la_ms: 5.0,
            la_target: 0,
            la_cur: 0,
            la_next: 0,
            xf: 1.0,
            xf_step: 0.0,
            zeros: Vec::new(),
        }
    }

    fn makeup_target(&self) -> f64 {
        if self.auto_makeup { (1.0 - 1.0 / self.ratio.target()) * (-self.thr.target()) * 0.75 } else { self.manual_makeup }
    }

    fn la_frames(&self) -> usize {
        ((self.la_ms * 0.001 * self.fs).round() as usize).min(self.ring_frames.saturating_sub(1))
    }

    /// Ganancia actual (dB, incluido makeup), para medidores.
    pub fn gain_db(&self) -> f64 {
        self.gr + self.makeup.get()
    }
}

impl Default for Compressor {
    fn default() -> Self {
        Self::new()
    }
}

impl DspEffect for Compressor {
    fn prepare(&mut self, sample_rate: u32, channels: usize) {
        self.fs = sample_rate as f64;
        self.ch = channels;
        self.ring_frames = (LA_MAX_MS * 0.001 * self.fs).round() as usize + 1;
        let n = self.ring_frames * channels;
        if self.ring.len() != n {
            self.ring = vec![0.0; n];
            self.zeros = vec![0.0; n];
        }
        self.reset();
    }

    fn set(&mut self, key: &str, value: &str) {
        let fs = self.fs;
        match key {
            "threshold" => {
                if let Some(v) = parse_f(value, -60.0, 0.0) {
                    self.thr.set(v, fs)
                }
            }
            "ratio" => {
                if let Some(v) = parse_f(value, 1.0, 20.0) {
                    self.ratio.set(v, fs)
                }
            }
            "knee" => {
                if let Some(v) = parse_f(value, 0.0, 12.0) {
                    self.knee.set(v, fs)
                }
            }
            "attack" => {
                if let Some(v) = parse_f(value, 0.1, 100.0) {
                    self.attack_ms = v;
                    self.att = coef(v, fs);
                }
            }
            "release" => {
                if let Some(v) = parse_f(value, 10.0, 2000.0) {
                    self.release_ms = v;
                    self.rel = coef(v, fs);
                }
            }
            "auto_makeup" => {
                if let Some(v) = parse_b(value) {
                    self.auto_makeup = v
                }
            }
            "makeup" => {
                if let Some(v) = parse_f(value, 0.0, 24.0) {
                    self.manual_makeup = v
                }
            }
            "lookahead" => {
                if let Some(v) = parse_f(value, 0.0, LA_MAX_MS) {
                    self.la_ms = v;
                    if fs > 0.0 {
                        self.la_target = self.la_frames();
                    }
                }
            }
            _ => return,
        }
        let m = self.makeup_target();
        self.makeup.set(m, fs);
    }

    fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        let start = out.len();
        out.extend_from_slice(input);
        let ch = self.ch;
        if ch == 0 || self.fs <= 0.0 {
            return;
        }
        let buf = &mut out[start..];
        let rf = self.ring_frames;
        for fr in buf.chunks_exact_mut(ch) {
            // Detector (todos los canales enlazados), adelantado `lookahead` respecto a la salida.
            let peak = fr.iter().fold(0.0f64, |p, &x| p.max(x.abs())) + DENORM;
            self.env = if peak > self.env { peak } else { peak + (self.env - peak) * self.det_rel };
            let thr = self.thr.tick();
            let ratio = self.ratio.tick();
            let knee = self.knee.tick();
            let makeup = self.makeup.tick();
            let over = 20.0 * self.env.log10() - thr;
            let want = static_gr(over, ratio, knee);
            let c = if want < self.gr { self.att } else { self.rel };
            self.gr = want + (self.gr - want) * c;
            if (self.gr - want).abs() < 1e-9 {
                self.gr = want; // evita colas subnormales y deja 0 dB exacto con R = 1
            }
            let g = ((self.gr + makeup) * (std::f64::consts::LN_10 / 20.0)).exp();

            // Lookahead: escribir la trama y leer la retrasada (cambios de lookahead en fundido de 20 ms).
            if self.xf >= 1.0 && self.la_target != self.la_cur {
                self.la_next = self.la_target;
                self.xf = 0.0;
            }
            self.wpos += 1;
            if self.wpos == rf {
                self.wpos = 0;
            }
            let w = self.wpos * ch;
            self.ring[w..w + ch].copy_from_slice(fr);
            let r0 = ((self.wpos + rf - self.la_cur) % rf) * ch;
            if self.xf >= 1.0 {
                for (o, &d) in fr.iter_mut().zip(&self.ring[r0..r0 + ch]) {
                    *o = d * g;
                }
            } else {
                self.xf = (self.xf + self.xf_step).min(1.0);
                let r1 = ((self.wpos + rf - self.la_next) % rf) * ch;
                let t = self.xf;
                for c in 0..ch {
                    fr[c] = ((1.0 - t) * self.ring[r0 + c] + t * self.ring[r1 + c]) * g;
                }
                if self.xf >= 1.0 {
                    self.la_cur = self.la_next;
                }
            }
        }
    }

    fn latency_frames(&self) -> u64 {
        self.la_target as u64
    }

    fn tail(&mut self, out: &mut Vec<f64>) {
        if self.ch == 0 || self.fs <= 0.0 {
            return;
        }
        let n = self.la_target.max(self.la_cur) * self.ch;
        let z = std::mem::take(&mut self.zeros);
        self.process(&z[..n.min(z.len())], out);
        self.zeros = z;
    }

    fn reset(&mut self) {
        let fs = self.fs;
        self.thr.snap();
        self.ratio.snap();
        self.knee.snap();
        let m = self.makeup_target();
        self.makeup = Smoothed::new(m);
        self.att = coef(self.attack_ms, fs);
        self.rel = coef(self.release_ms, fs);
        self.det_rel = coef(DET_RELEASE_MS, fs);
        self.env = 0.0;
        self.gr = 0.0;
        self.ring.fill(0.0);
        self.wpos = 0;
        self.la_target = if fs > 0.0 { self.la_frames() } else { 0 };
        self.la_cur = self.la_target;
        self.la_next = self.la_target;
        self.xf = 1.0;
        self.xf_step = if fs > 0.0 { 1.0 / (RAMP_S * fs) } else { 1.0 };
    }
}
