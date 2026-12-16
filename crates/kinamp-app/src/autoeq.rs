//! Corrección de auriculares de AutoEq (https://github.com/jaakkopasanen/AutoEq, MIT): índice de
//! modelos medidos y sus filtros paramétricos, en el formato de Equalizer APO.
//!
//! Solo se descarga cuando el usuario busca un modelo: el índice (≈ 0,85 MB, se guarda 30 días en
//! la carpeta de configuración) y, al elegir uno, su fichero de filtros. La búsqueda es local: a
//! GitHub solo llega qué fichero se pide. También se lee un fichero propio.

use std::time::Duration;

use kinamp_dsp::{Band, BandType};

use crate::net;

const BASE: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results";
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);
/// Quién midió: de más a menos contrastado (criterio del propio proyecto); el resto, detrás.
const SOURCES: [&str; 3] = ["oratory1990", "crinacle", "Rtings"];

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub name: String,
    /// Quién lo midió y con qué.
    pub source: String,
    path: String,
    key: String,
}

/// Curva leída: preamplificación (dB) y bandas.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub preamp: f64,
    pub bands: Vec<Band>,
}

/// Líneas `- [Modelo](./ruta) by quién on equipo`.
fn parse_index(t: &str) -> Vec<Model> {
    t.lines()
        .filter_map(|l| {
            let (name, rest) = l.strip_prefix("- [")?.split_once("](./")?;
            let (path, source) = rest.rsplit_once(") by ")?;
            Some(Model { name: name.into(), source: source.trim().into(), path: path.into(), key: norm(name) })
        })
        .collect()
}

/// Índice completo: el guardado si es reciente; si no, se descarga (y, sin red, vale el viejo).
pub fn index() -> Result<Vec<Model>, String> {
    let file = crate::config::config_dir().join("autoeq.md");
    let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e < KEEP);
    let saved = || std::fs::read_to_string(&file).ok().map(|t| parse_index(&t)).filter(|v| !v.is_empty());
    if fresh && let Some(v) = saved() {
        return Ok(v);
    }
    match fetch(&format!("{BASE}/INDEX.md")) {
        Ok(t) => {
            let v = parse_index(&t);
            if v.is_empty() {
                return Err("índice de AutoEq no reconocido".into());
            }
            let _ = std::fs::write(&file, t);
            Ok(v)
        }
        Err(e) => saved().ok_or(e),
    }
}

fn fetch(url: &str) -> Result<String, String> {
    let r = net::get(url, "text/plain").map_err(|e| e.to_string())?;
    if r.code != 200 {
        return Err(format!("HTTP {}", r.code));
    }
    Ok(String::from_utf8_lossy(&r.body).into_owned())
}

/// Minúsculas, con un espacio entre palabras y sin signos («AH-D600 (2020)» → «ah d600 2020»).
fn norm(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Posiciones de los modelos que contienen todas las palabras, los más parecidos primero.
pub fn search(all: &[Model], query: &str) -> Vec<usize> {
    let q = norm(query);
    let words: Vec<&str> = q.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    // Sin espacios, para que «hd600» encuentre «HD 600». Primero los que tienen cada palabra al
    // principio de una suya: «hd 600» no es «AH-D600».
    let has = |k: &str| {
        let k = k.replace(' ', "");
        words.iter().all(|w| k.contains(w))
    };
    let starts = |k: &str| {
        let from: Vec<String> = std::iter::once(0).chain(k.match_indices(' ').map(|x| x.0 + 1)).map(|i| k[i..].replace(' ', "")).collect();
        words.iter().all(|w| from.iter().any(|x| x.starts_with(w)))
    };
    let mut v: Vec<(bool, usize, usize, usize)> = all
        .iter()
        .enumerate()
        .filter(|(_, m)| has(&m.key))
        .map(|(i, m)| (!starts(&m.key), m.key.len(), SOURCES.iter().position(|s| m.source.starts_with(s)).unwrap_or(SOURCES.len()), i))
        .collect();
    v.sort();
    v.into_iter().map(|x| x.3).collect()
}

/// Descarga los filtros de un modelo.
pub fn curve(m: &Model) -> Result<Curve, String> {
    let file = m.path.rsplit('/').next().unwrap_or(&m.path);
    parse(&fetch(&format!("{BASE}/{}/{file}%20ParametricEQ.txt", m.path))?).ok_or_else(|| "filtros de AutoEq no reconocidos".into())
}

/// Fichero de filtros de AutoEq, Equalizer APO o Peace: `Preamp: -6.3 dB` y
/// `Filter 1: ON PK Fc 105 Hz Gain 6.5 dB Q 0.70`. `None` si no hay ninguna banda.
pub fn parse(t: &str) -> Option<Curve> {
    let mut c = Curve { preamp: 0.0, bands: Vec::new() };
    for l in t.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        let after = |k: &str| w.iter().position(|x| x.eq_ignore_ascii_case(k)).and_then(|i| w.get(i + 1)).and_then(|v| v.replace(',', ".").parse::<f64>().ok()).filter(|v| v.is_finite());
        if w.first().is_some_and(|x| x.eq_ignore_ascii_case("Preamp:")) {
            c.preamp = after("Preamp:").unwrap_or(0.0).clamp(-24.0, 24.0);
            continue;
        }
        if !w.first().is_some_and(|x| x.eq_ignore_ascii_case("Filter") || x.eq_ignore_ascii_case("Filter:")) {
            continue;
        }
        let Some(on) = w.iter().position(|x| x.eq_ignore_ascii_case("ON")) else { continue };
        let kind = match w.get(on + 1).map(|k| k.to_ascii_uppercase()).as_deref() {
            Some("PK" | "PEQ" | "MODAL") => BandType::Peak,
            Some("LS" | "LSC" | "LSQ") => BandType::LowShelf,
            Some("HS" | "HSC" | "HSQ") => BandType::HighShelf,
            Some("LP" | "LPQ") => BandType::LowPass,
            Some("HP" | "HPQ") => BandType::HighPass,
            Some("NO") => BandType::Notch,
            Some("BP") => BandType::BandPass,
            _ => continue,
        };
        let Some(freq) = after("Fc") else { continue };
        c.bands.push(Band {
            kind,
            freq: freq.clamp(10.0, 24000.0),
            gain_db: after("Gain").unwrap_or(0.0).clamp(-24.0, 24.0),
            q: after("Q").unwrap_or(std::f64::consts::FRAC_1_SQRT_2).clamp(0.1, 40.0),
            enabled: true,
        });
    }
    (!c.bands.is_empty()).then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_filters() {
        let c = parse("Preamp: -6.3 dB\r\nFilter 1: ON LSC Fc 105 Hz Gain 6.5 dB Q 0.70\r\nFilter 2: OFF PK Fc 125 Hz Gain -2.7 dB Q 0.55\nFilter 3: ON PK Fc 8445 Hz Gain 3.3 dB Q 1.61\n").unwrap();
        assert_eq!(c.preamp, -6.3);
        assert_eq!(c.bands.len(), 2);
        assert_eq!((c.bands[0].kind, c.bands[0].freq, c.bands[0].gain_db, c.bands[0].q), (BandType::LowShelf, 105.0, 6.5, 0.7));
        assert_eq!(c.bands[1].kind, BandType::Peak);
        assert_eq!(parse("hola\nFilter 1: ON None\n"), None);
    }

    #[test]
    fn finds_models() {
        let v = parse_index(
            "# Index\n- [Sennheiser HD 600 (2020)](./crinacle/GRAS%20over-ear/Sennheiser%20HD%20600%20(2020)) by crinacle on GRAS\n- [Sennheiser HD 600](./Filk/over-ear/Sennheiser%20HD%20600) by Filk\n- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990\n- [Denon AH-D600](./oratory1990/over-ear/Denon%20AH-D600) by oratory1990\n",
        );
        assert_eq!(v.len(), 4);
        assert_eq!(v[0].path, "crinacle/GRAS%20over-ear/Sennheiser%20HD%20600%20(2020)");
        for q in ["hd 600", "HD600", "600 hd"] {
            assert_eq!(search(&v, q), [2, 1, 0, 3], "{q}");
        }
        assert_eq!(search(&v, "ah-d600"), [3]);
        assert_eq!(search(&v, "sennheiser hd600 2020"), [0]);
        assert!(search(&v, "hd 650").is_empty() && search(&v, " ").is_empty());
    }

    #[test]
    #[ignore = "red: GitHub"]
    fn live() {
        let all = parse_index(&fetch(&format!("{BASE}/INDEX.md")).unwrap());
        assert!(all.len() > 5000, "{}", all.len());
        let i = search(&all, "sennheiser hd 600")[0];
        assert_eq!((all[i].name.as_str(), all[i].source.as_str()), ("Sennheiser HD 600", "oratory1990"));
        let c = curve(&all[i]).unwrap();
        println!("{c:?}");
        assert!(c.bands.len() >= 5 && c.preamp < 0.0);
    }
}
