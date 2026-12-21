//! Editor de etiquetas (desde la playlist: menú contextual o Alt+3): título, artista,
//! artista del álbum/grupo, álbum, año, pista, disco, género, compositor, comentario y
//! portada. Lectura/escritura con `lofty` (ID3v2 en MP3/WAV/AIFF, Vorbis comments en
//! FLAC/Ogg/Opus, MP4 en M4A, APE…). Formatos sin soporte (WMA, MIDI, MOD) se muestran
//! como no editables.
//!
//! - Varias pistas seleccionadas: los campos iguales en todas se muestran; los distintos,
//!   vacíos con «(varios valores)». Al guardar solo se escriben los campos cambiados, en
//!   todas las pistas.
//! - Pista que suena: el motor suelta el fichero (`Command::Release`), se reescribe y lo
//!   vuelve a abrir en el mismo punto (`Command::Reacquire`), sin cortar el sonido.
//! - «Buscar datos y portada en» MusicBrainz, Spotify, SoundCloud, Apple Music o en todos a la vez
//!   (o un enlace copiado): al elegir una coincidencia se rellenan los campos, lo que le falte se
//!   toma de las que coincidan ([`cross`]) y se descarga la portada. Solo al pulsar.
//! - La ventana se agranda desde la esquina inferior derecha (tamaño en `tags_size`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use kinamp_core::TrackInfo;
use kinamp_engine::Command;
use kinamp_skin::Img;
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::Tag;

use super::info_card;
use super::prefs::Hit;
use super::text::TextField;
use super::{App, Ctl, Kind};
use crate::gfx::{Canvas, Rect, lerp_color, with_alpha};
use crate::i18n::{n_, tr};
use crate::musicbrainz;
use crate::trf;

/// Tamaño mínimo y por defecto (unidades).
pub const TAGS_SIZE: (i32, i32) = (700, 560);
const TAGS_DEFAULT: (i32, i32) = (780, 640);
/// Esquina de redimensionado (unidades).
use super::genwin::GRIP;
/// Tope de una portada nueva (bytes).
const MAX_COVER: u64 = 16 << 20;
/// Fila de campos (rótulo encima) y alto del campo.
const ROW: i32 = 46;
const FIELD_H: i32 = 26;
const BTN_H: i32 = 26;
/// Coincidencia: dos líneas.
const RES_ROW: i32 = 40;
/// Lado de la portada.
const COVER: i32 = 176;

pub const FIELDS: [(&str, ItemKey); 10] = [
    (n_("Título"), ItemKey::TrackTitle),
    (n_("Artista"), ItemKey::TrackArtist),
    (n_("Artista del álbum / grupo"), ItemKey::AlbumArtist),
    (n_("Álbum"), ItemKey::AlbumTitle),
    (n_("Año"), ItemKey::RecordingDate),
    (n_("Pista"), ItemKey::TrackNumber),
    (n_("Disco"), ItemKey::DiscNumber),
    (n_("Género"), ItemKey::Genre),
    (n_("Compositor"), ItemKey::Composer),
    (n_("Comentario"), ItemKey::Comment),
];

/// Carátula: bytes de la imagen y su tipo MIME.
pub type Cover = (Vec<u8>, Option<MimeType>);

/// Resultado de un trabajo en segundo plano.
pub enum Job {
    Search(&'static str, Result<Vec<musicbrainz::Hit>, String>),
    Cover(Result<Option<Vec<u8>>, String>),
    /// Ficha con portada de un servicio; `true` = rellenar también los campos (enlace copiado).
    Full(String, bool, Result<TrackInfo, String>),
    Saved(PathBuf, Option<String>),
    SaveDone(Duration),
    /// Lectura de las etiquetas al abrir: (leídas, total) y el resultado.
    Reading(usize, usize),
    Read(Box<Selection>),
}

/// Lo leído de las pistas seleccionadas: valores comunes (vacío si difieren) y una sola portada.
#[derive(Default)]
pub struct Selection {
    paths: Vec<PathBuf>,
    vals: Vec<String>,
    mixed: Vec<bool>,
    cover: Option<Cover>,
    cover_mixed: bool,
    kind: String,
    bad: Vec<String>,
}

/// Más pistas que esto se leen en segundo plano (con progreso); menos, al momento.
const READ_INLINE: usize = 8;

/// Lee las etiquetas de `ps` y las compara al vuelo: guarda una sola portada de referencia y deja
/// de copiar portadas en cuanto difieren. `go(leídas, total)` = `false` cancela.
fn read_selection(ps: Vec<PathBuf>, mut go: impl FnMut(usize, usize) -> bool) -> Selection {
    let n = FIELDS.len();
    let total = ps.len();
    let mut s = Selection { mixed: vec![false; n], ..Default::default() };
    let mut first = true;
    for (i, p) in ps.into_iter().enumerate() {
        if !go(i, total) {
            break;
        }
        if kinamp_core::is_url(&p) {
            s.bad.push(tr("Las URLs no tienen etiquetas editables").to_string());
            continue;
        }
        match read_tags_with(&p, !s.cover_mixed) {
            Ok((v, c, k)) => {
                if first {
                    first = false;
                    s.vals = v;
                    s.cover = c;
                } else {
                    for (m, (a, b)) in s.mixed.iter_mut().zip(s.vals.iter().zip(&v)) {
                        *m |= a != b;
                    }
                    if !s.cover_mixed && c.as_ref().map(|x| &x.0) != s.cover.as_ref().map(|x| &x.0) {
                        s.cover_mixed = true;
                        s.cover = None;
                    }
                }
                s.kind = k;
                s.paths.push(p);
            }
            Err(e) => s.bad.push(trf!("No editable: {}", e)),
        }
    }
    if s.vals.is_empty() {
        s.vals = vec![String::new(); n];
    }
    for (v, m) in s.vals.iter_mut().zip(&s.mixed) {
        if *m {
            v.clear();
        }
    }
    s
}

#[derive(Default)]
pub struct TagUi {
    /// Pistas en edición (una o varias).
    pub paths: Vec<PathBuf>,
    pub fields: Vec<TextField>,
    /// Valores leídos (para saber qué ha cambiado). En un campo con valores distintos: "".
    pub orig: Vec<String>,
    /// Campo con valores distintos entre las pistas.
    pub mixed: Vec<bool>,
    pub cover: Option<Cover>,
    pub cover_mixed: bool,
    pub cover_changed: bool,
    pub cover_img: Option<Img>,
    pub editable: bool,
    pub info: String,
    /// Aviso de cambios sin guardar ya mostrado (una segunda pulsación descarta).
    pub warned: bool,
    /// Coincidencias de MusicBrainz y la elegida.
    pub hits: Vec<musicbrainz::Hit>,
    pub hit_sel: Option<usize>,
    /// Primera coincidencia visible.
    pub scroll: usize,
    pub searching: bool,
    /// Guardado en curso: (hechas, total, errores).
    pub saving: Option<(usize, usize, Vec<String>)>,
    /// Leyendo las etiquetas de la selección (en segundo plano).
    pub reading: bool,
    /// Clave de la ficha que guarda Info de esta pista (una sola), y la portada de esa ficha.
    ask: Option<musicbrainz::Ask>,
    info_img: Option<Vec<u8>>,
    /// Textos tras rellenar los huecos con esa ficha: cerrarlo así no avisa de cambios.
    auto: Option<Vec<String>>,
    jobs: Vec<Receiver<Job>>,
}

/// Lee las etiquetas: (valores de FIELDS, portada, descripción del formato).
pub fn read_tags(path: &Path) -> Result<(Vec<String>, Option<Cover>, String), String> {
    read_tags_with(path, true)
}

/// Como [`read_tags`]; con `cover` = `false` no copia la portada.
fn read_tags_with(path: &Path, cover: bool) -> Result<(Vec<String>, Option<Cover>, String), String> {
    let f = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let kind = format!("{:?} · {} {:?}", f.file_type(), tr("etiqueta"), f.primary_tag_type());
    let tag = f.primary_tag().or_else(|| f.first_tag());
    let vals = FIELDS.iter().map(|(_, k)| tag.and_then(|t| t.get_string(k)).unwrap_or("").to_string()).collect();
    let cover = tag.filter(|_| cover).and_then(|t| {
        let p = t.pictures().iter().find(|p| p.pic_type() == PictureType::CoverFront).or_else(|| t.pictures().first())?;
        Some((p.data().to_vec(), p.mime_type().cloned()))
    });
    Ok((vals, cover, kind))
}

/// Escribe en la etiqueta principal del formato (la crea si no existe) solo los campos de
/// `changes` (índice de FIELDS, valor; vacío = se borra). `cover`: `Some(None)` = quitar
/// portada; `None` = no tocar.
pub fn write_tags(path: &Path, changes: &[(usize, String)], cover: Option<Option<Cover>>) -> Result<(), String> {
    let mut f = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let tt = f.primary_tag_type();
    if f.primary_tag().is_none() {
        f.insert_tag(Tag::new(tt));
    }
    let tag = f.primary_tag_mut().ok_or(tr("sin etiqueta principal"))?;
    for (i, v) in changes {
        let Some((_, k)) = FIELDS.get(*i) else { continue };
        let v = v.trim();
        if v.is_empty() {
            tag.remove_key(k);
        } else {
            tag.insert_text(k.clone(), v.to_string());
        }
    }
    if let Some(c) = cover {
        tag.remove_picture_type(PictureType::CoverFront);
        if let Some((data, mime)) = c {
            tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, mime, None, data));
        }
    }
    tag.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Escribe en un fichero que el motor puede tener abierto (la pista que suena, o la anterior aún
/// sonando): lo suelta sin cortar el sonido y lo reabre en el mismo punto.
pub(super) fn released(eng: &std::sync::mpsc::Sender<Command>, p: &Path, f: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let (rt, rr) = channel();
    let _ = eng.send(Command::Release(p.to_path_buf(), rt));
    let r = match rr.recv_timeout(Duration::from_secs(3)) {
        Ok(true) => f(),
        Ok(false) => Err(tr("está entrando en un fundido; vuelva a intentarlo en unos segundos").to_string()),
        Err(_) => Err(tr("el motor no responde").to_string()),
    };
    let _ = eng.send(Command::Reacquire(p.to_path_buf()));
    r
}

/// Tipo MIME por la cabecera de la imagen (portadas descargadas).
pub(super) fn mime_sniff(d: &[u8]) -> Option<MimeType> {
    if d.starts_with(&[0xFF, 0xD8]) {
        Some(MimeType::Jpeg)
    } else if d.starts_with(b"\x89PNG") {
        Some(MimeType::Png)
    } else {
        None
    }
}

/// Portada → miniatura `px`×`px` (ARGB, encajada conservando proporción).
fn thumb(data: &[u8], px: u32) -> Option<Img> {
    let img = image::load_from_memory(data).ok()?.thumbnail(px, px).to_rgba8();
    let (w, h) = img.dimensions();
    let mut out = Img::new(w, h, 0);
    for (x, y, p) in img.enumerate_pixels() {
        out.px[(y * w + x) as usize] = u32::from_be_bytes([p[3], p[0], p[1], p[2]]);
    }
    Some(out)
}

/// Ficha de un servicio como coincidencia de la lista.
fn hit_of(url: &str, i: &TrackInfo) -> musicbrainz::Hit {
    let s = |v: &Option<String>| v.clone().unwrap_or_default();
    let n = |v: Option<u32>| v.filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default();
    musicbrainz::Hit {
        url: url.to_string(),
        title: s(&i.title),
        artist: s(&i.artist),
        album: s(&i.album),
        album_artist: s(&i.album_artist),
        year: s(&i.date).chars().take(4).collect(),
        track: n(i.track_no),
        disc: n(i.disc_no),
        genre: s(&i.genre),
        length: i.duration.unwrap_or(0.0),
        ..Default::default()
    }
}

/// Origen de la coincidencia que sale de la ficha de la ventana Info.
const INFO: &str = "Info";

/// Ficha que ya consultó Info, como coincidencia de la lista.
fn hit_of_card(c: &musicbrainz::Card) -> musicbrainz::Hit {
    let mut src: Vec<&str> = Vec::new();
    for (k, v) in [("album", c.album.as_str()), ("date", c.date.as_str()), ("genres", c.genres.first().map_or("", String::as_str))] {
        if !v.is_empty() && !src.contains(&c.source(k)) {
            src.push(c.source(k));
        }
    }
    musicbrainz::Hit {
        source: if src.is_empty() { INFO.into() } else { format!("{INFO}: {}", src.join(", ")) },
        url: c.links.iter().find(|l| info_card::link_service(&l.1).is_some()).map(|l| l.1.clone()).unwrap_or_default(),
        title: c.title.clone(),
        artist: c.artist.clone(),
        album: c.album.clone(),
        year: c.date.chars().take(4).collect(),
        genre: c.genres.first().cloned().unwrap_or_default(),
        composer: c.authors.join(", "),
        release: c.release.clone(),
        ..Default::default()
    }
}

/// Portada propia que no sea de Apple: las suyas, solo si no hay otra del mismo disco.
fn has_cover(h: &musicbrainz::Hit) -> bool {
    !h.release.is_empty() || (!h.url.is_empty() && crate::apple::id(&h.url).is_none())
}

fn same_song(a: &musicbrainz::Hit, b: &musicbrainz::Hit) -> bool {
    let n = crate::apple::norm;
    let (x, y) = (n(&a.artist), n(&b.artist));
    !x.is_empty() && !y.is_empty() && n(&a.title) == n(&b.title) && (x.contains(&y) || y.contains(&x))
}

fn same_album(a: &musicbrainz::Hit, b: &musicbrainz::Hit) -> bool {
    !a.album.is_empty() && crate::apple::norm(&a.album) == crate::apple::norm(&b.album)
}

/// La coincidencia `i` con lo que le falte tomado de las demás: el género, de la misma canción;
/// año, pista, disco y artista del álbum, solo si además es el mismo disco.
fn cross(hits: &[musicbrainz::Hit], i: usize) -> musicbrainz::Hit {
    let mut h = hits[i].clone();
    for o in hits.iter().enumerate().filter(|(j, o)| *j != i && same_song(&hits[i], o)).map(|x| x.1) {
        let gap = |a: &mut String, b: &String| {
            if a.is_empty() {
                a.clone_from(b);
            }
        };
        gap(&mut h.genre, &o.genre);
        if same_album(&hits[i], o) {
            gap(&mut h.year, &o.year);
            gap(&mut h.track, &o.track);
            gap(&mut h.disc, &o.disc);
            gap(&mut h.album_artist, &o.album_artist);
        }
    }
    h
}

/// Ordena: primero las que comparten más palabras con lo pedido; a igualdad, las de duración
/// parecida a la del fichero, las del disco escrito, las que no son recopilatorios de varios
/// artistas, y alternando servicios. `strict`: descarta a las que les falta la mitad de las palabras.
fn rank(hits: Vec<musicbrainz::Hit>, title: &str, artist: &str, album: &str, dur: Option<f64>, strict: bool) -> Vec<musicbrainz::Hit> {
    let words = |s: &str| s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
    let mut want = words(&format!("{title} {artist}"));
    want.sort();
    want.dedup();
    let norm = crate::apple::norm;
    let al = norm(album);
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut v: Vec<((usize, bool, bool, bool, usize), musicbrainz::Hit)> = hits
        .into_iter()
        .map(|h| {
            let has = words(&format!("{} {}", h.title, h.artist));
            let miss = want.iter().filter(|w| !has.contains(w)).count();
            let far = dur.is_some_and(|d| h.length <= 0.0 || (d - h.length).abs() > 5.0);
            let other = !al.is_empty() && norm(&h.album) != al;
            let (a, aa) = (norm(&h.artist), norm(&h.album_artist));
            let various = !aa.is_empty() && !aa.contains(&a) && !a.contains(&aa);
            // Puesto dentro de su servicio, entre las de su clase.
            let n = seen.entry(format!("{}{miss}{far}{other}{various}", h.source)).or_default();
            *n += 1;
            ((miss, far, other, various, *n), h)
        })
        .filter(|(k, _)| !strict || k.0 == 0 || k.0 * 2 < want.len())
        .collect();
    v.sort_by_key(|x| x.0);
    v.truncate(40);
    v.into_iter().map(|x| x.1).collect()
}

fn mime_of(p: &Path) -> Option<MimeType> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(MimeType::Jpeg),
        "png" => Some(MimeType::Png),
        "bmp" => Some(MimeType::Bmp),
        "gif" => Some(MimeType::Gif),
        _ => None,
    }
}

impl TagUi {
    pub fn dirty(&self) -> bool {
        self.cover_changed || !self.changes().is_empty()
    }

    /// Cambios que ha hecho el usuario (no solo los huecos que rellenó Info al abrir).
    fn touched(&self) -> bool {
        self.dirty() && self.auto.as_ref().is_none_or(|a| self.fields.iter().zip(a).any(|(f, t)| f.text != *t))
    }

    /// Campos cambiados (índice, valor nuevo).
    pub fn changes(&self) -> Vec<(usize, String)> {
        self.fields.iter().zip(&self.orig).enumerate().filter(|(_, (f, o))| f.text.trim() != o.trim()).map(|(i, (f, _))| (i, f.text.trim().to_string())).collect()
    }

    fn multi(&self) -> bool {
        self.paths.len() > 1
    }
}

impl App {
    /// Abre el editor con las pistas seleccionadas de la playlist (o la actual).
    pub fn open_tags(&mut self) {
        let ps: Vec<PathBuf> = {
            let pl = self.st.pl.lock().unwrap();
            let sel: Vec<PathBuf> = pl.items.iter().filter(|e| e.selected).map(|e| e.path.clone()).collect();
            if sel.is_empty() { pl.current.and_then(|i| pl.items.get(i)).map(|e| vec![e.path.clone()]).unwrap_or_default() } else { sel }
        };
        if ps.is_empty() {
            self.st.msg(tr("SELECCIONE UNA PISTA"));
            return;
        }
        self.open_tags_paths(ps);
    }

    /// Abre el editor con `ps` (también desde la ventana «Info»: la pista que suena).
    pub(super) fn open_tags_paths(&mut self, ps: Vec<PathBuf>) {
        self.tags_load(ps);
        if let Some(w) = self.win(Kind::TagEd) {
            w.window.focus_window();
            self.mark(Kind::TagEd);
        } else {
            self.tags_pending = true;
        }
    }

    /// Abre `ps` en el editor. Con muchas pistas (o en un disco lento) la lectura va en segundo
    /// plano con progreso, sin congelar la ventana; abrir otra selección o cerrar la cancela.
    fn tags_load(&mut self, ps: Vec<PathBuf>) {
        let n = FIELDS.len();
        let mut t = TagUi { fields: vec![TextField::new(""); n], orig: vec![String::new(); n], mixed: vec![false; n], ..Default::default() };
        // Capturas (`KINAMP_SCREENSHOT`): al momento, para que salga el editor ya lleno.
        if ps.len() <= READ_INLINE || std::env::var_os("KINAMP_SCREENSHOT").is_some() {
            self.tags = t;
            self.tags_loaded(read_selection(ps, |_, _| true));
            return;
        }
        let (tx, rx) = channel();
        t.jobs.push(rx);
        t.reading = true;
        t.info = trf!("Leyendo etiquetas… {} de {}", 0, ps.len());
        self.tags = t;
        std::thread::spawn(move || {
            // Cancelada si el editor ya no espera (otra selección o ventana cerrada).
            let s = read_selection(ps, |i, n| i % 16 != 0 || tx.send(Job::Reading(i, n)).is_ok());
            let _ = tx.send(Job::Read(Box::new(s)));
        });
    }

    fn tags_loaded(&mut self, s: Selection) {
        let t = &mut self.tags;
        t.reading = false;
        t.paths = s.paths;
        t.editable = !t.paths.is_empty();
        t.fields = s.vals.iter().map(|v| TextField::new(v)).collect();
        t.orig = s.vals;
        t.mixed = s.mixed;
        t.cover = s.cover;
        t.cover_mixed = s.cover_mixed;
        t.info = match (t.paths.len(), s.bad.len()) {
            (0, _) => s.bad.first().cloned().unwrap_or_default(),
            (1, 0) => s.kind,
            (k, 0) => trf!("{} pistas: lo que escriba se aplica a todas; «varios valores» vacío = no se toca", k),
            (k, b) => trf!("{} pistas editables; {} sin etiquetas editables", k, b),
        };
        self.tags_thumb();
        self.focus = None;
        self.tags.ask = self.tags_ask();
        self.tags_from_info();
    }

    /// Clave con la que Info guarda la ficha de la pista en edición (solo con una).
    fn tags_ask(&self) -> Option<musicbrainz::Ask> {
        let [p] = self.tags.paths.as_slice() else { return None };
        if let Some(a) = self.info_ask_for(p) {
            return Some(a);
        }
        let s = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
        let o = &self.tags.orig;
        Some(musicbrainz::Ask {
            title: s(&o[0]).or_else(|| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default(),
            artist: s(&o[1]).or_else(|| s(&o[2])).unwrap_or_default(),
            album: o[3].trim().to_string(),
            ..Default::default()
        })
    }

    /// Llegaron los datos de `ask`, pedidos al cambiar de canción.
    pub(super) fn tags_arrived(&mut self, ask: &musicbrainz::Ask) {
        if self.win(Kind::TagEd).is_some() && self.tags.ask.as_ref().is_some_and(|a| a.same(ask)) {
            self.tags_from_info();
        }
    }

    /// Aprovecha lo que ya consultó la ventana Info de esta pista (guardado en disco, sin red):
    /// rellena los campos vacíos y la portada que falte, y lo deja en la lista para aplicarlo
    /// entero. Al abrir el editor y, si ya estaba abierto, cuando Info recibe datos nuevos.
    pub(super) fn tags_from_info(&mut self) {
        let Some(a) = self.tags.ask.clone().filter(|_| self.tags.editable && self.tags.saving.is_none()) else { return };
        let (Some(c), img) = a.cached() else { return };
        let h = hit_of_card(&c);
        let touched = self.tags.touched();
        let mut n = 0;
        for (k, v) in [(0, &h.title), (1, &h.artist), (3, &h.album), (4, &h.year), (7, &h.genre), (8, &h.composer)] {
            if !v.is_empty() && self.tags.fields[k].text.trim().is_empty() && self.focus != Some((Kind::TagEd, k as u8)) {
                self.tags.fields[k] = TextField::new(v);
                n += 1;
            }
        }
        if self.tags.cover.is_none()
            && let Some(d) = &img
        {
            let m = mime_sniff(d);
            self.tags.cover = Some((d.clone(), m));
            self.tags.cover_changed = true;
            self.tags_thumb();
            n += 1;
        }
        self.tags.info_img = img;
        if !touched {
            self.tags.auto = Some(self.tags.fields.iter().map(|f| f.text.clone()).collect());
        }
        self.tags.info = if n > 0 {
            tr("Huecos rellenados con lo que ya buscó Info: revise y pulse Guardar").into()
        } else {
            tr("Info ya tiene datos de esta canción: elíjalos en la lista para usarlos").into()
        };
        if !self.tags.searching {
            self.tags.hits.retain(|h| !h.source.starts_with(INFO));
            self.tags.hits.insert(0, h);
            self.tags.hit_sel = None;
            self.tags.scroll = 0;
        }
        self.mark(Kind::TagEd);
    }

    fn tags_thumb(&mut self) {
        let z = self.menu_scale();
        self.tags.cover_img = self.tags.cover.as_ref().and_then(|(d, _)| thumb(d, (COVER as f32 * z) as u32));
    }

    pub(super) fn tags_size(&self) -> (i32, i32) {
        let [w, h] = self.st.cfg.tags_size;
        if w <= 0 || h <= 0 {
            return TAGS_DEFAULT;
        }
        (w.max(TAGS_SIZE.0), h.max(TAGS_SIZE.1))
    }

    pub(super) fn tags_grip(&self, x: f32, y: f32) -> bool {
        self.win(Kind::TagEd).is_some_and(|w| x >= (w.lw - GRIP) as f32 && y >= (w.lh - GRIP) as f32)
    }

    pub(super) fn tags_press(&mut self, ctl: Ctl, x: f32, y: f32) {
        if ctl == Ctl::TagResize
            && let Some(w) = self.win(Kind::TagEd)
        {
            let (lw, lh) = (w.lw as f32, w.lh as f32);
            self.set_press_vals((lw - x) as f64, (lh - y) as f64);
        }
    }

    pub(super) fn tags_drag(&mut self, ctl: Ctl, x: f32, y: f32) {
        if ctl != Ctl::TagResize {
            return;
        }
        let (_, _, ox, oy) = self.press_vals();
        let (lw, lh) = self.snap_size(Kind::TagEd, x + ox as f32, y + oy as f32, [TAGS_SIZE.0, TAGS_SIZE.1]);
        self.resize_win(Kind::TagEd, lw, lh);
        self.st.cfg.tags_size = [lw, lh];
        self.st.dirty_cfg = true;
        self.mark(Kind::TagEd);
    }

    fn tags_save(&mut self) {
        if !self.tags.editable || self.tags.saving.is_some() {
            return;
        }
        let changes = self.tags.changes();
        let cover = self.tags.cover_changed.then(|| self.tags.cover.clone());
        if changes.is_empty() && cover.is_none() {
            return;
        }
        let paths = self.tags.paths.clone();
        let eng = self.st.engine.sender();
        let (tx, rx) = channel();
        self.tags.jobs.push(rx);
        self.tags.saving = Some((0, paths.len(), Vec::new()));
        self.tags.info = trf!("Guardando {} pistas…", paths.len());
        std::thread::spawn(move || {
            let t0 = Instant::now();
            for p in paths {
                let err = released(&eng, &p, || write_tags(&p, &changes, cover.clone())).err();
                let _ = tx.send(Job::Saved(p, err));
            }
            let _ = tx.send(Job::SaveDone(t0.elapsed()));
        });
    }

    /// Plugin `misc_musicbrainz`, si está cargado y activo.
    pub(super) fn mb_plugin(&self) -> Option<std::sync::Arc<dyn kinamp_core::MiscPlugin>> {
        self.st.reg.misc.iter().find(|p| p.id() == musicbrainz::PLUGIN && self.st.reg.is_enabled(p.id())).cloned()
    }

    /// Título, artista y álbum para buscar; sin título, el nombre del fichero.
    fn tags_query(&self) -> (String, String, String) {
        let f = |i: usize| self.tags.fields[i].text.trim().to_string();
        let mut title = if self.tags.multi() { String::new() } else { f(0) };
        if title.is_empty() && !self.tags.multi() {
            title = self.tags.paths.first().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let artist = f(1);
        (if title.is_empty() { title } else { info_card::plain_title(&title, &artist) }, artist, f(3))
    }

    /// Busca en `s` (0 MusicBrainz, 1 Spotify, 2 SoundCloud).
    fn tags_search(&mut self, s: u8) {
        if self.tags.searching || !self.tags.editable {
            return;
        }
        let (title, artist, album) = self.tags_query();
        let (tx, rx) = channel();
        let name = if s == 0 { "MusicBrainz" } else { info_card::SERVICES[s as usize - 1].0 };
        if s == 0 {
            let Some(plug) = self.mb_plugin() else {
                self.tags.info = tr("Active el plugin «MusicBrainz» en Preferencias → Miscelánea para buscar en línea").into();
                return;
            };
            std::thread::spawn(move || {
                let r = musicbrainz::search(&plug, &title, &artist, &album);
                let _ = tx.send(Job::Search(name, r.map(|h| rank(h, &title, &artist, &album, None, false))));
            });
        } else {
            let reg = self.st.reg.clone();
            // Varias pistas: por el álbum.
            let q = if title.is_empty() { album } else { title };
            std::thread::spawn(move || {
                let r = info_card::find_in(&reg, s as usize - 1, &q, &artist).map(|v| v.iter().map(|(u, i)| hit_of(u, i)).collect());
                let _ = tx.send(Job::Search(name, r));
            });
        }
        self.tags_searching(rx, name);
    }

    /// Busca a la vez en todos los servicios disponibles; los que fallen (sin sesión, sin clave) no
    /// cuentan salvo que no responda ninguno.
    fn tags_search_all(&mut self) {
        if self.tags.searching || !self.tags.editable {
            return;
        }
        let (title, artist, album) = self.tags_query();
        let reg = self.st.reg.clone();
        let plug = self.mb_plugin();
        let path = self.tags.paths.first().filter(|_| !self.tags.multi()).cloned();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let q = if title.is_empty() { album.as_str() } else { title.as_str() };
            let (reg, artist) = (&reg, artist.as_str());
            let results: Vec<(&'static str, Result<Vec<musicbrainz::Hit>, String>)> = std::thread::scope(|s| {
                let mut v = Vec::new();
                if let Some(p) = &plug {
                    v.push(("MusicBrainz", s.spawn(|| musicbrainz::search(p, &title, artist, &album))));
                }
                for (i, (name, _)) in info_card::SERVICES.into_iter().enumerate() {
                    v.push((name, s.spawn(move || info_card::find_in(reg, i, q, artist).map(|v| v.iter().map(|(u, i)| hit_of(u, i)).collect()))));
                }
                v.into_iter().map(|(n, t)| (n, t.join().unwrap_or_else(|_| Err(String::new())))).collect()
            });
            let mut err = None;
            let mut all = Vec::new();
            for (name, r) in results {
                match r {
                    Ok(h) => all.extend(h.into_iter().map(|h| musicbrainz::Hit { source: name.into(), ..h })),
                    Err(e) => err = err.or(Some(e)),
                }
            }
            let dur = path.and_then(|p| lofty::read_from_path(p).ok()).map(|f| f.properties().duration().as_secs_f64());
            let r = match err {
                Some(e) if all.is_empty() => Err(e),
                _ => Ok(rank(all, &title, artist, &album, dur, true)),
            };
            let _ = tx.send(Job::Search(tr("Todos"), r));
        });
        self.tags_searching(rx, tr("todos los servicios"));
    }

    fn tags_searching(&mut self, rx: Receiver<Job>, name: &str) {
        self.tags.jobs.push(rx);
        self.tags.searching = true;
        self.tags.hits.clear();
        self.tags.hit_sel = None;
        self.tags.scroll = 0;
        self.tags.info = trf!("Buscando en {}…", name);
    }

    /// Datos (y portada, si la da) del enlace de una canción que esté copiado.
    fn tags_link(&mut self) {
        if self.tags.searching || !self.tags.editable {
            return;
        }
        match info_card::copied_link() {
            Some(u) => {
                self.tags.searching = true;
                self.tags.info = tr("Buscando…").into();
                self.tags_details(u, true);
            }
            None => self.tags.info = tr("Copie antes el enlace de una canción de Spotify, SoundCloud o Apple Music").into(),
        }
    }

    fn tags_details(&mut self, url: String, fill: bool) {
        let (tx, rx) = channel();
        self.tags.jobs.push(rx);
        let reg = self.st.reg.clone();
        std::thread::spawn(move || {
            let r = info_card::details_of(&reg, &url);
            let _ = tx.send(Job::Full(url, fill, r));
        });
    }

    pub(super) fn tags_wheel(&mut self, d: f32) {
        let n = self.tags.hits.len() as i32;
        self.tags.scroll = (self.tags.scroll as i32 - d.signum() as i32).clamp(0, (n - 1).max(0)) as usize;
        self.mark(Kind::TagEd);
    }

    fn tags_apply(&mut self, i: usize) {
        let Some(h) = self.tags.hits.get(i) else { return };
        // Portada: la suya; si es de Apple, mejor la de otro servicio con el mismo disco, y si no, esa.
        let from = has_cover(h).then(|| h.clone()).or_else(|| self.tags.hits.iter().find(|o| has_cover(o) && same_song(h, o) && same_album(h, o)).cloned()).or_else(|| (!h.url.is_empty()).then(|| h.clone()));
        // De Info y con la portada ya bajada: nada que pedir.
        let saved = if h.source.starts_with(INFO) { self.tags.info_img.clone() } else { None };
        self.tags_fill(i);
        if saved.is_some() {
            self.tags_job(Job::Cover(Ok(saved)));
            return;
        }
        match (from, self.mb_plugin()) {
            (Some(o), Some(plug)) if !o.release.is_empty() => {
                let (tx, rx) = channel();
                self.tags.jobs.push(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(Job::Cover(musicbrainz::cover(&plug, &o.release)));
                });
            }
            (Some(o), _) if !o.url.is_empty() => self.tags_details(o.url, false),
            _ => return,
        }
        self.tags.info = tr("Datos aplicados (pulse Guardar). Descargando portada…").into();
    }

    /// Rellena los campos con la coincidencia `i` y pide su portada. Con varias pistas solo
    /// los datos del álbum (título y número de pista son de cada una).
    fn tags_fill(&mut self, i: usize) {
        if i >= self.tags.hits.len() {
            return;
        }
        let h = cross(&self.tags.hits, i);
        self.tags.hit_sel = Some(i);
        let multi = self.tags.multi();
        let set = [
            (0, h.title.as_str(), !multi),
            (1, h.artist.as_str(), !multi || !self.tags.mixed[1]),
            (2, h.album_artist.as_str(), true),
            (3, h.album.as_str(), true),
            (4, h.year.as_str(), true),
            (5, h.track.as_str(), !multi),
            (6, h.disc.as_str(), true),
            (7, h.genre.as_str(), true),
            (8, h.composer.as_str(), !multi),
        ];
        for (k, v, ok) in set {
            if ok && !v.is_empty() {
                self.tags.fields[k] = TextField::new(v);
            }
        }
        self.tags.warned = false;
        self.tags.info = tr("Datos aplicados (pulse Guardar)").into();
    }

    /// Resultados de búsquedas, portadas y guardado. `true` = redibujar.
    pub(super) fn tags_tick(&mut self) -> bool {
        if self.tags.jobs.is_empty() {
            return false;
        }
        let mut got = Vec::new();
        self.tags.jobs.retain(|rx| loop {
            match rx.try_recv() {
                Ok(j) => got.push(j),
                Err(std::sync::mpsc::TryRecvError::Empty) => break true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
            }
        });
        let any = !got.is_empty();
        for j in got {
            self.tags_job(j);
        }
        any
    }

    fn tags_job(&mut self, j: Job) {
        match j {
            Job::Search(name, Ok(h)) => {
                self.tags.searching = false;
                self.tags.info = if h.is_empty() { trf!("{}: sin coincidencias", name) } else { trf!("{}: {} coincidencias; elija una", name, h.len()) };
                self.tags.hits = h;
                // Capturas: elige la primera.
                if std::env::var_os("KINAMP_DEBUG_TAGS_PICK").is_some() {
                    self.tags_apply(0);
                }
            }
            Job::Search(_, Err(e)) => {
                self.tags.searching = false;
                self.tags.info = tr(&e).to_string();
            }
            Job::Full(url, fill, Ok(i)) => {
                self.tags.searching = false;
                if fill {
                    self.tags.hits = vec![hit_of(&url, &i)];
                    self.tags.scroll = 0;
                    self.tags_fill(0);
                }
                self.tags_job(Job::Cover(Ok(i.cover.map(|c| c.data.to_vec()))));
            }
            Job::Full(_, fill, Err(e)) => {
                self.tags.searching = false;
                self.tags.info = if fill { e } else { trf!("Datos aplicados; portada: {}", e) };
            }
            Job::Cover(Ok(Some(d))) => {
                let z = self.menu_scale();
                if let Some(img) = thumb(&d, (COVER as f32 * z) as u32) {
                    self.tags.cover_img = Some(img);
                    let m = mime_sniff(&d);
                    self.tags.cover = Some((d, m));
                    self.tags.cover_changed = true;
                    self.tags.cover_mixed = false;
                    self.tags.info = tr("Datos y portada aplicados (pulse Guardar)").into();
                }
            }
            Job::Cover(Ok(None)) => self.tags.info = tr("Datos aplicados (pulse Guardar); ese lanzamiento no tiene portada").into(),
            Job::Cover(Err(e)) => self.tags.info = trf!("Datos aplicados; portada: {}", e),
            Job::Saved(p, err) => {
                // La ficha de Info va por título, artista y álbum: con las etiquetas nuevas la
                // buscaría en otro sitio y habría que pedirla otra vez. Se copia.
                if err.is_none()
                    && let Some(old) = self.tags.ask.clone()
                {
                    self.tags.orig = self.tags.fields.iter().map(|f| f.text.trim().to_string()).collect();
                    let o = &self.tags.orig;
                    let title = if o[0].is_empty() { p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { o[0].clone() };
                    let new = musicbrainz::Ask { title, artist: if o[1].is_empty() { o[2].clone() } else { o[1].clone() }, album: o[3].clone(), ..old.clone() };
                    if new.cached().0.is_none()
                        && let (Some(c), img) = old.cached()
                    {
                        new.save(&c, img.as_deref());
                    }
                    self.tags.ask = Some(new);
                }
                if let Some((done, n, errs)) = self.tags.saving.as_mut() {
                    *done += 1;
                    if let Some(e) = err {
                        errs.push(format!("{}: {e}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                    }
                    self.tags.info = trf!("Guardando… {} de {}", *done, *n);
                }
                // La playlist vuelve a leer los metadatos.
                self.st.info.cache.remove(&p);
                self.st.info.request(p);
            }
            Job::Reading(i, n) => self.tags.info = trf!("Leyendo etiquetas… {} de {}", i, n),
            Job::Read(s) => self.tags_loaded(*s),
            Job::SaveDone(t) => {
                let Some((_, n, errs)) = self.tags.saving.take() else { return };
                let saved = self.tags.paths.clone();
                self.lib_reread(&saved);
                if errs.is_empty() {
                    for (o, f) in self.tags.orig.iter_mut().zip(&self.tags.fields) {
                        *o = f.text.trim().to_string();
                    }
                    self.tags.cover_changed = false;
                    self.tags.info = if n == 1 { trf!("Guardado en {} ms", t.as_millis()) } else { trf!("{} pistas guardadas en {} ms", n, t.as_millis()) };
                    self.st.msg(tr("ETIQUETAS GUARDADAS"));
                } else {
                    self.tags.info = trf!("{} de {} con error: {}", errs.len(), n, errs.join(" · "));
                }
            }
        }
    }

    /// Siguiente/anterior pista de la playlist (con aviso si hay cambios sin guardar).
    fn tags_step(&mut self, d: i32) {
        if self.tags.touched() && !self.tags.warned {
            self.tags.warned = true;
            self.tags.info = tr("Hay cambios sin guardar: pulse «Guardar» o «Descartar y cerrar»").into();
            return;
        }
        let next = {
            let pl = self.st.pl.lock().unwrap();
            let cur = self.tags.paths.first().and_then(|p| pl.items.iter().position(|e| &e.path == p)).unwrap_or(0) as i32;
            let n = pl.items.len() as i32;
            (n > 0).then(|| pl.items[(cur + d).rem_euclid(n) as usize].path.clone())
        };
        if let Some(p) = next {
            self.tags_load(vec![p]);
        }
    }

    pub(super) fn tags_submit(&mut self, id: u8) {
        // Intro: siguiente campo; en el último, guardar.
        if (id as usize) + 1 < FIELDS.len() {
            self.focus = Some((Kind::TagEd, id + 1));
        } else {
            self.tags_save();
        }
    }

    pub(super) fn tags_hit(&mut self, h: Hit) {
        match h {
            Hit::TSave => self.tags_save(),
            Hit::TClose => {
                if self.tags.touched() && !self.tags.warned {
                    self.tags.warned = true;
                    self.tags.info = tr("Hay cambios sin guardar: pulse «Guardar» o «Descartar y cerrar»").into();
                } else {
                    if self.tags.reading {
                        // Cancela la lectura en curso (su hilo deja de leer al no tener a quién avisar).
                        self.tags = TagUi::default();
                    }
                    self.close_win(Kind::TagEd);
                }
            }
            Hit::TPrev => self.tags_step(-1),
            Hit::TNext => self.tags_step(1),
            Hit::TSearch(5) => self.tags_link(),
            Hit::TSearch(4) => self.tags_search_all(),
            Hit::TSearch(s) => self.tags_search(s),
            Hit::TResult(i) => self.tags_apply(i as usize),
            Hit::TCoverSet => {
                if let Some(f) = rfd::FileDialog::new().add_filter(tr("Imagen"), &["jpg", "jpeg", "png", "bmp", "gif"]).pick_file() {
                    match std::fs::metadata(&f) {
                        Ok(m) if m.len() > MAX_COVER => self.tags.info = trf!("Imagen de {} MB: máximo {} MB", m.len() >> 20, MAX_COVER >> 20),
                        _ => match std::fs::read(&f) {
                            Ok(d) => {
                                let z = self.menu_scale();
                                self.tags.cover_img = thumb(&d, (COVER as f32 * z) as u32);
                                if self.tags.cover_img.is_none() {
                                    self.tags.info = tr("Formato de imagen no reconocido").into();
                                } else {
                                    self.tags.cover = Some((d, mime_of(&f)));
                                    self.tags.cover_changed = true;
                                    self.tags.cover_mixed = false;
                                }
                            }
                            Err(e) => self.tags.info = format!("{}: {e}", f.display()),
                        },
                    }
                }
            }
            Hit::TCoverDel => {
                self.tags.cover = None;
                self.tags.cover_img = None;
                self.tags.cover_changed = true;
                self.tags.cover_mixed = false;
            }
            _ => {}
        }
        self.mark(Kind::TagEd);
    }

    /// Botón grande con los colores de la ventana (los del skin miden 15 px y cuesta leerlos).
    #[allow(clippy::too_many_arguments)]
    fn tag_button(&mut self, cv: &mut Canvas, r: Rect, text: &str, z: f32, enabled: bool, main: bool, h: Hit) {
        let st = self.gen_style();
        let hov = enabled && self.win(Kind::TagEd).is_some_and(|w| r.contains(w.cursor.0 as i32, w.cursor.1 as i32));
        let (bg, fg) = if main && enabled { (st.sel_bg, st.sel_fg) } else { (lerp_color(st.win_bg, st.win_fg, 0.14), st.win_fg) };
        let bg = if hov { lerp_color(bg, fg, 0.16) } else { bg };
        let edge = lerp_color(st.win_bg, st.win_fg, 0.4);
        cv.round_rect(r.scale(z), 4.0 * z, edge, edge);
        cv.round_rect(r.shrink(1).scale(z), 3.0 * z, bg, bg);
        let tw = self.text_w(text, z, 13.0);
        self.label_sz(cv, text, r.x + (r.w - tw) / 2, r.y, r.h, z, if enabled { fg } else { with_alpha(fg, 120) }, 13.0);
        if enabled {
            self.push_hit(Kind::TagEd, r, h);
        }
    }

    /// `ellipsize_left` mide a 12: ajusta el ancho para otra letra.
    fn tag_cut(&mut self, s: &str, w: i32, sz: f32, z: f32) -> String {
        self.ellipsize_left(s, w as f32 * 12.0 / sz, z)
    }

    pub(super) fn draw_tags(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::TagEd).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::TagEd);
        let (w, h) = self.win(Kind::TagEd).map(|w| (w.lw, w.lh)).unwrap_or_else(|| self.tags_size());
        let c = self.gen_frame(cv, Kind::TagEd, tr("Etiquetas"), z, w, h).shrink(10);
        let st = self.gen_style();
        let k = Kind::TagEd;
        let dim = lerp_color(st.win_fg, st.win_bg, 0.25);
        let editable = self.tags.editable;
        // Cabecera: fichero y carpeta.
        let fname = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (name, sub) = if self.tags.multi() {
            (trf!("{} pistas", self.tags.paths.len()), self.tags.paths.iter().take(6).map(fname).collect::<Vec<_>>().join(", "))
        } else {
            let p = self.tags.paths.first();
            (p.map(fname).unwrap_or_default(), p.and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default())
        };
        let name = self.tag_cut(&name, c.w, 15.0, z);
        self.label_sz(cv, &name, c.x, c.y - 2, 20, z, st.win_fg, 15.0);
        let sub = self.tag_cut(&sub, c.w, 12.0, z);
        self.label_sz(cv, &sub, c.x, c.y + 18, 16, z, dim, 12.0);
        let top = c.y + 42;
        // Portada, a la izquierda.
        let cr = Rect::new(c.x, top, COVER, COVER);
        cv.fill(cr.scale(z), st.divider);
        cv.fill(cr.shrink(1).scale(z), st.list_bg);
        match &self.tags.cover_img {
            Some(img) => {
                let s = cr.scale(z);
                let (dx, dy) = (s.x + (s.w - img.w as i32) / 2, s.y + (s.h - img.h as i32) / 2);
                cv.blit(img, Rect::new(0, 0, img.w as i32, img.h as i32), dx, dy, 255);
            }
            None => {
                let t = if self.tags.cover_mixed { tr("Portadas distintas") } else { tr("Sin portada") };
                let tw = self.text_w(t, z, 13.0);
                self.label_sz(cv, t, cr.x + (COVER - tw) / 2, cr.y, COVER, z, with_alpha(st.list_fg, 210), 13.0);
            }
        }
        let by = top + COVER + 6;
        let bw = (COVER - 6) / 2;
        let has_cover = self.tags.cover.is_some() || self.tags.cover_mixed;
        self.tag_button(cv, Rect::new(c.x, by, bw, BTN_H), tr("Cambiar…"), z, editable, false, Hit::TCoverSet);
        self.tag_button(cv, Rect::new(c.x + bw + 6, by, bw, BTN_H), tr("Quitar"), z, editable && has_cover, false, Hit::TCoverDel);
        if let Some((d, m)) = &self.tags.cover {
            let t = format!("{} · {} KB", m.as_ref().map(|m| m.as_str()).unwrap_or("?"), d.len().div_ceil(1024));
            self.label_sz(cv, &t, c.x, by + BTN_H + 2, 16, z, dim, 11.5);
        }
        // Campos: rótulo encima y lo corto agrupado en una fila.
        let fx = c.x + COVER + 16;
        let fw = c.w - COVER - 16;
        let half = (fw - 10) / 2;
        // Año (cabe una fecha completa), pista y disco.
        let (yw, short) = (100, 70);
        let gx = yw + 10 + 2 * (short + 10);
        let cells: [(i32, i32, i32); FIELDS.len()] = [
            (0, 0, fw),
            (1, 0, half),
            (1, half + 10, fw - half - 10),
            (2, 0, fw),
            (3, 0, yw),
            (3, yw + 10, short),
            (3, yw + short + 20, short),
            (3, gx, fw - gx),
            (4, 0, half),
            (4, half + 10, fw - half - 10),
        ];
        for (i, (row, x, cw)) in cells.into_iter().enumerate() {
            let r = Rect::new(fx + x, top + row * ROW + 17, cw, FIELD_H);
            let f = self.tags.fields[i].clone();
            // Un punto junto al rótulo: cambiado y sin guardar.
            let mut label = tr(FIELDS[i].0).to_string();
            if f.text.trim() != self.tags.orig[i].trim() {
                label.push_str(" •");
            }
            self.label_sz(cv, &label, r.x, r.y - 17, 16, z, dim, 12.0);
            if editable {
                let ph = if self.tags.mixed[i] { tr("(varios valores)") } else { "" };
                self.gen_field(cv, k, r, i as u8, &f, ph, z);
            } else {
                let t = self.tag_cut(&f.text, r.w, 14.0, z);
                self.label_sz(cv, &t, r.x, r.y, r.h, z, st.win_fg, 14.0);
            }
        }
        // Búsqueda en línea.
        let sy = top + 5 * ROW + 4;
        let btns = [(4, tr("Todos")), (3, "Apple Music"), (0, "MusicBrainz"), (2, "SoundCloud"), (1, "Spotify"), (5, tr("Enlace copiado"))].map(|(i, s)| (i, s, self.text_w(s, z, 13.0) + 18));
        let total: i32 = btns.iter().map(|b| b.2 + 5).sum();
        let mut t = tr("Buscar datos y portada en");
        let mut lead = self.text_w(t, z, 13.0) + 8;
        if lead + total > c.w {
            t = tr("Buscar en");
            lead = self.text_w(t, z, 13.0) + 8;
        }
        self.label_sz(cv, t, c.x, sy, BTN_H, z, st.win_fg, 13.0);
        let on = editable && !self.tags.searching;
        let mut x = c.x + lead;
        for (id, s, bw) in btns {
            self.tag_button(cv, Rect::new(x, sy, bw, BTN_H), s, z, on, id == 4, Hit::TSearch(id));
            x += bw + 5;
        }
        // Coincidencias, a dos líneas.
        let ly = sy + BTN_H + 8;
        let by = c.y + c.h - BTN_H;
        let lh = by - 30 - ly;
        let lr = Rect::new(c.x, ly, c.w, lh);
        cv.fill(lr.scale(z), st.divider);
        cv.fill(lr.shrink(1).scale(z), st.list_bg);
        let rows = ((lh - 2) / RES_ROW).max(1) as usize;
        let n = self.tags.hits.len();
        self.tags.scroll = self.tags.scroll.min(n.saturating_sub(rows));
        let first = self.tags.scroll;
        let hits: Vec<musicbrainz::Hit> = self.tags.hits.iter().skip(first).take(rows).cloned().collect();
        let cursor = self.win(k).map(|w| w.cursor).unwrap_or_default();
        for (j, hm) in hits.iter().enumerate() {
            let i = first + j;
            let r = Rect::new(lr.x + 1, ly + 1 + j as i32 * RES_ROW, lr.w - 2 - if n > rows { 8 } else { 0 }, RES_ROW);
            let sel = self.tags.hit_sel == Some(i);
            let fg = if sel { st.sel_fg } else { st.list_fg };
            if sel {
                cv.fill(r.scale(z), st.sel_bg);
            } else if r.contains(cursor.0 as i32, cursor.1 as i32) {
                cv.fill(r.scale(z), lerp_color(st.list_bg, st.list_fg, 0.12));
            }
            let a = [hm.title.as_str(), hm.artist.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" — ");
            let mut b = vec![hm.source.clone(), hm.album.clone(), hm.year.clone()];
            if !hm.track.is_empty() {
                b.push(format!("{} {}", tr("pista"), hm.track));
            }
            if hm.length > 0.0 {
                b.push(info_card::clock(hm.length));
            }
            b.push(hm.detail.clone());
            b.retain(|s| !s.is_empty());
            cv.set_clip(Some(r.scale(z)));
            self.label_sz(cv, &a, r.x + 9, r.y + 3, 18, z, fg, 14.0);
            self.label_sz(cv, &b.join(" · "), r.x + 9, r.y + 21, 15, z, with_alpha(fg, 200), 12.0);
            cv.set_clip(None);
            self.push_hit(k, r, Hit::TResult(i as u8));
        }
        if n > rows {
            let (th, span) = ((lh - 4) * rows as i32 / n as i32, (n - rows) as i32);
            let ty = ly + 2 + (lh - 4 - th) * first as i32 / span;
            let col = with_alpha(st.list_fg, 130);
            cv.round_rect(Rect::new(lr.x + lr.w - 7, ty, 4, th).scale(z), 2.0 * z, col, col);
        }
        if n == 0 {
            let t = tr("Elija dónde buscar; al pulsar una coincidencia se rellenan los campos. «Todos» pregunta a la vez a los servicios disponibles y completa lo que falte en uno con lo que sepan los demás. Nada se escribe en el fichero hasta «Guardar». Se envían el título, el artista y, a MusicBrainz, el álbum.");
            for (i, l) in self.wrap_lines(t, lr.w - 20, 13.0).into_iter().enumerate() {
                self.label_sz(cv, &l, lr.x + 10, ly + 8 + i as i32 * 19, 19, z, with_alpha(st.list_fg, 210), 13.0);
            }
        }
        // Pie: estado y botones. Aviso de cambios sin guardar en rojo; «Cerrar» pasa a «Descartar».
        let warn = self.tags.warned && self.tags.dirty();
        let sz = if warn { 14.0 } else { 13.0 };
        let info = self.tags.info.clone();
        let info = self.tag_cut(&info, c.w, sz, z);
        self.label_sz(cv, &info, c.x, by - 26, 20, z, if warn { 0xFFB0_1020 } else { st.win_fg }, sz);
        let dirty = self.tags.dirty();
        let wide = |a: &mut Self, s: &str| (a.text_w(s, z, 13.0) + 26).max(90);
        let mut x = c.x;
        for (s, h) in [(tr("« Anterior"), Hit::TPrev), (tr("Siguiente »"), Hit::TNext)] {
            let bw = wide(self, s);
            self.tag_button(cv, Rect::new(x, by, bw, BTN_H), s, z, true, false, h);
            x += bw + 6;
        }
        let close = if warn { tr("Descartar y cerrar") } else { tr("Cerrar") };
        let bw = wide(self, close);
        let mut x = c.x + c.w - bw;
        self.tag_button(cv, Rect::new(x, by, bw, BTN_H), close, z, true, false, Hit::TClose);
        let bw = wide(self, tr("Guardar"));
        x -= bw + 6;
        self.tag_button(cv, Rect::new(x, by, bw, BTN_H), tr("Guardar"), z, editable && dirty && self.tags.saving.is_none(), true, Hit::TSave);
        super::genwin::draw_grip(cv, z, st.win_fg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WAV mínimo (0,01 s de silencio) con título, artista y portada.
    fn wav(dir: &Path, name: &str, artist: &str, cover: &[u8]) -> PathBuf {
        let data = vec![0u8; 882];
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        for v in [16u32, 1 | 1 << 16, 44100, 88200, 2 | 16 << 16] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        let p = dir.join(name);
        std::fs::write(&p, b).unwrap();
        write_tags(&p, &[(0, "Faro".into()), (1, artist.into())], Some(Some((cover.to_vec(), None)))).unwrap();
        p
    }

    /// Varias pistas: valores comunes, «varios valores» donde difieren, una sola portada (o
    /// ninguna si difieren) y cancelación a mitad.
    #[test]
    fn reads_a_selection_once() {
        let dir = std::env::temp_dir().join(format!("kinamp-tagsel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = wav(&dir, "a.wav", "Marea", b"\x89PNG-1");
        let b = wav(&dir, "b.wav", "Marea", b"\x89PNG-1");
        let c = wav(&dir, "c.wav", "Otra", b"\x89PNG-2");
        let s = read_selection(vec![a.clone(), b.clone()], |_, _| true);
        assert_eq!((s.paths.len(), &s.vals[0][..], &s.vals[1][..]), (2, "Faro", "Marea"));
        assert!(!s.cover_mixed && s.cover.as_ref().map(|c| &c.0[..]) == Some(&b"\x89PNG-1"[..]));
        let s = read_selection(vec![a.clone(), b.clone(), c.clone()], |_, _| true);
        assert!(s.mixed[1] && s.vals[1].is_empty() && !s.mixed[0]);
        assert!(s.cover_mixed && s.cover.is_none());
        let s = read_selection(vec![a, b, c], |i, _| i < 1);
        assert_eq!(s.paths.len(), 1, "cancelada tras la primera");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crosses_services() {
        let h = |src: &str, t: &str, al: &str| musicbrainz::Hit { source: src.into(), title: t.into(), artist: "Marea".into(), album: al.into(), length: 200.0, ..Default::default() };
        let mut mb = h("MusicBrainz", "Faro", "Norte");
        mb.release = "r".into();
        let mut ap = h("Apple Music", "Faro (Remastered)", "Norte");
        (ap.genre, ap.year, ap.track, ap.url) = ("Rock".into(), "1999".into(), "3".into(), "https://geo.music.apple.com/us/album/faro/1?i=2".into());
        let mut otro = h("Spotify", "Faro", "Grandes éxitos");
        (otro.disc, otro.url) = ("2".into(), "spotify:track:x".into());
        let v = [mb, otro, ap];
        let c = cross(&v, 0);
        // El disco es de otro álbum: no se toma.
        assert_eq!((c.genre.as_str(), c.year.as_str(), c.track.as_str(), c.disc.as_str()), ("Rock", "1999", "3", ""));
        assert_eq!((has_cover(&v[0]), has_cover(&v[1]), has_cover(&v[2])), (true, true, false));
        let mut lejos = h("X", "Faro", "");
        lejos.length = 300.0;
        let r = rank(vec![h("X", "Nada que ver", ""), lejos, h("Y", "Faro", "")], "Faro", "Marea", "", Some(201.0), true);
        assert_eq!(r.iter().map(|h| h.length as i32).collect::<Vec<_>>(), [200, 300]);
        let mut vv = h("A", "Faro", "Fiesta");
        vv.album_artist = "Various Artists".into();
        let r = rank(vec![vv, h("A", "Faro", "1"), h("A", "Faro", "2"), h("B", "Faro", "3")], "Faro", "Marea", "", None, true);
        assert_eq!(r.iter().map(|h| h.album.as_str()).collect::<Vec<_>>(), ["1", "3", "2", "Fiesta"]);
    }

    /// Escribe y relee etiquetas y portada en copias de MP3, FLAC, Ogg y WAV de testdata; el audio decodificado debe quedar idéntico (MD5 de ffmpeg) tras guardar.
    #[test]
    fn roundtrip_formats() {
        let dir = std::env::temp_dir().join(format!("kinamp-tags-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gen");
        // Portada PNG 2×2 generada aquí.
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 10, 10, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        for f in ["tone.mp3", "tone.flac", "tone.ogg", "tone.wav"] {
            let p = dir.join(f);
            std::fs::copy(src.join(f), &p).unwrap();
            let before = audio_bytes(&p);
            let vals: Vec<String> = FIELDS.iter().enumerate().map(|(i, (l, _))| match i {
                4 => "1999".into(),
                5 => "7".into(),
                6 => "1".into(),
                _ => format!("{l} ñ€"),
            }).collect();
            let all: Vec<(usize, String)> = vals.iter().cloned().enumerate().collect();
            write_tags(&p, &all, Some(Some((png.clone(), Some(MimeType::Png))))).unwrap();
            let (got, cover, kind) = read_tags(&p).unwrap();
            assert!(!before.is_empty() || audio_bytes(&p).is_empty());
            println!("{f}: {kind}; audio {before}; {} campos con valor; portada {:?} B", got.iter().filter(|v| !v.is_empty()).count(), cover.as_ref().map(|c| c.0.len()));
            assert_eq!(got[0], "Título ñ€", "{f}");
            assert_eq!(got[2], "Artista del álbum / grupo ñ€", "{f}");
            assert_eq!(got[4], "1999", "{f}");
            assert_eq!(cover.map(|c| c.0), Some(png.clone()), "{f}");
            // Borrar un campo y la portada.
            write_tags(&p, &[(9, String::new())], Some(None)).unwrap();
            let (got, cover, _) = read_tags(&p).unwrap();
            assert!(got[9].is_empty() && cover.is_none(), "{f}");
            assert_eq!(audio_bytes(&p), before, "{f}: el audio cambió");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Huella del audio decodificado (MD5 de ffmpeg); vacía si ffmpeg no está.
    fn audio_bytes(p: &Path) -> String {
        let o = std::process::Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-i"]).arg(p).args(["-map", "0:a", "-f", "md5", "-"]).output();
        o.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    }
}
