//! Base común de los plugins de entrada basados en Symphonia (MPL-2.0, Rust puro).
//!
//! Cada plugin (`in_mp3`, `in_flac`, `in_ogg`, `in_wav`) activa en Symphonia solo
//! su códec/contenedor y define extensiones y magic bytes; aquí está el decoder.
//!
//! Seek: Symphonia `Accurate` deja la posición en o antes del objetivo; se
//! decodifica y descarta hasta el frame exacto (seek con precisión de muestra).
//!
//! Opus: Symphonia demuxa Ogg Opus pero no lo decodifica; las pistas Opus van a
//! [`opus::OpusDec`] (crate `opus-decoder`, Rust puro, MIT/Apache-2.0).

mod opus;

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use kinamp_core::{Decoder, InputConfig, InputPlugin, ReplayGain, Result, StreamSpec, TrackInfo, err};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};

use symphonia::core::meta::{MetadataOptions, StandardTag};
use symphonia::core::units::{Time, Timestamp};

pub struct SymphoniaInput {
    pub id: &'static str,
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    /// Reconoce la cabecera (primeros ≤ 64 bytes).
    pub magic: fn(&[u8]) -> bool,
    /// Etiqueta de códec para la UI.
    pub codec: &'static str,
    /// Recorte gapless leído del contenedor cuando Symphonia no lo aplica
    /// (p. ej. lista de edición MP4 o `iTunSMPB`).
    pub trim: Option<fn(&Path) -> Option<Trim>>,
}

/// Recorte de muestras de relleno del codificador, en segundos de la pista.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim {
    /// Muestras iniciales a descartar (priming).
    pub delay_s: f64,
    /// Duración reproducible (sin priming ni padding final), si se conoce.
    pub dur_s: Option<f64>,
}

impl SymphoniaInput {
    pub fn into_plugin(self) -> Arc<dyn InputPlugin> {
        Arc::new(self)
    }
}

impl InputPlugin for SymphoniaInput {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn description(&self) -> &'static str {
        "Decodificador Symphonia (Rust puro, MPL-2.0). Salida f64 sin pérdida          de resolución; seek exacto a la muestra."
    }
    fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        let ext = kinamp_core::has_extension(path, self.extensions);
        match ((self.magic)(header), ext) {
            (true, true) => 100,
            (true, false) => 80,
            (false, true) => 40,
            _ => 0,
        }
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let trim = self.trim.and_then(|f| f(path));
        Ok(Box::new(SymphoniaDecoder::open(path, self.codec, trim)?))
    }
}

/// Nombre legible de los códecs que pueden aparecer en Kinamp.
fn codec_name(c: symphonia::core::codecs::audio::AudioCodecId) -> &'static str {
    use symphonia::core::codecs::audio::well_known::*;
    match c {
        CODEC_ID_MP3 => "MP3",
        CODEC_ID_AAC => "AAC",
        CODEC_ID_VORBIS => "Vorbis",
        CODEC_ID_FLAC => "FLAC",
        CODEC_ID_ALAC => "ALAC",
        CODEC_ID_OPUS => "Opus",
        _ => "PCM",
    }
}

fn sym(e: SymError) -> kinamp_core::Error {
    err!("symphonia: {e}")
}

/// Decodificador de la pista: el de Symphonia o el Opus propio.
enum Dec {
    Sym(Box<dyn AudioDecoder>),
    Opus {
        dec: opus::OpusDec,
        /// Marca de tiempo (granulepos) del primer frame reproducible: inicio + pre-skip.
        origin: i64,
        /// Marca de tiempo del primer paquete de audio (límite inferior del seek).
        start: i64,
    },
}

pub struct SymphoniaDecoder {
    reader: Box<dyn FormatReader>,
    decoder: Dec,
    track_id: u32,
    info: TrackInfo,
    spec: StreamSpec,
    scratch: Vec<f64>,
    /// Frames a descartar tras un seek para llegar al frame exacto.
    skip_frames: u64,
    /// Priming (frames) y frames reproducibles según el contenedor.
    delay: u64,
    limit: Option<u64>,
    /// Frames reproducibles ya entregados (posición tras el priming).
    pos: u64,
}

/// WAV cuya cabecera RIFF declara menos bytes de los que tiene el fichero (algunos programas la
/// escriben antes de añadir sus bloques, p. ej. `atem`/`slic` de los bucles de ReCycle). Symphonia
/// los rechaza («chunk length exceeds parent»); ffmpeg y otros reproductores los aceptan. Se lee el
/// fichero tal cual, con la longitud RIFF corregida a la real.
struct RiffFix {
    file: File,
    /// Longitud RIFF real, en little endian (bytes 4..8 del fichero).
    riff: [u8; 4],
    pos: u64,
}

impl RiffFix {
    /// La longitud RIFF que corresponde a un fichero WAV de `len` bytes, si la declarada es menor.
    fn length(mut file: &File, len: u64) -> Option<[u8; 4]> {
        use std::io::{Read, Seek, SeekFrom};
        let mut h = [0u8; 12];
        let ok = file.read_exact(&mut h).is_ok();
        file.seek(SeekFrom::Start(0)).ok()?;
        let declared = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
        let real = u32::try_from(len.checked_sub(8)?).ok().filter(|&r| r < u32::MAX)?;
        (ok && &h[0..4] == b"RIFF" && &h[8..12] == b"WAVE" && declared < real).then(|| real.to_le_bytes())
    }
}

impl std::io::Read for RiffFix {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        for (i, b) in buf[..n].iter_mut().enumerate() {
            if let Some(k) = (self.pos + i as u64).checked_sub(4).filter(|&k| k < 4) {
                *b = self.riff[k as usize];
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for RiffFix {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.pos = self.file.seek(to)?;
        Ok(self.pos)
    }
}

impl MediaSource for RiffFix {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.file.metadata().map(|m| m.len()).ok()
    }
}

impl SymphoniaDecoder {
    /// Metadatos modificables (título de emisora, bitrate declarado…).
    pub fn info_mut(&mut self) -> &mut TrackInfo {
        &mut self.info
    }

    pub fn open(
path: &Path, codec_label: &str, trim: Option<Trim>) -> Result<Self> {
        let file = File::open(path)?;
        let file_len = file.metadata().map(|m| m.len()).ok();
        let src: Box<dyn MediaSource> = match file_len.and_then(|len| RiffFix::length(&file, len)) {
            Some(riff) => Box::new(RiffFix { file, riff, pos: 0 }),
            None => Box::new(file),
        };
        Self::open_source(src, path.extension().and_then(|e| e.to_str()), file_len, codec_label, trim)
    }

    /// Como [`open`](Self::open) sobre cualquier fuente (red…). `ext` = pista de formato;
    /// `codec_label` vacío = nombre del códec detectado.
    pub fn open_source(src: Box<dyn MediaSource>, ext: Option<&str>, file_len: Option<u64>, codec_label: &str, trim: Option<Trim>) -> Result<Self> {
        let mss = MediaSourceStream::new(src, MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(e) = ext {
            hint.with_extension(e);
        }
        let mut reader = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(sym)?;
        let track = reader
            .default_track(TrackType::Audio)
            .ok_or_else(|| err!("sin pista de audio"))?
            .clone();
        let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else {
            return Err(err!("la pista no es de audio"));
        };
        let is_opus = params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
        let (decoder, sample_rate, channels, delay, limit) = if is_opus {
            // Marcas de tiempo Ogg Opus = granulepos a 48 kHz, con el pre-skip incluido
            // (RFC 7845 §4); `num_frames` = granulepos de la última página.
            let dec = opus::OpusDec::new(params.extra_data.as_deref())?;
            let start = track.start_ts.get();
            let pre_skip = dec.head().pre_skip;
            let origin = start + pre_skip as i64;
            let limit = track.num_frames.map(|end| (end as i64 - origin).max(0) as u64);
            let channels = dec.head().channels as u16;
            (Dec::Opus { dec, origin, start }, 48_000, channels, pre_skip, limit)
        } else {
            let decoder = symphonia::default::get_codecs()
                .make_audio_decoder(&params, &AudioDecoderOptions::default())
                .map_err(sym)?;
            let sample_rate = params.sample_rate.ok_or_else(|| err!("frecuencia desconocida"))?;
            let channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(2) as u16;
            let delay = trim.map(|t| (t.delay_s * sample_rate as f64).round() as u64).unwrap_or(0);
            let limit = trim.and_then(|t| t.dur_s).map(|d| (d * sample_rate as f64).round() as u64);
            (Dec::Sym(decoder), sample_rate, channels, delay, limit)
        };
        let duration = match (track.num_frames, track.time_base) {
            _ if limit.is_some() => limit.map(|n| n as f64 / sample_rate as f64),
            (Some(n), Some(tb)) => tb
                .calc_time(symphonia::core::units::Timestamp::new(n as i64))
                .map(|t| t.as_secs_f64()),
            (Some(n), None) => Some(n as f64 / sample_rate as f64),
            _ => None,
        };
        let mut info = TrackInfo {
            duration,
            sample_rate,
            channels,
            // opus-decoder entrega PCM de 16 bits (convierte a f32 desde i16).
            bits_per_sample: if is_opus { Some(16) } else { params.bits_per_sample },
            // Un mismo contenedor puede llevar varios códecs (M4A: AAC o ALAC).
            codec: if params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_ALAC {
                "ALAC".to_string()
            } else if is_opus {
                "Opus".to_string()
            } else if codec_label.is_empty() {
                codec_name(params.codec).to_string()
            } else {
                codec_label.to_string()
            },
            ..Default::default()
        };
        if let (Some(len), Some(d)) = (file_len, duration)
            && d > 0.0
        {
            info.bitrate_kbps = Some((len as f64 * 8.0 / d / 1000.0).round() as u32);
        }
        let mut date_rank = 0u8;
        let mut meta = reader.metadata();
        if let Some(rev) = meta.skip_to_latest() {
            for tag in &rev.media.tags {
                match &tag.std {
                    Some(StandardTag::TrackTitle(s)) => info.title = Some(s.to_string()),
                    Some(StandardTag::Artist(s)) => info.artist = Some(s.to_string()),
                    Some(StandardTag::Album(s)) => info.album = Some(s.to_string()),
                    Some(StandardTag::ReplayGainTrackGain(s)) => info.rg.track_gain = ReplayGain::parse_num(s),
                    Some(StandardTag::ReplayGainTrackPeak(s)) => info.rg.track_peak = ReplayGain::parse_num(s),
                    Some(StandardTag::ReplayGainAlbumGain(s)) => info.rg.album_gain = ReplayGain::parse_num(s),
                    Some(StandardTag::ReplayGainAlbumPeak(s)) => info.rg.album_peak = ReplayGain::parse_num(s),
                    Some(StandardTag::AlbumArtist(s)) => info.album_artist = Some(s.to_string()),
                    Some(StandardTag::Genre(s)) if info.genre.is_none() => info.genre = Some(s.to_string()),
                    Some(StandardTag::IdentIsrc(s)) => info.isrc = Some(s.to_string()),
                    Some(StandardTag::Label(s)) => info.label = Some(s.to_string()),
                    Some(StandardTag::TrackNumber(n)) => info.track_no = u32::try_from(*n).ok().filter(|&n| n > 0),
                    Some(StandardTag::DiscNumber(n)) => info.disc_no = u32::try_from(*n).ok().filter(|&n| n > 0),
                    // Fecha: la más específica gana (publicación > grabación > año > original).
                    Some(StandardTag::ReleaseDate(s)) => set_date(&mut info, &mut date_rank, 4, s.to_string()),
                    Some(StandardTag::RecordingDate(s)) => set_date(&mut info, &mut date_rank, 3, s.to_string()),
                    Some(StandardTag::ReleaseYear(y)) => set_date(&mut info, &mut date_rank, 2, y.to_string()),
                    Some(StandardTag::OriginalReleaseDate(s)) => set_date(&mut info, &mut date_rank, 1, s.to_string()),
                    // ID3v2.3 guarda el año en TYER → RecordingYear.
                    Some(StandardTag::RecordingYear(y)) => set_date(&mut info, &mut date_rank, 2, y.to_string()),
                    Some(StandardTag::OriginalReleaseYear(y)) | Some(StandardTag::OriginalRecordingYear(y)) => {
                        set_date(&mut info, &mut date_rank, 1, y.to_string())
                    }
                    Some(StandardTag::OriginalRecordingDate(s)) => set_date(&mut info, &mut date_rank, 1, s.to_string()),
                    _ => {}
                }
            }
            info.cover = pick_cover(&rev.media.visuals);
        }
        Ok(SymphoniaDecoder {
            reader,
            decoder,
            track_id: track.id,
            info,
            spec: StreamSpec { sample_rate, channels },
            scratch: Vec::new(),
            skip_frames: delay,
            delay,
            limit,
            pos: 0,
        })
    }
}

impl Decoder for SymphoniaDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        self.spec
    }

    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let ch = self.spec.channels as usize;
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(0),
                // Fin de fichero truncado: se trata como fin de stream.
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(SymError::ResetRequired) => {
                    match &mut self.decoder {
                        Dec::Sym(d) => d.reset(),
                        Dec::Opus { dec, .. } => dec.reset(),
                    }
                    continue;
                }
                Err(e) => return Err(sym(e)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let frames = match &mut self.decoder {
                Dec::Sym(decoder) => {
                    let buf = match decoder.decode(&packet) {
                        Ok(b) => b,
                        // Paquete corrupto: se salta (comportamiento de reproductor, no de validador).
                        Err(SymError::DecodeError(_)) => continue,
                        Err(e) => return Err(sym(e)),
                    };
                    let got_ch = buf.spec().channels().count();
                    if buf.frames() > 0 && got_ch != ch {
                        return Err(err!("cambio de canales a mitad de stream ({ch}→{got_ch})"));
                    }
                    buf.copy_to_vec_interleaved(&mut self.scratch);
                    self.scratch.len() / ch
                }
                Dec::Opus { dec, .. } => match dec.decode(&packet.data, &mut self.scratch) {
                    // Padding final marcado por el granulepos de la última página; con
                    // `limit` conocido es redundante, sin él (stream no buscable) es la única fuente.
                    Ok(n) => n.saturating_sub(packet.trim_end.get() as usize),
                    // Paquete corrupto: se salta, como en Symphonia.
                    Err(_) => continue,
                },
            };
            if frames == 0 {
                continue;
            }
            let skip = (self.skip_frames as usize).min(frames);
            self.skip_frames -= skip as u64;
            if skip == frames {
                continue;
            }
            let mut n = frames - skip;
            if let Some(l) = self.limit {
                n = n.min(l.saturating_sub(self.pos) as usize);
                if n == 0 {
                    return Ok(0); // padding final del codificador
                }
            }
            out.extend_from_slice(&self.scratch[skip * ch..(skip + n) * ch]);
            self.pos += n as u64;
            return Ok(n);
        }
    }

    fn seek(&mut self, secs: f64) -> Result<f64> {
        if let Dec::Opus { .. } = self.decoder {
            return self.seek_opus(secs);
        }
        let fs = self.spec.sample_rate as f64;
        let delay_s = self.delay as f64 / fs;
        let pos = self.seek_media(secs.max(0.0) + delay_s)? - delay_s;
        self.pos = (pos.max(0.0) * fs).round() as u64;
        Ok(pos.max(0.0))
    }
}

impl SymphoniaDecoder {
    /// Seek en tiempo del medio (incluye el priming).
    fn seek_media(&mut self, secs: f64) -> Result<f64> {
        let time = Time::try_from_secs_f64(secs).ok_or_else(|| err!("tiempo inválido"))?;
        let r = self
            .reader
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track_id) })
            .map_err(sym)?;
        if let Dec::Sym(d) = &mut self.decoder {
            d.reset();
        }
        let tb = self.reader.tracks().iter().find(|t| t.id == self.track_id).and_then(|t| t.time_base);
        let actual = tb
            .and_then(|tb| tb.calc_time(r.actual_ts))
            .map(|t| t.as_secs_f64())
            .unwrap_or(secs);
        let fs = self.spec.sample_rate as f64;
        let target = (secs * fs).round();
        let got = (actual * fs).round();
        self.skip_frames = (target - got).max(0.0) as u64;
        Ok(actual.max(secs.min(actual + self.skip_frames as f64 / fs)))
    }

    /// Seek Opus exacto a la muestra en marcas de tiempo enteras (granulepos), con
    /// pre-roll de [`opus::PREROLL`] frames que se decodifican y descartan.
    fn seek_opus(&mut self, secs: f64) -> Result<f64> {
        let Dec::Opus { dec, origin, start } = &mut self.decoder else {
            unreachable!("seek_opus solo con Dec::Opus")
        };
        let mut pos = (secs.max(0.0) * 48_000.0).round() as u64;
        if let Some(l) = self.limit {
            pos = pos.min(l);
        }
        let target = *origin + pos as i64;
        let pre = (target - opus::PREROLL as i64).max(*start);
        let r = self
            .reader
            .seek(SeekMode::Accurate, SeekTo::Timestamp { ts: Timestamp::new(pre), track_id: self.track_id })
            .map_err(sym)?;
        dec.reset();
        // El demuxer se detiene en el paquete que contiene `pre` (pts ≤ pre ≤ target).
        self.skip_frames = (target - r.actual_ts.get()).max(0) as u64;
        self.pos = pos;
        Ok(pos as f64 / 48_000.0)
    }
}

fn set_date(info: &mut TrackInfo, rank: &mut u8, r: u8, v: String) {
    let v = v.trim().to_string();
    if r > *rank && !v.is_empty() {
        *rank = r;
        info.date = Some(v);
    }
}

/// Portada: la marcada como frontal; si no hay, la primera imagen (≤ 16 MiB).
fn pick_cover(vs: &[symphonia::core::meta::Visual]) -> Option<kinamp_core::Cover> {
    use symphonia::core::meta::StandardVisualKey;
    let ok = |v: &&symphonia::core::meta::Visual| !v.data.is_empty() && v.data.len() <= 16 << 20;
    let v = vs.iter().filter(ok).find(|v| v.usage == Some(StandardVisualKey::FrontCover)).or_else(|| vs.iter().find(ok))?;
    let mime = v
        .media_type
        .clone()
        .filter(|m| m.starts_with("image/"))
        .unwrap_or_else(|| kinamp_core::Cover::sniff(&v.data).to_string());
    Some(kinamp_core::Cover { mime, data: v.data.to_vec().into() })
}
