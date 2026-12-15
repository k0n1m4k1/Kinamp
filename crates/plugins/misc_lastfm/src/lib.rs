//! `misc_lastfm`: registra lo que se escucha («scrobbling») en Last.fm.
//!
//! Desactivado por defecto. Pide una clave de API propia (gratuita,
//! https://www.last.fm/api/account/create) y autorizar la aplicación en el navegador, solo al
//! pulsar «Autorizar…»; la sesión se guarda en `<config>/lastfm/session.txt` (antes
//! `<config>/scrobble/lastfm.txt`, de `misc_scrobble`). Sin clave y sesión no pide los temas al
//! host, no crea hilos ni hace peticiones. Seguimiento, umbrales y cola: `scrobble_common`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kinamp_core::{MiscPlugin, Result, SettingDef, SettingKind, err};
use md5::{Digest, Md5};
use scrobble_common::{Scrobbler, Sent, Service, Track, clean, enc, https, open_url};

const HOST: &str = "ws.audioscrobbler.com";
const SESSION_FILE: &str = "session.txt";

#[derive(Default, Clone)]
struct Conf {
    key: String,
    secret: String,
    /// Clave de sesión (de `session.txt`).
    session: String,
    /// `<config>/lastfm/session.txt`.
    session_file: Option<PathBuf>,
    waiting: bool,
    error: bool,
}

impl Conf {
    fn ready(&self) -> bool {
        !self.key.is_empty() && !self.secret.is_empty() && !self.session.is_empty()
    }
}

#[derive(Default)]
struct LastFm {
    conf: Mutex<Conf>,
}

impl LastFm {
    /// Copia de la configuración para trabajar sin el cerrojo (las peticiones tardan).
    fn snapshot(&self) -> Conf {
        self.conf.lock().unwrap().clone()
    }

    fn set_state(&self, waiting: bool, error: bool) {
        let mut g = self.conf.lock().unwrap();
        g.waiting = waiting;
        g.error = error;
    }

    /// Autorización web: token → navegador → sesión (sondeo cada 4 s, hasta 5 minutos). Solo
    /// al pulsar «Autorizar…»; corre en el hilo de trabajo.
    fn auth(&self) {
        let c = self.snapshot();
        if c.key.is_empty() || c.secret.is_empty() {
            return;
        }
        let mut p = BTreeMap::new();
        p.insert("method".to_string(), "auth.getToken".to_string());
        p.insert("api_key".to_string(), c.key.clone());
        let Some(token) = call(&c, &mut p).ok().and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from)) else {
            self.set_state(false, true);
            return;
        };
        self.set_state(true, false);
        open_url(&format!("https://www.last.fm/api/auth/?api_key={}&token={}", enc(&c.key), enc(&token)));
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(300) {
            std::thread::sleep(Duration::from_secs(4));
            let mut p = BTreeMap::new();
            p.insert("method".to_string(), "auth.getSession".to_string());
            p.insert("api_key".to_string(), c.key.clone());
            p.insert("token".to_string(), token.clone());
            let Ok(v) = call(&c, &mut p) else { continue };
            if let Some(s) = v.get("session") {
                let name = s.get("name").and_then(|x| x.as_str()).unwrap_or("");
                let key = s.get("key").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if key.is_empty() {
                    break;
                }
                if let Some(f) = &c.session_file {
                    if let Some(d) = f.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = std::fs::write(f, format!("{}\t{key}\n", clean(name)));
                }
                self.conf.lock().unwrap().session = key;
                self.set_state(false, false);
                return;
            }
            // 14 = token aún no autorizado: seguir esperando; otro error, abandonar.
            if v.get("error").and_then(|e| e.as_i64()) != Some(14) {
                break;
            }
        }
        self.set_state(false, true);
    }
}

impl Service for LastFm {
    const TAG: &'static str = "lastfm";
    fn ready(&self) -> bool {
        self.conf.lock().unwrap().ready()
    }
    fn now_playing(&self, t: &Track) {
        let c = self.snapshot();
        let mut p = params(&c, "track.updateNowPlaying", t);
        let _ = submit(&c, &mut p);
    }
    fn submit(&self, t: &Track, ts: u64) -> Sent {
        let c = self.snapshot();
        let mut p = params(&c, "track.scrobble", t);
        p.insert("timestamp".into(), ts.to_string());
        submit(&c, &mut p)
    }
}

pub struct Plugin {
    sc: Scrobbler<LastFm>,
}

pub fn plugin() -> Arc<dyn MiscPlugin> {
    Arc::new(Plugin::new())
}

kinamp_core::export_plugins!(misc: plugin());

impl Plugin {
    fn new() -> Plugin {
        Plugin { sc: Scrobbler::new(LastFm::default()) }
    }

    fn set_config_dir(&self, dir: &Path) {
        let d = self.sc.set_config_dir(dir, &[("lastfm.txt", SESSION_FILE)]);
        let f = d.join(SESSION_FILE);
        let session = std::fs::read_to_string(&f).ok().map(|s| s.split('\t').nth(1).unwrap_or("").trim().to_string()).unwrap_or_default();
        let mut c = self.sc.service().conf.lock().unwrap();
        c.session = session;
        c.session_file = Some(f);
    }
}

impl MiscPlugin for Plugin {
    fn id(&self) -> &'static str {
        "misc_lastfm"
    }
    fn name(&self) -> &'static str {
        "Scrobbling: Last.fm"
    }
    fn description(&self) -> &'static str {
        "Registra en Last.fm los temas que escucha (scrobbling): un tema cuenta cuando se ha oído la mitad o 4 minutos. Solo envía artista, título, álbum, duración y hora. Necesita su propia clave de API y autorizar Kinamp en el navegador. Sin conexión, guarda los pendientes y los reenvía después."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let status = {
            let c = self.sc.service().conf.lock().unwrap();
            if c.key.is_empty() || c.secret.is_empty() {
                "Last.fm: falta la clave y el secreto de API"
            } else if c.waiting {
                "Last.fm: esperando la autorización en el navegador…"
            } else if c.error {
                "Last.fm: no se pudo autorizar; vuelva a intentarlo"
            } else if c.session.is_empty() {
                "Last.fm: sin autorizar"
            } else {
                "Last.fm: conectado"
            }
        };
        let mut v = vec![
            SettingDef { key: "lf_status", label: "Last.fm", help: "", kind: SettingKind::Info, default: status.into() },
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
        ];
        v.extend(self.sc.settings());
        v
    }
    fn configure(&self, key: &str, value: &str) {
        if self.sc.configure(key, value) {
            return;
        }
        match key {
            "kinamp.config_dir" => self.set_config_dir(Path::new(value)),
            "lf_key" => self.sc.service().conf.lock().unwrap().key = value.trim().to_string(),
            "lf_secret" => self.sc.service().conf.lock().unwrap().secret = value.trim().to_string(),
            "lf_auth" if value == "run" => self.sc.run(|s: &LastFm| s.auth()),
            _ => {}
        }
    }
    fn wants_tracks(&self) -> bool {
        self.sc.service().ready()
    }
    fn command(&self, cmd: &str, arg: &str) -> Result<String> {
        match cmd {
            "track" => self.sc.on_track(arg),
            "state" => self.sc.on_state(arg),
            _ => return Err(err!("orden no soportada: {cmd}")),
        }
        Ok(String::new())
    }
}

// ---------------------------------------------------------------- API

fn params(c: &Conf, method: &str, t: &Track) -> BTreeMap<String, String> {
    let mut p = BTreeMap::new();
    p.insert("method".into(), method.into());
    p.insert("api_key".into(), c.key.clone());
    p.insert("sk".into(), c.session.clone());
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

/// Firma `api_sig`: MD5 de los parámetros ordenados (clave + valor) seguidos del secreto.
fn sign(p: &BTreeMap<String, String>, secret: &str) -> String {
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

fn call(c: &Conf, p: &mut BTreeMap<String, String>) -> io::Result<serde_json::Value> {
    let sig = sign(p, &c.secret);
    p.insert("api_sig".into(), sig);
    p.insert("format".into(), "json".into());
    let body: Vec<String> = p.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect();
    let (_, text) = https(HOST, "/2.0/", "Content-Type: application/x-www-form-urlencoded\r\n", body.join("&").as_bytes())?;
    serde_json::from_str(&text).map_err(|_| io::Error::other("respuesta no válida"))
}

fn submit(c: &Conf, p: &mut BTreeMap<String, String>) -> Sent {
    match call(c, p) {
        Err(_) => Sent::Retry,
        // 11 = servicio no disponible, 16 = error temporal, 29 = límite de peticiones.
        Ok(v) => match v.get("error").and_then(|e| e.as_i64()) {
            None => Sent::Ok,
            Some(11 | 16 | 29) => Sent::Retry,
            Some(_) => Sent::Rejected,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature() {
        // Ejemplo calculado a mano: md5("api_keyKmethodauth.getTokenS").
        let mut p = BTreeMap::new();
        p.insert("method".to_string(), "auth.getToken".to_string());
        p.insert("api_key".to_string(), "K".to_string());
        p.insert("format".to_string(), "json".to_string());
        let mut h = Md5::new();
        h.update(b"api_keyKmethodauth.getTokenS");
        let want: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(sign(&p, "S"), want);
    }

    #[test]
    fn inactive_without_session() {
        let p = Plugin::new();
        p.configure("lf_key", "k");
        p.configure("lf_secret", "s");
        assert!(!p.wants_tracks());
        p.command("track", "Artista\tTema\t\t200\t0").unwrap();
        assert_eq!(p.sc.current(), None);
    }
}
