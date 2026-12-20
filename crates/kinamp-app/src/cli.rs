//! kinamp-cli: uso sin GUI y verificación extremo a extremo.
//!
//!   kinamp-cli devices
//!   kinamp-cli info <fichero>...
//!   kinamp-cli play [--device NOMBRE] [--seconds S] [--eq] [--rec] <fichero>...
//!   kinamp-cli render [--format flac16|flac24|wav16|wav24|wavf32] [--dir D] [--eq] <fichero>...

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kinamp_core::InputConfig;
use kinamp_dsp::{EqParams, Phase};
use kinamp_engine::{Command, Engine, EngineConfig, Event};

fn demo_eq() -> EqParams {
    let mut p = EqParams { enabled: true, phase: Phase::Linear, ..Default::default() };
    for (b, g) in p.bands.iter_mut().zip([4.0, 3.0, 1.5, 0.0, -2.0, -1.0, 0.5, 2.0, 3.0, 4.0]) {
        b.gain_db = g;
    }
    p.preamp_db = p.auto_preamp_db(48000.0);
    p
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("uso: kinamp-cli devices | info F... | play [--device N] [--seconds S] [--eq] [--dsp K,K] [--rec] F... | render [--format X] [--dir D] [--eq] [--dsp K,K] F...");
        std::process::exit(2);
    }
    let cmd = args.remove(0);
    let mut flag = |name: &str| -> bool {
        let i = args.iter().position(|a| a == name);
        if let Some(i) = i {
            args.remove(i);
        }
        i.is_some()
    };
    let eq = flag("--eq");
    let rec = flag("--rec");
    let mut opt = |name: &str| -> Option<String> {
        let i = args.iter().position(|a| a == name)?;
        args.remove(i);
        if i < args.len() && !args[i].starts_with("--") { Some(args.remove(i)) } else { Some(String::new()) }
    };
    let device = opt("--device").filter(|s| !s.is_empty());
    let seconds: Option<f64> = opt("--seconds").and_then(|s| s.parse().ok());
    let format = opt("--format").unwrap_or_else(|| "flac16".into());
    let dir = opt("--dir");
    // --dsp dsp_koni/reverb,dsp_koni/compressor: cadena DSP (para probar efectos sin la GUI).
    let dsp: Vec<kinamp_engine::DspSlot> = opt("--dsp").unwrap_or_default().split(',').filter(|k| !k.trim().is_empty()).map(|k| kinamp_engine::DspSlot { key: k.trim().into(), enabled: true, params: vec![] }).collect();
    let files: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();

    let mut reg = kinamp_app::registry();
    for e in kinamp_app::add_external(&mut reg) {
        eprintln!("plugin: {e}");
    }
    let disk_dir: PathBuf = dir.map(PathBuf::from).unwrap_or_else(|| kinamp_app::dirs_music().join("Kinamp"));
    let fmt = match format.as_str() {
        "flac24" => "FLAC 24 bit",
        "wav16" => "WAV 16 bit",
        "wav24" => "WAV 24 bit",
        "wavf32" => "WAV 32 bit float",
        _ => "FLAC 16 bit",
    };
    if let Some(p) = reg.output("out_disk") {
        p.configure("format", fmt);
        p.configure("dir", &disk_dir.to_string_lossy());
    }

    match cmd.as_str() {
        "devices" => {
            for o in &reg.outputs {
                println!("[{}] {}", o.id(), o.name());
                for d in o.devices() {
                    println!("    {d}");
                }
            }
        }
        "info" => {
            for f in &files {
                match reg.input_for(f) {
                    None => println!("{}: sin plugin", f.display()),
                    Some(p) => match p.read_info(f, &InputConfig::default()) {
                        Ok(i) => println!(
                            "{} [{}] {} | {} Hz {} ch {:?} bit | {:?} kbit/s | {:.3} s",
                            f.display(),
                            p.id(),
                            i.display_title(f),
                            i.sample_rate,
                            i.channels,
                            i.bits_per_sample,
                            i.bitrate_kbps,
                            i.duration.unwrap_or(f64::NAN)
                        ),
                        Err(e) => println!("{}: error {e}", f.display()),
                    },
                }
            }
        }
        "play" | "render" => {
            let render = cmd == "render";
            let queue = Arc::new(Mutex::new(files.clone().into_iter().skip(1).collect::<Vec<_>>()));
            let q = queue.clone();
            let (etx, erx) = channel();
            let cfg = EngineConfig {
                output: if render { "out_disk".into() } else { kinamp_app::config::DEVICE_OUTPUT.into() },
                device,
                eq: if eq { demo_eq() } else { EqParams::default() },
                volume: 1.0,
                balance: 0.0,
                buffer_ms: 250,
                input: InputConfig::default(),
                recorder: if rec { reg.output("out_disk") } else { None },
                crossfade: 0.0, fade_curve: Default::default(), rg: Default::default(), loudness: None, dsp: dsp.clone(), fx: Default::default(), out: Default::default(),
            };
            let engine = Engine::new(
                reg,
                cfg,
                Box::new(move || {
                    let mut q = q.lock().unwrap();
                    if q.is_empty() { None } else { Some(q.remove(0)) }
                }),
                Box::new(move |e| {
                    let _ = etx.send(e);
                }),
            );
            let t0 = Instant::now();
            engine.send(Command::Play(files[0].clone()));
            let mut last = Instant::now();
            loop {
                match erx.recv_timeout(Duration::from_millis(100)) {
                    Ok(Event::Finished) => break,
                    Ok(Event::Error(e)) => eprintln!("ERROR: {e}"),
                    Ok(ev) => println!("{:7.3} s  {ev:?}", t0.elapsed().as_secs_f64()),
                    Err(_) => {}
                }
                let st = engine.status();
                if last.elapsed() > Duration::from_millis(500) {
                    last = Instant::now();
                    println!(
                        "{:7.3} s  {:?} pos={:.3} s out={:?} rs={:?} via {}",
                        t0.elapsed().as_secs_f64(),
                        st.state,
                        st.position,
                        st.out_spec,
                        st.resampling,
                        st.output_name
                    );
                }
                if let Some(s) = seconds
                    && t0.elapsed().as_secs_f64() > s
                {
                    engine.send(Command::Stop);
                    std::thread::sleep(Duration::from_millis(100));
                    break;
                }
                if st.state == kinamp_engine::PlayState::Stopped && t0.elapsed() > Duration::from_secs(1) && !render {
                    // Parado sin Finished (error de apertura): salir.
                }
            }
            println!("total {:.3} s; disco: {}", t0.elapsed().as_secs_f64(), disk_dir.display()
);
        }
        other => {
            eprintln!("orden desconocida: {other}");
            std::process::exit(2);
        }
    }
}
