//! Discos enteros (orden `album_find`): busca lanzamientos por título y artista y devuelve los que
//! más se acercan al número de canciones, con todas sus pistas.

use serde_json::{Value, json};

use crate::card::ws;
use crate::net::enc;
use crate::{credit, phrase, words};

/// Lanzamientos que se leen enteros (una consulta cada uno).
const READ: usize = 2;

pub fn find(arg: &str) -> Result<String, String> {
    let mut f = arg.split('\t');
    let (album, artist, n) = (f.next().unwrap_or("").trim(), f.next().unwrap_or("").trim(), f.next().and_then(|n| n.parse().ok()).unwrap_or(0u64));
    if album.is_empty() {
        return Ok("[]".into());
    }
    let exact = if artist.is_empty() { format!("release:{}", phrase(album)) } else { format!("release:{} AND artist:{}", phrase(album), phrase(artist)) };
    let mut ids = pick(&ws(&format!("release?query={}&limit=25", enc(&exact)))?, n);
    if ids.is_empty() {
        let (b, a) = (words(album).join(" "), words(artist).join(" "));
        let q = if a.is_empty() { format!("release:({b})") } else { format!("release:({b}) AND artist:({a})") };
        ids = pick(&ws(&format!("release?query={}&limit=25", enc(&q)))?, n);
    }
    let mut out = Vec::new();
    for id in ids {
        let v = ws(&format!("release/{id}?inc=recordings+artist-credits+release-groups+genres"))?;
        if let Some(d) = disc(&v) {
            out.push(d);
        }
    }
    Ok(Value::Array(out).to_string())
}

/// Los lanzamientos que se van a leer: con las mismas canciones primero, y entre ellos los
/// oficiales y los más antiguos.
fn pick(v: &Value, n: u64) -> Vec<String> {
    let mut r: Vec<(u64, bool, String, String)> = v["releases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["score"].as_u64().unwrap_or(100) >= 60)
        .filter_map(|r| {
            let date = r["date"].as_str().filter(|d| !d.is_empty()).unwrap_or("9999").to_string();
            Some((r["track-count"].as_u64().unwrap_or(0).abs_diff(n), r["status"].as_str() != Some("Official"), date, r["id"].as_str()?.to_string()))
        })
        .collect();
    r.sort();
    r.truncate(READ);
    r.into_iter().map(|x| x.3).collect()
}

fn disc(v: &Value) -> Option<Value> {
    let id = v["id"].as_str()?;
    let by = credit(&v["artist-credit"]);
    let mut tracks = Vec::new();
    for m in v["media"].as_array().into_iter().flatten() {
        // Los vídeos de un DVD añadido no son canciones del disco.
        if m["format"].as_str().is_some_and(|f| f.contains("DVD") || f.contains("Blu-ray")) {
            continue;
        }
        for t in m["tracks"].as_array().into_iter().flatten() {
            let a = credit(&t["artist-credit"]);
            let len = t["length"].as_f64().or_else(|| t["recording"]["length"].as_f64()).unwrap_or(0.0) / 1000.0;
            let title = t["title"].as_str().or_else(|| t["recording"]["title"].as_str()).unwrap_or("");
            tracks.push(json!({"title": title, "artist": if a.is_empty() { &by } else { &a }, "disc": m["position"], "no": t["position"], "dur": len}));
        }
    }
    let g = &v["release-group"];
    let year: String = g["first-release-date"].as_str().filter(|d| !d.is_empty()).or_else(|| v["date"].as_str()).unwrap_or("").chars().take(4).collect();
    // El género más votado, del disco o del lanzamiento.
    let genre = [&g["genres"], &v["genres"]].into_iter().find_map(|l| l.as_array()?.iter().max_by_key(|x| x["count"].as_i64().unwrap_or(0))?["name"].as_str().map(cap)).unwrap_or_default();
    (!tracks.is_empty()).then(|| json!({"title": v["title"], "artist": by, "year": year, "genre": genre, "release": id, "tracks": tracks}))
}

/// «hard rock» → «Hard Rock».
fn cap(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_and_reads() {
        let v = json!({"releases": [
            {"id": "deluxe", "track-count": 20, "status": "Official", "date": "1999", "score": 100},
            {"id": "tarde", "track-count": 12, "status": "Official", "date": "2005", "score": 100},
            {"id": "pronto", "track-count": 12, "status": "Official", "date": "1999-05-01", "score": 90},
            {"id": "pirata", "track-count": 12, "status": "Bootleg", "date": "1990", "score": 90},
            {"id": "otro", "track-count": 12, "score": 20}]});
        assert_eq!(pick(&v, 12), ["pronto", "tarde"]);
        let v = json!({"id": "r", "title": "Norte", "artist-credit": [{"name": "Marea"}], "date": "2005",
            "release-group": {"first-release-date": "1999-05-01", "genres": [{"name": "pop", "count": 1}, {"name": "hard rock", "count": 5}]},
            "media": [{"position": 1, "format": "CD", "tracks": [{"position": 1, "title": "Faro", "length": 200500}, {"position": 2, "title": "Dúo", "length": null, "recording": {"length": 1000}, "artist-credit": [{"name": "Marea", "joinphrase": " & "}, {"name": "Otro"}]}]},
                      {"position": 2, "format": "DVD-Video", "tracks": [{"position": 1, "title": "Vídeo"}]}]});
        let d = disc(&v).unwrap();
        assert_eq!((d["year"].as_str(), d["genre"].as_str(), d["tracks"].as_array().unwrap().len()), (Some("1999"), Some("Hard Rock"), 2));
        assert_eq!((d["tracks"][0]["dur"].as_f64(), d["tracks"][1]["artist"].as_str(), d["tracks"][1]["dur"].as_f64()), (Some(200.5), Some("Marea & Otro"), Some(1.0)));
        assert!(disc(&Value::Null).is_none());
    }

    /// Red real. `--ignored`.
    #[test]
    #[ignore]
    fn live_album() {
        let v: Value = serde_json::from_str(&find("Abbey Road\tThe Beatles\t17").unwrap()).unwrap();
        for d in v.as_array().unwrap() {
            println!("{} · {} · {} · {} · {} pistas · {}", d["title"], d["artist"], d["year"], d["genre"], d["tracks"].as_array().unwrap().len(), d["tracks"][0]);
        }
        assert_eq!(v[0]["tracks"].as_array().unwrap().len(), 17);
    }
}
