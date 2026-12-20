//! Crossfade y gapless con plugins falsos en memoria: pistas DC de nivel conocido.
//! Pista `"<nivel>.dc"`: 2 s mono a 8 kHz, bloques de 1000 frames.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kinamp_core::*;
use kinamp_dsp::eq::EqParams;
use kinamp_engine::*;

const FS: u32 = 8000;
const LEN: usize = 16000;

struct DcIn;
struct DcDec { level: f64, left: usize, info: TrackInfo }

impl Decoder for DcDec {
    fn info(&self) -> &TrackInfo { &self.info }
    fn spec(&self) -> StreamSpec { StreamSpec { sample_rate: FS, channels: 1 } }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let n = self.left.min(1000);
        out.extend(std::iter::repeat_n(self.level, n));
        self.left -= n;
        Ok(n)
    }
    fn seek(&mut self, s: f64) -> Result<f64> {
        self.left = LEN - (s * FS as f64) as usize;
        Ok(s)
    }
}

impl InputPlugin for DcIn {
    fn id(&self) -> &'static str { "in_dc" }
    fn name(&self) -> &'static str { "DC" }
    fn extensions(&self) -> &'static [&'static str] { &["dc"] }
    fn open(&self, p: &Path, _: &InputConfig) -> Result<Box<dyn Decoder>> {
        let level: f64 = p.file_stem().unwrap().to_str().unwrap().parse().unwrap();
        let info = TrackInfo { duration: Some(LEN as f64 / FS as f64), sample_rate: FS, channels: 1, ..Default::default() };
        Ok(Box::new(DcDec { level, left: LEN, info }))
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

fn run(fade: f64, curve: FadeCurve) -> Vec<f64> {
    run_with(fade, curve, Default::default(), None)
}

fn run_with(fade: f64, curve: FadeCurve, rg: RgConfig, loudness: Option<LoudnessLookup>) -> Vec<f64> {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(DcIn));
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
        crossfade: fade,
        fade_curve: curve,
        rg,
        loudness,
        dsp: Vec::new(), fx: Default::default(), out: Default::default(),
    };
    let mut queue = vec![PathBuf::from("0.5.dc")];
    let next: NextProvider = Box::new(move || queue.pop());
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let ev: EventSink = Box::new(move |e| { tx.lock().unwrap().send(e).ok(); });
    let eng = Engine::new(reg, cfg, next, ev);
    eng.send(Command::Play(PathBuf::from("1.dc")));
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("sin evento Finished") {
            Event::Finished => break,
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    drop(eng);
    let v = buf.lock().unwrap().clone();
    v
}

#[test]
fn gapless_without_fade() {
    let v = run(0.0, FadeCurve::EqualPower);
    assert_eq!(v.len(), 2 * LEN);
    assert!(v[..LEN].iter().all(|&x| x == 1.0) && v[LEN..].iter().all(|&x| x == 0.5));
}

#[test]
fn equal_power_fade() {
    let v = run(1.0, FadeCurve::EqualPower);
    let l = FS as usize; // 1 s de fundido
    assert_eq!(v.len(), 2 * LEN - l, "3 s esperados");
    let start = LEN - l;
    let mut err = 0f64;
    for i in 0..l {
        let a = i as f64 / l as f64 * std::f64::consts::FRAC_PI_2;
        err = err.max((v[start + i] - (a.cos() + 0.5 * a.sin())).abs());
    }
    println!("error máx. en el fundido: {err:e}");
    assert!(err < 1e-12);
    assert!(v[..start].iter().all(|&x| x == 1.0) && v[LEN..].iter().all(|&x| x == 0.5));
}

#[test]
fn linear_fade() {
    let v = run(1.0, FadeCurve::Linear);
    let l = FS as usize;
    let start = LEN - l;
    let mid = v[start + l / 2];
    assert!((mid - 0.75).abs() < 1e-12, "{mid}");
}

/// Ganancia de la caché de análisis (sin etiquetas): pista 1,0 a −6,0206 dB → 0,5;
/// pista 0,5 sin datos → fallback 0 dB. Protección de pico: +6 dB con pico 1,0 → 0 dB.
#[test]
fn replaygain_from_lookup() {
    let look: LoudnessLookup = Arc::new(|p: &Path| {
        (p.to_str() == Some("1.dc")).then_some(ReplayGain { track_gain: Some(-6.020599913279624), track_peak: Some(1.0), ..Default::default() })
    });
    let rg = RgConfig { mode: RgMode::Track, ..Default::default() };
    let v = run_with(0.0, FadeCurve::EqualPower, rg, Some(look.clone()));
    assert!(v[..LEN].iter().all(|&x| (x - 0.5).abs() < 1e-12), "{}", v[0]);
    assert!(v[LEN..].iter().all(|&x| x == 0.5));
    // +6 dB de preamp: el pico 1,0 lo limita a 0 dB.
    let rg = RgConfig { mode: RgMode::Track, preamp_db: 12.0, clip_protect: true, ..Default::default() };
    let v = run_with(0.0, FadeCurve::EqualPower, rg, Some(look));
    assert!(v[..LEN].iter().all(|&x| (x - 1.0).abs() < 1e-12), "{}", v[0]);
}
