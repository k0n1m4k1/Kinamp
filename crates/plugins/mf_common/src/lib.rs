//! Lector de Media Foundation (Windows) compartido por `in_wma` (ficheros WMA/ASF) e
//! `in_net` (`mms://`, `rtsp://`): Source Reader con salida PCM float 32 (la conversión
//! la hace MF; sin pérdida para WMA Lossless hasta 24 bits, que caben en la mantisa de f32).
//! Seek con precisión de muestra: tras `SetCurrentPosition` se descartan las muestras
//! anteriores al objetivo según la marca de tiempo (unidades de 100 ns).
//! Windows "N" sin Media Feature Pack: `MFStartup` falla y se devuelve error.
#![cfg(windows)]

use std::path::Path;
use std::sync::OnceLock;

use kinamp_core::{Decoder, Result, StreamSpec, TrackInfo, err};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToStringAlloc};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName};
use windows::core::{GUID, HSTRING};

const STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const KEY_TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };
const KEY_ARTIST: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x56a3372e_ce9c_11d2_9f0e_006097c686f6), pid: 2 };
const KEY_ALBUM: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x56a3372e_ce9c_11d2_9f0e_006097c686f6), pid: 4 };

fn mf(e: windows::core::Error) -> kinamp_core::Error {
    err!("Media Foundation: {e}")
}

/// COM (MTA) en el hilo actual y MF una vez por proceso. `FULL` (no `LITE`): las URLs
/// (mms/rtsp/http) necesitan la pila de red de MF.
pub fn init() -> Result<()> {
    unsafe {
        // S_FALSE / RPC_E_CHANGED_MODE: COM ya iniciado en el hilo; MF funciona igual.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    static MF: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    MF.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.to_string()) })
        .clone()
        .map_err(|e| err!("Media Foundation no disponible ({e}); en Windows N instale el Media Feature Pack"))
}

fn tag(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let pv = store.GetValue(key).ok()?;
        let p = PropVariantToStringAlloc(&pv).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

pub struct MfDecoder {
    reader: IMFSourceReader,
    info: TrackInfo,
    spec: StreamSpec,
    /// Seek pendiente: frame objetivo; se resuelve con la primera muestra tras el seek.
    seek_to: Option<u64>,
    /// Frames que aún hay que descartar para llegar al objetivo.
    skip: u64,
}

// SAFETY: el Source Reader se crea en un apartamento MTA y el motor solo lo usa desde
// un hilo a la vez (el decoder se mueve al hilo del motor, sin acceso concurrente).
unsafe impl Send for MfDecoder {}

impl MfDecoder {
    /// Fichero local o URL (`mms://`, `rtsp://`, `http://`… según los manejadores de
    /// esquema de MF). Para URLs no se leen etiquetas del shell ni tamaño de fichero.
    pub fn open(path: &Path) -> Result<Self> {
        init()?;
        let url = kinamp_core::is_url(path);
        unsafe {
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None).map_err(mf)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false).map_err(mf)?;
            reader.SetStreamSelection(STREAM, true).map_err(mf)?;
            let native = reader.GetNativeMediaType(STREAM, 0).map_err(mf)?;
            let bits = native.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).ok();
            let sub = native.GetGUID(&MF_MT_SUBTYPE).ok();
            let t = MFCreateMediaType().map_err(mf)?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(mf)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).map_err(mf)?;
            reader.SetCurrentMediaType(STREAM, None, &t).map_err(mf)?;
            let cur = reader.GetCurrentMediaType(STREAM).map_err(mf)?;
            let channels = cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).map_err(mf)? as u16;
            let sample_rate = cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).map_err(mf)?;
            let src = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
            let duration = reader.GetPresentationAttribute(src, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok()).map(|d| d as f64 / 1e7);
            let bitrate = reader.GetPresentationAttribute(src, &MF_PD_AUDIO_ENCODING_BITRATE).ok().and_then(|v| u32::try_from(&v).ok());
            let codec = match sub {
                Some(g) if g == MFAudioFormat_WMAudio_Lossless => "WMA Lossless",
                Some(g) if g == MFAudioFormat_WMAudioV9 => "WMA Pro",
                Some(g) if g == MFAudioFormat_WMAudioV8 => "WMA",
                Some(g) if g == MFAudioFormat_MSP1 => "WMA Voice",
                Some(g) if g == MFAudioFormat_MP3 => "MP3",
                Some(g) if g == MFAudioFormat_AAC => "AAC",
                Some(g) if g == MFAudioFormat_FLAC => "FLAC",
                Some(g) if g == MFAudioFormat_ALAC => "ALAC",
                Some(g) if g == MFAudioFormat_PCM || g == MFAudioFormat_Float => "PCM",
                _ if url => "",
                _ => "WMA",
            };
            // Directos: MF da duración 0 (o nada).
            let duration = duration.filter(|&d| d > 0.0);
            let lossless = codec == "WMA Lossless";
            let mut info = TrackInfo {
                duration,
                bitrate_kbps: bitrate.map(|b| (b as f64 / 1000.0).round() as u32),
                sample_rate,
                channels,
                bits_per_sample: if lossless { bits } else { None },
                codec: codec.into(),
                ..Default::default()
            };
            if url {
                return Ok(MfDecoder { reader, info, spec: StreamSpec { sample_rate, channels }, seek_to: None, skip: 0 });
            }
            if info.bitrate_kbps.is_none()
                && let (Ok(m), Some(d)) = (std::fs::metadata(path), duration.filter(|&d| d > 0.0))
            {
                info.bitrate_kbps = Some((m.len() as f64 * 8.0 / d / 1000.0).round() as u32);
            }
            // El shell exige ruta absoluta sin `..` ni prefijo `\\?\`.
            let abs = std::fs::canonicalize(path).map(|p| p.display().to_string()).unwrap_or_else(|_| path.display().to_string());
            let abs = abs.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(abs);
            if let Ok(store) = SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(&HSTRING::from(abs.as_str()), None, GPS_DEFAULT) {
                info.title = tag(&store, &KEY_TITLE);
                info.artist = tag(&store, &KEY_ARTIST);
                info.album = tag(&store, &KEY_ALBUM);
            }
            Ok(MfDecoder { reader, info, spec: StreamSpec { sample_rate, channels }, seek_to: None, skip: 0 })
        }
    }
}

impl Decoder for MfDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        self.spec
    }

    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let ch = self.spec.channels.max(1) as usize;
        loop {
            let mut flags = 0u32;
            let mut ts = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                self.reader.ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut sample)).map_err(mf)?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(0);
            }
            let Some(sample) = sample else { continue };
            if std::env::var_os("KINAMP_DEBUG_WMA").is_some() {
                let n = unsafe { sample.GetTotalLength().unwrap_or(0) } as usize / 4 / ch;
                eprintln!("wma: ts {:.6} s ({} frames a {} Hz) n {n} seek_to {:?}", ts as f64 / 1e7, (ts as f64 * self.spec.sample_rate as f64 / 1e7).round(), self.spec.sample_rate, self.seek_to);
            }
            unsafe {
                let buf = sample.ConvertToContiguousBuffer().map_err(mf)?;
                let mut p = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&mut p, None, Some(&mut len)).map_err(mf)?;
                let f = std::slice::from_raw_parts(p as *const f32, len as usize / 4);
                let frames = f.len() / ch;
                // Tras un seek, las marcas de tiempo de MF/ASF superan el inicio real del
                // bloque en 0–2048 frames (medido: +1…+2021). El inicio real coincide con
                // la rejilla de bloques del decodificador (tamaño = frames de la muestra):
                // se redondea hacia abajo a esa rejilla. Con el seek 1 s antes del objetivo:
                // 9/9 posiciones exactas a la muestra (tests/decode.rs).
                if let Some(target) = self.seek_to.take() {
                    let fs = self.spec.sample_rate as f64;
                    let est = (ts.max(0) as f64 * fs / 1e7).round() as u64;
                    let grid = frames.max(1) as u64;
                    let start = est / grid * grid;
                    self.skip = target.saturating_sub(start);
                }
                let skip = (self.skip as usize).min(frames);
                self.skip -= skip as u64;
                out.extend(f[skip * ch..frames * ch].iter().map(|&v| v as f64));
                let _ = buf.Unlock();
                if frames > skip {
                    return Ok(frames - skip);
                }
            }
        }
    }

    fn seek(&mut self, secs: f64) -> Result<f64> {
        let secs = secs.max(0.0);
        // MF puede aterrizar después del objetivo (medido: +1912 frames): se pide 1 s antes.
        let pre = ((secs - 1.0).max(0.0) * 1e7).round() as i64;
        unsafe {
            self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(pre)).map_err(mf)?;
        }
        self.seek_to = Some((secs * self.spec.sample_rate as f64).round() as u64);
        self.skip = 0;
        Ok(secs)
    }
}

