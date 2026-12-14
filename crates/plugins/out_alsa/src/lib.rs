//! Salida ALSA directa al hardware (`hw:CARD=…,DEV=…`), Linux: bit-perfect.
//!
//! - Sin capas `plug`/`dmix` ni el remuestreador de ALSA (`set_rate_resample(false)`):
//!   el dispositivo se abre a la frecuencia y canales de la fuente si los admite; si
//!   no, a la más cercana y el motor remuestrea con el suyo.
//! - Formatos enteros probados en orden: S32_LE, S24_3LE, S24_LE (24 en 32), S16_LE.
//!   Con volumen 100 %, balance 0, sin EQ/remuestreo/ReplayGain y sin dither, una
//!   fuente de 16/24 bits llega al DAC sin alterar (test `bit_exact_packing`).
//! - Cambio de frecuencia entre pistas: `wants_reopen` (se pierde el gapless solo ahí).
//! - Uso exclusivo: mientras está abierto, PipeWire/PulseAudio no pueden usar esa
//!   tarjeta (y si la tienen abierta, la apertura falla con «Device or resource busy»).

#[cfg(target_os = "linux")]
mod imp;

#[cfg(target_os = "linux")]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::OutputPlugin>> {
    Some(std::sync::Arc::new(imp::AlsaOutput))
}

#[cfg(not(target_os = "linux"))]
pub fn plugin() -> Option<std::sync::Arc<dyn kinamp_core::OutputPlugin>> {
    None
}

/// Formato de muestra del dispositivo (little endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    S32,
    /// 24 bits en 3 bytes.
    S24In3,
    /// 24 bits en contenedor de 32, alineados a la derecha (S24_LE).
    S24In4,
    S16,
}

impl Fmt {
    /// Bits de resolución (para el cuantizador).
    pub fn bits(self) -> u32 {
        match self {
            Fmt::S32 => 32,
            Fmt::S24In3 | Fmt::S24In4 => 24,
            Fmt::S16 => 16,
        }
    }
    pub fn bytes(self) -> usize {
        match self {
            Fmt::S32 | Fmt::S24In4 => 4,
            Fmt::S24In3 => 3,
            Fmt::S16 => 2,
        }
    }
    /// `v` es el entero ya cuantizado a `bits()` bits.
    pub fn put(self, v: i32, out: &mut Vec<u8>) {
        let b = v.to_le_bytes();
        match self {
            Fmt::S32 | Fmt::S24In4 => out.extend_from_slice(&b),
            Fmt::S24In3 => out.extend_from_slice(&b[..3]),
            Fmt::S16 => out.extend_from_slice(&b[..2]),
        }
    }
    pub fn core(self) -> kinamp_core::SampleFormat {
        match self {
            Fmt::S32 => kinamp_core::SampleFormat::I32,
            Fmt::S24In3 | Fmt::S24In4 => kinamp_core::SampleFormat::I24,
            Fmt::S16 => kinamp_core::SampleFormat::I16,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinamp_dsp::dither::Quantizer;

    /// Toda muestra de 16 bits (65536 valores) sale como `s << (bits-16)` en cada formato,
    /// y una de 24 bits (muestreo cada 97 valores) como `s << (bits-24)` en los de ≥ 24.
    #[test]
    fn bit_exact_packing() {
        for f in [Fmt::S32, Fmt::S24In3, Fmt::S24In4, Fmt::S16] {
            let mut q = Quantizer::new(f.bits());
            let mut out = Vec::new();
            for s in -32768i32..=32767 {
                out.clear();
                f.put(q.quantize(s as f64 / 32768.0), &mut out);
                let mut b = [0u8; 4];
                b[..f.bytes()].copy_from_slice(&out);
                let got = match f {
                    Fmt::S24In3 => i32::from_le_bytes(b) << 8 >> 8,
                    Fmt::S16 => i32::from(i16::from_le_bytes([b[0], b[1]])),
                    _ => i32::from_le_bytes(b),
                };
                assert_eq!(got, s << (f.bits() - 16), "{f:?} {s}");
            }
            if f.bits() >= 24 {
                for s in (-(1i32 << 23)..(1 << 23)).step_by(97) {
                    out.clear();
                    f.put(q.quantize(s as f64 / (1 << 23) as f64), &mut out);
                    let mut b = [0u8; 4];
                    b[..f.bytes()].copy_from_slice(&out);
                    let got = if f == Fmt::S24In3 { i32::from_le_bytes(b) << 8 >> 8 } else { i32::from_le_bytes(b) };
                    assert_eq!(got, s << (f.bits() - 24), "{f:?} {s}");
                }
            }
        }
    }
}

kinamp_core::export_plugins!(output: plugin());
