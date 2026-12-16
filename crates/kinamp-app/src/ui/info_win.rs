//! Ventana «Info» (botón «I» de la principal o menú de opciones): portada y etiquetas de lo
//! que suena (título grande; artista y álbum debajo, más pequeños; solo lo que la pista tenga).
//! Ventana del skin como la del AVS (marco de `gen.bmp` o nativo), acoplable a principal, EQ,
//! playlist y visualización (se pega a ellas y se mueve con el grupo) y redimensionable desde
//! la esquina inferior derecha. Ancha: portada a la izquierda; alta: portada arriba.
//!
//! Portada: la incrustada (la que trae el motor si suena; si no, leída una vez del fichero) o,
//! si no hay, `cover`/`folder`/`front`/`album`/`albumart` (`.jpg`, `.jpeg`, `.png`) de la
//! carpeta. Se decodifica una vez por imagen distinta y se escala una vez por tamaño.
//! Emisoras: título en vivo («Artista - Canción») si lo hay; si no, el nombre de la emisora.
//!
//! Coste: con la ventana abierta, una comparación de etiquetas por tick; solo se redibuja si
//! cambian (pista, título en vivo, metadatos que llegan tarde) o al mover/redimensionar/enfocar.
//!
//! Grande (≥ 190×180 de contenido), además: datos, letra y artista ([`info_card`]). Fondo teñido
//! con el color de la portada (se puede quitar).
//!
//! Clic derecho: «Vista ampliada», «Completar datos», «Editar etiquetas…» (la pista mostrada) y «Ocultar».

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kinamp_core::TrackInfo;
use kinamp_skin::Img;
use winit::event_loop::ActiveEventLoop;

use super::info_card::{self, CardUi, InfoBtn};
use super::genwin::{SK_BOTTOM, SK_LEFT, SK_RIGHT, SK_TOP};
use super::menu::MenuItem;
use super::{Action, App, Ctl, Kind};
use crate::config::{INFO_SIZE_BIG, INFO_SIZE_DEFAULT, INFO_SIZE_MIN};
use crate::defskin::PAL;
use crate::gfx::{Canvas, Color, Rect, lerp_color};
use crate::i18n::tr;

/// Marco nativo (skin sin `gen.bmp`): barra de título y borde (unidades).
const NT_TOP: i32 = 14;
const NT_EDGE: i32 = 3;
/// Esquina de redimensionado (unidades).
use super::genwin::GRIP;
/// Margen interior del contenido (unidades).
pub(super) const PAD: i32 = 5;
/// Tope del fichero de portada de la carpeta (bytes).
const MAX_COVER: u64 = 16 << 20;
/// Lado máximo (px) de la portada decodificada que se conserva.
const SRC_MAX: u32 = 1024;
/// Portadas de carpeta, por preferencia (sin distinguir mayúsculas).
const FOLDER_NAMES: [&str; 5] = ["cover", "folder", "front", "album", "albumart"];
const FOLDER_EXTS: [&str; 3] = ["jpg", "jpeg", "png"];
/// Alto de línea respecto al tamaño de letra.
const LINE: f32 = 1.3;

/// Lo que determina el contenido: si no cambia, ni se recalcula ni se redibuja.
#[derive(Clone, PartialEq, Default)]
pub(super) struct Key {
    pub(super) path: Option<PathBuf>,
    title: Option<String>,
    artist: Option<String>,
    album_artist: Option<String>,
    album: Option<String>,
    /// Emisora en directo (URL sin duración).
    pub(super) live: bool,
    /// Portada del motor: (dirección, bytes) del búfer compartido.
    cover: Option<(usize, usize)>,
    live_title: Option<String>,
    /// Duración y año: pueden llegar después que el título.
    more: (Option<u32>, Option<String>),
}

#[derive(Default)]
pub struct InfoUi {
    pub(super) key: Option<Key>,
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) album: String,
    pub(super) card: CardUi,
    /// Pista elegida en la lista y lo que sonaba al elegirla: vale hasta que suene otra cosa.
    pub(super) pin: Option<(PathBuf, Option<PathBuf>)>,
    /// Color dominante de la portada.
    dominant: Option<Color>,
    cover: Option<Arc<[u8]>>,
    /// Portada decodificada (≤ `SRC_MAX` px de lado).
    pub(super) src: Option<image::RgbaImage>,
    /// La portada es de la pista (fichero o carpeta), no de una ficha guardada: no se cambia.
    pub(super) own_cover: bool,
    /// Miniatura para el lado actual en px (y ese lado).
    thumb: Option<(Img, u32)>,
    /// Última carpeta mirada y su portada.
    folder: Option<(PathBuf, Option<Arc<[u8]>>)>,
    /// Puntero puesto: 0 flecha, 1 mano, 2 redimensionar.
    hand: u8,
    /// Última pista sin sonar cuya portada incrustada se leyó del fichero.
    embedded: Option<(PathBuf, Option<Arc<[u8]>>)>,
}

/// Emisora en directo (y no una pista de un servicio).
pub(super) fn is_live(p: &Path, i: &TrackInfo) -> bool {
    kinamp_core::is_url(p) && i.duration.is_none() && info_card::service(p).is_none()
}

/// Nombres que se muestran de una pista y por lo que se pregunta (clave de su ficha guardada).
/// En un directo sin canción anunciada, `ask.title` va vacío.
pub(super) struct Named {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub ask: crate::musicbrainz::Ask,
}

pub(super) fn naming(path: &Path, i: &TrackInfo, live: bool, live_title: Option<&str>) -> Named {
    let (title, artist, album) = if live {
        let station = nonempty(&i.title).or(nonempty(&i.album)).unwrap_or_else(|| host_of(path));
        let (song, artist) = live_title.map(super::toast::split_live).unwrap_or_default();
        if song.is_empty() { (station, String::new(), tr("En directo").to_string()) } else { (song, artist, station) }
    } else {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        (nonempty(&i.title).unwrap_or(stem), nonempty(&i.artist).or(nonempty(&i.album_artist)).unwrap_or_default(), nonempty(&i.album).unwrap_or_default())
    };
    let song = !live || live_title.is_some_and(|t| !t.trim().is_empty());
    let ask = crate::musicbrainz::Ask {
        isrc: nonempty(&i.isrc).unwrap_or_default(),
        title: if song { title.clone() } else { String::new() },
        artist: artist.clone(),
        album: if live { String::new() } else { album.clone() },
        duration: i.duration,
    };
    Named { title, artist, album, ask }
}

pub(super) fn nonempty(s: &Option<String>) -> Option<String> {
    s.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty())
}

fn host_of(p: &Path) -> String {
    let s = p.to_string_lossy();
    let rest = s.split_once("://").map(|x| x.1).unwrap_or(&s);
    rest.split(['/', '?', ':']).next().unwrap_or(rest).to_string()
}

/// `cover.jpg`, `Folder.png`… de la carpeta (el primer nombre de `FOLDER_NAMES` que haya).
pub(super) fn find_folder_cover(dir: &Path) -> Option<Arc<[u8]>> {
    let mut best: Option<(usize, PathBuf)> = None;
    for e in std::fs::read_dir(dir).ok()?.flatten().take(4000) {
        let p = e.path();
        let (Some(stem), Some(ext)) = (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|s| s.to_str())) else { continue };
        if !FOLDER_EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x)) {
            continue;
        }
        let Some(rank) = FOLDER_NAMES.iter().position(|n| stem.eq_ignore_ascii_case(n)) else { continue };
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, p));
        }
    }
    let p = best?.1;
    if std::fs::metadata(&p).ok()?.len() > MAX_COVER {
        return None;
    }
    std::fs::read(&p).ok().map(Arc::<[u8]>::from)
}

/// Encaja `w`×`h` en un cuadrado de `side` conservando la proporción.
fn fit(w: u32, h: u32, side: u32) -> (u32, u32) {
    if w >= h {
        (side, ((h as u64 * side as u64) / w.max(1) as u64).max(1) as u32)
    } else {
        (((w as u64 * side as u64) / h.max(1) as u64).max(1) as u32, side)
    }
}

pub(super) fn decode(d: &[u8]) -> Option<image::RgbaImage> {
    let img = image::load_from_memory(d).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    if w.max(h) <= SRC_MAX {
        return Some(img);
    }
    let (tw, th) = fit(w, h, SRC_MAX);
    Some(image::imageops::thumbnail(&img, tw, th))
}

/// Miniatura ARGB encajada en `side`×`side` px.
pub(super) fn scaled(src: &image::RgbaImage, side: u32) -> Img {
    let (w, h) = src.dimensions();
    let (tw, th) = fit(w, h, side.max(1));
    let img = if tw < w { image::imageops::thumbnail(src, tw, th) } else { image::imageops::resize(src, tw, th, image::imageops::FilterType::Triangle) };
    let mut out = Img::new(tw, th, 0);
    for (x, y, p) in img.enumerate_pixels() {
        out.px[(y * tw + x) as usize] = u32::from_be_bytes([p[3], p[0], p[1], p[2]]);
    }
    out
}

impl App {
    /// Ejecuta `f` con la ficha lateral de RadioCast en el sitio de la de la ventana Info: es el
    /// mismo código (pestañas, letra, servicios) con otro estado, otra canción y otra ventana.
    pub(super) fn info_in_side<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        if self.ik == Kind::Radio {
            return f(self);
        }
        std::mem::swap(&mut self.info, &mut self.side);
        self.ik = Kind::Radio;
        let r = f(self);
        self.ik = Kind::Info;
        std::mem::swap(&mut self.info, &mut self.side);
        r
    }

    /// Muestra u oculta la ventana (botón «I», menú de opciones, «Ocultar», su ×).
    pub(super) fn toggle_info(&mut self) {
        if let Some(pos) = self.win(Kind::Info).map(|w| w.pos) {
            self.st.cfg.info_pos = Some([pos.0, pos.1]);
            self.close_win(Kind::Info);
            self.info = InfoUi::default();
            self.st.cfg.info_show = false;
        } else {
            self.st.cfg.info_show = true;
            self.info_pending = true;
        }
        self.st.dirty_cfg = true;
        // La «I» de la principal se enciende con la ventana abierta.
        self.mark(Kind::Main);
    }

    pub(super) fn spawn_info(&mut self, el: &ActiveEventLoop) {
        if self.win(Kind::Info).is_some() {
            return;
        }
        let Some((mpos, mphys)) = self.win(Kind::Main).map(|m| (m.pos, m.phys())) else { return };
        let (lw, lh) = self.info_size();
        let pos = match self.st.cfg.info_pos {
            Some([x, y]) => (x, y),
            None => {
                // A la derecha de la principal (o de la visualización, si está ahí).
                let mut p = (mpos.0 + mphys.0, mpos.1);
                if let Some(r) = self.rect(Kind::Vis)
                    && (r.0, r.1) == p
                {
                    p.0 += r.2;
                }
                p
            }
        };
        self.create_win(el, Kind::Info, lw, lh, pos, tr("Kinamp: lo que suena"));
        if self.st.cfg.always_on_top
            && let Some(w) = self.win(Kind::Info)
        {
            w.window.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
        }
        self.info.key = None;
        self.info_tick();
        self.redraw(Kind::Info);
        self.set_visible(Kind::Info, true);
        self.mark(Kind::Main);
    }

    /// «Ver en la ventana Info» (lista): la pista seleccionada, suene o no.
    pub(super) fn info_track_sel(&mut self) {
        let sel = {
            let p = self.st.pl.lock().unwrap();
            p.items.iter().find(|e| e.selected).map(|e| e.path.clone())
        };
        let Some(path) = sel else { return };
        let on = self.st.status.path.clone();
        self.info.pin = (on.as_ref() != Some(&path)).then_some((path, on));
        if self.win(Kind::Info).is_none() {
            self.toggle_info();
        }
    }

    fn info_size(&self) -> (i32, i32) {
        let [w, h] = self.st.cfg.info_size;
        (w.max(INFO_SIZE_MIN[0]), h.max(INFO_SIZE_MIN[1]))
    }

    /// Área de contenido (unidades) dentro del marco (o la ficha de RadioCast).
    pub(super) fn info_content(&self) -> Rect {
        if self.ik != Kind::Info {
            return self.side_rect;
        }
        let (w, h) = self.win(Kind::Info).map(|w| (w.lw, w.lh)).unwrap_or((INFO_SIZE_DEFAULT[0], INFO_SIZE_DEFAULT[1]));
        if self.gen_src.is_some() {
            Rect::new(SK_LEFT, SK_TOP, w - SK_LEFT - SK_RIGHT, h - SK_TOP - SK_BOTTOM)
        } else {
            Rect::new(NT_EDGE, NT_TOP, w - 2 * NT_EDGE, h - NT_TOP - NT_EDGE)
        }
    }

    /// Pista mostrada: la que suena (o sonó) o, sin ella, la actual de la lista; sus
    /// metadatos y si son los del motor (con portada) o los de la caché de la lista (sin ella).
    fn info_track(&self) -> Option<(PathBuf, Option<TrackInfo>, bool)> {
        let path = match (&self.info.pin, &self.st.status.path) {
            (Some((p, _)), _) => p.clone(),
            (None, Some(p)) => p.clone(),
            (None, None) => {
                let p = self.st.pl.lock().unwrap();
                p.current.and_then(|i| p.items.get(i)).map(|e| e.path.clone())?
            }
        };
        let engine = self.st.status.path.as_deref() == Some(path.as_path()) && self.st.status.info.is_some();
        // Pista de un servicio que no suena: su ficha, con portada, pedida aparte.
        let details = || self.info.card.details.as_ref().filter(|d| d.0 == path).map(|d| d.1.clone());
        let info = if engine { self.st.status.info.clone() } else { details().or_else(|| self.st.info.cache.get(&path).cloned()) };
        Some((path, info, engine))
    }

    /// Un paso por tick con la ventana abierta: si cambió lo que suena, contenido nuevo.
    pub(super) fn info_tick(&mut self) {
        if self.win(self.ik).is_none() && !cfg!(test) {
            return;
        }
        if self.info.pin.as_ref().is_some_and(|(_, on)| *on != self.st.status.path) {
            self.info.pin = None;
        }
        let now = self.info_track();
        if let Some((p, _, false)) = &now {
            self.info_want_details(p);
        }
        self.info_card_tick();
        let key = match &now {
            None => Key::default(),
            Some((p, i, _)) => {
                let def = TrackInfo::default();
                let i = i.as_ref().unwrap_or(&def);
                Key {
                    path: Some(p.clone()),
                    title: i.title.clone(),
                    artist: i.artist.clone(),
                    album_artist: i.album_artist.clone(),
                    album: i.album.clone(),
                    live: is_live(p, i),
                    cover: i.cover.as_ref().map(|c| (c.data.as_ptr() as usize, c.data.len())),
                    more: (i.duration.map(|d| d as u32), i.date.clone()),
                    live_title: self.live_song(p),
                }
            }
        };
        if self.info.key.as_ref() == Some(&key) {
            return;
        }
        // Otra pista o canción: fuera la letra, el artista y la ficha de la anterior.
        let id = |k: &Key| (k.path.clone(), k.live_title.clone());
        if self.info.key.as_ref().map(id) != Some(id(&key)) {
            self.info.card.reset();
        }
        self.info_update(now, &key);
        self.info.key = Some(key);
        self.mark(self.ik);
    }

    /// Canción que anuncia la emisora `p`. Si no separa artista y título, la identificada.
    pub(super) fn live_song(&self, p: &Path) -> Option<String> {
        let t = self.st.live_title.as_ref().filter(|(lp, _)| lp == p).map(|(_, t)| t.clone());
        match &t {
            Some(s) if !super::toast::split_live(s).1.is_empty() => t,
            _ => self.identified.as_ref().and_then(|h| h.song(p, t.as_deref())).or(t),
        }
    }

    fn info_update(&mut self, now: Option<(PathBuf, Option<TrackInfo>, bool)>, key: &Key) {
        let Some((path, info, engine)) = now else {
            self.info.title.clear();
            self.info.artist.clear();
            self.info.album.clear();
            self.info_set_cover(None);
            return;
        };
        let i = info.unwrap_or_default();
        let url = kinamp_core::is_url(&path);
        let Named { title, artist, album, ask } = naming(&path, &i, key.live, key.live_title.as_deref());
        let c = &mut self.info.card;
        c.station = key.live.then(|| if ask.title.is_empty() { title.clone() } else { album.clone() });
        c.ask = ask;
        c.info = TrackInfo { cover: None, ..i.clone() };
        (self.info.title, self.info.artist, self.info.album) = (title, artist, album);
        let saved = self.info_cached_card();
        self.info_apply_card();
        let cover = match i.cover.as_ref() {
            Some(c) => Some(c.data.clone()),
            None if url => None,
            None => {
                // Con los metadatos del motor sin portada, el fichero no la lleva: no se relee.
                let emb = if engine { None } else { self.info_embedded(&path) };
                emb.or_else(|| self.info_folder(&path))
            }
        };
        // En la radio, la portada de la canción antes que el logotipo de la emisora.
        self.info.own_cover = cover.is_some() && !key.live;
        self.info_set_cover(if key.live { saved.or(cover) } else { cover.or(saved) });
    }

    /// Cambia la portada; la misma imagen (otra pista del álbum) no se vuelve a decodificar.
    pub(super) fn info_set_cover(&mut self, cover: Option<Arc<[u8]>>) {
        let same = match (&self.info.cover, &cover) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a[..] == b[..],
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.info.src = cover.as_deref().and_then(decode);
        self.info.dominant = self.info.src.as_ref().map(info_card::dominant);
        self.info.thumb = None;
        self.info.cover = cover;
    }

    fn info_embedded(&mut self, path: &Path) -> Option<Arc<[u8]>> {
        if let Some((p, c)) = &self.info.embedded
            && p.as_path() == path
        {
            return c.clone();
        }
        let c = super::tags::read_tags(path).ok().and_then(|(_, c, _)| c).map(|(d, _)| Arc::<[u8]>::from(d));
        self.info.embedded = Some((path.to_path_buf(), c.clone()));
        c
    }

    pub(super) fn info_folder(&mut self, path: &Path) -> Option<Arc<[u8]>> {
        let dir = path.parent()?.to_path_buf();
        if let Some((d, c)) = &self.info.folder
            && *d == dir
        {
            return c.clone();
        }
        let c = find_folder_cover(&dir);
        self.info.folder = Some((dir, c.clone()));
        c
    }

    /// Menú contextual (clic derecho en la ventana).
    pub(super) fn info_menu(&mut self) {
        let local = self.info.key.as_ref().and_then(|k| k.path.as_ref()).is_some_and(|p| !kinamp_core::is_url(p));
        let mut v = vec![
            MenuItem::check(tr("Vista ampliada"), self.info_big(), Action::InfoBig),
            MenuItem::check(tr("Fondo con el color de la portada"), self.st.cfg.info_tint, Action::InfoTint),
            MenuItem::sep(),
        ];
        if self.info.pin.is_some() {
            v.insert(0, MenuItem::new(tr("Volver a lo que suena"), Action::InfoNow));
        }
        if self.info.key.as_ref().is_some_and(|k| k.path.is_some()) {
            v.extend(self.info_sources());
            v.push(MenuItem::sep());
        }
        if local {
            v.push(MenuItem::new(tr("Editar etiquetas…"), Action::InfoTags));
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::new(tr("Ocultar"), Action::ToggleInfo));
        self.open_menu(v);
    }

    /// Cambia entre la vista compacta y la ampliada (que también sale al agrandar la ventana).
    pub(super) fn info_toggle_big(&mut self) {
        let [w, h] = if self.info_big() { INFO_SIZE_DEFAULT } else { INFO_SIZE_BIG };
        self.resize_win(Kind::Info, w, h);
        self.st.cfg.info_size = [w, h];
        self.st.dirty_cfg = true;
        self.mark(Kind::Info);
    }

    /// Mano sobre lo que se puede pulsar.
    pub(super) fn info_cursor(&mut self) {
        let Some(w) = self.win(Kind::Info) else { return };
        let on = match self.info_hit(w.cursor.0, w.cursor.1) {
            Ctl::InfoBtn(_) => 1,
            Ctl::InfoResize => 2,
            _ => 0,
        };
        if on != self.info.hand {
            w.window.set_cursor([winit::window::CursorIcon::Default, winit::window::CursorIcon::Pointer, winit::window::CursorIcon::SeResize][on as usize]);
            self.info.hand = on;
        }
    }

    /// «Editar etiquetas…»: el editor con la pista mostrada (no con la selección de la lista).
    pub(super) fn info_edit_tags(&mut self) {
        match self.info.key.as_ref().and_then(|k| k.path.clone()) {
            Some(p) if !kinamp_core::is_url(&p) => self.open_tags_paths(vec![p]),
            _ => self.st.msg(tr("SELECCIONE UNA PISTA")),
        }
    }

    pub(super) fn info_hit(&self, x: f32, y: f32) -> Ctl {
        let Some(w) = self.win(Kind::Info) else { return Ctl::None };
        let (lw, lh) = (w.lw as f32, w.lh as f32);
        if x >= lw - super::genwin::CLOSE_W as f32 && y < super::genwin::CLOSE_H as f32 {
            return Ctl::InfoClose;
        }
        if x >= lw - GRIP as f32 && y >= lh - GRIP as f32 {
            return Ctl::InfoResize;
        }
        if let Some(b) = self.info_btn_at(x, y) {
            return Ctl::InfoBtn(b);
        }
        Ctl::Move
    }

    pub(super) fn info_press(&mut self, ctl: Ctl, x: f32, y: f32) {
        if ctl == Ctl::InfoResize
            && let Some(w) = self.win(Kind::Info)
        {
            let (lw, lh) = (w.lw as f32, w.lh as f32);
            self.set_press_vals((lw - x) as f64, (lh - y) as f64);
        }
    }

    pub(super) fn info_drag(&mut self, ctl: Ctl, x: f32, y: f32) {
        if ctl != Ctl::InfoResize {
            return;
        }
        let (_, _, ox, oy) = self.press_vals();
        let (lw, lh) = self.snap_size(Kind::Info, x + ox as f32, y + oy as f32, INFO_SIZE_MIN);
        self.resize_win(Kind::Info, lw, lh);
        self.st.cfg.info_size = [lw, lh];
        self.st.dirty_cfg = true;
    }

    pub(super) fn info_release(&mut self, ctl: Ctl, inside: bool) {
        if ctl == Ctl::InfoClose && inside {
            self.toggle_info();
        }
        if let Ctl::InfoBtn(b) = ctl
            && inside
        {
            self.info_click(b);
        }
    }

    /// La ficha de RadioCast, en `side_rect`.
    pub(super) fn draw_side(&mut self, cv: &mut Canvas, z: f32) {
        let s = self.gen_style();
        let (bg, fg, area) = (s.list_bg, s.list_fg, self.side_rect);
        self.info.card.btns.clear();
        let bg = match self.info.dominant.filter(|_| self.st.cfg.info_tint) {
            Some(d) => {
                let top = info_card::tinted(bg, fg, d);
                cv.round_rect(area.scale(z), 0.0, top, lerp_color(top, bg, 0.75));
                lerp_color(top, bg, 0.4)
            }
            None => {
                cv.fill(area.scale(z), bg);
                bg
            }
        };
        self.draw_info_card(cv, area, z, bg, fg);
    }

    pub(super) fn draw_info(&mut self, cv: &mut Canvas) {
        let Some(w) = self.win(Kind::Info) else { return };
        let (lw, lh, z, focused) = (w.lw, w.lh, w.zs, w.focused);
        // gen_frame registra su botón de cerrar en las regiones de diálogos: no acumularlas.
        self.prefs.hits.retain(|h| h.0 != Kind::Info);
        let (bg, fg) = if self.gen_src.is_some() {
            self.gen_frame(cv, Kind::Info, "Info", z, lw, lh);
            let s = self.gen_style();
            (s.list_bg, s.list_fg)
        } else {
            self.native_info_frame(cv, lw, z, focused);
            (PAL.lcd, PAL.lcd_text)
        };
        let area = self.info_content();
        self.info.card.btns.clear();
        let bg = match self.info.dominant.filter(|_| self.st.cfg.info_tint) {
            Some(d) => {
                // Arriba el color de la portada y hacia abajo el fondo del skin.
                let top = info_card::tinted(bg, fg, d);
                cv.round_rect(area.scale(z), 0.0, top, lerp_color(top, bg, 0.75));
                lerp_color(top, bg, 0.4)
            }
            None => {
                cv.fill(area.scale(z), bg);
                bg
            }
        };
        // Esquina para agrandar.
        let grip = if self.gen_src.is_some() { self.gen_style().win_fg } else { fg };
        super::genwin::draw_grip(cv, z, grip);
        if self.info_big() {
            self.draw_info_card(cv, area, z, bg, fg);
            return;
        }
        let a = area.shrink(PAD);
        if a.w <= 0 || a.h <= 0 {
            return;
        }
        // Dos disposiciones (portada a la izquierda o arriba): la de la portada más grande.
        let block = |t: f32| t * LINE + 2.0 * t * 0.8 * LINE + 2.0;
        let t_h = (a.h as f32 * 0.17).clamp(10.0, 18.0);
        let side_h = a.h.min(a.w * 45 / 100);
        let t_v = (a.w as f32 * 0.075).clamp(10.0, 18.0);
        let side_v = ((a.h as f32 - block(t_v)) as i32 - PAD).min(a.w);
        let vertical = side_v > side_h;
        let (side, tsz) = if vertical { (side_v.max(0), t_v) } else { (side_h.max(0), t_h) };
        let cov = if vertical { Rect::new(a.x + (a.w - side) / 2, a.y, side, side) } else { Rect::new(a.x, a.y + (a.h - side) / 2, side, side) };
        cv.set_clip(Some(area.scale(z)));
        self.info_cover(cv, cov.scale(z), bg, fg, z);
        // Texto: título grande; artista y álbum más pequeños y atenuados. Solo lo que haya.
        let ssz = tsz * 0.8;
        let mut lines: Vec<(String, f32, Color)> = Vec::new();
        if self.info.key.as_ref().is_none_or(|k| k.path.is_none()) {
            lines.push((tr("Nada sonando").to_string(), tsz, lerp_color(fg, bg, 0.45)));
        } else {
            let album = self.info_album_year();
            // Sin artista, el título (a menudo el nombre del fichero) puede ocupar dos líneas.
            let mut title = vec![self.info.title.clone()];
            if self.info.artist.is_empty() && !vertical {
                let w = self.wrap_lines(&title[0], a.w - side - PAD - 38, tsz);
                if w.len() > 1 {
                    title = vec![w[0].clone(), w[1..].join(" ")];
                }
            }
            lines.extend(title.into_iter().filter(|s| !s.is_empty()).map(|s| (s, tsz, fg)));
            for (s, sz, k) in [(self.info.artist.clone(), ssz, 0.22), (album, ssz, 0.42), (self.info_brief(), ssz * 0.9, 0.5)] {
                if !s.is_empty() {
                    lines.push((s, sz, lerp_color(fg, bg, k)));
                }
            }
        }
        // Apaisada: los iconos de los servicios, debajo del texto.
        let has = self.info.key.as_ref().is_some_and(|k| k.path.is_some());
        let icons = !vertical && has && a.h >= 66 && a.w - side - PAD >= 7 * 20;
        let th = a.h - if icons { 19 } else { 0 };
        if icons {
            while lines.len() > 2 && lines.iter().map(|l| l.1 * LINE).sum::<f32>() > th as f32 {
                lines.pop();
            }
            self.info_icons(cv, a.x + side + PAD, a.y + a.h - 16, 16, z, fg);
        }
        let (tx, tw, ty) = if vertical {
            (a.x as f32, a.w as f32, (cov.y + side + PAD) as f32)
        } else {
            let total: f32 = lines.iter().map(|l| l.1 * LINE).sum();
            let tx = a.x + side + PAD;
            (tx as f32, (a.x + a.w - tx) as f32, a.y as f32 + ((th as f32 - total) / 2.0).max(0.0))
        };
        let with_pen = self.info.key.as_ref().is_some_and(|k| k.path.is_some()) && tw > 60.0;
        let mut pen = None;
        if let Some(f) = self.font.as_mut()
            && tw > 4.0
        {
            let mut y = ty * z;
            for (i, (s, sz, col)) in lines.into_iter().enumerate() {
                let px = sz * z;
                let room = if i == 0 && with_pen { 36.0 } else { 0.0 };
                let s = f.ellipsize(&s, px, (tw - room) * z);
                let x = if vertical { tx * z + (tw * z - f.width(&s, px)) / 2.0 } else { tx * z };
                f.draw(cv, &s, x, y + px * (LINE - 1.2) / 2.0, px, col);
                if i == 0 && with_pen {
                    pen = Some((((x + f.width(&s, px)) / z) as i32 + 4, ((y + px * LINE / 2.0) / z) as i32 - 7));
                }
                y += px * LINE;
            }
        }
        if let Some((x, y)) = pen {
            self.info_pen(cv, x, y, z, fg);
        }
        self.info_grow(cv, area, z, fg);
        if self.info.src.is_none() && has {
            self.info.card.btns.push((cov, InfoBtn::Pen));
        }
        cv.set_clip(None);
    }

    /// Portada encajada en `cr` (px) o, sin ella, un marcador sobrio.
    pub(super) fn info_cover(&mut self, cv: &mut Canvas, cr: Rect, bg: Color, fg: Color, z: f32) {
        if cr.w <= 0 || cr.h <= 0 {
            return;
        }
        let side = cr.w.min(cr.h) as u32;
        if self.info.thumb.as_ref().is_none_or(|(_, s)| *s != side) {
            self.info.thumb = self.info.src.as_ref().map(|s| (scaled(s, side), side));
        }
        let drawn = if self.ik == Kind::Radio && self.info.thumb.is_none() { self.lib_side_art(side) } else { None };
        match &self.info.thumb {
            Some((img, _)) => {
                let (iw, ih) = (img.w as i32, img.h as i32);
                cv.blit(img, Rect::new(0, 0, iw, ih), cr.x + (cr.w - iw) / 2, cr.y + (cr.h - ih) / 2, 255);
            }
            None if drawn.is_some() => {
                let i = drawn.unwrap();
                let (iw, ih) = (i.w as i32, i.h as i32);
                cv.blit(&i, Rect::new(0, 0, iw, ih), cr.x + (cr.w - iw) / 2, cr.y + (cr.h - ih) / 2, 255);
            }
            None => {
                cv.round_rect(cr, 4.0 * z, lerp_color(bg, fg, 0.14), lerp_color(bg, fg, 0.07));
                // Nota musical dibujada (no todas las fuentes traen «♪»).
                let c = lerp_color(bg, fg, 0.5);
                let u = cr.h.min(cr.w) as f32 / 10.0;
                let (cx, cy) = (cr.x as f32 + cr.w as f32 / 2.0, cr.y as f32 + cr.h as f32 / 2.0);
                let head = Rect::new((cx - 2.2 * u) as i32, (cy + 0.6 * u) as i32, (2.4 * u) as i32, (1.8 * u) as i32);
                cv.round_rect(head, 0.9 * u, c, c);
                let sx = head.x + head.w - (0.45 * u).max(1.0) as i32;
                cv.fill(Rect::new(sx, (cy - 3.2 * u) as i32, (0.45 * u).max(1.0) as i32, (4.6 * u) as i32), c);
                for k in 0..(0.5 * u).max(1.0) as i32 {
                    let y = cy - 3.2 * u + k as f32;
                    cv.line(sx as f32, y, sx as f32 + 1.8 * u, y + 1.4 * u, c);
                }
            }
        }
    }

    /// Marco nativo (skins sin `gen.bmp`), como el de la visualización.
    fn native_info_frame(&mut self, cv: &mut Canvas, w: i32, z: f32, focused: bool) {
        cv.clear(PAL.panel_bot);
        cv.fill(Rect::new(0, 0, w, NT_TOP).scale(z), PAL.panel_top);
        let t = z.round().max(1.0) as i32;
        let (pw, ph) = (cv.w, cv.h);
        cv.fill(Rect::new(0, 0, pw, t), PAL.edge_hi);
        cv.fill(Rect::new(0, 0, t, ph), PAL.edge_hi);
        cv.fill(Rect::new(0, ph - t, pw, t), PAL.edge_lo);
        cv.fill(Rect::new(pw - t, 0, t, ph), PAL.edge_lo);
        let title = "Info";
        let tw = self.text_w(title, z, 8.0);
        self.label_sz(cv, title, (w - tw) / 2, 0, NT_TOP, z, if focused { PAL.title_on } else { PAL.title_off }, 8.0);
        // Cerrar (×) y agarre de redimensionado.
        let c = Rect::new(w - 11, 3, 8, 8).scale(z);
        let (x0, y0, x1, y1) = (c.x as f32, c.y as f32, (c.x + c.w) as f32, (c.y + c.h) as f32);
        for o in 0..t {
            let o = o as f32;
            cv.line(x0 + o, y0, x1 + o, y1, PAL.btn_text);
            cv.line(x0 + o, y1, x1 + o, y0, PAL.btn_text);
        }
        for k in 1..=3 {
            let d = (k * 3) as f32 * z;
            cv.line(pw as f32 - d, ph as f32 - 1.0, pw as f32 - 1.0, ph as f32 - d, PAL.edge_hi);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_aspect() {
        assert_eq!(fit(1000, 500, 100), (100, 50));
        assert_eq!(fit(300, 600, 100), (50, 100));
        assert_eq!(fit(10, 10, 64), (64, 64));
        assert_eq!(fit(4000, 1, 100), (100, 1));
    }

    #[test]
    fn folder_cover_by_preference() {
        let d = std::env::temp_dir().join(format!("kinamp-info-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(find_folder_cover(&d).is_none());
        std::fs::write(d.join("Front.PNG"), b"front").unwrap();
        std::fs::write(d.join("notes.jpg"), b"x").unwrap();
        assert_eq!(find_folder_cover(&d).as_deref(), Some(&b"front"[..]));
        std::fs::write(d.join("Folder.jpg"), b"folder").unwrap();
        assert_eq!(find_folder_cover(&d).as_deref(), Some(&b"folder"[..]));
        let _ = std::fs::remove_dir_all(&d);
    }
}
