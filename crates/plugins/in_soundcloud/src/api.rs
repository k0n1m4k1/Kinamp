//! Consultas a la API de SoundCloud (https://api.soundcloud.com): listas y «me gusta» del
//! usuario, búsqueda, fichas. Solo metadatos: no pide ni abre el audio.

use kinamp_core::{ArtistInfo, Cover, DirEntry, Result, TrackInfo, err};
use scrobble_common::enc;
use serde_json::Value;

use crate::net;

/// Páginas de una colección (200 elementos cada una).
const MAX_PAGES: usize = 10;
pub const LIKES: &str = "https://soundcloud.com/you/likes";
/// Sin filtro, la API puede omitir los temas que no deja oír fuera de su web; aquí solo se listan.
const ALL: &str = "access=playable,preview,blocked&linked_partitioning=true";

pub struct Api<'a> {
    /// `https://api.soundcloud.com` (otro en los tests).
    pub base: &'a str,
    pub token: &'a str,
}

/// La respuesta 401 se distingue para renovar el token y repetir.
pub enum Fail {
    Auth,
    Other(kinamp_core::Error),
}

impl From<kinamp_core::Error> for Fail {
    fn from(e: kinamp_core::Error) -> Self {
        Fail::Other(e)
    }
}

type Res<T> = std::result::Result<T, Fail>;

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}

fn secs(v: &Value) -> Option<f64> {
    v["duration"].as_f64().filter(|d| *d > 0.0).map(|d| d / 1000.0)
}

/// Artista: el que declara el tema o, si no, quien lo subió.
fn artist_of(t: &Value) -> String {
    text(&t["metadata_artist"]).or_else(|| text(&t["user"]["username"])).unwrap_or_default()
}

/// Fecha de publicación; si no consta, el año en que se subió.
fn date_of(t: &Value) -> Option<String> {
    let n = |k: &str| t[k].as_u64().filter(|n| *n > 0);
    match (n("release_year"), n("release_month"), n("release_day")) {
        (Some(y), Some(m), Some(d)) => Some(format!("{y}-{m:02}-{d:02}")),
        (Some(y), ..) => Some(y.to_string()),
        _ => text(&t["created_at"]).and_then(|s| s.get(..4).map(String::from)),
    }
}

pub fn track_info(t: &Value) -> TrackInfo {
    let artist = artist_of(t);
    TrackInfo {
        title: text(&t["title"]),
        // Quien lo subió consta siempre (condiciones de SoundCloud), aunque no sea el artista.
        album_artist: text(&t["user"]["username"]).filter(|u| *u != artist),
        artist: Some(artist).filter(|a| !a.is_empty()),
        duration: secs(t),
        codec: "SoundCloud".into(),
        date: date_of(t),
        genre: text(&t["genre"]),
        isrc: text(&t["isrc"]),
        label: text(&t["label_name"]),
        ..Default::default()
    }
}

/// Enlace de la web de SoundCloud (lo único que se abre en el navegador o se añade a una lista).
fn web(v: &Value) -> Option<String> {
    text(&v["permalink_url"]).filter(|u| u.starts_with("https://soundcloud.com/"))
}

fn clock(s: f64) -> String {
    let s = s.round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn votes(v: &Value) -> u32 {
    v.as_u64().unwrap_or(0).min(u32::MAX as u64) as u32
}

pub fn track_entry(t: &Value) -> Option<DirEntry> {
    Some(DirEntry {
        name: text(&t["title"])?,
        url: web(t)?,
        tags: [secs(t).map(clock), text(&t["genre"])].into_iter().flatten().collect::<Vec<_>>().join(" · "),
        region: artist_of(t),
        codec: "SoundCloud".into(),
        votes: votes(&t["playback_count"]),
        ..Default::default()
    })
}

pub fn list_entry(p: &Value) -> Option<DirEntry> {
    let n = p["track_count"].as_u64().unwrap_or(0);
    Some(DirEntry {
        name: text(&p["title"])?,
        url: web(p)?,
        tags: format!("{n} {}", if n == 1 { "pista" } else { "pistas" }),
        region: text(&p["user"]["username"]).unwrap_or_default(),
        codec: if ["album", "ep", "single"].contains(&p["playlist_type"].as_str().unwrap_or("")) { "Álbum".into() } else { "Lista".into() },
        votes: votes(&p["likes_count"]),
        ..Default::default()
    })
}

impl Api<'_> {
    /// GET con el token. Solo se envía a la API: una redirección a otro sitio es un error.
    fn get(&self, url: &str) -> Res<Value> {
        let mut url = if url.starts_with('/') { format!("{}{url}", self.base) } else { url.to_string() };
        for _ in 0..4 {
            if !url.strip_prefix(self.base).is_some_and(|r| r.starts_with('/')) {
                return Err(err!("SoundCloud: dirección inesperada en la respuesta").into());
            }
            let head = format!("Accept: application/json; charset=utf-8\r\nAuthorization: OAuth {}\r\n", self.token);
            let r = net::request("GET", &url, &head, b"").map_err(|e| err!("SoundCloud: {e}"))?;
            match (r.code, r.location.clone()) {
                (200, _) => return serde_json::from_slice(&r.body).map_err(|_| err!("SoundCloud: respuesta no reconocida").into()),
                (301 | 302 | 303 | 307 | 308, Some(l)) => url = if l.starts_with('/') { format!("{}{l}", self.base) } else { l },
                (401, _) => return Err(Fail::Auth),
                (403 | 404, _) => return Err(err!("SoundCloud: no existe o es privado").into()),
                (429, _) => return Err(err!("SoundCloud: demasiadas peticiones; vuelva a intentarlo más tarde").into()),
                (c, _) => return Err(err!("SoundCloud: HTTP {c}").into()),
            }
        }
        Err(err!("SoundCloud: demasiadas redirecciones").into())
    }

    /// Colección completa (hasta `max`): `{collection, next_href}` o una lista sin más.
    fn all(&self, path: &str, max: usize) -> Res<Vec<Value>> {
        let mut out = Vec::new();
        let mut next = Some(path.to_string());
        for _ in 0..MAX_PAGES {
            let Some(u) = next.take() else { break };
            let v = self.get(&u)?;
            if let Some(a) = v.as_array() {
                out.extend(a.iter().cloned());
                break;
            }
            out.extend(v["collection"].as_array().into_iter().flatten().cloned());
            if out.len() >= max {
                break;
            }
            next = text(&v["next_href"]);
        }
        out.truncate(max);
        Ok(out)
    }

    /// «Me gusta», listas y álbumes propios, y los guardados de otros.
    pub fn my_lists(&self) -> Res<Vec<DirEntry>> {
        let mut v = vec![DirEntry { name: "Me gusta".into(), url: LIKES.into(), codec: "Lista".into(), ..Default::default() }];
        for p in ["/me/playlists", "/me/likes/playlists"] {
            for l in self.all(&format!("{p}?show_tracks=false&linked_partitioning=true&limit=200"), 2000)?.iter().filter_map(list_entry) {
                if !v.iter().any(|x| x.url == l.url) {
                    v.push(l);
                }
            }
        }
        Ok(v)
    }

    /// Temas y, detrás, listas y álbumes del catálogo.
    pub fn search(&self, q: &str, limit: usize) -> Res<Vec<DirEntry>> {
        let q = enc(q);
        let n = limit.clamp(1, 50);
        let mut v: Vec<DirEntry> = self.all(&format!("/tracks?q={q}&{ALL}&limit={n}"), n)?.iter().filter_map(track_entry).collect();
        v.extend(self.all(&format!("/playlists?q={q}&show_tracks=false&linked_partitioning=true&limit=20"), 20)?.iter().filter_map(list_entry));
        Ok(v)
    }

    pub fn find(&self, q: &str, limit: usize) -> Res<Vec<(String, TrackInfo)>> {
        Ok(self.all(&format!("/tracks?q={}&{ALL}&limit={limit}", enc(q)), limit)?.iter().filter_map(|t| Some((web(t)?, track_info(t)))).collect())
    }

    pub fn resolve(&self, url: &str) -> Res<Value> {
        self.get(&format!("/resolve?url={}", enc(url)))
    }

    /// Pistas de una lista, álbum o «Me gusta».
    pub fn list_tracks(&self, url: &str) -> Res<Vec<Value>> {
        if url == LIKES {
            return self.all(&format!("/me/likes/tracks?{ALL}&limit=200"), 2000);
        }
        let p = self.resolve(url)?;
        let Some(urn) = text(&p["urn"]).filter(|_| p["kind"] == "playlist") else { return Err(err!("SoundCloud: el enlace no es una lista").into()) };
        // Una lista privada lleva su clave en el enlace (`/s-…`).
        let secret = url.rsplit('/').next().filter(|s| s.starts_with("s-")).map(|s| format!("&secret_token={}", enc(s))).unwrap_or_default();
        self.all(&format!("/playlists/{}/tracks?{ALL}{secret}", enc(&urn)), 2000)
    }

    /// Ficha de quien subió el tema, con sus temas y perfiles parecidos (si la API los da).
    pub fn artist(&self, url: &str) -> Res<ArtistInfo> {
        let t = self.resolve(url)?;
        let urn = enc(&text(&t["user"]["urn"]).ok_or_else(|| err!("SoundCloud: el tema no dice quién lo subió"))?);
        let u = self.get(&format!("/users/{urn}"))?;
        let top = self.all(&format!("/users/{urn}/tracks?{ALL}&limit=50"), 50).unwrap_or_default();
        let mut top: Vec<(u64, String, Option<f64>)> = top.iter().filter_map(|t| Some((t["playback_count"].as_u64().unwrap_or(0), text(&t["title"])?, secs(t)))).collect();
        top.sort_by_key(|t| std::cmp::Reverse(t.0));
        let related = self.all(&format!("/users/{urn}/related?linked_partitioning=true&limit=8"), 8).unwrap_or_default();
        let place: Vec<String> = [text(&u["city"]), text(&u["country"])].into_iter().flatten().collect();
        Ok(ArtistInfo {
            name: text(&u["username"]).unwrap_or_default(),
            bio: [(!place.is_empty()).then(|| place.join(", ")), text(&u["description"]).map(|d| d.replace('\r', ""))].into_iter().flatten().collect::<Vec<_>>().join("\n"),
            years: String::new(),
            image: text(&u["avatar_url"]).and_then(|a| image(&a)),
            top: top.into_iter().take(5).map(|t| (t.1, t.2)).collect(),
            related: related.iter().filter_map(|r| text(&r["username"])).collect(),
        })
    }
}

/// Imagen pública (sin token), solo de los servidores de SoundCloud. La API da la de 100 px
/// (`…-large.jpg`); la de 500 se pide cambiando el sufijo.
pub fn image(url: &str) -> Option<Cover> {
    let big = url.replacen("-large.", "-t500x500.", 1);
    [big.as_str(), url].into_iter().find_map(|u| {
        let host = u.strip_prefix("https://")?.split('/').next()?;
        if !host.ends_with(".sndcdn.com") {
            return None;
        }
        let r = net::request("GET", u, "Accept: image/*\r\n", b"").ok()?;
        (r.code == 200 && r.mime.starts_with("image/")).then(|| Cover { mime: r.mime, data: r.body.into() })
    })
}

/// Título, autor y portada de un enlace sin clave (oEmbed, público).
pub fn oembed(base: &str, url: &str) -> Result<(TrackInfo, Option<String>)> {
    let r = net::request("GET", &format!("{base}/oembed?format=json&url={}", enc(url)), "Accept: application/json\r\n", b"").map_err(|e| err!("SoundCloud: {e}"))?;
    match r.code {
        200 => {}
        403 | 404 => return Err(err!("SoundCloud: no existe o es privado")),
        c => return Err(err!("SoundCloud: HTTP {c}")),
    }
    let v: Value = serde_json::from_slice(&r.body).map_err(|_| err!("SoundCloud: respuesta no reconocida"))?;
    let author = text(&v["author_name"]);
    // «Título by Autor»
    let title = text(&v["title"]).map(|t| author.as_ref().and_then(|a| t.strip_suffix(&format!(" by {a}"))).map(String::from).unwrap_or(t));
    Ok((TrackInfo { title, artist: author, codec: "SoundCloud".into(), ..Default::default() }, text(&v["thumbnail_url"])))
}
