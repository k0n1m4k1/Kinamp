//! Piezas comunes: rampas de parámetros, biquad RBJ, anti-denormal, halfband Kaiser.

use kinamp_core::{SettingDef, SettingKind};

/// Sesgo anti-denormal sumado a la entrada de cada IIR/comb (−400 dBFS). Con entrada DC
/// constante los estados convergen a ~1e-20 en vez de decaer hacia 2,2e-308 (subnormal).
pub const DENORM: f64 = 1e-20;

/// Duración de las rampas de parámetros (s).
pub const RAMP_S: f64 = 0.020;

/// `range` = (mín, máx, paso).
pub fn float(key: &'static str, label: &'static str, help: &'static str, range: (f64, f64, f64), unit: &'static str, default: f64) -> SettingDef {
    let (min, max, step) = range;
    SettingDef { key, label, help, kind: SettingKind::Float { min, max, step, unit }, default: format!("{default}") }
}

pub fn boolean(key: &'static str, label: &'static str, help: &'static str, default: bool) -> SettingDef {
    SettingDef { key, label, help, kind: SettingKind::Bool, default: if default { "true" } else { "false" }.to_string() }
}

/// Real finito acotado a [min, max]; `None` si el texto no es un número.
pub fn parse_f(v: &str, min: f64, max: f64) -> Option<f64> {
    v.trim().parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| x.clamp(min, max))
}

pub fn parse_b(v: &str) -> Option<bool> {
    let v = v.trim();
    if ["true", "1", "on", "yes"].iter().any(|t| v.eq_ignore_ascii_case(t)) {
        Some(true)
    } else if ["false", "0", "off", "no"].iter().any(|t| v.eq_ignore_ascii_case(t)) {
        Some(false)
    } else {
        None
    }
}

/// Parámetro con rampa lineal de `RAMP_S`. Al terminar la rampa `cur == target` exacto
/// (necesario para la identidad bit a bit con cantidad 0).
#[derive(Clone, Copy, Debug)]
pub struct Smoothed {
    cur: f64,
    target: f64,
    inc: f64,
    left: u32,
}

impl Smoothed {
    pub fn new(v: f64) -> Self {
        Self { cur: v, target: v, inc: 0.0, left: 0 }
    }
    /// `fs <= 0` (sin preparar): salto directo.
    pub fn set(&mut self, t: f64, fs: f64) {
        self.target = t;
        if fs <= 0.0 || t == self.cur {
            self.snap();
            return;
        }
        let n = (RAMP_S * fs).round().max(1.0) as u32;
        self.inc = (t - self.cur) / n as f64;
        self.left = n;
    }
    pub fn snap(&mut self) {
        self.cur = self.target;
        self.left = 0;
    }
    #[inline]
    pub fn tick(&mut self) -> f64 {
        if self.left > 0 {
            self.left -= 1;
            self.cur = if self.left == 0 { self.target } else { self.cur + self.inc };
        }
        self.cur
    }
    #[inline]
    pub fn ramping(&self) -> bool {
        self.left > 0
    }
    #[inline]
    pub fn get(&self) -> f64 {
        self.cur
    }
    #[inline]
    pub fn target(&self) -> f64 {
        self.target
    }
}

/// Coeficientes biquad normalizados (a0 = 1), diseños RBJ (bilineal con prewarp en f0).
#[derive(Clone, Copy, Debug)]
pub struct BqCoefs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl BqCoefs {
    pub const IDENT: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    fn wc(fs: f64, f: f64, q: f64) -> (f64, f64, f64) {
        let w = 2.0 * std::f64::consts::PI * f.clamp(1.0, 0.45 * fs) / fs;
        let (s, c) = w.sin_cos();
        (c, s / (2.0 * q), 1.0 + s / (2.0 * q))
    }
    pub fn lowpass(fs: f64, f: f64, q: f64) -> Self {
        let (c, al, a0) = Self::wc(fs, f, q);
        Self { b0: (1.0 - c) / 2.0 / a0, b1: (1.0 - c) / a0, b2: (1.0 - c) / 2.0 / a0, a1: -2.0 * c / a0, a2: (1.0 - al) / a0 }
    }
    /// Low-shelf RBJ (S = 1), ganancia en dB.
    pub fn lowshelf(fs: f64, f: f64, db: f64) -> Self {
        let a = 10f64.powf(db / 40.0);
        let w = 2.0 * std::f64::consts::PI * f.clamp(1.0, 0.45 * fs) / fs;
        let (s, c) = w.sin_cos();
        let al = s / 2.0 * std::f64::consts::SQRT_2;
        let k = 2.0 * a.sqrt() * al;
        let a0 = (a + 1.0) + (a - 1.0) * c + k;
        Self {
            b0: a * ((a + 1.0) - (a - 1.0) * c + k) / a0,
            b1: 2.0 * a * ((a - 1.0) - (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * c - k) / a0,
            a1: -2.0 * ((a - 1.0) + (a + 1.0) * c) / a0,
            a2: ((a + 1.0) + (a - 1.0) * c - k) / a0,
        }
    }
    /// High-shelf RBJ (S = 1), ganancia en dB.
    pub fn highshelf(fs: f64, f: f64, db: f64) -> Self {
        let a = 10f64.powf(db / 40.0);
        let w = 2.0 * std::f64::consts::PI * f.clamp(1.0, 0.45 * fs) / fs;
        let (s, c) = w.sin_cos();
        let k = 2.0 * a.sqrt() * s / 2.0 * std::f64::consts::SQRT_2;
        let a0 = (a + 1.0) - (a - 1.0) * c + k;
        Self {
            b0: a * ((a + 1.0) + (a - 1.0) * c + k) / a0,
            b1: -2.0 * a * ((a - 1.0) + (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) + (a - 1.0) * c - k) / a0,
            a1: 2.0 * ((a - 1.0) - (a + 1.0) * c) / a0,
            a2: ((a + 1.0) - (a - 1.0) * c - k) / a0,
        }
    }
    pub fn highpass(fs: f64, f: f64, q: f64) -> Self {
        let (c, al, a0) = Self::wc(fs, f, q);
        Self { b0: (1.0 + c) / 2.0 / a0, b1: -(1.0 + c) / a0, b2: (1.0 + c) / 2.0 / a0, a1: -2.0 * c / a0, a2: (1.0 - al) / a0 }
    }
}

/// Estado TDF-II de un biquad (los coeficientes se pasan aparte para compartirlos entre canales).
#[derive(Clone, Copy, Debug, Default)]
pub struct Bq {
    z1: f64,
    z2: f64,
}

impl Bq {
    #[inline]
    pub fn run(&mut self, k: &BqCoefs, x: f64) -> f64 {
        let x = x + DENORM;
        let y = k.b0 * x + self.z1;
        self.z1 = k.b1 * x - k.a1 * y + self.z2;
        self.z2 = k.b2 * x - k.a2 * y;
        y
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Bessel modificada I0 (serie; error relativo < 1e-16 para x ≤ 20).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, q) = (1.0, 1.0, x * x / 4.0);
    let mut k = 1.0;
    while term > 1e-17 * sum {
        term *= q / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Halfband FIR de longitud `4i+3` (ventana de Kaiser β): devuelve las `i+1` tomas laterales
/// h_t = h[c ± (2t+1)] (las tomas a distancia par del centro son 0; el centro vale 0,5).
/// Normalizado a ganancia DC exacta 1 (Σ h_t = 0,25).
pub fn kaiser_halfband(i: usize, beta: f64) -> Vec<f64> {
    let c = (2 * i + 1) as f64;
    let i0b = bessel_i0(beta);
    let mut h: Vec<f64> = (0..=i)
        .map(|t| {
            let o = (2 * t + 1) as f64;
            let r = o / c;
            let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            let a = std::f64::consts::PI * o / 2.0;
            0.5 * a.sin() / a * w
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v *= 0.25 / s);
    h
}

/// Respuesta en magnitud del halfband completo a la frecuencia normalizada `f` (ciclos/muestra).
pub fn halfband_mag(h: &[f64], f: f64) -> f64 {
    // H(e^jw) = 0,5 + Σ 2 h_t cos(w (2t+1)) (fase lineal retirada).
    let w = 2.0 * std::f64::consts::PI * f;
    (0.5 + h.iter().enumerate().map(|(t, &v)| 2.0 * v * (w * (2 * t + 1) as f64).cos()).sum::<f64>()).abs()
}

/// Ventana contigua de las últimas `len` muestras (buffer doble: sin módulo en el bucle).
#[derive(Clone, Debug, Default)]
struct Hist {
    buf: Vec<f64>,
    pos: usize,
    len: usize,
}

impl Hist {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; 2 * len], pos: 0, len }
    }
    #[inline]
    fn push(&mut self, x: f64) {
        self.pos += 1;
        if self.pos == self.len {
            self.pos = 0;
        }
        self.buf[self.pos] = x;
        self.buf[self.pos + self.len] = x;
    }
    /// w[len-1] = la más reciente.
    #[inline]
    fn window(&self) -> &[f64] {
        &self.buf[self.pos + 1..self.pos + 1 + self.len]
    }
    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
}

/// Σ_t h_t·(w[i+1+t] + w[i−t]) — convolución simétrica de un halfband.
#[inline]
fn sym_dot(h: &[f64], w: &[f64]) -> f64 {
    let i = h.len() - 1;
    let (lo, hi) = w.split_at(i + 1);
    h.iter().zip(hi).zip(lo.iter().rev()).map(|((&c, &a), &b)| c * (a + b)).sum()
}

/// Interpolador ×2 polifásico (halfband de longitud 4i+3). Retardo: 2i+1 muestras a 2·fs.
#[derive(Clone, Debug)]
pub struct HbUp {
    h: Vec<f64>,
    x: Hist,
}

impl HbUp {
    pub fn new(h: &[f64]) -> Self {
        // Ganancia 2 de la interpolación incluida en la fase par; la impar es 2·0,5 = 1.
        Self { h: h.iter().map(|v| 2.0 * v).collect(), x: Hist::new(2 * h.len()) }
    }
    #[inline]
    pub fn run(&mut self, x: f64) -> (f64, f64) {
        self.x.push(x);
        let w = self.x.window();
        let i = self.h.len() - 1;
        (sym_dot(&self.h, w), w[i + 1])
    }
    pub fn clear(&mut self) {
        self.x.clear();
    }
}

/// Diezmador ×2 polifásico. Recibe (v[2n], v[2n+1]); usa v[2n−1] guardado para que el retardo
/// total subir+bajar sea un número entero (2i+1) de muestras a la frecuencia baja.
#[derive(Clone, Debug)]
pub struct HbDown {
    h: Vec<f64>,
    e: Hist,
    o: Hist,
    prev: f64,
}

impl HbDown {
    pub fn new(h: &[f64]) -> Self {
        Self { h: h.to_vec(), e: Hist::new(2 * h.len()), o: Hist::new(2 * h.len()), prev: 0.0 }
    }
    #[inline]
    pub fn run(&mut self, a: f64, b: f64) -> f64 {
        self.e.push(a);
        self.o.push(self.prev);
        self.prev = b;
        let i = self.h.len() - 1;
        0.5 * self.o.window()[i + 1] + sym_dot(&self.h, self.e.window())
    }
    pub fn clear(&mut self) {
        self.e.clear();
        self.o.clear();
        self.prev = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothed_lands_exactly() {
        let mut s = Smoothed::new(0.3);
        s.set(0.0, 48000.0);
        let mut n = 0;
        while s.ramping() {
            s.tick();
            n += 1;
        }
        assert_eq!(n, 960);
        assert_eq!(s.get().to_bits(), 0.0f64.to_bits());
    }

    #[test]
    fn halfband_up_down_is_delay() {
        // Subir y bajar con el mismo halfband = retardo entero 2i+1 (en banda de paso).
        let h = kaiser_halfband(7, 10.06);
        let (mut u, mut d) = (HbUp::new(&h), HbDown::new(&h));
        let x: Vec<f64> = (0..400).map(|n| (n as f64 * 0.05).sin()).collect();
        let y: Vec<f64> = x
            .iter()
            .map(|&v| {
                let (a, b) = u.run(v);
                d.run(a, b)
            })
            .collect();
        for n in 100..400 {
            assert!((y[n] - x[n - 15]).abs() < 1e-4, "n={n} {} {}", y[n], x[n - 15]);
        }
    }
}
