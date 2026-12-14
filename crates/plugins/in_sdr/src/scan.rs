//! Barrido de la banda FM en dos fases:
//! A. Potencia (rápida): ventanas de 1,8 MHz (2,4 MS/s), periodograma de Welch sobre 2¹⁷
//!    muestras (54,6 ms), canal = potencia en ±75 kHz; emisora si supera en ≥ 10 dB el
//!    suelo de la ventana y es máximo local en la rejilla de 100 kHz.
//! B. Nombres RDS: 3 s de captura por ventana y todas sus emisoras demoduladas de esa misma
//!    captura (sin resintonizar por emisora).

use std::sync::atomic::{AtomicBool, Ordering};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

use crate::fm::{FmConfig, FmDemod};
use crate::rds::RdsData;
use crate::source::{IqEvent, IqSource};

pub const BAND_KHZ: (u32, u32) = (87_500, 108_000);
const NFFT: usize = 2048;
const SEGS: usize = 64;
/// Muestras complejas capturadas por ventana en la fase A.
pub const CAPTURE: usize = NFFT * SEGS;
/// Asentamiento tras resintonizar (el driver ya marca el límite exacto; esto cubre el PLL
/// del sintonizador): 20 ms.
const SETTLE_S: f64 = 0.02;
pub const MIN_SNR_DB: f32 = 10.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub khz: u32,
    pub snr_db: f32,
}

/// Desplazamiento máximo útil respecto al centro (Hz): 40 % de fs (bordes del filtro
/// antialias del RTL2832U) menos medio canal.
fn max_offset(rate: f64) -> f64 {
    (0.4 * rate - 75e3).floor()
}

/// Centros de ventana (Hz). Los canales (múltiplos de 100 kHz) quedan a ≥ 50 kHz del centro
/// (x,x50 MHz): ninguno cae sobre la continua.
pub fn windows(rate: f64) -> Vec<u32> {
    let half = ((max_offset(rate) - 50e3) / 100e3).floor() as u32; // canales a cada lado
    let per = 2 * (half + 1); // canales por ventana
    let mut v = Vec::new();
    let mut first = BAND_KHZ.0; // kHz del primer canal de la ventana
    while first <= BAND_KHZ.1 {
        let center_khz = first + half * 100 + 50;
        v.push(center_khz * 1000);
        first += per * 100;
    }
    v
}

/// Canales (kHz) que cubre la ventana centrada en `center_hz`.
pub fn channels_of(center_hz: u32, rate: f64) -> Vec<u32> {
    let half = ((max_offset(rate) - 50e3) / 100e3).floor() as i64;
    let c = (center_hz / 1000) as i64 - 50;
    (-half..=half + 1)
        .map(|k| (c + k * 100) as u32)
        .filter(|&f| (BAND_KHZ.0..=BAND_KHZ.1).contains(&f))
        .collect()
}

/// Potencia por canal (dB, escala arbitraria) y suelo de ruido por canal (dB).
pub fn channel_power(iq: &[u8], rate: f64, center_hz: u32) -> (Vec<(u32, f32)>, f32) {
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(NFFT);
    let win: Vec<f32> = (0..NFFT).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / NFFT as f64).cos()) as f32).collect();
    let mut psd = vec![0f32; NFFT];
    let mut buf = vec![Complex32::new(0.0, 0.0); NFFT];
    let n = iq.len() / 2;
    let segs = (n / NFFT).max(1);
    for s in 0..segs.min(n / NFFT) {
        for (k, b) in buf.iter_mut().enumerate() {
            let j = s * NFFT + k;
            *b = Complex32::new((iq[2 * j] as f32 - 127.5) * win[k], (iq[2 * j + 1] as f32 - 127.5) * win[k]);
        }
        fft.process(&mut buf);
        for (p, b) in psd.iter_mut().zip(&buf) {
            *p += b.norm_sqr();
        }
    }
    // fftshift: bin k ↔ frecuencia (k − N/2)·fs/N.
    let shifted: Vec<f32> = (0..NFFT).map(|k| psd[(k + NFFT / 2) % NFFT]).collect();
    let df = rate / NFFT as f64;
    let half_bins = (75e3 / df).round() as i64;
    let per_ch = (2 * half_bins + 1) as f32;
    let mut sorted = shifted.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = 10.0 * (sorted[NFFT / 2].max(1e-20) * per_ch).log10();
    let chans = channels_of(center_hz, rate)
        .into_iter()
        .map(|khz| {
            let off = khz as f64 * 1e3 - center_hz as f64;
            let c = (off / df).round() as i64 + NFFT as i64 / 2;
            let p: f32 = (c - half_bins..=c + half_bins).filter(|&k| (0..NFFT as i64).contains(&k)).map(|k| shifted[k as usize]).sum();
            (khz, 10.0 * p.max(1e-20).log10())
        })
        .collect();
    (chans, floor)
}

/// Emisoras: ≥ `MIN_SNR_DB` sobre el suelo y máximo local frente a ±100 kHz.
pub fn detect(chans: &[(u32, f32)], floor: f32) -> Vec<Found> {
    let mut v = Vec::new();
    for (i, &(khz, p)) in chans.iter().enumerate() {
        let snr = p - floor;
        if snr < MIN_SNR_DB {
            continue;
        }
        let l = if i > 0 { chans[i - 1].1 } else { f32::MIN };
        let r = chans.get(i + 1).map(|c| c.1).unwrap_or(f32::MIN);
        if p >= l && p > r {
            v.push(Found { khz, snr_db: snr });
        }
    }
    v
}

/// Espera el límite de la generación `g` y descarta `skip` muestras complejas.
fn settle(src: &mut dyn IqSource, g: u64, skip: usize, cancel: &AtomicBool) -> Result<(), String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelado".into());
        }
        if let IqEvent::Retuned(x) = src.recv()?
            && x >= g
        {
            break;
        }
    }
    let mut left = skip * 2;
    while left > 0 {
        if let IqEvent::Samples { data, .. } = src.recv()? {
            left = left.saturating_sub(data.len());
        }
    }
    Ok(())
}

/// Captura `n` muestras complejas (2·n bytes).
fn capture(src: &mut dyn IqSource, n: usize, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let mut v = Vec::with_capacity(2 * n);
    while v.len() < 2 * n {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelado".into());
        }
        if let IqEvent::Samples { data, .. } = src.recv()? {
            v.extend_from_slice(&data);
        }
    }
    v.truncate(2 * n);
    Ok(v)
}

/// Avance de la fase A: (ventana, total, centro en Hz, emisoras nuevas).
pub type Progress<'a> = dyn FnMut(usize, usize, u32, &[Found]) + 'a;

/// Fase A: lista de emisoras de toda la banda. `progress(i, n, centro_hz, nuevas)` tras cada
/// ventana (para mostrar el avance y añadir las encontradas sin esperar al final).
pub fn power_scan(src: &mut dyn IqSource, rate: f64, cancel: &AtomicBool, progress: &mut Progress) -> Result<Vec<Found>, String> {
    let mut out = Vec::new();
    let w = windows(rate);
    for (i, &c) in w.iter().enumerate() {
        let g = src.retune(c)?;
        settle(src, g, (SETTLE_S * rate) as usize, cancel)?;
        let iq = capture(src, CAPTURE, cancel)?;
        let (chans, floor) = channel_power(&iq, rate, c);
        let found = detect(&chans, floor);
        progress(i + 1, w.len(), c, &found);
        out.extend(found);
    }
    Ok(out)
}

/// RDS de varias emisoras demoduladas de una misma captura centrada en `center_hz`.
pub fn name_from_capture(iq: &[u8], rate: f64, center_hz: u32, khz: &[u32]) -> Vec<(u32, RdsData)> {
    khz.iter()
        .map(|&f| {
            let cfg = FmConfig { fs: rate, offset_hz: f as f64 * 1e3 - center_hz as f64, deemph_us: 0.0, stereo: false, audio: false, headroom_db: 0.0, chan_hz: 100e3 };
            let mut d = FmDemod::new(cfg);
            let mut sink = Vec::new();
            for blk in iq.chunks(crate::source::BUF_LEN) {
                d.process(blk, &mut sink);
            }
            (f, d.rds().clone())
        })
        .collect()
}

/// Fase B para una ventana: 3 s de captura y RDS de sus emisoras.
pub fn name_window(src: &mut dyn IqSource, rate: f64, center_hz: u32, khz: &[u32], cancel: &AtomicBool) -> Result<Vec<(u32, RdsData)>, String> {
    let g = src.retune(center_hz)?;
    settle(src, g, (SETTLE_S * rate) as usize, cancel)?;
    let iq = capture(src, (3.0 * rate) as usize, cancel)?;
    Ok(name_from_capture(&iq, rate, center_hz, khz))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_cover_band_without_dc_channels() {
        for rate in [2.4e6, 1.92e6] {
            let w = windows(rate);
            let mut all: Vec<u32> = w.iter().flat_map(|&c| channels_of(c, rate)).collect();
            let n = all.len();
            all.sort();
            all.dedup();
            assert_eq!(all.len(), n, "sin solapes");
            assert_eq!(all.len(), 206, "87,5–108,0 MHz cada 100 kHz");
            for &c in &w {
                for f in channels_of(c, rate) {
                    let off = (f as f64 * 1e3 - c as f64).abs();
                    assert!((50e3..=max_offset(rate)).contains(&off), "{rate} {c} {f}");
                }
            }
            println!("{rate}: {} ventanas", w.len());
        }
    }
}
