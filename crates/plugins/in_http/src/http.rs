//! Cliente HTTP/1.1 mínimo: GET con `Connection: close` sobre TCP o TLS (rustls +
//! rustls-graviola, raíces webpki-roots). Acepta la línea de estado `ICY 200 OK` de SHOUTcast v1, sigue
//! hasta 5 redirecciones, cuerpo por `Content-Length`, `chunked` o hasta el cierre.
//! Metadatos ICY (`Icy-MetaData: 1`): [`Icy`] separa los bloques del audio.

use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const UA: &str = concat!("Kinamp/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_LINE: u64 = 8192;
const MAX_REDIRECTS: usize = 5;

fn bad(m: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, m.into())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Url {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    /// Ruta + query (sin fragmento), siempre empieza por `/`.
    pub path: String,
}

impl Url {
    pub fn parse(s: &str) -> io::Result<Url> {
        let (sch, rest) = s.trim().split_once("://").ok_or_else(|| bad(format!("URL sin esquema: {s}")))?;
        let tls = match sch.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" | "icy" => false,
            o => return Err(bad(format!("esquema no HTTP: {o}"))),
        };
        let (auth, path) = match rest.find(['/', '?', '#']) {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let path = path.split('#').next().unwrap_or("");
        let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
        // Credenciales `user:pass@` no se envían (sin autenticación).
        let auth = auth.rsplit_once('@').map(|x| x.1).unwrap_or(auth);
        let port_of = |p: &str| p.parse::<u16>().map_err(|_| bad(format!("puerto no válido: {p}")));
        let (host, port) = if let Some(h) = auth.strip_prefix('[') {
            let (h, r) = h.split_once(']').ok_or_else(|| bad("IPv6 mal formada"))?;
            (h.to_string(), r.strip_prefix(':').map(port_of).transpose()?)
        } else {
            match auth.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), Some(port_of(p)?)),
                None => (auth.to_string(), None),
            }
        };
        if host.is_empty() {
            return Err(bad("URL sin host"));
        }
        Ok(Url { tls, port: port.unwrap_or(if tls { 443 } else { 80 }), host, path })
    }

    /// Resuelve `Location` o una entrada de playlist relativa a esta URL.
    pub fn join(&self, loc: &str) -> io::Result<Url> {
        let loc = loc.trim();
        if loc.contains("://") {
            return Url::parse(loc);
        }
        if let Some(r) = loc.strip_prefix("//") {
            return Url::parse(&format!("{}://{r}", if self.tls { "https" } else { "http" }));
        }
        let mut u = self.clone();
        u.path = if loc.starts_with('/') {
            loc.to_string()
        } else {
            let base = self.path.split('?').next().unwrap_or("/");
            format!("{}/{loc}", &base[..base.rfind('/').unwrap_or(0)])
        };
        Ok(u)
    }

    fn host_header(&self) -> String {
        let h = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == if self.tls { 443 } else { 80 } { h } else { format!("{h}:{}", self.port) }
    }

    pub fn last_segment(&self) -> &str {
        let p = self.path.split('?').next().unwrap_or("");
        p.rsplit('/').next().unwrap_or("")
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}://{}{}", if self.tls { "https" } else { "http" }, self.host_header(), self.path)
    }
}

/// Rasgos de CPU que graviola exige en x86_64 (README de graviola 0.4.6, línea 44). Sin
/// ellos graviola aborta con `assert!`; aquí se comprueba antes y se devuelve un error.
fn cpu_ok() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("aes")
            && is_x86_feature_detected!("ssse3")
            && is_x86_feature_detected!("avx")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("adx")
            && is_x86_feature_detected!("bmi2")
            && is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes")
            && std::arch::is_aarch64_feature_detected!("sha2")
            && std::arch::is_aarch64_feature_detected!("pmull")
            && std::arch::is_aarch64_feature_detected!("neon")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

fn tls_config() -> io::Result<Arc<rustls::ClientConfig>> {
    static C: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    C.get_or_init(|| {
        if !cpu_ok() {
            return None;
        }
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // graviola: grupos por preferencia X25519MLKEM768 (híbrido post-cuántico), P-384,
        // X25519, P-256 (rustls-graviola 0.4.6, src/kx.rs:10-15).
        let provider = Arc::new(rustls_graviola::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("versiones TLS por defecto")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Some(Arc::new(cfg))
    })
    .clone()
    .ok_or_else(|| io::Error::other("HTTPS no disponible: la CPU no tiene AES-NI/AVX2/ADX/BMI2/PCLMULQDQ (requisito de graviola)"))
}

enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

enum Kind {
    Len(u64),
    Chunked { left: u64, done: bool },
    /// Hasta que el servidor cierre (streams en vivo, HTTP/1.0).
    Eof,
}

pub struct Response {
    pub status: u16,
    /// Nombres en minúscula.
    pub headers: Vec<(String, String)>,
    /// URL final (tras redirecciones).
    pub url: Url,
    r: BufReader<Conn>,
    kind: Kind,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn content_type(&self) -> String {
        self.header("content-type").map(|c| c.split(';').next().unwrap_or("").trim().to_ascii_lowercase()).unwrap_or_default()
    }
    /// Bytes restantes del cuerpo si se conocen.
    pub fn content_len(&self) -> Option<u64> {
        match self.kind {
            Kind::Len(n) => Some(n),
            _ => None,
        }
    }
    pub fn is_icy(&self) -> bool {
        self.headers.iter().any(|(k, _)| k.starts_with("icy-"))
    }
    /// Lee el cuerpo entero (playlists, JSON) con tope.
    pub fn read_body(mut self, max: u64) -> io::Result<Vec<u8>> {
        let mut v = Vec::new();
        (&mut self).take(max + 1).read_to_end(&mut v)?;
        if v.len() as u64 > max {
            return Err(io::Error::other(format!("respuesta mayor de {max} bytes")));
        }
        Ok(v)
    }
}

fn eof_ok(r: io::Result<usize>) -> io::Result<usize> {
    // TLS: muchos servidores cierran sin close_notify; para cuerpos «hasta el cierre» es el fin.
    match r {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
        r => r,
    }
}

fn read_line(r: &mut BufReader<Conn>) -> io::Result<String> {
    let mut v = Vec::new();
    r.take(MAX_LINE).read_until(b'\n', &mut v)?;
    if v.is_empty() {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "conexión cerrada"));
    }
    Ok(String::from_utf8_lossy(&v).trim_end_matches(['\r', '\n']).to_string())
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match &mut self.kind {
            Kind::Len(left) => {
                if *left == 0 {
                    return Ok(0);
                }
                let n = (*left).min(buf.len() as u64) as usize;
                let got = self.r.read(&mut buf[..n])?;
                if got == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "cuerpo HTTP truncado"));
                }
                *left -= got as u64;
                Ok(got)
            }
            Kind::Eof => eof_ok(self.r.read(buf)),
            Kind::Chunked { left, done } => {
                if *done {
                    return Ok(0);
                }
                if *left == 0 {
                    let l = read_line(&mut self.r)?;
                    let size = u64::from_str_radix(l.split(';').next().unwrap_or("").trim(), 16).map_err(|_| io::Error::other(format!("chunk no válido: {l:?}")))?;
                    if size == 0 {
                        // Trailers hasta la línea vacía.
                        while !read_line(&mut self.r)?.is_empty() {}
                        *done = true;
                        return Ok(0);
                    }
                    *left = size;
                }
                let n = (*left).min(buf.len() as u64) as usize;
                let got = self.r.read(&mut buf[..n])?;
                if got == 0 {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "chunk truncado"));
                }
                *left -= got as u64;
                if *left == 0 {
                    read_line(&mut self.r)?; // CRLF tras el chunk
                }
                Ok(got)
            }
        }
    }
}

fn request(u: &Url, range_from: Option<u64>) -> io::Result<Response> {
    let mut last = None;
    let mut tcp = None;
    for a in (u.host.as_str(), u.port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&a, TIMEOUT) {
            Ok(s) => {
                tcp = Some(s);
                break;
            }
            Err(e) => last = Some(e),
        }
    }
    let tcp = tcp.ok_or_else(|| last.unwrap_or_else(|| io::Error::other(format!("{}: sin direcciones", u.host))))?;
    tcp.set_read_timeout(Some(TIMEOUT))?;
    tcp.set_write_timeout(Some(TIMEOUT))?;
    let _ = tcp.set_nodelay(true);
    let mut conn = if u.tls {
        let name = rustls::pki_types::ServerName::try_from(u.host.clone()).map_err(|_| bad(format!("host no válido: {}", u.host)))?;
        let c = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
        Conn::Tls(Box::new(rustls::StreamOwned::new(c, tcp)))
    } else {
        Conn::Plain(tcp)
    };
    let mut req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {UA}\r\nAccept: */*\r\nIcy-MetaData: 1\r\nConnection: close\r\n",
        u.path.replace(' ', "%20"),
        u.host_header()
    );
    if let Some(f) = range_from {
        req.push_str(&format!("Range: bytes={f}-\r\n"));
    }
    req.push_str("\r\n");
    conn.write_all(req.as_bytes())?;
    conn.flush()?;
    let mut r = BufReader::with_capacity(1 << 16, conn);
    let line = read_line(&mut r)?;
    let mut it = line.split_whitespace();
    let proto = it.next().unwrap_or("");
    if !(proto.starts_with("HTTP/") || proto == "ICY") {
        return Err(io::Error::other(format!("respuesta no HTTP: {line:?}")));
    }
    let status: u16 = it.next().and_then(|s| s.parse().ok()).ok_or_else(|| io::Error::other(format!("estado HTTP no válido: {line:?}")))?;
    let mut headers = Vec::new();
    loop {
        let l = read_line(&mut r)?;
        if l.is_empty() {
            break;
        }
        if headers.len() >= 200 {
            return Err(io::Error::other("más de 200 cabeceras"));
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let h = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let kind = if h("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
        Kind::Chunked { left: 0, done: false }
    } else if let Some(n) = h("content-length").and_then(|n| n.parse().ok()) {
        Kind::Len(n)
    } else {
        Kind::Eof
    };
    Ok(Response { status, headers, url: u.clone(), r, kind })
}

/// GET siguiendo redirecciones. Estados fuera de 2xx son error.
pub fn get(url: &Url, range_from: Option<u64>) -> io::Result<Response> {
    let mut u = url.clone();
    for _ in 0..=MAX_REDIRECTS {
        let r = request(&u, range_from)?;
        if matches!(r.status, 301 | 302 | 303 | 307 | 308)
            && let Some(l) = r.header("location")
        {
            u = u.join(l)?;
            continue;
        }
        if !(200..300).contains(&r.status) {
            return Err(io::Error::other(format!("HTTP {} en {u}", r.status)));
        }
        return Ok(r);
    }
    Err(io::Error::other(format!("más de {MAX_REDIRECTS} redirecciones")))
}

// ------------------------------------------------------------------ ICY

/// Quita los bloques de metadatos ICY (cada `metaint` bytes de audio: 1 byte L y 16·L
/// bytes de texto) y publica `StreamTitle` en `title`.
pub struct Icy<R> {
    inner: R,
    metaint: usize,
    left: usize,
    pub title: Arc<Mutex<Option<String>>>,
}

impl<R: Read> Icy<R> {
    pub fn new(inner: R, metaint: usize) -> Self {
        Icy { inner, metaint, left: metaint, title: Arc::default() }
    }
}

pub fn stream_title(meta: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(meta);
    let i = s.find("StreamTitle='")? + "StreamTitle='".len();
    let rest = &s[i..];
    let end = rest.find("';").unwrap_or_else(|| rest.trim_end_matches('\0').trim_end_matches('\'').len());
    let t = rest[..end].trim();
    (!t.is_empty()).then(|| t.to_string())
}

impl<R: Read> Read for Icy<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.metaint == 0 {
            return self.inner.read(buf);
        }
        if self.left == 0 {
            let mut l = [0u8; 1];
            if eof_ok(self.inner.read_exact(&mut l).map(|_| 1))? == 0 {
                return Ok(0);
            }
            let mut meta = vec![0u8; l[0] as usize * 16];
            if let Err(e) = self.inner.read_exact(&mut meta) {
                return eof_ok(Err(e));
            }
            if let Some(t) = stream_title(&meta) {
                *self.title.lock().unwrap() = Some(t);
            }
            self.left = self.metaint;
        }
        let n = self.left.min(buf.len());
        let got = self.inner.read(&mut buf[..n])?;
        self.left -= got;
        Ok(got)
    }
}

// ------------------------------------------------------------------ fuente para symphonia

/// Cuerpo HTTP como fuente de symphonia. Con `Content-Length` + `Accept-Ranges: bytes`
/// (y sin ICY) admite seek: saltos cortos hacia delante se leen y descartan; el resto
/// reabre con `Range`.
pub struct HttpSource {
    url: Url,
    body: Icy<Response>,
    pos: u64,
    len: Option<u64>,
    seekable: bool,
}

const SKIP_MAX: u64 = 256 * 1024;

impl HttpSource {
    pub fn new(resp: Response) -> HttpSource {
        let metaint = resp.header("icy-metaint").and_then(|m| m.parse().ok()).unwrap_or(0);
        let len = if resp.is_icy() { None } else { resp.content_len() };
        let seekable = len.is_some() && resp.header("accept-ranges").is_some_and(|a| a.eq_ignore_ascii_case("bytes"));
        HttpSource { url: resp.url.clone(), body: Icy::new(resp, metaint), pos: 0, len, seekable }
    }
    pub fn title(&self) -> Arc<Mutex<Option<String>>> {
        self.body.title.clone()
    }
}

impl Read for HttpSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.body.read(buf)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for HttpSource {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.len.and_then(|l| l.checked_add_signed(d)),
        }
        .ok_or_else(|| bad("seek fuera de rango"))?;
        if target == self.pos {
            return Ok(target);
        }
        if !self.seekable {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "stream sin seek"));
        }
        if target > self.pos && target - self.pos <= SKIP_MAX {
            let skip = target - self.pos;
            io::copy(&mut (&mut *self).take(skip), &mut io::sink())?;

            if self.pos == target {
                return Ok(target);
            }
        }
        let r = get(&self.url, Some(target))?;
        if r.status != 206 && target > 0 {
            return Err(io::Error::other(format!("el servidor ignoró Range (HTTP {})", r.status)));
        }
        self.body = Icy::new(r, 0);
        self.pos = target;
        Ok(target)
    }
}

impl symphonia::core::io::MediaSource for HttpSource {
    fn is_seekable(&self) -> bool {
        self.seekable
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parse_join() {
        let u = Url::parse("https://ex.com:8443/a/b.mp3?x=1#f").unwrap();
        assert_eq!((u.tls, u.host.as_str(), u.port, u.path.as_str()), (true, "ex.com", 8443, "/a/b.mp3?x=1"));
        assert_eq!(u.join("c.pls").unwrap().path, "/a/c.pls");
        assert_eq!(u.join("/z").unwrap().path, "/z");
        assert_eq!(u.join("//o.org/s").unwrap().to_string(), "https://o.org/s");
        let v = Url::parse("icy://[::1]:8000").unwrap();
        assert_eq!((v.tls, v.host.as_str(), v.port, v.path.as_str()), (false, "::1", 8000, "/"));
        assert_eq!(v.to_string(), "http://[::1]:8000/");
        assert!(Url::parse("ftp://x/y").is_err());
        assert!(Url::parse("http://:80/").is_err());
    }

    /// Red real: grupo de intercambio de claves negociado. `--ignored`.
    #[test]
    #[ignore]
    fn tls_kx_group() {
        for host in ["stream.radiofrance.fr", "de1.api.radio-browser.info", "www.cloudflare.com"] {
            let tcp = TcpStream::connect((host, 443)).unwrap();
            tcp.set_read_timeout(Some(TIMEOUT)).unwrap();
            let name = rustls::pki_types::ServerName::try_from(host.to_string()).unwrap();
            let mut c = rustls::ClientConnection::new(tls_config().unwrap(), name).unwrap();
            let mut tcp = tcp;
            while c.is_handshaking() {
                c.complete_io(&mut tcp).unwrap();
            }
            println!("{host}: {:?}, {:?}, {:?}", c.protocol_version(), c.negotiated_key_exchange_group().map(|g| g.name()), c.negotiated_cipher_suite().map(|s| s.suite()));
        }
    }

    #[test]
    fn icy_title() {
        assert_eq!(stream_title(b"StreamTitle='Artista - Tema';StreamUrl='';\0\0").as_deref(), Some("Artista - Tema"));
        assert_eq!(stream_title(b"StreamTitle='';\0"), None);
        assert_eq!(stream_title(b"\0\0\0"), None);
    }
}
