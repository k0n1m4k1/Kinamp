//! Receptor FM de radiodifusión: IQ u8 → canal → discriminador → estéreo → 48 kHz.
//!
//! Cadena (2,4 MS/s): mezcla al centro del canal (fs/4 exacto o NCO) → FIR ÷5 (480 kS/s)
//! → filtro de canal ±128 kHz (Carson: 2·(75 + 53) kHz) → discriminador `atan2` → PLL del
//! piloto de 19 kHz (L−R con 2·sen(2φ), compensación sinc del discriminador a 38 kHz) →
//! desénfasis a 480 kS/s (error a 15 kHz: 0,02 dB frente a 1,43 dB si se hiciera a 48 kHz)
//! → FIR ÷10 (L+R y L−R con el mismo filtro: mismo retardo) → 48 kHz.
//! A 1,92 MS/s: 384 kS/s y ÷8. Prototipo y medidas: informe del 05-12-2026 (SINAD 70,8 dB,
//! separación 72,8 dB con muestras de 8 bits, ≈ 3 % de un núcleo).

use std::f64::consts::PI;

use crate::dsp::{Decim, kaiser_lp, ntaps};
use crate::rds::{RdsData, RdsDemod};

pub const OUT_RATE: f64 = 48_000.0;
/// Desviación de pico de la FM de radiodifusión.
const DEV: f64 = 75e3;
const PILOT: f64 = 19e3;

#[derive(Debug, Clone, Copy)]
pub struct FmConfig {
    /// Tasa IQ (2 400 000 o 1 920 000).
    pub fs: f64,
    /// Posición de la emisora respecto al centro sintonizado (Hz).
    pub offset_hz: f64,
    /// Constante de desénfasis (50 µs Europa, 75 µs América); 0 = sin desénfasis.
    pub deemph_us: f64,
    pub stereo: bool,
    /// `false` = solo RDS (barrido: ahorra los filtros de audio).
    pub audio: bool,
    /// Margen: 100 % de modulación sale a −`headroom_db` dBFS.
    pub headroom_db: f64,
    /// Semiancho de la banda de paso del filtro de canal (Hz); la de rechazo empieza 40 kHz
    /// más allá. 100 kHz = canal de la rejilla española/europea de 100 kHz.
    pub chan_hz: f64,
}

impl FmConfig {
    pub fn play(fs: f64) -> Self {
        FmConfig { fs, offset_hz: fs / 4.0, deemph_us: 50.0, stereo: true, audio: true, headroom_db: 3.0, chan_hz: 100e3 }
    }
}

enum Mixer {
    /// Desplazamiento de −fs/4: rotaciones exactas por (−j)ⁿ.
    Quarter,
    /// NCO por recurrencia (renormalizado por bloque).
    Nco { c: f64, s: f64, dc: f64, ds: f64 },
}

pub struct FmDemod {
    cfg: FmConfig,
    fs1: f64,
    lut: [f32; 256],
    mix: Mixer,
    n: u64,
    d1i: Decim,
    d1q: Decim,
    chi: Decim,
    chq: Decim,
    asum: Decim,
    adif: Decim,
    // PLL del piloto
    pl: f64,
    pf: f64,
    pf0: f64,
    elp: f64,
    ealpha: f64,
    al: f64,
    be: f64,
    pamp: f64,
    palpha: f64,
    lock_n: i64,
    locked: bool,
    // desénfasis
    de: f32,
    des: f32,
    ded: f32,
    prev: (f32, f32),
    gcomp: f32,
    kdisc: f32,
    blend: f32,
    blend_step: f32,
    gain: f32,
    rds: RdsDemod,
    // búferes reutilizados
    xi: Vec<f32>,
    xq: Vec<f32>,
    ai: Vec<f32>,
    aq: Vec<f32>,
    bi: Vec<f32>,
    bq: Vec<f32>,
    mpx: Vec<f32>,
    phs: Vec<f64>,
    su: Vec<f32>,
    di: Vec<f32>,
    os: Vec<f32>,
    od: Vec<f32>,
    /// Pico del ADC del último bloque (0..1) y fracción de muestras saturadas (0 o 255).
    pub adc_peak: f32,
    pub adc_clip: f32,
}

impl FmDemod {
    pub fn new(cfg: FmConfig) -> Self {
        let fs = cfg.fs;
        let fs1 = fs / 5.0;
        let h1 = kaiser_lp(fs1 / 2.0, fs, ntaps(80.0, fs1 - 2.0 * 128e3, fs), 80.0);
        let h2 = kaiser_lp(cfg.chan_hz + 20e3, fs1, ntaps(80.0, 40e3, fs1), 80.0);
        let m2 = (fs1 / OUT_RATE).round() as usize;
        let h3 = kaiser_lp(17e3, fs1, ntaps(70.0, 4e3, fs1), 70.0);
        let mut lut = [0f32; 256];
        for (v, l) in lut.iter_mut().enumerate() {
            *l = (v as f32 - 127.5) / 127.5;
        }
        let mix = if (cfg.offset_hz - fs / 4.0).abs() < 1e-6 {
            Mixer::Quarter
        } else {
            let d = -2.0 * PI * cfg.offset_hz / fs;
            Mixer::Nco { c: 1.0, s: 0.0, dc: d.cos(), ds: d.sin() }
        };
        // PLL de 2.º orden: ωn = 2π·30 Hz, ζ = 0,707; ganancia del detector ≈ 0,05 (piloto 10 %).
        let kd = 0.05;
        let wn = 2.0 * PI * 30.0 / fs1;
        let xs = PI * 2.0 * PILOT / fs1;
        let pf0 = 2.0 * PI * PILOT / fs1;
        FmDemod {
            cfg,
            fs1,
            lut,
            mix,
            n: 0,
            d1i: Decim::new(h1.clone(), 5),
            d1q: Decim::new(h1, 5),
            chi: Decim::new(h2.clone(), 1),
            chq: Decim::new(h2, 1),
            asum: Decim::new(h3.clone(), m2),
            adif: Decim::new(h3, m2),
            pl: 0.0,
            pf: pf0,
            pf0,
            elp: 0.0,
            ealpha: 1.0 - (-2.0 * PI * 300.0 / fs1).exp(),
            al: 2.0 * 0.707 * wn / kd,
            be: wn * wn / kd,
            pamp: 0.0,
            palpha: 1.0 - (-1.0 / (0.02 * fs1)).exp(),
            lock_n: 0,
            locked: false,
            de: if cfg.deemph_us > 0.0 { (-1.0 / (fs1 * cfg.deemph_us * 1e-6)).exp() as f32 } else { 0.0 },
            des: 0.0,
            ded: 0.0,
            prev: (1.0, 0.0),
            gcomp: (xs / xs.sin()) as f32,
            kdisc: (fs1 / (2.0 * PI * DEV)) as f32,
            blend: 0.0,
            blend_step: (1.0 / (0.05 * OUT_RATE)) as f32,
            gain: (10f64.powf(-cfg.headroom_db / 20.0) / 0.9) as f32,
            rds: RdsDemod::new(fs1),
            xi: Vec::new(),
            xq: Vec::new(),
            ai: Vec::new(),
            aq: Vec::new(),
            bi: Vec::new(),
            bq: Vec::new(),
            mpx: Vec::new(),
            phs: Vec::new(),
            su: Vec::new(),
            di: Vec::new(),
            os: Vec::new(),
            od: Vec::new(),
            adc_peak: 0.0,
            adc_clip: 0.0,
        }
    }

    pub fn config(&self) -> &FmConfig {
        &self.cfg
    }
    pub fn pilot_locked(&self) -> bool {
        self.locked
    }
    /// Frecuencia actual del PLL del piloto (Hz).
    pub fn pilot_hz(&self) -> f64 {
        self.pf * self.fs1 / (2.0 * PI)
    }
    pub fn rds(&self) -> &RdsData {
        &self.rds.dec.data
    }
    /// `true` (una vez) si los datos RDS cambiaron desde la última llamada.
    pub fn take_rds_change(&mut self) -> bool {
        std::mem::take(&mut self.rds.dec.changed)
    }

    /// Discontinuidad en la entrada (bloque perdido): vacía filtros y discriminador.
    pub fn discontinuity(&mut self) {
        for d in [&mut self.d1i, &mut self.d1q, &mut self.chi, &mut self.chq] {
            d.reset();
        }
        self.prev = (1.0, 0.0);
    }

    /// Procesa IQ u8 entrelazado; añade audio estéreo entrelazado a 48 kHz en `out`.
    pub fn process(&mut self, iq: &[u8], out: &mut Vec<f32>) {
        let n = iq.len() / 2;
        self.xi.clear();
        self.xq.clear();
        let (mut peak, mut clip) = (0u8, 0usize);
        match &mut self.mix {
            Mixer::Quarter => {
                for k in 0..n {
                    let (a, b) = (iq[2 * k], iq[2 * k + 1]);
                    peak = peak.max(a.abs_diff(128)).max(b.abs_diff(128));
                    clip += (a == 0 || a == 255) as usize + (b == 0 || b == 255) as usize;
                    let (i, q) = (self.lut[a as usize], self.lut[b as usize]);
                    let (x, y) = match (self.n + k as u64) & 3 {
                        0 => (i, q),
                        1 => (q, -i),
                        2 => (-i, -q),
                        _ => (-q, i),
                    };
                    self.xi.push(x);
                    self.xq.push(y);
                }
            }
            Mixer::Nco { c, s, dc, ds } => {
                for k in 0..n {
                    let (a, b) = (iq[2 * k], iq[2 * k + 1]);
                    peak = peak.max(a.abs_diff(128)).max(b.abs_diff(128));
                    clip += (a == 0 || a == 255) as usize + (b == 0 || b == 255) as usize;
                    let (i, q) = (self.lut[a as usize] as f64, self.lut[b as usize] as f64);
                    self.xi.push((i * *c - q * *s) as f32);
                    self.xq.push((i * *s + q * *c) as f32);
                    let nc = *c * *dc - *s * *ds;
                    *s = *c * *ds + *s * *dc;
                    *c = nc;
                }
                let r = (*c * *c + *s * *s).sqrt();
                *c /= r;
                *s /= r;
            }
        }
        self.n += n as u64;
        self.adc_peak = peak as f32 / 127.5;
        self.adc_clip = if n > 0 { clip as f32 / (2 * n) as f32 } else { 0.0 };

        self.ai.clear();
        self.aq.clear();
        self.d1i.run(&self.xi, &mut self.ai);
        self.d1q.run(&self.xq, &mut self.aq);
        self.bi.clear();
        self.bq.clear();
        self.chi.run(&self.ai, &mut self.bi);
        self.chq.run(&self.aq, &mut self.bq);

        self.mpx.clear();
        self.phs.clear();
        self.su.clear();
        self.di.clear();
        let audio = self.cfg.audio;
        let de = self.de;
        let lock_on = (0.05 * self.fs1) as i64;
        for j in 0..self.bi.len() {
            let (i, q) = (self.bi[j], self.bq[j]);
            let d = (q * self.prev.0 - i * self.prev.1).atan2(i * self.prev.0 + q * self.prev.1);
            self.prev = (i, q);
            let mpx = d * self.kdisc;
            let (sp, cp) = self.pl.sin_cos();
            // Detector de fase (cuadratura) y amplitud del piloto (fase).
            let e = mpx as f64 * cp;
            self.pamp += self.palpha * (mpx as f64 * sp - self.pamp);
            self.elp += self.ealpha * (e - self.elp);
            self.pf = (self.pf + self.be * self.elp).clamp(self.pf0 * 0.999, self.pf0 * 1.001);
            self.mpx.push(mpx);
            self.phs.push(self.pl);
            if audio {
                let dm = 2.0 * self.gcomp * mpx * (2.0 * self.pl).sin() as f32;
                self.des = mpx + de * (self.des - mpx);
                self.ded = dm + de * (self.ded - dm);
                self.su.push(self.des);
                self.di.push(self.ded);
            }
            self.pl += self.pf + self.al * self.elp;
            if self.pl > PI {
                self.pl -= 2.0 * PI;
            }
            // Enganche: piloto ≥ 4 % (amplitud media 0,02) y PLL a ±5 Hz de 19 kHz, 50 ms
            // seguidos; suelta por debajo del 2,4 % con histéresis.
            let near = (self.pf - self.pf0).abs() < 2.0 * PI * 5.0 / self.fs1;
            if self.pamp > 0.02 && near {
                self.lock_n = (self.lock_n + 1).min(lock_on);
            } else if self.pamp < 0.012 || !near {
                self.lock_n = (self.lock_n - 1).max(-lock_on);
            }
            if self.lock_n >= lock_on {
                self.locked = true;
            } else if self.lock_n <= -lock_on {
                self.locked = false;
            }
        }
        let locked = self.locked;
        self.rds.push(&self.mpx, &self.phs, locked);
        if !audio {
            return;
        }
        self.os.clear();
        self.od.clear();
        self.asum.run(&self.su, &mut self.os);
        self.adif.run(&self.di, &mut self.od);
        let target = if self.cfg.stereo && locked { 1.0 } else { 0.0 };
        let g = self.gain;
        out.reserve(2 * self.os.len());
        for k in 0..self.os.len() {
            // Paso a mono / estéreo con rampa de 50 ms (sin clics).
            if self.blend < target {
                self.blend = (self.blend + self.blend_step).min(1.0);
            } else if self.blend > target {
                self.blend = (self.blend - self.blend_step).max(0.0);
            }
            let (s, d) = (self.os[k], self.od[k] * self.blend);
            out.push((s + d) * g);
            out.push((s - d) * g);
        }
    }
}
