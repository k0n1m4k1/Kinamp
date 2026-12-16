//! `in_mms` y `in_rtsp`: streams `mms://` (mmsh/mmst) y `rtsp://` (rtsps/rtspt/rtspu).
//!
//! - Windows: Media Foundation (manejadores de esquema del sistema; mismos decodificadores
//!   que `in_wma`: WMA, MP3, AAC…), vía `mf_common`.
//! - Linux: FFmpeg como subproceso (`ffprobe` + `ffmpeg` → PCM f32 sin remuestrear). Requiere
//!   `ffmpeg` en el PATH (Ubuntu: `sudo apt install ffmpeg`) o `KINAMP_FFMPEG=/ruta/ffmpeg`.
//!   En Windows se puede forzar con `KINAMP_NET_BACKEND=ffmpeg`.

use ff_common as ffmpeg;

use std::path::Path;

use kinamp_core::{Decoder, InputConfig, InputPlugin, Result, url_scheme};

pub struct NetInput {
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    schemes: &'static [&'static str],
}

pub const MMS: NetInput = NetInput {
    id: "in_mms",
    name: "Streams MMS (Windows Media)",
    desc: "URLs mms://, mmsh://, mmst://. Windows: Media Foundation (decodificadores del sistema). Linux: FFmpeg (subproceso; mms:// prueba mmsh y después mmst).",
    schemes: &["mms", "mmsh", "mmst"],
};

pub const RTSP: NetInput = NetInput {
    id: "in_rtsp",
    name: "Streams RTSP",
    desc: "URLs rtsp://, rtsps://, rtspt://, rtspu:// (solo la pista de audio). Windows: Media Foundation. Linux: FFmpeg (subproceso, transporte TCP).",
    schemes: &["rtsp", "rtsps", "rtspt", "rtspu"],
};

fn use_ffmpeg() -> bool {
    !cfg!(windows) || std::env::var("KINAMP_NET_BACKEND").is_ok_and(|v| v.eq_ignore_ascii_case("ffmpeg"))
}

impl InputPlugin for NetInput {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn description(&self) -> &'static str {
        self.desc
    }
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }
    fn probe(&self, path: &Path, _header: &[u8]) -> u8 {
        if url_scheme(path).is_some_and(|s| self.schemes.contains(&s)) { 90 } else { 0 }
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        let d: Box<dyn Decoder> = if use_ffmpeg() {
            Box::new(ffmpeg::FfDecoder::open(&path.to_string_lossy())?)
        } else {
            #[cfg(windows)]
            {
                Box::new(mf::open(path)?)
            }
            #[cfg(not(windows))]
            unreachable!()
        };
        Ok(d)
    }
}

#[cfg(windows)]
mod mf {
    use std::path::Path;

    use kinamp_core::{Decoder, Result, StreamSpec, TrackInfo};
    use mf_common::MfDecoder;

    /// MF no da título para streams: se pone el último segmento de la URL o el host.
    pub struct Titled(MfDecoder, TrackInfo);

    pub fn open(path: &Path) -> Result<Titled> {
        let d = MfDecoder::open(path)?;
        let mut info = d.info().clone();
        info.title = Some(super::ffmpeg::url_title(&path.to_string_lossy()));
        Ok(Titled(d, info))
    }

    impl Decoder for Titled {
        fn info(&self) -> &TrackInfo {
            &self.1
        }
        fn spec(&self) -> StreamSpec {
            self.0.spec()
        }
        fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
            self.0.read(out)
        }
        fn seek(&mut self, secs: f64) -> Result<f64> {
            self.0.seek(secs)
        }
    }
}

kinamp_core::export_plugins!(inputs: [std::sync::Arc::new(MMS), std::sync::Arc::new(RTSP)], outputs: []);

#[cfg(test)]
mod tests;
