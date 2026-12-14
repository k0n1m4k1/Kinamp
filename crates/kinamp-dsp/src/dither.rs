//! Cuantización a enteros con dither TPDF opcional.
//!
//! TPDF de ±1 LSB pico (suma de dos uniformes de ±0,5 LSB): elimina la
//! distorsión de cuantización a costa de +4,77 dB de ruido sobre el suelo de
//! cuantización (calculado: varianza Δ²/12 → Δ²/4).

pub struct Quantizer {
    bits: u32,
    dither: bool,
    state: u64,
}

impl Quantizer {
    pub fn new(bits: u32) -> Self {
        Quantizer { bits, dither: false, state: 0x9E37_79B9_7F4A_7C15 }
    }

    pub fn set_dither(&mut self, on: bool) {
        self.dither = on;
    }

    #[inline]
    fn uniform(&mut self) -> f64 {
        // xorshift64*: periodo 2^64-1, suficiente para ruido de dither.
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let v = self.state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (v >> 11) as f64 / (1u64 << 53) as f64 - 0.5
    }

    /// x en [-1, 1) → entero con signo de `bits` bits, saturado.
    #[inline]
    pub fn quantize(&mut self, x: f64) -> i32 {
        let scale = (1i64 << (self.bits - 1)) as f64;
        let mut v = x * scale;
        if self.dither {
            v += self.uniform() + self.uniform();
        }
        let v = v.round();
        v.clamp(-scale, scale - 1.0) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_without_dither() {
        let mut q = Quantizer::new(16);
        for i in [-32768i32, -1, 0, 1, 32767] {
            assert_eq!(q.quantize(i as f64 / 32768.0), i);
        }
        assert_eq!(q.quantize(1.5), 32767);
        assert_eq!(q.quantize(-1.5), -32768);
    }

    #[test]
    fn tpdf_is_unbiased_and_bounded() {
        let mut q = Quantizer::new(16);
        q.set_dither(true);
        let x = 0.3 / 32768.0;
        let n = 200_000;
        let mut s = 0i64;
        for _ in 0..n {
            let v = q.quantize(x);
            assert!((-1..=2).contains(&v));
            s += v as i64;
        }
        let mean = s as f64 / n as f64;
        assert!((mean - 0.3).abs() < 0.01, "media {mean}");
    }
}
