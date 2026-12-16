//! Plugin de entrada Spotify con librespot 0.8 (cuenta Premium).
//!
//! - Pistas `spotify:track:<id>` (y enlaces `https://open.spotify.com/track/<id>`): el audio
//!   descifrado se decodifica con Symphonia (base común de Kinamp), así que pasa por el motor,
//!   el EQ, el DSP y la grabación como cualquier otra pista.
//! - Listas y álbumes (`spotify:playlist:…`, `spotify:album:…` o sus enlaces) se despliegan en
//!   pistas ([`InputPlugin::expand`]), con título, artistas, álbum y duración ya en caché.
//! - Directorio ([`InputPlugin::search`]): las listas del usuario (rootlist), filtradas por
//!   nombre. La primera búsqueda inicia sesión (OAuth en el navegador, una vez); después se
//!   reutilizan las credenciales guardadas en `<config de Kinamp>/spotify/`.
//! - Identidad: la estándar de librespot (la de los miles de altavoces y reproductores que lo
//!   usan); no se registra como dispositivo Spotify Connect.
//! - Calidad: FLAC si la cuenta lo ofrece y la clave de audio se concede; si no, Vorbis
//!   320 → 160 → 96 kbit/s.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use in_symphonia_common::SymphoniaDecoder;
use kinamp_core::{ArtistInfo, Cover, Decoder, DirEntry, InputConfig, InputPlugin, Result, SettingDef, SettingKind, TrackInfo, err, url_scheme};
use librespot_audio::{AudioDecrypt, AudioFile};
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use librespot_core::error::ErrorKind;
use librespot_core::Error as LsError;
use librespot_core::session::Session;
use librespot_core::spotify_uri::SpotifyUri;
use librespot_metadata::audio::{AudioFileFormat, AudioItem, UniqueFields};
use librespot_metadata::artist::ActivityPeriod;
use librespot_metadata::{Album, Artist, Episode, Metadata, Track};
use protobuf::Message;

/// client_id de escritorio que usa librespot por defecto (OAuth con redirección local).
const KEYMASTER_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
const REDIRECT: &str = "http://127.0.0.1:8898/login";
/// Solo lectura + streaming.
const SCOPES: &[&str] = &["streaming", "playlist-read-private", "playlist-read-collaborative", "user-library-read", "user-read-private"];
/// Cabecera propia de Spotify antes del primer `OggS` (librespot-playback: SPOTIFY_OGG_HEADER_END).
const OGG_SKIP: u64 = 0xa7;
/// Peticiones de metadatos simultáneas cuando no hay lote (respaldo de [`batch_meta`]).
const META_PAR: usize = 8;
/// Entidades por petición de metadatos por lotes (`extended-metadata`). Spotify no publica el
/// máximo; 100 es un supuesto prudente (1000 pistas = 10 peticiones en vez de 1000).
const BATCH: usize = 100;
/// El limitador de librespot (300 peticiones/30 s por dominio, reposición 10/s) devuelve
/// `ResourceExhausted` al instante en vez de esperar: reintentos de 1 s hasta este tope
/// (menor que [`NET_TIMEOUT`], que envuelve cada petición con sus reintentos).
const RATE_WAIT_MAX_S: u32 = 12;
/// Tope por operación de red (metadatos, apertura de fichero): sin él, con la red caída, un
/// cambio de pista puede tardar los 10 reintentos de spclient × el timeout TCP.
const NET_TIMEOUT: Duration = Duration::from_secs(15);
/// Espera máxima al inicio de sesión en el navegador; después se cancela.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
/// Un hilo no interactivo espera como mucho esto a que otro termine de conectar.
const LOGIN_WAIT: Duration = Duration::from_secs(20);
/// Validez de la lista de listas en memoria (abrir y cerrar la pestaña no repite peticiones).
const LISTS_TTL: Duration = Duration::from_secs(120);

// ------------------------------------------------------------------ URIs

/// Normaliza a URI `spotify:<tipo>:<id>`: acepta URIs y enlaces de open.spotify.com
/// (con o sin `intl-xx/` y `?si=`). `None` si no es de Spotify.
pub fn normalize(s: &str) -> Option<String> {
    let s = s.trim();
    // `get`, no `s[..8]`: con una ruta local como «D:/España/…» el byte 8 cae dentro de la «ñ»
    // y el corte haría panic fuera de `guarded` (cierre de Kinamp; revisión 05-12).
    if s.len() > 8 && s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("spotify:")) {
        let parts: Vec<&str> = s.split(':').collect();
        return match parts.as_slice() {
            [_, kind, id] => Some(format!("spotify:{}:{id}", kind.to_ascii_lowercase())),
            // spotify:user:<u>:playlist:<id> (formato antiguo).
            [_, "user", _, "playlist", id] => Some(format!("spotify:playlist:{id}")),
            _ => None,
        };
    }
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))?;
    let rest = rest.strip_prefix("open.spotify.com/")?;
    let rest = rest.split(['?', '#']).next()?;
    let mut segs: Vec<&str> = rest.split('/').filter(|x| !x.is_empty()).collect();
    if segs.first().is_some_and(|x| x.starts_with("intl-")) {
        segs.remove(0);
    }
    match segs.as_slice() {
        [kind, id, ..] if matches!(*kind, "track" | "album" | "playlist" | "episode") && id.len() == 22 => Some(format!("spotify:{kind}:{id}")),
        _ => None,
    }
}

fn kind_of(uri: &str) -> &str {
    uri.split(':').nth(1).unwrap_or("")
}

fn parse(uri: &str) -> Result<SpotifyUri> {
    SpotifyUri::from_uri(uri).map_err(|e| err!("URI de Spotify inválida «{uri}»: {e}"))
}

type ListMsg = librespot_protocol::playlist4_external::SelectedListContent;

/// Respuesta de lista (rootlist o playlist) en protobuf, sin la conversión de librespot
/// (`SelectedListContent::try_from`), que falla entera («ID cannot be parsed») si una sola
/// entrada lleva una URI que no sabe leer: carpetas, ficheros locales, IDs con otro formato…
fn list_msg(bytes: &[u8]) -> std::result::Result<ListMsg, String> {
    ListMsg::parse_from_bytes(bytes).map_err(|e| format!("protobuf: {e}"))
}

/// Lista por su URI, sin interpretar sus entradas (ver [`list_msg`]), con todas sus páginas.
async fn playlist_msg(s: &Session, u: &SpotifyUri) -> std::result::Result<ListMsg, String> {
    let SpotifyUri::Playlist { id, .. } = u else { return Err(format!("no es una lista: {u}")) };
    let mut m = list_msg(&net("lista", with_retry(|| s.spclient().get_playlist(id))).await?)?;
    let b62 = id.to_base62().map_err(|e| e.to_string())?;
    // Supuesto (no verificado con una lista real truncada): el endpoint acepta `from`/`length`
    // como el del rootlist. Si la página no empieza donde se pidió, se para y se avisa.
    while m.contents.truncated() {
        let from = m.contents.items.len();
        let ep = format!("/playlist/v2/playlist/{b62}?from={from}&length=1000");
        let more = list_msg(&net("página de lista", with_retry(|| s.spclient().request(&http::Method::GET, &ep, None, None))).await?)?;
        let c = &*more.contents;
        if c.pos() as usize != from || c.items.is_empty() {
            eprintln!("in_spotify: lista {u}: página desde {from} no disponible (pos {}); se usan {from} entradas", c.pos());
            break;
        }
        let mc = m.contents.mut_or_insert_default();
        mc.items.extend(c.items.iter().cloned());
        mc.meta_items.extend(c.meta_items.iter().cloned());
        mc.set_truncated(c.truncated());
    }
    Ok(m)
}

/// Rootlist completo (páginas de 1000 entradas mientras venga `truncated`).
async fn rootlist_all(s: &Session) -> std::result::Result<ListMsg, String> {
    let mut m = list_msg(&net("listas de Spotify", with_retry(|| s.spclient().get_rootlist(0, Some(1000)))).await?)?;
    while m.contents.truncated() {
        let from = m.contents.items.len();
        let more = list_msg(&net("listas de Spotify", with_retry(|| s.spclient().get_rootlist(from, Some(1000)))).await?)?;
        let c = &*more.contents;
        if c.pos() as usize != from || c.items.is_empty() {
            eprintln!("in_spotify: rootlist: página desde {from} no disponible (pos {}); se usan {from} entradas", c.pos());
            break;
        }
        let mc = m.contents.mut_or_insert_default();
        mc.items.extend(c.items.iter().cloned());
        mc.meta_items.extend(c.meta_items.iter().cloned());
        mc.set_truncated(c.truncated());
    }
    Ok(m)
}

/// (lista, ruta de carpetas, nombre y nº de pistas si los trae el rootlist).
type RootEntry = (SpotifyUri, String, Option<(String, i32)>);

/// Listas del rootlist en orden, con la ruta de carpetas en que están («Rock › 80s»; vacía en
/// la raíz). Las carpetas llegan como marcas `spotify:start-group:<id>:<nombre>` …
/// `spotify:end-group:<id>` (nombre codificado como formulario: `+` = espacio, `%XX`).
/// Con `decorate=attributes,length`, `meta_items[k]` trae nombre y nº de pistas de `items[k]`
/// (supuesto: alineados 1:1; solo se usan si hay tantos como entradas y el nombre no está vacío;
/// si no, `None` y la lista se pide aparte).
fn rootlist_playlists(m: &ListMsg) -> Vec<RootEntry> {
    let c = &*m.contents;
    let aligned = c.meta_items.len() == c.items.len();
    let mut path: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (k, i) in c.items.iter().enumerate() {
        let uri = i.uri();
        if let Some(rest) = uri.strip_prefix("spotify:start-group:") {
            path.push(form_decode(rest.split_once(':').map_or("", |(_, n)| n)));
        } else if uri.starts_with("spotify:end-group:") {
            path.pop();
        } else if let Ok(u @ SpotifyUri::Playlist { .. }) = SpotifyUri::from_uri(uri) {
            let meta = aligned.then(|| &c.meta_items[k]).map(|mi| (mi.attributes.name().to_string(), mi.length())).filter(|(n, _)| !n.is_empty());
            out.push((u, path.join(" › "), meta));
        }
    }
    out
}

/// `application/x-www-form-urlencoded` → texto (bytes inválidos → U+FFFD).
fn form_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut v = Vec::with_capacity(b.len());
    let mut k = 0;
    while k < b.len() {
        match b[k] {
            b'+' => v.push(b' '),
            // Bytes, no `&s[..]`: tras `%` puede venir un carácter multibyte (no es frontera).
            b'%' if k + 2 < b.len() => match std::str::from_utf8(&b[k + 1..k + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(x) => {
                    v.push(x);
                    k += 2;
                }
                None => v.push(b'%'),
            },
            c => v.push(c),
        }
        k += 1;
    }
    String::from_utf8_lossy(&v).into_owned()
}

/// URIs de las entradas de una lista, una a una: las que librespot no sabe leer se omiten y
/// se informan por stderr (log) en vez de invalidar la lista completa.
fn item_uris(m: &ListMsg, what: &str) -> Vec<SpotifyUri> {
    let mut bad: Vec<&str> = Vec::new();
    let v = m
        .contents
        .items
        .iter()
        .filter_map(|i| match SpotifyUri::from_uri(i.uri()) {
            Ok(u) => Some(u),
            Err(_) => {
                bad.push(i.uri());
                None
            }
        })
        .collect();
    if !bad.is_empty() {
        eprintln!("in_spotify: {what}: {} entradas con URI no reconocida, omitidas (p. ej. {:?})", bad.len(), &bad[..bad.len().min(3)]);
    }
    v
}

// ------------------------------------------------------------------ sesión

struct Spot {
    rt: tokio::runtime::Runtime,
    session: Mutex<Option<Session>>,
    /// Metadatos por URI de pista (rellenos al desplegar listas o al abrir).
    meta: Mutex<HashMap<String, TrackInfo>>,
    /// La cuenta no recibe claves FLAC: no volver a intentarlo en esta sesión.
    flac_denied: AtomicBool,
    /// Serializa el inicio de sesión (un solo navegador abierto).
    login: Mutex<()>,
    /// Momento de la conexión de la sesión actual (para «Configurar»).
    connected_at: Mutex<Option<std::time::SystemTime>>,
    /// Listas del usuario ya leídas (sin filtrar) y cuándo; ver [`LISTS_TTL`].
    lists: Mutex<Option<(Instant, Vec<DirEntry>)>>,
}

static SPOT: OnceLock<Spot> = OnceLock::new();

fn spot() -> &'static Spot {
    SPOT.get_or_init(|| Spot {
        rt: tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("kinamp-spotify").enable_all().build().expect("runtime tokio"),
        session: Mutex::new(None),
        meta: Mutex::new(HashMap::new()),
        flac_denied: AtomicBool::new(false),
        login: Mutex::new(()),
        connected_at: Mutex::new(None),
        lists: Mutex::new(None),
    })
}

/// Reintenta mientras el limitador de librespot diga `ResourceExhausted` (hasta
/// [`RATE_WAIT_MAX_S`] s): sin esto, al vaciarse su cubo las peticiones fallan al instante.
async fn with_retry<T, F, Fut>(mut f: F) -> std::result::Result<T, LsError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<T, LsError>>,
{
    let mut waited = 0;
    loop {
        match f().await {
            Err(e) if e.kind == ErrorKind::ResourceExhausted && waited < RATE_WAIT_MAX_S => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                waited += 1;
            }
            r => return r,
        }
    }
}

/// `fut` con [`NET_TIMEOUT`]; errores como texto.
async fn net<T, E: std::fmt::Display>(what: &str, fut: impl std::future::Future<Output = std::result::Result<T, E>>) -> std::result::Result<T, String> {
    match tokio::time::timeout(NET_TIMEOUT, fut).await {
        Ok(r) => r.map_err(|e| format!("{what}: {e}")),
        Err(_) => Err(format!("{what}: sin respuesta en {} s", NET_TIMEOUT.as_secs())),
    }
}

/// Cierra la sesión actual (muerta o revocada): la próxima operación reconecta.
fn reset_session() {
    if let Some(s) = spot().session.lock().unwrap_or_else(PoisonError::into_inner).take() {
        s.shutdown();
    }
}

/// `Err` si Spotify ya dijo que la cuenta no es Premium (el atributo llega tras conectar).
fn premium_check(s: &Session) -> Result<()> {
    match s.get_user_attribute("type") {
        Some(t) if t != "premium" => Err(err!("Spotify: la cuenta es «{t}», no Premium (librespot solo funciona con Premium)")),
        _ => Ok(()),
    }
}

static CONFIG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static QUALITY: Mutex<String> = Mutex::new(String::new());

fn cache_dir() -> PathBuf {
    if let Some(d) = CONFIG_DIR.lock().unwrap_or_else(PoisonError::into_inner).clone() {
        return d.join("spotify");
    }
    if let Some(d) = std::env::var_os("KINAMP_CONFIG_DIR") {
        return PathBuf::from(d).join("spotify");
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Kinamp"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join("kinamp"))
    };
    base.unwrap_or_else(std::env::temp_dir).join("spotify")
}

/// Sesión conectada. `interactive`: si no hay credenciales guardadas, abre el navegador
/// (OAuth) y espera; si no, devuelve un error que explica cómo iniciar sesión.
fn session(interactive: bool) -> Result<Session> {
    let sp = spot();
    if let Some(s) = sp.session.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|s| !s.is_invalid()) {
        return Ok(s.clone());
    }
    // El interactivo puede esperar al navegador (hasta LOGIN_TIMEOUT); los demás (abrir,
    // desplegar, leer datos) no deben colgarse tras un inicio de sesión pendiente.
    let _guard = if interactive {
        sp.login.lock().unwrap_or_else(PoisonError::into_inner)
    } else {
        lock_within(&sp.login, LOGIN_WAIT).ok_or_else(|| err!("Spotify: conexión o inicio de sesión en curso (si hay una pestaña de Spotify abierta en el navegador, complétela o ciérrela; se cancela sola a los {} min)", LOGIN_TIMEOUT.as_secs() / 60))?
    };
    // Otro hilo pudo conectar mientras esperábamos.
    if let Some(s) = sp.session.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|s| !s.is_invalid()) {
        return Ok(s.clone());
    }
    let dir = cache_dir();
    let cache = || Cache::new(Some(&dir), None, None, None).map_err(|e| err!("caché de Spotify en {}: {e}", dir.display()));
    let saved = cache()?.credentials();
    let had_saved = saved.is_some();
    let creds = match saved {
        Some(c) => c,
        None if interactive => oauth_login()?,
        None => return Err(err!("Spotify: sin sesión. Inicie sesión en RadioCast → Spotify")),
    };
    let s = match connect(creds, cache()?) {
        Ok(s) => s,
        // Credenciales guardadas revocadas (contraseña cambiada, «cerrar sesión en todos los
        // dispositivos»): se borran y, si se puede, se pide iniciar sesión otra vez.
        Err(e) if had_saved && bad_credentials(&e) => {
            let _ = std::fs::remove_file(dir.join("credentials.json"));
            if !interactive {
                return Err(err!("Spotify rechazó la sesión guardada ({e}); inicie sesión de nuevo en RadioCast → Spotify"));
            }
            connect(oauth_login()?, cache()?).map_err(|e| err!("conexión con Spotify: {e}"))?
        }
        Err(e) => return Err(err!("conexión con Spotify: {e}")),
    };
    restrict_permissions(&dir);
    // Para el registro de depuración: tipo de cuenta y plan (Family/Duo afectan a la clave de
    // audio, librespot#1649), sin nombre de usuario ni identificadores.
    let attr = |k: &str| s.get_user_attribute(k).unwrap_or_else(|| "?".into());
    eprintln!(
        "in_spotify: sesión conectada · tipo {} · producto {} · catálogo {} · país {} · librespot {}",
        attr("type"),
        attr("financial-product"),
        attr("catalogue"),
        s.country(),
        librespot_core::version::SEMVER
    );
    premium_check(&s)?;
    *sp.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(s.clone());
    *sp.connected_at.lock().unwrap_or_else(PoisonError::into_inner) = Some(std::time::SystemTime::now());
    *sp.lists.lock().unwrap_or_else(PoisonError::into_inner) = None;
    Ok(s)
}

/// Solo «usuario o contraseña incorrectos» invalida las credenciales guardadas. Todos los
/// `LoginFailed` llegan como `PermissionDenied`, también `TryAnotherAP` agotado (incidencia del
/// servicio) o `TravelRestriction`: borrar la sesión en esos casos sería perderla sin motivo.
fn bad_credentials(e: &LsError) -> bool {
    use librespot_core::AuthenticationError;
    use librespot_protocol::keyexchange::ErrorCode;
    matches!(e.error.downcast_ref::<AuthenticationError>(), Some(AuthenticationError::LoginFailed(ErrorCode::BadCredentials)))
}

/// Tope de la conexión (resolver AP + hasta 6 AP × 5 s de socket): sin él, un portátil
/// reanudado sin red retendría el candado de inicio de sesión ~30-60 s.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

fn connect(creds: Credentials, cache: Cache) -> std::result::Result<Session, LsError> {
    let sp = spot();
    // `Session::new` lanza tareas de tokio: necesita el runtime como contexto (sin él, panic
    // «there is no reactor running» y cierre del proceso; QA 05-12).
    let _rt = sp.rt.enter();
    let s = Session::new(SessionConfig::default(), Some(cache));
    match sp.rt.block_on(tokio::time::timeout(CONNECT_TIMEOUT, s.connect(creds, true))) {
        Ok(r) => r?,
        Err(_) => {
            s.shutdown();
            return Err(LsError::deadline_exceeded(format!("sin respuesta de Spotify en {} s", CONNECT_TIMEOUT.as_secs())));
        }
    }
    Ok(s)
}

/// `try_lock` repetido hasta `max` (std no tiene `lock` con plazo).
fn lock_within<T>(m: &Mutex<T>, max: Duration) -> Option<MutexGuard<'_, T>> {
    let end = Instant::now() + max;
    loop {
        match m.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(p)) => return Some(p.into_inner()),
            Err(TryLockError::WouldBlock) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            Err(TryLockError::WouldBlock) => return None,
        }
    }
}

/// OAuth en el navegador. librespot-oauth espera la redirección con un `accept` bloqueante y
/// sin plazo: si el usuario cierra la pestaña, nunca volvería. Un vigilante le envía una
/// petición sin código a los [`LOGIN_TIMEOUT`] para que termine con error.
fn oauth_login() -> Result<Credentials> {
    let port = REDIRECT.rsplit_once(':').and_then(|(_, p)| p.split('/').next()).and_then(|p| p.parse::<u16>().ok()).unwrap_or(8898);
    // librespot abre el navegador antes de escuchar: comprobar antes que el puerto está libre.
    drop(std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| err!("Spotify: el puerto local {port} (redirección del inicio de sesión) está ocupado por otro programa: {e}"))?);
    let client = librespot_oauth::OAuthClientBuilder::new(KEYMASTER_CLIENT_ID, REDIRECT, SCOPES.to_vec())
        .open_in_browser()
        .with_custom_message("Kinamp: sesión iniciada. Puede cerrar esta pestaña.")
        .build()
        .map_err(|e| err!("OAuth: {e}"))?;
    let (done, rx) = std::sync::mpsc::channel::<()>();
    let poked = Arc::new(AtomicBool::new(false));
    let pk = poked.clone();
    std::thread::spawn(move || {
        if rx.recv_timeout(LOGIN_TIMEOUT) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            pk.store(true, Ordering::Relaxed);
            if let Ok(mut c) = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)) {
                use std::io::Write;
                let _ = c.write_all(b"GET /login?error=timeout HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
            }
        }
    });
    let r = spot().rt.block_on(client.get_access_token_async());
    drop(done);
    match r {
        Ok(tok) => Ok(Credentials::with_access_token(tok.access_token)),
        Err(_) if poked.load(Ordering::Relaxed) => Err(err!("Spotify: inicio de sesión no completado en {} min; vuelva a intentarlo", LOGIN_TIMEOUT.as_secs() / 60)),
        Err(e) => Err(err!("inicio de sesión en Spotify: {e}")),
    }
}

/// `credentials.json` permite reconectar sin contraseña: solo legible por el usuario. librespot
/// lo crea con `File::create` (0644 con umask 022 en Linux). En Windows `%APPDATA%` ya es
/// privado por usuario.
fn restrict_permissions(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::set_permissions(dir.join("credentials.json"), std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Fecha local con su desfase UTC explícito: «05-12-2026 00:14 (+01:00)».
fn local_time(t: std::time::SystemTime) -> String {
    chrono::DateTime::<chrono::Local>::from(t).format("%d-%m-%Y %H:%M (%:z)").to_string()
}

/// Estado de la sesión para el diálogo «Configurar»: (sesión, cuenta, autorización).
/// Sin red: sesión de este proceso y credenciales guardadas en disco.
/// Sin efectos: no crea carpetas (`Cache::new` las crea) ni el runtime de tokio (se llama al
/// arrancar, al generar los metadatos de plugins).
fn session_info() -> (String, String, String) {
    let cred_file = cache_dir().join("credentials.json");
    let saved = std::fs::read_to_string(&cred_file).ok().map(|t| saved_user(&t));
    let saved_at = std::fs::metadata(&cred_file).and_then(|m| m.modified()).ok();
    let (live, since) = match SPOT.get() {
        Some(sp) => (
            sp.session.lock().unwrap_or_else(PoisonError::into_inner).as_ref().filter(|s| !s.is_invalid()).cloned(),
            *sp.connected_at.lock().unwrap_or_else(PoisonError::into_inner),
        ),
        None => (None, None),
    };
    let auth = match (&saved, saved_at) {
        (Some(_), Some(t)) => format!("credenciales guardadas el {}", local_time(t)),
        _ => "sin credenciales guardadas".into(),
    };
    match (live, saved) {
        (Some(s), _) => (
            format!("Conectada como «{}»{}", s.username(), since.map(|t| format!(" desde {}", local_time(t))).unwrap_or_default()),
            format!("{} · país {}", s.get_user_attribute("type").unwrap_or_else(|| "tipo desconocido".into()), s.country()),
            auth,
        ),
        (None, Some(u)) => (
            format!("Iniciada (sin conectar aún) como «{u}»"),
            "se conecta al usar Spotify".into(),
            auth,
        ),
        (None, None) => ("Sin sesión".into(), "—".into(), "inicie sesión en RadioCast → Spotify (OAuth en el navegador)".into()),
    }
}

/// Usuario de `credentials.json` de librespot (`{"username":"…",…}`) sin serde_json.
fn saved_user(json: &str) -> String {
    json.split_once("\"username\"")
        .and_then(|(_, r)| r.split_once(':'))
        .and_then(|(_, r)| r.trim_start().strip_prefix('"'))
        .and_then(|r| r.split_once('"'))
        .map(|(u, _)| u.to_string())
        .unwrap_or_else(|| "?".into())
}

/// Como [`guarded`] para métodos sin `Result` (`probe`, `expands`, `settings`, `configure`):
/// un panic devuelve `default` en vez de cruzar la frontera de la biblioteca.
fn quiet<T>(what: &str, default: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| {
        eprintln!("in_spotify: fallo interno en {what}");
        default
    })
}

/// Convierte un panic dentro del plugin en error: un panic que cruzase la frontera de la
/// biblioteca dinámica abortaría todo Kinamp («Rust cannot catch foreign exceptions»).
fn guarded<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
        Err(err!("Spotify: fallo interno en {what}: {m}"))
    })
}

// ------------------------------------------------------------------ metadatos

fn info_from_track(t: &Track) -> TrackInfo {
    let artists: Vec<&str> = t.artists.iter().map(|a| a.name.as_str()).collect();
    let mut i = TrackInfo {
        title: Some(t.name.clone()),
        artist: (!artists.is_empty()).then(|| artists.join(", ")),
        album: (!t.album.name.is_empty()).then(|| t.album.name.clone()),
        duration: (t.duration > 0).then(|| t.duration as f64 / 1000.0),
        sample_rate: 44_100,
        channels: 2,
        codec: "Spotify".into(),
        ..Default::default()
    };
    add_track_fields(&mut i, t);
    i
}

/// Campos de álbum de un `Track`: artista del álbum, fecha, nº de pista y disco.
fn add_track_fields(i: &mut TrackInfo, t: &Track) {
    let aa: Vec<&str> = t.album.artists.iter().map(|a| a.name.as_str()).collect();
    if !aa.is_empty() {
        i.album_artist = Some(aa.join(", "));
    }
    // Spotify guarda la fecha con precisión variable; librespot rellena mes/día ausentes con 1.
    // 1 de enero se trata como «solo año» (pierde la fecha real si de verdad es el 1-1).
    let d = t.album.date.as_utc();
    if d.year() > 1900 {
        let (m, day) = (d.month() as u8, d.day());
        i.date = Some(if m == 1 && day == 1 { d.year().to_string() } else { format!("{:04}-{m:02}-{day:02}", d.year()) });
    }
    i.track_no = u32::try_from(t.number).ok().filter(|&n| n > 0);
    i.disc_no = u32::try_from(t.disc_number).ok().filter(|&n| n > 0);
    i.isrc = t.external_ids.iter().find(|e| e.external_type.eq_ignore_ascii_case("isrc")).map(|e| e.id.clone()).filter(|s| !s.is_empty());
    i.label = Some(t.album.label.trim().to_string()).filter(|s| !s.is_empty());
}

/// Imagen del CDN de Spotify: la mayor ≤ 640 px (`c` = URL y anchura, en cualquier orden).
fn pick_image<'a, T>(v: &'a [T], width: impl Fn(&T) -> i32) -> Option<&'a T> {
    v.iter().filter(|c| width(c) <= 640).max_by_key(|c| width(c)).or(v.first())
}

fn to_cover(b: &[u8]) -> Option<Cover> {
    (!b.is_empty()).then(|| Cover { mime: Cover::sniff(b).to_string(), data: b.to_vec().into() })
}

/// Ficha con portada sin pedir la clave de audio: Spotify da los datos aunque niegue el sonido.
/// `spotify:search:<texto>` (espacios = `+`). `None` = sin texto.
fn search_uri(q: &str) -> Option<String> {
    let words: Vec<String> = q
        .split_whitespace()
        .map(|w| w.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect())
        .collect();
    (!words.is_empty()).then(|| format!("spotify:search:{}", words.join("+")))
}

/// Pistas del catálogo que responden a una búsqueda.
fn find_tracks(search: &str, limit: usize) -> Result<Vec<(String, TrackInfo)>> {
    let s = session(false)?;
    let ctx = spot().rt.block_on(net("búsqueda", with_retry(|| s.spclient().get_context(search)))).map_err(|e| err!("Spotify: {e}"))?;
    let mut uris: Vec<SpotifyUri> = Vec::new();
    for t in ctx.pages.iter().flat_map(|p| p.tracks.iter()) {
        if let Ok(u @ SpotifyUri::Track { .. }) = SpotifyUri::from_uri(t.uri())
            && !uris.contains(&u)
        {
            uris.push(u);
        }
    }
    uris.truncate(limit);
    fetch_tracks(&s, &uris);
    let meta = spot().meta.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(uris.iter().filter_map(|u| u.to_uri().ok()).filter_map(|k| meta.get(&k).map(|i| (k.clone(), i.clone()))).collect())
}

/// Álbumes del catálogo a los que pertenecen las canciones que responden a una búsqueda
/// (`expand` de `spotify:albums:<texto>`): nombre, artista y su dirección.
fn find_albums(text: &str) -> Result<Vec<DirEntry>> {
    let q = search_uri(text).ok_or_else(|| err!("búsqueda vacía"))?;
    let uris: Vec<SpotifyUri> = find_tracks(&q, 12)?.into_iter().filter_map(|(u, _)| parse(&u).ok()).collect();
    let s = session(false)?;
    let tracks = spot().rt.block_on(async {
        let mut set = tokio::task::JoinSet::new();
        for (n, u) in uris.into_iter().enumerate() {
            let s = s.clone();
            set.spawn(async move { net("metadatos", Track::get(&s, &u)).await.ok().map(|t| (n, t)) });
        }
        let mut v = Vec::new();
        while let Some(r) = set.join_next().await {
            v.extend(r.ok().flatten());
        }
        v.sort_by_key(|x| x.0);
        v
    });
    let mut out: Vec<DirEntry> = Vec::new();
    for (_, t) in tracks {
        let Ok(url) = t.album.id.to_uri() else { continue };
        if !out.iter().any(|e| e.url == url) {
            let by = t.album.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
            out.push(DirEntry { name: t.album.name.clone(), url, region: by, ..Default::default() });
        }
    }
    Ok(out)
}

fn track_details(uri: &str) -> Result<TrackInfo> {
    let s = session(false)?;
    let sp = spot();
    let su = parse(uri)?;
    let item = sp.rt.block_on(net("metadatos", with_retry(|| AudioItem::get_file(&s, su.clone())))).map_err(|e| err!("{uri}: {e}"))?;
    let mut info = info_from_item(&item);
    let extra = async {
        let tr = async {
            let t = if matches!(su, SpotifyUri::Track { .. }) { Track::get(&s, &su).await.ok()? } else { return None };
            // El álbum que viene dentro de la pista suele llegar sin sello.
            let label = if t.album.label.trim().is_empty() { Album::get(&s, &t.album.id).await.ok().map(|a| a.label) } else { None };
            Some((t, label))
        };
        let cv = async { s.spclient().request_url(&pick_image(&item.covers, |c| c.width)?.url).await.ok() };
        tokio::join!(tr, cv)
    };
    if let Ok((tr, cv)) = sp.rt.block_on(async { tokio::time::timeout(NET_TIMEOUT, extra).await }) {
        if let Some((t, label)) = tr {
            add_track_fields(&mut info, &t);
            if let Some(l) = label.filter(|l| !l.trim().is_empty()) {
                info.label = Some(l.trim().to_string());
            }
        }
        info.cover = cv.and_then(|b| to_cover(&b));
    }
    remember(uri, &info);
    Ok(info)
}

/// Texto plano de una biografía (Spotify la da con etiquetas HTML y entidades).
fn plain_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => o.push(c),
            _ => {}
        }
    }
    for (a, b) in [("&#39;", "'"), ("&apos;", "'"), ("&quot;", "\""), ("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " "), ("&amp;", "&")] {
        o = o.replace(a, b);
    }
    o.trim().to_string()
}

fn years(v: &[ActivityPeriod]) -> String {
    match v.first() {
        Some(ActivityPeriod::Timespan { start_year, end_year }) => format!("{start_year}–{}", end_year.map(|y| y.to_string()).unwrap_or_default()),
        Some(ActivityPeriod::Decade(d)) => format!("{d}–"),
        None => String::new(),
    }
}

fn artist_details(uri: &str) -> Result<ArtistInfo> {
    let s = session(false)?;
    let sp = spot();
    let su = parse(uri)?;
    if !matches!(su, SpotifyUri::Track { .. }) {
        return Err(err!("{uri}: sin artista"));
    }
    let t = sp.rt.block_on(net("metadatos", with_retry(|| Track::get(&s, &su)))).map_err(|e| err!("{uri}: {e}"))?;
    let id = t.artists.first().map(|a| a.id.clone()).ok_or_else(|| err!("{uri}: sin artista"))?;
    let a = sp.rt.block_on(net("artista", with_retry(|| Artist::get(&s, &id)))).map_err(|e| err!("{uri}: {e}"))?;
    let imgs = if a.portraits.is_empty() { &a.portrait_group } else { &a.portraits };
    let image = pick_image(imgs, |i| i.width).and_then(|i| sp.rt.block_on(net("foto", s.spclient().get_image(&i.id))).ok()).and_then(|b| to_cover(&b));
    let top: Vec<SpotifyUri> = a.top_tracks.for_country(&s.country()).iter().take(5).cloned().collect();
    fetch_tracks(&s, &top);
    let meta = sp.meta.lock().unwrap_or_else(PoisonError::into_inner);
    let top = top.iter().filter_map(|u| meta.get(&u.to_uri().ok()?)).filter_map(|i| Some((i.title.clone()?, i.duration))).collect();
    Ok(ArtistInfo {
        name: a.name.clone(),
        bio: a.biographies.first().map(|b| plain_text(&b.text)).unwrap_or_default(),
        years: years(&a.activity_periods),
        image,
        top,
        related: a.related.iter().map(|r| r.name.clone()).filter(|n| !n.is_empty()).take(8).collect(),
    })
}

fn info_from_item(it: &AudioItem) -> TrackInfo {
    let (artist, album) = match &it.unique_fields {
        UniqueFields::Track { artists, album, .. } => {
            let a: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
            ((!a.is_empty()).then(|| a.join(", ")), (!album.is_empty()).then(|| album.clone()))
        }
        UniqueFields::Episode { show_name, .. } => (Some(show_name.clone()), None),
        UniqueFields::Local { artists, album, .. } => (artists.clone(), album.clone()),
    };
    TrackInfo {
        title: Some(it.name.clone()),
        artist,
        album,
        duration: (it.duration_ms > 0).then(|| it.duration_ms as f64 / 1000.0),
        sample_rate: 44_100,
        channels: 2,
        codec: "Spotify".into(),
        ..Default::default()
    }
}

fn entry_name(i: &TrackInfo) -> String {
    match (&i.artist, &i.title) {
        (Some(a), Some(t)) => format!("{a} - {t}"),
        (None, Some(t)) => t.clone(),
        _ => String::new(),
    }
}

fn info_from_episode(e: &Episode) -> TrackInfo {
    let d = e.publish_time.as_utc();
    TrackInfo {
        title: Some(e.name.clone()),
        artist: (!e.show_name.is_empty()).then(|| e.show_name.clone()),
        album: (!e.show_name.is_empty()).then(|| e.show_name.clone()),
        duration: (e.duration > 0).then(|| e.duration as f64 / 1000.0),
        date: (d.year() > 1900).then(|| format!("{:04}-{:02}-{:02}", d.year(), d.month() as u8, d.day())),
        track_no: u32::try_from(e.number).ok().filter(|&n| n > 0),
        sample_rate: 44_100,
        channels: 2,
        codec: "Spotify".into(),
        ..Default::default()
    }
}

/// Metadatos de pistas y episodios en UNA petición (`extended-metadata`, como hace librespot
/// para una sola entidad en `get_metadata`). Devuelve (URI, datos) de las que llegaron.
async fn batch_meta(s: &Session, uris: &[SpotifyUri]) -> std::result::Result<Vec<(String, TrackInfo)>, LsError> {
    use librespot_protocol::extended_metadata::{BatchedEntityRequest, EntityRequest, ExtensionQuery};
    use librespot_protocol::extension_kind::ExtensionKind;
    let req = BatchedEntityRequest {
        entity_request: uris
            .iter()
            .filter_map(|u| {
                let kind = match u {
                    SpotifyUri::Track { .. } => ExtensionKind::TRACK_V4,
                    SpotifyUri::Episode { .. } => ExtensionKind::EPISODE_V4,
                    _ => return None,
                };
                Some(EntityRequest { entity_uri: u.to_uri().ok()?, query: vec![ExtensionQuery { extension_kind: protobuf::EnumOrUnknown::new(kind), ..Default::default() }], ..Default::default() })
            })
            .collect(),
        ..Default::default()
    };
    let res = with_retry(|| s.spclient().get_extended_metadata(req.clone())).await?;
    let mut out = Vec::new();
    for d in res.extended_metadata.iter().flat_map(|a| a.extension_data.iter()) {
        let (Some(any), Ok(u)) = (d.extension_data.as_ref(), SpotifyUri::from_uri(&d.entity_uri)) else { continue };
        let info = match &u {
            SpotifyUri::Track { .. } => librespot_protocol::metadata::Track::parse_from_bytes(&any.value).ok().and_then(|m| Track::parse(&m, &u).ok()).map(|t| info_from_track(&t)),
            SpotifyUri::Episode { .. } => librespot_protocol::metadata::Episode::parse_from_bytes(&any.value).ok().and_then(|m| Episode::parse(&m, &u).ok()).map(|e| info_from_episode(&e)),
            _ => None,
        };
        if let (Some(i), Ok(k)) = (info, u.to_uri()) {
            out.push((k, i));
        }
    }
    Ok(out)
}

/// Una pista o episodio (respaldo si el lote falla), con reintentos del limitador.
async fn single_meta(s: &Session, u: &SpotifyUri) -> std::result::Result<TrackInfo, LsError> {
    match u {
        SpotifyUri::Episode { .. } => with_retry(|| Episode::get(s, u)).await.map(|e| info_from_episode(&e)),
        _ => with_retry(|| Track::get(s, u)).await.map(|t| info_from_track(&t)),
    }
}

/// Metadatos de varias pistas/episodios: por lotes de [`BATCH`]; si un lote falla, una a una
/// ([`META_PAR`] a la vez). Rellena la caché; las que no llegan se cuentan en el log.
fn fetch_tracks(s: &Session, uris: &[SpotifyUri]) -> Vec<DirEntry> {
    let sp = spot();
    let todo: Vec<SpotifyUri> = uris
        .iter()
        .filter(|u| matches!(u, SpotifyUri::Track { .. } | SpotifyUri::Episode { .. }))
        .filter(|u| u.to_uri().is_ok_and(|k| !sp.meta.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&k)))
        .cloned()
        .collect();
    let store = |k: String, i: TrackInfo| {
        sp.meta.lock().unwrap_or_else(PoisonError::into_inner).insert(k, i);
    };
    sp.rt.block_on(async {
        for chunk in todo.chunks(BATCH) {
            match net("metadatos por lotes", batch_meta(s, chunk)).await {
                Ok(v) => v.into_iter().for_each(|(k, i)| store(k, i)),
                Err(e) => {
                    eprintln!("in_spotify: {e}; se piden una a una");
                    let sem = Arc::new(tokio::sync::Semaphore::new(META_PAR));
                    let mut set = tokio::task::JoinSet::new();
                    for u in chunk.iter().cloned() {
                        let (s, sem) = (s.clone(), sem.clone());
                        set.spawn(async move {
                            let _p = sem.acquire_owned().await;
                            let r = net("metadatos", single_meta(&s, &u)).await;
                            (u, r)
                        });
                    }
                    while let Some(r) = set.join_next().await {
                        if let Ok((u, Ok(i))) = r
                            && let Ok(k) = u.to_uri()
                        {
                            store(k, i);
                        }
                    }
                }
            }
        }
    });
    let meta = sp.meta.lock().unwrap_or_else(PoisonError::into_inner);
    let missing = todo.iter().filter(|u| u.to_uri().is_ok_and(|k| !meta.contains_key(&k))).count();
    if missing > 0 {
        eprintln!("in_spotify: {missing} de {} pistas sin metadatos (no disponibles o error de red)", todo.len());
    }
    uris.iter()
        .filter_map(|u| u.to_uri().ok())
        .map(|url| DirEntry { name: meta.get(&url).map(entry_name).unwrap_or_default(), url, codec: "Spotify".into(), ..Default::default() })
        .collect()
}

// ------------------------------------------------------------------ audio

/// Lo necesario para volver a abrir el fichero (la URL del CDN caduca: tras una pausa larga la
/// descarga da `TimedOut` y librespot no la renueva).
struct Reopen {
    session: Session,
    file_id: librespot_core::FileId,
    key: Option<librespot_core::audio_key::AudioKey>,
    rate: usize,
}

/// Abre el fichero cifrado en modo streaming (lectura anticipada continua) y su descifrador.
/// Abre el fichero cifrado. Devuelve su controlador para pasar a modo streaming (lectura
/// anticipada continua) cuando toque: sin él librespot solo baja lo que se pide (64 KiB) y
/// cada lectura espera a la red. librespot-playback lo activa tras inicializar el decodificador
/// (player.rs): durante el sondeo conviene acceso aleatorio (Ogg salta al final).
fn open_file(s: &Session, file_id: librespot_core::FileId, rate: usize) -> std::result::Result<(AudioFile, librespot_audio::StreamLoaderController, u64), String> {
    let file = spot().rt.block_on(net("descarga", AudioFile::open(s, file_id, rate)))?;
    let ctl = file.get_stream_loader_controller().map_err(|e| format!("descarga: {e}"))?;
    let len = ctl.len() as u64;
    Ok((file, ctl, len))
}

/// Fichero descifrado visto desde `offset` (Symphonia necesita Read+Seek+Send+Sync).
struct Src {
    inner: Mutex<AudioDecrypt<AudioFile>>,
    offset: u64,
    len: u64,
    reopen: Reopen,
    /// Ya se reabrió tras el último error: no reintentar en bucle.
    reopened: bool,
}

impl Read for Src {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let r = self.inner.get_mut().unwrap_or_else(PoisonError::into_inner).read(buf);
        match r {
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut && !self.reopened => {
                self.reopened = true;
                let f = self.inner.get_mut().unwrap_or_else(PoisonError::into_inner);
                let pos = f.stream_position()?;
                let o = &self.reopen;
                let (file, ctl, _) = open_file(&o.session, o.file_id, o.rate).map_err(|m| std::io::Error::new(std::io::ErrorKind::TimedOut, format!("{e}; al reabrir: {m}")))?;
                ctl.set_stream_mode();
                let mut d = AudioDecrypt::new(o.key, file);
                d.seek(SeekFrom::Start(pos))?;
                eprintln!("in_spotify: descarga caducada en el byte {pos}; fichero reabierto");
                *f = d;
                f.read(buf)
            }
            Ok(n) => {
                self.reopened = false;
                Ok(n)
            }
            e => e,
        }
    }
}

impl Seek for Src {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let f = self.inner.get_mut().unwrap_or_else(PoisonError::into_inner);
        let abs = match pos {
            SeekFrom::Start(p) => f.seek(SeekFrom::Start(p + self.offset))?,
            SeekFrom::Current(d) => f.seek(SeekFrom::Current(d))?,
            SeekFrom::End(d) => f.seek(SeekFrom::Start((self.len as i64 + d).max(self.offset as i64) as u64))?,
        };
        Ok(abs.saturating_sub(self.offset))
    }
}

impl symphonia::core::io::MediaSource for Src {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len.saturating_sub(self.offset))
    }
}

/// Bytes/s para el prefetch de librespot.
fn rate(f: AudioFileFormat) -> usize {
    use AudioFileFormat::*;
    let kbps = match f {
        OGG_VORBIS_96 | MP3_96 => 96,
        OGG_VORBIS_160 | MP3_160 => 160,
        MP3_256 => 256,
        FLAC_FLAC => 1000,
        FLAC_FLAC_24BIT => 2500,
        _ => 320,
    };
    kbps * 1000 / 8
}

fn formats() -> Vec<AudioFileFormat> {
    use AudioFileFormat::*;
    let q = QUALITY.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let mut v = Vec::new();
    if q != "Vorbis 320" && !spot().flac_denied.load(Ordering::Relaxed) {
        v.extend([FLAC_FLAC_24BIT, FLAC_FLAC]);
    }
    v.extend([OGG_VORBIS_320, MP3_320, OGG_VORBIS_160, MP3_256, MP3_160, OGG_VORBIS_96, MP3_96]);
    v
}

/// Abre una pista o episodio. Si la sesión resulta estar muerta (portátil reanudado, cambio de
/// red: las claves de audio caducan con `Aborted` y el keep-alive tarda hasta ~80 s en
/// marcarla inválida), reconecta una vez y reintenta.
fn open_track(uri: &str) -> Result<Box<dyn Decoder>> {
    match open_track_once(uri, false)? {
        Ok(d) => Ok(d),
        Err(why) => {
            eprintln!("in_spotify: {uri}: {why}; se reconecta la sesión y se reintenta");
            reset_session();
            open_track_once(uri, true)?.map_err(|why| err!("{uri}: {why}"))
        }
    }
}

/// `Ok(Err(motivo))` = la sesión parece muerta (reintentar tras reconectar).
fn open_track_once(uri: &str, retried: bool) -> Result<std::result::Result<Box<dyn Decoder>, String>> {
    let s = session(false)?;
    premium_check(&s)?;
    let sp = spot();
    let su = parse(uri)?;
    // La clave se pide con el id original aunque suene una alternativa (como librespot-playback).
    let episode = matches!(su, SpotifyUri::Episode { .. });
    let track_id = match &su {
        SpotifyUri::Track { id } | SpotifyUri::Episode { id } => *id,
        _ => return Err(err!("{uri}: no es una pista")),
    };
    let item = sp.rt.block_on(net("metadatos", with_retry(|| AudioItem::get_file(&s, su.clone())))).map_err(|e| err!("{uri}: {e}"))?;
    if let Err(why) = &item.availability {
        return Err(err!("{uri}: no disponible en esta cuenta o país ({why})"));
    }
    // Sin ficheros: pista re-enlazada; probar sus alternativas (librespot-playback:
    // find_available_alternative).
    let item = if item.files.is_empty() {
        let alts: Vec<SpotifyUri> = item.alternatives.as_ref().map(|a| a.iter().cloned().collect()).unwrap_or_default();
        let mut found = None;
        for alt in alts {
            if let Ok(a) = sp.rt.block_on(net("alternativa", with_retry(|| AudioItem::get_file(&s, alt.clone()))))
                && a.availability.is_ok()
                && !a.files.is_empty()
            {
                found = Some(a);
                break;
            }
        }
        found.ok_or_else(|| err!("{uri}: no disponible (sin ficheros ni alternativas reproducibles)"))?
    } else {
        item
    };
    let mut info = info_from_item(&item);
    // Fecha/nº de pista y portada: en paralelo, acotadas a 3 s para no retrasar el arranque
    // más que eso (sin ellas se graba igual). La fecha se salta si ya está en la caché
    // (lista desplegada): `AudioItem::get_file` ya pidió el Track una vez.
    let cached = sp.meta.lock().unwrap_or_else(PoisonError::into_inner).get(uri).cloned();
    let need_track = matches!(su, SpotifyUri::Track { .. }) && cached.as_ref().is_none_or(|c| c.date.is_none() && c.track_no.is_none());
    if let Some(c) = cached.as_ref().filter(|_| !need_track) {
        info.date = c.date.clone();
        info.track_no = c.track_no;
        info.disc_no = c.disc_no;
        info.album_artist = c.album_artist.clone();
        info.isrc = c.isrc.clone();
        info.label = c.label.clone();
    }
    let extra = async {
        let tr = async { if need_track { Track::get(&s, &su).await.ok() } else { None } };
        // `covers` viene ordenada por anchura descendente: la mayor ≤ 640 px (≈ 50–150 KB).
        let cv = async {
            let c = item.covers.iter().find(|c| c.width <= 640).or(item.covers.last())?;
            s.spclient().request_url(&c.url).await.ok()
        };
        tokio::join!(tr, cv)
    };
    if let Ok((tr, cv)) = sp.rt.block_on(async { tokio::time::timeout(Duration::from_secs(3), extra).await }) {
        if let Some(t) = tr {
            add_track_fields(&mut info, &t);
        }
        if let Some(b) = cv.filter(|b| !b.is_empty()) {
            info.cover = Some(kinamp_core::Cover { mime: kinamp_core::Cover::sniff(&b).to_string(), data: b.to_vec().into() });
        }
    }
    remember(uri, &info);
    let mut last = String::from("ningún formato disponible");
    // Traza de todo lo intentado (registro de depuración): formatos que ofrece la pista y
    // resultado de cada uno. Sin esto solo quedaba el último error.
    let mut offered: Vec<String> = item.files.keys().map(|f| format!("{f:?}")).collect();
    offered.sort();
    let mut tried: Vec<String> = Vec::new();
    let mut denied = 0usize;
    for fmt in formats() {
        let flac = matches!(fmt, AudioFileFormat::FLAC_FLAC | AudioFileFormat::FLAC_FLAC_24BIT);
        // Se puede haber negado FLAC en este mismo bucle (24 bit): no pedir el otro.
        if flac && sp.flac_denied.load(Ordering::Relaxed) {
            continue;
        }
        let Some(&file_id) = item.files.get(&fmt) else { continue };
        // Episodio sin clave: algunos van sin cifrar; se prueba sin clave en la primera pasada
        // (librespot-playback hace lo mismo) y la cabecera descarta el ruido. Solo si además
        // la cabecera falla y la clave no respondió, se supone sesión muerta.
        let mut key_aborted = false;
        let key = match sp.rt.block_on(s.audio_key().request(track_id, file_id)) {
            Ok(k) => Some(k),
            Err(e) if episode && !flac => {
                key_aborted = e.kind == ErrorKind::Aborted;
                last = format!("clave de audio {fmt:?}: {e}");
                tried.push(format!("{fmt:?}: clave {e} (episodio: se prueba sin cifrar)"));
                None
            }
            // AesKey: la cuenta no tiene derecho a este formato (lo normal con FLAC).
            Err(e) if e.kind == ErrorKind::Unavailable => {
                if flac {
                    sp.flac_denied.store(true, Ordering::Relaxed);
                }
                last = format!("clave de audio {fmt:?} denegada: {e}");
                tried.push(format!("{fmt:?}: clave denegada ({e})"));
                denied += 1;
                continue;
            }
            // Timeout/canal: sesión muerta casi seguro; reconectar una vez.
            Err(e) if e.kind == ErrorKind::Aborted && !retried => {
                tried.push(format!("{fmt:?}: clave sin respuesta ({e})"));
                eprintln!("in_spotify: {uri}: ofrece [{}]; intentos: {}", offered.join(", "), tried.join(" · "));
                return Ok(Err(format!("clave de audio sin respuesta ({e})")));
            }
            // Ya reconectado y la clave sigue sin responder: los demás formatos irían igual
            // (1,5 s cada uno); se corta aquí con la causa real.
            Err(e) if e.kind == ErrorKind::Aborted => {
                last = format!("clave de audio sin respuesta tras reconectar ({e})");
                tried.push(format!("{fmt:?}: clave sin respuesta tras reconectar ({e})"));
                break;
            }
            Err(e) => {
                last = format!("clave de audio {fmt:?}: {e}");
                tried.push(format!("{fmt:?}: clave {e} ({:?})", e.kind));
                continue;
            }
        };
        let (file, ctl, len) = match open_file(&s, file_id, rate(fmt)) {
            Ok(f) => f,
            Err(e) => {
                last = format!("{fmt:?}: {e}");
                tried.push(format!("{fmt:?}: descarga {e}"));
                continue;
            }
        };
        let is_ogg = librespot_metadata::audio::AudioFiles::is_ogg_vorbis(fmt);
        let offset = if is_ogg { OGG_SKIP } else { 0 };
        let mut d = AudioDecrypt::new(key, file);
        let mut magic = [0u8; 4];
        if d.seek(SeekFrom::Start(offset)).and_then(|_| d.read_exact(&mut magic)).is_err() {
            last = format!("lectura {fmt:?}");
            tried.push(format!("{fmt:?}: lectura de la cabecera"));
            continue;
        }
        let ok = if is_ogg { &magic == b"OggS" } else if flac { &magic == b"fLaC" } else { magic[..3] == *b"ID3" || magic[0] == 0xFF };
        if !ok {
            if key.is_none() {
                // Estaba cifrado: la causa real es la clave (ya en `last`).
                if key_aborted && !retried {
                    return Ok(Err(format!("clave de audio sin respuesta y {fmt:?} cifrado")));
                }
                tried.push(format!("{fmt:?}: cifrado sin clave"));
                continue;
            }
            if flac {
                sp.flac_denied.store(true, Ordering::Relaxed);
            }
            last = format!("{fmt:?}: el descifrado no da un fichero válido");
            tried.push(last.clone());
            continue;
        }
        let (ext, codec, kbps) = if is_ogg {
            ("ogg", "Vorbis", Some(rate(fmt) as u32 * 8 / 1000))
        } else if flac {
            ("flac", "FLAC", None)
        } else {
            ("mp3", "MP3", Some(rate(fmt) as u32 * 8 / 1000))
        };
        let src = Src { inner: Mutex::new(d), offset, len, reopen: Reopen { session: s.clone(), file_id, key, rate: rate(fmt) }, reopened: false };
        let mut dec = match SymphoniaDecoder::open_source(Box::new(src), Some(ext), Some(len.saturating_sub(offset)), codec, None) {
            Ok(d) => d,
            Err(e) => {
                last = format!("{fmt:?}: {e}");
                tried.push(format!("{fmt:?}: decodificador {e}"));
                continue;
            }
        };
        ctl.set_stream_mode();
        let di = dec.info_mut();
        info.sample_rate = di.sample_rate;
        info.channels = di.channels;
        info.bits_per_sample = di.bits_per_sample;
        info.codec = format!("Spotify {codec}");
        info.bitrate_kbps = kbps.or(di.bitrate_kbps);
        if info.duration.is_none() {
            info.duration = di.duration;
        }
        *di = info.clone();
        remember(uri, &info);
        if !tried.is_empty() {
            eprintln!("in_spotify: {uri}: suena en {fmt:?} tras: {}", tried.join(" · "));
        }
        return Ok(Ok(Box::new(dec)));
    }
    eprintln!("in_spotify: {uri}: ofrece [{}]; intentos: {}", offered.join(", "), if tried.is_empty() { "ninguno (sin formatos admitidos)".into() } else { tried.join(" · ") });
    // Todas las claves denegadas: no es la pista ni la red, es la cuenta (bloqueo conocido).
    if denied > 0 && denied == tried.len() {
        return Err(err!(
            "{uri}: Spotify deniega la clave de audio a esta cuenta en los {denied} formatos probados. Es el bloqueo conocido de librespot (issue #1649: cuentas nuevas y subcuentas Family/Duo); Kinamp no puede evitarlo. Último error: {last}"
        ));
    }
    Err(err!("{uri}: {last}"))
}

/// Guarda los datos de una pista en la caché sin la carátula (la lleva el decodificador; en
/// la caché, 1000 pistas × 50–150 KB serían 50–150 MB retenidos).
fn remember(uri: &str, info: &TrackInfo) {
    let mut i = info.clone();
    i.cover = None;
    spot().meta.lock().unwrap_or_else(PoisonError::into_inner).insert(uri.to_string(), i);
}

/// Listas del usuario en el orden de Spotify, con su carpeta en `region` (la ventana Radio la
/// muestra tras el nombre). Una petición si el rootlist trae nombres y longitudes; si no, una
/// más por lista. Se guardan [`LISTS_TTL`].
fn user_lists() -> Result<Vec<DirEntry>> {
    let sp = spot();
    if let Some((t, v)) = sp.lists.lock().unwrap_or_else(PoisonError::into_inner).as_ref()
        && t.elapsed() < LISTS_TTL
    {
        return Ok(v.clone());
    }
    let s = session(true)?;
    let root = sp.rt.block_on(rootlist_all(&s)).map_err(|e| err!("{e}"))?;
    let lists = rootlist_playlists(&root);
    let entry = |url: String, folder: String, name: String, n: i32| DirEntry { name, url, region: folder, codec: "Lista".into(), votes: n.max(0) as u32, tags: format!("{n} pistas"), ..Default::default() };
    let mut v: Vec<(usize, DirEntry)> = Vec::new();
    let mut todo = Vec::new();
    for (i, (u, folder, meta)) in lists.into_iter().enumerate() {
        let url = u.to_uri().unwrap_or_default();
        match meta {
            Some((name, n)) => v.push((i, entry(url, folder, name, n))),
            None => todo.push((i, u, url, folder)),
        }
    }
    if !todo.is_empty() {
        let got = sp.rt.block_on(async {
            let sem = Arc::new(tokio::sync::Semaphore::new(META_PAR));
            let mut set = tokio::task::JoinSet::new();
            for (i, u, url, folder) in todo {
                let (s, sem) = (s.clone(), sem.clone());
                set.spawn(async move {
                    let _p = sem.acquire_owned().await;
                    (i, url, folder, playlist_msg(&s, &u).await)
                });
            }
            let mut out = Vec::new();
            while let Some(r) = set.join_next().await {
                match r {
                    Ok((i, url, folder, Ok(m))) => out.push((i, entry(url, folder, m.attributes.name().to_string(), m.length()))),
                    Ok((_, url, _, Err(e))) => eprintln!("in_spotify: lista {url}: {e}"),
                    Err(e) => eprintln!("in_spotify: tarea de lista: {e}"),
                }
            }
            out
        });
        v.extend(got);
    }
    v.sort_by_key(|(i, _)| *i);
    let v: Vec<DirEntry> = v.into_iter().map(|(_, e)| e).collect();
    *sp.lists.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), v.clone()));
    Ok(v)
}

// ------------------------------------------------------------------ plugin

fn settings_list() -> Vec<SettingDef> {
    let mut v = vec![
        SettingDef {
            key: "quality",
            label: "Calidad",
            help: "Automática: FLAC si la cuenta lo ofrece y Spotify concede la clave; si no, Vorbis 320 kbit/s.",
            kind: SettingKind::Choice(vec!["Automática (FLAC si hay)".into(), "Vorbis 320".into()]),
            default: "Automática (FLAC si hay)".into(),
        },
    ];
    let (ses, acc, auth) = session_info();
    let has = ses != "Sin sesión";
    v.push(SettingDef { key: "session", label: "Sesión", help: "Estado de la sesión de Spotify en este equipo (se actualiza al abrir este diálogo).", kind: SettingKind::Info, default: ses });
    v.push(SettingDef { key: "account", label: "Cuenta", help: "Tipo de cuenta (librespot necesita Premium) y país que informa Spotify.", kind: SettingKind::Info, default: acc });
    v.push(SettingDef { key: "authorized", label: "Autorización", help: "Fecha de las credenciales guardadas (se renuevan en cada conexión), con su desfase respecto a UTC.", kind: SettingKind::Info, default: auth });
    if has {
        v.push(SettingDef {
            key: "logout_now",
            label: "Cerrar sesión",
            help: "Desconecta y borra las credenciales guardadas; la próxima vez se pedirá iniciar sesión en el navegador.",
            kind: SettingKind::Action { button: "Cerrar sesión" },
            default: String::new(),
        });
    }
    v
}

fn apply_config(key: &str, value: &str) {
    match key {
        "kinamp.config_dir" => *CONFIG_DIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(PathBuf::from(value)),
        "quality" => *QUALITY.lock().unwrap_or_else(PoisonError::into_inner) = value.to_string(),
        // «logout» (casilla de versiones anteriores) se guardaba y se reaplicaba al
        // arrancar, borrando la sesión en cada inicio: ya no hace nada.
        "logout_now" if value == "run" => {
            // Bajo el candado de inicio de sesión: un `connect` en curso volvería a guardar las
            // credenciales y publicar la sesión después de borrarlas.
            let _g = lock_within(&spot().login, LOGIN_WAIT);
            let _ = std::fs::remove_file(cache_dir().join("credentials.json"));
            if let Some(s) = spot().session.lock().unwrap_or_else(PoisonError::into_inner).take() {
                s.shutdown();
            }
            if let Some(sp) = SPOT.get() {
                *sp.connected_at.lock().unwrap_or_else(PoisonError::into_inner) = None;
                *sp.lists.lock().unwrap_or_else(PoisonError::into_inner) = None;
            }
        }
        _ => {}
    }
}

pub struct SpotifyInput;

impl InputPlugin for SpotifyInput {
    fn id(&self) -> &'static str {
        "in_spotify"
    }
    fn name(&self) -> &'static str {
        "Spotify (librespot)"
    }
    fn description(&self) -> &'static str {
        "Pistas, listas y álbumes de Spotify con una cuenta Premium (librespot 0.8, MIT; cliente no oficial: va contra los términos de Spotify). El audio pasa por el motor y el DSP de Kinamp. Inicio de sesión: RadioCast → Spotify (navegador, una vez)."
    }
    fn settings(&self) -> Vec<SettingDef> {
        quiet("settings", Vec::new(), settings_list)
    }
    fn configure(&self, key: &str, value: &str) {
        quiet("configure", (), || apply_config(key, value))
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }
    fn probe(&self, path: &Path, _header: &[u8]) -> u8 {
        quiet("probe", 0, || {
            // Por encima de in_http (90) para los enlaces de open.spotify.com.
            match normalize(&path.to_string_lossy()) {
                Some(u) if matches!(kind_of(&u), "track" | "episode" | "playlist" | "album") => 200,
                _ => 0,
            }
        })
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let uri = normalize(&path.to_string_lossy()).ok_or_else(|| err!("no es una URI de Spotify"))?;
        match kind_of(&uri) {
            "track" | "episode" => guarded("open", || open_track(&uri)),
            _ => Err(err!("{uri}: las listas y álbumes se despliegan al añadirlos")),
        }
    }
    fn read_info(&self, path: &Path, _cfg: &InputConfig) -> Result<TrackInfo> {
        let uri = normalize(&path.to_string_lossy()).ok_or_else(|| err!("no es una URI de Spotify"))?;
        if let Some(i) = spot().meta.lock().unwrap_or_else(PoisonError::into_inner).get(&uri) {
            return Ok(i.clone());
        }
        guarded("read_info", || {
            let s = session(false)?;
            fetch_tracks(&s, &[parse(&uri)?]);
            Ok(())
        })?;
        spot().meta.lock().unwrap_or_else(PoisonError::into_inner).get(&uri).cloned().ok_or_else(|| err!("{uri}: sin metadatos"))
    }
    fn details(&self, path: &Path) -> Option<Result<TrackInfo>> {
        let uri = normalize(&path.to_string_lossy()).filter(|u| matches!(kind_of(u), "track" | "episode"))?;
        Some(guarded("details", || track_details(&uri)))
    }
    fn artist(&self, path: &Path) -> Option<Result<ArtistInfo>> {
        let uri = normalize(&path.to_string_lossy()).filter(|u| kind_of(u) == "track")?;
        Some(guarded("artist", || artist_details(&uri)))
    }
    fn find(&self, title: &str, artist: &str, limit: usize) -> Option<Result<Vec<(String, TrackInfo)>>> {
        let q = search_uri(&format!("{title} {artist}"))?;
        Some(guarded("find", || find_tracks(&q, limit)))
    }
    fn has_directory(&self) -> bool {
        true
    }
    /// Listas del usuario (rootlist), filtradas por `query` en el nombre.
    fn search(&self, query: &str, limit: usize) -> Option<Result<Vec<DirEntry>>> {
        Some(guarded("search", || {
            let q = query.trim().to_lowercase();
            Ok(user_lists()?.into_iter().filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q) || e.region.to_lowercase().contains(&q)).take(limit).collect())
        }))
    }
    fn expands(&self, path: &Path) -> bool {
        quiet("expands", false, || {
            normalize(&path.to_string_lossy()).is_some_and(|u| matches!(kind_of(&u), "playlist" | "album"))
        })
    }
    fn expand(&self, path: &Path) -> Option<Result<Vec<DirEntry>>> {
        if let Some(q) = path.to_str().and_then(|p| p.strip_prefix("spotify:albums:")) {
            return Some(guarded("expand", || find_albums(q)));
        }
        let uri = normalize(&path.to_string_lossy())?;
        Some(guarded("expand", || {
            let s = session(false)?;
            let sp = spot();
            let su = parse(&uri)?;
            let tracks: Vec<SpotifyUri> = match kind_of(&uri) {
                "playlist" => {
                    let m = sp.rt.block_on(playlist_msg(&s, &su)).map_err(|e| err!("{uri}: {e}"))?;
                    let all = item_uris(&m, &uri);
                    if m.length() as usize != all.len() {
                        eprintln!("in_spotify: {uri}: la lista dice {} pistas y llegan {}", m.length(), all.len());
                    }
                    let local = all.iter().filter(|u| matches!(u, SpotifyUri::Local { .. })).count();
                    if local > 0 {
                        eprintln!("in_spotify: {uri}: {local} ficheros locales de Spotify omitidos (solo existen en el equipo que los subió)");
                    }
                    all.into_iter().filter(|u| matches!(u, SpotifyUri::Track { .. } | SpotifyUri::Episode { .. })).collect()
                }
                "album" => {
                    let a = sp.rt.block_on(net("álbum", with_retry(|| Album::get(&s, &su)))).map_err(|e| err!("{uri}: {e}"))?;
                    a.tracks().cloned().collect()
                }
                _ => vec![su],
            };
            Ok(fetch_tracks(&s, &tracks))
        }))
    }
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    // `url_scheme` se usa para que el host trate `spotify:` como URL (no como fichero).
    debug_assert!(url_scheme(Path::new("spotify:track:x123456789")).is_some());
    Arc::new(SpotifyInput)
}

kinamp_core::export_plugins!(input: plugin());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_address() {
        assert_eq!(search_uri(" Canción  de/mar ").as_deref(), Some("spotify:search:Canci%C3%B3n+de%2Fmar"));
        assert_eq!(search_uri("  "), None);
    }

    #[test]
    fn artist_text_and_years() {
        assert_eq!(plain_text("<a href=\"spotify:x\">Uno</a> &amp; dos&#39;s\n"), "Uno & dos's");
        assert_eq!(years(&[ActivityPeriod::Timespan { start_year: 1985, end_year: Some(1993) }]), "1985–1993");
        assert_eq!(years(&[ActivityPeriod::Timespan { start_year: 2004, end_year: None }]), "2004–");
        assert_eq!(years(&[]), "");
        assert_eq!(pick_image(&[1000, 300, 640, 64], |w| *w), Some(&640));
        assert_eq!(pick_image(&[1000], |w| *w), Some(&1000));
    }

    #[test]
    fn normalize_uris_and_links() {
        let id = "4uLU6hMCjMI75M1A2tKUQC";
        assert_eq!(normalize(&format!("spotify:track:{id}")).as_deref(), Some(&*format!("spotify:track:{id}")));
        assert_eq!(normalize(&format!("SPOTIFY:Playlist:{id}")).as_deref(), Some(&*format!("spotify:playlist:{id}")));
        assert_eq!(normalize(&format!("spotify:user:alguien:playlist:{id}")).as_deref(), Some(&*format!("spotify:playlist:{id}")));
        assert_eq!(normalize(&format!("https://open.spotify.com/track/{id}?si=abc")).as_deref(), Some(&*format!("spotify:track:{id}")));
        assert_eq!(normalize(&format!("https://open.spotify.com/intl-es/album/{id}")).as_deref(), Some(&*format!("spotify:album:{id}")));
        assert_eq!(normalize("https://open.spotify.com/track/corto"), None);
        assert_eq!(normalize("https://example.com/track/4uLU6hMCjMI75M1A2tKUQC"), None);
        assert_eq!(normalize("C:\\musica\\tema.mp3"), None);
    }

    #[test]
    fn probe_and_expands() {
        let p = SpotifyInput;
        let id = "4uLU6hMCjMI75M1A2tKUQC";
        assert_eq!(p.probe(Path::new(&format!("https://open.spotify.com/track/{id}")), &[]), 200);
        assert_eq!(p.probe(Path::new("https://radio.example/stream.mp3"), &[]), 0);
        assert!(p.expands(Path::new(&format!("spotify:playlist:{id}"))));
        assert!(p.expands(Path::new(&format!("https://open.spotify.com/album/{id}"))));
        assert!(!p.expands(Path::new(&format!("spotify:track:{id}"))));
        assert!(kinamp_core::is_url(Path::new(&format!("spotify:track:{id}"))));
    }

    #[test]
    fn no_session_gives_clear_error() {
        let dir = std::env::temp_dir().join(format!("kinamp_spotify_test_{}", std::process::id()));
        SpotifyInput.configure("kinamp.config_dir", &dir.to_string_lossy());
        let e = match session(false) {
            Ok(_) => panic!("no debería haber sesión"),
            Err(e) => e.to_string(),
        };
        assert!(e.contains("Inicie sesión"), "{e}");
        // Diálogo «Configurar»: sin sesión no hay botón de cerrar sesión.
        let keys = |v: Vec<SettingDef>| v.iter().map(|d| d.key).collect::<Vec<_>>();
        let _ = std::fs::remove_dir_all(cache_dir());
        assert_eq!(session_info().0, "Sin sesión");
        assert!(!cache_dir().exists(), "consultar el estado no debe crear carpetas");
        assert!(!keys(SpotifyInput.settings()).contains(&"logout_now"));
        // Con credenciales guardadas: usuario, fecha y botón.
        let cache = Cache::new(Some(&cache_dir()), None, None, None).unwrap();
        cache.save_credentials(&Credentials::with_password("usuario_prueba", "x"));
        let (ses, _, auth) = session_info();
        assert!(ses.contains("usuario_prueba"), "{ses}");
        assert!(auth.starts_with("credenciales guardadas el ") && auth.contains(":"), "{auth}");
        println!("{ses} | {auth}");
        assert!(keys(SpotifyInput.settings()).contains(&"logout_now"));
        // La casilla antigua guardada («logout = true») ya no borra nada al arrancar.
        SpotifyInput.configure("logout", "true");
        assert!(session_info().0.contains("usuario_prueba"));
        SpotifyInput.configure("logout_now", "run");
        assert_eq!(session_info().0, "Sin sesión");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// QA 05-12: tras el OAuth, `Session::new` sin runtime → panic y cierre de Kinamp.
    #[test]
    fn session_new_needs_runtime_context() {
        let sin = std::panic::catch_unwind(|| Session::new(SessionConfig::default(), None));
        assert!(sin.is_err(), "sin contexto de tokio debe fallar (causa del crash)");
        let _rt = spot().rt.enter();
        let _s = Session::new(SessionConfig::default(), None);
    }

    #[test]
    fn non_ascii_paths_do_not_panic() {
        // Byte 8 dentro de la «ñ»: antes, panic en `s[..8]` (cierre de Kinamp).
        for p in ["D:/España/tema.mp3", "/media/ñu/a.mp3", "C:/Música/ñ.flac", "ñññññ"] {
            assert_eq!(normalize(p), None, "{p}");
            assert_eq!(SpotifyInput.probe(Path::new(p), &[]), 0);
            assert!(!SpotifyInput.expands(Path::new(p)));
            assert_eq!(kinamp_core::url_scheme(Path::new(p)), None);
        }
        assert_eq!(normalize("SPOTIFY:track:4uLU6hMCjMI75M1A2tKUQC").as_deref(), Some("spotify:track:4uLU6hMCjMI75M1A2tKUQC"));
    }

    #[test]
    fn only_bad_credentials_delete_the_session() {
        use librespot_core::AuthenticationError as A;
        use librespot_protocol::keyexchange::ErrorCode as C;
        assert!(bad_credentials(&LsError::from(A::LoginFailed(C::BadCredentials))));
        for c in [C::TryAnotherAP, C::TravelRestriction, C::PremiumAccountRequired] {
            let e = LsError::from(A::LoginFailed(c));
            assert_eq!(e.kind, ErrorKind::PermissionDenied, "mismo ErrorKind: por eso no basta con mirar `kind`");
            assert!(!bad_credentials(&e));
        }
        assert!(!bad_credentials(&LsError::unavailable("red")));
    }

    #[test]
    fn lock_within_gives_up() {
        let m = Mutex::new(());
        let g = m.lock().unwrap();
        let t = Instant::now();
        assert!(lock_within(&m, Duration::from_millis(200)).is_none());
        assert!(t.elapsed() >= Duration::from_millis(200) && t.elapsed() < Duration::from_millis(600), "{:?}", t.elapsed());
        drop(g);
        assert!(lock_within(&m, Duration::ZERO).is_some());
    }

    #[test]
    fn retry_waits_for_rate_limiter() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().start_paused(true).build().unwrap();
        let n = std::cell::Cell::new(0);
        let r = rt.block_on(with_retry(|| {
            n.set(n.get() + 1);
            let k = n.get();
            async move { if k < 3 { Err(LsError::resource_exhausted("rate limited")) } else { Ok(k) } }
        }));
        assert_eq!(r.unwrap(), 3);
        // Otros errores no se reintentan.
        n.set(0);
        let r: std::result::Result<(), _> = rt.block_on(with_retry(|| {
            n.set(n.get() + 1);
            async { Err(LsError::unavailable("x")) }
        }));
        assert!(r.is_err());
        assert_eq!(n.get(), 1);
    }

    #[test]
    fn panic_becomes_error() {
        let r: Result<()> = guarded("prueba", || panic!("boom"));
        assert!(r.unwrap_err().to_string().contains("boom"));
    }

    /// Rootlist como el del QA: carpetas y meta_items con revisión de 24 bytes (contador de
    /// 4 + SHA-1 de 20). La conversión de librespot falla entera («ID cannot be parsed»,
    /// `SpotifyId::try_from` exige 16 bytes); la nuestra lee las listas y sus carpetas.
    #[test]
    fn rootlist_with_folders_and_long_revisions() {
        use librespot_protocol::playlist4_external::{Item, MetaItem};
        let mut m = ListMsg::new();
        let c = m.contents.mut_or_insert_default();
        c.set_pos(0); // campos `required` del proto2 (el servidor siempre los manda)
        c.set_truncated(false);
        for u in [
            "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
            "spotify:start-group:7a1b2c3d4e5f6071:Rock+%26+Pop",
            "spotify:start-group:0011223344556677:A%C3%B1os+80",
            "spotify:playlist:37i9dQZF1DX4UtSsGT1Sbe",
            "spotify:end-group:0011223344556677",
            "spotify:playlist:37i9dQZF1DWXRqgorJj26U",
            "spotify:end-group:7a1b2c3d4e5f6071",
            "spotify:playlist:37i9dQZF1DX0XUsuxWHRQd",
        ] {
            let mut it = Item::new();
            it.set_uri(u.into());
            c.items.push(it);
        }
        let mut mi = MetaItem::new();
        mi.set_revision(vec![7u8; 24]);
        c.meta_items.push(mi);
        let bytes = m.write_to_bytes().unwrap();

        let lib = librespot_metadata::playlist::list::SelectedListContent::try_from(&ListMsg::parse_from_bytes(&bytes).unwrap());
        assert!(lib.unwrap_err().to_string().contains("ID cannot be parsed"), "librespot ya no falla: revisar si sobra list_msg");

        // meta_items no alineados (1 frente a 8 entradas): sin nombre, se pedirían aparte.
        let rl = rootlist_playlists(&list_msg(&bytes).unwrap());
        assert!(rl.iter().all(|(_, _, m)| m.is_none()));
        let got: Vec<(String, String)> = rl.into_iter().map(|(u, f, _)| (u.to_uri().unwrap(), f)).collect();
        assert_eq!(
            got,
            [
                ("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M", ""),
                ("spotify:playlist:37i9dQZF1DX4UtSsGT1Sbe", "Rock & Pop › Años 80"),
                ("spotify:playlist:37i9dQZF1DWXRqgorJj26U", "Rock & Pop"),
                ("spotify:playlist:37i9dQZF1DX0XUsuxWHRQd", ""),
            ]
            .map(|(a, b)| (a.to_string(), b.to_string()))
        );
        assert_eq!(form_decode("50%+%zz%4"), "50% %zz%4");
        // Alineados 1:1: nombre y nº de pistas del propio rootlist (sin peticiones extra).
        let mut m2 = list_msg(&bytes).unwrap();
        let c2 = m2.contents.mut_or_insert_default();
        c2.meta_items.clear();
        for k in 0..c2.items.len() {
            let mut mi = MetaItem::new();
            mi.attributes.mut_or_insert_default().set_name(format!("L{k}"));
            mi.set_length(k as i32 * 10);
            c2.meta_items.push(mi);
        }
        let rl: Vec<(String, Option<(String, i32)>)> = rootlist_playlists(&m2).into_iter().map(|(_, f, m)| (f, m)).collect();
        assert_eq!(rl[1], ("Rock & Pop › Años 80".to_string(), Some(("L3".to_string(), 30))));
        assert_eq!(rl.len(), 4);
        assert_eq!(form_decode("%C3%B1%"), "ñ%");
    }
}
