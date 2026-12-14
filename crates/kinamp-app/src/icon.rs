//! Icono de la aplicación (assets/kinamp.png, 256×256 RGBA) embebido en el binario.

pub const PNG: &[u8] = include_bytes!("../../../assets/kinamp.png");

/// RGBA `n`×`n` (remuestreo Lanczos3 desde 256 px). `None` si el PNG no decodifica.
pub fn rgba(n: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(PNG, image::ImageFormat::Png).ok()?.to_rgba8();
    let img = if img.width() == n { img } else { image::imageops::resize(&img, n, n, image::imageops::FilterType::Lanczos3) };
    Some(img.into_raw())
}

pub fn window_icon() -> Option<winit::window::Icon> {
    winit::window::Icon::from_rgba(rgba(64)?, 64, 64).ok()
}
