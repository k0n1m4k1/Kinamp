//! Biblioteca dentro de RadioCast: canciones, álbumes, artistas, géneros y carpetas del índice
//! local ([`crate::library`]), en filas o en cuadrícula de portadas, con la ficha de lo elegido.
//! El índice se carga al entrar por primera vez y se suelta al cerrar la ventana.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use kinamp_skin::Img;

use super::main_win::fmt_time;
use super::menu::MenuItem;
use super::prefs::Hit;
use super::look::{BTN_H, Btn, FootBtn, GAP, Ico, SUB, TXT};
use super::radio::{RAct, SB, Station, View, tri};
use super::{Action, App, Kind};
use crate::gfx::{Canvas, Rect, lerp_color, with_alpha};
use crate::i18n::{n_, tr};
use crate::library::{self as lib, By, Group, Library, Song, Step, VARIOUS};
use crate::musicbrainz::Ask;
use crate::trf;

const ROW: i32 = 30;
const THUMB: i32 = 24;
/// Alto de la cabecera de la tabla.
const HEAD: i32 = 24;
/// Ancho mínimo de una celda de la cuadrícula y alto de su texto.
const CELL_W: i32 = 150;
const CELL_TXT: i32 = 42;
/// Ficha lateral: ancho, y ancho del panel a partir del cual se enseña.
const CARD_W: i32 = 276;
const CARD_MIN: i32 = 760;
/// Lado de las miniaturas guardadas en disco (px).
const THUMB_PX: u32 = 320;
/// Miniaturas en memoria además de las que se están viendo.
const SPARE: usize = 40;

/// Apartados de la biblioteca, en su orden.
pub(super) const PARTS: [(By, &str); 5] = [(By::Songs, n_("Canciones")), (By::Albums, n_("Álbumes")), (By::Artists, n_("Artistas")), (By::Genres, n_("Géneros")), (By::Folders, n_("Carpetas"))];

#[derive(Clone, Debug, PartialEq)]
pub enum LHit {
    AddDir,
    RemoveDir(String),
    Rescan,
    Row(usize),
    Back,
    /// Cuadrícula de portadas (`false` = filas).
    Grid(bool),
    Play,
    Add,
    AddAll,
    Col(u8),
    Info,
    Tags,
    /// Etiquetar álbumes enteros.
    Album(super::album_tag::AHit),
    Copy,
    Reveal,
    GoAlbum,
    GoArtist,
    /// Buscar lo escrito en el servicio o en todas partes.
    Search,
    Everywhere,
    /// Volver a las listas propias del servicio.
    Home,
    Fav,
    /// Abrir en su web.
    Web,
}

enum Msg {
    Step(Step),
    Done(Vec<Song>),
}

/// Álbum, artista, género o carpeta abiertos, y cómo estaba la lista de la que se viene.
struct Open {
    by: By,
    id: String,
    name: String,
    q: String,
    scroll: usize,
}

enum LRow {
    Group(Group),
    Song(u32),
    /// Lista de un servicio o emisora.
    List(Station),
}

struct Want {
    key: (u64, u32),
    song: PathBuf,
    ask: Ask,
}

/// Imagen, último dibujado que la usó y si es la portada de verdad (o una dibujada).
type Thumb = (Arc<Img>, u64, bool);

#[derive(Default)]
pub struct LibUi {
    pub(super) lib: Option<Library>,
    pub(super) web: super::online::Online,
    open: Vec<Open>,
    rows: Vec<LRow>,
    rows_key: String,
    /// Columna de orden (0 = natural, 1 título, 2 artista, 3 álbum, 4 duración) y si es descendente.
    pub(super) sort: (u8, bool),
    /// Clave de la portada de la canción de la ficha lateral (si no tiene, se dibuja una).
    side_key: Option<u64>,
    /// Canción cuya ficha se pidió para el panel lateral.
    asked: Option<PathBuf>,
    rx: Option<Receiver<Msg>>,
    stop: Arc<AtomicBool>,
    /// Las carpetas cambiaron durante la lectura: repetirla al acabar.
    again: bool,
    /// Ya se ha revisado en esta sesión.
    checked: bool,
    /// Encontradas (total 0), o leídas y total.
    progress: (usize, usize),
    thumbs: HashMap<(u64, u32), Thumb>,
    /// Número de dibujado: lo que no se usó en el último se puede soltar.
    frame: u64,
    want: Arc<Mutex<(Vec<Want>, bool)>>,
    chan: Option<(Sender<((u64, u32), Option<Img>)>, Receiver<((u64, u32), Option<Img>)>)>,
    last_click: Option<(String, Instant)>,
    /// Panel «Etiquetar álbum».
    pub(super) tagger: Option<super::album_tag::Tagger>,
}

impl LibUi {
    /// Canciones de lo que se ve: la música local o las de un servicio.
    fn cur(&self, v: View) -> Option<&Library> {
        if super::online::slot(v).is_some() { self.web.page(v).map(|p| &p.songs) } else { self.lib.as_ref() }
    }
    /// Canciones, álbumes… del apartado, si el índice está cargado.
    pub(super) fn count(&self, by: By) -> Option<usize> {
        let l = self.lib.as_ref()?;
        match by {
            By::Songs => Some(l.songs.len()),
            By::Albums => Some(l.albums.iter().filter(|a| !a.name.is_empty()).count()),
            _ => None,
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.rx.is_some()
    }
    #[cfg(test)]
    pub(super) fn checked_for_test(&mut self) {
        self.checked = true;
    }
    /// Entrar en un apartado: desde su principio.
    pub(super) fn reset(&mut self) {
        self.open.clear();
        self.sort = (0, false);
    }
}

/// Emisora (no una lista de un servicio).
fn is_radio(s: &Station) -> bool {
    kinamp_core::url_scheme(Path::new(&s.url)) != Some("spotify") && super::radio::soundcloud(&s.url).is_none()
}

/// Vistas que usan la tabla de la biblioteca.
pub(super) fn is_table(v: View) -> bool {
    matches!(v, View::Library(_)) || super::online::slot(v).is_some()
}

fn gid(g: &Group) -> String {
    format!("\u{1}{}", g.id)
}

fn artist_label(s: &str) -> &str {
    if s == VARIOUS { tr("Varios artistas") } else { s }
}

/// Nombre visible de un grupo.
fn group_name(by: By, g: &Group) -> String {
    if !g.name.is_empty() {
        return g.name.clone();
    }
    match by {
        By::Albums => tr("Sin álbum"),
        By::Artists => tr("Sin artista"),
        _ => tr("Sin género"),
    }
    .into()
}

fn songs_label(n: usize) -> String {
    if n == 1 { tr("1 canción").into() } else { trf!("{} canciones", n) }
}

/// «3 h 12 min», «45 min».
fn long_dur(s: f64) -> String {
    let m = (s / 60.0).round() as u64;
    match m {
        0..60 => trf!("{} min", m),
        60..2880 => trf!("{} h {} min", m / 60, m % 60),
        _ => trf!("{} días {} h", m / 1440, m / 60 % 24),
    }
}

fn thumb_file(key: u64) -> PathBuf {
    lib::dir().join("covers").join(format!("{key:016x}.jpg"))
}

/// Portada: la miniatura guardada o, la primera vez, la del fichero, la de su carpeta o la que
/// dio un servicio (ventana Info); la deja guardada en pequeño.
fn load_thumb(w: &Want) -> Option<Img> {
    let f = thumb_file(w.key.0);
    let src = match std::fs::read(&f).ok().and_then(|b| super::info_win::decode(&b)) {
        Some(i) => i,
        None => {
            let img = (!kinamp_core::is_url(&w.song))
                .then(|| super::tags::read_tags(&w.song).ok())
                .flatten()
                .and_then(|t| t.1)
                .and_then(|c| super::info_win::decode(&c.0))
                .or_else(|| if kinamp_core::is_url(&w.song) { None } else { super::info_win::decode(&super::info_win::find_folder_cover(w.song.parent()?)?) })
                .or_else(|| super::info_win::decode(&w.ask.cached().1?))?;
            let (iw, ih) = img.dimensions();
            let img = if iw.max(ih) > THUMB_PX { image::DynamicImage::ImageRgba8(img).thumbnail(THUMB_PX, THUMB_PX).to_rgba8() } else { img };
            let _ = std::fs::create_dir_all(lib::dir().join("covers"));
            let _ = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8().save_with_format(&f, image::ImageFormat::Jpeg);
            img
        }
    };
    Some(super::info_win::scaled(&src, w.key.1))
}

/// Borra las miniaturas que ya no usa ninguna canción.
fn prune_thumbs(songs: &[Song]) {
    let Ok(rd) = std::fs::read_dir(lib::dir().join("covers")) else { return };
    let keep = Library::new(songs.to_vec()).covers();
    for p in rd.flatten().map(|e| e.path()) {
        if let Some(k) = p.file_stem().and_then(|s| s.to_str()).and_then(|s| u64::from_str_radix(s, 16).ok())
            && !keep.contains(&k)
        {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl App {
    fn lib_mark(&mut self) {
        self.mark(Kind::Radio);
        self.mark(Kind::Prefs);
    }

    /// Carga el índice y, la primera vez en la sesión, busca novedades en las carpetas.
    pub(super) fn lib_enter(&mut self) {
        if self.lib.lib.is_none() {
            self.lib.lib = Some(Library::new(lib::load()));
        }
        // Puede que ahora sí haya portada (pedida a un servicio).
        self.lib.thumbs.retain(|_, t| t.2);
        if !self.lib.checked && !self.st.cfg.library_dirs.is_empty() {
            self.lib_scan();
        }
    }

    /// RadioCast cerrada: fuera el índice y las miniaturas (la lectura en curso sigue).
    pub(super) fn lib_drop(&mut self) {
        self.lib.lib = None;
        self.lib.rows = Vec::new();
        self.lib.rows_key.clear();
        self.lib.thumbs = HashMap::new();
    }

    pub(super) fn lib_scan(&mut self) {
        if self.lib.rx.is_some() {
            self.lib.again = true;
            self.lib.stop.store(true, Ordering::Relaxed);
            return;
        }
        self.lib.checked = true;
        self.lib.again = false;
        self.lib.progress = (0, 0);
        let stop = Arc::new(AtomicBool::new(false));
        self.lib.stop = stop.clone();
        let roots: Vec<PathBuf> = self.st.cfg.library_dirs.iter().map(PathBuf::from).collect();
        let reg = self.st.reg.clone();
        let cfg = self.st.input_cfg.lock().unwrap().clone();
        let wake = self.st.wake.clone();
        let (tx, rx) = channel();
        self.lib.rx = Some(rx);
        let _ = std::thread::Builder::new().name("kinamp-library".into()).spawn(move || {
            let ring = || {
                if let Ok(w) = wake.lock() {
                    w();
                }
            };
            let mut exts = reg.supported_extensions();
            exts.retain(|e| !matches!(*e, "cda" | "m3u" | "m3u8" | "pls"));
            let read = |p: &Path| {
                lib::read_tags(p).or_else(|| reg.input_for(p)?.read_info(p, &cfg).ok().map(|i| lib::from_info(&i))).unwrap_or_default()
            };
            let keep = |v: &[Song]| {
                if let Err(e) = lib::save(v) {
                    crate::dlog!("ERROR", "biblioteca: no se pudo guardar el índice: {e}");
                }
            };
            let t = Instant::now();
            let v = lib::scan(&roots, lib::load(), &exts, &read, &stop, &keep, &mut |s| {
                let _ = tx.send(Msg::Step(s));
                ring();
            });
            crate::dlog!("INFO", "biblioteca: {} canciones revisadas en {:.1} s", v.len(), t.elapsed().as_secs_f64());
            if !stop.load(Ordering::Relaxed) {
                prune_thumbs(&v);
            }
            let _ = tx.send(Msg::Done(v));
            ring();
        });
        self.lib_mark();
    }

    /// Novedades de la lectura y de las miniaturas.
    pub(super) fn lib_poll(&mut self) {
        let mut new = Vec::new();
        let mut done = None;
        let mut any = false;
        if let Some(rx) = &self.lib.rx {
            loop {
                match rx.try_recv() {
                    Ok(Msg::Step(Step::Found(n))) => self.lib.progress = (n, 0),
                    Ok(Msg::Step(Step::Read(i, n))) => self.lib.progress = (i, n),
                    Ok(Msg::Step(Step::New(v))) => new.extend(v),
                    Ok(Msg::Done(v)) => done = Some(v),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    // El hilo acabó (o falló) sin más avisos.
                    Err(_) => {
                        self.lib.rx = None;
                        any = true;
                        break;
                    }
                }
                any = true;
            }
        }
        if let Some(v) = done {
            self.lib.rx = None;
            if let Some(l) = &mut self.lib.lib {
                l.set(v);
            }
            if self.lib.again {
                self.lib_scan();
            }
        } else if !new.is_empty()
            && let Some(l) = &mut self.lib.lib
        {
            l.add(new);
        }
        if let Some((_, rx)) = &self.lib.chan {
            while let Ok((k, i)) = rx.try_recv() {
                let real = i.is_some();
                let img = i.unwrap_or_else(|| super::look::art(k.0, k.1));
                self.lib.thumbs.insert(k, (Arc::new(img), self.lib.frame, real));
                any = true;
            }
        }
        any |= self.web_poll();
        any |= self.tagger_poll();
        if any {
            self.lib_mark();
        }
    }

    /// Etiquetas guardadas en el editor: se ven ya en la biblioteca.
    pub(super) fn lib_reread(&mut self, paths: &[PathBuf]) {
        let Some(l) = &mut self.lib.lib else {
            // Cerrada: se verán al volver a entrar.
            self.lib.checked = false;
            return;
        };
        if l.reread(paths) {
            if self.lib.rx.is_none() {
                let _ = lib::save(&l.songs);
            } else {
                self.lib.again = true;
            }
            self.mark(Kind::Radio);
        }
    }

    fn lib_by(&self) -> By {
        match self.radio.view {
            View::Library(b) => b,
            _ => By::Listed,
        }
    }

    /// Apartado de las filas que se ven (dentro de una carpeta puede haber carpetas y canciones).
    fn lib_grid(&self) -> bool {
        self.st.cfg.library_covers && self.lib.open.is_empty() && self.lib_can_grid()
    }

    fn lib_can_grid(&self) -> bool {
        self.lib.open.is_empty() && matches!(self.lib_by(), By::Albums | By::Artists | By::Genres)
    }

    pub(super) fn lib_rows(&mut self) {
        let by = self.lib_by();
        let q = self.radio.fields[0].text.clone();
        let v = self.radio.view;
        let web = super::online::slot(v).is_some();
        let Some(l) = self.lib.cur(v) else {
            self.lib.rows.clear();
            self.lib.rows_key.clear();
            return;
        };
        let o = self.lib.open.last().filter(|_| !web);
        let key = format!("{}\t{v:?}\t{:?}\t{q}\t{:?}\t{}", l.rev, o.map(|o| (o.by, &o.id)), self.lib.sort, self.st.cfg.library_dirs.len() as u64 + (self.lib.web.rev << 16));
        if key == self.lib.rows_key {
            return;
        }
        let (mut lists, mut q) = (Vec::new(), q);
        if let Some(p) = self.lib.web.page(v) {
            // Lo que se acaba de buscar no se vuelve a filtrar.
            if p.q == q.trim() {
                q.clear();
            }
            let words: Vec<String> = lib::fold(&q).split_whitespace().map(str::to_string).collect();
            lists = p.lists.iter().filter(|l| { let n = lib::fold(&format!("{} {} {}", l.name, l.region, l.tags)); words.iter().all(|w| n.contains(w.as_str())) }).cloned().collect();
        }
        let mut songs = match o {
            None if by == By::Listed => l.list(By::Listed, "", &q),
            Some(o) => l.list(o.by, &o.id, &q),
            None if by == By::Songs => l.list(By::Songs, "", &q),
            // En la raíz de «Carpetas», con texto se busca en todas.
            None if by == By::Folders && !q.trim().is_empty() => l.list(By::Songs, "", &q),
            None => Vec::new(),
        };
        let (col, desc) = self.lib.sort;
        let s = |i: &u32| &l.songs[*i as usize];
        match col {
            1 => songs.sort_by_cached_key(|i| lib::fold(s(i).name())),
            2 => songs.sort_by_cached_key(|i| lib::fold(&s(i).artist)),
            3 => songs.sort_by_cached_key(|i| (lib::fold(&s(i).album), s(i).disc, s(i).track)),
            4 => songs.sort_by_key(|i| (s(i).dur * 10.0) as u32),
            _ => {}
        }
        if desc {
            songs.reverse();
        }
        let groups = match (o, by) {
            (None, By::Albums | By::Artists | By::Genres) => l.groups(by, &q),
            (None, By::Folders) if q.trim().is_empty() => l.folders(&self.st.cfg.library_dirs, ""),
            (Some(o), _) if o.by == By::Folders && q.trim().is_empty() => l.folders(&self.st.cfg.library_dirs, &o.id),
            _ => Vec::new(),
        };
        // Las emisoras, detrás de las canciones; las listas, delante.
        let (radios, lists): (Vec<Station>, Vec<Station>) = lists.into_iter().partition(is_radio);
        self.lib.rows = lists.into_iter().map(LRow::List).chain(groups.into_iter().map(LRow::Group)).chain(songs.into_iter().map(LRow::Song)).chain(radios.into_iter().map(LRow::List)).collect();
        self.lib.rows_key = key;
    }

    fn lib_row_id(&self, i: usize) -> Option<String> {
        let l = self.lib.cur(self.radio.view)?;
        Some(match self.lib.rows.get(i)? {
            LRow::Group(g) => gid(g),
            LRow::List(s) => s.url.clone(),
            LRow::Song(i) => l.songs.get(*i as usize)?.path.to_string(),
        })
    }

    /// Filas elegidas: las marcadas o, si no hay, la seleccionada.
    fn lib_chosen(&self) -> Vec<usize> {
        let r = &self.radio;
        let Some(l) = self.lib.cur(self.radio.view) else { return Vec::new() };
        if r.marked.is_empty() && r.sel.is_none() {
            return Vec::new();
        }
        let on = |id: &str| if r.marked.is_empty() { r.sel.as_deref() == Some(id) } else { r.marked.contains(id) };
        let hit = |row: &LRow| match row {
            LRow::Group(g) => on(&gid(g)),
            LRow::List(s) => on(&s.url),
            LRow::Song(i) => l.songs.get(*i as usize).is_some_and(|s| on(&s.path)),
        };
        self.lib.rows.iter().enumerate().filter(|(_, r)| hit(r)).map(|(i, _)| i).collect()
    }

    /// Canciones de unas filas (las de un álbum, artista, género o carpeta, todas).
    fn lib_songs(&self, rows: &[usize]) -> Vec<u32> {
        let Some(l) = self.lib.cur(self.radio.view) else { return Vec::new() };
        let by = self.lib.open.last().map_or(self.lib_by(), |o| o.by);
        let mut seen = std::collections::HashSet::new();
        rows.iter()
            .filter_map(|&i| self.lib.rows.get(i))
            .flat_map(|r| match r {
                LRow::Song(i) => vec![*i],
                LRow::List(_) => Vec::new(),
                LRow::Group(g) if by == By::Folders => l.under(&g.id),
                LRow::Group(g) => l.list(by, &g.id, ""),
            })
            .filter(|i| seen.insert(*i))
            .collect()
    }

    fn lib_paths(&self, rows: &[usize]) -> Vec<PathBuf> {
        let Some(l) = self.lib.cur(self.radio.view) else { return Vec::new() };
        let lists = rows.iter().filter_map(|&i| match self.lib.rows.get(i) {
            Some(LRow::List(s)) => Some(PathBuf::from(&s.url)),
            _ => None,
        });
        lists.chain(self.lib_songs(rows).into_iter().map(|i| PathBuf::from(&*l.songs[i as usize].path))).collect()
    }

    /// Álbumes elegidos, enteros aunque solo se haya marcado una canción: (nombre, álbum, artista,
    /// ficheros). En «Carpetas», y para lo que no tiene álbum, el conjunto es la carpeta. Sin nada
    /// elegido, el álbum o la carpeta abiertos.
    pub(super) fn lib_albums_chosen(&self) -> Vec<(String, String, String, Vec<crate::album::File>)> {
        let Some(l) = self.lib.lib.as_ref().filter(|_| matches!(self.radio.view, View::Library(_))) else { return Vec::new() };
        let mut rows = self.lib_chosen();
        let open = self.lib.open.last().map(|o| o.by);
        if rows.is_empty() && matches!(open, Some(By::Albums | By::Folders)) {
            rows = (0..self.lib.rows.len()).collect();
        }
        let by_dir = open.unwrap_or(self.lib_by()) == By::Folders;
        let ok = |s: &Song| !s.away && !kinamp_core::is_url(Path::new(&*s.path));
        let home = |s: &Song| super::album_tag::disc_home(s.dir()).to_string();
        let key = |i: u32| {
            let s = &l.songs[i as usize];
            if by_dir || s.album.is_empty() { format!("/{}", home(s)) } else { format!("a{}", l.album(i).id) }
        };
        let mut keys: Vec<String> = Vec::new();
        let mut sets: HashMap<String, Vec<u32>> = HashMap::new();
        for i in self.lib_songs(&rows) {
            let k = key(i);
            if ok(&l.songs[i as usize]) && !sets.contains_key(&k) {
                sets.insert(k.clone(), Vec::new());
                keys.push(k);
            }
        }
        if keys.is_empty() {
            return Vec::new();
        }
        for i in 0..l.songs.len() as u32 {
            if ok(&l.songs[i as usize])
                && let Some(v) = sets.get_mut(&key(i))
            {
                v.push(i);
            }
        }
        // Lo que dice más de la mitad de las canciones del conjunto.
        let common = |v: &[u32], f: &dyn Fn(&Song) -> String| {
            let mut n: HashMap<String, usize> = HashMap::new();
            v.iter().for_each(|i| *n.entry(f(&l.songs[*i as usize])).or_default() += 1);
            n.into_iter().filter(|(s, c)| !s.is_empty() && *c * 2 > v.len()).max_by_key(|x| x.1).map(|x| x.0).unwrap_or_default()
        };
        keys.iter()
            .map(|k| {
                let mut v = sets.remove(k).unwrap_or_default();
                v.sort_by_key(|i| {
                    let s = &l.songs[*i as usize];
                    (s.disc, s.track, s.path.clone())
                });
                let dir = home(&l.songs[v[0] as usize]);
                let artist = Some(common(&v, &|s| s.album_artist.to_string())).filter(|a| !a.is_empty()).unwrap_or_else(|| common(&v, &|s| s.artist.to_string()));
                let (album, artist) = crate::album::guess(&common(&v, &|s| s.album.to_string()), &artist, &dir);
                let files = v.iter().map(|i| {
                    let s = &l.songs[*i as usize];
                    crate::album::File::new(Path::new(&*s.path), &s.title, s.disc as u32, s.track as u32, s.dur as f64)
                });
                (if by_dir { lib::file_name(&dir).to_string() } else { album.clone() }, album, artist, files.collect())
            })
            .collect()
    }

    fn lib_clear_sel(&mut self) {
        self.radio.sel = None;
        self.radio.marked.clear();
    }

    fn lib_open(&mut self, by: By, id: String, name: String) {
        let q = self.radio.fields[0].text.clone();
        self.lib.open.push(Open { by, id, name, q, scroll: self.radio.scroll });
        self.radio.fields[0].set("");
        self.radio.scroll = 0;
        self.lib.sort = (0, false);
        self.lib_clear_sel();
    }

    /// Lista o emisora elegida.
    pub(super) fn lib_station(&self) -> Option<Station> {
        match self.lib.rows.get(*self.lib_chosen().first()?)? {
            LRow::List(s) => Some(s.clone()),
            _ => None,
        }
    }

    /// Listas y emisoras de la fila `i` (o las marcadas): lo que se puede llevar a favoritos.
    pub(super) fn lib_drag(&self, i: usize) -> Vec<Station> {
        let id = self.lib_row_id(i);
        let on = id.as_ref().is_some_and(|id| self.radio.marked.contains(id));
        let rows = if on { self.lib_chosen() } else { vec![i] };
        rows.into_iter().filter_map(|i| if let Some(LRow::List(s)) = self.lib.rows.get(i) { Some(s.clone()) } else { None }).collect()
    }

    /// Canción de la ficha lateral: la elegida (no un álbum ni una lista).
    fn lib_side_song(&self) -> Option<PathBuf> {
        if !is_table(self.radio.view) {
            return None;
        }
        match self.lib_chosen()[..] {
            [i] if matches!(self.lib.rows[i], LRow::Song(_)) => self.lib_row_id(i).map(PathBuf::from),
            _ => None,
        }
    }

    /// Ficha lateral de RadioCast al día: la canción elegida o, si no, lo que suena.
    pub(super) fn lib_side_tick(&mut self) {
        if self.side_rect.w == 0 || (self.win(Kind::Radio).is_none() && !cfg!(test)) {
            return;
        }
        let on = self.st.status.path.clone();
        let want = self.lib_side_song().filter(|p| on.as_ref() != Some(p));
        if let Some(p) = &want
            && self.lib.asked.as_ref() != Some(p)
        {
            self.lib.asked = Some(p.clone());
            if !self.st.info.cache.contains_key(p) {
                self.st.info.request(p.clone());
            }
        }
        self.info_in_side(|s| {
            if s.info.pin.as_ref().map(|p| &p.0) != want.as_ref() {
                s.info.pin = want.map(|p| (p, on));
            }
            s.info_tick();
        });
    }

    pub(super) fn lib_side_waiting(&mut self) -> bool {
        self.side_rect.w > 0 && self.info_in_side(|s| s.info_waiting())
    }

    /// Va al álbum o al artista de una canción, desde su apartado.
    fn lib_go(&mut self, by: By) {
        let Some(&i) = self.lib_songs(&self.lib_chosen()).first() else { return };
        let Some(l) = &self.lib.lib else { return };
        let (id, name) = match by {
            By::Albums => (l.album(i).id.clone(), group_name(by, l.album(i))),
            _ => {
                let Some(g) = l.groups(By::Artists, "").into_iter().find(|g| l.list(By::Artists, &g.id, "").contains(&i)) else { return };
                (g.id.clone(), group_name(by, &g))
            }
        };
        self.radio.view = View::Library(by);
        self.lib.reset();
        self.radio.fields[0].set("");
        self.radio.scroll = 0;
        self.lib_open(by, id, name);
    }

    pub(super) fn lib_hit(&mut self, h: LHit) {
        match h {
            LHit::AddDir => {
                if let Some(d) = rfd::FileDialog::new().set_title(tr("Carpeta de música para la biblioteca")).pick_folder() {
                    let Some(d) = d.to_str() else {
                        self.st.msg(tr("NO SE PUEDE USAR ESA CARPETA"));
                        return;
                    };
                    if lib::add_root(&mut self.st.cfg.library_dirs, d) {
                        self.st.dirty_cfg = true;
                        self.lib_scan();
                    } else {
                        self.radio.info = tr("Esa carpeta ya está en la biblioteca").into();
                    }
                    if self.win(Kind::Radio).is_some() && !matches!(self.radio.view, View::Library(_)) {
                        self.radio_view(View::Library(By::Albums));
                    }
                }
            }
            LHit::RemoveDir(d) => {
                self.st.cfg.library_dirs.retain(|r| *r != d);
                self.st.dirty_cfg = true;
                // Con la última fuera, la revisión deja el índice vacío.
                self.lib_scan();
                self.lib.open.clear();
                self.lib_clear_sel();
            }
            LHit::Rescan => self.lib_scan(),
            LHit::Row(i) => self.lib_click(i),
            LHit::Back if super::online::slot(self.radio.view).is_some() => self.web_back(self.radio.view),
            LHit::Search => self.web_search(self.radio.view),
            LHit::Home => self.web_home(self.radio.view),
            LHit::Everywhere => {
                let q = self.radio.fields[0].text.clone();
                self.radio_view(View::Everything);
                self.radio.fields[0].set(&q);
                self.web_search(View::Everything);
            }
            LHit::Fav => {
                if let Some(s) = self.lib_station() {
                    self.radio.toggle_fav(&s);
                }
            }
            LHit::Web => {
                if let Some(p) = self.lib_paths(&self.lib_chosen()).first().and_then(|p| p.to_str()).filter(|p| p.starts_with("http")) {
                    super::info_card::open_web(p);
                }
            }
            LHit::Back => {
                if let Some(o) = self.lib.open.pop() {
                    self.radio.fields[0].set(&o.q);
                    self.radio.scroll = o.scroll;
                    self.lib.sort = (0, false);
                    self.lib_clear_sel();
                    // Queda elegido lo que se ha cerrado.
                    self.radio.sel = Some(format!("\u{1}{}", o.id));
                }
            }
            LHit::Grid(on) => {
                if self.st.cfg.library_covers != on {
                    self.st.cfg.library_covers = on;
                    self.st.dirty_cfg = true;
                    self.radio.scroll = 0;
                }
            }
            LHit::Play => {
                let rows = self.lib_chosen();
                let single = matches!(rows[..], [i] if matches!(self.lib.rows[i], LRow::Song(_)));
                let mut p = self.lib_paths(&rows);
                if let [i] = rows[..]
                    && let LRow::List(s) = &self.lib.rows[i]
                    && is_radio(s)
                {
                    self.st.play_stream(p.remove(0));
                    self.mark(Kind::Main);
                    self.mark(Kind::Pl);
                    return;
                }
                // SoundCloud no suena en Kinamp: se abre en su web.
                let sc = |p: &PathBuf| super::radio::soundcloud(&p.to_string_lossy()).is_some();
                if p.iter().all(sc) {
                    return self.lib_hit(LHit::Web);
                }
                p.retain(|p| !sc(p));
                if p.is_empty() {
                    return;
                }
                // Una canción se añade y suena; un álbum o una selección, como «Abrir».
                if single { self.st.open_batch(p) } else { self.st.replace_paths(p) }
                self.mark(Kind::Main);
                self.mark(Kind::Pl);
            }
            LHit::Add | LHit::AddAll => {
                let rows = if h == LHit::Add { self.lib_chosen() } else { (0..self.lib.rows.len()).collect() };
                let p = self.lib_paths(&rows);
                if !p.is_empty() {
                    let n = self.st.add_paths(p);
                    self.radio.info = trf!("{} añadidas a la lista", songs_label(n));
                    self.mark(Kind::Pl);
                }
            }
            LHit::Col(c) => {
                let (cur, desc) = self.lib.sort;
                self.lib.sort = if cur != c { (c, false) } else if !desc { (c, true) } else { (0, false) };
            }
            LHit::Info => {
                let Some(p) = self.lib_paths(&self.lib_chosen()).into_iter().next() else { return };
                if !self.st.info.cache.contains_key(&p) {
                    self.st.info.request(p.clone());
                }
                let on = self.st.status.path.clone();
                self.info.pin = (on.as_ref() != Some(&p)).then_some((p, on));
                if self.win(Kind::Info).is_none() {
                    self.toggle_info();
                }
            }
            LHit::Tags => {
                let p = self.lib_paths(&self.lib_chosen());
                if !p.is_empty() {
                    self.open_tags_paths(p);
                }
            }
            LHit::Album(h) => self.tagger_hit(h),
            LHit::Copy => {
                let v: Vec<String> = self.lib_paths(&self.lib_chosen()).iter().map(|p| p.display().to_string()).collect();
                if !v.is_empty() {
                    self.radio.info = match crate::clip::set_text(&v.join("\n")) {
                        Err(e) => trf!("No se pudo copiar: {}", e),
                        Ok(()) if v.len() == 1 => trf!("Ruta copiada: {}", v[0]),
                        Ok(()) => trf!("{} rutas copiadas (una por línea)", v.len()),
                    };
                }
            }
            LHit::Reveal => {
                if let Some(d) = self.lib_paths(&self.lib_chosen()).first().and_then(|p| p.parent()) {
                    super::open_path(d);
                }
            }
            LHit::GoAlbum => self.lib_go(By::Albums),
            LHit::GoArtist => self.lib_go(By::Artists),
        }
        self.lib_mark();
    }

    fn lib_click(&mut self, i: usize) {
        let Some(id) = self.lib_row_id(i) else { return };
        let now = Instant::now();
        let dbl = self.lib.last_click.as_ref().is_some_and(|(u, t)| *u == id && now.duration_since(*t).as_millis() < 400);
        self.lib.last_click = if dbl { None } else { Some((id.clone(), now)) };
        let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
        if ctrl {
            // Empezar a marcar incluye lo que ya estaba elegido.
            if self.radio.marked.is_empty()
                && let Some(s) = self.radio.sel.clone()
                && s != id
            {
                self.radio.marked.insert(s);
            }
            if !self.radio.marked.remove(&id) {
                self.radio.marked.insert(id.clone());
            }
        } else if shift {
            let from = (0..self.lib.rows.len()).find(|&j| self.lib_row_id(j) == self.radio.sel).unwrap_or(i);
            self.radio.marked = (from.min(i)..=from.max(i)).filter_map(|j| self.lib_row_id(j)).collect();
            return;
        } else {
            self.radio.marked.clear();
        }
        self.radio.sel = Some(id);
        self.radio.info.clear();
        if !dbl || ctrl {
            return;
        }
        match &self.lib.rows[i] {
            LRow::Song(_) => self.lib_hit(LHit::Play),
            LRow::List(s) if is_radio(s) => self.lib_hit(LHit::Play),
            LRow::List(s) => {
                let s = s.clone();
                self.web_open(self.radio.view, &s);
            }
            LRow::Group(g) => {
                let by = self.lib.open.last().map_or(self.lib_by(), |o| o.by);
                let (id, name) = (g.id.clone(), group_name(by, g));
                self.lib_open(by, id, name);
            }
        }
    }

    /// Teclas de la biblioteca: Intro abre o reproduce, Retroceso vuelve, Ctrl+A marca todo.
    pub(super) fn lib_key(&mut self, key: &winit::keyboard::Key, ctrl: bool) -> bool {
        use winit::keyboard::{Key, NamedKey};
        if !is_table(self.radio.view) {
            return false;
        }
        if self.tagger_open() {
            if *key != Key::Named(NamedKey::Backspace) {
                return false;
            }
            self.tagger_hit(super::album_tag::AHit::Close);
            self.mark(Kind::Radio);
            return true;
        }
        match key {
            Key::Named(NamedKey::Enter) => {
                if let [i] = self.lib_chosen()[..]
                    && matches!(self.lib.rows[i], LRow::Group(_) | LRow::List(_))
                {
                    self.lib.last_click = self.lib_row_id(i).map(|id| (id, Instant::now()));
                    self.lib_click(i);
                } else {
                    self.lib_hit(LHit::Play);
                }
            }
            Key::Named(NamedKey::Backspace) if self.lib_can_back() => self.lib_hit(LHit::Back),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => self.radio.marked = (0..self.lib.rows.len()).filter_map(|j| self.lib_row_id(j)).collect(),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("c") => self.lib_hit(LHit::Copy),
            _ => return false,
        }
        self.mark(Kind::Radio);
        true
    }

    /// Menú contextual de una fila (`None`: del apartado «Biblioteca»).
    pub(super) fn lib_menu(&mut self, row: Option<usize>) {
        let a = |h| Action::RadioAct(RAct::Lib(h));
        let mut v = Vec::new();
        if let Some(i) = row {
            let Some(id) = self.lib_row_id(i) else { return };
            if !self.radio.marked.contains(&id) {
                self.radio.marked.clear();
                self.radio.sel = Some(id);
            }
            let chosen = self.lib_chosen();
            let n = self.lib_songs(&chosen).len();
            let by = self.lib.open.last().map_or(self.lib_by(), |o| o.by);
            let one = matches!(chosen[..], [i] if matches!(self.lib.rows[i], LRow::Song(_)));
            let p = self.lib_paths(&chosen);
            let sc = !p.is_empty() && p.iter().all(|p| super::radio::soundcloud(&p.to_string_lossy()).is_some());
            let local = p.iter().all(|p| !kinamp_core::is_url(p));
            let list = match (&chosen[..], &self.lib.rows[..]) {
                ([i], rows) => if let LRow::List(s) = &rows[*i] { Some(s.clone()) } else { None },
                _ => None,
            };
            v.push(MenuItem::header(&match (&chosen[..], self.lib.cur(self.radio.view)) {
                ([i], Some(l)) => match &self.lib.rows[*i] {
                    LRow::Group(g) => group_name(by, g),
                    LRow::Song(s) => l.songs[*s as usize].name().to_string(),
                    LRow::List(s) => s.name.clone(),
                },
                _ => songs_label(n),
            }));
            if !p.is_empty() {
                v.push(MenuItem::new(if sc { tr("Abrir en su web") } else { tr("Reproducir") }, a(LHit::Play)));
                v.push(MenuItem::new(tr("Añadir a lista"), a(LHit::Add)));
                if let Some(s) = &list {
                    v.push(MenuItem::new(if self.radio.store.is_fav(&s.url) { tr("Quitar de favoritos") } else { tr("Añadir a favoritos") }, a(LHit::Fav)));
                }
                v.push(MenuItem::sep());
                if one {
                    v.push(MenuItem::new(tr("Ver en la ventana Info"), a(LHit::Info)));
                }
                if local {
                    v.push(MenuItem::new(tr("Editar etiquetas…"), a(LHit::Tags)));
                    if matches!(self.radio.view, View::Library(_)) {
                        v.push(MenuItem::new(tr("Etiquetar álbum entero"), a(LHit::Album(super::album_tag::AHit::Start))));
                    }
                    if one && matches!(self.radio.view, View::Library(_)) {
                        v.push(MenuItem::sep());
                        v.push(MenuItem::new(tr("Ir al álbum"), a(LHit::GoAlbum)));
                        v.push(MenuItem::new(tr("Ir al artista"), a(LHit::GoArtist)));
                    }
                    v.push(MenuItem::sep());
                    v.push(MenuItem::new(tr("Abrir su carpeta"), a(LHit::Reveal)));
                    v.push(MenuItem::new(tr("Copiar ruta\tCtrl+C"), a(LHit::Copy)));
                } else {
                    v.push(MenuItem::new(tr("Copiar URL\tCtrl+C"), a(LHit::Copy)));
                }
            }
            if let ([i], By::Folders, true) = (&chosen[..], by, self.lib.open.is_empty())
                && let LRow::Group(g) = &self.lib.rows[*i]
            {
                v.push(MenuItem::sep());
                v.push(MenuItem::new(tr("Quitar de la biblioteca (no borra nada)"), a(LHit::RemoveDir(g.id.clone()))));
            }
        } else {
            v.push(MenuItem::header(tr("Biblioteca")));
            v.push(MenuItem::new(tr("Añadir carpeta…"), a(LHit::AddDir)));
            if !self.st.cfg.library_dirs.is_empty() {
                v.push(MenuItem::new(tr("Buscar cambios en las carpetas"), a(LHit::Rescan)));
            }
            if crate::album::can_undo() {
                v.push(MenuItem::new(tr("Deshacer el último etiquetado de álbumes"), a(LHit::Album(super::album_tag::AHit::Undo))));
            }
            v.push(MenuItem::new(tr("Carpetas de la biblioteca…"), Action::Prefs(10)));
        }
        self.open_menu(v);
        self.mark(Kind::Radio);
    }

    // ------------------------------------------------------------ dibujo

    /// Portada de la canción `i` en `r`; si no tiene, una dibujada (siempre la misma).
    fn lib_cover(&mut self, cv: &mut Canvas, i: u32, r: Rect, z: f32, want: &mut Vec<Want>) {
        let px = r.scale(z);
        let Some(l) = self.lib.cur(self.radio.view).filter(|l| (i as usize) < l.songs.len()) else { return };
        let (from, key) = l.cover_of(i);
        let key = (key, px.w.min(px.h).max(1) as u32);
        let s = &l.songs[from as usize];
        if let Some(t) = self.lib.thumbs.get(&key) {
            let (w, h) = (t.0.w as i32, t.0.h as i32);
            cv.blit(&t.0, Rect::new(0, 0, w, h), px.x + (px.w - w) / 2, px.y + (px.h - h) / 2, 255);
        } else {
            want.push(Want { key, song: PathBuf::from(&*s.path), ask: Ask { title: s.name().into(), artist: if s.artist.is_empty() { s.album_artist.to_string() } else { s.artist.to_string() }, album: s.album.to_string(), ..Default::default() } });
            let l = self.look();
            cv.fill(px, l.head);
            self.ico(cv, Ico::Note, r.shrink(r.w * 3 / 10), z, l.faint);
        }
        let frame = self.lib.frame;
        if let Some(t) = self.lib.thumbs.get_mut(&key) {
            t.1 = frame;
        }
    }

    /// Pide las miniaturas que faltan a la vista (las de antes que ya no se ven se olvidan).
    fn lib_thumbs(&mut self, want: Vec<Want>) {
        let used = self.lib.thumbs.values().filter(|t| t.1 == self.lib.frame).count();
        if self.lib.thumbs.len() > used + SPARE {
            let mut old: Vec<(u64, (u64, u32))> = self.lib.thumbs.iter().map(|(k, t)| (t.1, *k)).collect();
            old.sort_unstable();
            for (_, k) in old.iter().take(self.lib.thumbs.len() - used - SPARE) {
                self.lib.thumbs.remove(k);
            }
        }
        let tx = self.lib.chan.get_or_insert_with(channel).0.clone();
        let q = self.lib.want.clone();
        let mut g = q.lock().unwrap();
        let idle = !g.1;
        // Se atienden por el final: primero las de arriba.
        g.0 = want;
        g.0.reverse();
        if g.0.is_empty() || !idle {
            return;
        }
        g.1 = true;
        drop(g);
        let wake = self.st.wake.clone();
        let _ = std::thread::Builder::new().name("kinamp-covers".into()).spawn(move || {
            loop {
                let w = {
                    let mut g = q.lock().unwrap();
                    match g.0.pop() {
                        Some(w) => w,
                        None => {
                            g.1 = false;
                            return;
                        }
                    }
                };
                // Un fichero con una portada dañada no debe dejar sin miniaturas al resto.
                let i = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load_thumb(&w))).unwrap_or(None);
                if tx.send((w.key, i)).is_err() {
                    q.lock().unwrap().1 = false;
                    return;
                }
                if let Ok(w) = wake.lock() {
                    w();
                }
            }
        });
    }

    /// Portada de la ficha lateral cuando la canción no trae: la misma que se ve en la lista.
    pub(super) fn lib_side_art(&mut self, px: u32) -> Option<Arc<Img>> {
        let k = (self.lib.side_key?, px);
        let f = self.lib.frame;
        let t = self.lib.thumbs.entry(k).or_insert_with(|| (Arc::new(super::look::art(k.0, px)), f, false));
        t.1 = f;
        Some(t.0.clone())
    }

    /// Progreso de la lectura, al pie de la columna izquierda.
    pub(super) fn draw_lib_progress(&mut self, cv: &mut Canvas, r: Rect, z: f32) {
        let l = self.look();
        let (i, n) = self.lib.progress;
        let t = if n == 0 { if i == 0 { tr("Mirando las carpetas…").to_string() } else { trf!("{} encontradas…", songs_label(i)) } } else { trf!("Leyendo {} de {}", i, n) };
        self.txt(cv, &t, Rect::new(r.x + 10, r.y, r.w - 20, 20), z, l.dim, 12.0);
        let b = Rect::new(r.x + 10, r.y + 23, r.w - 20, 5);
        cv.round_rect(b.scale(z), 2.5 * z, l.head, l.head);
        if n > 0 {
            cv.round_rect(Rect::new(b.x, b.y, ((b.w as i64 * i as i64 / n as i64) as i32).max(5), b.h).scale(z), 2.5 * z, l.acc, l.acc);
        }
    }

    fn lib_can_back(&self) -> bool {
        match self.radio.view {
            View::Library(_) => !self.lib.open.is_empty(),
            v => self.lib.web.can_back(v),
        }
    }

    /// Ancho de la ficha lateral, si cabe en un panel derecho de `full` (0 = no cabe).
    pub(super) fn side_w(&self, full: i32) -> i32 {
        if full >= CARD_MIN { CARD_W.max(full * 27 / 100).min(360) } else { 0 }
    }

    /// Ficha lateral con lo que suena o la canción elegida (la de la ventana Info).
    pub(super) fn draw_side_panel(&mut self, cv: &mut Canvas, r: Rect, z: f32, hint: &str) {
        let l = self.look();
        self.panel(cv, r, z);
        let q = r.shrink(1);
        if self.lib_side_song().is_none() && self.st.status.path.is_none() {
            self.side_rect = Rect::new(0, 0, 0, 0);
            let mut y = r.y + r.h / 2 - 60;
            self.ico(cv, Ico::Note, Rect::new(r.x + r.w / 2 - 20, y, 40, 40), z, l.faint);
            y += 54;
            for t in self.wrap_lines(hint, r.w - 36, SUB) {
                self.txt_c(cv, &t, Rect::new(r.x + 10, y, r.w - 20, 18), z, l.dim, SUB);
                y += 18;
            }
            return;
        }
        self.lib.side_key = match self.lib_side_song().and_then(|_| self.lib_chosen().first().copied()).and_then(|i| self.lib.rows.get(i)) {
            Some(LRow::Song(s)) => self.lib.cur(self.radio.view).map(|l| l.cover_of(*s).1),
            _ => None,
        };
        let k = super::info_card::SIDE_K;
        self.side_rect = Rect::new((q.x as f32 / k).ceil() as i32, (q.y as f32 / k).ceil() as i32, (q.w as f32 / k) as i32, (q.h as f32 / k) as i32);
        self.info_in_side(|s| s.draw_side(cv, z * k));
    }

    /// Panel derecho de RadioCast en la biblioteca, los servicios y «Buscar en todo».
    pub(super) fn draw_library(&mut self, cv: &mut Canvas, c: Rect, x0: i32, z: f32, tips: &mut Vec<(Rect, &'static str)>) {
        let l = self.look();
        let k = Kind::Radio;
        let h = |h| Hit::Lib(h);
        let v = self.radio.view;
        let web = super::online::slot(v);
        if self.tagger_open() {
            return self.draw_tagger(cv, c, x0, z, tips);
        }
        self.lib.frame += 1;
        let by = self.lib_by();
        let full = c.x + c.w - 6 - x0;
        let card = self.side_w(full);
        let rw = if card > 0 { full - card - 7 } else { full };
        self.radio.list_area = None;
        // Sin carpetas: solo el botón para añadir la primera.
        if web.is_none() && self.st.cfg.library_dirs.is_empty() {
            self.radio.bars[0] = None;
            let area = Rect::new(x0, c.y + 6, full, c.h - 12);
            self.panel(cv, area, z);
            let mut y = area.y + area.h / 2 - 130;
            // Unas portadas de muestra.
            for (i, s) in [40u64, 7, 23, 91, 58].into_iter().enumerate() {
                let side = [56, 68, 80, 68, 56][i];
                let px = Rect::new(area.x + area.w / 2 - 215 + i as i32 * 86 + (86 - side) / 2, y + (80 - side) / 2, side, side).scale(z);
                cv.blit(&super::look::art(s * 7919, px.w as u32), Rect::new(0, 0, px.w, px.w), px.x, px.y, if i == 2 { 255 } else { 170 });
            }
            y += 98;
            let t = tr("Su música, en un solo sitio");
            let w = self.text_w(t, z, 21.0);
            self.bold(cv, t, Rect::new(area.x + (area.w - w) / 2, y, w + 4, 30), z, l.fg, 21.0);
            y += 38;
            let d = tr("Elija la carpeta donde tiene la música. Kinamp lee los títulos, artistas, álbumes y portadas que ya llevan los ficheros. No los modifica ni usa Internet, y la música sigue sonando mientras tanto.");
            for s in self.wrap_lines(d, (area.w - 40).min(480), TXT) {
                self.txt_c(cv, &s, Rect::new(area.x, y, area.w, 20), z, l.dim, TXT);
                y += 20;
            }
            let t = tr("Añadir carpeta de música…");
            let bw = self.btn_w(t) + 50;
            self.btn(cv, k, Rect::new(area.x + (area.w - bw) / 2, y + 16, bw, 34), t, Some(Ico::Plus), z, Btn::On, h(LHit::AddDir));
            return;
        }
        // Reabierta desde la bandeja.
        if web.is_none() && self.lib.lib.is_none() {
            self.lib_enter();
        }
        self.lib_rows();
        let mut want = Vec::new();
        let grid = self.lib_grid();
        // Campo de búsqueda y, a su derecha, qué hacer con lo escrito.
        let mut y = c.y + 6;
        let f0 = self.radio.fields[0].clone();
        let typed = !f0.text.trim().is_empty();
        let can = self.lib_can_grid();
        let go = if typed { Btn::Normal } else { Btn::Off };
        let mut right: Vec<(String, Option<Ico>, Btn, LHit, &'static str)> = Vec::new();
        match web {
            None => {
                let on = |b: bool| if !can { Btn::Off } else if grid == b { Btn::On } else { Btn::Normal };
                right.push((tr("Buscar en todo").into(), Some(Ico::Find), go, LHit::Everywhere, tr("Busca lo escrito en su música, Spotify, SoundCloud y la radio")));
                right.push((String::new(), Some(Ico::Rows), on(false), LHit::Grid(false), tr("Lista en filas")));
                right.push((String::new(), Some(Ico::Grid), on(true), LHit::Grid(true), tr("Cuadrícula de portadas (álbumes, artistas y géneros)")));
            }
            Some(i) => {
                let (t, tip) = [
                    (tr("Buscar en Spotify"), tr("Busca canciones en el catálogo de Spotify (Intro)")),
                    (tr("Buscar en SoundCloud"), tr("Busca temas, listas y álbumes en SoundCloud (Intro)")),
                    (tr("Buscar"), tr("Busca en su música, Spotify, SoundCloud y la radio (Intro)")),
                ][i];
                right.push((t.into(), Some(Ico::Find), go, LHit::Search, tip));
                if i < 2 {
                    right.push((tr("Mis listas").into(), Some(Ico::Reload), Btn::Normal, LHit::Home, tr("Vuelve a pedir sus listas al servicio")));
                }
            }
        }
        let mut wr = 0;
        for b in &right {
            wr += GAP + if b.0.is_empty() { 34 } else { self.btn_w(&b.0) + 19 };
        }
        let field = Rect::new(x0, y, rw - wr, BTN_H);
        let ph = match web {
            None => tr("Buscar en la biblioteca: título, artista, álbum, género…"),
            Some(2) => tr("Canción, artista, álbum o emisora…"),
            Some(_) => tr("Filtrar lo que se ve, o buscar en el servicio…"),
        };
        self.gen_field(cv, k, field, 0, &f0, ph, z);
        tips.push((field, tr("Todas las palabras, en cualquier orden y sin importar las tildes")));
        let mut x = field.x + field.w + GAP;
        for (t, i, b, a, tip) in right {
            let w = if t.is_empty() { 34 } else { self.btn_w(&t) + 19 };
            let r = Rect::new(x, y, w, BTN_H);
            self.btn(cv, k, r, &t, i, z, b, h(a));
            tips.push((r, tip));
            x += w + GAP;
        }
        y += BTN_H + 7;
        // Dónde se está.
        let part = match v {
            View::Spotify => "Spotify",
            View::SoundCloud => "SoundCloud",
            View::Everything => tr("Buscar en todo"),
            _ => PARTS.iter().find(|p| p.0 == by).map_or("", |p| tr(p.1)),
        };
        let trail: Vec<String> = if web.is_some() { self.lib.web.trail(v) } else { self.lib.open.iter().map(|o| o.name.clone()).collect() };
        let mut tx = x0 + 2;
        if self.lib_can_back() {
            let t = tr("Volver");
            let w = self.btn_w(t) + 19;
            let r = Rect::new(x0, y, w, BTN_H);
            self.btn(cv, k, r, t, Some(Ico::Back), z, Btn::Normal, h(LHit::Back));
            tips.push((r, tr("Vuelve a la lista anterior (Retroceso)")));
            tx += w + 10;
        }
        let end = x0 + rw;
        for (i, s) in std::iter::once(part.to_string()).chain(trail.iter().cloned()).enumerate() {
            if i > 0 {
                self.ico(cv, Ico::Next, Rect::new(tx + 2, y + 8, 11, 11), z, l.win_fg);
                tx += 18;
            }
            let r = Rect::new(tx, y, (end - tx).max(0), BTN_H);
            tx += 4 + if i == trail.len() { self.bold(cv, &s, r, z, l.win_fg, 16.0) } else { self.txt(cv, &s, r, z, with_alpha(l.win_fg, 190), 14.5) };
        }
        y += BTN_H + 5;
        // Pie: primero, para saber cuánto queda para la lista.
        let chosen = self.lib_chosen();
        let any = !chosen.is_empty();
        let paths = self.lib_paths(&chosen);
        let sc = any && paths.iter().all(|p| super::radio::soundcloud(&p.to_string_lossy()).is_some());
        let local = any && paths.iter().all(|p| !kinamp_core::is_url(p));
        let one = matches!(chosen[..], [i] if matches!(self.lib.rows[i], LRow::Song(_)));
        let waiting = self.lib.web.waiting(v);
        let info = if waiting {
            if web == Some(2) { tr("Buscando en los servicios…").to_string() } else { tr("Conectando… (la primera vez se abre el navegador para iniciar sesión)").to_string() }
        } else if self.radio.info.is_empty() || chosen.len() > 1 {
            let e = self.lib.web.page(v).map_or(String::new(), |p| p.err.clone());
            if e.is_empty() { self.lib_total(&chosen) } else { format!("{} · {e}", self.lib_total(&chosen)) }
        } else {
            self.radio.info.clone()
        };
        let mut b: Vec<FootBtn> = vec![
            if sc { (tr("Abrir en su web").into(), Some(Ico::Web), any, h(LHit::Play), tr("SoundCloud se escucha en su web")) } else { (tr("Reproducir").into(), Some(Ico::Play), any, h(LHit::Play), tr("Una canción: la añade y la reproduce. Un álbum, una carpeta o varias canciones: sustituyen a la lista de reproducción")) },
            (tr("Añadir a lista").into(), Some(Ico::Plus), any, h(LHit::Add), tr("Añade lo elegido al final de la lista de reproducción")),
            (tr("Añadir todo").into(), None, !self.lib.rows.is_empty(), h(LHit::AddAll), tr("Añade a la lista de reproducción todo lo que se ve aquí")),
        ];
        if card == 0 {
            b.push((tr("Ver ficha").into(), Some(Ico::Info), one, h(LHit::Info), tr("Abre la ventana Info con la canción elegida: datos, letra y artista, y los servicios en los que completarlos")));
        }
        b.push((tr("Editar etiquetas…").into(), Some(Ico::Pen), local, h(LHit::Tags), tr("Corrige los datos y la portada de lo elegido, a mano o con los servicios")));
        if web.is_none() {
            let on = any || matches!(self.lib.open.last(), Some(o) if matches!(o.by, By::Albums | By::Folders));
            b.push((tr("Etiquetar álbum").into(), Some(Ico::Genres), on, h(LHit::Album(super::album_tag::AHit::Start)), tr("Busca el disco entero en los servicios y pone los datos y la portada a todas sus canciones. Si todo casa, lo guarda solo; se puede deshacer")));
        }
        let grip = if card > 0 { 0 } else { super::genwin::GRIP };
        let bottom = self.foot(cv, k, Rect::new(x0, y, rw - grip, c.y + c.h - 6 - y), &info, b, z, tips);
        let frame = Rect::new(x0, y, rw, bottom - y);
        self.panel(cv, frame, z);
        let list = frame.shrink(1);
        self.radio.list_area = Some(list);
        let rows = std::mem::take(&mut self.lib.rows);
        let sel = self.radio.sel.clone();
        let mark_of = |app: &App, id: &str| if app.radio.marked.contains(id) || app.radio.marked.is_empty() && sel.as_deref() == Some(id) { 2 } else if sel.as_deref() == Some(id) { 1 } else { 0 };
        let (total, vis, top);
        if rows.is_empty() {
            (total, vis, top) = (0, 1, 0);
            let t = if waiting {
                tr("Un momento…")
            } else if web == Some(2) && !typed {
                tr("Escriba una canción, un artista o una emisora y pulse Intro")
            } else if self.lib.busy() && web.is_none() && self.lib.lib.as_ref().is_some_and(|l| l.songs.is_empty()) {
                tr("Leyendo la música… Irá apareciendo aquí.")
            } else if web.is_none() && !typed {
                tr("No hay música en estas carpetas")
            } else if web.is_some() && !typed {
                tr("Nada por aquí todavía")
            } else {
                tr("Nada coincide con la búsqueda")
            };
            let y = list.y + list.h / 2 - 40;
            self.ico(cv, if typed { Ico::Find } else { Ico::Note }, Rect::new(list.x + list.w / 2 - 18, y, 36, 36), z, l.faint);
            self.txt_c(cv, t, Rect::new(list.x + 10, y + 48, list.w - 20, 22), z, l.dim, 14.0);
        } else if grid {
            let cols = ((list.w - SB - 8) / CELL_W).max(1);
            let cw = (list.w - SB - 8) / cols;
            let side = cw - 16;
            let ch = side + CELL_TXT + 14;
            (total, vis, top) = (rows.len().div_ceil(cols as usize), (list.h / ch).max(1) as usize, 0);
            self.radio.scroll = self.radio.scroll.min(total.saturating_sub(vis));
            // Una línea más, cortada, si asoma.
            cv.set_clip(Some(list.scale(z)));
            let sc = self.radio.scroll;
            for (i, row) in rows.iter().enumerate().skip(sc * cols as usize).take((vis + 1) * cols as usize) {
                let LRow::Group(g) = row else { continue };
                let (cx, cy) = (list.x + 4 + (i as i32 % cols) * cw, list.y + 4 + (i as i32 / cols - sc as i32) * ch);
                let cell = Rect::new(cx + 1, cy + 1, cw - 2, ch - 2);
                let m = mark_of(self, &gid(g));
                let back = match m {
                    2 => l.sel,
                    1 => with_alpha(l.sel, 120),
                    _ if self.hovered(k, cell) => l.hover,
                    _ => 0,
                };
                if back != 0 {
                    cv.round_rect(cell.scale(z), 5.0 * z, back, back);
                }
                let (fg, dim) = if m == 2 { (l.sel_fg, with_alpha(l.sel_fg, 200)) } else { (l.fg, l.dim) };
                self.lib_cover(cv, g.first, Rect::new(cx + 8, cy + 8, side, side), z, &mut want);
                let name = group_name(by, g);
                self.txt(cv, &name, Rect::new(cx + 8, cy + side + 12, side, 18), z, fg, TXT);
                let sub = if by == By::Albums { artist_label(&g.artist).to_string() } else { songs_label(g.songs as usize) };
                self.txt(cv, &sub, Rect::new(cx + 8, cy + side + 30, side, 16), z, dim, 12.0);
                let over = (cell.y + cell.h - (list.y + list.h)).max(0);
                self.push_hit(k, Rect::new(cell.x, cell.y, cell.w, cell.h - over), h(LHit::Row(i)));
            }
            cv.set_clip(None);
        } else {
            let only_groups = matches!(rows.last(), Some(LRow::Group(_)));
            let lists = rows.iter().all(|r| matches!(r, LRow::List(_)));
            let in_album = web.is_none() && self.lib.open.last().is_some_and(|o| o.by == By::Albums);
            (total, vis, top) = (rows.len(), ((list.h - HEAD) / ROW).max(1) as usize, HEAD);
            self.radio.scroll = self.radio.scroll.min(total.saturating_sub(vis));
            let hdr = Rect::new(list.x, list.y, list.w, HEAD);
            self.table_head(cv, hdr, z);
            // Columnas: posición, ancho, título y orden (0 = no ordena).
            let num = if in_album { 28 } else { 0 };
            let x1 = list.x + 8 + num + THUMB + 9;
            let wdur = 54;
            let worig = if !only_groups && (web == Some(2) || list.w >= 560) { 84 } else { 0 };
            let room = list.x + list.w - SB - 6 - wdur - worig - x1;
            let cols: Vec<(i32, i32, &str, u8)> = if only_groups {
                let (wa, wn) = (room * 35 / 100, 84);
                let sub = match by {
                    By::Albums => tr("Artista"),
                    By::Folders => "",
                    _ => tr("Álbumes"),
                };
                vec![(x1, room - wa - wn, tr("Nombre"), 0), (x1 + room - wa - wn, wa, sub, 0), (x1 + room - wn, wn, tr("Canciones"), 0), (x1 + room, wdur, tr("Dur."), 0)]
            } else if lists {
                let (wt, wa) = (room * 50 / 100, room * 26 / 100);
                vec![(x1, wt, tr("Nombre"), 0), (x1 + wt, wa, tr("De"), 0), (x1 + wt + wa, room - wt - wa, tr("Contenido"), 0), (x1 + room, wdur, "", 0)]
            } else {
                let (wt, wa) = (room * 42 / 100, room * 29 / 100);
                vec![(x1, wt, tr("Título"), 1), (x1 + wt, wa, tr("Artista"), 2), (x1 + wt + wa, room - wt - wa, tr("Álbum"), 3), (x1 + room, wdur, tr("Dur."), 4)]
            };
            if num > 0 {
                self.txt_r(cv, "#", Rect::new(list.x + 2, hdr.y, 22, HEAD), z, l.dim, 12.0);
            }
            if worig > 0 {
                self.txt(cv, tr("Origen"), Rect::new(x1 + room + wdur + 8, hdr.y, worig - 8, HEAD), z, l.dim, 12.0);
            }
            for &(cx, cw, t, id) in &cols {
                let hr = Rect::new(cx - 4, hdr.y, cw, HEAD);
                let on = id > 0 && (self.lib.sort.0 == id || self.hovered(k, hr));
                let right = cw == wdur && cx == x1 + room;
                let c = if on { l.acc } else { l.dim };
                let tw = if right {
                    self.txt_r(cv, t, Rect::new(cx, hdr.y, cw - 10, HEAD), z, c, 12.0);
                    -14
                } else {
                    self.txt(cv, t, Rect::new(cx, hdr.y, cw - 14, HEAD), z, c, 12.0)
                };
                if id > 0 {
                    if self.lib.sort.0 == id {
                        tri(cv, (cx + tw + if right { 18 } else { 8 }) as f32 * z, (hdr.y + HEAD / 2) as f32 * z, 3.5 * z, !self.lib.sort.1, l.acc);
                    }
                    self.push_hit(k, hr, h(LHit::Col(id)));
                    tips.push((hr, tr("Ordena por esta columna; otro clic invierte el orden y un tercero vuelve al orden natural")));
                }
            }
            let sc = self.radio.scroll;
            let now = self.st.status.path.clone();
            for (i, row) in rows.iter().enumerate().skip(sc).take(vis) {
                let ry = list.y + top + (i - sc) as i32 * ROW;
                let rr = Rect::new(list.x, ry, list.w - if total > vis { SB } else { 0 }, ROW);
                // (id, portada, nombre, columnas 2 y 3, duración, atenuada, pista, origen)
                let (id, first, name, a, b, d, away, n, from) = match row {
                    LRow::Group(g) => {
                        let a = match by {
                            By::Albums if g.year > 0 => format!("{} · {}", artist_label(&g.artist), g.year),
                            By::Albums => artist_label(&g.artist).to_string(),
                            By::Folders => String::new(),
                            _ => g.albums.to_string(),
                        };
                        let name = if by == By::Folders { g.name.clone() } else { group_name(by, g) };
                        (gid(g), g.first, name, a, g.songs.to_string(), fmt_time(g.dur), false, 0, String::new())
                    }
                    LRow::Song(s) => {
                        let Some(x) = self.lib.cur(v).and_then(|l| l.songs.get(*s as usize)) else { continue };
                        (x.path.to_string(), *s, x.name().to_string(), x.artist.to_string(), x.album.to_string(), if x.dur > 0.0 { fmt_time(x.dur as f64) } else { String::new() }, x.away, x.track, x.origin())
                    }
                    LRow::List(s) => {
                        let place = [s.country.as_str(), s.region.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                        let from = if is_radio(s) { tr("Radio") } else if super::radio::soundcloud(&s.url).is_some() { "SoundCloud" } else { "Spotify" };
                        (s.url.clone(), 0, s.name.clone(), place, s.tags.clone(), String::new(), false, 0, from.to_string())
                    }
                };
                let m = mark_of(self, &id);
                self.row_back(cv, k, rr, z, m, i % 2 == 1);
                let playing = !matches!(row, LRow::Group(_)) && now.as_deref() == Some(Path::new(&id));
                let mut fg = if m == 2 { l.sel_fg } else if playing { l.acc } else { l.fg };
                let mut dim = if m == 2 { with_alpha(l.sel_fg, 215) } else { l.dim };
                if away {
                    (fg, dim) = (with_alpha(fg, 110), with_alpha(dim, 110));
                }
                if num > 0 && n > 0 {
                    self.txt_r(cv, &n.to_string(), Rect::new(list.x + 2, ry, 22, ROW), z, dim, SUB);
                }
                let th = Rect::new(list.x + 8 + num, ry + (ROW - THUMB) / 2, THUMB, THUMB);
                match row {
                    LRow::Group(_) if by == By::Folders => self.ico(cv, Ico::Folders, th.shrink(2), z, if m == 2 { l.sel_fg } else { l.acc }),
                    LRow::List(s) => {
                        let (i, c) = if is_radio(s) { (Ico::Globe, l.dim) } else if super::radio::soundcloud(&s.url).is_some() { (Ico::SoundCloud, 0xFFFF_5500) } else { (Ico::Spotify, 0xFF1E_D760) };
                        self.ico(cv, i, th.shrink(2), z, if m == 2 { l.sel_fg } else { c });
                    }
                    _ => self.lib_cover(cv, first, th, z, &mut want),
                }
                // La que suena, con un triángulo delante.
                let nx = if playing { 16 } else { 0 };
                if playing {
                    self.ico(cv, Ico::Play, Rect::new(cols[0].0, ry + (ROW - 11) / 2, 11, 11), z, fg);
                }
                for (j, (t, col)) in [(&name, fg), (&a, dim), (&b, dim), (&d, dim)].into_iter().enumerate() {
                    let off = if j == 0 { nx } else { 0 };
                    let cell = Rect::new(cols[j].0 + off, ry, cols[j].1 - 10 - off, ROW);
                    if j == 3 {
                        self.txt_r(cv, t, cell, z, col, SUB);
                    } else {
                        self.txt(cv, t, cell, z, col, if j == 0 { TXT } else { 13.0 });
                    }
                }
                if worig > 0 {
                    self.txt(cv, &from, Rect::new(x1 + room + wdur + 8, ry, worig - 10, ROW), z, if m == 2 { dim } else { l.faint }, 12.0);
                }
                self.push_hit(k, rr, h(LHit::Row(i)));
                if away {
                    tips.push((rr, tr("Sin conexión: su disco o carpeta de red no responde ahora")));
                }
            }
        }
        self.lib.rows = rows;
        self.radio.list_rows = vis;
        if total > vis {
            let sc = self.radio.scroll;
            self.radio_bar(cv, 0, Rect::new(list.x + list.w - SB, list.y + top, SB, list.h - top), total, vis, sc, z);
        } else {
            self.radio.bars[0] = None;
        }
        if card > 0 {
            let r = Rect::new(x0 + rw + 7, c.y + 6, card, c.h - 12 - super::genwin::GRIP / 2);
            if matches!(chosen.first().and_then(|&i| self.lib.rows.get(i)), Some(LRow::Group(_))) {
                self.side_rect = Rect::new(0, 0, 0, 0);
                self.draw_group_card(cv, r, chosen[0], z, &mut want);
            } else {
                self.draw_side_panel(cv, r, z, tr("Elija una canción o un álbum para ver aquí su portada y sus datos. Doble clic: abrir o reproducir."));
            }
        }
        self.lib_thumbs(want);
    }

    /// «1240 canciones · 3 días 4 h»: de lo elegido si es más de una cosa; si no, de lo que se ve.
    fn lib_total(&self, chosen: &[usize]) -> String {
        let Some(l) = self.lib.cur(self.radio.view) else { return String::new() };
        let (mut n, mut other) = (0, 0);
        let mut dur = 0.0;
        let pick = chosen.len() > 1;
        let mut sum = |r: &LRow| match r {
            LRow::Group(g) => {
                n += g.songs as usize;
                dur += g.dur;
            }
            LRow::List(_) => other += 1,
            LRow::Song(i) => {
                n += 1;
                dur += l.songs.get(*i as usize).map_or(0.0, |s| s.dur as f64);
            }
        };
        if pick {
            chosen.iter().filter_map(|&i| self.lib.rows.get(i)).for_each(&mut sum);
            if n == 0 { trf!("Elegido: {}", other) } else { trf!("Elegido: {} · {}", songs_label(n), long_dur(dur)) }
        } else {
            self.lib.rows.iter().for_each(&mut sum);
            let o = if other > 0 { trf!("{} listas y emisoras", other) } else { String::new() };
            let s = if n > 0 || other == 0 { format!("{} · {}", songs_label(n), long_dur(dur)) } else { String::new() };
            [s, o].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ")
        }
    }

    /// Ficha de un álbum, artista, género o carpeta: portada grande y sus datos.
    fn draw_group_card(&mut self, cv: &mut Canvas, r: Rect, i: usize, z: f32, want: &mut Vec<Want>) {
        let l = self.look();
        self.panel(cv, r, z);
        let by = self.lib.open.last().map_or(self.lib_by(), |o| o.by);
        let Some(LRow::Group(g)) = self.lib.rows.get(i) else { return };
        let g = g.clone();
        let side = (r.w - 40).min(r.h * 45 / 100);
        let cov = Rect::new(r.x + (r.w - side) / 2, r.y + 16, side, side);
        // Fondo con el color de la portada, como en la ventana Info.
        let key = self.lib.cur(self.radio.view).filter(|l| (g.first as usize) < l.songs.len()).map(|l| (l.cover_of(g.first).1, cov.scale(z).w.max(1) as u32));
        if let Some(t) = key.and_then(|k| self.lib.thumbs.get(&k)) {
            let px: Vec<u8> = t.0.px.iter().step_by(7).flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8, 255]).collect();
            if let Some(im) = image::RgbaImage::from_raw((px.len() / 4) as u32, 1, px) {
                let top = super::info_card::tinted(l.bg, l.fg, super::info_card::dominant(&im));
                cv.round_rect(r.shrink(1).scale(z), 3.0 * z, top, lerp_color(top, l.bg, 0.85));
            }
        }
        self.lib_cover(cv, g.first, cov, z, want);
        let (x, w) = (r.x + 18, r.w - 36);
        let mut y = cov.y + side + 14;
        let name = group_name(by, &g);
        for s in self.wrap_lines(&name, w, 18.0).into_iter().take(2) {
            self.bold(cv, &s, Rect::new(x, y, w, 24), z, l.fg, 18.0);
            y += 24;
        }
        if by == By::Albums {
            self.txt(cv, artist_label(&g.artist), Rect::new(x, y, w, 21), z, l.acc, 15.0);
            y += 24;
        }
        y += 4;
        cv.fill(Rect::new(x, y, w, 1).scale(z), l.line);
        y += 8;
        let mut v = Vec::new();
        if by == By::Albums && g.year > 0 {
            v.push((tr("Año"), g.year.to_string()));
        }
        if matches!(by, By::Artists | By::Genres) {
            v.push((tr("Álbumes"), g.albums.to_string()));
        }
        v.push((tr("Canciones"), g.songs.to_string()));
        v.push((tr("Duración"), long_dur(g.dur)));
        if by == By::Folders {
            v.push((tr("Carpeta"), g.id.clone()));
        }
        for (t, s) in v {
            if y + 22 > r.y + r.h - 6 {
                break;
            }
            self.txt(cv, t, Rect::new(x, y, 84, 22), z, l.dim, 13.0);
            self.txt(cv, &s, Rect::new(x + 88, y, w - 88, 22), z, l.fg, TXT);
            y += 23;
        }
    }

    /// Preferencias → Biblioteca.
    pub(super) fn draw_lib_prefs(&mut self, cv: &mut Canvas, x0: i32, mut y: i32, cw: i32, z: f32) {
        let p = super::prefs::pal();
        let k = Kind::Prefs;
        self.label(cv, tr("Carpetas de música"), x0, y, 24, z, p.fg);
        y += 30;
        let dirs = self.st.cfg.library_dirs.clone();
        if dirs.is_empty() {
            self.label(cv, tr("Ninguna todavía"), x0, y, 26, z, p.dim);
            y += 34;
        }
        for d in dirs {
            let t = self.ellipsize_left(&d, (cw - 110) as f32 * 12.0 / 14.0, z);
            self.label(cv, &t, x0, y, 26, z, p.fg);
            self.button(cv, k, Rect::new(x0 + cw - 90, y, 90, 26), tr("Quitar"), z, true, Hit::Lib(LHit::RemoveDir(d)));
            y += 32;
        }
        y += 6;
        self.button(cv, k, Rect::new(x0, y, 170, 28), tr("Añadir carpeta…"), z, true, Hit::Lib(LHit::AddDir));
        let on = !self.st.cfg.library_dirs.is_empty() && !self.lib.busy();
        self.button(cv, k, Rect::new(x0 + 182, y, 170, 28), tr("Buscar cambios"), z, on, Hit::Lib(LHit::Rescan));
        y += 40;
        if self.lib.busy() {
            let (i, n) = self.lib.progress;
            let t = if n == 0 { tr("Mirando las carpetas…").to_string() } else { trf!("Leyendo {} de {}", i, n) };
            self.label(cv, &t, x0, y, 24, z, p.fg);
            y += 30;
        }
        self.wrap(cv, tr("La biblioteca se ve en la ventana RadioCast. Kinamp busca cambios en estas carpetas la primera vez que se abre en cada sesión. Solo lee los ficheros: quitar una carpeta de aquí no borra nada."), x0, y, cw, z, p.dim);
    }
}
