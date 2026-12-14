//! Plugin de entrada Ogg Vorbis (Symphonia) y Ogg Opus (demux Symphonia + `opus-decoder`).

use std::sync::Arc;

use in_symphonia_common::SymphoniaInput;
use kinamp_core::InputPlugin;

fn magic(h: &[u8]) -> bool {
    h.starts_with(b"OggS")
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    // `codec` = "Vorbis" solo como etiqueta por defecto: las pistas Opus se rotulan "Opus".
    SymphoniaInput { id: "in_ogg", name: "Ogg Vorbis/Opus", extensions: &["ogg", "oga", "opus"], magic, codec: "Vorbis", trim: None }.into_plugin()
}

kinamp_core::export_plugins!(input: plugin());
