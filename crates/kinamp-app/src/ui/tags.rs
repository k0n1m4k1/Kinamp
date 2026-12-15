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
//! - «Buscar en MusicBrainz»: coincidencias por título, artista y álbum; al elegir una se
//!   rellenan los campos y se descarga la portada de Cover Art Archive. Solo al pulsar.
//! - La ventana se agranda desde la esquina inferior derecha (tamaño en `tags_size`).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use kinamp_engine::Command;
use kinamp_skin::Img;
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::Tag;

use super::prefs::Hit;
use super::text::TextField;
use super::{App, Ctl, Kind};
use crate::gfx::{Canvas, Rect, with_alpha};
use crate::i18n::{n_, tr};
use crate::musicbrainz;
use crate::trf;

/// Tamaño mínimo (y por defecto) en unidades.
pub const TAGS_SIZE: (i32, i32) = (680, 560);
/// Esquina de redimensionado (unidades).
const GRIP: i32 = 12;
/// Tope de una portada nueva (bytes).
const MAX_COVER: u64 = 16 << 20;
const ROW: i32 = 25;
const RES_ROW: i32 = 20;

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
    Search(Result<Vec<musicbrainz::Hit>, String>),
    Cover(Result<Option<Vec<u8>>, String>),
    Saved(PathBuf, Option<String>),
    SaveDone(Duration),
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
    pub searching: bool,
    /// Guardado en curso: (hechas, total, errores).
    pub saving: Option<(usize, usize, Vec<String>)>,
    jobs: Vec<Receiver<Job>>,
}

/// Lee las etiquetas: (valores de FIELDS, portada, descripción del formato).
pub fn read_tags(path: &Path) -> Result<(Vec<String>, Option<Cover>, String), String> {
    let f = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let kind = format!("{:?} · {} {:?}", f.file_type(), tr("etiqueta"), f.primary_tag_type());
    let tag = f.primary_tag().or_else(|| f.first_tag());
    let vals = FIELDS.iter().map(|(_, k)| tag.and_then(|t| t.get_string(k)).unwrap_or("").to_string()).collect();
    let cover = tag.and_then(|t| {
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

/// Tipo MIME por la cabecera de la imagen (portadas descargadas).
fn mime_sniff(d: &[u8]) -> Option<MimeType> {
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

    fn tags_load(&mut self, ps: Vec<PathBuf>) {
        let mut t = TagUi::default();
        let n = FIELDS.len();
        let mut vals: Vec<Vec<String>> = Vec::new();
        let mut covers: Vec<Option<Cover>> = Vec::new();
        let mut kind = String::new();
        let mut bad = Vec::new();
        for p in ps {
            if kinamp_core::is_url(&p) {
                bad.push(tr("Las URLs no tienen etiquetas editables").to_string());
                continue;
            }
            match read_tags(&p) {
                Ok((v, c, k)) => {
                    vals.push(v);
                    covers.push(c);
                    kind = k;
                    t.paths.push(p);
                }
                Err(e) => bad.push(trf!("No editable: {}", e)),
            }
        }
        t.editable = !t.paths.is_empty();
        for i in 0..n {
            let first = vals.first().map(|v| v[i].clone()).unwrap_or_default();
            let same = vals.iter().all(|v| v[i] == first);
            t.fields.push(TextField::new(if same { &first } else { "" }));
            t.orig.push(if same { first } else { String::new() });
            t.mixed.push(!same);
        }
        let c0 = covers.first().cloned().flatten();
        if covers.iter().all(|c| c.as_ref().map(|x| &x.0) == c0.as_ref().map(|x| &x.0)) {
            t.cover = c0;
        } else {
            t.cover_mixed = true;
        }
        t.info = match (t.paths.len(), bad.len()) {
            (0, _) => bad.first().cloned().unwrap_or_default(),
            (1, 0) => kind,
            (k, 0) => trf!("{} pistas: lo que escriba se aplica a todas; «varios valores» vacío = no se toca", k),
            (k, b) => trf!("{} pistas editables; {} sin etiquetas editables", k, b),
        };
        self.tags = t;
        self.tags_thumb();
        self.focus = None;
    }

    /// Lado de la portada (unidades) para el ancho de ventana dado.
    fn cover_side(w: i32) -> i32 {
        (w - 520).clamp(160, 300)
    }

    fn tags_thumb(&mut self) {
        let z = self.menu_scale();
        let side = Self::cover_side(self.tags_size().0);
        self.tags.cover_img = self.tags.cover.as_ref().and_then(|(d, _)| thumb(d, (side as f32 * z) as u32));
    }

    pub(super) fn tags_size(&self) -> (i32, i32) {
        let [w, h] = self.st.cfg.tags_size;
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
        let lw = ((x + ox as f32).round() as i32).max(TAGS_SIZE.0);
        let lh = ((y + oy as f32).round() as i32).max(TAGS_SIZE.1);
        let old = Self::cover_side(self.tags_size().0);
        self.resize_win(Kind::TagEd, lw, lh);
        self.st.cfg.tags_size = [lw, lh];
        self.st.dirty_cfg = true;
        if Self::cover_side(lw) != old {
            self.tags_thumb();
        }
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
        let (busy, unresponsive) = (tr("está entrando en un fundido; vuelva a intentarlo en unos segundos").to_string(), tr("el motor no responde").to_string());
        std::thread::spawn(move || {
            let t0 = Instant::now();
            for p in paths {
                // Si el motor lo tiene abierto (pista que suena, o la anterior aún sonando), lo
                // suelta sin cortar el sonido y lo reabre en el mismo punto tras escribir.
                let (rt, rr) = channel();
                let _ = eng.send(Command::Release(p.clone(), rt));
                let err = match rr.recv_timeout(Duration::from_secs(3)) {
                    Ok(true) => write_tags(&p, &changes, cover.clone()).err(),
                    Ok(false) => Some(busy.clone()),
                    Err(_) => Some(unresponsive.clone()),
                };
                let _ = eng.send(Command::Reacquire(p.clone()));
                let _ = tx.send(Job::Saved(p, err));
            }
            let _ = tx.send(Job::SaveDone(t0.elapsed()));
        });
    }

    /// Plugin `misc_musicbrainz`, si está cargado y activo.
    pub(super) fn mb_plugin(&self) -> Option<std::sync::Arc<dyn kinamp_core::MiscPlugin>> {
        self.st.reg.misc.iter().find(|p| p.id() == musicbrainz::PLUGIN && self.st.reg.is_enabled(p.id())).cloned()
    }

    fn tags_search(&mut self) {
        if self.tags.searching || !self.tags.editable {
            return;
        }
        let Some(plug) = self.mb_plugin() else {
            self.tags.info = tr("Active el plugin «MusicBrainz» en Preferencias → Miscelánea para buscar en línea").into();
            return;
        };
        let f = |i: usize| self.tags.fields[i].text.trim().to_string();
        let multi = self.tags.multi();
        let mut title = if multi { String::new() } else { f(0) };
        if title.is_empty() && !multi {
            title = self.tags.paths.first().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let (artist, album) = (f(1), f(3));
        let (tx, rx) = channel();
        self.tags.jobs.push(rx);
        self.tags.searching = true;
        self.tags.hits.clear();
        self.tags.hit_sel = None;
        self.tags.info = tr("Buscando en MusicBrainz…").into();
        std::thread::spawn(move || {
            let _ = tx.send(Job::Search(musicbrainz::search(&plug, &title, &artist, &album)));
        });
    }

    /// Rellena los campos con la coincidencia `i` y pide su portada. Con varias pistas solo
    /// los datos del álbum (título y número de pista son de cada una).
    fn tags_apply(&mut self, i: usize) {
        let Some(h) = self.tags.hits.get(i).cloned() else { return };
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
        ];
        for (k, v, ok) in set {
            if ok && !v.is_empty() {
                self.tags.fields[k] = TextField::new(v);
            }
        }
        self.tags.warned = false;
        let plug = self.mb_plugin();
        if h.release.is_empty() || plug.is_none() {
            self.tags.info = tr("Datos aplicados (pulse Guardar)").into();
            return;
        }
        let plug = plug.unwrap();
        let (tx, rx) = channel();
        self.tags.jobs.push(rx);
        let rel = h.release.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Job::Cover(musicbrainz::cover(&plug, &rel)));
        });
        self.tags.info = tr("Datos aplicados (pulse Guardar). Descargando portada…").into();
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
            Job::Search(Ok(h)) => {
                self.tags.searching = false;
                self.tags.info = if h.is_empty() { tr("MusicBrainz: sin coincidencias").into() } else { trf!("MusicBrainz: {} coincidencias; elija una", h.len()) };
                self.tags.hits = h;
            }
            Job::Search(Err(e)) => {
                self.tags.searching = false;
                self.tags.info = tr(&e).to_string();
            }
            Job::Cover(Ok(Some(d))) => {
                let z = self.menu_scale();
                let side = Self::cover_side(self.tags_size().0);
                if let Some(img) = thumb(&d, (side as f32 * z) as u32) {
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
            Job::SaveDone(t) => {
                let Some((_, n, errs)) = self.tags.saving.take() else { return };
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
        if self.tags.dirty() && !self.tags.warned {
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
                if self.tags.dirty() && !self.tags.warned {
                    self.tags.warned = true;
                    self.tags.info = tr("Hay cambios sin guardar: pulse «Guardar» o «Descartar y cerrar»").into();
                } else {
                    self.close_win(Kind::TagEd);
                }
            }
            Hit::TPrev => self.tags_step(-1),
            Hit::TNext => self.tags_step(1),
            Hit::TSearch => self.tags_search(),
            Hit::TResult(i) => self.tags_apply(i as usize),
            Hit::TCoverSet => {
                if let Some(f) = rfd::FileDialog::new().add_filter(tr("Imagen"), &["jpg", "jpeg", "png", "bmp", "gif"]).pick_file() {
                    match std::fs::metadata(&f) {
                        Ok(m) if m.len() > MAX_COVER => self.tags.info = trf!("Imagen de {} MB: máximo {} MB", m.len() >> 20, MAX_COVER >> 20),
                        _ => match std::fs::read(&f) {
                            Ok(d) => {
                                let z = self.menu_scale();
                                let side = Self::cover_side(self.tags_size().0);
                                self.tags.cover_img = thumb(&d, (side as f32 * z) as u32);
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

    pub(super) fn draw_tags(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::TagEd).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::TagEd);
        let (w, h) = self.win(Kind::TagEd).map(|w| (w.lw, w.lh)).unwrap_or_else(|| self.tags_size());
        let c = self.gen_frame(cv, Kind::TagEd, tr("Etiquetas"), z, w, h);
        let st = self.gen_style();
        let k = Kind::TagEd;
        let multi = self.tags.multi();
        let name = if multi {
            let names: Vec<String> = self.tags.paths.iter().take(6).filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
            trf!("{} pistas: {}", self.tags.paths.len(), names.join(", "))
        } else {
            self.tags.paths.first().map(|p| p.display().to_string()).unwrap_or_default()
        };
        let name = self.ellipsize_left(&name, (c.w - 16) as f32, z);
        self.label_sz(cv, &name, c.x + 8, c.y + 4, 18, z, st.win_fg, 12.0);
        let cov = Self::cover_side(w);
        let lw = 150;
        let fx = c.x + 8 + lw;
        let fw = c.w - 16 - lw - cov - 16;
        let mut y = c.y + 28;
        let editable = self.tags.editable;
        let varios = tr("(varios valores)");
        for (i, (label, _)) in FIELDS.iter().enumerate() {
            self.label_sz(cv, tr(label), c.x + 8, y, 20, z, st.win_fg, 12.0);
            let f = self.tags.fields[i].clone();
            if editable {
                let ph = if self.tags.mixed[i] { varios } else { "" };
                self.gen_field(cv, k, Rect::new(fx, y, fw, 20), i as u8, &f, ph, z);
            } else {
                self.label_sz(cv, &f.text, fx, y, 20, z, with_alpha(st.win_fg, 215), 12.0);
            }
            y += ROW;
        }
        let fields_end = y;
        // Portada.
        let cr = Rect::new(c.x + c.w - 8 - cov, c.y + 28, cov, cov);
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
                let tw = self.text_w(t, z, 12.0);
                self.label_sz(cv, t, cr.x + (cov - tw) / 2, cr.y, cov, z, with_alpha(st.list_fg, 210), 12.0);
            }
        }
        let by = cr.y + cov + 6;
        let has_cover = self.tags.cover.is_some();
        self.gen_button(cv, k, Rect::new(cr.x, by, (cov - 6) / 2, 20), tr("Cambiar…"), z, editable, Hit::TCoverSet);
        self.gen_button(cv, k, Rect::new(cr.x + (cov + 6) / 2, by, (cov - 6) / 2, 20), tr("Quitar"), z, editable && (has_cover || self.tags.cover_mixed), Hit::TCoverDel);
        if let Some((d, m)) = &self.tags.cover {
            let t = format!("{} · {} KB", m.as_ref().map(|m| m.as_str()).unwrap_or("?"), d.len().div_ceil(1024));
            self.label_sz(cv, &t, cr.x, by + 24, 16, z, with_alpha(st.win_fg, 225), 12.0);
        }
        // Búsqueda en línea y coincidencias.
        let sy = fields_end.max(by + 44) + 6;
        let label = if self.tags.searching { tr("Buscando…") } else { tr("Buscar en MusicBrainz") };
        let mb_on = self.mb_plugin().is_some();
        self.gen_button(cv, k, Rect::new(c.x + 8, sy, 190, 20), label, z, editable && mb_on && !self.tags.searching, Hit::TSearch);
        let hint = if !mb_on {
            tr("plugin «MusicBrainz» desactivado: actívelo en Preferencias → Miscelánea")
        } else if multi { tr("datos del álbum y portada; se envían artista y álbum") } else { tr("datos y portada; se envían título, artista y álbum") };
        self.label_sz(cv, hint, c.x + 206, sy, 20, z, with_alpha(st.win_fg, 225), 12.0);
        let ly = sy + 26;
        let lh = (c.y + c.h - 58) - ly;
        if lh > RES_ROW {
            let lr = Rect::new(c.x + 8, ly, c.w - 16, lh);
            cv.fill(lr.scale(z), st.divider);
            cv.fill(lr.shrink(1).scale(z), st.list_bg);
            let rows = (lh / RES_ROW) as usize;
            let hits = self.tags.hits.clone();
            for (i, hm) in hits.iter().enumerate().take(rows) {
                let r = Rect::new(lr.x + 1, ly + 1 + i as i32 * RES_ROW, lr.w - 2, RES_ROW - 1);
                if self.tags.hit_sel == Some(i) {
                    cv.fill(r.scale(z), st.sel_bg);
                }
                let mut t = format!("{} — {}", hm.title, hm.artist);
                if !hm.album.is_empty() {
                    t.push_str(&format!(" · {}", hm.album));
                }
                if !hm.year.is_empty() {
                    t.push_str(&format!(" ({})", hm.year));
                }
                if !hm.track.is_empty() {
                    t.push_str(&format!(" · {} {}", tr("pista"), hm.track));
                }
                if !hm.detail.is_empty() {
                    t.push_str(&format!(" · {}", hm.detail));
                }
                let t = self.ellipsize_left(&t, (r.w - 12) as f32, z);
                self.label_sz(cv, &t, r.x + 6, r.y, RES_ROW, z, st.list_fg, 12.0);
                self.push_hit(k, r, Hit::TResult(i as u8));
            }
            if hits.is_empty() {
                let t = tr("Pulse «Buscar» para ver coincidencias; al elegir una se rellenan los campos.");
                self.label_sz(cv, t, lr.x + 8, ly + 4, RES_ROW, z, with_alpha(st.list_fg, 200), 12.0);
            }
        }
        // Pie: estado y botones.
        let fy = c.y + c.h - 52;
        let info = self.tags.info.clone();
        let info = self.ellipsize_left(&info, (c.w - 16) as f32, z);
        // Aviso de cambios sin guardar: en rojo y más grande, y «Cerrar» pasa a «Descartar».
        let warn = self.tags.warned && self.tags.dirty();
        let icol = if warn { 0xFFB0_1020 } else { st.win_fg };
        self.label_sz(cv, &info, c.x + 8, fy, 18, z, icol, if warn { 13.0 } else { 12.0 });
        let by = c.y + c.h - 28;
        let dirty = self.tags.dirty();
        self.gen_button(cv, k, Rect::new(c.x + 8, by, 90, 20), tr("« Anterior"), z, true, Hit::TPrev);
        self.gen_button(cv, k, Rect::new(c.x + 104, by, 90, 20), tr("Siguiente »"), z, true, Hit::TNext);
        let sx = if warn { 246 } else { 196 };
        self.gen_button(cv, k, Rect::new(c.x + c.w - 8 - sx, by, 90, 20), tr("Guardar"), z, editable && dirty && self.tags.saving.is_none(), Hit::TSave);
        let cl = if warn { tr("Descartar y cerrar") } else { tr("Cerrar") };
        let cw = if warn { 150 } else { 100 };
        self.gen_button(cv, k, Rect::new(c.x + c.w - 8 - cw, by, cw, 20), cl, z, true, Hit::TClose);
        // Esquina de redimensionado.
        let (gx1, gy1) = (w as f32 * z, h as f32 * z);
        for i in 1..=3 {
            let d = (i as f32 * 3.5 + 1.0) * z;
            cv.line(gx1 - d, gy1 - 2.0 * z, gx1 - 2.0 * z, gy1 - d, with_alpha(st.win_fg, 120));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
