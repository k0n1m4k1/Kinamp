//! Detección de tempo en segundo plano: un hilo por pista, resultado cacheado por ruta.
//!
//! Se analizan ≤ 60 s mono a partir del 30 % de la pista (evita intros sin pulso).
//! Coste medido en el test de `kinamp_dsp::bpm`: ≈ 1 ms de CPU por s de audio
//! más la decodificación.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use kinamp_core::{InputConfig, PluginRegistry};

const WINDOW_S: f64 = 60.0;

pub struct TempoService {
    /// `None` = analizada sin pulso fiable; ausente = no analizada.
    cache: HashMap<PathBuf, Option<f64>>,
    busy: Option<PathBuf>,
    tx: Sender<(PathBuf, Option<f64>)>,
    rx: Receiver<(PathBuf, Option<f64>)>,
}

impl Default for TempoService {
    fn default() -> Self {
        let (tx, rx) = channel();
        TempoService { cache: HashMap::new(), busy: None, tx, rx }
    }
}

impl TempoService {
    pub fn get(&self, p: &Path) -> Option<f64> {
        self.cache.get(p).copied().flatten()
    }

    /// Lanza el análisis si no está cacheado ni en curso (uno a la vez).
    pub fn request(&mut self, p: &Path, reg: &PluginRegistry, icfg: InputConfig) {
        if self.cache.contains_key(p) || self.busy.is_some() || !analyzable(p) {
            return;
        }
        let Some(plugin) = reg.input_for(p) else { return };
        let path = p.to_path_buf();
        let tx = self.tx.clone();
        self.busy = Some(path.clone());
        let r = std::thread::Builder::new().name("kinamp-bpm".into()).spawn(move || {
            let bpm = analyze(&*plugin, &path, &icfg);
            tx.send((path, bpm)).ok();
        });
        if r.is_err() {
            self.busy = None;
        }
    }

    /// Recoge resultados. `true` si llegó alguno.
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        while let Ok((p, b)) = self.rx.try_recv() {
            self.cache.insert(p, b);
            self.busy = None;
            any = true;
        }
        any
    }
}

/// ¿Se puede abrir `p` una segunda vez para analizarla (BPM, sonoridad) mientras suena?
/// No en: streaming (http/https/icy/mms/rtsp: segunda conexión y, en directo, sin fin),
/// Spotify (segundo stream de la cuenta), FM (`fm://`: le quitaba el RTL-SDR a la
/// reproducción, QA 05-12) ni CD (`.cda`: dos lecturas del disco a la vez = saltos del cabezal).
pub fn analyzable(p: &Path) -> bool {
    !kinamp_core::is_url(p) && !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cda"))
}

fn analyze(plugin: &dyn kinamp_core::InputPlugin, path: &Path, icfg: &InputConfig) -> Option<f64> {
    let mut dec = plugin.open(path, icfg).ok()?;
    let spec = dec.spec();
    let ch = spec.channels.max(1) as usize;
    let fs = spec.sample_rate as f64;
    if let Some(d) = dec.info().duration
        && d > WINDOW_S
    {
        dec.seek((d * 0.3).min(d - WINDOW_S)).ok()?;
    }
    let want = (WINDOW_S * fs) as usize;
    let mut mono = Vec::with_capacity(want);
    let mut buf = Vec::new();
    while mono.len() < want {
        buf.clear();
        if dec.read(&mut buf).ok()? == 0 {
            break;
        }
        mono.extend(buf.chunks_exact(ch).map(|f| (f.iter().sum::<f64>() / ch as f64) as f32));
    }
    kinamp_dsp::bpm::estimate(&mono, fs).map(|t| t.bpm)
}

#[cfg(test)]
mod analyzable_tests {
    use super::analyzable;
    use std::path::Path;

    #[test]
    fn only_local_files() {
        for p in ["https://stream06.dotpoint.nl:8006/stream", "http://x/y.mp3", "icy://a", "mms://a", "rtsp://a", "fm://98.4", "spotify:track:4uLU6hMCjMI75M1A2tKUQC", "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC", r"D:\Track01.cda", "/media/cdrom/Track02.CDA", "cdda://D/3"] {
            assert!(!analyzable(Path::new(p)), "{p}");
        }
        for p in [r"C:\Music\a.flac", "/home/u/a.mp3", "b.mid", "c.mod"] {
            assert!(analyzable(Path::new(p)), "{p}");
        }
    }
}

/// Tempo de lo que suena estimado en directo (radios, Spotify, FM…: lo que no se puede volver a
/// abrir para analizarlo). Copia el audio nuevo del tap del motor —solo lectura: no toca la
/// reproducción— a un búfer de `LIVE_S` s y, cuando está lleno, estima el BPM en un hilo cada
/// `LIVE_EVERY` s. Se reinicia al cambiar de fuente.
pub struct LiveTempo {
    buf: Vec<f32>,
    rate: u32,
    /// Índice absoluto (frames del tap) hasta el que se ha copiado.
    seen: u64,
    key: Option<PathBuf>,
    last_run: Option<std::time::Instant>,
    busy: bool,
    tx: Sender<Option<f64>>,
    rx: Receiver<Option<f64>>,
    bpm: Option<f64>,
}

/// Segundos de audio que se analizan (la estimación pide ≥ 6 s de envolvente).
pub const LIVE_S: usize = 8;
const LIVE_EVERY: f64 = 4.0;

impl Default for LiveTempo {
    fn default() -> Self {
        let (tx, rx) = channel();
        LiveTempo { buf: Vec::new(), rate: 0, seen: 0, key: None, last_run: None, busy: false, tx, rx, bpm: None }
    }
}

impl LiveTempo {
    /// Último BPM estimado para la fuente actual.
    pub fn bpm(&self) -> Option<f64> {
        self.bpm
    }

    /// Copia las muestras nuevas del tap (con el lock ya tomado) para la fuente `key`.
    pub fn feed(&mut self, tap: &kinamp_engine::Tap, key: &Path) {
        if self.key.as_deref() != Some(key) || self.rate != tap.rate {
            self.key = Some(key.to_path_buf());
            self.rate = tap.rate;
            self.buf.clear();
            self.bpm = None;
            self.last_run = None;
            self.seen = tap.next;
        }
        let len = kinamp_engine::TAP_LEN as u64;
        // Si se ha quedado atrás más que el tap (UI bloqueada), salta lo perdido.
        let from = self.seen.max(tap.next.saturating_sub(len - 1));
        for i in from..tap.next {
            self.buf.push(tap.buf[(i % len) as usize]);
        }
        self.seen = tap.next;
        let max = self.rate as usize * (LIVE_S + 2);
        if self.buf.len() > max {
            self.buf.drain(..self.buf.len() - max);
        }
    }

    /// Recoge resultados y lanza la siguiente estimación si toca. `true` si cambió el BPM.
    pub fn poll(&mut self) -> bool {
        let before = self.bpm;
        while let Ok(b) = self.rx.try_recv() {
            self.busy = false;
            // Suaviza: si la nueva estimación está cerca de la anterior, promedia; si no, la cambia.
            self.bpm = match (self.bpm, b) {
                (Some(o), Some(n)) if (n - o).abs() / o < 0.04 => Some(o * 0.7 + n * 0.3),
                (_, Some(n)) => Some(n),
                (o, None) => o,
            };
        }
        let need = self.rate as usize * LIVE_S;
        if !self.busy && self.rate > 0 && self.buf.len() >= need && self.last_run.is_none_or(|t| t.elapsed().as_secs_f64() >= LIVE_EVERY) {
            self.last_run = Some(std::time::Instant::now());
            let x = self.buf[self.buf.len() - need..].to_vec();
            let fs = self.rate as f64;
            let tx = self.tx.clone();
            self.busy = std::thread::Builder::new()
                .name("kinamp-bpm-live".into())
                .spawn(move || {
                    let t = kinamp_dsp::bpm::estimate(&x, fs).filter(|t| t.confidence >= 0.2).map(|t| t.bpm);
                    tx.send(t).ok();
                })
                .is_ok();
        }
        self.bpm != before
    }
}
