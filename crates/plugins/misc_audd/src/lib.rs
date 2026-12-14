//! `misc_audd`: «¿Qué suena?» con AudD (https://audd.io), para identificar el tema que suena
//! (sobre todo en emisoras sin título ICY). Plugin misceláneo (Preferencias → Miscelánea).
//!
//! Kinamp le pasa el audio que suena ([`MiscPlugin::audio`], mono tras el ecualizador) y lo
//! guarda en un anillo de hasta `MAX_SECS` s; no toca la reproducción. Kinamp pide la
//! identificación con [`MiscPlugin::command`] (`identify`): el plugin envía los últimos N s
//! (WAV 16 bit mono) a `https://api.audd.io/` con la clave del usuario, en un hilo aparte, y
//! Kinamp recoge el resultado con `poll`. Solo se envía audio cuando el usuario lo pide.
//!
//! Respuesta de `poll`: vacía (nada nuevo o en curso), `found\t<artista>\t<título>\t<álbum>\t
//! <fecha>\t<enlace>\t<momento>`, `none` (no reconocida) o `error\t<mensaje>`.
//!
//! API (docs.audd.io, consultado el 06-12-2026): POST multipart a `https://api.audd.io/`,
//! campos `api_token` y `file`; hasta 10 MB; respuesta `{"status":"success","result":{artist,
//! title, album, release_date, label, timecode, song_link}}`, `result` nulo (o lista vacía) si
//! no la reconoce; `status":"error"` con explicación (la forma exacta del error no está
//! documentada: se lee de forma tolerante).

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use kinamp_core::{MiscPlugin, Result, SettingDef, SettingKind, err};

/// Segundos máximos guardados y enviados.
pub const MAX_SECS: u32 = 20;
pub const SECS_DEFAULT: u32 = 10;
/// Mínimo de audio para intentarlo.
const MIN_SECS: u32 = 3;
const HOST: &str = "api.audd.io";
const NAME: &str = "AudD: ¿qué suena?";

/// Anillo mono del audio que suena.
#[derive(Default)]
struct Ring {
    buf: Vec<f32>,
    pos: usize,
    filled: usize,
    rate: u32,
    /// Último bloque recibido (sonando).
    last: Option<Instant>,
}

impl Ring {
    fn push(&mut self, x: f32) {
        if self.buf.is_empty() {
            return;
        }
        self.buf[self.pos] = x;
        self.pos = (self.pos + 1) % self.buf.len();
        self.filled = (self.filled + 1).min(self.buf.len());
    }

    /// Las últimas `n` muestras en orden (o menos si no hay tantas).
    fn last_n(&self, n: usize) -> Vec<f32> {
        let n = n.min(self.filled);
        let len = self.buf.len();
        (0..n).map(|i| self.buf[(self.pos + len - n + i) % len]).collect()
    }
}

enum Job {
    Idle,
    Running,
    Done(String),
}

struct Shared {
    ring: Mutex<Ring>,
    token: Mutex<String>,
    secs: AtomicU32,
    job: Mutex<Job>,
}

pub struct Audd {
    sh: Arc<Shared>,
}

pub fn plugin() -> Arc<dyn MiscPlugin> {
    Arc::new(Audd::new())
}

kinamp_core::export_plugins!(misc: plugin());

impl Audd {
    fn new() -> Audd {
        Audd { sh: Arc::new(Shared { ring: Mutex::new(Ring::default()), token: Mutex::new(String::new()), secs: AtomicU32::new(SECS_DEFAULT), job: Mutex::new(Job::Idle) }) }
    }

    fn identify(&self) -> Result<String> {
        let token = self.sh.token.lock().unwrap().clone();
        if token.is_empty() {
            return Err(err!("Falta la clave de AudD: Preferencias → Miscelánea → «{NAME}» → Configurar…"));
        }
        if matches!(*self.sh.job.lock().unwrap(), Job::Running) {
            return Err(err!("Ya hay una identificación en curso"));
        }
        let (samples, rate) = {
            let r = self.sh.ring.lock().unwrap();
            if r.last.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
                return Err(err!("No suena nada. Ponga algo y deje sonar unos segundos"));
            }
            if r.filled < (r.rate * MIN_SECS) as usize {
                return Err(err!("Aún hay poco audio (menos de {MIN_SECS} s). Espere unos segundos"));
            }
            let secs = self.sh.secs.load(Ordering::Relaxed).clamp(MIN_SECS, MAX_SECS);
            (r.last_n((r.rate * secs) as usize), r.rate)
        };
        *self.sh.job.lock().unwrap() = Job::Running;
        let sh = self.sh.clone();
        std::thread::spawn(move || {
            let wav = wav16(&samples, rate);
            let line = match request(&token, &wav) {
                Ok(body) => parse_response(&body),
                Err(e) => format!("error\tAudD: {e}"),
            };
            *sh.job.lock().unwrap() = Job::Done(line);
        });
        Ok("started".into())
    }
}

impl MiscPlugin for Audd {
    fn id(&self) -> &'static str {
        "misc_audd"
    }
    fn name(&self) -> &'static str {
        NAME
    }
    fn description(&self) -> &'static str {
        "Identifica el tema que suena (útil en emisoras sin título) con el servicio AudD y su clave de audd.io. Guarda en memoria los últimos segundos de lo que suena y solo los envía a AudD al pedir «¿Qué suena?» (menú de opciones o Ctrl+Shift+I). El resultado sale en un aviso y se apunta en identificadas.txt."
    }
    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef {
                key: "api_token",
                label: "Clave de AudD",
                help: "Clave (api token) de su cuenta en audd.io: escríbala o péguela (Ctrl+V) en el campo e Intro. Se guarda en config.toml y solo se envía a api.audd.io.",
                kind: SettingKind::Secret,
                default: String::new(),
            },
            SettingDef {
                key: "secs",
                label: "Segundos",
                help: "Duración del fragmento que se envía (los últimos N segundos). AudD reconoce bien con 10 s. Por defecto: 10.",
                kind: SettingKind::Int { min: MIN_SECS as i64, max: MAX_SECS as i64, step: 1, unit: "s" },
                default: SECS_DEFAULT.to_string(),
            },
        ]
    }
    fn configure(&self, key: &str, value: &str) {
        match key {
            "api_token" => {
                let t = value.trim().to_string();
                if t.is_empty() {
                    *self.sh.ring.lock().unwrap() = Ring::default();
                }
                *self.sh.token.lock().unwrap() = t;
            }
            "secs" => {
                if let Ok(v) = value.trim().parse::<u32>() {
                    self.sh.secs.store(v.clamp(MIN_SECS, MAX_SECS), Ordering::Relaxed);
                }
            }
            _ => {}
        }
    }
    /// Sin clave no hay a quién enviar: no se pide audio ni se reserva el anillo (≈ 4 MB).
    fn wants_audio(&self) -> bool {
        !self.sh.token.lock().unwrap().is_empty()
    }
    fn audio(&self, rate: u32, samples: &[f32]) {
        let mut r = self.sh.ring.lock().unwrap();
        let len = (rate.max(8000) * MAX_SECS) as usize;
        if r.rate != rate || r.buf.len() != len {
            *r = Ring { buf: vec![0.0; len], pos: 0, filled: 0, rate, last: None };
        }
        for &x in samples {
            r.push(x);
        }
        r.last = Some(Instant::now());
    }
    fn command(&self, cmd: &str, _arg: &str) -> Result<String> {
        match cmd {
            "identify" => self.identify(),
            "poll" => {
                let mut j = self.sh.job.lock().unwrap();
                Ok(match std::mem::replace(&mut *j, Job::Idle) {
                    Job::Done(s) => s,
                    Job::Running => {
                        *j = Job::Running;
                        String::new()
                    }
                    Job::Idle => String::new(),
                })
            }
            _ => Err(err!("orden no soportada: {cmd}")),
        }
    }
}

// ------------------------------------------------------------ WAV y HTTP

/// WAV PCM 16 bit mono.
fn wav16(x: &[f32], rate: u32) -> Vec<u8> {
    let data = (x.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + data as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes()); // PCM
    v.extend_from_slice(&1u16.to_le_bytes()); // mono
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data.to_le_bytes());
    for s in x {
        v.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    v
}

/// Cuerpo multipart/form-data con `api_token` y `file`.
fn multipart(boundary: &str, token: &str, wav: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(wav.len() + 512);
    b.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"api_token\"\r\n\r\n{token}\r\n").as_bytes());
    b.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"fragmento.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    b.extend_from_slice(wav);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

/// Rasgos de CPU que exige graviola en x86_64 (igual que `in_http`).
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
        std::arch::is_aarch64_feature_detected!("aes") && std::arch::is_aarch64_feature_detected!("sha2") && std::arch::is_aarch64_feature_detected!("pmull")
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
        let provider = Arc::new(rustls_graviola::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().ok()?.with_root_certificates(roots).with_no_client_auth();
        Some(Arc::new(cfg))
    })
    .clone()
    .ok_or_else(|| io::Error::other("HTTPS no disponible en esta CPU (requisito de graviola)"))
}

/// POST a AudD; devuelve el cuerpo de la respuesta.
fn request(token: &str, wav: &[u8]) -> io::Result<String> {
    let boundary = format!("kinamp{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let body = multipart(&boundary, token, wav);
    let addr = (HOST, 443).to_socket_addrs()?.next().ok_or_else(|| io::Error::other("no se resuelve api.audd.io"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
    tcp.set_read_timeout(Some(Duration::from_secs(40)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(40)))?;
    let name = rustls::pki_types::ServerName::try_from(HOST).map_err(io::Error::other)?;
    let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    let head = format!(
        "POST / HTTP/1.1\r\nHost: {HOST}\r\nUser-Agent: Kinamp/{}\r\nAccept: application/json\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION"),
        body.len()
    );
    s.write_all(head.as_bytes())?;
    s.write_all(&body)?;
    s.flush()?;
    let mut resp = Vec::new();
    match s.read_to_end(&mut resp) {
        Ok(_) => {}
        // Cierre sin close_notify: vale si ya llegó la respuesta.
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof && !resp.is_empty() => {}
        Err(e) => return Err(e),
    }
    split_http(&resp)
}

/// Separa la respuesta HTTP: código y cuerpo (deshace `chunked`).
fn split_http(resp: &[u8]) -> io::Result<String> {
    let i = resp.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| io::Error::other("respuesta HTTP incompleta"))?;
    let head = String::from_utf8_lossy(&resp[..i]).to_string();
    let mut body = resp[i + 4..].to_vec();
    let status = head.lines().next().unwrap_or("").to_string();
    let code: u16 = status.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    if head.lines().any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked")) {
        body = dechunk(&body);
    }
    let text = String::from_utf8_lossy(&body).to_string();
    if code != 200 && !text.trim_start().starts_with('{') {
        return Err(io::Error::other(format!("HTTP {code}")));
    }
    Ok(text)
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

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ").trim().to_string()
}

/// JSON de AudD → línea de `poll`.
fn parse_response(body: &str) -> String {
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return format!("error\tAudD: respuesta no válida ({})", clean(&body.chars().take(120).collect::<String>())),
    };
    let st = |o: &serde_json::Value, k: &str| o.get(k).and_then(|x| x.as_str()).map(clean).unwrap_or_default();
    match v.get("status").and_then(|s| s.as_str()) {
        Some("success") => {
            let r = v.get("result").cloned().unwrap_or(serde_json::Value::Null);
            let r = match r {
                serde_json::Value::Array(a) => a.into_iter().next().unwrap_or(serde_json::Value::Null),
                o => o,
            };
            if !r.is_object() {
                return "none".into();
            }
            format!("found\t{}\t{}\t{}\t{}\t{}\t{}", st(&r, "artist"), st(&r, "title"), st(&r, "album"), st(&r, "release_date"), st(&r, "song_link"), st(&r, "timecode"))
        }
        Some("error") => {
            let e = v.get("error").cloned().unwrap_or(serde_json::Value::Null);
            let code = e.get("error_code").map(|c| c.to_string()).unwrap_or_default();
            let msg = st(&e, "error_message");
            let msg = if msg.is_empty() { clean(&e.to_string()) } else { msg };
            let hint = match code.as_str() {
                "900" => " (clave no válida)",
                "901" => " (sin clave o límite alcanzado)",
                "300" | "500" => " (fragmento no válido o demasiado corto)",
                _ => "",
            };
            format!("error\tAudD #{code}: {msg}{hint}")
        }
        _ => format!("error\tAudD: respuesta inesperada ({})", clean(&body.chars().take(120).collect::<String>())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_last_in_order() {
        let mut r = Ring { buf: vec![0.0; 4], ..Default::default() };
        for i in 1..=6 {
            r.push(i as f32);
        }
        assert_eq!(r.last_n(3), vec![4.0, 5.0, 6.0]);
        assert_eq!(r.last_n(10), vec![3.0, 4.0, 5.0, 6.0], "como mucho lo guardado");
    }

    #[test]
    fn audio_goes_to_ring() {
        let p = Audd::new();
        p.audio(8000, &[0.5; 100]);
        let r = p.sh.ring.lock().unwrap();
        assert_eq!((r.filled, r.rate), (100, 8000));
        assert_eq!(r.last_n(1), vec![0.5]);
    }

    #[test]
    fn identify_preconditions() {
        let p = Audd::new();
        let e = p.command("identify", "").unwrap_err().0;
        assert!(e.contains("Falta la clave"), "{e}");
        p.configure("api_token", " abc ");
        assert_eq!(*p.sh.token.lock().unwrap(), "abc");
        let e = p.command("identify", "").unwrap_err().0;
        assert!(e.contains("No suena"), "{e}");
        p.audio(8000, &[0.1; 8000]);
        let e = p.command("identify", "").unwrap_err().0;
        assert!(e.contains("poco audio"), "{e}");
        assert_eq!(p.command("poll", "").unwrap(), "");
    }

    #[test]
    fn wav_header() {
        let w = wav16(&[0.0, 1.0, -1.0], 44100);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()), 36 + 6);
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 44100);
        assert_eq!(&w[44..], &[0, 0, 0xFF, 0x7F, 0x01, 0x80]);
    }

    #[test]
    fn multipart_fields() {
        let b = String::from_utf8_lossy(&multipart("B", "tok", b"RIFFxx")).to_string();
        assert!(b.starts_with("--B\r\nContent-Disposition: form-data; name=\"api_token\"\r\n\r\ntok\r\n"));
        assert!(b.contains("name=\"file\"; filename=\"fragmento.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFxx\r\n--B--\r\n"));
    }

    #[test]
    fn http_split_and_chunked() {
        let r = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(split_http(r).unwrap(), "{\"a\":1}");
        let r = b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 3\r\n\r\nbad";
        assert!(split_http(r).unwrap_err().to_string().contains("502"));
    }

    #[test]
    fn responses() {
        let ok = r#"{"status":"success","result":{"artist":"Imagine Dragons","title":"Warriors","album":"Warriors","release_date":"2014-09-18","label":"Universal Music","timecode":"02:32","song_link":"https://lis.tn/Warriors"}}"#;
        assert_eq!(parse_response(ok), "found\tImagine Dragons\tWarriors\tWarriors\t2014-09-18\thttps://lis.tn/Warriors\t02:32");
        assert_eq!(parse_response(r#"{"status":"success","result":null}"#), "none");
        assert_eq!(parse_response(r#"{"status":"success","result":[]}"#), "none");
        let e = parse_response(r#"{"status":"error","error":{"error_code":900,"error_message":"Wrong API token"}}"#);
        assert_eq!(e, "error\tAudD #900: Wrong API token (clave no válida)");
        assert!(parse_response("<html>").starts_with("error\tAudD: respuesta no válida"));
    }
}
