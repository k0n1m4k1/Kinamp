//! Decodifica testdata/gen/chirp.wma (wmav2 128 kbit/s generado con FFmpeg desde
//! chirp.wav: barrido no periódico, 6 s estéreo 44,1 kHz) y lo compara con el original.
#![cfg(windows)]

use std::path::PathBuf;

use kinamp_core::{Decoder, InputConfig};

fn data(n: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/gen").join(n)
}

fn all(d: &mut Box<dyn Decoder>) -> Vec<f64> {
    let mut v = Vec::new();
    while d.read(&mut v).unwrap() > 0 {}
    v
}

fn wav() -> Vec<f64> {
    let b = std::fs::read(data("chirp.wav")).unwrap();
    let i = b.windows(4).position(|w| w == b"data").unwrap() + 8;
    b[i..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0).collect()
}

#[test]
fn decode_tags_and_seek() {
    let p = in_wma::plugin().unwrap();
    let path = data("chirp.wma");
    let hdr = kinamp_core::read_header(&path).unwrap();
    assert_eq!(p.probe(&path, &hdr), 100);
    let mut d = p.open(&path, &InputConfig::default()).unwrap();
    let info = d.info().clone();
    println!("{info:?}");
    assert_eq!(info.title.as_deref(), Some("Tono WMA"));
    assert_eq!(info.artist.as_deref(), Some("Kinamp"));
    assert_eq!((info.sample_rate, info.channels), (44100, 2));
    let x = all(&mut d);
    let r = wav();
    let frames = x.len() / 2;
    println!("frames: {frames} (original {})", r.len() / 2);
    // Alineación por correlación cruzada en ±4096 frames (canal L).
    let n = 44100;
    let best = (-4096i64..=4096)
        .map(|lag| {
            let c: f64 = (0..n).map(|i| {
                let j = i as i64 + 8000 + lag;
                if j < 0 || j as usize >= frames { 0.0 } else { x[j as usize * 2] * r[(i + 8000) * 2] }
            }).sum();
            (lag, c)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let lag = best.0;
    let (mut es, mut en) = (0.0, 0.0);
    for i in 8000..8000 + n {
        let j = (i as i64 + lag) as usize;
        for c in 0..2 {
            let s = r[i * 2 + c];
            es += s * s;
            en += (x[j * 2 + c] - s).powi(2);
        }
    }
    let snr = 10.0 * (es / en).log10();
    println!("desfase {lag} frames, SNR {snr:.1} dB");
    assert!(snr > 20.0, "SNR {snr}");
    assert!((frames as i64 - 264600).abs() < 4096, "frames {frames}");
    // Seek a 3,0 s: el primer bloque debe coincidir con el decodificado lineal.
    d.seek(3.0).unwrap();
    let mut v = Vec::new();
    while v.len() < 1024 && d.read(&mut v).unwrap() > 0 {}
    let k = 3 * 44100;
    let e = |off: i64| -> f64 {
        (0..512).map(|i| (v[i * 2] - x[((k as i64 + off) as usize + i) * 2]).abs()).fold(0.0, f64::max)
    };
    let (off, err) = (-2048i64..=2048).map(|o| (o, e(o))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    println!("seek 3 s: desfase {off} frames frente a lineal, error máx. {err:e}");
    assert!(off.abs() <= 2048 && err < 1e-3, "desfase {off}, error {err}");
}

/// Precisión del seek en 9 posiciones: desfase ≤ 1 bloque (2048 frames = 46 ms).
#[test]
fn seek_accuracy() {
    let p = in_wma::plugin().unwrap();
    let path = data("chirp.wma");
    let mut d = p.open(&path, &InputConfig::default()).unwrap();
    let x = all(&mut d);
    let mut exact = 0;
    let ts = [0.0, 0.5, 1.0, 1.7, 2.0, 2.5, 3.0, 3.9, 4.4];
    for t in ts {
        d.seek(t).unwrap();
        let mut v = Vec::new();
        while v.len() < 512 && d.read(&mut v).unwrap() > 0 {}
        let k = (t * 44100.0) as i64;
        let e = |off: i64| -> f64 { (0..256).map(|i| (v[i * 2] - x[((k + off) as usize + i) * 2]).abs()).fold(0.0, f64::max) };
        let (off, err) = (-4096i64..=4096).filter(|o| k + o >= 0).map(|o| (o, e(o))).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        eprintln!("seek {t}: desfase {off} frames (err {err:e})");
        assert!(off.abs() <= 2048 && err < 1e-3);
        exact += (off == 0) as usize;
    }
    eprintln!("exactos: {exact}/{}", ts.len());
}
