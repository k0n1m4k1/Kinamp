//! Ogg Opus frente a la referencia libopus.
//!
//! Fixtures (testdata/gen, generados con FFmpeg + libopus):
//! - `tone.opus` estéreo 128 kbit/s, `tone_mono.opus` mono 64 kbit/s (6 s, desde tone.wav);
//! - `tone_odd.opus` 1,2345 s (59 256 frames, no múltiplo de 960 = 20 ms);
//! - `tone_gain.opus` = tone_mono.opus con output gain −6 dB (−1536 en Q7.8) en OpusHead;
//! - `clicks.opus` 4 s estéreo de clics y ráfagas de ruido (transitorios CELT);
//! - `chirp.opus` barrido de chirp.wav, 96 kbit/s;
//! - `tone51.opus` 5.1 (familia 1), senos con `join` de FFmpeg; el PCM que recibe el
//!   codificador (medido) lleva 330/440/220/60/660/880 Hz en FL FR FC LFE BL BR.
//!
//! Referencias `<f>.libopus.f32`: `ffmpeg -c:a libopus -i <f> -f f32le` (pre-skip y
//! padding final ya recortados por FFmpeg).
//!
//! `chirp.opus` y `tone51.opus` también en debug: opus-decoder 0.1.1 entraba en pánico
//! con overflow-checks en `celt/vq.rs:118` (`1u8 << i` con i ≥ 8); corregido en el
//! parche vendorizado (`third_party/opus-decoder/KINAMP_PATCHES.md`).

use std::path::PathBuf;

use kinamp_core::{Decoder, InputConfig};

fn data(n: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/gen").join(n)
}

fn open(n: &str) -> Box<dyn Decoder> {
    let p = in_ogg::plugin();
    let path = data(n);
    let hdr = kinamp_core::read_header(&path).unwrap();
    assert_eq!(p.probe(&path, &hdr), 100, "{n}");
    p.open(&path, &InputConfig::default()).unwrap()
}

fn all(d: &mut Box<dyn Decoder>) -> Vec<f64> {
    let mut v = Vec::new();
    while d.read(&mut v).unwrap() > 0 {}
    v
}

fn reference(n: &str) -> Vec<f64> {
    let b = std::fs::read(data(&format!("{n}.libopus.f32"))).unwrap();
    b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c) as f64).collect()
}

fn rms(x: &[f64]) -> f64 {
    (x.iter().map(|s| s * s).sum::<f64>() / x.len() as f64).sqrt()
}

fn db(x: f64) -> f64 {
    20.0 * x.log10()
}

/// (diferencia máxima, RMS del error en dBFS) de `x` frente a `r`.
fn err(x: &[f64], r: &[f64]) -> (f64, f64) {
    let max = x.iter().zip(r).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    let e: f64 = x.iter().zip(r).map(|(a, b)| (a - b).powi(2)).sum();
    (max, 10.0 * (e / r.len() as f64).max(1e-30).log10())
}

/// Cotas de la decodificación completa frente a libopus. opus-decoder entrega i16:
/// 1 LSB = 2⁻¹⁵ = 3,05e-5 y su error de cuantización (±½ LSB uniforme) tiene RMS
/// 2⁻¹⁵/√12 = 8,8e-6 → −101,1 dBFS. Cota: 4 LSB de pico y −95 dBFS RMS.
const MAX_ABS: f64 = 4.0 / 32768.0;
const MAX_ERR_DBFS: f64 = -95.0;

/// Decodifica entero y compara con libopus: nº de frames exacto y error.
fn check(n: &str, ch: usize, frames: usize) -> Vec<f64> {
    let mut d = open(n);
    let info = d.info().clone();
    assert_eq!(info.codec, "Opus");
    assert_eq!((info.sample_rate, info.channels as usize), (48_000, ch));
    assert_eq!(info.duration, Some(frames as f64 / 48_000.0), "{n}");
    let x = all(&mut d);
    let r = reference(n);
    assert_eq!(r.len(), frames * ch, "{n}: referencia");
    assert_eq!(x.len(), frames * ch, "{n}: frames {} vs {frames}", x.len() / ch);
    let (max, e) = err(&x, &r);
    println!(
        "{n}: frames={} max|Δ|={max:.3e} ({:.1} LSB) error RMS={e:.1} dBFS, RMS={:.3} dBFS (libopus {:.3})",
        x.len() / ch,
        max * 32768.0,
        db(rms(&x)),
        db(rms(&r))
    );
    x
}

fn assert_close(n: &str, x: &[f64], r: &[f64]) {
    let (max, e) = err(x, r);
    assert!(max < MAX_ABS && e < MAX_ERR_DBFS, "{n}: max={max} err={e}");
}

#[test]
fn opus_estereo_mono_impar_transitorios() {
    for (n, ch, frames) in [("tone.opus", 2, 288_000), ("tone_mono.opus", 1, 288_000), ("tone_odd.opus", 2, 59_256), ("clicks.opus", 2, 192_000)] {
        let x = check(n, ch, frames);
        assert_close(n, &x, &reference(n));
    }
    // Nivel frente al WAV original (44,1 kHz s16 estéreo, mismo contenido).
    let st = all(&mut open("tone.opus"));
    let b = std::fs::read(data("tone.wav")).unwrap();
    let i = b.windows(4).position(|w| w == b"data").unwrap() + 8;
    let w: Vec<f64> = b[i..].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f64 / 32768.0).collect();
    let dif = db(rms(&st)) - db(rms(&w));
    println!("RMS tone.opus {:.3} dBFS, tone.wav {:.3} dBFS, Δ={dif:+.3} dB", db(rms(&st)), db(rms(&w)));
    assert!(dif.abs() < 0.1, "{dif}");
}

#[test]
fn opus_barrido() {
    let x = check("chirp.opus", 2, 288_000);
    assert_close("chirp.opus", &x, &reference("chirp.opus"));
}

#[test]
fn opus_51_orden_wave() {
    let x = check("tone51.opus", 6, 96_000);
    let r = reference("tone51.opus");
    // Frecuencia por cruces por cero ascendentes en 1 s centrado: FL FR FC LFE BL BR.
    let want = [330.0, 440.0, 220.0, 60.0, 660.0, 880.0];
    for (c, f) in want.iter().enumerate() {
        let ch = |v: &[f64], a: usize, b: usize| (a..b).map(|i| v[i * 6 + c]).collect::<Vec<f64>>();
        let s = ch(&x, 24_000, 72_000);
        let z = s.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
        let (max, e) = err(&ch(&x, 0, 96_000), &ch(&r, 0, 96_000));
        let (max_t, e_t) = err(&ch(&x, 12_000, 96_000), &ch(&r, 12_000, 96_000));
        println!(
            "canal {c}: {z} cruces/s (esperado {f}); vs libopus max|Δ|={max:.3e} RMS={e:.1} dBFS; desde 0,25 s max|Δ|={max_t:.3e} RMS={e_t:.1} dBFS"
        );
        assert!((z - f).abs() <= 2.0, "canal {c}: {z} vs {f}");
        if c == 3 {
            // LFE (stream mono codificado en modo LFE): los decodificadores conformes no
            // coinciden entre sí. Medido frente a libopus: opus-decoder pico 3,7e-2 (los
            // primeros ≈ 200 ms) y 2,4e-4 desde 0,25 s; el decodificador nativo de FFmpeg,
            // 1,1e-2 y 2,4e-3. Se acota en ese orden sin ocultarlo.
            assert!(max < 0.05 && max_t < 1e-3, "LFE: {max} / {max_t}");
        } else {
            assert!(max < MAX_ABS && e < MAX_ERR_DBFS, "canal {c}: max={max} err={e}");
        }
    }
}

#[test]
fn opus_output_gain() {
    let base = all(&mut open("tone_mono.opus"));
    let g = check("tone_gain.opus", 1, 288_000);
    assert_close("tone_gain.opus", &g, &reference("tone_gain.opus"));
    let ratio = rms(&g) / rms(&base);
    let want = 10f64.powf(-1536.0 / 256.0 / 20.0);
    println!("ganancia: {ratio:.7} (esperado {want:.7}, {:+.5} dB)", db(ratio));
    assert!((ratio - want).abs() < 1e-6, "{ratio}");
}

/// Seek a varias posiciones (desordenadas) y compara 100 ms con la referencia.
fn seek_check(n: &str, ch: usize) {
    let r = reference(n);
    let total = r.len() / ch;
    let mut d = open(n);
    let mut worst = (0.0f64, f64::NEG_INFINITY);
    for &s in &[2.345_678, 0.0, 0.000_5, 0.25, 1.0, 0.8, 1.2, 3.999, 5.9, 0.07, 99.0] {
        let got = d.seek(s).unwrap();
        let pos = ((s * 48_000.0).round() as usize).min(total);
        assert_eq!(got, pos as f64 / 48_000.0, "{n} @ {s}");
        let mut x = Vec::new();
        while x.len() < 4_800 * ch && d.read(&mut x).unwrap() > 0 {}
        let m = (x.len() / ch).min(4_800);
        assert_eq!(m, 4_800.min(total - pos), "{n} @ {s}: frames tras seek");
        if m == 0 {
            continue;
        }
        let (max, e) = err(&x[..m * ch], &r[pos * ch..(pos + m) * ch]);
        println!("{n} seek {s} s → frame {pos}: max|Δ|={max:.3e} error RMS={e:.1} dBFS");
        // Tras el pre-roll queda el residuo de convergencia de CELT (ver opus::PREROLL).
        assert!(max < 1e-3 && e < -85.0, "{n} @ {s}: max={max} err={e}");
        worst = (worst.0.max(max), worst.1.max(e));
    }
    println!("{n}: peor seek max|Δ|={:.3e} error RMS={:.1} dBFS", worst.0, worst.1);
}

#[test]
fn opus_seek_exacto() {
    for (n, ch) in [("tone.opus", 2), ("tone_odd.opus", 2), ("tone_mono.opus", 1), ("clicks.opus", 2)] {
        seek_check(n, ch);
    }
}

#[test]
fn opus_seek_barrido() {
    seek_check("chirp.opus", 2);
}
