//! Fallo del dispositivo de salida: el motor reabre la salida y sigue donde iba; si el dispositivo
//! sigue fallando, avisa, y el siguiente Play abre una salida nueva.
//! Pista `"<nivel>.dc"`: 2 s mono a 8 kHz, bloques de 1000 frames.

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

struct DcIn;
struct DcDec {
    level: f64,
    left: usize,
    info: TrackInfo,
}

impl Decoder for DcDec {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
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
    fn id(&self) -> &'static str {
        "in_dc"
    }
    fn name(&self) -> &'static str {
        "DC"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["dc"]
    }
    fn open(&self, p: &Path, _: &InputConfig) -> Result<Box<dyn Decoder>> {
        let level: f64 = p.file_stem().unwrap().to_str().unwrap().parse().unwrap();
        let info = TrackInfo { duration: Some(LEN as f64 / FS as f64), sample_rate: FS, channels: 1, ..Default::default() };
        Ok(Box::new(DcDec { level, left: LEN, info }))
    }
}

/// Salida en memoria. `fail_opens` = cuántas salidas abiertas fallan; cada una falla tras
/// `fail_after` escrituras.
struct FlakyOut {
    buf: Arc<Mutex<Vec<f64>>>,
    opens: Arc<AtomicUsize>,
    fail_opens: usize,
    fail_after: usize,
}
struct FlakySink {
    buf: Arc<Mutex<Vec<f64>>>,
    writes_left: Option<usize>,
}
impl OutputSink for FlakySink {
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::F32
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        if let Some(n) = self.writes_left.as_mut() {
            if *n == 0 {
                return Err(err!("el dispositivo de audio falló (¿desconectado?)"));
            }
            *n -= 1;
        }
        self.buf.lock().unwrap().extend_from_slice(x);
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        0
    }
    fn set_paused(&mut self, _: bool) {}
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}
impl OutputPlugin for FlakyOut {
    fn id(&self) -> &'static str {
        "out_flaky"
    }
    fn name(&self) -> &'static str {
        "flaky"
    }
    fn open(&self, _: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        let n = self.opens.fetch_add(1, Ordering::SeqCst);
        let writes_left = (n < self.fail_opens).then_some(self.fail_after);
        Ok(Box::new(FlakySink { buf: self.buf.clone(), writes_left }))
    }
}

type Setup = (Engine, mpsc::Receiver<Event>, Arc<Mutex<Vec<f64>>>, Arc<AtomicUsize>);

fn engine(fail_opens: usize) -> Setup {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let opens = Arc::new(AtomicUsize::new(0));
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(DcIn));
    reg.add_output(Arc::new(FlakyOut { buf: buf.clone(), opens: opens.clone(), fail_opens, fail_after: 3 }));
    let cfg = EngineConfig {
        output: "out_flaky".into(),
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
        dsp: Vec::new(),
        fx: Default::default(),
        out: Default::default(),
    };
    let next: NextProvider = Box::new(|| None);
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let ev: EventSink = Box::new(move |e| {
        tx.lock().unwrap().send(e).ok();
    });
    (Engine::new(reg, cfg, next, ev), rx, buf, opens)
}

/// Espera a `Finished` o a un error (`Err`).
fn wait(rx: &mpsc::Receiver<Event>) -> std::result::Result<(), String> {
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("sin evento Finished ni Error") {
            Event::Finished => return Ok(()),
            Event::Error(e) => return Err(e),
            _ => {}
        }
    }
}

#[test]
fn reopens_the_output_and_keeps_playing() {
    let (eng, rx, buf, opens) = engine(1);
    eng.send(Command::Play(PathBuf::from("1.dc")));
    assert_eq!(wait(&rx), Ok(()), "debe terminar la pista sin error");
    assert_eq!(opens.load(Ordering::SeqCst), 2, "una salida que falla y otra que funciona");
    // Sigue donde iba: sin volver al principio (como mucho repite lo que quedaba por oír).
    let n = buf.lock().unwrap().len();
    assert!((LEN - 2048..LEN + LEN / 2).contains(&n), "{n} muestras");
    drop(eng);
}

#[test]
fn a_dead_device_reports_once_and_next_play_opens_again() {
    let (eng, rx, _buf, opens) = engine(usize::MAX);
    eng.send(Command::Play(PathBuf::from("1.dc")));
    let e = wait(&rx).expect_err("el dispositivo sigue fallando");
    assert!(e.contains("dispositivo"), "{e}");
    let before = opens.load(Ordering::SeqCst);
    assert_eq!(before, 2, "un solo reintento");
    eng.send(Command::Play(PathBuf::from("1.dc")));
    let _ = wait(&rx);
    assert!(opens.load(Ordering::SeqCst) > before, "Play abre una salida nueva");
    drop(eng);
}
