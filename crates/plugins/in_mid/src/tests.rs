use super::*;

/// SMF formato 0, 480 PPQ, 120 BPM: programa `prog`, nota `key` de 960 ticks = 1,000 s.
fn one_note_smf(prog: u8, key: u8) -> Vec<u8> {
    let mut trk: Vec<u8> = Vec::new();
    trk.extend_from_slice(&[0x00, 0xFF, 0x03, 0x04]);
    trk.extend_from_slice(b"Test");
    trk.extend_from_slice(&[0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]); // 500000 µs/negra
    trk.extend_from_slice(&[0x00, 0xC0, prog]);
    trk.extend_from_slice(&[0x00, 0x90, key, 100]);
    trk.extend_from_slice(&[0x87, 0x40, 0x80, key, 0]); // delta 960 (VLQ 0x87 0x40)
    trk.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    let mut f = Vec::new();
    f.extend_from_slice(b"MThd");
    f.extend_from_slice(&6u32.to_be_bytes());
    f.extend_from_slice(&[0, 0, 0, 1, 0x01, 0xE0]); // formato 0, 1 pista, 480 PPQ
    f.extend_from_slice(b"MTrk");
    f.extend_from_slice(&(trk.len() as u32).to_be_bytes());
    f.extend_from_slice(&trk);
    f
}

fn test_cfg() -> Option<InputConfig> {
    let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/FluidR3_GM.sf2");
    let cfg = InputConfig {
        soundfont: local.is_file().then_some(local),
        synth_rate: 48_000,
    };
    match find_soundfont(&cfg) {
        Ok(_) => Some(cfg),
        Err(e) => {
            println!("SALTADO: sin SoundFont ({e})");
            None
        }
    }
}

fn write_tmp(name: &str, data: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join("kinamp_in_mid_tests");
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

/// Fundamental por autocorrelación normalizada + interpolación parabólica.
/// Busca entre 40 Hz y 2 kHz; elige el primer máximo local ≥ 0,9·máximo global
/// (evita el error de octava hacia abajo).
fn fundamental(x: &[f64], sr: f64) -> f64 {
    let (lo, hi) = ((sr / 2000.0) as usize, (sr / 40.0) as usize);
    let n = x.len() - hi - 1;
    let e0: f64 = x[..n].iter().map(|v| v * v).sum();
    let r: Vec<f64> = (0..=hi + 1)
        .map(|tau| {
            let (mut c, mut e1) = (0.0, 0.0);
            for i in 0..n {
                c += x[i] * x[i + tau];
                e1 += x[i + tau] * x[i + tau];
            }
            c / (e0 * e1).sqrt().max(1e-30)
        })
        .collect();
    let rmax = (lo..=hi).map(|t| r[t]).fold(f64::MIN, f64::max);
    let tau = (lo..=hi)
        .find(|&t| r[t] >= 0.9 * rmax && r[t] >= r[t - 1] && r[t] >= r[t + 1])
        .unwrap();
    let (a, b, c) = (r[tau - 1], r[tau], r[tau + 1]);
    let delta = 0.5 * (a - c) / (a - 2.0 * b + c);
    sr / (tau as f64 + delta)
}

#[test]
fn smf_parse_title_duration_events() {
    let smf = Smf::parse(&one_note_smf(73, 69)).unwrap();
    assert_eq!(smf.title.as_deref(), Some("Test"));
    assert!(
        (smf.end_secs - 1.0).abs() < 1e-12,
        "end_secs = {}",
        smf.end_secs
    );
    assert_eq!(smf.event_count(), 3); // program, note on, note off
    assert!((smf.duration() - (1.0 + TAIL_SECS)).abs() < 1e-12);
}

#[test]
fn smf_rejects_garbage_and_tolerates_truncation() {
    assert!(Smf::parse(b"RIFF....").is_err());
    assert!(Smf::parse(b"").is_err());
    let mut f = one_note_smf(0, 60);
    f.truncate(f.len() - 6); // corta la nota off y EOT
    let smf = Smf::parse(&f).unwrap();
    assert_eq!(smf.event_count(), 2);
}

#[test]
fn probe_scores() {
    let p = MidPlugin::default();
    assert_eq!(p.probe(Path::new("x.bin"), b"MThd\0\0\0\x06"), 100);
    assert_eq!(p.probe(Path::new("x.KAR"), b"xxxx"), 30);
    assert_eq!(p.probe(Path::new("x.mp3"), b"ID3"), 0);
}

#[test]
fn read_info_without_soundfont() {
    let path = write_tmp("info.mid", &one_note_smf(73, 69));
    let cfg = InputConfig {
        soundfont: Some(PathBuf::from("Z:/no/existe.sf2")),
        synth_rate: 0,
    };
    let info = MidPlugin::default().read_info(&path, &cfg).unwrap();
    assert_eq!(info.codec, "MIDI");
    assert_eq!(info.sample_rate, 48_000);
    assert_eq!(info.title.as_deref(), Some("Test"));
    println!("read_info: duración = {:.3} s", info.duration.unwrap());
}

#[test]
fn render_a4_flute_pitch_and_duration() {
    let Some(cfg) = test_cfg() else { return };
    let path = write_tmp("a4.mid", &one_note_smf(73, 69));
    let plugin = MidPlugin::default();
    let t0 = std::time::Instant::now();
    let mut d = plugin.open(&path, &cfg).unwrap();
    let t_open = t0.elapsed();
    let sr = f64::from(d.spec().sample_rate);
    let dur = d.info().duration.unwrap();
    let t1 = std::time::Instant::now();
    let pcm = render_all(d.as_mut());
    let t_render = t1.elapsed();
    let frames = pcm.len() / 2;
    let mono: Vec<f64> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|f| 0.5 * (f[0] + f[1]))
        .collect();
    let seg = &mono[(0.2 * sr) as usize..(0.8 * sr) as usize];
    let f0 = fundamental(seg, sr);
    let peak = mono.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let rms_on = (seg.iter().map(|v| v * v).sum::<f64>() / seg.len() as f64).sqrt();
    let tail = &mono[(2.3 * sr) as usize..];
    let peak_tail = tail.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    println!(
        "MIDI A4 flauta: f0 = {f0:.3} Hz (error {:+.3} %), duración info = {dur:.3} s, frames = {frames} ({:.3} s), \
         pico = {:.1} dBFS, RMS nota = {:.1} dBFS, pico últimos 0,2 s = {:.1} dBFS, carga SF = {:.0} ms, \
         render = {:.1} ms (×{:.0} tiempo real)",
        (f0 / 440.0 - 1.0) * 100.0,
        frames as f64 / sr,
        20.0 * peak.log10(),
        20.0 * rms_on.log10(),
        20.0 * peak_tail.max(1e-12).log10(),
        t_open.as_secs_f64() * 1e3,
        t_render.as_secs_f64() * 1e3,
        (frames as f64 / sr) / t_render.as_secs_f64()
    );
    assert!((f0 / 440.0 - 1.0).abs() < 0.01, "f0 = {f0}");
    assert!((dur - 2.5).abs() < 1e-9);
    assert_eq!(frames as u64, (2.5 * sr) as u64);
    assert!(rms_on > 1e-3, "la nota no suena");
    assert!(pcm.iter().all(|v| v.is_finite()));
}

#[test]
fn seek_mid() {
    let Some(cfg) = test_cfg() else { return };
    let path = write_tmp("seek.mid", &one_note_smf(73, 69));
    let mut d = MidPlugin::default().open(&path, &cfg).unwrap();
    let got = d.seek(2.0).unwrap();
    assert!((got - 2.0).abs() < 1e-4, "seek → {got}");
    let rest = render_all(d.as_mut()).len() / 2;
    assert_eq!(rest, 24_000); // 2,5 s − 2,0 s a 48 kHz
    let got = d.seek(99.0).unwrap();
    assert!((got - 2.5).abs() < 1e-9);
    assert_eq!(d.read(&mut Vec::new()).unwrap(), 0);
    let got = d.seek(0.25).unwrap();
    let mut out = Vec::new();
    while out.len() < 2 * 4800 {
        d.read(&mut out).unwrap();
    }
    // Tras el seek a mitad de nota no se re-disparan notas: silencio (salvo nada de cola).
    let peak = out.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    println!("seek(0.25) → {got:.4} s, pico 0,1 s siguientes = {peak:.2e}");
    assert!(peak < 1e-6);
}

/// Coste relativo de `block_size`: informativo, no falla.
#[test]
fn render_speed_block_sizes() {
    let Some(cfg) = test_cfg() else { return };
    let path = find_soundfont(&cfg).unwrap();
    let sf = Arc::new(
        SoundFont::new(&mut std::io::BufReader::new(fs::File::open(path).unwrap())).unwrap(),
    );
    // 16 notas simultáneas (acorde en 4 octavas, piano) durante 4 s.
    let mut trk: Vec<u8> = vec![0x00, 0xC0, 0x00];
    for k in [
        48u8, 52, 55, 60, 64, 67, 72, 76, 79, 84, 88, 91, 36, 40, 43, 96,
    ] {
        trk.extend_from_slice(&[0x00, 0x90, k, 90]);
    }
    trk.extend_from_slice(&[0x9E, 0x00, 0xB0, 0x7B, 0x00]); // delta 3840 = 4 s; all notes off
    trk.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
    let mut f = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk".to_vec();
    f.extend_from_slice(&(trk.len() as u32).to_be_bytes());
    f.extend_from_slice(&trk);
    let smf = Smf::parse(&f).unwrap();
    for bs in [8usize, 16, 32, 64] {
        let mut s = SynthesizerSettings::new(48_000);
        s.block_size = bs;
        s.maximum_polyphony = 256;
        let mut synth = Synthesizer::new(&sf, &s).unwrap();
        for &(_, st, d1, d2) in &smf.events[..17] {
            synth.process_midi_message(
                i32::from(st & 15),
                i32::from(st & 0xF0),
                i32::from(d1),
                i32::from(d2),
            );
        }
        let (mut l, mut r) = (vec![0f32; 48_000 * 4], vec![0f32; 48_000 * 4]);
        let t = std::time::Instant::now();
        synth.render(&mut l, &mut r);
        let e = t.elapsed().as_secs_f64();
        println!(
            "block_size {bs:>2}: 4 s de audio, 16 notas, en {:.1} ms → ×{:.0} tiempo real",
            e * 1e3,
            4.0 / e
        );
    }
}

/// Motor elegido por `configure`: GS Wavetable sintetiza La4 con gm.dls; salida del
/// sistema entrega silencio de la duración exacta y abre el puerto real sin errores
/// (MIDI sin notas: no suena nada en el equipo).
#[test]
fn engine_selection() {
    let cfg = InputConfig { soundfont: None, synth_rate: 48_000 };
    let plug = MidPlugin::default();
    let defs = plug.settings();
    let engines = match &defs[0].kind {
        kinamp_core::SettingKind::Choice(v) => v.clone(),
        _ => panic!(),
    };
    println!("motores: {engines:?}; puertos: {:?}", match &defs[1].kind {
        kinamp_core::SettingKind::Choice(v) => v.clone(),
        _ => panic!(),
    });
    assert_eq!(plug.engine(), Engine::SoundFont);

    if cfg!(windows) && dls::system_dls().is_some() {
        plug.configure("engine", ENGINE_GS);
        let p = write_tmp("gs.mid", &one_note_smf(0, 69));
        let t = std::time::Instant::now();
        let mut d = plug.open(&p, &cfg).unwrap();
        let open_ms = t.elapsed().as_secs_f64() * 1e3;
        let out = render_all(d.as_mut());
        let l: Vec<f64> = out.iter().step_by(2).copied().collect();
        let seg = &l[4800..4800 + 19200];
        let f0 = fundamental(seg, 48_000.0);
        let rms = (seg.iter().map(|v| v * v).sum::<f64>() / seg.len() as f64).sqrt();
        println!("GS: apertura {open_ms:.1} ms, f0 {f0:.2} Hz, RMS {:.1} dBFS", 20.0 * rms.log10());
        assert!((f0 - 440.0).abs() < 3.0 && rms > 1e-3);
    }

    // Salida del sistema: SMF solo con cambio de programa (sin notas).
    plug.configure("engine", ENGINE_SYS);
    let mut smf = one_note_smf(0, 69);
    // Sustituye nota on/off por eventos de velocidad 0 (note-on vel 0 = note-off): silencio.
    let i = smf.windows(4).position(|w| w == [0x00, 0x90, 69, 100]).unwrap();
    smf[i + 3] = 0;
    let p = write_tmp("sys.mid", &smf);
    let mut d = plug.open(&p, &cfg).unwrap();
    assert_eq!(d.info().codec, "MIDI (salida del sistema)");
    let out = render_all(d.as_mut());
    let frames = out.len() / 2;
    println!("salida del sistema: {frames} frames ({:.4} s), todo ceros: {}", frames as f64 / 48_000.0, out.iter().all(|&v| v == 0.0));
    assert_eq!(frames, ((1.0 + TAIL_SECS) * 48_000.0) as usize);
    assert!(out.iter().all(|&v| v == 0.0));
    d.heard(0.0, true);
    std::thread::sleep(std::time::Duration::from_millis(300));
    d.heard(0.3, false);
    std::thread::sleep(std::time::Duration::from_millis(50));
    drop(d);
}

/// QA 05-12: reverb y chorus desactivables y ganancia. Nota de piano 1 s + 1,5 s de cola.
#[test]
fn fx_reverb_and_gain() {
    let Some(cfg) = test_cfg() else { return };
    let path = write_tmp("fx.mid", &one_note_smf(0, 60));
    let render = |kv: &[(&str, &str)]| {
        let plugin = MidPlugin::default();
        for (k, v) in kv {
            plugin.configure(k, v);
        }
        let mut d = plugin.open(&path, &cfg).unwrap();
        let sr = f64::from(d.spec().sample_rate);
        (render_all(d.as_mut()), sr)
    };
    let rms = |x: &[f64]| (x.iter().map(|v| v * v).sum::<f64>() / x.len().max(1) as f64).sqrt();
    let (on, sr) = render(&[]);
    let (off, _) = render(&[("reverb", "false"), ("chorus", "false")]);
    let (g6, _) = render(&[("gain_db", "6")]);
    // Cola tras soltar la nota y el release del piano: 1,6–2,4 s.
    let tail = |x: &[f64]| rms(&x[(2.0 * 1.6 * sr) as usize..(2.0 * 2.4 * sr) as usize]);
    let (t_on, t_off) = (tail(&on), tail(&off));
    let peak = |x: &[f64]| x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let ratio = peak(&g6) / peak(&on);
    println!(
        "cola 1,6–2,4 s: con reverb {:.1} dBFS, sin {:.1} dBFS; ganancia +6 dB → ×{ratio:.4} (esperado ×{:.4})",
        20.0 * t_on.max(1e-12).log10(),
        20.0 * t_off.max(1e-12).log10(),
        10f64.powf(6.0 / 20.0)
    );
    assert!(t_on > 4.0 * t_off.max(1e-9), "sin reverb la cola debe caer ≥ 12 dB");
    assert!((ratio / 10f64.powf(6.0 / 20.0) - 1.0).abs() < 1e-3, "ratio {ratio}");
}
