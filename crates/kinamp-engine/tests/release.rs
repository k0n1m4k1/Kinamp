//! `Command::Release`/`Reacquire`: soltar el fichero que suena (para reescribir sus etiquetas)
//! y reabrirlo sin huecos ni repeticiones. Pista falsa: rampa (muestra i = i / LEN), lenta.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kinamp_core::*;
use kinamp_dsp::eq::EqParams;
use kinamp_engine::*;

const FS: u32 = 8000;
const LEN: usize = 16000;

/// Aperturas y frames leídos en total (para soltar a mitad de pista sin depender de tiempos:
/// la salida llega a bloques por la latencia del EQ).
struct RampIn(Arc<AtomicUsize>, Arc<AtomicUsize>);
struct RampDec { pos: usize, info: TrackInfo, read: Arc<AtomicUsize> }

impl Decoder for RampDec {
    fn info(&self) -> &TrackInfo { &self.info }
    fn spec(&self) -> StreamSpec { StreamSpec { sample_rate: FS, channels: 1 } }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        std::thread::sleep(Duration::from_millis(15));
        let n = (LEN - self.pos).min(1000);
        out.extend((self.pos..self.pos + n).map(|i| i as f64 / LEN as f64));
        self.pos += n;
        self.read.fetch_add(n, Ordering::SeqCst);
        Ok(n)
    }
    fn seek(&mut self, s: f64) -> Result<f64> {
        self.pos = ((s * FS as f64).round() as usize).min(LEN);
        Ok(self.pos as f64 / FS as f64)
    }
}

impl InputPlugin for RampIn {
    fn id(&self) -> &'static str { "in_ramp" }
    fn name(&self) -> &'static str { "rampa" }
    fn extensions(&self) -> &'static [&'static str] { &["ramp"] }
    fn open(&self, _: &Path, _: &InputConfig) -> Result<Box<dyn Decoder>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let info = TrackInfo { duration: Some(LEN as f64 / FS as f64), sample_rate: FS, channels: 1, ..Default::default() };
        Ok(Box::new(RampDec { pos: 0, info, read: self.1.clone() }))
    }
}

struct MemOut(Arc<Mutex<Vec<f64>>>);
struct MemSink(Arc<Mutex<Vec<f64>>>);
impl OutputSink for MemSink {
    fn spec(&self) -> StreamSpec { StreamSpec { sample_rate: FS, channels: 1 } }
    fn format(&self) -> SampleFormat { SampleFormat::F32 }
    fn write(&mut self, x: &[f64]) -> Result<()> { self.0.lock().unwrap().extend_from_slice(x); Ok(()) }
    fn buffered_frames(&self) -> usize { 0 }
    fn set_paused(&mut self, _: bool) {}
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}
impl OutputPlugin for MemOut {
    fn id(&self) -> &'static str { "out_mem" }
    fn name(&self) -> &'static str { "mem" }
    fn open(&self, _: &OutputRequest) -> Result<Box<dyn OutputSink>> { Ok(Box::new(MemSink(self.0.clone()))) }
}

/// Soltar a mitad de pista y reabrir: la salida es la rampa entera, sin huecos ni repeticiones,
/// y el decoder se abrió dos veces.
#[test]
fn release_and_reacquire_is_seamless() {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let opens = Arc::new(AtomicUsize::new(0));
    let read = Arc::new(AtomicUsize::new(0));
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(RampIn(opens.clone(), read.clone())));
    reg.add_output(Arc::new(MemOut(buf.clone())));
    let cfg = EngineConfig {
        output: "out_mem".into(),
        device: None,
        eq: EqParams { enabled: false, ..Default::default() },
        volume: 1.0,
        balance: 0.0,
        buffer_ms: 100,
        input: InputConfig::default(),
        recorder: None,
        crossfade: 0.0,
        fade_curve: FadeCurve::EqualPower,
        rg: Default::default(),
        loudness: None,
        dsp: Vec::new(), fx: Default::default(), out: Default::default(),
    };
    let next: NextProvider = Box::new(|| None);
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let ev: EventSink = Box::new(move |e| { tx.lock().unwrap().send(e).ok(); });
    let eng = Engine::new(reg, cfg, next, ev);
    let path = PathBuf::from("pista.ramp");
    eng.send(Command::Play(path.clone()));
    // Soltar en cuanto el decoder vaya por la cuarta parte.
    let t0 = std::time::Instant::now();
    while read.load(Ordering::SeqCst) < LEN / 4 {
        assert!(t0.elapsed() < Duration::from_secs(5), "no arranca");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (rtx, rrx) = mpsc::channel();
    eng.send(Command::Release(path.clone(), rtx));
    assert!(rrx.recv_timeout(Duration::from_secs(2)).expect("sin respuesta a Release"));
    let before = read.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(read.load(Ordering::SeqCst), before, "con el fichero soltado no se lee");
    assert!(before < LEN, "soltado a mitad de pista ({before} frames)");
    eng.send(Command::Reacquire(path));
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("sin evento Finished") {
            Event::Finished => break,
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    drop(eng);
    let out = buf.lock().unwrap().clone();
    assert_eq!(opens.load(Ordering::SeqCst), 2);
    assert_eq!(out.len(), LEN, "frames totales");
    for (i, v) in out.iter().enumerate() {
        assert!((v - i as f64 / LEN as f64).abs() < 1e-6, "muestra {i}: {v}");
    }
}
