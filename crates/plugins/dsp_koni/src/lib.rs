//! dsp_koni — «Efectos de sonido»: crossfeed, ancho, nivelador, compresor, reverb, graves, excitador y
//! soporte (casete, vinilo, cinta). La placa de la reverb y el soporte vienen de KoniSynth; el
//! crossfeed, el ancho, el compresor, los graves y el excitador, del plugin KoniEqualizer para
//! SDR#, corregidos (third_party/KoniEqualizer/Dsp).
//!
//! Comunes a todos los módulos: audio f64, sesgo anti-denormal de 1e-20 en cada IIR/comb
//! (`util::DENORM`), memoria reservada solo en `prepare`, todo parámetro en rampa de 20 ms (o
//! recalculando coeficientes por muestra durante la rampa), coeficientes en función de fs real,
//! cantidad 0 = salida bit a bit igual a la entrada (retrasada `latency_frames` si las hay).

use std::sync::Arc;

use kinamp_core::{DspEffect, DspModuleInfo, DspPlugin};

pub mod bass;
pub mod compressor;
pub mod crossfeed;
pub mod exciter;
pub mod leveler;
pub mod media;
mod plate;
pub mod reverb;
pub mod util;
pub mod width;

pub struct KoniDsp;

pub fn plugin() -> Arc<dyn DspPlugin> {
    Arc::new(KoniDsp)
}

impl DspPlugin for KoniDsp {
    fn id(&self) -> &'static str {
        "dsp_koni"
    }
    fn name(&self) -> &'static str {
        "Efectos de sonido"
    }
    fn description(&self) -> &'static str {
        "Crossfeed para auriculares, ancho estéreo, compresor, reverberación de placa y de salas, realce de graves, excitador y sonido de casete, vinilo y cinta."
    }
    fn modules(&self) -> Vec<DspModuleInfo> {
        vec![crossfeed::info(), width::info(), leveler::info(), compressor::info(), reverb::info(), bass::info(), exciter::info(), media::info()]
    }
    fn create(&self, module: &str) -> Option<Box<dyn DspEffect>> {
        Some(match module {
            crossfeed::ID => Box::new(crossfeed::Crossfeed::new()),
            width::ID => Box::new(width::Width::new()),
            leveler::ID => Box::new(leveler::Leveler::new()),
            compressor::ID => Box::new(compressor::Compressor::new()),
            reverb::ID => Box::new(reverb::Reverb::new()),
            bass::ID => Box::new(bass::Bass::new()),
            exciter::ID => Box::new(exciter::Exciter::new()),
            media::ID => Box::new(media::Media::new()),
            _ => return None,
        })
    }
}

kinamp_core::export_plugins!(dsp: plugin());
