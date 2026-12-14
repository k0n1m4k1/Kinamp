//! Plugin externo de ejemplo. Compilar con el MISMO rustc que Kinamp y copiar
//! `ext_tone.dll` / `libext_tone.so` a `<kinamp>/plugins/`.
//!
//! Formato `.tone`: texto "frecuencia_Hz duración_s", p. ej. `440 2.5`.
// En tests `export_plugins!` no exporta (ver kinamp_core::ext) y el plugin queda sin uso.
#![cfg_attr(test, allow(dead_code, unused_imports))]


use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use kinamp_core::{Decoder, InputConfig, InputPlugin, Result, SettingDef, SettingKind, StreamSpec, TrackInfo, err};

const FS: u32 = 48000;

struct Tone {
    /// Amplitud en % (ajuste del plugin).
    amp: AtomicU32,
}

struct ToneDec {
    f: f64,
    amp: f64,
    n: u64,
    pos: u64,
    info: TrackInfo,
}

impl Decoder for ToneDec {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: FS, channels: 2 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let k = (self.n - self.pos).min(4096);
        for i in 0..k {
            let v = self.amp * (2.0 * std::f64::consts::PI * self.f * (self.pos + i) as f64 / FS as f64).sin();
            out.push(v);
            out.push(v);
        }
        self.pos += k;
        Ok(k as usize)
    }
    fn seek(&mut self, s: f64) -> Result<f64> {
        self.pos = ((s * FS as f64) as u64).min(self.n);
        Ok(self.pos as f64 / FS as f64)
    }
}

impl InputPlugin for Tone {
    fn id(&self) -> &'static str {
        "ext_tone"
    }
    fn name(&self) -> &'static str {
        "Generador de tonos (externo)"
    }
    fn description(&self) -> &'static str {
        "Plugin externo de ejemplo cargado desde la carpeta plugins/: ficheros .tone con «Hz segundos»."
    }
    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef {
            key: "amp",
            label: "Amplitud",
            help: "Nivel del seno generado.",
            kind: SettingKind::Int { min: 5, max: 100, step: 5, unit: "%" },
            default: "50".into(),
        }]
    }
    fn configure(&self, key: &str, value: &str) {
        if key == "amp"
            && let Ok(v) = value.parse()
        {
            self.amp.store(v, Ordering::Relaxed);
        }
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["tone"]
    }
    fn open(&self, path: &Path, _: &InputConfig) -> Result<Box<dyn Decoder>> {
        let s = std::fs::read_to_string(path)?;
        let mut it = s.split_whitespace().map(|x| x.parse::<f64>());
        let (Some(Ok(f)), Some(Ok(d))) = (it.next(), it.next()) else { return Err(err!("formato .tone: «Hz segundos»")) };
        let info = TrackInfo { title: Some(format!("Tono {f} Hz")), duration: Some(d), sample_rate: FS, channels: 2, codec: "TONE".into(), ..Default::default() };
        Ok(Box::new(ToneDec { f, amp: self.amp.load(Ordering::Relaxed) as f64 / 100.0, n: (d * FS as f64) as u64, pos: 0, info }))
    }
}

kinamp_core::export_plugins!(inputs: [Arc::new(Tone { amp: AtomicU32::new(50) })], outputs: []);
