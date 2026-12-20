//! Entrada en directo (sin duración): ni el cambio de salida ni el del EQ deben intentar volver
//! a la posición. El seek de un stream Icecast sin rangos leía hacia delante a ritmo real y
//! dejaba el motor bloqueado tantos segundos como se llevase escuchando (QA 05-12).
//! Aquí el seek del decodificador falso tarda 5 s: si el motor lo llamara, el test lo vería.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kinamp_core::*;
use kinamp_dsp::eq::EqParams;
use kinamp_engine::*;

const FS: u32 = 8000;

static SEEKS: AtomicUsize = AtomicUsize::new(0);

struct LiveIn;
struct LiveDec(TrackInfo);

impl Decoder for LiveDec {
    fn info(&self) -> &TrackInfo {
        &self.0
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        // Llega poco a poco, como la red (más rápido que el tiempo real para no alargar el test).
        std::thread::sleep(Duration::from_millis(1));
        out.extend(std::iter::repeat_n(0.25, 400));
        Ok(400)
    }
    fn seek(&mut self, s: f64) -> Result<f64> {
        SEEKS.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(5));
        Ok(s)
    }
}

impl InputPlugin for LiveIn {
    fn id(&self) -> &'static str {
        "in_live"
    }
    fn name(&self) -> &'static str {
        "live"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["live"]
    }
    fn open(&self, _: &Path, _: &InputConfig) -> Result<Box<dyn Decoder>> {
        Ok(Box::new(LiveDec(TrackInfo { duration: None, sample_rate: FS, channels: 1, ..Default::default() })))
    }
}

struct MemOut(&'static str, Arc<Mutex<usize>>);
struct MemSink(Arc<Mutex<usize>>);
impl OutputSink for MemSink {
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::F32
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        *self.0.lock().unwrap() += x.len();
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        0
    }
    fn set_paused(&mut self, _: bool) {}
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}
impl OutputPlugin for MemOut {
    fn id(&self) -> &'static str {
        self.0
    }
    fn name(&self) -> &'static str {
        self.0
    }
    fn open(&self, _: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        Ok(Box::new(MemSink(self.1.clone())))
    }
}

#[test]
fn live_input_never_seeks_on_output_or_eq_change() {
    let (a, b) = (Arc::new(Mutex::new(0usize)), Arc::new(Mutex::new(0usize)));
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(LiveIn));
    reg.add_output(Arc::new(MemOut("out_a", a.clone())));
    reg.add_output(Arc::new(MemOut("out_b", b.clone())));
    let cfg = EngineConfig {
        output: "out_a".into(),
        device: None,
        eq: EqParams { enabled: false, ..Default::default() },
        volume: 1.0,
        balance: 0.0,
        buffer_ms: 100,
        input: InputConfig::default(),
        recorder: None,
        crossfade: 0.0,
        fade_curve: Default::default(),
        rg: Default::default(),
        loudness: None,
        dsp: Vec::new(), fx: Default::default(), out: Default::default(),
    };
    let engine = Engine::new(reg, cfg, Box::new(|| None), Box::new(|_| {}));
    engine.send(Command::Play("radio.live".into()));
    let t0 = Instant::now();
    while *a.lock().unwrap() == 0 {
        assert!(t0.elapsed() < Duration::from_secs(5), "no sonó por la salida A");
        std::thread::sleep(Duration::from_millis(20));
    }

    let t = Instant::now();
    engine.send(Command::SetOutput { plugin: "out_b".into(), device: None });
    engine.send(Command::Seek(30.0));
    let mut eq = EqParams { enabled: true, ..Default::default() };
    eq.preamp_db += 1.0;
    engine.send(Command::SetEq(eq));
    // Tras el cambio, la salida B recibe audio enseguida (no 5 s de seek bloqueante).
    while *b.lock().unwrap() == 0 {
        assert!(t.elapsed() < Duration::from_secs(2), "el motor no siguió tras cambiar de salida");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert_eq!(engine.status().state, PlayState::Playing);
    assert_eq!(SEEKS.load(Ordering::SeqCst), 0, "no se debe llamar a seek en directo");
}
