//! `in_cdaudio`: CD de audio (CDDA) con metadatos de CDDB (gnudb) y CD-Text.
//!
//! - Direcciones: `cdda://D/3` (Windows), `cdda://sr0/3` (Linux) o `cdda://disk4/3` (macOS:
//!   disco montado por el sistema, ver [`cddafs`]) = pista 3; `cdda://D` = el
//!   disco entero (contenedor: [`InputPlugin::expand`] da sus pistas de audio). `cdda://` sin
//!   unidad = la unidad por defecto. En Windows también `D:\Track03.cda` (lo que muestra el
//!   Explorador: RIFF «CDDA» de 44 B con el número de pista).
//! - Lectura digital por bloques de 27 sectores (63 504 B < 64 KiB, límite de transferencia
//!   habitual), 44,1 kHz, 16 bit, estéreo. Sector con error: se reintenta 2 veces y luego
//!   se rellena con silencio (aviso por stderr). `seek` exacto a la muestra.
//! - Metadatos, por orden: caché en disco `<config>/cdaudio/<discid>.txt` → CDDB (gnudb, si
//!   está activado) → CD-Text (Windows) → «Pista N». Se recuerdan en memoria por disc ID.

// macOS; en las pruebas se compila en todos los sistemas (solo usa `std::fs`).
#[cfg(any(target_os = "macos", test))]
pub mod cddafs;
pub mod cddb;
pub mod cdtext;
pub mod drive;
pub mod toc;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use kinamp_core::{Decoder, DirEntry, InputConfig, InputPlugin, Result, SettingDef, SettingKind, StreamSpec, TrackInfo, err, url_scheme};

use cddb::DiscMeta;
use drive::Drive;
use toc::{FRAMES_PER_SECTOR, SAMPLE_RATE, SECTOR_BYTES, SECTORS_PER_SEC, Toc};

/// Sectores por lectura: 27 × 2352 = 63 504 B (≤ 64 KiB; en Linux el kernel admite ≤ 75).
pub const BLOCK_SECTORS: u32 = 27;
/// Reintentos de un sector con error antes de rellenarlo con silencio.
pub const RETRIES: u32 = 2;
/// Sectores seguidos ilegibles (5 s) tras los que se da la lectura por fallida (disco
/// expulsado, unidad desconectada): evita «reproducir» minutos de silencio.
pub const MAX_BAD_RUN: u32 = 5 * SECTORS_PER_SEC;

// ------------------------------------------------------------------ ajustes

#[derive(Debug, Clone)]
struct Settings {
    /// Unidad por defecto; vacía = la primera detectada.
    drive: String,
    cddb: bool,
}

fn settings() -> &'static Mutex<Settings> {
    static S: OnceLock<Mutex<Settings>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Settings { drive: String::new(), cddb: false }))
}

static CONFIG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn log(s: &str) {
    // stderr: Kinamp lo redirige a su log de depuración si está activo.
    eprintln!("in_cdaudio: {s}");
}

// ------------------------------------------------------------------ direcciones

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdUrl {
    /// «D» (Windows), «sr0» (Linux) o «disk4» (macOS); vacía = unidad por defecto.
    pub unit: String,
    /// `None` = el disco entero.
    pub track: Option<u8>,
}

impl CdUrl {
    pub fn to_url(&self) -> String {
        match self.track {
            Some(t) => format!("cdda://{}/{t}", self.unit),
            None => format!("cdda://{}", self.unit),
        }
    }
}

/// `cdda://D/3`, `cdda://d:/03/`, `cdda://sr0/3`, `cdda://D`, `cdda://`. Unidad solo con
/// letras y dígitos (nada de `..` ni rutas); pista 1–99.
pub fn parse_url(path: &Path) -> Option<CdUrl> {
    let s = path.to_str()?;
    let (sch, rest) = s.split_once("://")?;
    if !sch.eq_ignore_ascii_case("cdda") {
        return None;
    }
    let rest = rest.trim_end_matches(['/', '\\']);
    let (unit, track) = match rest.split_once(['/', '\\']) {
        Some((u, t)) => (u, Some(t)),
        None => (rest, None),
    };
    let unit = unit.trim_end_matches(':');
    if !unit.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // Una letra = unidad de Windows: en mayúscula para que la caché y las URLs coincidan.
    let unit = if unit.len() == 1 { unit.to_ascii_uppercase() } else { unit.to_string() };
    let track = match track {
        Some(t) => Some(t.parse::<u8>().ok().filter(|n| (1..=99).contains(n))?),
        None => None,
    };
    Some(CdUrl { unit, track })
}

/// Número de pista de un `TrackNN.cda` (RIFF «CDDA», 44 B): `RIFF`, tamaño, `CDDA`, `fmt `,
/// tamaño del bloque (24), versión (u16), **pista (u16, offset 22)**, nº de serie del
/// volumen, LBA de inicio, longitud en sectores, MSF de inicio y de longitud.
pub fn parse_cda(header: &[u8]) -> Option<u8> {
    if header.len() < 24 || &header[0..4] != b"RIFF" || &header[8..12] != b"CDDA" || &header[12..16] != b"fmt " {
        return None;
    }
    let t = u16::from_le_bytes([header[22], header[23]]);
    (1..=99).contains(&t).then_some(t as u8)
}

/// Unidad de un `.cda`: la letra de la ruta (`D:\Track03.cda` → «D»).
fn cda_unit(path: &Path) -> Option<String> {
    let s = path.to_str()?;
    let mut c = s.chars();
    let l = c.next()?;
    (l.is_ascii_alphabetic() && c.next() == Some(':')).then(|| l.to_ascii_uppercase().to_string())
}

fn is_cda(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cda"))
}

/// URL o `.cda` → unidad (resuelta a la de por defecto si viene vacía) y pista.
fn locate(path: &Path) -> Result<CdUrl> {
    let mut u = if let Some(u) = parse_url(path) {
        u
    } else if is_cda(path) {
        let h = kinamp_core::read_header(path)?;
        let track = parse_cda(&h).ok_or_else(|| err!("{}: no es un .cda válido", path.display()))?;
        CdUrl { unit: cda_unit(path).ok_or_else(|| err!("{}: sin letra de unidad", path.display()))?, track: Some(track) }
    } else {
        return Err(err!("{}: no es una pista de CD (use cdda://D/3)", path.display()));
    };
    if u.unit.is_empty() {
        u.unit = default_drive().ok_or_else(|| err!("no se ha detectado ninguna unidad óptica"))?;
    }
    Ok(u)
}

fn default_drive() -> Option<String> {
    let s = settings().lock().unwrap().drive.clone();
    if !s.is_empty() { Some(s) } else { drive::list_drives().into_iter().next() }
}

// ------------------------------------------------------------------ metadatos

fn meta_cache() -> &'static Mutex<HashMap<u32, Arc<DiscMeta>>> {
    static C: OnceLock<Mutex<HashMap<u32, Arc<DiscMeta>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Serializa las búsquedas: la playlist pide `read_info` de varias pistas a la vez y solo
/// una debe ir a la red (las demás encuentran el resultado en memoria).
static LOOKUP: Mutex<()> = Mutex::new(());

fn disk_cache_path(id: u32) -> Option<PathBuf> {
    CONFIG_DIR.lock().unwrap().as_ref().map(|d| d.join("cdaudio").join(format!("{id:08x}.txt")))
}

fn save_disk_cache(id: u32, xmcd: &str) {
    let Some(p) = disk_cache_path(id) else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // Escritura atómica: temporal + renombrado.
    let tmp = p.with_extension("txt.tmp");
    if std::fs::write(&tmp, xmcd).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// CD-Text (por número de pista) → [`DiscMeta`] (por posición en la TOC).
pub fn meta_from_cdtext(toc: &Toc, t: &cdtext::CdText) -> DiscMeta {
    let disc_artist = t.performers.get(&0).cloned();
    let mut m = DiscMeta { album: t.titles.get(&0).cloned(), artist: disc_artist.clone(), source: "CD-Text", ..Default::default() };
    for tr in &toc.tracks {
        m.titles.push(t.titles.get(&tr.number).cloned());
        // Intérprete de pista solo si difiere del del disco.
        m.track_artists.push(t.performers.get(&tr.number).filter(|p| Some(*p) != disc_artist.as_ref()).cloned());
    }
    m
}

/// Metadatos del disco (bloquea: disco y red). Nunca falla: sin datos → `DiscMeta` vacío.
fn disc_meta(drive: &Drive, toc: &Toc) -> Arc<DiscMeta> {
    let id = toc.disc_id();
    if let Some(m) = meta_cache().lock().unwrap().get(&id) {
        return m.clone();
    }
    let _g = LOOKUP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(m) = meta_cache().lock().unwrap().get(&id) {
        return m.clone();
    }
    let t0 = std::time::Instant::now();
    let mut meta = disk_cache_path(id).and_then(|p| std::fs::read_to_string(p).ok()).map(|t| cddb::parse_xmcd(&t)).filter(|m| !m.is_empty());
    if meta.is_none() && settings().lock().unwrap().cddb {
        match cddb::lookup(toc) {
            Ok(Some(x)) => {
                let m = cddb::parse_xmcd(&x);
                if !m.is_empty() {
                    save_disk_cache(id, &x);
                    meta = Some(m);
                }
            }
            Ok(None) => log(&format!("CDDB: disco {id:08x} sin coincidencia")),
            Err(e) => log(&format!("CDDB: disco {id:08x}: {e}")),
        }
    }
    if meta.is_none()
        && let Some(d) = drive.cd_text()
    {
        meta = Some(meta_from_cdtext(toc, &cdtext::parse(&d))).filter(|m| !m.is_empty());
    }
    let meta = Arc::new(meta.unwrap_or_default());
    log(&format!("disco {id:08x}: {} pistas, metadatos «{}» en {} ms", toc.tracks.len(), meta.source, t0.elapsed().as_millis()));
    // También se recuerda «sin datos» (hasta reiniciar o desactivar el plugin): no repetir
    // la consulta a la red por cada pista.
    meta_cache().lock().unwrap().insert(id, meta.clone());
    meta
}

/// `TrackInfo` de la pista `n` con lo que se sepa del disco.
pub fn track_info(toc: &Toc, meta: &DiscMeta, n: u8) -> TrackInfo {
    let i = toc.index_of(n);
    let title = i.and_then(|i| meta.titles.get(i).cloned().flatten()).unwrap_or_else(|| format!("Pista {n}"));
    let artist = i.and_then(|i| meta.track_artists.get(i).cloned().flatten()).or_else(|| meta.artist.clone());
    TrackInfo {
        title: Some(title),
        artist,
        album: meta.album.clone(),
        album_artist: meta.artist.clone(),
        date: meta.year.clone(),
        genre: meta.genre.clone(),
        track_no: Some(n as u32),
        duration: toc.duration(n),
        bitrate_kbps: Some(1411),
        sample_rate: SAMPLE_RATE,
        channels: 2,
        bits_per_sample: Some(16),
        codec: "CDDA".into(),
        ..Default::default()
    }
}

// ------------------------------------------------------------------ decodificador

pub struct CdDecoder {
    drive: Drive,
    info: TrackInfo,
    start: u32,
    end: u32,
    /// Siguiente sector a leer.
    pos: u32,
    /// Tramas a descartar del siguiente sector (seek dentro de un sector).
    skip: usize,
    raw: Vec<u8>,
    bad_run: u32,
}

impl CdDecoder {
    /// Lee `n` sectores desde `lba` en `self.raw`. Si el bloque falla, sector a sector: cada
    /// uno 1 + [`RETRIES`] intentos y, si no, silencio.
    fn read_block(&mut self, lba: u32, n: u32) -> Result<()> {
        let len = n as usize * SECTOR_BYTES;
        if self.drive.read_audio(lba, n, &mut self.raw[..len]).is_ok() {
            self.bad_run = 0;
            return Ok(());
        }
        for s in 0..n {
            let buf = &mut self.raw[s as usize * SECTOR_BYTES..(s as usize + 1) * SECTOR_BYTES];
            let mut last = String::new();
            let ok = (0..=RETRIES).any(|_| match self.drive.read_audio(lba + s, 1, buf) {
                Ok(()) => true,
                Err(e) => {
                    last = e;
                    false
                }
            });
            if ok {
                self.bad_run = 0;
            } else {
                buf.fill(0);
                self.bad_run += 1;
                log(&format!("{last}: ilegible tras {} intentos, silencio ({:.3} s)", RETRIES + 1, 1.0 / SECTORS_PER_SEC as f64));
                if self.bad_run >= MAX_BAD_RUN {
                    return Err(err!("CD: {} sectores seguidos ilegibles ({last})", self.bad_run));
                }
            }
        }
        Ok(())
    }
}

impl Decoder for CdDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: SAMPLE_RATE, channels: 2 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        if self.pos >= self.end {
            return Ok(0);
        }
        let n = BLOCK_SECTORS.min(self.end - self.pos);
        self.read_block(self.pos, n)?;
        self.pos += n;
        let skip = std::mem::take(&mut self.skip);
        toc::cdda_to_f64(&self.raw[skip * 4..n as usize * SECTOR_BYTES], out);
        Ok(n as usize * FRAMES_PER_SECTOR as usize - skip)
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        let total = (self.end - self.start) as u64 * FRAMES_PER_SECTOR as u64;
        let frame = ((secs.max(0.0) * SAMPLE_RATE as f64).round() as u64).min(total);
        self.pos = self.start + (frame / FRAMES_PER_SECTOR as u64) as u32;
        self.skip = (frame % FRAMES_PER_SECTOR as u64) as usize;
        Ok(frame as f64 / SAMPLE_RATE as f64)
    }
}

// ------------------------------------------------------------------ plugin

pub struct CdInput;

const NO_DRIVE: &str = "(ninguna unidad óptica detectada)";

impl InputPlugin for CdInput {
    fn id(&self) -> &'static str {
        "in_cdaudio"
    }
    fn name(&self) -> &'static str {
        "CD de audio"
    }
    fn description(&self) -> &'static str {
        "CD de audio con lectura digital (CDDA, 44,1 kHz/16 bit): IOCTL_CDROM_RAW_READ en Windows, CDROMREADAUDIO en Linux. Reintenta 2 veces cada sector con error y lo rellena con silencio. Metadatos de CDDB (gnudb.org, caché en disco) o CD-Text (Windows). Direcciones cdda://D/3 o cdda://sr0/3; cdda://D despliega el disco; en Windows también TrackNN.cda."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let mut drives = drive::list_drives();
        if drives.is_empty() {
            drives.push(NO_DRIVE.into());
        }
        vec![
            SettingDef {
                key: "drive",
                label: "Unidad por defecto",
                help: "Unidad óptica para cdda:// sin unidad. Lista de las detectadas al abrir este diálogo (Windows: letras de tipo CD-ROM; Linux: /dev/sr*).",
                default: drives[0].clone(),
                kind: SettingKind::Choice(drives),
            },
            SettingDef {
                key: "cddb",
                label: "Consultar CDDB (gnudb)",
                help: "Busca artista, álbum y títulos en gnudb.org por el disc ID (HTTP, una vez por disco; se guarda en <config>/cdaudio). Se identifica con un nombre genérico, sin datos personales; gnudb puede rechazar clientes no registrados y entonces se usa el CD-Text o «Pista N». Desactivado por defecto (privacidad).",
                kind: SettingKind::Bool,
                default: "false".into(),
            },
        ]
    }
    fn configure(&self, key: &str, value: &str) {
        match key {
            "kinamp.config_dir" => *CONFIG_DIR.lock().unwrap() = Some(PathBuf::from(value)),
            "drive" => settings().lock().unwrap().drive = if value == NO_DRIVE { String::new() } else { value.trim().to_string() },
            "cddb" => settings().lock().unwrap().cddb = value != "false",
            _ => {}
        }
    }
    fn release(&self) {
        meta_cache().lock().unwrap().clear();
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["cda"]
    }
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        if parse_url(path).is_some_and(|u| u.track.is_some()) {
            200
        } else if is_cda(path) {
            if parse_cda(header).is_some() { 100 } else { 50 }
        } else {
            0
        }
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let u = locate(path)?;
        let n = u.track.ok_or_else(|| err!("{}: falta el número de pista", path.display()))?;
        let drive = Drive::open(&u.unit).map_err(|e| err!("{e}"))?;
        let toc = drive.read_toc().map_err(|e| err!("{e}"))?;
        let (start, end) = toc.span(n).ok_or_else(|| err!("CD {}: la pista {n} no existe o es de datos", u.unit))?;
        let meta = disc_meta(&drive, &toc);
        let info = track_info(&toc, &meta, n);
        Ok(Box::new(CdDecoder { drive, info, start, end, pos: start, skip: 0, raw: vec![0; BLOCK_SECTORS as usize * SECTOR_BYTES], bad_run: 0 }))
    }
    /// Lee la TOC (sin leer audio) y los metadatos (caché, red o CD-Text).
    fn read_info(&self, path: &Path, _cfg: &InputConfig) -> Result<TrackInfo> {
        let u = locate(path)?;
        let n = u.track.ok_or_else(|| err!("{}: falta el número de pista", path.display()))?;
        let drive = Drive::open(&u.unit).map_err(|e| err!("{e}"))?;
        let toc = drive.read_toc().map_err(|e| err!("{e}"))?;
        if toc.span(n).is_none() {
            return Err(err!("CD {}: la pista {n} no existe o es de datos", u.unit));
        }
        Ok(track_info(&toc, &disc_meta(&drive, &toc), n))
    }
    fn expands(&self, path: &Path) -> bool {
        parse_url(path).is_some_and(|u| u.track.is_none())
    }
    fn expand(&self, path: &Path) -> Option<Result<Vec<DirEntry>>> {
        parse_url(path).filter(|u| u.track.is_none())?;
        let r = (|| {
            let u = locate(path)?;
            let drive = Drive::open(&u.unit).map_err(|e| err!("{e}"))?;
            let toc = drive.read_toc().map_err(|e| err!("{e}"))?;
            let meta = disc_meta(&drive, &toc);
            Ok(toc
                .audio_tracks()
                .filter(|t| toc.span(t.number).is_some())
                .map(|t| {
                    let i = track_info(&toc, &meta, t.number);
                    let name = match (&i.artist, &i.title) {
                        (Some(a), Some(ti)) => format!("{:02}. {a} - {ti}", t.number),
                        (_, ti) => format!("{:02}. {}", t.number, ti.clone().unwrap_or_default()),
                    };
                    DirEntry { name, url: CdUrl { unit: u.unit.clone(), track: Some(t.number) }.to_url(), codec: "CDDA".into(), bitrate_kbps: Some(1411), ..Default::default() }
                })
                .collect())
        })();
        Some(r)
    }
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    // El host trata cdda:// como URL (no como fichero) solo si está en URL_SCHEMES.
    debug_assert!(url_scheme(Path::new("cdda://D/1")).is_some());
    Arc::new(CdInput)
}

kinamp_core::export_plugins!(input: plugin());

#[cfg(test)]
mod tests;
