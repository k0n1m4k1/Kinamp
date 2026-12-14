//! Estimación de tempo (BPM).
//!
//! 1. Envolvente de onsets: flujo espectral logarítmico (FFT 1024, Hann, salto
//!    fs/172 ≈ 5,8 ms) en 3 bandas (<250, 250–2000, >2000 Hz), cada una con media
//!    móvil de 0,5 s restada, rectificada y normalizada por su media; suma suavizada
//!    (gaussiana σ = 1,5 frames).
//! 2. Autocorrelación de la envolvente.
//! 3. Puntuación por "peine" de 4 armónicos del periodo de pulso (1, ½, ⅓, ¼),
//!    evaluada con interpolación lineal de lag en una rejilla de 0,02 BPM entre
//!    60 y 200, con prior log-normal centrado en 120 BPM (σ = 1 octava).
//! 4. Refinado del periodo sin prior con hasta 16 múltiplos (±1,5 %, 0,002 BPM)
//!    y ajuste parabólico; entre candidatos 3:2 gana el de mayor autocorrelación
//!    media en sus múltiplos (las octavas ×2 las decide el prior).
//!
//! Ambigüedad de octava: 87 ↔ 174 (half/double time) puntúan casi igual; el prior
//! decide. Coste: O(N·L) con N ≈ 172·segundos y L ≈ 800 lags (≈ 1 ms por s de audio).

use realfft::RealFftPlanner;

pub const ENV_RATE: f64 = 172.0;
const N_FFT: usize = 1024;
const BPM_MIN: f64 = 60.0;
const BPM_MAX: f64 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tempo {
    pub bpm: f64,
    /// Contraste del pico (puntuación máxima / media de la rejilla − 1); < 0,3 ≈ poco fiable.
    pub confidence: f64,
}

/// Envolvente de onsets de `x` (mono). Devuelve (envolvente, frecuencia de la envolvente en Hz).
pub fn onset_envelope(x: &[f32], fs: f64) -> (Vec<f64>, f64) {
    let hop = (fs / ENV_RATE).round().max(1.0) as usize;
    let env_rate = fs / hop as f64;
    if x.len() < N_FFT + hop {
        return (Vec::new(), env_rate);
    }
    let fft = RealFftPlanner::<f64>::new().plan_fft_forward(N_FFT);
    let win: Vec<f64> = (0..N_FFT).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N_FFT as f64).cos()).collect();
    let mut buf = vec![0.0; N_FFT];
    let mut spec = fft.make_output_vec();
    let bins = N_FFT / 2 + 1;
    // Bandas (Hz): graves (bombo), medios, agudos (hi-hat). Cada banda se procesa y
    // normaliza por separado: así un hi-hat de banda ancha no domina al bombo.
    let edges = [0.0, 250.0, 2000.0, fs / 2.0 + 1.0];
    let band_of: Vec<usize> = (0..bins).map(|k| {
        let f = k as f64 * fs / N_FFT as f64;
        (0..3).find(|&b| f >= edges[b] && f < edges[b + 1]).unwrap_or(2)
    }).collect();
    let mut prev = vec![0.0; bins];
    let mut cur = vec![0.0; bins];
    let mut bands: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut pos = 0;
    while pos + N_FFT <= x.len() {
        for i in 0..N_FFT {
            buf[i] = x[pos + i] as f64 * win[i];
        }
        fft.process(&mut buf, &mut spec).ok();
        let mut flux = [0.0; 3];
        for k in 1..bins {
            cur[k] = (1.0 + 100.0 * spec[k].norm()).ln();
            flux[band_of[k]] += (cur[k] - prev[k]).max(0.0);
        }
        std::mem::swap(&mut prev, &mut cur);
        for b in 0..3 {
            bands[b].push(if pos == 0 { 0.0 } else { flux[b] });
        }
        pos += hop;
    }
    let len = bands[0].len();
    let w = (0.5 * env_rate).round() as usize;
    let mut out = vec![0.0; len];
    for env in &bands {
        // Media móvil de 0,5 s restada (quita la componente lenta) y rectificada.
        let mut acc = 0.0;
        let mut od = vec![0.0; len];
        for i in 0..len {
            acc += env[i];
            if i >= w {
                acc -= env[i - w];
            }
            let n = (i + 1).min(w) as f64;
            od[i] = (env[i] - acc / n).max(0.0);
        }
        let mean = od.iter().sum::<f64>() / len.max(1) as f64;
        if mean > 1e-12 {
            for (o, v) in out.iter_mut().zip(&od) {
                *o += v / mean;
            }
        }
    }
    // Suavizado gaussiano (σ = 1,5 frames ≈ 9 ms): los picos de onset miden ~1 frame y
    // un periodo no entero (128 BPM = 80,75 frames) los desalinea en la autocorrelación.
    let g: Vec<f64> = (-4i32..=4).map(|k| (-0.5 * (k as f64 / 1.5).powi(2)).exp()).collect();
    let gs: f64 = g.iter().sum();
    let sm: Vec<f64> = (0..out.len())
        .map(|i| g.iter().enumerate().map(|(j, w)| w * out[(i as i64 + j as i64 - 4).clamp(0, out.len() as i64 - 1) as usize]).sum::<f64>() / gs)
        .collect();
    (sm, env_rate)
}

fn autocorr(e: &[f64], max_lag: usize) -> Vec<f64> {
    let n = e.len();
    (0..=max_lag.min(n.saturating_sub(1)))
        .map(|l| e[..n - l].iter().zip(&e[l..]).map(|(a, b)| a * b).sum::<f64>() / (n - l) as f64)
        .collect()
}

fn ac_at(ac: &[f64], lag: f64) -> f64 {
    let i = lag.floor() as usize;
    if i + 1 >= ac.len() {
        return 0.0;
    }
    let f = lag - i as f64;
    ac[i] * (1.0 - f) + ac[i + 1] * f
}

/// Refinado sin prior: hasta 16 múltiplos del periodo (los lags largos dan la
/// resolución fina) en ±1,5 % alrededor de `c`, rejilla de 0,002 BPM y ajuste
/// parabólico. Devuelve (BPM, autocorrelación media en los múltiplos).
fn refine(env: &[f64], rate: f64, c: f64) -> (f64, f64) {
    let lag0 = 60.0 * rate / c;
    let kmax = ((env.len() as f64 * 0.6) / lag0).floor().clamp(4.0, 16.0) as usize;
    let ac = autocorr(env, (lag0 * 1.02 * kmax as f64).ceil() as usize + 2);
    let score = |bpm: f64| {
        let lag = 60.0 * rate / bpm;
        (1..=kmax).map(|k| ac_at(&ac, lag * k as f64)).sum::<f64>() / kmax as f64
    };
    let (lo, st) = (c * 0.985, 0.002);
    let m = ((c * 0.03) / st) as usize;
    let f: Vec<f64> = (0..=m).map(|i| score(lo + i as f64 * st)).collect();
    let fi = f.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|x| x.0).unwrap_or(0);
    let mut bpm = lo + fi as f64 * st;
    if fi > 0 && fi < m {
        let (a, b, c) = (f[fi - 1], f[fi], f[fi + 1]);
        let d = a - 2.0 * b + c;
        if d < 0.0 {
            bpm += 0.5 * (a - c) / d * st;
        }
    }
    (bpm, f[fi])
}

/// Tempo de un fragmento mono. `None` si es demasiado corto (< 6 s) o sin pulso.
pub fn estimate(x: &[f32], fs: f64) -> Option<Tempo> {
    let (env, rate) = onset_envelope(x, fs);
    if (env.len() as f64) < 6.0 * rate {
        return None;
    }
    let max_lag = (60.0 * rate / BPM_MIN * 4.0).ceil() as usize + 2;
    let ac = autocorr(&env, max_lag);
    if ac[0] <= 1e-12 {
        return None;
    }
    let score = |bpm: f64| {
        let lag = 60.0 * rate / bpm;
        let comb: f64 = (1..=4).map(|k| ac_at(&ac, lag * k as f64) / k as f64).sum();
        let prior = (-0.5 * (bpm / 120.0).log2().powi(2)).exp();
        comb * (0.5 + 0.5 * prior)
    };
    let step = 0.02;
    let n = ((BPM_MAX - BPM_MIN) / step) as usize;
    let s: Vec<f64> = (0..=n).map(|i| score(BPM_MIN + i as f64 * step)).collect();
    let (bi, &best) = s.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    if best <= 0.0 || mean <= 0.0 {
        return None;
    }
    let coarse = BPM_MIN + bi as f64 * step;
    // Candidatos relacionados 3:2 (error típico con corcheas marcadas): gana el que
    // tiene mayor autocorrelación media en sus múltiplos. Octavas (×2): decide el prior.
    let mut best_c: Option<(f64, f64)> = None;
    for c in [coarse, coarse * 1.5, coarse / 1.5] {
        if !(BPM_MIN..=BPM_MAX).contains(&c) {
            continue;
        }
        let r = refine(&env, rate, c);
        if best_c.is_none_or(|(_, m)| r.1 > m * 1.02) {
            best_c = Some(r);
        }
    }
    let (bpm, _) = best_c?;
    Some(Tempo { bpm, confidence: best / mean - 1.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pista sintética: bombo (60 Hz, 120 ms) en cada pulso, hi-hat (ruido, 30 ms)
    /// en corcheas, ruido de fondo −40 dBFS.
    fn track(bpm: f64, secs: f64, fs: f64) -> Vec<f32> {
        let n = (secs * fs) as usize;
        let mut x = vec![0f32; n];
        let mut seed = 0x1234_5678u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let beat = 60.0 / bpm * fs;
        let mut b = 0.0;
        let mut k = 0;
        while (b as usize) < n {
            let s = b as usize;
            if k % 2 == 0 {
                for i in 0..((0.12 * fs) as usize).min(n - s) {
                    let t = i as f64 / fs;
                    x[s + i] += (0.8 * (-t / 0.04).exp() * (2.0 * std::f64::consts::PI * 60.0 * t).sin()) as f32;
                }
            }
            for i in 0..((0.03 * fs) as usize).min(n - s) {
                let t = i as f64 / fs;
                x[s + i] += (0.25 * (-t / 0.008).exp()) as f32 * rnd();
            }
            b += beat / 2.0;
            k += 1;
        }
        for v in x.iter_mut() {
            *v += 0.01 * rnd();
        }
        x
    }

    #[test]
    fn synthetic_tempos() {
        let fs = 44100.0;
        for &bpm in &[90.0, 120.5, 128.0, 140.0, 174.0] {
            let t = estimate(&track(bpm, 30.0, fs), fs).expect("tempo");
            println!("real {bpm:6.2} → {:7.3} BPM (confianza {:.2})", t.bpm, t.confidence);
            // 174 puede leerse como 87 (half-time): ambigüedad de octava aceptada.
            let ok = (t.bpm - bpm).abs() < 0.1 || (bpm > 160.0 && (t.bpm * 2.0 - bpm).abs() < 0.2);
            assert!(ok, "real {bpm} estimado {}", t.bpm);
        }
    }

    #[test]
    fn silence_and_short() {
        assert!(estimate(&vec![0.0; 44100 * 10], 44100.0).is_none());
        assert!(estimate(&track(120.0, 3.0, 44100.0), 44100.0).is_none());
    }
}
