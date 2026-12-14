//! Remuestreo síncrono en streaming (rubato `Fft`, razón racional exacta).
//!
//! Se usa solo cuando la salida no acepta la frecuencia de la fuente. El retardo
//! del remuestreador se recorta: la salida queda alineada con la entrada y
//! `finish` emite exactamente round(N_in · fs_out / fs_in) frames.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler, WindowFunction};

/// Bloque de entrada. Con 1 subbloque, la FFT interna es de ~CHUNK frames: corte
/// antialiasing más cerca de Nyquist cuanto mayor (ver `tests::cutoff_and_thdn`).
pub const CHUNK: usize = 8192;

pub struct StreamResampler {
    r: Fft<f64>,
    ch: usize,
    in_rate: u32,
    out_rate: u32,
    inbuf: Vec<f64>,
    outbuf: Vec<f64>,
    trim: usize,
    total_in: u64,
    total_out: u64,
}

impl StreamResampler {
    pub fn new(in_rate: u32, out_rate: u32, channels: usize) -> Result<Self, String> {
        let r = Fft::<f64>::new_custom(
            in_rate as usize,
            out_rate as usize,
            CHUNK,
            1,
            channels,
            WindowFunction::BlackmanHarris2,
            FixedSync::Input,
        )
        .map_err(|e| format!("remuestreador {in_rate}→{out_rate}: {e}"))?;
        let trim = r.output_delay();
        let outbuf = vec![0.0; r.output_frames_max() * channels];
        Ok(StreamResampler { r, ch: channels, in_rate, out_rate, inbuf: Vec::new(), outbuf, trim, total_in: 0, total_out: 0 })
    }

    pub fn rates(&self) -> (u32, u32) {
        (self.in_rate, self.out_rate)
    }

    /// Frecuencia de corte antialiasing en Hz.
    pub fn cutoff_hz(&self) -> f64 {
        self.r.cutoff() as f64 * self.in_rate as f64 / 2.0
    }

    /// Frames de entrada retenidos internamente (para el cálculo de posición).
    pub fn pending_in_frames(&self) -> f64 {
        let out_pending = self.expected_out() as f64 - self.total_out as f64;
        out_pending * self.in_rate as f64 / self.out_rate as f64
    }

    fn expected_out(&self) -> u64 {
        ((self.total_in as u128 * self.out_rate as u128 + self.in_rate as u128 / 2) / self.in_rate as u128) as u64
    }

    fn run_chunk(&mut self, partial: Option<usize>, out: &mut Vec<f64>, limit: u64) {
        let need = self.r.input_frames_next();
        let ch = self.ch;
        let zeros;
        let input: &[f64] = match partial {
            None => &self.inbuf[..need * ch],
            Some(n) => {
                let mut z = vec![0.0; need * ch];
                z[..n * ch].copy_from_slice(&self.inbuf[..n * ch]);
                zeros = z;
                &zeros
            }
        };
        let inp = InterleavedSlice::new(input, ch, need).expect("in");
        let out_frames = self.r.output_frames_max();
        let mut ob = InterleavedSlice::new_mut(&mut self.outbuf[..], ch, out_frames).expect("out");
        let idx = partial.map(|n| Indexing::new().partial_len(n));
        let (_, produced) = self.r.process_into_buffer(&inp, &mut ob, idx.as_ref()).expect("resample");
        let consumed = partial.unwrap_or(need);
        self.inbuf.drain(..consumed * ch);
        let skip = self.trim.min(produced);
        self.trim -= skip;
        let avail = (produced - skip) as u64;
        let take = avail.min(limit.saturating_sub(self.total_out)) as usize;
        out.extend_from_slice(&self.outbuf[skip * ch..(skip + take) * ch]);
        self.total_out += take as u64;
    }

    pub fn process(&mut self, input: &[f64], out: &mut Vec<f64>) {
        self.inbuf.extend_from_slice(input);
        self.total_in += (input.len() / self.ch) as u64;
        while self.inbuf.len() / self.ch >= self.r.input_frames_next() {
            self.run_chunk(None, out, u64::MAX);
        }
    }

    pub fn finish(&mut self, out: &mut Vec<f64>) {
        let expected = self.expected_out();
        let mut guard = 0;
        while self.total_out < expected && guard < 64 {
            let n = (self.inbuf.len() / self.ch).min(self.r.input_frames_next());
            self.run_chunk(Some(n), out, expected);
            guard += 1;
        }
        self.reset();
    }

    pub fn reset(&mut self) {
        self.r.reset();
        self.inbuf.clear();
        self.trim = self.r.output_delay();
        self.total_in = 0;
        self.total_out = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// Corte, longitud exacta y THD+N de un seno de 1 kHz a 44,1→48 kHz.
    #[test]
    fn cutoff_and_thdn() {
        for (a, b) in [(44100u32, 48000u32), (48000, 44100), (96000, 48000), (22050, 48000)] {
            let mut r = StreamResampler::new(a, b, 1).unwrap();
            let n = a as usize * 2;
            let x: Vec<f64> = (0..n).map(|i| (2.0 * PI * 1000.0 * i as f64 / a as f64).sin() * 0.5).collect();
            let mut y = Vec::new();
            for c in x.chunks(1000) {
                r.process(c, &mut y);
            }
            let cut = r.cutoff_hz();
            r.finish(&mut y);
            let expect = (n as u64 * b as u64 + a as u64 / 2) / a as u64;
            assert_eq!(y.len() as u64, expect, "{a}->{b}");
            // Residuo tras restar el seno ideal (misma fase: salida alineada).
            let lo = b as usize / 4;
            let hi = y.len() - b as usize / 4;
            let mut e2 = 0.0;
            let mut s2 = 0.0;
            for i in lo..hi {
                let ideal = (2.0 * PI * 1000.0 * i as f64 / b as f64).sin() * 0.5;
                e2 += (y[i] - ideal).powi(2);
                s2 += ideal * ideal;
            }
            let thdn = 10.0 * (e2 / s2).log10();
            println!("{a}→{b}: corte {cut:.0} Hz, THD+N (residuo vs ideal) = {thdn:.1} dB");
            assert!(thdn < -120.0, "{a}->{b}: {thdn}");
        }
    }
}
