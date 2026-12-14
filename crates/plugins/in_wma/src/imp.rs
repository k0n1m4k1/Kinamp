use std::path::Path;

use kinamp_core::{Decoder, InputConfig, InputPlugin, Result};
use mf_common::MfDecoder;

use super::ASF_HEADER;

pub struct WmaInput;

impl InputPlugin for WmaInput {
    fn id(&self) -> &'static str {
        "in_wma"
    }
    fn name(&self) -> &'static str {
        "WMA (Media Foundation)"
    }
    fn description(&self) -> &'static str {
        "Windows Media Audio (Standard, Pro, Lossless) con los decodificadores de Media Foundation del sistema. Salida float 32; WMA Lossless sin pérdida."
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
        Ok(Box::new(MfDecoder::open(path)?))
    }
}
