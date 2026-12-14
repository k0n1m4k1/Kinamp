//! `misc_scrobble`: registra lo que se escucha («scrobbling») en Last.fm y/o ListenBrainz.
//!
//! El host le avisa con dos órdenes (solo si el plugin está activado y `wants_tracks()`):
//! - `track` con `artista\ttítulo\tálbum\tduración_s\tdirecto` (duración vacía si no se sabe,
//!   directo = `1` en emisoras), o vacío si ya no suena nada;
//! - `state` con `playing`, `paused` o `stopped`.
//!
//! Reglas de Last.fm (las sigue también ListenBrainz): un tema cuenta si dura más de 30 s y se
//! ha escuchado la mitad o 4 minutos (lo que llegue antes); sin duración conocida (radio), tras
//! 60 s del mismo título. El envío se hace en cuanto se alcanza el umbral, desde un hilo propio
//! que se crea con el primer tema y espera bloqueado (sin consumo) entre eventos. Lo que no se
//! puede enviar (sin conexión) se guarda en `<config>/scrobble/pendientes.tsv` y se reintenta
//! tras el siguiente envío correcto.
//!
//! Last.fm pide una clave de API propia (gratuita, https://www.last.fm/api/account/create) y
//! autorizar la aplicación en el navegador; la sesión se guarda en
//! `<config>/scrobble/lastfm.txt`. ListenBrainz solo necesita el token del usuario.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kinamp_core::{MiscPlugin, Result, SettingDef, SettingKind, err};
use md5::{Digest, Md5};

const NAME: &str = "Scrobbling: Last.fm y ListenBrainz";
const LF_HOST: &str = "ws.audioscrobbler.com";
const LB_HOST: &str = "api.listenbrainz.org";
/// Escucha mínima sin duración conocida (radio).
const LIVE_SECS: f64 = 60.0;
const QUEUE_MAX: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
struct Track {
    artist: String,
    title: String,
    album: String,
    dur: Option<f64>,
}

impl Track {
    /// Segundos de escucha necesarios; `None` = no cuenta (más corto de 30 s).
    fn need(&self) -> Option<f64> {
        match self.dur {
            Some(d) if d > 30.0 => Some((d / 2.0).min(240.0)),
            Some(_) => None,
            None => Some(LIVE_SECS),
        }
    }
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

#[derive(Default)]
struct Conf {
    dir: Option<PathBuf>,
    lb_token: String,
    lf_key: String,
    lf_secret: String,
    /// Clave de sesión de Last.fm (de `lastfm.txt`).
    lf_session: String,
    lf_waiting: bool,
    lf_error: bool,
    radio: bool,
    now_playing: bool,
    /// Texto fijo (traducible) del último envío.
    last: &'static str,
}

impl Conf {
    fn session_file(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("scrobble").join("lastfm.txt"))
    }
    fn queue_file(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("scrobble").join("pendientes.tsv"))
    }
    fn lf_ready(&self) -> bool {
        !self.lf_key.is_empty() && !self.lf_secret.is_empty() && !self.lf_session.is_empty()
    }
    fn lb_ready(&self) -> bool {
        !self.lb_token.is_empty()
    }
}

enum Msg {
    NowPlaying(Track),
    Wake,
    Auth,
}

struct Shared {
    conf: Mutex<Conf>,
    cur: Mutex<Option<Current>>,
    tx: OnceLock<Mutex<Sender<Msg>>>,
}

pub struct Scrobble {
    sh: Arc<Shared>,
}

pub fn plugin() -> Arc<dyn MiscPlugin> {
    Arc::new(Scrobble::new())
}

kinamp_core::export_plugins!(misc: plugin());

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ").trim().to_string()
}

impl Scrobble {
    fn new() -> Scrobble {
        let conf = Conf { now_playing: true, ..Default::default() };
        Scrobble { sh: Arc::new(Shared { conf: Mutex::new(conf), cur: Mutex::new(None), tx: OnceLock::new() }) }
    }

    /// Envía al hilo de trabajo (lo crea la primera vez).
    fn send(&self, m: Msg) {
        let tx = self.sh.tx.get_or_init(|| {
            let (tx, rx) = channel();
            let sh = self.sh.clone();
            let _ = std::thread::Builder::new().name("kinamp-scrobble".into()).spawn(move || worker(sh, rx));
            Mutex::new(tx)
        });
        let _ = tx.lock().unwrap().send(m);
    }

    fn any_service(&self) -> bool {
        let c = self.sh.conf.lock().unwrap();
        c.lf_ready() || c.lb_ready()
    }

    fn on_track(&self, arg: &str) {
        let f: Vec<&str> = arg.split('\t').collect();
        let get = |i: usize| f.get(i).map(|s| clean(s)).unwrap_or_default();
        let (artist, title, album) = (get(0), get(1), get(2));
        let dur = get(3).parse::<f64>().ok().filter(|d| *d > 0.0);
        let live = get(4) == "1";
        let radio = self.sh.conf.lock().unwrap().radio;
        let mut cur = self.sh.cur.lock().unwrap();
        let playing = cur.as_ref().is_some_and(|c| c.since.is_some());
        if artist.is_empty() || title.is_empty() || (live && !radio) || !self.any_service() {
            *cur = None;
            return;
        }
        let t = Track { artist, title, album, dur: if live { None } else { dur } };
        if cur.as_ref().is_some_and(|c| c.t == t) {
            return;
        }
        *cur = Some(Current { t: t.clone(), started: now_unix(), played: 0.0, since: playing.then(Instant::now), done: false });
        drop(cur);
        if self.sh.conf.lock().unwrap().now_playing {
            self.send(Msg::NowPlaying(t));
        }
        self.send(Msg::Wake);
    }

    fn on_state(&self, s: &str) {
        let mut cur = self.sh.cur.lock().unwrap();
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
}

impl MiscPlugin for Scrobble {
    fn id(&self) -> &'static str {
        "misc_scrobble"
    }
    fn name(&self) -> &'static str {
        NAME
    }
    fn description(&self) -> &'static str {
        "Registra en Last.fm y/o ListenBrainz los temas que escucha (scrobbling): un tema cuenta cuando se ha oído la mitad o 4 minutos. Solo envía artista, título, álbum, duración y hora. Sin conexión, guarda los pendientes y los reenvía después."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let c = self.sh.conf.lock().unwrap();
        let lf = if c.lf_key.is_empty() || c.lf_secret.is_empty() {
            "Last.fm: falta la clave y el secreto de API"
        } else if c.lf_waiting {
            "Last.fm: esperando la autorización en el navegador…"
        } else if c.lf_error {
            "Last.fm: no se pudo autorizar; vuelva a intentarlo"
        } else if c.lf_session.is_empty() {
            "Last.fm: sin autorizar"
        } else {
            "Last.fm: conectado"
        };
        let lb = if c.lb_ready() { "ListenBrainz: conectado" } else { "ListenBrainz: sin token" };
        vec![
            SettingDef { key: "lf_status", label: "Last.fm", help: "", kind: SettingKind::Info, default: lf.into() },
            SettingDef {
                key: "lf_key",
                label: "Clave de API de Last.fm",
                help: "Cree una cuenta de API gratuita en last.fm/api/account/create (nombre de aplicación: Kinamp) y pegue aquí la «API key».",
                kind: SettingKind::Secret,
                default: String::new(),
            },
            SettingDef {
                key: "lf_secret",
                label: "Secreto de API de Last.fm",
                help: "El «Shared secret» de esa misma cuenta de API. Firma las peticiones; no se envía nunca.",
                kind: SettingKind::Secret,
                default: String::new(),
            },
            SettingDef {
                key: "lf_auth",
                label: "Autorizar en Last.fm",
                help: "Abre Last.fm en el navegador para que permita a Kinamp registrar sus escuchas. Tras aceptar allí, la conexión se completa sola (espera hasta 5 minutos).",
                kind: SettingKind::Action { button: "Autorizar…" },
                default: String::new(),
            },
            SettingDef { key: "lb_status", label: "ListenBrainz", help: "", kind: SettingKind::Info, default: lb.into() },
            SettingDef {
                key: "lb_token",
                label: "Token de ListenBrainz",
                help: "Token de usuario de listenbrainz.org/settings (se pega con Ctrl+V). Solo se envía a api.listenbrainz.org.",
                kind: SettingKind::Secret,
                default: String::new(),
            },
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
            SettingDef { key: "last", label: "Último envío", help: "", kind: SettingKind::Info, default: if c.last.is_empty() { "—" } else { c.last }.into() },
        ]
    }
    fn configure(&self, key: &str, value: &str) {
        let mut c = self.sh.conf.lock().unwrap();
        match key {
            "kinamp.config_dir" => {
                c.dir = Some(PathBuf::from(value));
                if let Some(s) = c.session_file().and_then(|p| std::fs::read_to_string(p).ok()) {
                    c.lf_session = s.split('\t').nth(1).unwrap_or("").trim().to_string();
                }
            }
            "lf_key" => c.lf_key = value.trim().to_string(),
            "lf_secret" => c.lf_secret = value.trim().to_string(),
            "lb_token" => c.lb_token = value.trim().to_string(),
            "now_playing" => c.now_playing = value != "false",
            "radio" => c.radio = value == "true",
            "lf_auth" if value == "run" => {
                drop(c);
                self.send(Msg::Auth);
            }
            _ => {}
        }
    }
    fn wants_tracks(&self) -> bool {
        self.any_service()
    }
    fn command(&self, cmd: &str, arg: &str) -> Result<String> {
        match cmd {
            "track" => self.on_track(arg),
            "state" => self.on_state(arg),
            _ => return Err(err!("orden no soportada: {cmd}")),
        }
        Ok(String::new())
    }
}

// ---------------------------------------------------------------- hilo de trabajo

fn worker(sh: Arc<Shared>, rx: Receiver<Msg>) {
    loop {
        // ¿Hay que registrar ya el tema actual? Si no, cuánto falta (solo si suena).
        let mut wait = None;
        let mut due = None;
        {
            let mut cur = sh.cur.lock().unwrap();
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
            scrobble(&sh, &t, ts);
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
            Msg::NowPlaying(t) => now_playing(&sh, &t),
            Msg::Auth => lastfm_auth(&sh),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Svc {
    LastFm,
    ListenBrainz,
}

enum Sent {
    Ok,
    /// Sin conexión o servicio caído: a la cola.
    Retry,
    /// Rechazado (clave, sesión…): no se reintenta.
    Rejected,
}

fn now_playing(sh: &Shared, t: &Track) {
    let c = snapshot(sh);
    if c.lf_ready() {
        let mut p = lf_params(&c, "track.updateNowPlaying", t);
        let _ = lastfm(&c, &mut p);
    }
    if c.lb_ready() {
        let _ = listenbrainz(&c, "playing_now", t, None);
    }
}

fn scrobble(sh: &Shared, t: &Track, ts: u64) {
    let c = snapshot(sh);
    let mut ok = false;
    let mut last = "Último envío: correcto";
    for svc in [Svc::LastFm, Svc::ListenBrainz] {
        let r = match svc {
            Svc::LastFm if c.lf_ready() => send_one(&c, svc, t, ts),
            Svc::ListenBrainz if c.lb_ready() => send_one(&c, svc, t, ts),
            _ => continue,
        };
        match r {
            Sent::Ok => ok = true,
            Sent::Retry => {
                enqueue(&c, svc, t, ts);
                last = "Último envío: pendiente, sin conexión (se reintentará)";
            }
            Sent::Rejected => last = "Último envío: rechazado por el servicio (revise la clave o el token)",
        }
    }
    sh.conf.lock().unwrap().last = last;
    if ok {
        flush_queue(sh, &c);
    }
}

fn send_one(c: &Conf, svc: Svc, t: &Track, ts: u64) -> Sent {
    match svc {
        Svc::LastFm => {
            let mut p = lf_params(c, "track.scrobble", t);
            p.insert("timestamp".into(), ts.to_string());
            lastfm(c, &mut p)
        }
        Svc::ListenBrainz => listenbrainz(c, "single", t, Some(ts)),
    }
}

/// Copia de la configuración para trabajar sin el cerrojo (las peticiones tardan).
fn snapshot(sh: &Shared) -> Conf {
    let c = sh.conf.lock().unwrap();
    Conf {
        dir: c.dir.clone(),
        lb_token: c.lb_token.clone(),
        lf_key: c.lf_key.clone(),
        lf_secret: c.lf_secret.clone(),
        lf_session: c.lf_session.clone(),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- cola de pendientes

fn svc_tag(s: Svc) -> &'static str {
    match s {
        Svc::LastFm => "lastfm",
        Svc::ListenBrainz => "listenbrainz",
    }
}

fn line_of(s: Svc, t: &Track, ts: u64) -> String {
    let d = t.dur.map(|d| format!("{d:.0}")).unwrap_or_default();
    format!("{}\t{ts}\t{}\t{}\t{}\t{d}", svc_tag(s), t.artist, t.title, t.album)
}

fn parse_line(l: &str) -> Option<(Svc, Track, u64)> {
    let f: Vec<&str> = l.split('\t').collect();
    if f.len() < 6 {
        return None;
    }
    let svc = match f[0] {
        "lastfm" => Svc::LastFm,
        "listenbrainz" => Svc::ListenBrainz,
        _ => return None,
    };
    let t = Track { artist: f[2].into(), title: f[3].into(), album: f[4].into(), dur: f[5].parse().ok() };
    Some((svc, t, f[1].parse().ok()?))
}

fn enqueue(c: &Conf, s: Svc, t: &Track, ts: u64) {
    let Some(p) = c.queue_file() else { return };
    let mut lines: Vec<String> = std::fs::read_to_string(&p).map(|s| s.lines().map(String::from).collect()).unwrap_or_default();
    lines.push(line_of(s, t, ts));
    let skip = lines.len().saturating_sub(QUEUE_MAX);
    write_queue(&p, &lines[skip..]);
}

fn write_queue(p: &std::path::Path, lines: &[String]) {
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
fn flush_queue(sh: &Shared, c: &Conf) {
    let Some(p) = c.queue_file() else { return };
    let Ok(text) = std::fs::read_to_string(&p) else { return };
    let mut keep = Vec::new();
    let mut offline = false;
    for l in text.lines() {
        let Some((svc, t, ts)) = parse_line(l) else { continue };
        let ready = match svc {
            Svc::LastFm => c.lf_ready(),
            Svc::ListenBrainz => c.lb_ready(),
        };
        if offline || !ready {
            keep.push(l.to_string());
            continue;
        }
        match send_one(c, svc, &t, ts) {
            Sent::Ok | Sent::Rejected => {}
            Sent::Retry => {
                offline = true;
                keep.push(l.to_string());
            }
        }
    }
    write_queue(&p, &keep);
    if keep.is_empty() {
        sh.conf.lock().unwrap().last = "Último envío: correcto";
    }
}

// ---------------------------------------------------------------- Last.fm

fn lf_params(c: &Conf, method: &str, t: &Track) -> BTreeMap<String, String> {
    let mut p = BTreeMap::new();
    p.insert("method".into(), method.into());
    p.insert("api_key".into(), c.lf_key.clone());
    p.insert("sk".into(), c.lf_session.clone());
    p.insert("artist".into(), t.artist.clone());
    p.insert("track".into(), t.title.clone());
    if !t.album.is_empty() {
        p.insert("album".into(), t.album.clone());
    }
    if let Some(d) = t.dur {
        p.insert("duration".into(), format!("{d:.0}"));
    }
    p
}

/// Firma `api_sig`: MD5 de las parámetros ordenados (clave + valor) seguidos del secreto.
fn lf_sign(p: &BTreeMap<String, String>, secret: &str) -> String {
    let mut h = Md5::new();
    for (k, v) in p {
        if k != "format" && k != "callback" {
            h.update(k.as_bytes());
            h.update(v.as_bytes());
        }
    }
    h.update(secret.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn lf_call(c: &Conf, p: &mut BTreeMap<String, String>) -> io::Result<serde_json::Value> {
    let sig = lf_sign(p, &c.lf_secret);
    p.insert("api_sig".into(), sig);
    p.insert("format".into(), "json".into());
    let body: Vec<String> = p.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect();
    let (_, text) = https(LF_HOST, "/2.0/", "Content-Type: application/x-www-form-urlencoded\r\n", body.join("&").as_bytes())?;
    serde_json::from_str(&text).map_err(|_| io::Error::other("respuesta no válida"))
}

fn lastfm(c: &Conf, p: &mut BTreeMap<String, String>) -> Sent {
    match lf_call(c, p) {
        Err(_) => Sent::Retry,
        // 11 = servicio no disponible, 16 = error temporal, 29 = límite de peticiones.
        Ok(v) => match v.get("error").and_then(|e| e.as_i64()) {
            None => Sent::Ok,
            Some(11 | 16 | 29) => Sent::Retry,
            Some(_) => Sent::Rejected,
        },
    }
}

/// Autorización web: token → navegador → sesión (sondeo cada 4 s, hasta 5 minutos).
fn lastfm_auth(sh: &Shared) {
    let c = snapshot(sh);
    if c.lf_key.is_empty() || c.lf_secret.is_empty() {
        return;
    }
    let set = |waiting: bool, error: bool| {
        let mut g = sh.conf.lock().unwrap();
        g.lf_waiting = waiting;
        g.lf_error = error;
    };
    let mut p = BTreeMap::new();
    p.insert("method".to_string(), "auth.getToken".to_string());
    p.insert("api_key".to_string(), c.lf_key.clone());
    let Some(token) = lf_call(&c, &mut p).ok().and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from)) else {
        set(false, true);
        return;
    };
    set(true, false);
    open_url(&format!("https://www.last.fm/api/auth/?api_key={}&token={}", enc(&c.lf_key), enc(&token)));
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(300) {
        std::thread::sleep(Duration::from_secs(4));
        let mut p = BTreeMap::new();
        p.insert("method".to_string(), "auth.getSession".to_string());
        p.insert("api_key".to_string(), c.lf_key.clone());
        p.insert("token".to_string(), token.clone());
        let Ok(v) = lf_call(&c, &mut p) else { continue };
        if let Some(s) = v.get("session") {
            let name = s.get("name").and_then(|x| x.as_str()).unwrap_or("");
            let key = s.get("key").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if key.is_empty() {
                break;
            }
            if let Some(f) = c.session_file() {
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(f, format!("{}\t{key}\n", clean(name)));
            }
            sh.conf.lock().unwrap().lf_session = key;
            set(false, false);
            return;
        }
        // 14 = token aún no autorizado: seguir esperando; otro error, abandonar.
        if v.get("error").and_then(|e| e.as_i64()) != Some(14) {
            break;
        }
    }
    set(false, true);
}

fn open_url(url: &str) {
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    let _ = r;
}

// ---------------------------------------------------------------- ListenBrainz

fn listenbrainz(c: &Conf, kind: &str, t: &Track, ts: Option<u64>) -> Sent {
    let mut meta = serde_json::json!({
        "artist_name": t.artist,
        "track_name": t.title,
        "additional_info": {
            "media_player": "Kinamp",
            "submission_client": "Kinamp",
            "submission_client_version": env!("CARGO_PKG_VERSION"),
        }
    });
    if !t.album.is_empty() {
        meta["release_name"] = t.album.clone().into();
    }
    if let Some(d) = t.dur {
        meta["additional_info"]["duration_ms"] = ((d * 1000.0) as u64).into();
    }
    let mut listen = serde_json::json!({ "track_metadata": meta });
    if let Some(ts) = ts {
        listen["listened_at"] = ts.into();
    }
    let body = serde_json::json!({ "listen_type": kind, "payload": [listen] }).to_string();
    let head = format!("Authorization: Token {}\r\nContent-Type: application/json\r\n", c.lb_token);
    match https(LB_HOST, "/1/submit-listens", &head, body.as_bytes()) {
        Err(_) => Sent::Retry,
        Ok((200, _)) => Sent::Ok,
        Ok((429 | 500..=599, _)) => Sent::Retry,
        Ok(_) => Sent::Rejected,
    }
}

// ---------------------------------------------------------------- HTTPS

fn enc(s: &str) -> String {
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
fn https(host: &str, path: &str, extra_head: &str, body: &[u8]) -> io::Result<(u16, String)> {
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

    #[test]
    fn thresholds() {
        let t = |d| Track { artist: "a".into(), title: "b".into(), album: String::new(), dur: d };
        assert_eq!(t(Some(20.0)).need(), None);
        assert_eq!(t(Some(200.0)).need(), Some(100.0));
        assert_eq!(t(Some(900.0)).need(), Some(240.0));
        assert_eq!(t(None).need(), Some(LIVE_SECS));
    }

    #[test]
    fn lastfm_signature() {
        // Ejemplo calculado a mano: md5("api_keyKmethodauth.getTokenS").
        let mut p = BTreeMap::new();
        p.insert("method".to_string(), "auth.getToken".to_string());
        p.insert("api_key".to_string(), "K".to_string());
        p.insert("format".to_string(), "json".to_string());
        let mut h = Md5::new();
        h.update(b"api_keyKmethodauth.getTokenS");
        let want: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(lf_sign(&p, "S"), want);
    }

    #[test]
    fn queue_roundtrip() {
        let t = Track { artist: "Ar".into(), title: "Ti".into(), album: "Al".into(), dur: Some(181.0) };
        let (s, t2, ts) = parse_line(&line_of(Svc::ListenBrainz, &t, 1700000000)).unwrap();
        assert!(s == Svc::ListenBrainz && t2 == t && ts == 1700000000);
        assert_eq!(enc("a b&ñ"), "a%20b%26%C3%B1");
    }

    #[test]
    fn played_time_and_states() {
        let p = Scrobble::new();
        p.configure("lb_token", "x");
        p.command("track", "Artista\tTema\tÁlbum\t200\t0").unwrap();
        p.command("state", "playing").unwrap();
        assert!(p.sh.cur.lock().unwrap().as_ref().unwrap().since.is_some());
        p.command("state", "paused").unwrap();
        assert!(p.sh.cur.lock().unwrap().as_ref().unwrap().since.is_none());
        // Radio sin «Registrar la radio»: no cuenta.
        p.command("track", "A\tB\t\t\t1").unwrap();
        assert!(p.sh.cur.lock().unwrap().is_none());
    }
}
