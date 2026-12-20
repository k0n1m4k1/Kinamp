//! Salida nula: descarta el audio a ritmo de tiempo real (pruebas, benchmarks)
//! o tan rápido como se escriba (`realtime = false`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use kinamp_core::{OutputPlugin, OutputRequest, OutputSink, Result, SampleFormat, StreamSpec};

pub struct NullOutput {
    pub realtime: bool,
}

pub fn plugin() -> Arc<dyn OutputPlugin> {
    Arc::new(NullOutput { realtime: true })
}

impl OutputPlugin for NullOutput {
    fn id(&self) -> &'static str {
        "out_null"
    }
    fn name(&self) -> &'static str {
        "Sin sonido (pruebas)"
    }
    fn description(&self) -> &'static str {
        "Descarta el audio a ritmo de tiempo real (pruebas y medidas)."
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        Ok(Box::new(NullSink { spec: req.preferred, realtime: self.realtime, start: None, frames: 0 }))
    }
}

struct NullSink {
    spec: StreamSpec,
    realtime: bool,
    start: Option<Instant>,
    frames: u64,
}

impl NullSink {
    fn played(&self) -> u64 {
        match self.start {
            Some(t) => (t.elapsed().as_secs_f64() * self.spec.sample_rate as f64) as u64,
            None => 0,
        }
    }
}

impl OutputSink for NullSink {
    fn spec(&self) -> StreamSpec {
        self.spec
    }
    fn format(&self) -> SampleFormat {
        SampleFormat::F32
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        self.start.get_or_insert_with(Instant::now);
        self.frames += (x.len() / self.spec.channels as usize) as u64;
        if self.realtime {
            // Mantener ≤ 200 ms por delante del reloj.
            let ahead = self.frames.saturating_sub(self.played()) as f64 / self.spec.sample_rate as f64;
            if ahead > 0.2 {
                std::thread::sleep(Duration::from_secs_f64(ahead - 0.2));
            }
        }
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        if self.realtime { self.frames.saturating_sub(self.played()) as usize } else { 0 }
    }
    fn set_paused(&mut self, _p: bool) {}
    fn flush(&mut self) {
        self.start = None;
        self.frames = 0;
    }
    fn drain(&mut self) {}
}

kinamp_core::export_plugins!(output: plugin());
