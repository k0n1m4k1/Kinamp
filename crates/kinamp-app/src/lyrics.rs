//! Letras sincronizadas: búsqueda, caché y línea que toca en cada instante.
//!
//! Fuentes, por orden (la primera que tenga letra gana):
//! 1. `<fichero>.lrc` junto a la pista (mismo nombre).
//! 2. Letra incrustada en las etiquetas (ID3 `USLT`, Vorbis `LYRICS`, MP4 `©lyr`; vía lofty).
//! 3. Caché `<config>/letras/<clave>.lrc` (resultados anteriores de LRCLIB).
//! 4. LRCLIB (`lrclib.net`, gratis y sin clave), si está permitido: se envían título, artista,
//!    álbum y duración. Si no hay letra se anota (`<clave>.none`) y no se vuelve a preguntar
//!    en [`RETRY_DAYS`] días.
//!
//! Una letra sin marcas de tiempo (texto plano) se guarda pero no se muestra sobre la
//! visualización: no se sabe qué línea toca. El desfase por pista (adelantar/retrasar) va en
//! `<config>/letras/desfases.tsv`.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Días que se recuerda «sin letra» antes de volver a preguntar a LRCLIB.
pub const RETRY_DAYS: u64 = 7;
const HOST: &str = "lrclib.net";

/// Letra: líneas con su instante (s). `synced = false`: texto plano (instantes a 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<(f64, String)>,
    pub synced: bool,
    pub source: &'static str,
}

/// Interpreta un `.lrc` (o texto plano). Admite varias marcas por línea
/// (`[00:12.00][01:30.50]texto`), `[offset:±ms]`, marcas por palabra (`<00:12.30>`) y
/// etiquetas de cabecera (`[ar:…]`, que se ignoran). `None` si no hay texto.
pub fn parse_lrc(text: &str, source: &'static str) -> Option<Lyrics> {
    let mut offset = 0.0;
    let mut lines: Vec<(f64, String)> = Vec::new();
    let mut plain: Vec<String> = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            let tag = &r[..end];
            if let Some(t) = parse_time(tag) {
                times.push(t);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                offset = v.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
            }
            rest = r[end + 1..].trim_start();
        }
        let words = strip_word_tags(rest);
        if times.is_empty() {
            // Línea sin marca: texto plano (salvo cabeceras `[xx:…]` ya consumidas).
            if !raw.trim_start().starts_with('[') {
                plain.push(words);
            }
        } else {
            for t in times {
                lines.push((t, words.clone()));
            }
        }
    }
    if !lines.is_empty() {
        // `offset` positivo = la letra va antes (convención LRC).
        for l in &mut lines {
            l.0 = (l.0 - offset).max(0.0);
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        return Some(Lyrics { lines, synced: true, source });
    }
    while plain.last().is_some_and(|l| l.is_empty()) {
        plain.pop();
    }
    if plain.iter().all(|l| l.is_empty()) {
        return None;
    }
    Some(Lyrics { lines: plain.into_iter().map(|l| (0.0, l)).collect(), synced: false, source })
}

/// `mm:ss`, `mm:ss.xx` o `mm:ss:xx` → segundos.
fn parse_time(tag: &str) -> Option<f64> {
    let (m, s) = tag.split_once(':')?;
    let m: f64 = m.trim().parse().ok()?;
    let s = s.trim().replacen(':', ".", 1);
    let s: f64 = s.parse().ok()?;
    (m >= 0.0 && (0.0..60.0).contains(&s)).then_some(m * 60.0 + s)
}

fn strip_word_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        match rest[i..].find('>') {
            Some(j) if parse_time(&rest[i + 1..i + j]).is_some() => rest = &rest[i + j + 1..],
            _ => {
                out.push('<');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Avance de la línea siguiente (s): se anuncia en las pausas instrumentales.
const PREVIEW: f64 = 4.0;

impl Lyrics {
    /// Texto para la visualización en el instante `t` (s): línea que se canta y, tras `\n`,
    /// la siguiente. Vacío si no hay nada que mostrar (antes de la primera, pausas largas,
    /// letra sin sincronizar).
    pub fn display_at(&self, t: f64) -> String {
        if !self.synced || self.lines.is_empty() {
            return String::new();
        }
        let i = self.lines.partition_point(|l| l.0 <= t);
        let next = self.lines[i..].iter().find(|l| !l.1.is_empty());
        let near = |l: &(f64, String)| l.0 - t <= PREVIEW;
        let cur = i.checked_sub(1).map(|k| self.lines[k].1.as_str()).unwrap_or("");
        match (cur.is_empty(), next) {
            (false, Some(n)) => format!("{cur}\n{}", n.1),
            (false, None) => cur.to_string(),
            (true, Some(n)) if near(n) => format!("\n{}", n.1),
            _ => String::new(),
        }
    }
}

// ---------------------------------------------------------------- búsqueda

/// Petición: pista y datos para LRCLIB.
#[derive(Debug, Clone)]
pub struct Query {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<f64>,
    pub online: bool,
}

/// Canal de peticiones al hilo de búsqueda y de sus respuestas (ruta, letra).
type Worker = (Sender<Query>, Receiver<(PathBuf, Option<Arc<Lyrics>>)>);

pub struct LyricsService {
    /// Hilo de búsqueda: se crea con la primera consulta (con las letras desactivadas no
    /// existe).
    worker: Option<Worker>,
    pub cache: HashMap<PathBuf, Option<Arc<Lyrics>>>,
    pending: Option<PathBuf>,
    dir: PathBuf,
    offsets: HashMap<PathBuf, f64>,
}

impl LyricsService {
    pub fn new(config_dir: &Path) -> LyricsService {
        let dir = config_dir.join("letras");
        let offsets = load_offsets(&dir.join("desfases.tsv"));
        LyricsService { worker: None, cache: HashMap::new(), pending: None, dir, offsets }
    }

    fn worker(&mut self) -> &Worker {
        let d = self.dir.clone();
        self.worker.get_or_insert_with(|| {
            let (tx, qrx) = channel::<Query>();
            let (rtx, rx) = channel();
            std::thread::Builder::new()
                .name("letras".into())
                .spawn(move || {
                    while let Ok(q) = qrx.recv() {
                        let r = find(&q, &d).map(Arc::new);
                        if rtx.send((q.path, r)).is_err() {
                            break;
                        }
                    }
                })
                .ok();
            (tx, rx)
        })
    }

    /// Letra de `q.path`: `Some(..)` si ya se conoce (puede ser «no hay»), `None` mientras se
    /// busca (la búsqueda se lanza una vez por pista).
    pub fn get(&mut self, q: Query) -> Option<Option<Arc<Lyrics>>> {
        while let Some(Ok((p, r))) = self.worker.as_ref().map(|w| w.1.try_recv()) {
            if self.pending.as_ref() == Some(&p) {
                self.pending = None;
            }
            self.cache.insert(p, r);
        }
        if self.cache.len() > 64 {
            // Sesiones largas: no acumular letras de todas las pistas oídas.
            self.cache.retain(|p, _| *p == q.path);
        }
        if let Some(r) = self.cache.get(&q.path) {
            return Some(r.clone());
        }
        if self.pending.is_none() {
            self.pending = Some(q.path.clone());
            let _ = self.worker().0.send(q);
        }
        None
    }

    /// Olvida la letra de `path` (para buscarla de nuevo, p. ej. tras permitir LRCLIB).
    pub fn forget(&mut self, path: &Path) {
        self.cache.remove(path);
    }

    pub fn offset(&self, path: &Path) -> f64 {
        self.offsets.get(path).copied().unwrap_or(0.0)
    }

    /// Suma `d` s al desfase de `path` (positivo = la letra va antes) y lo guarda.
    pub fn nudge(&mut self, path: &Path, d: f64) -> f64 {
        let v = ((self.offset(path) + d) * 10.0).round() / 10.0;
        if v.abs() < 0.05 {
            self.offsets.remove(path);
        } else {
            self.offsets.insert(path.to_path_buf(), v);
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let mut s = String::new();
        for (p, o) in &self.offsets {
            s.push_str(&format!("{}\t{o}\n", p.display()));
        }
        let _ = std::fs::write(self.dir.join("desfases.tsv"), s);
        v
    }
}

fn load_offsets(f: &Path) -> HashMap<PathBuf, f64> {
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (p, o) = l.rsplit_once('\t')?;
            Some((PathBuf::from(p), o.trim().parse().ok()?))
        })
        .collect()
}

/// Clave de caché: título, artista y duración redondeada (FNV-1a, 64 bit).
fn cache_key(q: &Query) -> String {
    let s = format!("{}\t{}\t{}", q.artist.trim().to_lowercase(), q.title.trim().to_lowercase(), q.duration.map(|d| d.round() as i64).unwrap_or(0));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn find(q: &Query, dir: &Path) -> Option<Lyrics> {
    let local = !kinamp_core::is_url(&q.path);
    if local {
        let lrc = q.path.with_extension("lrc");
        if let Ok(b) = std::fs::read(&lrc)
            && let Some(l) = parse_lrc(&String::from_utf8_lossy(&b), crate::i18n::n_("fichero .lrc"))
        {
            return Some(l);
        }
        if let Some(l) = embedded(&q.path) {
            return Some(l);
        }
    }
    if q.title.trim().is_empty() {
        return None;
    }
    let key = cache_key(q);
    let (hit, miss) = (dir.join(format!("{key}.lrc")), dir.join(format!("{key}.none")));
    if let Ok(t) = std::fs::read_to_string(&hit) {
        return parse_lrc(&t, "LRCLIB");
    }
    let recent_miss = std::fs::metadata(&miss).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e < Duration::from_secs(RETRY_DAYS * 86400));
    if !q.online || recent_miss {
        return None;
    }
    let _ = std::fs::create_dir_all(dir);
    match lrclib(q) {
        Ok(Some(text)) => {
            let _ = std::fs::write(&hit, &text);
            let _ = std::fs::remove_file(&miss);
            parse_lrc(&text, "LRCLIB")
        }
        Ok(None) => {
            let _ = std::fs::write(&miss, "");
            None
        }
        Err(e) => {
            crate::dlog!("WARN", "letras: LRCLIB: {e}");
            None
        }
    }
}

fn embedded(p: &Path) -> Option<Lyrics> {
    use lofty::file::TaggedFileExt;
    let f = lofty::read_from_path(p).ok()?;
    f.tags().iter().find_map(|t| t.get_string(&lofty::tag::ItemKey::Lyrics).and_then(|s| parse_lrc(s, crate::i18n::n_("etiquetas"))))
}

// ---------------------------------------------------------------- LRCLIB

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Letra de LRCLIB: la sincronizada si la hay, si no la plana. `Ok(None)` = no la tienen.
fn lrclib(q: &Query) -> io::Result<Option<String>> {
    let mut path = format!("/api/get?track_name={}&artist_name={}", enc(&q.title), enc(&q.artist));
    if !q.album.is_empty() {
        path.push_str(&format!("&album_name={}", enc(&q.album)));
    }
    if let Some(d) = q.duration {
        path.push_str(&format!("&duration={}", d.round() as i64));
    }
    let (code, body) = get(&path)?;
    if code == 200
        && let Some(t) = pick(&serde_json::from_str::<serde_json::Value>(&body).unwrap_or_default())
    {
        return Ok(Some(t));
    }
    if code != 200 && code != 404 {
        return Err(io::Error::other(format!("HTTP {code}")));
    }
    // Sin coincidencia exacta (álbum o duración distintos): búsqueda por título y artista,
    // la primera con duración parecida (±4 s) y letra sincronizada; si no, cualquiera.
    let (code, body) = get(&format!("/api/search?track_name={}&artist_name={}", enc(&q.title), enc(&q.artist)))?;
    if code != 200 {
        return if code == 404 { Ok(None) } else { Err(io::Error::other(format!("HTTP {code}"))) };
    }
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let list = v.as_array().cloned().unwrap_or_default();
    let close = |e: &serde_json::Value| match (q.duration, e["duration"].as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 4.0,
        _ => true,
    };
    let best = list.iter().find(|e| close(e) && e["syncedLyrics"].as_str().is_some_and(|s| !s.is_empty())).or_else(|| list.iter().find(|e| close(e)));
    Ok(best.and_then(pick))
}

fn pick(v: &serde_json::Value) -> Option<String> {
    ["syncedLyrics", "plainLyrics"].iter().find_map(|k| v[*k].as_str().filter(|s| !s.trim().is_empty()).map(String::from))
}

fn tls_config() -> io::Result<Arc<rustls::ClientConfig>> {
    static C: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    C.get_or_init(|| {
        if !crate::cpu_ok_for_tls() {
            return None;
        }
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls_graviola::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().ok()?.with_root_certificates(roots).with_no_client_auth();
        Some(Arc::new(cfg))
    })
    .clone()
    .ok_or_else(|| io::Error::other("HTTPS no disponible en esta CPU (requisito de graviola)"))
}

/// GET HTTPS a LRCLIB: (código, cuerpo).
fn get(path: &str) -> io::Result<(u16, String)> {
    let addr = (HOST, 443).to_socket_addrs()?.next().ok_or_else(|| io::Error::other("no se resuelve lrclib.net"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(8))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(15)))?;
    let name = rustls::pki_types::ServerName::try_from(HOST).map_err(io::Error::other)?;
    let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    // User-Agent genérico (sin datos personales), como el resto de Kinamp.
    let head = format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: Kinamp/{}\r\nAccept: application/json\r\nConnection: close\r\n\r\n", env!("CARGO_PKG_VERSION"));
    s.write_all(head.as_bytes())?;
    s.flush()?;
    let mut resp = Vec::new();
    match s.read_to_end(&mut resp) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && !resp.is_empty() => {}
        Err(e) => return Err(e),
    }
    let i = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| io::Error::other("respuesta HTTP incompleta"))?;
    let head = String::from_utf8_lossy(&resp[..i]).to_string();
    let code: u16 = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut body = resp[i + 4..].to_vec();
    if head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    }) {
        body = dechunk(&body);
    }
    Ok((code, String::from_utf8_lossy(&body).into_owned()))
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[..i]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        b = &b[i + 2..];
        if size == 0 || size > b.len() {
            break;
        }
        out.extend_from_slice(&b[..size]);
        b = b.get(size + 2..).unwrap_or(&[]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parsing() {
        let t = "[ar:Alguien]\n[offset:500]\n[00:10.00][00:30.50]Estribillo <00:10.50>con marcas\n[00:20.00]Verso\n[00:25.00]\n";
        let l = parse_lrc(t, "x").unwrap();
        assert!(l.synced);
        let times: Vec<f64> = l.lines.iter().map(|x| (x.0 * 100.0).round() / 100.0).collect();
        assert_eq!(times, vec![9.5, 19.5, 24.5, 30.0]);
        assert_eq!(l.lines[0].1, "Estribillo con marcas");
        assert_eq!(l.lines[2].1, "");
        // Texto plano.
        let p = parse_lrc("Una\nDos\n\n", "x").unwrap();
        assert!(!p.synced);
        assert_eq!(p.lines.len(), 2);
        assert!(parse_lrc("[ar:x]\n\n", "x").is_none());
    }

    #[test]
    fn display_lines() {
        let l = parse_lrc("[00:10.00]Uno\n[00:12.00]Dos\n[00:14.00]\n[00:30.00]Tres\n", "x").unwrap();
        assert_eq!(l.display_at(2.0), "");
        assert_eq!(l.display_at(7.0), "\nUno"); // anuncio 4 s antes
        assert_eq!(l.display_at(10.5), "Uno\nDos");
        assert_eq!(l.display_at(12.5), "Dos\nTres");
        assert_eq!(l.display_at(20.0), ""); // pausa larga
        assert_eq!(l.display_at(27.0), "\nTres");
        assert_eq!(l.display_at(40.0), "Tres");
    }

    #[test]
    fn url_encoding() {
        assert_eq!(enc("Mañana & día"), "Ma%C3%B1ana%20%26%20d%C3%ADa");
    }
}
