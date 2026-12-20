//! Salida WASAPI (Windows): compartida, compartida de baja latencia o exclusiva (bit-perfect).
//!
//! Compartida: a la frecuencia de mezcla del dispositivo, en float 32; remuestrea el motor, no
//! Windows. Con el dispositivo predeterminado sigue sola los cambios de dispositivo.
//!
//! Exclusiva:
//! - El dispositivo se abre a la frecuencia y canales de la fuente si los admite en
//!   exclusivo; si no, a la más cercana de una lista y el motor remuestrea.
//! - Formatos probados en orden: float 32, int 32, int 24-en-32, int 24 empaquetado,
//!   int 16. Con volumen 100 %, balance 0 y sin EQ/remuestreo, las muestras llegan
//!   al driver sin alterar (sin dither; cuantización exacta de la fuente).
//! - Cambio de frecuencia entre pistas: `wants_reopen` pide al motor reabrir la
//!   salida (se pierde el gapless solo en ese cambio).
//! - Hilo de render dirigido por eventos con prioridad MMCSS "Pro Audio".
//! - El dispositivo queda en uso exclusivo: otras aplicaciones no suenan mientras.

#[cfg(windows)]
mod imp;

#[cfg(windows)]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::OutputPlugin>> {
    Some(std::sync::Arc::new(imp::WasapiOutput { mode: Default::default() }))
}

#[cfg(windows)]
pub use imp::exclusive_formats;

#[cfg(not(windows))]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::OutputPlugin>> {
    None
}

/// Empaquetado de una muestra en el formato del dispositivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pack {
    F32,
    I32,
    /// 24 bits válidos en contenedor de 32 (alineado a la izquierda).
    I24In32,
    /// 24 bits en 3 bytes.
    I24,
    I16,
}

impl Pack {
    pub fn bytes(self) -> usize {
        match self {
            Pack::F32 | Pack::I32 | Pack::I24In32 => 4,
            Pack::I24 => 3,
            Pack::I16 => 2,
        }
    }
    pub fn valid_bits(self) -> u32 {
        match self {
            Pack::F32 | Pack::I32 => 32,
            Pack::I24In32 | Pack::I24 => 24,
            Pack::I16 => 16,
        }
    }
    /// Escribe `v` (ya cuantizado a `valid_bits` si es entero) en `out` (little-endian).
    #[inline]
    pub fn put(self, out: &mut [u8], x: f64, q: i32) {
        match self {
            Pack::F32 => out[..4].copy_from_slice(&(x as f32).to_le_bytes()),
            Pack::I32 => out[..4].copy_from_slice(&q.to_le_bytes()),
            Pack::I24In32 => out[..4].copy_from_slice(&(q << 8).to_le_bytes()),
            Pack::I24 => out[..3].copy_from_slice(&q.to_le_bytes()[..3]),
            Pack::I16 => out[..2].copy_from_slice(&(q as i16).to_le_bytes()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinamp_dsp::dither::Quantizer;

    /// Ruta bit-exacta: muestra de 16 bits → cada empaquetado conserva el valor.
    #[test]
    fn bit_exact_packing() {
        for s in [-32768i32, -1, 0, 1, 12345, 32767] {
            let x = s as f64 / 32768.0;
            for p in [Pack::I16, Pack::I24, Pack::I24In32, Pack::I32] {
                let mut q = Quantizer::new(p.valid_bits());
                let mut b = [0u8; 4];
                p.put(&mut b, x, q.quantize(x));
                let back = match p {
                    Pack::I16 => i16::from_le_bytes([b[0], b[1]]) as i32,
                    Pack::I24 => i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 16,
                    Pack::I24In32 => i32::from_le_bytes(b) >> 16,
                    Pack::I32 => i32::from_le_bytes(b) >> 16,
                    Pack::F32 => unreachable!(),
                };
                assert_eq!(back, s, "{p:?}");
            }
            let mut b = [0u8; 4];
            Pack::F32.put(&mut b, x, 0);
            assert_eq!((f32::from_le_bytes(b) as f64 * 32768.0) as i32, s);
        }
    }
}

kinamp_core::export_plugins!(output: plugin());
