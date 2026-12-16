//! Todo contra un servidor simulado en este equipo, salvo `live_oembed`.

use super::*;
use std::io::{Read, Write};

pub fn temp(n: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kinamp-sc-{n}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Petición esperada (método y comienzo de la ruta), código, cabeceras y cuerpo de la respuesta.
type Step = (&'static str, u16, &'static str, String);

/// Contesta en orden a las peticiones esperadas (`BASE` = su dirección) y guarda lo recibido.
pub fn server(steps: Vec<Step>) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let (b, lg) = (base.clone(), log.clone());
    std::thread::spawn(move || {
        for (want, code, head, body) in steps {
            let (mut c, _) = l.accept().unwrap();
            let (mut buf, mut got) = ([0u8; 4096], Vec::new());
            let req = loop {
                let n = c.read(&mut buf).unwrap_or(0);
                got.extend_from_slice(&buf[..n]);
                let s = String::from_utf8_lossy(&got).into_owned();
                let len = s.lines().find_map(|l| l.strip_prefix("Content-Length: ")?.parse::<usize>().ok()).unwrap_or(0);
                if n == 0 || s.split_once("\r\n\r\n").is_some_and(|p| p.1.len() >= len) {
                    break s;
                }
            };
            let (code, body) = if req.starts_with(want) { (code, body.replace("BASE", &b)) } else { (500, format!("esperaba {want}")) };
            lock(&lg).push(req);
            let _ = write!(c, "HTTP/1.1 {code} X\r\n{}Content-Length: {}\r\n\r\n{body}", head.replace("BASE", &b), body.len());
        }
    });
    (base, log)
}

/// Plugin contra el servidor simulado, con clave y, si se da, sesión.
fn sc(base: &str, name: &str, session: Option<Token>) -> (SoundCloud, PathBuf) {
    let d = temp(name);
    let s = SoundCloud::new(base, base, base);
    s.configure("kinamp.config_dir", d.to_str().unwrap());
    s.configure("client_id", "ID");
    s.configure("client_secret", "SEC");
    if let Some(t) = session {
        t.save(&s.auth().unwrap().user_file()).unwrap();
    }
    (s, d)
}

fn tok(a: &str) -> Token {
    Token { access: a.into(), refresh: "R1".into(), expires: auth::now() + 3000 }
}

/// Del ejemplo de la especificación OpenAPI.
const TRACK: &str = r#"{"kind":"track","title":"Some title","duration":40000,"genre":"Rock","isrc":null,"label_name":"some label","metadata_artist":"Metro Boomin","created_at":"2019/01/15 15:40:49 +0000","release_day":22,"release_month":8,"release_year":2019,"permalink_url":"https://soundcloud.com/u/t","playback_count":8027,"artwork_url":null,"user":{"username":"Uploader","urn":"soundcloud:users:1"}}"#;

#[test]
fn links() {
    let k = |s: &str| parse(s).map(|p| p.1);
    assert_eq!(parse("https://soundcloud.com/a/b?si=x&utm=1#t=3"), Some(("https://soundcloud.com/a/b".into(), Kind::Track)));
    assert_eq!(parse("http://m.soundcloud.com/a/b/").unwrap().0, "https://soundcloud.com/a/b");
    assert_eq!(k("https://soundcloud.com/a/sets/b"), Some(Kind::List));
    assert_eq!(k("https://soundcloud.com/a/sets/b/s-XyZ"), Some(Kind::List));
    assert_eq!(k("https://soundcloud.com/a/b/s-XyZ"), Some(Kind::Track));
    assert_eq!(k("https://on.soundcloud.com/AbC1"), Some(Kind::Track));
    for s in [
        "https://soundcloud.com/a",
        "https://soundcloud.com/",
        "https://soundcloud.com/a/likes",
        "https://soundcloud.com/discover/sets/x",
        "https://evil.com/a/b",
        "https://soundcloud.com.evil.com/a/b",
        "https://soundcloud.com/a/b c",
    ] {
        assert_eq!(k(s), None, "{s}");
    }
    assert!(PLUGIN.expands(Path::new(api::LIKES)));
}

#[test]
fn my_lists_follow_pages_and_join() {
    let p = |n: &str, t: &str| format!(r#"{{"title":"{n}","permalink_url":"https://soundcloud.com/u/sets/{n}","playlist_type":"{t}","track_count":3,"user":{{"username":"U"}}}}"#);
    let (base, log) = server(vec![
        ("GET /me/playlists?", 200, "", format!(r#"{{"collection":[{}],"next_href":"BASE/me/playlists?cursor=2"}}"#, p("a", ""))),
        ("GET /me/playlists?cursor=2", 200, "", format!(r#"{{"collection":[{}],"next_href":null}}"#, p("b", "album"))),
        ("GET /me/likes/playlists?", 200, "", format!(r#"{{"collection":[{},{}]}}"#, p("a", ""), p("c", ""))),
    ]);
    let (s, d) = sc(&base, "lists", Some(tok("AT")));
    let v = s.search("", 100).unwrap().unwrap();
    assert_eq!(v.iter().map(|e| (e.name.as_str(), e.codec.as_str())).collect::<Vec<_>>(), [("Me gusta", "Lista"), ("a", "Lista"), ("b", "Álbum"), ("c", "Lista")]);
    assert!(lock(&log).iter().all(|r| r.contains("\r\nAuthorization: OAuth AT\r\n")));
    let _ = std::fs::remove_dir_all(d);
}

/// Token rechazado: se renueva una vez (el de renovación cambia y se guarda) y se repite.
#[test]
fn expired_session_is_renewed() {
    let (base, log) = server(vec![
        ("GET /me/playlists?", 401, "", "{}".into()),
        ("POST /oauth/token", 200, "", r#"{"access_token":"A2","refresh_token":"R2","expires_in":3600}"#.into()),
        ("GET /me/playlists?", 200, "", "[]".into()),
        ("GET /me/likes/playlists?", 200, "", r#"{"collection":[]}"#.into()),
    ]);
    let (s, d) = sc(&base, "renew", Some(tok("A1")));
    assert_eq!(s.search("", 10).unwrap().unwrap().len(), 1);
    let l = lock(&log).clone();
    assert!(l[1].contains("grant_type=refresh_token") && l[1].contains("refresh_token=R1") && l[2].contains("OAuth A2"));
    assert_eq!(Token::load(&s.auth().unwrap().user_file()).unwrap().refresh, "R2");
    let _ = std::fs::remove_dir_all(d);
}

/// Buscar sin sesión: token de la aplicación (clave por «Basic»), que se guarda y reutiliza.
#[test]
fn search_without_session() {
    let list = r#"{"title":"L","permalink_url":"https://soundcloud.com/u/sets/l","track_count":1,"user":{"username":"U"}}"#;
    let (base, log) = server(vec![
        ("POST /oauth/token", 200, "", r#"{"access_token":"APP","expires_in":3600}"#.into()),
        ("GET /tracks?q=hola%20ma%C3%B1ana&", 200, "", format!(r#"{{"collection":[{TRACK}]}}"#)),
        ("GET /playlists?q=", 200, "", format!(r#"{{"collection":[{list}]}}"#)),
        ("GET /resolve?url=https%3A%2F%2Fsoundcloud.com%2Fu%2Ft ", 302, "Location: BASE/tracks/1\r\n", String::new()),
        ("GET /tracks/1", 200, "", TRACK.into()),
    ]);
    let (s, d) = sc(&base, "search", None);
    let v = s.search(" hola mañana ", 30).unwrap().unwrap();
    assert_eq!((v[0].name.as_str(), v[0].region.as_str(), v[0].tags.as_str(), v[1].tags.as_str()), ("Some title", "Metro Boomin", "0:40 · Rock", "1 pista"));
    let i = s.details(Path::new("https://soundcloud.com/u/t?si=1")).unwrap().unwrap();
    assert_eq!((i.date.as_deref(), i.label.as_deref(), i.album_artist.as_deref(), i.isrc), (Some("2019-08-22"), Some("some label"), Some("Uploader"), None));
    let l = lock(&log).clone();
    assert!(l[0].contains("Authorization: Basic SUQ6U0VD\r\n") && !l[0].contains("client_secret"));
    assert_eq!(l.len(), 5);
    let _ = std::fs::remove_dir_all(d);
}

/// El token nunca sale hacia otro sitio, aunque lo diga la respuesta.
#[test]
fn token_stays_in_the_api() {
    let (base, _) = server(vec![("GET /resolve", 302, "Location: https://example.com/robar\r\n", String::new())]);
    let (s, d) = sc(&base, "leak", Some(tok("AT")));
    let e = s.read_info(Path::new("https://soundcloud.com/u/t"), &InputConfig::default()).unwrap_err();
    assert!(e.to_string().contains("dirección inesperada"), "{e}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn expand_fills_the_playlist_without_more_requests() {
    let (base, log) = server(vec![
        ("GET /resolve?url=", 302, "Location: BASE/playlists/9\r\n", String::new()),
        ("GET /playlists/9 ", 200, "", r#"{"kind":"playlist","urn":"soundcloud:playlists:9"}"#.into()),
        ("GET /playlists/soundcloud%3Aplaylists%3A9/tracks?", 200, "", format!("[{TRACK}]")),
    ]);
    let (s, d) = sc(&base, "expand", Some(tok("AT")));
    let v = s.expand(Path::new("https://soundcloud.com/u/sets/l")).unwrap().unwrap();
    assert_eq!(v.len(), 1);
    let i = s.read_info(Path::new(&v[0].url), &InputConfig::default()).unwrap();
    assert_eq!((i.duration, lock(&log).len()), (Some(40.0), 3));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn logout_revokes_and_forgets() {
    let (base, log) = server(vec![("POST /disconnect", 204, "", String::new())]);
    let (s, d) = sc(&base, "logout", Some(tok("AT")));
    assert_eq!(s.settings().len(), 5);
    s.configure("logout_now", "run");
    assert!(lock(&log)[0].contains("OAuth AT"));
    assert_eq!(s.settings().len(), 4);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn without_key() {
    let (base, _) = server(vec![("GET /oembed?format=json&url=https%3A%2F%2Fsoundcloud.com%2Fu%2Ft ", 200, "", r#"{"title":"Tema by Autor","author_name":"Autor","thumbnail_url":null}"#.into())]);
    let s = SoundCloud::new(&base, &base, &base);
    assert!(s.search("x", 5).unwrap().unwrap_err().to_string().contains("Client ID"));
    assert!(s.artist(Path::new("https://soundcloud.com/u/t")).is_none());
    let i = s.read_info(Path::new("https://soundcloud.com/u/t"), &InputConfig::default()).unwrap();
    assert_eq!((i.title.as_deref(), i.artist.as_deref()), (Some("Tema"), Some("Autor")));
    assert!(s.open(Path::new("https://soundcloud.com/u/t"), &InputConfig::default()).is_err());
}

/// Red real, sin clave (oEmbed y portada). `--ignored`.
#[test]
#[ignore]
fn live_oembed() {
    let i = PLUGIN.details(Path::new("https://soundcloud.com/forss/flickermood")).unwrap().unwrap();
    println!("{i:?}");
    assert!(i.title.is_some() && i.cover.is_some());
}
