//! EQ paramétrico: respuesta objetivo analógica y diseño FIR (fase lineal o mínima).
//!
//! Cada banda es un prototipo analógico de 2.º orden evaluado en s = jΩ, Ω = f/f0.
//! No hay transformación bilineal: la respuesta es la analógica exacta hasta Nyquist
//! (un shelf a 16 kHz con fs = 44,1 kHz no se deforma). Solo se usa la magnitud;
//! la fase la impone el diseño (lineal = simétrica, mínima = homomórfica).

use realfft::RealFftPlanner;
use realfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::iso226::{Compensation, MAX_DEPTH_DB};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BandType {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    Notch,
    BandPass,
}

impl BandType {
    pub const ALL: [BandType; 7] = [
        BandType::Peak,
        BandType::LowShelf,
        BandType::HighShelf,
        BandType::LowPass,
        BandType::HighPass,
        BandType::Notch,
        BandType::BandPass,
    ];
    pub fn label(self) -> &'static str {
        match self {
            BandType::Peak => "Peak",
            BandType::LowShelf => "Low shelf",
            BandType::HighShelf => "High shelf",
            BandType::LowPass => "Low pass",
            BandType::HighPass => "High pass",
            BandType::Notch => "Notch",
            BandType::BandPass => "Band pass",
        }
    }
    /// ¿Usa el parámetro de ganancia?
    pub fn has_gain(self) -> bool {
        matches!(self, BandType::Peak | BandType::LowShelf | BandType::HighShelf)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub kind: BandType,
    /// Frecuencia central/de corte en Hz.
    pub freq: f64,
    /// Ganancia en dB (solo Peak/Shelf).
    pub gain_db: f64,
    /// Factor de calidad (> 0).
    pub q: f64,
    pub enabled: bool,
}

impl Band {
    pub fn peak(freq: f64, gain_db: f64, q: f64) -> Self {
        Band { kind: BandType::Peak, freq, gain_db, q, enabled: true }
    }

    /// |H(j·2πf)| de la banda. Exacto (evaluación del polinomio analógico).
    pub fn magnitude(&self, f: f64) -> f64 {
        if !self.enabled {
            return 1.0;
        }
        let w = f / self.freq.max(1e-6);
        let q = self.q.max(1e-3);
        let a = 10f64.powf(self.gain_db / 40.0);
        let sa = a.sqrt();
        // (a2, a1, a0) / (b2, b1, b0) en s; factor k multiplicativo.
        let (k, n, d) = match self.kind {
            BandType::Peak => (1.0, (1.0, a / q, 1.0), (1.0, 1.0 / (a * q), 1.0)),
            BandType::LowShelf => (a, (1.0, sa / q, a), (a, sa / q, 1.0)),
            BandType::HighShelf => (a, (a, sa / q, 1.0), (1.0, sa / q, a)),
            BandType::LowPass => (1.0, (0.0, 0.0, 1.0), (1.0, 1.0 / q, 1.0)),
            BandType::HighPass => (1.0, (1.0, 0.0, 0.0), (1.0, 1.0 / q, 1.0)),
            BandType::Notch => (1.0, (1.0, 0.0, 1.0), (1.0, 1.0 / q, 1.0)),
            BandType::BandPass => (1.0, (0.0, 1.0 / q, 0.0), (1.0, 1.0 / q, 1.0)),
        };
        let eval = |(p2, p1, p0): (f64, f64, f64)| {
            let re = p0 - p2 * w * w;
            let im = p1 * w;
            (re * re + im * im).sqrt()
        };
        k * eval(n) / eval(d)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// FIR simétrico: retardo de grupo constante (L-1)/2, compensado por el motor.
    Linear,
    /// Fase mínima (método del cepstrum real): sin pre-ringing.
    Minimum,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqParams {
    pub enabled: bool,
    pub preamp_db: f64,
    pub bands: Vec<Band>,
    pub phase: Phase,
    /// Longitud del FIR en taps (impar). Ver [`FIR_LENGTHS`].
    pub taps: usize,
    /// Compensación de sonoridad ISO 226:2003 (ver [`crate::iso226`]). Es un término
    /// más de la curva: solo suena con `enabled = true`.
    #[serde(default)]
    pub loudness: bool,
    /// Atenuación de escucha respecto a la referencia de 80 phon, 0–60 dB (0 = sin
    /// compensación). El motor debería pasar [`EqParams::loudness_step`] del volumen.
    #[serde(default)]
    pub loudness_db: f64,
}

/// Longitudes ofrecidas. Resolución espectral ≈ fs/L: 48 kHz / 32767 = 1,46 Hz.
pub const FIR_LENGTHS: [usize; 5] = [8191, 16383, 32767, 65535, 131071];

/// Frecuencias ISO de octava usadas por el preset de 10 bandas.
pub const ISO_10: [f64; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

/// Frecuencias de los 10 sliders clásicos (rotuladas en `eqmain.bmp` de los skins).
pub const CLASSIC_10: [f64; 10] = [60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0];

impl Default for EqParams {
    fn default() -> Self {
        EqParams {
            enabled: false,
            preamp_db: 0.0,
            // Q = √2 ≈ ancho de 1 octava en un Peak.
            bands: CLASSIC_10.iter().map(|&f| Band::peak(f, 0.0, std::f64::consts::SQRT_2)).collect(),
            phase: Phase::Linear,
            // 65535: error medido 0,012 dB (curva típica, 20 Hz–20 kHz, fase lineal);
            // 32767 daba 0,046 dB y 0,94 dB en un pico de 30 Hz Q4.
            taps: 65535,
            loudness: false,
            loudness_db: 0.0,
        }
    }
}

impl EqParams {
    /// Magnitud total lineal (preamp y sonoridad incluidos).
    ///
    /// Recalcula la curva de sonoridad en cada llamada (58 evaluaciones de la
    /// fórmula ISO); para muchas frecuencias usar [`Self::magnitude_with`].
    pub fn magnitude(&self, f: f64) -> f64 {
        self.magnitude_with(f, self.loudness_curve().as_ref())
    }

    /// Magnitud con la curva de sonoridad ya calculada (`None` = sin compensación).
    /// Con `None` el resultado es bit a bit el de la versión sin sonoridad.
    pub fn magnitude_with(&self, f: f64, loud: Option<&Compensation>) -> f64 {
        let mut m = 10f64.powf(self.preamp_db / 20.0);
        for b in &self.bands {
            m *= b.magnitude(f);
        }
        if let Some(c) = loud {
            m *= 10f64.powf(c.db_at(f) / 20.0);
        }
        m
    }

    /// Profundidad efectiva de la sonoridad en dB: 0 si `loudness` es false; si no,
    /// `loudness_db` recortado a [0, 60] (NaN → 0).
    pub fn loudness_depth_db(&self) -> f64 {
        if self.loudness && self.loudness_db > 0.0 { self.loudness_db.min(MAX_DEPTH_DB) } else { 0.0 }
    }

    /// Curva de sonoridad a la profundidad efectiva; `None` si es 0.
    pub fn loudness_curve(&self) -> Option<Compensation> {
        let d = self.loudness_depth_db();
        (d > 0.0).then(|| Compensation::new(d))
    }

    /// Cuantiza una atenuación (dB, positiva) a pasos de 1 dB en [0, 60]; NaN → 0.
    /// El motor rediseña el FIR solo cuando cambia este valor, no en cada
    /// movimiento del volumen. Coste: un `round` y dos comparaciones.
    pub fn loudness_step(db: f64) -> f64 {
        if db > 0.0 { db.round().min(MAX_DEPTH_DB) } else { 0.0 }
    }

    /// ¿Misma curva de magnitud? `false` ⇒ hay que rediseñar el FIR. La sonoridad se
    /// compara por su profundidad efectiva: con `loudness = false`, mover
    /// `loudness_db` no rediseña.
    pub fn same_curve(&self, o: &EqParams) -> bool {
        self.preamp_db == o.preamp_db && self.bands == o.bands && self.loudness_depth_db() == o.loudness_depth_db()
    }

    pub fn magnitude_db(&self, f: f64) -> f64 {
        20.0 * self.magnitude(f).max(1e-15).log10()
    }

    /// Máximo de la curva sin preamp en 20 Hz–min(20 kHz, fs/2), en dB (rejilla log de 1/48 oct).
    pub fn peak_gain_db(&self, fs: f64) -> f64 {
        let hi = 20000f64.min(fs / 2.0);
        let mut f = 20.0;
        let mut mx = f64::NEG_INFINITY;
        while f <= hi {
            let m: f64 = self.bands.iter().map(|b| b.magnitude(f)).product();
            mx = mx.max(20.0 * m.max(1e-15).log10());
            f *= 2f64.powf(1.0 / 48.0);
        }
        mx
    }

    /// Preamp automático: -pico (si el pico es positivo), para no saturar.
    ///
    /// No incluye la sonoridad (tampoco [`Self::peak_gain_db`]): su realce es < D
    /// en toda f (máx. calculado 30,6 dB a 20 Hz con D = 60) y se pensó para
    /// acompañar una atenuación de volumen ≥ D aplicada después del EQ (el volumen
    /// lo aplica la salida, tras el EQ). Incluirla bajaría todo el nivel según D y
    /// recalcularía el preamp en cada paso de volumen.
    pub fn auto_preamp_db(&self, fs: f64) -> f64 {
        -self.peak_gain_db(fs).max(0.0)
    }

    /// Misma estructura (fase y longitud): el cambio se aplica con crossfade sin reiniciar.
    pub fn same_structure(&self, o: &EqParams) -> bool {
        self.phase == o.phase && self.taps == o.taps
    }

    /// Retardo de grupo del FIR en muestras.
    pub fn delay(&self) -> usize {
        match self.phase {
            Phase::Linear => (self.taps - 1) / 2,
            Phase::Minimum => 0,
        }
    }
}

fn window_kaiser(n: usize, len: usize, beta: f64) -> f64 {
    // I0 por serie; converge en < 40 términos para β ≤ 20.
    fn i0(x: f64) -> f64 {
        let mut s = 1.0;
        let mut t = 1.0;
        let y = x * x / 4.0;
        for k in 1..60 {
            t *= y / (k * k) as f64;
            s += t;
            if t < 1e-17 * s {
                break;
            }
        }
        s
    }
    let r = 2.0 * n as f64 / (len - 1) as f64 - 1.0;
    i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta)
}

/// β de Kaiser del diseño de fase lineal (lóbulo lateral ≈ -74 dB). Elegido por
/// medida en `tests::linear_error`: compromiso entre rizado por truncado y
/// suavizado de detalles estrechos (ancho de lóbulo ≈ 2,6·fs/L).
pub const KAISER_BETA: f64 = 7.0;

/// Diseña el FIR de `p` para `fs`. Devuelve los taps (longitud `p.taps`).
pub fn design(p: &EqParams, fs: f64) -> Vec<f64> {
    let len = p.taps | 1;
    match p.phase {
        Phase::Linear => design_linear(p, fs, len),
        Phase::Minimum => design_minimum(p, fs, len),
    }
}

fn design_linear(p: &EqParams, fs: f64, len: usize) -> Vec<f64> {
    let m = (len + 1).next_power_of_two() * 4;
    let mut planner = RealFftPlanner::<f64>::new();
    let inv = planner.plan_fft_inverse(m);
    let loud = p.loudness_curve();
    let mut spec: Vec<Complex<f64>> = (0..=m / 2)
        .map(|k| Complex::new(p.magnitude_with(k as f64 * fs / m as f64, loud.as_ref()), 0.0))
        .collect();
    let mut h0 = vec![0.0; m];
    inv.process(&mut spec, &mut h0).expect("irfft");
    let d = (len - 1) / 2;
    (0..len)
        .map(|i| {
            let idx = (i as isize - d as isize).rem_euclid(m as isize) as usize;
            h0[idx] / m as f64 * window_kaiser(i, len, KAISER_BETA)
        })
        .collect()
}

fn design_minimum(p: &EqParams, fs: f64, len: usize) -> Vec<f64> {
    // Sobremuestreo ×8 en frecuencia para limitar el aliasing del cepstrum.
    let m = (len + 1).next_power_of_two() * 8;
    let mut planner = RealFftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(m);
    let inv = planner.plan_fft_inverse(m);
    // Suelo de -240 dB: los ceros exactos (Notch, HP en DC) harían log(0).
    let loud = p.loudness_curve();
    let mut logmag: Vec<Complex<f64>> = (0..=m / 2)
        .map(|k| Complex::new(p.magnitude_with(k as f64 * fs / m as f64, loud.as_ref()).max(1e-12).ln(), 0.0))
        .collect();
    let mut cep = vec![0.0; m];
    inv.process(&mut logmag, &mut cep).expect("irfft");
    for (n, c) in cep.iter_mut().enumerate() {
        let w = if n == 0 || n == m / 2 {
            1.0
        } else if n < m / 2 {
            2.0
        } else {
            0.0
        };
        *c *= w / m as f64;
    }
    let mut cs = vec![Complex::new(0.0, 0.0); m / 2 + 1];
    fwd.process(&mut cep, &mut cs).expect("rfft");
    for c in cs.iter_mut() {
        *c = c.exp();
    }
    cs[0].im = 0.0;
    cs[m / 2].im = 0.0;
    let mut h = vec![0.0; m];
    inv.process(&mut cs, &mut h).expect("irfft");
    // Cola: medio Hann sobre el último 1/8 para truncar sin escalón.
    let taper = (len / 8).max(1);
    (0..len)
        .map(|i| {
            let w = if i + taper >= len {
                let x = (len - i) as f64 / taper as f64; // 1 → 0
                0.5 - 0.5 * (std::f64::consts::PI * x).cos()
            } else {
                1.0
            };
            h[i] / m as f64 * w
        })
        .collect()
}

/// Respuesta en magnitud (dB) de un FIR en las frecuencias dadas, por FFT de tamaño `n`.
pub fn fir_response_db(taps: &[f64], fs: f64, freqs: &[f64]) -> Vec<f64> {
    let n = (taps.len() * 8).next_power_of_two();
    let mut planner = RealFftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(n);
    let mut x = vec![0.0; n];
    x[..taps.len()].copy_from_slice(taps);
    let mut s = fwd.make_output_vec();
    fwd.process(&mut x, &mut s).expect("rfft");
    freqs
        .iter()
        .map(|&f| {
            // Interpolación lineal entre bins (n ≥ 8·L → error de interpolación despreciable).
            let pos = f * n as f64 / fs;
            let i = pos.floor() as usize;
            let t = pos - i as f64;
            let a = s[i.min(n / 2)].norm();
            let b = s[(i + 1).min(n / 2)].norm();
            20.0 * (a + (b - a) * t).max(1e-15).log10()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log_grid(lo: f64, hi: f64, per_oct: f64) -> Vec<f64> {
        let mut v = Vec::new();
        let mut f = lo;
        while f <= hi {
            v.push(f);
            f *= 2f64.powf(1.0 / per_oct);
        }
        v
    }

    fn max_err(p: &EqParams, fs: f64, lo: f64) -> (f64, f64) {
        let taps = design(p, fs);
        let freqs = log_grid(lo, 20000f64.min(fs * 0.45), 24.0);
        let got = fir_response_db(&taps, fs, &freqs);
        let mut worst = (0.0, 0.0);
        for (f, g) in freqs.iter().zip(got) {
            let e = (g - p.magnitude_db(*f)).abs();
            if e > worst.0 {
                worst = (e, *f);
            }
        }
        worst
    }

    #[test]
    fn analog_band_identities() {
        let b = Band::peak(1000.0, 6.0, 1.0);
        assert!((20.0 * b.magnitude(1000.0).log10() - 6.0).abs() < 1e-12);
        assert!((20.0 * b.magnitude(10.0).log10()).abs() < 0.01);
        let ls = Band { kind: BandType::LowShelf, freq: 200.0, gain_db: -9.0, q: 0.707, enabled: true };
        assert!((20.0 * ls.magnitude(1.0).log10() + 9.0).abs() < 1e-3);
        assert!((20.0 * ls.magnitude(20000.0).log10()).abs() < 0.01);
        let hs = Band { kind: BandType::HighShelf, freq: 16000.0, gain_db: 4.0, q: 0.707, enabled: true };
        // Punto medio del shelf: G/2 en f0 (propiedad del prototipo con √A).
        assert!((20.0 * hs.magnitude(16000.0).log10() - 2.0).abs() < 1e-9);
        let lp = Band { kind: BandType::LowPass, freq: 1000.0, gain_db: 0.0, q: std::f64::consts::FRAC_1_SQRT_2, enabled: true };
        assert!((20.0 * lp.magnitude(1000.0).log10() + 3.0103).abs() < 1e-3);
        let n = Band { kind: BandType::Notch, freq: 50.0, gain_db: 0.0, q: 10.0, enabled: true };
        assert!(n.magnitude(50.0) < 1e-12);
    }

    fn typical() -> EqParams {
        // Bandas ISO fijas (no las de Default): curva con la que se midieron los errores.
        let mut p = EqParams { enabled: true, ..Default::default() };
        p.bands = ISO_10.iter().map(|&f| Band::peak(f, 0.0, std::f64::consts::SQRT_2)).collect();
        let g = [4.0, 3.0, 1.5, 0.0, -2.0, -1.0, 0.5, 2.0, 3.0, 4.0];
        for (b, g) in p.bands.iter_mut().zip(g) {
            b.gain_db = g;
        }
        p
    }

    /// Error máximo |FIR − analógico| para la curva típica, por longitud y fase.
    #[test]
    fn linear_error() {
        let fs = 48000.0;
        for &taps in &FIR_LENGTHS {
            for phase in [Phase::Linear, Phase::Minimum] {
                let p = EqParams { taps, phase, ..typical() };
                let (e20, f20) = max_err(&p, fs, 20.0);
                let (e40, f40) = max_err(&p, fs, 40.0);
                println!("L={taps:6} {phase:?}: max err 20 Hz–20 kHz = {e20:.4} dB @ {f20:.0} Hz; 40 Hz–20 kHz = {e40:.4} dB @ {f40:.0} Hz");
            }
        }
        let p = EqParams { taps: 32767, ..typical() };
        assert!(max_err(&p, fs, 20.0).0 < 0.05);
        let p = EqParams { taps: 32767, phase: Phase::Minimum, ..typical() };
        assert!(max_err(&p, fs, 20.0).0 < 0.05);
    }

    #[test]
    fn extreme_cases() {
        let fs = 44100.0;
        let cases: Vec<(&str, Band)> = vec![
            ("peak 30 Hz +12 dB Q4", Band::peak(30.0, 12.0, 4.0)),
            ("peak 1 kHz -12 dB Q8", Band::peak(1000.0, -12.0, 8.0)),
            ("hshelf 16 kHz +12 dB", Band { kind: BandType::HighShelf, freq: 16000.0, gain_db: 12.0, q: 0.707, enabled: true }),
            ("hp 25 Hz Q0.707", Band { kind: BandType::HighPass, freq: 25.0, gain_db: 0.0, q: 0.707, enabled: true }),
        ];
        for (name, b) in cases {
            for phase in [Phase::Linear, Phase::Minimum] {
                let p = EqParams { enabled: true, preamp_db: 0.0, bands: vec![b], phase, taps: 32767, ..Default::default() };
                // Para el HP se mide desde 40 Hz: por debajo la magnitud cae a -∞ dB y el
                // error en dB no es informativo (se mide por separado el rechazo).
                let lo = if b.kind == BandType::HighPass { 40.0 } else { 20.0 };
                let (e, f) = max_err(&p, fs, lo);
                println!("{name:22} {phase:?}: max err = {e:.4} dB @ {f:.0} Hz");
            }
        }
    }

    #[test]
    fn auto_preamp() {
        let p = typical();
        let pk = p.peak_gain_db(48000.0);
        assert!(pk > 3.9 && pk < 6.0, "pico {pk}");
        assert_eq!(EqParams::default().auto_preamp_db(48000.0), 0.0);
    }

    /// Magnitud tal como se calculaba antes de añadir la sonoridad.
    fn legacy_magnitude(p: &EqParams, f: f64) -> f64 {
        let mut m = 10f64.powf(p.preamp_db / 20.0);
        for b in &p.bands {
            m *= b.magnitude(f);
        }
        m
    }

    /// Sonoridad apagada (o a profundidad 0): magnitud y FIR bit a bit iguales.
    #[test]
    fn loudness_off_is_bit_exact() {
        let base = EqParams { taps: 8191, preamp_db: -4.0, ..typical() };
        let off = EqParams { loudness: false, loudness_db: 40.0, ..base.clone() };
        let zero = EqParams { loudness: true, loudness_db: 0.0, ..base.clone() };
        for f in log_grid(1.0, 24000.0, 12.0) {
            let r = legacy_magnitude(&base, f).to_bits();
            assert_eq!(off.magnitude(f).to_bits(), r, "{f}");
            assert_eq!(zero.magnitude(f).to_bits(), r, "{f}");
        }
        for phase in [Phase::Linear, Phase::Minimum] {
            let b = EqParams { phase, ..base.clone() };
            let r: Vec<u64> = design(&b, 44100.0).iter().map(|v| v.to_bits()).collect();
            for p in [EqParams { phase, ..off.clone() }, EqParams { phase, ..zero.clone() }] {
                let g: Vec<u64> = design(&p, 44100.0).iter().map(|v| v.to_bits()).collect();
                assert!(g == r, "{phase:?}");
            }
        }
    }

    /// Curva dentro del EQ a D = 40 y su realización FIR.
    #[test]
    fn loudness_in_eq() {
        let mut p = EqParams { enabled: true, loudness: true, loudness_db: 40.0, ..Default::default() };
        // Valores teóricos (fórmula ISO 226:2003 evaluada aparte en Python).
        let (b50, b10k, b1k) = (p.magnitude_db(50.0), p.magnitude_db(10000.0), p.magnitude_db(1000.0));
        println!("EQ plano + sonoridad D=40: 50 Hz {b50:+.4} dB, 1 kHz {b1k:+.4} dB, 10 kHz {b10k:+.4} dB");
        assert!((b50 - 16.0655).abs() < 1e-3);
        assert!((b10k - 2.5501).abs() < 1e-3);
        assert!(b1k.abs() < 1e-12);
        for fs in [44100.0, 192000.0] {
            for phase in [Phase::Linear, Phase::Minimum] {
                p.phase = phase;
                // El codo de 20 Hz (valor mantenido por debajo) es lo que peor reproduce el FIR.
                let (e, f) = max_err(&p, fs, 20.0);
                let (e25, f25) = max_err(&p, fs, 25.0);
                println!(
                    "fs={fs} L={} {phase:?}: max err FIR − objetivo 20 Hz–20 kHz = {e:.4} dB @ {f:.0} Hz; 25 Hz–20 kHz = {e25:.4} dB @ {f25:.0} Hz",
                    p.taps
                );
                // A 192 kHz la resolución es fs/L = 2,93 Hz (lóbulo ≈ 7,6 Hz): el codo pierde más.
                let tol20 = if fs > 100e3 { 0.3 } else { 0.1 };
                assert!(e < tol20 && e25 < 0.05);
            }
        }
    }

    #[test]
    fn loudness_step_quantizes() {
        let s = EqParams::loudness_step;
        assert_eq!(s(0.0), 0.0);
        assert_eq!(s(0.49), 0.0);
        assert_eq!(s(0.5), 1.0);
        assert_eq!(s(39.6), 40.0);
        assert_eq!(s(75.0), 60.0);
        assert_eq!(s(-3.0), 0.0);
        assert_eq!(s(f64::NAN), 0.0);
        assert_eq!(s(f64::INFINITY), 60.0);
    }

    #[test]
    fn same_curve_tracks_effective_loudness() {
        let a = EqParams::default();
        assert!(a.same_curve(&EqParams { loudness_db: 30.0, ..a.clone() }));
        assert!(a.same_curve(&EqParams { loudness: true, ..a.clone() }));
        assert!(a.same_curve(&EqParams { loudness: true, loudness_db: -5.0, ..a.clone() }));
        let on = EqParams { loudness: true, loudness_db: 30.0, ..a.clone() };
        assert!(!a.same_curve(&on));
        assert!(!on.same_curve(&EqParams { loudness_db: 31.0, ..on.clone() }));
        assert!(on.same_curve(&EqParams { loudness_db: 30.0, ..on.clone() }));
        // Por encima de 60 dB la curva ya no cambia.
        let hi = EqParams { loudness_db: 60.0, ..on.clone() };
        assert!(hi.same_curve(&EqParams { loudness_db: 75.0, ..on.clone() }));
    }

    /// Deserializador mínimo de valores en memoria: evita añadir un formato
    /// (toml/json) como dependencia de desarrollo y tocar el Cargo.lock común.
    mod value {
        use serde::de::value::{Error, MapDeserializer, SeqDeserializer};
        use serde::de::{Deserializer, IntoDeserializer, Visitor};
        use serde::forward_to_deserialize_any;

        #[derive(Clone)]
        pub enum V {
            B(bool),
            F(f64),
            U(u64),
            S(&'static str),
            Seq(Vec<V>),
            Map(Vec<(&'static str, V)>),
        }

        impl<'de> IntoDeserializer<'de, Error> for V {
            type Deserializer = V;
            fn into_deserializer(self) -> V {
                self
            }
        }

        impl<'de> Deserializer<'de> for V {
            type Error = Error;
            fn deserialize_any<W: Visitor<'de>>(self, v: W) -> Result<W::Value, Error> {
                match self {
                    V::B(b) => v.visit_bool(b),
                    V::F(x) => v.visit_f64(x),
                    V::U(x) => v.visit_u64(x),
                    V::S(s) => v.visit_borrowed_str(s),
                    V::Seq(s) => v.visit_seq(SeqDeserializer::new(s.into_iter())),
                    V::Map(m) => v.visit_map(MapDeserializer::new(m.into_iter())),
                }
            }
            fn deserialize_enum<W: Visitor<'de>>(
                self,
                name: &'static str,
                variants: &'static [&'static str],
                v: W,
            ) -> Result<W::Value, Error> {
                match self {
                    V::S(s) => IntoDeserializer::<Error>::into_deserializer(s).deserialize_enum(name, variants, v),
                    other => other.deserialize_any(v),
                }
            }
            forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
                byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map
                struct identifier ignored_any
            }
        }
    }

    /// Configuración guardada antes de existir los campos: se lee con los defectos.
    #[test]
    fn serde_old_config_defaults() {
        use value::V;
        let band = |f: f64, g: f64| {
            V::Map(vec![
                ("kind", V::S("Peak")),
                ("freq", V::F(f)),
                ("gain_db", V::F(g)),
                ("q", V::F(1.4)),
                ("enabled", V::B(true)),
            ])
        };
        let mut fields = vec![
            ("enabled", V::B(true)),
            ("preamp_db", V::F(-3.0)),
            ("bands", V::Seq(vec![band(60.0, 4.0), band(1000.0, -2.0)])),
            ("phase", V::S("Minimum")),
            ("taps", V::U(32767)),
        ];
        let old = EqParams::deserialize(V::Map(fields.clone())).expect("config vieja");
        assert!(!old.loudness);
        assert_eq!(old.loudness_db.to_bits(), 0f64.to_bits());
        assert_eq!((old.enabled, old.preamp_db, old.phase, old.taps, old.bands.len()), (true, -3.0, Phase::Minimum, 32767, 2));
        assert_eq!(old.bands[0], Band { kind: BandType::Peak, freq: 60.0, gain_db: 4.0, q: 1.4, enabled: true });
        fields.push(("loudness", V::B(true)));
        fields.push(("loudness_db", V::F(25.0)));
        let new = EqParams::deserialize(V::Map(fields)).expect("config nueva");
        assert!(new.loudness);
        assert_eq!(new.loudness_db, 25.0);
        assert_eq!(EqParams { loudness: false, loudness_db: 0.0, ..new }, old);
    }
}
