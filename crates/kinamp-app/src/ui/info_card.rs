//! Ficha ampliada de la ventana «Info» (`info_win.rs`): pestañas Datos, Letra y Artista, lápiz
//! (completar datos, editar etiquetas) e iconos para abrir la pista en otros servicios.
//!
//! De dónde sale cada cosa:
//! - Datos: lo que da el motor (etiquetas, emisora, servicio). Si una pista de un servicio no se
//!   pudo reproducir, su ficha y portada se piden aparte ([`InputPlugin::details`]).
//! - «Completar datos»: plugin MusicBrainz, solo al pulsarlo. El resultado se guarda en
//!   `<config>/info/` y se lee de ahí las siguientes veces, sin red.
//! - Letra: las fuentes de `lyrics.rs`; LRCLIB solo si está permitido o al pulsar «Buscar letra».
//! - Artista: el servicio de la pista, al abrir la pestaña; enlaces, de MusicBrainz.
//!
//! [`InputPlugin::details`]: kinamp_core::InputPlugin::details

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use kinamp_core::{ArtistInfo, TrackInfo};
use kinamp_skin::Img;

use super::info_win::{PAD, nonempty, scaled};
use super::menu::MenuItem;
use super::{Action, App, Kind};
use crate::gfx::{Canvas, Color, Rect, lerp_color, with_alpha};
use crate::i18n::{n_, tr};
use crate::lyrics::{Candidate, Lyrics, Query};
use crate::musicbrainz::{self, Ask, Card};
use crate::trf;

/// Área de contenido mínima (unidades) para la ficha; con menos, la vista compacta.
const MIN_W: i32 = 190;
/// Ampliación de la ficha dentro de RadioCast: allí las unidades son las del sistema, no las del skin.
pub(super) const SIDE_K: f32 = 1.25;
const MIN_H: i32 = 180;
const TAB_H: i32 = 17;
const FOOT_H: i32 = 25;
const ICON: i32 = 19;
const SZ: f32 = 10.5;
const ROW: i32 = 15;
/// Tras mover la letra a mano, tiempo hasta volver a seguir la canción.
const FOLLOW: Duration = Duration::from_secs(6);

pub const TABS: [&str; 3] = [n_("Datos"), n_("Letra"), n_("Artista")];

/// Servicio donde abrir la pista.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Site {
    Spotify,
    YouTube,
    YouTubeMusic,
    SoundCloud,
    AppleMusic,
    AmazonMusic,
    MusicBrainz,
}

/// «Escuchar en» y «Ver en».
const LISTEN: [Site; 5] = [Site::Spotify, Site::YouTubeMusic, Site::AppleMusic, Site::AmazonMusic, Site::SoundCloud];
const SEE: [Site; 2] = [Site::YouTube, Site::MusicBrainz];

impl Site {
    fn name(self) -> &'static str {
        match self {
            Site::Spotify => "Spotify",
            Site::YouTube => "YouTube",
            Site::YouTubeMusic => "YouTube Music",
            Site::SoundCloud => "SoundCloud",
            Site::AppleMusic => crate::apple::NAME,
            Site::AmazonMusic => "Amazon Music",
            Site::MusicBrainz => "MusicBrainz",
        }
    }
    fn color(self) -> Color {
        match self {
            Site::Spotify => 0xFF1E_D760,
            Site::YouTube | Site::YouTubeMusic => 0xFFFF_0033,
            Site::SoundCloud => 0xFFFF_5500,
            Site::AppleMusic => 0xFFFA_2D48,
            Site::AmazonMusic => 0xFF25_D1DA,
            Site::MusicBrainz => 0xFFBA_478F,
        }
    }
    /// Color del dibujo sobre `color`.
    fn ink(self) -> Color {
        if matches!(self, Site::Spotify | Site::AmazonMusic) { 0xFF10_1010 } else { 0xFFFF_FFFF }
    }
    /// Letras en vez de dibujo.
    fn letters(self) -> Option<(&'static str, f32)> {
        match self {
            Site::MusicBrainz => Some(("MB", 8.5)),
            Site::AmazonMusic => Some(("a", 13.0)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InfoBtn {
    Pen,
    /// Pasar a la vista ampliada (o, si ya lo está, `true`, a la compacta).
    Grow(bool),
    Tab(u8),
    Open(Site),
    Complete,
    LyricShift(i8),
    LyricSearch,
    LyricOther,
    Link(u8),
}

enum Job {
    Details(PathBuf, Result<TrackInfo, String>),
    Artist(PathBuf, Result<ArtistInfo, String>),
    Card(Ask, musicbrainz::Completed),
    Candidates(PathBuf, Result<Vec<Candidate>, String>),
    /// Coincidencias en un servicio, y ficha de la elegida (o del enlace copiado).
    Found(Ask, Result<Vec<Found>, String>),
    Filled(Ask, String, Result<TrackInfo, String>),
}

/// Coincidencia en un servicio: dirección y ficha.
pub type Found = (String, TrackInfo);

/// Servicios donde buscar una pista: nombre y plugin.
/// (Apple Music no es un plugin: su buscador es público.)
pub const SERVICES: [(&str, &str); 3] = [("Spotify", "in_spotify"), ("SoundCloud", "in_soundcloud"), (crate::apple::NAME, "")];

/// Dónde pedir datos, por orden alfabético (el de los menús): nombre e índice en [`SERVICES`]
/// (`None` = MusicBrainz).
pub const SOURCES: [(&str, Option<u8>); 4] = [(crate::apple::NAME, Some(2)), ("MusicBrainz", None), ("SoundCloud", Some(1)), ("Spotify", Some(0))];

/// Título y artista para buscar. Sin artista en las etiquetas, «Artista - Título» del nombre.
pub fn song_of(a: &Ask) -> (String, String) {
    if a.artist.trim().is_empty() { super::toast::split_live(&plain_title(&a.title, "")) } else { (a.title.clone(), a.artist.clone()) }
}

/// Busca una canción en el servicio `s`. Bloquea (red).
pub fn find_in(reg: &kinamp_core::PluginRegistry, s: usize, title: &str, artist: &str) -> Result<Vec<Found>, String> {
    let (name, id) = SERVICES[s];
    if id.is_empty() {
        return crate::apple::find(&plain_title(title, artist), artist, 12).map_err(|e| tr(&e).to_string());
    }
    let Some(p) = reg.inputs.iter().find(|p| p.id() == id && reg.is_enabled(id)) else {
        return Err(trf!("plugin {} no disponible o desactivado (Preferencias → Plugins de entrada)", name));
    };
    p.find(&plain_title(title, artist), artist, 12).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(|e| tr(&e.to_string()).to_string())
}

/// Título para buscar. Sin artista suele salir del nombre del fichero: fuera el número de pista
/// y los guiones bajos.
pub fn plain_title(title: &str, artist: &str) -> String {
    let t = title.replace('_', " ");
    let cut = t.trim_start_matches(|c: char| c.is_ascii_digit() || " .-".contains(c));
    if artist.is_empty() && !cut.is_empty() { cut.to_string() } else { t }
}

/// Prefijo de una coincidencia de MusicBrainz en la lista de elegir: `mb:<grabación>/<lanzamiento>`.
const MB: &str = "mb:";

fn from_mb(h: &musicbrainz::Hit) -> Found {
    let s = |v: &str| (!v.is_empty()).then(|| v.to_string());
    let i = TrackInfo { title: s(&h.title), artist: s(&h.artist), album: s(&h.album), date: s(&h.year), duration: (h.length > 0.0).then_some(h.length), ..Default::default() };
    (format!("{MB}{}/{}", h.recording, h.release), i)
}

/// Ficha con portada de una dirección de Spotify o SoundCloud. Bloquea (red).
pub fn details_of(reg: &kinamp_core::PluginRegistry, url: &str) -> Result<TrackInfo, String> {
    if crate::apple::id(url).is_some() {
        return crate::apple::details(url).map_err(|e| tr(&e).to_string());
    }
    let p = PathBuf::from(url);
    reg.input_for(&p).and_then(|i| i.details(&p)).unwrap_or_else(|| Err(kinamp_core::err!("sin ficha"))).map_err(|e| tr(&e.to_string()).to_string())
}

/// Servicio de un enlace del que se pueden sacar datos.
pub fn link_service(url: &str) -> Option<&'static str> {
    service(Path::new(url)).or_else(|| crate::apple::id(url).map(|_| crate::apple::NAME))
}

/// Enlace de una pista de Spotify, SoundCloud o Apple Music que esté en el portapapeles.
pub fn copied_link() -> Option<String> {
    let t = crate::clip::text()?;
    let t = t.trim();
    (t.len() < 400 && !t.contains(char::is_whitespace) && link_service(t).is_some()).then(|| t.to_string())
}

/// Una línea para elegir: «Título — Artista · Álbum (año) · 3:20».
pub fn found_label(i: &TrackInfo) -> String {
    let s = |v: &Option<String>| nonempty(v).unwrap_or_default();
    let mut t = format!("{} — {}", s(&i.title), s(&i.artist));
    if let Some(a) = nonempty(&i.album) {
        t.push_str(&format!(" · {a}"));
    }
    if let Some(d) = nonempty(&i.date) {
        t.push_str(&format!(" ({})", d.chars().take(4).collect::<String>()));
    }
    if let Some(d) = i.duration {
        t.push_str(&format!(" · {}", clock(d)));
    }
    if t.chars().count() > 90 { t.chars().take(89).chain(['…']).collect() } else { t }
}

/// Parte de `InfoUi` propia de la ficha.
#[derive(Default)]
pub struct CardUi {
    jobs: Vec<Receiver<Job>>,
    /// Ficha del servicio de una pista que no suena (y la última pedida).
    pub details: Option<(PathBuf, TrackInfo)>,
    details_req: Option<PathBuf>,
    /// Datos de la pista mostrada, sin portada; emisora si es un directo.
    pub info: TrackInfo,
    pub station: Option<String>,
    /// Por lo que se pregunta a MusicBrainz y da la clave de la caché.
    pub ask: Ask,
    pub card: Option<Card>,
    artist: Option<(PathBuf, Result<ArtistInfo, String>)>,
    artist_req: Option<PathBuf>,
    artist_src: Option<image::RgbaImage>,
    artist_img: Option<(Img, u32)>,
    /// «Completar datos» en marcha y aviso de su resultado.
    busy: bool,
    note: String,
    /// Letra mostrada (`None` = buscándose), línea actual y desplazamiento (unidades).
    lyric: Option<Option<Arc<Lyrics>>>,
    lyric_searching: bool,
    line: Option<usize>,
    lyric_y: Option<f32>,
    /// La letra aún se está deslizando hasta su sitio.
    moving: bool,
    manual: Option<Instant>,
    candidates: Vec<Candidate>,
    found: Vec<Found>,
    scroll: f32,
    scroll_max: f32,
    pub btns: Vec<(Rect, InfoBtn)>,
    icons: Vec<(InfoBtn, u32, Img)>,
    links: Vec<String>,
}

impl CardUi {
    /// Otra pista: nada de la anterior (los trabajos en curso se descartan al llegar).
    pub fn reset(&mut self) {
        let keep = CardUi { details: self.details.take(), details_req: self.details_req.take(), jobs: std::mem::take(&mut self.jobs), icons: std::mem::take(&mut self.icons), ..Default::default() };
        *self = keep;
    }
}

/// Clave de la letra: la pista, o la canción que anuncia una emisora.
fn lyric_path(path: &Path, live: bool, ask: &Ask) -> PathBuf {
    if live { PathBuf::from(format!("http://directo/{}/{}", ask.artist, ask.title)) } else { path.to_path_buf() }
}

pub fn clock(s: f64) -> String {
    let s = s.round().max(0.0) as i64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Servicio del que es la pista: da su ficha y la de su artista.
pub(super) fn service(path: &Path) -> Option<&'static str> {
    let p = path.to_string_lossy();
    if kinamp_core::url_scheme(path) == Some("spotify") || p.contains("://open.spotify.com/") {
        Some("Spotify")
    } else {
        super::radio::soundcloud(&p).map(|_| "SoundCloud")
    }
}

/// Filas de «Datos»: (rótulo, valor, de dónde sale). Lo de la pista manda; MusicBrainz rellena.
fn rows(i: &TrackInfo, station: Option<&str>, artist: &str, card: Option<&Card>, src: &'static str, file_src: &'static str) -> Vec<(&'static str, String, String)> {
    let mut v: Vec<(&'static str, String, String)> = Vec::new();
    let c = card.cloned().unwrap_or_default();
    let from = |k: &str| c.source(k).to_string();
    let mut add = |label: &'static str, own: Option<String>, (extra, es): (String, String), src: &'static str| match own {
        Some(s) => v.push((label, s, src.to_string())),
        None if !extra.is_empty() => v.push((label, extra, es)),
        None => {}
    };
    let no = || (String::new(), String::new());
    add(tr("Emisora"), station.map(String::from), no(), src);
    // En SoundCloud es quien subió el tema: sus condiciones piden citarlo.
    add(if src == "SoundCloud" { tr("Subido por") } else { tr("Artista del álbum") }, nonempty(&i.album_artist).filter(|a| a != artist), no(), src);
    if station.is_some() || nonempty(&i.album).is_none() {
        add(tr("Álbum"), None, (c.album.clone(), from("album")), src);
    }
    add(tr("Publicado"), nonempty(&i.date), (c.date.clone(), from("date")), src);
    let track = match (i.track_no, i.disc_no) {
        (Some(t), Some(d)) => Some(trf!("{} · disco {}", t, d)),
        (Some(t), None) => Some(t.to_string()),
        _ => None,
    };
    add(tr("Pista"), track, no(), src);
    add(tr("Género"), nonempty(&i.genre), (c.genres.join(", "), from("genres")), src);
    add(tr("Autores"), None, (c.authors.join(", "), from("authors")), src);
    add(tr("Productor"), None, (c.producers.join(", "), from("producers")), src);
    add(tr("Sello"), nonempty(&i.label), (c.label.clone(), from("label")), src);
    add("ISRC", nonempty(&i.isrc), (c.isrc.clone(), from("isrc")), src);
    add(tr("Duración"), i.duration.filter(|d| *d > 0.0).map(clock), no(), file_src);
    let mut f: Vec<String> = Vec::new();
    if !i.codec.is_empty() {
        f.push(i.codec.clone());
    }
    if i.sample_rate > 0 {
        f.push(crate::i18n::decimal_comma(format!("{} kHz", i.sample_rate as f64 / 1000.0)));
    }
    if let Some(b) = i.bits_per_sample {
        f.push(format!("{b} bit"));
    }
    if let Some(b) = i.bitrate_kbps {
        f.push(format!("{b} kbps"));
    }
    add(tr("Formato"), (!f.is_empty()).then(|| f.join(" · ")), no(), file_src);
    v
}

/// Rótulo de un enlace de MusicBrainz.
fn link_label(k: &str) -> &'static str {
    match k {
        "youtube" => "YouTube",
        "soundcloud" => "SoundCloud",
        "spotify" => "Spotify",
        "discogs" => "Discogs",
        "genius" => "Genius",
        "bandcamp" => "Bandcamp",
        "concerts" => tr("Conciertos"),
        _ => tr("Web oficial"),
    }
}

/// Identificador del vídeo de un enlace de YouTube.
fn video_id(url: &str) -> Option<&str> {
    let id = url.split_once("watch?v=").or_else(|| url.split_once("youtu.be/"))?.1.split(['&', '?', '#', '/']).next()?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(id)
}

/// Dirección donde abrir la pista: el enlace exacto si se conoce; si no, la búsqueda.
fn site_url(s: Site, path: &Path, ask: &Ask, card: Option<&Card>) -> String {
    let q = crate::net::enc(format!("{} {}", ask.artist, ask.title).trim());
    let known = |k: &str| card.and_then(|c| c.links.iter().find(|l| l.0 == k)).map(|l| l.1.clone());
    match s {
        // `spotify:track:…` lo abre la aplicación de Spotify si está instalada (`open_site`).
        Site::Spotify => {
            let p = path.to_string_lossy();
            if service(path) == Some("Spotify") { p.into_owned() } else { known("spotify").unwrap_or_else(|| format!("https://open.spotify.com/search/{q}")) }
        }
        // Mismo identificador de vídeo que en YouTube.
        Site::YouTubeMusic => match known("youtube").as_deref().and_then(video_id) {
            Some(id) => format!("https://music.youtube.com/watch?v={id}"),
            None => format!("https://music.youtube.com/search?q={q}"),
        },
        Site::YouTube => known("youtube").unwrap_or_else(|| format!("https://www.youtube.com/results?search_query={q}")),
        Site::SoundCloud if service(path) == Some("SoundCloud") => path.to_string_lossy().into_owned(),
        Site::SoundCloud => known("soundcloud").unwrap_or_else(|| format!("https://soundcloud.com/search?q={q}")),
        // Al pulsar se busca la canción exacta (`info_click`); sin ella, esto.
        Site::AppleMusic => known("apple music").unwrap_or_else(|| format!("https://music.apple.com/search?term={q}")),
        Site::AmazonMusic => format!("https://music.amazon.com/search/{q}"),
        Site::MusicBrainz => match card.filter(|c| !c.recording.is_empty()) {
            Some(c) => format!("https://musicbrainz.org/recording/{}", c.recording),
            None => format!("https://musicbrainz.org/search?query={q}&type=recording"),
        },
    }
}

/// `spotify:track:<id>` → enlace web.
fn spotify_web(uri: &str) -> String {
    let mut p = uri.split(':').skip(1);
    match (p.next(), p.next()) {
        (Some(kind), Some(id)) => format!("https://open.spotify.com/{kind}/{id}"),
        _ => uri.to_string(),
    }
}

/// ¿Hay un programa registrado para `spotify:`? (Windows; en los demás, la web.)
fn spotify_app() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("reg").args(["query", r"HKCR\spotify\shell\open\command"]).creation_flags(NO_WINDOW).output().is_ok_and(|o| o.status.success())
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Abre una dirección web (o `spotify:…`) con el programa del sistema.
pub(super) fn open_web(url: &str) {
    if !["https://", "http://", "spotify:"].iter().any(|s| url.starts_with(s)) {
        return;
    }
    let url = if url.starts_with("spotify:") && !spotify_app() { spotify_web(url) } else { url.to_string() };
    #[cfg(windows)]
    {
        // `explorer` abre Documentos con algunas direcciones con «?…=»: esto las pasa tal cual.
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", &url]).spawn();
    }
    #[cfg(not(windows))]
    super::open_path(Path::new(&url));
}

// ---------------------------------------------------------------- iconos

fn seg(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((px - a.0 - t * dx).powi(2) + (py - a.1 - t * dy).powi(2)).sqrt()
}

/// ¿Está (x, y) ∈ [0,1]² en el dibujo del icono? Trazos propios y sencillos, no los logotipos.
fn glyph(b: InfoBtn, x: f32, y: f32) -> bool {
    match b {
        InfoBtn::Open(Site::Spotify) => [(0.35, 0.30, 0.052), (0.49, 0.25, 0.045), (0.62, 0.20, 0.038)].iter().any(|&(cy, w, t)| {
            // Arcos: parábola aplastada e inclinada.
            let u = (x - 0.49) / w;
            u.abs() <= 1.0 && (y - (cy + 0.055 * u * u + 0.03 * u)).abs() <= t
        }),
        InfoBtn::Open(Site::YouTube) => (0.37..=0.73).contains(&x) && (y - 0.5).abs() <= (0.73 - x) * 0.6,
        // Aro y triángulo pequeño: se distingue de YouTube.
        InfoBtn::Open(Site::YouTubeMusic) => {
            let d = ((x - 0.5).powi(2) + (y - 0.5).powi(2)).sqrt();
            (0.29..=0.345).contains(&d) || ((0.42..=0.64).contains(&x) && (y - 0.5).abs() <= (0.64 - x) * 0.6)
        }
        // Dos corcheas unidas.
        InfoBtn::Open(Site::AppleMusic) => {
            let head = |cx: f32, cy: f32| ((x - cx) / 0.085).powi(2) + ((y - cy) / 0.068).powi(2) <= 1.0;
            let stem = |sx: f32, top: f32, end: f32| (x - sx).abs() <= 0.024 && (top..=end).contains(&y);
            let beam = (0.416..=0.684).contains(&x) && { let t = 0.31 - (x - 0.416) * 0.19; (t..=t + 0.085).contains(&y) };
            head(0.36, 0.69) || head(0.60, 0.64) || stem(0.44, 0.31, 0.69) || stem(0.66, 0.27, 0.64) || beam
        }
        InfoBtn::Open(Site::SoundCloud) => {
            let c = |cx: f32, cy: f32, r: f32| (x - cx).powi(2) + (y - cy).powi(2) <= r * r;
            let cloud = (x >= 0.46 && (c(0.56, 0.49, 0.145) || c(0.72, 0.56, 0.095))) || ((0.46..=0.72).contains(&x) && (0.5..=0.655).contains(&y));
            let bars = [(0.22, 0.56), (0.30, 0.48), (0.38, 0.43)].iter().any(|&(bx, top)| (x - bx).abs() <= 0.024 && (top..=0.655).contains(&y));
            cloud || bars
        }
        InfoBtn::Grow(big) => {
            let (a, b) = if big { (0.60, 0.38) } else { (0.40, 0.62) };
            seg(x, y, (0.26, a), (0.5, b)).min(seg(x, y, (0.5, b), (0.74, a))) <= 0.06
        }
        InfoBtn::Pen => seg(x, y, (0.36, 0.64), (0.70, 0.30)) <= 0.095 || ((0.20..0.36).contains(&x) && y > 0.5 && y < 0.82 && x + (1.0 - y) < 0.58 && x - 0.18 >= 0.0 && (1.0 - y) - 0.18 >= 0.0),
        _ => false,
    }
}

/// Círculo de color con el dibujo, suavizado (16 muestras por píxel).
fn icon(b: InfoBtn, px: u32, back: Option<Color>, fore: Color) -> Img {
    let mut out = Img::new(px, px, 0);
    for (i, p) in out.px.iter_mut().enumerate() {
        let (ix, iy) = (i as u32 % px, i as u32 / px);
        let (mut n_back, mut n_fore) = (0u32, 0u32);
        for k in 0..16 {
            let x = (ix as f32 + (k % 4) as f32 / 4.0 + 0.125) / px as f32;
            let y = (iy as f32 + (k / 4) as f32 / 4.0 + 0.125) / px as f32;
            if glyph(b, x, y) {
                n_fore += 1;
            } else if back.is_some() && (x - 0.5).powi(2) + (y - 0.5).powi(2) <= 0.25 {
                n_back += 1;
            }
        }
        let n = n_back + n_fore;
        if n > 0 {
            *p = with_alpha(lerp_color(back.unwrap_or(fore), fore, n_fore as f32 / n as f32), (n * 255 / 16) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------- color de fondo

/// Color dominante de la portada: media de los píxeles con más color (o de todos si es gris).
pub fn dominant(img: &image::RgbaImage) -> Color {
    let (mut s, mut n) = ([0f32; 3], 0f32);
    let step = (img.len() / 4 / 4096).max(1);
    for p in img.pixels().step_by(step) {
        let c = [p[0] as f32, p[1] as f32, p[2] as f32];
        let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let w = 0.02 + ((mx - mn) / 255.0).powi(2);
        (0..3).for_each(|k| s[k] += c[k] * w);
        n += w;
    }
    let m = |k: usize| (s[k] / n.max(1e-6)).round().min(255.0) as u32;
    0xFF00_0000 | m(0) << 16 | m(1) << 8 | m(2)
}

fn luminance(c: Color) -> f32 {
    let l = |s: u32| {
        let v = ((c >> s) & 0xFF) as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * l(16) + 0.7152 * l(8) + 0.0722 * l(0)
}

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Fondo del skin teñido con el color de la portada, sin bajar de un contraste de 7:1 con el
/// texto (o del que ya tuviera el skin, si era menor).
pub fn tinted(bg: Color, fg: Color, dom: Color) -> Color {
    let min = contrast(bg, fg).min(7.0);
    (1..=11).rev().map(|k| lerp_color(bg, dom, k as f32 * 0.05)).find(|c| contrast(*c, fg) >= min).unwrap_or(bg)
}

impl App {
    pub(super) fn info_big(&self) -> bool {
        let a = self.info_content();
        a.w >= MIN_W && a.h >= MIN_H
    }

    /// Hay algo pendiente de llegar o moviéndose: seguir con los ticks aunque no suene nada.
    pub(super) fn info_waiting(&self) -> bool {
        let c = &self.info.card;
        self.win(self.ik).is_some() && (!c.jobs.is_empty() || c.moving || c.manual.is_some() || (self.st.cfg.info_tab == 1 && c.lyric.is_none() && self.info_big() && self.info_path().is_some()))
    }

    fn info_path(&self) -> Option<PathBuf> {
        self.info.key.as_ref()?.path.clone()
    }

    /// Por lo que pregunta Info para `p`, si es lo que muestra (la clave de su ficha guardada).
    pub(super) fn info_ask_for(&self, p: &Path) -> Option<Ask> {
        (self.win(self.ik).is_some() && !self.info_live() && self.info_path().as_deref() == Some(p)).then(|| self.info.card.ask.clone())
    }

    fn info_live(&self) -> bool {
        self.info.key.as_ref().is_some_and(|k| k.live)
    }

    fn job(&mut self, f: impl FnOnce() -> Job + Send + 'static) {
        let (tx, rx) = channel();
        self.info.card.jobs.push(rx);
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }

    /// Pista de un servicio que no suena (audio denegado): su ficha se pide aparte, una vez.
    pub(super) fn info_want_details(&mut self, path: &Path) {
        // Elegida a propósito en la lista, o la última que se intentó reproducir y no suena.
        let asked = self.info.pin.as_ref().is_some_and(|(p, _)| p == path);
        let failed = self.st.status.state == kinamp_engine::PlayState::Stopped && self.st.opening.is_none() && self.st.last_play.as_deref() == Some(path);
        if !(asked || failed)
            || kinamp_core::url_scheme(path).is_none()
            || self.info.card.details_req.as_deref() == Some(path)
        {
            return;
        }
        self.info.card.details_req = Some(path.to_path_buf());
        let (reg, p) = (self.st.reg.clone(), path.to_path_buf());
        self.job(move || {
            let r = reg.input_for(&p).and_then(|i| i.details(&p)).unwrap_or_else(|| Err(kinamp_core::err!("sin ficha")));
            Job::Details(p, r.map_err(|e| e.to_string()))
        });
    }

    /// Resultados de los hilos, letra y línea actual. Con la ventana abierta, una vez por tick.
    pub(super) fn info_card_tick(&mut self) {
        let mut got = Vec::new();
        self.info.card.jobs.retain(|rx| match rx.try_recv() {
            Ok(j) => {
                got.push(j);
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        });
        for j in got {
            self.info_job(j);
            self.mark(self.ik);
        }
        if !self.info_big() {
            return;
        }
        let Some(path) = self.info_path() else { return };
        match self.st.cfg.info_tab {
            1 => self.info_lyric_tick(&path),
            2 => self.info_artist_tick(&path),
            _ => {}
        }
    }

    fn info_job(&mut self, j: Job) {
        let cur = self.info_path();
        match j {
            Job::Details(p, Ok(i)) => {
                self.info.card.details = Some((p, i));
                // La clave no cambia de pista, pero sí los datos: recalcular.
                self.info.key = None;
            }
            Job::Details(p, Err(e)) => crate::dlog!("WARN", "info: {}: {e}", p.display()),
            Job::Artist(p, r) if cur.as_ref() == Some(&p) => {
                if let Err(e) = &r {
                    crate::dlog!("WARN", "info: artista de {}: {e}", p.display());
                }
                self.info.card.artist_src = r.as_ref().ok().and_then(|a| a.image.as_ref()).and_then(|c| super::info_win::decode(&c.data));
                self.info.card.artist_img = None;
                self.info.card.artist = Some((p, r));
            }
            Job::Card(ask, r) if ask == self.info.card.ask => {
                self.info.card.busy = false;
                match r {
                    Ok(Some((c, img))) => {
                        self.info.card.note.clear();
                        self.info.card.card = Some(c);
                        self.info_apply_card();
                        if !self.info.own_cover
                            && let Some(b) = img
                        {
                            self.info_set_cover(Some(b.into()));
                        }
                        self.tags_from_info();
                    }
                    Ok(None) => self.info.card.note = tr("MusicBrainz no tiene esta pista").into(),
                    Err(e) => self.info.card.note = trf!("ERROR: {}", tr(&e)),
                }
            }
            Job::Found(ask, r) if ask == self.info.card.ask => {
                self.info.card.busy = false;
                match r {
                    Ok(f) if f.is_empty() => self.info_tell(tr("Sin coincidencias").into()),
                    Ok(f) => {
                        let mut v = vec![MenuItem::header(tr("Elija la canción"))];
                        v.extend(f.iter().enumerate().map(|(i, f)| MenuItem::new(&found_label(&f.1), Action::InfoPick(i))));
                        self.info.card.found = f;
                        self.open_menu(v);
                    }
                    Err(e) => self.info_tell(e),
                }
            }
            Job::Filled(ask, url, r) if ask == self.info.card.ask => {
                self.info.card.busy = false;
                match r {
                    Ok(i) => {
                        let mut c = Card::of(&i, link_service(&url).unwrap_or_default(), &url);
                        if let Some(old) = &self.info.card.card {
                            c.fill(old);
                        }
                        // La portada del fichero manda; la de una petición anterior se cambia.
                        let img = i.cover.filter(|_| !self.info.own_cover).map(|c| c.data);
                        ask.save(&c, img.as_deref());
                        self.info.card.card = Some(c);
                        self.info_apply_card();
                        if img.is_some() {
                            self.info_set_cover(img);
                        }
                        self.tags_from_info();
                    }
                    Err(e) => self.info_tell(e),
                }
            }
            Job::Candidates(p, r) if cur.as_ref() == Some(&p) => {
                self.info.card.lyric_searching = false;
                match r {
                    Ok(c) if c.is_empty() => self.st.msg(tr("LETRA NO ENCONTRADA")),
                    Ok(c) => {
                        let mut v = vec![MenuItem::header(tr("Letras en LRCLIB"))];
                        v.extend(c.iter().enumerate().map(|(i, c)| MenuItem::new(&c.label, Action::InfoLyric(i))));
                        self.info.card.candidates = c;
                        self.open_menu(v);
                    }
                    Err(e) => self.st.msg(trf!("ERROR: {}", e)),
                }
            }
            _ => {}
        }
    }

    fn info_query(&self, path: &Path, force: bool) -> Option<Query> {
        self.lyric_query_of(path, self.info_live(), &self.info.card.ask, force)
    }

    /// Consulta de letra, la misma para Info y la visualización: se busca una vez para las dos.
    pub(super) fn lyric_query_of(&self, path: &Path, live: bool, a: &Ask, force: bool) -> Option<Query> {
        let (title, artist) = song_of(a);
        // Un rótulo de emisora sin artista puede ser un eslogan: solo se busca si se pide.
        (!title.is_empty() && (force || !live || !artist.is_empty())).then(|| Query {
            path: lyric_path(path, live, a),
            title,
            artist,
            album: a.album.clone(),
            duration: a.duration,
            online: force || self.st.cfg.lyrics_online,
            force,
        })
    }

    fn info_lyric_tick(&mut self, path: &Path) {
        let lp = lyric_path(path, self.info_live(), &self.info.card.ask);
        let now = match self.lyrics.cache.get(&lp) {
            Some(l) => Some(l.clone()),
            None => match self.info_query(path, self.info.card.lyric_searching) {
                Some(q) => self.lyrics.get(q),
                None => Some(None),
            },
        };
        let same = match (&now, &self.info.card.lyric) {
            (Some(Some(a)), Some(Some(b))) => Arc::ptr_eq(a, b),
            (Some(None), Some(None)) | (None, None) => true,
            _ => false,
        };
        if !same {
            if now.is_some() {
                self.info.card.lyric_searching = false;
            }
            self.info.card.lyric = now;
            self.info.card.lyric_y = None;
            self.info.card.scroll = 0.0;
            self.mark(self.ik);
        }
        let line = match &self.info.card.lyric {
            Some(Some(l)) if l.synced && !self.info_live() && self.st.status.path.as_deref() == Some(path) => {
                let t = self.st.status.position + self.lyrics.offset(path);
                l.lines.partition_point(|x| x.0 <= t).checked_sub(1)
            }
            _ => None,
        };
        let back = self.info.card.manual.is_some_and(|t| t.elapsed() >= FOLLOW);
        if back {
            self.info.card.manual = None;
        }
        if line != self.info.card.line || back || self.info.card.moving {
            self.info.card.line = line;
            self.mark(self.ik);
        }
    }

    fn info_artist_tick(&mut self, path: &Path) {
        if self.info.card.artist_req.as_deref() == Some(path) || service(path).is_none() {
            return;
        }
        self.info.card.artist_req = Some(path.to_path_buf());
        let (reg, p) = (self.st.reg.clone(), path.to_path_buf());
        self.job(move || {
            let r = reg.input_for(&p).and_then(|i| i.artist(&p)).unwrap_or_else(|| Err(kinamp_core::err!("sin ficha")));
            Job::Artist(p, r.map_err(|e| e.to_string()))
        });
    }

    /// Ficha guardada de la pista mostrada (disco, sin red). Devuelve su portada si la hay.
    pub(super) fn info_cached_card(&mut self) -> Option<Arc<[u8]>> {
        let (c, img) = self.info.card.ask.cached();
        self.info.card.card = c;
        img.map(Arc::from)
    }

    /// Ficha recién guardada de `ask` (petición automática): se enseña si es la mostrada.
    pub(super) fn info_refresh_card(&mut self, ask: &Ask) {
        if self.win(self.ik).is_none() || !self.info.card.ask.same(ask) {
            return;
        }
        let img = self.info_cached_card();
        self.info_apply_card();
        if !self.info.own_cover && img.is_some() {
            self.info_set_cover(img);
        }
        self.mark(self.ik);
    }

    /// «Completar datos»: MusicBrainz (plugin), solo porque lo pide el usuario.
    pub(super) fn info_complete(&mut self) {
        if self.info.card.busy {
            return;
        }
        let a = self.info.card.ask.clone();
        self.info.card.note.clear();
        if a.isrc.is_empty() && a.title.is_empty() {
            self.info.card.note = tr("Faltan el título o el artista para buscar").into();
        } else if let Some(plug) = self.mb_plugin() {
            self.info.card.busy = true;
            let cover = !self.info.own_cover;
            self.job(move || {
                let r = musicbrainz::complete(&plug, &a, cover);
                if !matches!(r, Ok(None)) {
                    return Job::Card(a, r);
                }
                // Sin coincidencia segura: las parecidas, para que elija el usuario.
                let f = musicbrainz::search(&plug, &plain_title(&a.title, &a.artist), &a.artist, "").map(|h| h.iter().take(12).map(from_mb).collect());
                Job::Found(a, f)
            });
        } else {
            self.info.card.note = tr("Active el plugin «MusicBrainz» en Preferencias → Miscelánea para buscar en línea").into();
        }
        self.mark(self.ik);
    }

    pub(super) fn info_pick_lyric(&mut self, i: usize) {
        let Some(path) = self.info_path() else { return };
        if let (Some(c), Some(q)) = (self.info.card.candidates.get(i).cloned(), self.info_query(&path, false)) {
            self.lyrics.choose(&q, &c.text);
            self.mark(self.ik);
        }
    }

    pub(super) fn info_click(&mut self, b: InfoBtn) {
        let path = self.info_path();
        match b {
            InfoBtn::Grow(_) => self.info_toggle_big(),
            InfoBtn::Pen | InfoBtn::Complete => {
                let mut v = self.info_sources();
                if path.as_ref().is_some_and(|p| !kinamp_core::is_url(p)) {
                    v.push(MenuItem::sep());
                    v.push(MenuItem::new(tr("Editar etiquetas…"), Action::InfoTags));
                }
                self.open_menu(v);
            }
            InfoBtn::Tab(t) => {
                self.st.cfg.info_tab = t;
                self.st.dirty_cfg = true;
                (self.info.card.scroll, self.info.card.lyric_y) = (0.0, None);
            }
            InfoBtn::Open(s) => {
                if self.info.card.ask.title.is_empty() && path.as_ref().is_some_and(|p| service(p).is_none()) {
                    self.info_tell(tr("La emisora no dice qué canción suena: identifíquela con «¿Qué suena?» (Ctrl+Mayús+I)").into());
                    return;
                }
                let a = &self.info.card.ask;
                let known = self.info.card.card.as_ref().is_some_and(|c| c.links.iter().any(|l| l.0 == "apple music"));
                if s == Site::AppleMusic && !known && path.is_some() && !a.artist.is_empty() {
                    let (t, a) = (a.title.clone(), a.artist.clone());
                    std::thread::spawn(move || open_web(&crate::apple::page(&t, &a)));
                } else if let Some(p) = path {
                    open_web(&site_url(s, &p, &self.info.card.ask, self.info.card.card.as_ref()));
                }
            }
            InfoBtn::Link(i) => {
                if let Some(u) = self.info.card.links.get(i as usize) {
                    open_web(u);
                }
            }
            InfoBtn::LyricShift(d) => {
                if let Some(p) = path {
                    self.lyrics.nudge(&p, d as f64 * 0.5);
                }
            }
            InfoBtn::LyricSearch => {
                if let Some(p) = path {
                    let lp = lyric_path(&p, self.info_live(), &self.info.card.ask);
                    self.lyrics.forget(&lp);
                    self.info.card.lyric_searching = true;
                }
            }
            InfoBtn::LyricOther => {
                if let Some(p) = path
                    && let Some(q) = self.info_query(&p, true)
                    && !self.info.card.lyric_searching
                {
                    self.info.card.lyric_searching = true;
                    self.job(move || Job::Candidates(p, crate::lyrics::candidates(&q)));
                }
            }
        }
        self.mark(self.ik);
    }

    pub(super) fn info_wheel(&mut self, d: f32) {
        if !self.info_big() {
            return;
        }
        let c = &mut self.info.card;
        if self.st.cfg.info_tab == 1 && c.line.is_some() {
            c.manual = Some(Instant::now());
            c.lyric_y = Some(c.lyric_y.unwrap_or(0.0) - d * 30.0);
        } else {
            c.scroll = (c.scroll - d * 30.0).clamp(0.0, c.scroll_max);
        }
        self.mark(self.ik);
    }

    pub(super) fn info_btn_at(&self, x: f32, y: f32) -> Option<InfoBtn> {
        self.info.card.btns.iter().find(|b| b.0.contains(x as i32, y as i32)).map(|b| b.1)
    }

    fn info_icon(&mut self, cv: &mut Canvas, b: InfoBtn, r: Rect, z: f32, fg: Color) {
        let hov = self.info_hover() == Some(b);
        let flat = matches!(b, InfoBtn::Pen | InfoBtn::Grow(_));
        let r = if hov && !flat { r.grow(1) } else { r };
        let pr = r.scale(z);
        let px = pr.w.max(4) as u32;
        let i = match self.info.card.icons.iter().position(|i| i.0 == b && i.1 == px) {
            Some(i) => i,
            None => {
                let (back, fore) = match b {
                    InfoBtn::Open(s) => (Some(s.color()), s.ink()),
                    _ => (None, fg),
                };
                if self.info.card.icons.len() > 24 {
                    self.info.card.icons.clear();
                }
                self.info.card.icons.push((b, px, icon(b, px, back, fore)));
                self.info.card.icons.len() - 1
            }
        };
        if flat {
            cv.round_rect(pr, 3.0 * z, with_alpha(fg, if hov { 70 } else { 32 }), with_alpha(fg, if hov { 70 } else { 32 }));
        }
        let img = &self.info.card.icons[i].2;
        cv.blit(img, Rect::new(0, 0, px as i32, px as i32), pr.x, pr.y, 255);
        if let InfoBtn::Open(s) = b
            && let Some((t, sz)) = s.letters()
        {
            let w = self.text_w(t, z, sz);
            // Las minúsculas quedan bajas en su caja: dos puntos arriba.
            self.label_sz(cv, t, r.x + (r.w - w) / 2, r.y - if sz > 10.0 { 2 } else { 0 }, r.h, z, s.ink(), sz);
        }
        self.info.card.btns.push((r, b));
    }

    fn info_hover(&self) -> Option<InfoBtn> {
        let (x, y) = self.win(self.ik)?.cursor;
        let k = if self.ik == Kind::Info { 1.0 } else { SIDE_K };
        self.info_btn_at(x / k, y / k)
    }

    /// Lápiz junto al título (también en la vista compacta).
    pub(super) fn info_pen(&mut self, cv: &mut Canvas, x: i32, y: i32, z: f32, fg: Color) {
        self.info_icon(cv, InfoBtn::Pen, Rect::new(x, y, 14, 14), z, fg);
    }

    /// Botón para ampliar o reducir, arriba a la derecha del contenido.
    pub(super) fn info_grow(&mut self, cv: &mut Canvas, area: Rect, z: f32, fg: Color) {
        let big = self.info_big();
        self.info_icon(cv, InfoBtn::Grow(big), Rect::new(area.x + area.w - 18, area.y + 4, 14, 14), z, fg);
    }

    /// Iconos de los cinco servicios en fila (vista compacta).
    pub(super) fn info_icons(&mut self, cv: &mut Canvas, mut x: i32, y: i32, side: i32, z: f32, fg: Color) {
        for s in LISTEN.into_iter().chain(SEE) {
            self.info_icon(cv, InfoBtn::Open(s), Rect::new(x, y, side, side), z, fg);
            x += side + 4;
        }
    }

    pub(super) fn info_album_year(&self) -> String {
        let year = nonempty(&self.info.card.info.date).or(self.info.card.card.as_ref().map(|c| c.date.clone())).map(|d| d.chars().take(4).collect::<String>()).unwrap_or_default();
        [self.info.album.clone(), if self.info_live() { String::new() } else { year }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// Línea breve para la vista compacta: aviso si no suena; si no, formato y duración.
    pub(super) fn info_brief(&self) -> String {
        if let Some(w) = self.info_warning() {
            return w;
        }
        let i = &self.info.card.info;
        [i.duration.filter(|d| *d > 0.0).map(clock), nonempty(&Some(i.codec.clone())), i.bitrate_kbps.map(|b| format!("{b} kbps"))].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// Fichero sin artista en sus etiquetas: se muestran el título y el artista de la ficha.
    pub(super) fn info_apply_card(&mut self) {
        let Some(c) = self.info.card.card.as_ref().filter(|c| !c.artist.is_empty()) else { return };
        // Según lo que trae el fichero, no lo mostrado: otra petición cambia los datos de la anterior.
        let (ask, live) = (&self.info.card.ask, self.info.card.station.is_some());
        if ask.artist.is_empty() && !live && !c.title.is_empty() {
            (self.info.title, self.info.artist) = (c.title.clone(), c.artist.clone());
        }
        if ask.album.is_empty() && !live {
            self.info.album = c.album.clone();
        }
    }

    /// Canción identificada con «¿Qué suena?»: guarda su álbum y su fecha para la ficha. En un
    /// fichero sin artista en las etiquetas, también el título y el artista.
    pub(super) fn info_heard(&mut self, path: &Path, title: &str, artist: &str, album: &str, date: &str) {
        let live = kinamp_core::is_url(path);
        let ask = if live {
            Ask { title: title.into(), artist: artist.into(), ..Default::default() }
        } else if self.info_path().as_deref() == Some(path) && self.info.card.ask.artist.is_empty() {
            self.info.card.ask.clone()
        } else {
            return;
        };
        if ask.title.is_empty() || ask.cached().0.is_some() {
            return;
        }
        let from = ["album", "date"].map(|k| (k.to_string(), "AudD".to_string())).into();
        ask.save(&Card { title: title.into(), artist: artist.into(), album: album.into(), date: date.into(), from, ..Default::default() }, None);
        if !live {
            // Vuelve a montar la ficha con lo guardado.
            self.info.key = None;
        }
    }

    /// «Completar datos con…» (lápiz y menú contextual).
    pub(super) fn info_sources(&self) -> Vec<MenuItem> {
        let t = if self.info.card.card.is_some() { tr("Volver a pedir los datos a") } else { tr("Completar datos con") };
        let mut v = vec![MenuItem::header(t)];
        v.extend(SOURCES.iter().map(|(n, s)| MenuItem::new(n, s.map_or(Action::InfoComplete, Action::InfoFind))));
        v.push(MenuItem::new(tr("Enlace copiado (Apple Music, SoundCloud, Spotify)"), Action::InfoLink));
        v
    }

    pub(super) fn info_find(&mut self, s: u8) {
        let a = self.info.card.ask.clone();
        self.info.card.note.clear();
        if a.title.is_empty() {
            self.info.card.note = tr("Faltan el título o el artista para buscar").into();
        } else if !self.info.card.busy {
            self.info.card.busy = true;
            let reg = self.st.reg.clone();
            self.job(move || {
                let r = find_in(&reg, s as usize, &a.title, &a.artist);
                Job::Found(a, r)
            });
        }
        self.mark(self.ik);
    }

    pub(super) fn info_link(&mut self) {
        match copied_link() {
            Some(u) => self.info_fill(u),
            None => self.info_tell(tr("Copie antes el enlace de una canción de Spotify, SoundCloud o Apple Music").into()),
        }
    }

    pub(super) fn info_pick(&mut self, i: usize) {
        if let Some((u, _)) = self.info.card.found.get(i).cloned() {
            self.info_fill(u);
        }
    }

    fn info_fill(&mut self, url: String) {
        if self.info.card.busy {
            return;
        }
        self.info.card.busy = true;
        self.info.card.note.clear();
        let (reg, a) = (self.st.reg.clone(), self.info.card.ask.clone());
        if let Some((rec, rel)) = url.strip_prefix(MB).and_then(|s| s.split_once('/')) {
            let (rec, rel, cover, plug) = (rec.to_string(), rel.to_string(), !self.info.own_cover, self.mb_plugin());
            self.job(move || {
                let r = plug.map_or(Ok(None), |p| musicbrainz::complete_hit(&p, &a, &rec, &rel, cover));
                Job::Card(a, r)
            });
            return;
        }
        self.job(move || {
            let r = details_of(&reg, &url);
            Job::Filled(a, url, r)
        });
        self.mark(self.ik);
    }

    /// Aviso de «Completar datos»: en la ficha y, en la vista compacta, en la ventana principal.
    fn info_tell(&mut self, s: String) {
        if !self.info_big() {
            self.st.msg(&s);
        }
        self.info.card.note = s;
        self.mark(self.ik);
    }

    /// Botón de texto; devuelve su anchura.
    #[allow(clippy::too_many_arguments)]
    fn info_button(&mut self, cv: &mut Canvas, b: InfoBtn, s: &str, x: i32, y: i32, z: f32, fg: Color) -> i32 {
        let r = Rect::new(x, y, self.text_w(s, z, SZ) + 12, 17);
        let k = if self.info_hover() == Some(b) { 80 } else { 44 };
        cv.round_rect(r.scale(z), 3.0 * z, with_alpha(fg, k), with_alpha(fg, k * 2 / 3));
        self.label_sz(cv, s, r.x + 6, r.y, r.h, z, fg, SZ);
        self.info.card.btns.push((r, b));
        r.w
    }

    fn info_warning(&self) -> Option<String> {
        let (p, e) = self.st.failed.as_ref()?;
        if self.st.status.state != kinamp_engine::PlayState::Stopped || Some(p) != self.info.key.as_ref()?.path.as_ref() {
            return None;
        }
        if service(p) == Some("SoundCloud") {
            return Some(tr("SoundCloud se escucha en su web: ábralo con su icono").into());
        }
        Some(if e.contains("deniega la clave") { tr("No suena: Spotify no entrega el audio a esta cuenta").into() } else { trf!("No suena: {}", e) })
    }

    pub(super) fn draw_info_card(&mut self, cv: &mut Canvas, area: Rect, z: f32, bg: Color, fg: Color) {
        let a = area.shrink(PAD + 1);
        let dim = |k: f32| lerp_color(fg, bg, k);
        let clip = area.scale(z);
        cv.set_clip(Some(clip));
        // Cabecera: portada y, al lado, título (dos líneas), artista y álbum · año.
        // En RadioCast, alta y estrecha: la portada arriba, grande, y el texto debajo.
        let tall = self.ik != Kind::Info;
        let side = if tall { (a.w - 40).min(a.h * 36 / 100).max(48) } else { (a.w * 36 / 100).min(a.h * 32 / 100).clamp(48, 150) };
        let cov = Rect::new(if tall { a.x + (a.w - side) / 2 } else { a.x }, a.y, side, side);
        self.info_cover(cv, cov.scale(z), bg, fg, z);
        let (tx, tw) = if tall { (a.x + 2, a.w - 2) } else { (a.x + side + 8, a.w - side - 8) };
        let album = self.info_album_year();
        let title = if self.info.key.as_ref().is_none_or(|k| k.path.is_none()) { tr("Nada sonando").to_string() } else { self.info.title.clone() };
        let mut lines: Vec<(String, f32, Color)> = Vec::new();
        for (s, sz, max, c) in [(title, if tall { 14.0 } else { 15.0 }, if tall { 2 } else { 3 }, fg), (self.info.artist.clone(), 12.0, 2, dim(0.18)), (album, 11.0, 2, dim(0.36))] {
            let room = tw - if lines.is_empty() { if tall { 22 } else { 36 } } else { 0 };
            let w = self.wrap_lines(&s, room, sz);
            let n = w.len();
            for (i, l) in w.into_iter().take(max).enumerate() {
                lines.push((if i + 1 == max && n > max { format!("{l}…") } else { l }, sz, c));
            }
        }
        let total: f32 = lines.iter().map(|l| l.1 * 1.25).sum();
        let mut y = if tall { (a.y + side + 5) as f32 } else { a.y as f32 + ((side as f32 - total) / 2.0).max(0.0) };
        for (i, (s, sz, c)) in lines.iter().enumerate() {
            if !tall && y as i32 - a.y >= side - 6 {
                break;
            }
            let h = (sz * 1.25) as i32;
            self.label_sz(cv, s, tx, y as i32, h, z, *c, *sz);
            if i == 0 && self.info_path().is_some() {
                let w = self.text_w(s, z, *sz);
                self.info_pen(cv, tx + w + 5, y as i32 + (h - 14) / 2, z, fg);
            }
            y += sz * 1.25;
        }
        let mut y = if tall { y as i32 + 5 } else { a.y + side + 5 };
        if let Some(w) = self.info_warning() {
            let ls: Vec<String> = self.wrap_lines(&w, a.w - 14, SZ);
            let n = ls.len().min(3) as i32;
            let r = Rect::new(a.x, y, a.w, n * 13 + 7);
            cv.fill(r.scale(z), 0xD85A_3B0D);
            cv.fill(Rect::new(r.x, r.y, 2, r.h).scale(z), 0xFFFF_B338);
            for (i, l) in ls.iter().take(3).enumerate() {
                self.label_sz(cv, l, r.x + 8, r.y + 4 + i as i32 * 13, 13, z, 0xFFFF_E9C2, SZ);
            }
            y += r.h + 4;
        }
        // Pestañas.
        let mut x = a.x;
        for (i, t) in TABS.iter().enumerate() {
            let r = Rect::new(x, y, self.text_w(tr(t), z, 11.0) + 16, TAB_H);
            let on = self.st.cfg.info_tab as usize == i;
            if on {
                cv.fill(r.scale(z), with_alpha(0xFF00_0000, 90));
                cv.fill(Rect::new(r.x, r.y, r.w, 1).scale(z), fg);
            }
            let hov = self.info_hover() == Some(InfoBtn::Tab(i as u8));
            self.label_sz(cv, tr(t), r.x + 8, r.y, r.h, z, if on || hov { fg } else { dim(0.35) }, 11.0);
            self.info.card.btns.push((r, InfoBtn::Tab(i as u8)));
            x += r.w;
        }
        y += TAB_H;
        let foot = a.y + a.h - FOOT_H;
        let body = Rect::new(area.x, y, area.w, foot - y);
        cv.fill(body.scale(z), with_alpha(0xFF00_0000, 70));
        if body.h > 20 && self.info_path().is_some() {
            let head = self.info.card.btns.len();
            cv.set_clip(Some(body.scale(z)));
            let inner = Rect::new(a.x, body.y + 4, a.w, body.h - 8);
            match self.st.cfg.info_tab {
                1 => self.draw_info_lyrics(cv, inner, z, bg, fg),
                2 => self.draw_info_artist(cv, inner, z, bg, fg),
                _ => self.draw_info_data(cv, inner, z, bg, fg),
            }
            // Botones desplazados fuera de la vista: no se pueden pulsar.
            let mut i = 0;
            self.info.card.btns.retain(|b| {
                i += 1;
                i <= head || (b.0.y >= body.y && b.0.y + b.0.h <= body.y + body.h)
            });
            cv.set_clip(Some(clip));
        }
        if self.info_path().is_some() {
            self.draw_info_foot(cv, Rect::new(a.x, foot + 4, a.w, FOOT_H - 4), z, bg, fg);
        }
        if !tall {
            self.info_grow(cv, area, z, fg);
        }
        if self.info.src.is_none() && self.info_path().is_some() {
            self.info.card.btns.push((cov, InfoBtn::Pen));
        }
        cv.set_clip(None);
    }

    fn draw_info_foot(&mut self, cv: &mut Canvas, r: Rect, z: f32, bg: Color, fg: Color) {
        let c = lerp_color(fg, bg, 0.3);
        let synced = matches!(&self.info.card.lyric, Some(Some(l)) if l.synced) && !self.info_live();
        if self.st.cfg.info_tab == 1 && matches!(self.info.card.lyric, Some(Some(_))) {
            let mut x = r.x;
            if synced && let Some(p) = self.info_path() {
                x += self.info_button(cv, InfoBtn::LyricShift(-1), "−", x, r.y + 2, z, fg) + 4;
                let s = crate::i18n::decimal_comma(format!("{:+.1} s", self.lyrics.offset(&p)));
                self.label_sz(cv, &s, x, r.y + 2, 17, z, c, SZ);
                x += self.text_w(&s, z, SZ) + 4;
                x += self.info_button(cv, InfoBtn::LyricShift(1), "+", x, r.y + 2, z, fg) + 8;
            }
            let s = if self.info.card.lyric_searching { tr("Buscando…") } else { tr("Otra letra…") };
            x += self.info_button(cv, InfoBtn::LyricOther, s, x, r.y + 2, z, fg) + 8;
            if let Some(Some(l)) = &self.info.card.lyric {
                let s = tr(l.source);
                let w = self.text_w(s, z, 9.5);
                if x + w <= r.x + r.w {
                    self.label_sz(cv, s, r.x + r.w - w, r.y + 2, 17, z, c, 9.5);
                }
            }
            return;
        }
        let (listen, see) = (tr("Escuchar en"), tr("Ver en"));
        let (wl, ws) = (self.text_w(listen, z, SZ), self.text_w(see, z, SZ));
        let icons = (LISTEN.len() + SEE.len()) as i32 * (ICON + 5);
        let words = wl + ws + 18 + icons <= r.w;
        let mut x = r.x;
        // Si no caben los dos rótulos, solo el primero y una raya antes de «Ver en».
        if words || wl + 16 + icons <= r.w {
            self.label_sz(cv, listen, x, r.y, ICON + 2, z, c, SZ);
            x += wl + 6;
        }
        for s in LISTEN {
            self.info_icon(cv, InfoBtn::Open(s), Rect::new(x, r.y + 1, ICON, ICON), z, fg);
            x += ICON + 5;
        }
        if words {
            x += 4;
            self.label_sz(cv, see, x, r.y, ICON + 2, z, c, SZ);
            x += ws + 6;
        } else {
            cv.fill(Rect::new(x, r.y + 4, 1, ICON - 6).scale(z), with_alpha(fg, 70));
            x += 6;
        }
        for s in SEE {
            self.info_icon(cv, InfoBtn::Open(s), Rect::new(x, r.y + 1, ICON, ICON), z, fg);
            x += ICON + 5;
        }
        x += 1;
        // Nombre del servicio bajo el puntero, si cabe.
        if let Some(InfoBtn::Open(s)) = self.info_hover()
            && x + self.text_w(s.name(), z, 9.5) <= r.x + r.w
        {
            self.label_sz(cv, s.name(), x, r.y, ICON + 2, z, c, 9.5);
        }
    }

    /// Fin de una pestaña con desplazamiento: `h` = alto total del contenido.
    fn info_scroll_end(&mut self, cv: &mut Canvas, r: Rect, h: i32, z: f32, fg: Color) {
        let c = &mut self.info.card;
        c.scroll_max = (h - r.h).max(0) as f32;
        if c.scroll > c.scroll_max {
            c.scroll = c.scroll_max;
        }
        if c.scroll_max > 0.0 {
            let th = (r.h * r.h / h).max(12);
            let ty = r.y + ((r.h - th) as f32 * c.scroll / c.scroll_max) as i32;
            cv.fill(Rect::new(r.x + r.w + 2, ty, 2, th).scale(z), with_alpha(fg, 110));
        }
    }

    fn draw_info_data(&mut self, cv: &mut Canvas, r: Rect, z: f32, bg: Color, fg: Color) {
        let path = self.info_path().unwrap_or_default();
        let live = self.info_live();
        let (src, file_src) = match kinamp_core::url_scheme(&path) {
            _ if service(&path).is_some() => {
                let s = service(&path).unwrap_or_default();
                (s, s)
            }
            Some("cdda") => ("CD", "CD"),
            Some("fm") => ("RDS", "SDR"),
            Some(_) if live => (tr("Emisora"), tr("Emisora")),
            Some(_) => (tr("Red"), tr("Red")),
            None => (tr("Etiquetas"), tr("Fichero")),
        };
        let c = &self.info.card;
        let v = rows(&c.info, c.station.as_deref(), &self.info.artist, c.card.as_ref(), src, file_src);
        let lw = v.iter().map(|x| x.0).collect::<Vec<_>>().into_iter().map(|s| self.text_w(s, z, SZ)).max().unwrap_or(0).min(r.w * 38 / 100) + 8;
        let y0 = r.y - self.info.card.scroll as i32;
        let mut y = y0;
        for (label, val, src) in v {
            let sw = self.text_w(&src, z, 9.0);
            // La procedencia va a la derecha si queda sitio para el valor.
            let show = r.w - lw - sw > 90;
            let ls = self.wrap_lines(&val, r.w - lw - if show { sw + 6 } else { 0 }, SZ);
            let l = self.font.as_mut().map(|f| f.ellipsize(label, SZ * z, (lw - 4) as f32 * z)).unwrap_or_default();
            self.label_sz(cv, &l, r.x, y, ROW, z, lerp_color(fg, bg, 0.4), SZ);
            if show {
                self.label_sz(cv, &src, r.x + r.w - sw, y, ROW, z, lerp_color(fg, bg, 0.5), 9.0);
            }
            for s in ls {
                self.label_sz(cv, &s, r.x + lw, y, ROW, z, fg, SZ);
                y += ROW;
            }
        }
        y += 4;
        y = self.info_note(cv, r, y, z, bg, fg);
        self.info_scroll_end(cv, r, y - y0, z, fg);
    }

    /// «Completar datos» (si aún no hay ficha de MusicBrainz), su progreso o su aviso.
    fn info_note(&mut self, cv: &mut Canvas, r: Rect, mut y: i32, z: f32, bg: Color, fg: Color) -> i32 {
        if self.info.card.busy {
            self.label_sz(cv, tr("Buscando…"), r.x, y, ROW, z, lerp_color(fg, bg, 0.3), SZ);
            return y + ROW;
        }
        let note = self.info.card.note.clone();
        for l in self.wrap_lines(&note, r.w, SZ) {
            self.label_sz(cv, &l, r.x, y, ROW, z, lerp_color(fg, bg, 0.25), SZ);
            y += ROW;
        }
        // Sin consultar aún a ningún servicio (la de una canción identificada solo trae el álbum).
        let fresh = self.info.card.card.as_ref().is_none_or(|c| c.recording.is_empty() && c.links.is_empty());
        if fresh && note.is_empty() && !self.info.card.ask.title.is_empty() {
            self.info_button(cv, InfoBtn::Complete, tr("Completar datos…"), r.x, y, z, fg);
            y += 20;
        }
        y
    }

    fn draw_info_lyrics(&mut self, cv: &mut Canvas, r: Rect, z: f32, bg: Color, fg: Color) {
        let center = |app: &mut Self, cv: &mut Canvas, s: &str, y: i32, c: Color, sz: f32| {
            let w = app.text_w(s, z, sz);
            app.label_sz(cv, s, r.x + (r.w - w) / 2, y, (sz * 1.35) as i32, z, c, sz);
        };
        self.info.card.moving = false;
        let l = match self.info.card.lyric.clone() {
            Some(Some(l)) => l,
            other => {
                self.info.card.scroll_max = 0.0;
                let wait = other.is_none() || self.info.card.lyric_searching;
                let y = r.y + (r.h / 3 - 20).max(4);
                center(self, cv, if wait { tr("Buscando la letra…") } else { tr("Sin letra para esta pista") }, y, fg, 12.0);
                if !wait && !self.info.card.ask.title.is_empty() {
                    let mut y = y + 20;
                    for s in self.wrap_lines(tr("Se enviarán a LRCLIB el título, el artista, el álbum y la duración"), r.w - 20, 10.0) {
                        center(self, cv, &s, y, lerp_color(fg, bg, 0.35), 10.0);
                        y += 13;
                    }
                    let s = tr("Buscar letra");
                    let w = self.text_w(s, z, SZ) + 12;
                    self.info_button(cv, InfoBtn::LyricSearch, s, r.x + (r.w - w) / 2, y + 6, z, fg);
                }
                return;
            }
        };
        // Líneas ya partidas: (texto, línea de la letra, y, alto).
        let cur = self.info.card.line;
        let mut v: Vec<(String, usize, i32, i32)> = Vec::new();
        let mut y = 0;
        for (i, (_, s)) in l.lines.iter().enumerate() {
            let (sz, h) = if cur == Some(i) { (14.0, 19) } else { (11.5, 16) };
            let parts = if s.is_empty() { vec![String::new()] } else { self.wrap_lines(s, r.w - 8, sz) };
            for p in parts {
                v.push((p, i, y, h));
                y += h;
            }
            y += 4;
        }
        let total = y;
        let y0 = if cur.is_some() || (l.synced && self.st.playing() && !self.info_live()) {
            let mid = match cur {
                Some(c) => {
                    let own = v.iter().filter(|x| x.1 == c);
                    let (a, b) = own.fold((i32::MAX, 0), |m, x| (m.0.min(x.2), m.1.max(x.2 + x.3)));
                    (a + b) / 2
                }
                None => 0,
            };
            let want = (mid - r.h / 2) as f32;
            let at = match (self.info.card.lyric_y, self.info.card.manual) {
                (Some(y), Some(_)) => y.clamp(-(r.h as f32) / 2.0, (total - r.h / 2) as f32),
                // Se desliza hasta la línea nueva en vez de saltar.
                (Some(y), None) if (want - y).abs() > 0.75 => {
                    self.info.card.moving = true;
                    y + (want - y) * 0.22
                }
                _ => want,
            };
            self.info.card.lyric_y = Some(at);
            self.info.card.scroll_max = 0.0;
            r.y - at.round() as i32
        } else {
            self.info_scroll_end(cv, r, total, z, fg);
            r.y - self.info.card.scroll as i32
        };
        for (s, i, y, h) in v {
            let y = y0 + y;
            if y + h < r.y - 8 || y > r.y + r.h + 8 {
                continue;
            }
            let (c, sz) = match cur {
                Some(k) if k == i => (fg, 14.0),
                Some(k) => (lerp_color(fg, bg, (0.30 + k.abs_diff(i) as f32 * 0.08).min(0.65)), 11.5),
                None => (lerp_color(fg, bg, 0.12), 11.5),
            };
            center(self, cv, &s, y, c, sz);
        }
    }

    fn draw_info_artist(&mut self, cv: &mut Canvas, r: Rect, z: f32, bg: Color, fg: Color) {
        let dim = lerp_color(fg, bg, 0.35);
        let y0 = r.y - self.info.card.scroll as i32;
        let mut y = y0;
        let card = self.info.card.card.clone().unwrap_or_default();
        let (art, waiting) = match &self.info.card.artist {
            Some((_, Ok(a))) => (a.clone(), false),
            Some((_, Err(_))) => (ArtistInfo::default(), false),
            None => (ArtistInfo::default(), self.info.card.artist_req.is_some()),
        };
        let m = &card.artist_info;
        // Foto, nombre, lugar · años y géneros.
        let mut tx = r.x;
        if let Some(src) = &self.info.card.artist_src {
            let side = 64;
            let px = (side as f32 * z).round() as u32;
            if self.info.card.artist_img.as_ref().is_none_or(|i| i.1 != px) {
                self.info.card.artist_img = Some((scaled(src, px), px));
            }
            if let Some((img, _)) = &self.info.card.artist_img {
                let (iw, ih) = (img.w as i32, img.h as i32);
                let pr = Rect::new(r.x, y, side, side).scale(z);
                cv.blit(img, Rect::new(0, 0, iw, ih), pr.x + (pr.w - iw) / 2, pr.y + (pr.h - ih) / 2, 255);
            }
            tx += side + 8;
        }
        let name = [&art.name, &m.name, &self.info.artist].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default();
        let years = if m.years.is_empty() { art.years.clone() } else { m.years.clone() };
        let place = [m.area.clone(), years].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        let tw = r.x + r.w - tx;
        for (s, sz, c) in [(name, 14.0, fg), (place, SZ, dim), (m.genres.join(", "), SZ, dim)] {
            for l in self.wrap_lines(&s, tw, sz) {
                let h = (sz * 1.35) as i32;
                self.label_sz(cv, &l, tx, y, h, z, c, sz);
                y += h;
            }
        }
        if tx > r.x {
            y = y.max(y0 + 68);
        }
        y += 4;
        if waiting {
            self.label_sz(cv, tr("Buscando el artista…"), r.x, y, ROW, z, dim, SZ);
            y += ROW;
        }
        for l in self.wrap_lines(&art.bio, r.w, SZ) {
            if y + ROW > r.y && y < r.y + r.h {
                self.label_sz(cv, &l, r.x, y, ROW, z, lerp_color(fg, bg, 0.12), SZ);
            }
            y += ROW - 1;
        }
        let head = |app: &mut Self, cv: &mut Canvas, s: &str, y: &mut i32| {
            *y += 5;
            app.label_sz(cv, s, r.x, *y, ROW, z, dim, SZ);
            *y += ROW;
        };
        if !art.top.is_empty() {
            head(self, cv, tr("Más escuchadas"), &mut y);
            for (i, (t, d)) in art.top.iter().enumerate() {
                let s = self.font.as_mut().map(|f| f.ellipsize(&format!("{}. {t}", i + 1), SZ * z, (r.w - 40) as f32 * z)).unwrap_or_default();
                self.label_sz(cv, &s, r.x, y, ROW, z, fg, SZ);
                if let Some(d) = d {
                    let s = clock(*d);
                    let w = self.text_w(&s, z, SZ);
                    self.label_sz(cv, &s, r.x + r.w - w, y, ROW, z, dim, SZ);
                }
                y += ROW;
            }
        }
        if !art.related.is_empty() {
            head(self, cv, tr("Artistas parecidos"), &mut y);
            for l in self.wrap_lines(&art.related.join(" · "), r.w, SZ) {
                self.label_sz(cv, &l, r.x, y, ROW, z, fg, SZ);
                y += ROW;
            }
        }
        self.info.card.links = m.links.iter().map(|l| l.1.clone()).collect();
        if !m.links.is_empty() {
            head(self, cv, tr("Enlaces"), &mut y);
            let mut x = r.x;
            for (i, (k, _)) in m.links.iter().enumerate() {
                let s = link_label(k);
                let w = self.text_w(s, z, SZ) + 12;
                if x > r.x && x + w > r.x + r.w {
                    (x, y) = (r.x, y + 21);
                }
                x += self.info_button(cv, InfoBtn::Link(i as u8), s, x, y, z, fg) + 5;
            }
            y += 22;
        }
        y = self.info_note(cv, r, y + 4, z, bg, fg);
        self.info_scroll_end(cv, r, y - y0, z, fg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask() -> Ask {
        Ask { title: "Faro & mar".into(), artist: "Marea".into(), ..Default::default() }
    }

    #[test]
    fn rows_prefer_the_track_and_say_where_from() {
        let i = TrackInfo { album: Some("Álbum".into()), album_artist: Some("Marea".into()), date: Some("1999".into()), track_no: Some(3), disc_no: Some(1), duration: Some(200.4), codec: "FLAC".into(), sample_rate: 44_100, bits_per_sample: Some(16), ..Default::default() };
        let c = Card { date: "2001".into(), album: "Otro".into(), label: "Sello".into(), authors: vec!["A".into(), "B".into()], ..Default::default() };
        let v = rows(&i, None, "Marea", Some(&c), "S", "F");
        let find = |l: &str| v.iter().find(|r| r.0 == l).map(|r| (r.1.as_str(), r.2.as_str()));
        assert_eq!(find(tr("Publicado")), Some(("1999", "S")));
        assert_eq!(find(tr("Sello")), Some(("Sello", "MusicBrainz")));
        assert_eq!(find(tr("Autores")), Some(("A, B", "MusicBrainz")));
        assert_eq!(find(tr("Duración")), Some(("3:20", "F")));
        // Ni el artista del álbum repetido ni un álbum que ya se conoce.
        assert_eq!((find(tr("Artista del álbum")), find(tr("Álbum"))), (None, None));
    }

    #[test]
    fn links_to_services() {
        let p = Path::new("spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(site_url(Site::Spotify, p, &ask(), None), "spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(spotify_web("spotify:track:abc"), "https://open.spotify.com/track/abc");
        let f = Path::new("C:/a.mp3");
        assert_eq!(site_url(Site::Spotify, f, &ask(), None), "https://open.spotify.com/search/Marea%20Faro%20%26%20mar");
        assert_eq!(site_url(Site::SoundCloud, f, &ask(), None), "https://soundcloud.com/search?q=Marea%20Faro%20%26%20mar");
        let c = Card { recording: "id".into(), links: vec![("youtube".into(), "https://www.youtube.com/watch?v=x".into())], ..Default::default() };
        assert_eq!(site_url(Site::YouTube, f, &ask(), Some(&c)), "https://www.youtube.com/watch?v=x");
        assert_eq!(site_url(Site::YouTubeMusic, f, &ask(), Some(&c)), "https://music.youtube.com/watch?v=x");
        assert_eq!(site_url(Site::YouTubeMusic, f, &ask(), None), "https://music.youtube.com/search?q=Marea%20Faro%20%26%20mar");
        assert_eq!((video_id("https://youtu.be/a-B_1?t=3"), video_id("https://www.youtube.com/channel/UC1")), (Some("a-B_1"), None));
        let s = Path::new("https://soundcloud.com/u/t");
        assert_eq!((service(s), service(p), service(f)), (Some("SoundCloud"), Some("Spotify"), None));
        assert_eq!(site_url(Site::SoundCloud, s, &ask(), None), "https://soundcloud.com/u/t");
        assert_eq!(site_url(Site::AppleMusic, f, &ask(), None), "https://music.apple.com/search?term=Marea%20Faro%20%26%20mar");
        assert_eq!(site_url(Site::AmazonMusic, f, &ask(), None), "https://music.amazon.com/search/Marea%20Faro%20%26%20mar");
        assert_eq!(site_url(Site::MusicBrainz, f, &ask(), Some(&c)), "https://musicbrainz.org/recording/id");
    }

    #[test]
    fn tint_keeps_text_readable() {
        for (bg, fg) in [(0xFF00_0000, 0xFF00_FF00), (0xFFFF_FFFF, 0xFF00_0000), (0xFF20_2030, 0xFFE0_E0E0), (0xFF40_4040, 0xFF60_6060)] {
            for dom in [0xFFFF_FF00, 0xFF00_00FF, 0xFFFF_FFFF, 0xFF00_0000, 0xFFC0_4080] {
                let t = tinted(bg, fg, dom);
                assert!(contrast(t, fg) >= contrast(bg, fg).min(7.0) - 0.01, "{bg:x} {fg:x} {dom:x} → {t:x}");
            }
        }
        let red = image::RgbaImage::from_fn(20, 20, |x, _| if x < 10 { image::Rgba([200, 10, 10, 255]) } else { image::Rgba([128, 128, 128, 255]) });
        let d = dominant(&red);
        assert!((d >> 16 & 0xFF) > (d >> 8 & 0xFF) + 80, "{d:x}");
    }

    #[test]
    fn icons_have_shape() {
        for b in [InfoBtn::Pen, InfoBtn::Grow(true), InfoBtn::Grow(false), InfoBtn::Open(Site::Spotify), InfoBtn::Open(Site::YouTube), InfoBtn::Open(Site::YouTubeMusic), InfoBtn::Open(Site::AppleMusic), InfoBtn::Open(Site::SoundCloud)] {
            let n = (0..1600).filter(|i| glyph(b, (i % 40) as f32 / 40.0, (i / 40) as f32 / 40.0)).count();
            assert!((60..800).contains(&n), "{b:?}: {n}");
        }
        assert_eq!(clock(3725.2), "1:02:05");
    }
}
