//! Generador de FM estéreo + RDS sintético (IQ u8 como el RTL2832U) y medidas.
#![allow(dead_code)]

use std::f64::consts::PI;

use in_sdr::rds::coding;

pub const DEV: f64 = 75e3;
pub const PILOT: f64 = 19e3;

/// Una emisora: audio L/R, piloto, RDS y posición en banda base.
pub struct Tx {
    pub l: Box<dyn Fn(f64) -> f64>,
    pub r: Box<dyn Fn(f64) -> f64>,
    /// Nivel del piloto (fracción de la desviación); 0 = mono.
    pub pilot: f64,
    /// Bits RDS (antes de la codificación diferencial), en bucle; vacío = sin RDS.
    pub rds_bits: Vec<bool>,
    pub rds_level: f64,
    pub offset_hz: f64,
    /// Amplitud relativa (lineal) en la antena.
    pub amp: f64,
}

impl Tx {
    pub fn stereo(l: impl Fn(f64) -> f64 + 'static, r: impl Fn(f64) -> f64 + 'static, offset_hz: f64) -> Tx {
        Tx { l: Box::new(l), r: Box::new(r), pilot: 0.09, rds_bits: Vec::new(), rds_level: 0.03, offset_hz, amp: 1.0 }
    }
}

/// Grupo de 4 bloques → 104 bits (A, B, C o C', D).
pub fn group_bits(g: [u16; 4], ver_b: bool) -> Vec<bool> {
    let offs = [coding::A, coding::B, if ver_b { coding::CP } else { coding::C }, coding::D];
    let mut v = Vec::new();
    for (d, o) in g.iter().zip(offs) {
        let b = coding::encode(*d, o);
        for k in (0..26).rev() {
            v.push(b & (1 << k) != 0);
        }
    }
    v
}

/// Secuencia RDS típica: PS (0A×4), RadioText (2A) y RT+ (3A + 11A) con artista y título.
pub fn rds_program(pi: u16, pty: u16, ps: &[u8; 8], rt: &[u8], artist: (u8, u8), title: (u8, u8)) -> Vec<bool> {
    let mut bits = Vec::new();
    for seg in 0..4u16 {
        let d = u16::from_be_bytes([ps[seg as usize * 2], ps[seg as usize * 2 + 1]]);
        bits.extend(group_bits([pi, (pty << 5) | seg, 0xCDCD, d], false));
    }
    bits.extend(group_bits([pi, (3 << 12) | (pty << 5) | 22, 0, 0x4BD7], false));
    let mut rtb = rt.to_vec();
    rtb.push(0x0D);
    rtb.resize(rtb.len().div_ceil(4) * 4, b' ');
    for seg in 0..rtb.len() / 4 {
        let s = &rtb[seg * 4..seg * 4 + 4];
        bits.extend(group_bits([pi, (2 << 12) | (pty << 5) | seg as u16, u16::from_be_bytes([s[0], s[1]]), u16::from_be_bytes([s[2], s[3]])], false));
    }
    let tag = |kind: u64, start: u64, len: u64, lb: u32| (kind << (6 + lb)) | (start << lb) | (len - 1);
    let b37: u64 = (tag(4, artist.0 as u64, artist.1 as u64, 6) << 17) | tag(1, title.0 as u64, title.1 as u64, 5);
    bits.extend(group_bits([pi, (11 << 12) | (pty << 5) | ((b37 >> 32) as u16 & 0x1F), (b37 >> 16) as u16, b37 as u16], false));
    bits
}

fn gauss(seed: &mut u64) -> f64 {
    let mut rnd = || {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let (u1, u2) = (rnd().max(1e-300), rnd());
    (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
}

/// IQ u8 entrelazado: suma de emisoras, escala `adc` (pico de una emisora de amp 1 en
/// fracción de fondo de escala) y ruido gaussiano de σ `noise` por componente.
pub fn iq_u8(txs: &[Tx], fs: f64, secs: f64, adc: f64, noise: f64) -> Vec<u8> {
    let n = (fs * secs) as usize;
    let mut out = vec![0u8; 2 * n];
    let mut phases = vec![0.0f64; txs.len()];
    let mut seed = 0x2545F4914F6CDD1Du64;
    let bit_rate = 1187.5;
    // Codificación diferencial precalculada por emisora.
    let diff: Vec<Vec<bool>> = txs
        .iter()
        .map(|tx| {
            let mut prev = false;
            tx.rds_bits
                .iter()
                .map(|&b| {
                    prev ^= b;
                    prev
                })
                .collect()
        })
        .collect();
    for k in 0..n {
        let t = k as f64 / fs;
        let th = 2.0 * PI * PILOT * t;
        let (mut i, mut q) = (0.0, 0.0);
        for (j, tx) in txs.iter().enumerate() {
            let (l, r) = ((tx.l)(t), (tx.r)(t));
            let mut m = 0.9 * (0.5 * (l + r) + 0.5 * (l - r) * (2.0 * th).sin()) + tx.pilot * th.sin();
            if !diff[j].is_empty() {
                let pos = t * bit_rate;
                let bi = pos as usize % diff[j].len();
                let s = if diff[j][bi] { 1.0 } else { -1.0 };
                // Símbolo bifase: un periodo de seno por bit (espectro en 1187,5 Hz ± 1,2 kHz).
                let w = s * (2.0 * PI * pos.fract()).sin();
                m += tx.rds_level * w * (3.0 * th).sin();
            }
            phases[j] += 2.0 * PI * DEV * m / fs;
            let a = phases[j] + 2.0 * PI * tx.offset_hz * t;
            i += tx.amp * a.cos();
            q += tx.amp * a.sin();
        }
        if noise > 0.0 {
            i += noise * gauss(&mut seed);
            q += noise * gauss(&mut seed);
        }
        out[2 * k] = (127.5 + 127.5 * adc * i).round().clamp(0.0, 255.0) as u8;
        out[2 * k + 1] = (127.5 + 127.5 * adc * q).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Amplitud del tono `f` (ajuste de seno) y potencia del residuo.
pub fn tone(x: &[f64], f: f64, fs: f64) -> (f64, f64) {
    let (mut c, mut s) = (0.0, 0.0);
    for (i, &v) in x.iter().enumerate() {
        let a = 2.0 * PI * f * i as f64 / fs;
        c += v * a.cos();
        s += v * a.sin();
    }
    let n = x.len() as f64;
    let (c, s) = (2.0 * c / n, 2.0 * s / n);
    let mean = x.iter().sum::<f64>() / n;
    let res = x
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let a = 2.0 * PI * f * i as f64 / fs;
            (v - mean - c * a.cos() - s * a.sin()).powi(2)
        })
        .sum::<f64>()
        / n;
    ((c * c + s * s).sqrt(), res)
}

pub fn db(x: f64) -> f64 {
    20.0 * x.log10()
}
