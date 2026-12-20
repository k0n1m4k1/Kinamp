//! Buscador público de Apple Music / iTunes (`itunes.apple.com/search`): sin clave ni cuenta,
//! unas 20 peticiones por minuto. Solo cuando el usuario lo pide.
//!
//! Se usan los datos de texto, el enlace a la canción y, solo de la que elige el usuario, su
//! portada (una descarga, para sus ficheros; nunca se enlaza a sus servidores). Los fragmentos
//! de audio no se tocan: sus condiciones prohíben guardarlos.

use kinamp_core::TrackInfo;
use serde_json::Value;

use crate::net::{self, enc};

pub const NAME: &str = "Apple Music";

/// Sin tilde: las emisoras suelen mandar los títulos sin ellas.
pub(crate) fn plain(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    }
}

/// Letras y cifras en minúsculas y sin tildes, sin lo que va entre paréntesis: para comparar títulos.
pub fn norm(s: &str) -> String {
    let mut depth = 0;
    let cut: String = s
        .chars()
        .filter(|c| match c {
            '(' | '[' => {
                depth += 1;
                false
            }
            ')' | ']' => {
                depth -= 1;
                false
            }
            _ => depth <= 0,
        })
        .collect();
    let n = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).map(plain).collect::<String>();
    let r = n(&cut);
    if r.is_empty() { n(s) } else { r }
}

fn ask(path: &str) -> Result<Value, String> {
    let r = net::get(&format!("https://itunes.apple.com/{path}"), "application/json").map_err(|e| format!("{NAME}: {e}"))?;
    match r.code {
        200 => serde_json::from_slice(&r.body).map_err(|e| format!("{NAME}: {e}")),
        // Pasado el límite responde 403 (a veces 429).
        403 | 429 => Err("Apple Music está ocupado; vuelva a intentarlo en un minuto".into()),
        c => Err(format!("{NAME}: HTTP {c}")),
    }
}

/// Canciones de una respuesta: enlace (se adapta al país de quien lo abre) y datos.
fn songs(v: &Value) -> Vec<(String, TrackInfo)> {
    let s = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
    let n = |v: &Value| v.as_u64().map(|n| n as u32);
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["kind"].as_str() == Some("song"))
        .filter_map(|r| {
            let url = r["trackViewUrl"].as_str()?.split("&uo=").next()?.strip_prefix("https://music.apple.com/")?;
            let artist = s(&r["artistName"]);
            let i = TrackInfo {
                title: s(&r["trackName"]),
                album: s(&r["collectionName"]),
                // Solo viene si no coincide con el artista de la canción.
                album_artist: s(&r["collectionArtistName"]).or_else(|| artist.clone()),
                artist,
                date: s(&r["releaseDate"]).map(|d| d.chars().take(10).collect()),
                track_no: n(&r["trackNumber"]),
                disc_no: n(&r["discNumber"]),
                genre: s(&r["primaryGenreName"]),
                duration: r["trackTimeMillis"].as_f64().map(|m| m / 1000.0),
                codec: NAME.into(),
                ..Default::default()
            };
            Some((format!("https://geo.music.apple.com/{url}"), i))
        })
        .collect()
}

/// Busca una canción. Bloquea (red).
pub fn find(title: &str, artist: &str, limit: usize) -> Result<Vec<(String, TrackInfo)>, String> {
    let q = format!("{title} {artist}");
    Ok(songs(&ask(&format!("search?entity=song&limit={limit}&term={}", enc(q.trim())))?))
}

/// Discos con todas sus pistas, los que más se acercan a `n` canciones. Bloquea (red: dos consultas).
pub fn albums(album: &str, artist: &str, n: usize) -> Result<Vec<crate::album::Disc>, String> {
    let q = format!("{album} {artist}");
    let v = ask(&format!("search?entity=album&limit=15&term={}", enc(q.trim())))?;
    let want = norm(album);
    let mut ids: Vec<(bool, u64, u64)> = v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let got = norm(r["collectionName"].as_str()?);
            let same = got == want;
            (same || got.contains(&want) || want.contains(&got)).then_some((!same, r["trackCount"].as_u64()?.abs_diff(n as u64), r["collectionId"].as_u64()?))
        })
        .collect();
    ids.sort_by_key(|x| (x.1 > 0, x.0, x.1));
    ids.truncate(3);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = ids.iter().map(|x| x.2.to_string()).collect::<Vec<_>>().join(",");
    Ok(discs(&ask(&format!("lookup?id={list}&entity=song&limit=200"))?))
}

/// Discos y sus canciones de una respuesta de `lookup`.
fn discs(v: &Value) -> Vec<crate::album::Disc> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let n = |v: &Value| v.as_u64().unwrap_or(0) as u32;
    let all = || v["results"].as_array().into_iter().flatten();
    all()
        .filter(|r| r["wrapperType"].as_str() == Some("collection"))
        .map(|c| {
            let mut tracks: Vec<crate::album::Track> = all()
                .filter(|r| r["kind"].as_str() == Some("song") && r["collectionId"] == c["collectionId"])
                .map(|r| crate::album::Track { title: s(&r["trackName"]), artist: s(&r["artistName"]), disc: n(&r["discNumber"]), no: n(&r["trackNumber"]), dur: r["trackTimeMillis"].as_f64().unwrap_or(0.0) / 1000.0 })
                .collect();
            tracks.sort_by_key(|t| (t.disc, t.no));
            // «Norte - Single», «Norte - EP»: añadido de la tienda.
            let title = s(&c["collectionName"]);
            let title = title.strip_suffix(" - Single").or_else(|| title.strip_suffix(" - EP")).map(String::from).unwrap_or(title);
            crate::album::Disc { source: NAME.into(), title, artist: s(&c["artistName"]), year: s(&c["releaseDate"]).chars().take(4).collect(), genre: s(&c["primaryGenreName"]), tracks, art: s(&c["artworkUrl100"]), ..Default::default() }
        })
        .filter(|d| !d.tracks.is_empty())
        .collect()
}

/// Identificador de la canción de un enlace de Apple Music (`…?i=<n>` o `/song/…/<n>`).
pub fn id(url: &str) -> Option<&str> {
    let r = ["https://music.apple.com/", "https://geo.music.apple.com/"].iter().find_map(|p| url.strip_prefix(p))?;
    let (path, query) = r.split_once('?').unwrap_or((r, ""));
    let i = query.split('&').find_map(|p| p.strip_prefix("i=")).or_else(|| path.contains("/song/").then(|| path.rsplit('/').next()).flatten())?;
    (!i.is_empty() && i.bytes().all(|b| b.is_ascii_digit())).then_some(i)
}

/// Datos y portada de la canción de un enlace. Bloquea (red).
pub fn details(url: &str) -> Result<TrackInfo, String> {
    let i = id(url).ok_or("el enlace no es de una canción")?;
    // El catálogo cambia con el país: el del enlace.
    let cc = url.split("apple.com/").nth(1).and_then(|r| r.split('/').next()).filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic())).unwrap_or("us");
    let v = ask(&format!("lookup?id={i}&country={cc}"))?;
    let mut info = songs(&v).into_iter().next().map(|s| s.1).ok_or("Sin coincidencias")?;
    info.cover = v["results"][0]["artworkUrl100"].as_str().and_then(art);
    Ok(info)
}

/// Portada de 600 px a partir de la dirección de la miniatura.
pub fn art(thumb: &str) -> Option<kinamp_core::Cover> {
    let r = net::get(&thumb.replace("/100x100bb.", "/600x600bb."), "image/*").ok().filter(|r| r.code == 200)?;
    let mime = if r.body.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if r.body.starts_with(b"\x89PNG") {
        "image/png"
    } else {
        return None;
    };
    Some(kinamp_core::Cover { mime: mime.into(), data: r.body.into() })
}

/// Página para abrir: la de la canción si aparece con el mismo título y artista; si no, la
/// búsqueda. Bloquea (red).
pub fn page(title: &str, artist: &str) -> String {
    let (t, a) = (norm(title), norm(artist));
    let exact = || {
        find(title, artist, 10).ok()?.into_iter().find(|(_, i)| {
            let f = norm(i.artist.as_deref().unwrap_or(""));
            !a.is_empty() && !f.is_empty() && norm(i.title.as_deref().unwrap_or("")) == t && (f.contains(&a) || a.contains(&f))
        })
    };
    exact().map(|x| x.0).unwrap_or_else(|| format!("https://music.apple.com/search?term={}", enc(format!("{artist} {title}").trim())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_songs() {
        let v = serde_json::json!({"results": [
            {"kind": "music-video", "trackViewUrl": "https://music.apple.com/us/x"},
            {"kind": "song", "trackName": "Faro", "artistName": "Marea", "collectionName": "Norte", "trackNumber": 3, "discNumber": 1, "releaseDate": "1999-05-01T07:00:00Z",
             "primaryGenreName": "Rock", "trackTimeMillis": 201500, "artworkUrl100": "https://x/100x100bb.jpg", "trackViewUrl": "https://music.apple.com/us/album/faro/1?i=2&uo=4"}]});
        let s = songs(&v);
        assert_eq!((s.len(), s[0].0.as_str()), (1, "https://geo.music.apple.com/us/album/faro/1?i=2"));
        let i = &s[0].1;
        assert_eq!((i.album_artist.as_deref(), i.date.as_deref(), i.track_no, i.duration), (Some("Marea"), Some("1999-05-01"), Some(3), Some(201.5)));
        assert!(i.cover.is_none());
        assert_eq!(id(&s[0].0), Some("2"));
        assert_eq!(id("https://music.apple.com/es/song/faro/77"), Some("77"));
        assert_eq!((id("https://music.apple.com/es/album/norte/1"), id("https://otro.com/?i=2")), (None, None));
        assert_eq!((norm("Faro (Remastered 2009)"), norm("(¿?) [1]")), ("faro".into(), "1".into()));
    }

    #[test]
    fn reads_albums() {
        let v = serde_json::json!({"results": [
            {"wrapperType": "collection", "collectionId": 1, "collectionName": "Norte - EP", "artistName": "Marea", "releaseDate": "1999-05-01T07:00:00Z", "primaryGenreName": "Rock", "artworkUrl100": "https://x/100x100bb.jpg"},
            {"wrapperType": "collection", "collectionId": 9, "collectionName": "Vacío"},
            {"wrapperType": "track", "kind": "song", "collectionId": 1, "trackName": "Dos", "artistName": "Marea", "trackNumber": 2, "discNumber": 1, "trackTimeMillis": 2000},
            {"wrapperType": "track", "kind": "song", "collectionId": 1, "trackName": "Uno", "artistName": "Marea", "trackNumber": 1, "discNumber": 1, "trackTimeMillis": 1000}]});
        let d = discs(&v);
        assert_eq!((d.len(), d[0].title.as_str(), d[0].year.as_str()), (1, "Norte", "1999"));
        assert_eq!(d[0].tracks.iter().map(|t| (t.title.as_str(), t.dur)).collect::<Vec<_>>(), [("Uno", 1.0), ("Dos", 2.0)]);
    }

    /// Red real. `--ignored`.
    #[test]
    #[ignore]
    fn live_apple() {
        let p = page("Never Gonna Give You Up", "Rick Astley");
        println!("{p}");
        let i = details(&p).unwrap();
        println!("{:?} {:?} {:?} {:?}", i.title, i.album, i.date, i.genre);
        println!("portada: {:?} bytes", i.cover.as_ref().map(|c| c.data.len()));
        assert!(i.cover.is_some());
        assert_eq!(i.artist.as_deref(), Some("Rick Astley"));
        assert!(page("zzqqxx no existe", "nadie").contains("/search?term="));
    }
}
