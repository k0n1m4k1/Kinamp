//! Playlist: modelo compartido GUI ↔ motor, orden aleatorio, repetición, M3U y
//! lectura de metadatos en segundo plano.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use kinamp_core::{InputConfig, PluginRegistry, TrackInfo};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub duration: Option<f64>,
    pub selected: bool,
}

#[derive(Default)]
pub struct Playlist {
    pub items: Vec<Entry>,
    /// Índice de la pista en reproducción (la que suena).
    pub current: Option<usize>,
    /// Índice de la última pista entregada al motor (puede ir por delante de `current`).
    pub queued: Option<usize>,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Orden aleatorio (permutación) y posición en él.
    order: Vec<usize>,
    seed: u64,
}

impl Playlist {
    fn rand(&mut self) -> u64 {
        // splitmix64
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn reshuffle(&mut self) {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        }
        let n = self.items.len();
        self.order = (0..n).collect();
        for i in (1..n).rev() {
            let j = (self.rand() % (i as u64 + 1)) as usize;
            self.order.swap(i, j);
        }
    }

    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let mut added = Vec::new();
        for p in paths {
            let title = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            added.push(p.clone());
            self.items.push(Entry { path: p, title, duration: None, selected: false });
        }
        if self.shuffle {
            self.reshuffle();
        }
        added
    }

    pub fn remove_selected(&mut self) {
        let cur_path = self.current.and_then(|i| self.items.get(i)).map(|e| e.path.clone());
        self.items.retain(|e| !e.selected);
        self.current = cur_path.and_then(|p| self.items.iter().position(|e| e.path == p));
        self.queued = self.current;
        if self.shuffle {
            self.reshuffle();
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current = None;
        self.queued = None;
        self.order.clear();
    }

    /// Siguiente índice desde `from` según shuffle/repeat. `manual` = botón Next
    /// (con Repeat One avanza igualmente).
    pub fn next_index(&mut self, from: Option<usize>, manual: bool) -> Option<usize> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        if self.repeat == Repeat::One && !manual {
            return from.or(Some(0));
        }
        if self.shuffle {
            if self.order.len() != n {
                self.reshuffle();
            }
            let pos = from.and_then(|f| self.order.iter().position(|&x| x == f));
            return match pos {
                None => Some(self.order[0]),
                Some(p) if p + 1 < n => Some(self.order[p + 1]),
                Some(_) if self.repeat != Repeat::Off || manual => {
                    self.reshuffle();
                    Some(self.order[0])
                }
                Some(_) => None,
            };
        }
        match from {
            None => Some(0),
            Some(i) if i + 1 < n => Some(i + 1),
            Some(_) if self.repeat == Repeat::All || manual => Some(0),
            Some(_) => None,
        }
    }

    pub fn prev_index(&mut self, from: Option<usize>) -> Option<usize> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        if self.shuffle && self.order.len() == n {
            let pos = from.and_then(|f| self.order.iter().position(|&x| x == f)).unwrap_or(0);
            return Some(self.order[(pos + n - 1) % n]);
        }
        Some(from.map(|i| (i + n - 1) % n).unwrap_or(0))
    }

    pub fn total_duration(&self) -> (f64, bool) {
        let mut t = 0.0;
        let mut all = true;
        for e in &self.items {
            match e.duration {
                Some(d) => t += d,
                None => all = false,
            }
        }
        (t, all)
    }

    pub fn sort_by_title(&mut self) {
        let cur = self.current.and_then(|i| self.items.get(i)).map(|e| e.path.clone());
        self.items.sort_by_key(|a| a.title.to_lowercase());
        self.current = cur.and_then(|p| self.items.iter().position(|e| e.path == p));
        self.queued = self.current;
    }

    pub fn sort_by_path(&mut self) {
        let cur = self.current.and_then(|i| self.items.get(i)).map(|e| e.path.clone());
        self.items.sort_by(|a, b| a.path.cmp(&b.path));
        self.current = cur.and_then(|p| self.items.iter().position(|e| e.path == p));
        self.queued = self.current;
    }
}

/// M3U extendido (UTF-8). Rutas relativas a la carpeta del fichero si es posible.
pub fn save_m3u(path: &Path, items: &[Entry]) -> std::io::Result<()> {
    let base = path.parent().unwrap_or(Path::new("."));
    let mut s = String::from("#EXTM3U\n");
    for e in items {
        let secs = e.duration.map(|d| d.round() as i64).unwrap_or(-1);
        s.push_str(&format!("#EXTINF:{secs},{}\n", e.title));
        let rel = e.path.strip_prefix(base).unwrap_or(&e.path);
        s.push_str(&rel.to_string_lossy());
        s.push('\n');
    }
    std::fs::write(path, s)
}

pub fn load_m3u(path: &Path) -> std::io::Result<Vec<PathBuf>> {
    let base = path.parent().unwrap_or(Path::new("."));
    let bytes = std::fs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let p = PathBuf::from(l);
            if p.is_absolute() || kinamp_core::is_url(&p) { p } else { base.join(p) }
        })
        .collect())
}

/// Expande carpetas (recursivo) y filtra por extensiones soportadas; ordena por ruta.
pub fn expand(paths: &[PathBuf], exts: &[&str]) -> Vec<PathBuf> {
    fn walk(p: &Path, exts: &[&str], out: &mut Vec<PathBuf>, depth: u32) {
        if depth > 16 {
            return;
        }
        if kinamp_core::is_url(p) {
            out.push(p.to_path_buf());
        } else if p.is_dir() {

            let Ok(rd) = std::fs::read_dir(p) else { return };
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            for c in v {
                walk(&c, exts, out, depth + 1);
            }
        } else if kinamp_core::has_extension(p, exts) {
            out.push(p.to_path_buf());
        }
    }
    let mut out = Vec::new();
    for p in paths {
        if kinamp_core::has_extension(p, &["m3u", "m3u8"]) {
            if let Ok(v) = load_m3u(p) {
                out.extend(v);
            }
        } else {
            walk(p, exts, &mut out, 0);
        }
    }
    out
}

/// Lector de metadatos en un hilo: evita bloquear la UI con ficheros grandes.
pub struct InfoLoader {
    tx: Sender<PathBuf>,
    pub rx: Receiver<(PathBuf, Result<TrackInfo, String>)>,
    pub cache: HashMap<PathBuf, TrackInfo>,
}

impl InfoLoader {
    pub fn new(reg: PluginRegistry, cfg: Arc<Mutex<InputConfig>>, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, jobs) = channel::<PathBuf>();
        let (rtx, rx) = channel();
        std::thread::Builder::new()
            .name("kinamp-info".into())
            .spawn(move || {
                while let Ok(p) = jobs.recv() {
                    let cfg = cfg.lock().unwrap().clone();
                    let r = match reg.input_for(&p) {
                        // Sin la carátula (hasta 16 MiB): la caché guarda la info de TODA la
                        // lista. La de la pista que suena llega aparte, con el estado del motor.
                        Some(pl) => pl.read_info(&p, &cfg).map(|mut i| {
                            i.cover = None;
                            i
                        }).map_err(|e| e.to_string()),
                        None => Err("formato no soportado".into()),
                    };
                    if rtx.send((p, r)).is_err() {
                        break;
                    }
                    wake();
                }
            })
            .expect("hilo de metadatos");
        InfoLoader { tx, rx, cache: HashMap::new() }
    }

    pub fn request(&self, p: PathBuf) {
        let _ = self.tx.send(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(n: usize) -> Playlist {
        let mut p = Playlist::default();
        p.add((0..n).map(|i| PathBuf::from(format!("{i}.mp3"))));
        p
    }

    #[test]
    fn sequential_and_repeat() {
        let mut p = pl(3);
        assert_eq!(p.next_index(None, false), Some(0));
        assert_eq!(p.next_index(Some(2), false), None);
        assert_eq!(p.next_index(Some(2), true), Some(0));
        p.repeat = Repeat::All;
        assert_eq!(p.next_index(Some(2), false), Some(0));
        p.repeat = Repeat::One;
        assert_eq!(p.next_index(Some(1), false), Some(1));
        assert_eq!(p.next_index(Some(1), true), Some(2));
        assert_eq!(p.prev_index(Some(0)), Some(2));
    }

    #[test]
    fn shuffle_visits_all_once() {
        let mut p = pl(50);
        p.shuffle = true;
        p.reshuffle();
        let mut seen = vec![false; 50];
        let mut cur = None;
        for _ in 0..50 {
            cur = p.next_index(cur, false);
            let i = cur.unwrap();
            assert!(!seen[i]);
            seen[i] = true;
        }
        assert_eq!(p.next_index(cur, false), None);
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn m3u_roundtrip() {
        let dir = std::env::temp_dir().join("kinamp_m3u");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let items = vec![
            Entry { path: dir.join("sub").join("a b.flac"), title: "A B".into(), duration: Some(61.4), selected: false },
            Entry { path: PathBuf::from(if cfg!(windows) { "C:\\x\\ñ.mp3" } else { "/x/ñ.mp3" }), title: "ñ".into(), duration: None, selected: false },
        ];
        let f = dir.join("l.m3u8");
        save_m3u(&f, &items).unwrap();
        let back = load_m3u(&f).unwrap();
        assert_eq!(back, vec![items[0].path.clone(), items[1].path.clone()]);
        assert!(std::fs::read_to_string(&f).unwrap().contains("#EXTINF:61,A B"));
    }
}
