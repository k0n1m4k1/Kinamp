//! Plugin misceláneo: datos de etiquetas en MusicBrainz y portadas en Cover Art Archive, para el
//! editor de etiquetas del host. Viene desactivado; activo, no hace nada hasta que el usuario
//! pulsa «Buscar en MusicBrainz» (se envían título, artista y álbum) o elige una coincidencia
//! (se pide su portada). Servicios abiertos, sin clave ni cuenta.
//!
//! Órdenes (`MiscPlugin::command`, bloqueantes: el host las llama desde un hilo aparte):
//! - `tag_search` con `título\tartista\tálbum` → JSON `[{title, artist, album, album_artist,
//!   year, track, disc, release, detail}, …]`.
//! - `track_info` con `isrc\ttítulo\tartista\tálbum\tduración` → ficha JSON de la pista y su artista
//!   para la ventana Info ([`card`]); "" = sin coincidencia fiable.
//! - `tag_cover` con el id del lanzamiento → bytes de la imagen en hexadecimal ("" = no tiene).

mod card;
mod net;

use serde_json::Value;

use net::enc;
use kinamp_core::{MiscPlugin, Result as KResult, err};

/// Una coincidencia: una grabación en un lanzamiento concreto.
#[derive(Debug, Clone, Default, PartialEq)]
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

fn credit(v: &Value) -> String {
    v.as_array()
        .map(|a| a.iter().map(|c| format!("{}{}", c["name"].as_str().unwrap_or(""), c["joinphrase"].as_str().unwrap_or(""))).collect::<String>())
        .unwrap_or_default()
}

/// Término Lucene entre comillas (escapa `\` y `"`).
fn phrase(s: &str) -> String {
    format!("\"{}\"", s.trim().replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn query(title: &str, artist: &str, album: &str) -> String {
    let mut q = Vec::new();
    if !title.trim().is_empty() {
        q.push(format!("recording:{}", phrase(title)));
    }
    if !artist.trim().is_empty() {
        q.push(format!("artist:{}", phrase(artist)));
    }
    if !album.trim().is_empty() {
        q.push(format!("release:{}", phrase(album)));
    }
    q.join(" AND ")
}

/// Interpreta la respuesta JSON de `/ws/2/recording`: hasta `max` coincidencias, una por
/// grabación y lanzamiento (primero los oficiales).
pub fn parse(json: &str, max: usize) -> Vec<Hit> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let mut out = Vec::new();
    for r in v["recordings"].as_array().into_iter().flatten() {
        let title = r["title"].as_str().unwrap_or("").to_string();
        let artist = credit(&r["artist-credit"]);
        let mut rels: Vec<&Value> = r["releases"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        rels.sort_by_key(|x| (x["status"].as_str() != Some("Official"), x["date"].as_str().unwrap_or("9999").to_string()));
        for rel in rels.into_iter().take(3) {
            let media = rel["media"].as_array().and_then(|m| m.first());
            let track = media
                .and_then(|m| {
                    let n = m["track"].as_array()?.first()?["number"].as_str()?.to_string();
                    Some(match m["track-count"].as_u64() {
                        Some(t) => format!("{n}/{t}"),
                        None => n,
                    })
                })
                .unwrap_or_default();
            let disc = media.and_then(|m| m["position"].as_u64()).map(|d| d.to_string()).unwrap_or_default();
            let album_artist = match credit(&rel["artist-credit"]) {
                a if a.is_empty() => artist.clone(),
                a => a,
            };
            let detail = [
                rel["release-group"]["primary-type"].as_str().unwrap_or(""),
                media.and_then(|m| m["format"].as_str()).unwrap_or(""),
                rel["country"].as_str().unwrap_or(""),
            ]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
            out.push(Hit {
                title: title.clone(),
                artist: artist.clone(),
                album: rel["title"].as_str().unwrap_or("").to_string(),
                album_artist,
                year: rel["date"].as_str().unwrap_or("").chars().take(4).collect(),
                track,
                disc,
                release: rel["id"].as_str().unwrap_or("").to_string(),
                detail,
            });
            if out.len() >= max {
                return out;
            }
        }
    }
    out
}

/// Busca grabaciones. `Err` = sin red o respuesta de error.
pub fn search(title: &str, artist: &str, album: &str) -> Result<Vec<Hit>, String> {
    let q = query(title, artist, album);
    if q.is_empty() {
        return Err("Escriba al menos el título o el artista".into());
    }
    let url = format!("https://musicbrainz.org/ws/2/recording?query={}&fmt=json&limit=12", enc(&q));
    let mut r = net::get(&url, "application/json").map_err(|e| e.to_string())?;
    // 503 = servidor ocupado o límite de peticiones (1 por segundo): un reintento.
    if r.code == 503 {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        r = net::get(&url, "application/json").map_err(|e| e.to_string())?;
    }
    match r.code {
        200 => {}
        503 => return Err("MusicBrainz está ocupado; vuelva a intentarlo en unos segundos".into()),
        c => return Err(format!("MusicBrainz: HTTP {c}")),
    }
    Ok(parse(&String::from_utf8_lossy(&r.body), 20))
}

/// Portada frontal del lanzamiento (≈500 px) en Cover Art Archive. `Ok(None)` = no tiene.
pub fn cover(release: &str) -> Result<Option<Vec<u8>>, String> {
    if release.is_empty() || !release.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Ok(None);
    }
    let r = net::get(&format!("https://coverartarchive.org/release/{release}/front-500"), "image/*").map_err(|e| e.to_string())?;
    match r.code {
        200 if !r.body.is_empty() => Ok(Some(r.body)),
        404 => Ok(None),
        c => Err(format!("Cover Art Archive: HTTP {c}")),
    }
}

const NAME: &str = "MusicBrainz: datos y portadas para etiquetas";

struct MusicBrainz;

fn plugin() -> std::sync::Arc<dyn MiscPlugin> {
    std::sync::Arc::new(MusicBrainz)
}

kinamp_core::export_plugins!(misc: plugin());

fn hex(d: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(d.len() * 2);
    for b in d {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}

fn to_json(h: &[Hit]) -> String {
    let v: Vec<Value> = h
        .iter()
        .map(|h| {
            serde_json::json!({"title": h.title, "artist": h.artist, "album": h.album, "album_artist": h.album_artist,
                "year": h.year, "track": h.track, "disc": h.disc, "release": h.release, "detail": h.detail})
        })
        .collect();
    Value::Array(v).to_string()
}

impl MiscPlugin for MusicBrainz {
    fn id(&self) -> &'static str {
        "misc_musicbrainz"
    }
    fn name(&self) -> &'static str {
        NAME
    }
    fn description(&self) -> &'static str {
        "Botón «Buscar en MusicBrainz» del editor de etiquetas: busca título, artista, álbum, año y número de pista en MusicBrainz y la portada en Cover Art Archive. «Completar datos» de la ventana Info: autores, productor, sello, géneros y enlaces. Solo se conecta al pulsar esos botones (envía título, artista, álbum, duración e ISRC) y al elegir una coincidencia (pide su portada). Sin cuenta ni clave."
    }
    fn command(&self, cmd: &str, arg: &str) -> KResult<String> {
        match cmd {
            "tag_search" => {
                let mut f = arg.split('\t');
                let (t, a, b) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""));
                search(t, a, b).map(|h| to_json(&h)).map_err(|e| err!("{e}"))
            }
            "track_info" => card::track_info(arg).map_err(|e| err!("{e}")),
            "tag_cover" => cover(arg).map(|c| c.map(|d| hex(&d)).unwrap_or_default()).map_err(|e| err!("{e}")),
            _ => Err(err!("orden no soportada: {cmd}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lucene_query() {
        assert_eq!(query("Hey \"Jude\"", "The Beatles", ""), "recording:\"Hey \\\"Jude\\\"\" AND artist:\"The Beatles\"");
        assert_eq!(query("", "", ""), "");
    }

    #[test]
    fn json_and_hex() {
        let h = vec![Hit { title: "T\"x".into(), release: "r".into(), ..Default::default() }];
        let v: Value = serde_json::from_str(&to_json(&h)).unwrap();
        assert_eq!(v[0]["title"], "T\"x");
        assert_eq!(hex(&[0, 0xAB, 0xff]), "00abff");
        assert!(MusicBrainz.command("otra", "").is_err());
    }

    #[test]
    fn parses_recordings() {
        let j = r#"{"recordings":[{"title":"Canción","artist-credit":[{"name":"A","joinphrase":" & "},{"name":"B"}],
            "releases":[
              {"id":"bb","title":"Recopilatorio","status":"Bootleg","date":"2001","media":[{"position":1,"format":"CD","track":[{"number":"9"}],"track-count":20}]},
              {"id":"aa-11","title":"Álbum","status":"Official","date":"1999-05-01","country":"ES","release-group":{"primary-type":"Album"},
               "artist-credit":[{"name":"A"}],"media":[{"position":2,"format":"CD","track":[{"number":"3"}],"track-count":12}]}]}]}"#;
        let h = parse(j, 10);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0], Hit {
            title: "Canción".into(),
            artist: "A & B".into(),
            album: "Álbum".into(),
            album_artist: "A".into(),
            year: "1999".into(),
            track: "3/12".into(),
            disc: "2".into(),
            release: "aa-11".into(),
            detail: "Album · CD · ES".into(),
        });
        assert_eq!(h[1].album_artist, "A & B");
        assert!(parse("no es json", 5).is_empty());
    }

    /// Red real (MusicBrainz y Cover Art Archive). `--ignored`.
    #[test]
    #[ignore]
    fn live_search_and_cover() {
        let h = search("Bohemian Rhapsody", "Queen", "").unwrap();
        println!("{} coincidencias; primera: {:?}", h.len(), h.first());
        assert!(!h.is_empty());
        let c = h.iter().find_map(|x| cover(&x.release).ok().flatten());
        println!("portada: {:?} bytes", c.as_ref().map(|c| c.len()));
        assert!(c.is_some());
    }
}
