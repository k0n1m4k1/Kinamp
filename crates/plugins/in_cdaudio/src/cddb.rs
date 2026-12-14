//! Cliente CDDB por HTTP (gnudb) y parser de entradas xmcd.
//!
//! Protocolo (nivel 6 = UTF-8), una petición GET por orden a `/~cddb/cddb.cgi`:
//! 1. `cddb query <discid> <n> <off1…offN> <segundos>` →
//!    `200 <cat> <id> <título>` (una exacta), `210`/`211` + lista hasta «.» (exactas /
//!    aproximadas), `202` sin coincidencia.
//! 2. `cddb read <cat> <id>` (el id que devuelva la consulta) → `210 <cat> <id> …` + xmcd
//!    hasta «.».
//!
//! Identificación: SIEMPRE el `hello` genérico [`HELLO`], sin datos de ninguna persona.
//! gnudb (howtognudb.php, leído el 05-12-2026) pide un email de contacto a los clientes no
//! registrados. Medido el 05-12-2026: con este hello, un disco existente devuelve sus
//! coincidencias reales; un ID inexistente (u otras órdenes) devuelve una coincidencia falsa
//! «Unknown application / developer email…» en la categoría `data`: se detecta y se trata
//! como error (registrado en stderr), nunca como metadatos.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::toc::Toc;

pub const HOST: &str = "gnudb.gnudb.org";
pub const CGI: &str = "/~cddb/cddb.cgi";
/// `usuario+host+cliente+versión`: genérico a propósito (ver cabecera del módulo).
pub const HELLO: &str = "kinamp+kinamp+Kinamp+1.0";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Tope de respuesta: una entrada xmcd típica ocupa 1–10 KB.
const MAX_BODY: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub category: String,
    pub id: String,
    pub title: String,
}

impl Match {
    /// Coincidencia falsa con la que gnudb rechaza clientes no registrados.
    pub fn is_rejection(&self) -> bool {
        let t = self.title.to_ascii_lowercase();
        t.contains("unknown application") || t.contains("howtognudb")
    }
}

fn parse_match(line: &str) -> Option<Match> {
    let mut it = line.trim().splitn(3, ' ');
    let category = it.next()?.to_string();
    let id = it.next()?.to_string();
    let title = it.next().unwrap_or("").trim().to_string();
    (!category.is_empty() && !id.is_empty()).then_some(Match { category, id, title })
}

/// Líneas de una respuesta multilínea: tras la de estado y hasta la «.» final.
fn body_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().skip(1).map(|l| l.trim_end_matches('\r')).take_while(|l| *l != ".")
}

fn status(text: &str) -> (u16, &str) {
    let first = text.lines().next().unwrap_or("").trim();
    let code = first.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
    (code, first)
}

/// Respuesta de `cddb query`. `Ok(vec![])` = sin coincidencia (202).
pub fn parse_query(text: &str) -> Result<Vec<Match>, String> {
    match status(text) {
        (200, line) => Ok(parse_match(&line[3..]).into_iter().collect()),
        (210 | 211, _) => Ok(body_lines(text).filter_map(parse_match).collect()),
        (202, _) => Ok(Vec::new()),
        (_, line) => Err(format!("CDDB query: «{line}»")),
    }
}

/// Respuesta de `cddb read`: el texto xmcd (sin línea de estado ni «.»).
pub fn parse_read(text: &str) -> Result<String, String> {
    match status(text) {
        (210, _) => {
            let mut s = String::new();
            for l in body_lines(text) {
                s += l;
                s.push('\n');
            }
            Ok(s)
        }
        (_, line) => Err(format!("CDDB read: «{line}»")),
    }
}

/// Metadatos de un disco. `titles[i]`/`track_artists[i]` = i-ésima pista de la TOC
/// (TTITLE0 = primera pista, también si es de datos).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiscMeta {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub titles: Vec<Option<String>>,
    pub track_artists: Vec<Option<String>>,
    /// Notas del disco (EXTD) y de cada pista (EXTTn). `TrackInfo` no tiene campo de
    /// comentario: se conservan por si el host lo añade.
    pub extd: Option<String>,
    pub extt: Vec<Option<String>>,
    /// Origen: "CDDB", "CD-Text" o "" (nada).
    pub source: &'static str,
}

impl DiscMeta {
    pub fn is_empty(&self) -> bool {
        self.artist.is_none() && self.album.is_none() && self.titles.iter().all(Option::is_none)
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn nonempty(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn set_at(v: &mut Vec<String>, i: usize, add: &str) {
    if v.len() <= i {
        v.resize(i + 1, String::new());
    }
    v[i] += add;
}

/// Parser xmcd. Una misma clave repetida en varias líneas se concatena (TTITLE largos).
/// DTITLE = «Artista / Álbum» (sin « / », artista = álbum = DTITLE, como dice la norma).
/// En recopilatorios (artista «Various…»), TTITLE = «Artista / Título».
pub fn parse_xmcd(text: &str) -> DiscMeta {
    let (mut dtitle, mut dyear, mut dgenre, mut extd) = (String::new(), String::new(), String::new(), String::new());
    let (mut tt, mut et) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        match k {
            "DTITLE" => dtitle += v,
            "DYEAR" => dyear += v,
            "DGENRE" => dgenre += v,
            "EXTD" => extd += v,
            _ => {
                if let Some(n) = k.strip_prefix("TTITLE").and_then(|n| n.parse::<usize>().ok()) {
                    set_at(&mut tt, n.min(254), v);
                } else if let Some(n) = k.strip_prefix("EXTT").and_then(|n| n.parse::<usize>().ok()) {
                    set_at(&mut et, n.min(254), v);
                }
            }
        }
    }
    let dtitle = unescape(&dtitle);
    let (artist, album) = match dtitle.split_once(" / ") {
        Some((a, b)) => (nonempty(a.into()), nonempty(b.into())),
        None => (nonempty(dtitle.clone()), nonempty(dtitle)),
    };
    let various = artist.as_deref().is_some_and(|a| {
        let a = a.to_lowercase();
        a == "various" || a == "various artists" || a == "varios" || a == "varios artistas"
    });
    let mut titles = Vec::new();
    let mut track_artists = Vec::new();
    for t in tt {
        let t = unescape(&t);
        match t.split_once(" / ").filter(|_| various) {
            Some((a, b)) => {
                track_artists.push(nonempty(a.into()));
                titles.push(nonempty(b.into()));
            }
            None => {
                track_artists.push(None);
                titles.push(nonempty(t));
            }
        }
    }
    DiscMeta {
        artist,
        album,
        year: nonempty(unescape(&dyear)),
        genre: nonempty(unescape(&dgenre)),
        titles,
        track_artists,
        extd: nonempty(unescape(&extd)),
        extt: et.into_iter().map(|e| nonempty(unescape(&e))).collect(),
        source: "CDDB",
    }
}

/// Ruta + consulta de una orden CDDB (`cmd` con los espacios ya como `+`).
pub fn cgi_path(cmd: &str) -> String {
    format!("{CGI}?cmd={cmd}&hello={HELLO}&proto=6")
}

pub fn query_path(toc: &Toc) -> String {
    cgi_path(&format!("cddb+query+{}", toc.cddb_query_args()))
}

/// Solo letras, dígitos y `-_`: lo que venga del servidor no puede inyectar parámetros.
fn safe_token(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Decodifica `Transfer-Encoding: chunked`. `None` si está mal formado.
pub fn dechunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = b.windows(2).position(|w| w == b"\r\n")?;
        let size_txt = std::str::from_utf8(&b[..eol]).ok()?;
        let size = usize::from_str_radix(size_txt.split(';').next()?.trim(), 16).ok()?;
        b = &b[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        if b.len() < size {
            return None;
        }
        out.extend_from_slice(&b[..size]);
        b = b.get(size + 2..)?;
    }
}

/// GET HTTP/1.0 a [`HOST`]:80. Devuelve el cuerpo en UTF-8 (con sustitución si no lo es).
pub fn http_get(path: &str) -> Result<String, String> {
    let addrs: Vec<_> = (HOST, 80).to_socket_addrs().map_err(|e| format!("DNS {HOST}: {e}"))?.collect();
    let mut last = format!("{HOST}: sin direcciones");
    let mut sock = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, CONNECT_TIMEOUT) {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(e) => last = format!("conexión a {a}: {e}"),
        }
    }
    let mut s = sock.ok_or(last)?;
    s.set_read_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(IO_TIMEOUT)).map_err(|e| e.to_string())?;
    let req = format!("GET {path} HTTP/1.0\r\nHost: {HOST}\r\nUser-Agent: Kinamp/1.0\r\nAccept: text/plain\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).map_err(|e| format!("envío HTTP: {e}"))?;
    let mut raw = Vec::new();
    s.take(MAX_BODY).read_to_end(&mut raw).map_err(|e| format!("lectura HTTP: {e}"))?;
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("respuesta HTTP sin cabeceras")?;
    let head = String::from_utf8_lossy(&raw[..sep]).to_string();
    let status_line = head.lines().next().unwrap_or("");
    let code: u16 = status_line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    if code != 200 {
        return Err(format!("HTTP «{status_line}»"));
    }
    let body = &raw[sep + 4..];
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    let body = if chunked { dechunk(body).ok_or("cuerpo chunked mal formado")? } else { body.to_vec() };
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// Coincidencia elegida: la de título (sin mayúsculas ni espacios extremos) más repetido
/// entre las devueltas; empate → la primera. gnudb devuelve como «exactas» todas las
/// entradas con la misma TOC, incluidas las erróneas (medido: 1× «Hello boys» antes de
/// 4× «Hello Nasty» para el mismo disco).
pub fn best_match(matches: &[Match]) -> Option<&Match> {
    let ok: Vec<&Match> = matches.iter().filter(|m| safe_token(&m.category) && safe_token(&m.id) && !m.is_rejection()).collect();
    let key = |m: &Match| m.title.trim().to_lowercase();
    let count = |m: &Match| ok.iter().filter(|x| key(x) == key(m)).count();
    let mut best: Option<(&Match, usize)> = None;
    for m in &ok {
        let c = count(m);
        if best.is_none_or(|(_, b)| c > b) {
            best = Some((m, c));
        }
    }
    best.map(|(m, _)| m)
}

/// Consulta + lectura. `Ok(None)` = sin coincidencia utilizable.
pub fn lookup(toc: &Toc) -> Result<Option<String>, String> {
    let q = http_get(&query_path(toc))?;
    let matches = parse_query(&q)?;
    if let Some(r) = matches.iter().find(|m| m.is_rejection()) {
        return Err(format!("gnudb rechaza el cliente: «{}»", r.title));
    }
    let Some(m) = best_match(&matches) else { return Ok(None) };
    let r = http_get(&cgi_path(&format!("cddb+read+{}+{}", m.category, m.id)))?;
    parse_read(&r).map(Some)
}
