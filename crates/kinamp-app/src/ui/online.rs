//! Servicios dentro de la biblioteca: listas y canciones de Spotify y SoundCloud, y «Buscar en
//! todo» (la música propia, los servicios y las emisoras), en la misma tabla que la música local.
//! Todo lo de la red, en hilos aparte y solo porque se entra en el apartado o se busca.

use std::collections::HashSet;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use kinamp_core::{DirEntry, InputPlugin, PluginRegistry, TrackInfo};

use super::radio::{Station, View};
use super::{App, Kind};
use crate::i18n::tr;
use crate::library::{self as lib, By, Library, Song};
use crate::trf;

/// Canciones que se piden a cada servicio en una búsqueda.
const FIND: usize = 50;
const STATIONS: usize = 60;

/// Listas (o emisoras) y canciones que llegan de un hilo.
type Got = Result<(Vec<Station>, Vec<Song>), String>;
type Job = Box<dyn FnOnce() -> Got + Send>;

/// Lo que se está viendo de un servicio: sus listas, una lista abierta o una búsqueda.
#[derive(Default)]
pub(super) struct Page {
    id: u64,
    pub name: String,
    /// Texto buscado: con el mismo en el campo no se filtra otra vez.
    pub q: String,
    pub lists: Vec<Station>,
    pub songs: Library,
    /// Respuestas que faltan.
    pub wait: usize,
    pub err: String,
    /// Desplazamiento y filtro al abrir algo desde aquí.
    back: (usize, String),
}

#[derive(Default)]
pub(super) struct Online {
    /// Páginas abiertas (la última es la que se ve) de Spotify, SoundCloud y «Buscar en todo».
    pages: [Vec<Page>; 3],
    next: u64,
    pub rev: u64,
    chan: Option<(Sender<(u64, Got)>, Receiver<(u64, Got)>)>,
}

/// Puesto en [`Online::pages`] de una vista.
pub(super) fn slot(v: View) -> Option<usize> {
    match v {
        View::Spotify => Some(0),
        View::SoundCloud => Some(1),
        View::Everything => Some(2),
        _ => None,
    }
}

impl Online {
    pub fn page(&self, v: View) -> Option<&Page> {
        self.pages[slot(v)?].last()
    }
    pub fn waiting(&self, v: View) -> bool {
        self.page(v).is_some_and(|p| p.wait > 0)
    }
    /// Nombres de las páginas abiertas, para decir dónde se está.
    pub fn trail(&self, v: View) -> Vec<String> {
        slot(v).map_or(Vec::new(), |i| self.pages[i].iter().map(|p| p.name.clone()).filter(|n| !n.is_empty()).collect())
    }
    pub fn can_back(&self, v: View) -> bool {
        slot(v).is_some_and(|i| self.pages[i].len() > 1)
    }
    /// Número de listas propias ya cargadas.
    pub fn home(&self, v: View) -> usize {
        slot(v).and_then(|i| self.pages[i].first()).filter(|p| p.q.is_empty()).map_or(0, |p| p.lists.len())
    }
}

fn plugin<'a>(reg: &'a PluginRegistry, id: &str) -> Result<&'a std::sync::Arc<dyn InputPlugin>, String> {
    reg.inputs.iter().find(|p| p.id() == id && reg.is_enabled(id)).ok_or_else(|| trf!("plugin {} no disponible o desactivado (Preferencias → Plugins de entrada)", id))
}

fn fail(e: kinamp_core::Error) -> String {
    tr(&e.to_string()).to_string()
}

/// Separa listas y canciones; `full` = el plugin ya tiene la ficha de cada canción (sin red).
fn sort_out(p: &dyn InputPlugin, v: Vec<DirEntry>, full: bool) -> (Vec<Station>, Vec<Song>) {
    let (mut lists, mut songs) = (Vec::new(), Vec::new());
    for e in v {
        if p.expands(Path::new(&e.url)) || (p.id() == "in_spotify" && !full) {
            lists.push(Station::from(e));
            continue;
        }
        let i = if full { p.read_info(Path::new(&e.url), &Default::default()).ok() } else { None };
        let i = i.filter(|i| i.title.is_some()).unwrap_or_else(|| TrackInfo {
            title: Some(e.name.clone()),
            artist: Some(e.region.clone()),
            duration: secs(&e.tags),
            ..Default::default()
        });
        songs.push(Song::online(&e.url, &i));
    }
    (lists, songs)
}

/// Segundos de «3:45 · Pop».
fn secs(tags: &str) -> Option<f64> {
    let t = tags.split(" · ").next()?;
    t.contains(':').then_some(())?;
    t.split(':').try_fold(0.0, |a, n| Some(a * 60.0 + n.trim().parse::<f64>().ok()?))
}

fn found(v: Vec<(String, TrackInfo)>) -> (Vec<Station>, Vec<Song>) {
    (Vec::new(), v.iter().map(|(u, i)| Song::online(u, i)).collect())
}

/// Listas propias de un servicio.
fn home_job(reg: &PluginRegistry, id: &'static str) -> Job {
    let reg = reg.clone();
    Box::new(move || {
        let p = plugin(&reg, id)?;
        Ok(sort_out(&**p, p.search("", 300).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(fail)?, false))
    })
}

fn find_job(reg: &PluginRegistry, id: &'static str, q: &str) -> Job {
    let (reg, q) = (reg.clone(), q.to_string());
    Box::new(move || {
        let p = plugin(&reg, id)?;
        if id == "in_soundcloud" {
            return Ok(sort_out(&**p, p.search(&q, FIND).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(fail)?, false));
        }
        Ok(found(p.find(&q, "", FIND).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(fail)?))
    })
}

impl App {
    /// Enseña una página nueva en `v` y pone en marcha lo que la llena.
    fn web_page(&mut self, v: View, name: String, q: String, lists: Vec<Station>, songs: Vec<Song>, jobs: Vec<Job>) {
        let Some(s) = slot(v) else { return };
        let o = &mut self.lib.web;
        o.next += 1;
        o.rev += 1;
        let id = o.next;
        if let Some(p) = o.pages[s].last_mut() {
            p.back = (self.radio.scroll, self.radio.fields[0].text.clone());
        }
        o.pages[s].push(Page { id, name, q, lists, songs: Library::new(songs), wait: jobs.len(), ..Default::default() });
        let tx = o.chan.get_or_insert_with(channel).0.clone();
        for j in jobs {
            let (tx, wake) = (tx.clone(), self.st.wake.clone());
            let _ = std::thread::Builder::new().name("kinamp-online".into()).spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(j)).unwrap_or_else(|_| Err("error interno".into()));
                let _ = tx.send((id, r));
                if let Ok(w) = wake.lock() {
                    w();
                }
            });
        }
        self.radio.scroll = 0;
        self.radio.sel = None;
        self.radio.marked.clear();
        self.lib.sort = (0, false);
        self.mark(Kind::Radio);
    }

    /// Al entrar en un servicio: sus listas, la primera vez.
    pub(super) fn web_enter(&mut self, v: View) {
        let Some(s) = slot(v) else { return };
        if s < 2 && self.lib.web.pages[s].is_empty() {
            self.web_home(v);
        }
    }

    /// Vuelve a pedir las listas propias.
    pub(super) fn web_home(&mut self, v: View) {
        let Some(s) = slot(v).filter(|s| *s < 2) else { return };
        self.lib.web.pages[s].clear();
        self.radio.fields[0].set("");
        let j = home_job(&self.st.reg, ["in_spotify", "in_soundcloud"][s]);
        self.web_page(v, String::new(), String::new(), Vec::new(), Vec::new(), vec![j]);
    }

    /// Abre una lista del servicio: sus canciones.
    pub(super) fn web_open(&mut self, v: View, l: &Station) {
        let id = if super::radio::soundcloud(&l.url).is_some() { "in_soundcloud" } else { "in_spotify" };
        let (reg, url) = (self.st.reg.clone(), l.url.clone());
        let j: Job = Box::new(move || {
            let p = plugin(&reg, id)?;
            let e = p.expand(Path::new(&url)).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(fail)?;
            Ok((Vec::new(), sort_out(&**p, e, true).1))
        });
        self.web_page(v, l.name.clone(), String::new(), Vec::new(), Vec::new(), vec![j]);
        self.radio.fields[0].set("");
    }

    pub(super) fn web_back(&mut self, v: View) {
        let Some(s) = slot(v) else { return };
        let o = &mut self.lib.web;
        if o.pages[s].len() > 1 {
            o.pages[s].pop();
            o.rev += 1;
            let (sc, q) = o.pages[s].last().map(|p| p.back.clone()).unwrap_or_default();
            self.radio.fields[0].set(&q);
            self.radio.scroll = sc;
            self.radio.sel = None;
            self.radio.marked.clear();
            self.lib.sort = (0, false);
        }
    }

    /// Busca lo escrito en el servicio (o, en «Buscar en todo», en todas partes).
    pub(super) fn web_search(&mut self, v: View) {
        let q = self.radio.fields[0].text.trim().to_string();
        let Some(s) = slot(v) else { return };
        if q.is_empty() {
            if s < 2 && self.lib.web.pages[s].len() != 1 {
                self.web_home(v);
            }
            return;
        }
        // Las listas propias que casan por el nombre no cuestan nada: ya están aquí.
        let f = lib::fold(&q);
        let mine = |app: &App, s: usize| app.lib.web.pages[s].first().filter(|p| p.q.is_empty()).map_or(Vec::new(), |p| p.lists.iter().filter(|l| lib::fold(&l.name).contains(&f)).cloned().collect::<Vec<_>>());
        let reg = self.st.reg.clone();
        let name = trf!("«{}»", q);
        if s < 2 {
            let lists = mine(self, s);
            let j = find_job(&reg, ["in_spotify", "in_soundcloud"][s], &q);
            self.lib.web.pages[s].truncate(1);
            self.web_page(v, name, q, lists, Vec::new(), vec![j]);
            return;
        }
        if self.lib.lib.is_none() {
            self.lib.lib = Some(Library::new(lib::load()));
        }
        let songs: Vec<Song> = self.lib.lib.as_ref().map_or(Vec::new(), |l| l.list(By::Songs, "", &q).into_iter().map(|i| l.songs[i as usize].clone()).collect());
        let mut lists = mine(self, 0);
        lists.extend(mine(self, 1));
        lists.extend(self.radio.store.favorites.iter().filter(|x| lib::fold(&x.name).contains(&f)).cloned());
        let mut jobs: Vec<Job> = ["in_spotify", "in_soundcloud"].into_iter().filter(|id| reg.is_enabled(id)).map(|id| find_job(&reg, id, &q)).collect();
        if reg.is_enabled("in_http") {
            let (reg, q) = (reg.clone(), q.clone());
            jobs.push(Box::new(move || {
                let p = plugin(&reg, "in_http")?;
                let v = p.search(&q, STATIONS).unwrap_or_else(|| Err(kinamp_core::err!("sin directorio"))).map_err(fail)?;
                Ok((v.into_iter().map(Station::from).collect(), Vec::new()))
            }));
        }
        self.lib.web.pages[2].clear();
        self.web_page(v, name, q, lists, songs, jobs);
    }

    /// Respuestas de los hilos. `true` si algo cambió.
    pub(super) fn web_poll(&mut self) -> bool {
        let o = &mut self.lib.web;
        let Some((_, rx)) = &o.chan else { return false };
        let mut any = false;
        while let Ok((id, r)) = rx.try_recv() {
            let Some(p) = o.pages.iter_mut().flatten().find(|p| p.id == id) else { continue };
            any = true;
            p.wait = p.wait.saturating_sub(1);
            match r {
                Ok((lists, songs)) => {
                    let have: HashSet<String> = p.lists.iter().map(|l| l.url.clone()).collect();
                    p.lists.extend(lists.into_iter().filter(|l| !have.contains(&l.url)));
                    if !songs.is_empty() {
                        p.songs.add(songs);
                    }
                }
                Err(e) => {
                    crate::dlog!("WARN", "biblioteca: {e}");
                    p.err = if p.err.is_empty() { e } else { format!("{} · {e}", p.err) };
                }
            }
        }
        if any {
            o.rev += 1;
        }
        any
    }
}
