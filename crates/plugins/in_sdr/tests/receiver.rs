//! Receptor completo sobre IQ sintético (u8, como el RTL2832U): calidad de audio, estéreo,
//! desénfasis, RDS, selectividad frente a adyacentes y nombres en barrido.

mod common;

use std::f64::consts::PI;
use std::time::Instant;

use common::*;
use in_sdr::fm::{FmConfig, FmDemod};
use in_sdr::scan::name_from_capture;

const FS: f64 = 2.4e6;
const OUT: f64 = 48_000.0;

fn cfg(chan_hz: f64) -> FmConfig {
    FmConfig { chan_hz, ..FmConfig::play(FS) }
}

/// Demodula en bloques USB de 16 384 B; devuelve L, R, el demodulador y ns por muestra IQ.
fn run(iq: &[u8], c: FmConfig) -> (Vec<f64>, Vec<f64>, FmDemod, f64) {
    let mut d = FmDemod::new(c);
    let mut out = Vec::new();
    let t0 = Instant::now();
    for blk in iq.chunks(16_384) {
        d.process(blk, &mut out);
    }
    let ns = t0.elapsed().as_secs_f64() * 1e9 / (iq.len() / 2) as f64;
    let l = out.iter().step_by(2).map(|&v| v as f64).collect();
    let r = out.iter().skip(1).step_by(2).map(|&v| v as f64).collect();
    (l, r, d, ns)
}

/// Ventana estable: de 0,6 s (enganche del piloto y rampa estéreo) a 0,6 s + `secs`.
fn steady(x: &[f64], secs: f64) -> &[f64] {
    let s = (0.6 * OUT) as usize;
    &x[s..(s + (secs * OUT) as usize).min(x.len())]
}

fn sin(f: f64, a: f64) -> impl Fn(f64) -> f64 {
    move |t| a * (2.0 * PI * f * t).sin()
}

#[test]
fn stereo_sinad_separation_and_pilot() {
    // L = 1 kHz al 100 %, R = silencio; ADC a −6 dBFS; 8 bits.
    let iq = iq_u8(&[Tx::stereo(sin(1000.0, 1.0), |_| 0.0, FS / 4.0)], FS, 1.8, 0.5, 0.0);
    println!("ancho     SINAD_L   separación   piloto        coste");
    for chan in [75e3, 100e3, 128e3] {
        let (l, r, d, ns) = run(&iq, cfg(chan));
        let (al, rl) = tone(steady(&l, 1.0), 1000.0, OUT);
        let (ar, _) = tone(steady(&r, 1.0), 1000.0, OUT);
        let sinad = 10.0 * (al * al / 2.0 / rl).log10();
        let sep = db(al / ar);
        println!("±{:>3.0} kHz  {sinad:6.1} dB  {sep:6.1} dB   {:.3} Hz  {ns:5.1} ns/muestra ({:.2} % de un núcleo)", chan / 1e3, d.pilot_hz(), ns * FS / 1e9 * 100.0);
        assert!(d.pilot_locked());
        assert!((d.pilot_hz() - 19_000.0).abs() < 0.1);
        // Medido 05-12-2026: ±100 kHz 62,4 / 57,5 dB; ±128 kHz 71,8 / 78,6 dB.
        if chan == 100e3 {
            assert!(sinad >= 60.0 && sep >= 55.0, "±100 kHz: SINAD {sinad}, separación {sep}");
        }
        if chan == 128e3 {
            assert!(sinad >= 69.0 && sep >= 75.0, "±128 kHz: SINAD {sinad}, separación {sep}");
        }
    }
}

#[test]
fn deemphasis_response_50us() {
    // Mono al 50 %: amplitud medida frente a 1/√(1 + (2πfτ)²) con τ = 50 µs y −3 dB de margen.
    let g = 10f64.powf(-3.0 / 20.0);
    let mut worst: f64 = 0.0;
    for f in [100.0, 1000.0, 5000.0, 10_000.0, 15_000.0] {
        let iq = iq_u8(&[Tx { pilot: 0.0, ..Tx::stereo(sin(f, 0.5), sin(f, 0.5), FS / 4.0) }], FS, 1.2, 0.5, 0.0);
        let (l, _, _, _) = run(&iq, cfg(100e3));
        let (a, _) = tone(steady(&l, 0.5), f, OUT);
        let w = 2.0 * PI * f * 50e-6;
        let expect = 0.5 * g / (1.0 + w * w).sqrt();
        let err = db(a / expect);
        println!("{f:>6.0} Hz: medido {:.4}, teórico {:.4}, error {err:+.3} dB", a, expect);
        worst = worst.max(err.abs());
    }
    assert!(worst <= 0.1, "error máximo {worst} dB");
}

fn rds_tx(offset: f64, pilot: f64, ps: &[u8; 8], pi: u16) -> Tx {
    // «Rosalía - Despechá»: artista 0..7, título 10..18 (bytes RDS 0x84 = í, 0x80 = á).
    let rt = b"Rosal\x84a - Despech\x80";
    Tx { pilot, rds_bits: rds_program(pi, 10, ps, rt, (0, 7), (10, 8)), ..Tx::stereo(sin(440.0, 0.7), sin(660.0, 0.7), offset) }
}

#[test]
fn rds_ps_radiotext_rtplus_from_iq() {
    for (pilot, label) in [(0.09, "estéreo (portadora = 3 × piloto)"), (0.0, "mono (NCO de 57 kHz + Costas)")] {
        // Ruido: CNR ≈ 30 dB en 200 kHz (σ = 0,027 por componente a 2,4 MS/s).
        let iq = iq_u8(&[rds_tx(FS / 4.0, pilot, b"LOS40   ", 0xE2C5)], FS, 4.0, 0.5, 0.027 * (2.4e6f64 / 200e3).sqrt() / 10.0);
        let (_, _, d, _) = run(&iq, cfg(100e3));
        let r = d.rds();
        let ok = r.blocks_ok as f64 / r.blocks.max(1) as f64;
        println!("{label}: PI {:04X?}, PS {:?}, RT {:?}, RT+ {:?} / {:?}, bloques {}/{} ({:.2} %)", r.pi, r.ps, r.rt, r.artist, r.title, r.blocks_ok, r.blocks, ok * 100.0);
        assert_eq!(r.pi, Some(0xE2C5));
        assert_eq!(r.ps.as_deref(), Some("LOS40"));
        assert_eq!(r.rt.as_deref(), Some("Rosalía - Despechá"));
        assert_eq!(r.live_title().as_deref(), Some("Rosalía - Despechá"));
        assert_eq!(r.artist.as_deref(), Some("Rosalía"));
        assert_eq!(r.pty, Some(10));
        assert!(ok >= 0.99, "bloques correctos {ok}");
    }
}

#[test]
fn adjacent_channel_selectivity_spain_grid() {
    // Deseada: 1 kHz estéreo (solo L) al 100 % en fs/4. Adyacente a +200 kHz (rejilla de
    // 100 kHz, separación típica entre emisoras de una misma ciudad) con audio denso al 100 %.
    let dense = |t: f64| 0.34 * ((2.0 * PI * 3100.0 * t).sin() + (2.0 * PI * 7300.0 * t).sin() + (2.0 * PI * 11_900.0 * t).sin());
    println!("adyacente (+200 kHz)   ±75 kHz   ±100 kHz   ±128 kHz   (SINAD de L, dB)");
    for (adj_db, label) in [(f64::NEG_INFINITY, "sin adyacente"), (0.0, "mismo nivel"), (10.0, "+10 dB")] {
        let mut txs = vec![Tx::stereo(sin(1000.0, 1.0), |_| 0.0, FS / 4.0)];
        let mut adc = 0.5;
        if adj_db.is_finite() {
            let a = 10f64.powf(adj_db / 20.0);
            txs.push(Tx { amp: a, ..Tx::stereo(dense, dense, FS / 4.0 + 200e3) });
            adc = 0.5 / (1.0 + a);
        }
        let iq = iq_u8(&txs, FS, 1.6, adc, 0.0);
        let mut row = Vec::new();
        for chan in [75e3, 100e3, 128e3] {
            let (l, _, _, _) = run(&iq, cfg(chan));
            let (al, rl) = tone(steady(&l, 0.9), 1000.0, OUT);
            row.push(10.0 * (al * al / 2.0 / rl).log10());
        }
        println!("{label:<20}  {:7.1}    {:7.1}    {:7.1}", row[0], row[1], row[2]);
        // Medido 05-12-2026 (±75/±100/±128): sin adyacente 46,0/62,4/71,8; mismo nivel
        // 46,0/56,4/45,8; +10 dB 45,6/48,0/5,7. Por eso el filtro por defecto es ±100 kHz.
        match adj_db {
            x if x.is_infinite() => assert!(row[1] >= 60.0 && row[2] >= 69.0, "{row:?}"),
            0.0 => assert!(row[1] >= 54.0 && row[1] > row[2], "{row:?}"),
            _ => assert!(row[1] >= 45.0 && row[2] < 20.0, "{row:?}"),
        }
    }
}

#[test]
fn names_of_several_stations_from_one_capture() {
    // Centro 98,05 MHz; emisoras en 97,7 (−350 kHz) y 98,6 MHz (+550 kHz).
    let center = 98_050_000u32;
    let txs = [rds_tx(-350e3, 0.09, b"CADENA S", 0xE211), rds_tx(550e3, 0.09, b"RNE 3   ", 0xE203)];
    let iq = iq_u8(&txs, FS, 3.0, 0.25, 0.0);
    let t0 = Instant::now();
    let v = name_from_capture(&iq, FS, center, &[97_700, 98_600]);
    println!("2 emisoras de 3 s de captura en {:.2} s", t0.elapsed().as_secs_f64());
    assert_eq!(v[0].1.ps.as_deref(), Some("CADENA S"));
    assert_eq!(v[0].1.pi, Some(0xE211));
    assert_eq!(v[1].1.ps.as_deref(), Some("RNE 3"));
}

#[test]
fn missing_device_gives_actionable_error() {
    use in_sdr::source::{OpenParams, RtlSource};
    // Índice 7: no existe en ningún equipo de prueba razonable.
    let p = OpenParams { index: 7, rate: 2_400_000, ppm: 0, center_hz: 98_000_000, gain: Some(200) };
    let e = RtlSource::open(&p).err().expect("sin dispositivo");
    println!("{e}");
    assert!(e.contains("RTL-SDR"));
    if cfg!(windows) {
        assert!(e.contains("WinUSB") || e.contains("Zadig"), "{e}");
    }
}
