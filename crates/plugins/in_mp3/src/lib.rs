//! Plugin de entrada MPEG Layer 3 (MP3) (Symphonia).

use std::sync::Arc;

use in_symphonia_common::SymphoniaInput;
use kinamp_core::InputPlugin;

fn magic(h: &[u8]) -> bool {
    // ID3v2 o sincronía de trama MPEG-1/2 Layer III (0xFFE, layer bits 01).
    h.starts_with(b"ID3") || (h.len() >= 2 && h[0] == 0xFF && (h[1] & 0xE0) == 0xE0 && (h[1] & 0x06) == 0x02)
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    SymphoniaInput { id: "in_mp3", name: "MPEG Layer 3 (MP3)", extensions: &["mp3"], magic, codec: "MP3", trim: None }.into_plugin()
}

kinamp_core::export_plugins!(input: plugin());
