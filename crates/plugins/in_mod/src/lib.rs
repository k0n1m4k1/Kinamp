//! Plugin de entrada de módulos tracker (MOD, XM, S3M, IT) con `xmrs` + `xmrsplayer`.
//!
//! Ajustes de calidad (la librería expone pocos; todo lo demás es fijo):
//! - Frecuencia de render = `InputConfig.synth_rate` (0 → 48000); el player trabaja
//!   directamente a esa frecuencia, sin remuestreo posterior.
//! - Interpolación: lineal (Q1.15). Es la única que implementa `xmrsplayer` 0.15
//!   (`state_sample.rs`); no hay cúbica/sinc configurable.
//! - Salida: `i16` (mezcla interna en i32, ganancia final Q9.39 y saturación a 16 bit).
//!   No hay ruta en coma flotante pública; se convierte a f64 dividiendo entre 32768.
//! - Polifonía: pool de 256 voces (`DEFAULT_VOICE_POOL_CAPACITY`, igual que
//!   `MAX_VOICES` de Schism). El autor recomienda subirlo solo con evidencia (NNA masivo).
//! - Amplificación = unidad (defecto) para no saturar el i16 interno; `HumanizeMode`
//!   desactivado (defecto, reproducción ciclo-exacta).
//! - `max_loop_count = 1`: una sola pasada; la canción termina en vez de repetirse.
//!
//! Desviación conocida de fidelidad (verificada en el test `mod_pitch_duration_title`):
//! `xmrs` 0.15 convierte el period de cada celda MOD a nota y la vuelve a pasar a period
//! con su tabla "concert pitch" (`AMIGA_C0_PERIOD = 6779`, no la de ProTracker, 6848;
//! `xmrs/src/core/fixed/tables.rs`). Resultado: C-2 suena con period ≈424 en lugar de 428
//! → +0,94 % (+16 cents) respecto a un Amiga PAL. No es configurable por API.
//!
//! Formatos: MOD (familia ProTracker), XM, S3M (incl. instrumentos OPL), IT.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use kinamp_core::{Decoder, InputConfig, InputPlugin, Result, StreamSpec, TrackInfo, err};
use xmrs::prelude::Module;
use xmrsplayer::prelude::XmrsPlayer;

const DEFAULT_RATE: u32 = 48_000;
/// Frames por llamada a `read`.
const CHUNK: usize = 1024;
/// Tope de seguridad contra módulos que nunca terminan (saltos de patrón patológicos).
const MAX_SECONDS: f64 = 3600.0;

/// Etiquetas ProTracker y derivados en el offset 1080 (0x438).
const MOD_TAGS: &[&[u8; 4]] = &[
    b"M.K.", b"M!K!", b"M&K!", b"FLT4", b"FLT8", b"4CHN", b"6CHN", b"8CHN", b"OCTA", b"CD81",
    b"FEST", b"NSMS", b"LARD", b"PATT", b"EXO4", b"N.T.",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Mod,
    Xm,
    S3m,
    It,
}

impl Format {
    pub fn codec(self) -> &'static str {
        match self {
            Format::Mod => "MOD",
            Format::Xm => "XM",
            Format::S3m => "S3M",
            Format::It => "IT",
        }
    }
}

fn is_mod_tag(t: &[u8]) -> bool {
    if t.len() < 4 {
        return false;
    }
    // "xCHN" (1..9 canales), "xxCH" (10..32), "TDZx" (TakeTracker).
    MOD_TAGS.iter().any(|m| m[..] == t[..4])
        || (t[0].is_ascii_digit() && &t[1..4] == b"CHN")
        || (t[0].is_ascii_digit() && t[1].is_ascii_digit() && &t[2..4] == b"CH")
        || (&t[..3] == b"TDZ" && t[3].is_ascii_digit())
}

/// Formato por magic bytes; `None` si no hay firma reconocible.
pub fn detect(data: &[u8]) -> Option<Format> {
    if data.starts_with(b"Extended Module:") {
        Some(Format::Xm)
    } else if data.starts_with(b"IMPM") {
        Some(Format::It)
    } else if data.get(44..48) == Some(b"SCRM") {
        Some(Format::S3m)
    } else if data.get(1080..1084).is_some_and(is_mod_tag) {
        Some(Format::Mod)
    } else {
        None
    }
}

fn format_from_ext(path: &Path) -> Option<Format> {
    let e = path.extension()?.to_str()?.to_ascii_lowercase();
    match e.as_str() {
        "mod" => Some(Format::Mod),
        "xm" => Some(Format::Xm),
        "s3m" => Some(Format::S3m),
        "it" => Some(Format::It),
        _ => None,
    }
}

/// Carga con el importador del formato detectado (magic, si no extensión). Evita que el
/// autodetector de `xmrs` (que acepta casi cualquier cosa como MOD de 15 muestras, o
/// prueba DW/SID) interprete mal el fichero.
pub fn load(data: &[u8], path: &Path) -> Result<(Module, Format)> {
    let fmt = detect(data)
        .or_else(|| format_from_ext(path))
        .ok_or_else(|| err!("módulo: formato no reconocido"))?;
    let m = match fmt {
        Format::Mod => Module::load_mod(data),
        Format::Xm => Module::load_xm(data),
        Format::S3m => Module::load_s3m(data),
        Format::It => Module::load_it(data),
    }
    .map_err(|e| err!("{}: {e}", fmt.codec()))?;
    Ok((m, fmt))
}

pub struct ModPlugin;

pub fn plugin() -> Arc<dyn InputPlugin> {
    Arc::new(ModPlugin)
}

fn rate(cfg: &InputConfig) -> u32 {
    if cfg.synth_rate == 0 {
        DEFAULT_RATE
    } else {
        cfg.synth_rate
    }
}

impl InputPlugin for ModPlugin {
    fn id(&self) -> &'static str {
        "in_mod"
    }
    fn name(&self) -> &'static str {
        "Módulos tracker (xmrsplayer)"
    }
    fn description(&self) -> &'static str {
        "MOD/XM/S3M/IT con xmrs + xmrsplayer (MIT). Afinación medida: +16 cents          respecto a ProTracker PAL (pendiente de decisión)."
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["mod", "xm", "s3m", "it"]
    }
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        // La cabecera tiene ≤64 B: XM, IT y S3M (offset 44) caben; MOD está en 1080.
        if header.starts_with(b"Extended Module:")
            || header.starts_with(b"IMPM")
            || header.get(44..48) == Some(b"SCRM")
        {
            return 100;
        }
        let ext = kinamp_core::has_extension(path, self.extensions());
        if (format_from_ext(path) == Some(Format::Mod) || !ext)
            && let Some(tag) = read_at(path, 1080, 4)
            && is_mod_tag(&tag)
        {
            return if ext { 100 } else { 80 };
        }
        // MOD de 15 muestras (Soundtracker) no tiene firma: solo por extensión.
        if ext { 40 } else { 0 }
    }
    fn open(&self, path: &Path, cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let data = fs::read(path)?;
        let (module, fmt) = load(&data, path)?;
        Ok(Box::new(ModDecoder::new(
            module,
            fmt,
            rate(cfg),
            data.len() as u64,
        )))
    }
}

fn read_at(path: &Path, off: u64, n: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut b = vec![0u8; n];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

// ---------------------------------------------------------------- decoder

pub struct ModDecoder {
    // ORDEN DE CAMPOS = ORDEN DE DROP: `player` toma prestado `*module` y debe
    // destruirse antes que él.
    player: XmrsPlayer<'static>,
    module: Box<Module>,
    sr: u32,
    info: TrackInfo,
    max_frames: u64,
    frames: u64,
    ended: bool,
    /// `Some(idx)` tras un seek: índice de timeline mínimo esperado. Ver `read`.
    seek_floor: Option<usize>,
}

impl ModDecoder {
    pub fn new(module: Module, fmt: Format, sr: u32, file_len: u64) -> Self {
        let module = Box::new(module);
        // SAFETY: `module` vive en el heap (dirección estable aunque se mueva la Box) y
        // nunca se muta ni se libera mientras `player` exista: el campo es privado, no se
        // reasigna y se declara después de `player`, así que se libera después.
        let mref: &'static Module = unsafe { &*(module.as_ref() as *const Module) };
        let mut player = XmrsPlayer::new(mref, sr, 0);
        player.set_max_loop_count(1);
        let dur = player.duration_seconds();
        let title = Some(
            module
                .name
                .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                .to_owned(),
        )
        .filter(|s| !s.is_empty());
        let info = TrackInfo {
            title,
            artist: None,
            album: None,
            duration: (dur > 0.0).then_some(dur),
            bitrate_kbps: (dur > 0.0)
                .then(|| (file_len as f64 * 8.0 / dur / 1000.0).round() as u32),
            sample_rate: sr,
            channels: 2,
            bits_per_sample: None,
            codec: fmt.codec().into(),
            rg: Default::default(),
            ..Default::default()
        };
        Self {
            player,
            module,
            sr,
            info,
            max_frames: (MAX_SECONDS * f64::from(sr)) as u64,
            frames: 0,
            ended: false,
            seek_floor: None,
        }
    }

    pub fn module(&self) -> &Module {
        &self.module
    }
}

impl Decoder for ModDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec {
            sample_rate: self.sr,
            channels: 2,
        }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        if self.ended {
            return Ok(0);
        }
        const K: f64 = 1.0 / 32768.0;
        out.reserve(2 * CHUNK);
        let mut n = 0;
        while n < CHUNK {
            if self.frames >= self.max_frames {
                self.ended = true;
                break;
            }
            match self.player.sample(true) {
                Some((l, r)) => {
                    // xmrsplayer 0.15 detecta el fin de canción por filas ya visitadas; tras
                    // `seek_seconds` las filas anteriores al destino no constan como visitadas
                    // y al acabar vuelve a la fila 0 y reproduce de nuevo hasta el destino
                    // (verificado: seek a 2,88 s → 7,68 s de audio en vez de 4,80 s). La
                    // timeline está linealizada en orden de reproducción, así que un índice
                    // que retrocede tras un seek = la canción ha dado la vuelta → fin.
                    if let Some(floor) = self.seek_floor {
                        let tl = self.player.timeline_index();
                        if tl < floor {
                            self.ended = true;
                            break;
                        }
                        self.seek_floor = Some(tl);
                    }
                    out.push(f64::from(l) * K);
                    out.push(f64::from(r) * K);
                    n += 1;
                    self.frames += 1;
                }
                None => {
                    self.ended = true;
                    break;
                }
            }
        }
        Ok(n)
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        // `seek_seconds` salta al inicio de la fila que contiene `secs` (granularidad =
        // 1 fila, 0,02–0,5 s según speed/BPM). +1 µs evita que el redondeo de la suma de
        // filas (p. ej. 25 × 0,12 = 2,9999…) haga caer en la fila anterior.
        let target = secs.max(0.0);
        if !self.player.seek_seconds(target + 1e-6) {
            return Err(err!("módulo: seek imposible (canción sin filas)"));
        }
        self.ended = false;
        self.seek_floor = Some(self.player.timeline_index());
        let row_start = self.player.position_seconds();
        // Precisión de muestra: se renderiza y descarta el resto de la fila (≤ 1 fila).
        let skip = ((target - row_start).max(0.0) * f64::from(self.sr)).round() as u64;
        let mut skipped = 0u64;
        while skipped < skip && self.player.sample(true).is_some() {
            skipped += 1;
        }
        let pos = row_start + skipped as f64 / f64::from(self.sr);
        self.frames = (pos * f64::from(self.sr)) as u64;
        Ok(pos)
    }
}

#[cfg(test)]
mod tests;

kinamp_core::export_plugins!(input: plugin());
