//! Abre los tres modos en un dispositivo real. Necesita audio, así que no corre por defecto:
//! `KINAMP_TEST_DEVICE="CABLE Input (VB-Audio Virtual Cable)" cargo test --release -p out_wasapi -- --ignored`
//! Sin la variable usa el predeterminado con silencio, y no prueba el exclusivo.
#![cfg(windows)]

use kinamp_core::{OutputRequest, StreamSpec};

#[test]
#[ignore]
fn three_modes() {
    let device = std::env::var("KINAMP_TEST_DEVICE").ok();
    let p = out_wasapi::plugin().unwrap();
    for mode in ["Compartido", "Respuesta rápida", "Exclusivo (máxima fidelidad)"] {
        if device.is_none() && mode.starts_with("Excl") {
            continue;
        }
        p.configure("mode", mode);
        let want = StreamSpec { sample_rate: 44_100, channels: 2 };
        let mut s = p.open(&OutputRequest { device: device.clone(), preferred: want, track: None, buffer_ms: 250 }).unwrap_or_else(|e| panic!("{mode}: {e}"));
        let spec = s.spec();
        let (ch, amp) = (spec.channels as usize, if device.is_some() { 0.25 } else { 0.0 });
        let w = 2.0 * std::f64::consts::PI * 1000.0 / spec.sample_rate as f64;
        let t = std::time::Instant::now();
        for b in 0..200u32 {
            let n = spec.sample_rate / 100;
            let x: Vec<f64> = (0..n).flat_map(|i| std::iter::repeat_n(amp * (w * f64::from(b * n + i)).sin(), ch)).collect();
            s.write(&x).unwrap_or_else(|e| panic!("{mode}: {e}"));
        }
        s.drain();
        let e = t.elapsed().as_secs_f64();
        println!("{mode}: {spec:?} {:?}, 2 s de audio en {e:.2} s", s.format());
        assert!((1.8..2.6).contains(&e), "{mode}: {e}");
    }
}
