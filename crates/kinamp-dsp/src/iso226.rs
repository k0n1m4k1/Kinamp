//! Contornos normales de igual sonoridad ISO 226:2003 y compensación de sonoridad
//! (*loudness*) para el EQ.
//!
//! Tabla (f, α_f, L_U, T_f) y fórmula de ISO 226:2003, §4.1 y tabla 1 (29 tercios
//! de octava, 20 Hz–12,5 kHz). Contrastada valor a valor con la implementación de
//! la Universidad de Surrey (IoSR MatlabToolbox, `+iosr/+auditory/iso226.m`) y con
//! `third_party/KoniEqualizer/Dsp/Loudness.cs`. La norma la declara válida de
//! 20 a 90 phon (hasta 80 phon en todo el rango de frecuencias); aquí se usa
//! 20–80 phon (referencia 80, profundidad ≤ 60 dB).
//!
//! Compensación a profundidad D (dB) respecto a la referencia R = 80 phon, P = R − D:
//!
//! C(f) = [L_p(f, P) − L_p(1 kHz, P)] − [L_p(f, R) − L_p(1 kHz, R)]
//!
//! C(1 kHz) = 0 exacto. Como L_p(f, ·) crece con el phon, C(f) < D en todo f:
//! máximo calculado 30,60 dB a 20 Hz con D = 60.

/// Frecuencias de la tabla 1 de ISO 226:2003 (Hz).
pub const FREQS: [f64; 29] = [
    20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0,
    1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0,
];
/// α_f: exponente de la percepción de sonoridad.
pub const AF: [f64; 29] = [
    0.532, 0.506, 0.480, 0.455, 0.432, 0.409, 0.387, 0.367, 0.349, 0.330, 0.315, 0.301, 0.288, 0.276, 0.267, 0.259,
    0.253, 0.250, 0.246, 0.244, 0.243, 0.243, 0.243, 0.242, 0.242, 0.245, 0.254, 0.271, 0.301,
];
/// L_U: magnitud de la función de transferencia lineal normalizada a 1 kHz (dB).
pub const LU: [f64; 29] = [
    -31.6, -27.2, -23.0, -19.1, -15.9, -13.0, -10.3, -8.1, -6.2, -4.5, -3.1, -2.0, -1.1, -0.4, 0.0, 0.3, 0.5, 0.0,
    -2.7, -4.1, -1.0, 1.7, 2.5, 1.2, -2.1, -7.1, -11.2, -10.7, -3.1,
];
/// T_f: umbral de audición (dB SPL).
pub const TF: [f64; 29] = [
    78.5, 68.7, 59.5, 51.1, 44.0, 37.5, 31.5, 26.5, 22.1, 17.9, 14.4, 11.4, 8.6, 6.2, 4.4, 3.0, 2.2, 2.4, 3.5, 1.7,
    -1.3, -4.2, -6.0, -5.4, -1.5, 6.0, 12.6, 13.9, 12.3,
];
const I_1K: usize = 17;

/// Nivel de referencia en el que la mezcla «suena plana» (phon).
pub const REF_PHON: f64 = 80.0;
/// Profundidad máxima: 80 − 60 = 20 phon, límite inferior de validez de la norma.
pub const MAX_DEPTH_DB: f64 = 60.0;

/// Nivel de presión sonora (dB SPL) del contorno de `phon` en la frecuencia `FREQS[i]`.
///
/// A_f = 4,47·10⁻³·(10^(0,025·L_N) − 1,15) + (0,4·10^((T_f + L_U)/10 − 9))^α_f
/// L_p = (10/α_f)·log10(A_f) − L_U + 94
pub fn spl(i: usize, phon: f64) -> f64 {
    let a = 4.47e-3 * (10f64.powf(0.025 * phon) - 1.15) + (0.4 * 10f64.powf((TF[i] + LU[i]) / 10.0 - 9.0)).powf(AF[i]);
    10.0 / AF[i] * a.log10() - LU[i] + 94.0
}

/// Curva de compensación precalculada en los 29 puntos de la tabla.
///
/// Fuera de 20 Hz–12,5 kHz se mantiene el valor del extremo: la norma no define
/// contornos ahí y extrapolar la pendiente en log f no está acotado. Calculado a
/// D = 40: por debajo de 20 Hz seguiría subiendo ≈ +3,6 dB/oct (24,4 dB a 10 Hz
/// frente a 20,9 dB a 20 Hz), energía infrasónica que los altavoces no reproducen
/// y que solo gasta margen; por encima de 12,5 kHz la pendiente 10→12,5 kHz
/// (+3,66 dB/tercio) llegaría a +38,3 dB en 96 kHz con fs = 192 kHz. Mantener el
/// extremo acota la curva por sus valores tabulados.
#[derive(Debug, Clone, PartialEq)]
pub struct Compensation {
    ln_f: [f64; 29],
    db: [f64; 29],
}

impl Compensation {
    /// `depth_db` se recorta a [0, `MAX_DEPTH_DB`]; NaN → 0.
    pub fn new(depth_db: f64) -> Self {
        let d = if depth_db > 0.0 { depth_db.min(MAX_DEPTH_DB) } else { 0.0 };
        let p = REF_PHON - d;
        let (p1k, r1k) = (spl(I_1K, p), spl(I_1K, REF_PHON));
        let mut ln_f = [0.0; 29];
        let mut db = [0.0; 29];
        for i in 0..29 {
            ln_f[i] = FREQS[i].ln();
            db[i] = (spl(i, p) - p1k) - (spl(i, REF_PHON) - r1k);
        }
        Compensation { ln_f, db }
    }

    /// Valores en los puntos de la tabla (dB).
    pub fn table_db(&self) -> &[f64; 29] {
        &self.db
    }

    /// Compensación en dB a `f` Hz: interpolación lineal en ln f entre puntos de la tabla.
    pub fn db_at(&self, f: f64) -> f64 {
        if f.is_nan() || f <= FREQS[0] {
            return self.db[0]; // incluye f = 0 y NaN
        }
        if f >= FREQS[28] {
            return self.db[28];
        }
        // Primer i con FREQS[i] ≥ f; 1 ≤ i ≤ 28.
        let i = FREQS.partition_point(|&x| x < f);
        let (l0, l1) = (self.ln_f[i - 1], self.ln_f[i]);
        let t = (f.ln() - l0) / (l1 - l0);
        self.db[i - 1] + t * (self.db[i] - self.db[i - 1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(f: f64) -> usize {
        FREQS.iter().position(|&x| x == f).unwrap()
    }

    /// Parámetros de la tabla 1 de ISO 226:2003 en dos frecuencias (fuente: IoSR iso226.m).
    #[test]
    fn table_matches_standard() {
        let i = idx(50.0);
        assert_eq!((AF[i], LU[i], TF[i]), (0.432, -15.9, 44.0));
        let i = idx(10000.0);
        assert_eq!((AF[i], LU[i], TF[i]), (0.271, -10.7, 13.9));
        assert_eq!(I_1K, idx(1000.0));
        // Propiedad de la norma: a 1 kHz L_p ≈ L_N. Desviación calculada ≤ 0,0121 dB en 20–80 phon.
        for p in [20.0, 40.0, 60.0, 80.0] {
            let e = spl(I_1K, p) - p;
            println!("L_p(1 kHz, {p} phon) − {p} = {e:+.4} dB");
            assert!(e.abs() < 0.013, "{e}");
        }
        // Contornos (valores calculados con la fórmula en Python, independiente de este código).
        assert!((spl(idx(50.0), 40.0) - 77.7849).abs() < 1e-3);
        assert!((spl(idx(10000.0), 80.0) - 91.7361).abs() < 1e-3);
        assert!((spl(0, 20.0) - 89.5781).abs() < 1e-3);
    }

    /// D = 40 dB (40 phon frente a 80): realce teórico 16,0655 dB a 50 Hz y 2,5501 dB a 10 kHz.
    #[test]
    fn curve_at_40_db() {
        let c = Compensation::new(40.0);
        let (b50, b10k, b1k) = (c.db_at(50.0), c.db_at(10000.0), c.db_at(1000.0));
        println!("D=40: 50 Hz {b50:+.4} dB, 1 kHz {b1k:+.4} dB, 10 kHz {b10k:+.4} dB, 20 Hz {:+.4} dB", c.db_at(20.0));
        assert!((b50 - 16.0655).abs() < 1e-3);
        assert!((b10k - 2.5501).abs() < 1e-3);
        assert_eq!(b1k, 0.0);
        // Extremos mantenidos.
        assert_eq!(c.db_at(0.0), c.db_at(20.0));
        assert_eq!(c.db_at(5.0), c.db_at(20.0));
        assert_eq!(c.db_at(96000.0), c.db_at(12500.0));
        assert_eq!(c.db_at(f64::NAN), c.db_at(20.0));
        // Interpolación en ln f: el punto medio geométrico de 40–50 Hz es la media de ambos.
        let gm = (40f64 * 50.0).sqrt();
        let mid = 0.5 * (c.db_at(40.0) + c.db_at(50.0));
        assert!((c.db_at(gm) - mid).abs() < 1e-12);
    }

    /// Cota C(f) < D y profundidad 0 = curva nula exacta.
    #[test]
    fn bounds_and_zero() {
        assert!(Compensation::new(0.0).table_db().iter().all(|&v| v == 0.0));
        assert!(Compensation::new(f64::NAN).table_db().iter().all(|&v| v == 0.0));
        for d in [10.0, 20.0, 40.0, 60.0] {
            let c = Compensation::new(d);
            let mx = c.table_db().iter().cloned().fold(f64::MIN, f64::max);
            let mn = c.table_db().iter().cloned().fold(f64::MAX, f64::min);
            println!("D={d}: máx {mx:+.4} dB, mín {mn:+.4} dB");
            assert!(mx < d);
        }
        assert_eq!(Compensation::new(90.0), Compensation::new(MAX_DEPTH_DB));
    }
}
