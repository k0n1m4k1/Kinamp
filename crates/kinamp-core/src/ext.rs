//! Plugins externos (carpeta `plugins/` junto al ejecutable) con ABI de Rust.
//!
//! Rust no tiene ABI estable: host y plugin deben compilarse con el MISMO rustc y la
//! MISMA versión y fuentes de `kinamp-core`. `ABI_TAG` lo garantiza: el host rechaza la
//! biblioteca si no coincide (en vez de fallar con un comportamiento indefinido).
//!
//! Un plugin es un `cdylib` que invoca [`export_plugins!`]:
//! ```ignore
//! kinamp_core::export_plugins!(inputs: [Arc::new(MiEntrada)], outputs: []);
//! // Un solo plugin, opcional (p. ej. `None` en el SO que no lo soporta):
//! kinamp_core::export_plugins!(input: mi_crate::plugin());
//! kinamp_core::export_plugins!(output: mi_crate::plugin());
//! kinamp_core::export_plugins!(dsp: mi_crate::plugin()); // Arc<dyn DspPlugin>
//! kinamp_core::export_plugins!(vis: mi_crate::plugin()); // Arc<dyn VisPlugin>
//! kinamp_core::export_plugins!(misc: mi_crate::plugin()); // Arc<dyn MiscPlugin>
//! ```

use std::sync::Arc;

use crate::{DspPlugin, InputPlugin, MiscPlugin, OutputPlugin, VisPlugin};

/// "<versión de kinamp-core>/<huella de sus fuentes>/<rustc -V>".
pub const ABI_TAG: &str = concat!(env!("CARGO_PKG_VERSION"), "/", env!("KINAMP_CORE_HASH"), "/", env!("KINAMP_RUSTC"));

/// Etiqueta terminada en NUL (símbolo `kinamp_abi`, ABI C: legible aunque el resto no cuadre).
pub const ABI_TAG_C: &str = concat!(env!("CARGO_PKG_VERSION"), "/", env!("KINAMP_CORE_HASH"), "/", env!("KINAMP_RUSTC"), "\0");

/// Plugins que exporta una biblioteca.
#[derive(Default)]
pub struct PluginSet {
    pub inputs: Vec<Arc<dyn InputPlugin>>,
    pub outputs: Vec<Arc<dyn OutputPlugin>>,
    pub dsps: Vec<Arc<dyn DspPlugin>>,
    pub vis: Vec<Arc<dyn VisPlugin>>,
    pub misc: Vec<Arc<dyn MiscPlugin>>,
}

/// Firma del símbolo `kinamp_plugins` (ABI Rust; solo se llama si `kinamp_abi` coincide).
pub type PluginsFn = fn() -> PluginSet;

#[macro_export]
macro_rules! export_plugins {
    (inputs: [$($i:expr),* $(,)?], outputs: [$($o:expr),* $(,)?] $(,)?) => {
        $crate::export_plugins!(@set $crate::ext::PluginSet { inputs: vec![$($i),*], outputs: vec![$($o),*], dsps: Vec::new(), vis: Vec::new(), misc: Vec::new() });
    };
    (input: $e:expr $(,)?) => {
        $crate::export_plugins!(@set {
            let p: Option<::std::sync::Arc<dyn $crate::InputPlugin>> = ($e).into();
            $crate::ext::PluginSet { inputs: p.into_iter().collect(), outputs: Vec::new(), dsps: Vec::new(), vis: Vec::new(), misc: Vec::new() }
        });
    };
    (output: $e:expr $(,)?) => {
        $crate::export_plugins!(@set {
            let p: Option<::std::sync::Arc<dyn $crate::OutputPlugin>> = ($e).into();
            $crate::ext::PluginSet { inputs: Vec::new(), outputs: p.into_iter().collect(), dsps: Vec::new(), vis: Vec::new(), misc: Vec::new() }
        });
    };
    (dsp: $e:expr $(,)?) => {
        $crate::export_plugins!(@set {
            let p: ::std::sync::Arc<dyn $crate::DspPlugin> = $e;
            $crate::ext::PluginSet { inputs: Vec::new(), outputs: Vec::new(), dsps: vec![p], vis: Vec::new(), misc: Vec::new() }
        });
    };
    (misc: $e:expr $(,)?) => {
        $crate::export_plugins!(@set {
            let p: ::std::sync::Arc<dyn $crate::MiscPlugin> = $e;
            $crate::ext::PluginSet { inputs: Vec::new(), outputs: Vec::new(), dsps: Vec::new(), vis: Vec::new(), misc: vec![p] }
        });
    };
    (vis: $e:expr $(,)?) => {
        $crate::export_plugins!(@set {
            let p: Option<::std::sync::Arc<dyn $crate::VisPlugin>> = ($e).into();
            $crate::ext::PluginSet { inputs: Vec::new(), outputs: Vec::new(), dsps: Vec::new(), vis: p.into_iter().collect(), misc: Vec::new() }
        });
    };
    // Sin exportar en el binario de tests del propio plugin: ahí puede enlazarse con
    // otros plugins como rlib (dev-dependencies) y los símbolos `no_mangle` chocarían.
    (@set $set:expr) => {
        #[cfg(not(test))]
        #[unsafe(no_mangle)]
        pub extern "C" fn kinamp_abi() -> *const ::std::ffi::c_char {
            $crate::ext::ABI_TAG_C.as_ptr() as *const ::std::ffi::c_char
        }
        #[cfg(not(test))]
        #[unsafe(no_mangle)]
        pub fn kinamp_plugins() -> $crate::ext::PluginSet {

            $set
        }
    };
}

