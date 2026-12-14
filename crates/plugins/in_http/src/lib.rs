//! `in_http`: audio por HTTP/HTTPS.
//!
//! - Ficheros remotos (`https://…/tema.flac`): seek por `Range` si el servidor lo admite.
//! - Radio Icecast/SHOUTcast (v1 `ICY 200 OK` incluido): título en vivo (`StreamTitle`).
//! - Playlists de radio (`.pls`, `.m3u`): se abre la primera entrada reproducible.
//! - HLS (`.m3u8` con `#EXT-X-`): VOD y directo, MPEG-TS/ADTS/MP3/fMP4, AES-128 ([`hls`]).
//! - Directorio de emisoras: catálogo JSON local (`data/emisoras/*.json` + `<config>/emisoras.json`).
//!
//! Códecs: los de Symphonia habilitados aquí (MP3, AAC/ADTS, MP4/ALAC, Ogg Vorbis, FLAC,
//! WAV). Sin Opus (Symphonia 0.6.1 no lo trae).

pub mod hls;
pub mod http;
pub mod catalog;
pub mod radio;

use std::path::Path;
use std::sync::{Arc, Mutex};

use in_symphonia_common::SymphoniaDecoder;
use kinamp_core::{Decoder, DirEntry, InputConfig, InputPlugin, Result, StreamSpec, TrackInfo, err, url_scheme};

use http::{HttpSource, Response, Url};

/// Tope de una playlist descargada.
const MAX_PLAYLIST: u64 = hls::MAX_PLAYLIST;

pub struct HttpInput;

/// Extensión de formato a partir del `Content-Type` (pista para symphonia).
fn ext_for(ct: &str) -> Option<&'static str> {
    Some(match ct {
        "audio/mpeg" | "audio/mp3" | "audio/mpeg3" | "audio/x-mpeg" => "mp3",
        "audio/aac" | "audio/aacp" | "audio/x-aac" | "audio/x-hx-aac-adts" => "aac",
        "audio/ogg" | "application/ogg" | "audio/vorbis" | "audio/x-ogg" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "m4a",
        _ => return None,
    })
}

fn is_playlist(ct: &str, url: &Url) -> bool {
    let seg = url.last_segment().to_ascii_lowercase();
    matches!(ct, "audio/x-scpls" | "audio/scpls" | "application/pls+xml" | "audio/x-mpegurl" | "audio/mpegurl" | "application/x-mpegurl" | "application/vnd.apple.mpegurl")
        || ((seg.ends_with(".pls") || seg.ends_with(".m3u") || seg.ends_with(".m3u8")) && (ct.is_empty() || ct.starts_with("text/") || ct == "application/octet-stream"))
}

/// Primera URL de una playlist PLS o M3U. HLS (`#EXT-X-…`) va por [`hls`], no por aquí.
pub fn first_entry(body: &str) -> Result<String> {
    if body.contains("#EXT-X-") {
        return Err(err!("HLS (playlist .m3u8 segmentada) no soportado"));
    }
    for l in body.lines().map(|l| l.trim().trim_start_matches('\u{feff}')) {
        if l.is_empty() || l.starts_with('#') || l.starts_with('[') {
            continue;
        }
        // PLS: FileN=url
        if let Some((k, v)) = l.split_once('=') {
            if k.trim().to_ascii_lowercase().starts_with("file") {
                return Ok(v.trim().to_string());
            }
            continue;
        }
        return Ok(l.to_string());
    }
    Err(err!("playlist sin entradas"))
}

enum Target {
    Direct(Response),
    /// HLS; `title` = último segmento de la URL de la primera playlist HLS.
    Hls { hls: hls::Hls, title: String },
}

/// Título a partir del último segmento de la URL (sin extensión) o del host.
fn url_title(u: &Url) -> String {
    let seg = u.last_segment();
    let stem = seg.rsplit_once('.').map(|x| x.0).unwrap_or(seg);
    if stem.is_empty() { u.host.clone() } else { stem.replace("%20", " ") }
}

/// Abre la URL resolviendo playlists (hasta 3 niveles) y detectando HLS.
fn connect(s: &str) -> Result<Target> {
    let mut url = Url::parse(s)?;
    for _ in 0..3 {
        let r = http::get(&url, None)?;
        let ct = r.content_type();
        if !is_playlist(&ct, &r.url) {
            return Ok(Target::Direct(r));
        }
        let base = r.url.clone();
        let body = r.read_body(MAX_PLAYLIST)?;
        let body = String::from_utf8_lossy(&body);
        if body.contains("#EXT-X-") {
            let title = url_title(&base);
            return Ok(Target::Hls { hls: hls::Hls::open(base, &body)?, title });
        }
        let next = first_entry(&body)?;
        if url_scheme(Path::new(&next)).is_some_and(|s| !matches!(s, "http" | "https" | "icy")) {
            return Err(err!("la playlist apunta a {next}: ábrala directamente (otro plugin)"));
        }
        url = base.join(&next)?;
    }
    Err(err!("playlists anidadas en más de 3 niveles"))
}

/// Datos de la cabecera para la playlist y el display.
fn header_info(r: &Response) -> TrackInfo {
    let ct = r.content_type();
    let mut info = TrackInfo {
        title: r.header("icy-name").map(str::to_string).filter(|s| !s.is_empty()),
        bitrate_kbps: r.header("icy-br").and_then(|b| b.split(',').next()?.trim().parse().ok()),
        codec: ext_for(&ct).map(|e| e.to_ascii_uppercase()).unwrap_or_default(),
        ..Default::default()
    };
    // icy-audio-info: "ice-samplerate=44100;ice-bitrate=128;ice-channels=2"
    if let Some(ai) = r.header("ice-audio-info").or_else(|| r.header("icy-audio-info")) {
        for kv in ai.split(';') {
            match kv.split_once('=') {
                Some(("ice-samplerate", v)) => info.sample_rate = v.parse().unwrap_or(0),
                Some(("ice-channels", v)) => info.channels = v.parse().unwrap_or(0),
                _ => {}
            }
        }
    }
    if info.title.is_none() {
        info.title = Some(url_title(&r.url));
    }
    info
}

pub struct HttpDecoder {
    inner: SymphoniaDecoder,
    title: Arc<Mutex<Option<String>>>,
    last: Option<String>,
}

impl Decoder for HttpDecoder {
    fn info(&self) -> &TrackInfo {
        self.inner.info()
    }
    fn spec(&self) -> StreamSpec {
        self.inner.spec()
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        self.inner.read(out)
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        // Emisora en directo (sin duración): Symphonia, sobre una fuente sin seek, «salta»
        // leyendo hacia delante, y el servidor entrega a ritmo real: un seek a 600 s bloqueaba
        // el motor 600 s (QA 05-12: cambiar de salida con la radio sonando colgaba Kinamp).
        if self.inner.info().duration.is_none() {
            return Err(err!("emisora en directo: sin seek"));
        }
        self.inner.seek(secs)
    }
    fn live_title(&mut self) -> Option<String> {
        let t = self.title.lock().unwrap().clone();
        if t.is_some() && t != self.last {
            self.last = t.clone();
            return t;
        }
        None
    }
}

/// HLS: decodificador sobre [`hls::HlsStream`]. Seek (solo VOD): se reabre desde el
/// segmento que contiene el instante y se descartan los frames hasta él. El inicio del
/// segmento sale del PTS de MPEG-TS relativo al primero (exacto a 1/90 000 s) o, sin PTS,
/// de la suma de `#EXTINF`.
pub struct HlsDecoder {
    hls: hls::Hls,
    inner: SymphoniaDecoder,
    info: TrackInfo,
    title: Arc<Mutex<Option<String>>>,
    last: Option<String>,
    /// PTS del primer segmento (origen de tiempos).
    pts0: Option<u64>,
    skip: u64,
    scratch: Vec<f64>,
}

impl HlsDecoder {
    fn open(hls: hls::Hls, title_s: String) -> Result<HlsDecoder> {
        let title = Arc::new(Mutex::new(None));
        let src = hls.stream(hls.start_index(), title.clone())?;
        let pts0 = src.first_pts;
        let ext = src.kind.ext();
        let inner = SymphoniaDecoder::open_source(Box::new(src), Some(ext), None, "", None).map_err(|e| {
            if ext == "mp4" { err!("HLS fMP4 no soportado ({})", e.0) } else { e }
        })?;
        let mut info = inner.info().clone();
        info.title = Some(title_s);
        info.duration = hls.duration();
        if let Some(bw) = hls.bandwidth {
            info.bitrate_kbps = Some((bw as f64 / 1000.0).round() as u32);
        }
        Ok(HlsDecoder { hls, inner, info, title, last: None, pts0, skip: 0, scratch: Vec::new() })
    }
}

impl Decoder for HlsDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        self.inner.spec()
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let ch = self.inner.spec().channels as usize;
        while self.skip > 0 {
            self.scratch.clear();
            let n = self.inner.read(&mut self.scratch)?;
            if n == 0 {
                return Ok(0);
            }
            let d = (self.skip as usize).min(n);
            self.skip -= d as u64;
            if d < n {
                out.extend_from_slice(&self.scratch[d * ch..]);
                return Ok(n - d);
            }
        }
        self.inner.read(out)
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        if self.hls.is_live() {
            return Err(err!("HLS en directo: sin seek"));
        }
        let starts = self.hls.starts();
        let secs = secs.clamp(0.0, self.info.duration.unwrap_or(0.0));
        let idx = starts.iter().rposition(|&t| t <= secs).unwrap_or(0);
        let src = self.hls.stream(idx, self.title.clone())?;
        let start = match (src.first_pts, self.pts0) {
            (Some(p), Some(p0)) => (p.wrapping_sub(p0) & ((1 << 33) - 1)) as f64 / 90_000.0,
            _ => starts[idx],
        };
        let ext = src.kind.ext();
        let inner = SymphoniaDecoder::open_source(Box::new(src), Some(ext), None, "", None)?;
        if inner.spec() != self.inner.spec() {
            return Err(err!("HLS: el formato cambió entre segmentos"));
        }
        self.inner = inner;
        let fs = self.inner.spec().sample_rate as f64;
        self.skip = ((secs - start) * fs).round().max(0.0) as u64;
        Ok(start.max(secs))
    }
    fn live_title(&mut self) -> Option<String> {
        let t = self.title.lock().unwrap().clone();
        if t.is_some() && t != self.last {
            self.last = t.clone();
            return t;
        }
        None
    }
}

impl InputPlugin for HttpInput {
    fn id(&self) -> &'static str {
        "in_http"
    }
    fn name(&self) -> &'static str {
        "Streams HTTP/HTTPS y radio por Internet"
    }
    fn description(&self) -> &'static str {
        "URLs http(s):// e icy:// (ficheros remotos, Icecast/SHOUTcast con título en vivo, playlists .pls/.m3u, HLS .m3u8 VOD y directo con AES-128). TLS con rustls (graviola, X25519MLKEM768) y raíces de Mozilla. Directorio de emisoras: catálogo JSON (data/emisoras + emisoras.json del usuario). Sin Opus."
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }
    fn probe(&self, path: &Path, _header: &[u8]) -> u8 {
        if matches!(url_scheme(path), Some("http" | "https" | "icy")) { 90 } else { 0 }
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        with_alternates(path, |p| self.open_one(p))
    }
    fn read_info(&self, path: &Path, _cfg: &InputConfig) -> Result<TrackInfo> {
        with_alternates(path, |p| self.read_info_one(p))
    }
    fn configure(&self, key: &str, value: &str) {
        if key == "kinamp.config_dir" {
            *catalog::CONFIG_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::path::PathBuf::from(value));
        }
    }
    fn has_directory(&self) -> bool {
        true
    }
    fn search(&self, query: &str, limit: usize) -> Option<Result<Vec<DirEntry>>> {
        Some(radio::search(query, limit))
    }
}

/// Prueba `path` y, si falla y es una emisora del catálogo con URLs alternativas (otros
/// servidores de la misma emisora), cada una en orden. El error final es el de la principal
/// más el número de alternativas probadas.
fn with_alternates<T>(path: &Path, mut f: impl FnMut(&Path) -> Result<T>) -> Result<T> {
    let first = match f(path) {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    let url = path.to_string_lossy();
    let alts = catalog::alternates(&url);
    for a in &alts {
        eprintln!("in_http: {url}: {first}; se prueba la URL alternativa {a}");
        match f(Path::new(a)) {
            Ok(v) => return Ok(v),
            Err(e) => eprintln!("in_http: alternativa {a}: {e}"),
        }
    }
    if alts.is_empty() { Err(first) } else { Err(err!("{first} (y {} URL alternativas de la emisora)", alts.len())) }
}

impl HttpInput {
    fn open_one(&self, path: &Path) -> Result<Box<dyn Decoder>> {
        let r = match connect(&path.to_string_lossy())? {
            Target::Direct(r) => r,
            Target::Hls { hls, title } => return Ok(Box::new(HlsDecoder::open(hls, title)?)),
        };
        let head = header_info(&r);
        let ct = r.content_type();
        let ext = ext_for(&ct).or_else(|| {
            let seg = r.url.last_segment();
            let e = seg.rsplit_once('.')?.1.to_ascii_lowercase();
            ["mp3", "aac", "m4a", "ogg", "oga", "flac", "wav"].into_iter().find(|x| *x == e)
        });
        let src = HttpSource::new(r);
        let title = src.title();
        let len = src.byte_len_hint();
        let mut inner = SymphoniaDecoder::open_source(Box::new(src), ext, len, "", None)?;
        let i = inner.info_mut();
        if head.title.is_some() {
            i.title = head.title;
        }
        if i.bitrate_kbps.is_none() {
            i.bitrate_kbps = head.bitrate_kbps;
        }
        Ok(Box::new(HttpDecoder { inner, title, last: None }))
    }

    fn read_info_one(&self, path: &Path) -> Result<TrackInfo> {
        // Radio en vivo: solo cabeceras (no hay duración que medir y decodificar cuesta).
        let r = match connect(&path.to_string_lossy())? {
            Target::Direct(r) => r,
            // HLS: hace falta el primer segmento para conocer códec y frecuencia.
            Target::Hls { hls, title } => return Ok(HlsDecoder::open(hls, title)?.info.clone()),
        };
        if r.is_icy() || r.content_len().is_none() {
            return Ok(header_info(&r));
        }
        drop(r);
        Ok(self.open_one(path)?.info().clone())
    }
}

impl HttpSource {
    fn byte_len_hint(&self) -> Option<u64> {
        symphonia::core::io::MediaSource::byte_len(self)
    }
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    Arc::new(HttpInput)
}

kinamp_core::export_plugins!(input: plugin());

#[cfg(test)]
mod tests;
