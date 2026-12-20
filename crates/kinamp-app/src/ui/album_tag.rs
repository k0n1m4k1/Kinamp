//! «Etiquetar álbum» en la biblioteca: busca el disco entero en los servicios ([`crate::album`]),
//! lo guarda en los ficheros si todo casa y, si no, enseña qué no casa para que decida el usuario.
//! Con varios álbumes elegidos, uno detrás de otro. Todo lo guardado se puede deshacer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use kinamp_skin::Img;

use super::library::LHit;
use super::look::{BTN_H, Btn, FootBtn, GAP, Ico, SUB, TXT};
use super::prefs::Hit;
use super::radio::{SB, View};
use super::{App, Kind, tags};
use crate::album::{self, Disc, File, Match};
use crate::gfx::{Canvas, Rect, with_alpha};
use crate::i18n::tr;
use crate::library as lib;
use crate::trf;

const ROW: i32 = 30;
const HEAD: i32 = 24;
/// Alto de la ficha del disco encontrado.
const TOP: i32 = 124;
/// Álbumes de una vez: cada uno son varias consultas a servicios gratuitos.
const MAX: usize = 40;
const OK: u32 = 0xFF3F_C56B;
const WARN: u32 = 0xFFF0_A63A;

/// Órdenes del panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AHit {
    /// Empezar con lo elegido en la biblioteca.
    Start,
    Find,
    /// Otra coincidencia u otro álbum de la tanda.
    Pick(i8),
    Go(i8),
    Row(usize),
    Save,
    Undo,
    Close,
}

#[derive(Debug, PartialEq)]
enum St {
    Busy,
    Review,
    Saving,
    /// Canciones guardadas.
    Saved(usize),
    Undone,
}

/// Un álbum de la tanda.
struct Work {
    name: String,
    album: String,
    artist: String,
    files: Vec<File>,
    /// Etiquetas que tiene cada fichero (campos de `tags::FIELDS`).
    vals: Vec<Vec<String>>,
    found: Vec<(Disc, Match)>,
    pick: usize,
    on: Vec<bool>,
    /// Todas traen ya la misma portada: se respeta.
    own_cover: bool,
    cover: Option<Vec<u8>>,
    img: Option<(u32, Img)>,
    st: St,
    err: String,
}

enum Msg {
    /// Etiquetas leídas de los ficheros y la portada, si es la misma en todos.
    Read(usize, Vec<Vec<String>>, Option<Vec<u8>>),
    Found(usize, Result<Vec<(Disc, Match)>, String>, Option<Vec<u8>>),
    Cover(usize, usize, Option<Vec<u8>>),
    Wrote(PathBuf),
    /// Álbum (`None` = deshacer la tanda), canciones escritas y errores.
    Done(Option<usize>, usize, Vec<String>),
}

pub(super) struct Tagger {
    works: Vec<Work>,
    cur: usize,
    pub show: bool,
    chan: (Sender<Msg>, Receiver<Msg>),
    /// Ya se ha guardado algo en esta tanda (la anterior deja de poder deshacerse).
    wrote: bool,
    undoing: bool,
    changed: Vec<PathBuf>,
}

impl Tagger {
    fn new(works: Vec<Work>, show: bool) -> Tagger {
        Tagger { works, cur: 0, show, chan: channel(), wrote: false, undoing: false, changed: Vec::new() }
    }
    fn busy(&self) -> bool {
        self.undoing || self.works.iter().any(|w| matches!(w.st, St::Busy | St::Saving))
    }
}

/// Lo que se escribiría en un fichero: (campo, valor) solo de lo que cambia. El género ya puesto
/// y una fecha completa del mismo año se respetan.
fn changes(d: &Disc, t: &album::Track, old: &[String]) -> Vec<(usize, String)> {
    let discs = d.tracks.iter().map(|t| t.disc).max().unwrap_or(0);
    let num = |s: &str| s.split('/').next().and_then(|n| n.trim().parse::<u32>().ok()).unwrap_or(0);
    let n = |v: u32| if v > 0 { v.to_string() } else { String::new() };
    let new = [
        (0, t.title.clone()),
        (1, if t.artist.is_empty() { d.artist.clone() } else { t.artist.clone() }),
        (2, d.artist.clone()),
        (3, d.title.clone()),
        (4, if old[4].starts_with(&d.year) { String::new() } else { d.year.clone() }),
        (5, if num(&old[5]) == t.no { String::new() } else { n(t.no) }),
        (6, if discs < 2 || num(&old[6]) == t.disc { String::new() } else { n(t.disc) }),
        (7, if old[7].is_empty() { d.genre.clone() } else { String::new() }),
    ];
    new.into_iter().filter(|(k, v)| !v.is_empty() && v.trim() != old[*k].trim()).collect()
}

impl Work {
    fn new((name, album, artist, files): (String, String, String, Vec<File>)) -> Work {
        let n = files.len();
        Work { name, album, artist, files, vals: vec![vec![String::new(); tags::FIELDS.len()]; n], found: Vec::new(), pick: 0, on: vec![false; n], own_cover: false, cover: None, img: None, st: St::Busy, err: String::new() }
    }
    /// Cambios de cada fichero marcado, con el disco elegido.
    fn plan(&self) -> Vec<(usize, Vec<(usize, String)>)> {
        let Some((_, m)) = self.found.get(self.pick) else { return Vec::new() };
        let d = album::cross(&self.found, self.pick);
        (0..self.files.len()).filter(|i| self.on[*i]).filter_map(|i| Some((i, changes(&d, &d.tracks[m.of[i]?], &self.vals[i])))).collect()
    }
    fn choose(&mut self, p: usize) {
        self.pick = p;
        self.on = self.found.get(p).map_or(vec![false; self.files.len()], |f| f.1.of.iter().map(Option::is_some).collect());
    }
}

/// Carpeta de un disco, sin «CD1», «CD2»…
pub(super) fn disc_home(dir: &str) -> &str {
    if lib::is_disc_dir(lib::file_name(dir)) { Path::new(dir).parent().and_then(Path::to_str).unwrap_or(dir) } else { dir }
}

impl App {
    pub(super) fn tagger_open(&self) -> bool {
        matches!(self.radio.view, View::Library(_)) && self.lib.tagger.as_ref().is_some_and(|t| t.show)
    }

    /// Al ir a otro apartado: se cierra, salvo que esté trabajando (sigue y se suelta al acabar).
    pub(super) fn tagger_leave(&mut self) {
        match &mut self.lib.tagger {
            Some(t) if t.busy() => t.show = false,
            t => *t = None,
        }
    }

    fn tagger_start(&mut self) {
        if let Some(t) = &mut self.lib.tagger
            && t.busy()
        {
            t.show = !t.works.is_empty();
            return;
        }
        let works: Vec<Work> = self.lib_albums_chosen().into_iter().take(MAX).map(Work::new).collect();
        if works.is_empty() {
            return;
        }
        self.lib.tagger = Some(Tagger::new(works, true));
        self.tagger_fields();
        self.radio.scroll = 0;
        self.radio.info.clear();
        self.tagger_search(None);
    }

    /// Escribe en los campos el álbum y el artista por los que se ha preguntado.
    fn tagger_fields(&mut self) {
        if let Some(w) = self.lib.tagger.as_ref().and_then(|t| t.works.get(t.cur)) {
            let (a, b) = (w.album.clone(), w.artist.clone());
            self.radio.fields[3].set(&a);
            self.radio.fields[4].set(&b);
        }
    }

    /// Lee los ficheros y busca: todos los de la tanda o solo el álbum `one`.
    fn tagger_search(&mut self, one: Option<usize>) {
        let Some(t) = &mut self.lib.tagger else { return };
        let mut todo = Vec::new();
        for (i, w) in t.works.iter_mut().enumerate().filter(|(i, _)| one.is_none_or(|o| o == *i)) {
            w.st = St::Busy;
            w.err.clear();
            todo.push((i, w.album.clone(), w.artist.clone(), w.files.clone()));
        }
        let (tx, reg, wake) = (t.chan.0.clone(), self.st.reg.clone(), self.st.wake.clone());
        let _ = std::thread::Builder::new().name("kinamp-album".into()).spawn(move || {
            let send = |m: Msg| {
                let ok = tx.send(m).is_ok();
                if let Ok(w) = wake.lock() {
                    w();
                }
                ok
            };
            for (i, album, artist, files) in todo {
                let mut vals = Vec::new();
                let mut covers = Vec::new();
                for f in &files {
                    let (v, c) = tags::read_tags(&f.path).map(|r| (r.0, r.1.map(|c| c.0))).unwrap_or_else(|_| (vec![String::new(); tags::FIELDS.len()], None));
                    vals.push(v);
                    covers.push(c);
                }
                let own = covers.first().cloned().flatten().filter(|c| covers.iter().all(|x| x.as_ref() == Some(c)));
                let want = own.is_none();
                drop(covers);
                if !send(Msg::Read(i, vals, own)) {
                    return;
                }
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| album::search(&reg, &album, &artist, &files))).unwrap_or_else(|_| Err("error interno".into()));
                let cover = r.as_ref().ok().filter(|v| want && !v.is_empty()).and_then(|v| album::cover(&reg, v, 0));
                if !send(Msg::Found(i, r, cover)) {
                    return;
                }
            }
        });
        self.mark(Kind::Radio);
    }

    /// Escribe las etiquetas del álbum `i` en otro hilo.
    fn tagger_save(&mut self, i: usize) {
        let eng = self.st.engine.sender();
        let wake = self.st.wake.clone();
        let Some(t) = &mut self.lib.tagger else { return };
        let w = &mut t.works[i];
        let cover = w.cover.clone().filter(|_| !w.own_cover).map(|d| {
            let m = tags::mime_sniff(&d);
            (d, m)
        });
        let plan: Vec<(PathBuf, Vec<(usize, String)>)> = w.plan().into_iter().filter(|(_, c)| cover.is_some() || !c.is_empty()).map(|(i, c)| (w.files[i].path.clone(), c)).collect();
        w.err.clear();
        if plan.is_empty() {
            w.st = St::Saved(0);
            return;
        }
        w.st = St::Saving;
        if !t.wrote {
            t.wrote = true;
            album::undo_clear();
        }
        let tx = t.chan.0.clone();
        std::thread::spawn(move || {
            let (mut n, mut errs) = (0, Vec::new());
            for (p, c) in plan {
                let fields: Vec<usize> = c.iter().map(|x| x.0).collect();
                let r = tags::released(&eng, &p, || {
                    // Primero se apunta cómo estaba: sin eso no se escribe.
                    album::undo_note(&p, &fields, cover.is_some())?;
                    tags::write_tags(&p, &c, cover.clone().map(Some))
                });
                match r {
                    Ok(()) => n += 1,
                    Err(e) => errs.push(format!("{}: {e}", lib::file_name(&p.to_string_lossy()))),
                }
                let _ = tx.send(Msg::Wrote(p));
            }
            let _ = tx.send(Msg::Done(Some(i), n, errs));
            if let Ok(w) = wake.lock() {
                w();
            }
        });
    }

    /// Deja los ficheros de la última tanda como estaban.
    fn tagger_undo(&mut self) {
        let list = album::undo_list();
        if list.is_empty() || self.lib.tagger.as_ref().is_some_and(Tagger::busy) {
            return;
        }
        let t = self.lib.tagger.get_or_insert_with(|| Tagger::new(Vec::new(), false));
        t.undoing = true;
        for w in t.works.iter_mut().filter(|w| matches!(w.st, St::Saved(_))) {
            w.st = St::Saving;
        }
        let (eng, wake, tx) = (self.st.engine.sender(), self.st.wake.clone(), t.chan.0.clone());
        std::thread::spawn(move || {
            let (mut n, mut errs) = (0, Vec::new());
            for b in &list {
                match tags::released(&eng, &b.path, || album::undo_one(b)) {
                    Ok(()) => n += 1,
                    Err(e) => errs.push(format!("{}: {e}", lib::file_name(&b.path.to_string_lossy()))),
                }
                let _ = tx.send(Msg::Wrote(b.path.clone()));
            }
            if errs.is_empty() {
                album::undo_clear();
            }
            let _ = tx.send(Msg::Done(None, n, errs));
            if let Ok(w) = wake.lock() {
                w();
            }
        });
    }

    /// Respuestas de los hilos. `true` si algo cambió.
    pub(super) fn tagger_poll(&mut self) -> bool {
        let got: Vec<Msg> = self.lib.tagger.as_ref().map_or(Vec::new(), |t| t.chan.1.try_iter().collect());
        let any = !got.is_empty();
        for m in got {
            let Some(t) = &mut self.lib.tagger else { break };
            match m {
                Msg::Read(i, vals, own) => {
                    let w = &mut t.works[i];
                    (w.vals, w.own_cover) = (vals, own.is_some());
                    (w.cover, w.img) = (own, None);
                }
                Msg::Found(i, Ok(v), cover) => {
                    let w = &mut t.works[i];
                    w.found = v;
                    w.choose(0);
                    if !w.own_cover {
                        (w.cover, w.img) = (cover, None);
                    }
                    w.st = St::Review;
                    if w.found.first().is_some_and(|f| f.1.sure) {
                        self.tagger_save(i);
                    }
                }
                Msg::Found(i, Err(e), _) => {
                    let w = &mut t.works[i];
                    (w.st, w.err) = (St::Review, tr(&e).to_string());
                    w.found.clear();
                    w.choose(0);
                }
                Msg::Cover(i, pick, c) => {
                    let w = &mut t.works[i];
                    if w.pick == pick && !w.own_cover {
                        (w.cover, w.img) = (c, None);
                    }
                }
                Msg::Wrote(p) => {
                    t.changed.push(p.clone());
                    self.st.info.cache.remove(&p);
                    self.st.info.request(p);
                }
                Msg::Done(i, n, errs) => {
                    let err = if errs.is_empty() { String::new() } else { trf!("{} de {} con error: {}", errs.len(), n + errs.len(), errs.join(" · ")) };
                    match i {
                        Some(i) => (t.works[i].st, t.works[i].err) = (St::Saved(n), err),
                        None => {
                            (t.wrote, t.undoing) = (false, false);
                            for w in t.works.iter_mut().filter(|w| w.st == St::Saving) {
                                (w.st, w.err) = (St::Undone, err.clone());
                            }
                            self.radio.info = if err.is_empty() { trf!("{} canciones como estaban antes", n) } else { err };
                        }
                    }
                    let paths = std::mem::take(&mut t.changed);
                    self.lib_reread(&paths);
                }
            }
        }
        if any && self.lib.tagger.as_ref().is_some_and(|t| !t.show && !t.busy()) {
            self.lib.tagger = None;
        }
        any
    }

    pub(super) fn tagger_hit(&mut self, h: AHit) {
        match h {
            AHit::Start => return self.tagger_start(),
            AHit::Undo => return self.tagger_undo(),
            AHit::Close => {
                self.radio.scroll = 0;
                return self.tagger_leave();
            }
            _ => {}
        }
        let (album, artist) = (self.radio.fields[3].text.trim().to_string(), self.radio.fields[4].text.trim().to_string());
        let Some(t) = &mut self.lib.tagger else { return };
        let (cur, n) = (t.cur, t.works.len());
        let Some(w) = t.works.get_mut(cur) else { return };
        let idle = !matches!(w.st, St::Busy | St::Saving);
        match h {
            AHit::Find if idle && !album.is_empty() => {
                (w.album, w.artist) = (album, artist);
                self.focus = None;
                self.tagger_search(Some(cur));
            }
            AHit::Pick(d) if idle && w.found.len() > 1 => {
                w.choose((w.pick as i32 + d as i32).rem_euclid(w.found.len() as i32) as usize);
                w.st = St::Review;
                if !w.own_cover {
                    (w.cover, w.img) = (None, None);
                    let (tx, v, pick) = (t.chan.0.clone(), w.found.clone(), w.pick);
                    let (reg, wake) = (self.st.reg.clone(), self.st.wake.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(Msg::Cover(cur, pick, album::cover(&reg, &v, pick)));
                        if let Ok(w) = wake.lock() {
                            w();
                        }
                    });
                }
            }
            AHit::Go(d) => {
                t.cur = (cur as i32 + d as i32).rem_euclid(n as i32) as usize;
                self.radio.scroll = 0;
                self.tagger_fields();
            }
            AHit::Row(i) if matches!(w.st, St::Review | St::Undone) && w.found.get(w.pick).is_some_and(|f| f.1.of[i].is_some()) => w.on[i] = !w.on[i],
            AHit::Save if idle => self.tagger_save(cur),
            _ => {}
        }
    }

    pub(super) fn draw_tagger(&mut self, cv: &mut Canvas, c: Rect, x0: i32, z: f32, tips: &mut Vec<(Rect, &'static str)>) {
        let l = self.look();
        let k = Kind::Radio;
        let h = |a| Hit::Lib(LHit::Album(a));
        let full = c.x + c.w - 6 - x0;
        let Some(mut t) = self.lib.tagger.take() else { return };
        let (cur, n) = (t.cur, t.works.len());
        let saved = !t.busy() && t.works.iter().any(|w| matches!(w.st, St::Saved(n) if n > 0));
        let w = &mut t.works[cur];
        self.side_rect = Rect::new(0, 0, 0, 0);
        let mut y = c.y + 6;
        // Dónde se está y, con varios, cuál.
        let back = tr("Volver");
        let bw = self.btn_w(back) + 19;
        self.btn(cv, k, Rect::new(x0, y, bw, BTN_H), back, Some(Ico::Back), z, Btn::Normal, h(AHit::Close));
        let spin = if n > 1 { 190 } else { 0 };
        let mut tx = x0 + bw + 12;
        let end = x0 + full - spin - 10;
        tx += 6 + self.txt(cv, tr("Etiquetar álbum"), Rect::new(tx, y, (end - tx).max(0), BTN_H), z, with_alpha(l.win_fg, 190), 14.5);
        self.ico(cv, Ico::Next, Rect::new(tx, y + 8, 11, 11), z, l.win_fg);
        tx += 18;
        self.bold(cv, &w.name, Rect::new(tx, y, (end - tx).max(0), BTN_H), z, l.win_fg, 16.0);
        if n > 1 {
            self.spin(cv, k, Rect::new(x0 + full - spin, y, spin, BTN_H), &trf!("Álbum {} de {}", cur + 1, n), z, h(AHit::Go(-1)), h(AHit::Go(1)));
        }
        y += BTN_H + 7;
        // Por qué se pregunta: se puede corregir y buscar otra vez.
        let idle = !matches!(w.st, St::Busy | St::Saving);
        let again = tr("Buscar de nuevo");
        let fw = (full - self.btn_w(again) - 19 - 2 * GAP) / 2;
        for (i, ph) in [(3usize, tr("Álbum")), (4, tr("Artista"))] {
            let r = Rect::new(x0 + (i as i32 - 3) * (fw + GAP), y, fw, BTN_H);
            let f = self.radio.fields[i].clone();
            self.gen_field(cv, k, r, i as u8, &f, ph, z);
        }
        let r = Rect::new(x0 + 2 * (fw + GAP), y, full - 2 * (fw + GAP), BTN_H);
        self.btn(cv, k, r, again, Some(Ico::Find), z, if idle { Btn::Normal } else { Btn::Off }, h(AHit::Find));
        tips.push((r, tr("Pregunta por ese álbum y artista a MusicBrainz, Apple Music, Spotify y SoundCloud (los que tenga activados)")));
        y += BTN_H + 7;
        // Pie.
        let plan: HashMap<usize, Vec<(usize, String)>> = w.plan().into_iter().collect();
        let hits = w.found.get(w.pick).map_or(0, |f| f.1.hits());
        let new_cover = w.cover.is_some() && !w.own_cover;
        let can = matches!(w.st, St::Review | St::Undone) && plan.values().any(|c| new_cover || !c.is_empty());
        let info = if w.err.is_empty() {
            match w.st {
                St::Busy => tr("Buscando el disco en los servicios…").into(),
                St::Saving => tr("Guardando…").into(),
                St::Saved(0) => tr("Ya estaba todo bien: no hay nada que cambiar").into(),
                St::Saved(n) => trf!("Guardadas {} canciones", n),
                St::Undone => tr("Deshecho: los ficheros están como antes").into(),
                St::Review if w.found.is_empty() => tr("Ningún disco coincide: corrija el álbum o el artista y busque de nuevo").into(),
                St::Review => trf!("Casan {} de {}: revise y pulse Guardar", hits, w.files.len()),
            }
        } else {
            w.err.clone()
        };
        let b: Vec<FootBtn> = vec![
            (tr("Guardar").into(), Some(Ico::Tick), can, h(AHit::Save), tr("Escribe en los ficheros marcados los datos de la derecha y la portada")),
            (tr("Deshacer").into(), Some(Ico::Back), saved, h(AHit::Undo), tr("Deja como estaban los ficheros guardados en esta tanda")),
        ];
        let bottom = self.foot(cv, k, Rect::new(x0, y, full - super::genwin::GRIP, c.y + c.h - 6 - y), &info, b, z, tips);
        // Disco encontrado.
        self.panel(cv, Rect::new(x0, y, full, TOP), z);
        let cov = Rect::new(x0 + 10, y + 10, TOP - 20, TOP - 20);
        let px = cov.scale(z);
        if let Some(d) = w.cover.as_ref().filter(|_| w.img.as_ref().is_none_or(|i| i.0 != px.w as u32)) {
            w.img = super::info_win::decode(d).map(|i| (px.w as u32, super::info_win::scaled(&i, px.w as u32)));
        }
        match &w.img {
            Some((_, i)) => cv.blit(i, Rect::new(0, 0, i.w as i32, i.h as i32), px.x + (px.w - i.w as i32) / 2, px.y + (px.h - i.h as i32) / 2, 255),
            None => {
                cv.fill(px, l.head);
                self.ico(cv, Ico::Albums, cov.shrink(32), z, l.faint);
            }
        }
        let tx = cov.x + cov.w + 14;
        let tw = x0 + full - tx - 12;
        match w.found.get(w.pick) {
            Some((d, m)) => {
                let d2 = album::cross(&w.found, w.pick);
                let sw = 230.min(full / 3);
                let sr = Rect::new(x0 + full - sw - 10, y + 10, sw, BTN_H);
                self.spin(cv, k, sr, &format!("{} · {}/{}", d.source, w.pick + 1, w.found.len()), z, h(AHit::Pick(-1)), h(AHit::Pick(1)));
                tips.push((sr, tr("Otras coincidencias de los servicios")));
                self.bold(cv, &d.title, Rect::new(tx, y + 9, sr.x - tx - 10, 28), z, l.fg, 19.0);
                self.txt(cv, &d.artist, Rect::new(tx, y + 38, tw, 20), z, l.acc, 14.5);
                let sub = [d2.year, d2.genre, trf!("{} canciones", d.tracks.len())].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                self.txt(cv, &sub, Rect::new(tx, y + 59, tw, 18), z, l.dim, 13.0);
                let all = m.hits() == w.files.len();
                let (i, col, s) = if m.sure {
                    (Ico::Tick, OK, tr("Todas las canciones casan por título y duración").to_string())
                } else if all && d.tracks.len() == w.files.len() {
                    (Ico::Info, WARN, tr("Todas casan, pero alguna con dudas: revísela").to_string())
                } else if all {
                    (Ico::Info, WARN, trf!("Casan todas; el disco tiene {} canciones y aquí hay {}", d.tracks.len(), w.files.len()))
                } else {
                    (Ico::Info, WARN, trf!("Casan {} de {}", m.hits(), w.files.len()))
                };
                self.ico(cv, i, Rect::new(tx, y + 86, 14, 14), z, col);
                self.txt(cv, &s, Rect::new(tx + 21, y + 83, tw - 21, 20), z, l.fg, SUB);
            }
            None => {
                let s = if w.st == St::Busy { tr("Un momento…") } else { tr("Sin coincidencias") };
                self.bold(cv, s, Rect::new(tx, y + 12, tw, 26), z, l.fg, 18.0);
                let s = tr("Se compara el disco entero: número de canciones, títulos y duraciones. Si todo casa, se guarda solo; si no, podrá revisarlo antes. Siempre se puede deshacer.");
                for (i, s) in self.wrap_lines(s, tw, SUB).into_iter().take(3).enumerate() {
                    self.txt(cv, &s, Rect::new(tx, y + 44 + i as i32 * 18, tw, 18), z, l.dim, SUB);
                }
            }
        }
        y += TOP + 7;
        // Canciones: lo que pone ahora y cómo queda.
        let frame = Rect::new(x0, y, full, (bottom - y).max(HEAD + ROW + 2));
        self.panel(cv, frame, z);
        let list = frame.shrink(1);
        self.radio.list_area = Some(list);
        self.table_head(cv, Rect::new(list.x, list.y, list.w, HEAD), z);
        let (xc, wd) = (list.x + 34, 58);
        let room = list.x + list.w - SB - 8 - wd - xc;
        let (wa, wn) = (room * 44 / 100, 34);
        let xb = xc + wa;
        let wt = room - wa - wn;
        for (x, w, s) in [(xc, wa - 10, tr("En el fichero")), (xb + wn, wt - 10, tr("Queda así"))] {
            self.txt(cv, s, Rect::new(x, list.y, w, HEAD), z, l.dim, 12.0);
        }
        self.txt_r(cv, "#", Rect::new(xb - 8, list.y, 30, HEAD), z, l.dim, 12.0);
        self.txt_r(cv, tr("Dif."), Rect::new(xb + wn + wt, list.y, wd - 6, HEAD), z, l.dim, 12.0);
        let total = w.files.len();
        let vis = ((list.h - HEAD) / ROW).max(1) as usize;
        self.radio.scroll = self.radio.scroll.min(total.saturating_sub(vis));
        let sc = self.radio.scroll;
        let found = w.found.get(w.pick);
        for (i, f) in w.files.iter().enumerate().skip(sc).take(vis) {
            let ry = list.y + HEAD + (i - sc) as i32 * ROW;
            let rr = Rect::new(list.x, ry, list.w - if total > vis { SB } else { 0 }, ROW);
            self.row_back(cv, k, rr, z, 0, i % 2 == 1);
            let j = found.and_then(|x| x.1.of[i].map(|j| (&x.0.tracks[j], x.0.artist.as_str())));
            let on = j.is_some() && w.on[i];
            let bx = Rect::new(list.x + 10, ry + 7, 16, 16);
            let edge = with_alpha(l.fg, if j.is_some() { 120 } else { 50 });
            let fill = if on { l.acc } else { l.bg };
            cv.round_rect(bx.scale(z), 3.0 * z, edge, edge);
            cv.round_rect(bx.scale(z).shrink(z.round().max(1.0) as i32), 2.0 * z, fill, fill);
            if on {
                self.ico(cv, Ico::Tick, bx.shrink(2), z, 0xFF15_151F);
            }
            // Título y, si cabe, el artista detrás.
            let mut pair = |a: &str, b: &str, x: i32, w: i32, ca: u32| {
                let used = self.txt(cv, a, Rect::new(x, ry, w, ROW), z, ca, TXT);
                if used + 40 < w {
                    self.txt(cv, b, Rect::new(x + used + 10, ry, w - used - 10, ROW), z, l.faint, 12.0);
                }
            };
            let had = w.vals[i][0].trim();
            let file = f.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            pair(if had.is_empty() { &file } else { had }, &w.vals[i][1], xc, wa - 12, if had.is_empty() { l.dim } else { l.fg });
            match j {
                Some((t, by)) => {
                    let new = plan.get(&i).is_some_and(|c| !c.is_empty()) && !matches!(w.st, St::Saved(_));
                    let a = if on { 255 } else { 110 };
                    pair(&t.title, if t.artist.is_empty() { by } else { &t.artist }, xb + wn, wt - 12, with_alpha(if new { l.acc } else { l.fg }, a));
                    self.txt_r(cv, &t.no.to_string(), Rect::new(xb - 8, ry, 30, ROW), z, with_alpha(l.dim, a), SUB);
                    if f.dur > 0.0 && t.dur > 0.0 {
                        let dd = f.dur - t.dur;
                        let s = if dd.abs() < 0.5 { "0 s".to_string() } else { format!("{dd:+.0} s") };
                        self.txt_r(cv, &s, Rect::new(xb + wn + wt, ry, wd - 6, ROW), z, if dd.abs() <= 4.0 { OK } else { WARN }, SUB);
                    }
                    self.push_hit(k, rr, h(AHit::Row(i)));
                }
                None if found.is_some() => {
                    self.txt(cv, tr("No está en este disco: no se toca"), Rect::new(xb + wn, ry, wt - 12, ROW), z, WARN, SUB);
                }
                None => {}
            }
        }
        self.radio.list_rows = vis;
        self.lib.tagger = Some(t);
        if total > vis {
            self.radio_bar(cv, 0, Rect::new(list.x + list.w - SB, list.y + HEAD, SB, list.h - HEAD), total, vis, sc, z);
        } else {
            self.radio.bars[0] = None;
        }
    }

    /// Panel de muestra para la prueba de dibujo, sin red.
    #[cfg(test)]
    pub(super) fn tagger_demo(&mut self) {
        let mut w = Work::new(self.lib_albums_chosen().remove(0));
        let d = Disc {
            source: "MusicBrainz".into(),
            title: w.album.clone(),
            artist: w.artist.clone(),
            year: "2019".into(),
            genre: "Indie".into(),
            tracks: w.files.iter().skip(1).enumerate().map(|(i, f)| album::Track { title: format!("{} (demo)", f.title), no: i as u32 + 2, dur: f.dur + i as f64 * 2.0, ..Default::default() }).collect(),
            ..Default::default()
        };
        w.found = album::rank(&w.files, vec![d.clone(), Disc { source: "Apple Music".into(), ..d }]);
        for (v, f) in w.vals.iter_mut().zip(&w.files) {
            (v[0], v[1]) = (f.title.clone(), w.artist.clone());
        }
        w.st = St::Review;
        w.choose(0);
        let px = Rect::new(0, 0, TOP - 20, TOP - 20).scale(1.25).w as u32;
        w.img = Some((px, super::look::art(3, px)));
        self.lib.tagger = Some(Tagger::new(vec![w], true));
        self.tagger_fields();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_only_what_changes() {
        let t = album::Track { title: "Faro".into(), no: 3, disc: 1, ..Default::default() };
        let d = Disc { title: "Norte".into(), artist: "Marea".into(), year: "1999".into(), genre: "Rock".into(), tracks: vec![t.clone()], ..Default::default() };
        let old: Vec<String> = ["faro", "Marea", "", "Norte", "1999-05-01", "03/12", "", "Indie", "", ""].map(String::from).into();
        assert_eq!(changes(&d, &t, &old), [(0, "Faro".to_string()), (2, "Marea".to_string())]);
        let two = Disc { tracks: vec![t.clone(), album::Track { disc: 2, ..t.clone() }], ..d };
        let c = changes(&two, &t, &vec![String::new(); 10]);
        assert_eq!(c.iter().map(|x| x.0).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    /// Guardar y deshacer en copias de ficheros reales: vuelven los valores, la portada y los
    /// campos con varios valores.
    #[test]
    fn undo_restores() {
        let dir = std::env::temp_dir().join(format!("kinamp-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gen");
        for f in ["tone.mp3", "tone.flac"] {
            let p = dir.join(f);
            std::fs::copy(src.join(f), &p).unwrap();
            tags::write_tags(&p, &[(0, "Antes".into()), (4, "1990".into())], Some(Some((b"\x89PNG-vieja".to_vec(), tags::mime_sniff(b"\x89PNG"))))).unwrap();
            let before = tags::read_tags(&p).unwrap();
            let b = album::before(&p, &[0, 3, 4], true, &dir).unwrap();
            tags::write_tags(&p, &[(0, "Después".into()), (3, "Álbum".into()), (4, "2000".into())], Some(Some((b"\xFF\xD8nueva".to_vec(), None)))).unwrap();
            assert_eq!(tags::read_tags(&p).unwrap().0[0], "Después");
            album::restore(&b, &dir).unwrap();
            let after = tags::read_tags(&p).unwrap();
            assert_eq!((after.0, after.1.map(|c| c.0)), (before.0, before.1.map(|c| c.0)), "{f}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
