//! Presets de EQ integrados (ganancias en dB por slider clásico 60 Hz…16 kHz, Peak Q=√2).
//! Curvas de partida propias, no calibradas contra ninguna referencia: se pueden
//! ajustar y guardar como preset de usuario.

use kinamp_dsp::{Band, EqParams};

pub const BUILTIN: [(&str, [f64; 10]); 9] = [
    ("Flat", [0.0; 10]),
    ("Bass boost", [6.0, 5.0, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble boost", [0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.5, 3.0, 4.5, 5.5]),
    ("Loudness", [5.0, 3.5, 1.5, 0.0, -1.0, -1.0, 0.0, 1.5, 3.0, 4.0]),
    ("Rock", [4.0, 3.0, 1.0, -1.0, -1.5, -0.5, 1.0, 2.5, 3.5, 4.0]),
    ("Pop", [-1.0, 0.5, 2.0, 3.0, 2.5, 0.5, -0.5, -0.5, 0.0, 0.5]),
    ("Classical", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.5, -2.5, -2.5, -3.5]),
    ("Vocal", [-2.0, -2.0, -1.0, 0.5, 2.5, 3.5, 3.0, 1.5, 0.0, -1.0]),
    ("Small speakers", [-6.0, -3.0, 2.0, 2.0, 1.0, 0.0, 0.0, 1.0, 2.0, 1.0]),
];

/// Aplica un preset de 10 bandas manteniendo fase, longitud y estado ON.
pub fn apply(base: &EqParams, gains: &[f64; 10]) -> EqParams {
    let mut p = base.clone();
    p.bands = kinamp_dsp::eq::CLASSIC_10
        .iter()
        .zip(gains)
        .map(|(&f, &g)| Band::peak(f, g, std::f64::consts::SQRT_2))
        .collect();
    p.preamp_db = 0.0;
    p
}
