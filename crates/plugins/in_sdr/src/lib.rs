//! `in_sdr`: radio FM de radiodifusión con un RTL-SDR (RTL2832U + R820T/R820T2/R828D).
//!
//! - URLs `fm://98.4` (MHz). Directorio en la ventana Radio: barrido de la banda con
//!   nombres RDS (caché en `<config>/sdr/emisoras.tsv`).
//! - Audio estéreo a 48 kHz por el motor (EQ, DSP, grabación). RDS: PS → título de la
//!   emisora; RadioText / RT+ → título en vivo («Artista - Título»); PTY → género.
//! - Un único dispositivo por proceso: abrir otra emisora detiene la sesión anterior; un
//!   barrido en segundo plano cede el dispositivo a la reproducción.
//! - Deriva de reloj dongle ↔ tarjeta: remuestreo fino (±200 ppm) con control PI sobre el
//!   nivel del búfer (objetivo 150 ms).

pub mod dsp;
pub mod fm;
pub mod rds;
pub mod scan;
pub mod source;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kinamp_core::{Decoder, DirEntry, InputConfig, InputPlugin, Result, SettingDef, SettingKind, StreamSpec, TrackInfo, err, url_scheme};

use dsp::DriftResampler;
use fm::{FmConfig, FmDemod, OUT_RATE};
use rds::{PTY_ES, RdsData};
use source::{IqEvent, IqSource, OpenParams, RtlSource};

// ------------------------------------------------------------------ ajustes

#[derive(Debug, Clone)]
struct Settings {
    device: usize,
    gain_mode: String,
    gain_db: f64,
    ppm: i32,
    rate: f64,
    deemph_us: f64,
    stereo: bool,
    headroom_db: f64,
    chan_hz: f64,
}

const GAIN_ASSIST: &str = "Asistida";
const GAIN_MANUAL: &str = "Manual";
const GAIN_AGC: &str = "AGC del sintonizador";
const RATE_24: &str = "2,4 MS/s";
const RATE_192: &str = "1,92 MS/s";
const DE_50: &str = "50 µs (Europa)";
const DE_75: &str = "75 µs (América)";
/// Ancho del filtro de canal: (etiqueta, semiancho de paso en Hz).
const CHANS: [(&str, f64); 3] = [("150 kHz (±75)", 75e3), ("200 kHz (±100)", 100e3), ("256 kHz (±128, Carson)", 128e3)];
const CHAN_DEFAULT_HZ: f64 = 100e3;
const CHAN_HELP: &str = "Rejilla de 100 kHz (España/Europa). 200 kHz: canal completo, rechaza la emisora a ±200 kHz. 256 kHz: ancho de Carson, mínima distorsión con señal limpia y sin adyacentes. 150 kHz: adyacentes fuertes a ±200 kHz, a costa de distorsión en picos de modulación.";

impl Default for Settings {
    fn default() -> Self {
        Settings { device: 0, gain_mode: GAIN_ASSIST.into(), gain_db: 29.7, ppm: 0, rate: 2.4e6, deemph_us: 50.0, stereo: true, headroom_db: 3.0, chan_hz: CHAN_DEFAULT_HZ }
    }
}

fn settings() -> &'static Mutex<Settings> {
    static S: OnceLock<Mutex<Settings>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Settings::default()))
}

static CONFIG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

// ------------------------------------------------------------------ dispositivo único

/// `true` mientras alguien usa el dispositivo (sesión de reproducción o barrido).
static DEVICE_BUSY: AtomicBool = AtomicBool::new(false);

/// Testigo de uso exclusivo del dispositivo; lo libera al soltarse (se puede mover de hilo).
struct DevToken;

impl Drop for DevToken {
    fn drop(&mut self) {
        DEVICE_BUSY.store(false, Ordering::SeqCst);
    }
}
/// Cada apertura para reproducir incrementa el turno; quien tenga otro turno suelta el
/// dispositivo en el siguiente bloque (≤ 3,4 ms).
static TURN: AtomicU64 = AtomicU64::new(0);
/// Parada del barrido en curso: «Detener barrido» o una reproducción que pide el dispositivo.
/// Se comprueba en cada bloque USB (≤ 3,4 ms).
static SCAN_STOP: AtomicBool = AtomicBool::new(false);

/// Estado del barrido para la UI ([`InputPlugin::directory_status`]).
#[derive(Default, Clone)]
struct ScanState {
    active: bool,
    text: String,
}

fn scan_state() -> &'static Mutex<ScanState> {
    static S: OnceLock<Mutex<ScanState>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(ScanState::default()))
}

fn set_scan(active: bool, text: String) {
    *scan_state().lock().unwrap_or_else(std::sync::PoisonError::into_inner) = ScanState { active, text };
}

fn acquire_device(turn: u64, wait: Duration) -> Option<DevToken> {
    let t0 = Instant::now();
    loop {
        if DEVICE_BUSY.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            return Some(DevToken);
        }
        if TURN.load(Ordering::SeqCst) != turn || t0.elapsed() > wait {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ------------------------------------------------------------------ caché de emisoras

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Station {
    pub khz: u32,
    pub pi: Option<u16>,
    pub ps: Option<String>,
    pub pty: Option<u8>,
    pub snr_db: f32,
    pub seen: u64,
}

impl Station {
    pub fn mhz(&self) -> String {
        mhz_str(self.khz)
    }
    pub fn display(&self) -> String {
        match &self.ps {
            Some(ps) => format!("{ps} ({} MHz)", self.mhz()),
            None => format!("{} MHz", self.mhz()),
        }
    }
}

pub fn mhz_str(khz: u32) -> String {
    let s = format!("{:.2}", khz as f64 / 1000.0);
    // 98.40 → 98.4; 98.45 se conserva.
    if s.ends_with('0') { s[..s.len() - 1].to_string() } else { s }
}

fn cache_path() -> Option<PathBuf> {
    CONFIG_DIR.lock().unwrap().as_ref().map(|d| d.join("sdr").join("emisoras.tsv"))
}

fn cache() -> &'static Mutex<Option<BTreeMap<u32, Station>>> {
    static C: OnceLock<Mutex<Option<BTreeMap<u32, Station>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

pub fn parse_cache(text: &str) -> BTreeMap<u32, Station> {
    let mut m = BTreeMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(khz) = f.first().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let get = |i: usize| f.get(i).map(|s| s.trim()).filter(|s| !s.is_empty());
        m.insert(
            khz,
            Station {
                khz,
                pi: get(1).and_then(|s| u16::from_str_radix(s, 16).ok()),
                ps: get(2).map(|s| s.to_string()),
                pty: get(3).and_then(|s| s.parse().ok()),
                snr_db: get(4).and_then(|s| s.parse().ok()).unwrap_or(0.0),
                seen: get(5).and_then(|s| s.parse().ok()).unwrap_or(0),
            },
        );
    }
    m
}

pub fn format_cache(m: &BTreeMap<u32, Station>) -> String {
    let mut s = String::from("# kHz\tPI\tPS\tPTY\tSNR_dB\tvisto_unix\n");
    for st in m.values() {
        let ps = st.ps.as_deref().unwrap_or("").replace(['\t', '\n'], " ");
        s += &format!(
            "{}\t{}\t{}\t{}\t{:.1}\t{}\n",
            st.khz,
            st.pi.map(|p| format!("{p:04X}")).unwrap_or_default(),
            ps,
            st.pty.map(|p| p.to_string()).unwrap_or_default(),
            st.snr_db,
            st.seen
        );
    }
    s
}

fn with_cache<R>(f: impl FnOnce(&mut BTreeMap<u32, Station>) -> R) -> R {
    let mut g = cache().lock().unwrap();
    if g.is_none() {
        let m = cache_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse_cache(&t)).unwrap_or_default();
        *g = Some(m);
    }
    f(g.as_mut().unwrap())
}

fn save_cache() {
    let Some(p) = cache_path() else { return };
    let text = with_cache(|m| format_cache(m));
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // Escritura atómica: fichero temporal + renombrado.
    let tmp = p.with_extension("tsv.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Guarda lo aprendido por RDS de una emisora.
fn learn(khz: u32, d: &RdsData) {
    let changed = with_cache(|m| {
        let st = m.entry(khz).or_insert_with(|| Station { khz, ..Default::default() });
        let before = st.clone();
        if d.pi.is_some() {
            st.pi = d.pi;
        }
        if d.ps.is_some() {
            st.ps = d.ps.clone();
        }
        if d.pty.is_some() {
            st.pty = d.pty;
        }
        st.seen = now_unix();
        *st != before
    });
    if changed {
        save_cache();
    }
}

// ------------------------------------------------------------------ URL

/// kHz de `fm://98.4` (también `fm://98,4` y `fm://98400` en kHz). Rango 64–108 MHz.
pub fn parse_url(path: &Path) -> Option<u32> {
    let s = path.to_str()?;
    let rest = s.strip_prefix("fm://").or_else(|| s.strip_prefix("FM://"))?;
    let rest = rest.trim_end_matches('/').replace(',', ".");
    let v: f64 = rest.split(['?', '#']).next()?.parse().ok()?;
    let khz = if v > 1000.0 { v.round() } else { (v * 1000.0).round() } as u32;
    (64_000..=108_000).contains(&khz).then_some(khz)
}

// ------------------------------------------------------------------ sesión de reproducción

/// Objetivo del búfer de audio: 150 ms (absorbe los 85 ms por paso del motor y los bloques USB).
const TARGET_FRAMES: f64 = 0.15 * OUT_RATE;
/// Tope del búfer (si el consumidor se para): 2 s.
const MAX_FRAMES: usize = (2.0 * OUT_RATE) as usize;
/// Reintentos de apertura tras perder el dispositivo: cada 1 s durante 30 s.
const RECONNECT_FOR: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Ring {
    buf: Vec<f32>,
    err: Option<String>,
    title: Option<String>,
    stereo: bool,
    /// Dispositivo perdido y reintentando abrirlo: el decodificador entrega silencio.
    reconnecting: bool,
}

struct Shared {
    ring: Mutex<Ring>,
    cv: Condvar,
    stop: AtomicBool,
}

struct Session {
    khz: u32,
    cfg: Settings,
    turn: u64,
    shared: Arc<Shared>,
}

impl Session {
    fn fail(&self, e: String) {
        crate_log(&format!("in_sdr: {e}"));
        let mut r = self.shared.ring.lock().unwrap();
        r.err = Some(e);
        self.shared.cv.notify_all();
    }

    fn cancelled(&self) -> bool {
        self.shared.stop.load(Ordering::Relaxed) || TURN.load(Ordering::SeqCst) != self.turn
    }

    fn run(self) {
        // El barrido (si lo hay) suelta el dispositivo en el siguiente bloque.
        SCAN_STOP.store(true, Ordering::SeqCst);
        let Some(_dev) = acquire_device(self.turn, Duration::from_secs(4)) else {
            if !self.cancelled() {
                self.fail("RTL-SDR ocupado (otro programa o un barrido que no lo ha soltado en 4 s)".into());
            }
            return;
        };
        let t0 = Instant::now();
        let mut got_audio = false;
        let mut lost: Option<Instant> = None;
        loop {
            let e = match self.stream(&mut got_audio, &mut lost, t0) {
                Ok(()) => return,
                Err(e) => e,
            };
            if self.cancelled() {
                return;
            }
            // Fallo antes del primer audio: error inmediato (la UI lo muestra al sintonizar).
            if !got_audio {
                return self.fail(e);
            }
            let since = *lost.get_or_insert_with(|| {
                crate_log(&format!("in_sdr: dispositivo perdido ({e}); reintentando {} s", RECONNECT_FOR.as_secs()));
                let mut r = self.shared.ring.lock().unwrap();
                r.reconnecting = true;
                r.title = Some("Reconectando el RTL-SDR…".into());
                drop(r);
                self.shared.cv.notify_all();
                Instant::now()
            });
            if since.elapsed() > RECONNECT_FOR {
                return self.fail(format!("{e}; no se pudo reabrir en {} s", RECONNECT_FOR.as_secs()));
            }
            for _ in 0..20 {
                if self.cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    /// Abre el dispositivo y produce audio hasta la cancelación (`Ok`) o un error.
    fn stream(&self, got_audio: &mut bool, lost: &mut Option<Instant>, t0: Instant) -> std::result::Result<(), String> {
        let rate = self.cfg.rate;
        let center = self.khz * 1000 - (rate / 4.0) as u32;
        let gain = match self.cfg.gain_mode.as_str() {
            GAIN_AGC => None,
            _ => Some((self.cfg.gain_db * 10.0).round() as i32),
        };
        let p = OpenParams { index: self.cfg.device, rate: rate as u32, ppm: self.cfg.ppm, center_hz: center, gain };
        let mut src = RtlSource::open(&p)?;
        let mut demod = FmDemod::new(FmConfig { fs: rate, offset_hz: rate / 4.0, deemph_us: self.cfg.deemph_us, stereo: self.cfg.stereo, audio: true, headroom_db: self.cfg.headroom_db, chan_hz: self.cfg.chan_hz });
        let assist = self.cfg.gain_mode == GAIN_ASSIST;
        let mut cur_gain = gain.unwrap_or(0);
        let mut want_gen = 0u64;
        let mut dropped = 0u64;
        let mut audio = Vec::with_capacity(4096);
        // Ganancia asistida: pico del ADC a −8 dBFS (≈ 0,4), medido en bloques de ~50 ms.
        let (mut peak_acc, mut clip_acc, mut nblk) = (0f32, 0f32, 0u32);
        let mut adjustments = 0;
        let mut last_learn = Instant::now();
        loop {
            if self.cancelled() {
                return Ok(());
            }
            let data = match src.recv()? {
                IqEvent::Samples { generation, data } if generation >= want_gen => data,
                _ => continue,
            };
            let d = src.dropped();
            if d != dropped {
                dropped = d;
                demod.discontinuity();
            }
            audio.clear();
            demod.process(&data, &mut audio);
            if assist {
                peak_acc = peak_acc.max(demod.adc_peak);
                clip_acc += demod.adc_clip;
                nblk += 1;
                // 15 bloques ≈ 51 ms a 2,4 MS/s.
                if nblk >= 15 {
                    let clip = clip_acc / nblk as f32;
                    let target = 10f32.powf(-8.0 / 20.0);
                    let delta_db = if clip > 1e-3 { -6.0 } else { 20.0 * (target / peak_acc.max(1e-3)).log10() };
                    // Al principio converge (≤ 4 pasos); después solo corrige saturación.
                    if (adjustments < 4 && delta_db.abs() > 3.0) || clip > 1e-3 {
                        let g = (cur_gain as f32 + delta_db * 10.0).round() as i32;
                        let g = source::nearest(src.gains(), g.clamp(0, 500));
                        if g != cur_gain {
                            cur_gain = g;
                            want_gen = src.set_gain(Some(g))?;
                        }
                        adjustments += 1;
                    }
                    (peak_acc, clip_acc, nblk) = (0.0, 0.0, 0);
                }
            }
            let changed = demod.take_rds_change();
            let title = if changed { demod.rds().live_title() } else { None };
            if changed && last_learn.elapsed() > Duration::from_secs(2) {
                learn(self.khz, demod.rds());
                last_learn = Instant::now();
            }
            if audio.is_empty() {
                continue;
            }
            let mut r = self.shared.ring.lock().unwrap();
            if !*got_audio {
                *got_audio = true;
                crate_log(&format!("in_sdr: {} MHz, primer audio a los {} ms", mhz_str(self.khz), t0.elapsed().as_millis()));
            }
            if lost.take().is_some() {
                crate_log(&format!("in_sdr: {} MHz, dispositivo recuperado", mhz_str(self.khz)));
                r.reconnecting = false;
                r.title = Some(demod.rds().live_title().unwrap_or_else(|| format!("{} MHz", mhz_str(self.khz))));
            }
            r.buf.extend_from_slice(&audio);
            let over = r.buf.len().saturating_sub(MAX_FRAMES * 2);
            if over > 0 {
                r.buf.drain(..over);
            }
            if let Some(t) = title {
                r.title = Some(t);
            }
            r.stereo = demod.pilot_locked() && self.cfg.stereo;
            drop(r);
            self.shared.cv.notify_all();
        }
    }
}

fn crate_log(s: &str) {
    // stderr: Kinamp lo redirige a su log de depuración si está activo.
    eprintln!("{s}");
}

pub struct SdrDecoder {
    info: TrackInfo,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    rs: DriftResampler,
    started: bool,
    level_f: f64,
    integ: f64,
    turn: u64,
}

impl SdrDecoder {
    pub fn start(khz: u32) -> Result<SdrDecoder> {
        let cfg = settings().lock().unwrap().clone();
        let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
        let shared = Arc::new(Shared { ring: Mutex::new(Ring::default()), cv: Condvar::new(), stop: AtomicBool::new(false) });
        let sess = Session { khz, cfg, turn, shared: shared.clone() };
        let thread = std::thread::Builder::new().name("kinamp-sdr".into()).spawn(move || sess.run()).map_err(|e| err!("hilo SDR: {e}"))?;
        let st = with_cache(|m| m.get(&khz).cloned()).unwrap_or(Station { khz, ..Default::default() });
        let info = TrackInfo {
            title: Some(st.ps.clone().unwrap_or_else(|| format!("{} MHz", mhz_str(khz)))),
            album: Some(format!("FM {} MHz", mhz_str(khz))),
            genre: st.pty.and_then(|p| PTY_ES.get(p as usize)).filter(|s| !s.is_empty()).map(|s| s.to_string()),
            sample_rate: OUT_RATE as u32,
            channels: 2,
            codec: "FM".into(),
            ..Default::default()
        };
        let mut d = SdrDecoder { info, shared, thread: Some(thread), rs: DriftResampler::new(2), started: false, level_f: TARGET_FRAMES, integ: 0.0, turn };
        // Espera al primer audio (o al error de apertura) para fallar pronto y con mensaje.
        d.wait_for(|r| !r.buf.is_empty() || r.err.is_some(), Duration::from_secs(6))?;
        Ok(d)
    }

    /// Espera bajo el candado hasta que `cond` se cumpla; error si la sesión falló.
    fn wait_for(&mut self, cond: impl Fn(&Ring) -> bool, max: Duration) -> Result<()> {
        let t0 = Instant::now();
        let mut r = self.shared.ring.lock().unwrap();
        loop {
            if let Some(e) = &r.err {
                return Err(err!("{e}"));
            }
            if cond(&r) {
                return Ok(());
            }
            let left = max.saturating_sub(t0.elapsed());
            if left.is_zero() {
                return Err(err!("RTL-SDR: sin datos en {:.0} s", max.as_secs_f64()));
            }
            r = self.shared.cv.wait_timeout(r, left.min(Duration::from_millis(100))).unwrap().0;
            if TURN.load(Ordering::SeqCst) != self.turn && r.buf.is_empty() {
                return Err(err!("RTL-SDR: otra emisora ha tomado el dispositivo"));
            }
        }
    }

    /// 2048 tramas de silencio (42,7 ms) mientras la sesión reabre el dispositivo.
    fn silence(&mut self, out: &mut Vec<f64>) -> usize {
        self.started = false;
        out.extend(std::iter::repeat_n(0.0, 2048 * 2));
        // El motor ya marca el ritmo con la salida; esto solo evita girar en vacío.
        std::thread::sleep(Duration::from_millis(10));
        2048
    }

    fn pull(&mut self) -> usize {
        let mut r = self.shared.ring.lock().unwrap();
        let n = r.buf.len() / 2;
        if n > 0 {
            let take = std::mem::take(&mut r.buf);
            drop(r);
            self.rs.push(&take);
        }
        n
    }
}

impl Decoder for SdrDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: OUT_RATE as u32, channels: 2 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        // Dispositivo perdido: silencio (el motor marca el ritmo) mientras la sesión reintenta;
        // al volver, prellenado de nuevo.
        if self.shared.ring.lock().unwrap().reconnecting {
            return Ok(self.silence(out));
        }
        if !self.started {
            // Prellenado al objetivo para no empezar con el búfer vacío.
            let need = (TARGET_FRAMES as usize) * 2;
            self.wait_for(|r| r.buf.len() >= need || r.reconnecting, Duration::from_secs(5))?;
            self.started = true;
        }
        self.pull();
        let t0 = Instant::now();
        loop {
            // Nivel = lo pendiente en el remuestreador; control PI hacia el objetivo.
            let level = self.rs.pending() as f64;
            let e = (level - TARGET_FRAMES) / TARGET_FRAMES;
            // Proporcional: 100 ppm por desviación de un objetivo completo; ±200 ppm máx.
            let lim = dsp::MAX_PPM * 1e-6;
            let ratio = 1.0 + (100e-6 * e + self.integ).clamp(-lim, lim);
            let n = self.rs.run(ratio, 2048, out);
            if n > 0 {
                let dt = n as f64 / OUT_RATE;
                // Nivel filtrado (τ = 2 s) e integrador (10 ppm por unidad·s, acotado).
                self.level_f += (level - self.level_f) * (dt / 2.0).min(1.0);
                self.integ = (self.integ + 10e-6 * (self.level_f - TARGET_FRAMES) / TARGET_FRAMES * dt).clamp(-150e-6, 150e-6);
                return Ok(n);
            }
            // Sin datos: espera a la sesión (bloques de 3,4 ms); error tras 3 s seguidos.
            if self.shared.ring.lock().unwrap().reconnecting {
                return Ok(self.silence(out));
            }
            if self.shared.ring.lock().unwrap().err.is_some() || t0.elapsed() > Duration::from_secs(3) {
                let e = self.shared.ring.lock().unwrap().err.clone();
                return Err(err!("{}", e.unwrap_or_else(|| "RTL-SDR: sin datos en 3 s".into())));
            }
            {
                let r = self.shared.ring.lock().unwrap();
                if r.buf.is_empty() {
                    let _ = self.shared.cv.wait_timeout(r, Duration::from_millis(50)).unwrap();
                }
            }
            // Otra emisora ha tomado el dispositivo: fin de este stream.
            if self.pull() == 0 && TURN.load(Ordering::SeqCst) != self.turn {
                return Ok(0);
            }
        }
    }
    fn seek(&mut self, _secs: f64) -> Result<f64> {
        Err(err!("la radio en directo no admite búsqueda"))
    }
    fn live_title(&mut self) -> Option<String> {
        self.shared.ring.lock().unwrap().title.take()
    }
}

impl Drop for SdrDecoder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ------------------------------------------------------------------ barrido

fn entries(filter: &str) -> Vec<DirEntry> {
    let f = filter.to_lowercase();
    with_cache(|m| {
        let mut v: Vec<&Station> = m.values().filter(|s| f.is_empty() || s.display().to_lowercase().contains(&f)).collect();
        v.sort_by_key(|s| s.khz);
        v.into_iter()
            .map(|s| DirEntry {
                name: s.display(),
                url: format!("fm://{}", s.mhz()),
                tags: s.pty.and_then(|p| PTY_ES.get(p as usize)).map(|x| x.to_string()).unwrap_or_default(),
                country: String::new(),
                region: String::new(),
                codec: "FM".into(),
                bitrate_kbps: None,
                votes: s.snr_db.max(0.0).round() as u32,
                ..Default::default()
            })
            .collect()
    })
}

/// Inicia el barrido en segundo plano (abre el dispositivo aquí para informar de los errores
/// de apertura al momento). Progreso y resultado: [`scan_state`]; las emisoras se añaden a la
/// caché a medida que aparecen.
fn scan_band() -> std::result::Result<(), String> {
    if scan_state().lock().unwrap_or_else(std::sync::PoisonError::into_inner).active {
        return Err("ya hay un barrido en curso".into());
    }
    let cfg = settings().lock().unwrap().clone();
    let turn = TURN.load(Ordering::SeqCst);
    let Some(dev) = acquire_device(turn, Duration::from_millis(300)) else {
        return Err("el RTL-SDR está en uso por la reproducción FM: deténgala para barrer".into());
    };
    SCAN_STOP.store(false, Ordering::SeqCst);
    let rate = cfg.rate;
    // Ganancia fija moderada en el barrido (evita saturar con emisores locales).
    let p = OpenParams { index: cfg.device, rate: rate as u32, ppm: cfg.ppm, center_hz: scan::windows(rate)[0], gain: Some(200) };
    let t_open = Instant::now();
    let src = RtlSource::open(&p)?;
    crate_log(&format!("in_sdr: barrido: dispositivo abierto en {} ms", t_open.elapsed().as_millis()));
    set_scan(true, "Barrido: iniciando…".into());
    std::thread::Builder::new()
        .name("kinamp-sdr-scan".into())
        .spawn(move || {
            let _dev = dev;
            let mut src = src;
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_scan(&mut src, rate)));
            drop(src);
            let text = match r {
                Ok(Ok(t)) => t,
                Ok(Err(e)) if SCAN_STOP.load(Ordering::SeqCst) => format!("Barrido detenido ({e})"),
                Ok(Err(e)) => format!("Error del barrido: {e}"),
                Err(_) => "Error interno del barrido (ver log)".into(),
            };
            crate_log(&format!("in_sdr: {text}"));
            set_scan(false, text);
        })
        .map_err(|e| format!("hilo del barrido: {e}"))?;
    Ok(())
}

/// Fase A (potencia) y fase B (nombres RDS). Devuelve el resumen final.
fn run_scan(src: &mut RtlSource, rate: f64) -> std::result::Result<String, String> {
    let t0 = Instant::now();
    let before: Vec<u32> = with_cache(|m| m.keys().copied().collect());
    let now = now_unix();
    let mut n_found = 0usize;
    let found = scan::power_scan(src, rate, &SCAN_STOP, &mut |i, n, c, f| {
        n_found += f.len();
        with_cache(|m| {
            for x in f {
                let st = m.entry(x.khz).or_insert_with(|| Station { khz: x.khz, ..Default::default() });
                st.snr_db = x.snr_db;
                st.seen = now;
            }
        });
        set_scan(true, format!("Barrido 1/2 (potencia) · ventana {i}/{n} · {} MHz · {n_found} emisoras", mhz_str(c / 1000)));
    })?;
    let ta = t0.elapsed();
    // Las no vistas ahora se conservan (pueden estar fuera de alcance) con SNR 0.
    with_cache(|m| {
        for k in &before {
            if !found.iter().any(|f| f.khz == *k)
                && let Some(st) = m.get_mut(k)
            {
                st.snr_db = 0.0;
            }
        }
    });
    save_cache();
    crate_log(&format!("in_sdr: barrido fase A: {} emisoras en {} ms", found.len(), ta.as_millis()));
    // Fase B: 3 s por ventana con emisoras; todas sus emisoras de una misma captura.
    let windows: Vec<(u32, Vec<u32>)> = scan::windows(rate)
        .into_iter()
        .map(|c| (c, scan::channels_of(c, rate).into_iter().filter(|k| found.iter().any(|f| f.khz == *k)).collect::<Vec<u32>>()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let nw = windows.len();
    let mut named = 0usize;
    for (i, (c, khz)) in windows.into_iter().enumerate() {
        set_scan(true, format!("Barrido 2/2 (nombres RDS) · ventana {}/{nw} · {} MHz · {named}/{} con nombre · ≈ {} s restantes", i + 1, mhz_str(c / 1000), found.len(), (nw - i) * 3));
        let tw = Instant::now();
        for (k, d) in scan::name_window(src, rate, c, &khz, &SCAN_STOP)? {
            if d.pi.is_some() || d.ps.is_some() {
                learn(k, &d);
            }
            if d.ps.is_some() {
                named += 1;
            }
        }
        crate_log(&format!("in_sdr: nombres ventana {}/{nw}: {} emisoras en {} ms", i + 1, khz.len(), tw.elapsed().as_millis()));
    }
    save_cache();
    Ok(format!("Barrido terminado en {:.0} s: {} emisoras, {named} con nombre RDS", t0.elapsed().as_secs_f64(), found.len()))
}

// ------------------------------------------------------------------ plugin

/// Opciones «índice: fabricante modelo (SN serie)» de los RTL-SDR conectados. Solo lee los
/// descriptores USB (no abre el dispositivo: no interfiere con una reproducción en curso).
fn device_choices() -> Vec<String> {
    let v: Vec<String> = rtl_sdr_rs::RtlSdr::list_devices()
        .map(|l| {
            l.into_iter()
                .map(|d| {
                    let name = format!("{} {}", d.manufacturer.trim(), d.product.trim()).trim().to_string();
                    let name = if name.is_empty() { format!("{:04x}:{:04x}", d.vendor_id, d.product_id) } else { name };
                    if d.serial.trim().is_empty() { format!("{}: {name}", d.index) } else { format!("{}: {name} (SN {})", d.index, d.serial.trim()) }
                })
                .collect()
        })
        .unwrap_or_default();
    if v.is_empty() { vec!["0: (ningún RTL-SDR detectado ahora)".into()] } else { v }
}

pub struct SdrInput;

/// Consulta especial de la ventana Radio: barre la banda en vez de leer la caché.
pub const SCAN_QUERY: &str = "!barrer";
/// Consulta especial: detener el barrido en curso.
pub const STOP_QUERY: &str = "!detener";

impl InputPlugin for SdrInput {
    fn id(&self) -> &'static str {
        "in_sdr"
    }
    fn name(&self) -> &'static str {
        "Radio FM (RTL-SDR)"
    }
    fn description(&self) -> &'static str {
        "Radio FM con un RTL-SDR (R820T/R820T2/R828D; el E4000 no está soportado). Estéreo por PLL del piloto, desénfasis 50/75 µs, RDS: nombre de la emisora (PS), RadioText y RT+ (artista/título), tipo de programa. Driver rtl-sdr-rs 0.4.3 (MPL-2.0, Rust puro). Windows: controlador WinUSB con Zadig. Linux: lista negra de dvb_usb_rtl28xxu y regla udev."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let s = Settings::default();
        vec![
            {
                let devs = device_choices();
                SettingDef {
                    key: "device",
                    label: "Dispositivo",
                    help: "RTL-SDR detectados por USB al abrir este diálogo (índice: fabricante, modelo y número de serie). Solo R820T/R820T2/R828D: el NESDR XTR (E4000) no está soportado.",
                    default: devs[0].clone(),
                    kind: SettingKind::Choice(devs),
                }
            },
            SettingDef {
                key: "gain_mode",
                label: "Ganancia",
                help: "Asistida: ajusta la ganancia al sintonizar para que el pico del ADC quede en −8 dBFS y la baja si satura. Manual: el valor de abajo. AGC: el del sintonizador (peor relación señal/ruido con emisoras fuertes).",
                kind: SettingKind::Choice(vec![GAIN_ASSIST.into(), GAIN_MANUAL.into(), GAIN_AGC.into()]),
                default: s.gain_mode.clone(),
            },
            SettingDef { key: "gain_db", label: "Ganancia manual", help: "Ganancia del sintonizador en modo Manual (y punto de partida del modo Asistida). Se usa el valor admitido más cercano.", kind: SettingKind::Float { min: 0.0, max: 49.6, step: 0.5, unit: "dB" }, default: format!("{:.1}", s.gain_db) },
            SettingDef { key: "ppm", label: "Corrección ppm", help: "Error del cristal del dongle. El NESDR SMArt lleva TCXO (≈ 0,5 ppm): normalmente 0.", kind: SettingKind::Int { min: -100, max: 100, step: 1, unit: "ppm" }, default: s.ppm.to_string() },
            SettingDef { key: "rate", label: "Muestreo", help: "2,4 MS/s: mejor calidad. 1,92 MS/s: −20 % de carga USB y CPU si hay cortes.", kind: SettingKind::Choice(vec![RATE_24.into(), RATE_192.into()]), default: RATE_24.into() },
            SettingDef { key: "deemph", label: "Desénfasis", help: "50 µs en Europa y casi todo el mundo; 75 µs en América y Corea del Sur.", kind: SettingKind::Choice(vec![DE_50.into(), DE_75.into()]), default: DE_50.into() },
            SettingDef { key: "stereo", label: "Estéreo", help: "Decodifica estéreo cuando hay piloto de 19 kHz (con rampa de 50 ms al cambiar). Apagado: siempre mono (menos ruido con señal débil).", kind: SettingKind::Bool, default: "true".into() },
            SettingDef {
                key: "bandwidth",
                label: "Ancho de filtro",
                help: CHAN_HELP,
                kind: SettingKind::Choice(CHANS.iter().map(|c| c.0.to_string()).collect()),
                default: CHANS.iter().find(|c| c.1 == CHAN_DEFAULT_HZ).map(|c| c.0).unwrap_or("").to_string(),
            },
            SettingDef { key: "headroom", label: "Margen", help: "Nivel de salida: 100 % de modulación sale a −margen dBFS. Evita recortes con emisoras sobremoduladas.", kind: SettingKind::Float { min: 0.0, max: 12.0, step: 0.5, unit: "dB" }, default: format!("{:.1}", s.headroom_db) },
        ]
    }
    fn configure(&self, key: &str, value: &str) {
        let mut s = settings().lock().unwrap();
        match key {
            "kinamp.config_dir" => *CONFIG_DIR.lock().unwrap() = Some(PathBuf::from(value)),
            // «1: Nooelec NESDR SMArt (SN 00000001)» → 1.
            "device" => s.device = value.split(':').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0),
            "gain_mode" => s.gain_mode = value.to_string(),
            "gain_db" => s.gain_db = value.parse().unwrap_or(29.7),
            "ppm" => s.ppm = value.parse().unwrap_or(0),
            "rate" => s.rate = if value == RATE_192 { 1.92e6 } else { 2.4e6 },
            "deemph" => s.deemph_us = if value == DE_75 { 75.0 } else { 50.0 },
            "stereo" => s.stereo = value != "false",
            "headroom" => s.headroom_db = value.parse().unwrap_or(3.0),
            "bandwidth" => s.chan_hz = CHANS.iter().find(|c| c.0 == value).map(|c| c.1).unwrap_or(CHAN_DEFAULT_HZ),
            _ => {}
        }
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }
    fn probe(&self, path: &Path, _header: &[u8]) -> u8 {
        if parse_url(path).is_some() { 200 } else { 0 }
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let khz = parse_url(path).ok_or_else(|| err!("{}: URL FM no válida (use fm://98.4)", path.display()))?;
        Ok(Box::new(SdrDecoder::start(khz)?))
    }
    /// Sin abrir el dispositivo: nombre y nivel de la caché (la ventana Radio llama a esto
    /// en paralelo para «Comprobar»).
    fn read_info(&self, path: &Path, _cfg: &InputConfig) -> Result<TrackInfo> {
        let khz = parse_url(path).ok_or_else(|| err!("URL FM no válida"))?;
        let st = with_cache(|m| m.get(&khz).cloned());
        Ok(TrackInfo {
            title: Some(st.as_ref().and_then(|s| s.ps.clone()).unwrap_or_else(|| format!("{} MHz", mhz_str(khz)))),
            album: Some(format!("FM {} MHz", mhz_str(khz))),
            genre: st.and_then(|s| s.pty).and_then(|p| PTY_ES.get(p as usize)).filter(|s| !s.is_empty()).map(|s| s.to_string()),
            sample_rate: OUT_RATE as u32,
            channels: 2,
            codec: "FM".into(),
            ..Default::default()
        })
    }
    fn has_directory(&self) -> bool {
        true
    }
    fn directory_status(&self) -> Option<(bool, String)> {
        let s = scan_state().lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        (s.active || !s.text.is_empty()).then_some((s.active, s.text))
    }
    fn search(&self, query: &str, limit: usize) -> Option<Result<Vec<DirEntry>>> {
        if query == SCAN_QUERY {
            if let Err(e) = scan_band() {
                return Some(Err(err!("{e}")));
            }
            return Some(Ok(entries("").into_iter().take(limit.max(1)).collect()));
        }
        if query == STOP_QUERY {
            SCAN_STOP.store(true, Ordering::SeqCst);
            return Some(Ok(entries("").into_iter().take(limit.max(1)).collect()));
        }
        Some(Ok(entries(query.trim()).into_iter().take(limit.max(1)).collect()))
    }
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    debug_assert!(url_scheme(Path::new("fm://98.4")).is_some());
    Arc::new(SdrInput)
}

kinamp_core::export_plugins!(input: plugin());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(parse_url(Path::new("fm://98.4")), Some(98_400));
        assert_eq!(parse_url(Path::new("fm://98,45")), Some(98_450));
        assert_eq!(parse_url(Path::new("fm://104000")), Some(104_000));
        assert_eq!(parse_url(Path::new("fm://120")), None);
        assert_eq!(parse_url(Path::new("http://98.4")), None);
        assert_eq!(mhz_str(98_400), "98.4");
        assert_eq!(mhz_str(98_450), "98.45");
        assert_eq!(mhz_str(100_000), "100.0");
    }

    #[test]
    fn cache_roundtrip() {
        let mut m = BTreeMap::new();
        m.insert(93_900, Station { khz: 93_900, pi: Some(0xE2C5), ps: Some("LOS40".into()), pty: Some(10), snr_db: 31.5, seen: 1_765_000_000 });
        m.insert(88_200, Station { khz: 88_200, snr_db: 12.0, ..Default::default() });
        assert_eq!(parse_cache(&format_cache(&m)), m);
    }
}
