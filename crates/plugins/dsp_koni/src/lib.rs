//! dsp_koni — «Efectos Koni»: crossfeed, espacial, ancho, compresor, reverb, graves y excitador,
//! portados (y corregidos) del plugin KoniEqualizer para SDR# (third_party/KoniEqualizer/Dsp).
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
pub mod reverb;
pub mod spatial;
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
        "Efectos Koni"
    }
    fn description(&self) -> &'static str {
        "Crossfeed bs2b, virtualizador de auriculares, ancho estéreo, compresor con lookahead, Freeverb, realce de graves y excitador sobremuestreado ×8. Portados y corregidos de KoniEqualizer (SDR#)."
    }
    fn modules(&self) -> Vec<DspModuleInfo> {
        vec![crossfeed::info(), spatial::info(), width::info(), compressor::info(), reverb::info(), bass::info(), exciter::info()]
    }
    fn create(&self, module: &str) -> Option<Box<dyn DspEffect>> {
        Some(match module {
            crossfeed::ID => Box::new(crossfeed::Crossfeed::new()),
            spatial::ID => Box::new(spatial::Spatial::new()),
            width::ID => Box::new(width::Width::new()),
            compressor::ID => Box::new(compressor::Compressor::new()),
            reverb::ID => Box::new(reverb::Reverb::new()),
            bass::ID => Box::new(bass::Bass::new()),
            exciter::ID => Box::new(exciter::Exciter::new()),
            _ => return None,
        })
    }
}

kinamp_core::export_plugins!(dsp: plugin());
