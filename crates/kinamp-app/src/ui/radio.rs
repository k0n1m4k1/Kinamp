//! Ventana «Radio»: directorio de emisoras (plugins con `InputPlugin::search`, hoy
//! `in_http` → catálogo JSON `data/emisoras/*.json` + `<config>/emisoras.json`), favoritos en
//! carpetas anidadas ([`fav`]: crear, renombrar, mover y ordenar con el menú contextual o
//! arrastrando), filtros (texto, códec, bitrate mínimo, ocultar caídas), orden por columnas
//! (clic en la cabecera; se recuerda en `config.toml`) y comprobación de emisoras caídas.
//! Persistencia: `radio.toml` en la carpeta de configuración (escritura atómica).

mod fav;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Instant;

use kinamp_core::{DirEntry, PluginRegistry};
use serde::{Deserialize, Serialize};

pub use fav::{Folder, ROOT};
use super::menu::MenuItem;
use super::prefs::Hit;
use super::text::TextField;
use super::{Action, App, Ctl, Kind};
use crate::config::{RADIO_SIZE_MIN, config_dir};
use crate::gfx::{Canvas, Rect, lerp_color, with_alpha};
use crate::i18n::{n_, tr};
use crate::trf;

/// Esquina de redimensionado (unidades), como la de AVS.
use super::genwin::GRIP;
const NAV_W: i32 = 160;
const ROW: i32 = 18;
/// Ancho de las barras de desplazamiento (unidades).
const SB: i32 = 8;
/// Recorrido mínimo del puntero (unidades) para que pulsar y mover sea arrastrar.
const DRAG_MIN: f32 = 5.0;
const CODECS: [&str; 6] = [n_("Todos"), "MP3", "AAC", "OGG", "OPUS", "FLAC"];
const MIN_BR: [u32; 7] = [0, 64, 96, 128, 192, 256, 320];
/// Columnas de orden: 0 = orden natural de la vista ([`natural_label`]), 1 nombre, 2 códec,
/// 3 kbps, 4 país (y región), 5 estado.
const SORT_COLS: [&str; 6] = ["", n_("Nombre"), n_("Códec"), "kbps", n_("País"), n_("Estado")];
/// Emisoras comprobadas a la vez.
const CHECK_PAR: usize = 8;
/// Tope de resultados de Spotify y FM.
const SEARCH_LIMIT: usize = 300;
/// Tope de resultados del catálogo (búsqueda vacía = todo): 100 000 ≥ 1,5 × las 67 244
/// emisoras del catálogo (05-12-2026), así que con búsqueda vacía se ven todas. `rows()`
/// cuesta ≈ 0,4 µs/fila (test `rows_scale`), pero el dibujado ya no lo llama en cada
/// movimiento del ratón: reutiliza `rows_cache` mientras no cambie [`RadioUi::rows_key`].
const CATALOG_LIMIT: usize = 100_000;
/// Máximo de emisoras por «Comprobar lista» (≈ 300 / 8 en paralelo × ≤ 8 s ≈ 5 min peor caso).
const CHECK_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum Status {
    #[default]
    Unknown,
    /// Responde; latencia hasta cabeceras/primer audio (ms).
    Online(u32),
    Offline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Station {
    pub name: String,
    pub url: String,
    pub tags: String,
    pub country: String,
    /// Región (comunidad autónoma, estado…) si el directorio la da.
    pub region: String,
    pub codec: String,
    pub bitrate: Option<u32>,
    pub votes: u32,
    /// Ruta de la carpeta del favorito («A / B»; vacía = sin carpeta). Solo se escribe, para
    /// las versiones anteriores (categorías); manda `folder`.
    pub category: String,
    /// Carpeta del favorito ([`Folder::id`]; 0 = directamente en «Favoritos»).
    pub folder: u32,
    pub status: Status,
    /// Fecha de `status` (segundos Unix, UTC); 0 = sin comprobar.
    pub checked_at: u64,
}

impl From<DirEntry> for Station {
    fn from(e: DirEntry) -> Station {
        Station { name: e.name, url: e.url, tags: e.tags, country: e.country, region: e.region, codec: match e.codec.to_ascii_uppercase() { c if c.is_empty() || c == "UNKNOWN" => "?".into(), c => c }, bitrate
: e.bitrate_kbps, votes: e.votes, status: match e.check_online { Some(true) => Status::Online(e.check_ms.unwrap_or(0)), Some(false) => Status::Offline, None => Status::Unknown }, checked_at: e.check_at, ..Default::default() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    /// Favoritos en su orden manual.
    pub favorites: Vec<Station>,
    /// Formato antiguo (categorías planas): se lee al migrar y se escribe por compatibilidad.
    pub categories: Vec<String>,
    /// Carpetas de favoritos ([`fav`]).
    pub folders: Vec<Folder>,
}

use kinamp_stations::{now_unix, url_key};

/// Estado de la UI ↔ comprobación del JSON de emisoras.
fn to_check(s: Status, at: u64) -> kinamp_stations::Check {
    let (status, ms) = match s {
        Status::Online(ms) => (kinamp_stations::CheckStatus::Ok, Some(ms)),
        Status::Offline => (kinamp_stations::CheckStatus::Offline, None),
        Status::Unknown => (kinamp_stations::CheckStatus::Unknown, None),
    };
    kinamp_stations::Check { status, ms, at: kinamp_stations::iso_utc(at) }
}

fn from_check(c: &kinamp_stations::Check) -> (Status, u64) {
    let s = match c.status {
        kinamp_stations::CheckStatus::Ok => Status::Online(c.ms.unwrap_or(0)),
        kinamp_stations::CheckStatus::Offline => Status::Offline,
        kinamp_stations::CheckStatus::Unknown => Status::Unknown,
    };
    (s, kinamp_stations::parse_iso_utc(&c.at).unwrap_or(0))
}

/// «hace 5 min», «hace 3 h», «hace 2 días».
fn ago(at: u64) -> String {
    let s = now_unix().saturating_sub(at);
    match s {
        0..60 => tr("hace un momento").into(),
        60..3600 => trf!("hace {} min", s / 60),
        3600..86_400 => trf!("hace {} h", s / 3600),
        _ => trf!("hace {} días", s / 86_400),
    }
}

fn store_path() -> PathBuf {
    config_dir().join("radio.toml")
}

impl Store {
    pub fn load() -> Store {
        let mut s: Store = std::fs::read_to_string(store_path()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default();
        s.migrate();
        s
    }
    pub fn save(&mut self) -> std::io::Result<()> {
        self.sync_legacy();
        let p = store_path();
        let tmp = p.with_extension("toml.tmp");
        std::fs::create_dir_all(config_dir())?;
        std::fs::write(&tmp, toml::to_string(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, p)
    }
    pub fn is_fav(&self, url: &str) -> bool {
        self.favorites.iter().any(|f| f.url == url)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Directory,
    /// Listas del usuario en Spotify (plugin in_spotify).
    Spotify,
    /// SoundCloud (plugin in_soundcloud): listas del usuario, una lista abierta o una búsqueda.
    SoundCloud,
    /// Emisoras FM del RTL-SDR (plugin in_sdr): caché del último barrido.
    Fm,
    /// Favoritos; `Some(id)` = solo los de esa carpeta y sus subcarpetas.
    Favorites(Option<u32>),
}

/// Entradas fijas de la columna izquierda, antes de las carpetas.
const NAV_FIXED: usize = 5;

/// Enlace de SoundCloud: `Some(true)` = lista, `Some(false)` = tema.
pub fn soundcloud(url: &str) -> Option<bool> {
    let p = url.strip_prefix("https://soundcloud.com/").or_else(|| url.strip_prefix("https://on.soundcloud.com/"))?;
    Some(p == "you/likes" || p.split('/').nth(1) == Some("sets"))
}

/// Etiqueta del orden natural (columna 0) de cada vista.
fn natural_label(v: View) -> &'static str {
    match v {
        View::Directory => n_("Popularidad"),
        View::Spotify => n_("Spotify"),
        View::SoundCloud => n_("SoundCloud"),
        View::Fm => n_("Frecuencia"),
        View::Favorites(_) => n_("Manual"),
    }
}

/// Barra de desplazamiento dibujada (unidades): pista, elementos totales y visibles.
#[derive(Clone, Copy)]
pub struct Bar {
    pub track: Rect,
    pub total: usize,
    pub vis: usize,
}

impl Bar {
    fn max(&self) -> usize {
        self.total.saturating_sub(self.vis)
    }

    /// Posición y alto del pulgar.
    fn thumb(&self, scroll: usize) -> (i32, i32) {
        let h = self.track.h.max(1);
        let th = ((self.vis as f32 / self.total.max(1) as f32) * h as f32).clamp(14.0_f32.min(h as f32), h as f32) as i32;
        let m = self.max().max(1);
        let y = self.track.y + ((scroll.min(m) as f32 / m as f32) * (h - th) as f32).round() as i32;
        (y, th)
    }

    /// Desplazamiento con el borde superior del pulgar en `top`.
    fn scroll_at(&self, top: f32) -> usize {
        let span = (self.track.h - self.thumb(0).1).max(1) as f32;
        (((top - self.track.y as f32) / span).clamp(0.0, 1.0) * self.max() as f32).round() as usize
    }
}

/// Lo que se arrastra con el ratón.
#[derive(Clone)]
pub enum Drag {
    /// Filas (la pulsada o, si estaba marcada, todas las marcadas).
    Stations(Vec<Station>),
    Folder(u32),
}

/// Dónde se suelta lo arrastrado.
#[derive(Clone, PartialEq)]
enum Target {
    /// Dentro de la carpeta (0 = «Favoritos»).
    Into(u32),
    /// Carpeta: entre las hijas de `parent`, antes de `before` (`None` = al final).
    Among { parent: u32, before: Option<u32> },
    /// Emisoras: junto a la de `url` (antes o después), en su carpeta.
    Next { url: String, after: bool, folder: u32 },
}

/// Órdenes del menú contextual (y de algunos botones).
#[derive(Clone, Debug)]
pub enum RAct {
    Play,
    Add,
    Copy,
    /// Añadir (`true`) o quitar de favoritos la selección.
    Fav(bool),
    /// Menú «Mover a…» para la selección.
    MoveMenu,
    StationsTo(u32),
    /// Carpeta nueva (en la abierta) con la selección dentro.
    NewFolderWith,
    /// Subir/bajar la emisora seleccionada en el orden manual.
    Step(i8),
    /// Carpeta nueva dentro de esta (0 = raíz).
    NewFolder(u32),
    Rename(u32),
    /// Menú «Mover a…» para la carpeta.
    FolderMenu(u32),
    /// (carpeta, nueva madre).
    FolderTo(u32, u32),
    FolderStep(u32, i8),
    DeleteFolder(u32),
}

pub enum Msg {
    Results(Result<Vec<DirEntry>, String>),
    SpotifyLists(Result<Vec<DirEntry>, String>),
    /// Filas de SoundCloud y qué son ("" = las listas del usuario).
    SoundCloud(Result<Vec<DirEntry>, String>, String),
    /// Lista FM y la consulta que la produjo (`FM_SCAN`, `FM_STOP` o filtro/vacía).
    FmList(Result<Vec<DirEntry>, String>, String),
    Checked(String, Status),
    CheckDone,
}

/// Fila visible: emisora y de dónde viene.
#[derive(Clone)]
pub struct Row {
    pub st: Station,
    pub fav: Option<usize>,
}

pub struct RadioUi {
    pub view: View,
    /// 0 = búsqueda / filtro; 1 = nombre de la carpeta que se renombra (en la columna
    /// izquierda); 2 = lugar (país/región).
    pub fields: [TextField; 3],
    pub results: Vec<Station>,
    /// Listas de Spotify del usuario (cargadas al abrir esa vista).
    pub spotify: Vec<Station>,
    pub soundcloud: Vec<Station>,
    /// Emisoras FM (in_sdr), ordenadas por frecuencia.
    pub fm: Vec<Station>,
    /// Cargar la lista FM en cuanto termine la consulta en curso.
    pub fm_pending: bool,
    /// Barrido FM en curso (según `directory_status` del plugin).
    pub fm_scanning: bool,
    /// Última consulta del estado del barrido (cada 0,5 s con la vista FM abierta).
    pub fm_status_at: Option<Instant>,
    pub store: Store,
    /// Última comprobación por URL normalizada ([`url_key`]) y su fecha (Unix UTC): del
    /// JSON de emisoras (se lee al abrir la ventana, no al arrancar) y de «Comprobar».
    pub status: HashMap<String, (Status, u64)>,
    /// `status` ya cargado del JSON.
    pub checks_loaded: bool,
    /// Resultados de la comprobación en curso, para guardarlos juntos al terminar.
    pub pending_checks: Vec<(String, kinamp_stations::Check)>,
    pub sel: Option<String>,
    /// Marcadas con Ctrl/Mayús+clic: «Comprobar» prueba solo estas.
    pub marked: std::collections::BTreeSet<String>,
    pub scroll: usize,
    pub codec: usize,
    pub min_br: usize,
    /// (columna de [`SORT_COLS`], descendente) de las listas y de los favoritos
    /// ([`RadioUi::sort_slot`]); copia de `radio_sort` de la configuración.
    pub sort: [(u8, bool); 2],
    /// Primera fila visible de la columna izquierda (vistas y carpetas).
    pub nav_scroll: usize,
    pub nav_rows: usize,
    pub nav_total: usize,
    pub nav_area: Option<Rect>,
    /// Rectángulo de la lista del último dibujado (marca de arrastre).
    pub list_area: Option<Rect>,
    /// Barras de desplazamiento del último dibujado: 0 = lista, 1 = columna izquierda.
    pub bars: [Option<Bar>; 2],
    /// Arrastre en curso (desde que se pulsa una fila o una carpeta).
    pub drag: Option<Drag>,
    /// Carpeta que se está renombrando (campo 1, en su sitio de la columna izquierda).
    pub editing: Option<u32>,
    /// Desplazar la columna izquierda hasta la carpeta que se edita.
    pub reveal_nav: bool,
    pub hide_offline: bool,
    pub busy: Option<String>,
    pub info: String,
    pub rx: Option<Receiver<Msg>>,
    pub checking: (usize, usize),
    pub last_click: Option<(String, Instant)>,
    pub rows_cache: Vec<Row>,
    /// Huella de lo que determina `rows()` cuando se calculó `rows_cache` ([`RadioUi::rows_key`]).
    pub rows_key: u64,
    /// Sube con cada mensaje de búsqueda/comprobación y al cargar comprobaciones: invalida
    /// `rows_cache` (resultados y estados no se comparan elemento a elemento cada fotograma).
    pub rows_rev: u64,
    pub list_rows: usize,
}

impl Default for RadioUi {
    fn default() -> Self {
        let store = Store::load();
        RadioUi {
            view: View::Directory,
            fields: Default::default(),
            results: Vec::new(),
            spotify: Vec::new(),
            soundcloud: Vec::new(),
            fm: Vec::new(),
            fm_pending: false,
            fm_scanning: false,
            fm_status_at: None,
            status: HashMap::new(),
            checks_loaded: false,
            pending_checks: Vec::new(),
            store,
            sel: None,
            marked: Default::default(),
            scroll: 0,
            codec: 0,
            min_br: 0,
            sort: [(0, false); 2],
            nav_scroll: 0,
            nav_rows: 1,
            nav_total: 0,
            nav_area: None,
            list_area: None,
            bars: [None; 2],
            drag: None,
            editing: None,
            reveal_nav: false,
            hide_offline: false,
            busy: None,
            info: String::new(),
            rx: None,
            checking: (0, 0),
            last_click: None,
            rows_cache: Vec::new(),
            rows_key: 0,
            rows_rev: 0,
            list_rows: 10,
        }
    }
}

fn codec_match(st: &Station, i: usize) -> bool {
    i == 0 || st.codec.to_ascii_uppercase().contains(CODECS[i])
}

impl RadioUi {
    /// Comprobación más reciente de `st`: la suya (favorito, directorio) o la guardada.
    pub fn check_of(&self, st: &Station) -> (Status, u64) {
        let own = (st.status, st.checked_at);
        match self.status.get(&url_key(&st.url)) {
            Some(&(s, at)) if own.0 == Status::Unknown || at >= own.1 => (s, at),
            _ => own,
        }
    }

    pub fn status_of(&self, st: &Station) -> Status {
        self.check_of(st).0
    }

    /// Comprobaciones guardadas en el JSON de emisoras (distribución + usuario). Una vez,
    /// al abrir la ventana: no penaliza el arranque.
    pub fn load_checks(&mut self) {
        if self.checks_loaded {
            return;
        }
        self.checks_loaded = true;
        self.rows_rev += 1;
        let user = kinamp_stations::user_path(&config_dir());
        let (_, checks, err) = kinamp_stations::Live::get().snapshot(Some(&user));
        for (k, c) in checks.iter() {
            self.status.insert(k.clone(), from_check(c));
        }
        if let Some(e) = err {
            self.info = trf!("Emisoras: {}", e);
        }
    }

    /// Huella (hash) de todo lo que lee `rows()`: vista, filtros, orden, favoritos y
    /// carpetas completos, y resultados/estados por identidad (`rows_rev`, puntero y
    /// longitud). Coste: O(favoritos), no O(resultados).
    pub fn rows_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let st = |s: Status| match s {
            Status::Unknown => (0u8, 0u32),
            Status::Online(ms) => (1, ms),
            Status::Offline => (2, 0),
        };
        match self.view {
            View::Directory => 0u8.hash(&mut h),
            View::Spotify => 1u8.hash(&mut h),
            View::Fm => 2u8.hash(&mut h),
            View::Favorites(c) => (3u8, c).hash(&mut h),
            View::SoundCloud => 4u8.hash(&mut h),
        }
        // El texto filtra en local salvo en el directorio y SoundCloud (lanza una búsqueda nueva).
        if !matches!(self.view, View::Directory | View::SoundCloud) {
            (&self.fields[0].text, &self.fields[2].text).hash(&mut h);
        }
        (self.codec, self.min_br, self.sort, self.hide_offline, self.rows_rev, self.status.len()).hash(&mut h);
        for v in [&self.results, &self.spotify, &self.soundcloud, &self.fm] {
            (v.as_ptr() as usize, v.len()).hash(&mut h);
        }
        self.store.folders.hash(&mut h);
        for f in &self.store.favorites {
            (&f.name, &f.url, &f.tags, f.folder, &f.codec, f.bitrate, st(f.status), f.checked_at).hash(&mut h);
        }
        h.finish()
    }

    /// 0 = listas (directorio, Spotify, FM); 1 = favoritos: cada grupo recuerda su orden.
    pub fn sort_slot(&self) -> usize {
        matches!(self.view, View::Favorites(_)) as usize
    }

    /// (columna, descendente) de la vista actual.
    pub fn sort_now(&self) -> (u8, bool) {
        let (c, d) = self.sort[self.sort_slot()];
        if (c as usize) < SORT_COLS.len() { (c, d) } else { (0, false) }
    }

    /// Clave de la columna «Estado» (ascendente = mejor primero): latencia; en FM, la
    /// relación señal/ruido; en listas de Spotify, el nº de pistas.
    fn status_key(&self, st: &Station) -> u64 {
        if soundcloud(&st.url).is_some() {
            return u64::MAX;
        }
        match kinamp_core::url_scheme(std::path::Path::new(&st.url)) {
            Some("spotify") => st.tags.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(u64::MAX),
            Some("fm") if st.votes > 0 => u64::MAX - 1 - st.votes as u64,
            Some("fm") => u64::MAX,
            _ => match self.status_of(st) {
                Status::Online(ms) => ms as u64,
                Status::Unknown => u64::MAX - 1,
                Status::Offline => u64::MAX,
            },
        }
    }

    /// Vista de la entrada `i` de la columna izquierda: 0 directorio, 1 Spotify,
    /// 2 SoundCloud, 3 FM, 4 todos los favoritos, 5… carpetas en orden de árbol.
    pub fn nav_view(&self, i: usize) -> Option<View> {
        Some(match i {
            0 => View::Directory,
            1 => View::Spotify,
            2 => View::SoundCloud,
            3 => View::Fm,
            4 => View::Favorites(None),
            _ => View::Favorites(Some(self.store.tree().get(i - NAV_FIXED)?.0)),
        })
    }

    /// Carpeta abierta (0 = «Favoritos» o una vista que no es de favoritos).
    pub fn cur_folder(&self) -> u32 {
        match self.view {
            View::Favorites(Some(id)) => id,
            _ => ROOT,
        }
    }

    pub fn scroll_mut(&mut self, bar: u8) -> &mut usize {
        if bar == 1 { &mut self.nav_scroll } else { &mut self.scroll }
    }

    /// Filas visibles con filtros y orden aplicados.
    pub fn rows(&self) -> Vec<Row> {
        let filt = self.fields[0].text.to_lowercase();
        let mut v: Vec<Row> = match self.view {
            View::Directory => self.results.iter().map(|s| Row { st: s.clone(), fav: None }).collect(),
            // Filtro local por nombre.
            View::Spotify => self.spotify.iter().filter(|s| filt.is_empty() || s.name.to_lowercase().contains(&filt)).map(|s| Row { st: s.clone(), fav: None }).collect(),
            View::SoundCloud => self.soundcloud.iter().map(|s| Row { st: s.clone(), fav: None }).collect(),
            View::Fm => self.fm.iter().filter(|s| filt.is_empty() || s.name.to_lowercase().contains(&filt) || s.tags.to_lowercase().contains(&filt)).map(|s| Row { st: s.clone(), fav: None }).collect(),
            View::Favorites(folder) => self
                .store
                .favorites
                .iter()
                .enumerate()
                .filter(|(_, f)| folder.is_none_or(|id| self.store.is_within(f.folder, id)))
                .filter(|(_, f)| filt.is_empty() || f.name.to_lowercase().contains(&filt) || f.tags.to_lowercase().contains(&filt) || self.store.path(f.folder).to_lowercase().contains(&filt))
                .filter(|(_, f)| place_match(f, &self.fields[2].text))
                .map(|(i, f)| Row { st: f.clone(), fav: Some(i) })
                .collect(),
        };
        if matches!(self.view, View::Directory | View::Favorites(_)) {
            v.retain(|r| codec_match(&r.st, self.codec) && r.st.bitrate.unwrap_or(0) >= MIN_BR[self.min_br] && !(self.hide_offline && self.status_of(&r.st) == Status::Offline));
        }
        let (col, desc) = self.sort_now();
        match col {
            1 => sort_dir(&mut v, desc, |r| r.st.name.to_lowercase()),
            2 => sort_dir(&mut v, desc, |r| r.st.codec.to_ascii_lowercase()),
            3 => sort_dir(&mut v, desc, |r| r.st.bitrate.unwrap_or(0)),
            4 => sort_dir(&mut v, desc, |r| (r.st.country.to_lowercase(), r.st.region.to_lowercase())),
            5 => sort_dir(&mut v, desc, |r| self.status_key(&r.st)),
            // Natural: el directorio por popularidad; Spotify, FM (frecuencia) y favoritos
            // (orden manual) tal cual.
            _ if self.view == View::Directory => v.sort_by_key(|r| std::cmp::Reverse(r.st.votes)),
            _ => {}
        }
        v
    }

    /// Guarda `radio.toml` (y vuelve a «Favoritos» si la carpeta abierta ya no existe).
    pub fn save(&mut self) {
        if let View::Favorites(Some(id)) = self.view
            && self.store.folder(id).is_none()
        {
            self.view = View::Favorites(None);
        }
        if let Err(e) = self.store.save() {
            self.info = trf!("No se pudo guardar radio.toml: {}", e);
        }
    }

    /// Añade o quita de favoritos. Una emisora nueva va a la carpeta abierta o, si no hay,
    /// a la de su primer género (carpeta automática: se borra sola al quedarse vacía).
    pub fn toggle_fav(&mut self, st: &Station) {
        if let Some(i) = self.store.favorites.iter().position(|f| f.url == st.url) {
            self.store.favorites.remove(i);
            self.store.prune_auto();
        } else {
            let mut f = st.clone();
            f.status = self.status_of(st);
            f.folder = match self.view {
                View::Favorites(Some(id)) => id,
                _ => {
                    let first = st.tags.split(',').map(str::trim).find(|t| !t.is_empty()).unwrap_or("");
                    self.store.auto_folder(&capitalize(first))
                }
            };
            self.store.favorites.push(f);
        }
        self.save();
    }

    /// Mueve (y añade a favoritos si no lo eran) emisoras a `folder`; `place` = junto a qué
    /// emisora (URL, después). Devuelve cuántas.
    pub fn move_to(&mut self, v: &[Station], folder: u32, place: Option<(&str, bool)>) -> usize {
        for s in v {
            if !self.store.is_fav(&s.url) {
                let mut f = s.clone();
                f.status = self.status_of(s);
                f.folder = folder;
                self.store.favorites.push(f);
            }
        }
        let urls: Vec<String> = v.iter().map(|s| s.url.clone()).collect();
        let n = self.store.move_stations(&urls, folder, place);
        self.store.prune_auto();
        let dest = if folder == ROOT { tr("Favoritos").to_string() } else { self.store.path(folder) };
        self.info = match v {
            [one] => format!("«{}» → {dest}", one.name),
            _ => trf!("{} emisoras → {}", n, dest),
        };
        self.save();
        n
    }

    /// Sube (`d < 0`) o baja la emisora seleccionada un puesto en la lista de favoritos
    /// visible (orden manual).
    pub fn station_step(&mut self, d: i8) -> bool {
        if !matches!(self.view, View::Favorites(_)) || self.sort_now().0 != 0 {
            self.info = tr("Para ordenar a mano, quite el orden por columna (Orden: Manual)").into();
            return false;
        }
        let Some(u) = self.sel.clone() else { return false };
        let Some(i) = self.rows_cache.iter().position(|r| r.st.url == u) else { return false };
        let j = i as i64 + d.signum() as i64;
        if j < 0 || j as usize >= self.rows_cache.len() {
            return false;
        }
        let j = j as usize;
        let (Some(a), Some(b)) = (self.rows_cache[i].fav, self.rows_cache[j].fav) else { return false };
        let fav = &self.store.favorites;
        if fav.get(a).is_none_or(|f| f.url != u) || fav.get(b).is_none_or(|f| f.url != self.rows_cache[j].st.url) {
            return false;
        }
        self.store.favorites.swap(a, b);
        // Que siga a la vista.
        if j < self.scroll {
            self.scroll = j;
        } else if j >= self.scroll + self.list_rows {
            self.scroll = j + 1 - self.list_rows;
        }
        self.save();
        true
    }

    /// Quita de favoritos las emisoras caídas de la vista actual. Devuelve cuántas.
    pub fn purge_offline(&mut self) -> usize {
        let urls: Vec<String> = self.rows().iter().filter(|r| r.fav.is_some() && self.status_of(&r.st) == Status::Offline).map(|r| r.st.url.clone()).collect();
        self.store.favorites.retain(|f| !urls.contains(&f.url));
        self.store.prune_auto();
        self.save();
        urls.len()
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = self.rx.take() else { return false };
        let mut changed = false;
        let mut done = false;
        while let Ok(m) = rx.try_recv() {

            changed = true;
            self.rows_rev += 1;
            match m {
                Msg::Results(Ok(v)) => {
                    self.info = if v.len() >= CATALOG_LIMIT { trf!("{} emisoras (tope: afine la búsqueda)", v.len()) } else { trf!("{} emisoras", v.len()) };
                    self.results = v.into_iter().map(Station::from).collect();
                    self.scroll = 0;
                    done = true;
                }
                Msg::Results(Err(e)) => {
                    self.info = trf!("Error del directorio: {}", e);
                    done = true;
                }
                Msg::SpotifyLists(Ok(v)) => {
                    self.info = trf!("{} listas de Spotify", v.len());
                    self.spotify = v.into_iter().map(Station::from).collect();
                    self.scroll = 0;
                    done = true;
                }
                Msg::SpotifyLists(Err(e)) => {
                    self.info = trf!("Spotify: {}", e);
                    done = true;
                }
                Msg::SoundCloud(Ok(v), what) => {
                    self.info = if what.is_empty() { trf!("SoundCloud: {} listas. Doble clic en una para ver sus temas", v.len()) } else { trf!("SoundCloud: {} ({}). Doble clic en un tema: se abre en su web", what, v.len()) };
                    self.soundcloud = v.into_iter().map(Station::from).collect();
                    self.scroll = 0;
                    done = true;
                }
                Msg::SoundCloud(Err(e), _) => {
                    self.info = tr(&e).to_string();
                    done = true;
                }
                Msg::FmList(Ok(v), q) => {
                    let named = v.iter().filter(|e| !e.name.ends_with(" MHz")).count();
                    // Durante el barrido la lista se refresca cada 0,5 s: sin volver arriba y
                    // con el texto de progreso del plugin.
                    let live = self.fm_scanning || q == FM_SCAN || q == FM_STOP;
                    if q == FM_SCAN {
                        self.fm_scanning = true;
                        self.info = tr("Barrido iniciado…").into();
                    } else if q == FM_STOP {
                        self.info = tr("Deteniendo el barrido…").into();
                    } else if !live {
                        self.info = if v.is_empty() { tr("Sin emisoras guardadas: pulse «Barrer banda» (RTL-SDR conectado)").into() } else { trf!("{} emisoras FM ({} con nombre RDS)", v.len(), named) };
                    }
                    self.fm = v.into_iter().map(Station::from).collect();
                    if !live {
                        self.scroll = 0;
                    }
                    done = true;
                }
                Msg::FmList(Err(e), _) => {
                    self.info = format!("FM: {e}");
                    done = true;
                }
                Msg::Checked(url, s) => {
                    self.checking.0 += 1;
                    self.busy = Some(trf!("Comprobando {}/{}…", self.checking.0, self.checking.1));
                    let now = now_unix();
                    self.status.insert(url_key(&url), (s, now));
                    self.pending_checks.push((url.clone(), to_check(s, now)));
                    for f in self.store.favorites.iter_mut().filter(|f| f.url == url) {
                        f.status = s;
                        f.checked_at = now;
                    }
                }
                Msg::CheckDone => {
                    let off = self.rows().iter().filter(|r| self.status_of(&r.st) == Status::Offline).count();
                    self.info = trf!("Comprobadas {}: {} caídas", self.checking.1, off);
                    // Al JSON de emisoras del usuario (ping y estado, editable a mano).
                    let pend = std::mem::take(&mut self.pending_checks);
                    if let Err(e) = kinamp_stations::record_checks(&kinamp_stations::user_path(&config_dir()), &pend) {
                        self.info = trf!("{} · no se guardaron: {}", self.info, e);
                    }
                    self.save();
                    done = true;
                }
            }
        }
        if done {
            self.busy = None;
        } else {
            self.rx = Some(rx);
        }
        changed

    }
}

/// Orden estable por una clave, ascendente o descendente.
fn sort_dir<K: Ord>(v: &mut [Row], desc: bool, mut key: impl FnMut(&Row) -> K) {
    if desc {
        v.sort_by_cached_key(|r| std::cmp::Reverse(key(r)));
    } else {
        v.sort_by_cached_key(key);
    }
}

/// Triángulo (▲ si `up`, si no ▼) centrado en (cx, cy); `s` = medio ancho en px. Dibujado:
/// no depende de que la fuente tenga el glifo.
fn tri(cv: &mut Canvas, cx: f32, cy: f32, s: f32, up: bool, c: u32) {
    let h = s.round().max(2.0) as i32;
    let (x, y0) = (cx.round() as i32, (cy - h as f32 / 2.0).round() as i32);
    for k in 0..=h {
        let half = if up { k } else { h - k };
        cv.hline(x - half, x + half, y0 + k, c);
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Búsqueda en el primer plugin con directorio (hilo aparte: red).
/// Consulta que hace barrer la banda a in_sdr (`in_sdr::SCAN_QUERY`).
const FM_SCAN: &str = "!barrer";
/// Consulta especial de in_sdr: detener el barrido.
const FM_STOP: &str = "!detener";
/// Periodo de consulta del estado del barrido.
const FM_STATUS_MS: u128 = 500;
const FM_MIN_KHZ: u32 = 87_500;
const FM_MAX_KHZ: u32 = 108_000;

/// kHz de un texto en MHz («98.4», «98,4», «98.4 MHz»), en la banda 87,5–108 MHz.
pub fn parse_mhz(s: &str) -> Option<u32> {
    let t = s.trim().trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace()).replace(',', ".");
    let v: f64 = t.parse().ok()?;
    let khz = (v * 1000.0).round() as u32;
    (FM_MIN_KHZ..=FM_MAX_KHZ).contains(&khz).then_some(khz)
}

/// kHz de una URL `fm://98.4`.
/// Filtro local de lugar (favoritos): «ES» = código de país; «X/Y» = país X y región Y; un
/// texto suelto busca en país y región (sin distinguir mayúsculas).
fn place_match(st: &Station, place: &str) -> bool {
    let place = place.trim().to_lowercase();
    if place.is_empty() {
        return true;
    }
    let (c, r) = (st.country.to_lowercase(), st.region.to_lowercase());
    match place.split_once('/') {
        Some((pc, pr)) => (pc.trim().is_empty() || c == pc.trim() || c.contains(pc.trim())) && r.contains(pr.trim()),
        None if place.len() == 2 => c == place,
        None => c.contains(&place) || r.contains(&place),
    }
}

fn fm_khz(url: &str) -> Option<u32> {
    parse_mhz(url.strip_prefix("fm://")?)
}

/// 98400 → «98.4»; 98450 → «98.45».
fn fm_mhz_str(khz: u32) -> String {
    let s = format!("{:.2}", khz as f64 / 1000.0);
    if s.ends_with('0') { s[..s.len() - 1].to_string() } else { s }
}

/// Busca en el directorio del plugin `id` (in_http = catálogo de emisoras, in_spotify =
/// listas del usuario, in_sdr = FM).
fn spawn_search(reg: PluginRegistry, q: String, id: &'static str) -> Receiver<Msg> {
    let limit = if id == "in_http" { CATALOG_LIMIT } else { SEARCH_LIMIT };
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("kinamp-radio".into())
        .spawn(move || {
            let r = match reg.inputs.iter().find(|p| p.id() == id && reg.is_enabled(id) && p.has_directory()) {
                Some(p) => p.search(&q, limit).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(|e| e.to_string()),
                None => Err(trf!("plugin {} no disponible o desactivado (Preferencias → Plugins de entrada)", id)),
            };
            let _ = tx.send(match id {
                "in_spotify" => Msg::SpotifyLists(r),
                "in_soundcloud" => Msg::SoundCloud(r, q),
                "in_sdr" => Msg::FmList(r, q),
                _ => Msg::Results(r),
            });
        })
        .ok();
    rx
}

/// Temas de una lista de SoundCloud.
fn spawn_open_list(reg: PluginRegistry, url: String, name: String) -> Receiver<Msg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = match reg.inputs.iter().find(|p| p.id() == "in_soundcloud" && reg.is_enabled(p.id())) {
            Some(p) => p.expand(std::path::Path::new(&url)).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(|e| e.to_string()),
            None => Err(trf!("plugin {} no disponible o desactivado (Preferencias → Plugins de entrada)", "in_soundcloud")),
        };
        let _ = tx.send(Msg::SoundCloud(r, name));
    });
    rx
}

/// Comprueba URLs: conecta y lee la cabecera (o abre el stream) con el plugin que
/// corresponda; `CHECK_PAR` a la vez.
fn spawn_check(reg: PluginRegistry, urls: Vec<String>) -> Receiver<Msg> {
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("kinamp-radio-check".into())
        .spawn(move || {
            let next = std::sync::atomic::AtomicUsize::new(0);
            std::thread::scope(|s| {
                for _ in 0..CHECK_PAR.min(urls.len()) {
                    s.spawn(|| {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(u) = urls.get(i) else { break };
                            let p = std::path::Path::new(u);
                            let t = Instant::now();
                            let st = match reg.input_for(p) {
                                // Listas de Spotify: no son emisoras (sin red aquí).
                                _ if kinamp_core::url_scheme(p) == Some("spotify") => Status::Unknown,
                                _ if soundcloud(u).is_some() => Status::Unknown,
                                // FM: no se abre el dispositivo; el nivel viene del barrido.
                                _ if kinamp_core::url_scheme(p) == Some("fm") => Status::Unknown,
                                Some(pl) if pl.read_info(p, &Default::default()).is_ok() => Status::Online(t.elapsed().as_millis().min(u32::MAX as u128) as u32),
                                _ => Status::Offline,
                            };
                            let _ = tx.send(Msg::Checked(u.clone(), st));
                        }
                    });
                }
            });
            let _ = tx.send(Msg::CheckDone);
        })
        .ok();
    rx
}

impl App {
    pub fn open_radio(&mut self) {
        self.st.cfg.radio_show = true;
        self.st.dirty_cfg = true;
        self.mark(Kind::Prefs);
        let c = &self.st.cfg;
        self.radio.sort = [(c.radio_sort[0], c.radio_sort_desc[0]), (c.radio_sort[1], c.radio_sort_desc[1])];
        if let Some(w) = self.win(Kind::Radio) {
            w.window.focus_window();
            self.mark(Kind::Radio);
        } else {
            self.radio_pending = true;
            self.radio.load_checks();
            if self.radio.results.is_empty() && self.radio.rx.is_none() && self.radio.view == View::Directory {
                self.radio_search();
            }
        }
    }

    fn radio_search(&mut self) {
        let q = self.radio.fields[0].text.trim().to_string();
        let place = self.radio.fields[2].text.trim().to_string();
        let where_ = if place.is_empty() { String::new() } else { trf!(" en {}", place) };
        self.radio.busy = Some(if q.is_empty() { trf!("Cargando el catálogo de emisoras{}…", where_) } else { trf!("Buscando «{}»{}…", q, where_) });
        self.radio.rx = Some(spawn_search(self.st.reg.clone(), kinamp_core::dir_query(&q, &place), "in_http"));
        self.radio.sel = None;
        self.radio.marked.clear();
    }

    /// Sintoniza: `None` = la frecuencia escrita (o la fila seleccionada); `Some(±1)` = un
    /// canal de 100 kHz desde la emisora que suena (o la escrita / seleccionada).
    fn fm_tune(&mut self, step: Option<i8>) {
        let playing = {
            let pl = self.st.pl.lock().unwrap();
            pl.current.and_then(|i| pl.items.get(i)).and_then(|e| fm_khz(&e.path.to_string_lossy()))
        };
        let typed = parse_mhz(&self.radio.fields[0].text);
        let selected = self.radio_selected().and_then(|s| fm_khz(&s.url));
        let base = match step {
            None => typed.or(selected),
            Some(_) => playing.or(typed).or(selected),
        };
        let Some(base) = base else {
            self.st.msg(tr("ESCRIBA UNA FRECUENCIA (87,5–108 MHz)"));
            return;
        };
        let khz = (base as i64 + step.unwrap_or(0) as i64 * 100).clamp(FM_MIN_KHZ as i64, FM_MAX_KHZ as i64) as u32;
        let mhz = fm_mhz_str(khz);
        self.radio.fields[0].set(&mhz);
        // Resintonizar no añade elementos: reemplaza la emisora que suena.
        self.st.play_stream(PathBuf::from(format!("fm://{mhz}")));
        self.st.msg(format!("FM {mhz} MHZ"));
        self.mark(Kind::Main);
        self.mark(Kind::Pl);
        self.mark(Kind::Radio);
    }

    /// Carga diferida de la lista FM (pedida mientras había otra consulta en curso).
    pub(super) fn fm_poll(&mut self) {
        if self.radio.fm_pending && self.radio.rx.is_none() {
            self.radio.fm_pending = false;
            if self.radio.view == View::Fm {
                self.fm_load(false);
            }
        }
        // Progreso del barrido: texto del plugin y lista refrescada (las encontradas aparecen
        // según avanza). Solo con la vista FM a la vista; consulta barata (sin E/S).
        if self.radio.view != View::Fm || self.win(Kind::Radio).is_none() {
            return;
        }
        let now = Instant::now();
        if self.radio.fm_status_at.is_some_and(|t| now.duration_since(t).as_millis() < FM_STATUS_MS) {
            return;
        }
        self.radio.fm_status_at = Some(now);
        let reg = &self.st.reg;
        let st = reg.inputs.iter().find(|p| p.id() == "in_sdr" && reg.is_enabled("in_sdr")).and_then(|p| p.directory_status());
        let was = self.radio.fm_scanning;
        let (active, text) = st.unwrap_or((false, String::new()));
        self.radio.fm_scanning = active;
        if active || was {
            if !text.is_empty() {
                self.radio.info = text;
            }
            if self.radio.rx.is_none() {
                self.radio.rx = Some(spawn_search(self.st.reg.clone(), String::new(), "in_sdr"));
            }
            self.mark(Kind::Radio);
        }
    }

    /// Emisoras FM: `scan` = barrer la banda (≈ 2 s con el RTL-SDR); si no, la caché.
    fn fm_load(&mut self, scan: bool) {
        self.radio.busy = Some(if scan { tr("Abriendo el RTL-SDR para barrer 87,5–108 MHz…").into() } else { tr("Cargando emisoras FM guardadas…").into() });
        self.radio.rx = Some(spawn_search(self.st.reg.clone(), if scan { FM_SCAN.into() } else { String::new() }, "in_sdr"));
        self.radio.sel = None;
        self.radio.marked.clear();
    }

    /// Carga las listas de Spotify (la primera vez abre el navegador para iniciar sesión).
    fn spotify_load(&mut self) {
        self.radio.busy = Some(tr("Conectando con Spotify… (la primera vez se abre el navegador para iniciar sesión)").into());
        self.radio.rx = Some(spawn_search(self.st.reg.clone(), String::new(), "in_spotify"));
        self.radio.sel = None;
        self.radio.marked.clear();
    }

    /// SoundCloud: sin texto, las listas del usuario (la primera vez abre el navegador para iniciar
    /// sesión); con texto, búsqueda en el catálogo.
    fn soundcloud_load(&mut self) {
        let q = self.radio.fields[0].text.trim().to_string();
        self.radio.busy = Some(if q.is_empty() { tr("Conectando con SoundCloud… (la primera vez se abre el navegador para iniciar sesión)").into() } else { tr("Buscando en SoundCloud…").into() });
        self.radio.rx = Some(spawn_search(self.st.reg.clone(), q, "in_soundcloud"));
        self.radio.sel = None;
        self.radio.marked.clear();
    }

    /// Comprueba las marcadas (Ctrl/Mayús+clic) o, si no hay, la lista visible (el grupo
    /// filtrado: búsqueda, país/región, categoría) hasta [`CHECK_MAX`].
    pub(super) fn radio_check(&mut self) {
        let urls: Vec<String> = if self.radio.marked.is_empty() {
            self.radio.rows().into_iter().map(|r| r.st.url).take(CHECK_MAX).collect()
        } else {
            self.radio.marked.iter().cloned().collect()
        };
        if urls.is_empty() {
            return;
        }
        self.radio.checking = (0, urls.len());
        self.radio.busy = Some(trf!("Comprobando 0/{}…", urls.len()));
        self.radio.rx = Some(spawn_check(self.st.reg.clone(), urls));
    }

    fn radio_selected(&self) -> Option<Station> {
        let u = self.radio.sel.as_ref()?;
        self.radio.rows_cache.iter().find(|r| &r.st.url == u).map(|r| r.st.clone())
    }

    /// «Copiar URL» / Ctrl+C: URL de las marcadas (una por línea, en el orden de la lista) o,
    /// si no hay, de la seleccionada.
    pub(super) fn radio_copy(&mut self) {
        let r = &self.radio;
        let urls: Vec<String> = if r.marked.is_empty() {
            r.sel.iter().cloned().collect()
        } else {
            r.rows_cache.iter().filter(|x| r.marked.contains(&x.st.url)).map(|x| x.st.url.clone()).collect()
        };
        self.radio.info = match urls.len() {
            0 => tr("Seleccione una emisora para copiar su URL").into(),
            n => match crate::clip::set_text(&urls.join("\n")) {
                Err(e) => trf!("No se pudo copiar: {}", e),
                Ok(()) if n == 1 => trf!("URL copiada: {}", urls[0]),
                Ok(()) => trf!("{} URL copiadas (una por línea)", n),
            },
        };
        self.mark(Kind::Radio);
    }

    fn radio_play(&mut self, add_only: bool) {
        let Some(s) = self.radio_selected() else { return };
        let p = PathBuf::from(&s.url);
        if add_only {
            let spotify = kinamp_core::url_scheme(&p) == Some("spotify");
            self.st.add_paths(vec![p]);
            if !spotify && soundcloud(&s.url).is_none() {
                self.st.msg(tr("EMISORA AÑADIDA"));
            }
        } else if let Some(list) = soundcloud(&s.url) {
            // Kinamp no reproduce SoundCloud: una lista enseña sus temas; un tema se abre en la web.
            if !list {
                super::info_card::open_web(&s.url);
            } else if self.radio.rx.is_none() {
                self.radio.view = View::SoundCloud;
                self.radio.fields[0].set("");
                self.radio.busy = Some(trf!("Cargando «{}»…", s.name));
                self.radio.rx = Some(spawn_open_list(self.st.reg.clone(), s.url.clone(), s.name.clone()));
                self.radio.sel = None;
                self.radio.marked.clear();
            }
            self.mark(Kind::Radio);
            return;
        } else if kinamp_core::url_scheme(&p) == Some("spotify") {
            // Listas/álbumes de Spotify: como «Abrir» (reemplazan la playlist).
            self.st.replace_paths(vec![p]);
        } else {
            // Emisora: suena ya, reutilizando el hueco de la emisora anterior (QA 05-12:
            // reproducir un favorito no debe ir encolando).
            self.st.play_stream(p);
        }
        self.mark(Kind::Main);
        self.mark(Kind::Pl);
    }

    /// Campo de texto con foco recibió Intro.
    pub(super) fn radio_submit(&mut self, id: u8) {
        match id {
            0 | 2 if self.radio.view == View::Directory => self.radio_search(),
            0 if self.radio.view == View::SoundCloud && self.radio.rx.is_none() => self.soundcloud_load(),
            0 if self.radio.view == View::Fm && parse_mhz(&self.radio.fields[0].text).is_some() => self.fm_tune(None),
            1 => {
                self.radio_commit_edit();
                self.focus = None;
            }
            _ => {}
        }
    }

    /// Termina de renombrar la carpeta (nombre vacío = el de antes).
    fn radio_commit_edit(&mut self) {
        let Some(id) = self.radio.editing.take() else { return };
        let t = self.radio.fields[1].text.clone();
        if self.radio.store.rename_folder(id, &t).is_some() {
            self.radio.info = trf!("Carpeta: {}", self.radio.store.path(id));
            self.radio.save();
        }
        self.radio.fields[1].set("");
        self.mark(Kind::Radio);
    }

    /// Campo de nombre en el sitio de la carpeta, con el nombre seleccionado.
    fn radio_start_rename(&mut self, id: u32) {
        self.radio_commit_edit();
        let Some(name) = self.radio.store.folder(id).map(|f| f.name.clone()) else { return };
        self.radio.editing = Some(id);
        let f = &mut self.radio.fields[1];
        f.set(&name);
        f.all = true;
        self.focus = Some((Kind::Radio, 1));
        self.radio.reveal_nav = true;
        if let Some(w) = self.win(Kind::Radio) {
            w.window.focus_window();
        }
        self.mark(Kind::Radio);
    }

    fn radio_set_sort(&mut self, col: u8, desc: bool) {
        let slot = self.radio.sort_slot();
        self.radio.sort[slot] = (col, desc);
        self.st.cfg.radio_sort[slot] = col;
        self.st.cfg.radio_sort_desc[slot] = desc;
        self.st.dirty_cfg = true;
    }

    /// Emisoras a las que se aplica una orden: las marcadas o, si no hay, la seleccionada.
    fn radio_targets(&self) -> Vec<Station> {
        let r = &self.radio;
        if r.marked.is_empty() {
            self.radio_selected().into_iter().collect()
        } else {
            r.rows_cache.iter().filter(|x| r.marked.contains(&x.st.url)).map(|x| x.st.clone()).collect()
        }
    }

    /// Menú «Mover a…»: carpetas en árbol. `folder` = mover esa carpeta (sin ella ni sus
    /// descendientes como destino); `None` = mover las emisoras de la selección.
    fn radio_folder_menu(&mut self, folder: Option<u32>) {
        let s = &self.radio.store;
        let cur = match folder {
            Some(src) => s.folder(src).map(|f| f.parent),
            None => {
                let t = self.radio_targets();
                let fs: Vec<u32> = t.iter().filter_map(|x| s.favorites.iter().find(|f| f.url == x.url).map(|f| f.folder)).collect();
                fs.first().copied().filter(|&f0| fs.len() == t.len() && fs.iter().all(|&f| f == f0))
            }
        };
        let mk = |id: u32| Action::RadioAct(match folder {
            Some(src) => RAct::FolderTo(src, id),
            None => RAct::StationsTo(id),
        });
        let mut v = vec![MenuItem::header(tr("Mover a:")), MenuItem::check(tr("Favoritos (sin carpeta)"), cur == Some(ROOT), mk(ROOT))];
        for (id, d) in s.tree() {
            if folder.is_some_and(|src| s.is_within(id, src)) {
                continue;
            }
            let name = s.folder(id).map(|f| f.name.clone()).unwrap_or_default();
            v.push(MenuItem::check(&format!("{}{}", "      ".repeat(d + 1), name), cur == Some(id), mk(id)));
        }
        self.open_menu(v);
    }

    /// Clic derecho: menú de la emisora (o de las marcadas) o de la carpeta.
    pub(super) fn radio_context(&mut self, x: f32, y: f32) {
        let Ctl::Ui(i) = self.ui_hit(Kind::Radio, x, y) else { return };
        let Some((_, _, h)) = self.prefs.hits.get(i as usize).cloned() else { return };
        let a = Action::RadioAct;
        let mut v: Vec<MenuItem> = Vec::new();
        match h {
            Hit::RRow(vi) | Hit::RStar(vi) => {
                let Some(row) = self.radio.rows_cache.get(vi).cloned() else { return };
                if !self.radio.marked.contains(&row.st.url) {
                    self.radio.marked.clear();
                    self.radio.sel = Some(row.st.url.clone());
                }
                let t = self.radio_targets();
                let all_fav = t.iter().all(|s| self.radio.store.is_fav(&s.url));
                v.push(MenuItem::header(&if t.len() == 1 { row.st.name.clone() } else { trf!("{} emisoras", t.len()) }));
                v.push(MenuItem::new(tr("Reproducir"), a(RAct::Play)));
                v.push(MenuItem::new(tr("Añadir a lista"), a(RAct::Add)));
                v.push(MenuItem::new(tr("Copiar URL\tCtrl+C"), a(RAct::Copy)));
                v.push(MenuItem::sep());
                v.push(if all_fav { MenuItem::new(tr("Quitar de favoritos"), a(RAct::Fav(false))) } else { MenuItem::new(tr("Añadir a favoritos"), a(RAct::Fav(true))) });
                v.push(MenuItem::new(tr("Mover a carpeta…"), a(RAct::MoveMenu)));
                v.push(MenuItem::new(tr("Nueva carpeta con la selección"), a(RAct::NewFolderWith)));
                if matches!(self.radio.view, View::Favorites(_)) && self.radio.sort_now().0 == 0 && all_fav && t.len() == 1 {
                    v.push(MenuItem::sep());
                    v.push(MenuItem::new(tr("Subir"), a(RAct::Step(-1))));
                    v.push(MenuItem::new(tr("Bajar"), a(RAct::Step(1))));
                }
            }
            Hit::RNav(n) => match self.radio.nav_view(n) {
                Some(View::Favorites(None)) => {
                    v.push(MenuItem::header(tr("Favoritos")));
                    v.push(MenuItem::new(tr("Nueva carpeta"), a(RAct::NewFolder(ROOT))));
                }
                Some(View::Favorites(Some(id))) => {
                    v.push(MenuItem::header(&self.radio.store.path(id)));
                    v.push(MenuItem::new(tr("Nueva subcarpeta"), a(RAct::NewFolder(id))));
                    v.push(MenuItem::new(tr("Renombrar"), a(RAct::Rename(id))));
                    v.push(MenuItem::new(tr("Mover a…"), a(RAct::FolderMenu(id))));
                    v.push(MenuItem::new(tr("Subir"), a(RAct::FolderStep(id, -1))));
                    v.push(MenuItem::new(tr("Bajar"), a(RAct::FolderStep(id, 1))));
                    v.push(MenuItem::sep());
                    v.push(MenuItem::new(tr("Borrar carpeta (sus emisoras pasan a la superior)"), a(RAct::DeleteFolder(id))));
                }
                _ => return,
            },
            _ => return,
        }
        self.open_menu(v);
        self.mark(Kind::Radio);
    }

    /// Órdenes del menú contextual y de los botones de carpetas.
    pub(super) fn radio_act(&mut self, a: RAct) {
        match a {
            RAct::Play => self.radio_play(false),
            RAct::Add => self.radio_play(true),
            RAct::Copy => self.radio_copy(),
            RAct::Fav(add) => {
                for s in self.radio_targets() {
                    if self.radio.store.is_fav(&s.url) != add {
                        self.radio.toggle_fav(&s);
                    }
                }
            }
            RAct::MoveMenu => self.radio_folder_menu(None),
            RAct::StationsTo(id) => {
                let t = self.radio_targets();
                if !t.is_empty() {
                    self.radio.move_to(&t, id, None);
                }
            }
            RAct::NewFolderWith => {
                let t = self.radio_targets();
                let parent = self.radio.cur_folder();
                let id = self.radio.store.new_folder(parent, tr("Nueva carpeta"));
                self.radio.move_to(&t, id, None);
                self.radio_start_rename(id);
            }
            RAct::Step(d) => {
                self.radio.station_step(d);
            }
            RAct::NewFolder(parent) => {
                let id = self.radio.store.new_folder(parent, tr("Nueva carpeta"));
                self.radio.save();
                self.radio_start_rename(id);
            }
            RAct::Rename(id) => self.radio_start_rename(id),
            RAct::FolderMenu(id) => self.radio_folder_menu(Some(id)),
            RAct::FolderTo(id, parent) => {
                if self.radio.store.move_folder(id, parent, None) {
                    self.radio.save();
                }
            }
            RAct::FolderStep(id, d) => {
                if self.radio.store.folder_step(id, d) {
                    self.radio.save();
                }
            }
            RAct::DeleteFolder(id) => {
                let parent = self.radio.store.folder(id).map(|f| f.parent);
                let name = self.radio.store.path(id);
                if self.radio.editing == Some(id) {
                    self.radio.editing = None;
                    self.focus = None;
                }
                let n = self.radio.store.delete_folder(id);
                if self.radio.view == View::Favorites(Some(id)) {
                    self.radio.view = View::Favorites(parent.filter(|&p| p != ROOT));
                }
                self.radio.save();
                self.radio.info = trf!("Carpeta «{}» borrada; {} emisoras pasan a la carpeta superior", name, n);
            }
        }
        self.mark(Kind::Radio);
    }

    pub(super) fn radio_hit(&mut self, h: Hit) {
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        let r = &mut self.radio;
        match h {
            Hit::RNav(i) => {
                let Some(v) = r.nav_view(i) else { return };
                // Doble clic en una carpeta: renombrarla.
                if let View::Favorites(Some(id)) = v {
                    let key = format!("\u{1}{id}");
                    let now = Instant::now();
                    let dbl = r.view == v && r.last_click.as_ref().is_some_and(|(u, t)| *u == key && now.duration_since(*t).as_millis() < 400);
                    r.last_click = if dbl { None } else { Some((key, now)) };
                    if dbl {
                        self.radio_start_rename(id);
                        return;
                    }
                }
                r.view = v;
                r.scroll = 0;
                r.sel = None;
                r.marked.clear();
                r.fields[0].set("");
                if r.view == View::Spotify && r.spotify.is_empty() && r.rx.is_none() {
                    self.spotify_load();
                } else if r.view == View::SoundCloud && r.rx.is_none() {
                    self.soundcloud_load();
                } else if r.view == View::Fm {
                    if r.rx.is_none() {
                        self.fm_load(false);
                    } else {
                        r.fm_pending = true;
                    }
                }
            }
            Hit::RSearch => {
                if r.view == View::Spotify {
                    self.spotify_load();
                } else if r.view == View::SoundCloud {
                    if r.rx.is_none() {
                        self.soundcloud_load();
                    }
                } else if r.view == View::Fm && r.fm_scanning {
                    if r.rx.is_none() {
                        r.busy = Some(tr("Deteniendo el barrido…").into());
                        r.rx = Some(spawn_search(self.st.reg.clone(), FM_STOP.into(), "in_sdr"));
                    }
                } else if r.view == View::Fm {
                    self.fm_load(true);
                } else if r.view == View::Directory {
                    self.radio_search();
                } else {
                    r.fields[0].set("");
                }
            }
            Hit::RRow(i) => {
                let Some(row) = r.rows_cache.get(i).cloned() else { return };
                let now = Instant::now();
                let dbl = r.last_click.as_ref().is_some_and(|(u, t)| *u == row.st.url && now.duration_since(*t).as_millis() < 400);
                r.last_click = if dbl { None } else { Some((row.st.url.clone(), now)) };
                if ctrl {
                    if !r.marked.remove(&row.st.url) {
                        r.marked.insert(row.st.url.clone());
                    }
                } else if shift {
                    let anchor = r.sel.as_ref().and_then(|u| r.rows_cache.iter().position(|x| &x.st.url == u)).unwrap_or(i);
                    let (a, b) = (anchor.min(i), anchor.max(i));
                    r.marked = r.rows_cache[a..=b].iter().map(|x| x.st.url.clone()).collect();
                } else {
                    r.marked.clear();
                }
                let dbl = dbl && !ctrl && !shift;
                if !shift {
                    r.sel = Some(row.st.url.clone());
                }
                r.info = match r.check_of(&row.st) {
                    (Status::Unknown, _) | (_, 0) => trf!("{} · sin comprobar", row.st.name),
                    (s, at) => trf!("{} · comprobada {}: {}", row.st.name, ago(at), match s {
                            Status::Online(0) => tr("en línea").to_string(),
                            Status::Online(ms) => trf!("en línea ({} ms)", ms),
                            _ => tr("caída").into(),
                        })
                };
                if dbl {
                    self.radio_play(false);
                }
            }
            Hit::RStar(i) => {
                if let Some(row) = r.rows_cache.get(i).cloned() {
                    r.toggle_fav(&row.st);
                }
            }
            Hit::RPlay => self.radio_play(false),
            Hit::RTune => self.fm_tune(None),
            Hit::RStep(d) => self.fm_tune(Some(d)),
            Hit::RAdd => self.radio_play(true),
            Hit::RFav => {
                if let Some(s) = self.radio_selected() {
                    self.radio.toggle_fav(&s);
                }
            }
            Hit::RCheck => self.radio_check(),
            Hit::RPurge => {
                let n = r.purge_offline();
                r.info = trf!("{} emisoras caídas quitadas de favoritos", n);
            }
            Hit::RCodec(d) => r.codec = (r.codec as i32 + d as i32).rem_euclid(CODECS.len() as i32) as usize,
            Hit::RBitrate(d) => r.min_br = (r.min_br as i32 + d as i32).rem_euclid(MIN_BR.len() as i32) as usize,
            Hit::RSort(d) => {
                let c = (r.sort_now().0 as i32 + d as i32).rem_euclid(SORT_COLS.len() as i32) as u8;
                self.radio_set_sort(c, c == 3);
            }
            Hit::RCol(c) => {
                // Primer clic: ascendente (kbps: de más a menos); segundo: al revés; tercero:
                // vuelve al orden natural de la vista.
                let (cur, desc) = r.sort_now();
                let def = c == 3;
                let (nc, nd) = if cur != c {
                    (c, def)
                } else if desc == def {
                    (c, !def)
                } else {
                    (0, false)
                };
                self.radio_set_sort(nc, nd);
            }
            Hit::RHideOff => r.hide_offline = !r.hide_offline,
            Hit::RCat(d) => {
                if let Some(s) = self.radio_selected().filter(|s| self.radio.store.is_fav(&s.url)) {
                    let st = &self.radio.store;
                    let cur = st.favorites.iter().find(|f| f.url == s.url).map_or(ROOT, |f| f.folder);
                    let opts: Vec<u32> = std::iter::once(ROOT).chain(st.tree().into_iter().map(|t| t.0)).collect();
                    let i = opts.iter().position(|&c| c == cur).unwrap_or(0) as i32;
                    let n = opts[(i + d as i32).rem_euclid(opts.len() as i32) as usize];
                    self.radio.move_to(&[s], n, None);
                }
            }
            Hit::RNewCat => {
                let p = r.cur_folder();
                self.radio_act(RAct::NewFolder(p));
            }
            Hit::RMove(d) => self.radio_act(RAct::Step(d)),
            Hit::RMoveTo => self.radio_act(RAct::MoveMenu),
            Hit::RCopy => self.radio_copy(),
            _ => {}
        }
        self.mark(Kind::Radio);
    }

    pub(super) fn radio_wheel(&mut self, d: f32) {
        let cur = self.win(Kind::Radio).map(|w| w.cursor).unwrap_or((-1.0, -1.0));
        let nav = self.radio.nav_area.is_some_and(|r| r.contains(cur.0 as i32, cur.1 as i32));
        let (n, vis) = if nav { (self.radio.nav_total, self.radio.nav_rows) } else { (self.radio.rows_cache.len(), self.radio.list_rows) };
        let max = n.saturating_sub(vis);
        let s = self.radio.scroll_mut(nav as u8);
        *s = if d > 0.0 { s.saturating_sub(3) } else { (*s + 3).min(max) };
        self.mark(Kind::Radio);
    }

    /// Tamaño guardado (unidades), no menor que el mínimo.
    pub(super) fn radio_size(&self) -> (i32, i32) {
        let [w, h] = self.st.cfg.radio_size;
        (w.max(RADIO_SIZE_MIN[0]), h.max(RADIO_SIZE_MIN[1]))
    }

    /// Esquina inferior derecha (unidades): arrastrar cambia el tamaño.
    pub(super) fn radio_grip(&self, x: f32, y: f32) -> bool {
        self.win(Kind::Radio).is_some_and(|w| x >= (w.lw - GRIP) as f32 && y >= (w.lh - GRIP) as f32)
    }

    /// Control bajo el puntero: esquina, barras de desplazamiento o regiones activas.
    pub(super) fn radio_ctl(&self, x: f32, y: f32) -> Ctl {
        if self.radio_grip(x, y) {
            return Ctl::RadioResize;
        }
        for (i, b) in self.radio.bars.iter().enumerate() {
            if let Some(b) = b
                && b.track.contains(x as i32, y as i32)
            {
                return Ctl::RadioScroll(i as u8);
            }
        }
        self.ui_hit(Kind::Radio, x, y)
    }

    pub(super) fn radio_press(&mut self, ctl: Ctl, x: f32, y: f32) {
        match ctl {
            Ctl::RadioResize => {
                if let Some(w) = self.win(Kind::Radio) {
                    let (lw, lh) = (w.lw as f32, w.lh as f32);
                    self.set_press_vals((lw - x) as f64, (lh - y) as f64);
                }
            }
            // Pulgar: arrastrar (v0 = punto agarrado, v1 = 1). Pista: página arriba/abajo.
            Ctl::RadioScroll(i) => {
                let Some(b) = self.radio.bars[i as usize] else { return };
                let s = *self.radio.scroll_mut(i);
                let (ty, th) = b.thumb(s);
                if y >= ty as f32 && y < (ty + th) as f32 {
                    self.set_press_vals((y - ty as f32) as f64, 1.0);
                } else {
                    let page = b.vis.saturating_sub(1).max(1);
                    *self.radio.scroll_mut(i) = if y < ty as f32 { s.saturating_sub(page) } else { (s + page).min(b.max()) };
                }
                self.mark(Kind::Radio);
            }
            // Posible arrastre: filas (a una carpeta o, en favoritos, a otro puesto) y carpetas.
            Ctl::Ui(i) => {
                let r = &self.radio;
                let drag = match self.prefs.hits.get(i as usize).map(|h| h.2.clone()) {
                    Some(Hit::RRow(vi)) => r.rows_cache.get(vi).map(|row| {
                        Drag::Stations(if r.marked.contains(&row.st.url) {
                            r.rows_cache.iter().filter(|x| r.marked.contains(&x.st.url)).map(|x| x.st.clone()).collect()
                        } else {
                            vec![row.st.clone()]
                        })
                    }),
                    Some(Hit::RNav(n)) => match r.nav_view(n) {
                        Some(View::Favorites(Some(id))) => Some(Drag::Folder(id)),
                        _ => None,
                    },
                    _ => None,
                };
                self.radio.drag = drag;
            }
            _ => {}
        }
    }

    pub(super) fn radio_drag(&mut self, ctl: Ctl, x: f32, y: f32) {
        match ctl {
            Ctl::RadioResize => {
                let (_, _, ox, oy) = self.press_vals();
                let (lw, lh) = self.snap_size(Kind::Radio, x + ox as f32, y + oy as f32, RADIO_SIZE_MIN);
                self.resize_win(Kind::Radio, lw, lh);
                self.st.cfg.radio_size = [lw, lh];
                self.st.dirty_cfg = true;
            }
            Ctl::RadioScroll(i) => {
                let (_, _, off, grab) = self.press_vals();
                if grab > 0.5
                    && let Some(b) = self.radio.bars[i as usize]
                {
                    *self.radio.scroll_mut(i) = b.scroll_at(y - off as f32);
                }
            }
            _ => {}
        }
    }

    /// Destino de lo arrastrado bajo (x, y): destino, rectángulo y marca (−1 línea arriba,
    /// 0 recuadro, 1 línea abajo).
    fn radio_target(&self, x: f32, y: f32) -> Option<(Target, Rect, i8)> {
        let drag = self.radio.drag.as_ref()?;
        let Ctl::Ui(i) = self.ui_hit(Kind::Radio, x, y) else { return None };
        let (_, r, h) = self.prefs.hits.get(i as usize)?.clone();
        let s = &self.radio.store;
        let rel = (y - r.y as f32) / r.h.max(1) as f32;
        match (drag, h) {
            (Drag::Folder(src), Hit::RNav(n)) => {
                let src = *src;
                let View::Favorites(t) = self.radio.nav_view(n)? else { return None };
                let Some(id) = t else { return Some((Target::Into(ROOT), r, 0)) };
                if s.is_within(id, src) {
                    return None;
                }
                let parent = s.folder(id)?.parent;
                if rel < 0.3 {
                    Some((Target::Among { parent, before: Some(id) }, r, -1))
                } else if rel > 0.7 {
                    let sib: Vec<u32> = s.children(parent).into_iter().filter(|&c| c != src).collect();
                    let before = sib.iter().position(|&c| c == id).and_then(|p| sib.get(p + 1).copied());
                    Some((Target::Among { parent, before }, r, 1))
                } else {
                    Some((Target::Into(id), r, 0))
                }
            }
            (Drag::Stations(_), Hit::RNav(n)) => match self.radio.nav_view(n)? {
                View::Favorites(t) => Some((Target::Into(t.unwrap_or(ROOT)), r, 0)),
                _ => None,
            },
            (Drag::Stations(v), Hit::RRow(vi) | Hit::RStar(vi)) => {
                if !matches!(self.radio.view, View::Favorites(_)) || self.radio.sort_now().0 != 0 {
                    return None;
                }
                let row = self.radio.rows_cache.get(vi)?;
                if v.iter().any(|x| x.url == row.st.url) || !v.iter().all(|x| s.is_fav(&x.url)) {
                    return None;
                }
                let folder = s.favorites.iter().find(|f| f.url == row.st.url)?.folder;
                let after = rel > 0.5;
                let line = self.radio.list_area.map_or(r, |l| Rect::new(l.x, r.y, l.w - SB, r.h));
                Some((Target::Next { url: row.st.url.clone(), after, folder }, line, if after { 1 } else { -1 }))
            }
            _ => None,
        }
    }

    /// Soltar el botón: si se estaba arrastrando, mueve y devuelve `true` (no es un clic).
    pub(super) fn radio_release(&mut self, x: f32, y: f32, moved: bool) -> bool {
        if self.radio.drag.is_none() {
            return false;
        }
        let (x0, y0, _, _) = self.press_vals_last;
        if !moved || (x - x0).abs() + (y - y0).abs() < DRAG_MIN {
            self.radio.drag = None;
            return false;
        }
        let t = self.radio_target(x, y);
        let Some(drag) = self.radio.drag.take() else { return false };
        match (drag, t.map(|t| t.0)) {
            (Drag::Folder(src), Some(Target::Into(p))) => {
                if self.radio.store.move_folder(src, p, None) {
                    self.radio.save();
                }
            }
            (Drag::Folder(src), Some(Target::Among { parent, before })) => {
                if self.radio.store.move_folder(src, parent, before) {
                    self.radio.save();
                }
            }
            (Drag::Stations(v), Some(Target::Into(f))) => {
                self.radio.move_to(&v, f, None);
            }
            (Drag::Stations(v), Some(Target::Next { url, after, folder })) => {
                self.radio.move_to(&v, folder, Some((url.as_str(), after)));
            }
            _ => {}
        }
        self.mark(Kind::Radio);
        true
    }

    /// Barra de desplazamiento `idx` (0 lista, 1 columna izquierda) en `track`.
    #[allow(clippy::too_many_arguments)]
    fn radio_bar(&mut self, cv: &mut Canvas, idx: usize, track: Rect, total: usize, vis: usize, scroll: usize, z: f32) {
        let st = self.gen_style();
        let b = Bar { track, total, vis };
        cv.fill(track.scale(z), lerp_color(st.list_bg, st.divider, 0.35));
        let (ty, th) = b.thumb(scroll);
        let hot = self.pressed(Kind::Radio, Ctl::RadioScroll(idx as u8));
        cv.fill(Rect::new(track.x + 1, ty, track.w - 2, th).scale(z), if hot { lerp_color(st.divider, st.list_fg, 0.4) } else { st.divider });
        self.radio.bars[idx] = Some(b);
    }

    pub(super) fn draw_radio(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::Radio).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::Radio);
        // Renombrando y el foco se fue a otro sitio (clic fuera): vale lo escrito.
        if self.radio.editing.is_some() && self.focus != Some((Kind::Radio, 1)) {
            self.radio_commit_edit();
        }
        let (w, h) = self.win(Kind::Radio).map(|w| (w.lw, w.lh)).unwrap_or_else(|| self.radio_size());
        let c = self.gen_frame(cv, Kind::Radio, tr("RadioCast"), z, w, h);
        let st = self.gen_style();
        let k = Kind::Radio;
        // Ayuda de cada control (rectángulo, texto): se muestra la del que está bajo el puntero.
        let mut tips: Vec<(Rect, &str)> = Vec::new();
        // Navegación: vistas fijas y, bajo «Favoritos», el árbol de carpetas.
        let nav = Rect::new(c.x + 4, c.y + 4, NAV_W, c.h - 8);
        cv.fill(nav.scale(z), st.list_bg);
        let tree = self.radio.store.tree();
        // (texto, activa, sangría, carpeta)
        let mut items: Vec<(String, bool, i32, Option<u32>)> = vec![
            (tr("Directorio").into(), self.radio.view == View::Directory, 0, None),
            (trf!("Spotify: mis listas ({})", self.radio.spotify.len()), self.radio.view == View::Spotify, 0, None),
            (tr("SoundCloud").into(), self.radio.view == View::SoundCloud, 0, None),
            (trf!("Radio FM (SDR) ({})", self.radio.fm.len()), self.radio.view == View::Fm, 0, None),
            (trf!("Favoritos ({})", self.radio.store.favorites.len()), self.radio.view == View::Favorites(None), 0, None),
        ];
        for &(id, depth) in &tree {
            let name = self.radio.store.folder(id).map(|f| f.name.clone()).unwrap_or_default();
            let n = self.radio.store.count_in(id);
            items.push((format!("{name} ({n})"), self.radio.view == View::Favorites(Some(id)), 10 + depth.min(8) as i32 * 10, Some(id)));
        }
        let nrows = ((nav.h - 4) / ROW).max(1) as usize;
        let total = items.len();
        if self.radio.reveal_nav {
            self.radio.reveal_nav = false;
            if let Some(p) = self.radio.editing.and_then(|e| tree.iter().position(|t| t.0 == e)) {
                let i = p + NAV_FIXED;
                if i < self.radio.nav_scroll {
                    self.radio.nav_scroll = i;
                } else if i >= self.radio.nav_scroll + nrows {
                    self.radio.nav_scroll = i + 1 - nrows;
                }
            }
        }
        self.radio.nav_scroll = self.radio.nav_scroll.min(total.saturating_sub(nrows));
        (self.radio.nav_rows, self.radio.nav_total, self.radio.nav_area) = (nrows, total, Some(nav));
        let nav_bar = total > nrows;
        let iw = nav.w - if nav_bar { SB } else { 0 };
        let ns = self.radio.nav_scroll;
        for (i, (t, on, indent, folder)) in items.iter().enumerate().skip(ns).take(nrows) {
            let r = Rect::new(nav.x, nav.y + 2 + (i - ns) as i32 * ROW, iw, ROW);
            if *on {
                cv.fill(r.scale(z), st.sel_bg);
            }
            let fg = if *on { st.sel_fg } else { st.list_fg };
            let mut tx = r.x + 6 + indent;
            if folder.is_some() {
                // Icono de carpeta (dibujado).
                let ic = with_alpha(fg, 150);
                cv.fill(Rect::new(tx, r.y + 4, 4, 2).scale(z), ic);
                cv.fill(Rect::new(tx, r.y + 5, 10, 8).scale(z), ic);
                tx += 14;
            }
            if folder.is_some() && *folder == self.radio.editing {
                let f1 = self.radio.fields[1].clone();
                self.gen_field(cv, k, Rect::new(tx - 3, r.y + 1, (r.x + r.w - tx + 1).max(30), ROW - 2), 1, &f1, "", z);
                continue;
            }
            let t = self.ellipsize_right(t, (r.x + r.w - tx - 4) as f32, z);
            self.label_sz(cv, &t, tx, r.y, ROW, z, fg, 12.0);
            self.push_hit(k, r, Hit::RNav(i));
            tips.push((
                r,
                match i {
                    0 => tr("Todas las emisoras del catálogo: data/emisoras/*.json más sus altas y correcciones en emisoras.json"),
                    1 => tr("Sus listas de Spotify (cuenta Premium; la primera vez pide iniciar sesión)"),
                    2 => tr("Sus listas, álbumes y «me gusta» de SoundCloud, y búsqueda. Necesita un Client ID propio. Los temas se abren en la web de SoundCloud"),
                    3 => tr("Emisoras FM del barrido con un RTL-SDR"),
                    4 => tr("Todas las favoritas (estrella). Clic derecho: carpeta nueva. Arrastre emisoras aquí para sacarlas de su carpeta"),
                    _ => tr("Favoritas de esta carpeta y sus subcarpetas. Clic derecho: crear, renombrar, mover o borrar; doble clic: renombrar. Arrastre emisoras o carpetas encima para meterlas, o al borde para colocar la carpeta antes o después"),
                },
            ));
        }
        if nav_bar {
            self.radio_bar(cv, 1, Rect::new(nav.x + nav.w - SB, nav.y + 2, SB, nrows as i32 * ROW), total, nrows, ns, z);
        } else {
            self.radio.bars[1] = None;
        }
        // Panel derecho.
        let x0 = nav.x + nav.w + 8;
        let rw = c.x + c.w - 4 - x0;
        let dir = self.radio.view == View::Directory;
        let sc = self.radio.view == View::SoundCloud;
        let spot = self.radio.view == View::Spotify || sc;
        let fmv = self.radio.view == View::Fm;
        let favv = matches!(self.radio.view, View::Favorites(_));
        let mut y = c.y + 4;
        let f0 = self.radio.fields[0].clone();
        // FM: tres botones más (−0,1 / +0,1 MHz y Sintonizar).
        let extra = if fmv { 3 * 76 } else if !spot { 166 } else { 0 };
        self.gen_field(cv, k, Rect::new(x0, y, rw - 90 - extra, 20), 0, &f0, if dir { tr("Buscar emisoras (nombre o género)…") } else if sc { tr("Buscar en SoundCloud (vacío = mis listas)…") } else if spot { tr("Filtrar mis listas…") } else if fmv { tr("Frecuencia (98.4) para sintonizar, o filtro…") } else { tr("Filtrar favoritos…") }, z);
        tips.push((
            Rect::new(x0, y, rw - 90 - extra, 20),
            if dir {
                tr("Texto a buscar en nombre, género o lugar; Intro o «Buscar». Vacío = todo el catálogo")
            } else if sc {
                tr("Busca temas, listas y álbumes en SoundCloud; Intro o «Buscar». Vacío = sus listas")
            } else if spot {
                tr("Filtra sus listas por nombre")
            } else if fmv {
                tr("Frecuencia en MHz (Intro sintoniza) o texto para filtrar la lista")
            } else {
                tr("Filtra los favoritos por nombre, género o carpeta")
            },
        ));
        if !fmv && !spot {
            let f2 = self.radio.fields[2].clone();
            self.gen_field(cv, k, Rect::new(x0 + rw - 90 - extra + 6, y, 160, 20), 2, &f2, tr("País/región: ES, ES/Valencia…"), z);
            tips.push((Rect::new(x0 + rw - 90 - extra + 6, y, 160, 20), tr("País (ES, España, FR…) y/o región: «ES/Valencia», «Cataluña». Vacío = todos")));
        }
        if fmv {
            let bx = x0 + rw - 90 - extra + 6;
            self.gen_button(cv, k, Rect::new(bx, y, 70, 20), "« −0,1", z, true, Hit::RStep(-1));
            self.gen_button(cv, k, Rect::new(bx + 76, y, 70, 20), "+0,1 »", z, true, Hit::RStep(1));
            self.gen_button(cv, k, Rect::new(bx + 152, y, 70, 20), tr("Sintonizar"), z, true, Hit::RTune);
            tips.extend([
                (Rect::new(bx, y, 70, 20), tr("Baja 100 kHz desde la emisora que suena (o la escrita/seleccionada)")),
                (Rect::new(bx + 76, y, 70, 20), tr("Sube 100 kHz desde la emisora que suena (o la escrita/seleccionada)")),
                (Rect::new(bx + 152, y, 70, 20), tr("Sintoniza la frecuencia escrita o la emisora seleccionada")),
            ]);
        }
        self.gen_button(cv, k, Rect::new(x0 + rw - 84, y, 84, 20), if dir || (sc && !f0.text.trim().is_empty()) { tr("Buscar") } else if sc { tr("Mis listas") } else if spot { tr("Actualizar") } else if fmv && self.radio.fm_scanning { tr("Detener barrido") } else if fmv { tr("Barrer banda") } else { tr("Limpiar") }, z, true, Hit::RSearch);
        tips.push((
            Rect::new(x0 + rw - 84, y, 84, 20),
            if dir {
                tr("Busca en el catálogo con el texto y el país/región")
            } else if sc {
                tr("Con texto, busca en SoundCloud; sin él, vuelve a sus listas")
            } else if spot {
                tr("Vuelve a cargar sus listas de Spotify")
            } else if fmv && self.radio.fm_scanning {
                tr("Detiene el barrido de la banda FM")
            } else if fmv {
                tr("Recorre 87,5–108 MHz con el RTL-SDR y guarda las emisoras encontradas")
            } else {
                tr("Borra el texto del filtro")
            },
        ));
        y += 26;
        let sw = 118;
        let (scol, sdesc) = self.radio.sort_now();
        let sort = if scol == 0 { tr(natural_label(self.radio.view)).to_string() } else { format!("{}, {}", tr(SORT_COLS[scol as usize]), if sdesc { tr("desc.") } else { tr("asc.") }) };
        let (codec, br) = (tr(CODECS[self.radio.codec]), MIN_BR[self.radio.min_br]);
        self.gen_stepper(cv, k, Rect::new(x0, y, sw, 18), &trf!("Códec: {}", codec), z, Hit::RCodec(-1), Hit::RCodec(1));
        let brs = if br == 0 { tr("kbps: todos").to_string() } else { trf!("≥ {} kbps", br) };
        self.gen_stepper(cv, k, Rect::new(x0 + sw + 6, y, sw, 18), &brs, z, Hit::RBitrate(-1), Hit::RBitrate(1));
        self.gen_stepper(cv, k, Rect::new(x0 + 2 * (sw + 6), y, sw + 52, 18), &trf!("Orden: {}", sort), z, Hit::RSort(-1), Hit::RSort(1));

        let ho = self.radio.hide_offline;
        self.gen_check(cv, k, x0 + 3 * (sw + 6) + 58, y, 18, tr("Ocultar caídas"), ho, z, Hit::RHideOff);
        tips.extend([
            (Rect::new(x0, y, sw, 18), tr("Muestra solo emisoras con este códec (‹ › lo cambia)")),
            (Rect::new(x0 + sw + 6, y, sw, 18), tr("Bitrate mínimo en kbps (‹ › lo cambia)")),
            (Rect::new(x0 + 2 * (sw + 6), y, sw + 52, 18), tr("Orden de la lista (‹ › lo cambia; también clic en la cabecera de una columna). Popularidad = orden del catálogo; en favoritos, Manual = el suyo (arrastrando o con Subir/Bajar)")),
            (Rect::new(x0 + 3 * (sw + 6) + 56, y, 110, 18), tr("Oculta las emisoras cuya última comprobación falló")),
        ]);
        y += 24;
        // Lista.
        let bottom_h = if dir { 54 } else { 78 };
        let list = Rect::new(x0, y, rw, c.y + c.h - bottom_h - y);
        self.radio.list_area = Some(list);
        cv.fill(list.scale(z), st.list_bg);
        // (título, ancho (0 = el resto), columna de orden)
        let cols: [(&str, i32, u8); 6] = [("", 18, 0), (tr("Nombre"), 0, 1), (tr("Códec"), 52, 2), ("kbps", 40, 3), (tr("País"), 36, 4), (tr("Estado"), 64, 5)];
        let fixed: i32 = cols.iter().map(|c| c.1).sum();
        let name_w = list.w - fixed - 6 - SB;
        let hdr = Rect::new(list.x, list.y, list.w, 16);
        cv.fill(hdr.scale(z), st.hdr_bg);
        let mut cx = list.x + 4;
        // La estrella se dibuja como polígono: las fuentes de sistema (Segoe UI) no traen U+2605.
        cv.star((list.x as f32 + 8.0) * z, (hdr.y as f32 + 8.0) * z, 5.0 * z, st.hdr_fg, true);
        for (t, cw, id) in cols {
            let cw = if cw == 0 { name_w } else { cw };
            self.label_sz(cv, t, cx, hdr.y, 16, z, st.hdr_fg, 11.0);
            if id > 0 {
                if id == scol {
                    let tw = self.text_w(t, z, 11.0);
                    tri(cv, (cx + tw + 6) as f32 * z, (hdr.y as f32 + 8.0) * z, 3.0 * z, !sdesc, st.hdr_fg);
                }
                let hr = Rect::new(cx - 3, hdr.y, cw, 16);
                self.push_hit(k, hr, Hit::RCol(id));
                tips.push((hr, tr("Ordena por esta columna; otro clic invierte el orden y un tercero vuelve al orden natural")));
            }
            cx += cw;
        }
        // Cada movimiento del ratón redibuja: se reutilizan las filas si nada de lo que las
        // determina ha cambiado (67 000 filas: ≈ 30 ms por `rows()` frente a < 0,1 ms).
        let key = self.radio.rows_key();
        let rows = if key == self.radio.rows_key && !self.radio.rows_cache.is_empty() {
            std::mem::take(&mut self.radio.rows_cache)
        } else {
            self.radio.rows_key = key;
            self.radio.rows()
        };
        let nrows = ((list.h - 18) / ROW).max(1) as usize;
        self.radio.list_rows = nrows;
        self.radio.scroll = self.radio.scroll.min(rows.len().saturating_sub(nrows));
        let sel = self.radio.sel.clone();
        for (vi, row) in rows.iter().enumerate().skip(self.radio.scroll).take(nrows) {
            let ry = list.y + 18 + (vi - self.radio.scroll) as i32 * ROW;
            let rr = Rect::new(list.x, ry, list.w - SB, ROW);
            let on = sel.as_deref() == Some(row.st.url.as_str());
            let marked = self.radio.marked.contains(&row.st.url);
            if on {
                cv.fill(rr.scale(z), st.sel_bg);
            } else if marked {
                cv.fill(rr.scale(z), with_alpha(st.sel_bg, 110));
            }
            let fg = if on { st.sel_fg } else { st.list_fg };
            let mut cx = list.x + 4;
            let fav = self.radio.store.is_fav(&row.st.url);
            let sc = if fav { lerp_color(fg, 0xFFFFD040, 0.7) } else { with_alpha(fg, 120) };
            cv.star((cx as f32 + 4.0) * z, (ry as f32 + ROW as f32 / 2.0) * z, 5.5 * z, sc, fav);
            self.push_hit(k, Rect::new(cx - 4, ry, 18, ROW), Hit::RStar(vi));
            tips.push((Rect::new(cx - 4, ry, 18, ROW), tr("Añade o quita de favoritos")));
            cx += 18;
            // Región (comunidad/ciudad, o región de primer nivel en las importadas de Radio Browser).
            let full = if row.st.region.is_empty() { row.st.name.clone() } else { format!("{}  ·  {}", row.st.name, row.st.region) };
            let name = self.ellipsize_right(&full, (name_w - 6) as f32, z);
            self.label_sz(cv, &name, cx, ry, ROW, z, fg, 12.0);
            cx += name_w;
            let stt = self.radio.status_of(&row.st);
            let br = row.st.bitrate.map(|b| b.to_string()).unwrap_or_default();
            let (stxt, stcol) = match stt {
                // Listas de Spotify: nº de pistas en la columna de estado.
                _ if kinamp_core::url_scheme(std::path::Path::new(&row.st.url)) == Some("spotify") => (row.st.tags.clone(), with_alpha(fg, 200)),
                // SoundCloud: duración del tema o nº de pistas de la lista.
                _ if soundcloud(&row.st.url).is_some() => (row.st.tags.split(" · ").next().unwrap_or("").to_string(), with_alpha(fg, 200)),
                // FM: relación señal/ruido del último barrido (0 = no vista en él).
                _ if kinamp_core::url_scheme(std::path::Path::new(&row.st.url)) == Some("fm") => match row.st.votes {
                    0 => ("—".to_string(), with_alpha(fg, 120)),
                    v => (format!("● {v} dB"), if v >= 20 { 0xFF3CC86E } else { 0xFFE0B040 }),
                },
                Status::Unknown => ("—".to_string(), with_alpha(fg, 120)),
                // 0 ms = comprobada sin medir latencia (comprobación que trae el catálogo).
                Status::Online(0) => (tr("● en línea").to_string(), 0xFF3CC86E),
                Status::Online(ms) => (format!("● {ms} ms"), 0xFF3CC86E),
                Status::Offline => (tr("● caída").to_string(), 0xFFE0505A),
            };
            for (t, cw, col) in [(row.st.codec.as_str(), 52, fg), (br.as_str(), 40, fg), (row.st.country.as_str(), 36, fg), (stxt.as_str(), 64, stcol)] {
                self.label_sz(cv, t, cx, ry, ROW, z, col, 11.5);
                cx += cw;
            }
            self.push_hit(k, Rect::new(list.x + 18, ry, list.w - 18 - SB, ROW), Hit::RRow(vi));
        }
        // Barra de desplazamiento: el pulgar se arrastra; clic en la pista = una página.
        let total_rows = rows.len();
        self.radio.rows_cache = rows;
        if total_rows > nrows {
            let sc = self.radio.scroll;
            self.radio_bar(cv, 0, Rect::new(list.x + list.w - SB, list.y + 18, SB, list.h - 18), total_rows, nrows, sc, z);
        } else {
            self.radio.bars[0] = None;
        }
        // Estado.
        let mut y = list.y + list.h + 4;
        let info = self.radio.busy.clone().unwrap_or_else(|| self.radio.info.clone());
        let info = self.ellipsize_left(&info, rw as f32, z);
        self.label_sz(cv, &info, x0, y, 16, z, st.win_fg, 11.5);
        y += 20;
        let has_sel = self.radio.sel.is_some();
        let is_fav = self.radio_selected().is_some_and(|s| self.radio.store.is_fav(&s.url));
        let busy = self.radio.rx.is_some();
        let fav_t = if is_fav { tr("Quitar favorito") } else { tr("Favorito") };
        let nm = self.radio.marked.len();
        let check_t = if nm > 0 { trf!("Comprobar {} sel.", nm) } else { trf!("Comprobar ({})", self.radio.rows_cache.len().min(CHECK_MAX)) };
        let copy_t = if nm > 1 { trf!("Copiar {} URL", nm) } else { tr("Copiar URL").to_string() };
        // Ancho de cada botón = texto + 16 (seis botones en 565 unidades a 1×).
        let mut bx = x0;
        for (t, en, hh, tip) in [
            if sc { (tr("Abrir"), has_sel, Hit::RPlay, tr("Una lista: enseña sus temas. Un tema: lo abre en la web de SoundCloud (o doble clic en la fila)")) } else { (tr("Reproducir"), has_sel, Hit::RPlay, tr("Reproduce la emisora seleccionada (o doble clic en la fila)")) },
            (tr("Añadir a lista"), has_sel, Hit::RAdd, tr("Añade la emisora seleccionada al final de la playlist")),
            (fav_t, has_sel, Hit::RFav, tr("Marca o desmarca la seleccionada como favorita (también con la estrella)")),
            (copy_t.as_str(), has_sel || nm > 0, Hit::RCopy, tr("Copia al portapapeles la URL de la seleccionada o de las marcadas (una por línea) para compartirla. Ctrl+C")),
            (check_t.as_str(), !busy && !spot, Hit::RCheck, tr("Conecta con las marcadas (Ctrl/Mayús+clic) o, si no hay, con las primeras 300 de la lista y marca las caídas; el resultado se guarda en emisoras.json")),
            (tr("Quitar caídas"), !dir && !spot, Hit::RPurge, tr("Quita de favoritos las emisoras caídas de esta vista")),
        ] {
            let w = self.text_w(t, 1.0, 11.0) + 16;
            let r = Rect::new(bx, y, w, 20);
            self.gen_button(cv, k, r, t, z, en, hh);
            tips.push((r, tip));
            bx += w + 6;
        }
        // Favoritos: carpetas (árbol bajo «Favoritos» en la columna izquierda).
        if !dir && !spot {
            y += 24;
            let favsel = self.radio_selected().filter(|_| is_fav);
            let cr = Rect::new(x0, y, 200, 18);
            match favsel {
                Some(s) => {
                    let fid = self.radio.store.favorites.iter().find(|f| f.url == s.url).map_or(ROOT, |f| f.folder);
                    let p = if fid == ROOT { tr("Favoritos").to_string() } else { self.radio.store.path(fid) };
                    self.gen_stepper(cv, k, cr, &trf!("Carpeta: {}", p), z, Hit::RCat(-1), Hit::RCat(1));
                }
                None => self.label_sz(cv, tr("Carpeta: elija un favorito"), x0, y, 18, z, with_alpha(st.win_fg, 150), 11.5),
            }
            tips.push((cr, tr("Carpeta del favorito seleccionado: ‹ › lo pasa a la anterior o la siguiente")));
            let can_step = is_fav && favv && scol == 0;
            let mut bx = x0 + 206;
            for (t, en, hh, tip) in [
                (tr("Nueva carpeta"), true, Hit::RNewCat, tr("Crea una carpeta dentro de la abierta (o en Favoritos) y le pone nombre. También con clic derecho en la columna izquierda")),
                (tr("Mover a…"), has_sel || nm > 0, Hit::RMoveTo, tr("Mueve la seleccionada o las marcadas a otra carpeta (también arrastrándolas a una carpeta de la izquierda)")),
                (tr("Subir"), can_step, Hit::RMove(-1), tr("Sube la emisora en el orden manual (también arrastrándola)")),
                (tr("Bajar"), can_step, Hit::RMove(1), tr("Baja la emisora en el orden manual (también arrastrándola)")),
            ] {
                let w = self.text_w(t, 1.0, 11.0) + 16;
                let r = Rect::new(bx, y, w, 18);
                self.gen_button(cv, k, r, t, z, en, hh);
                tips.push((r, tip));
                bx += w + 6;
            }
        }
        // Ayuda del control bajo el puntero (encima de todo; sin botón pulsado).
        let mut cur = self.win(k).map(|w| w.cursor).unwrap_or((-1.0, -1.0));
        // Depuración (capturas): KINAMP_DEBUG_RADIO_HOVER=x,y simula el puntero ahí.
        if cur.0 < 0.0
            && let Some((x, y)) = std::env::var("KINAMP_DEBUG_RADIO_HOVER").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))))
        {
            cur = (x, y);
        }
        // Arrastrando: dónde caería (recuadro o línea) y qué se lleva, junto al puntero.
        let dragging = self.radio.drag.is_some() && self.press.as_ref().is_some_and(|p| p.kind == k && p.moved && (cur.0 - p.x0).abs() + (cur.1 - p.y0).abs() >= DRAG_MIN);
        if dragging {
            let mark = lerp_color(st.sel_bg, st.list_fg, 0.35);
            if let Some((_, r, zone)) = self.radio_target(cur.0, cur.1) {
                let edges = match zone {
                    -1 => vec![Rect::new(r.x, r.y - 1, r.w, 2)],
                    1 => vec![Rect::new(r.x, r.y + r.h - 1, r.w, 2)],
                    _ => vec![Rect::new(r.x, r.y, r.w, 2), Rect::new(r.x, r.y + r.h - 2, r.w, 2), Rect::new(r.x, r.y, 2, r.h), Rect::new(r.x + r.w - 2, r.y, 2, r.h)],
                };
                for e in edges {
                    cv.fill(e.scale(z), mark);
                }
            }
            let what = match &self.radio.drag {
                Some(Drag::Stations(v)) if v.len() == 1 => v[0].name.clone(),
                Some(Drag::Stations(v)) => trf!("{} emisoras", v.len()),
                Some(Drag::Folder(id)) => self.radio.store.path(*id),
                None => String::new(),
            };
            self.draw_tip(cv, &what, cur, z, (w, h));
        } else if self.press.is_none()
            && let Some((_, t)) = tips.iter().rev().find(|(r, _)| r.contains(cur.0 as i32, cur.1 as i32))
        {
            self.draw_tip(cv, t, cur, z, (w, h));
        }
        // Depuración (capturas): KINAMP_DEBUG_RADIO_MENU=x,y abre una vez el menú contextual
        // de lo que haya en ese punto (unidades de la ventana).
        static DEBUG_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if let Some((x, y)) = std::env::var("KINAMP_DEBUG_RADIO_MENU").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))))
            && !DEBUG_MENU.load(std::sync::atomic::Ordering::Relaxed)
            && matches!(self.ui_hit(k, x, y), Ctl::Ui(_))
        {
            DEBUG_MENU.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(w) = self.win(k) {
                self.last_screen = (w.pos.0 + (x * w.zs) as i32, w.pos.1 + (y * w.zs) as i32);
            }
            self.radio_context(x, y);
        }
    }

    /// Recuadro de ayuda junto al puntero, dentro de la ventana (`win` = tamaño lógico).
    pub(super) fn draw_tip(&mut self, cv: &mut Canvas, t: &str, cur: (f32, f32), z: f32, win: (i32, i32)) {
        const SZ: f32 = 11.0;
        const LH: i32 = 14;
        let st = self.gen_style();
        let lines = self.wrap_lines(t, 320, SZ);
        let tw = lines.iter().map(|l| self.text_w(l, 1.0, SZ)).max().unwrap_or(0);
        let (bw, bh) = (tw + 10, lines.len() as i32 * LH + 6);
        let (cx, cy) = (cur.0 as i32, cur.1 as i32);
        let x = (cx + 12).min(win.0 - 4 - bw).max(2);
        let y = if cy + 20 + bh <= win.1 - 4 { cy + 20 } else { (cy - 6 - bh).max(2) };
        let r = Rect::new(x, y, bw, bh);
        cv.fill(r.scale(z), st.divider);
        cv.fill(r.shrink(1).scale(z), st.list_bg);
        for (i, l) in lines.iter().enumerate() {
            self.label_sz(cv, l, x + 5, y + 3 + i as i32 * LH, LH, z, st.list_fg, SZ);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(name: &str, codec: &str, br: u32, votes: u32) -> Station {
        Station { name: name.into(), url: format!("http://x/{name}"), codec: codec.into(), bitrate: Some(br), votes, tags: "jazz,smooth".into(), ..Default::default() }
    }

    #[test]
    fn filters_sort_favorites() {
        let mut r = RadioUi { store: Store::default(), ..Default::default() };
        r.results = vec![st("B", "MP3", 128, 5), st("A", "AAC+", 64, 50), st("C", "OGG", 320, 1)];
        assert_eq!(r.rows().iter().map(|x| x.st.name.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
        r.sort[0] = (3, true); // kbps, de más a menos
        assert_eq!(r.rows()[0].st.name, "C");
        r.sort[0] = (3, false);
        assert_eq!(r.rows()[0].st.name, "A");
        r.sort[0] = (1, true); // nombre, Z→A
        assert_eq!(r.rows().iter().map(|x| x.st.name.as_str()).collect::<Vec<_>>(), ["C", "B", "A"]);
        r.sort[0] = (0, false);
        r.codec = 2; // AAC
        assert_eq!(r.rows().len(), 1);
        r.codec = 0;
        r.min_br = 3; // ≥ 128
        assert_eq!(r.rows().len(), 2);
        r.min_br = 0;
        r.status.insert(url_key("http://x/B"), (Status::Offline, 1));
        r.hide_offline = true;
        assert_eq!(r.rows().len(), 2);
        // Favoritos y carpetas (sin tocar disco: store en memoria).
        let a = r.results[1].clone();
        let c = r.results[2].clone();
        let music = r.store.new_folder(ROOT, "Música");
        let jazz = r.store.new_folder(music, "Jazz");
        r.store.favorites.push(Station { folder: jazz, ..a.clone() });
        r.store.favorites.push(Station { folder: ROOT, ..c.clone() });
        r.view = View::Favorites(Some(jazz));
        assert_eq!(r.rows().len(), 1);
        r.view = View::Favorites(Some(music));
        assert_eq!(r.rows().len(), 1, "una carpeta incluye sus subcarpetas");
        r.view = View::Favorites(None);
        assert_eq!(r.rows().iter().map(|x| x.st.name.as_str()).collect::<Vec<_>>(), ["A", "C"], "orden manual");
        r.sort[1] = (1, true);
        assert_eq!(r.rows()[0].st.name, "C", "los favoritos tienen su propio orden");
        r.sort[1] = (0, false);
        r.fields[0].set("músi");
        assert_eq!(r.rows().len(), 1, "el filtro busca también en la ruta de la carpeta");
        r.view = View::Favorites(Some(jazz));
        r.fields[0].set("zzz");
        assert_eq!(r.rows().len(), 0);
        assert_eq!(capitalize("smooth jazz"), "Smooth jazz");
    }

    /// La huella de `rows()` cambia con lo que cambia las filas y solo con eso.
    #[test]
    fn rows_key_tracks_inputs() {
        let mut r = RadioUi { store: Store::default(), ..Default::default() };
        r.results = vec![st("B", "MP3", 128, 5), st("A", "AAC+", 64, 50)];
        let k0 = r.rows_key();
        assert_eq!(r.rows_key(), k0, "estable sin cambios");
        r.scroll = 7;
        r.sel = Some("http://x/A".into());
        assert_eq!(r.rows_key(), k0, "scroll y selección no cambian las filas");
        r.fields[0].set("jazz");
        assert_eq!(r.rows_key(), k0, "en el directorio el texto lanza búsqueda, no filtra en local");
        let mut seen = vec![k0];
        let mut differs = |r: &RadioUi, what: &str| {
            let k = r.rows_key();
            assert!(!seen.contains(&k), "{what}");
            seen.push(k);
        };
        r.codec = 1;
        differs(&r, "códec");
        r.sort[0] = (1, false);
        differs(&r, "orden");
        r.sort[0] = (1, true);
        differs(&r, "sentido del orden");
        r.hide_offline = true;
        differs(&r, "ocultar caídas");
        r.rows_rev += 1;
        differs(&r, "mensaje nuevo (resultados/comprobación)");
        r.store.favorites.push(st("C", "MP3", 128, 0));
        differs(&r, "favorito añadido");
        r.store.favorites[0].folder = 5;
        differs(&r, "carpeta de un favorito");
        r.store.new_folder(ROOT, "Jazz");
        differs(&r, "carpeta nueva");
        r.view = View::Favorites(None);
        differs(&r, "vista");
        r.fields[0].set("rock");
        differs(&r, "texto en favoritos (filtro local)");
    }

    /// Coste de `rows()` (al cambiar resultados, filtros u orden) y de `rows_key()` (cada dibujado):
    /// `cargo test -p kinamp-app --release rows_scale -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn rows_scale() {
        for n in [1_600usize, 20_000, 70_000, CATALOG_LIMIT] {
            let mut r = RadioUi { store: Store::default(), ..Default::default() };
            r.results = (0..n)
                .map(|i| Station { name: format!("Radio Ejemplo número {i}"), url: format!("https://stream{}.example.net:8000/live{i}.mp3", i % 997), codec: "MP3".into(), bitrate: Some(128), tags: "Pop, Rock".into(), country: "ES".into(), region: format!("Región {} (Ciudad {})", i % 50, i % 3000), ..Default::default() })
                .collect();
            for (sort, sname) in SORT_COLS.iter().enumerate() {
                r.sort[0] = (sort as u8, false);
                let t = Instant::now();
                let k = 5;
                for _ in 0..k {
                    assert_eq!(r.rows().len(), n);
                }
                println!("{n} filas, orden {sname}: rows() {:.2} ms", t.elapsed().as_secs_f64() * 1e3 / k as f64);
            }
            let t = Instant::now();
            for _ in 0..1000 {
                std::hint::black_box(r.rows_key());
            }
            println!("{n} filas: rows_key() {:.4} ms (lo que cuesta un redibujado sin cambios)", t.elapsed().as_secs_f64());
        }
    }
}
