//! Cliente del plugin `misc_musicbrainz` (datos y portadas para el editor de etiquetas). El
//! host no se conecta a nada: si el plugin no está activo, el botón «Buscar» no se puede usar.

use std::path::PathBuf;
use std::sync::Arc;

use kinamp_core::MiscPlugin;
use serde::{Deserialize, Serialize};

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

/// Ficha de una pista (orden `track_info`). Vacío = desconocido.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Card {
    #[serde(deserialize_with = "nul")]
    pub recording: String,
    #[serde(deserialize_with = "nul")]
    pub album: String,
    #[serde(deserialize_with = "nul")]
    pub release: String,
    #[serde(deserialize_with = "nul")]
    pub date: String,
    #[serde(deserialize_with = "nul")]
    pub label: String,
    #[serde(deserialize_with = "nul")]
    pub isrc: String,
    pub genres: Vec<String>,
    pub authors: Vec<String>,
    pub producers: Vec<String>,
    /// (servicio, URL).
    pub links: Vec<(String, String)>,
    pub artist_info: CardArtist,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct CardArtist {
    #[serde(deserialize_with = "nul")]
    pub id: String,
    #[serde(deserialize_with = "nul")]
    pub name: String,
    #[serde(deserialize_with = "nul")]
    pub area: String,
    #[serde(deserialize_with = "nul")]
    pub years: String,
    pub genres: Vec<String>,
    pub links: Vec<(String, String)>,
}

/// `null` → cadena vacía.
fn nul<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// Pista por la que se pregunta; también da la clave de la caché en disco.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ask {
    pub isrc: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<f64>,
}

impl Ask {
    /// `<config>/info/<clave>.json` (y `.img` para la portada).
    fn file(&self, ext: &str) -> PathBuf {
        let s = format!("{}\t{}\t{}", self.artist.trim().to_lowercase(), self.title.trim().to_lowercase(), self.album.trim().to_lowercase());
        crate::config::config_dir().join("info").join(format!("{:016x}.{ext}", crate::lyrics::fnv(&s)))
    }
    /// Ficha y portada guardadas de una consulta anterior (sin red).
    pub fn cached(&self) -> (Option<Card>, Option<Vec<u8>>) {
        if self.title.trim().is_empty() {
            return (None, None);
        }
        let Some(c) = std::fs::read(self.file("json")).ok().and_then(|b| serde_json::from_slice(&b).ok()) else { return (None, None) };
        (Some(c), std::fs::read(self.file("img")).ok())
    }
}

/// Consulta la ficha y, si `want_cover`, la portada; lo guarda en disco. `Ok(None)` = MusicBrainz
/// no tiene una coincidencia fiable. Bloqueante (hasta cuatro consultas, una por segundo).
pub fn complete(p: &Arc<dyn MiscPlugin>, q: &Ask, want_cover: bool) -> Result<Option<(Card, Option<Vec<u8>>)>, String> {
    let dur = q.duration.map(|d| format!("{d:.0}")).unwrap_or_default();
    let arg = [&q.isrc, &q.title, &q.artist, &q.album, &dur].map(|s| s.replace(['\t', '\n'], " ")).join("\t");
    let j = p.command("track_info", &arg).map_err(|e| e.0)?;
    if j.is_empty() {
        return Ok(None);
    }
    let c: Card = serde_json::from_str(&j).map_err(|e| e.to_string())?;
    let img = if want_cover && !c.release.is_empty() { cover(p, &c.release).unwrap_or(None) } else { None };
    let f = q.file("json");
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_vec(&c).unwrap_or_default());
    if let Some(b) = &img {
        let _ = std::fs::write(q.file("img"), b);
    }
    Ok(Some((c, img)))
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
    fn card_accepts_nulls() {
        let c: Card = serde_json::from_str(r#"{"recording":"r","label":null,"links":[["youtube","https://y"]],"artist_info":{"name":"A","area":null}}"#).unwrap();
        assert_eq!((c.recording.as_str(), c.label.as_str(), c.artist_info.name.as_str()), ("r", "", "A"));
        assert_eq!(c.links[0].0, "youtube");
        let again: Card = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(again, c);
    }

    #[test]
    fn hits_from_plugin_json() {
        let h: Vec<Hit> = serde_json::from_str(r#"[{"title":"A","release":"r","extra":1}]"#).unwrap();
        assert_eq!(h[0].title, "A");
        assert_eq!(h[0].artist, "");
        assert_eq!(unhex("00abFF"), Some(vec![0, 0xAB, 0xFF]));
        assert_eq!(unhex("0g"), None);
    }
}
