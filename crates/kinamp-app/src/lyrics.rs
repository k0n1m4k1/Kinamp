//! Letras sincronizadas: búsqueda, caché y línea que toca en cada instante.
//!
//! Fuentes, por orden (la primera que tenga letra gana):
//! 0. La elegida a mano en la ventana Info («Otra letra…»): `<config>/letras/<clave>.sel`.
//! 1. `<fichero>.lrc` junto a la pista (mismo nombre).
//! 2. Letra incrustada en las etiquetas (ID3 `USLT`, Vorbis `LYRICS`, MP4 `©lyr`; vía lofty).
//! 3. Caché `<config>/letras/<clave>.lrc` (resultados anteriores de LRCLIB).
//! 4. LRCLIB (`lrclib.net`, gratis y sin clave), si está permitido: se envían título, artista,
//!    álbum y duración. Si no hay letra se anota (`<clave>.none`) y no se vuelve a preguntar
//!    en [`RETRY_DAYS`] días.
//!
//! Una letra sin marcas de tiempo (texto plano) se guarda pero no se muestra sobre la
//! visualización: no se sabe qué línea toca. El desfase por pista (adelantar/retrasar) va en
//! `<config>/letras/desfases.tsv`.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::Duration;

/// Días que se recuerda «sin letra» antes de volver a preguntar a LRCLIB.
pub const RETRY_DAYS: u64 = 7;
const HOST: &str = "lrclib.net";

/// Letra: líneas con su instante (s). `synced = false`: texto plano (instantes a 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<(f64, String)>,
    pub synced: bool,
    pub source: &'static str,
}

/// Interpreta un `.lrc` (o texto plano). Admite varias marcas por línea
/// (`[00:12.00][01:30.50]texto`), `[offset:±ms]`, marcas por palabra (`<00:12.30>`) y
/// etiquetas de cabecera (`[ar:…]`, que se ignoran). `None` si no hay texto.
pub fn parse_lrc(text: &str, source: &'static str) -> Option<Lyrics> {
    let mut offset = 0.0;
    let mut lines: Vec<(f64, String)> = Vec::new();
    let mut plain: Vec<String> = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            let tag = &r[..end];
            if let Some(t) = parse_time(tag) {
                times.push(t);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                offset = v.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
            }
            rest = r[end + 1..].trim_start();
        }
        let words = strip_word_tags(rest);
        if times.is_empty() {
            // Línea sin marca: texto plano (salvo cabeceras `[xx:…]` ya consumidas).
            if !raw.trim_start().starts_with('[') {
                plain.push(words);
            }
        } else {
            for t in times {
                lines.push((t, words.clone()));
            }
        }
    }
    if !lines.is_empty() {
        // `offset` positivo = la letra va antes (convención LRC).
        for l in &mut lines {
            l.0 = (l.0 - offset).max(0.0);
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        return Some(Lyrics { lines, synced: true, source });
    }
    while plain.last().is_some_and(|l| l.is_empty()) {
        plain.pop();
    }
    if plain.iter().all(|l| l.is_empty()) {
        return None;
    }
    Some(Lyrics { lines: plain.into_iter().map(|l| (0.0, l)).collect(), synced: false, source })
}

/// `mm:ss`, `mm:ss.xx` o `mm:ss:xx` → segundos.
fn parse_time(tag: &str) -> Option<f64> {
    let (m, s) = tag.split_once(':')?;
    let m: f64 = m.trim().parse().ok()?;
    let s = s.trim().replacen(':', ".", 1);
    let s: f64 = s.parse().ok()?;
    (m >= 0.0 && (0.0..60.0).contains(&s)).then_some(m * 60.0 + s)
}

fn strip_word_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        match rest[i..].find('>') {
            Some(j) if parse_time(&rest[i + 1..i + j]).is_some() => rest = &rest[i + j + 1..],
            _ => {
                out.push('<');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Avance de la línea siguiente (s): se anuncia en las pausas instrumentales.
const PREVIEW: f64 = 4.0;

impl Lyrics {
    /// Texto para la visualización en el instante `t` (s): línea que se canta y, tras `\n`,
    /// la siguiente. Vacío si no hay nada que mostrar (antes de la primera, pausas largas,
    /// letra sin sincronizar).
    pub fn display_at(&self, t: f64) -> String {
        if !self.synced || self.lines.is_empty() {
            return String::new();
        }
        let i = self.lines.partition_point(|l| l.0 <= t);
        let next = self.lines[i..].iter().find(|l| !l.1.is_empty());
        let near = |l: &(f64, String)| l.0 - t <= PREVIEW;
        let cur = i.checked_sub(1).map(|k| self.lines[k].1.as_str()).unwrap_or("");
        match (cur.is_empty(), next) {
            (false, Some(n)) => format!("{cur}\n{}", n.1),
            (false, None) => cur.to_string(),
            (true, Some(n)) if near(n) => format!("\n{}", n.1),
            _ => String::new(),
        }
    }
}

// ---------------------------------------------------------------- búsqueda

/// Petición: pista y datos para LRCLIB.
#[derive(Debug, Clone)]
pub struct Query {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<f64>,
    pub online: bool,
    /// Petición expresa del usuario: no se tiene en cuenta un «sin letra» reciente.
    pub force: bool,
}

/// Una letra de LRCLIB para elegir.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub text: String,
}

/// Canal de peticiones al hilo de búsqueda y de sus respuestas (ruta, letra).
type Worker = (Sender<Query>, Receiver<(PathBuf, Option<Arc<Lyrics>>)>);

pub struct LyricsService {
    /// Hilo de búsqueda: se crea con la primera consulta (con las letras desactivadas no
    /// existe).
    worker: Option<Worker>,
    pub cache: HashMap<PathBuf, Option<Arc<Lyrics>>>,
    pending: Option<PathBuf>,
    dir: PathBuf,
    offsets: HashMap<PathBuf, f64>,
}

impl LyricsService {
    pub fn new(config_dir: &Path) -> LyricsService {
        let dir = config_dir.join("letras");
        let offsets = load_offsets(&dir.join("desfases.tsv"));
        LyricsService { worker: None, cache: HashMap::new(), pending: None, dir, offsets }
    }

    fn worker(&mut self) -> &Worker {
        let d = self.dir.clone();
        self.worker.get_or_insert_with(|| {
            let (tx, qrx) = channel::<Query>();
            let (rtx, rx) = channel();
            std::thread::Builder::new()
                .name("letras".into())
                .spawn(move || {
                    while let Ok(q) = qrx.recv() {
                        let r = find(&q, &d).map(Arc::new);
                        if rtx.send((q.path, r)).is_err() {
                            break;
                        }
                    }
                })
                .ok();
            (tx, rx)
        })
    }

    /// Letra de `q.path`: `Some(..)` si ya se conoce (puede ser «no hay»), `None` mientras se
    /// busca (la búsqueda se lanza una vez por pista).
    pub fn get(&mut self, q: Query) -> Option<Option<Arc<Lyrics>>> {
        while let Some(Ok((p, r))) = self.worker.as_ref().map(|w| w.1.try_recv()) {
            if self.pending.as_ref() == Some(&p) {
                self.pending = None;
            }
            self.cache.insert(p, r);
        }
        if self.cache.len() > 64 {
            // Sesiones largas: no acumular letras de todas las pistas oídas.
            self.cache.retain(|p, _| *p == q.path);
        }
        if let Some(r) = self.cache.get(&q.path) {
            return Some(r.clone());
        }
        if self.pending.is_none() {
            self.pending = Some(q.path.clone());
            let _ = self.worker().0.send(q);
        }
        None
    }

    /// Olvida la letra de `path` (para buscarla de nuevo, p. ej. tras permitir LRCLIB).
    pub fn forget(&mut self, path: &Path) {
        self.cache.remove(path);
    }

    /// Guarda la letra elegida a mano para `q` (gana a las demás fuentes) y la pone ya.
    pub fn choose(&mut self, q: &Query, text: &str) {
        let _ = std::fs::create_dir_all(&self.dir);
        let _ = std::fs::write(self.dir.join(format!("{}.sel", cache_key(q))), text);
        self.cache.insert(q.path.clone(), parse_lrc(text, "LRCLIB").map(Arc::new));
    }

    pub fn offset(&self, path: &Path) -> f64 {
        self.offsets.get(path).copied().unwrap_or(0.0)
    }

    /// Suma `d` s al desfase de `path` (positivo = la letra va antes) y lo guarda.
    pub fn nudge(&mut self, path: &Path, d: f64) -> f64 {
        let v = ((self.offset(path) + d) * 10.0).round() / 10.0;
        if v.abs() < 0.05 {
            self.offsets.remove(path);
        } else {
            self.offsets.insert(path.to_path_buf(), v);
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let mut s = String::new();
        for (p, o) in &self.offsets {
            s.push_str(&format!("{}\t{o}\n", p.display()));
        }
        let _ = std::fs::write(self.dir.join("desfases.tsv"), s);
        v
    }
}

fn load_offsets(f: &Path) -> HashMap<PathBuf, f64> {
    std::fs::read_to_string(f)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (p, o) = l.rsplit_once('\t')?;
            Some((PathBuf::from(p), o.trim().parse().ok()?))
        })
        .collect()
}

/// Clave de caché: título, artista y duración redondeada (FNV-1a, 64 bit).
fn cache_key(q: &Query) -> String {
    format!("{:016x}", fnv(&format!("{}\t{}\t{}", q.artist.trim().to_lowercase(), q.title.trim().to_lowercase(), q.duration.map(|d| d.round() as i64).unwrap_or(0))))
}

/// FNV-1a de 64 bits.
pub fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Letras que LRCLIB tiene con ese título y artista, primero las de duración más parecida.
pub fn candidates(q: &Query) -> Result<Vec<Candidate>, String> {
    let (code, body) = get(&format!("/api/search?track_name={}&artist_name={}", enc(&q.title), enc(&q.artist))).map_err(|e| e.to_string())?;
    match code {
        200 => Ok(parse_candidates(&body, q.duration)),
        404 => Ok(Vec::new()),
        c => Err(format!("LRCLIB: HTTP {c}")),
    }
}

fn parse_candidates(body: &str, dur: Option<f64>) -> Vec<Candidate> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let mut out: Vec<(i64, Candidate)> = Vec::new();
    for e in v.as_array().into_iter().flatten() {
        let Some(text) = pick(e) else { continue };
        if out.iter().any(|o| o.1.text == text) {
            continue;
        }
        let d = e["duration"].as_f64().unwrap_or(0.0);
        let s = |k: &str| e[k].as_str().unwrap_or("").trim().to_string();
        let synced = e["syncedLyrics"].as_str().is_some_and(|s| !s.trim().is_empty());
        let mut label = format!("{} · {}:{:02}", s("trackName"), d as i64 / 60, d as i64 % 60);
        if !s("albumName").is_empty() {
            label.push_str(&format!(" · {}", s("albumName")));
        }
        if !synced {
            label.push_str(&format!(" · {}", crate::i18n::tr("sin tiempos")));
        }
        out.push((dur.map(|x| (x - d).abs() as i64).unwrap_or(0) + if synced { 0 } else { 1000 }, Candidate { label, text }));
    }
    out.sort_by_key(|o| o.0);
    out.into_iter().take(12).map(|o| o.1).collect()
}

fn find(q: &Query, dir: &Path) -> Option<Lyrics> {
    let key = cache_key(q);
    if let Ok(t) = std::fs::read_to_string(dir.join(format!("{key}.sel"))) {
        return parse_lrc(&t, "LRCLIB");
    }
    let local = !kinamp_core::is_url(&q.path);
    if local {
        let lrc = q.path.with_extension("lrc");
        if let Ok(b) = std::fs::read(&lrc)
            && let Some(l) = parse_lrc(&String::from_utf8_lossy(&b), crate::i18n::n_("fichero .lrc"))
        {
            return Some(l);
        }
        if let Some(l) = embedded(&q.path) {
            return Some(l);
        }
    }
    if q.title.trim().is_empty() {
        return None;
    }
    let (hit, miss) = (dir.join(format!("{key}.lrc")), dir.join(format!("{key}.none")));
    if let Ok(t) = std::fs::read_to_string(&hit) {
        return parse_lrc(&t, "LRCLIB");
    }
    let recent_miss = std::fs::metadata(&miss).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e < Duration::from_secs(RETRY_DAYS * 86400));
    if !q.online || (recent_miss && !q.force) {
        return None;
    }
    let _ = std::fs::create_dir_all(dir);
    match lrclib(q) {
        Ok(Some(text)) => {
            let _ = std::fs::write(&hit, &text);
            let _ = std::fs::remove_file(&miss);
            parse_lrc(&text, "LRCLIB")
        }
        Ok(None) => {
            let _ = std::fs::write(&miss, "");
            None
        }
        Err(e) => {
            crate::dlog!("WARN", "letras: LRCLIB: {e}");
            None
        }
    }
}

fn embedded(p: &Path) -> Option<Lyrics> {
    use lofty::file::TaggedFileExt;
    let f = lofty::read_from_path(p).ok()?;
    f.tags().iter().find_map(|t| t.get_string(&lofty::tag::ItemKey::Lyrics).and_then(|s| parse_lrc(s, crate::i18n::n_("etiquetas"))))
}

// ---------------------------------------------------------------- LRCLIB

use crate::net::enc;

/// Letra de LRCLIB: la sincronizada si la hay, si no la plana. `Ok(None)` = no la tienen.
fn lrclib(q: &Query) -> io::Result<Option<String>> {
    let mut path = format!("/api/get?track_name={}&artist_name={}", enc(&q.title), enc(&q.artist));
    if !q.album.is_empty() {
        path.push_str(&format!("&album_name={}", enc(&q.album)));
    }
    if let Some(d) = q.duration {
        path.push_str(&format!("&duration={}", d.round() as i64));
    }
    let (code, body) = get(&path)?;
    if code == 200
        && let Some(t) = pick(&serde_json::from_str::<serde_json::Value>(&body).unwrap_or_default())
    {
        return Ok(Some(t));
    }
    if code != 200 && code != 404 {
        return Err(io::Error::other(format!("HTTP {code}")));
    }
    // Sin coincidencia exacta (álbum o duración distintos): búsqueda por título y artista,
    // la primera con duración parecida (±4 s) y letra sincronizada; si no, cualquiera.
    let (code, body) = get(&format!("/api/search?track_name={}&artist_name={}", enc(&q.title), enc(&q.artist)))?;
    if code != 200 {
        return if code == 404 { Ok(None) } else { Err(io::Error::other(format!("HTTP {code}"))) };
    }
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let list = v.as_array().cloned().unwrap_or_default();
    let close = |e: &serde_json::Value| match (q.duration, e["duration"].as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 4.0,
        _ => true,
    };
    let best = list.iter().find(|e| close(e) && e["syncedLyrics"].as_str().is_some_and(|s| !s.is_empty())).or_else(|| list.iter().find(|e| close(e)));
    Ok(best.and_then(pick))
}

fn pick(v: &serde_json::Value) -> Option<String> {
    ["syncedLyrics", "plainLyrics"].iter().find_map(|k| v[*k].as_str().filter(|s| !s.trim().is_empty()).map(String::from))
}

/// GET HTTPS a LRCLIB: (código, cuerpo).
fn get(path: &str) -> io::Result<(u16, String)> {
    let r = crate::net::get_once(HOST, path, "application/json")?;
    Ok((r.code, String::from_utf8_lossy(&r.body).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parsing() {
        let t = "[ar:Alguien]\n[offset:500]\n[00:10.00][00:30.50]Estribillo <00:10.50>con marcas\n[00:20.00]Verso\n[00:25.00]\n";
        let l = parse_lrc(t, "x").unwrap();
        assert!(l.synced);
        let times: Vec<f64> = l.lines.iter().map(|x| (x.0 * 100.0).round() / 100.0).collect();
        assert_eq!(times, vec![9.5, 19.5, 24.5, 30.0]);
        assert_eq!(l.lines[0].1, "Estribillo con marcas");
        assert_eq!(l.lines[2].1, "");
        // Texto plano.
        let p = parse_lrc("Una\nDos\n\n", "x").unwrap();
        assert!(!p.synced);
        assert_eq!(p.lines.len(), 2);
        assert!(parse_lrc("[ar:x]\n\n", "x").is_none());
    }

    #[test]
    fn candidates_by_duration() {
        let j = r#"[{"trackName":"T","albumName":"A","duration":250,"syncedLyrics":"[00:01.00]x"},
            {"trackName":"T","albumName":"","duration":200,"plainLyrics":"y"},{"trackName":"T","albumName":"B","duration":203,"syncedLyrics":"[00:02.00]z"},
            {"trackName":"T","duration":203,"syncedLyrics":"[00:02.00]z"},{"trackName":"T","instrumental":true}]"#;
        let c = parse_candidates(j, Some(201.0));
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].label, "T · 3:23 · B");
        assert_eq!(c[2].text, "y");
        assert!(parse_candidates("no json", None).is_empty());
    }

    #[test]
    fn display_lines() {
        let l = parse_lrc("[00:10.00]Uno\n[00:12.00]Dos\n[00:14.00]\n[00:30.00]Tres\n", "x").unwrap();
        assert_eq!(l.display_at(2.0), "");
        assert_eq!(l.display_at(7.0), "\nUno"); // anuncio 4 s antes
        assert_eq!(l.display_at(10.5), "Uno\nDos");
        assert_eq!(l.display_at(12.5), "Dos\nTres");
        assert_eq!(l.display_at(20.0), ""); // pausa larga
        assert_eq!(l.display_at(27.0), "\nTres");
        assert_eq!(l.display_at(40.0), "Tres");
    }

}
