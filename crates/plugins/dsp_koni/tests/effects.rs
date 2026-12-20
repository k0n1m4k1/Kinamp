//! Tests de comportamiento de los 8 módulos a través de la API pública del plugin.

mod common;

use std::time::Instant;

use common::*;
use dsp_koni::util::{halfband_mag, kaiser_halfband};

#[test]
fn plugin_lists_all_modules() {
    let p = dsp_koni::plugin();
    assert_eq!(p.id(), "dsp_koni");
    assert_eq!(p.name(), "Efectos de sonido");
    let ids: Vec<_> = p.modules().iter().map(|m| m.id).collect();
    assert_eq!(ids, MODULES);
    for m in p.modules() {
        assert!(p.create(m.id).is_some());
        for s in &m.settings {
            // Todo ajuste declarado debe aceptarse por set() con su valor por defecto.
            let mut e = p.create(m.id).unwrap();
            e.set(s.key, &s.default);
        }
    }
    assert!(p.create("nope").is_none());
}

/// Cantidad 0 → salida = entrada (retrasada `latency_frames`) bit a bit, con 1, 2 y 6 canales,
/// tanto desde el principio como tras bajar la cantidad en rampa.
#[test]
fn amount_zero_is_bit_exact() {
    let fs = 48000;
    for id in MODULES.into_iter().filter(|m| *m != "media") {
        for ch in [1usize, 2, 6] {
            let x = noise(fs as usize * ch, 0.9, 7 + ch as u64);
            // a) desde el principio
            let mut e = make(id, fs, ch, zero_params(id));
            let lat = e.latency_frames() as usize * ch;
            let y = run(e.as_mut(), &x, ch, 480);
            assert_eq!(y.len(), x.len());
            for i in 0..y.len() {
                let want = if i < lat { 0.0 } else { x[i - lat] };
                assert_eq!(y[i].to_bits(), want.to_bits(), "{id} ch={ch} i={i}");
            }
            // b) activo y luego cantidad 0 (rampa de 20 ms; el compresor recupera con su release)
            let mut e = make(id, fs, ch, active_params(id));
            run(e.as_mut(), &x, ch, 480);
            for (k, v) in zero_params(id) {
                e.set(k, v);
            }
            let settle = if id == "compressor" { 5 } else { 1 };
            for _ in 0..settle {
                run(e.as_mut(), &x, ch, 480);
            }
            let lat = e.latency_frames() as usize * ch;
            let y = run(e.as_mut(), &x, ch, 480);
            for i in lat..y.len() {
                assert_eq!(y[i].to_bits(), x[i - lat].to_bits(), "{id} ch={ch} tras rampa i={i}");
            }
        }
    }
}

#[test]
fn arbitrary_channels_and_blocks() {
    for id in MODULES {
        for ch in [1usize, 2, 3, 6, 8] {
            let mut e = make(id, 44100, ch, active_params(id));
            let x = noise(4410 * ch, 0.8, 3);
            let mut out = Vec::new();
            let mut i = 0;
            for blk in [1usize, 7, 480, 1, 64, 1000].iter().cycle() {
                if i >= x.len() {
                    break;
                }
                let end = (i + blk * ch).min(x.len());
                e.process(&x[i..end], &mut out);
                i = end;
            }
            assert_eq!(out.len(), x.len(), "{id} ch={ch}");
            assert!(out.iter().all(|v| v.is_finite()), "{id} ch={ch}");
            let n = out.len();
            e.tail(&mut out);
            assert_eq!((out.len() - n) % ch, 0, "{id} ch={ch} cola no múltiplo de canales");
            assert!(out.iter().all(|v| v.is_finite()));
            // Bloque vacío y prepare(0 canales) no deben fallar.
            e.process(&[], &mut out);
            e.prepare(44100, 0);
            e.process(&[0.5; 3], &mut out);
        }
    }
}

/// `reset()` deja el estado como recién preparado: misma salida bit a bit que una instancia nueva.
#[test]
fn reset_equals_fresh() {
    let fs = 48000;
    for id in MODULES {
        for ch in [1usize, 2, 6] {
            let x1 = noise(fs as usize / 2 * ch, 0.7, 11);
            let x2 = noise(fs as usize / 2 * ch, 0.7, 12);
            let mut a = make(id, fs, ch, active_params(id));
            run(a.as_mut(), &x1[..x1.len() / 2], ch, 256);
            // Cambio en curso (rampa a medias) en el momento del reset.
            for (k, v) in zero_params(id) {
                a.set(k, v);
            }
            for (k, v) in active_params(id) {
                a.set(k, v);
            }
            run(a.as_mut(), &x1[x1.len() / 2..x1.len() / 2 + 100 * ch], ch, 256);
            a.reset();
            let ya = run(a.as_mut(), &x2, ch, 256);
            let mut b = make(id, fs, ch, active_params(id));
            let yb = run(b.as_mut(), &x2, ch, 256);
            assert!(ya.iter().zip(&yb).all(|(p, q)| p.to_bits() == q.to_bits()), "{id} ch={ch}");
        }
    }
}

/// Cambios bruscos de cada parámetro: el mayor salto entre muestras consecutivas no supera en más
/// de 6 dB al mayor salto de los regímenes estables antes y después del cambio.
#[test]
fn parameter_changes_are_smooth() {
    let fs = 48000u32;
    let ch = 2;
    // (módulo, ajustes base, clave, valor A, valor B)
    type SmoothCase = (&'static str, &'static [(&'static str, &'static str)], &'static str, &'static str, &'static str);
    let cases: &[SmoothCase] = &[
        ("crossfeed", &[], "level", "1", "15"),
        ("crossfeed", &[], "fc", "300", "2000"),
        ("crossfeed", &[], "mix", "0", "1"),
        ("width", &[], "amount", "0", "1"),
        ("compressor", &[], "threshold", "0", "-60"),
        ("compressor", &[("threshold", "-40")], "ratio", "1", "20"),
        ("compressor", &[("threshold", "-40")], "knee", "0", "12"),
        ("compressor", &[("threshold", "-40")], "attack", "100", "0.1"),
        ("compressor", &[("threshold", "-40")], "release", "2000", "10"),
        ("compressor", &[("auto_makeup", "false")], "makeup", "0", "24"),
        ("compressor", &[("threshold", "-40"), ("makeup", "0")], "auto_makeup", "false", "true"),
        ("compressor", &[], "lookahead", "0", "10"),
        ("leveler", &[], "target", "-30", "-10"),
        ("leveler", &[], "strength", "0", "1"),
        ("reverb", &[], "space", "Habitación", "Catedral"),
        ("reverb", &[], "predelay", "0", "100"),
        ("reverb", &[], "size", "0", "1"),
        ("reverb", &[], "damping", "500", "16000"),
        ("reverb", &[], "width", "0", "1"),
        ("reverb", &[], "mix", "0", "1"),
        ("bass", &[], "fc", "60", "160"),
        ("bass", &[], "amount", "0", "1"),
        ("exciter", &[], "fx", "2000", "8000"),
        ("exciter", &[], "amount", "0", "1"),
        ("media", &[("noise", "0")], "type", "Casete", "Vinilo"),
        ("media", &[("noise", "0")], "type", "Vinilo", "Cinta de bobina"),
        ("media", &[("noise", "0")], "age", "0", "1"),
        ("media", &[("noise", "0")], "wow", "0", "1"),
        ("media", &[("noise", "0")], "drive", "0", "1"),
        ("media", &[], "noise", "0", "1"),
    ];
    let warm = (fs as f64 * 1.5) as usize;
    let meas = (fs as f64 * 0.5) as usize;
    let x = tones(fs as f64, warm + meas, ch, &[(0.3, 70.0), (0.2, 1000.0)], 0.7);
    let (xw, xm) = x.split_at(warm * ch);
    println!("{:<11} {:<12} {:>10} {:>10} {:>10} {:>7}", "módulo", "parámetro", "ref_ini", "ref_fin", "cambio", "dB");
    for &(id, base, key, a, b) in cases {
        for (from, to) in [(a, b), (b, a)] {
            let steady = |v: &str| {
                let mut p: Vec<(&str, &str)> = base.to_vec();
                p.push((key, v));
                let mut e = make(id, fs, ch, &p);
                run(e.as_mut(), xw, ch, 512);
                max_step(&run(e.as_mut(), xm, ch, 512), ch)
            };
            let (r0, r1) = (steady(from), steady(to));
            let mut p: Vec<(&str, &str)> = base.to_vec();
            p.push((key, from));
            let mut e = make(id, fs, ch, &p);
            run(e.as_mut(), xw, ch, 512);
            e.set(key, to);
            let d = max_step(&run(e.as_mut(), xm, ch, 512), ch);
            let reference = r0.max(r1);
            let rel = db(d / reference);
            println!("{id:<11} {key:<5}{from:>4}→{to:<4} {r0:>10.5} {r1:>10.5} {d:>10.5} {rel:>+7.2}");
            // El compresor, de umbral 0 a −60 dB, sube el makeup automático 30 dB (3/4 de la
            // reducción): el salto rampado llega a ≈ +7 dB sobre el estacionario.
            let tol = if id == "compressor" && key == "threshold" { 8.0 } else { 6.0 };
            assert!(rel <= tol, "{id}.{key} {from}→{to}: salto {d} vs ref {reference} ({rel:+.2} dB)");
        }
    }
}

/// Respuesta en la frecuencia nominal de cada módulo a 44,1/48/96/192 kHz: dispersión ≤ 1 dB (±0,5 dB).
#[test]
fn response_independent_of_sample_rate() {
    let rates = [44100u32, 48000, 96000, 192000];
    // (módulo, ajustes, tonos de entrada (amp, f) en L, ídem R, medir (canal, f))
    type Case = (&'static str, &'static [(&'static str, &'static str)], &'static [(f64, f64)], &'static [(f64, f64)], &'static [(usize, f64)]);
    let cases: &[Case] = &[
        ("crossfeed", &[("fc", "700"), ("level", "4.5")], &[(0.5, 700.0)], &[], &[(0, 700.0), (1, 700.0)]),
        ("width", &[("amount", "1")], &[(0.5, 1000.0)], &[(0.25, 1500.0)], &[(0, 1000.0), (1, 1000.0)]),
        ("compressor", &[("threshold", "-20"), ("ratio", "4"), ("knee", "0"), ("auto_makeup", "false")], &[(0.5, 1000.0)], &[(0.5, 1000.0)], &[(0, 1000.0)]),
        ("leveler", &[("target", "-20")], &[(0.02, 1000.0)], &[(0.02, 1000.0)], &[(0, 1000.0)]),
        ("bass", &[("fc", "100"), ("amount", "1")], &[(0.5, 50.0)], &[(0.5, 50.0)], &[(0, 100.0)]),
        ("exciter", &[("fx", "2000"), ("amount", "1")], &[(0.3, 3000.0)], &[(0.3, 3000.0)], &[(0, 9000.0)]),
        ("media", &[("noise", "0"), ("wow", "0"), ("age", "1")], &[(0.1, 100.0), (0.1, 1000.0)], &[(0.1, 1000.0)], &[(0, 100.0), (0, 1000.0), (1, 1000.0)]),
    ];
    for &(id, params, l, r, meas) in cases {
        let mut res: Vec<Vec<f64>> = Vec::new();
        for &fs in &rates {
            let f = fs as f64;
            let frames = (f * 2.5) as usize;
            let xl = tones(f, frames, 1, l, 0.0);
            let xr = if r.is_empty() { vec![0.0; frames] } else { tones(f, frames, 1, r, 0.0) };
            let x: Vec<f64> = xl.iter().zip(&xr).flat_map(|(&a, &b)| [a, b]).collect();
            let mut e = make(id, fs, 2, params);
            let y = run(e.as_mut(), &x, 2, 1024);
            let skip = (f * 1.5) as usize;
            res.push(meas.iter().map(|&(c, fq)| db(amp_at(&channel(&y, 2, c)[skip..], f, fq))).collect());
        }
        for (k, &(c, fq)) in meas.iter().enumerate() {
            let v: Vec<f64> = res.iter().map(|r| r[k]).collect();
            let spread = v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min);
            println!("{id:<10} canal {c} @{fq:>6} Hz: {} → dispersión {spread:.3} dB", v.iter().map(|d| format!("{d:+.3}")).collect::<Vec<_>>().join(" / "));
            assert!(spread <= 1.0, "{id} canal {c} @{fq}: {v:?}");
        }
    }
    // Reverb: nivel de la cola para 40 tonos (100 Hz–4 kHz) y pendiente de caída de la respuesta al impulso.
    let mut lv = Vec::new();
    let mut slope = Vec::new();
    for &fs in &rates {
        let f = fs as f64;
        let comps: Vec<(f64, f64)> = (0..40).map(|k| (0.02, 100.0 * 40f64.powf(k as f64 / 39.0))).collect();
        let frames = (f * 6.0) as usize;
        let x = tones(f, frames, 2, &comps, 0.0);
        let mut e = make("reverb", fs, 2, &[("mix", "1"), ("size", "0.5")]);
        let y = run(e.as_mut(), &x, 2, 1024);
        let l = channel(&y, 2, 0);
        let tail = &l[(f * 3.0) as usize..];
        lv.push(db((tail.iter().map(|v| v * v).sum::<f64>() / tail.len() as f64).sqrt()));
        // Respuesta al impulso: energía en ventanas de 10 ms entre 0,1 s y 0,6 s → dB/s.
        let mut e = make("reverb", fs, 2, &[("mix", "1"), ("size", "0.5")]);
        let mut imp = vec![0.0; (f * 1.0) as usize * 2];
        imp[0] = 1.0;
        imp[1] = 1.0;
        let h = channel(&run(e.as_mut(), &imp, 2, 1024), 2, 0);
        let w = (f * 0.01) as usize;
        let en = |t: f64| {
            let s = (t * f) as usize;
            10.0 * (h[s..s + w].iter().map(|v| v * v).sum::<f64>() / w as f64).log10()
        };
        slope.push((en(0.6) - en(0.1)) / 0.5);
    }
    let spread = |v: &[f64]| v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min);
    println!("reverb     nivel cola 40 tonos (dB): {:?} → dispersión {:.3} dB", lv.iter().map(|d| format!("{d:+.3}")).collect::<Vec<_>>(), spread(&lv));
    println!("reverb     caída IR (dB/s): {:?}", slope.iter().map(|d| format!("{d:.2}")).collect::<Vec<_>>());
    assert!(spread(&lv) <= 1.0, "{lv:?}");
    let mean = slope.iter().sum::<f64>() / 4.0;
    assert!(slope.iter().all(|s| ((s - mean) / mean).abs() < 0.10), "{slope:?}");
}

/// 0,5 s de ruido y 60 s de silencio: el tiempo por bloque no crece y no sale ningún subnormal.
#[test]
fn no_denormal_slowdown_after_60s_silence() {
    let fs = 48000u32;
    let ch = 2;
    let blk = 512;
    for id in MODULES {
        let mut e = make(id, fs, ch, active_params(id));
        let burst = noise(fs as usize / 2 * ch, 0.9, 5);
        run(e.as_mut(), &burst, ch, blk);
        let zeros = vec![0.0; blk * ch];
        let mut out = Vec::with_capacity(blk * ch);
        let nblk = 60 * fs as usize / blk;
        let mut times = Vec::with_capacity(nblk);
        let mut subnormals = 0usize;
        for _ in 0..nblk {
            out.clear();
            let t = Instant::now();
            e.process(&zeros, &mut out);
            times.push(t.elapsed().as_nanos() as f64);
            subnormals += out.iter().filter(|v| v.is_subnormal()).count();
        }
        let per = 2 * fs as usize / blk; // bloques en 2 s
        let med = |s: &[f64]| {
            let mut v = s.to_vec();
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let (first, last) = (med(&times[per..2 * per]), med(&times[nblk - per..]));
        println!("{id:<10} ns/bloque de 512: s1–3 {first:>8.0}  s58–60 {last:>8.0}  razón {:.2}  subnormales {subnormals}", last / first);
        assert_eq!(subnormals, 0, "{id}");
        // Un paso a subnormales cuesta ×10–100; el ruido de planificación con los demás tests
        // en paralelo llega a ×1,4 (medido). ×4 separa ambos sin falsos positivos.
        assert!(last <= 4.0 * first + 2000.0, "{id}: {first} → {last} ns");
    }
}

#[test]
fn width_peak_bounded() {
    let fs = 48000u32;
    let mut e = make("width", fs, 2, &[("amount", "1")]);
    // L = 1, R = 0 sostenido (pico del peor caso de una entrada a 0 dBFS).
    let x: Vec<f64> = (0..fs as usize).flat_map(|_| [1.0, 0.0]).collect();
    let y = run(e.as_mut(), &x, 2, 512);
    let peak = y.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let settled = y[y.len() - 2..].to_vec();
    println!("width a=1, L=1 R=0: pico {peak:.6} ({:+.2} dBFS); final L={:.4} R={:.4}", db(peak), settled[0], settled[1]);
    // Normalizado por energía (no por pico): puede pasar de 0 dBFS hasta +6 dB; el limitador
    // final de la cadena (kinamp-engine) lo deja bajo el techo.
    assert!(peak <= 2.0, "pico {peak}");
    // Entradas extremas aleatorias (±1 por canal) y mono a fondo de escala.
    for (seed, mono) in [(1u64, false), (2, true)] {
        let mut e = make("width", fs, 2, &[("amount", "1")]);
        let n = noise(fs as usize * 2, 1.0, seed);
        let x: Vec<f64> = if mono { n.iter().flat_map(|&v| [v.signum(), v.signum()]).collect() } else { n.iter().map(|v| v.signum()).collect() };
        let y = run(e.as_mut(), &x, 2, 512);
        let peak = y.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        println!("width a=1, ±1 aleatorio (mono={mono}): pico {peak:.6}");
        assert!(peak <= 2.0, "pico {peak}");
    }
}

#[test]
fn compressor_static_curve_latency_and_tail() {
    let fs = 48000u32;
    let mut e = make("compressor", fs, 2, &[("threshold", "-20"), ("ratio", "4"), ("knee", "0"), ("auto_makeup", "false"), ("lookahead", "5")]);
    assert_eq!(e.latency_frames(), 240);
    let x = tones(fs as f64, fs as usize * 2, 2, &[(0.5, 1000.0)], 0.0);
    let y = run(e.as_mut(), &x, 2, 512);
    let a = amp_at(&channel(&y, 2, 0)[fs as usize..], fs as f64, 1000.0);
    // Entrada −6,02 dBFS, 13,98 dB sobre el umbral → reducción 13,98·(1−1/4) = 10,49 dB → −16,51 dBFS.
    let want = -6.0206 - 13.9794 * 0.75;
    println!("compresor: salida {:+.3} dBFS (calculado {want:+.3})", db(a));
    assert!((db(a) - want).abs() < 0.3);
    // Impulso con R = 1: aparece exactamente en la trama `latency`, y la cola entrega lo retenido.
    let mut e = make("compressor", fs, 1, &[("ratio", "1"), ("lookahead", "10")]);
    let lat = e.latency_frames() as usize;
    let mut x = vec![0.0; 1000];
    x[1000 - 10] = 0.75;
    let mut out = run(e.as_mut(), &x, 1, 128);
    e.tail(&mut out);
    assert_eq!(out.len(), 1000 + lat);
    assert_eq!(out[1000 - 10 + lat], 0.75);
}

/// Cada espacio dura lo que dice (RT60 por la integral de Schroeder) y suena al mismo nivel con
/// cualquier duración; la cola es densa, sin picos aislados.
#[test]
fn reverb_spaces_decay_and_level() {
    let fs = 48000u32;
    let f = fs as f64;
    for (space, size, rt) in [("Habitación", "0", 0.2), ("Habitación", "1", 0.9), ("Sala de conciertos", "0.5", 1.7), ("Placa", "0", 0.9), ("Placa", "0.5", 2.51), ("Placa", "1", 7.0), ("Catedral", "1", 9.0)] {
        let p: &[(&str, &str)] = &[("space", space), ("size", size), ("mix", "1"), ("predelay", "0"), ("damping", "16000")];
        let mut e = make("reverb", fs, 2, p);
        let mut imp = vec![0.0; (f * (1.5 * rt + 0.5)) as usize * 2];
        (imp[0], imp[1]) = (1.0, 1.0);
        let h = channel(&run(e.as_mut(), &imp, 2, 1024), 2, 0);
        let left = |t: f64| 10.0 * h[(t * f) as usize..].iter().map(|v| v * v).sum::<f64>().log10();
        let (a, b) = (0.15 * rt + 0.08, 0.55 * rt + 0.08);
        let got = 60.0 * (b - a) / (left(a) - left(b));
        let w = &h[((0.3 * rt + 0.08) * f) as usize..][..(0.05 * f) as usize];
        // Sin la propia caída (60 dB en `rt`), que en 50 ms ya separa el principio del final.
        let w: Vec<f64> = w.iter().enumerate().map(|(i, v)| v * 10f64.powf(3.0 * i as f64 / f / rt)).collect();
        let rms = (w.iter().map(|v| v * v).sum::<f64>() / w.len() as f64).sqrt();
        let crest = w.iter().fold(0.0f64, |m, v| m.max(v.abs())) / rms;
        let mut e = make("reverb", fs, 2, p);
        let x = noise(fs as usize * 2 * 8, 0.3, 21);
        let y = run(e.as_mut(), &x, 2, 1024);
        let pw = |v: &[f64]| v.iter().map(|v| v * v).sum::<f64>() / v.len() as f64;
        let lv = 10.0 * (pw(&y[fs as usize * 2 * 6..]) / pw(&x)).log10();
        println!("reverb {space} {size}: RT60 {got:.2} s (pedido {rt}), cresta {crest:.1}, nivel {lv:+.1} dB");
        assert!((got / rt - 1.0).abs() < 0.25, "{space}: {got} s");
        assert!(crest < 6.0, "{space}: cresta {crest}");
        assert!((-9.0..=1.0).contains(&lv), "{space}: {lv} dB");
    }
}

/// Dos temas a −30 y −12 dBFS acaban a ±1,5 dB; un silencio no sube el ruido de fondo.
#[test]
fn leveler_evens_songs_and_holds_in_silence() {
    let fs = 48000u32;
    let f = fs as f64;
    let mut e = make("leveler", fs, 2, &[("target", "-20"), ("boost", "24"), ("speed", "3")]);
    let song = |a: f64| tones(f, fs as usize * 15, 2, &[(a, 1000.0)], 0.0);
    let end = |y: &[f64]| db(amp_at(&channel(y, 2, 0)[fs as usize * 13..], f, 1000.0));
    let quiet = end(&run(e.as_mut(), &song(0.0316), 2, 480));
    let loud = end(&run(e.as_mut(), &song(0.25), 2, 480));
    println!("nivelador: floja {quiet:+.2} dB, fuerte {loud:+.2} dB");
    assert!((quiet - loud).abs() < 1.5, "{quiet} / {loud}");
    let after = end(&run(e.as_mut(), &song(0.0003), 2, 480)) - db(0.0003);
    assert!(after < 1.0, "el fondo sube {after} dB");
}

/// Agudos, ruido y lloro de cada soporte nuevo, cerca de los datos publicados.
#[test]
fn media_matches_its_specs() {
    let fs = 48000u32;
    let f = fs as f64;
    for (kind, f3, snr, flutter) in [("Casete", 14000.0, 58.0, 0.0008), ("Vinilo", 20000.0, 58.0, 0.00025), ("Cinta de bobina", 23500.0, 65.0, 0.0005)] {
        let base = [("type", kind), ("age", "0"), ("drive", "0")];
        let with = |extra: &[(&'static str, &'static str)]| {
            let p: Vec<_> = base.iter().chain(extra).copied().collect();
            make("media", fs, 2, &p)
        };
        // −3 dB en f3 respecto a 1 kHz, sin ruido ni lloro.
        if f3 < 0.45 * f {
            let x = tones(f, fs as usize, 2, &[(0.02, 1000.0), (0.02, f3)], 0.0);
            let y = channel(&run(with(&[("noise", "0"), ("wow", "0")]).as_mut(), &x, 2, 480), 2, 0);
            let d = db(amp_at(&y[4800..], f, f3) / amp_at(&y[4800..], f, 1000.0));
            println!("{kind}: {d:+.2} dB a {f3} Hz");
            assert!((-4.5..=-1.5).contains(&d), "{kind}: {d}");
        }
        // Ruido con silencio a la entrada.
        let y = channel(&run(with(&[]).as_mut(), &vec![0.0; fs as usize * 8], 2, 480), 2, 0);
        let n = db((y.iter().map(|v| v * v).sum::<f64>() / y.len() as f64).sqrt());
        println!("{kind}: ruido {n:+.1} dBFS (pedido {:.1})", -12.04 - snr);
        assert!((n - (-12.04 - snr)).abs() < 4.0, "{kind}: {n}");
        let y = run(with(&[("noise", "0")]).as_mut(), &vec![0.0; 9600], 2, 480);
        assert!(y.iter().all(|v| v.abs() < 1e-9), "{kind}: ruido con 0");
        // Desviación de velocidad, por la frecuencia instantánea de un tono de 3150 Hz.
        let x = tones(f, fs as usize * 20, 2, &[(0.02, 3150.0)], 0.0);
        let y = channel(&run(with(&[("noise", "0")]).as_mut(), &x, 2, 480), 2, 0);
        let w = 240; // 5 ms
        let ph: Vec<f64> = y[fs as usize..].chunks_exact(w).enumerate().map(|(k, c)| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, v) in c.iter().enumerate() {
                let a = 2.0 * std::f64::consts::PI * 3150.0 * (k * w + i) as f64 / f;
                re += v * a.cos();
                im += v * a.sin();
            }
            im.atan2(re)
        }).collect();
        let dev: Vec<f64> = ph.windows(2).map(|p| {
            let d = (p[1] - p[0] + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI;
            d / (2.0 * std::f64::consts::PI * 3150.0 * w as f64 / f)
        }).collect();
        let rms = (dev.iter().map(|v| v * v).sum::<f64>() / dev.len() as f64).sqrt();
        println!("{kind}: lloro {:.3} % (pedido {:.3} %)", rms * 100.0, flutter * 100.0);
        assert!((rms / flutter - 1.0).abs() < 0.4, "{kind}: {rms}");
    }
}

#[test]
fn exciter_latency_and_tail() {
    let mut e = make("exciter", 48000, 2, &[("amount", "0")]);
    let lat = e.latency_frames() as usize;
    assert_eq!(lat, 85);
    let x = noise(2000, 0.5, 9);
    let mut out = run(e.as_mut(), &x, 2, 100);
    e.tail(&mut out);
    assert_eq!(out.len(), x.len() + lat * 2);
    assert_eq!(&out[lat * 2..], &x[..]);
}

/// Los efectos que suman, suman: la reverb no baja el original ni se queda sin cola.
#[test]
fn reverb_adds_level() {
    let fs = 48000u32;
    let x = noise(fs as usize * 12, 0.2, 2);
    let rms = |v: &[f64]| (v.iter().map(|a| a * a).sum::<f64>() / v.len() as f64).sqrt();
    for space in ["Placa", "Habitación", "Sala de conciertos", "Catedral"] {
        let level = |size: &str, ch: usize| {
            let mut e = make("reverb", fs, ch, &[("space", space), ("size", size), ("mix", "0.5")]);
            let o = run(e.as_mut(), &x, ch, 512);
            db(rms(&o[o.len() / 2..]) / rms(&x[x.len() / 2..]))
        };
        let (short, long) = (level("0", 2), level("1", 2));
        println!("{space}: {short:+.2} … {long:+.2} dB; mono {:+.2} dB", level("0.5", 1));
        assert!(short > 0.4 && long > short + 0.2, "{space}");
        assert!(level("0.5", 1) > 0.3, "{space} en mono");
    }
}

#[test]
fn reverb_tail_reaches_minus_90_dbfs() {
    let fs = 48000u32;
    for size in ["0", "0.5", "1"] {
        let mut e = make("reverb", fs, 2, &[("size", size), ("mix", "1")]);
        let x = noise(fs as usize * 2, 0.9, 4);
        let mut out = run(e.as_mut(), &x, 2, 512);
        let n = out.len();
        e.tail(&mut out);
        let t = &out[n..];
        let last = &t[t.len() - 1024 * 2..];
        let peak_last = last.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        println!("reverb size={size}: cola {:.2} s, pico último bloque {:+.1} dBFS", t.len() as f64 / 2.0 / fs as f64, db(peak_last));
        assert!(peak_last < 3.163e-5);
        assert!(t.len() > 1024 * 2);
    }
}

/// Halfband de 143, 31 y 51 tomas: rechazo en banda eliminada ≥ 90 dB (calculado en 4000 puntos).
#[test]
fn halfband_stopband_rejection() {
    for (i, fp) in [(dsp_koni::exciter::STAGE2_I, 0.2268), (dsp_koni::exciter::STAGE1_I, 0.1366), (dsp_koni::exciter::STAGE0_I, 0.1817)] {
        let h = kaiser_halfband(i, dsp_koni::exciter::KAISER_BETA);
        let fs = 0.5 - fp;
        let worst = (0..=4000).map(|k| halfband_mag(&h, fs + (0.5 - fs) * k as f64 / 4000.0)).fold(0.0, f64::max);
        let ripple = (0..=4000).map(|k| db(halfband_mag(&h, fp * k as f64 / 4000.0)).abs()).fold(0.0, f64::max);
        println!("halfband {} tomas: rechazo ≥ {:.1} dB desde {fs:.4}; rizado banda de paso ≤ {ripple:.6} dB hasta {fp}", 4 * i + 3, -db(worst));
        assert!(db(worst) <= -90.0);
        assert!(ripple < 0.01);
    }
}

fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = ((ang * k as f64).cos(), (ang * k as f64).sin());
                let (a, b) = (s + k, s + k + len / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Espectro (dBFS de pico por bin) de N = 65536 muestras con seno coherente (sin ventana).
fn spectrum_db(y: &[f64]) -> Vec<f64> {
    let n = y.len();
    let mut re = y.to_vec();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    (0..n / 2).map(|k| db(2.0 * (re[k] * re[k] + im[k] * im[k]).sqrt() / n as f64)).collect()
}

/// Exciter del C# a la frecuencia base (sin sobremuestreo), para comparar el aliasing.
fn naive_exciter(x: &[f64], fs: f64, fx: f64, amount: f64) -> Vec<f64> {
    use dsp_koni::util::{Bq, BqCoefs};
    let k = BqCoefs::highpass(fs, fx, std::f64::consts::FRAC_1_SQRT_2);
    let (mut a, mut b, mut c) = (Bq::default(), Bq::default(), Bq::default());
    let (att, rel) = ((-1.0 / (0.001 * fs)).exp(), (-1.0 / (0.050 * fs)).exp());
    let mut env = 0.0f64;
    x.iter()
        .map(|&v| {
            let hp = b.run(&k, a.run(&k, v));
            let m = hp.abs();
            env = if m > env { m + (env - m) * att } else { m + (env - m) * rel };
            let e = env * 1.5 + 1e-7;
            let sat = e * (2.5 * hp / e).tanh() / 2.5;
            v + amount * 3.0 * c.run(&k, hp - sat)
        })
        .collect()
}

/// Aliasing del excitador a 44,1 kHz con un seno de ~10 kHz: todo bin que no sea DC, f0 ni 2·f0 debe
/// quedar < −90 dBFS. Seno coherente con la FFT (bin 14861 de 65536 → 10 000,06 Hz).
#[test]
fn exciter_aliasing_below_minus_90_dbfs() {
    let fs = 44100u32;
    let n = 65536usize;
    let k0 = 14861usize;
    let warm = n * 2;
    let sine = |amp: f64| -> Vec<f64> { (0..warm + n).map(|i| amp * (2.0 * std::f64::consts::PI * (k0 * (i % n)) as f64 / n as f64).sin()).collect() };
    let legit = |k: usize| k <= 1 || k == k0 || k == 2 * k0;
    let report = |name: &str, y: &[f64]| {
        let s = spectrum_db(y);
        let (kw, worst) = s.iter().enumerate().filter(|(k, _)| !legit(*k)).fold((0, f64::MIN), |a, (k, &v)| if v > a.1 { (k, v) } else { a });
        println!(
            "{name}: f0 {:+.1} dBFS, 2·f0 {:+.1} dBFS; peor bin no armónico {:+.1} dBFS a {:.1} Hz",
            s[k0],
            s[2 * k0],
            worst,
            kw as f64 * fs as f64 / n as f64
        );
        worst
    };
    for amp in [0.5, 1.0] {
        let x = sine(amp);
        for amount in ["1", "0.5"] {
            let mut e = make("exciter", fs, 1, &[("fx", "2000"), ("amount", amount)]);
            let y = run(e.as_mut(), &x, 1, 1024);
            let worst = report(&format!("dsp_koni ×8 (seno {:+.1} dBFS, cantidad {amount})", db(amp)), &y[warm..]);
            assert!(worst < -90.0, "aliasing {worst:.1} dBFS");
        }
        let y = naive_exciter(&x, fs as f64, 2000.0, 1.0);
        report(&format!("C# sin sobremuestreo (seno {:+.1} dBFS, cantidad 1)", db(amp)), &y[warm..]);
    }
}
