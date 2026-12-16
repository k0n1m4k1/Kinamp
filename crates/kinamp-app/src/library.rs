//! Biblioteca local: índice de las carpetas de música del usuario. Solo lee los ficheros; el
//! índice (`<config>/library/index.tsv`) y las miniaturas van en la carpeta de configuración.
//! Una canción por línea y campos separados por tabuladores: sin base de datos ni dependencias.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MAGIC: &str = "kinamp-library\t1";
/// Profundidad máxima de carpetas.
const DEPTH: u32 = 24;
/// Mientras se lee por primera vez: cada cuántas canciones se guarda lo leído.
const SAVE_EACH: usize = 3000;
/// Cada cuánto se avisa a la ventana del progreso y de las canciones nuevas.
const TELL_MS: u64 = 250;

/// Etiquetas leídas de un fichero.
#[derive(Debug, Clone, Default)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub year: u16,
    pub track: u16,
    pub disc: u16,
    pub dur: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Song {
    pub path: Box<str>,
    /// Vacío = sin etiqueta (se muestra el nombre del fichero).
    pub title: Box<str>,
    pub artist: Arc<str>,
    pub album_artist: Arc<str>,
    pub album: Arc<str>,
    pub genre: Arc<str>,
    pub year: u16,
    pub track: u16,
    pub disc: u16,
    pub dur: f32,
    size: u64,
    mtime: u64,
    /// Su carpeta no responde (disco o NAS desconectado).
    pub away: bool,
    /// Texto en el que se busca ([`fold`]).
    key: Box<str>,
}

impl Song {
    pub fn name(&self) -> &str {
        if self.title.is_empty() { stem(&self.path) } else { &self.title }
    }
    pub fn dir(&self) -> &str {
        parent(&self.path)
    }
    /// De dónde sale: el formato del fichero o el servicio.
    pub fn origin(&self) -> String {
        let p = Path::new(&*self.path);
        match kinamp_core::url_scheme(p) {
            Some("spotify") => "Spotify".into(),
            Some("fm") => "FM".into(),
            Some(_) if self.path.contains("soundcloud.com/") => "SoundCloud".into(),
            Some(_) => crate::i18n::tr("Radio").into(),
            None => p.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default(),
        }
    }
    /// Canción de un servicio o emisora (no se guarda en el índice).
    pub fn online(url: &str, i: &kinamp_core::TrackInfo) -> Song {
        make(url, 0, 0, from_info(i), &mut Pool::default())
    }
    /// Identifica la versión del fichero (para su miniatura).
    fn stamp(&self) -> u64 {
        crate::lyrics::fnv(&format!("{}\t{}", self.path, self.mtime))
    }
}

/// Todas las cadenas repetidas (artistas, álbumes, géneros) se guardan una vez.
#[derive(Default)]
struct Pool(HashSet<Arc<str>>);

impl Pool {
    fn get(&mut self, s: &str) -> Arc<str> {
        if let Some(a) = self.0.get(s) {
            return a.clone();
        }
        let a: Arc<str> = s.into();
        self.0.insert(a.clone());
        a
    }
}

fn parent(p: &str) -> &str {
    p.rfind(['/', '\\']).map_or("", |i| &p[..i])
}

pub fn file_name(p: &str) -> &str {
    p.rfind(['/', '\\']).map_or(p, |i| &p[i + 1..])
}

fn stem(p: &str) -> &str {
    let f = file_name(p);
    f.rfind('.').filter(|&i| i > 0).map_or(f, |i| &f[..i])
}

/// Minúsculas y sin tildes, para buscar y ordenar.
pub fn fold(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).map(crate::apple::plain).collect()
}

fn make(path: &str, size: u64, mtime: u64, t: Tags, pool: &mut Pool) -> Song {
    let mut s = Song {
        path: path.into(),
        title: t.title.trim().into(),
        artist: pool.get(t.artist.trim()),
        album_artist: pool.get(t.album_artist.trim()),
        album: pool.get(t.album.trim()),
        genre: pool.get(t.genre.trim()),
        year: t.year,
        track: t.track,
        disc: t.disc,
        dur: t.dur,
        size,
        mtime,
        away: false,
        key: "".into(),
    };
    s.key = search_key(&s);
    s
}

fn search_key(s: &Song) -> Box<str> {
    fold(&format!("{}\n{}\n{}\n{}\n{}\n{}", s.title, s.artist, s.album_artist, s.album, s.genre, file_name(&s.path))).into()
}

// ---------------------------------------------------------------- disco

pub fn dir() -> PathBuf {
    crate::config::config_dir().join("library")
}

fn esc(s: &str) -> String {
    if s.contains(['\t', '\n', '\r', '\\']) { s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r") } else { s.into() }
}

fn unesc(s: &str) -> String {
    if !s.contains('\\') {
        return s.into();
    }
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(c) => o.push(c),
                None => {}
            },
            c => o.push(c),
        }
    }
    o
}

fn to_text(songs: &[Song]) -> String {
    let mut o = String::with_capacity(songs.len() * 200 + 32);
    o.push_str(MAGIC);
    o.push('\n');
    for s in songs {
        for f in [&*s.path, &*s.title, &*s.artist, &*s.album_artist, &*s.album, &*s.genre] {
            o.push_str(&esc(f));
            o.push('\t');
        }
        o.push_str(&format!("{}\t{}\t{}\t{:.1}\t{}\t{}\n", s.year, s.track, s.disc, s.dur, s.size, s.mtime));
    }
    o
}

fn from_text(t: &str) -> Vec<Song> {
    let mut l = t.lines();
    if l.next() != Some(MAGIC) {
        return Vec::new();
    }
    let mut pool = Pool::default();
    l.filter_map(|l| {
        let f: Vec<&str> = l.split('\t').collect();
        let [path, title, artist, album_artist, album, genre, year, track, disc, dur, size, mtime] = f[..] else { return None };
        let t = Tags {
            title: unesc(title),
            artist: unesc(artist),
            album_artist: unesc(album_artist),
            album: unesc(album),
            genre: unesc(genre),
            year: year.parse().ok()?,
            track: track.parse().ok()?,
            disc: disc.parse().ok()?,
            dur: dur.parse().ok()?,
        };
        Some(make(&unesc(path), size.parse().ok()?, mtime.parse().ok()?, t, &mut pool))
    })
    .collect()
}

pub fn load() -> Vec<Song> {
    std::fs::read_to_string(dir().join("index.tsv")).map(|t| from_text(&t)).unwrap_or_default()
}

pub fn save(songs: &[Song]) -> std::io::Result<()> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    let tmp = d.join("index.tmp");
    std::fs::write(&tmp, to_text(songs))?;
    std::fs::rename(tmp, d.join("index.tsv"))
}

// ---------------------------------------------------------------- lectura de las carpetas

/// Avisos del hilo que lee las carpetas.
pub enum Step {
    /// Canciones encontradas mientras se recorren las carpetas.
    Found(usize),
    /// Leídas y total de las que hay que leer (nuevas o modificadas).
    Read(usize, usize),
    /// Canciones nuevas, para verlas sin esperar al final.
    New(Vec<Song>),
}

struct Walk<'a> {
    exts: &'a [&'a str],
    files: Vec<(String, u64, u64)>,
    /// Carpetas que no se han podido leer.
    away: Vec<String>,
    /// Destinos de enlaces ya recorridos (evita bucles).
    seen: HashSet<PathBuf>,
}

impl Walk<'_> {
    fn dir(&mut self, d: &Path, depth: u32, stop: &AtomicBool, found: &mut dyn FnMut(usize)) {
        if depth > DEPTH || stop.load(Ordering::Relaxed) {
            return;
        }
        let Ok(rd) = std::fs::read_dir(d) else {
            self.away.extend(d.to_str().map(str::to_string));
            return;
        };
        let mut v: Vec<_> = rd.flatten().collect();
        v.sort_by_key(|e| e.file_name());
        for e in v {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            let (is_dir, md) = if ft.is_symlink() {
                let Ok(m) = std::fs::metadata(&p) else { continue };
                if m.is_dir() && !std::fs::canonicalize(&p).is_ok_and(|c| self.seen.insert(c)) {
                    continue;
                }
                (m.is_dir(), Some(m))
            } else {
                (ft.is_dir(), None)
            };
            if is_dir {
                self.dir(&p, depth + 1, stop, found);
            } else if kinamp_core::has_extension(&p, self.exts)
                && let Some(s) = p.to_str()
                // «._canción.mp3»: restos de macOS, sin audio.
                && !file_name(s).starts_with("._")
                && let Some(m) = md.or_else(|| e.metadata().ok())
            {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                self.files.push((s.into(), m.len(), t));
                found(self.files.len());
            }
        }
    }
}

/// ¿`p` está en `d` (o es `d`)?
pub fn within(p: &str, d: &str) -> bool {
    let d = d.trim_end_matches(['/', '\\']);
    p.strip_prefix(d).is_some_and(|r| r.is_empty() || r.starts_with(['/', '\\']))
}

/// Pone el índice al día: lee las canciones nuevas o modificadas (tamaño o fecha) y quita las
/// borradas. Una carpeta que no responde, o que aparece vacía y no lo estaba (un disco sin montar),
/// conserva sus canciones marcadas como sin conexión. Guarda el resultado; interrumpida con
/// `stop`, lo leído hasta entonces.
pub fn scan(roots: &[PathBuf], old: Vec<Song>, exts: &[&str], read: &dyn Fn(&Path) -> Tags, stop: &AtomicBool, keep: &dyn Fn(&[Song]), tell: &mut dyn FnMut(Step)) -> Vec<Song> {
    let every = Duration::from_millis(TELL_MS);
    let mut last = Instant::now();
    let mut w = Walk { exts, files: Vec::new(), away: Vec::new(), seen: roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).collect() };
    for r in roots {
        let n = w.files.len();
        w.dir(r, 0, stop, &mut |n| {
            if last.elapsed() >= every {
                last = Instant::now();
                tell(Step::Found(n));
            }
        });
        if w.files.len() == n
            && let Some(s) = r.to_str()
            && !w.away.iter().any(|a| a == s)
        {
            w.away.push(s.into());
        }
    }
    let Walk { files, away, .. } = w;
    let root_s: Vec<&str> = roots.iter().filter_map(|r| r.to_str()).collect();
    let mut prev: HashMap<Box<str>, Song> = old.into_iter().map(|s| (s.path.clone(), s)).collect();
    let mut pool = Pool(prev.values().flat_map(|s| [s.artist.clone(), s.album_artist.clone(), s.album.clone(), s.genre.clone()]).collect());
    let mut out: Vec<Song> = Vec::with_capacity(files.len());
    let mut todo = Vec::new();
    let mut seen = HashSet::new();
    let stopped = stop.load(Ordering::Relaxed);
    for f in files {
        if !seen.insert(f.0.clone()) {
            continue;
        }
        match prev.remove(f.0.as_str()) {
            Some(mut s) if s.size == f.1 && s.mtime == f.2 => {
                s.away = false;
                out.push(s);
            }
            _ => todo.push(f),
        }
    }
    drop(seen);
    // Lo que no se ha visto: se conserva si su carpeta no responde (o si no dio tiempo a mirar).
    for (_, mut s) in prev {
        let lost = away.iter().any(|d| within(&s.path, d));
        if root_s.iter().any(|r| within(&s.path, r)) && (lost || stopped) {
            s.away = lost;
            out.push(s);
        }
    }
    let total = todo.len();
    let mut fresh = Vec::new();
    tell(Step::Read(0, total));
    for (i, (p, size, mtime)) in todo.into_iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let s = make(&p, size, mtime, read(Path::new(&p)), &mut pool);
        fresh.push(s.clone());
        out.push(s);
        if last.elapsed() >= every {
            last = Instant::now();
            tell(Step::New(std::mem::take(&mut fresh)));
            tell(Step::Read(i + 1, total));
        }
        if (i + 1) % SAVE_EACH == 0 {
            keep(&out);
        }
    }
    keep(&out);
    out
}

/// «2004-05-21» → 2004.
pub fn year_of(s: &str) -> u16 {
    let d: String = s.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).take(4).collect();
    if d.len() == 4 { d.parse().unwrap_or(0) } else { 0 }
}

/// Etiquetas y duración de un fichero, sin leer su portada. `None` = formato que esta vía no
/// conoce (MIDI, módulos, WMA…): lo lee su plugin.
pub fn read_tags(p: &Path) -> Option<Tags> {
    use lofty::config::ParseOptions;
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::tag::ItemKey as K;
    let f = lofty::probe::Probe::open(p).ok()?.options(ParseOptions::new().read_cover_art(false)).read().ok()?;
    let tags: Vec<_> = f.primary_tag().into_iter().chain(f.tags()).collect();
    let g = |k: &[K]| k.iter().find_map(|k| tags.iter().find_map(|t| t.get_string(k).map(str::trim).filter(|s| !s.is_empty()))).unwrap_or("").to_string();
    // «3/12» → 3.
    let n = |k: K| g(&[k]).split('/').next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    Some(Tags {
        title: g(&[K::TrackTitle]),
        artist: g(&[K::TrackArtist]),
        album_artist: g(&[K::AlbumArtist]),
        album: g(&[K::AlbumTitle]),
        genre: g(&[K::Genre]),
        year: year_of(&g(&[K::RecordingDate, K::Year, K::OriginalReleaseDate])),
        track: n(K::TrackNumber),
        disc: n(K::DiscNumber),
        dur: f.properties().duration().as_secs_f32(),
    })
}

/// Las del plugin que abre el fichero.
pub fn from_info(i: &kinamp_core::TrackInfo) -> Tags {
    let s = |o: &Option<String>| o.clone().unwrap_or_default();
    Tags {
        title: s(&i.title),
        artist: s(&i.artist),
        album_artist: s(&i.album_artist),
        album: s(&i.album),
        genre: s(&i.genre),
        year: i.date.as_deref().map_or(0, year_of),
        track: i.track_no.unwrap_or(0).min(9999) as u16,
        disc: i.disc_no.unwrap_or(0).min(999) as u16,
        dur: i.duration.unwrap_or(0.0) as f32,
    }
}

// ---------------------------------------------------------------- consultas

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum By {
    /// Tal como vienen: las canciones de una lista o de una búsqueda.
    Listed,
    Songs,
    Albums,
    Artists,
    Genres,
    Folders,
}

/// Álbum, artista, género o carpeta.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub id: String,
    /// Vacío = canciones sin ese dato.
    pub name: String,
    /// Artista del álbum («*» = varios); vacío en los demás.
    pub artist: String,
    pub year: u16,
    pub songs: u32,
    /// Álbumes distintos (artistas y géneros).
    pub albums: u32,
    pub dur: f64,
    /// Primera canción: de ella sale la portada.
    pub first: u32,
}

/// Marca de «varios artistas» en [`Group::artist`].
pub const VARIOUS: &str = "*";

fn is_various(s: &str) -> bool {
    matches!(fold(s).as_str(), "va" | "v.a." | "various" | "various artists" | "varios" | "varios artistas" | "varios interpretes")
}

/// «CD1», «Disc 2», «Disco 3»: partes de un mismo álbum.
pub fn is_disc_dir(s: &str) -> bool {
    let f = fold(s);
    ["cd", "disc", "disco", "disk", "dvd"].iter().any(|p| f.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.trim_matches([' ', '-', '_', '.']).chars().all(|c| c.is_ascii_digit())))
}

/// Con artista del álbum, por él; sin él, por la carpeta: dos «Grandes éxitos» no se mezclan y un
/// recopilatorio no se parte.
fn album_key(s: &Song) -> String {
    if s.album.is_empty() {
        return String::new();
    }
    let who = if s.album_artist.is_empty() {
        let d = s.dir();
        if is_disc_dir(file_name(d)) { parent(d).to_string() } else { d.to_string() }
    } else {
        fold(&s.album_artist)
    };
    format!("{}\t{who}", fold(&s.album))
}

/// El del álbum (evita «Fulano feat. Mengano» como artista aparte), salvo en recopilatorios.
fn artist_of(s: &Song) -> &str {
    if s.album_artist.is_empty() || is_various(&s.album_artist) { &s.artist } else { &s.album_artist }
}

fn genres_of(s: &Song) -> impl Iterator<Item = &str> {
    let v: Vec<&str> = s.genre.split([';', ',', '\0']).map(str::trim).filter(|g| !g.is_empty()).collect();
    if v.is_empty() { vec![""] } else { v }.into_iter()
}

#[derive(Default)]
pub struct Library {
    pub songs: Vec<Song>,
    /// Álbum de cada canción (índice de `albums`).
    album_of: Vec<u32>,
    pub albums: Vec<Group>,
    /// Cambia con el contenido.
    pub rev: u64,
}

impl Library {
    pub fn new(songs: Vec<Song>) -> Library {
        let mut l = Library { songs, ..Default::default() };
        l.index();
        l
    }

    pub fn set(&mut self, songs: Vec<Song>) {
        self.songs = songs;
        self.index();
    }

    pub fn add(&mut self, new: Vec<Song>) {
        // Una canción modificada sustituye a la que había.
        let again: HashSet<&str> = new.iter().map(|s| &*s.path).collect();
        self.songs.retain(|s| !again.contains(&*s.path));
        self.songs.extend(new);
        self.index();
    }

    /// Vuelve a leer unas canciones (etiquetas recién guardadas en el editor).
    pub fn reread(&mut self, paths: &[PathBuf]) -> bool {
        let mut pool = Pool::default();
        let mut hit = false;
        for s in &mut self.songs {
            if paths.iter().any(|p| p.to_str() == Some(&*s.path))
                && let Some(t) = read_tags(Path::new(&*s.path))
            {
                // Con fecha 0 se relee en la próxima pasada y su miniatura se rehace.
                *s = make(&s.path.clone(), 0, crate::lyrics::fnv(&format!("{:?}", Instant::now())), t, &mut pool);
                hit = true;
            }
        }
        if hit {
            self.index();
        }
        hit
    }

    fn index(&mut self) {
        self.rev += 1;
        let mut at: HashMap<String, u32> = HashMap::new();
        self.albums.clear();
        self.album_of = Vec::with_capacity(self.songs.len());
        for (i, s) in self.songs.iter().enumerate() {
            let k = album_key(s);
            let a = *at.entry(k).or_insert_with_key(|k| {
                let artist = if is_various(&s.album_artist) { VARIOUS.to_string() } else if s.album_artist.is_empty() { s.artist.to_string() } else { s.album_artist.to_string() };
                self.albums.push(Group { id: k.clone(), name: s.album.to_string(), artist, year: s.year, songs: 0, albums: 1, dur: 0.0, first: i as u32 });
                self.albums.len() as u32 - 1
            });
            let g = &mut self.albums[a as usize];
            g.songs += 1;
            g.dur += s.dur as f64;
            g.year = if g.year == 0 { s.year } else { g.year };
            if s.album_artist.is_empty() && g.artist != VARIOUS && *g.artist != *s.artist {
                g.artist = VARIOUS.into();
            }
            let f = &self.songs[g.first as usize];
            if (s.disc, s.track) < (f.disc, f.track) {
                g.first = i as u32;
            }
            self.album_of.push(a);
        }
    }

    pub fn album(&self, song: u32) -> &Group {
        &self.albums[self.album_of[song as usize] as usize]
    }

    /// Canción de la que sale la portada de `song` (la primera de su álbum) y clave de su miniatura.
    pub fn cover_of(&self, song: u32) -> (u32, u64) {
        let i = if self.songs[song as usize].album.is_empty() { song } else { self.album(song).first };
        (i, self.songs[i as usize].stamp())
    }

    /// Miniaturas que siguen haciendo falta (las demás se borran).
    pub fn covers(&self) -> HashSet<u64> {
        (0..self.songs.len() as u32).map(|i| self.cover_of(i).1).collect()
    }

    /// Canciones que casan con todas las palabras de `q`.
    fn matches(&self, i: u32, words: &[String]) -> bool {
        words.iter().all(|w| self.songs[i as usize].key.contains(w.as_str()))
    }

    /// Canciones del grupo `id` de `by` (en `Songs`, todas), filtradas. En `Folders`, solo las que
    /// están directamente en la carpeta, salvo con texto de búsqueda.
    pub fn list(&self, by: By, id: &str, q: &str) -> Vec<u32> {
        let words: Vec<String> = fold(q).split_whitespace().map(str::to_string).collect();
        let inside = |i: u32| -> bool {
            let s = &self.songs[i as usize];
            match by {
                By::Songs | By::Listed => true,
                By::Albums => self.album(i).id == id,
                By::Artists => fold(artist_of(s)) == id,
                By::Genres => genres_of(s).any(|g| fold(g) == id),
                By::Folders if words.is_empty() => s.dir() == id,
                By::Folders => within(&s.path, id),
            }
        };
        let mut v: Vec<u32> = (0..self.songs.len() as u32).filter(|&i| self.matches(i, &words) && inside(i)).collect();
        // Orden natural: artista, año, álbum, disco y pista; en una carpeta, el nombre del fichero.
        match by {
            By::Listed => {}
            By::Folders => v.sort_by_cached_key(|&i| fold(&self.songs[i as usize].path)),
            By::Albums => v.sort_by_cached_key(|&i| (self.songs[i as usize].disc, self.songs[i as usize].track, fold(&self.songs[i as usize].path))),
            By::Songs => v.sort_by_cached_key(|&i| fold(self.songs[i as usize].name())),
            _ => v.sort_by_cached_key(|&i| {
                let s = &self.songs[i as usize];
                (fold(artist_of(s)), self.album(i).year, fold(&s.album), s.disc, s.track, fold(s.name()))
            }),
        }
        v
    }

    /// Todas las canciones de una carpeta y sus subcarpetas.
    pub fn under(&self, dir: &str) -> Vec<u32> {
        let mut v: Vec<u32> = (0..self.songs.len() as u32).filter(|&i| within(&self.songs[i as usize].path, dir)).collect();
        v.sort_by_cached_key(|&i| fold(&self.songs[i as usize].path));
        v
    }

    /// Álbumes, artistas o géneros con alguna canción que case con `q`, por nombre (los que no
    /// tienen, al final).
    pub fn groups(&self, by: By, q: &str) -> Vec<Group> {
        let words: Vec<String> = fold(q).split_whitespace().map(str::to_string).collect();
        let hits = (0..self.songs.len() as u32).filter(|&i| self.matches(i, &words));
        let mut v: Vec<Group> = match by {
            By::Albums => {
                let on: HashSet<u32> = hits.map(|i| self.album_of[i as usize]).collect();
                on.into_iter().map(|a| self.albums[a as usize].clone()).collect()
            }
            By::Artists | By::Genres => {
                let mut m: HashMap<String, (Group, HashSet<u32>)> = HashMap::new();
                for i in hits {
                    let s = &self.songs[i as usize];
                    let mut put = |name: &str| {
                        let id = fold(name);
                        let e = m.entry(id.clone()).or_insert_with(|| (Group { id, name: name.into(), artist: String::new(), year: 0, songs: 0, albums: 0, dur: 0.0, first: i }, HashSet::new()));
                        e.0.songs += 1;
                        e.0.dur += s.dur as f64;
                        if !s.album.is_empty() {
                            e.1.insert(self.album_of[i as usize]);
                        }
                    };
                    if by == By::Artists { put(artist_of(s)) } else { genres_of(s).for_each(&mut put) }
                }
                m.into_values()
                    .map(|(mut g, a)| {
                        g.albums = a.len() as u32;
                        g
                    })
                    .collect()
            }
            By::Songs | By::Folders | By::Listed => Vec::new(),
        };
        v.sort_by_cached_key(|g| (g.name.is_empty(), fold(&g.name), fold(&g.artist), g.id.clone()));
        v
    }

    /// Subcarpetas de `dir` con música (`""` = las carpetas elegidas, `roots`).
    pub fn folders(&self, roots: &[String], dir: &str) -> Vec<Group> {
        let mut m: HashMap<&str, Group> = HashMap::new();
        let mut put = |id, i: u32, s: &Song| {
            let g = m.entry(id).or_insert_with(|| Group { id: id.into(), name: if dir.is_empty() { id.into() } else { file_name(id).into() }, artist: String::new(), year: 0, songs: 0, albums: 0, dur: 0.0, first: i });
            g.songs += 1;
            g.dur += s.dur as f64;
        };
        for (i, s) in self.songs.iter().enumerate() {
            if dir.is_empty() {
                if let Some(r) = roots.iter().find(|r| within(&s.path, r)) {
                    put(r, i as u32, s);
                }
            } else if within(&s.path, dir) {
                let from = dir.trim_end_matches(['/', '\\']).len() + 1;
                if let Some(e) = s.path[from..].find(['/', '\\']) {
                    put(&s.path[..from + e], i as u32, s);
                }
            }
        }
        // Una carpeta elegida sin música también se ve: si no, no habría cómo quitarla.
        if dir.is_empty() {
            for r in roots {
                m.entry(r).or_insert_with(|| Group { id: r.clone(), name: r.clone(), artist: String::new(), year: 0, songs: 0, albums: 0, dur: 0.0, first: u32::MAX });
            }
        }
        let mut v: Vec<Group> = m.into_values().collect();
        v.sort_by_cached_key(|g| fold(&g.name));
        v
    }
}

/// Añade una carpeta: sobra si ya está dentro de otra, y sustituye a las que contiene.
pub fn add_root(roots: &mut Vec<String>, new: &str) -> bool {
    if roots.iter().any(|r| within(new, r)) {
        return false;
    }
    roots.retain(|r| !within(r, new));
    roots.push(new.into());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &str, title: &str, artist: &str, aa: &str, album: &str, n: u16) -> Song {
        let t = Tags { title: title.into(), artist: artist.into(), album_artist: aa.into(), album: album.into(), genre: "Rock; Pop".into(), year: 1997, track: n, disc: 1, dur: 60.0 };
        make(path, 1, 1, t, &mut Pool::default())
    }

    #[test]
    fn index_round_trip() {
        let v = vec![song("C:\\m\\a\tb.mp3", "Línea\n2", "Björk", "", "Canción \\ total", 3), song("/m/x.flac", "", "", "", "", 0)];
        assert_eq!(from_text(&to_text(&v)), v);
        assert_eq!(v[1].name(), "x");
        assert!(from_text("otra cosa\n").is_empty());
    }

    #[test]
    fn albums_are_not_mixed_nor_split() {
        let l = Library::new(vec![
            song("/m/Uno/CD1/1.mp3", "a", "X", "", "Grandes éxitos", 2),
            song("/m/Uno/CD2/1.mp3", "b", "X", "", "Grandes Exitos", 1),
            song("/m/Dos/1.mp3", "c", "Y", "", "Grandes éxitos", 1),
            song("/m/Rec/1.mp3", "d", "P", "", "Verano", 1),
            song("/m/Rec/2.mp3", "e", "Q", "", "Verano", 2),
            song("/m/Rec2/2.mp3", "f", "P feat. Q", "P", "Disco", 1),
        ]);
        let a = l.groups(By::Albums, "");
        assert_eq!(a.iter().map(|g| (g.name.as_str(), g.artist.as_str(), g.songs)).collect::<Vec<_>>(), [("Disco", "P", 1), ("Grandes éxitos", "X", 2), ("Grandes éxitos", "Y", 1), ("Verano", VARIOUS, 2)]);
        assert_eq!(l.groups(By::Artists, "").iter().map(|g| (g.name.as_str(), g.songs, g.albums)).collect::<Vec<_>>(), [("P", 2, 2), ("Q", 1, 1), ("X", 2, 1), ("Y", 1, 1)]);
        assert_eq!(l.groups(By::Genres, "").len(), 2);
        assert_eq!(l.groups(By::Albums, "exitos y").len(), 1, "sin tildes y todas las palabras");
        assert_eq!(l.list(By::Artists, "p", "").len(), 2);
        assert_eq!(l.list(By::Songs, "", "verano").len(), 2);
    }

    #[test]
    fn folder_tree() {
        let roots = vec!["/m".to_string(), "/vacia".to_string()];
        let l = Library::new(vec![song("/m/a/1.mp3", "1", "", "", "", 1), song("/m/a/b/2.mp3", "2", "", "", "", 1), song("/m/3.mp3", "3", "", "", "", 1)]);
        let top = l.folders(&roots, "");
        assert_eq!(top.iter().map(|g| (g.id.as_str(), g.songs)).collect::<Vec<_>>(), [("/m", 3), ("/vacia", 0)]);
        assert_eq!(l.folders(&roots, "/m").iter().map(|g| (g.name.as_str(), g.songs)).collect::<Vec<_>>(), [("a", 2)]);
        assert_eq!(l.list(By::Folders, "/m", "").len(), 1);
        assert_eq!(l.under("/m/a").len(), 2);
        assert!(!within("/musica/x", "/m"));
        let mut r = vec!["/m/a".to_string()];
        assert!(add_root(&mut r, "/m") && r == ["/m"] && !add_root(&mut r, "/m/b"));
    }

    /// Lee lo nuevo, no relee lo que no cambia, quita lo borrado y conserva lo desconectado.
    #[test]
    fn scan_is_incremental() {
        let base = std::env::temp_dir().join(format!("kinamp-lib-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        for p in [a.join("1.mp3"), a.join("sub/2.mp3"), a.join("nota.txt"), b.join("3.mp3")] {
            std::fs::write(p, "x").unwrap();
        }
        let roots = [a.clone(), b.clone()];
        let reads = std::cell::Cell::new(0);
        let read = |_: &Path| {
            reads.set(reads.get() + 1);
            Tags::default()
        };
        let go = |old: Vec<Song>| scan(&roots, old, &["mp3"], &read, &AtomicBool::new(false), &|_| {}, &mut |_| {});
        let v = go(Vec::new());
        assert_eq!((v.len(), reads.get()), (3, 3));
        let v = go(v);
        assert_eq!((v.len(), reads.get()), (3, 3), "sin cambios no se lee nada");
        std::fs::write(a.join("1.mp3"), "más largo").unwrap();
        std::fs::remove_file(a.join("sub/2.mp3")).unwrap();
        std::fs::remove_dir_all(&b).unwrap();
        let v = go(v);
        assert_eq!((v.len(), reads.get()), (2, 4));
        assert_eq!(v.iter().filter(|s| s.away).count(), 1, "la carpeta que falta conserva sus canciones");
        let _ = std::fs::remove_dir_all(base);
    }

    /// Lee las etiquetas de ficheros reales y mide el índice con muchas canciones:
    /// `cargo test -p kinamp-app --release library_scale -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn library_scale() {
        let gen_ = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gen");
        for f in ["tone.mp3", "tone.flac", "tone.ogg", "tone.opus", "tone.wav", "chirp.wma"] {
            println!("{f}: {:?}", read_tags(&gen_.join(f)));
        }
        let v: Vec<Song> = (0..50_000u32)
            .map(|i| song(&format!("D:\\Música\\Artista {}\\Álbum número {}\\{:02} - Canción de prueba {i}.flac", i % 900, i / 12, i % 12), &format!("Canción de prueba {i}"), &format!("Artista {}", i % 900), "", &format!("Álbum número {}", i / 12), (i % 12) as u16))
            .collect();
        let t = Instant::now();
        let s = to_text(&v);
        println!("escribir {:.0} ms, {:.1} MB", t.elapsed().as_secs_f64() * 1e3, s.len() as f64 / 1e6);
        let t = Instant::now();
        let v = from_text(&s);
        println!("leer {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        let l = Library::new(v);
        println!("agrupar {:.0} ms ({} álbumes)", t.elapsed().as_secs_f64() * 1e3, l.albums.len());
        for (by, q) in [(By::Songs, ""), (By::Songs, "prueba 77"), (By::Albums, ""), (By::Artists, "")] {
            let t = Instant::now();
            let n = if by == By::Songs { l.list(by, "", q).len() } else { l.groups(by, q).len() };
            println!("{by:?} «{q}»: {n} en {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
        }
        let heap: usize = l.songs.iter().map(|s| size_of::<Song>() + s.path.len() + s.title.len() + s.key.len() + 48).sum();
        println!("memoria de las canciones ≈ {:.1} MB", heap as f64 / 1e6);
    }

    #[test]
    fn years() {
        assert_eq!((year_of("2004-05-21"), year_of("21/05/04"), year_of(""), year_of("(1999)")), (2004, 0, 0, 1999));
    }
}
