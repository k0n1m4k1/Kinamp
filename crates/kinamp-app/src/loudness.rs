//! Caché persistente de medidas EBU R128 para pistas sin etiquetas ReplayGain.
//!
//! `loudness.tsv` en el directorio de configuración: ruta, tamaño, mtime (s),
//! ganancia RG (dB, ref. −18 LUFS), pico de muestra. Una entrada vale mientras
//! tamaño y mtime coincidan. Un hilo mide de una en una (decodificación completa).

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, RwLock};

use kinamp_core::{InputConfig, PluginRegistry, ReplayGain};
use kinamp_dsp::loudness::{Loudness, RG_REFERENCE_LUFS};
use kinamp_engine::LoudnessLookup;

#[derive(Clone, Copy)]
struct Entry {
    size: u64,
    mtime: u64,
    gain: f64,
    peak: f64,
}

type Map = Arc<RwLock<HashMap<PathBuf, Entry>>>;

pub struct LoudnessCache {
    map: Map,
    tx: Sender<(PathBuf, InputConfig)>,
}

fn stamp(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((m.len(), t))
}

fn file() -> PathBuf {
    crate::config::config_dir().join("loudness.tsv")
}

fn lookup(map: &Map, p: &Path) -> Option<ReplayGain> {
    let e = *map.read().unwrap().get(p)?;
    (stamp(p)? == (e.size, e.mtime)).then_some(ReplayGain { track_gain: Some(e.gain), track_peak: Some(e.peak), ..Default::default() })
}

impl LoudnessCache {
    pub fn new(reg: PluginRegistry) -> LoudnessCache {
        let mut m = HashMap::new();
        if let Ok(s) = std::fs::read_to_string(file()) {
            for l in s.lines() {
                let f: Vec<&str> = l.split('\t').collect();
                if let [p, a, b, c, d] = f[..]
                    && let (Ok(size), Ok(mtime), Ok(gain), Ok(peak)) = (a.parse(), b.parse(), c.parse(), d.parse())
                {
                    m.insert(PathBuf::from(p), Entry { size, mtime, gain, peak });
                }
            }
        }
        let map: Map = Arc::new(RwLock::new(m));
        let (tx, rx) = channel::<(PathBuf, InputConfig)>();
        let wmap = map.clone();
        std::thread::Builder::new()
            .name("kinamp-r128".into())
            .spawn(move || {
                while let Ok((p, icfg)) = rx.recv() {
                    if lookup(&wmap, &p).is_some() {
                        continue;
                    }
                    let Some((size, mtime)) = stamp(&p) else { continue };
                    let Some(e) = measure(&reg, &p, &icfg) else { continue };
                    let (gain, peak) = e;
                    wmap.write().unwrap().insert(p.clone(), Entry { size, mtime, gain, peak });
                    let s = p.to_string_lossy();
                    if !s.contains(['\t', '\n']) {
                        let _ = std::fs::create_dir_all(crate::config::config_dir());
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file()) {
                            let _ = writeln!(f, "{s}\t{size}\t{mtime}\t{gain:.2}\t{peak:.6}");
                        }
                    }
                }
            })
            .ok();
        LoudnessCache { map, tx }
    }

    pub fn lookup_fn(&self) -> LoudnessLookup {
        let m = self.map.clone();
        Arc::new(move |p: &Path| lookup(&m, p))
    }

    /// Encola la medida (se ignora si ya está en caché o la pista trae etiquetas).
    pub fn request(&self, p: &Path, icfg: InputConfig) {
        // Mismo criterio que el BPM: sin streaming, Spotify, FM ni CD.
        if crate::tempo::analyzable(p) && lookup(&self.map, p).is_none() {
            let _ = self.tx.send((p.to_path_buf(), icfg));
        }
    }
}

/// (ganancia dB, pico) de la pista completa; `None` si tiene etiquetas o no se puede medir.
fn measure(reg: &PluginRegistry, p: &Path, icfg: &InputConfig) -> Option<(f64, f64)> {
    let mut dec = reg.input_for(p)?.open(p, icfg).ok()?;
    if !dec.info().rg.is_empty() {
        return None;
    }
    let spec = dec.spec();
    let mut m = Loudness::new(spec.sample_rate as f64, spec.channels as usize);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if dec.read(&mut buf).ok()? == 0 {
            break;
        }
        m.push(&buf);
    }
    Some((RG_REFERENCE_LUFS - m.integrated()?, m.peak()))
}
