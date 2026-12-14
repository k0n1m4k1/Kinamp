//! HLS (HTTP Live Streaming, RFC 8216) de solo audio.
//!
//! - Master playlist (`#EXT-X-STREAM-INF`): rendición `#EXT-X-MEDIA:TYPE=AUDIO` con URI si
//!   existe; si no, la variante de mayor `BANDWIDTH`.
//! - Media playlist: VOD (`#EXT-X-ENDLIST`) o directo (se refresca cada ~TARGETDURATION/2 y
//!   se encadenan segmentos por número de secuencia; si el servidor ya ha retirado el
//!   siguiente, se sigue por el más antiguo disponible).
//! - Segmentos: MPEG-TS (demux propio: PAT/PMT, AAC ADTS 0x0F, MP3 0x03/0x04), audio
//!   empaquetado (ADTS/MP3 con ID3 inicial) y fMP4/CMAF (`#EXT-X-MAP`, init + fragmentos
//!   concatenados para el lector isomp4 de symphonia).
//! - `#EXT-X-KEY:METHOD=AES-128` (AES-128-CBC + PKCS#7 por segmento; IV explícito o número de
//!   secuencia big-endian). SAMPLE-AES y `#EXT-X-BYTERANGE`: error.
//!
//! Un hilo descarga los segmentos (cola de 2) y [`HlsStream`] entrega el flujo elemental
//! continuo como fuente no seekable de symphonia.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::http::{self, Url};

/// Tope de una playlist (m3u8, pls, m3u).
pub const MAX_PLAYLIST: u64 = 1 << 20;
/// Tope de un segmento (y del init de fMP4).
pub const MAX_SEGMENT: u64 = 32 << 20;
/// Segmentos descargados por delante del decodificador.
const QUEUE: usize = 2;
/// Directo: segmentos desde el final de la ventana con los que se empieza.
const LIVE_START: usize = 3;
/// Directo: fallos seguidos al refrescar la playlist antes de rendirse.
const MAX_REFRESH_FAILS: u32 = 3;

fn bad(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.into())
}

// ------------------------------------------------------------------ playlists

/// Lista de atributos `CLAVE=valor,CLAVE="valor, con comas"` (RFC 8216 §4.2).
fn attrs(s: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some((k, r)) = rest.split_once('=') else { break };
        let (val, r) = if let Some(q) = r.strip_prefix('"') {
            match q.split_once('"') {
                Some((a, b)) => (a, b),
                None => (q, ""),
            }
        } else {
            match r.split_once(',') {
                Some((a, b)) => (a, b),
                None => (r, ""),
            }
        };
        v.push((k.trim().to_ascii_uppercase(), val.trim().to_string()));
        rest = r.trim_start_matches([',', ' ']);
    }
    v
}

fn attr<'a>(a: &'a [(String, String)], k: &str) -> Option<&'a str> {
    a.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str())
}

/// IV `0x…` (hasta 32 dígitos hex, alineado a la derecha).
fn parse_iv(s: &str) -> io::Result<[u8; 16]> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).ok_or_else(|| bad(format!("IV no válido: {s}")))?;
    let n = u128::from_str_radix(h, 16).map_err(|_| bad(format!("IV no válido: {s}")))?;
    if h.len() > 32 {
        return Err(bad(format!("IV de más de 128 bits: {s}")));
    }
    Ok(n.to_be_bytes())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    None,
    Aes128 { uri: Url, iv: Option<[u8; 16]> },
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub seq: u64,
    /// `#EXTINF` en segundos.
    pub dur: f64,
    /// Texto tras la coma de `#EXTINF` (algunas radios ponen ahí el tema).
    pub title: String,
    pub url: Url,
    pub key: Key,
}

#[derive(Clone, Debug, Default)]
pub struct MediaPlaylist {
    /// `#EXT-X-TARGETDURATION` en segundos.
    pub target: f64,
    pub segments: Vec<Segment>,
    pub endlist: bool,
    /// `#EXT-X-MAP` (init de fMP4).
    pub map: Option<Url>,
}

#[derive(Clone, Debug)]
pub struct Variant {
    pub bandwidth: u64,
    pub url: Url,
    pub audio_group: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Rendition {
    pub group: String,
    pub url: Url,
    pub default: bool,
}

#[derive(Clone, Debug)]
pub enum Playlist {
    Master { variants: Vec<Variant>, audio: Vec<Rendition> },
    Media(MediaPlaylist),
}

/// Interpreta una playlist HLS; las URIs se resuelven contra `base`.
pub fn parse(body: &str, base: &Url) -> io::Result<Playlist> {
    let mut variants = Vec::new();
    let mut audio = Vec::new();
    let mut pending_variant: Option<(u64, Option<String>)> = None;
    let mut pl = MediaPlaylist { target: 6.0, ..Default::default() };
    let mut seq = 0u64;
    let mut key = Key::None;
    let mut extinf: Option<(f64, String)> = None;
    let mut is_media = false;
    for line in body.lines().map(|l| l.trim().trim_start_matches('\u{feff}')) {
        if line.is_empty() {
            continue;
        }
        if let Some(t) = line.strip_prefix('#') {
            let (tag, val) = t.split_once(':').unwrap_or((t, ""));
            match tag {
                "EXT-X-STREAM-INF" => {
                    let a = attrs(val);
                    let bw = attr(&a, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0);
                    pending_variant = Some((bw, attr(&a, "AUDIO").map(str::to_string)));
                }
                "EXT-X-MEDIA" => {
                    let a = attrs(val);
                    if attr(&a, "TYPE").is_some_and(|t| t.eq_ignore_ascii_case("AUDIO"))
                        && let Some(u) = attr(&a, "URI")
                    {
                        audio.push(Rendition {
                            group: attr(&a, "GROUP-ID").unwrap_or("").to_string(),
                            url: base.join(u)?,
                            default: attr(&a, "DEFAULT").is_some_and(|d| d.eq_ignore_ascii_case("YES")),
                        });
                    }
                }
                "EXT-X-TARGETDURATION" => {
                    is_media = true;
                    pl.target = val.trim().parse().unwrap_or(6.0);
                }
                "EXT-X-MEDIA-SEQUENCE" => {
                    is_media = true;
                    seq = val.trim().parse().map_err(|_| bad(format!("EXT-X-MEDIA-SEQUENCE no válido: {val}")))?;
                }
                "EXT-X-ENDLIST" => pl.endlist = true,
                "EXT-X-MAP" => {
                    let a = attrs(val);
                    if attr(&a, "BYTERANGE").is_some() {
                        return Err(bad("HLS: EXT-X-MAP con BYTERANGE no soportado"));
                    }
                    let u = attr(&a, "URI").ok_or_else(|| bad("EXT-X-MAP sin URI"))?;
                    pl.map = Some(base.join(u)?);
                }
                "EXT-X-BYTERANGE" => return Err(bad("HLS: EXT-X-BYTERANGE no soportado")),
                "EXT-X-KEY" => {
                    let a = attrs(val);
                    key = match attr(&a, "METHOD").unwrap_or("NONE") {
                        "NONE" => Key::None,
                        "AES-128" => {
                            let u = attr(&a, "URI").ok_or_else(|| bad("EXT-X-KEY AES-128 sin URI"))?;
                            if attr(&a, "KEYFORMAT").is_some_and(|f| f != "identity") {
                                return Err(bad(format!("HLS: KEYFORMAT {} no soportado (DRM)", attr(&a, "KEYFORMAT").unwrap_or(""))));
                            }
                            Key::Aes128 { uri: base.join(u)?, iv: attr(&a, "IV").map(parse_iv).transpose()? }
                        }
                        m if m.starts_with("SAMPLE-AES") => return Err(bad(format!("HLS cifrado {m} no soportado (solo AES-128)"))),
                        m => return Err(bad(format!("HLS: método de cifrado desconocido {m}"))),
                    };
                }
                "EXTINF" => {
                    is_media = true;
                    let (d, t) = val.split_once(',').unwrap_or((val, ""));
                    let d: f64 = d.trim().parse().map_err(|_| bad(format!("EXTINF no válido: {val}")))?;
                    extinf = Some((d.max(0.0), t.trim().to_string()));
                }
                _ => {}
            }
            continue;
        }
        // URI
        if let Some((bw, group)) = pending_variant.take() {
            variants.push(Variant { bandwidth: bw, url: base.join(line)?, audio_group: group });
        } else if let Some((dur, title)) = extinf.take() {
            pl.segments.push(Segment { seq, dur, title, url: base.join(line)?, key: key.clone() });
            seq += 1;
        }
    }
    if !variants.is_empty() || (!audio.is_empty() && !is_media) {
        return Ok(Playlist::Master { variants, audio });
    }
    if !is_media {
        return Err(bad("playlist HLS sin segmentos ni variantes"));
    }
    Ok(Playlist::Media(pl))
}

/// Elige la media playlist de audio de una master; devuelve su URL y el `BANDWIDTH`.
pub fn choose(variants: &[Variant], audio: &[Rendition]) -> Option<(Url, Option<u64>)> {
    let best = variants.iter().max_by_key(|v| v.bandwidth);
    if !audio.is_empty() {
        // Grupo de audio de la mejor variante que declare uno.
        let group = variants.iter().filter(|v| v.audio_group.is_some()).max_by_key(|v| v.bandwidth).and_then(|v| v.audio_group.as_deref());
        let in_group: Vec<&Rendition> = audio.iter().filter(|r| Some(r.group.as_str()) == group).collect();
        let pool: Vec<&Rendition> = if in_group.is_empty() { audio.iter().collect() } else { in_group };
        let r = pool.iter().find(|r| r.default).unwrap_or(&pool[0]);
        return Some((r.url.clone(), None));
    }
    best.map(|v| (v.url.clone(), (v.bandwidth > 0).then_some(v.bandwidth)))
}

fn fetch(url: &Url, max: u64) -> io::Result<Vec<u8>> {
    http::get(url, None)?.read_body(max)
}

/// Descarga con 1 reintento.
fn fetch_retry(url: &Url, max: u64) -> io::Result<Vec<u8>> {
    fetch(url, max).or_else(|_| fetch(url, max))
}

/// Media playlist ya resuelta (tras la master, si la había).
#[derive(Clone, Debug)]
pub struct Hls {
    pub url: Url,
    pub pl: MediaPlaylist,
    /// `BANDWIDTH` de la variante elegida (bit/s).
    pub bandwidth: Option<u64>,
}

impl Hls {
    /// `body`: playlist ya descargada de `url`.
    pub fn open(url: Url, body: &str) -> io::Result<Hls> {
        match parse(body, &url)? {
            Playlist::Media(pl) => Ok(Hls { url, pl, bandwidth: None }),
            Playlist::Master { variants, audio } => {
                let (u, bandwidth) = choose(&variants, &audio).ok_or_else(|| bad("master playlist sin variantes"))?;
                let r = http::get(&u, None)?;
                let u = r.url.clone();
                let body = r.read_body(MAX_PLAYLIST)?;
                match parse(&String::from_utf8_lossy(&body), &u)? {
                    Playlist::Media(pl) => Ok(Hls { url: u, pl, bandwidth }),
                    Playlist::Master { .. } => Err(bad("HLS: master playlist anidada")),
                }
            }
        }
    }

    pub fn is_live(&self) -> bool {
        !self.pl.endlist
    }

    /// Duración (VOD): suma de `#EXTINF`.
    pub fn duration(&self) -> Option<f64> {
        self.pl.endlist.then(|| self.pl.segments.iter().map(|s| s.dur).sum())
    }

    /// Inicio (s, suma de EXTINF) de cada segmento.
    pub fn starts(&self) -> Vec<f64> {
        let mut t = 0.0;
        self.pl
            .segments
            .iter()
            .map(|s| {
                let a = t;
                t += s.dur;
                a
            })
            .collect()
    }

    /// Índice del primer segmento: VOD → 0; directo → `LIVE_START` desde el final.
    pub fn start_index(&self) -> usize {
        if self.is_live() { self.pl.segments.len().saturating_sub(LIVE_START) } else { 0 }
    }

    /// Lanza la descarga desde el segmento `idx` y espera al primero.
    pub fn stream(&self, idx: usize, title: Arc<Mutex<Option<String>>>) -> io::Result<HlsStream> {
        let seq = self.pl.segments.get(idx).map(|s| s.seq).ok_or_else(|| bad("HLS: playlist sin segmentos"))?;
        let (tx, rx) = sync_channel(QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let w = Worker {
            url: self.url.clone(),
            pl: self.pl.clone(),
            next: seq,
            stop: stop.clone(),
            title,
            keys: HashMap::new(),
            demux: TsDemux::default(),
            init_sent: false,
            skipped: 0,
        };
        std::thread::Builder::new().name("kinamp-hls".into()).spawn(move || w.run(tx))?;
        let first = match rx.recv() {
            Ok(r) => r?,
            Err(_) => return Err(bad("HLS: sin segmentos")),
        };
        Ok(HlsStream { kind: first.kind, first_pts: first.pts, cur: first.data, pos: 0, rx: Mutex::new(rx), stop })
    }
}

// ------------------------------------------------------------------ segmentos

/// Flujo que se entrega a symphonia.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Aac,
    Mp3,
    /// fMP4/CMAF (init + fragmentos).
    Mp4,
}

impl Kind {
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Aac => "aac",
            Kind::Mp3 => "mp3",
            Kind::Mp4 => "mp4",
        }
    }
}

/// Tipo por la palabra de sincronía de una trama: ADTS (capa 00) o MPEG audio.
fn sync_kind(d: &[u8]) -> Option<Kind> {
    for w in d.windows(2).take(4096) {
        if w[0] == 0xFF && w[1] & 0xF6 == 0xF0 {
            return Some(Kind::Aac);
        }
        if w[0] == 0xFF && w[1] & 0xE0 == 0xE0 && w[1] & 0x06 != 0 && w[1] & 0x18 != 0x08 {
            return Some(Kind::Mp3);
        }
    }
    None
}

/// Quita etiquetas ID3v2 iniciales (audio empaquetado: llevan el timestamp de transporte).
pub fn strip_id3(mut d: &[u8]) -> &[u8] {
    while d.len() >= 10 && &d[..3] == b"ID3" {
        let size = d[6..10].iter().fold(0usize, |a, &b| (a << 7) | (b & 0x7F) as usize);
        let total = 10 + size + if d[5] & 0x10 != 0 { 10 } else { 0 };
        d = &d[total.min(d.len())..];
    }
    d
}

fn pes_pts(p: &[u8]) -> Option<u64> {
    if p.len() < 14 || p[7] & 0x80 == 0 {
        return None;
    }
    let b = &p[9..14];
    Some((((b[0] >> 1) & 7) as u64) << 30 | (b[1] as u64) << 22 | ((b[2] >> 1) as u64) << 15 | (b[3] as u64) << 7 | (b[4] >> 1) as u64)
}

/// Demultiplexor MPEG-TS mínimo: primera pista de audio AAC (ADTS) o MP3 del primer
/// programa; quita las cabeceras PES y concatena el flujo elemental.
#[derive(Default)]
pub struct TsDemux {
    pmt_pid: Option<u16>,
    es_pid: Option<u16>,
    pub kind: Option<Kind>,
}

impl TsDemux {
    /// Añade a `out` el flujo elemental del segmento; devuelve el primer PTS (90 kHz).
    pub fn push(&mut self, data: &[u8], out: &mut Vec<u8>) -> io::Result<Option<u64>> {
        let mut first_pts = None;
        let mut i = 0;
        while i + 188 <= data.len() {
            if data[i] != 0x47 {
                // Resincroniza en el siguiente 0x47.
                i += 1;
                continue;
            }
            let p = &data[i..i + 188];
            i += 188;
            let pusi = p[1] & 0x40 != 0;
            let pid = ((p[1] as u16 & 0x1F) << 8) | p[2] as u16;
            let afc = (p[3] >> 4) & 3;
            if afc & 1 == 0 {
                continue;
            }
            let start = if afc & 2 != 0 { 5 + p[4] as usize } else { 4 };
            let Some(pl) = p.get(start..) else { continue };
            if pid == 0 && pusi {
                self.pat(pl);
            } else if Some(pid) == self.pmt_pid && pusi {
                self.pmt(pl)?;
            } else if Some(pid) == self.es_pid {
                if pusi {
                    if pl.len() < 9 || pl[..3] != [0, 0, 1] {
                        continue;
                    }
                    if first_pts.is_none() {
                        first_pts = pes_pts(pl);
                    }
                    let h = 9 + pl[8] as usize;
                    out.extend_from_slice(pl.get(h..).unwrap_or(&[]));
                } else {
                    out.extend_from_slice(pl);
                }
            }
        }
        if self.es_pid.is_none() {
            return Err(bad(if self.pmt_pid.is_none() { "MPEG-TS sin PAT" } else { "MPEG-TS sin PMT" }));
        }
        Ok(first_pts)
    }

    /// Sección PSI tras el `pointer_field`: (tabla completa hasta antes del CRC).
    fn section(pl: &[u8]) -> Option<&[u8]> {
        let ptr = *pl.first()? as usize;
        let s = pl.get(1 + ptr..)?;
        let len = ((*s.get(1)? as usize & 0x0F) << 8) | *s.get(2)? as usize;
        s.get(..(3 + len).checked_sub(4)?)
    }

    fn pat(&mut self, pl: &[u8]) {
        let Some(s) = Self::section(pl) else { return };
        if s.first() != Some(&0) {
            return;
        }
        for e in s.get(8..).unwrap_or(&[]).as_chunks::<4>().0 {
            let prog = u16::from_be_bytes([e[0], e[1]]);
            if prog != 0 {
                self.pmt_pid = Some(((e[2] as u16 & 0x1F) << 8) | e[3] as u16);
                return;
            }
        }
    }

    fn pmt(&mut self, pl: &[u8]) -> io::Result<()> {
        let Some(s) = Self::section(pl) else { return Ok(()) };
        if s.first() != Some(&2) || s.len() < 12 {
            return Ok(());
        }
        let mut i = 12 + (((s[10] as usize & 0x0F) << 8) | s[11] as usize);
        let mut other = Vec::new();
        while i + 5 <= s.len() {
            let st = s[i];
            let pid = ((s[i + 1] as u16 & 0x1F) << 8) | s[i + 2] as u16;
            let kind = match st {
                0x0F => Some(Kind::Aac),
                0x03 | 0x04 => Some(Kind::Mp3),
                _ => None,
            };
            if let Some(k) = kind {
                if self.kind.is_some_and(|x| x != k) {
                    return Err(bad("HLS: cambio de códec de audio entre segmentos"));
                }
                self.es_pid = Some(pid);
                self.kind = Some(k);
                return Ok(());
            }
            other.push(st);
            i += 5 + (((s[i + 3] as usize & 0x0F) << 8) | s[i + 4] as usize);
        }
        Err(bad(if other.contains(&0x11) {
            "MPEG-TS con AAC LATM (stream_type 0x11) no soportado".to_string()
        } else if other.iter().any(|t| matches!(t, 0x81 | 0x87 | 0xDB | 0xCF | 0xC1 | 0xC2)) {
            format!("MPEG-TS con audio cifrado o AC-3/E-AC-3 no soportado (stream_type {other:02X?})")
        } else {
            format!("MPEG-TS sin pista AAC/MP3 (stream_type {other:02X?})")
        }))
    }
}

fn decrypt(mut data: Vec<u8>, key: &[u8; 16], iv: &[u8; 16]) -> io::Result<Vec<u8>> {
    use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    if !data.len().is_multiple_of(16) {
        return Err(bad(format!("AES-128: segmento de {} bytes, no múltiplo de 16", data.len())));
    }
    let n = cbc::Decryptor::<aes::Aes128>::new(key.into(), iv.into())
        .decrypt_padded::<Pkcs7>(&mut data)
        .map_err(|_| bad("AES-128: relleno PKCS#7 no válido (¿clave o IV incorrectos?)"))?
        .len();
    data.truncate(n);
    Ok(data)
}

pub struct Chunk {
    pub data: Vec<u8>,
    pub kind: Kind,
    /// Primer PTS (90 kHz) del segmento MPEG-TS.
    pub pts: Option<u64>,
}

/// Qué hacer con la playlist actual y el siguiente número de secuencia.
#[derive(Debug, PartialEq)]
pub enum Pick {
    Seg(usize),
    /// El siguiente ya no está (directo atrasado): se sigue por el más antiguo.
    Skipped(usize),
    Wait,
    End,
}

pub fn pick(pl: &MediaPlaylist, next: u64) -> Pick {
    if let Some(i) = pl.segments.iter().position(|s| s.seq == next) {
        return Pick::Seg(i);
    }
    match pl.segments.first() {
        Some(f) if f.seq > next => Pick::Skipped(0),
        _ if pl.endlist => Pick::End,
        _ => Pick::Wait,
    }
}

struct Worker {
    url: Url,
    pl: MediaPlaylist,
    next: u64,
    stop: Arc<AtomicBool>,
    title: Arc<Mutex<Option<String>>>,
    keys: HashMap<String, [u8; 16]>,
    demux: TsDemux,
    init_sent: bool,
    skipped: u64,
}

impl Worker {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Duerme `d` en tramos de 200 ms (parar tarda como mucho eso); `false` si se pidió parar.
    fn sleep(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.stopped() {
                return false;
            }
            std::thread::sleep((end - Instant::now()).min(Duration::from_millis(200)));
        }
        !self.stopped()
    }

    fn run(mut self, tx: SyncSender<io::Result<Chunk>>) {
        let refresh = Duration::from_secs_f64((self.pl.target / 2.0).clamp(0.25, 10.0));
        // Directo sin segmentos nuevos durante 3·TARGETDURATION + 10 s: fin del stream.
        let give_up = Duration::from_secs_f64(3.0 * self.pl.target + 10.0);
        let mut last_new = Instant::now();
        let mut last_refresh = Instant::now();
        let mut fails = 0;
        loop {
            if self.stopped() {
                return;
            }
            let i = match pick(&self.pl, self.next) {
                Pick::Seg(i) => i,
                Pick::Skipped(i) => {
                    self.skipped += self.pl.segments[i].seq - self.next;
                    i
                }
                Pick::End => return,
                Pick::Wait => {
                    if last_new.elapsed() > give_up {
                        return;
                    }
                    if !self.sleep(refresh.saturating_sub(last_refresh.elapsed())) {
                        return;
                    }
                    last_refresh = Instant::now();
                    match self.refresh() {
                        Ok(()) => fails = 0,
                        Err(e) => {
                            fails += 1;
                            if fails >= MAX_REFRESH_FAILS {
                                let _ = tx.send(Err(e));
                                return;
                            }
                        }
                    }
                    continue;
                }
            };
            let seg = self.pl.segments[i].clone();
            self.next = seg.seq + 1;
            last_new = Instant::now();
            if !seg.title.is_empty() {
                *self.title.lock().unwrap() = Some(seg.title.clone());
            }
            let r = self.load(&seg);
            let err = r.is_err();
            if tx.send(r).is_err() || err {
                return;
            }
        }
    }

    fn refresh(&mut self) -> io::Result<()> {
        let body = fetch(&self.url, MAX_PLAYLIST)?;
        match parse(&String::from_utf8_lossy(&body), &self.url)? {
            Playlist::Media(pl) => {
                self.pl = pl;
                Ok(())
            }
            Playlist::Master { .. } => Err(bad("HLS: la media playlist pasó a ser master")),
        }
    }

    fn key(&mut self, uri: &Url) -> io::Result<[u8; 16]> {
        let k = uri.to_string();
        if let Some(v) = self.keys.get(&k) {
            return Ok(*v);
        }
        let v = fetch_retry(uri, 64)?;
        let v: [u8; 16] = v.as_slice().try_into().map_err(|_| bad(format!("clave AES-128 de {} bytes (se esperan 16)", v.len())))?;
        // Las claves rotan en directo: guardar solo unas pocas recientes.
        if self.keys.len() >= 8 {
            self.keys.clear();
        }
        self.keys.insert(k, v);
        Ok(v)
    }

    fn load(&mut self, seg: &Segment) -> io::Result<Chunk> {
        let mut raw = fetch_retry(&seg.url, MAX_SEGMENT)?;
        if let Key::Aes128 { uri, iv } = &seg.key {
            let k = self.key(uri)?;
            let iv = iv.unwrap_or_else(|| (seg.seq as u128).to_be_bytes());
            raw = decrypt(raw, &k, &iv)?;
        }
        if let Some(map) = &self.pl.map {
            let mut data = Vec::new();
            if !self.init_sent {
                data = fetch_retry(map, MAX_SEGMENT)?;
                self.init_sent = true;
            }
            data.extend_from_slice(&raw);
            return Ok(Chunk { data, kind: Kind::Mp4, pts: None });
        }
        if raw.first() == Some(&0x47) && raw.get(188).is_none_or(|&b| b == 0x47) {
            let mut data = Vec::with_capacity(raw.len());
            let pts = self.demux.push(&raw, &mut data)?;
            let kind = self.demux.kind.ok_or_else(|| bad("MPEG-TS sin pista de audio"))?;
            return Ok(Chunk { data, kind, pts });
        }
        let es = strip_id3(&raw);
        let kind = sync_kind(es).ok_or_else(|| bad(format!("segmento HLS de formato desconocido ({})", seg.url.last_segment())))?;
        Ok(Chunk { data: es.to_vec(), kind, pts: None })
    }
}

// ------------------------------------------------------------------ fuente

/// Flujo elemental continuo (no seekable) para symphonia.
pub struct HlsStream {
    pub kind: Kind,
    /// Primer PTS del primer segmento (MPEG-TS).
    pub first_pts: Option<u64>,
    cur: Vec<u8>,
    pos: usize,
    rx: Mutex<Receiver<io::Result<Chunk>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for HlsStream {
    fn drop(&mut self) {
        // El hilo lo ve en ≤ 50 ms (o al volver de la petición en curso, ≤ 10 s) y termina.
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Read for HlsStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.cur.len() {
            match self.rx.get_mut().unwrap().recv() {
                Ok(c) => {
                    let c = c?;
                    self.cur = c.data;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.cur.len() - self.pos);
        buf[..n].copy_from_slice(&self.cur[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Seek for HlsStream {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "HLS: seek por segmentos (no por bytes)"))
    }
}

impl symphonia::core::io::MediaSource for HlsStream {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("http://h/a/b/list.m3u8").unwrap()
    }

    #[test]
    fn attrs_quoted() {
        let a = attrs(r#"TYPE=AUDIO,GROUP-ID="aud",NAME="Inglés, 2",URI="x/a.m3u8",DEFAULT=YES"#);
        assert_eq!(attr(&a, "NAME"), Some("Inglés, 2"));
        assert_eq!(attr(&a, "URI"), Some("x/a.m3u8"));
        assert_eq!(attr(&a, "DEFAULT"), Some("YES"));
        assert_eq!(parse_iv("0x1").unwrap()[15], 1);
        assert_eq!(parse_iv("0x000102030405060708090A0B0C0D0E0F").unwrap(), core::array::from_fn::<u8, 16, _>(|i| i as u8));
        assert!(parse_iv("123").is_err());
    }

    #[test]
    fn master_choice() {
        let m = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.5\"\nlo.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=256000\nhi/hi.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=128000\nmid.m3u8\n";
        let Playlist::Master { variants, audio } = parse(m, &base()).unwrap() else { panic!() };
        let (u, bw) = choose(&variants, &audio).unwrap();
        assert_eq!((u.path.as_str(), bw), ("/a/b/hi/hi.m3u8", Some(256000)));

        let m = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a1\",NAME=\"x\",URI=\"a1.m3u8\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a2\",NAME=\"y\",URI=\"a2-no.m3u8\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a2\",NAME=\"z\",DEFAULT=YES,URI=\"/a2.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO=\"a2\"\nv.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=300000,AUDIO=\"a1\"\nv1.m3u8\n";
        let Playlist::Master { variants, audio } = parse(m, &base()).unwrap() else { panic!() };
        let (u, bw) = choose(&variants, &audio).unwrap();
        assert_eq!((u.path.as_str(), bw), ("/a2.m3u8", None));
    }

    #[test]
    fn media_playlist_keys_and_errors() {
        let m = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:7\n#EXTINF:4.0,Tema A\ns7.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\",IV=0x10\n#EXTINF:3.5,\nhttp://o/s8.ts\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:4,\ns9.ts\n";
        let Playlist::Media(p) = parse(m, &base()).unwrap() else { panic!() };
        assert_eq!((p.target, p.endlist, p.segments.len()), (4.0, false, 3));
        assert_eq!(p.segments.iter().map(|s| s.seq).collect::<Vec<_>>(), [7, 8, 9]);
        assert_eq!(p.segments[0].title, "Tema A");
        assert_eq!(p.segments[1].url.to_string(), "http://o/s8.ts");
        let mut iv = [0u8; 16];
        iv[15] = 0x10;
        assert_eq!(p.segments[1].key, Key::Aes128 { uri: Url::parse("http://h/a/b/k.bin").unwrap(), iv: Some(iv) });
        assert_eq!(p.segments[2].key, Key::None);
        let e = parse("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXTINF:4,\na.ts\n", &base()).unwrap_err();
        assert!(e.to_string().contains("SAMPLE-AES no soportado"), "{e}");
        assert!(parse("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n#EXT-X-BYTERANGE:100@0\na.ts\n", &base()).is_err());
    }

    #[test]
    fn live_sequence_pick() {
        let mk = |first: u64, n: u64, end: bool| MediaPlaylist {
            target: 2.0,
            endlist: end,
            map: None,
            segments: (first..first + n).map(|seq| Segment { seq, dur: 2.0, title: String::new(), url: base(), key: Key::None }).collect(),
        };
        assert_eq!(pick(&mk(10, 3, false), 11), Pick::Seg(1));
        assert_eq!(pick(&mk(10, 3, false), 13), Pick::Wait);
        assert_eq!(pick(&mk(10, 3, true), 13), Pick::End);
        // El servidor ya retiró 5..9: se sigue por el más antiguo (10), sin repetir.
        assert_eq!(pick(&mk(10, 3, false), 5), Pick::Skipped(0));
        assert_eq!(pick(&mk(0, 0, false), 0), Pick::Wait);
    }

    #[test]
    fn id3_and_sync() {
        let mut d = b"ID3\x04\x00\x00\x00\x00\x00\x05abcde".to_vec();
        d.extend_from_slice(&[0xFF, 0xF1, 0x50, 0x80]);
        assert_eq!(strip_id3(&d), &[0xFF, 0xF1, 0x50, 0x80]);
        assert_eq!(sync_kind(&[0xFF, 0xF1]), Some(Kind::Aac));
        assert_eq!(sync_kind(&[0xFF, 0xFB, 0x90]), Some(Kind::Mp3));
        assert_eq!(sync_kind(b"hola"), None);
    }

    #[test]
    fn aes128_cbc_roundtrip() {
        use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
        let (k, iv) = ([7u8; 16], (5u128).to_be_bytes());
        let pt = b"segmento de prueba de 37 bytes......!".to_vec();
        let mut buf = pt.clone();
        buf.resize(48, 0);
        let ct = cbc::Encryptor::<aes::Aes128>::new(&k.into(), &iv.into()).encrypt_padded::<Pkcs7>(&mut buf, pt.len()).unwrap().to_vec();
        assert_eq!(decrypt(ct.clone(), &k, &iv).unwrap(), pt);
        assert!(decrypt(ct[..47].to_vec(), &k, &iv).is_err(), "longitud no múltiplo de 16");
    }
}
