//! Grabación paralela («Grabar mientras suena»): la escritura a disco no debe frenar la
//! reproducción (QA 05-12: el display iba a saltos y, con un disco lento, el audio se cortaba).
//!
//! La salida principal simula un dispositivo de 100 ms de buffer a tiempo real y anota los
//! huecos (buffer vacío al llegar un bloque). El grabador falso tarda 300 ms por `write`
//! (≈ 3,5× más que el tiempo real de un bloque de 4096 frames a 48 kHz): con escritura
//! síncrona el motor se para 300 ms por bloque y la salida se queda sin audio.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kinamp_core::*;
use kinamp_dsp::eq::EqParams;
use kinamp_engine::*;

const FS: u32 = 48000;
/// Frames por pista (1 s).
const LEN: usize = 48000;
/// Buffer del dispositivo simulado.
const BUF_S: f64 = 0.100;

struct In;
struct Dec {
    pos: usize,
    info: TrackInfo,
}
impl Decoder for Dec {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let n = (LEN - self.pos).min(1024);
        // Rampa: cada muestra distinta, para comprobar orden y completitud.
        out.extend((self.pos..self.pos + n).map(|i| ((i % 997) as f64 / 997.0) - 0.5));
        self.pos += n;
        Ok(n)
    }
    fn seek(&mut self, s: f64) -> Result<f64> {
        self.pos = (s * FS as f64) as usize;
        Ok(s)
    }
}
impl InputPlugin for In {
    fn id(&self) -> &'static str {
        "in_t"
    }
    fn name(&self) -> &'static str {
        "t"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["t"]
    }
    fn open(&self, _: &Path, _: &InputConfig) -> Result<Box<dyn Decoder>> {
        let info = TrackInfo { duration: Some(LEN as f64 / FS as f64), sample_rate: FS, channels: 1, ..Default::default() };
        Ok(Box::new(Dec { pos: 0, info }))
    }
}

/// Dispositivo a tiempo real: `end` = instante en que se agota lo escrito.
#[derive(Default)]
struct Rt {
    end: Option<Instant>,
    holes: Vec<f64>,
    samples: Vec<f64>,
}
struct RtOut(Arc<Mutex<Rt>>);
struct RtSink(Arc<Mutex<Rt>>);
impl OutputSink for RtSink {
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::F32
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        let wait = {
            let mut s = self.0.lock().unwrap();
            let now = Instant::now();
            let end = match s.end {
                Some(e) if now > e => {
                    // Arranque: el EQ entrega antes 1 frame suelto; sin un buffer entero no es corte.
                    if s.samples.len() >= (BUF_S * FS as f64) as usize {
                        s.holes.push((now - e).as_secs_f64());
                    }
                    now
                }
                Some(e) => e,
                None => now,
            };
            let end = end + Duration::from_secs_f64(x.len() as f64 / FS as f64);
            s.end = Some(end);
            s.samples.extend_from_slice(x);
            end.saturating_duration_since(now).saturating_sub(Duration::from_secs_f64(BUF_S))
        };
        std::thread::sleep(wait);
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        let s = self.0.lock().unwrap();
        s.end.map(|e| (e.saturating_duration_since(Instant::now()).as_secs_f64() * FS as f64) as usize).unwrap_or(0)
    }
    fn set_paused(&mut self, _: bool) {}
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}
impl OutputPlugin for RtOut {
    fn id(&self) -> &'static str {
        "out_rt"
    }
    fn name(&self) -> &'static str {
        "rt"
    }
    fn open(&self, _: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        Ok(Box::new(RtSink(self.0.clone())))
    }
}

/// Grabador falso: un «fichero» por apertura; tarda `delay` por bloque; falla en el
/// bloque `fail_at` (si se da).
#[derive(Default)]
struct Files {
    files: Vec<Vec<f64>>,
    closed: usize,
    writes: usize,
}
struct RecOut {
    files: Arc<Mutex<Files>>,
    delay: Duration,
    fail_at: Option<usize>,
}
struct RecSink {
    idx: usize,
    files: Arc<Mutex<Files>>,
    delay: Duration,
    fail_at: Option<usize>,
    writes: usize,
}
impl OutputSink for RecSink {
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::I16
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        std::thread::sleep(self.delay);
        self.writes += 1;
        if self.fail_at == Some(self.writes) {
            return Err(Error("disco lleno (simulado)".into()));
        }
        let mut f = self.files.lock().unwrap();
        f.files[self.idx].extend_from_slice(x);
        f.writes += 1;
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        0
    }
    fn set_paused(&mut self, _: bool) {}
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}
impl Drop for RecSink {
    fn drop(&mut self) {
        self.files.lock().unwrap().closed += 1;
    }
}
impl OutputPlugin for RecOut {
    fn id(&self) -> &'static str {
        "out_disk"
    }
    fn name(&self) -> &'static str {
        "rec"
    }
    fn open(&self, _: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        let mut f = self.files.lock().unwrap();
        f.files.push(Vec::new());
        Ok(Box::new(RecSink { idx: f.files.len() - 1, files: self.files.clone(), delay: self.delay, fail_at: self.fail_at, writes: 0 }))
    }
}

struct Rig {
    engine: Engine,
    rt: Arc<Mutex<Rt>>,
    files: Arc<Mutex<Files>>,
    ev: Receiver<Event>,
}

fn rig(tracks: usize, delay: Duration, fail_at: Option<usize>) -> Rig {
    let rt = Arc::new(Mutex::new(Rt::default()));
    let files = Arc::new(Mutex::new(Files::default()));
    let rec: Arc<dyn OutputPlugin> = Arc::new(RecOut { files: files.clone(), delay, fail_at });
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(In));
    reg.add_output(Arc::new(RtOut(rt.clone())));
    let cfg = EngineConfig {
        output: "out_rt".into(),
        device: None,
        eq: EqParams { enabled: false, ..Default::default() },
        volume: 1.0,
        balance: 0.0,
        buffer_ms: 100,
        input: InputConfig::default(),
        recorder: Some(rec),
        crossfade: 0.0,
        fade_curve: Default::default(),
        rg: Default::default(),
        loudness: None,
        dsp: Vec::new(), fx: Default::default(), out: Default::default(),
    };
    let left = AtomicUsize::new(tracks - 1);
    let next = Box::new(move || {
        let n = left.load(Ordering::SeqCst);
        (n > 0).then(|| {
            left.store(n - 1, Ordering::SeqCst);
            format!("{n}.t").into()
        })
    });
    let (tx, ev) = mpsc::channel();
    let engine = Engine::new(reg, cfg, next, Box::new(move |e| {
        let _ = tx.send(e);
    }));
    engine.send(Command::Play("0.t".into()));
    Rig { engine, rt, files, ev }
}

fn wait_finished(ev: &Receiver<Event>, max: Duration) -> Vec<Event> {
    let t = Instant::now();
    let mut seen = Vec::new();
    loop {
        let left = max.saturating_sub(t.elapsed());
        match ev.recv_timeout(left) {
            Ok(Event::Finished) => return seen,
            Ok(e) => seen.push(e),
            Err(_) => panic!("no terminó en {max:?}; eventos: {seen:?}"),
        }
    }
}

fn holes(rt: &Arc<Mutex<Rt>>) -> (usize, f64, f64) {
    let r = rt.lock().unwrap();
    let h: Vec<f64> = r.holes.iter().copied().filter(|&h| h > 0.001).collect();
    (h.len(), h.iter().sum(), h.iter().copied().fold(0.0, f64::max))
}

/// Grabador a 300 ms por bloque, dos pistas: la salida no tiene huecos, el cambio de pista
/// no espera al grabador y al soltar el motor (Quit) se escribe todo, en orden.
#[test]
fn slow_recorder_never_starves_output() {
    let r = rig(2, Duration::from_millis(300), None);
    let t0 = Instant::now();
    let ev = wait_finished(&r.ev, Duration::from_secs(30));
    let play = t0.elapsed();
    let (n, sum, max) = holes(&r.rt);
    eprintln!("reproducción {:.3} s para {:.3} s de audio; huecos >1 ms: {n}, total {:.1} ms, máx {:.1} ms", play.as_secs_f64(), 2.0 * LEN as f64 / FS as f64, sum * 1e3, max * 1e3);
    let recs = ev.iter().filter(|e| matches!(e, Event::RecordingTo(_))).count();
    assert_eq!(recs, 2, "un fichero por pista: {ev:?}");
    let done = ev.iter().filter(|e| matches!(e, Event::RecordingDone(_))).count();
    assert_eq!(done, 2, "aviso de fin de cada fichero: {ev:?}");
    assert!(ev.iter().all(|e| !matches!(e, Event::Error(_))), "{ev:?}");

    let t = Instant::now();
    let Rig { engine, rt, files, .. } = r;
    drop(engine);
    let f = files.lock().unwrap();
    eprintln!("Quit: {:.3} s vaciando la cola del grabador ({} bloques escritos en total)", t.elapsed().as_secs_f64(), f.writes);
    assert_eq!(f.files.len(), 2);
    assert_eq!(f.closed, 2, "los dos ficheros finalizados");
    let main = &rt.lock().unwrap().samples;
    let rec: Vec<f64> = f.files.iter().flatten().copied().collect();
    assert_eq!(rec.len(), main.len(), "grabado = sonado");
    assert!(rec == *main, "mismo contenido y orden que la salida");
    assert!(f.files.iter().all(|x| x.len() >= LEN), "{:?}", f.files.iter().map(Vec::len).collect::<Vec<_>>());
    assert_eq!(n, 0, "huecos en la salida: {n} ({:.1} ms en total)", sum * 1e3);
}

/// Error de disco a mitad: aviso, se deja de grabar y la reproducción sigue sin cortes.
#[test]
fn disk_error_stops_recording_not_playback() {
    let r = rig(3, Duration::from_millis(5), Some(3));
    let ev = wait_finished(&r.ev, Duration::from_secs(30));
    let errs: Vec<&Event> = ev.iter().filter(|e| matches!(e, Event::Error(s) if s.contains("grabación"))).collect();
    assert!(!errs.is_empty(), "sin aviso de error: {ev:?}");
    // Tras el fallo la grabación de esa pista termina; las siguientes vuelven a intentarlo.
    let (n, sum, _) = holes(&r.rt);
    assert_eq!(n, 0, "huecos: {n} ({:.1} ms)", sum * 1e3);
    assert_eq!(r.rt.lock().unwrap().samples.len(), 3 * LEN, "toda la lista sonó");
}
