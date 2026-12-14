//! DSP de Kinamp: EQ paramétrico FIR por FFT, remuestreo, dither y analizador.
//! Todo el procesado de señal es `f64`.

pub mod analyzer;
pub mod bpm;
pub mod loudness;
pub mod conv;
pub mod dither;
pub mod eq;
pub mod iso226;
pub mod resample;

pub use conv::FftEq;
pub use eq::{Band, BandType, EqParams, Phase};
pub use resample::StreamResampler;
