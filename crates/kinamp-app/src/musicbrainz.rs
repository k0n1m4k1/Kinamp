//! Cliente del plugin `misc_musicbrainz` (datos y portadas para el editor de etiquetas). El
//! host no se conecta a nada: si el plugin no está activo, el botón «Buscar» no se puede usar.

use std::sync::Arc;

use kinamp_core::MiscPlugin;
use serde::Deserialize;

pub const PLUGIN: &str = "misc_musicbrainz";

/// Una coincidencia: una grabación en un lanzamiento concreto.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Hit {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub year: String,
    /// «n» o «n/total».
    pub track: String,
    pub disc: String,
    /// Identificador del lanzamiento (portada en Cover Art Archive).
    pub release: String,
    /// Detalle para la lista: país, formato, tipo.
    pub detail: String,
}

/// Busca grabaciones (bloqueante: llamar desde un hilo).
pub fn search(p: &Arc<dyn MiscPlugin>, title: &str, artist: &str, album: &str) -> Result<Vec<Hit>, String> {
    let arg = [title, artist, album].map(|s| s.replace(['\t', '\n'], " ")).join("\t");
    let j = p.command("tag_search", &arg).map_err(|e| e.0)?;
    serde_json::from_str(&j).map_err(|e| e.to_string())
}

/// Portada frontal del lanzamiento. `Ok(None)` = no tiene.
pub fn cover(p: &Arc<dyn MiscPlugin>, release: &str) -> Result<Option<Vec<u8>>, String> {
    let h = p.command("tag_cover", release).map_err(|e| e.0)?;
    if h.is_empty() {
        return Ok(None);
    }
    Ok(unhex(&h))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return None;
    }
    let v = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    b.chunks(2).map(|p| Some(v(p[0])? << 4 | v(p[1])?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_from_plugin_json() {
        let h: Vec<Hit> = serde_json::from_str(r#"[{"title":"A","release":"r","extra":1}]"#).unwrap();
        assert_eq!(h[0].title, "A");
        assert_eq!(h[0].artist, "");
        assert_eq!(unhex("00abFF"), Some(vec![0, 0xAB, 0xFF]));
        assert_eq!(unhex("0g"), None);
    }
}
