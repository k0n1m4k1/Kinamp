//! WMA (Standard, Pro, Lossless) vía Media Foundation de Windows.
//!
//! Source Reader con salida PCM float 32 (la conversión la hace MF; sin pérdida para
//! WMA Lossless hasta 24 bits, que caben en la mantisa de 24 bits de f32).
//! Etiquetas: sistema de propiedades del shell (Title, Artist, Album).
//! Seek con precisión de muestra: tras `SetCurrentPosition` se descartan las muestras
//! anteriores al objetivo según la marca de tiempo (unidades de 100 ns).
//! macOS: no hay decodificador del sistema; se usa el FFmpeg que tenga instalado el usuario,
//! como subproceso (módulo `ff`, sobre `ff_common`). En Linux el plugin no existe.
//! Windows "N" sin Media Feature Pack: `MFStartup` falla y el plugin devuelve error.

#[cfg(windows)]
mod imp;

#[cfg(windows)]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::InputPlugin>> {
    Some(std::sync::Arc::new(imp::WmaInput))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod ff;

#[cfg(target_os = "macos")]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::InputPlugin>> {
    Some(ffmpeg_plugin())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::InputPlugin>> {
    None
}

/// El plugin de macOS (WMA con FFmpeg), en cualquier sistema: para las pruebas.
pub fn ffmpeg_plugin() -> std::sync::Arc<dyn kinamp_core::InputPlugin> {
    std::sync::Arc::new(ff::WmaFfInput)
}

/// Cabecera ASF: GUID 75B22630-668E-11CF-A6D9-00AA0062CE6C en orden de bytes de disco.
pub const ASF_HEADER: [u8; 16] = [0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C];

#[cfg(test)]
mod tests {
    #[test]
    fn asf_guid_bytes() {
        // Data1..3 en little-endian, Data4 tal cual.
        let g: u128 = 0x75B22630_668E_11CF_A6D9_00AA0062CE6C;
        let b = g.to_be_bytes();
        let le = [b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]];
        assert_eq!(le, super::ASF_HEADER);
    }
}

kinamp_core::export_plugins!(input: plugin());
