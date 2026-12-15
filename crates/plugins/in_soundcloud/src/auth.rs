//! Sesión de SoundCloud: OAuth 2.1 con PKCE en el navegador (datos del usuario) o «client
//! credentials» (solo lo público: buscar y resolver enlaces). Guía oficial:
//! https://developers.soundcloud.com/docs/api/guide
//!
//! SoundCloud trata a todos los clientes como confidenciales: hace falta el `client_secret`, que
//! no puede ir en un programa de código abierto. Cada usuario pone los suyos (requiere Artist Pro).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use graviola::hashing::{Hash, Sha256};
use kinamp_core::{Result, err};
use scrobble_common::enc;
use serde_json::{Value, json};

use crate::net;

const PORT: u16 = 8897;
/// Dirección de retorno que el usuario registra en su aplicación de SoundCloud (idéntica).
pub const REDIRECT: &str = "http://127.0.0.1:8897/callback";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Token {
    pub access: String,
    pub refresh: String,
    /// Caducidad (segundos Unix).
    pub expires: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Token {
    /// Con un minuto de margen.
    pub fn fresh(&self) -> bool {
        !self.access.is_empty() && self.expires > now() + 60
    }

    fn parse(body: &str, old_refresh: &str) -> Option<Token> {
        let v: Value = serde_json::from_str(body).ok()?;
        // Va a una cabecera HTTP: nada de controles.
        let access = v["access_token"].as_str().filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))?.to_string();
        let refresh = v["refresh_token"].as_str().unwrap_or(old_refresh).to_string();
        Some(Token { access, refresh, expires: now() + v["expires_in"].as_u64().unwrap_or(3600) })
    }

    pub fn load(p: &Path) -> Option<Token> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
        Some(Token { access: v["access"].as_str()?.into(), refresh: v["refresh"].as_str().unwrap_or("").into(), expires: v["expires"].as_u64().unwrap_or(0) })
    }

    /// Escribe en un temporal y renombra: el `refresh_token` es de un solo uso y perderlo a medias
    /// obligaría a iniciar sesión otra vez.
    pub fn save(&self, p: &Path) -> std::io::Result<()> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = p.with_extension("tmp");
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        o.open(&tmp)?.write_all(json!({"access": self.access, "refresh": self.refresh, "expires": self.expires}).to_string().as_bytes())?;
        std::fs::rename(tmp, p)
    }
}

pub struct Keys {
    pub id: String,
    pub secret: String,
}

pub struct Auth {
    /// `https://secure.soundcloud.com` (otro en los tests).
    pub base: String,
    pub dir: PathBuf,
}

pub fn b64(d: &[u8], url: bool) -> String {
    let a: &[u8; 64] = if url { b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_" } else { b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/" };
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                s.push(a[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else if !url {
                s.push('=');
            }
        }
    }
    s
}

/// Reto PKCE «S256» de un verificador.
pub fn challenge(verifier: &str) -> String {
    b64(Sha256::hash(verifier.as_bytes()).as_ref(), true)
}

fn random() -> Result<String> {
    if !net::cpu_ok() {
        return Err(err!("HTTPS no disponible en esta CPU (requisito de graviola)"));
    }
    let mut b = [0u8; 32];
    graviola::random::fill(&mut b).map_err(|_| err!("SoundCloud: el sistema no da números aleatorios"))?;
    Ok(b64(&b, true))
}

fn form(f: &[(&str, &str)]) -> String {
    f.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

/// Parámetros de la petición que hace el navegador al volver: `GET /callback?code=…&state=…`.
fn params(line: &str) -> Option<Vec<(String, String)>> {
    let q = line.strip_prefix("GET /callback?")?.split(' ').next()?;
    Some(
        q.split('&')
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (k.to_string(), unenc(v))
            })
            .collect(),
    )
}

fn unenc(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                o.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?'));
                i += 2;
            }
            b'+' => o.push(b' '),
            c => o.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Espera la vuelta del navegador. Las peticiones ajenas (icono de la página, otro `state`) se
/// contestan y se ignoran.
fn wait_code(l: &TcpListener, state: &str, timeout: Duration) -> Result<String> {
    l.set_nonblocking(true).map_err(|e| err!("SoundCloud: {e}"))?;
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        let Ok((mut c, _)) = l.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_secs(3)));
        let (mut buf, mut n) = ([0u8; 8192], 0);
        while n < buf.len() && !buf[..n].windows(2).any(|w| w == b"\r\n") {
            match c.read(&mut buf[n..]) {
                Ok(k) if k > 0 => n += k,
                _ => break,
            }
        }
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let p = params(req.lines().next().unwrap_or("")).unwrap_or_default();
        let get = |k: &str| p.iter().find(|x| x.0 == k).map(|x| x.1.clone());
        let ours = get("state").as_deref() == Some(state);
        let (code, text) = match (ours, get("code"), get("error")) {
            (true, Some(_), _) => ("200 OK", "Kinamp: sesión iniciada. Puede cerrar esta pestaña."),
            (true, None, _) => ("200 OK", "Kinamp: no se ha autorizado el acceso. Puede cerrar esta pestaña."),
            _ => ("404 Not Found", "Kinamp"),
        };
        let _ = c.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes());
        if ours {
            return get("code").filter(|c| !c.is_empty()).ok_or_else(|| err!("SoundCloud: no se ha autorizado el acceso"));
        }
    }
    Err(err!("SoundCloud: inicio de sesión no completado en {} min; vuelva a intentarlo", timeout.as_secs() / 60))
}

fn open_browser(url: &str) {
    // `explorer <url>` puede abrir Documentos si la dirección lleva parámetros.
    #[cfg(windows)]
    let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(windows))]
    scrobble_common::open_url(url);
}

impl Auth {
    /// Sesión del usuario.
    pub fn user_file(&self) -> PathBuf {
        self.dir.join("session.json")
    }
    /// Token de la aplicación (sin usuario).
    pub fn app_file(&self) -> PathBuf {
        self.dir.join("app.json")
    }

    fn token(&self, head: &str, f: &[(&str, &str)], old_refresh: &str) -> Result<Token> {
        let head = format!("Accept: application/json; charset=utf-8\r\nContent-Type: application/x-www-form-urlencoded\r\n{head}");
        let r = net::request("POST", &format!("{}/oauth/token", self.base), &head, form(f).as_bytes()).map_err(|e| err!("SoundCloud: {e}"))?;
        match r.code {
            200 | 201 => Token::parse(&r.text(), old_refresh).ok_or_else(|| err!("SoundCloud: respuesta de autorización no reconocida")),
            400 | 401 => Err(err!("SoundCloud no acepta la clave o la sesión (HTTP {}): revise el Client ID y el Client Secret o inicie sesión de nuevo", r.code)),
            429 => Err(err!("SoundCloud: demasiadas peticiones; vuelva a intentarlo más tarde")),
            c => Err(err!("SoundCloud: HTTP {c}")),
        }
    }

    pub fn authorize_url(&self, k: &Keys, challenge: &str, state: &str) -> String {
        let q = form(&[("client_id", &k.id), ("redirect_uri", REDIRECT), ("response_type", "code"), ("code_challenge", challenge), ("code_challenge_method", "S256"), ("state", state)]);
        format!("{}/authorize?{q}", self.base)
    }

    /// Inicio de sesión en el navegador (bloquea hasta que el usuario acepta o vence el plazo).
    pub fn login(&self, k: &Keys) -> Result<Token> {
        let l = TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| err!("SoundCloud: el puerto local {PORT} (retorno del inicio de sesión) está ocupado por otro programa: {e}"))?;
        self.login_with(k, &l, LOGIN_TIMEOUT, open_browser)
    }

    fn login_with(&self, k: &Keys, l: &TcpListener, timeout: Duration, open: impl FnOnce(&str)) -> Result<Token> {
        let (verifier, state) = (random()?, random()?);
        open(&self.authorize_url(k, &challenge(&verifier), &state));
        let code = wait_code(l, &state, timeout)?;
        let t = self.token("", &[("grant_type", "authorization_code"), ("client_id", &k.id), ("client_secret", &k.secret), ("redirect_uri", REDIRECT), ("code_verifier", &verifier), ("code", &code)], "")?;
        self.keep(&t, &self.user_file());
        Ok(t)
    }

    fn keep(&self, t: &Token, p: &Path) {
        if let Err(e) = t.save(p) {
            eprintln!("in_soundcloud: no se pudo guardar la sesión: {e}");
        }
    }

    pub fn refresh(&self, k: &Keys, t: &Token, file: &Path) -> Result<Token> {
        let n = self.token("", &[("grant_type", "refresh_token"), ("client_id", &k.id), ("client_secret", &k.secret), ("redirect_uri", REDIRECT), ("refresh_token", &t.refresh)], &t.refresh)?;
        self.keep(&n, file);
        Ok(n)
    }

    /// Token de aplicación. Límite de SoundCloud: 50 cada 12 h; por eso se guarda y se renueva.
    pub fn app(&self, k: &Keys) -> Result<Token> {
        let basic = format!("Authorization: Basic {}\r\n", b64(format!("{}:{}", k.id, k.secret).as_bytes(), false));
        let t = self.token(&basic, &[("grant_type", "client_credentials")], "")?;
        self.keep(&t, &self.app_file());
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_and_base64() {
        // Vector de RFC 7636, apéndice B.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        // Ejemplo de la guía de SoundCloud.
        assert_eq!(b64(b"my_client_id:my_client_secret", false), "bXlfY2xpZW50X2lkOm15X2NsaWVudF9zZWNyZXQ=");
        assert_eq!((b64(b"a", false), b64(b"a", true)), ("YQ==".into(), "YQ".into()));
        let (a, b) = (random().unwrap(), random().unwrap());
        assert!(a != b && a.len() == 43);
    }

    #[test]
    fn callback_params() {
        let p = params("GET /callback?code=a%2Bb&state=x HTTP/1.1").unwrap();
        assert_eq!(p, [("code".into(), "a+b".into()), ("state".into(), "x".into())]);
        assert!(params("GET /favicon.ico HTTP/1.1").is_none());
        assert_eq!(unenc("100%"), "100%");
        assert_eq!(unenc("%C3%A1%zz"), "á%zz");
    }

    /// Inicio de sesión completo contra un servidor simulado: un `state` ajeno no vale.
    #[test]
    fn login_flow() {
        let (base, log) = crate::tests::server(vec![("POST /oauth/token", 200, "", r#"{"access_token":"AT","refresh_token":"RT","expires_in":3599,"scope":""}"#.into())]);
        let dir = crate::tests::temp("login");
        let a = Auth { base, dir: dir.clone() };
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let k = Keys { id: "ID".into(), secret: "S&C".into() };
        let t = a
            .login_with(&k, &l, Duration::from_secs(10), |url| {
                assert!(url.contains("/authorize?client_id=ID&redirect_uri=http%3A%2F%2F127.0.0.1%3A8897%2Fcallback&response_type=code&code_challenge="));
                assert!(url.contains("code_challenge_method=S256") && !url.contains("S%26C"));
                let state = url.rsplit_once("state=").unwrap().1.to_string();
                std::thread::spawn(move || {
                    for s in ["otro", &state] {
                        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                        write!(c, "GET /callback?code=C{s}&state={s} HTTP/1.1\r\n\r\n").unwrap();
                        let mut o = String::new();
                        c.read_to_string(&mut o).unwrap();
                        assert_eq!(o.contains("200 OK"), s != "otro");
                    }
                });
            })
            .unwrap();
        assert_eq!((t.access.as_str(), t.refresh.as_str()), ("AT", "RT"));
        assert!(t.fresh());
        assert_eq!(Token::load(&a.user_file()), Some(t));
        let body = log.lock().unwrap()[0].clone();
        assert!(body.contains("grant_type=authorization_code") && body.contains("client_secret=S%26C") && body.contains("code_verifier=") && !body.contains("code=Cotro"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
