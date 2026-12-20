//! Datos y letra pedidos solos al cambiar de canción (pista nueva, o título que anuncia una
//! emisora). Desactivado de fábrica: lo enciende el usuario en Preferencias → Reproducción.
//!
//! - Datos y portada: al servicio elegido (`auto_info_from`), solo si a la canción le falta algo.
//!   El resultado se guarda donde «Completar datos» (`<config>/info/`), y de ahí lo leen la ventana
//!   Info, el aviso de cambio de pista y el editor de etiquetas: una petición para los tres.
//! - Letra: LRCLIB (`lyrics_online`); la comparten la visualización y la ventana Info.
//!
//! Sin nadie que elija, se toma la primera coincidencia con el mismo título y artista: así un
//! eslogan de la emisora no trae la portada de otra canción.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use kinamp_core::{MiscPlugin, PluginRegistry, TrackInfo};
use kinamp_engine::PlayState;

use super::info_card::{self, Found, SOURCES};
use super::info_win::{is_live, naming, nonempty};
use super::{App, Kind};
use crate::apple::norm;
use crate::i18n::tr;
use crate::musicbrainz::{self, Ask, Card};

/// Entre dos peticiones: pasar pistas deprisa o una emisora que cambia el título sin parar solo
/// piden la última (Apple Music admite unas 20 por minuto).
const GAP: Duration = Duration::from_secs(6);
const CHECK: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct AutoInfo {
    seen: Option<(PathBuf, Ask)>,
    /// Pendiente de pedir para la canción `seen`.
    info: bool,
    lyrics: bool,
    job: Option<(PathBuf, Ask, Receiver<Result<(), String>>)>,
    last: Option<Instant>,
    checked: Option<Instant>,
    asked: u32,
    /// Por qué falló la última petición (se ve en Preferencias).
    pub err: Option<String>,
}

impl AutoInfo {
    /// Cambió la configuración: volver a mirar la canción que suena.
    pub fn again(&mut self) {
        self.seen = None;
        self.err = None;
    }
}

/// Artista principal, para comparar: sin los invitados.
fn lead(a: &str) -> String {
    let mut s = a.to_lowercase();
    for sep in [" feat", " ft", " con ", " y ", " x ", " vs", ",", "&", "/", ";"] {
        if let Some(i) = s.find(sep).filter(|i| *i > 0) {
            s.truncate(i);
        }
    }
    norm(&s)
}

fn same_song(i: &TrackInfo, title: &str, artist: &str) -> bool {
    let ft = i.title.as_deref().unwrap_or("");
    let fa = norm(i.artist.as_deref().unwrap_or(""));
    let head = |s: &str| norm(s.split(" - ").next().unwrap_or(s));
    let (t, a, full) = (norm(title), lead(artist), norm(ft));
    if t.is_empty() || a.is_empty() {
        return false;
    }
    let by = fa.contains(&a) || (!fa.is_empty() && norm(artist).contains(&fa));
    // En SoundCloud el título suele llevar dentro al artista.
    (by && (full == t || head(ft) == head(title))) || (full.contains(&a) && full.contains(&t))
}

/// La primera que es esa canción; si se sabe el disco, la primera de ese disco.
fn pick(found: Vec<Found>, title: &str, artist: &str, album: &str) -> Option<Found> {
    let mut ok: Vec<Found> = found.into_iter().filter(|f| same_song(&f.1, title, artist)).collect();
    let al = norm(album);
    let at = ok.iter().position(|f| !al.is_empty() && norm(f.1.album.as_deref().unwrap_or("")) == al).unwrap_or(0);
    (!ok.is_empty()).then(|| ok.swap_remove(at))
}

/// Pide la ficha y la guarda con la clave de `ask`. `q`: lo mismo, con el título y el artista
/// separados. Bloquea (red).
fn fetch(reg: &PluginRegistry, mb: Option<Arc<dyn MiscPlugin>>, source: (&str, Option<u8>), ask: &Ask, q: &Ask, cover: bool) -> Result<(), String> {
    let mut err = None;
    let (mut c, img) = match (source.1, mb) {
        (Some(s), _) => {
            let found = info_card::find_in(reg, s as usize, &q.title, &q.artist)?;
            let Some((url, i)) = pick(found, &q.title, &q.artist, &q.album) else { return Ok(()) };
            let i = info_card::details_of(reg, &url).unwrap_or_else(|e| {
                err = Some(e);
                i
            });
            (Card::of(&i, source.0, &url), i.cover.map(|c| c.data.to_vec()))
        }
        (None, Some(p)) => match musicbrainz::complete(&p, q, cover)? {
            Some(x) => x,
            None => return Ok(()),
        },
        (None, None) => return Ok(()),
    };
    if let Some(old) = ask.cached().0 {
        c.fill(&old);
    }
    ask.save(&c, img.as_deref().filter(|_| cover));
    err.map_or(Ok(()), Err)
}

impl App {
    /// Canción que suena: ruta, por lo que se pregunta y si es un directo. `None`: parado, o sin
    /// metadatos todavía.
    pub(super) fn playing_song(&self) -> Option<(PathBuf, Ask, bool)> {
        if self.st.status.state == PlayState::Stopped {
            return None;
        }
        let p = self.st.status.path.clone()?;
        let i = self.st.status.info.as_ref()?;
        let live = is_live(&p, i);
        let t = if live { self.live_song(&p) } else { None };
        let ask = naming(&p, i, live, t.as_deref()).ask;
        Some((p, ask, live))
    }

    /// Servicio elegido (índice en `SOURCES`).
    pub(super) fn auto_source(&self) -> usize {
        SOURCES.iter().position(|s| s.0 == self.st.cfg.auto_info_from).unwrap_or(0)
    }

    pub(super) fn auto_tick(&mut self) {
        if let Some((path, ask, rx)) = self.auto.job.take() {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => self.auto.job = Some((path, ask, rx)),
                r => {
                    self.auto.err = r.ok().and_then(Result::err);
                    if let Some(e) = &self.auto.err {
                        crate::dlog!("WARN", "datos automáticos: {e}");
                    }
                    self.auto_arrived(&path, &ask);
                    self.mark(Kind::Prefs);
                }
            }
        }
        if self.auto.checked.is_some_and(|t| t.elapsed() < CHECK) {
            return;
        }
        self.auto.checked = Some(Instant::now());
        let (info, lyrics) = (self.st.cfg.auto_info, self.st.cfg.lyrics_online);
        if !(info || lyrics) || self.st.converting() || self.shot.is_some() {
            return;
        }
        let Some((path, ask, live)) = self.playing_song() else { return };
        if self.auto.seen.as_ref().is_none_or(|(p, a)| *p != path || !a.same(&ask)) {
            self.auto.seen = Some((path.clone(), ask.clone()));
            (self.auto.info, self.auto.lyrics) = (true, true);
        }
        if lyrics && self.auto.lyrics {
            self.auto.lyrics = self.lyric_query_of(&path, live, &ask, false).is_some_and(|q| self.lyrics.get(q).is_none());
        }
        if info && self.auto.info && self.auto.job.is_none() && self.auto.last.is_none_or(|t| t.elapsed() >= GAP) {
            self.auto.info = false;
            self.auto_ask(path, ask, live);
        }
    }

    fn auto_ask(&mut self, path: PathBuf, ask: Ask, live: bool) {
        let (title, artist) = info_card::song_of(&ask);
        if title.is_empty() || artist.is_empty() {
            return;
        }
        let source = SOURCES[self.auto_source()];
        let i = self.st.status.info.clone().unwrap_or_default();
        let own = !live && (i.cover.is_some() || (!kinamp_core::is_url(&path) && self.info_folder(&path).is_some()));
        let cover = !own && !ask.has_img();
        let tags = !live && nonempty(&i.album).is_some() && nonempty(&i.date).is_some() && (nonempty(&i.genre).is_some() || info_card::service(&path).is_some());
        if (!cover && (tags || ask.cached().0.is_some())) || ask.tried(source.0) {
            return;
        }
        let mb = self.mb_plugin();
        if source.1.is_none() && mb.is_none() {
            self.auto.err = Some(tr("Active el plugin «MusicBrainz» en Preferencias → Miscelánea para buscar en línea").into());
            self.mark(Kind::Prefs);
            return;
        }
        let (tx, rx) = channel();
        let (reg, a) = (self.st.reg.clone(), ask.clone());
        let prune = self.auto.asked.is_multiple_of(50);
        self.auto.asked += 1;
        self.auto.last = Some(Instant::now());
        self.auto.job = Some((path, ask, rx));
        std::thread::spawn(move || {
            let q = Ask { title, artist, ..a.clone() };
            let r = fetch(&reg, mb, source, &a, &q, cover);
            if r.is_ok() {
                a.mark_tried(source.0);
            }
            if prune {
                musicbrainz::prune_auto();
            }
            let _ = tx.send(r);
        });
    }

    /// Datos nuevos guardados: a quien esté enseñando esa canción.
    fn auto_arrived(&mut self, path: &Path, ask: &Ask) {
        self.info_refresh_card(ask);
        self.tags_arrived(ask);
        if self.playing_song().is_some_and(|(p, a, _)| p == path && a.same(ask)) {
            self.toast_refresh(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(title: &str, artist: &str, album: &str) -> Found {
        (album.into(), TrackInfo { title: Some(title.into()), artist: Some(artist.into()), album: Some(album.into()), ..Default::default() })
    }

    #[test]
    fn picks_first_of_same_song() {
        let v = || vec![f("Otra", "Marea", "0"), f("Faro - Remastered 2009", "Marea", "1"), f("FARO (en vivo)", "Marea & Amigos", "2")];
        let at = |t, a, al| pick(v(), t, a, al).map(|x| x.0);
        assert_eq!(at("Faro", "marea", ""), Some("1".into()));
        assert_eq!(at("Faro", "Marea feat. Nadie", "2"), Some("2".into()));
        assert_eq!(at("Faro", "Marea", "desconocido"), Some("1".into()));
        assert_eq!(at("La mejor música", "Radio Norte", ""), None);
        assert!(pick(vec![f("Marea - Faro (Official)", "un canal", "")], "Faro", "Marea", "").is_some());
        assert!(pick(vec![f("Canción", "Rosalía", "")], "Cancion", "ROSALIA", "").is_some());
    }

    #[test]
    fn splits_names_without_tags() {
        let s = |t: &str, a: &str| info_card::song_of(&Ask { title: t.into(), artist: a.into(), ..Default::default() });
        assert_eq!(s("01 - Marea - Faro", ""), ("Faro".into(), "Marea".into()));
        assert_eq!(s("Pista_01", ""), ("Pista 01".into(), String::new()));
        assert_eq!(s("A - B", "C"), ("A - B".into(), "C".into()));
    }
}
