//! Motor de reproducción de Kinamp.
//!
//! Cadena (un hilo propio, todo en f64):
//! `Decoder → mapa de canales → remuestreo (si hace falta) → EQ FIR → sink`
//! con una segunda salida opcional de grabación (tee) que recibe la misma señal
//! post-EQ, sin volumen (el volumen lo aplica el sink del dispositivo).
//!
//! Posición: se mide en frames de salida *oídos* = escritos − en buffer del sink.
//! Cada pista tiene una frontera (frame de salida donde empieza); el título y la
//! posición de la UI cambian cuando la frontera se oye, no cuando se decodifica.
//!
//! Gapless: si la pista siguiente tiene la misma frecuencia y canales, el remuestreador
//! y el EQ no se vacían: la convolución continúa sin costura.
//!
//! Crossfade: cuando a la pista A le quedan ≤ L s, la siguiente (B) se abre con su
//! propio decoder y remuestreador y se mezcla con A *antes* del EQ (lineal: un solo
//! EQ basta). La frontera de pista (título, posición) se sitúa en la mitad del fundido.
//! Desactivado con grabación paralela o salida a disco (cada fichero = una pista).
//!
//! Grabación paralela: el sink de disco se escribe en un hilo propio (`rec::AsyncRec`); la
//! reproducción nunca espera al disco.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kinamp_core::{
    Decoder, InputConfig, OutputPlugin, OutputRequest, OutputSink, PluginRegistry, ReplayGain, StreamSpec, TrackInfo,
};
use kinamp_dsp::{EqParams, FftEq, StreamResampler};

mod chain;
pub use chain::{Chain, DspSlot};
mod rec;
pub use rec::REC_QUEUE_CAP;
use rec::AsyncRec;

/// Frames por iteración de decodificación (como mucho; los decoders dan paquetes).
const CHUNK_TARGET: usize = 4096;
/// Muestras mono guardadas para el analizador (≈1,4 s a 48 kHz).
pub const TAP_LEN: usize = 65536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub state: PlayState,
    pub path: Option<PathBuf>,
    pub info: Option<TrackInfo>,
    /// Posición oída de la pista actual, en segundos.
    pub position: f64,
    pub out_spec: Option<StreamSpec>,
    pub output_name: String,
    pub resampling: Option<(u32, u32)>,
    pub recording: Option<PathBuf>,
    /// Frame de salida oído (índice absoluto, para sincronizar el analizador).
    pub heard_frame: u64,
    /// Instante en que se midió `heard_frame` (la UI extrapola entre publicaciones).
    pub heard_at: Instant,
    /// Ganancia de normalización aplicada a la pista oída (dB) y su origen.
    pub gain: Option<(f64, GainSource)>,
    /// Número de la reproducción oída: cambia con cada pista que empieza, también al repetir la
    /// misma; no cambia con un seek ni al reabrir la salida.
    pub play: u64,
}

/// Normalización de volumen (ReplayGain 2.0, referencia −18 LUFS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RgMode {
    /// Bit-perfect: sin ganancia.
    #[default]
    Off,
    Track,
    /// Álbum si existe; si no, pista.
    Album,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RgConfig {
    pub mode: RgMode,
    /// Preamplificación sobre la ganancia etiquetada (dB).
    pub preamp_db: f64,
    /// Ganancia para pistas sin información (dB).
    pub fallback_db: f64,
    /// Limitar la ganancia para que el pico no supere 0 dBFS.
    pub clip_protect: bool,
}

impl Default for RgConfig {
    fn default() -> Self {
        RgConfig { mode: RgMode::Off, preamp_db: 0.0, fallback_db: 0.0, clip_protect: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GainSource {
    TrackTag,
    AlbumTag,
    /// Medida EBU R128 propia (caché de análisis).
    Scan,
    Fallback,
}

/// Busca ganancias medidas (p. ej. caché de análisis R128) para pistas sin etiquetas.
pub type LoudnessLookup = Arc<dyn Fn(&Path) -> Option<ReplayGain> + Send + Sync>;

impl RgConfig {
    /// Ganancia lineal y su valor/origen para mostrar. `None` = modo apagado.
    pub fn resolve(&self, info: &TrackInfo, scanned: Option<ReplayGain>) -> Option<(f64, f64, GainSource)> {
        if self.mode == RgMode::Off {
            return None;
        }
        let (rg, from_scan) = if info.rg.is_empty() { (scanned.unwrap_or_default(), true) } else { (info.rg, false) };
        let album = (rg.album_gain.map(|g| (g, rg.album_peak)), GainSource::AlbumTag);
        let track = (rg.track_gain.map(|g| (g, rg.track_peak)), GainSource::TrackTag);
        let pick = if self.mode == RgMode::Album { [album, track] } else { [track, album] };
        let (db, peak, src) = match pick.into_iter().find_map(|(v, s)| v.map(|(g, p)| (g, p, s))) {
            Some((g, p, s)) => (g + self.preamp_db, p, if from_scan { GainSource::Scan } else { s }),
            None => (self.fallback_db, None, GainSource::Fallback),
        };
        let mut lin = 10f64.powf(db / 20.0);
        if self.clip_protect
            && let Some(p) = peak.filter(|&p| p > 0.0)
        {
            lin = lin.min(1.0 / p);
        }
        Some((lin, 20.0 * lin.log10(), src))
    }
}

/// Últimas muestras mono post-EQ con su índice absoluto de frame de salida.
pub struct Tap {
    pub buf: Vec<f32>,
    /// Índice absoluto del próximo frame a escribir.
    pub next: u64,
    pub rate: u32,
}

impl Tap {
    /// Copia `n` muestras que terminan en el frame `end` (excluido). `false` si no hay datos.
    pub fn window(&self, end: u64, out: &mut [f32]) -> bool {
        let n = out.len() as u64;
        if end > self.next || end < n || self.next - end + n > TAP_LEN as u64 {
            return false;
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.buf[((end - n + i as u64) % TAP_LEN as u64) as usize];
        }
        true
    }
}

#[derive(Debug, Clone)]
pub struct RecordConfig {
    /// El plugin de disco a usar como destino de la grabación paralela.
    pub enabled: bool,
}

/// Curva del fundido cruzado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FadeCurve {
    /// cos/sin: potencia constante (sin bache de volumen con material no correlado).
    #[default]
    EqualPower,
    /// 1−t / t: amplitud constante (sin pico con material idéntico).
    Linear,
}

impl FadeCurve {
    /// Ganancias (saliente, entrante) en t ∈ [0, 1].
    pub fn gains(self, t: f64) -> (f64, f64) {
        let t = t.clamp(0.0, 1.0);
        match self {
            FadeCurve::EqualPower => {
                let a = t * std::f64::consts::FRAC_PI_2;
                (a.cos(), a.sin())
            }
            FadeCurve::Linear => (1.0 - t, t),
        }
    }
}

pub enum Command {
    Play(PathBuf),
    /// Duración del fundido cruzado en segundos (0 = gapless) y curva.
    SetCrossfade(f64, FadeCurve),
    /// Normalización; se aplica desde la pista siguiente (sin saltos a mitad de pista).
    SetReplayGain(RgConfig),
    Stop,
    Pause(bool),
    Seek(f64),
    SetEq(EqParams),
    /// Cadena de efectos completa (orden, activación, parámetros iniciales).
    SetDsp(Vec<DspSlot>),
    SetFx(FxOptions),
    SetOut(OutOptions),
    /// Parámetro en vivo de un efecto: ("plugin/módulo", clave, valor).
    DspParam(String, String, String),
    SetVolume(f64, f64),
    SetOutput { plugin: String, device: Option<String> },
    SetRecord(bool),
    SetInputConfig(InputConfig),
    /// Soltar el fichero (p. ej. para reescribir sus etiquetas) sin cortar el sonido: el
    /// decoder de esa ruta se cierra y lo ya procesado sigue sonando. Responde `true` si el
    /// motor ya no lo tiene abierto. Hay que mandar después [`Command::Reacquire`].
    Release(PathBuf, Sender<bool>),
    /// Reabrir el fichero soltado con `Release` y seguir decodificando desde donde iba.
    Reacquire(PathBuf),
    Quit,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// La pista empieza a oírse.
    TrackStarted(PathBuf),
    /// Fin de la playlist (el proveedor no dio más pistas).
    Finished,
    Error(String),
    RecordingTo(PathBuf),
    /// Fichero de la grabación paralela cerrado (el hilo escritor termina de vaciar su cola).
    RecordingDone(PathBuf),
    /// Título en vivo de un stream (ICY `StreamTitle`), adelantado lo que vaya el buffer.
    Title(PathBuf, String),
}

/// Devuelve la siguiente pista al terminar la actual (playlist, repeat, shuffle).
pub type NextProvider = Box<dyn FnMut() -> Option<PathBuf> + Send>;
pub type EventSink = Box<dyn Fn(Event) + Send>;

pub struct Engine {
    tx: Sender<Command>,
    status: Arc<Mutex<Status>>,
    tap: Arc<Mutex<Tap>>,
    thread: Option<JoinHandle<()>>,
}

pub struct EngineConfig {
    pub output: String,
    pub device: Option<String>,
    pub eq: EqParams,
    pub volume: f64,
    pub balance: f64,
    pub buffer_ms: u32,
    pub input: InputConfig,
    /// Plugin de salida usado para la grabación paralela (normalmente `out_disk`).
    pub recorder: Option<Arc<dyn OutputPlugin>>,
    /// Fundido cruzado (s; 0 = gapless) y curva.
    pub crossfade: f64,
    pub fade_curve: FadeCurve,
    pub rg: RgConfig,
    pub loudness: Option<LoudnessLookup>,
    /// Cadena de efectos DSP inicial.
    pub dsp: Vec<DspSlot>,
    pub fx: FxOptions,
    pub out: OutOptions,
}

/// Cuándo se añade dither al pasar a enteros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dither {
    /// Solo en salidas de 16 bits o menos, y si la señal ya no cabe exacta en ellos. Con 24 bits el
    /// error de redondeo (−144 dBFS) queda por debajo del ruido de cualquier conversor.
    #[default]
    Auto,
    Always,
    Never,
}

impl Dither {
    /// ¿Hay que añadirlo? `src`: bits de la fuente (`None` = formato con pérdida, sin bits propios);
    /// `altered`: el volumen, el EQ, un efecto… han cambiado las muestras.
    fn wanted(self, altered: bool, src: Option<u32>, dst: u32) -> bool {
        match self {
            Dither::Auto => dst <= 16 && (altered || src.is_none_or(|b| b > dst)),
            Dither::Always => true,
            Dither::Never => false,
        }
    }
}

/// Formato que se entrega a la salida.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OutOptions {
    /// Mezclar a dos canales lo que tenga más (no al convertir a disco).
    pub stereo: bool,
    pub dither: Dither,
}

/// Opciones de la cadena de efectos entera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxOptions {
    /// Techo del limitador final (dBFS); `None` = sin limitador.
    pub limiter: Option<f64>,
}

impl Default for FxOptions {
    fn default() -> Self {
        FxOptions { limiter: Some(chain::LIM_CEIL_DB) }
    }
}

impl Engine {
    pub fn new(reg: PluginRegistry, cfg: EngineConfig, next: NextProvider, events: EventSink) -> Engine {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(Status {
            state: PlayState::Stopped,
            path: None,
            info: None,
            position: 0.0,
            out_spec: None,
            output_name: cfg.output.clone(),
            resampling: None,
            recording: None,
            heard_frame: 0,
            heard_at: Instant::now(),
            gain: None,
            play: 0,
        }));
        let tap = Arc::new(Mutex::new(Tap { buf: vec![0.0; TAP_LEN], next: 0, rate: 48000 }));
        let (st, tp) = (status.clone(), tap.clone());
        let thread = std::thread::Builder::new()
            .name("kinamp-engine".into())
            .spawn(move || {
                let mut w = Worker::new(reg, cfg, next, events, st, tp);
                let slots = w.cfg.dsp.clone();
                w.fx.set_limiter(w.cfg.fx.limiter);
                w.level.set_limiter(None);
                for e in w.configure_dsp(&slots) {
                    (w.events)(Event::Error(e));
                }
                w.run(rx)
            })
            .expect("hilo del motor");
        Engine { tx, status, tap, thread: Some(thread) }
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
    /// Canal de órdenes para otro hilo (p. ej. el que reescribe etiquetas: `Release`/`Reacquire`).
    pub fn sender(&self) -> Sender<Command> {
        self.tx.clone()
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    pub fn tap(&self) -> &Arc<Mutex<Tap>> {
        &self.tap
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Pending {
    /// Número único de la marca (para publicar su info una sola vez).
    id: u64,
    boundary: u64,
    base_secs: f64,
    path: PathBuf,
    info: TrackInfo,
    resampling: Option<(u32, u32)>,
    gain: Option<(f64, GainSource)>,
}

/// Pista entrante durante un fundido cruzado.
struct Fade {
    dec: Option<Box<dyn Decoder>>,
    src: StreamSpec,
    rs: Option<StreamResampler>,
    path: PathBuf,
    info: TrackInfo,
    /// Audio de B ya a la frecuencia/canales de salida, pendiente de mezclar.
    buf: VecDeque<f64>,
    /// Frames de B producidos (posición de B en frames de salida).
    produced: u64,
    /// Frames de la fuente leídos del decoder de B.
    read: u64,
    /// Ganancia lineal de normalización de B.
    gain: f64,
    /// Frames de A que aún suenan solos antes de empezar el fundido (el disparo se
    /// adelanta un bloque de decodificación para empezar en el frame exacto).
    delay: u64,
    /// Longitud del fundido y frames ya mezclados.
    len: u64,
    done: u64,
}

struct Worker {
    reg: PluginRegistry,
    cfg: EngineConfig,
    next: NextProvider,
    events: EventSink,
    status: Arc<Mutex<Status>>,
    tap: Arc<Mutex<Tap>>,

    state: PlayState,
    dec: Option<Box<dyn Decoder>>,
    /// Decoder que llegó a EOF pero cuyo audio aún suena (el decoder va por delante lo
    /// que haya en cola + buffer de salida). Vive hasta que su marca deja de ser la
    /// oída, para que `Decoder::heard` cubra la pista hasta el final (salida MIDI).
    ended: Option<(PathBuf, Box<dyn Decoder>)>,
    src: Option<StreamSpec>,
    /// Ruta e info de la pista que se está decodificando.
    cur: Option<(PathBuf, TrackInfo)>,
    sink: Option<Box<dyn OutputSink>>,
    /// Grabación paralela (hilo escritor propio).
    rec: Option<AsyncRec>,
    /// Bits por muestra de la grabación abierta.
    rec_bits: u32,
    /// Grabaciones cerradas que aún escriben su cola; se esperan al salir (nunca truncar).
    closing: Vec<JoinHandle<()>>,
    rec_path: Option<PathBuf>,
    rs: Option<StreamResampler>,
    eq: Option<FftEq>,
    /// Efectos DSP tras el EQ.
    /// Volumen continuo (módulo [`LEVEL_KEY`]), antes del EQ.
    level: Chain,
    level_buf: Vec<f64>,
    fx: Chain,
    fx_buf: Vec<f64>,
    /// Frames entregados al sink.
    written: u64,
    /// Última vez que se reabrió la salida tras un fallo del dispositivo (ver `recover_output`).
    recovered: Option<Instant>,
    /// Frames procesados (entregados + en `outq`). Índice del analizador y de las fronteras.
    queued: u64,
    /// Audio procesado pendiente de entregar al sink (entrelazado) y posición de lectura.
    outq: Vec<f64>,
    outq_pos: usize,
    /// Fronteras de pista pendientes/actual (la última con boundary ≤ oído es la actual).
    marks: VecDeque<Pending>,
    /// Fin de playlist: cola vaciada, esperando a que el sink termine de sonar.
    draining: bool,
    /// Marca de la última pista anunciada con `TrackStarted`.
    shown: Option<u64>,
    /// Contador de marcas y la última cuya ruta/info se publicó en `Status`.
    mark_seq: u64,
    published_mark: u64,

    raw: Vec<f64>,
    mapped: Vec<f64>,
    res: Vec<f64>,
    out: Vec<f64>,
    mix: Vec<f64>,
    /// Ganancia lineal de normalización de la pista que se decodifica.
    gain: f64,

    /// Frames de salida producidos por la pista que se decodifica (para el disparo del fundido).
    a_out: u64,
    /// Posición del decoder actual en la fuente: segundos base (último seek) + frames leídos.
    dec_base: f64,
    dec_frames: u64,
    /// Fichero soltado con `Command::Release`: ruta y segundo de la fuente por el que iba.
    held: Option<(PathBuf, f64)>,
    fade: Option<Fade>,
    /// Rampa de entrada pendiente tras terminar A a mitad de fundido: (hechos, longitud).
    ramp: Option<(u64, u64)>,
    /// Ya se intentó abrir la siguiente para esta pista (no reintentar cada paso).
    fade_tried: bool,
    /// Siguiente pista ya pedida al proveedor y no usada (fundido cancelado por un seek).
    next_path: Option<PathBuf>,
}

/// Posición de cada canal según cuántos hay (orden habitual de WAV y FLAC):
/// 0 FL, 1 FR, 2 FC, 3 LFE, 4 BL, 5 BR, 6 SL, 7 SR, 8 BC.
fn layout(n: usize) -> &'static [usize] {
    match n {
        0..=2 => &[0, 1],
        3 => &[0, 1, 2],
        4 => &[0, 1, 4, 5],
        5 => &[0, 1, 2, 4, 5],
        6 => &[0, 1, 2, 3, 4, 5],
        7 => &[0, 1, 2, 3, 8, 6, 7],
        _ => &[0, 1, 2, 3, 4, 5, 6, 7],
    }
}

/// Pasa de `from` a `to` canales. Lo que no existe en el destino se reparte entre sus vecinos a
/// −3 dB (ITU-R BS.775; el LFE se descarta) y se baja el conjunto lo justo para no recortar.
/// `stereo`: todo a los dos primeros canales, aunque el dispositivo tenga más.
fn map_channels(x: &[f64], from: usize, to: usize, stereo: bool, out: &mut Vec<f64>) {
    out.clear();
    if from == to && !(stereo && to > 2) {
        out.extend_from_slice(x);
        return;
    }
    out.reserve(x.len() / from * to);
    if to == 1 {
        out.extend(x.chunks_exact(from).map(|f| f.iter().sum::<f64>() / from as f64));
        return;
    }
    const K: f64 = std::f64::consts::FRAC_1_SQRT_2;
    let s = layout(from);
    let d = &layout(to)[..if stereo { 2 } else { layout(to).len() }];
    let at = |p: usize| d.iter().position(|&q| q == p);
    // m[destino][origen]
    let mut m = [[0.0; 8]; 8];
    if from == 1 {
        (m[0][0], m[1][0]) = (1.0, 1.0);
    } else {
        for (i, &p) in s.iter().enumerate().take(from) {
            if let Some(o) = at(p) {
                m[o][i] = 1.0;
                continue;
            }
            // Vecino directo: lateral ↔ trasero; a plena ganancia si en el origen no hay otro ahí.
            let twin = [0, 1, 2, 3, 6, 7, 4, 5, 8][p];
            match p {
                3 => {}
                4..=7 => match at(twin) {
                    Some(o) => m[o][i] = if s.contains(&twin) { K } else { 1.0 },
                    None => m[p % 2][i] = K,
                },
                8 => {
                    let (o, g) = at(4).or(at(6)).map_or((0, 0.5), |o| (o, K));
                    (m[o][i], m[o + 1][i]) = (g, g);
                }
                _ => (m[0][i], m[1][i]) = (K, K),
            }
        }
    }
    let norm = 1.0 / m.iter().map(|r| r.iter().sum::<f64>()).fold(1.0, f64::max);
    for f in x.chunks_exact(from) {
        for o in 0..to {
            out.push(m.get(o).map_or(0.0, |r| norm * f.iter().zip(r).map(|(a, b)| a * b).sum::<f64>()));
        }
    }
}

/// Módulo del volumen continuo: lo maneja Preferencias → Volumen, no la lista de efectos.
pub const LEVEL_KEY: &str = "dsp_koni/leveler";

/// Volumen continuo → EQ → efectos. Función libre: los llamadores tienen `&self.mix`/`&self.res` prestados.
fn post(level: &mut Chain, lbuf: &mut Vec<f64>, eq: &mut Option<FftEq>, fx: &mut Chain, buf: &mut Vec<f64>, input: &[f64], out: &mut Vec<f64>) {
    // El volumen continuo va antes del EQ, como ReplayGain: no deshace lo que suben el EQ o los efectos.
    let leveled = level.is_active();
    let input = if leveled {
        lbuf.clear();
        level.process(input, lbuf);
        &lbuf[..]
    } else {
        input
    };
    if !fx.is_active() {
        match eq.as_mut() {
            Some(e) => {
                let n = out.len();
                e.process(input, out);
                if leveled || e.is_active() {
                    fx.limit(&mut out[n..]);
                }
            }
            None => {
                let n = out.len();
                out.extend_from_slice(input);
                if leveled {
                    fx.limit(&mut out[n..]);
                }
            }
        }
        return;
    }
    buf.clear();
    match eq.as_mut() {
        Some(e) => e.process(input, buf),
        None => buf.extend_from_slice(input),
    }
    fx.process(buf, out);
}

impl Worker {
    fn new(
        reg: PluginRegistry,
        cfg: EngineConfig,
        next: NextProvider,
        events: EventSink,
        status: Arc<Mutex<Status>>,
        tap: Arc<Mutex<Tap>>,
    ) -> Self {
        Worker {
            reg,
            cfg,
            next,
            events,
            status,
            tap,
            state: PlayState::Stopped,
            dec: None,
            ended: None,
            src: None,
            cur: None,
            sink: None,
            rec: None,
            rec_bits: 16,
            closing: Vec::new(),
            rec_path: None,
            rs: None,
            eq: None,
            level: Chain::default(),
            level_buf: Vec::new(),
            fx: Chain::default(),
            fx_buf: Vec::new(),
            written: 0,
            recovered: None,
            queued: 0,
            outq: Vec::new(),
            outq_pos: 0,
            marks: VecDeque::new(),
            draining: false,
            shown: None,
            mark_seq: 0,
            published_mark: 0,
            raw: Vec::new(),
            mapped: Vec::new(),
            res: Vec::new(),
            out: Vec::new(),
            mix: Vec::new(),
            gain: 1.0,
            a_out: 0,
            dec_base: 0.0,
            dec_frames: 0,
            held: None,
            fade: None,
            ramp: None,
            fade_tried: false,
            next_path: None,
        }
    }

    fn run(mut self, rx: Receiver<Command>) {
        loop {
            let has_q = self.outq_pos < self.outq.len();
            let busy = self.state == PlayState::Playing && (self.dec.is_some() || has_q);
            if self.draining && !has_q && self.state == PlayState::Playing {
                let left = self.sink.as_ref().map(|s| s.buffered_frames()).unwrap_or(0);
                if left == 0 {
                    // Margen para el buffer interno del dispositivo (no observable desde cpal).
                    std::thread::sleep(Duration::from_millis(60));
                    self.stop();
                    (self.events)(Event::Finished);
                }
            }
            let cmd = if busy {
                rx.try_recv().map_err(|e| match e {
                    std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                    std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                })
            } else {
                // Parado no hay audio que mover: despertar menos (10 veces/s, antes 33). En pausa
                // se sigue avisando a la entrada de la posición oída (`heard`) al ritmo normal.
                let ms = match self.state {
                    PlayState::Stopped if self.rec.is_none() => 100,
                    _ => 30,
                };
                rx.recv_timeout(Duration::from_millis(ms))
            };
            match cmd {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(c) => {
                    self.handle(c);
                    continue; // vaciar todos los comandos antes de procesar audio
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            let from_sink = busy && has_q;
            let r = if !busy {
                Ok(())
            } else if has_q {
                self.pump()
            } else {
                self.step()
            };
            if let Err(e) = r {
                // La salida falló (dispositivo desconectado, o Windows cambió su formato o el
                // dispositivo por defecto): se reabre y sigue donde iba. Si no se puede, se avisa y
                // se cierra, para que el próximo Play la abra de nuevo.
                if !(from_sink && self.recover_output()) {
                    (self.events)(Event::Error(e));
                    self.stop();
                    if from_sink {
                        self.close_sink();
                    }
                }
            }
            self.poll_rec();
            self.publish();
        }
        self.stop();
        // Quit/drop del motor: las grabaciones terminan de escribirse y se finalizan.
        for h in self.closing.drain(..) {
            let _ = h.join();
        }
    }

    /// Cierra la grabación sin esperar al disco: el hilo escritor vacía su cola y finaliza.
    fn close_rec(&mut self) {
        if let Some(r) = self.rec.take() {
            self.closing.extend(r.close());
            if let Some(p) = self.rec_path.take() {
                (self.events)(Event::RecordingDone(p));
            }
        }
        self.closing.retain(|h| !h.is_finished());
    }

    /// Error del hilo escritor (disco lleno, USB retirado…): aviso y se deja de grabar;
    /// la reproducción sigue.
    fn poll_rec(&mut self) {
        if let Some(e) = self.rec.as_ref().and_then(|r| r.error()) {
            (self.events)(Event::Error(e));
            self.close_rec();
            self.status.lock().unwrap().recording = None;
        }
    }

    fn handle(&mut self, c: Command) {
        match c {
            Command::SetReplayGain(r) => self.cfg.rg = r,
            Command::SetCrossfade(s, c) => {
                self.cfg.crossfade = s.clamp(0.0, 30.0);
                self.cfg.fade_curve = c;
            }
            Command::Play(p) => {
                self.stop();
                self.next_path = None;
                if let Err(e) = self.start(p, true) {
                    (self.events)(Event::Error(e));
                    self.stop();
                }
            }
            Command::Stop => self.stop(),
            Command::Pause(p) => {
                self.set_pause(p);
            }
            Command::Seek(t) => {
                if let Err(e) = self.seek(t) {
                    (self.events)(Event::Error(e));
                }
            }
            Command::SetFx(o) => {
                self.cfg.fx = o;
                self.fx.set_limiter(o.limiter);
            }
            Command::SetOut(o) => {
                let reopen = o.stereo != self.cfg.out.stereo && self.cfg.output != "out_disk";
                self.cfg.out = o;
                if reopen {
                    self.reopen_output();
                } else {
                    self.update_dither();
                }
            }
            Command::SetDsp(slots) => {
                for e in self.configure_dsp(&slots) {
                    (self.events)(Event::Error(e));
                }
                self.cfg.dsp = slots;
                self.update_dither();
            }
            Command::DspParam(key, k, v) => {
                if let Some(s) = self.cfg.dsp.iter_mut().find(|s| s.key == key) {
                    match s.params.iter_mut().find(|p| p.0 == k) {
                        Some(p) => p.1 = v.clone(),
                        None => s.params.push((k.clone(), v.clone())),
                    }
                }
                self.fx.set_param(&key, &k, &v);
                self.level.set_param(&key, &k, &v);
            }
            Command::SetEq(p) => {
                self.cfg.eq = p.clone();
                let reset = self.eq.as_mut().map(|eq| eq.set_params(p)).unwrap_or(false);
                self.update_dither();
                // Cambio de fase/longitud: el EQ perdió su historia → re-seek en el sitio (en
                // directo no: se sigue con el EQ nuevo desde donde va).
                if reset && !self.live() {
                    let pos = self.position();
                    let _ = self.seek(pos);
                }
            }
            Command::SetVolume(v, b) => {
                self.cfg.volume = v;
                self.cfg.balance = b;
                if let Some(s) = self.sink.as_mut() {
                    s.set_volume(v, b);
                }
                self.update_dither();
            }
            Command::SetOutput { plugin, device } => {
                self.cfg.output = plugin;
                self.cfg.device = device;
                self.reopen_output();
            }
            Command::SetRecord(on) => {
                self.cfg.recorder = if on { self.cfg.recorder.take().or_else(|| self.reg.output("out_disk")) } else { None };
                if !on {
                    self.close_rec();
                    self.update_dither();
                    self.status.lock().unwrap().recording = None;
                } else if self.rec.is_none()
                    && let Some((p, i)) = self.cur.clone()
                {
                    self.open_recorder(&p, &i);
                }
            }
            Command::SetInputConfig(c) => self.cfg.input = c,
            Command::Release(p, reply) => {
                let _ = reply.send(self.release(&p));
            }
            Command::Reacquire(p) => {
                if let Err(e) = self.reacquire(&p) {
                    (self.events)(Event::Error(e));
                    self.stop();
                }
            }
            Command::Quit => {}
        }
    }

    /// Cierra la salida y, si sonaba algo, sigue donde iba con la configuración nueva.
    fn reopen_output(&mut self) {
        if let Err(e) = self.try_reopen_output() {
            (self.events)(Event::Error(e));
        }
    }

    fn try_reopen_output(&mut self) -> Result<(), String> {
        self.restart_audible(true, None)
    }

    fn set_pause(&mut self, p: bool) {
        if self.state != PlayState::Stopped {
            self.state = if p { PlayState::Paused } else { PlayState::Playing };
            if let Some(s) = self.sink.as_mut() {
                s.set_paused(p);
            }
            self.status.lock().unwrap().state = self.state;
        }
    }

    /// Índice en `marks` de la pista que se oye (la última frontera ya alcanzada).
    fn audible_index(&self) -> usize {
        let heard = self.heard();
        self.marks.iter().rposition(|m| m.boundary <= heard).unwrap_or(0)
    }

    /// Vuelve a abrir la pista que se oye (no la que ya se decodifica por delante, en gapless o en
    /// un fundido) en `at` o donde iba, conservando la pausa y su número de reproducción (no es
    /// una escucha nueva). La siguiente que ya se había pedido al proveedor no se pierde.
    /// `reopen`: cerrar también la salida (cambio de salida o fallo del dispositivo).
    fn restart_audible(&mut self, reopen: bool, at: Option<f64>) -> Result<(), String> {
        let i = self.audible_index();
        let audible = self.marks.get(i).filter(|_| self.state != PlayState::Stopped).map(|m| {
            let pos = m.base_secs + self.heard().saturating_sub(m.boundary) as f64 / self.out_rate();
            (m.path.clone(), at.unwrap_or(pos), m.id)
        });
        let next = self.marks.get(i + 1).map(|m| m.path.clone());
        let paused = self.state == PlayState::Paused;
        self.stop();
        if reopen {
            self.close_sink();
        }
        let Some((path, pos, id)) = audible else { return Ok(()) };
        self.start(path, true)?;
        if next.is_some() {
            self.next_path = next;
        }
        if let Some(m) = self.marks.back_mut() {
            m.id = id;
        }
        self.shown = Some(id);
        if pos > 0.0 && !self.live() {
            let _ = self.seek(pos);
        }
        if paused {
            self.set_pause(true);
        }
        Ok(())
    }

    /// Tras un fallo del dispositivo, reabre la salida y sigue sonando. Como mucho un intento cada
    /// 5 s: si el dispositivo vuelve a fallar enseguida, se deja de insistir (`false`).
    fn recover_output(&mut self) -> bool {
        let now = Instant::now();
        if self.recovered.is_some_and(|t| now.duration_since(t) < Duration::from_secs(5)) {
            return false;
        }
        self.recovered = Some(now);
        // Windows avisa antes de terminar el cambio (dispositivo por defecto, formato): margen breve.
        std::thread::sleep(Duration::from_millis(250));
        self.try_reopen_output().is_ok() && self.sink.is_some()
    }

    fn stereo(&self) -> bool {
        self.cfg.out.stereo && self.cfg.output != "out_disk"
    }

    /// Cierra lo que el motor tenga abierto de `p`. `false` si no se puede soltar sin cortar
    /// (la pista entra en un fundido cruzado en este momento).
    fn release(&mut self, p: &Path) -> bool {
        if self.fade.as_ref().is_some_and(|f| f.path == p) {
            return false;
        }
        if self.ended.as_ref().is_some_and(|e| e.0 == p) {
            self.ended = None;
        }
        if self.cur.as_ref().is_some_and(|c| c.0 == p) && self.dec.is_some() {
            if let Some(src) = self.src {
                let secs = self.dec_base + self.dec_frames as f64 / src.sample_rate.max(1) as f64;
                self.dec = None;
                self.held = Some((p.to_path_buf(), secs));
            }
        }
        true
    }

    /// Vuelve a abrir el fichero soltado y sigue donde iba, sin vaciar la cadena.
    fn reacquire(&mut self, p: &Path) -> Result<(), String> {
        let Some((hp, secs)) = self.held.take() else { return Ok(()) };
        if hp != p {
            self.held = Some((hp, secs));
            return Ok(());
        }
        let mut dec = self.open_decoder(p)?;
        if dec.spec() != self.src.ok_or("sin formato")? {
            return Err(format!("{}: el formato cambió al reabrir", p.display()));
        }
        let actual = if secs > 0.0 { dec.seek(secs).map_err(|e| e.to_string())? } else { 0.0 };
        (self.dec_base, self.dec_frames) = (actual, 0);
        self.dec = Some(dec);
        Ok(())
    }

    fn position(&self) -> f64 {
        self.status.lock().unwrap().position
    }

    fn heard(&self) -> u64 {
        let buffered = self.sink.as_ref().map(|s| s.buffered_frames() as u64).unwrap_or(0);
        self.written.saturating_sub(buffered)
    }

    fn close_sink(&mut self) {
        self.sink = None;
        self.status.lock().unwrap().out_spec = None;
    }

    fn open_decoder(&self, path: &Path) -> Result<Box<dyn Decoder>, String> {
        let plugin = self.reg.input_for(path).ok_or_else(|| format!("formato no soportado: {}", path.display()))?;
        plugin.open(path, &self.cfg.input).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn open_recorder(&mut self, path: &Path, info: &TrackInfo) {
        // Con la salida a disco activa la grabación paralela sería el mismo fichero dos veces
        // («Pista.flac» y «Pista (2).flac», medido 05-12).
        if self.cfg.output == "out_disk" {
            return;
        }
        let (Some(rp), Some(sink)) = (self.cfg.recorder.clone(), self.sink.as_ref()) else { return };
        let req = OutputRequest {
            device: None,
            preferred: sink.spec(),
            track: Some((path.to_path_buf(), info.clone())),
            buffer_ms: 0,
        };
        match rp.open(&req) {
            Ok(r) => {
                let bits = r.format().bits();
                // Nunca soltar un `AsyncRec` abierto con `=`: su Drop espera al disco.
                self.close_rec();
                self.rec = Some(AsyncRec::new(r, REC_QUEUE_CAP));
                self.rec_bits = bits;
                self.update_dither();
                self.rec_path = Some(path.to_path_buf());
                (self.events)(Event::RecordingTo(path.to_path_buf()));
                self.status.lock().unwrap().recording = Some(path.to_path_buf());
            }
            Err(e) => (self.events)(Event::Error(format!("grabación: {e}"))),
        }
    }

    /// Abre una pista. `fresh` = arranque/seek (vacía la cadena); `false` = transición gapless.
    fn start(&mut self, path: PathBuf, fresh: bool) -> Result<(), String> {
        let dec = self.open_decoder(&path)?;
        let spec = dec.spec();
        let info = dec.info().clone();
        // Salidas bit-perfect: reabrir a la frecuencia de la pista nueva si la admiten.
        let want = StreamSpec { channels: if self.stereo() { spec.channels.min(2) } else { spec.channels }, ..spec };
        let per_track_sink = self.cfg.output == "out_disk" || (!fresh && self.sink.as_ref().is_some_and(|s| s.wants_reopen(want)));
        let same_fmt = self.src == Some(spec);

        // Con grabación activa se vacía la cadena entre pistas: cada fichero contiene
        // exactamente su pista (se sacrifica el gapless del dispositivo en ese caso).
        let recording = self.rec.is_some();
        if !fresh && (!same_fmt || per_track_sink || recording) {
            self.flush_chain()?;
            if per_track_sink {
                self.pump_all()?;
                if let Some(s) = self.sink.as_mut() {
                    s.drain();
                }
                self.close_sink();
            }
        }
        if self.sink.is_none() {
            let plugin = self.reg.output(&self.cfg.output).ok_or_else(|| format!("salida no registrada: {}", self.cfg.output))?;
            let req = OutputRequest {
                device: self.cfg.device.clone(),
                preferred: want,
                track: Some((path.clone(), info.clone())),
                buffer_ms: self.cfg.buffer_ms,
            };
            let mut s = plugin.open(&req).map_err(|e| e.to_string())?;
            s.set_volume(self.cfg.volume, self.cfg.balance);
            self.status.lock().unwrap().output_name = plugin.name().to_string();
            self.sink = Some(s);
            self.rs = None;
            self.eq = None;
        }
        let out = self.sink.as_ref().unwrap().spec();
        if fresh || !same_fmt || self.eq.is_none() {
            self.rs = if spec.sample_rate != out.sample_rate {
                Some(StreamResampler::new(spec.sample_rate, out.sample_rate, out.channels as usize)?)
            } else {
                None
            };
            if self.eq.as_ref().map(|e| e.sample_rate() != out.sample_rate as f64 || e.channels() != out.channels as usize).unwrap_or(true) {
                self.eq = Some(FftEq::new(out.sample_rate as f64, out.channels as usize, self.cfg.eq.clone()));
            } else if let Some(eq) = self.eq.as_mut() {
                eq.reset();
            }
            self.fx.prepare(out.sample_rate, out.channels as usize);
            self.level.prepare(out.sample_rate, out.channels as usize);
            if fresh {
                self.fx.reset();
                self.level.reset();
            }
        }
        // Frontera: lo que aún retienen remuestreador y EQ pertenece a la pista anterior.
        let pend_out = self.eq.as_ref().map(|e| e.pending_frames()).unwrap_or(0)
            + self.fx.pending_frames()
            + self
                .rs
                .as_ref()
                .map(|r| (r.pending_in_frames() * out.sample_rate as f64 / spec.sample_rate as f64).round() as u64)
                .unwrap_or(0);
        if fresh {
            self.marks.clear();
            self.shown = None;
        }
        let resampling = self.rs.as_ref().map(|r| r.rates());
        let g = self.gain_for(&path, &info);
        self.gain = g.map(|x| x.0).unwrap_or(1.0);
        let gain = g.map(|x| (x.1, x.2));
        self.mark_seq += 1;
        self.marks.push_back(Pending { id: self.mark_seq, boundary: self.queued + pend_out, base_secs: 0.0, path: path.clone(), info: info.clone(), resampling, gain });
        self.src = Some(spec);
        self.dec = Some(dec);
        (self.dec_base, self.dec_frames) = (0.0, 0);
        self.a_out = 0;
        self.fade_tried = false;
        self.close_rec();
        self.cur = Some((path.clone(), info.clone()));
        self.open_recorder(&path, &info);
        self.state = PlayState::Playing;
        if let Some(s) = self.sink.as_mut() {
            s.set_paused(false);
        }
        self.update_dither();
        let mut st = self.status.lock().unwrap();
        st.state = PlayState::Playing;
        st.out_spec = Some(out);
        Ok(())
    }

    fn gain_for(&self, path: &Path, info: &TrackInfo) -> Option<(f64, f64, GainSource)> {
        let scanned = if info.rg.is_empty() { self.cfg.loudness.as_ref().and_then(|f| f(path)) } else { None };
        self.cfg.rg.resolve(info, scanned)
    }

    /// Reparte los módulos: el de volumen continuo antes del EQ y el resto en la cadena.
    fn configure_dsp(&mut self, slots: &[DspSlot]) -> Vec<String> {
        let (level, fx): (Vec<_>, Vec<_>) = slots.iter().cloned().partition(|s| s.key == LEVEL_KEY);
        let mut errors = self.level.configure(&level, &self.reg);
        errors.extend(self.fx.configure(&fx, &self.reg));
        errors
    }

    /// Volumen continuo, EQ y cadena de efectos sobre `input` (añade a `out`).
    fn post(&mut self, input: &[f64], out: &mut Vec<f64>) {
        post(&mut self.level, &mut self.level_buf, &mut self.eq, &mut self.fx, &mut self.fx_buf, input, out);
    }

    fn update_dither(&mut self) {
        // El volumen se aplica tras la cadena, pero la grabación y el disco no lo llevan.
        let full = self.rec.is_some() || self.cfg.output == "out_disk";
        self.fx.set_volume(if full { 1.0 } else { self.cfg.volume });
        let mode = self.cfg.out.dither;
        let chans = self.sink.as_ref().map(|s| s.spec().channels);
        let mixed = self.src.zip(chans).is_some_and(|(s, o)| s.channels > if self.stereo() { o.min(2) } else { o });
        let altered = mixed || self.gain != 1.0 || self.rs.is_some() || self.eq.as_ref().map(|e| e.is_active()).unwrap_or(false) || self.fx.is_active() || self.level.is_active();
        let src = self.cur.as_ref().and_then(|c| c.1.bits_per_sample);
        let on = |altered: bool, dst: u32| mode.wanted(altered, src, dst);
        if let Some(s) = self.sink.as_mut() {
            s.set_dither(on(altered || self.cfg.volume < 1.0 || self.cfg.balance != 0.0, s.format().bits()));
        }
        if let Some(r) = self.rec.as_mut() {
            r.set_dither(on(altered, self.rec_bits));
        }
    }

    fn stop(&mut self) {
        self.discard_output();
        self.fade = None;
        self.ramp = None;
        self.dec = None;
        self.held = None;
        self.ended = None;
        self.cur = None;
        self.close_rec(); // el hilo escritor termina y finaliza el fichero
        self.src = None;
        if let Some(e) = self.eq.as_mut() {
            e.reset();
        }
        self.fx.reset();
        self.level.reset();
        if let Some(r) = self.rs.as_mut() {
            r.reset();
        }
        self.marks.clear();
        self.shown = None;
        self.draining = false;
        self.state = PlayState::Stopped;
        if self.cfg.output == "out_disk" {
            self.close_sink();
        }
        let mut st = self.status.lock().unwrap();
        st.state = PlayState::Stopped;
        st.position = 0.0;
        st.recording = None;
    }

    /// Entrada en directo (radio, FM, stream sin duración): no hay posición a la que volver.
    /// Un seek ahí podía leer hacia delante a ritmo real y bloquear el motor tantos segundos
    /// como se llevase escuchando (QA 05-12). Vale para cualquier plugin de entrada.
    fn live(&self) -> bool {
        self.dec.as_ref().is_some_and(|d| d.info().duration.is_none())
    }

    fn seek(&mut self, t: f64) -> Result<(), String> {
        if self.live() {
            return Err("en directo: sin búsqueda".into());
        }
        // Se oye una pista que ya no se decodifica: terminó de leerse (el final aún suena) o la
        // siguiente ya entró por delante (gapless). Se vuelve a abrir la que se oye.
        let decoding = self.marks.len().saturating_sub(1 + self.fade.is_some() as usize);
        if self.state != PlayState::Stopped && self.held.is_none() && !self.marks.is_empty() && (self.dec.is_none() || self.audible_index() != decoding) {
            return self.restart_audible(false, Some(t));
        }
        let Some(dec) = self.dec.as_mut() else { return Ok(()) };
        let actual = dec.seek(t).map_err(|e| e.to_string())?;
        (self.dec_base, self.dec_frames) = (actual, 0);
        if let Some(f) = self.fade.take() {
            // Fundido cancelado: B no se pierde, será la siguiente.
            self.next_path = Some(f.path);
        }
        self.ramp = None;
        self.fade_tried = false;
        self.a_out = (actual * self.out_rate()).round() as u64;
        self.discard_output();
        self.ended = None;
        if let Some(e) = self.eq.as_mut() {
            e.reset();
        }
        self.fx.reset();
        self.level.reset();
        if let Some(r) = self.rs.as_mut() {
            r.reset();
        }
        // Solo queda la pista actual (la que se decodifica), anclada en la nueva posición.
        let cur_path = self.cur.as_ref().map(|c| c.0.clone());
        while self.marks.len() > 1 && self.marks.back().map(|m| Some(&m.path) != cur_path.as_ref()).unwrap_or(false) {
            self.marks.pop_back();
        }
        if let Some(mut m) = self.marks.pop_back() {
            m.boundary = self.queued;
            m.base_secs = actual;
            self.marks.clear();
            self.marks.push_back(m);
        }
        Ok(())
    }

    /// Vacía remuestreador y EQ (fin de stream o cambio de formato) y lo escribe.
    fn flush_chain(&mut self) -> Result<(), String> {
        let mut tail = std::mem::take(&mut self.out);
        tail.clear();
        if let Some(r) = self.rs.as_mut() {
            let mut t = Vec::new();
            r.finish(&mut t);
            if self.level.is_active() {
                let mut l = Vec::with_capacity(t.len());
                self.level.process(&t, &mut l);
                t = l;
            }
            match self.eq.as_mut() {
                Some(eq) => eq.process(&t, &mut tail),
                None => tail.extend_from_slice(&t),
            }
        }
        if let Some(eq) = self.eq.as_mut() {
            eq.finish(&mut tail);
        }
        // Colas de los efectos (reverb, lookahead), tras el EQ.
        let mut fxo = Vec::new();
        self.fx.finish(&tail, &mut fxo);
        tail = fxo;
        let r = self.write_out(&tail);
        self.out = tail;
        r
    }

    /// Encola audio procesado: analizador y grabación lo reciben ya; el sink, vía `pump`.
    fn write_out(&mut self, x: &[f64]) -> Result<(), String> {
        if x.is_empty() {
            return Ok(());
        }
        let Some(sink) = self.sink.as_ref() else { return Ok(()) };
        let ch = sink.spec().channels as usize;
        {
            let mut tap = self.tap.lock().unwrap();
            tap.rate = sink.spec().sample_rate;
            let mut idx = self.queued;
            for f in x.chunks_exact(ch) {
                tap.buf[(idx % TAP_LEN as u64) as usize] = (f.iter().sum::<f64>() / ch as f64) as f32;
                idx += 1;
            }
            tap.next = idx;
        }
        self.queued += (x.len() / ch) as u64;
        // Copia al hilo escritor: no espera al disco.
        if let Some(r) = self.rec.as_mut()
            && let Err(e) = r.write(x)
        {
            (self.events)(Event::Error(e));
            self.close_rec();
            self.status.lock().unwrap().recording = None;
        }
        if self.outq_pos == self.outq.len() {
            self.outq.clear();
            self.outq_pos = 0;
        }
        self.outq.extend_from_slice(x);
        Ok(())
    }

    /// Entrega ≤ 2048 frames al sink. El bloqueo por contrapresión queda acotado a
    /// ~43 ms (48 kHz): los comandos se atienden entre trozos.
    fn pump(&mut self) -> Result<(), String> {
        let Some(sink) = self.sink.as_mut() else {
            self.outq.clear();
            self.outq_pos = 0;
            return Ok(());
        };
        let ch = sink.spec().channels as usize;
        let end = (self.outq_pos + 2048 * ch).min(self.outq.len());
        sink.write(&self.outq[self.outq_pos..end]).map_err(|e| e.to_string())?;
        self.written += ((end - self.outq_pos) / ch) as u64;
        self.outq_pos = end;
        Ok(())
    }

    /// Entrega todo lo encolado (salidas a fichero antes de cerrarlas).
    fn pump_all(&mut self) -> Result<(), String> {
        while self.outq_pos < self.outq.len() && self.sink.is_some() {
            self.pump()?;
        }
        Ok(())
    }

    /// Descarta lo encolado y lo que tenga el sink (seek, stop).
    fn discard_output(&mut self) {
        if let Some(s) = self.sink.as_mut() {
            s.flush();
        }
        self.outq.clear();
        self.outq_pos = 0;
        self.written = self.heard();
        self.queued = self.written;
        if let Ok(mut t) = self.tap.lock() {
            t.next = self.queued;
        }
    }

    fn out_rate(&self) -> f64 {
        self.sink.as_ref().map(|s| s.spec().sample_rate).unwrap_or(48000) as f64
    }

    /// ¿Toca empezar el fundido? Abre B cuando a A le quedan ≤ L s.
    fn maybe_begin_fade(&mut self) {
        if self.fade.is_some() || self.fade_tried || self.cfg.crossfade <= 0.0 || self.rec.is_some() || self.cfg.output == "out_disk" {
            return;
        }
        let Some(dur) = self.cur.as_ref().and_then(|c| c.1.duration) else { return };
        let rate = self.out_rate();
        let rem = dur * rate - self.a_out as f64;
        let l = self.cfg.crossfade * rate;
        // Margen: 2 bloques de decodificación en frames de salida.
        let ratio = self.src.map(|s| rate / s.sample_rate as f64).unwrap_or(1.0).max(1.0);
        let ahead = 2.0 * CHUNK_TARGET as f64 * ratio;
        if rem > l + ahead {
            return;
        }
        self.fade_tried = true;
        // Menos de 0,25 s restante: no merece fundido (transición gapless normal).
        if rem < 0.25 * rate {
            return;
        }
        let len = rem.min(l).round() as u64;
        let delay = (rem - l).max(0.0).round() as u64;
        for _ in 0..8 {
            let Some(path) = self.next_path.take().or_else(|| (self.next)()) else { return };
            match self.open_fade(path, delay, len) {
                Ok(()) => return,
                Err(e) => (self.events)(Event::Error(e)),
            }
        }
    }

    fn open_fade(&mut self, path: PathBuf, delay: u64, len: u64) -> Result<(), String> {
        let dec = self.open_decoder(&path)?;
        let src = dec.spec();
        let info = dec.info().clone();
        let out = self.sink.as_ref().ok_or("sin salida")?.spec();
        let rs = if src.sample_rate != out.sample_rate {
            Some(StreamResampler::new(src.sample_rate, out.sample_rate, out.channels as usize)?)
        } else {
            None
        };
        let pend_eq = self.eq.as_ref().map(|e| e.pending_frames()).unwrap_or(0) + self.fx.pending_frames();
        let half = len / 2;
        let resampling = rs.as_ref().map(|r| r.rates());
        let g = self.gain_for(&path, &info);
        self.mark_seq += 1;
        self.marks.push_back(Pending {
            id: self.mark_seq,
            gain: g.map(|x| (x.1, x.2)),
            boundary: self.queued + pend_eq + delay + half,
            base_secs: half as f64 / out.sample_rate as f64,
            path: path.clone(),
            info: info.clone(),
            resampling,
        });
        self.fade = Some(Fade { dec: Some(dec), src, rs, path, info, buf: VecDeque::new(), produced: 0, read: 0, gain: g.map(|x| x.0).unwrap_or(1.0), delay, len, done: 0 });
        Ok(())
    }

    /// Decodifica B hasta tener `n` frames de salida (o fin de B).
    fn fill_fade(&mut self, n: usize, ch: usize) -> Result<(), String> {
        let stereo = self.stereo();
        let Some(f) = self.fade.as_mut() else { return Ok(()) };
        let mut raw = Vec::new();
        let mut mapped = Vec::new();
        let mut res = Vec::new();
        while f.buf.len() < n * ch {
            let Some(dec) = f.dec.as_mut() else { break };
            raw.clear();
            let got = dec.read(&mut raw).map_err(|e| e.to_string())?;
            if got == 0 {
                f.dec = None;
                if let Some(r) = f.rs.as_mut() {
                    res.clear();
                    r.finish(&mut res);
                    f.buf.extend(res.iter().copied());
                }
                break;
            }
            f.read += got as u64;
            map_channels(&raw, f.src.channels as usize, ch, stereo, &mut mapped);
            if f.gain != 1.0 {
                mapped.iter_mut().for_each(|v| *v *= f.gain);
            }
            match f.rs.as_mut() {
                Some(r) => {
                    res.clear();
                    r.process(&mapped, &mut res);
                    f.buf.extend(res.iter().copied());
                }
                None => f.buf.extend(mapped.iter().copied()),
            }
        }
        Ok(())
    }

    /// Mezcla el bloque de A (`x`, pre-EQ) con B, o aplica la rampa de entrada pendiente.
    fn apply_fade(&mut self, x: &mut [f64], ch: usize) -> Result<(), String> {
        let n = x.len() / ch;
        let curve = self.cfg.fade_curve;
        if let Some(f) = self.fade.as_mut() {
            let skip = (f.delay as usize).min(n);
            f.delay -= skip as u64;
            let m = n - skip;
            if m == 0 {
                return Ok(());
            }
            self.fill_fade(m, ch)?;
            let f = self.fade.as_mut().unwrap();
            for i in 0..m {
                let t = (f.done + i as u64) as f64 / f.len as f64;
                let (ga, gb) = curve.gains(t);
                for c in 0..ch {
                    let b = f.buf.pop_front().unwrap_or(0.0);
                    let k = (skip + i) * ch + c;
                    x[k] = x[k] * ga + b * gb;
                }
            }
            f.done += m as u64;
            f.produced += m as u64;
        } else if let Some((done, len)) = self.ramp.as_mut() {
            for i in 0..n {
                let (_, gb) = curve.gains((*done + i as u64) as f64 / *len as f64);
                for c in 0..ch {
                    x[i * ch + c] *= gb;
                }
            }
            *done += n as u64;
            if *done >= *len {
                self.ramp = None;
            }
        }
        Ok(())
    }

    /// Fin de A durante el fundido: B pasa a ser la pista principal.
    fn promote_fade(&mut self) -> Result<bool, String> {
        let Some(mut f) = self.fade.take() else { return Ok(false) };
        let ch = self.sink.as_ref().map(|s| s.spec().channels as usize).unwrap_or(2);
        // Lo que B ya tenía decodificado sale con la rampa de entrada restante.
        let mut left: Vec<f64> = f.buf.drain(..).collect();
        if f.done < f.len {
            self.ramp = Some((f.done, f.len));
        }
        let consumed = (left.len() / ch) as u64;
        self.apply_fade(&mut left, ch)?;
        let mut out = Vec::new();
        self.post(&left, &mut out);
        self.write_out(&out)?;
        self.a_out = f.produced + consumed;
        self.fade_tried = false;
        self.src = Some(f.src);
        self.gain = f.gain;
        self.rs = f.rs;
        self.cur = Some((f.path, f.info));
        self.update_dither();
        self.dec = f.dec;
        (self.dec_base, self.dec_frames) = (0.0, f.read);
        Ok(true)
    }

    fn step(&mut self) -> Result<(), String> {
        self.maybe_begin_fade();
        let (Some(src), Some(sink)) = (self.src, self.sink.as_ref()) else { return Ok(()) };
        let out_ch = sink.spec().channels as usize;
        self.raw.clear();
        let mut frames = 0;
        let mut eof = false;
        while frames < CHUNK_TARGET {
            let n = self.dec.as_mut().unwrap().read(&mut self.raw).map_err(|e| e.to_string())?;
            if n == 0 {
                eof = true;
                break;
            }
            frames += n;
            self.dec_frames += n as u64;
        }
        if let Some(t) = self.dec.as_mut().and_then(|d| d.live_title())
            && let Some(c) = &self.cur
        {
            (self.events)(Event::Title(c.0.clone(), t));
        }
        let mut mapped = std::mem::take(&mut self.mapped);

        map_channels(&self.raw, src.channels as usize, out_ch, self.stereo(), &mut mapped);
        if self.gain != 1.0 {
            let g = self.gain;
            mapped.iter_mut().for_each(|v| *v *= g);
        }
        let mut res = std::mem::take(&mut self.res);
        res.clear();
        let stage: &[f64] = match self.rs.as_mut() {
            Some(r) => {
                r.process(&mapped, &mut res);
                &res
            }
            None => &mapped,
        };
        self.a_out += (stage.len() / out_ch) as u64;
        let mut mix = std::mem::take(&mut self.mix);
        let stage: &[f64] = if self.fade.is_some() || self.ramp.is_some() {
            mix.clear();
            mix.extend_from_slice(stage);
            self.apply_fade(&mut mix, out_ch)?;
            &mix
        } else {
            stage
        };
        let mut out = std::mem::take(&mut self.out);
        out.clear();
        post(&mut self.level, &mut self.level_buf, &mut self.eq, &mut self.fx, &mut self.fx_buf, stage, &mut out);
        let r = self.write_out(&out);
        self.mapped = mapped;
        self.res = res;
        self.out = out;
        self.mix = mix;
        r?;
        if eof {
            let path = self.cur.as_ref().map(|c| c.0.clone()).unwrap_or_default();
            self.ended = self.dec.take().map(|d| (path, d));
            if self.promote_fade()? {
                if self.dec.is_none() {
                    return self.on_eof();
                }
                return Ok(());
            }
            self.on_eof()?;
        }
        Ok(())
    }

    fn on_eof(&mut self) -> Result<(), String> {
        self.dec = None;
        // Hasta 8 intentos: pistas ilegibles se saltan.
        for _ in 0..8 {
            let Some(next) = self.next_path.take().or_else(|| (self.next)()) else { break };
            match self.start(next, false) {
                Ok(()) => return Ok(()),
                Err(e) => (self.events)(Event::Error(e)),
            }
        }
        // Fin de playlist: vaciar la cadena y esperar (sin bloquear) a que suene.
        self.flush_chain()?;
        self.close_rec();
        if self.cfg.output == "out_disk" {
            self.pump_all()?;
            if let Some(s) = self.sink.as_mut() {
                s.drain();
            }
            self.stop();
            (self.events)(Event::Finished);
        } else {
            self.draining = true;
        }
        Ok(())
    }

    fn publish(&mut self) {
        let heard = self.heard();
        while self.marks.len() > 1 && self.marks[1].boundary <= heard {
            self.marks.pop_front();
            self.ended = None;
        }
        let rate = self.sink.as_ref().map(|s| s.spec().sample_rate).unwrap_or(48000) as f64;
        let cur = self.marks.front();
        if let Some(m) = cur
            && self.shown != Some(m.id)
        {
            self.shown = Some(m.id);
            (self.events)(Event::TrackStarted(m.path.clone()));
        }
        let mut st = self.status.lock().unwrap();
        st.state = self.state;
        st.heard_frame = heard;
        st.heard_at = Instant::now();
        if let Some(m) = cur {
            // Clonar ruta e info (etiquetas, carátula…) solo al cambiar de pista, no en cada
            // vuelta: la info de una marca no cambia después de crearla.
            if self.published_mark != m.id {
                self.published_mark = m.id;
                st.path = Some(m.path.clone());
                st.info = Some(m.info.clone());
            }
            st.resampling = m.resampling;
            st.gain = m.gain;
            st.play = m.id;
            st.position = m.base_secs + heard.saturating_sub(m.boundary) as f64 / rate;
        } else if self.state == PlayState::Stopped {
            st.position = 0.0;
        }
        let pos = st.position;
        drop(st);
        // Al decoder cuya pista se está oyendo: el terminado si su marca es la oída; si no,
        // el actual cuando no hay frontera pendiente.
        let playing = self.state == PlayState::Playing;
        let front = self.marks.front().map(|m| m.path.clone());
        if let Some((p, d)) = self.ended.as_mut()
            && front.as_ref() == Some(p)
        {
            d.heard(pos, playing);
        } else if self.marks.len() == 1
            && front.is_some()
            && front.as_ref() == self.cur.as_ref().map(|c| &c.0)
            && let Some(d) = self.dec.as_mut()
        {
            d.heard(pos, playing);
        }
    }
}

#[cfg(test)]
mod worker_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dither_only_where_it_helps() {
        let auto = |altered, src, dst| Dither::Auto.wanted(altered, src, dst);
        assert!(!auto(false, Some(16), 16), "16 → 16 sin tocar: bit a bit");
        assert!(auto(false, Some(24), 16) && auto(true, Some(16), 16) && auto(false, None, 16));
        assert!(!auto(true, Some(24), 24) && !auto(true, None, 32), "24 y 32 bits: no hace falta");
        assert!(Dither::Always.wanted(false, Some(16), 16) && !Dither::Never.wanted(true, None, 16));
    }

    #[test]
    fn channel_maps() {
        let mut o = Vec::new();
        map_channels(&[0.5, -0.5], 1, 2, false, &mut o);
        assert_eq!(o, vec![0.5, 0.5, -0.5, -0.5]);
        map_channels(&[1.0, 0.0], 2, 1, false, &mut o);
        assert_eq!(o, vec![0.5]);
        // 5.1 con solo FC = 1: L = R = K·norm.
        map_channels(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 6, 2, false, &mut o);
        let k = std::f64::consts::FRAC_1_SQRT_2;
        assert!((o[0] - k / (1.0 + 2.0 * k)).abs() < 1e-15 && o[0] == o[1]);
        // 4 canales a estéreo: los traseros no se pierden; en 5.1 van a su sitio.
        map_channels(&[0.0, 0.0, 1.0, 0.0], 4, 2, false, &mut o);
        assert!((o[0] - k / (1.0 + k)).abs() < 1e-15 && o[1] == 0.0, "{o:?}");
        map_channels(&[0.1, 0.2, 0.3, 0.4], 4, 6, false, &mut o);
        assert_eq!(o, vec![0.1, 0.2, 0.0, 0.0, 0.3, 0.4]);
        // Mono en 5.1: solo los frontales. 7.1 en 5.1: los laterales, con los traseros.
        map_channels(&[0.5], 1, 6, false, &mut o);
        assert_eq!(o, vec![0.5, 0.5, 0.0, 0.0, 0.0, 0.0]);
        map_channels(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0], 8, 6, false, &mut o);
        assert!(o[4] > 0.4 && o[5] == 0.0, "{o:?}");
        // Forzar estéreo en un dispositivo 5.1 da lo mismo que en uno estéreo, con el resto mudo.
        let x = [0.1, -0.2, 0.3, 0.9, 0.5, -0.6];
        let mut e = Vec::new();
        map_channels(&x, 6, 2, false, &mut e);
        map_channels(&x, 6, 6, true, &mut o);
        assert_eq!(o[..2], e[..]);
        assert_eq!(o[2..], [0.0; 4]);
        // A fondo de escala, ninguna mezcla pasa de 1.
        for from in 1..=8 {
            for to in 1..=8 {
                map_channels(&vec![1.0; from], from, to, false, &mut o);
                assert!(o.len() == to && o.iter().all(|v| *v <= 1.0 + 1e-12), "{from}→{to}: {o:?}");
            }
        }
    }
}
