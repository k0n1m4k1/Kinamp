//! Ficha de una grabación (orden `track_info`): créditos, sello, géneros, fecha, ISRC y enlaces,
//! de la pista y de su artista. Hasta cuatro consultas, separadas [`GAP`] (MusicBrainz admite
//! una por segundo) y con reintentos si el servidor está ocupado (503).

use std::time::Duration;

use serde_json::{Value, json};

use crate::net::{self, enc};
use crate::{credit, phrase};

const GAP: Duration = Duration::from_millis(1100);
/// Esperas tras un 503 (s).
const BACKOFF: [u64; 3] = [2, 4, 8];

pub fn ws(path: &str) -> Result<Value, String> {
    let url = format!("https://musicbrainz.org/ws/2/{path}&fmt=json");
    for wait in BACKOFF.into_iter().map(Some).chain([None]) {
        std::thread::sleep(GAP);
        let r = net::get(&url, "application/json").map_err(|e| e.to_string())?;
        match (r.code, wait) {
            (200, _) => return serde_json::from_slice(&r.body).map_err(|e| e.to_string()),
            (404, _) => return Ok(Value::Null),
            (503, Some(s)) => std::thread::sleep(Duration::from_secs(s)),
            (503, None) => return Err("MusicBrainz está ocupado; vuelva a intentarlo en unos segundos".into()),
            (c, _) => return Err(format!("MusicBrainz: HTTP {c}")),
        }
    }
    unreachable!("la última vuelta siempre devuelve")
}

/// Minúsculas y solo letras y cifras, sin lo que va entre paréntesis («(Remastered 2009)») ni
/// tras « - » («Title - 2011 Remaster»).
fn norm(s: &str) -> String {
    let s = s.split(" - ").next().unwrap_or(s);
    let mut depth = 0;
    s.chars()
        .filter(|c| match c {
            '(' | '[' => {
                depth += 1;
                false
            }
            ')' | ']' => {
                depth -= 1;
                false
            }
            c => depth <= 0 && c.is_alphanumeric(),
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// De las grabaciones de una búsqueda, la que de verdad es esta: mismo título, artista
/// compatible y duración a ±5 s si se conoce; entre varias, la que está en más lanzamientos.
pub fn best<'a>(v: &'a Value, title: &str, artist: &str, dur: Option<f64>) -> Option<&'a Value> {
    let (t, a) = (norm(title), norm(artist));
    v["recordings"]
        .as_array()?
        .iter()
        .filter(|r| norm(r["title"].as_str().unwrap_or("")) == t)
        .filter(|r| {
            let c = norm(&credit(&r["artist-credit"]));
            a.is_empty() || (!c.is_empty() && (c.contains(&a) || a.contains(&c)))
        })
        .filter(|r| match (dur, r["length"].as_f64()) {
            (Some(d), Some(l)) => (d - l / 1000.0).abs() <= 5.0,
            _ => true,
        })
        .max_by_key(|r| (r["video"].as_bool() != Some(true), r["releases"].as_array().map_or(0, Vec::len)))
}

/// Lanzamiento de referencia: oficial, álbum antes que recopilatorio y el más antiguo.
fn pick_release<'a>(rec: &'a Value, album: &str) -> Option<&'a Value> {
    let al = norm(album);
    rec["releases"].as_array()?.iter().min_by_key(|r| {
        let date = r["date"].as_str().filter(|d| !d.is_empty()).unwrap_or("9999").to_string();
        let other = norm(r["title"].as_str().unwrap_or("")) != al;
        // Recopilatorios, directos, bandas sonoras…: detrás del disco original.
        let secondary = r["release-group"]["secondary-types"].as_array().is_some_and(|t| !t.is_empty());
        (al.is_empty() || other, r["status"].as_str() != Some("Official"), secondary, date)
    })
}

fn genres(v: &Value) -> Vec<String> {
    let mut g: Vec<(i64, &str)> = v["genres"].as_array().into_iter().flatten().filter_map(|g| Some((g["count"].as_i64().unwrap_or(0), g["name"].as_str()?))).collect();
    g.sort_by_key(|x| -x.0);
    g.into_iter().take(4).map(|x| x.1.to_string()).collect()
}

/// Nombres de las relaciones con artistas de los tipos dados, sin repetir.
fn people(v: &Value, kinds: &[&str], out: &mut Vec<String>) {
    for r in v["relations"].as_array().into_iter().flatten() {
        if r["type"].as_str().is_some_and(|t| kinds.contains(&t))
            && let Some(n) = r["artist"]["name"].as_str()
            && !out.iter().any(|x| x == n)
        {
            out.push(n.to_string());
        }
    }
}

/// Servicio de un enlace (clave que el host traduce a un rótulo); `None` = no se ofrece.
fn site(kind: &str, url: &str) -> Option<&'static str> {
    let host = url.split("://").nth(1)?.split('/').next()?.trim_start_matches("www.");
    Some(match host {
        "youtube.com" | "youtu.be" => "youtube",
        "soundcloud.com" => "soundcloud",
        "open.spotify.com" => "spotify",
        "discogs.com" => "discogs",
        "songkick.com" | "bandsintown.com" => "concerts",
        "genius.com" => "genius",
        h if h.ends_with("bandcamp.com") => "bandcamp",
        _ if kind == "official homepage" => "homepage",
        _ => return None,
    })
}

/// Enlaces conocidos, uno por servicio.
fn links(v: &Value) -> Vec<(&'static str, String)> {
    let mut out: Vec<(&'static str, String)> = Vec::new();
    for r in v["relations"].as_array().into_iter().flatten().filter(|r| r["ended"].as_bool() != Some(true)) {
        if let Some(u) = r["url"]["resource"].as_str().filter(|u| u.starts_with("http"))
            && let Some(s) = site(r["type"].as_str().unwrap_or(""), u)
            && !out.iter().any(|x| x.0 == s)
        {
            out.push((s, u.to_string()));
        }
    }
    out
}

/// Junta las respuestas (grabación, lanzamiento y artista) en la ficha.
pub fn build(rec: &Value, rel: &Value, art: &Value) -> Value {
    let (mut authors, mut producers) = (Vec::new(), Vec::new());
    people(rec, &["producer"], &mut producers);
    for w in rec["relations"].as_array().into_iter().flatten() {
        people(&w["work"], &["writer", "composer", "lyricist"], &mut authors);
    }
    let year = |k: &str| art["life-span"][k].as_str().map(|s| s.chars().take(4).collect::<String>()).unwrap_or_default();
    let (b, e) = (year("begin"), year("end"));
    json!({
        "recording": rec["id"], "title": rec["title"], "artist": credit(&rec["artist-credit"]),
        "isrc": rec["isrcs"][0], "genres": genres(rec), "authors": authors, "producers": producers, "links": links(rec),
        "album": rel["title"], "release": rel["id"], "country": rel["country"],
        "date": rec["first-release-date"].as_str().filter(|s| !s.is_empty()).or(rel["date"].as_str()),
        "label": rel["label-info"].as_array().into_iter().flatten().find_map(|l| l["label"]["name"].as_str()),
        "artist_info": {
            "id": art["id"], "name": art["name"], "area": art["area"]["name"], "genres": genres(art), "links": links(art),
            "years": if b.is_empty() && e.is_empty() { String::new() } else { format!("{b}–{e}") },
        },
    })
}

/// `isrc\ttítulo\tartista\tálbum\tduración` → ficha JSON, o `""` si no hay coincidencia fiable.
pub fn track_info(arg: &str) -> Result<String, String> {
    let f: Vec<&str> = arg.split('\t').collect();
    let g = |i: usize| f.get(i).map(|s| s.trim()).unwrap_or("");
    let (isrc, title, artist, album, dur) = (g(0), g(1), g(2), g(3), g(4).parse::<f64>().ok());
    if title.is_empty() && isrc.is_empty() {
        return Err("Escriba al menos el título o el artista".into());
    }
    let mut id = None;
    if isrc.len() == 12 && isrc.chars().all(|c| c.is_ascii_alphanumeric()) {
        let v = ws(&format!("isrc/{isrc}?inc=artist-credits+releases"))?;
        id = v["recordings"].as_array().and_then(|r| r.iter().max_by_key(|r| r["releases"].as_array().map_or(0, Vec::len))).and_then(|r| r["id"].as_str()).map(String::from);
    }
    if id.is_none() && !title.is_empty() && !artist.is_empty() {
        // Solo lo principal del título: las coletillas («Remastered 2009») no están en MusicBrainz.
        let t = title.split(" - ").next().unwrap_or(title);
        let t = t.split(" (").next().unwrap_or(t);
        let v = ws(&format!("recording?query={}&limit=50", enc(&format!("recording:{} AND artist:{}", phrase(t), phrase(artist)))))?;
        id = best(&v, title, artist, dur).and_then(|r| r["id"].as_str()).map(String::from);
    }
    match id {
        Some(id) => card_of(&id, album, ""),
        None => Ok(String::new()),
    }
}

/// `grabación\tlanzamiento` (de una búsqueda) → ficha JSON.
pub fn track_card(arg: &str) -> Result<String, String> {
    let (id, rel) = arg.split_once('\t').unwrap_or((arg, ""));
    if id.is_empty() || !format!("{id}{rel}").chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err("MusicBrainz: identificador no válido".into());
    }
    card_of(id, "", rel)
}

fn card_of(id: &str, album: &str, release: &str) -> Result<String, String> {
    let rec = ws(&format!("recording/{id}?inc=artist-credits+isrcs+genres+releases+release-groups+url-rels+artist-rels+work-rels+work-level-rels"))?;
    // Lo siguiente completa la ficha: si falla, se da lo que haya.
    let rel = match Some(release).filter(|r| !r.is_empty()).or_else(|| pick_release(&rec, album).and_then(|r| r["id"].as_str())) {
        Some(r) => ws(&format!("release/{r}?inc=labels")).unwrap_or_default(),
        None => Value::Null,
    };
    let art = match rec["artist-credit"][0]["artist"]["id"].as_str() {
        Some(a) => ws(&format!("artist/{a}?inc=genres+url-rels")).unwrap_or_default(),
        None => Value::Null,
    };
    Ok(build(&rec, &rel, &art).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_right_recording() {
        let v = json!({"recordings": [
            {"id": "directo", "title": "Faro", "length": 301000, "artist-credit": [{"name": "Marea"}], "releases": [{}, {}, {}]},
            {"id": "otra", "title": "Faro de noche", "length": 200000, "artist-credit": [{"name": "Marea"}], "releases": [{}, {}]},
            {"id": "suelta", "title": "Faro", "length": 201000, "artist-credit": [{"name": "Marea"}], "releases": [{}]},
            {"id": "buena", "title": "Faro", "length": 203000, "artist-credit": [{"name": "Marea"}], "releases": [{}, {}]},
            {"id": "version", "title": "Faro", "length": 200000, "artist-credit": [{"name": "Otros"}], "releases": [{}, {}, {}, {}]}]});
        assert_eq!(best(&v, "Faro (Remastered 2011)", "MAREA", Some(200.0)).unwrap()["id"], "buena");
        assert!(best(&v, "Nada", "Marea", None).is_none());
        assert_eq!(norm("Título - 2011 Remaster"), "título");
    }

    #[test]
    fn builds_card() {
        let rec = json!({"id": "r", "title": "Faro", "artist-credit": [{"name": "Marea"}], "isrcs": ["ESA010000001"], "first-release-date": "1999-05-01",
            "genres": [{"name": "pop", "count": 1}, {"name": "rock", "count": 5}],
            "relations": [
                {"type": "producer", "artist": {"name": "P"}},
                {"type": "performance", "work": {"relations": [{"type": "composer", "artist": {"name": "C"}}, {"type": "lyricist", "artist": {"name": "C"}}, {"type": "writer", "artist": {"name": "W"}}]}},
                {"type": "free streaming", "url": {"resource": "https://www.youtube.com/watch?v=x"}}]});
        let rel = json!({"id": "l", "title": "Álbum", "label-info": [{"label": null}, {"label": {"name": "Sello"}}]});
        let art = json!({"id": "a", "name": "Marea", "area": {"name": "Spain"}, "life-span": {"begin": "1997-02", "end": null},
            "relations": [{"type": "official homepage", "url": {"resource": "http://marea.example/"}}, {"type": "youtube", "ended": true, "url": {"resource": "https://www.youtube.com/viejo"}},
                {"type": "soundcloud", "url": {"resource": "https://soundcloud.com/marea"}}, {"type": "VIAF", "url": {"resource": "http://viaf.org/1"}}]});
        let c = build(&rec, &rel, &art);
        assert_eq!(c["authors"], json!(["C", "W"]));
        assert_eq!(c["producers"], json!(["P"]));
        assert_eq!(c["genres"], json!(["rock", "pop"]));
        assert_eq!((c["label"].as_str(), c["isrc"].as_str(), c["date"].as_str()), (Some("Sello"), Some("ESA010000001"), Some("1999-05-01")));
        assert_eq!(c["links"], json!([["youtube", "https://www.youtube.com/watch?v=x"]]));
        assert_eq!(c["artist_info"]["years"], "1997–");
        assert_eq!(c["artist_info"]["links"], json!([["homepage", "http://marea.example/"], ["soundcloud", "https://soundcloud.com/marea"]]));
        // Respuestas vacías: ficha sin datos, sin pánico.
        assert_eq!(build(&rec, &Value::Null, &Value::Null)["artist_info"]["years"], "");
    }

    /// Red real. `--ignored`.
    #[test]
    #[ignore]
    fn live_track_info() {
        println!("{}", track_info("\tNever Gonna Give You Up\tRick Astley\t\t213").unwrap());
    }
}
