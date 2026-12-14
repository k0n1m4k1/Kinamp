//! Plugin de entrada WAVE (PCM/ADPCM) (Symphonia).

use std::sync::Arc;

use in_symphonia_common::SymphoniaInput;
use kinamp_core::InputPlugin;

fn magic(h: &[u8]) -> bool {
    h.len() >= 12 && &h[0..4] == b"RIFF" && &h[8..12] == b"WAVE"
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    SymphoniaInput { id: "in_wav", name: "WAVE (PCM/ADPCM)", extensions: &["wav", "wave"], magic, codec: "PCM", trim: None }.into_plugin()
}

kinamp_core::export_plugins!(input: plugin());
