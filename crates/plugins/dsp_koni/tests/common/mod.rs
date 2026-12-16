#![allow(dead_code)]
//! Utilidades de test: instanciar módulos, generar señales, medir amplitud a una frecuencia.

use std::f64::consts::PI;

use kinamp_core::DspEffect;

pub const MODULES: [&str; 8] = ["crossfeed", "width", "leveler", "compressor", "reverb", "bass", "exciter", "media"];

/// Ajustes que dejan cada módulo en "cantidad 0".
pub fn zero_params(id: &str) -> &'static [(&'static str, &'static str)] {
    match id {
        "crossfeed" | "reverb" => &[("mix", "0")],
        "width" | "bass" | "exciter" => &[("amount", "0")],
        "leveler" => &[("strength", "0")],
        // Sin cantidad: siempre filtra y retrasa.
        "media" => &[("age", "0"), ("noise", "0"), ("wow", "0"), ("drive", "0")],
        "compressor" => &[("ratio", "1"), ("auto_makeup", "true")],
        _ => unreachable!(),
    }
}

/// Ajustes "activos" (efecto claramente presente) para cada módulo.
pub fn active_params(id: &str) -> &'static [(&'static str, &'static str)] {
    match id {
        "crossfeed" => &[("level", "9"), ("fc", "900"), ("mix", "1")],
        "width" => &[("amount", "0.8")],
        "leveler" => &[("target", "-14"), ("speed", "2"), ("strength", "1")],
        "compressor" => &[("threshold", "-30"), ("ratio", "6"), ("lookahead", "3")],
        "reverb" => &[("size", "0.8"), ("mix", "0.5")],
        "bass" => &[("fc", "120"), ("amount", "1")],
        "exciter" => &[("fx", "3000"), ("amount", "1")],
        "media" => &[("type", "Vinilo"), ("age", "0.6"), ("noise", "0.6"), ("wow", "0.6")],
        _ => unreachable!(),
    }
}

pub fn make(id: &str, fs: u32, ch: usize, params: &[(&str, &str)]) -> Box<dyn DspEffect> {
    let mut e = dsp_koni::plugin().create(id).expect("módulo");
    for (k, v) in params {
        e.set(k, v);
    }
    e.prepare(fs, ch);
    e
}

pub fn run(e: &mut dyn DspEffect, input: &[f64], ch: usize, block: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(input.len());
    for c in input.chunks(block * ch) {
        e.process(c, &mut out);
    }
    out
}

/// Ruido uniforme determinista en ±amp (xorshift64).
pub fn noise(n: usize, amp: f64, seed: u64) -> Vec<f64> {
    let mut s = seed.max(1);
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            ((s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) * amp
        })
        .collect()
}

/// Entrelaza: cada canal c = Σ (amp, f, fase_c) senos.
pub fn tones(fs: f64, frames: usize, ch: usize, comps: &[(f64, f64)], phase_per_ch: f64) -> Vec<f64> {
    let mut v = vec![0.0; frames * ch];
    for n in 0..frames {
        let t = n as f64 / fs;
        for c in 0..ch {
            v[n * ch + c] = comps.iter().map(|&(a, f)| a * (2.0 * PI * f * t + phase_per_ch * c as f64).sin()).sum();
        }
    }
    v
}

pub fn channel(x: &[f64], ch: usize, c: usize) -> Vec<f64> {
    x.iter().skip(c).step_by(ch).copied().collect()
}

/// Amplitud de pico del componente a `f` (DFT con ventana de Hann).
pub fn amp_at(y: &[f64], fs: f64, f: f64) -> f64 {
    let n = y.len();
    let (mut re, mut im, mut ws) = (0.0, 0.0, 0.0);
    for (i, &v) in y.iter().enumerate() {
        let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos();
        let ph = 2.0 * PI * f * i as f64 / fs;
        re += w * v * ph.cos();
        im -= w * v * ph.sin();
        ws += w;
    }
    2.0 * (re * re + im * im).sqrt() / ws
}

pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-300).log10()
}

pub fn max_step(y: &[f64], ch: usize) -> f64 {
    (ch..y.len()).map(|i| (y[i] - y[i - ch]).abs()).fold(0.0, f64::max)
}
