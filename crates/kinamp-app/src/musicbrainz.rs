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
    pub recording: String,
    /// De qué servicio sale (al juntar varios).
    pub source: String,
    /// Segundos (0 = desconocida).
    pub length: f64,
    /// Dirección en otro servicio (Spotify, SoundCloud): su portada se pide allí.
    pub url: String,
    pub genre: String,
    pub composer: String,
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

/// Discos con todas sus pistas (orden `album_find`), los que más se acercan a `n` canciones.
/// Bloqueante (hasta cuatro consultas, una por segundo).
pub fn albums(p: &Arc<dyn MiscPlugin>, album: &str, artist: &str, n: usize) -> Result<Vec<crate::album::Disc>, String> {
    let arg = format!("{}\t{}\t{n}", album.replace(['\t', '\n'], " "), artist.replace(['\t', '\n'], " "));
    let j = p.command("album_find", &arg).map_err(|e| e.0)?;
    let v: Vec<crate::album::Disc> = serde_json::from_str(&j).map_err(|e| e.to_string())?;
    Ok(v.into_iter().map(|d| crate::album::Disc { source: "MusicBrainz".into(), ..d }).collect())
}

/// Ficha de una pista (orden `track_info`). Vacío = desconocido.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Card {
    /// Título y artista según el servicio: para ficheros sin etiquetas.
    #[serde(deserialize_with = "nul")]
    pub title: String,
    #[serde(deserialize_with = "nul")]
    pub artist: String,
    /// De dónde sale cada dato (campo → servicio). Sin entrada = MusicBrainz.
    pub from: std::collections::BTreeMap<String, String>,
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

impl Card {
    pub fn source(&self, field: &str) -> &str {
        self.from.get(field).map_or("MusicBrainz", String::as_str)
    }

    /// Ficha de una pista de `service` (Spotify, SoundCloud).
    pub fn of(i: &kinamp_core::TrackInfo, service: &str, url: &str) -> Card {
        let s = |v: &Option<String>| v.clone().unwrap_or_default();
        Card {
            title: s(&i.title),
            artist: s(&i.artist),
            album: s(&i.album),
            date: s(&i.date),
            label: s(&i.label),
            isrc: s(&i.isrc),
            genres: i.genre.iter().cloned().collect(),
            links: vec![(service.to_lowercase(), url.to_string())],
            from: ["album", "date", "label", "isrc", "genres"].map(|k| (k.to_string(), service.to_string())).into(),
            ..Default::default()
        }
    }

    /// Completa lo que falte con `o` (una consulta anterior a otro servicio).
    pub fn fill(&mut self, o: &Card) {
        let from = &mut self.from;
        let mut f = |k: &str, a: &mut String, b: &String| {
            if a.is_empty() && !b.is_empty() {
                a.clone_from(b);
                match o.from.get(k) {
                    Some(s) => from.insert(k.into(), s.clone()),
                    None => from.remove(k),
                };
            }
        };
        f("title", &mut self.title, &o.title);
        f("artist", &mut self.artist, &o.artist);
        f("album", &mut self.album, &o.album);
        f("date", &mut self.date, &o.date);
        f("label", &mut self.label, &o.label);
        f("isrc", &mut self.isrc, &o.isrc);
        if self.recording.is_empty() {
            self.recording.clone_from(&o.recording);
            self.release.clone_from(&o.release);
        }
        if self.genres.is_empty() && !o.genres.is_empty() {
            self.genres.clone_from(&o.genres);
            match o.from.get("genres") {
                Some(s) => self.from.insert("genres".into(), s.clone()),
                None => self.from.remove("genres"),
            };
        }
        if self.authors.is_empty() {
            self.authors.clone_from(&o.authors);
        }
        if self.producers.is_empty() {
            self.producers.clone_from(&o.producers);
        }
        if self.artist_info.name.is_empty() {
            self.artist_info = o.artist_info.clone();
        }
        for l in &o.links {
            if !self.links.iter().any(|x| x.0 == l.0) {
                self.links.push(l.clone());
            }
        }
    }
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
    /// La misma canción: misma ficha guardada.
    pub fn same(&self, o: &Ask) -> bool {
        self.file("") == o.file("")
    }
    pub fn has_img(&self) -> bool {
        self.file("img").is_file()
    }
    /// ¿Ya se pidió sola a `service` hace poco? (Aunque no la tuviera: no se insiste.)
    pub fn tried(&self, service: &str) -> bool {
        let f = self.file("auto");
        let age = std::fs::metadata(&f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        age.is_some_and(|a| a.as_secs() < crate::lyrics::RETRY_DAYS * 86400) && std::fs::read_to_string(f).is_ok_and(|s| s == service)
    }
    pub fn mark_tried(&self, service: &str) {
        let f = self.file("auto");
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, service);
    }
    /// Guarda la ficha y, si hay, su portada.
    pub fn save(&self, c: &Card, img: Option<&[u8]>) {
        let f = self.file("json");
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, serde_json::to_vec(c).unwrap_or_default());
        if let Some(b) = img {
            let _ = std::fs::write(self.file("img"), b);
        }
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

/// Tope de las portadas pedidas solas (horas de radio): pasado, fuera las más antiguas.
const AUTO_MAX: u64 = 200 << 20;

/// Aplica [`AUTO_MAX`]. Las que pidió el usuario no cuentan ni se tocan.
pub fn prune_auto() {
    let Ok(dir) = std::fs::read_dir(crate::config::config_dir().join("info")) else { return };
    let mut v: Vec<(std::time::SystemTime, u64, PathBuf)> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "auto"))
        .filter_map(|p| {
            let p = p.with_extension("img");
            let m = std::fs::metadata(&p).ok()?;
            Some((m.modified().ok()?, m.len(), p))
        })
        .collect();
    let mut total: u64 = v.iter().map(|x| x.1).sum();
    if total <= AUTO_MAX {
        return;
    }
    v.sort();
    for (_, n, p) in v {
        if total <= AUTO_MAX / 4 * 3 {
            break;
        }
        if std::fs::remove_file(p).is_ok() {
            total -= n;
        }
    }
}

/// Ficha y portada; `None` = sin coincidencia fiable.
pub type Completed = Result<Option<(Card, Option<Vec<u8>>)>, String>;

/// Consulta la ficha y, si `want_cover`, la portada; lo guarda en disco. `Ok(None)` = MusicBrainz
/// no tiene una coincidencia fiable. Bloqueante (hasta cuatro consultas, una por segundo).
pub fn complete(p: &Arc<dyn MiscPlugin>, q: &Ask, want_cover: bool) -> Completed {
    let dur = q.duration.map(|d| format!("{d:.0}")).unwrap_or_default();
    let arg = [&q.isrc, &q.title, &q.artist, &q.album, &dur].map(|s| s.replace(['\t', '\n'], " ")).join("\t");
    let j = p.command("track_info", &arg).map_err(|e| e.0)?;
    keep(p, q, &j, want_cover)
}

/// Ficha de una coincidencia elegida ([`search`]). Bloqueante.
pub fn complete_hit(p: &Arc<dyn MiscPlugin>, q: &Ask, recording: &str, release: &str, want_cover: bool) -> Completed {
    let j = p.command("track_card", &format!("{recording}\t{release}")).map_err(|e| e.0)?;
    keep(p, q, &j, want_cover)
}

/// Lee la ficha, pide la portada y guarda las dos.
fn keep(p: &Arc<dyn MiscPlugin>, q: &Ask, j: &str, want_cover: bool) -> Completed {
    if j.is_empty() {
        return Ok(None);
    }
    let mut c: Card = serde_json::from_str(j).map_err(|e| e.to_string())?;
    if let Some(old) = q.cached().0 {
        c.fill(&old);
    }
    let img = if want_cover && !c.release.is_empty() { cover(p, &c.release).unwrap_or(None) } else { None };
    q.save(&c, img.as_deref());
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
    fn cards_from_two_services() {
        let i = kinamp_core::TrackInfo { title: Some("T".into()), artist: Some("A".into()), label: Some("L".into()), ..Default::default() };
        let mut c = Card::of(&i, "Spotify", "spotify:track:x");
        c.fill(&Card { label: "otro".into(), date: "1999".into(), authors: vec!["B".into()], links: vec![("youtube".into(), "y".into())], ..Default::default() });
        assert_eq!((c.label.as_str(), c.source("label")), ("L", "Spotify"));
        assert_eq!((c.date.as_str(), c.source("date")), ("1999", "MusicBrainz"));
        assert_eq!((c.authors.len(), c.links.len()), (1, 2));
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
