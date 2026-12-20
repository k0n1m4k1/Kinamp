//! Piezas compartidas por la GUI (`kinamp`) y el CLI (`kinamp-cli`).

pub mod album;
pub mod apple;
pub mod autoeq;
pub mod clip;
pub mod config;

pub mod defskin;
pub mod diag;

pub mod extplug;
pub mod gfx;
mod lazyfont;
pub mod i18n;
pub mod icon;
pub mod instance;
pub mod library;
pub mod loudness;
pub mod lyrics;
pub mod musicbrainz;
pub mod net;
pub mod playlist;
pub mod presets;
pub mod shape;
pub mod sysreg;
pub mod tempo;
pub mod ui;

use kinamp_core::PluginRegistry;

/// Rasgos de CPU que exige graviola (TLS de rustls sin compilador C), como en `in_http` y
/// `misc_audd`: sin ellos no hay HTTPS (x86_64 ≈ 2014+ con AVX2/ADX/BMI2, o aarch64).
pub fn cpu_ok_for_tls() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("aes")
            && is_x86_feature_detected!("ssse3")
            && is_x86_feature_detected!("avx")
            && is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("adx")
            && is_x86_feature_detected!("bmi2")
            && is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(target_arch = "aarch64")]
    {
        std::arch::is_aarch64_feature_detected!("aes") && std::arch::is_aarch64_feature_detected!("sha2") && std::arch::is_aarch64_feature_detected!("pmull")
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        false
    }
}

/// Registro vacío: todos los plugins son bibliotecas de `plugins/` (ver [`add_external`]).
/// Sin ninguna salida, el motor informa «salida no registrada» al reproducir.
pub fn registry() -> PluginRegistry {
    PluginRegistry::default()
}

/// Pasa a `out_disk` (si está) el formato y la carpeta de la configuración.
pub fn configure_disk(r: &PluginRegistry, cfg: &config::Config) {
    if let Some(p) = r.outputs.iter().find(|p| p.id() == "out_disk") {
        p.configure("format", cfg.disk_format.label());
        p.configure("dir", &cfg.disk_dir.to_string_lossy());
    }
}

/// Añade al registro los plugins externos de `<exe>/plugins` (caché de metadatos en
/// el directorio de configuración). Devuelve los avisos.
pub fn add_external(r: &mut PluginRegistry) -> Vec<String> {
    let Some(dir) = extplug::plugin_dir().filter(|d| d.is_dir()) else { return Vec::new() };
    let known: Vec<&str> = r.inputs.iter().map(|p| p.id()).chain(r.outputs.iter().map(|p| p.id())).collect();
    let sc = extplug::scan(&dir, &config::config_dir().join("plugins.toml"), &known);
    for p in sc.set.inputs {
        r.add_input(p);
    }
    for p in sc.set.dsps {
        r.add_dsp(p);
    }
    for p in sc.set.vis {
        r.add_vis(p);
    }
    for p in sc.set.misc {
        r.add_misc(p);
    }
    for p in sc.set.outputs {
        r.add_output(p);

    }
    // `out_null` al final de la lista (orden anterior a la extracción).

    r.outputs.sort_by_key(|p| p.id() == "out_null");
    sc.errors
}

/// Carpeta de música del usuario (sin dependencias: variables de entorno estándar).
pub fn dirs_music() -> std::path::PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let m = home.join("Music");
    if m.is_dir() { m } else { home }
}
