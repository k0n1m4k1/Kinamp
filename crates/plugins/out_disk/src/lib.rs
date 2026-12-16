//! Plugin de salida a disco: WAV (16/24 bit con dither TPDF, 32 bit float) y FLAC
//! (16/24 bit, codificador `flacenc`, Rust puro).
//!
//! Dos usos:
//! - **Salida principal**: `write` no bloquea → el motor renderiza a la velocidad de
//!   la CPU ("directo a disco").
//! - **Grabación paralela**: el motor abre un segundo sink de este plugin y le pasa
//!   la misma señal que al dispositivo ("mientras lo escuchas").
//!
//! Invariante: el fichero queda válido al llamar a `drain` o al soltar el sink
//! (cabeceras con longitudes reales). Si el proceso muere antes, el WAV queda con
//! longitud 0 en cabecera y el FLAC con total_samples 0 (ambos legibles por la
//! mayoría de decodificadores, que leen hasta EOF).

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flacenc::bitsink::MemSink;
use flacenc::component::{BitRepr, StreamInfo};
use flacenc::config;
use flacenc::error::{Verified, Verify};
use flacenc::source::{Context, Fill, FrameBuf};
use kinamp_core::{Cover, OutputPlugin, OutputRequest, OutputSink, Result, SampleFormat, StreamSpec, TrackInfo, err};
use kinamp_dsp::dither::Quantizer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskFormat {
    Wav16,
    Wav24,
    WavF32,
    Flac16,
    Flac24,
}

impl DiskFormat {
    pub const ALL: [DiskFormat; 5] =
        [DiskFormat::Flac16, DiskFormat::Flac24, DiskFormat::Wav16, DiskFormat::Wav24, DiskFormat::WavF32];
    pub fn label(self) -> &'static str {
        match self {
            DiskFormat::Wav16 => "WAV 16 bit",
            DiskFormat::Wav24 => "WAV 24 bit",
            DiskFormat::WavF32 => "WAV 32 bit float",
            DiskFormat::Flac16 => "FLAC 16 bit",
            DiskFormat::Flac24 => "FLAC 24 bit",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            DiskFormat::Flac16 | DiskFormat::Flac24 => "flac",
            _ => "wav",
        }
    }
    fn sample_format(self) -> SampleFormat {
        match self {
            DiskFormat::Wav16 | DiskFormat::Flac16 => SampleFormat::I16,
            DiskFormat::Wav24 | DiskFormat::Flac24 => SampleFormat::I24,
            DiskFormat::WavF32 => SampleFormat::F32,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiskConfig {
    pub dir: PathBuf,
    pub format: DiskFormat,
}

impl Default for DiskConfig {
    fn default() -> Self {
        DiskConfig { dir: std::env::temp_dir().join("Kinamp"), format: DiskFormat::Flac16 }
    }
}

#[derive(Default)]
pub struct DiskOutput {
    cfg: Mutex<DiskConfig>,
}

impl DiskOutput {
    pub fn new(cfg: DiskConfig) -> Arc<Self> {
        Arc::new(DiskOutput { cfg: Mutex::new(cfg) })
    }
    pub fn config(&self) -> DiskConfig {
        self.cfg.lock().unwrap().clone()
    }
    pub fn set_config(&self, cfg: DiskConfig) {
        *self.cfg.lock().unwrap() = cfg;
    }
}

/// Nombre de fichero seguro en Windows y Linux. Si ya existe uno igual, se añade la fecha y
/// hora local de la grabación (« 2026-12-06 14.05.33»); si aun así coincide, « (2)», « (3)»…
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    unique_path_at(dir, stem, ext, &chrono::Local::now().format("%Y-%m-%d %H.%M.%S").to_string())
}

fn unique_path_at(dir: &Path, stem: &str, ext: &str, stamp: &str) -> PathBuf {
    let clean: String = stem
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string();
    let clean = if clean.is_empty() { "kinamp".to_string() } else { clean };
    let p = dir.join(format!("{clean}.{ext}"));
    if !p.exists() {
        return p;
    }
    let stamped = format!("{clean} {stamp}");
    let mut p = dir.join(format!("{stamped}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stamped} ({n}).{ext}"));
        n += 1;
    }
    p
}

impl OutputPlugin for DiskOutput {
    fn id(&self) -> &'static str {
        "out_disk"
    }
    fn name(&self) -> &'static str {
        "Guardar en fichero (WAV o FLAC)"
    }
    fn description(&self) -> &'static str {
        "Escribe lo reproducido (post-EQ) a WAV o FLAC (flacenc, Apache-2.0). Como salida activa CONVIERTE: no suena y va más rápido que el tiempo real (una emisora, al ritmo de la red). Para escuchar y grabar a la vez, deje su salida normal y active «Grabar mientras suena» (menú principal o Ctrl+R)."
    }
    fn settings(&self) -> Vec<kinamp_core::SettingDef> {
        use kinamp_core::{SettingDef, SettingKind};
        vec![
            SettingDef {
                key: "format",
                label: "Formato",
                help: "FLAC es sin pérdida y ocupa ≈ 50–60 % de WAV.",
                kind: SettingKind::Choice(
                    ["FLAC 16 bit", "FLAC 24 bit", "WAV 16 bit", "WAV 24 bit", "WAV 32 bit float"].map(String::from).to_vec(),
                ),
                default: "FLAC 16 bit".into(),
            },
            SettingDef { key: "dir", label: "Carpeta", help: "Destino de los ficheros.", kind: SettingKind::Dir, default: String::new() },
            // Antes había aquí un interruptor «Grabar mientras suena» duplicado del menú (QA
            // 05-12: confuso). Ahora el interruptor es único (menú/Ctrl+R) y esto lo explica.
            SettingDef {
                key: "modes",
                label: "Dos usos",
                help: "1) Elegida como salida activa: convierte la lista a ficheros, sin sonido y más rápido que el tiempo real. \
                       2) «Grabar mientras suena» (menú principal o Ctrl+R; apagado al arrancar): sigue sonando por su salida \
                       y guarda una copia de cada pista; mientras graba, la ventana principal muestra ● REC. \
                       Formato y carpeta de aquí valen para los dos.",
                kind: SettingKind::Info,
                default: "Salida activa = convertir · Ctrl+R = grabar mientras suena".into(),
            },
        ]
    }
    /// `format` = etiqueta de [`DiskFormat::label`]; `dir` = carpeta (vacía → sin cambio).
    /// La grabación paralela la activa el host (`Command::SetRecord` del motor).
    fn configure(&self, key: &str, value: &str) {
        let mut c = self.cfg.lock().unwrap();
        match key {
            "format" => {
                if let Some(f) = DiskFormat::ALL.into_iter().find(|f| f.label() == value) {
                    c.format = f;
                }
            }
            "dir" if !value.is_empty() => c.dir = PathBuf::from(value),
            _ => {}
        }
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        let cfg = self.config();

        std::fs::create_dir_all(&cfg.dir)?;
        let stem = match &req.track {
            Some((path, info)) => info.display_title(path),
            None => "kinamp".into(),
        };
        let path = unique_path(&cfg.dir, &stem, cfg.format.extension());
        let tags = req.track.as_ref().map(|(_, i)| Tags::from_info(i)).unwrap_or_default();
        Ok(Box::new(DiskSink::create_tagged(&path, req.preferred, cfg.format, &tags)?))
    }
}

/// Etiquetas que se copian de la pista que suena al fichero grabado.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    /// Fecha tal cual llega ("2019", "2019-03-08").
    pub date: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub genre: Option<String>,
    pub cover: Option<Cover>,
}

/// Mayor portada que se incrusta: el bloque FLAC admite 2^24−1 B con cabecera incluida.
const COVER_MAX: usize = 16_000_000;

impl Tags {
    pub fn from_info(i: &TrackInfo) -> Tags {
        let nz = |o: &Option<String>| o.clone().filter(|s| !s.trim().is_empty());
        Tags {
            title: nz(&i.title),
            artist: nz(&i.artist),
            album: nz(&i.album),
            album_artist: nz(&i.album_artist),
            date: nz(&i.date),
            track_no: i.track_no.filter(|&n| n > 0),
            disc_no: i.disc_no.filter(|&n| n > 0),
            genre: nz(&i.genre),
            cover: i.cover.clone().filter(|c| !c.data.is_empty() && c.data.len() <= COVER_MAX),
        }
    }

    /// Pares (clave Vorbis, valor) presentes, en orden fijo.
    fn fields(&self) -> Vec<(&'static str, String)> {
        let n = |o: Option<u32>| o.map(|n| n.to_string());
        [
            ("TITLE", self.title.clone()),
            ("ARTIST", self.artist.clone()),
            ("ALBUM", self.album.clone()),
            ("ALBUMARTIST", self.album_artist.clone()),
            ("DATE", self.date.clone()),
            ("TRACKNUMBER", n(self.track_no)),
            ("DISCNUMBER", n(self.disc_no)),
            ("GENRE", self.genre.clone()),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
    }

    /// Bloque PICTURE de FLAC (cuerpo): tipo 3 = portada frontal; anchura/alto/profundidad
    /// a 0 = «desconocido» (los lectores toman las medidas de la propia imagen).
    fn flac_picture(&self) -> Option<Vec<u8>> {
        let c = self.cover.as_ref()?;
        let mut v = Vec::with_capacity(c.data.len() + 64);
        v.extend_from_slice(&3u32.to_be_bytes());
        v.extend_from_slice(&(c.mime.len() as u32).to_be_bytes());
        v.extend_from_slice(c.mime.as_bytes());
        v.extend_from_slice(&0u32.to_be_bytes()); // descripción vacía
        v.extend_from_slice(&[0; 16]); // anchura, alto, bits/píxel, colores indexados
        v.extend_from_slice(&(c.data.len() as u32).to_be_bytes());
        v.extend_from_slice(&c.data);
        Some(v)
    }

    /// Chunk RIFF `id3 ` con un ID3v2.4 (UTF-8): todos los campos y la portada (APIC).
    /// Lo leen FFmpeg, foobar2000, Mp3tag, MusicBee…; vacío si no hay etiquetas.
    fn riff_id3(&self) -> Vec<u8> {
        let mut frames = Vec::new();
        let mut frame = |id: &[u8; 4], body: &[u8]| {
            frames.extend_from_slice(id);
            frames.extend_from_slice(&syncsafe(body.len() as u32));
            frames.extend_from_slice(&[0, 0]);
            frames.extend_from_slice(body);
        };
        let pos = |n: Option<u32>| n.map(|n| n.to_string());
        for (id, v) in [
            (b"TIT2", self.title.clone()),
            (b"TPE1", self.artist.clone()),
            (b"TALB", self.album.clone()),
            (b"TPE2", self.album_artist.clone()),
            (b"TDRC", self.date.clone()),
            (b"TRCK", pos(self.track_no)),
            (b"TPOS", pos(self.disc_no)),
            (b"TCON", self.genre.clone()),
        ] {
            if let Some(v) = v {
                let mut b = vec![3u8]; // codificación UTF-8
                b.extend_from_slice(v.as_bytes());
                frame(id, &b);
            }
        }
        if let Some(c) = &self.cover {
            let mut b = vec![3u8];
            b.extend_from_slice(c.mime.as_bytes());
            b.extend_from_slice(&[0, 3, 0]); // fin MIME, tipo 3 = portada, descripción vacía
            b.extend_from_slice(&c.data);
            frame(b"APIC", &b);
        }
        if frames.is_empty() {
            return Vec::new();
        }
        let mut tag = b"ID3\x04\x00\x00".to_vec();
        tag.extend_from_slice(&syncsafe(frames.len() as u32));
        tag.extend_from_slice(&frames);
        let mut c = b"id3 ".to_vec();
        c.extend_from_slice(&(tag.len() as u32).to_le_bytes());
        c.extend_from_slice(&tag);
        if tag.len() % 2 == 1 {
            c.push(0);
        }
        c
    }

    /// Bloque VORBIS_COMMENT de FLAC (cuerpo, sin cabecera de bloque).
    fn vorbis_comment(&self) -> Vec<u8> {
        let vendor = concat!("Kinamp ", env!("CARGO_PKG_VERSION"));
        let mut v = Vec::new();
        v.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        v.extend_from_slice(vendor.as_bytes());
        let f = self.fields();
        v.extend_from_slice(&(f.len() as u32).to_le_bytes());
        for (k, val) in &f {
            let c = format!("{k}={val}");
            v.extend_from_slice(&(c.len() as u32).to_le_bytes());
            v.extend_from_slice(c.as_bytes());
        }
        v
    }

    /// Chunk RIFF `LIST`/`INFO` (INAM, IART, IPRD, ICRD, IGNR, ITRK, ISFT) en UTF-8; vacío si
    /// no hay nada. INFO no tiene artista del álbum, disco ni imagen: van en el chunk `id3 `.
    fn riff_info(&self) -> Vec<u8> {
        let mut body = b"INFO".to_vec();
        let trk = self.track_no.map(|n| n.to_string());
        let ids = [("INAM", &self.title), ("IART", &self.artist), ("IPRD", &self.album), ("ICRD", &self.date), ("IGNR", &self.genre), ("ITRK", &trk)];
        let soft = Some(concat!("Kinamp ", env!("CARGO_PKG_VERSION")).to_string());
        if ids.iter().all(|(_, v)| v.is_none()) {
            return Vec::new();
        }
        for (id, v) in ids.into_iter().chain([("ISFT", &soft)]) {
            let Some(v) = v else { continue };
            let mut z = v.as_bytes().to_vec();
            z.push(0); // cadena terminada en NUL
            body.extend_from_slice(id.as_bytes());
            body.extend_from_slice(&(z.len() as u32).to_le_bytes());
            body.extend_from_slice(&z);
            if z.len() % 2 == 1 {
                body.push(0); // relleno a tamaño par
            }
        }
        let mut c = b"LIST".to_vec();
        c.extend_from_slice(&(body.len() as u32).to_le_bytes());
        c.extend_from_slice(&body);
        c
    }
}

/// Entero «syncsafe» de ID3v2.4: 4 bytes de 7 bits (máx. 2^28−1 = 256 MiB).
fn syncsafe(n: u32) -> [u8; 4] {
    [(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]
}

enum Writer {
    Wav { f: BufWriter<File>, data_bytes: u64 },
    Flac(Box<FlacStream>),
}

pub struct DiskSink {
    path: PathBuf,
    spec: StreamSpec,
    format: DiskFormat,
    q: Quantizer,
    w: Option<Writer>,
    ibuf: Vec<i32>,
    /// Chunk LIST/INFO del WAV (se reescribe igual al cerrar).
    info: Vec<u8>,
}

impl DiskSink {
    pub fn create(path: &Path, spec: StreamSpec, format: DiskFormat) -> Result<Self> {
        Self::create_tagged(path, spec, format, &Tags::default())
    }

    /// Como `create`, con las etiquetas de la pista (FLAC: VORBIS_COMMENT; WAV: LIST/INFO).
    pub fn create_tagged(path: &Path, spec: StreamSpec, format: DiskFormat, tags: &Tags) -> Result<Self> {
        let mut f = BufWriter::with_capacity(1 << 20, File::create(path)?);
        let bits = format.sample_format().bits();
        let mut info = Vec::new();
        let w = match format {
            DiskFormat::Flac16 | DiskFormat::Flac24 => Writer::Flac(Box::new(FlacStream::new(f, spec, bits, tags)?)),
            _ => {
                info = tags.riff_info();
                info.extend(tags.riff_id3());
                write_wav_header(&mut f, spec, format, 0, &info)?;
                Writer::Wav { f, data_bytes: 0 }
            }
        };
        Ok(DiskSink { path: path.to_path_buf(), spec, format, q: Quantizer::new(bits), w: Some(w), ibuf: Vec::new(), info })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn finalize(&mut self) -> Result<()> {
        match self.w.take() {
            Some(Writer::Wav { mut f, data_bytes }) => {
                if data_bytes % 2 == 1 {
                    f.write_all(&[0])?; // relleno RIFF a tamaño par
                }
                f.seek(SeekFrom::Start(0))?;
                write_wav_header(&mut f, self.spec, self.format, data_bytes, &self.info)?;
                f.flush()?;
            }
            Some(Writer::Flac(mut s)) => s.finish()?,
            None => {}
        }
        Ok(())
    }
}

/// Cabecera RIFF/WAVE: `fmt `, `info` (chunk LIST/INFO ya formado, o vacío) y `data`.
fn write_wav_header(f: &mut impl Write, spec: StreamSpec, format: DiskFormat, data_bytes: u64, info: &[u8]) -> Result<()> {
    let (tag, bits): (u16, u16) = match format {
        DiskFormat::Wav16 => (1, 16),
        DiskFormat::Wav24 => (1, 24),
        DiskFormat::WavF32 => (3, 32),
        _ => unreachable!(),
    };
    let ch = spec.channels;
    let block = ch * bits / 8;
    let data = u32::try_from(data_bytes).map_err(|_| err!("WAV > 4 GiB: use FLAC"))?;
    let riff = (36 + info.len() as u64 + data as u64 + (data & 1) as u64).try_into().map_err(|_| err!("WAV > 4 GiB: use FLAC"))?;
    let riff: u32 = riff;
    f.write_all(b"RIFF")?;
    f.write_all(&riff.to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&tag.to_le_bytes())?;
    f.write_all(&ch.to_le_bytes())?;
    f.write_all(&spec.sample_rate.to_le_bytes())?;
    f.write_all(&(spec.sample_rate * block as u32).to_le_bytes())?;
    f.write_all(&block.to_le_bytes())?;
    f.write_all(&bits.to_le_bytes())?;
    f.write_all(info)?;
    f.write_all(b"data")?;
    f.write_all(&data.to_le_bytes())?;
    Ok(())
}

impl OutputSink for DiskSink {
    fn spec(&self) -> StreamSpec {
        self.spec
    }
    fn format(&self) -> SampleFormat {
        self.format.sample_format()
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        let Some(w) = self.w.as_mut() else { return Err(err!("sink cerrado")) };
        match w {
            Writer::Wav { f, data_bytes } => {
                match self.format {
                    DiskFormat::WavF32 => {
                        for v in x {
                            f.write_all(&(*v as f32).to_le_bytes())?;
                        }
                        *data_bytes += x.len() as u64 * 4;
                    }
                    DiskFormat::Wav16 => {
                        for v in x {
                            f.write_all(&(self.q.quantize(*v) as i16).to_le_bytes())?;
                        }
                        *data_bytes += x.len() as u64 * 2;
                    }
                    _ => {
                        for v in x {
                            f.write_all(&self.q.quantize(*v).to_le_bytes()[..3])?;
                        }
                        *data_bytes += x.len() as u64 * 3;
                    }
                }
            }
            Writer::Flac(s) => {
                self.ibuf.clear();
                self.ibuf.extend(x.iter().map(|v| self.q.quantize(*v)));
                s.push(&self.ibuf)?;
            }
        }
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        0
    }
    fn set_paused(&mut self, _paused: bool) {}
    fn flush(&mut self) {}
    fn drain(&mut self) {
        if let Err(e) = self.finalize() {
            eprintln!("out_disk: {e}");
        }
    }
    fn set_dither(&mut self, on: bool) {
        self.q.set_dither(on);
    }
}

impl Drop for DiskSink {
    fn drop(&mut self) {
        let _ = self.finalize();
    }
}

/// FLAC en streaming: "fLaC" + STREAMINFO provisional + frames; al cerrar se
/// reescribe STREAMINFO (total, MD5, tamaños de frame) en el offset 8.
struct FlacStream {
    f: BufWriter<File>,
    cfg: Verified<config::Encoder>,
    info: StreamInfo,
    fb: FrameBuf,
    ctx: Context,
    pending: Vec<i32>,
    channels: usize,
}

const FLAC_BLOCK: usize = 4096;

impl FlacStream {
    fn new(mut f: BufWriter<File>, spec: StreamSpec, bits: u32, tags: &Tags) -> Result<Self> {
        let ch = spec.channels as usize;
        let mut enc = config::Encoder::default();
        enc.block_size = FLAC_BLOCK;
        let cfg = enc.into_verified().map_err(|e| err!("flacenc config: {e:?}"))?;
        let info = StreamInfo::new(spec.sample_rate as usize, ch, bits as usize).map_err(|e| err!("flacenc: {e:?}"))?;
        let vc = tags.vorbis_comment();
        let pic = tags.flac_picture();
        f.write_all(b"fLaC")?;
        // STREAMINFO (tipo 0, 34 bytes), VORBIS_COMMENT (tipo 4) y, si hay portada, PICTURE
        // (tipo 6). El bit alto marca el último bloque de metadatos.
        f.write_all(&[0, 0, 0, 34])?;
        f.write_all(&bytes(&info)?)?;
        let mut block = |t: u8, last: bool, b: &[u8]| -> Result<()> {
            let n = b.len() as u32;
            f.write_all(&[t | if last { 0x80 } else { 0 }, (n >> 16) as u8, (n >> 8) as u8, n as u8])?;
            f.write_all(b)?;
            Ok(())
        };
        block(4, pic.is_none(), &vc)?;
        if let Some(p) = &pic {
            block(6, true, p)?;
        }
        Ok(FlacStream {
            f,
            cfg,
            info,
            fb: FrameBuf::with_size(ch, FLAC_BLOCK).map_err(|e| err!("flacenc: {e:?}"))?,
            ctx: Context::new(bits as usize, ch),
            pending: Vec::with_capacity(FLAC_BLOCK * ch),
            channels: ch,
        })
    }

    fn encode(&mut self, samples: &[i32]) -> Result<()> {
        (&mut self.fb, &mut self.ctx).fill_interleaved(samples).map_err(|e| err!("flacenc: {e:?}"))?;
        let n = self.ctx.current_frame_number().unwrap_or(0);
        let frame = flacenc::encode_fixed_size_frame(&self.cfg, &self.fb, n, &self.info)
            .map_err(|e| err!("flacenc: {e:?}"))?;
        self.info.update_frame_info(&frame);
        self.f.write_all(&bytes(&frame)?)?;
        Ok(())
    }

    fn push(&mut self, x: &[i32]) -> Result<()> {
        let block = FLAC_BLOCK * self.channels;
        let mut x = x;
        while !x.is_empty() {
            let take = (block - self.pending.len()).min(x.len());
            self.pending.extend_from_slice(&x[..take]);
            x = &x[take..];
            if self.pending.len() == block {
                let p = std::mem::take(&mut self.pending);
                self.encode(&p)?;
                self.pending = p;
                self.pending.clear();
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if !self.pending.is_empty() {
            let p = std::mem::take(&mut self.pending);
            self.encode(&p)?;
        }
        self.info.set_md5_digest(&self.ctx.md5_digest());
        self.info.set_total_samples(self.ctx.total_samples());
        let mut si = bytes(&self.info)?;
        // Bloque mínimo = máximo: la especificación excluye el último bloque (corto) del
        // mínimo, pero flacenc lo cuenta; con min ≠ max symphonia trata el stream como de
        // bloque variable y no lo abre («unexpected end of file»). libFLAC escribe min = max.
        let max = [si[2], si[3]];
        si[0..2].copy_from_slice(&max);
        self.f.seek(SeekFrom::Start(8))?;
        self.f.write_all(&si)?;

        self.f.flush()?;
        Ok(())
    }
}

fn bytes<T: BitRepr>(c: &T) -> Result<Vec<u8>> {
    let mut sink = MemSink::<u8>::new();
    c.write(&mut sink).map_err(|e| err!("flacenc write: {e:?}"))?;
    Ok(sink.into_inner())
}

pub fn plugin(cfg: DiskConfig) -> Arc<DiskOutput> {
    DiskOutput::new(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize, ch: usize) -> Vec<f64> {
        (0..n * ch).map(|i| ((i / ch) as f64 * 0.0371).sin() * 0.7).collect()
    }

    #[test]
    fn wav16_roundtrip_exact_without_dither() {
        let dir = std::env::temp_dir().join("kinamp_test_disk");
        std::fs::create_dir_all(&dir).unwrap();
        // Señal exactamente representable en 16 bit → sin dither, ida y vuelta exacta.
        let x: Vec<f64> = (0..20_000).map(|i| ((i * 37 % 65536) as i32 - 32768) as f64 / 32768.0).collect();
        let p = dir.join("t16.wav");
        {
            let mut s = DiskSink::create(&p, StreamSpec { sample_rate: 44100, channels: 2 }, DiskFormat::Wav16).unwrap();
            s.write(&x).unwrap();
        }
        let b = std::fs::read(&p).unwrap();
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize, x.len() * 2);
        let back: Vec<f64> = b[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0).collect();
        assert!(back == x);
    }

    #[test]
    fn configure_format_and_dir() {
        let d = plugin(DiskConfig::default());
        let p: &dyn OutputPlugin = &*d;
        for f in DiskFormat::ALL {
            p.configure("format", f.label());
            assert_eq!(d.config().format, f);
        }
        p.configure("format", "MP3 320");
        assert_eq!(d.config().format, DiskFormat::WavF32, "etiqueta desconocida: sin cambio");
        p.configure("dir", "C:/x/y");
        assert_eq!(d.config().dir, PathBuf::from("C:/x/y"));
        p.configure("dir", "");
        assert_eq!(d.config().dir, PathBuf::from("C:/x/y"), "vacía: sin cambio");
    }

    #[test]
    fn flac_stream_is_valid() {

        let dir = std::env::temp_dir().join("kinamp_test_disk");
        std::fs::create_dir_all(&dir).unwrap();
        for (fmt, name) in [(DiskFormat::Flac16, "t16.flac"), (DiskFormat::Flac24, "t24.flac")] {
            let p = dir.join(name);
            let x = sine(100_003, 2); // no múltiplo del bloque: prueba el frame final corto
            {
                let mut s = DiskSink::create(&p, StreamSpec { sample_rate: 48000, channels: 2 }, fmt).unwrap();
                s.set_dither(false);
                for c in x.chunks(2 * 999) {
                    s.write(c).unwrap();
                }
                s.drain();
            }
            let b = std::fs::read(&p).unwrap();
            assert_eq!(&b[0..4], b"fLaC");
            // total_samples: 36 bits a partir del bit 108 de STREAMINFO (offset 8).
            let si = &b[8..42];
            let total = ((si[13] as u64 & 0x0F) << 32) | u32::from_be_bytes(si[14..18].try_into().unwrap()) as u64;
            assert_eq!(total, 100_003);
            // STREAMINFO: bloque mínimo = máximo (bloque fijo).
            assert_eq!(si[0..2], si[2..4]);
            // Ida y vuelta con in_flac (symphonia): mismas muestras, error ≤ ½ LSB.
            let mut d = in_flac::plugin().open(&p, &kinamp_core::InputConfig::default()).unwrap();
            let mut y = Vec::new();
            while d.read(&mut y).unwrap() > 0 {}
            assert_eq!(y.len(), x.len());
            let lsb = if fmt == DiskFormat::Flac16 { 1.0 / 32768.0 } else { 1.0 / 8_388_608.0 };
            let err = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            assert!(err <= 0.5 * lsb + 1e-12, "error {err:e} > ½ LSB");
            println!("{name}: {} B ({:.2} bit/muestra), error máx. {:.3} LSB", b.len(), b.len() as f64 * 8.0 / (2.0 * 100_003.0), err / lsb);

        }
    }

    #[test]
    fn tags_in_flac_and_wav() {
        let dir = std::env::temp_dir().join("kinamp_test_tags");
        std::fs::create_dir_all(&dir).unwrap();
        let tags = Tags { title: Some("Tono ñ €".into()), artist: Some("Kinamp Lab".into()), album: Some("Pruebas".into()), ..Default::default() };
        let x = sine(48_000, 2);
        // FLAC: el lector de Kinamp (symphonia) ve las etiquetas y las muestras.
        let p = dir.join("tag.flac");
        {
            let mut s = DiskSink::create_tagged(&p, StreamSpec { sample_rate: 48000, channels: 2 }, DiskFormat::Flac16, &tags).unwrap();
            s.write(&x).unwrap();
            s.drain();
        }
        let i = in_flac::plugin().read_info(&p, &kinamp_core::InputConfig::default()).unwrap();
        assert_eq!((i.title.as_deref(), i.artist.as_deref(), i.album.as_deref()), (Some("Tono ñ €"), Some("Kinamp Lab"), Some("Pruebas")));
        let mut d = in_flac::plugin().open(&p, &kinamp_core::InputConfig::default()).unwrap();
        let mut y = Vec::new();
        while d.read(&mut y).unwrap() > 0 {}
        assert_eq!(y.len(), x.len());
        // WAV: LIST/INFO antes de `data`; tamaños RIFF coherentes.
        let p = dir.join("tag.wav");
        {
            let mut s = DiskSink::create_tagged(&p, StreamSpec { sample_rate: 48000, channels: 2 }, DiskFormat::Wav16, &tags).unwrap();
            s.write(&x).unwrap();
        }
        let b = std::fs::read(&p).unwrap();
        let riff = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff + 8, b.len());
        let li = b.windows(4).position(|w| w == b"LIST").unwrap();
        let di = b.windows(4).position(|w| w == b"data").unwrap();
        assert!(li < di);
        let s = String::from_utf8_lossy(&b[li..di]);
        assert!(s.contains("INAM") && s.contains("Tono ñ €") && s.contains("IART") && s.contains("Kinamp Lab"), "{s}");
        assert_eq!(u32::from_le_bytes(b[di + 4..di + 8].try_into().unwrap()) as usize, x.len() * 2);
        // Sin etiquetas: WAV idéntico al formato anterior (data en el byte 36).
        let p = dir.join("notag.wav");
        drop(DiskSink::create(&p, StreamSpec { sample_rate: 48000, channels: 2 }, DiskFormat::Wav16).unwrap());
        assert_eq!(&std::fs::read(&p).unwrap()[36..40], b"data");
    }

    /// Todos los campos y la portada: FLAC releído por in_flac (symphonia), WAV inspeccionado.
    #[test]
    fn full_tags_and_cover() {
        let dir = std::env::temp_dir().join("kinamp_test_tags_full");
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend((0..20_001u32).map(|i| (i * 7919 % 251) as u8)); // 20 009 B, longitud impar
        let info = TrackInfo {
            title: Some("Canción".into()),
            artist: Some("Solista feat. Otro".into()),
            album: Some("Disco".into()),
            album_artist: Some("Grupo".into()),
            date: Some("1987-05-04".into()),
            track_no: Some(7),
            disc_no: Some(2),
            genre: Some("Synthpop".into()),
            cover: Some(Cover { mime: "image/png".into(), data: png.clone().into() }),
            ..Default::default()
        };
        let tags = Tags::from_info(&info);
        let x = sine(48_000, 2);
        let spec = StreamSpec { sample_rate: 48000, channels: 2 };
        let p = dir.join("full.flac");
        {
            let mut s = DiskSink::create_tagged(&p, spec, DiskFormat::Flac24, &tags).unwrap();
            s.write(&x).unwrap();
            s.drain();
        }
        let i = in_flac::plugin().read_info(&p, &kinamp_core::InputConfig::default()).unwrap();
        assert_eq!(i.title.as_deref(), Some("Canción"));
        assert_eq!(i.album_artist.as_deref(), Some("Grupo"));
        assert_eq!(i.date.as_deref(), Some("1987-05-04"));
        assert_eq!((i.track_no, i.disc_no), (Some(7), Some(2)));
        assert_eq!(i.genre.as_deref(), Some("Synthpop"));
        let c = i.cover.expect("portada");
        assert_eq!(c.mime, "image/png");
        assert_eq!(&*c.data, &png[..]);
        let mut d = in_flac::plugin().open(&p, &kinamp_core::InputConfig::default()).unwrap();
        let mut y = Vec::new();
        while d.read(&mut y).unwrap() > 0 {}
        assert_eq!(y.len(), x.len());
        // WAV: LIST/INFO + id3 (v2.4) antes de `data`; tamaños RIFF y de chunk coherentes.
        let p = dir.join("full.wav");
        {
            let mut s = DiskSink::create_tagged(&p, spec, DiskFormat::Wav24, &tags).unwrap();
            s.write(&x).unwrap();
        }
        let b = std::fs::read(&p).unwrap();
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize + 8, b.len());
        // Recorrido de chunks desde el byte 12: cada tamaño cuadra y `data` es el último.
        let (mut o, mut ids) = (12usize, Vec::new());
        while o + 8 <= b.len() {
            let id = String::from_utf8_lossy(&b[o..o + 4]).to_string();
            let n = u32::from_le_bytes(b[o + 4..o + 8].try_into().unwrap()) as usize;
            ids.push(id);
            o += 8 + n + (n & 1);
        }
        assert_eq!(o, b.len());
        assert_eq!(ids, ["fmt ", "LIST", "id3 ", "data"]);
        let li = b.windows(4).position(|w| w == b"LIST").unwrap();
        let s = String::from_utf8_lossy(&b[li..li + 200]);
        assert!(s.contains("ICRD") && s.contains("1987-05-04") && s.contains("IGNR") && s.contains("ITRK"), "{s}");
        let ii = b.windows(4).position(|w| w == b"id3 ").unwrap();
        assert_eq!(&b[ii + 8..ii + 13], b"ID3\x04\x00");
        let t = &b[ii + 8..];
        assert!(t.windows(4).any(|w| w == b"TPE2") && t.windows(4).any(|w| w == b"APIC"));
        assert!(t.windows(png.len()).any(|w| w == &png[..]));
        println!("FLAC {} B, WAV {} B", std::fs::metadata(dir.join("full.flac")).unwrap().len(), b.len());
    }

    #[test]
    fn unique_names() {
        let dir = std::env::temp_dir().join("kinamp_test_names");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = unique_path(&dir, "A/B: c?", "wav");
        assert_eq!(a.file_name().unwrap(), "A_B_ c_.wav");
        std::fs::write(&a, b"x").unwrap();
        let b = unique_path_at(&dir, "A/B: c?", "wav", "2026-12-06 14.05.33");
        assert_eq!(b.file_name().unwrap(), "A_B_ c_ 2026-12-06 14.05.33.wav");
        std::fs::write(&b, b"x").unwrap();
        assert_eq!(unique_path_at(&dir, "A/B: c?", "wav", "2026-12-06 14.05.33").file_name().unwrap(), "A_B_ c_ 2026-12-06 14.05.33 (2).wav");
        // Con la hora real: lleva fecha y hora (sin «:», no válido en Windows).
        let c = unique_path(&dir, "A/B: c?", "wav");
        let name = c.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("A_B_ c_ 20") && !name[4..].contains(':'), "{name}");
    }
}

kinamp_core::export_plugins!(output: plugin(DiskConfig::default()) as Arc<dyn OutputPlugin>);
