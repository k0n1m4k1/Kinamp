//! HTTPS mínimo para las consultas que pide el usuario (LRCLIB, MusicBrainz, Cover Art
//! Archive): GET con rustls, User-Agent genérico y redirecciones. Sin cookies ni caché.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Tope de una respuesta (portadas incluidas).
const MAX_BODY: usize = 32 << 20;

fn tls_config() -> io::Result<Arc<rustls::ClientConfig>> {
    static C: OnceLock<Option<Arc<rustls::ClientConfig>>> = OnceLock::new();
    C.get_or_init(|| {
        if !cpu_ok_for_tls() {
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

/// Codificación de un valor de consulta (RFC 3986, sin reservados).
pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub struct Resp {
    pub code: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Un GET HTTPS a `host` + `path` (sin seguir redirecciones).
pub fn get_once(host: &str, path: &str, accept: &str) -> io::Result<Resp> {
    let addr = (host, 443).to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("no se resuelve {host}")))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(8))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(15)))?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(io::Error::other)?;
    let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    // User-Agent genérico (sin datos personales). MusicBrainz pide identificar la aplicación:
    // se da el repositorio público del proyecto, no datos del usuario.
    let head = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Kinamp/{} ( https://github.com/k0n1m4k1/Kinamp )\r\nAccept: {accept}\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    );
    s.write_all(head.as_bytes())?;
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
    Ok(Resp { code, location: header("location"), body })
}

/// GET de una URL `https://…`, siguiendo hasta 5 redirecciones (también a otros hosts).
pub fn get(url: &str, accept: &str) -> io::Result<Resp> {
    let mut url = url.to_string();
    for _ in 0..6 {
        let rest = url.strip_prefix("https://").ok_or_else(|| io::Error::other(format!("solo HTTPS: {url}")))?;
        let (host, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let r = get_once(host, path, accept)?;
        match (r.code, &r.location) {
            (301 | 302 | 303 | 307 | 308, Some(loc)) => {
                url = if loc.starts_with("https://") { loc.clone() } else if loc.starts_with('/') { format!("https://{host}{loc}") } else { return Err(io::Error::other(format!("redirección no admitida: {loc}"))) };
            }
            _ => return Ok(r),
        }
    }
    Err(io::Error::other("demasiadas redirecciones"))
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
    fn url_encoding() {
        assert_eq!(enc("Mañana & día"), "Ma%C3%B1ana%20%26%20d%C3%ADa");
    }

    #[test]
    fn chunked_body() {
        assert_eq!(dechunk(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
    }
}

/// La pila TLS (graviola) exige estas extensiones de CPU (como en el host).
fn cpu_ok_for_tls() -> bool {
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
