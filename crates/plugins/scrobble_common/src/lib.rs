//! Base común de los plugins de scrobbling `misc_lastfm` y `misc_listenbrainz` (hasta el
//! 15-12-2026 eran un solo plugin, `misc_scrobble`).
//!
//! El host avisa al plugin con dos órdenes (solo si está activado y `wants_tracks()`):
//! - `track` con `artista\ttítulo\tálbum\tduración_s\tdirecto` (duración vacía si no se sabe,
//!   directo = `1` en emisoras), o vacío si ya no suena nada;
//! - `state` con `playing`, `paused` o `stopped`.
//!
//! Reglas de Last.fm (las sigue también ListenBrainz): un tema cuenta si dura más de 30 s y se
//! ha escuchado la mitad o 4 minutos (lo que llegue antes); sin duración conocida (radio), tras
//! 60 s del mismo título. El envío se hace en cuanto se alcanza el umbral, desde un hilo propio
//! que se crea con el primer tema (nunca si el plugin está desactivado o sin credenciales) y
//! espera bloqueado (sin consumo) entre eventos. Lo que no se puede enviar (sin conexión) se
//! guarda en `<config>/<servicio>/pendientes.tsv` y se reintenta tras el siguiente envío correcto.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kinamp_core::{SettingDef, SettingKind};

/// Escucha mínima sin duración conocida (radio).
pub const LIVE_SECS: f64 = 60.0;
const QUEUE_MAX: usize = 2000;
const QUEUE_FILE: &str = "pendientes.tsv";
/// Carpeta de `misc_scrobble` (sesión de Last.fm y cola común de los dos servicios).
const LEGACY_DIR: &str = "scrobble";

pub const LAST_OK: &str = "Último envío: correcto";
pub const LAST_RETRY: &str = "Último envío: pendiente, sin conexión (se reintentará)";
pub const LAST_REJECTED: &str = "Último envío: rechazado por el servicio (revise la clave o el token)";

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub dur: Option<f64>,
}

impl Track {
    /// Segundos de escucha necesarios; `None` = no cuenta (más corto de 30 s).
    pub fn need(&self) -> Option<f64> {
        match self.dur {
            Some(d) if d > 30.0 => Some((d / 2.0).min(240.0)),
            Some(_) => None,
            None => Some(LIVE_SECS),
        }
    }
}

/// Resultado de un envío.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sent {
    Ok,
    /// Sin conexión o servicio caído: a la cola.
    Retry,
    /// Rechazado (clave, sesión…): no se reintenta.
    Rejected,
}

/// Un servicio de scrobbling. Las peticiones se hacen siempre desde el hilo de trabajo.
pub trait Service: Send + Sync + 'static {
    /// Carpeta `<config>/<TAG>/` y primera columna de la cola de pendientes.
    const TAG: &'static str;
    /// Hay credenciales completas (si no, el plugin no pide temas ni envía nada).
    fn ready(&self) -> bool;
    fn now_playing(&self, t: &Track);
    fn submit(&self, t: &Track, ts: u64) -> Sent;
}

struct Current {
    t: Track,
    started: u64,
    played: f64,
    since: Option<Instant>,
    done: bool,
}

impl Current {
    fn played_now(&self) -> f64 {
        self.played + self.since.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0)
    }
}

struct Opts {
    /// `<config>/<TAG>`.
    dir: Option<PathBuf>,
    radio: bool,
    now_playing: bool,
    /// Texto fijo (traducible) del último envío.
    last: &'static str,
}

enum Msg<S> {
    NowPlaying(Track),
    Wake,
    Job(Box<dyn FnOnce(&S) + Send>),
}

struct Inner<S: Service> {
    svc: S,
    opts: Mutex<Opts>,
    cur: Mutex<Option<Current>>,
    tx: OnceLock<Mutex<Sender<Msg<S>>>>,
}

/// Seguimiento de lo que suena, umbrales, hilo de trabajo y cola de pendientes.
pub struct Scrobbler<S: Service> {
    inner: Arc<Inner<S>>,
}

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Quita tabuladores y saltos (separadores de la cola y de las órdenes).
pub fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ").trim().to_string()
}

impl<S: Service> Scrobbler<S> {
    pub fn new(svc: S) -> Scrobbler<S> {
        let opts = Opts { dir: None, radio: false, now_playing: true, last: "" };
        Scrobbler { inner: Arc::new(Inner { svc, opts: Mutex::new(opts), cur: Mutex::new(None), tx: OnceLock::new() }) }
    }

    pub fn service(&self) -> &S {
        &self.inner.svc
    }

    /// `kinamp.config_dir`: fija `<config>/<TAG>` y recoge lo que dejó `misc_scrobble`
    /// (ver [`migrate_legacy`]). Devuelve la carpeta del servicio.
    pub fn set_config_dir(&self, config_dir: &Path, legacy_files: &[(&str, &str)]) -> PathBuf {
        let dir = config_dir.join(S::TAG);
        migrate_legacy(config_dir, S::TAG, legacy_files);
        self.inner.opts.lock().unwrap().dir = Some(dir.clone());
        dir
    }

    /// Ajustes comunes (`now_playing`, `radio`); `true` si la clave era de ellos.
    pub fn configure(&self, key: &str, value: &str) -> bool {
        let mut o = self.inner.opts.lock().unwrap();
        match key {
            "now_playing" => o.now_playing = value != "false",
            "radio" => o.radio = value == "true",
            _ => return false,
        }
        true
    }

    /// Ajustes comunes, para añadir al final de los del plugin.
    pub fn settings(&self) -> Vec<SettingDef> {
        let last = self.inner.opts.lock().unwrap().last;
        vec![
            SettingDef {
                key: "now_playing",
                label: "Avisar de lo que suena",
                help: "Además del registro al final, muestra en su perfil el tema que está sonando («now playing»).",
                kind: SettingKind::Bool,
                default: "true".into(),
            },
            SettingDef {
                key: "radio",
                label: "Registrar la radio",
                help: "También los títulos que anuncian las emisoras (tras 60 s del mismo título). Muchas emisoras ponen anuncios o el nombre del programa en el título: desactivado por defecto.",
                kind: SettingKind::Bool,
                default: "false".into(),
            },
            SettingDef { key: "last", label: "Último envío", help: "", kind: SettingKind::Info, default: if last.is_empty() { "—" } else { last }.into() },
        ]
    }

    /// Ejecuta `f` en el hilo de trabajo (p. ej. la autorización de Last.fm).
    pub fn run(&self, f: impl FnOnce(&S) + Send + 'static) {
        self.send(Msg::Job(Box::new(f)));
    }

    /// Envía al hilo de trabajo (lo crea la primera vez).
    fn send(&self, m: Msg<S>) {
        let tx = self.inner.tx.get_or_init(|| {
            let (tx, rx) = channel();
            let inner = self.inner.clone();
            let name = format!("kinamp-{}", S::TAG);
            let _ = std::thread::Builder::new().name(name).spawn(move || worker(inner, rx));
            Mutex::new(tx)
        });
        let _ = tx.lock().unwrap().send(m);
    }

    /// Orden `track` del host: empieza un tema (el host la repite con los mismos datos si se
    /// vuelve a escuchar el mismo, y es otra escucha).
    pub fn on_track(&self, arg: &str) {
        let f: Vec<&str> = arg.split('\t').collect();
        let get = |i: usize| f.get(i).map(|s| clean(s)).unwrap_or_default();
        let (artist, title, album) = (get(0), get(1), get(2));
        let dur = get(3).parse::<f64>().ok().filter(|d| *d > 0.0);
        let live = get(4) == "1";
        let (radio, now_playing) = {
            let o = self.inner.opts.lock().unwrap();
            (o.radio, o.now_playing)
        };
        let mut cur = self.inner.cur.lock().unwrap();
        let playing = cur.as_ref().is_some_and(|c| c.since.is_some());
        if artist.is_empty() || title.is_empty() || (live && !radio) || !self.inner.svc.ready() {
            *cur = None;
            return;
        }
        let t = Track { artist, title, album, dur: if live { None } else { dur } };
        *cur = Some(Current { t: t.clone(), started: now_unix(), played: 0.0, since: playing.then(Instant::now), done: false });
        drop(cur);
        if now_playing {
            self.send(Msg::NowPlaying(t));
        }
        self.send(Msg::Wake);
    }

    /// Orden `state` del host.
    pub fn on_state(&self, s: &str) {
        let mut cur = self.inner.cur.lock().unwrap();
        let Some(c) = cur.as_mut() else { return };
        match s {
            "playing" => {
                if c.since.is_none() {
                    c.since = Some(Instant::now());
                }
            }
            "stopped" => *cur = None,
            _ => {
                c.played = c.played_now();
                c.since = None;
            }
        }
        drop(cur);
        self.send(Msg::Wake);
    }

    /// Para las pruebas: ¿hay tema actual y está sonando?
    pub fn current(&self) -> Option<bool> {
        self.inner.cur.lock().unwrap().as_ref().map(|c| c.since.is_some())
    }
}

// ---------------------------------------------------------------- hilo de trabajo

fn worker<S: Service>(inner: Arc<Inner<S>>, rx: Receiver<Msg<S>>) {
    loop {
        // ¿Hay que registrar ya el tema actual? Si no, cuánto falta (solo si suena).
        let mut wait = None;
        let mut due = None;
        {
            let mut cur = inner.cur.lock().unwrap();
            if let Some(c) = cur.as_mut().filter(|c| !c.done)
                && let Some(need) = c.t.need()
            {
                let left = need - c.played_now();
                if left <= 0.0 {
                    c.done = true;
                    due = Some((c.t.clone(), c.started));
                } else if c.since.is_some() {
                    wait = Some(Duration::from_secs_f64(left + 0.2));
                }
            }
        }
        if let Some((t, ts)) = due {
            scrobble(&inner, &t, ts);
            continue;
        }
        let msg = match wait {
            Some(d) => match rx.recv_timeout(d) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => return,
            },
        };
        match msg {
            Msg::Wake => {}
            Msg::NowPlaying(t) => {
                if inner.svc.ready() {
                    inner.svc.now_playing(&t);
                }
            }
            Msg::Job(f) => f(&inner.svc),
        }
    }
}

fn scrobble<S: Service>(inner: &Inner<S>, t: &Track, ts: u64) {
    if !inner.svc.ready() {
        return;
    }
    let queue = inner.opts.lock().unwrap().dir.as_ref().map(|d| d.join(QUEUE_FILE));
    let r = inner.svc.submit(t, ts);
    let last = match r {
        Sent::Ok => LAST_OK,
        Sent::Retry => {
            if let Some(q) = &queue {
                enqueue(q, S::TAG, t, ts);
            }
            LAST_RETRY
        }
        Sent::Rejected => LAST_REJECTED,
    };
    inner.opts.lock().unwrap().last = last;
    if r == Sent::Ok
        && let Some(q) = &queue
    {
        flush_queue(&inner.svc, q);
    }
}

// ---------------------------------------------------------------- cola de pendientes

/// Línea de la cola: `servicio\thora\tartista\ttítulo\tálbum\tduración` (el formato de
/// `misc_scrobble`, que guardaba los dos servicios en el mismo fichero).
pub fn line_of(tag: &str, t: &Track, ts: u64) -> String {
    let d = t.dur.map(|d| format!("{d:.0}")).unwrap_or_default();
    format!("{tag}\t{ts}\t{}\t{}\t{}\t{d}", t.artist, t.title, t.album)
}

pub fn parse_line(l: &str) -> Option<(&str, Track, u64)> {
    let f: Vec<&str> = l.split('\t').collect();
    if f.len() < 6 || f[0].is_empty() {
        return None;
    }
    let t = Track { artist: f[2].into(), title: f[3].into(), album: f[4].into(), dur: f[5].parse().ok() };
    Some((f[0], t, f[1].parse().ok()?))
}

fn read_lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p).map(|s| s.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect()).unwrap_or_default()
}

fn enqueue(p: &Path, tag: &str, t: &Track, ts: u64) {
    let mut lines = read_lines(p);
    lines.push(line_of(tag, t, ts));
    let skip = lines.len().saturating_sub(QUEUE_MAX);
    write_queue(p, &lines[skip..]);
}

fn write_queue(p: &Path, lines: &[String]) {
    if lines.is_empty() {
        let _ = std::fs::remove_file(p);
        return;
    }
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, lines.join("\n") + "\n");
}

/// Reenvía los pendientes tras un envío correcto (hay conexión). Se detiene en el primer fallo
/// de red; los rechazados se descartan.
fn flush_queue<S: Service>(svc: &S, p: &Path) {
    let lines = read_lines(p);
    if lines.is_empty() {
        return;
    }
    let mut keep = Vec::new();
    let mut offline = false;
    for l in lines {
        let Some((tag, t, ts)) = parse_line(&l) else { continue };
        if tag != S::TAG {
            continue;
        }
        if offline {
            keep.push(l);
            continue;
        }
        match svc.submit(&t, ts) {
            Sent::Ok | Sent::Rejected => {}
            Sent::Retry => {
                offline = true;
                keep.push(l);
            }
        }
    }
    write_queue(p, &keep);
}

/// Recoge lo que dejó `misc_scrobble` en `<config>/scrobble/`, una sola vez y sin red:
/// - `files`: `(antiguo, nuevo)`; se mueven a `<config>/<tag>/` si el nuevo aún no existe;
/// - de la cola común, las líneas de `tag` pasan a `<config>/<tag>/pendientes.tsv` y las del
///   otro servicio se quedan para su plugin.
///
/// La carpeta antigua se borra cuando queda vacía. Los plugins se configuran uno tras otro
/// desde el hilo de la UI, así que no hay carreras sobre el fichero común.
pub fn migrate_legacy(config_dir: &Path, tag: &str, files: &[(&str, &str)]) {
    let old = config_dir.join(LEGACY_DIR);
    if !old.is_dir() {
        return;
    }
    let new = config_dir.join(tag);
    for (o, n) in files {
        let (src, dst) = (old.join(o), new.join(n));
        if src.is_file() && !dst.exists() {
            let _ = std::fs::create_dir_all(&new);
            if std::fs::rename(&src, &dst).is_err() && std::fs::copy(&src, &dst).is_ok() {
                let _ = std::fs::remove_file(&src);
            }
        }
    }
    let oq = old.join(QUEUE_FILE);
    let lines = read_lines(&oq);
    if !lines.is_empty() {
        let (mine, others): (Vec<String>, Vec<String>) = lines.into_iter().partition(|l| l.split('\t').next() == Some(tag));
        if !mine.is_empty() {
            let nq = new.join(QUEUE_FILE);
            let mut all = read_lines(&nq);
            all.extend(mine);
            let skip = all.len().saturating_sub(QUEUE_MAX);
            write_queue(&nq, &all[skip..]);
            write_queue(&oq, &others);
        }
    }
    // Solo si está vacía (falla si el otro plugin aún tiene algo que recoger).
    let _ = std::fs::remove_dir(&old);
}

// ---------------------------------------------------------------- utilidades

pub fn enc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// Abre una URL en el navegador del sistema.
pub fn open_url(url: &str) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    let _ = r;
}

// ---------------------------------------------------------------- HTTPS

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
    .ok_or_else(|| io::Error::other("HTTPS no disponible en esta CPU"))
}

/// POST por HTTPS; devuelve código y cuerpo.
pub fn https(host: &str, path: &str, extra_head: &str, body: &[u8]) -> io::Result<(u16, String)> {
    let addr = (host, 443).to_socket_addrs()?.next().ok_or_else(|| io::Error::other("no se resuelve el servidor"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10))?;
    tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(20)))?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(io::Error::other)?;
    let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(io::Error::other)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Kinamp/{}\r\nAccept: application/json\r\n{extra_head}Content-Length: {}\r\nConnection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION"),
        body.len()
    );
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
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
    Ok((code, String::from_utf8_lossy(&body).to_string()))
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

    struct Fake;
    impl Service for Fake {
        const TAG: &'static str = "listenbrainz";
        fn ready(&self) -> bool {
            true
        }
        fn now_playing(&self, _: &Track) {}
        fn submit(&self, _: &Track, _: u64) -> Sent {
            Sent::Ok
        }
    }

    #[test]
    fn thresholds() {
        let t = |d| Track { artist: "a".into(), title: "b".into(), album: String::new(), dur: d };
        assert_eq!(t(Some(20.0)).need(), None);
        assert_eq!(t(Some(200.0)).need(), Some(100.0));
        assert_eq!(t(Some(900.0)).need(), Some(240.0));
        assert_eq!(t(None).need(), Some(LIVE_SECS));
    }

    #[test]
    fn queue_roundtrip() {
        let t = Track { artist: "Ar".into(), title: "Ti".into(), album: "Al".into(), dur: Some(181.0) };
        let l = line_of("listenbrainz", &t, 1700000000);
        let (s, t2, ts) = parse_line(&l).unwrap();
        assert!(s == "listenbrainz" && t2 == t && ts == 1700000000);
        assert_eq!(enc("a b&ñ"), "a%20b%26%C3%B1");
    }

    #[test]
    fn played_time_and_states() {
        let p = Scrobbler::new(Fake);
        p.on_track("Artista\tTema\tÁlbum\t200\t0");
        p.on_state("playing");
        assert_eq!(p.current(), Some(true));
        p.on_state("paused");
        assert_eq!(p.current(), Some(false));
        // Radio sin «Registrar la radio»: no cuenta.
        p.on_track("A\tB\t\t\t1");
        assert_eq!(p.current(), None);
    }

    /// El host repite `track` con los mismos datos al volver a escuchar el tema: es otra escucha.
    #[test]
    fn same_track_again_is_a_new_listen() {
        let p = Scrobbler::new(Fake);
        p.on_track("Artista\tTema\tÁlbum\t200\t0");
        p.inner.cur.lock().unwrap().as_mut().unwrap().done = true;
        p.on_track("Artista\tTema\tÁlbum\t200\t0");
        assert!(!p.inner.cur.lock().unwrap().as_ref().unwrap().done);
    }

    #[test]
    fn legacy_split() {
        let dir = std::env::temp_dir().join(format!("kinamp-scrobble-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = dir.join(LEGACY_DIR);
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("lastfm.txt"), "yo\tSK\n").unwrap();
        let t = Track { artist: "A".into(), title: "T".into(), album: String::new(), dur: None };
        std::fs::write(old.join(QUEUE_FILE), format!("{}\n{}\n", line_of("lastfm", &t, 1), line_of("listenbrainz", &t, 2))).unwrap();
        migrate_legacy(&dir, "listenbrainz", &[]);
        assert_eq!(read_lines(&dir.join("listenbrainz").join(QUEUE_FILE)).len(), 1);
        assert!(old.is_dir());
        migrate_legacy(&dir, "lastfm", &[("lastfm.txt", "session.txt")]);
        assert_eq!(read_lines(&dir.join("lastfm").join(QUEUE_FILE)).len(), 1);
        assert!(dir.join("lastfm").join("session.txt").is_file());
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
