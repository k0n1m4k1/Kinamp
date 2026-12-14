//! Catálogo de emisoras en JSON, en dos capas:
//!
//! - **Distribución**: `data/emisoras/*.json` junto al ejecutable, un fichero por país
//!   (`ES.json`…). Se sustituyen al actualizar Kinamp; no se editan.
//! - **Usuario**: `<config>/emisoras.json`. Mismo formato. Cada entrada se identifica por
//!   `url` y puede:
//!   - añadir una emisora (con `name`);
//!   - corregir campos de una de la distribución (solo los que ponga);
//!   - ocultarla (`"hidden": true`);
//!   - o guardar solo su última comprobación (`check`), que es lo que escribe «Comprobar».
//!
//! Se relee cuando cambia la fecha de modificación de cualquiera de los dos ficheros: editar
//! a mano tiene efecto sin reiniciar.
//!
//! Formato:
//! ```json
//! { "format": 1, "source": "…", "generated": "2026-12-05T14:00:00Z",
//!   "stations": [ { "name": "…", "url": "https://…", "codec": "MP3", "bitrate": 128,
//!                   "genre": "Pop", "country": "ES", "community": "Cataluña",
//!                   "province": "Barcelona", "city": "Barcelona", "clicks": 412,
//!                   "check": { "status": "ok", "ms": 412, "at": "2026-12-05T13:45:09Z" } } ] }
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

pub const FILE: &str = "emisoras.json";
/// Subcarpeta de `data/` con el catálogo de la distribución (un JSON por país).
pub const DIST_DIR: &str = "emisoras";
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Offline,
    #[default]
    Unknown,
}

/// Última comprobación de una URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Check {
    pub status: CheckStatus,
    /// Latencia hasta cabeceras/primer audio (ms), si se midió.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u32>,
    /// ISO 8601 UTC («2026-12-05T13:45:09Z»).
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Entry {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub community: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub province: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    /// Popularidad: clics de las últimas 24 h en Radio Browser (`clickcount`) al importar.
    /// Orden del catálogo (descendente) y columna «Popularidad» de la ventana Radio.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clicks: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    /// URLs alternativas de la misma emisora (otros servidores o espejos, de otra fuente o
    /// del mismo directorio con otro nombre/idioma): si `url` falla, se prueban en orden.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub alt: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub format: u32,
    pub source: String,
    pub generated: String,
    pub stations: Vec<Entry>,
}

impl Default for Catalog {
    fn default() -> Self {
        Catalog { format: FORMAT, source: String::new(), generated: String::new(), stations: Vec::new() }
    }
}

/// Clave de una URL para detectar la misma emisora: host en minúsculas sin esquema http/https
/// ni puerto por defecto (80/443), espejos de zeno.fm (`stream-159.`, `node-21.`) como
/// `stream.zeno.fm`, sin fragmento, sin barras finales ni el `/;` (o `/;stream.mp3`) de los
/// SHOUTcast v1. El resto (ruta y query) tal cual. La misma regla está en
/// `tools/radio_es/build.py` (`url_key`): cambiar las dos a la vez.
pub fn url_key(u: &str) -> String {
    let u = u.trim();
    let u = u.split('#').next().unwrap_or(u);
    let Some(i) = u.find("://") else { return u.trim_end_matches('/').to_string() };
    let scheme = u[..i].to_ascii_lowercase();
    let after = &u[i + 3..];
    let host_end = after.find(['/', '?']).unwrap_or(after.len());
    let mut host = after[..host_end].to_ascii_lowercase();
    let rest = &after[host_end..];
    let scheme = match scheme.as_str() {
        "http" | "https" => {
            for p in [":80", ":443"] {
                if let Some(h) = host.strip_suffix(p) {
                    host = h.to_string();
                }
            }
            ""
        }
        s => s,
    };
    if let Some(h) = host.strip_suffix(".zeno.fm")
        && (h.starts_with("stream-") || h.starts_with("node-"))
        && h.split_once('-').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        host = "stream.zeno.fm".into();
    }
    let (path, query) = match rest.find('?') {
        Some(q) => (&rest[..q], &rest[q..]),
        None => (rest, ""),
    };
    let mut path = path.trim_end_matches('/');
    for tail in ["/;stream.mp3", "/;"] {
        if let Some(p) = path.strip_suffix(tail) {
            path = p.trim_end_matches('/');
        }
    }
    format!("{scheme}//{host}{path}{query}")
}

impl Entry {
    /// Copia en `self` los campos presentes en `o` (capa de usuario sobre distribución).
    fn overlay(&mut self, o: &Entry) {
        macro_rules! take {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        take!(name, codec, bitrate, genre, country, community, province, city, clicks);
        if !o.alt.is_empty() {
            self.alt = o.alt.clone();
        }
        if o.hidden {
            self.hidden = true;
        }
        // La comprobación más reciente gana (ISO 8601 UTC se ordena como texto).
        if let Some(c) = &o.check
            && self.check.as_ref().is_none_or(|s| c.at >= s.at)
        {
            self.check = Some(c.clone());
        }
    }
}

/// Distribución + usuario. Quedan las emisoras con nombre y no ocultas; el orden es el de
/// la distribución seguido de las añadidas por el usuario.
pub fn merge(dist: &Catalog, user: &Catalog) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(dist.stations.len() + user.stations.len());
    let mut idx: HashMap<String, usize> = HashMap::new();
    for e in dist.stations.iter().chain(&user.stations) {
        let k = url_key(&e.url);
        if k.is_empty() {
            continue;
        }
        // Una entrada del usuario con una URL alternativa corrige esa emisora.
        match idx.get(&k) {
            Some(&i) => out[i].overlay(e),
            None => {
                for a in &e.alt {
                    idx.entry(url_key(a)).or_insert(out.len());
                }
                idx.insert(k, out.len());
                out.push(e.clone());
            }
        }
    }
    out.retain(|e| !e.hidden && e.name.as_deref().is_some_and(|n| !n.trim().is_empty()));
    out
}

/// Todas las comprobaciones (distribución y usuario) por clave de URL, incluidas las de
/// URLs que no son del catálogo (favoritos).
pub fn checks(dist: &Catalog, user: &Catalog) -> HashMap<String, Check> {
    let mut m: HashMap<String, Check> = HashMap::new();
    for e in dist.stations.iter().chain(&user.stations) {
        if let Some(c) = &e.check {
            let k = url_key(&e.url);
            if m.get(&k).is_none_or(|old| c.at >= old.at) {
                m.insert(k, c.clone());
            }
        }
    }
    m
}

pub fn load(path: &Path) -> Result<Catalog, String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&t).map_err(|e| format!("{}: JSON no válido: {e}", path.display()))
}

/// Guarda (escritura atómica: temporal + renombrado) con sangría legible.
pub fn save(path: &Path, c: &Catalog) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    let txt = serde_json::to_string_pretty(c).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, txt + "\n").map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Registra comprobaciones en el fichero del usuario (lee lo último del disco, actualiza o
/// añade la entrada de cada URL y guarda). No toca el resto de campos que haya editado.
/// Si el fichero existe pero no se puede leer como JSON no se sobrescribe.
pub fn record_checks(user_path: &Path, results: &[(String, Check)]) -> Result<(), String> {
    let mut c = match load(user_path) {
        Ok(c) => c,
        Err(_) if !user_path.exists() => Catalog { source: "usuario".into(), ..Default::default() },
        Err(e) => return Err(format!("{e} (no se guardan las comprobaciones para no perder sus cambios)")),
    };
    let mut idx: HashMap<String, usize> = c.stations.iter().enumerate().map(|(i, e)| (url_key(&e.url), i)).collect();
    for (url, chk) in results {
        let k = url_key(url);
        match idx.get(&k) {
            Some(&i) => c.stations[i].check = Some(chk.clone()),
            None => {
                idx.insert(k, c.stations.len());
                c.stations.push(Entry { url: url.clone(), check: Some(chk.clone()), ..Default::default() });
            }
        }
    }
    save(user_path, &c)
}

// ------------------------------------------------------------------ ubicaciones

/// Carpeta de la distribución con un JSON por país (`ES.json`, `FR.json`…): `data/emisoras/`
/// junto al ejecutable; en desarrollo (`target/<perfil>/`), el `data/` de la raíz del
/// repositorio (hasta 4 niveles arriba). `KINAMP_DATA_DIR` fija `data/` explícitamente.
pub fn dist_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("KINAMP_DATA_DIR") {
        return Some(PathBuf::from(d).join(DIST_DIR));
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).take(4).map(|d| d.join("data").join(DIST_DIR)).find(|p| p.is_dir())
}

/// `*.json` de `dir`, en orden alfabético (el orden de las emisoras es estable).
pub fn dist_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))).collect())
        .unwrap_or_default();
    v.sort();
    v
}

pub fn user_path(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE)
}

/// Catálogo combinado con los textos de búsqueda ya normalizados (una vez por carga, no
/// por búsqueda: con decenas de miles de emisoras es lo que cuesta).
#[derive(Default)]
pub struct Index {
    pub entries: Vec<Entry>,
    /// [`fold`] de nombre y género.
    pub key: Vec<String>,
    /// [`fold`] de comunidad/región, provincia y ciudad.
    pub place: Vec<String>,
    /// Código de país en mayúsculas («ES»); vacío si no consta.
    pub country: Vec<String>,
    /// [`url_key`] de la URL principal y de las alternativas → posición en `entries`.
    pub by_url: HashMap<String, usize>,
}

impl Index {
    /// Ordena por `clicks` descendente (orden estable: sin clics, el de entrada) para que
    /// una búsqueda con tope devuelva las más escuchadas de todos los países, no las de los
    /// primeros ficheros por orden alfabético.
    pub fn build(mut entries: Vec<Entry>) -> Index {
        entries.sort_by_key(|e| std::cmp::Reverse(e.clicks.unwrap_or(0)));
        let s = |o: &Option<String>| o.clone().unwrap_or_default();
        let key = entries.iter().map(|e| fold(&format!("{} {}", s(&e.name), s(&e.genre)))).collect();
        let place = entries.iter().map(|e| fold(&format!("{} {} {}", s(&e.community), s(&e.province), s(&e.city)))).collect();
        let country = entries.iter().map(|e| s(&e.country).to_ascii_uppercase()).collect();
        let mut by_url = HashMap::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            for u in std::iter::once(&e.url).chain(&e.alt) {
                by_url.entry(url_key(u)).or_insert(i);
            }
        }
        Index { entries, key, place, country, by_url }
    }

    /// Otras URLs de la emisora de `url` (principal y alternativas, sin `url`), en orden.
    pub fn alternates(&self, url: &str) -> Vec<String> {
        let k = url_key(url);
        let Some(&i) = self.by_url.get(&k) else { return Vec::new() };
        let e = &self.entries[i];
        std::iter::once(&e.url).chain(&e.alt).filter(|u| url_key(u) != k).cloned().collect()
    }
}

type Stamp = (Vec<(PathBuf, Option<SystemTime>)>, Option<SystemTime>);

/// Catálogo combinado y comprobaciones, releído si cambia algún fichero (fecha de
/// modificación o ficheros añadidos/quitados). Se carga en la primera consulta: quien lo
/// use debe hacerlo al abrir el directorio de emisoras, no al arrancar.
pub struct Live {
    state: Mutex<LiveState>,
}

#[derive(Default)]
struct LiveState {
    stamp: Option<Stamp>,
    index: Arc<Index>,
    checks: Arc<HashMap<String, Check>>,
    error: Option<String>,
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok().and_then(|m| m.modified().ok())
}

impl Live {
    pub fn get() -> &'static Live {
        static L: OnceLock<Live> = OnceLock::new();
        L.get_or_init(|| Live { state: Mutex::new(LiveState::default()) })
    }

    /// (índice, comprobaciones por [`url_key`], error) al día con los ficheros.
    pub fn snapshot(&self, user: Option<&Path>) -> (Arc<Index>, Arc<HashMap<String, Check>>, Option<String>) {
        let files = dist_dir().map(|d| dist_files(&d)).unwrap_or_default();
        let stamp: Stamp = (files.iter().map(|p| (p.clone(), mtime(p))).collect(), user.and_then(mtime));
        let mut s = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.stamp.as_ref() != Some(&stamp) {
            let mut errs = Vec::new();
            let mut dist = Catalog::default();
            for p in &files {
                match load(p) {
                    Ok(c) => dist.stations.extend(c.stations),
                    Err(e) => errs.push(e),
                }
            }
            let u = match user {
                Some(p) if p.exists() => load(p).unwrap_or_else(|e| {
                    errs.push(e);
                    Catalog::default()
                }),
                _ => Catalog::default(),
            };
            s.index = Arc::new(Index::build(merge(&dist, &u)));
            s.checks = Arc::new(checks(&dist, &u));
            s.error = (!errs.is_empty()).then(|| errs.join("; "));
            s.stamp = Some(stamp);
        }
        (s.index.clone(), s.checks.clone(), s.error.clone())
    }
}

// ------------------------------------------------------------------ fechas

/// Días desde 1970-01-01 → (año, mes, día), calendario gregoriano proléptico
/// (algoritmo «civil_from_days» de H. Hinnant; exacto para todo i64 razonable).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Segundos Unix → «AAAA-MM-DDTHH:MM:SSZ» (UTC).
pub fn iso_utc(secs: u64) -> String {
    let s = secs as i64;
    let (y, m, d) = civil_from_days(s.div_euclid(86_400));
    let t = s.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", t / 3600, t / 60 % 60, t % 60)
}

/// «AAAA-MM-DDTHH:MM:SS[Z]» → segundos Unix (UTC). `None` si no tiene ese formato.
pub fn parse_iso_utc(s: &str) -> Option<u64> {
    let s = s.trim().trim_end_matches('Z');
    let (date, time) = s.split_once('T').unwrap_or((s, "00:00:00"));
    let mut dp = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (dp.next()??, dp.next()?? as u32, dp.next()?? as u32);
    let mut tp = time.split(':').map(|x| x.split('.').next().unwrap_or(x).parse::<i64>().ok());
    let (hh, mm, ss) = (tp.next()??, tp.next().flatten().unwrap_or(0), tp.next().flatten().unwrap_or(0));
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(0..24).contains(&hh) || !(0..60).contains(&mm) || !(0..61).contains(&ss) {
        return None;
    }
    let t = days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss;
    u64::try_from(t).ok()
}

pub fn now_unix() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Minúsculas sin tildes (á→a, ñ→n, ç→c, l·l→ll…): «Cataluña» = «cataluna».
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| *c != '·')
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(url: &str, name: Option<&str>) -> Entry {
        Entry { url: url.into(), name: name.map(Into::into), ..Default::default() }
    }

    #[test]
    fn dates_roundtrip() {
        // Valores de referencia: 0 = 1970-01-01; 951_782_400 = 2000-02-29 (bisiesto de 400).
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_utc(1_796_477_109), "2026-12-05T13:25:09Z");
        for t in [0u64, 59, 86_399, 951_782_400, 1_796_484_309, 4_102_444_800] {
            assert_eq!(parse_iso_utc(&iso_utc(t)), Some(t), "{t}");
        }
        assert_eq!(parse_iso_utc("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso_utc("basura"), None);
    }

    #[test]
    fn url_keys() {
        assert_eq!(url_key("HTTPS://Stream.EXAMPLE.com:8000/Live/"), "//stream.example.com:8000/Live");
        assert_eq!(url_key("http://a.b/x#frag"), "//a.b/x");
        // Mismo stream: http/https, puerto por defecto, espejos de zeno, «/;» de SHOUTcast v1.
        assert_eq!(url_key("http://a.b:80/x"), url_key("https://a.b/x/"));
        assert_eq!(url_key("https://a.b:443"), url_key("http://A.B/"));
        assert_eq!(url_key("https://stream-159.zeno.fm/fh1dewq8pxduv"), url_key("https://stream.zeno.fm/fh1dewq8pxduv"));
        assert_eq!(url_key("https://node-21.zeno.fm/3xnvz"), url_key("https://stream.zeno.fm/3xnvz"));
        assert_eq!(url_key("http://radiolom.es:8800/;stream.mp3"), url_key("http://radiolom.es:8800"));
        assert_eq!(url_key("http://a.b:8000/;"), "//a.b:8000");
        // Distintos: otro puerto, otra ruta, otra query, mayúsculas en la ruta.
        assert_ne!(url_key("http://a.b:8000/x"), url_key("http://a.b:8001/x"));
        assert_ne!(url_key("http://a.b/x?id=1"), url_key("http://a.b/x?id=2"));
        assert_ne!(url_key("http://a.b/X"), url_key("http://a.b/x"));
        assert_ne!(url_key("rtsp://a.b/x"), url_key("http://a.b/x"));
    }

    #[test]
    fn alternates_by_any_url() {
        let mut a = e("http://a/1", Some("A"));
        a.alt = vec!["https://b/2".into(), "http://c/3".into()];
        let ix = Index::build(merge(&Catalog { stations: vec![a, e("http://d/4", Some("D"))], ..Default::default() }, &Catalog::default()));
        assert_eq!(ix.alternates("https://a/1/"), ["https://b/2", "http://c/3"]);
        assert_eq!(ix.alternates("http://b/2"), ["http://a/1", "http://c/3"]);
        assert!(ix.alternates("http://d/4").is_empty() && ix.alternates("http://z/9").is_empty());
        // El usuario corrige la emisora usando una de sus alternativas.
        let fix = Entry { url: "http://c/3".into(), genre: Some("Jazz".into()), ..Default::default() };
        let mut a = e("http://a/1", Some("A"));
        a.alt = vec!["http://c/3".into()];
        let m = merge(&Catalog { stations: vec![a], ..Default::default() }, &Catalog { stations: vec![fix], ..Default::default() });
        assert_eq!((m.len(), m[0].genre.as_deref()), (1, Some("Jazz")));
    }

    #[test]
    fn user_layer_overrides_hides_adds_and_checks() {
        let mut a = e("http://a/1", Some("A"));
        a.genre = Some("Pop".into());
        a.check = Some(Check { status: CheckStatus::Ok, ms: None, at: "2026-12-05T10:00:00Z".into() });
        let dist = Catalog { stations: vec![a, e("http://b/2", Some("B")), e("http://c/3", Some("C"))], ..Default::default() };
        let mut fix = e("HTTP://A/1/", None);
        fix.genre = Some("Rock".into());
        fix.check = Some(Check { status: CheckStatus::Offline, ms: None, at: "2026-12-06T09:00:00Z".into() });
        let hide = Entry { url: "http://b/2".into(), hidden: true, ..Default::default() };
        let only_check = Entry { url: "http://rb/9".into(), check: Some(Check { status: CheckStatus::Ok, ms: Some(120), at: "2026-12-06T09:00:00Z".into() }), ..Default::default() };
        let user = Catalog { stations: vec![fix, hide, e("http://d/4", Some("D")), only_check], ..Default::default() };
        let m = merge(&dist, &user);
        let names: Vec<&str> = m.iter().map(|x| x.name.as_deref().unwrap()).collect();
        assert_eq!(names, ["A", "C", "D"], "B oculta, D añadida, la URL sin nombre no es emisora");
        assert_eq!(m[0].genre.as_deref(), Some("Rock"));
        assert_eq!(m[0].check.as_ref().unwrap().status, CheckStatus::Offline);
        let ch = checks(&dist, &user);
        assert_eq!(ch[&url_key("http://rb/9")].ms, Some(120));
        assert_eq!(ch[&url_key("http://a/1")].status, CheckStatus::Offline);
    }

    #[test]
    fn record_checks_keeps_user_edits() {
        let dir = std::env::temp_dir().join(format!("kinamp_stations_{}", std::process::id()));
        let p = dir.join(FILE);
        let _ = std::fs::remove_dir_all(&dir);
        let chk = |s| Check { status: s, ms: Some(80), at: iso_utc(1_796_484_309) };
        record_checks(&p, &[("http://x/1".into(), chk(CheckStatus::Ok))]).unwrap();
        // El usuario edita a mano: nombre y género.
        let mut c = load(&p).unwrap();
        c.stations[0].name = Some("Mi radio".into());
        c.stations[0].genre = Some("Jazz".into());
        save(&p, &c).unwrap();
        record_checks(&p, &[("HTTP://X/1/".into(), chk(CheckStatus::Offline)), ("http://y/2".into(), chk(CheckStatus::Ok))]).unwrap();
        let c = load(&p).unwrap();
        assert_eq!(c.stations.len(), 2);
        assert_eq!(c.stations[0].name.as_deref(), Some("Mi radio"));
        assert_eq!(c.stations[0].genre.as_deref(), Some("Jazz"));
        assert_eq!(c.stations[0].check.as_ref().unwrap().status, CheckStatus::Offline);
        // JSON roto: no se sobrescribe.
        std::fs::write(&p, "{ roto").unwrap();
        assert!(record_checks(&p, &[("http://z/3".into(), chk(CheckStatus::Ok))]).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ roto");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folding() {
        assert_eq!(fold("Cataluña · L·Hospitalet ÁÉÍÓÚ"), "cataluna  lhospitalet aeiou");
    }
}

/// Escala (catálogo mundial): `cargo test -p kinamp-stations --release scale -- --ignored --nocapture`.
#[cfg(test)]
mod scale {
    use super::*;

    #[test]
    #[ignore]
    fn scale_100k() {
        let n = 100_000;
        let stations: Vec<Entry> = (0..n)
            .map(|i| Entry {
                url: format!("https://stream{}.example.net:8000/live{i}.mp3", i % 997),
                name: Some(format!("Radio Ejemplo número {i}")),
                codec: Some("MP3".into()),
                bitrate: Some(128),
                genre: Some(["Pop", "Rock", "Jazz", "Noticias"][i % 4].into()),
                country: Some(["ES", "FR", "DE", "US", "BR"][i % 5].into()),
                community: Some(format!("Región {}", i % 50)),
                province: Some(format!("Provincia {}", i % 300)),
                city: Some(format!("Ciudad {}", i % 3000)),
                clicks: Some((i % 1000) as u32),
                hidden: false,
                check: Some(Check { status: CheckStatus::Ok, ms: None, at: iso_utc(1_796_477_109) }),
                alt: Vec::new(),
            })
            .collect();
        let dir = std::env::temp_dir().join(format!("kinamp_scale_{}", std::process::id()));
        let p = dir.join("XX.json");
        save(&p, &Catalog { stations, ..Default::default() }).unwrap();
        let size = std::fs::metadata(&p).unwrap().len();
        let t0 = std::time::Instant::now();
        let c = load(&p).unwrap();
        let t_load = t0.elapsed();
        let t1 = std::time::Instant::now();
        let m = merge(&c, &Catalog::default());
        let ch = checks(&c, &Catalog::default());
        let t_merge = t1.elapsed();
        let t2 = std::time::Instant::now();
        let ix = Index::build(m);
        let t_ix = t2.elapsed();
        let t3 = std::time::Instant::now();
        let hits = (0..ix.entries.len()).filter(|&i| ix.country[i] == "FR" && ix.place[i].contains("ciudad 42") && ix.key[i].contains("rock")).count();
        let t_q = t3.elapsed();
        println!(
            "{n} emisoras, JSON {:.1} MB: carga {:.0} ms, merge+checks {:.0} ms ({} checks), índice {:.0} ms, búsqueda {:.2} ms ({hits} resultados)",
            size as f64 / 1e6,
            t_load.as_secs_f64() * 1e3,
            t_merge.as_secs_f64() * 1e3,
            ch.len(),
            t_ix.as_secs_f64() * 1e3,
            t_q.as_secs_f64() * 1e3
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Catálogo real del repositorio (`data/emisoras/*.json`): lectura+parseo, merge+checks e
    /// índice, como en `Live::snapshot` (5 repeticiones; se imprime la mediana).
    #[test]
    #[ignore]
    fn scale_repo() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data").join(DIST_DIR);
        let files = dist_files(&dir);
        let bytes: u64 = files.iter().map(|p| std::fs::metadata(p).unwrap().len()).sum();
        let (mut tl, mut tm, mut ti) = (Vec::new(), Vec::new(), Vec::new());
        let mut n = 0;
        for _ in 0..5 {
            let t0 = std::time::Instant::now();
            let mut dist = Catalog::default();
            for p in &files {
                dist.stations.extend(load(p).unwrap().stations);
            }
            tl.push(t0.elapsed().as_secs_f64() * 1e3);
            let t1 = std::time::Instant::now();
            let m = merge(&dist, &Catalog::default());
            let _ch = checks(&dist, &Catalog::default());
            tm.push(t1.elapsed().as_secs_f64() * 1e3);
            let t2 = std::time::Instant::now();
            n = Index::build(m).entries.len();
            ti.push(t2.elapsed().as_secs_f64() * 1e3);
        }
        let med = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        println!(
            "{} ficheros, {:.1} MB, {n} emisoras: carga {:.0} ms, merge+checks {:.0} ms, índice {:.0} ms (medianas de 5)",
            files.len(),
            bytes as f64 / 1e6,
            med(&mut tl),
            med(&mut tm),
            med(&mut ti)
        );
    }
}
