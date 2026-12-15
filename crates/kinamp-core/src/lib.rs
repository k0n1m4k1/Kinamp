//! Contratos de plugins de Kinamp.
//!
//! Modelo: el motor lee de un [`Decoder`] (plugin de entrada), procesa en `f64`
//! entrelazado y escribe en un [`OutputSink`] (plugin de salida). Los plugins se
//! registran de forma estática en un [`PluginRegistry`]; cada uno vive en su
//! propio crate (`crates/plugins/in_*`, `out_*`).
//!
//! Invariantes del contrato:
//! - Las muestras son `f64` en [-1, 1] nominal, entrelazadas, `channels` por frame.
//! - `Decoder::read` añade frames completos (longitud múltiplo de `channels`);
//!   devuelve 0 solo en fin de stream.
//! - `OutputSink::write` bloquea hasta aceptar todo el bloque (control de flujo
//!   por contrapresión, como `write`/`canwrite` de los out-plugins clásicos).

pub mod ext;
pub mod vis;

pub use vis::{VisAudio, VisFrame, VisPlugin, VisRequest, VisSession, VisStatus};

use std::fmt;
use std::path::{Path, PathBuf};
use std::collections::HashSet;
use std::sync::{Arc, RwLock};

// ---------------------------------------------------------------- errores

#[derive(Debug, Clone)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(format!("E/S: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Atajo para construir errores con formato.
#[macro_export]
macro_rules! err {
    ($($t:tt)*) => { $crate::Error(format!($($t)*)) };
}

// ---------------------------------------------------------------- tipos

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamSpec {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Metadatos de una pista. `None` = desconocido.
#[derive(Debug, Clone, Default)]
pub struct TrackInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// Duración en segundos.
    pub duration: Option<f64>,
    /// Bitrate medio en kbit/s (tamaño de fichero × 8 / duración si el códec no lo da).
    pub bitrate_kbps: Option<u32>,
    pub sample_rate: u32,
    pub channels: u16,
    /// Resolución de la fuente (16, 24, 32…); `None` en códecs con pérdida o sintetizados.
    pub bits_per_sample: Option<u32>,
    /// Nombre corto del formato: "MP3", "FLAC", "Vorbis", "PCM", "MIDI", "MOD"…
    pub codec: String,
    /// Etiquetas ReplayGain (o R128 convertidas a referencia −18 LUFS).
    pub rg: ReplayGain,
    /// Artista del álbum / grupo.
    pub album_artist: Option<String>,
    /// Año o fecha de publicación tal como venga ("1997", "1997-05-21").
    pub date: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub genre: Option<String>,
    /// Código internacional de la grabación (ISRC).
    pub isrc: Option<String>,
    /// Sello discográfico.
    pub label: Option<String>,
    /// Carátula frontal (o la primera imagen) incrustada o del servicio.
    pub cover: Option<Cover>,
}

/// Ficha de un artista ([`InputPlugin::artist`]). Vacío = desconocido.
#[derive(Debug, Clone, Default)]
pub struct ArtistInfo {
    pub name: String,
    /// Biografía en texto plano.
    pub bio: String,
    /// Años de actividad («1985–1993», «2004–»).
    pub years: String,
    pub image: Option<Cover>,
    /// Temas más escuchados: título y duración (s).
    pub top: Vec<(String, Option<f64>)>,
    pub related: Vec<String>,
}

/// Imagen de carátula: tipo MIME ("image/jpeg") y bytes (compartidos: `TrackInfo` se clona).
#[derive(Clone, PartialEq, Default)]
pub struct Cover {
    pub mime: String,
    pub data: Arc<[u8]>,
}

impl std::fmt::Debug for Cover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cover({}, {} B)", self.mime, self.data.len())
    }
}

impl Cover {
    /// Tipo por la firma de los bytes (PNG, JPEG, GIF, WebP, BMP).
    pub fn sniff(data: &[u8]) -> &'static str {
        match data {
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
            [b'G', b'I', b'F', b'8', ..] => "image/gif",
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
            [b'B', b'M', ..] => "image/bmp",
            _ => "application/octet-stream",
        }
    }
}


/// Ganancias ReplayGain en dB y picos lineales (1,0 = 0 dBFS). `None` = sin etiqueta.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ReplayGain {
    pub track_gain: Option<f64>,
    pub track_peak: Option<f64>,
    pub album_gain: Option<f64>,
    pub album_peak: Option<f64>,
}

impl ReplayGain {
    /// Interpreta "−6.48 dB", "+1,2 dB", "0.98765" (número inicial; resto ignorado).
    pub fn parse_num(s: &str) -> Option<f64> {
        let t = s.trim().replace(',', ".");
        let end = t.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || ((c == '-' || c == '+') && i == 0))).map(|x| x.0).unwrap_or(t.len());
        t[..end].parse().ok().filter(|v: &f64| v.is_finite())
    }
    pub fn is_empty(&self) -> bool {
        self.track_gain.is_none() && self.album_gain.is_none()
    }
}

impl TrackInfo {
    /// "Artista - Título", o el nombre del fichero si no hay etiquetas.
    pub fn display_title(&self, path: &Path) -> String {
        match (&self.artist, &self.title) {
            (Some(a), Some(t)) if !a.is_empty() && !t.is_empty() => format!("{a} - {t}"),
            (_, Some(t)) if !t.is_empty() => t.clone(),
            _ => path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
}

/// Configuración que el host pasa a los plugins de entrada.
#[derive(Debug, Clone, Default)]
pub struct InputConfig {
    /// SoundFont (.sf2) para MIDI. Si es `None`, el plugin busca en rutas conocidas.
    pub soundfont: Option<PathBuf>,
    /// Frecuencia de render preferida para fuentes sintetizadas (MIDI, MOD). 0 = 48000.
    pub synth_rate: u32,
}

// ---------------------------------------------------------------- entrada

pub trait Decoder: Send {
    fn info(&self) -> &TrackInfo;
    fn spec(&self) -> StreamSpec;
    /// Añade frames entrelazados a `out`. Devuelve frames añadidos; 0 = fin.
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize>;
    /// Busca a `secs`; devuelve la posición real alcanzada en segundos.
    fn seek(&mut self, secs: f64) -> Result<f64>;
    /// El motor informa de la posición que se está oyendo ahora (s, en la escala de
    /// `seek`) y de si suena. Solo para decoders que sincronizan algo externo con el
    /// audio (salida MIDI del sistema). Se llama ~cada 30 ms o más a menudo.
    fn heard(&mut self, secs: f64, playing: bool) {
        let _ = (secs, playing);
    }
    /// Streams en vivo: título nuevo desde la última llamada (p. ej. `StreamTitle` ICY).
    /// El motor lo consulta tras cada lectura y lo publica como `Event::Title`.
    fn live_title(&mut self) -> Option<String> {
        None
    }
}

// ---------------------------------------------------------------- ajustes

/// Tipo de un ajuste de plugin (la UI genera el diálogo a partir de esto).
#[derive(Debug, Clone, PartialEq)]
pub enum SettingKind {
    Bool,
    /// Opciones (valor = texto de la opción).
    Choice(Vec<String>),
    Int { min: i64, max: i64, step: i64, unit: &'static str },
    /// Real (texto con punto decimal: "3.5").
    Float { min: f64, max: f64, step: f64, unit: &'static str },
    /// Fichero; `filter` = extensiones aceptadas.
    File { filter: &'static [&'static str] },
    Dir,
    /// Solo lectura: `default` es el texto que se muestra (calculado al abrir el diálogo:
    /// estado de una sesión, dispositivos…). No se guarda.
    Info,
    /// Botón: al pulsarlo se llama a `configure(key, "run")`. No se guarda.
    Action { button: &'static str },
    /// Texto secreto (clave de API): se pega del portapapeles y se muestra enmascarado. Se
    /// guarda tal cual en la configuración.
    Secret,
}

impl SettingKind {
    /// `false` para `Info` y `Action`: no tienen valor que guardar ni reaplicar al arrancar.
    pub fn stored(&self) -> bool {
        !matches!(self, SettingKind::Info | SettingKind::Action { .. })
    }
}

/// Ajuste declarado por un plugin. Los valores se guardan como texto en la
/// configuración de la aplicación (`""` = sin valor / por defecto).
#[derive(Debug, Clone)]
pub struct SettingDef {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: SettingKind,
    pub default: String,
}

pub trait InputPlugin: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// Descripción para "Acerca de" (motor, licencia, limitaciones).
    fn description(&self) -> &'static str {
        ""
    }
    /// Ajustes configurables (diálogo del plugin).
    fn settings(&self) -> Vec<SettingDef> {
        Vec::new()
    }
    /// Recibe un ajuste cambiado por el usuario (clave de `settings()`). Los plugins
    /// integrados se configuran por otras vías; los externos usan esto.
    fn configure(&self, key: &str, value: &str) {
        let _ = (key, value);
    }
    /// Libera cachés (bancos de sonido, tablas…). Se llama al desactivar el plugin.
    fn release(&self) {}
    /// Extensiones en minúscula sin punto.
    fn extensions(&self) -> &'static [&'static str];
    /// Puntuación 0..=100 de que el fichero sea de este formato (cabecera = primeros ≤64 bytes).
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        let _ = header;
        if has_extension(path, self.extensions()) { 50 } else { 0 }
    }
    fn open(&self, path: &Path, cfg: &InputConfig) -> Result<Box<dyn Decoder>>;
    /// Metadatos sin decodificar audio (para la playlist). Por defecto abre el decoder.
    fn read_info(&self, path: &Path, cfg: &InputConfig) -> Result<TrackInfo> {
        Ok(self.open(path, cfg)?.info().clone())
    }
    /// Ficha completa de una pista **con portada**, sin abrir el audio (servicios que dan los
    /// datos aunque nieguen la reproducción). `None` = el plugin no la ofrece. Bloquea (red).
    fn details(&self, path: &Path) -> Option<Result<TrackInfo>> {
        let _ = path;
        None
    }
    /// Ficha del artista principal de una pista. `None` = no la ofrece. Bloquea (red).
    fn artist(&self, path: &Path) -> Option<Result<ArtistInfo>> {
        let _ = path;
        None
    }
    /// Busca una canción en el catálogo del servicio: dirección y ficha (sin portada: la da
    /// [`details`](Self::details)). `None` = no lo ofrece. Bloquea (red).
    fn find(&self, title: &str, artist: &str, limit: usize) -> Option<Result<Vec<(String, TrackInfo)>>> {
        let _ = (title, artist, limit);
        None
    }
    /// `true` si [`search`](Self::search) da un directorio (se guarda en la caché de
    /// metadatos de plugins externos: la UI lo consulta sin cargar la biblioteca).
    fn has_directory(&self) -> bool {
        false
    }
    /// Directorio de contenidos (radio por Internet…): `None` = el plugin no tiene.
    /// `query` vacía = los más populares. Bloquea (red): llamar fuera del hilo de UI.
    fn search(&self, query: &str, limit: usize) -> Option<Result<Vec<DirEntry>>> {
        let _ = (query, limit);
        None
    }
    /// Tarea larga del directorio (p. ej. barrido de la banda FM): `(en curso, texto)`.
    /// Barato (sin E/S): la UI lo consulta cada ~0,5 s en su hilo. `None` = no hay ninguna.
    fn directory_status(&self) -> Option<(bool, String)> {
        None
    }
    /// `true` si `path` es un contenedor que el plugin despliega en pistas (lista, álbum…).
    /// Barato, sin red: la UI lo consulta en el hilo principal.
    fn expands(&self, path: &Path) -> bool {
        let _ = path;
        false
    }
    /// Pistas de un contenedor ([`expands`](Self::expands)): `url` reproducible y `name`
    /// para mostrar. Bloquea (red): llamar fuera del hilo de UI.
    fn expand(&self, path: &Path) -> Option<Result<Vec<DirEntry>>> {
        let _ = path;
        None
    }
}


pub fn has_extension(path: &Path, exts: &[&str]) -> bool {
    if is_url(path) {
        // URL: extensión del último segmento de la ruta, sin `?query` ni `#fragmento`.
        let s = path.to_string_lossy();
        let rest = &s[s.find("://").map(|i| i + 3).unwrap_or(0)..];
        let p = rest.split(['?', '#']).next().unwrap_or("");
        let Some((_, last)) = p.rsplit_once('/') else { return false };
        return last.rsplit_once('.').is_some_and(|(_, e)| exts.iter().any(|x| x.eq_ignore_ascii_case(e)));
    }
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// Esquemas de URL que Kinamp trata como streams de red (no como rutas de fichero).
/// `cdda` = pista de CD de audio (`cdda://D/3`, plugin in_cdaudio): no es red, pero tampoco
/// una ruta de fichero.
pub const URL_SCHEMES: [&str; 12] = ["http", "https", "icy", "mms", "mmsh", "mmst", "rtsp", "rtsps", "rtspt", "rtspu", "fm", "cdda"];

/// Esquema en minúscula si `p` es una URL de [`URL_SCHEMES`] (`esquema://…`).
pub fn url_scheme(p: &Path) -> Option<&'static str> {
    let s = p.to_str()?;
    // URI opacas sin «//» (`spotify:track:…`).
    // `get`, no `s[..8]`: en «D:/España/…» el byte 8 cae dentro de la «ñ» (panic).
    if s.len() > 8 && s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("spotify:")) {
        return Some("spotify");
    }

    let (sch, _) = s.split_once("://")?;
    URL_SCHEMES.into_iter().find(|x| x.eq_ignore_ascii_case(sch))
}

pub fn is_url(p: &Path) -> bool {
    url_scheme(p).is_some()
}

/// Entrada de un directorio de emisoras/contenidos ([`InputPlugin::search`]).
#[derive(Debug, Clone, Default)]
pub struct DirEntry {
    pub name: String,
    /// URL reproducible (se abre como una pista más).
    pub url: String,
    /// Géneros/etiquetas separados por comas.
    pub tags: String,
    pub country: String,
    /// Región dentro del país (comunidad autónoma, estado…); vacía si no se sabe.
    pub region: String,
    pub codec: String,
    pub bitrate_kbps: Option<u32>,
    /// Popularidad (votos o clics del directorio) para ordenar.
    pub votes: u32,
    /// Última comprobación conocida: `Some(true)` en línea, `Some(false)` caída.
    pub check_online: Option<bool>,
    /// Latencia de esa comprobación (ms), si se midió.
    pub check_ms: Option<u32>,
    /// Fecha de esa comprobación (segundos Unix, UTC); 0 = sin comprobar.
    pub check_at: u64,
}

/// Separa el texto de búsqueda del filtro de lugar en la consulta de
/// [`InputPlugin::search`]: `"<texto>\u{1F}<lugar>"`. Sin separador = solo texto.
pub const DIR_PLACE_SEP: char = '\u{1F}';

/// Consulta de directorio con filtro de lugar (`"ES"`, `"España"`, `"ES/Valencia"`…).
pub fn dir_query(text: &str, place: &str) -> String {
    let place = place.trim();
    if place.is_empty() { text.trim().to_string() } else { format!("{}{DIR_PLACE_SEP}{place}", text.trim()) }
}

/// Inversa de [`dir_query`]: `(texto, lugar)`.
pub fn split_dir_query(q: &str) -> (&str, &str) {
    match q.split_once(DIR_PLACE_SEP) {
        Some((t, p)) => (t.trim(), p.trim()),
        None => (q.trim(), ""),
    }
}

// ---------------------------------------------------------------- salida

/// Formato de muestra que la salida entrega al dispositivo o fichero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    I16,
    I24,
    I32,
    F32,
}

impl SampleFormat {
    pub fn bits(self) -> u32 {
        match self {
            SampleFormat::I16 => 16,
            SampleFormat::I24 => 24,
            SampleFormat::I32 | SampleFormat::F32 => 32,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OutputRequest {
    /// Nombre de dispositivo; `None` = predeterminado.
    pub device: Option<String>,
    /// Formato de la fuente tras el motor; la salida decide si lo acepta tal cual.
    pub preferred: StreamSpec,
    /// Metadatos de la pista (el disk writer los usa para nombrar el fichero).
    pub track: Option<(PathBuf, TrackInfo)>,
    /// Buffer de salida objetivo en ms.
    pub buffer_ms: u32,
}

pub trait OutputSink: Send {
    /// Formato real abierto. Si `sample_rate` difiere del pedido, el motor remuestrea.
    fn spec(&self) -> StreamSpec;
    fn format(&self) -> SampleFormat;
    /// Escribe frames entrelazados con `spec().channels`; bloquea hasta aceptarlos.
    fn write(&mut self, interleaved: &[f64]) -> Result<()>;
    /// Frames escritos pero aún no reproducidos.
    fn buffered_frames(&self) -> usize;
    fn set_paused(&mut self, paused: bool);
    /// Descarta lo pendiente (seek, stop).
    fn flush(&mut self);
    /// Espera a que suene lo pendiente (fin de playlist).
    fn drain(&mut self);
    /// Volumen lineal 0..=1 y balance -1..=1. Las salidas a dispositivo lo aplican
    /// en su callback (respuesta inmediata); las de fichero lo ignoran.
    fn set_volume(&mut self, volume: f64, balance: f64) {
        let _ = (volume, balance);
    }
    /// `true` si la salida prefiere reabrirse con el formato de la pista siguiente
    /// (bit-perfect: cambiar la frecuencia del dispositivo en vez de remuestrear).
    fn wants_reopen(&self, next: StreamSpec) -> bool {
        let _ = next;
        false
    }
    /// `true` si el motor ha alterado la señal (EQ, volumen, remuestreo): la salida
    /// debe aplicar dither TPDF al cuantizar a enteros. `false` = ruta bit-exacta.
    fn set_dither(&mut self, on: bool) {
        let _ = on;
    }
}

pub trait OutputPlugin: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str {
        ""
    }
    fn settings(&self) -> Vec<SettingDef> {
        Vec::new()
    }
    /// Recibe un ajuste cambiado por el usuario (clave de `settings()`). Los plugins
    /// integrados se configuran por otras vías; los externos usan esto.
    fn configure(&self, key: &str, value: &str) {
        let _ = (key, value);
    }
    fn devices(&self) -> Vec<String> {
        Vec::new()
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>>;
}

// ---------------------------------------------------------------- DSP / efectos

/// Módulo de efecto que ofrece un plugin DSP (un plugin puede tener varios, como en Winamp).
#[derive(Debug, Clone)]
pub struct DspModuleInfo {
    /// Id estable dentro del plugin ("crossfeed"); la cadena lo guarda como "dsp_koni/crossfeed".
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Parámetros; se cambian en vivo con [`DspEffect::set`].
    pub settings: Vec<SettingDef>,
}

/// Plugin de efectos (`dsp_*`).
pub trait DspPlugin: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str {
        ""
    }
    fn modules(&self) -> Vec<DspModuleInfo>;
    /// Nueva instancia de proceso del módulo `id` (una por motor; vive en el hilo de audio).
    fn create(&self, module: &str) -> Option<Box<dyn DspEffect>>;
}

/// Instancia de un efecto en la cadena del motor. Todas las llamadas llegan desde el hilo
/// de audio, entre bloques. Contrato:
/// - audio f64 entrelazado, `channels` canales, 1,0 = 0 dBFS;
/// - `process` añade a `out` (no lo vacía) y no reserva memoria en régimen estable;
/// - `set` aplica un parámetro en vivo; el efecto suaviza internamente (sin clics);
/// - `latency_frames` = retardo que introduce (lookahead); `tail` vacía colas al final.
pub trait DspEffect: Send {
    /// Frecuencia y canales de salida (al empezar y en cada cambio). Recalcula coeficientes.
    fn prepare(&mut self, sample_rate: u32, channels: usize);
    fn set(&mut self, key: &str, value: &str);
    fn process(&mut self, input: &[f64], out: &mut Vec<f64>);
    fn latency_frames(&self) -> u64 {
        0
    }
    /// Cola pendiente (reverb, lookahead) al terminar la reproducción.
    fn tail(&mut self, out: &mut Vec<f64>) {
        let _ = out;
    }
    /// Seek o cambio de pista no contigua: olvidar el estado (sin colas).
    fn reset(&mut self);
}

// ---------------------------------------------------------------- misceláneos

/// Plugin misceláneo (`misc_*`; los «General Purpose» de Winamp): servicios que no son entrada,
/// salida, efecto ni visualización (p. ej. identificar lo que suena con AudD). Ajustes en su
/// diálogo (Preferencias → Misceláneos); acciones con [`command`](Self::command).
pub trait MiscPlugin: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str {
        ""
    }
    fn settings(&self) -> Vec<SettingDef> {
        Vec::new()
    }
    fn configure(&self, key: &str, value: &str) {
        let _ = (key, value);
    }
    /// `true` si quiere el audio que suena: Kinamp le pasa con [`audio`](Self::audio), desde un
    /// hilo propio (≈ 4 veces por segundo), las muestras nuevas en mono tras el ecualizador.
    /// No toca la reproducción.
    fn wants_audio(&self) -> bool {
        false
    }
    fn audio(&self, rate: u32, samples: &[f32]) {
        let _ = (rate, samples);
    }
    /// `true` si quiere saber qué suena (scrobbling). Kinamp le manda entonces, desde la UI,
    /// `command("track", "artista\ttítulo\tálbum\tduración_s\tdirecto")` al cambiar de tema
    /// (vacío si no suena nada; duración vacía si no se sabe; directo = `1` en emisoras) y
    /// `command("state", "playing" | "paused" | "stopped")` al cambiar el estado.
    fn wants_tracks(&self) -> bool {
        false
    }
    /// Orden de la interfaz (desde el hilo de la UI; no debe bloquear). Por defecto: no
    /// soportada. Ejemplo: `misc_audd` con `identify` / `poll`.
    fn command(&self, cmd: &str, arg: &str) -> Result<String> {
        let _ = arg;
        Err(err!("orden no soportada: {cmd}"))
    }
}

// ---------------------------------------------------------------- registro

#[derive(Default, Clone)]
pub struct PluginRegistry {
    pub inputs: Vec<Arc<dyn InputPlugin>>,
    pub outputs: Vec<Arc<dyn OutputPlugin>>,
    pub dsps: Vec<Arc<dyn DspPlugin>>,
    /// Visualizaciones (`vis_*`).
    pub vis: Vec<Arc<dyn VisPlugin>>,
    /// Misceláneos (`misc_*`).
    pub misc: Vec<Arc<dyn MiscPlugin>>,
    /// Ids desactivados; compartido entre clones (motor, metadatos, UI).
    disabled: Arc<RwLock<HashSet<String>>>,
}

impl PluginRegistry {
    pub fn add_input(&mut self, p: Arc<dyn InputPlugin>) -> &mut Self {
        self.inputs.push(p);
        self
    }
    pub fn add_output(&mut self, p: Arc<dyn OutputPlugin>) -> &mut Self {
        self.outputs.push(p);
        self
    }
    pub fn add_dsp(&mut self, p: Arc<dyn DspPlugin>) -> &mut Self {
        self.dsps.push(p);
        self
    }
    pub fn add_vis(&mut self, p: Arc<dyn VisPlugin>) -> &mut Self {
        self.vis.push(p);
        self
    }
    pub fn add_misc(&mut self, p: Arc<dyn MiscPlugin>) -> &mut Self {
        self.misc.push(p);
        self
    }
    /// Primera visualización activa.
    pub fn active_vis(&self) -> Option<Arc<dyn VisPlugin>> {
        self.vis.iter().find(|p| self.is_enabled(p.id())).cloned()
    }
    /// Crea la instancia de "plugin/módulo" si el plugin está activo.
    pub fn create_effect(&self, key: &str) -> Option<Box<dyn DspEffect>> {
        let (pid, mid) = key.split_once('/')?;
        self.dsps.iter().find(|p| p.id() == pid && self.is_enabled(pid))?.create(mid)
    }


    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.read().map(|d| d.contains(id)).unwrap_or(false)
    }

    /// Activa/desactiva un plugin en todos los clones del registro.
    pub fn set_enabled(&self, id: &str, on: bool) {
        if let Ok(mut d) = self.disabled.write() {
            if on {
                d.remove(id);
            } else {
                d.insert(id.to_string());
            }
        }
        if !on && let Some(p) = self.inputs.iter().find(|p| p.id() == id) {
            p.release();
        }
    }

    /// Elige el plugin activo con mayor `probe`. Empate → el primero registrado.
    pub fn input_for(&self, path: &Path) -> Option<Arc<dyn InputPlugin>> {
        let header = read_header(path).unwrap_or_default();
        let mut best: Option<(u8, &Arc<dyn InputPlugin>)> = None;
        for p in self.inputs.iter().filter(|p| self.is_enabled(p.id())) {
            let s = p.probe(path, &header);
            if s > 0 && best.is_none_or(|(b, _)| s > b) {
                best = Some((s, p));
            }
        }
        best.map(|(_, p)| p.clone())
    }

    pub fn output(&self, id: &str) -> Option<Arc<dyn OutputPlugin>> {
        self.outputs.iter().find(|p| p.id() == id && self.is_enabled(id)).cloned()
    }

    pub fn supported_extensions(&self) -> Vec<&'static str> {
        let mut v: Vec<_> = self.inputs.iter().filter(|p| self.is_enabled(p.id())).flat_map(|p| p.extensions().iter().copied()).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

pub fn read_header(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 64];
    let mut n = 0;
    while n < buf.len() {
        let k = f.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    buf.truncate(n);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_case_insensitive() {
        assert!(has_extension(Path::new("a/B.FLAC"), &["flac"]));
        assert!(!has_extension(Path::new("a/b"), &["flac"]));
        assert!(!has_extension(Path::new("a/b.flacx"), &["flac"]));
    }

    #[test]
    fn display_title_fallbacks() {
        let mut i = TrackInfo::default();
        assert_eq!(i.display_title(Path::new("x/Song One.mp3")), "Song One");
        i.title = Some("T".into());
        assert_eq!(i.display_title(Path::new("x.mp3")), "T");
        i.artist = Some("A".into());
        assert_eq!(i.display_title(Path::new("x.mp3")), "A - T");
    }
}
