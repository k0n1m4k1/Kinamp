//! Plugin de entrada MIDI (.mid/.midi/.kar) renderizado con SoundFont vía `rustysynth`.
//!
//! El secuenciador es propio (no `rustysynth::MidiFileSequencer`) por dos motivos:
//! 1. `MidiFileSequencer` no tiene seek; aquí el seek es O(eventos) con *chase* de
//!    controladores (programa, CC, pitch bend) sin renderizar audio.
//! 2. Necesitamos el título (meta 0x03 / `@T` de .kar), que `rustysynth` no expone.
//!
//! Ajustes de calidad elegidos (`SynthesizerSettings`):
//! - `maximum_polyphony = 256`: máximo que admite rustysynth (rango 8..=256; defecto 64).
//!   Con 64 voces un piano con pedal + capas de estéreo roba voces audiblemente.
//! - `block_size = 32` frames (0,67 ms a 48 kHz; defecto 64): rustysynth actualiza
//!   envolventes, LFO, pitch bend y aplica eventos a tasa de bloque, así que un bloque
//!   menor = control más fino y menos jitter temporal. Coste medido (test
//!   `render_speed_block_sizes`, 16 notas de piano, 48 kHz, 2 ejecuciones): bloque 8 ≈ ×33–37
//!   tiempo real, 16 ≈ ×41–58, 32 ≈ ×67–81, 64 ≈ ×81–91. 32 cuesta ~10–20 % más que 64.
//! - `enable_reverb_and_chorus = true`: defecto GM. Los envíos iniciales por canal son
//!   los de rustysynth (reverb CC91 = 40, chorus CC93 = 0), que coinciden con el valor
//!   por defecto de GM2/Roland GS para reverb y dejan el chorus seco salvo que el MIDI
//!   lo pida.
//! - Interpolación: rustysynth solo implementa lineal (no es configurable).
//! - Salida f32 del sintetizador → f64 sin cuantizar.
//!
//! Cola de release: tras el último evento se renderizan [`TAIL_SECS`] s fijos para que
//! suenen release de envolvente y reverb. La duración reportada es exacta en frames:
//! `último evento + TAIL_SECS`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kinamp_core::{Decoder, InputConfig, InputPlugin, Result, StreamSpec, TrackInfo, err};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};

/// Segundos renderizados tras el último evento (release + cola de reverb).
pub const TAIL_SECS: f64 = 1.5;
const DEFAULT_RATE: u32 = 48_000;
const BLOCK_SIZE: usize = 32;
const MAX_POLYPHONY: usize = 256;
pub mod dls;
pub mod sysout;

/// Frames por llamada a `read` (≈21 ms a 48 kHz).
const CHUNK: usize = 1024;

// ---------------------------------------------------------------- SMF

#[derive(Debug, Clone, Copy)]
struct Ev {
    frame: u64,
    status: u8,
    d1: u8,
    d2: u8,
}

/// Resultado del análisis de un Standard MIDI File.
#[derive(Debug, Clone, Default)]
pub struct Smf {
    /// (segundos, status, data1, data2) de mensajes de canal, en orden de reproducción.
    events: Vec<(f64, u8, u8, u8)>,
    /// Instante del último evento de cualquier tipo (incluye End of Track).
    pub end_secs: f64,
    pub title: Option<String>,
    pub artist: Option<String>,
}

fn read_vlq(d: &[u8], i: &mut usize) -> Option<u32> {
    let mut v: u32 = 0;
    for _ in 0..4 {
        let b = *d.get(*i)?;
        *i += 1;
        v = (v << 7) | u32::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Texto MIDI: UTF-8 si es válido, si no Latin-1 (lo habitual en .kar antiguos).
fn decode_text(b: &[u8]) -> String {
    let s = match std::str::from_utf8(b) {
        Ok(s) => s.to_owned(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    };
    s.trim_matches(|c: char| c.is_whitespace() || c == '\0')
        .to_owned()
}

impl Smf {
    pub fn parse(data: &[u8]) -> Result<Smf> {
        if data.len() < 14 || &data[0..4] != b"MThd" {
            return Err(err!("MIDI: falta la cabecera MThd"));
        }
        let hlen = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
        if hlen < 6 || 8 + hlen > data.len() {
            return Err(err!("MIDI: cabecera MThd corrupta"));
        }
        let format = u16::from_be_bytes([data[8], data[9]]);
        let division = u16::from_be_bytes([data[12], data[13]]);
        if format > 1 {
            return Err(err!("MIDI: formato {format} no soportado (solo 0 y 1)"));
        }
        if division == 0 {
            return Err(err!("MIDI: división de tiempo 0"));
        }

        // (tick, orden global, kind) — kind: Channel(st,d1,d2) | Tempo(us/qn)
        enum K {
            Ch(u8, u8, u8),
            Tempo(u32),
        }
        let mut raw: Vec<(u64, K)> = Vec::new();
        let mut end_tick: u64 = 0;
        let mut track_name: Option<String> = None;
        let mut kar_t: Vec<String> = Vec::new();

        let mut p = 8 + hlen;
        let mut track_idx = 0usize;
        while p + 8 <= data.len() {
            let id = &data[p..p + 4];
            let len =
                u32::from_be_bytes([data[p + 4], data[p + 5], data[p + 6], data[p + 7]]) as usize;
            let start = p + 8;
            let end = start.saturating_add(len).min(data.len()); // pista truncada: se tolera
            p = start.saturating_add(len);
            if id != b"MTrk" {
                continue;
            }
            let trk = &data[start..end];
            let mut i = 0usize;
            let mut tick: u64 = 0;
            let mut running: u8 = 0;
            while i < trk.len() {
                let Some(delta) = read_vlq(trk, &mut i) else {
                    break;
                };
                tick += u64::from(delta);
                let Some(&b0) = trk.get(i) else { break };
                let status = if b0 & 0x80 != 0 {
                    i += 1;
                    b0
                } else if running != 0 {
                    running
                } else {
                    break; // byte de datos sin running status: pista corrupta
                };
                match status {
                    0x80..=0xEF => {
                        running = status;
                        let n = if matches!(status & 0xF0, 0xC0 | 0xD0) {
                            1
                        } else {
                            2
                        };
                        if i + n > trk.len() {
                            break;
                        }
                        let d1 = trk[i] & 0x7F;
                        let d2 = if n == 2 { trk[i + 1] & 0x7F } else { 0 };
                        i += n;
                        raw.push((tick, K::Ch(status, d1, d2)));
                        end_tick = end_tick.max(tick);
                    }
                    0xF0 | 0xF7 => {
                        let Some(l) = read_vlq(trk, &mut i) else {
                            break;
                        };
                        i += l as usize;
                        end_tick = end_tick.max(tick);
                    }
                    0xFF => {
                        let Some(&ty) = trk.get(i) else { break };
                        i += 1;
                        let Some(l) = read_vlq(trk, &mut i) else {
                            break;
                        };
                        let l = l as usize;
                        let body = &trk[i.min(trk.len())..(i + l).min(trk.len())];
                        i += l;
                        end_tick = end_tick.max(tick);
                        match ty {
                            0x51 if body.len() >= 3 => {
                                let us = (u32::from(body[0]) << 16)
                                    | (u32::from(body[1]) << 8)
                                    | u32::from(body[2]);
                                if us > 0 {
                                    raw.push((tick, K::Tempo(us)));
                                }
                            }
                            0x03 if track_idx == 0 && track_name.is_none() => {
                                let t = decode_text(body);
                                if !t.is_empty() {
                                    track_name = Some(t);
                                }
                            }
                            0x01 if body.starts_with(b"@T") => kar_t.push(decode_text(&body[2..])),
                            0x2F => break,
                            _ => {}
                        }
                    }
                    _ => break, // 0xF1..0xFE no válidos en SMF
                }
            }
            track_idx += 1;
        }

        // Orden estable por tick: dentro del mismo tick se respeta pista y orden original.
        raw.sort_by_key(|(t, _)| *t);

        // Conversión tick → segundos.
        let smpte = division & 0x8000 != 0;
        let (fps, tpf) = ((division >> 8) as u8 as i8, division & 0xFF);
        let smpte_tick_secs = if smpte {
            let fps = match -i32::from(fps) {
                29 => 29.97,
                f => f64::from(f),
            };
            if fps <= 0.0 || tpf == 0 {
                return Err(err!("MIDI: división SMPTE inválida"));
            }
            1.0 / (fps * f64::from(tpf))
        } else {
            0.0
        };
        let ppq = f64::from(division);
        let mut tempo_us = 500_000.0_f64; // 120 BPM por defecto (SMF)
        let mut last_tick = 0u64;
        let mut secs = 0.0f64;
        let mut to_secs = |tick: u64, tempo_us: f64| -> f64 {
            if smpte {
                return tick as f64 * smpte_tick_secs;
            }
            secs += (tick - last_tick) as f64 * tempo_us / (ppq * 1e6);
            last_tick = tick;
            secs
        };

        let mut events = Vec::with_capacity(raw.len());
        for (tick, k) in &raw {
            let t = to_secs(*tick, tempo_us);
            match *k {
                K::Tempo(us) => tempo_us = f64::from(us),
                K::Ch(st, d1, d2) => events.push((t, st, d1, d2)),
            }
        }
        // `end_tick` ≥ todo tick de `raw`, así que la conversión sigue siendo monótona.
        let end_secs = to_secs(end_tick, tempo_us);

        let (title, artist) = if !kar_t.is_empty() {
            (
                kar_t.first().cloned().filter(|s| !s.is_empty()),
                kar_t.get(1).cloned().filter(|s| !s.is_empty()),
            )
        } else {
            (track_name, None)
        };
        Ok(Smf {
            events,
            end_secs,
            title,
            artist,
        })
    }

    pub fn duration(&self) -> f64 {
        self.end_secs + TAIL_SECS
    }

    pub fn event_count(&self) -> usize {
        self.events.len()
    }
}

// ---------------------------------------------------------------- SoundFont

/// Rutas candidatas en orden de prioridad (ver doc del crate en el informe).
pub fn soundfont_candidates(cfg: &InputConfig) -> Vec<PathBuf> {
    fn sf2_in(dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_file() && kinamp_core::has_extension(p, &["sf2"]))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
    let mut c = Vec::new();
    if let Some(p) = &cfg.soundfont {
        c.push(p.clone());
    }
    if let Some(p) = std::env::var_os("KINAMP_SOUNDFONT") {
        c.push(PathBuf::from(p));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("soundfonts")))
    {
        c.extend(sf2_in(&dir));
    }
    if let Some(dir) = user_soundfont_dir() {
        c.extend(sf2_in(&dir));
    }
    c.push(PathBuf::from("/usr/share/sounds/sf2/FluidR3_GM.sf2"));
    c.push(PathBuf::from("/usr/share/sounds/sf2/default-GM.sf2"));
    c.extend(sf2_in(Path::new("/usr/share/soundfonts")));
    c
}

/// `%APPDATA%\Kinamp\soundfonts` (Windows) o `$XDG_CONFIG_HOME|~/.config/kinamp/soundfonts`.
pub fn user_soundfont_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Kinamp").join("soundfonts"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join("kinamp").join("soundfonts"))
    }
}

/// Primera ruta existente de [`soundfont_candidates`], o error que dice dónde ponerlo.
pub fn find_soundfont(cfg: &InputConfig) -> Result<PathBuf> {
    let c = soundfont_candidates(cfg);
    if let Some(p) = c.iter().find(|p| p.is_file()) {
        return Ok(p.clone());
    }
    let user = user_soundfont_dir()
        .map(|d| d.display().to_string())
        .unwrap_or_else(|| "(sin directorio de config)".into());
    Err(err!(
        "MIDI: no se encontró ningún SoundFont (.sf2). Opciones: configúralo en Kinamp, \
         define KINAMP_SOUNDFONT=<ruta.sf2>, o copia un .sf2 en la carpeta 'soundfonts' junto al \
         ejecutable o en {user}. En Ubuntu: 'sudo apt install fluid-soundfont-gm'. Rutas probadas: {}",
        c.iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("; ")
    ))
}

// ---------------------------------------------------------------- plugin

/// Motor de síntesis elegido en el ajuste `engine`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    /// rustysynth con el .sf2 configurado.
    #[default]
    SoundFont,
    /// rustysynth con `gm.dls` de Windows (Roland GS Sound Set, el banco del
    /// "Microsoft GS Wavetable Synth") convertido a SF2 al vuelo ([`dls`]).
    GsWavetable,
    /// Eventos a un puerto MIDI del sistema ([`sysout`]); el audio lo produce el SO o
    /// el aparato externo, fuera de la cadena de Kinamp (sin EQ/ReplayGain/grabación).
    System,
}

pub const ENGINE_SF2: &str = "SoundFont (.sf2)";
pub const ENGINE_GS: &str = "GS Wavetable de Windows (gm.dls)";
pub const ENGINE_SYS: &str = "Salida MIDI del sistema";

impl Engine {
    pub fn from_label(s: &str) -> Engine {
        match s {
            ENGINE_GS => Engine::GsWavetable,
            ENGINE_SYS => Engine::System,
            _ => Engine::SoundFont,
        }
    }
}

/// Clave de caché del banco convertido desde gm.dls.
const GS_KEY: &str = "<gm.dls>";

/// Efectos del sintetizador SoundFont (ajustes del plugin; se aplican al abrir la pista).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fx {
    /// Reverb del SF2. Apagada: envío CC91 a 0 en los 16 canales y se ignoran los del fichero.
    pub reverb: bool,
    /// Chorus («eco» de modulación). Apagado: igual con CC93.
    pub chorus: bool,
    /// Ganancia lineal sobre la salida del sintetizador.
    pub gain: f32,
}

impl Default for Fx {
    fn default() -> Self {
        Fx { reverb: true, chorus: true, gain: 1.0 }
    }
}

#[derive(Default)]
pub struct MidPlugin {
    /// Último SoundFont cargado: FluidR3_GM son 148 MB y ~0,5 s de carga; se reutiliza
    /// entre pistas. Retiene su memoria mientras viva el plugin.
    cache: Mutex<Option<(PathBuf, Arc<SoundFont>)>>,
    engine: Mutex<Engine>,
    midi_out: Mutex<String>,
    fx: Mutex<Fx>,
}

impl MidPlugin {
    pub fn engine(&self) -> Engine {
        *self.engine.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// gm.dls → SF2 en memoria (medido: 3,4 MB, 10,5 ms de conversión + 1,25 ms de carga).
    fn gs_soundfont() -> Result<SoundFont> {
        let p = dls::system_dls().ok_or_else(|| err!(r"MIDI: no existe %SystemRoot%\System32\drivers\gm.dls"))?;
        let sf2 = dls::dls_to_sf2(&fs::read(&p)?).map_err(|e| err!("gm.dls: {e}"))?;
        SoundFont::new(&mut std::io::Cursor::new(sf2)).map_err(|e| err!("gm.dls convertido: {e}"))
    }

    fn soundfont(&self, cfg: &InputConfig) -> Result<Arc<SoundFont>> {
        let gs = self.engine() == Engine::GsWavetable;
        let path = if gs { PathBuf::from(GS_KEY) } else { find_soundfont(cfg)? };
        let mut g = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((p, sf)) = g.as_ref()
            && *p == path
        {
            return Ok(sf.clone());
        }
        let sf = Arc::new(if gs {
            Self::gs_soundfont()?
        } else {
            let mut f = std::io::BufReader::new(fs::File::open(&path)?);
            SoundFont::new(&mut f).map_err(|e| err!("SoundFont {}: {e}", path.display()))?
        });
        *g = Some((path, sf.clone()));
        Ok(sf)
    }
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    Arc::new(MidPlugin::default())
}

fn info_from(smf: &Smf, sr: u32, file_len: u64) -> TrackInfo {
    let dur = smf.duration();
    TrackInfo {
        title: smf.title.clone(),
        artist: smf.artist.clone(),
        album: None,
        duration: Some(dur),
        bitrate_kbps: (dur > 0.0).then(|| (file_len as f64 * 8.0 / dur / 1000.0).round() as u32),
        sample_rate: sr,
        channels: 2,
        bits_per_sample: None,
        codec: "MIDI".into(),
        rg: Default::default(),
        ..Default::default()
    }
}

fn rate(cfg: &InputConfig) -> u32 {
    if cfg.synth_rate == 0 {
        DEFAULT_RATE
    } else {
        cfg.synth_rate
    }
}

impl InputPlugin for MidPlugin {
    fn id(&self) -> &'static str {
        "in_mid"
    }
    fn name(&self) -> &'static str {
        "MIDI (SF2 / GS / puerto MIDI)"
    }
    fn description(&self) -> &'static str {
        "Secuenciador SMF propio con tres motores: SoundFont 2 (rustysynth, MIT), el banco          GS de Windows (gm.dls convertido a SF2) o envío a un puerto MIDI del sistema          (winmm / ALSA). Con salida del sistema el audio no pasa por Kinamp."
    }
    fn configure(&self, key: &str, value: &str) {
        match key {
            "engine" => *self.engine.lock().unwrap_or_else(|e| e.into_inner()) = Engine::from_label(value),
            "midi_out" => *self.midi_out.lock().unwrap_or_else(|e| e.into_inner()) = value.to_string(),
            "reverb" => self.fx.lock().unwrap_or_else(|e| e.into_inner()).reverb = value != "false",
            "chorus" => self.fx.lock().unwrap_or_else(|e| e.into_inner()).chorus = value != "false",
            "gain_db" => {
                let db: f32 = value.parse().unwrap_or(0.0);
                self.fx.lock().unwrap_or_else(|e| e.into_inner()).gain = 10f32.powf(db.clamp(-24.0, 12.0) / 20.0);
            }
            _ => {}
        }
    }
    fn release(&self) {
        // El SoundFont (hasta cientos de MB) se suelta; un decoder activo conserva su Arc.
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    fn settings(&self) -> Vec<kinamp_core::SettingDef> {
        use kinamp_core::{SettingDef, SettingKind};
        let mut engines = vec![ENGINE_SF2.to_string()];
        if cfg!(windows) {
            engines.push(ENGINE_GS.into());
        }
        engines.push(ENGINE_SYS.into());
        let mut ports = vec![sysout::DEFAULT_DEVICE.to_string()];
        ports.extend(sysout::devices());
        vec![
            SettingDef {
                key: "engine",
                label: "Motor",
                help: "SoundFont: el .sf2 elegido abajo. GS Wavetable: el banco de Windows (gm.dls)                        sintetizado por Kinamp, con EQ y ReplayGain. Salida del sistema: envía el MIDI al                        puerto elegido (sinte del SO o aparato externo); ese audio no pasa por Kinamp.",
                kind: SettingKind::Choice(engines),
                default: ENGINE_SF2.into(),
            },
            SettingDef {
                key: "midi_out",
                label: "Puerto MIDI",
                help: "Solo con 'Salida MIDI del sistema'. Por defecto: MIDI Mapper en Windows; en Linux                        el primer FluidSynth/TiMidity del secuenciador ALSA.",
                kind: SettingKind::Choice(ports),
                default: sysout::DEFAULT_DEVICE.into(),
            },
            SettingDef {
                key: "soundfont",
                label: "SoundFont (.sf2)",
                help: "Banco de instrumentos. Se carga al reproducir el primer MIDI.",
                kind: SettingKind::File { filter: &["sf2"] },
                default: String::new(),
            },
            SettingDef {
                key: "synth_rate",
                label: "Frecuencia de síntesis",
                help: "Hz de render del sintetizador (el motor remuestrea si la salida difiere).",
                kind: SettingKind::Choice(vec!["44100".into(), "48000".into(), "96000".into()]),
                default: "48000".into(),
            },
            SettingDef {
                key: "reverb",
                label: "Reverb",
                help: "Reverb del sintetizador (SoundFont y GS Wavetable). Activada: la que pida el MIDI (40 por defecto, GM). Desactivada: sin reverb aunque el MIDI la pida. Se aplica al abrir la pista.",
                kind: SettingKind::Bool,
                default: "true".into(),
            },
            SettingDef {
                key: "chorus",
                label: "Chorus / eco",
                help: "Chorus del sintetizador (el «eco» de modulación de GM). Activado: el que pida el MIDI (0 por defecto). Desactivado: nunca. Se aplica al abrir la pista.",
                kind: SettingKind::Bool,
                default: "true".into(),
            },
            SettingDef {
                key: "gain_db",
                label: "Ganancia",
                help: "Ganancia sobre la salida del sintetizador, antes del EQ y los efectos. 0 dB = nivel de rustysynth (volumen maestro 0,5). Se aplica al abrir la pista.",
                kind: SettingKind::Float { min: -24.0, max: 12.0, step: 0.5, unit: "dB" },
                default: "0.0".into(),
            },
        ]
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["mid", "midi", "kar"]
    }
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        if header.starts_with(b"MThd") {
            100
        } else if kinamp_core::has_extension(path, self.extensions()) {
            30
        } else {
            0
        }
    }
    fn read_info(&self, path: &Path, cfg: &InputConfig) -> Result<TrackInfo> {
        // Sin SoundFont: la playlist no debe cargar 148 MB por fichero.
        let data = fs::read(path)?;
        let smf = Smf::parse(&data)?;
        Ok(info_from(&smf, rate(cfg), data.len() as u64))
    }
    fn open(&self, path: &Path, cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let data = fs::read(path)?;
        let smf = Smf::parse(&data)?;
        let sr = rate(cfg);
        if self.engine() == Engine::System {
            let dev = self.midi_out.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let mut info = info_from(&smf, sr, data.len() as u64);
            info.codec = "MIDI (salida del sistema)".into();
            let d = sysout::SysOutDecoder::new(smf.events.clone(), smf.duration(), sr, info, dev);
            return Ok(Box::new(d));
        }
        let sf = self.soundfont(cfg)?;
        let fx = *self.fx.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Box::new(MidDecoder::new(&smf, sf, sr, data.len() as u64, fx)?))
    }
}

// ---------------------------------------------------------------- decoder

pub struct MidDecoder {
    synth: Synthesizer,
    events: Vec<Ev>,
    next: usize,
    pos: u64,
    total: u64,
    sr: u32,
    info: TrackInfo,
    bl: Vec<f32>,
    br: Vec<f32>,
    fx: Fx,
}

impl MidDecoder {
    pub fn new(smf: &Smf, sf: Arc<SoundFont>, sr: u32, file_len: u64, fx: Fx) -> Result<Self> {
        let mut s = SynthesizerSettings::new(sr as i32);
        s.block_size = BLOCK_SIZE;
        s.maximum_polyphony = MAX_POLYPHONY;
        // Sin ninguno de los dos, ni se crean las unidades de efecto (menos CPU).
        s.enable_reverb_and_chorus = fx.reverb || fx.chorus;
        let synth = Synthesizer::new(&sf, &s).map_err(|e| err!("MIDI: sintetizador: {e}"))?;
        let f = f64::from(sr);
        let events = smf
            .events
            .iter()
            .map(|&(t, status, d1, d2)| Ev {
                frame: (t * f).round() as u64,
                status,
                d1,
                d2,
            })
            .collect();
        let info = info_from(smf, sr, file_len);
        Ok(Self {
            synth,
            events,
            next: 0,
            pos: 0,
            total: (smf.duration() * f).round() as u64,
            sr,
            info,
            bl: vec![0.0; CHUNK],
            br: vec![0.0; CHUNK],
            fx,
        })
        .map(|mut d| {
            d.mute_sends(None);
            d
        })
    }

    /// Envíos de reverb/chorus a 0 donde estén desactivados (`None` = los 16 canales).
    fn mute_sends(&mut self, ch: Option<i32>) {
        for c in ch.map_or(0..16, |c| c..c + 1) {
            if !self.fx.reverb {
                self.synth.process_midi_message(c, 0xB0, 0x5B, 0);
            }
            if !self.fx.chorus {
                self.synth.process_midi_message(c, 0xB0, 0x5D, 0);
            }
        }
    }

    fn dispatch(&mut self, e: Ev) {
        let (ch, cmd) = (i32::from(e.status & 0x0F), i32::from(e.status & 0xF0));
        if cmd == 0xB0 && ((e.d1 == 0x5B && !self.fx.reverb) || (e.d1 == 0x5D && !self.fx.chorus)) {
            return;
        }
        self.synth.process_midi_message(ch, cmd, i32::from(e.d1), i32::from(e.d2));
        // «Reset all controllers» devuelve los envíos a su valor por defecto.
        if cmd == 0xB0 && e.d1 == 0x79 {
            self.mute_sends(Some(ch));
        }
    }
}

impl Decoder for MidDecoder {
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
        let mut done = 0usize;
        while done < CHUNK && self.pos < self.total {
            while let Some(&e) = self.events.get(self.next) {
                if e.frame > self.pos {
                    break;
                }
                self.dispatch(e);
                self.next += 1;
            }
            let until_ev = self
                .events
                .get(self.next)
                .map_or(u64::MAX, |e| e.frame - self.pos);
            let n = ((CHUNK - done) as u64)
                .min(self.total - self.pos)
                .min(until_ev)
                .max(1) as usize;
            let (l, r) = (&mut self.bl[..n], &mut self.br[..n]);
            self.synth.render(l, r);
            out.reserve(2 * n);
            let g = f64::from(self.fx.gain);
            for k in 0..n {
                out.push(f64::from(l[k]) * g);
                out.push(f64::from(r[k]) * g);
            }
            self.pos += n as u64;
            done += n;
        }
        Ok(done)
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        let target = (secs.max(0.0) * f64::from(self.sr)).round() as u64;
        let target = target.min(self.total);
        // Chase: estado de canal (programa, banco, CC, pitch bend, RPN) sin notas.
        self.synth.reset();
        self.mute_sends(None);
        self.next = 0;
        while let Some(&e) = self.events.get(self.next) {
            if e.frame >= target {
                break;
            }
            if !matches!(e.status & 0xF0, 0x80 | 0x90 | 0xA0) {
                self.dispatch(e);
            }
            self.next += 1;
        }
        self.pos = target;
        Ok(target as f64 / f64::from(self.sr))
    }
}

#[cfg(test)]
mod tests;

kinamp_core::export_plugins!(input: plugin());
