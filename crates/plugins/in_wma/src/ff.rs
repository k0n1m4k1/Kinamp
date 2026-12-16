//! WMA con FFmpeg (macOS): `ffprobe` + `ffmpeg` como subproceso, igual que `in_net` hace con
//! mms:// y rtsp:// (`ff_common`). FFmpeg no se distribuye con Kinamp: se usa el del `PATH`,
//! el de Homebrew o `KINAMP_FFMPEG`; sin él, abrir un WMA da un error que lo dice.
//!
//! Se compila en todos los sistemas (así lo comprueba el compilador y lo prueban los tests de
//! Windows y Linux), pero solo macOS lo exporta como plugin: ver `plugin()` en `lib.rs`.

use std::path::Path;

use ff_common::FfDecoder;
use kinamp_core::{Decoder, InputConfig, InputPlugin, Result};

use super::ASF_HEADER;

pub struct WmaFfInput;

impl InputPlugin for WmaFfInput {
    fn id(&self) -> &'static str {
        "in_wma"
    }
    fn name(&self) -> &'static str {
        "WMA (FFmpeg)"
    }
    fn description(&self) -> &'static str {
        "Windows Media Audio (Standard, Pro, Lossless) con el FFmpeg instalado en el sistema (subproceso ffprobe + ffmpeg; PATH, Homebrew o KINAMP_FFMPEG). Salida float 32."
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["wma", "asf"]
    }
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        let magic = header.starts_with(&ASF_HEADER);
        match (magic, kinamp_core::has_extension(path, self.extensions())) {
            (true, true) => 100,
            (true, false) => 70,
            (false, true) => 30,
            _ => 0,
        }
    }
    fn open(&self, path: &Path, _cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        Ok(Box::new(FfDecoder::open_file(path)?))
    }
}
