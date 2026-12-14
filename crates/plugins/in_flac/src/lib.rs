//! Plugin de entrada FLAC (Symphonia).

use std::sync::Arc;

use in_symphonia_common::SymphoniaInput;
use kinamp_core::InputPlugin;

fn magic(h: &[u8]) -> bool {
    h.starts_with(b"fLaC")
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    SymphoniaInput { id: "in_flac", name: "FLAC", extensions: &["flac"], magic, codec: "FLAC", trim: None }.into_plugin()
}

kinamp_core::export_plugins!(input: plugin());
