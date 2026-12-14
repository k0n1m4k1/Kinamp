use super::*;
use std::path::PathBuf;

/// Reloj Paula PAL (Hz) usado para la frecuencia esperada.
const PAL_CLOCK: f64 = 7_093_789.2;

/// ProTracker 4 canales "M.K.": 1 patrón de 64 filas, C-2 (period 428) en canal 0 con
/// la muestra 1 = un ciclo senoidal de 32 muestras en loop completo, volumen 64.
fn build_mod() -> Vec<u8> {
    let mut f = Vec::with_capacity(1084 + 1024 + 32);
    let mut title = [0u8; 20];
    title[..9].copy_from_slice(b"KinampTst");
    f.extend_from_slice(&title);
    for i in 0..31 {
        let mut h = [0u8; 30];
        if i == 0 {
            h[..4].copy_from_slice(b"sine");
            h[22..24].copy_from_slice(&16u16.to_be_bytes()); // longitud en palabras = 32 B
            h[24] = 0; // finetune
            h[25] = 64; // volumen
            h[26..28].copy_from_slice(&0u16.to_be_bytes()); // loop start
            h[28..30].copy_from_slice(&16u16.to_be_bytes()); // loop length (palabras)
        } else {
            h[29] = 1; // loop length = 1 palabra: convención PT para "sin loop"
        }
        f.extend_from_slice(&h);
    }
    f.push(1); // longitud de canción
    f.push(127); // byte de restart (PT)
    let orders = [0u8; 128];
    f.extend_from_slice(&orders);
    f.extend_from_slice(b"M.K.");
    assert_eq!(f.len(), 1084);
    let mut pat = [0u8; 64 * 4 * 4];
    // Fila 0, canal 0: muestra 1, period 428 (0x1AC), sin efecto.
    let period: u16 = 428;
    let smp: u8 = 1;
    pat[0] = (smp & 0xF0) | ((period >> 8) as u8 & 0x0F);
    pat[1] = (period & 0xFF) as u8;
    pat[2] = (smp & 0x0F) << 4;
    pat[3] = 0;
    f.extend_from_slice(&pat);
    for k in 0..32 {
        let v = (100.0 * (2.0 * std::f64::consts::PI * k as f64 / 32.0).sin()).round() as i8;
        f.push(v as u8);
    }
    f
}

fn write_tmp(name: &str, data: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join("kinamp_in_mod_tests");
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    fs::write(&p, data).unwrap();
    p
}

fn render_all(d: &mut dyn Decoder) -> Vec<f64> {
    let mut out = Vec::new();
    while d.read(&mut out).unwrap() > 0 {}
    out
}

/// Frecuencia por cruces ascendentes por cero con interpolación lineal.
fn zero_cross_freq(x: &[f64], sr: f64) -> f64 {
    let mut t = Vec::new();
    for i in 1..x.len() {
        if x[i - 1] < 0.0 && x[i] >= 0.0 {
            t.push((i - 1) as f64 + x[i - 1] / (x[i - 1] - x[i]));
        }
    }
    (t.len() - 1) as f64 * sr / (t[t.len() - 1] - t[0])
}

#[test]
fn detect_and_probe() {
    let m = build_mod();
    assert_eq!(detect(&m), Some(Format::Mod));
    let p = write_tmp("probe.bin", &m);
    assert_eq!(ModPlugin.probe(&p, &m[..64]), 80); // sin extensión conocida: magic en 1080
    let p = write_tmp("probe.mod", &m);
    assert_eq!(ModPlugin.probe(&p, &m[..64]), 100);
    let mut xm = b"Extended Module: x".to_vec();
    xm.resize(64, 0);
    assert_eq!(ModPlugin.probe(Path::new("a.bin"), &xm), 100);
    let mut s3m = vec![0u8; 64];
    s3m[44..48].copy_from_slice(b"SCRM");
    assert_eq!(detect(&s3m), Some(Format::S3m));
    assert_eq!(ModPlugin.probe(Path::new("a.bin"), &s3m), 100);
    assert_eq!(ModPlugin.probe(Path::new("a.it"), b"IMPMxxxx"), 100);
    assert_eq!(ModPlugin.probe(Path::new("nope.mp3"), b"ID3"), 0);
    assert!(
        is_mod_tag(b"12CH") && is_mod_tag(b"6CHN") && is_mod_tag(b"TDZ3") && !is_mod_tag(b"ABCD")
    );
}

#[test]
fn mod_pitch_duration_title() {
    let path = write_tmp("sine.mod", &build_mod());
    let cfg = InputConfig {
        soundfont: None,
        synth_rate: 48_000,
    };
    let mut d = ModPlugin.open(&path, &cfg).unwrap();
    let sr = f64::from(d.spec().sample_rate);
    let info = d.info().clone();
    let pcm = render_all(d.as_mut());
    let frames = pcm.len() / 2;
    let rendered = frames as f64 / sr;
    let left: Vec<f64> = pcm.as_chunks::<2>().0.iter().map(|f| f[0]).collect();
    let right: Vec<f64> = pcm.as_chunks::<2>().0.iter().map(|f| f[1]).collect();
    let seg = &left[(1.0 * sr) as usize..(5.0 * sr) as usize];
    let f0 = zero_cross_freq(seg, sr);
    let expected = PAL_CLOCK / (2.0 * 428.0) / 32.0;
    let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
    let peak = pcm.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    println!(
        "MOD: título = {:?}, codec = {}, f0 medida = {f0:.3} Hz, esperada = {expected:.3} Hz (error {:+.3} %), \
         duración info = {:.4} s, renderizada = {rendered:.4} s (esperada 7,68 s), pico = {:.1} dBFS, \
         RMS L = {:.1} dBFS, RMS R = {:.1} dBFS",
        info.title,
        info.codec,
        (f0 / expected - 1.0) * 100.0,
        info.duration.unwrap(),
        20.0 * peak.log10(),
        20.0 * rms(seg).max(1e-12).log10(),
        20.0 * rms(&right[(1.0 * sr) as usize..(5.0 * sr) as usize])
            .max(1e-12)
            .log10(),
    );
    assert_eq!(info.codec, "MOD");
    assert_eq!(info.title.as_deref(), Some("KinampTst"));
    assert!(
        (f0 / expected - 1.0).abs() < 0.01,
        "f0 = {f0}, esperada {expected}"
    );
    // Retuning de xmrs (ver doc del crate): C-2 → period 424. Si esto falla, upstream ha
    // cambiado la afinación: revisar la nota de fidelidad.
    let xmrs_model = PAL_CLOCK / (2.0 * 424.0) / 32.0;
    println!(
        "MOD: modelo xmrs (period 424) = {xmrs_model:.3} Hz, error {:+.3} %",
        (f0 / xmrs_model - 1.0) * 100.0
    );
    assert!((f0 / xmrs_model - 1.0).abs() < 0.001);
    assert!((info.duration.unwrap() / 7.68 - 1.0).abs() < 0.02);
    assert!(
        (rendered / 7.68 - 1.0).abs() < 0.02,
        "renderizado {rendered} s"
    );
}

#[test]
fn mod_seek() {
    let path = write_tmp("seek.mod", &build_mod());
    let cfg = InputConfig {
        soundfont: None,
        synth_rate: 0,
    };
    let mut d = ModPlugin.open(&path, &cfg).unwrap();
    assert_eq!(d.spec().sample_rate, 48_000);
    let pos = d.seek(3.0).unwrap();
    let rest = render_all(d.as_mut()).len() as f64 / 2.0 / 48_000.0;
    println!(
        "seek(3.0) → {pos:.4} s; quedan {rest:.4} s (esperado ≈ {:.4} s)",
        7.68 - pos
    );
    assert!((pos - 3.0).abs() < 1.0 / 48_000.0, "pos = {pos}");
    assert!((rest - (7.68 - pos)).abs() < 0.05);
    // Seek tras el fin: debe volver a sonar.
    let pos = d.seek(1.0).unwrap();
    assert!((pos - 1.0).abs() < 1.0 / 48_000.0, "pos = {pos}");
    let rest = render_all(d.as_mut()).len() as f64 / 2.0 / 48_000.0;
    println!("seek(1.0) tras fin → {pos:.4} s; quedan {rest:.4} s");
    assert!((rest - (7.68 - pos)).abs() < 0.05);
}

#[test]
fn garbage_is_error() {
    let p = write_tmp("junk.xm", b"Extended Module: but truncated");
    assert!(ModPlugin.open(&p, &InputConfig::default()).is_err());
    let p = write_tmp("junk.bin", b"hello");
    assert!(ModPlugin.open(&p, &InputConfig::default()).is_err());
}

#[test]
fn decoder_is_send() {
    fn is_send<T: Send>() {}
    is_send::<ModDecoder>();
}
