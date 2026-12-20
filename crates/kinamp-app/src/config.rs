//! Configuración persistente (`config.toml` en la carpeta de usuario).
//! Escritura atómica: fichero temporal + rename (un corte a mitad no la corrompe).

use std::path::{Path, PathBuf};

use kinamp_dsp::EqParams;
use serde::{Deserialize, Serialize};

use crate::playlist::Repeat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DiskFmt {
    #[default]
    Flac16,
    Flac24,
    Wav16,
    Wav24,
    WavF32,
}

impl DiskFmt {
    pub const ALL: [DiskFmt; 5] = [DiskFmt::Flac16, DiskFmt::Flac24, DiskFmt::Wav16, DiskFmt::Wav24, DiskFmt::WavF32];
    /// Etiqueta = valor del ajuste `format` de `out_disk` (`DiskFormat::label`).
    pub fn label(self) -> &'static str {
        match self {
            DiskFmt::Flac16 => "FLAC 16 bit",
            DiskFmt::Flac24 => "FLAC 24 bit",
            DiskFmt::Wav16 => "WAV 16 bit",
            DiskFmt::Wav24 => "WAV 24 bit",
            DiskFmt::WavF32 => "WAV 32 bit float",
        }
    }

}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    pub eq: EqParams,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub output: String,
    pub device: Option<String>,
    pub buffer_ms: u32,
    pub volume: f64,
    pub balance: f64,
    pub eq: EqParams,
    pub record: bool,
    pub disk_dir: PathBuf,
    pub disk_format: DiskFmt,
    pub soundfont: Option<PathBuf>,
    pub skin: String,
    pub show_eq: bool,
    pub show_playlist: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub playlist: Vec<PathBuf>,
    pub current: Option<usize>,
    pub time_remaining: bool,
    pub presets: Vec<UserPreset>,
    /// Píxeles físicos por unidad de skin; 0 = automático (round(2·factor de escala)).
    pub zoom: f32,
    /// Skins de baja resolución ampliados con Scale2x/3x por sprite en vez de vecino
    /// más cercano (por defecto no: Scale2x deforma tipografías de 1 px).
    pub smooth: bool,
    /// Tinte de los skins clásicos (temas de color de Winamp 5): giro de tono en grados,
    /// saturación en % (100 = igual) y brillo en % (−50…50; 0 = igual).
    pub tint_hue: i32,
    pub tint_sat: i32,
    pub tint_light: i32,
    /// Preamp automático anti-saturación (botón AUTO).
    pub eq_auto: bool,
    /// Preamp manual de antes de activar AUTO (se recupera al desactivarlo).
    pub eq_manual_preamp: f64,
    /// 0 = espectro, 1 = osciloscopio, 2 = apagado.
    pub vis_mode: u8,
    /// Posiciones (px físicos) de principal, EQ y playlist.
    pub win_pos: Vec<[i32; 2]>,
    /// Tamaño lógico de la playlist (275 + 25·a, 116 + 29·b).
    pub pl_size: [i32; 2],
    /// Ids de plugins desactivados en Preferencias → Plugins.
    pub disabled_plugins: Vec<String>,
    /// Frecuencia de síntesis MIDI (Hz).
    pub synth_rate: u32,
    /// Fundido cruzado entre pistas (s; 0 = gapless).
    pub crossfade: f64,
    /// Curva lineal en vez de potencia constante.
    pub fade_linear: bool,
    /// Detectar y mostrar el tempo (BPM) de la pista actual.
    pub show_bpm: bool,
    /// Igualar el volumen: 0 apagado (bit-perfect), 1 por canción, 2 por álbum (ReplayGain),
    /// 3 continuo (módulo `LEVEL_KEY`, también con la radio).
    pub rg_mode: u8,
    pub rg_preamp: f64,
    /// Modo continuo: 0 suave, 1 normal, 2 noche, 3 personalizado (`level_user`).
    pub level_preset: u8,
    /// Valores propios: subida máxima (dB), tiempo (s) e intensidad (0–1).
    pub level_user: [f64; 3],
    pub rg_clip: bool,
    /// Medir EBU R128 en segundo plano las pistas sin etiquetas (actual y 2 siguientes).
    pub rg_scan: bool,
    /// Cerrar (X, Alt+F4) oculta las ventanas y deja un icono en la bandeja (Windows);
    /// se sale desde los menús. Antes era «minimizar a la bandeja»: se conserva el valor.
    #[serde(alias = "minimize_to_tray")]
    pub close_to_tray: bool,
    /// Minimizar también va a la bandeja (`minimize_to_tray` fue el nombre antiguo del anterior).
    pub tray_on_minimize: bool,
    /// Modo compacto (14 unidades) de principal, EQ y playlist.
    pub shade: [bool; 3],
    /// Ventanas siempre encima (botón A de la barra O-A-I-D-V).
    pub always_on_top: bool,
    /// Ajustes de plugins sin campo propio (id → clave → valor), p. ej. `out_wasapi.device`
    /// o plugins externos.
    pub plugin_settings: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    /// Registro de depuración en `<config>/logs/` (errores, pánicos, stderr de plugins).
    pub debug_log: bool,
    /// Loudness: la profundidad sigue al volumen (−20·log10 v dB, en pasos de 1 dB).
    pub loudness_follow: bool,
    /// Cadena de efectos DSP en orden de proceso (todo apagado por defecto).
    pub dsp: Vec<DspCfg>,
    /// Limitador final tras los efectos, y su techo (dBFS).
    pub fx_limiter: bool,
    pub fx_ceiling: f64,
    /// Salida: mezclar a estéreo, y dither (0 automático, 1 siempre, 2 nunca).
    pub out_stereo: bool,
    pub out_dither: u8,
    /// Aviso emergente («toast») al cambiar de pista o de título en una emisora.
    pub toast: bool,
    /// Tiempo visible del aviso (s, sin contar los fundidos; 1–15).
    pub toast_secs: f32,
    /// Esquina del área de trabajo: 0 inf. dcha., 1 inf. izda., 2 sup. dcha., 3 sup. izda.
    pub toast_corner: u8,
    /// Ventana acoplada de visualización (plugin `vis_*`) abierta (Ctrl+Shift+K).
    pub vis_show: bool,
    /// Posición (px físicos) de la ventana de visualización; `None` = a la derecha de la principal.
    pub vis_pos: Option<[i32; 2]>,
    /// Tamaño lógico (unidades de skin) de la ventana de visualización.
    pub vis_size: [i32; 2],
    /// Tamaño lógico de la ventana RadioCast (se redimensiona desde la esquina inferior derecha).
    pub radio_size: [i32; 2],
    /// Ventana RadioCast abierta (se reabre al arrancar) y su sitio.
    pub radio_show: bool,
    pub radio_pos: Option<[i32; 2]>,
    /// RadioCast: columna de orden (0 = natural, 1 nombre, 2 códec, 3 kbps, 4 país, 5 estado)
    /// de las listas (directorio, Spotify, FM) y de los favoritos, y si es descendente.
    pub radio_sort: [u8; 2],
    pub radio_sort_desc: [bool; 2],
    /// Biblioteca: carpetas de música y si los álbumes se ven como cuadrícula de portadas.
    pub library_dirs: Vec<String>,
    pub library_covers: bool,
    /// Memorias del sintonizador FM (kHz; 0 = vacía).
    pub fm_memory: Vec<u32>,
    /// Tamaño lógico del editor paramétrico del EQ (redimensionable desde la esquina inferior
    /// derecha; la gráfica crece con la ventana).
    pub band_size: [i32; 2],
    /// Tamaño lógico del editor de etiquetas (redimensionable).
    pub tags_size: [i32; 2],
    /// Tamaño lógico de Preferencias elegido por el usuario (0 = ajustado a la página).
    pub prefs_size: [i32; 2],
    /// Ventana acoplada «Info» (lo que suena) visible, su posición (px físicos; `None` = a la
    /// derecha de la principal) y su tamaño lógico (unidades de skin; redimensionable).
    pub info_show: bool,
    pub info_pos: Option<[i32; 2]>,
    pub info_size: [i32; 2],
    /// «Info» ampliada: pestaña abierta (0 datos, 1 letra, 2 artista) y fondo teñido con el
    /// color de la portada.
    pub info_tab: u8,
    pub info_tint: bool,
    /// Controles multimedia del sistema: panel de Windows (SMTC) y teclas multimedia, MPRIS en
    /// Linux, Now Playing en macOS; en Windows también botones y progreso en la barra de tareas.
    pub system_media: bool,
    /// Reanudar: al arrancar, Play sigue la pista `current` desde `resume_pos`.
    pub resume: bool,
    /// Segundos de la pista `current` al cerrar (`None`: parada, en directo o casi al final).
    pub resume_pos: Option<f64>,
    /// Letra sincronizada sobre la visualización y si se puede buscar en LRCLIB (Internet;
    /// desactivado por defecto).
    pub lyrics: bool,
    pub lyrics_online: bool,
    /// Pedir solos los datos y la portada al cambiar de canción, y a qué servicio
    /// (nombre de `info_card::SOURCES`).
    pub auto_info: bool,
    pub auto_info_from: String,
    /// Idioma de la interfaz: código (`es`, `en`, o el de un paquete `lang/<código>.toml`),
    /// `auto` = el del sistema en cada arranque. Vacío = aún sin decidir: el primer arranque lo
    /// detecta del sistema y lo guarda.
    pub language: String,
}

/// Tamaño por defecto y mínimo (unidades de skin) de la ventana de visualización.
pub const VIS_SIZE_DEFAULT: [i32; 2] = [275, 232];
pub const VIS_SIZE_MIN: [i32; 2] = [125, 58];

/// Tamaño por defecto y mínimo (unidades de skin) de la ventana «Info».
pub const INFO_SIZE_DEFAULT: [i32; 2] = [275, 116];
/// Vista ampliada (también la de una instalación nueva: en la compacta no se ven las pestañas).
pub const INFO_SIZE_BIG: [i32; 2] = [275, 406];
pub const INFO_SIZE_MIN: [i32; 2] = [160, 72];

/// Tamaño por defecto y mínimo de la ventana RadioCast (por debajo, la fila de filtros no cabe).
pub const RADIO_SIZE_DEFAULT: [i32; 2] = [1120, 680];
pub const RADIO_SIZE_MIN: [i32; 2] = [740, 320];

/// Salida al dispositivo de sonido en este sistema (sus ajustes son `device` y `buffer_ms`).
pub const DEVICE_OUTPUT: &str = if cfg!(windows) { "out_wasapi" } else { "out_cpal" };

/// Valores por defecto del aviso de cambio de pista (Preferencias → «Valores por defecto»).
pub const TOAST_DEFAULT: (bool, f32, u8) = (true, 4.0, 0);

/// Módulo de efecto en la configuración: "plugin/módulo", activado y parámetros.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DspCfg {
    pub key: String,
    pub enabled: bool,
    pub params: std::collections::BTreeMap<String, String>,
}

impl Config {
    /// Dispositivo configurado para la salida `id` (`None` = predeterminado).
    pub fn device_for(&self, id: &str) -> Option<String> {
        if id == DEVICE_OUTPUT {
            return self.device.clone();
        }
        self.plugin_settings.get(id).and_then(|m| m.get("device")).filter(|d| !d.starts_with('(')).cloned()
    }

    pub fn rg_config(&self) -> kinamp_engine::RgConfig {
        use kinamp_engine::RgMode;
        kinamp_engine::RgConfig {
            mode: match self.rg_mode { 1 => RgMode::Track, 2 => RgMode::Album, _ => RgMode::Off },
            preamp_db: self.rg_preamp,
            // Sin etiqueta ni medida (radio, canción aún sin medir): no se toca.
            fallback_db: 0.0,
            clip_protect: self.rg_clip,
        }
    }
}

/// Ajustes del volumen continuo: subida máxima (dB), tiempo (s) e intensidad.
pub const LEVEL_PRESETS: [[f64; 3]; 3] = [[6.0, 12.0, 0.5], [12.0, 6.0, 1.0], [18.0, 3.0, 1.0]];

impl Config {
    pub fn level_values(&self) -> [f64; 3] {
        LEVEL_PRESETS.get(self.level_preset as usize).copied().unwrap_or(self.level_user)
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            output: DEVICE_OUTPUT.into(),
            device: None,
            buffer_ms: 250,
            volume: 0.8,
            balance: 0.0,
            eq: EqParams::default(),
            record: false,
            disk_dir: crate::dirs_music().join("Kinamp"),
            disk_format: DiskFmt::Flac16,
            soundfont: None,
            skin: String::new(),
            show_eq: true,
            show_playlist: true,
            shuffle: false,
            repeat: Repeat::Off,
            playlist: Vec::new(),
            current: None,
            time_remaining: false,
            presets: Vec::new(),
            zoom: 0.0,
            smooth: false,
            tint_hue: 0,
            tint_sat: 100,
            tint_light: 0,
            eq_auto: false,
            eq_manual_preamp: 0.0,
            vis_mode: 0,
            win_pos: Vec::new(),
            pl_size: [275, 232],
            disabled_plugins: Vec::new(),
            synth_rate: 48000,
            crossfade: 0.0,
            fade_linear: false,
            show_bpm: true,
            rg_mode: 0,
            level_preset: 1,
            level_user: LEVEL_PRESETS[1],
            rg_preamp: 0.0,
            rg_clip: true,
            rg_scan: true,
            close_to_tray: false,
            tray_on_minimize: false,
            debug_log: false,
            dsp: Vec::new(),
            fx_limiter: true,
            fx_ceiling: -0.3,
            out_stereo: false,
            out_dither: 0,
            loudness_follow: false,
            toast: TOAST_DEFAULT.0,
            toast_secs: TOAST_DEFAULT.1,
            toast_corner: TOAST_DEFAULT.2,
            vis_show: false,
            vis_pos: None,
            vis_size: VIS_SIZE_DEFAULT,
            radio_size: RADIO_SIZE_DEFAULT,
            radio_show: false,
            radio_pos: None,
            radio_sort: [0, 0],
            radio_sort_desc: [false, false],
            library_dirs: Vec::new(),
            library_covers: true,
            fm_memory: vec![0; 6],
            band_size: [0, 0],
            tags_size: [0, 0],
            prefs_size: [0, 0],
            info_show: false,
            info_pos: None,
            info_size: INFO_SIZE_BIG,
            info_tab: 0,
            info_tint: true,
            system_media: true,
            resume: true,
            resume_pos: None,
            lyrics: true,
            // Privacidad: nada de peticiones remotas por defecto (decisión del usuario, 14-12-2026).
            lyrics_online: false,
            auto_info: false,
            auto_info_from: crate::apple::NAME.into(),
            language: String::new(),



            shade: [false; 3],
            always_on_top: false,
            plugin_settings: Default::default(),
        }
    }
}

/// Carpeta de configuración. Distribución portable (directorio propio / USB):
/// 1. `KINAMP_CONFIG_DIR` si está definida (pruebas);
/// 2. la carpeta del ejecutable si se puede escribir en ella (`config.toml` junto al exe);
/// 3. si no (p. ej. `Program Files`): `%APPDATA%\Kinamp` o `$XDG_CONFIG_HOME/kinamp`.
///
/// Se resuelve una vez por proceso.
pub fn config_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(d) = std::env::var_os("KINAMP_CONFIG_DIR") {
            return PathBuf::from(d);
        }
        if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))
            && writable(&d)
        {
            return d;
        }
        system_config_dir()
    })
    .clone()
}

/// ¿Se puede crear un fichero en `d`? (prueba real: los permisos declarados no bastan en Windows).
fn writable(d: &Path) -> bool {
    let t = d.join(".kinamp-write-test");
    let ok = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&t).is_ok();
    let _ = std::fs::remove_file(&t);
    ok
}

fn system_config_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            return PathBuf::from(a).join("Kinamp");
        }
    } else if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(x).join("kinamp");
    } else if let Some(h) = std::env::var_os("HOME") {
        return PathBuf::from(h).join(".config").join("kinamp");
    }
    std::env::temp_dir().join("kinamp")
}

impl Config {
    pub fn path() -> PathBuf {
        config_dir().join("config.toml")
    }

    /// Carga; si el fichero está corrupto se renombra a `.bak` y se usan los valores por defecto.
    pub fn load() -> (Config, Option<String>) {
        let p = Self::path();
        match std::fs::read_to_string(&p) {
            Err(_) => {
                let mut c = Config::default();
                c.migrate_scrobble();
                c.migrate_wasapi(false);
                c.off_by_default();
                (c, None)
            }
            Ok(t) => match toml::from_str::<Config>(&t) {
                Ok(mut c) => {
                    c.migrate_scrobble();
                    c.migrate_wasapi(cfg!(windows));
                    c.off_by_default();
                    (c, None)
                }
                Err(e) => {
                    let _ = std::fs::rename(&p, p.with_extension("toml.bak"));
                    (Config::default(), Some(format!("config.toml inválido (guardado como .bak): {e}")))
                }
            },
        }
    }

    /// `misc_scrobble` (Last.fm y ListenBrainz en un plugin) se partió el 15-12-2026 en
    /// `misc_lastfm` y `misc_listenbrainz`, desactivados por defecto. Mientras no haya ajustes
    /// de ninguno de los dos (primer arranque o configuración anterior): cada uno recibe los
    /// suyos de `misc_scrobble` y queda activo solo si `misc_scrobble` lo estaba y ese servicio
    /// tenía credenciales. Siempre deja `now_playing` y `radio` escritos: así la sección
    /// existe y no se repite (aunque el usuario active el plugin sin tocar nada más).
    fn migrate_scrobble(&mut self) {
        const NEW: [(&str, &str); 2] = [("misc_lastfm", "lf_"), ("misc_listenbrainz", "lb_")];
        if NEW.iter().any(|(id, _)| self.plugin_settings.contains_key(*id)) {
            return;
        }
        let old = self.plugin_settings.remove("misc_scrobble").unwrap_or_default();
        let was_on = !self.disabled_plugins.iter().any(|x| x == "misc_scrobble");
        self.disabled_plugins.retain(|x| x != "misc_scrobble");
        for (id, pre) in NEW {
            let mut kv: std::collections::BTreeMap<String, String> =
                old.iter().filter(|(k, _)| k.starts_with(pre) || *k == "now_playing" || *k == "radio").map(|(k, v)| (k.clone(), v.clone())).collect();
            let creds = kv.iter().any(|(k, v)| k.starts_with(pre) && !v.trim().is_empty());
            kv.entry("now_playing".into()).or_insert_with(|| "true".into());
            kv.entry("radio".into()).or_insert_with(|| "false".into());
            if !(was_on && creds) && !self.disabled_plugins.iter().any(|x| x == id) {
                self.disabled_plugins.push(id.to_string());
            }
            self.plugin_settings.insert(id.to_string(), kv);
        }
    }

    /// Plugins que hacen peticiones a servicios y no piden credenciales: desactivados la primera
    /// vez que se ven (después manda lo que elija el usuario). La marca `_seen` en sus ajustes
    /// evita volver a desactivarlos.
    fn off_by_default(&mut self) {
        for id in ["misc_musicbrainz"] {
            if self.plugin_settings.contains_key(id) {
                continue;
            }
            if !self.disabled_plugins.iter().any(|x| x == id) {
                self.disabled_plugins.push(id.to_string());
            }
            self.plugin_settings.insert(id.to_string(), [("_seen".to_string(), "1".to_string())].into_iter().collect());
        }
    }

    /// Windows tuvo dos salidas WASAPI hasta el 16-12-2026: `out_cpal` (compartida) y `out_wasapi`
    /// (exclusiva). Ahora es `out_wasapi` con un modo; `old` = la configuración viene de un fichero.
    /// El modo se guarda siempre: si falta, el fichero es de los de antes.
    fn migrate_wasapi(&mut self, old: bool) {
        let s = self.plugin_settings.entry("out_wasapi".into()).or_default();
        if s.contains_key("mode") {
            return;
        }
        let exclusive = old && self.output == "out_wasapi";
        s.insert("mode".into(), if exclusive { "Exclusivo (máxima fidelidad)" } else { "Compartido" }.into());
        let dev = s.remove("device").filter(|d| !d.starts_with('('));
        if !old {
            return;
        }
        if exclusive {
            self.device = dev;
        }
        if self.output == "out_cpal" {
            self.output = "out_wasapi".into();
        }
        // Quien tuviera desactivada la exclusiva seguía usando la otra.
        self.disabled_plugins.retain(|p| p != "out_wasapi" && p != "out_cpal");
    }

    pub fn save(&self) -> Result<(), String> {
        let p = Self::path();
        write_atomic(&p, &toml::to_string_pretty(self).map_err(|e| e.to_string())?)
    }
}

pub fn write_atomic(p: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    /// QA 05-12: «minimizar a la bandeja» pasó a «cerrar a la bandeja»; el valor guardado
    /// con el nombre antiguo se conserva.
    #[test]
    fn tray_option_keeps_old_key() {
        let c: super::Config = toml::from_str("minimize_to_tray = true
").unwrap();
        assert!(c.close_to_tray);
        let c: super::Config = toml::from_str("close_to_tray = true
").unwrap();
        assert!(c.close_to_tray);
        assert!(!super::Config::default().close_to_tray);
    }
    use super::*;

    #[test]
    fn roundtrip() {
        let mut c = Config::default();
        c.eq.bands[3].gain_db = -4.5;
        c.playlist.push(PathBuf::from("a/b.flac"));
        let t = toml::to_string_pretty(&c).unwrap();
        let d: Config = toml::from_str(&t).unwrap();
        assert_eq!(d.eq, c.eq);
        assert_eq!(d.playlist, c.playlist);
        // Campos ausentes → valores por defecto (compatibilidad hacia delante).
        let e: Config = toml::from_str("volume = 0.5\n").unwrap();
        assert_eq!(e.volume, 0.5);
        assert_eq!(e.output, DEVICE_OUTPUT);
    }

    #[test]
    fn wasapi_outputs_become_one() {
        let load = |t: &str| {
            let mut c: Config = toml::from_str(t).unwrap();
            c.migrate_wasapi(true);
            c
        };
        let mode = |c: &Config| c.plugin_settings["out_wasapi"]["mode"].clone();
        let c = load("output = \"out_cpal\"\ndevice = \"A\"\ndisabled_plugins = [\"out_wasapi\"]\n[plugin_settings.out_wasapi]\ndevice = \"B\"\n");
        assert_eq!((c.output.as_str(), mode(&c).as_str(), c.device.as_deref()), ("out_wasapi", "Compartido", Some("A")));
        assert!(c.disabled_plugins.is_empty());
        let mut c = load("output = \"out_wasapi\"\ndevice = \"A\"\n[plugin_settings.out_wasapi]\ndevice = \"B\"\n");
        assert_eq!((mode(&c).as_str(), c.device.as_deref()), ("Exclusivo (máxima fidelidad)", Some("B")));
        // La segunda vez no toca nada.
        c.plugin_settings.get_mut("out_wasapi").unwrap().insert("mode".into(), "Compartido".into());
        c.migrate_wasapi(true);
        assert_eq!(mode(&c), "Compartido");
    }

    /// `misc_scrobble` → `misc_lastfm` + `misc_listenbrainz` (15-12-2026).
    #[test]
    fn scrobble_split() {
        // Sin nada: los dos desactivados.
        let mut c = Config::default();
        c.migrate_scrobble();
        assert!(c.disabled_plugins.iter().any(|x| x == "misc_lastfm") && c.disabled_plugins.iter().any(|x| x == "misc_listenbrainz"));
        // Activo con token de ListenBrainz: ese sigue activo, con su token y sin claves ajenas.
        let mut c: Config = toml::from_str("[plugin_settings.misc_scrobble]\nlb_token = \"T\"\nradio = \"true\"\n").unwrap();
        c.migrate_scrobble();
        assert!(!c.disabled_plugins.iter().any(|x| x == "misc_listenbrainz"));
        assert!(c.disabled_plugins.iter().any(|x| x == "misc_lastfm"));
        let lb = &c.plugin_settings["misc_listenbrainz"];
        assert_eq!(lb.get("lb_token").map(String::as_str), Some("T"));
        assert_eq!(lb.get("radio").map(String::as_str), Some("true"));
        assert!(!c.plugin_settings["misc_lastfm"].contains_key("lb_token"));
        assert!(!c.plugin_settings.contains_key("misc_scrobble"));
        // Una vez migrado no se repite: el usuario puede activar el plugin.
        c.disabled_plugins.clear();
        let t = toml::to_string_pretty(&c).unwrap();
        let mut d: Config = toml::from_str(&t).unwrap();
        d.migrate_scrobble();
        assert!(d.disabled_plugins.is_empty());
        // Desactivado: los dos desactivados aunque hubiera credenciales.
        let mut c: Config = toml::from_str("disabled_plugins = [\"misc_scrobble\"]\n[plugin_settings.misc_scrobble]\nlb_token = \"T\"\n").unwrap();
        c.migrate_scrobble();
        assert!(c.disabled_plugins.iter().any(|x| x == "misc_listenbrainz") && !c.disabled_plugins.iter().any(|x| x == "misc_scrobble"));
    }
}
