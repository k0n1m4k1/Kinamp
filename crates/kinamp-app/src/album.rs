//! Etiquetar un álbum entero: busca el disco como conjunto en los servicios (MusicBrainz, Apple
//! Music, Spotify y SoundCloud), empareja sus pistas con los ficheros por título, duración y
//! posición, y dice si todo casa. También guarda cómo estaban las etiquetas, para deshacer.
//! Solo se pregunta a los servicios cuando el usuario lo pide; se envían álbum y artista.

use std::path::{Path, PathBuf};

use kinamp_core::PluginRegistry;
use lofty::picture::{Picture, PictureType};
use lofty::prelude::*;
use serde::{Deserialize, Serialize};

use crate::apple::norm;
use crate::musicbrainz;

/// Diferencia de duración (s) que aún es la misma grabación, y la que se admite si el título es igual.
const CLOSE: f64 = 4.0;
const LOOSE: f64 = 12.0;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub disc: u32,
    pub no: u32,
    /// Segundos (0 = desconocida).
    pub dur: f64,
}

/// Un disco de un servicio, con todas sus pistas.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Disc {
    pub source: String,
    pub title: String,
    pub artist: String,
    pub year: String,
    pub genre: String,
    pub tracks: Vec<Track>,
    /// De dónde sacar la portada: lanzamiento de MusicBrainz, canción de un servicio o imagen de Apple.
    pub release: String,
    pub url: String,
    pub art: String,
}

/// Fichero del álbum, con lo que ya dice.
#[derive(Debug, Clone, Default)]
pub struct File {
    pub path: PathBuf,
    pub title: String,
    pub disc: u32,
    pub no: u32,
    pub dur: f64,
    /// El título sale del nombre del fichero y no dice nada («Pista 03», «track 3»).
    pub blank: bool,
}

/// Número de pista al principio del nombre: «03 - Faro», «1-03 Faro», «Track 03».
fn leading(stem: &str) -> (u32, u32, &str) {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let sep = |s: &'_ str| s.trim_start_matches([' ', '-', '.', '_', ')']).len();
    let n = digits(stem);
    if n == 0 || n > 3 {
        return (0, 0, stem);
    }
    let first: u32 = stem[..n].parse().unwrap_or(0);
    let rest = &stem[n..];
    // «1-03 …»: disco y pista.
    if n == 1
        && let Some(r) = rest.strip_prefix(['-', '.'])
        && digits(r) == 2
    {
        return (first, r[..2].parse().unwrap_or(0), &r[r.len() - sep(&r[2..])..]);
    }
    let cut = &rest[rest.len() - sep(rest)..];
    // «99 Luftballons» no lleva número de pista si nada lo separa… no se puede saber: se prueba igual.
    if cut.is_empty() { (0, first, stem) } else { (0, first, cut) }
}

impl File {
    pub fn new(path: &Path, title: &str, disc: u32, no: u32, dur: f64) -> File {
        let stem = path.file_stem().map(|s| s.to_string_lossy().replace('_', " ")).unwrap_or_default();
        let (d, n, rest) = leading(stem.trim());
        let mut f = File { path: path.into(), title: title.trim().into(), disc, no, dur, blank: false };
        if f.no == 0 {
            f.no = n;
            f.disc = if disc == 0 { d } else { disc };
        }
        if f.title.is_empty() {
            f.title = rest.trim().to_string();
        }
        let w = words(&f.title);
        let generic = |w: &String| w.bytes().all(|b| b.is_ascii_digit()) || matches!(w.as_str(), "track" | "pista" | "audiotrack" | "audio" | "titel" | "piste" | "unknown" | "desconocido" | "cd");
        f.blank = w.iter().all(generic);
        if f.blank && f.no == 0 {
            f.no = w.iter().find_map(|w| w.parse().ok()).unwrap_or(0);
        }
        f
    }
}

fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.chars().flat_map(char::to_lowercase).map(crate::apple::plain).collect()).collect()
}

/// Parecido de dos títulos, 0…1. `f` puede traer además el artista.
fn alike(f: &str, t: &str) -> f64 {
    let (a, b) = (norm(f), norm(t));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let (wf, wt) = (words(f), words(t));
    if wt.is_empty() || wf.is_empty() {
        return 0.0;
    }
    let hit = wt.iter().filter(|w| wf.contains(w)).count() as f64;
    (hit / wt.len() as f64).min((hit / wf.len() as f64).max(0.6)) * 0.95
}

/// Emparejamiento de los ficheros con las pistas de un disco.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Match {
    /// Pista de cada fichero.
    pub of: Vec<Option<usize>>,
    /// Todos casan con claridad y el disco no tiene más pistas: se puede guardar sin preguntar.
    pub sure: bool,
    /// Suma de diferencias de duración, para comparar discos.
    pub off: f64,
}

impl Match {
    pub fn hits(&self) -> usize {
        self.of.iter().flatten().count()
    }
}

pub fn pair(files: &[File], d: &Disc) -> Match {
    let same_n = files.len() == d.tracks.len();
    let mut v: Vec<(f64, usize, usize)> = Vec::new();
    for (i, f) in files.iter().enumerate() {
        for (j, t) in d.tracks.iter().enumerate() {
            let known = f.dur > 0.0 && t.dur > 0.0;
            let dd = if known { (f.dur - t.dur).abs() } else { 0.0 };
            let like = if f.blank { 0.0 } else { alike(&f.title, &t.title) };
            let place = if f.no > 0 { f.no == t.no && (f.disc == 0 || t.disc == 0 || f.disc == t.disc) } else { same_n && i == j };
            let ok = if like >= 0.75 { dd <= LOOSE } else { place && known && dd <= CLOSE };
            if ok {
                v.push((like * 2.0 + if place { 0.8 } else { 0.0 } - dd / LOOSE, i, j));
            }
        }
    }
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut m = Match { of: vec![None; files.len()], ..Default::default() };
    let mut used = vec![false; d.tracks.len()];
    for (_, i, j) in v {
        if m.of[i].is_none() && !used[j] {
            m.of[i] = Some(j);
            used[j] = true;
        }
    }
    let mut clear = same_n && !files.is_empty();
    for (f, j) in files.iter().zip(&m.of) {
        let Some(t) = j.map(|j| &d.tracks[j]) else {
            clear = false;
            continue;
        };
        let known = f.dur > 0.0 && t.dur > 0.0;
        let dd = if known { (f.dur - t.dur).abs() } else { 0.0 };
        m.off += dd;
        clear &= known && dd <= CLOSE && (f.blank || alike(&f.title, &t.title) >= 0.5);
    }
    m.sure = clear;
    m
}

/// Ordena los discos: los que más ficheros casan, los de igual número de pistas, los de
/// duraciones más parecidas. Fuera los que no casan con casi nada.
pub fn rank(files: &[File], discs: Vec<Disc>) -> Vec<(Disc, Match)> {
    let mut v: Vec<(Disc, Match)> = discs
        .into_iter()
        .map(|d| {
            let m = pair(files, &d);
            (d, m)
        })
        .filter(|(_, m)| m.hits() * 3 >= files.len().max(1))
        .collect();
    v.sort_by_key(|(d, m)| (files.len() - m.hits(), !m.sure, d.tracks.len().abs_diff(files.len()), (m.off / files.len().max(1) as f64) as u32));
    let mut seen = std::collections::HashSet::new();
    // El mismo disco, dos veces en el mismo servicio: sobra.
    v.retain(|(d, _)| seen.insert((d.source.clone(), norm(&d.title), norm(&d.artist), d.tracks.len(), d.year.clone())));
    v.truncate(8);
    v
}

/// El disco `i` con los huecos (género, año) tomados de los demás servicios si es el mismo.
pub fn cross(v: &[(Disc, Match)], i: usize) -> Disc {
    let mut d = v[i].0.clone();
    for (o, _) in v.iter().enumerate().filter(|(j, o)| *j != i && norm(&o.0.title) == norm(&d.title)).map(|x| x.1) {
        if d.genre.is_empty() {
            d.genre.clone_from(&o.genre);
        }
        if d.year.is_empty() {
            d.year.clone_from(&o.year);
        }
    }
    d
}

/// Quita del nombre de una carpeta lo que no es título: «[FLAC]», «(1999)», «1999 - », «CD1».
fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.replace('_', " ").chars() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let t = out.trim().trim_matches(['-', ' ', '.']);
    let year = t.get(..4).is_some_and(|y| y.bytes().all(|b| b.is_ascii_digit())) && t[4..].trim_start().starts_with(['-', '.']);
    let t = if year { t[4..].trim_start_matches(['-', ' ', '.']) } else { t };
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Álbum y artista por los que preguntar: lo que dicen las etiquetas y, si no, las carpetas.
pub fn guess(album: &str, artist: &str, dir: &str) -> (String, String) {
    if !album.trim().is_empty() {
        return (album.trim().into(), artist.trim().into());
    }
    let mut it = dir.rsplit(['/', '\\']).filter(|s| !s.is_empty() && !s.ends_with(':'));
    let mut name = it.next().unwrap_or("");
    if crate::library::is_disc_dir(name) {
        name = it.next().unwrap_or(name);
    }
    let name = clean(name);
    match name.split_once(" - ") {
        Some((a, b)) => (b.trim().into(), if artist.trim().is_empty() { a.trim().into() } else { artist.trim().into() }),
        None => (name, if artist.trim().is_empty() { it.next().map(clean).unwrap_or_default() } else { artist.trim().into() }),
    }
}

/// ¿El título del disco encontrado tiene que ver con lo pedido?
fn related(want: &str, got: &str) -> bool {
    let (w, g) = (words(want), words(got));
    w.is_empty() || w.iter().filter(|x| g.contains(x)).count() * 2 >= w.len()
}

fn from_list(p: &dyn kinamp_core::InputPlugin, source: &str, name: &str, artist: &str, year: &str, url: &str) -> Option<Disc> {
    let v = p.expand(Path::new(url))?.ok()?;
    let first = v.first()?.url.clone();
    let mut d = Disc { source: source.into(), title: name.into(), artist: artist.into(), year: year.into(), url: first, ..Default::default() };
    let full = source == "Spotify";
    for (n, e) in v.iter().enumerate() {
        let i = if full { p.read_info(Path::new(&e.url), &Default::default()).ok() } else { None }.unwrap_or_default();
        if d.year.is_empty() {
            d.year = i.date.as_deref().unwrap_or("").chars().take(4).collect();
        }
        if let Some(a) = i.album_artist.filter(|_| d.artist.is_empty()) {
            d.artist = a;
        }
        d.tracks.push(Track {
            title: i.title.unwrap_or_else(|| e.name.clone()),
            artist: i.artist.unwrap_or_else(|| e.region.clone()),
            disc: i.disc_no.unwrap_or(0),
            no: i.track_no.unwrap_or(n as u32 + 1),
            dur: i.duration.or_else(|| clock(&e.tags)).unwrap_or(0.0),
        });
    }
    if d.artist.is_empty() {
        d.artist = d.tracks.first().map(|t| t.artist.clone()).unwrap_or_default();
    }
    Some(d)
}

/// Segundos de «3:45 · Pop».
pub fn clock(tags: &str) -> Option<f64> {
    let t = tags.split(" · ").next()?;
    t.contains(':').then_some(())?;
    t.split(':').try_fold(0.0, |a, n| Some(a * 60.0 + n.trim().parse::<f64>().ok()?))
}

/// Discos de un servicio de streaming: busca álbumes y lee los que se llaman parecido.
fn from_service(reg: &PluginRegistry, id: &str, source: &str, album: &str, artist: &str) -> Result<Vec<Disc>, String> {
    let Some(p) = reg.inputs.iter().find(|p| p.id() == id && reg.is_enabled(id)) else { return Ok(Vec::new()) };
    let q = format!("{album} {artist}");
    let lists = if id == "in_spotify" { p.expand(Path::new(&format!("spotify:albums:{}", q.trim()))) } else { p.search(q.trim(), 20) };
    let lists = lists.unwrap_or_else(|| Ok(Vec::new())).map_err(|e| e.to_string())?;
    let mut v: Vec<_> = lists.into_iter().filter(|e| p.expands(Path::new(&e.url)) && related(album, &e.name)).collect();
    v.sort_by_key(|e| norm(&e.name) != norm(album));
    v.truncate(3);
    Ok(v.iter().filter_map(|e| from_list(&**p, source, &e.name, if id == "in_spotify" { &e.region } else { "" }, "", &e.url)).collect())
}

/// Pregunta a la vez a todos los servicios disponibles. `Err` solo si ninguno responde.
pub fn search(reg: &PluginRegistry, album: &str, artist: &str, files: &[File]) -> Result<Vec<(Disc, Match)>, String> {
    let n = files.len();
    let mb = reg.misc.iter().find(|p| p.id() == musicbrainz::PLUGIN && reg.is_enabled(p.id())).cloned();
    let all: Vec<Result<Vec<Disc>, String>> = std::thread::scope(|s| {
        let jobs = [
            s.spawn(|| match &mb {
                Some(p) => musicbrainz::albums(p, album, artist, n),
                None => Ok(Vec::new()),
            }),
            s.spawn(|| crate::apple::albums(album, artist, n)),
            s.spawn(|| from_service(reg, "in_spotify", "Spotify", album, artist)),
            s.spawn(|| from_service(reg, "in_soundcloud", "SoundCloud", album, artist)),
        ];
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err(String::new()))).collect()
    });
    let mut err = None;
    let mut discs = Vec::new();
    for r in all {
        match r {
            Ok(v) => discs.extend(v),
            Err(e) => err = err.or(Some(e)),
        }
    }
    match err {
        Some(e) if discs.is_empty() => Err(e),
        _ => Ok(rank(files, discs)),
    }
}

/// Portada del disco `i`: la suya o la de otro servicio con el mismo título. Bloquea (red).
pub fn cover(reg: &PluginRegistry, v: &[(Disc, Match)], i: usize) -> Option<Vec<u8>> {
    let mut order: Vec<&Disc> = vec![&v[i].0];
    order.extend(v.iter().enumerate().filter(|(j, o)| *j != i && norm(&o.0.title) == norm(&v[i].0.title)).map(|x| &x.1.0));
    order.into_iter().find_map(|d| {
        if !d.release.is_empty() {
            let p = reg.misc.iter().find(|p| p.id() == musicbrainz::PLUGIN)?;
            return musicbrainz::cover(p, &d.release).ok().flatten();
        }
        if !d.art.is_empty() {
            return crate::apple::art(&d.art).map(|c| c.data.to_vec());
        }
        let u = PathBuf::from(&d.url);
        Some(reg.input_for(&u)?.details(&u)?.ok()?.cover?.data.to_vec())
    })
}

// ---------------------------------------------------------------- deshacer

/// Cómo estaba un fichero: los campos que se han cambiado, con todos sus valores, y su portada.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Before {
    pub path: PathBuf,
    /// (campo de `tags::FIELDS`, valores).
    pub vals: Vec<(usize, Vec<String>)>,
    /// `None` = no se tocó; `Some("")` = no tenía; si no, el fichero de la imagen y su tipo.
    pub cover: Option<(String, String)>,
}

fn undo_dir() -> PathBuf {
    crate::library::dir().join("undo")
}

pub fn can_undo() -> bool {
    undo_dir().join("files.json").is_file()
}

/// Empieza una tanda: se olvida la anterior.
pub fn undo_clear() {
    let _ = std::fs::remove_dir_all(undo_dir());
}

pub fn undo_list() -> Vec<Before> {
    std::fs::read(undo_dir().join("files.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Apunta cómo está `path` antes de escribir `fields` (y la portada, si `cover`). Si no se puede
/// apuntar, no se debe escribir.
pub fn undo_note(path: &Path, fields: &[usize], cover: bool) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let dir = undo_dir();
    std::fs::create_dir_all(&dir).map_err(e)?;
    let mut list = undo_list();
    let b = before(path, fields, cover, &dir)?;
    match list.iter_mut().find(|x| x.path == b.path) {
        // Ya apuntado en esta tanda: conserva su primer estado y suma lo que no se había tocado.
        Some(old) => {
            for v in b.vals {
                if !old.vals.iter().any(|x| x.0 == v.0) {
                    old.vals.push(v);
                }
            }
            old.cover = old.cover.take().or(b.cover);
        }
        None => list.push(b),
    }
    let tmp = dir.join("files.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&list).map_err(|e| e.to_string())?).map_err(e)?;
    std::fs::rename(tmp, dir.join("files.json")).map_err(e)
}

/// Estado de un fichero; la portada, si se pide, se copia a `dir`.
pub fn before(path: &Path, fields: &[usize], cover: bool, dir: &Path) -> Result<Before, String> {
    let f = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let tag = f.primary_tag();
    let mut b = Before { path: path.into(), ..Default::default() };
    for &i in fields {
        let k = &crate::ui::TAG_FIELDS[i].1;
        b.vals.push((i, tag.map_or(Vec::new(), |t| t.get_strings(k).map(String::from).collect())));
    }
    if cover {
        b.cover = Some((String::new(), String::new()));
        if let Some(p) = tag.and_then(|t| t.pictures().iter().find(|p| p.pic_type() == PictureType::CoverFront)) {
            let name = format!("{:016x}-{}.img", crate::lyrics::fnv(&format!("{:?}", &p.data()[..p.data().len().min(4096)])), p.data().len());
            let to = dir.join(&name);
            if !to.is_file() {
                std::fs::write(&to, p.data()).map_err(|e| e.to_string())?;
            }
            b.cover = Some((name, p.mime_type().map(|m| m.as_str().to_string()).unwrap_or_default()));
        }
    }
    Ok(b)
}

/// Deja un fichero como estaba.
pub fn undo_one(b: &Before) -> Result<(), String> {
    restore(b, &undo_dir())
}

pub fn restore(b: &Before, dir: &Path) -> Result<(), String> {
    use lofty::tag::{ItemValue, TagItem};
    let mut f = lofty::read_from_path(&b.path).map_err(|e| e.to_string())?;
    let Some(tag) = f.primary_tag_mut() else { return Ok(()) };
    for (i, v) in &b.vals {
        let k = &crate::ui::TAG_FIELDS[*i].1;
        tag.remove_key(k);
        for s in v {
            tag.push(TagItem::new(k.clone(), ItemValue::Text(s.clone())));
        }
    }
    if let Some((name, mime)) = &b.cover {
        let old = if name.is_empty() { None } else { Some(std::fs::read(dir.join(name)).map_err(|e| e.to_string())?) };
        tag.remove_picture_type(PictureType::CoverFront);
        if let Some(d) = old {
            let m = (!mime.is_empty()).then(|| lofty::picture::MimeType::from_str(mime));
            tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, m, None, d));
        }
    }
    tag.save_to_path(&b.path, lofty::config::WriteOptions::default()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str, title: &str, no: u32, dur: f64) -> File {
        File::new(Path::new(name), title, 0, no, dur)
    }
    fn t(title: &str, no: u32, dur: f64) -> Track {
        Track { title: title.into(), no, dur, ..Default::default() }
    }

    #[test]
    fn names_of_files() {
        let x = f("D:/a/03 - Faro.mp3", "", 0, 0.0);
        assert_eq!((x.no, x.title.as_str(), x.blank), (3, "Faro", false));
        let x = f("D:/a/2-07 Niebla.mp3", "", 0, 0.0);
        assert_eq!((x.disc, x.no, x.title.as_str()), (2, 7, "Niebla"));
        let x = f("D:/a/Track 05.mp3", "", 0, 0.0);
        assert_eq!((x.no, x.blank), (5, true));
        let x = f("D:/a/12.mp3", "", 0, 0.0);
        assert_eq!((x.no, x.blank), (12, true));
        let x = f("D:/a/03 x.mp3", "Título", 9, 0.0);
        assert_eq!((x.no, x.title.as_str()), (9, "Título"));
    }

    #[test]
    fn asks_by_folder() {
        let g = |a: &str, b: &str, c: &str| guess(a, b, c);
        assert_eq!(g("Norte", "Marea", "D:/x"), ("Norte".into(), "Marea".into()));
        assert_eq!(g("", "", "D:\\Música\\Marea - Norte (1999) [FLAC]"), ("Norte".into(), "Marea".into()));
        assert_eq!(g("", "", "D:/Música/Marea/1999 - Norte/CD1"), ("Norte".into(), "Marea".into()));
    }

    #[test]
    fn pairs_and_decides() {
        let d = Disc { tracks: vec![t("Faro", 1, 200.0), t("Niebla (Remastered)", 2, 181.0), t("Puerto", 3, 240.0)], ..Default::default() };
        // Desordenados y sin número: por el título.
        let m = pair(&[f("a/puerto.mp3", "", 0, 241.0), f("a/faro.mp3", "", 0, 200.4), f("a/niebla.mp3", "", 0, 180.0)], &d);
        assert_eq!((m.of, m.sure), (vec![Some(2), Some(0), Some(1)], true));
        // Sin nombres: por la posición y la duración.
        let m = pair(&[f("a/Track 01.mp3", "", 0, 200.0), f("a/Track 02.mp3", "", 0, 181.5), f("a/Track 03.mp3", "", 0, 240.0)], &d);
        assert!(m.sure && m.hits() == 3);
        // Otra cosa en la posición 3: no casa y no se guarda solo.
        let m = pair(&[f("a/Track 01.mp3", "", 0, 200.0), f("a/Track 02.mp3", "", 0, 181.5), f("a/Track 03.mp3", "", 0, 99.0)], &d);
        assert_eq!((m.of, m.sure), (vec![Some(0), Some(1), None], false));
        // Falta una pista del disco: casa, pero lo decide el usuario.
        let m = pair(&[f("a/01 Faro.mp3", "", 0, 200.0), f("a/02 Niebla.mp3", "", 0, 181.0)], &d);
        assert!(m.hits() == 2 && !m.sure);
        // Mismo título y posición con otro largo (versión en directo): no es la misma.
        assert_eq!(pair(&[f("a/01 Faro.mp3", "", 0, 290.0)], &d).hits(), 0);
        // Sin duración no hay certeza.
        assert!(!pair(&[f("a/01 Faro.mp3", "", 0, 0.0), f("a/02 Niebla.mp3", "", 0, 0.0), f("a/03 Puerto.mp3", "", 0, 0.0)], &d).sure);
    }

    #[test]
    fn ranks_and_crosses() {
        let files = [f("a/01 Faro.mp3", "", 0, 200.0), f("a/02 Niebla.mp3", "", 0, 181.0)];
        let d = |s: &str, tr: Vec<Track>| Disc { source: s.into(), title: "Norte".into(), tracks: tr, ..Default::default() };
        let mut ap = d("Apple Music", vec![t("Faro", 1, 203.0), t("Niebla", 2, 184.0)]);
        (ap.genre, ap.year) = ("Rock".into(), "1999".into());
        let mb = d("MusicBrainz", vec![t("Faro", 1, 200.0), t("Niebla", 2, 181.0)]);
        let deluxe = d("Spotify", vec![t("Faro", 1, 200.0), t("Niebla", 2, 181.0), t("Extra", 3, 100.0)]);
        let nada = d("SoundCloud", vec![t("Otra", 1, 20.0)]);
        let v = rank(&files, vec![nada, deluxe, ap, mb]);
        assert_eq!(v.iter().map(|x| x.0.source.as_str()).collect::<Vec<_>>(), ["MusicBrainz", "Apple Music", "Spotify"]);
        let c = cross(&v, 0);
        assert_eq!((c.genre.as_str(), c.year.as_str()), ("Rock", "1999"));
    }

    /// Red real: un disco conocido en MusicBrainz no (es un plugin), sí en Apple Music. `--ignored`.
    #[test]
    #[ignore]
    fn live_album() {
        let v = crate::apple::albums("Abbey Road", "The Beatles", 17).unwrap();
        for d in &v {
            println!("{} · {} · {} · {} · {} pistas · {:?}", d.source, d.title, d.artist, d.year, d.tracks.len(), d.tracks.first());
        }
        assert!(v.iter().any(|d| d.tracks.len() >= 17 && d.tracks[0].title.starts_with("Come Together") && d.tracks[0].dur > 200.0));
    }
}
