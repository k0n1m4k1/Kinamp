//! Prueba con hardware (ignorada por defecto): `cargo test -p out_wasapi -- --ignored --nocapture`.
//! Abre en exclusivo SOLO "CABLE Input" (VB-Audio) si existe, para no interrumpir el
//! audio real; en los demás dispositivos solo lista.
#![cfg(windows)]

use kinamp_core::{OutputRequest, StreamSpec};

#[test]
#[ignore]
fn exclusive_on_vb_cable() {
    let p = out_wasapi::plugin().unwrap();
    let devs = p.devices();
    println!("dispositivos: {devs:?}");
    for d in &devs {
        let f = out_wasapi::exclusive_formats(Some(d)).unwrap();
        println!("{d}: formatos exclusivos {f:?}");
    }
    let Some(cable) = devs.iter().find(|d| d.contains("CABLE Input")) else {
        println!("sin VB-Cable: no se abre ningún dispositivo en exclusivo");
        return;
    };
    for rate in [44100u32, 48000, 96000] {
        let req = OutputRequest { device: Some(cable.clone()), preferred: StreamSpec { sample_rate: rate, channels: 2 }, track: None, buffer_ms: 200 };
        let t = std::time::Instant::now();
        let mut s = p.open(&req).expect("abrir");
        println!("pedido {rate} Hz → abierto {:?} {:?} en {:?}", s.spec(), s.format(), t.elapsed());
        let x = vec![0.0f64; 2 * rate as usize / 2];
        let t = std::time::Instant::now();
        s.write(&x).unwrap();
        s.drain();
        println!("  0,5 s de silencio escritos y reproducidos en {:?}; reabrir a 96 kHz: {}", t.elapsed(), s.wants_reopen(StreamSpec { sample_rate: 96000, channels: 2 }));
    }
}
