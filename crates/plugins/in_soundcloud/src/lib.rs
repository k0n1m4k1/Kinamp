//! SoundCloud: fichas, búsqueda y «mis listas» (listas, álbumes y «me gusta» del usuario) con su
//! API oficial. **No reproduce**: cada tema se abre en la web de SoundCloud, cuyas condiciones
//! limitan mezclar su reproducción con la de otros servicios.
//!
//! - Sin clave: título, autor y portada de un enlace añadido por el usuario (oEmbed, público).
//! - Con Client ID y Client Secret propios (SoundCloud los da con Artist Pro): búsqueda y fichas.
//! - Con sesión iniciada en el navegador, además: listas, álbumes y «me gusta».
//!
//! Sin peticiones de fábrica: solo al añadir un enlace o abrir la vista SoundCloud. Los datos no
//! se guardan en disco, salvo los tokens (`<config>/soundcloud/`).
//!
//! Escrito según la documentación y su especificación OpenAPI (12-2026) y probado contra un
//! servidor simulado; sin probar con una cuenta real.

mod api;
mod auth;
mod net;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};

use api::{Api, Fail};
use auth::{Auth, Keys, Token};
use kinamp_core::{ArtistInfo, Decoder, DirEntry, InputConfig, InputPlugin, Result, SettingDef, SettingKind, TrackInfo, err};

const API: &str = "https://api.soundcloud.com";
const SECURE: &str = "https://secure.soundcloud.com";
const WEB: &str = "https://soundcloud.com";

const NO_KEY: &str = "SoundCloud: ponga su Client ID y Client Secret en Preferencias → Plugins de entrada → SoundCloud";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct State {
    id: String,
    secret: String,
    dir: Option<PathBuf>,
}

pub struct SoundCloud {
    api: String,
    secure: String,
    web: String,
    st: Mutex<State>,
    /// Los tokens se piden y renuevan de uno en uno: el de renovación vale una sola vez.
    tokens: Mutex<()>,
    /// Fichas ya pedidas, en memoria: al desplegar una lista no se repite la consulta por pista.
    meta: Mutex<HashMap<String, TrackInfo>>,
}

static PLUGIN: LazyLock<Arc<SoundCloud>> = LazyLock::new(|| Arc::new(SoundCloud::new(API, SECURE, WEB)));

#[cfg_attr(test, allow(dead_code))]
fn plugin() -> Arc<dyn InputPlugin> {
    PLUGIN.clone()
}

kinamp_core::export_plugins!(input: plugin());

/// Qué es un enlace de SoundCloud.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Track,
    List,
}

/// Enlace sin parámetros de seguimiento, y su tipo. `None` = no es un tema ni una lista.
fn parse(s: &str) -> Option<(String, Kind)> {
    let s = s.trim();
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    let seg: Vec<&str> = path.split('/').collect();
    if seg.iter().any(|s| s.is_empty() || s.contains(|c: char| c.is_whitespace() || c.is_control())) {
        return None;
    }
    let host = host.to_ascii_lowercase();
    // Enlaces cortos de la aplicación móvil.
    if host == "on.soundcloud.com" {
        return (seg.len() == 1).then(|| (format!("https://{host}/{path}"), Kind::Track));
    }
    if !["soundcloud.com", "www.soundcloud.com", "m.soundcloud.com"].contains(&host.as_str()) {
        return None;
    }
    let kind = match seg.as_slice() {
        ["you", "likes"] => Kind::List,
        // Páginas de la web y de los perfiles, no temas.
        ["you" | "discover" | "search" | "charts" | "stream" | "pages" | "settings" | "upload" | "jobs", ..] => return None,
        [_, "sets", _] | [_, "sets", _, _] => Kind::List,
        [_, "tracks" | "albums" | "sets" | "likes" | "reposts" | "popular-tracks" | "followers" | "following" | "comments" | "toptracks" | "spotlight"] => return None,
        [_, _] => Kind::Track,
        [_, _, s] if s.starts_with("s-") => Kind::Track,
        _ => return None,
    };
    Some((format!("https://soundcloud.com/{path}"), kind))
}

fn parse_path(p: &Path) -> Option<(String, Kind)> {
    parse(p.to_str()?)
}

impl SoundCloud {
    fn new(api: &str, secure: &str, web: &str) -> SoundCloud {
        SoundCloud { api: api.into(), secure: secure.into(), web: web.into(), st: Mutex::default(), tokens: Mutex::default(), meta: Mutex::default() }
    }

    fn auth(&self) -> Result<Auth> {
        let dir = lock(&self.st).dir.clone().or_else(|| std::env::var_os("KINAMP_CONFIG_DIR").map(PathBuf::from));
        Ok(Auth { base: self.secure.clone(), dir: dir.ok_or_else(|| err!("SoundCloud: sin carpeta de configuración"))?.join("soundcloud") })
    }

    fn keys(&self) -> Option<Keys> {
        let s = lock(&self.st);
        let (id, secret) = (s.id.trim(), s.secret.trim());
        (!id.is_empty() && !secret.is_empty()).then(|| Keys { id: id.into(), secret: secret.into() })
    }

    /// Ejecuta `f` con un token válido; si SoundCloud lo rechaza, lo renueva y repite una vez.
    /// `user`: hace falta la sesión del usuario (la primera vez se abre el navegador).
    fn with<T>(&self, user: bool, f: impl Fn(&Api) -> std::result::Result<T, Fail>) -> Result<T> {
        let k = self.keys().ok_or_else(|| err!("{NO_KEY}"))?;
        let mut bad = None;
        for _ in 0..2 {
            let t = self.token(&k, user, bad.as_deref())?;
            match f(&Api { base: &self.api, token: &t.access }) {
                Ok(v) => return Ok(v),
                Err(Fail::Other(e)) => return Err(e),
                Err(Fail::Auth) => bad = Some(t.access),
            }
        }
        Err(err!("SoundCloud: sesión no válida; ciérrela en la configuración del plugin y vuelva a iniciarla"))
    }

    /// Token guardado, renovado o nuevo. `bad`: el que se acaba de rechazar.
    fn token(&self, k: &Keys, user: bool, bad: Option<&str>) -> Result<Token> {
        let _g = lock(&self.tokens);
        let a = self.auth()?;
        for (file, is_user) in [(a.user_file(), true), (a.app_file(), false)] {
            if user && !is_user {
                break;
            }
            let Some(t) = Token::load(&file) else { continue };
            if t.fresh() && bad != Some(t.access.as_str()) {
                return Ok(t);
            }
            if !t.refresh.is_empty() {
                match a.refresh(k, &t, &file) {
                    Ok(t) => return Ok(t),
                    // Sesión caducada o revocada: se pide otra. Sin red, el error tal cual.
                    Err(e) if !e.to_string().contains("no acepta") => return Err(e),
                    Err(_) => {}
                }
            }
            let _ = std::fs::remove_file(&file);
        }
        if user { a.login(k) } else { a.app(k) }
    }

    /// Ficha de un tema y dirección de su portada.
    fn fetch(&self, url: &str) -> Result<(TrackInfo, Option<String>)> {
        let r = if self.keys().is_some() {
            let v = self.with(false, |a| a.resolve(url))?;
            if v["kind"] != "track" {
                return Err(err!("SoundCloud: el enlace no es un tema"));
            }
            let art = v["artwork_url"].as_str().or(v["user"]["avatar_url"].as_str()).map(String::from);
            (api::track_info(&v), art)
        } else {
            api::oembed(&self.web, url)?
        };
        lock(&self.meta).insert(url.into(), r.0.clone());
        Ok(r)
    }

    fn logout(&self) {
        let _g = lock(&self.tokens);
        let Ok(a) = self.auth() else { return };
        if let Some(t) = Token::load(&a.user_file()) {
            // Retira el permiso en SoundCloud; si no hay red, al menos se borra de aquí.
            let _ = net::request("POST", &format!("{}/disconnect", self.api), &format!("Authorization: OAuth {}\r\n", t.access), b"");
        }
        let _ = std::fs::remove_file(a.user_file());
        let _ = std::fs::remove_file(a.app_file());
    }
}

/// Un panic que cruzase la frontera de la biblioteca dinámica cerraría Kinamp.
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(err!("SoundCloud: fallo interno")))
}

impl InputPlugin for SoundCloud {
    fn id(&self) -> &'static str {
        "in_soundcloud"
    }
    fn name(&self) -> &'static str {
        "SoundCloud (fichas, búsqueda y mis listas)"
    }
    fn description(&self) -> &'static str {
        "Datos y portada de los enlaces de SoundCloud, búsqueda en su catálogo y sus listas, álbumes y «me gusta». No reproduce: los temas se abren en la web de SoundCloud. La búsqueda y las listas necesitan un Client ID y un Client Secret propios (SoundCloud los da con Artist Pro). Solo se conecta al añadir un enlace o abrir su vista en RadioCast. Hecho con la documentación oficial, sin probar con una cuenta real. Kinamp no está afiliado a SoundCloud."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let session = self.auth().is_ok_and(|a| a.user_file().is_file());
        let mut v = vec![
            SettingDef { key: "client_id", label: "Client ID", help: "De su aplicación en soundcloud.com/you/apps (requiere Artist Pro).", kind: SettingKind::Secret, default: String::new() },
            SettingDef { key: "client_secret", label: "Client Secret", help: "El secreto de la misma aplicación. Se guarda en la configuración de este equipo y solo se envía a SoundCloud.", kind: SettingKind::Secret, default: String::new() },
            SettingDef { key: "redirect", label: "Dirección de retorno", help: "Escríbala igual en «Redirect URI» de su aplicación de SoundCloud: es donde vuelve el navegador al iniciar sesión.", kind: SettingKind::Info, default: auth::REDIRECT.into() },
            SettingDef { key: "session", label: "Sesión", help: "Se inicia en el navegador la primera vez que abre «SoundCloud» en RadioCast.", kind: SettingKind::Info, default: if session { "Sesión iniciada" } else { "Sin sesión" }.into() },
        ];
        if session {
            v.push(SettingDef { key: "logout_now", label: "Cerrar sesión", help: "Retira el permiso en SoundCloud y borra la sesión de este equipo.", kind: SettingKind::Action { button: "Cerrar sesión" }, default: String::new() });
        }
        v
    }
    fn configure(&self, key: &str, value: &str) {
        let mut s = lock(&self.st);
        match key {
            "kinamp.config_dir" => s.dir = Some(PathBuf::from(value)),
            "client_id" => s.id = value.into(),
            "client_secret" => s.secret = value.into(),
            "logout_now" if value == "run" => {
                drop(s);
                self.logout();
            }
            _ => {}
        }
    }
    fn release(&self) {
        lock(&self.meta).clear();
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }
    fn probe(&self, path: &Path, _header: &[u8]) -> u8 {
        // Por encima de in_http (90).
        if parse_path(path).is_some() { 200 } else { 0 }
    }
    fn open(&self, _path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        Err(err!("SoundCloud se escucha en su web: ábralo con su icono en la ventana Info"))
    }
    fn read_info(&self, path: &Path, _cfg: &InputConfig) -> Result<TrackInfo> {
        let (url, kind) = parse_path(path).ok_or_else(|| err!("no es un enlace de SoundCloud"))?;
        if kind == Kind::List {
            return Err(err!("SoundCloud: las listas se despliegan al añadirlas"));
        }
        if let Some(i) = lock(&self.meta).get(&url) {
            return Ok(i.clone());
        }
        guarded(|| self.fetch(&url).map(|r| r.0))
    }
    fn details(&self, path: &Path) -> Option<Result<TrackInfo>> {
        let (url, _) = parse_path(path).filter(|p| p.1 == Kind::Track)?;
        Some(guarded(|| {
            let (mut i, art) = self.fetch(&url)?;
            i.cover = art.and_then(|a| api::image(&a));
            Ok(i)
        }))
    }
    fn artist(&self, path: &Path) -> Option<Result<ArtistInfo>> {
        let (url, _) = parse_path(path).filter(|p| p.1 == Kind::Track)?;
        self.keys()?;
        Some(guarded(|| self.with(false, |a| a.artist(&url))))
    }
    fn find(&self, title: &str, artist: &str, limit: usize) -> Option<Result<Vec<(String, TrackInfo)>>> {
        let q = format!("{title} {artist}");
        Some(guarded(|| self.with(false, |a| a.find(q.trim(), limit))))
    }
    fn has_directory(&self) -> bool {
        true
    }
    /// Vacía: listas, álbumes y «me gusta» del usuario. Con texto: el catálogo.
    fn search(&self, query: &str, limit: usize) -> Option<Result<Vec<DirEntry>>> {
        let q = query.trim();
        Some(guarded(|| if q.is_empty() { self.with(true, |a| a.my_lists()) } else { self.with(false, |a| a.search(q, limit)) }))
    }
    fn expands(&self, path: &Path) -> bool {
        parse_path(path).is_some_and(|p| p.1 == Kind::List)
    }
    fn expand(&self, path: &Path) -> Option<Result<Vec<DirEntry>>> {
        let (url, _) = parse_path(path).filter(|p| p.1 == Kind::List)?;
        Some(guarded(|| {
            let v = self.with(url == api::LIKES, |a| a.list_tracks(&url))?;
            let mut meta = lock(&self.meta);
            Ok(v.iter()
                .filter_map(|t| {
                    let e = api::track_entry(t)?;
                    if let Some((u, _)) = parse(&e.url) {
                        meta.insert(u, api::track_info(t));
                    }
                    Some(e)
                })
                .collect())
        }))
    }
}

#[cfg(test)]
mod tests;
