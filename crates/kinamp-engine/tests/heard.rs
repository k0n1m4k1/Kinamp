//! `Decoder::heard`: el motor informa al decoder de la posición oída y del estado
//! (base de la salida MIDI del sistema). Sink a ritmo de tiempo real.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kinamp_core::*;
use kinamp_dsp::eq::EqParams;
use kinamp_engine::*;

const FS: u32 = 8000;
const LEN: usize = 24000; // 3 s (el decoder va por delante ≤ CHUNK_TARGET + buffer)

type Log = Arc<Mutex<Vec<(Instant, f64, bool)>>>;

struct In(Log);
struct Dec {
    left: usize,
    info: TrackInfo,
    log: Log,
}

impl Decoder for Dec {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let n = self.left.min(400);
        out.extend(std::iter::repeat_n(0.1, n));
        self.left -= n;
        Ok(n)
    }
    fn seek(&mut self, s: f64) -> Result<f64> {
        self.left = LEN - (s * FS as f64) as usize;
        Ok(s)
    }
    fn heard(&mut self, secs: f64, playing: bool) {
        self.log.lock().unwrap().push((Instant::now(), secs, playing));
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
        let info = TrackInfo { duration: Some(3.0), sample_rate: FS, channels: 1, ..Default::default() };
        Ok(Box::new(Dec { left: LEN, info, log: self.0.clone() }))
    }
}

/// Sink que consume a tiempo real: `buffered_frames` baja con el reloj de pared.
struct RtOut;
struct RtSink {
    t0: Option<Instant>,
    written: u64,
    paused_at: Option<Instant>,
    paused_total: Duration,
}
impl RtSink {
    fn played(&self) -> u64 {
        let Some(t0) = self.t0 else { return 0 };
        let now = self.paused_at.unwrap_or_else(Instant::now);
        let el = now.duration_since(t0).saturating_sub(self.paused_total);
        ((el.as_secs_f64() * FS as f64) as u64).min(self.written)
    }
}
impl OutputSink for RtSink {
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 1 }
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::F32
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        self.t0.get_or_insert_with(Instant::now);
        // Buffer de 0,1 s: espera hasta que quepa.
        while self.written - self.played() > (FS / 10) as u64 {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.written += x.len() as u64;
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        (self.written - self.played()) as usize
    }
    fn set_paused(&mut self, p: bool) {
        match (p, self.paused_at) {
            (true, None) => self.paused_at = Some(Instant::now()),
            (false, Some(at)) => {
                self.paused_total += at.elapsed();
                self.paused_at = None;
            }
            _ => {}
        }
    }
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
        Ok(Box::new(RtSink { t0: None, written: 0, paused_at: None, paused_total: Duration::ZERO }))
    }
}

#[test]
fn heard_tracks_wall_clock_and_pause() {
    let log: Log = Arc::default();
    let mut reg = PluginRegistry::default();
    reg.add_input(Arc::new(In(log.clone())));
    reg.add_output(Arc::new(RtOut));
    let cfg = EngineConfig {
        output: "out_rt".into(),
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
    let ev: EventSink = Box::new(move |e| {
        tx.lock().unwrap().send(e).ok();
    });
    let eng = Engine::new(reg, cfg, next, ev);
    eng.send(Command::Play(PathBuf::from("a.t")));
    std::thread::sleep(Duration::from_millis(400));
    let tp = Instant::now();
    eng.send(Command::Pause(true));
    std::thread::sleep(Duration::from_millis(300));
    eng.send(Command::Pause(false));
    loop {
        match rx.recv_timeout(Duration::from_secs(8)).expect("sin Finished") {
            Event::Finished => break,
            Event::Error(e) => panic!("{e}"),
            _ => {}
        }
    }
    drop(eng);
    let l = log.lock().unwrap().clone();
    let t0 = l.first().unwrap().0;
    // Deriva entre posición oída y reloj de pared (descontando la pausa) mientras suena.
    let mut drift = 0f64;
    let mut paused = 0usize;
    for &(t, s, playing) in &l {
        let wall = t.duration_since(t0).as_secs_f64();
        if !playing {
            paused += 1;
            continue;
        }
        let wall = if t > tp + Duration::from_millis(300) { wall - 0.3 } else { wall };
        drift = drift.max((wall - s).abs());
    }
    let pause_pos: Vec<f64> = l.iter().filter(|x| !x.2).map(|x| x.1).collect();
    let spread = pause_pos.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - pause_pos.iter().cloned().fold(f64::INFINITY, f64::min);
    let mono = l.windows(2).all(|w| w[1].1 >= w[0].1);
    println!(
        "llamadas {} (en pausa {paused}), deriva máx. {:.1} ms, posición en pausa {:.3} s (variación {:.2} ms), monótona {mono}",
        l.len(),
        drift * 1e3,
        pause_pos.first().copied().unwrap_or(f64::NAN),
        spread * 1e3
    );
    assert!(paused >= 5, "≥ 5 avisos en 300 ms de pausa");
    assert!(spread == 0.0 && mono);
    // 13 ms fijos (la pausa espera al write de 412 ms) + arranque (diseño del FIR): con el
    // equipo cargado sube de ~30 a ~70 ms.
    assert!(drift < 0.12, "deriva {drift}");
}
