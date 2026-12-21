//! El hilo del motor paso a paso, sin hilo ni reloj: pistas DC en memoria y una salida que
//! retiene un número fijo de frames sin sonar (como el búfer de un dispositivo).
//! Pista `"<nombre>.dc"`: 10 s mono a 8 kHz (más que el retardo del EQ).

use super::*;
use kinamp_core::{InputPlugin, Result as CoreResult, SampleFormat};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

const FS: u32 = 8000;
const LEN: usize = 80000;

struct DcIn;
struct DcDec {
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
    fn read(&mut self, out: &mut Vec<f64>) -> CoreResult<usize> {
        let n = self.left.min(500);
        out.extend(std::iter::repeat_n(0.1, n));
        self.left -= n;
        Ok(n)
    }
    fn seek(&mut self, s: f64) -> CoreResult<f64> {
        self.left = LEN.saturating_sub((s * FS as f64) as usize);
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
    fn open(&self, _: &Path, _: &InputConfig) -> CoreResult<Box<dyn Decoder>> {
        let info = TrackInfo { duration: Some(LEN as f64 / FS as f64), sample_rate: FS, channels: 1, ..Default::default() };
        Ok(Box::new(DcDec { left: LEN, info }))
    }
}

/// Salida que acepta todo y dice tener `held` frames aún sin sonar.
struct Out {
    held: Arc<AtomicUsize>,
    opens: Arc<AtomicUsize>,
}
struct Sink {
    held: Arc<AtomicUsize>,
    paused: bool,
}
impl OutputSink for Sink {
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::F32
    }
    fn write(&mut self, _: &[f64]) -> CoreResult<()> {
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }
    fn set_paused(&mut self, p: bool) {
        self.paused = p;
    }
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}
impl OutputPlugin for Out {
    fn id(&self) -> &'static str {
        "out_t"
    }
    fn name(&self) -> &'static str {
        "t"
    }
    fn open(&self, _: &OutputRequest) -> CoreResult<Box<dyn OutputSink>> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Sink { held: self.held.clone(), paused: false }))
    }
}

struct T {
    w: Worker,
    held: Arc<AtomicUsize>,
    opens: Arc<AtomicUsize>,
    ev: mpsc::Receiver<Event>,
}

/// Motor con `next` como lista de siguientes pistas y `held` frames retenidos en la salida.
fn worker(next: &[&str], held: usize) -> T {
    let held = Arc::new(AtomicUsize::new(held));
    let opens = Arc::new(AtomicUsize::new(0));
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(DcIn));
    reg.add_output(Arc::new(Out { held: held.clone(), opens: opens.clone() }));
    let cfg = EngineConfig {
        output: "out_t".into(),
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
    let mut queue: Vec<PathBuf> = next.iter().rev().map(PathBuf::from).collect();
    let next: NextProvider = Box::new(move || queue.pop());
    let (tx, ev) = mpsc::channel();
    let tx = Mutex::new(tx);
    let events: EventSink = Box::new(move |e| {
        tx.lock().unwrap().send(e).ok();
    });
    let status = Arc::new(Mutex::new(Status {
        state: PlayState::Stopped,
        path: None,
        info: None,
        position: 0.0,
        out_spec: None,
        output_name: String::new(),
        resampling: None,
        recording: None,
        heard_frame: 0,
        heard_at: Instant::now(),
        gain: None,
        play: 0,
    }));
    let tap = Arc::new(Mutex::new(Tap { buf: vec![0.0; TAP_LEN], next: 0, rate: FS }));
    T { w: Worker::new(reg, cfg, next, events, status, tap), held, opens, ev }
}

impl T {
    /// Una vuelta del bucle del motor (sin esperar órdenes).
    fn tick(&mut self) {
        let w = &mut self.w;
        if w.state == PlayState::Playing {
            if w.outq_pos < w.outq.len() {
                w.pump().unwrap();
            } else if w.dec.is_some() {
                w.step().unwrap();
            }
        }
        w.publish();
    }
    fn until(&mut self, what: &str, f: impl Fn(&Worker) -> bool) {
        for _ in 0..1000 {
            if f(&self.w) {
                return;
            }
            self.tick();
        }
        panic!("no se llegó a: {what}");
    }
    fn cur(&self) -> Option<PathBuf> {
        self.w.cur.as_ref().map(|c| c.0.clone())
    }
    fn started(&self) -> Vec<PathBuf> {
        self.ev.try_iter().filter_map(|e| if let Event::TrackStarted(p) = e { Some(p) } else { None }).collect()
    }
}

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

/// La siguiente ya entró por delante (gapless) mientras la anterior aún suena: reabrir la salida
/// vuelve a la que suena, por donde iba, y la siguiente sigue siendo la siguiente.
#[test]
fn reopening_output_keeps_the_audible_track() {
    let mut t = worker(&["b.dc"], 2000);
    t.w.handle(Command::Play(p("a.dc")));
    t.until("b entra por delante", |w| w.marks.len() == 2);
    assert_eq!(t.w.status.lock().unwrap().path, Some(p("a.dc")), "aún suena a");
    t.w.handle(Command::SetOutput { plugin: "out_t".into(), device: None });
    assert_eq!(t.opens.load(Ordering::SeqCst), 2);
    assert_eq!(t.cur(), Some(p("a.dc")));
    assert_eq!(t.w.next_path, Some(p("b.dc")));
    assert!(t.w.dec_base > 0.0, "sigue por donde iba, no desde el principio");
    t.held.store(0, Ordering::SeqCst);
    t.until("b después de a", |w| w.cur.as_ref().is_some_and(|c| c.0 == p("b.dc")));
}

#[test]
fn reopening_output_keeps_the_pause() {
    let mut t = worker(&[], 0);
    t.w.handle(Command::Play(p("a.dc")));
    t.tick();
    t.w.handle(Command::Pause(true));
    t.w.handle(Command::SetOutput { plugin: "out_t".into(), device: None });
    assert_eq!(t.w.state, PlayState::Paused);
    assert_eq!(t.w.status.lock().unwrap().state, PlayState::Paused);
    assert!(t.w.sink.is_some());
}

/// Última pista leída entera, con su final aún sonando: un seek vuelve atrás en ella.
#[test]
fn seek_while_the_end_still_plays() {
    let mut t = worker(&[], 4000);
    t.w.handle(Command::Play(p("a.dc")));
    t.until("fin de lectura", |w| w.draining);
    t.w.handle(Command::Seek(0.1));
    assert!(!t.w.draining);
    assert_eq!(t.cur(), Some(p("a.dc")));
    assert!(t.w.dec.is_some());
    assert!((t.w.dec_base - 0.1).abs() < 1e-9);
}

/// Seek en el hueco gapless: mueve la pista que suena, no la siguiente ya abierta.
#[test]
fn seek_during_gapless_lookahead_moves_the_audible_track() {
    let mut t = worker(&["b.dc"], 2000);
    t.w.handle(Command::Play(p("a.dc")));
    t.until("b entra por delante", |w| w.marks.len() == 2);
    t.w.handle(Command::Seek(0.05));
    assert_eq!(t.cur(), Some(p("a.dc")));
    assert_eq!(t.w.next_path, Some(p("b.dc")));
}

/// La misma pista dos veces seguidas: dos `TrackStarted` y dos números de reproducción.
#[test]
fn repeated_track_starts_again() {
    let mut t = worker(&["a.dc"], 0);
    t.w.handle(Command::Play(p("a.dc")));
    t.until("primera", |w| w.status.lock().unwrap().play != 0);
    let first = t.w.status.lock().unwrap().play;
    t.until("segunda", |w| w.status.lock().unwrap().play != first);
    assert_eq!(t.started(), vec![p("a.dc"), p("a.dc")]);
    // Un seek o reabrir la salida no es una escucha nueva.
    let second = t.w.status.lock().unwrap().play;
    t.w.handle(Command::Seek(0.01));
    t.w.handle(Command::SetOutput { plugin: "out_t".into(), device: None });
    t.tick();
    assert_eq!(t.w.status.lock().unwrap().play, second);
    assert!(t.started().is_empty());
}
