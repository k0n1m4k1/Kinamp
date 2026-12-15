//! HTTPS mínimo: GET y POST con rustls, User-Agent genérico, sin cookies ni caché.
//! Las redirecciones las sigue quien llama: el token solo puede ir a la API (`api.rs`).

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Tope de una respuesta (portadas incluidas).
const MAX_BODY: usize = 16 << 20;

pub struct Resp {
    pub code: u16,
    pub location: Option<String>,
    pub mime: String,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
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
        let provider = Arc::new(rustls_graviola::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().ok()?.with_root_certificates(roots).with_no_client_auth();
        Some(Arc::new(cfg))
    })
    .clone()
    .ok_or_else(|| io::Error::other("HTTPS no disponible en esta CPU (requisito de graviola)"))
}

/// La pila criptográfica (graviola) exige estas extensiones de CPU (como en el host).
pub fn cpu_ok() -> bool {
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
        std::arch::is_aarch64_feature_detected!("aes") && std::arch::is_aarch64_feature_detected!("sha2") && std::arch::is_aarch64_feature_detected!("pmull")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

/// (cifrado, host, puerto, ruta) de una URL. `http://` solo en los tests (servidor simulado).
fn split(url: &str) -> io::Result<(bool, &str, u16, &str)> {
    let (tls, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => match url.strip_prefix("http://").filter(|_| cfg!(test)) {
            Some(r) => (false, r),
            None => return Err(io::Error::other("solo HTTPS")),
        },
    };
    let (auth, path) = rest.find('/').map_or((rest, "/"), |i| rest.split_at(i));
    let (host, port) = match auth.split_once(':') {
        Some((h, p)) => (h, p.parse().map_err(io::Error::other)?),
        None => (auth, if tls { 443 } else { 80 }),
    };
    Ok((tls, host, port, path))
}

/// Una petición (sin seguir redirecciones). `head`: cabeceras extra, cada una con su `\r\n`.
pub fn request(method: &str, url: &str, head: &str, body: &[u8]) -> io::Result<Resp> {
    let (tls, host, port, path) = split(url)?;
    if [path, host].iter().any(|s| s.contains(|c: char| c.is_control() || c == ' ')) {
        return Err(io::Error::other("URL no válida"));
    }
    let addr = (host, port).to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("no se resuelve {host}")))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(8))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(15)))?;
    let len = if method == "POST" { format!("Content-Length: {}\r\n", body.len()) } else { String::new() };
    let head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Kinamp/{}\r\n{head}{len}Connection: close\r\n\r\n", env!("CARGO_PKG_VERSION"));
    if !tls {
        return exchange(tcp, &head, body);
    }
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(io::Error::other)?;
    let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
    exchange(rustls::StreamOwned::new(conn, tcp), &head, body)
}

fn exchange(mut s: impl Read + Write, head: &str, body: &[u8]) -> io::Result<Resp> {
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    s.flush()?;
    let mut resp = Vec::new();
    match Read::by_ref(&mut s).take(MAX_BODY as u64 + 65536).read_to_end(&mut resp) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && !resp.is_empty() => {}
        Err(e) => return Err(e),
    }
    let i = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| io::Error::other("respuesta HTTP incompleta"))?;
    let head = String::from_utf8_lossy(&resp[..i]).to_string();
    let code: u16 = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let header = |name: &str| {
        head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    };
    let mut body = resp[i + 4..].to_vec();
    if header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        body = dechunk(&body);
    }
    let mime = header("content-type").unwrap_or_default().split(';').next().unwrap_or("").trim().to_string();
    Ok(Resp { code, location: header("location"), mime, body })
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
    fn urls_and_chunks() {
        assert_eq!(split("https://api.soundcloud.com/me?x=1").unwrap(), (true, "api.soundcloud.com", 443, "/me?x=1"));
        assert!(split("ftp://a/b").is_err());
        assert!(request("GET", "https://a.invalid/x y", "", b"").is_err());
        assert_eq!(dechunk(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
    }
}
