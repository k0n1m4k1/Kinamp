//! Catálogo de emisoras en JSON (distribución `data/emisoras/*.json` + usuario
//! `<config>/emisoras.json`; ver `kinamp-stations`): única fuente del directorio. Se lee la
//! primera vez que se busca (al abrir la ventana Radio, no al arrancar) y se relee si cambia
//! algún fichero. Aporta comunidad, provincia, ciudad y la última comprobación de cada emisora.

use std::path::PathBuf;
use std::sync::Mutex;

use kinamp_core::DirEntry;
use kinamp_stations::{CheckStatus, Entry, Index, Live, fold, parse_iso_utc, user_path};

/// Carpeta de configuración de Kinamp (llega por `configure("kinamp.config_dir", …)`).
pub static CONFIG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// (índice, error de lectura de algún fichero).
fn snapshot() -> (std::sync::Arc<Index>, Option<String>) {
    let user = CONFIG_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref().map(user_path);
    let (ix, _, err) = Live::get().snapshot(user.as_deref());
    (ix, err)
}

/// Otras URLs de la misma emisora según el catálogo (vacío si no es del catálogo).
pub fn alternates(url: &str) -> Vec<String> {
    snapshot().0.alternates(url)
}

/// Código del fichero de emisoras sin país (`data/emisoras/XX.json`; XX está reservado por
/// ISO 3166 para uso propio): el filtro «XX» las muestra.
const NO_COUNTRY: &str = "XX";

fn s(o: &Option<String>) -> &str {
    o.as_deref().unwrap_or("")
}

/// Filtro de lugar: país (código ISO; alias «UK»; o nombre: «España», «Spain», «Japón»…) y/o región (subcadena
/// de comunidad/provincia/ciudad, sin tildes). `None` = sin filtro.
#[derive(Debug, PartialEq)]
struct Place {
    country: Option<String>,
    region: String,
}

/// Código ISO del campo País: nombre o alias («UK» → GB) primero; si no, dos letras tal cual.
fn country_code(name: &str) -> Option<String> {
    let n = name.trim();
    if let Some(c) = crate::radio::country_es(n) {
        return Some(c.to_string());
    }
    (n.len() == 2 && n.chars().all(|c| c.is_ascii_alphabetic())).then(|| n.to_ascii_uppercase())
}

fn parse_place(place: &str) -> Option<Place> {
    let p = place.trim();
    if p.is_empty() {
        return None;
    }
    Some(match p.split_once('/') {
        Some((c, r)) => Place { country: country_code(c), region: fold(r.trim()) },
        None => match country_code(p) {
            Some(c) => Place { country: Some(c), region: String::new() },
            None => Place { country: None, region: fold(p) },
        },
    })
}

fn entry(i: &Entry) -> DirEntry {
    let (com, city) = (s(&i.community), s(&i.city));
    let chk = i.check.as_ref().filter(|c| c.status != CheckStatus::Unknown);
    DirEntry {
        name: s(&i.name).to_string(),
        url: i.url.clone(),
        tags: s(&i.genre).to_string(),
        country: s(&i.country).to_string(),
        region: match (com.is_empty(), city.is_empty()) {
            (false, false) => format!("{com} ({city})"),
            (false, true) => com.to_string(),
            (true, false) => city.to_string(),
            (true, true) => String::new(),
        },
        codec: s(&i.codec).to_ascii_uppercase(),
        bitrate_kbps: i.bitrate,
        // Popularidad (clics en Radio Browser): orden «Popularidad» de la ventana Radio.
        votes: i.clicks.unwrap_or(0),
        check_online: chk.map(|c| c.status == CheckStatus::Ok),
        check_ms: chk.and_then(|c| c.ms),
        check_at: chk.and_then(|c| parse_iso_utc(&c.at)).unwrap_or(0),
    }
}

/// Emisoras del catálogo para `(texto, lugar)`; sin texto ni lugar, todas. Orden: el del
/// catálogo (ficheros de la distribución en orden alfabético, luego altas del usuario). Un
/// JSON roto se informa por stderr (log).
pub fn search(text: &str, place: &str, limit: usize) -> Vec<DirEntry> {
    let (ix, err) = snapshot();
    if let Some(e) = err {
        eprintln!("in_http: catálogo de emisoras: {e}");
    }
    filter(&ix, text, place, limit)
}

pub fn filter(ix: &Index, text: &str, place: &str, limit: usize) -> Vec<DirEntry> {
    let t = fold(text.trim());
    let pl = parse_place(place);
    (0..ix.entries.len())
        .filter(|&i| {
            pl.as_ref().is_none_or(|p| p.country.as_ref().is_none_or(|c| ix.country[i] == *c || (c == NO_COUNTRY && ix.country[i].is_empty())) && (p.region.is_empty() || ix.place[i].contains(&p.region)))
                && (t.is_empty() || ix.key[i].contains(&t) || ix.place[i].contains(&t))
        })
        .take(limit)
        .map(|i| entry(&ix.entries[i]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinamp_stations::Check;

    fn st(name: &str, url: &str, com: &str, city: &str, genre: &str) -> Entry {
        Entry {
            url: url.into(),
            name: Some(name.into()),
            genre: Some(genre.into()),
            country: Some("ES".into()),
            community: Some(com.into()),
            city: Some(city.into()),
            check: Some(Check { status: CheckStatus::Ok, ms: Some(90), at: "2026-12-05T13:25:09Z".into() }),
            ..Default::default()
        }
    }

    #[test]
    fn filters() {
        let mut fr = st("Radio D", "http://d/4", "Île-de-France", "Paris", "Pop");
        fr.country = Some("FR".into());
        let items = Index::build(vec![
            st("Ràdio A", "http://a/1", "Cataluña", "Barcelona", "Pop"),
            st("Radio B", "http://b/2", "Comunitat Valenciana", "València", "Rock"),
            st("Radio C", "http://c/3", "Comunitat Valenciana", "Alicante", "Jazz"),
            fr,
        ]);
        assert_eq!(filter(&items, "", "ES", 100).len(), 3);
        assert_eq!(filter(&items, "", "ES/Valenciana", 100).len(), 2);
        assert_eq!(filter(&items, "", "Cataluna", 100).len(), 1);
        assert_eq!(filter(&items, "rock", "ES", 100).len(), 1);
        assert_eq!(filter(&items, "valencia", "", 100).len(), 2, "texto sin lugar busca también en la ubicación");
        assert_eq!(filter(&items, "", "FR", 100).len(), 1);
        assert_eq!(filter(&items, "", "Francia/paris", 100).len(), 1);
        assert_eq!(filter(&items, "pop", "", 100).len(), 2, "texto sin lugar: todos los países");
        assert!(filter(&items, "", "DE", 100).is_empty());
        let mut nc = st("Radio X", "http://x/9", "", "", "Pop");
        nc.country = None;
        let mut v = items.entries.clone();
        v.push(nc);
        assert_eq!(filter(&Index::build(v), "", "XX", 100).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Radio X"], "XX = sin país");
        assert_eq!(filter(&items, "", "", 100).len(), 4, "sin texto ni lugar: todo el catálogo");
        assert_eq!(filter(&items, "", "", 2).iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Ràdio A", "Radio B"], "orden del catálogo, hasta el límite");
        let e = &filter(&items, "", "ES/Barcelona", 100)[0];
        assert_eq!(e.region, "Cataluña (Barcelona)");
        assert_eq!((e.check_online, e.check_ms, e.check_at), (Some(true), Some(90), 1_796_477_109));
    }

    /// Campo «País/región» → filtro (los casos que antes se traducían a la API de Radio Browser).
    #[test]
    fn place_filters() {
        let p = |c: Option<&str>, r: &str| Some(Place { country: c.map(Into::into), region: r.into() });
        assert_eq!(parse_place(""), None);
        assert_eq!(parse_place("es"), p(Some("ES"), ""));
        assert_eq!(parse_place("España"), p(Some("ES"), ""));
        assert_eq!(parse_place("Spain"), p(Some("ES"), ""));
        assert_eq!(parse_place("españa/Valencia"), p(Some("ES"), "valencia"));
        assert_eq!(parse_place("Cataluña"), p(None, "cataluna"));
        assert_eq!(parse_place("ES/Comunitat Valenciana"), p(Some("ES"), "comunitat valenciana"));
        assert_eq!(parse_place("/Valencia"), p(None, "valencia"));
        assert_eq!(parse_place("UK"), p(Some("GB"), ""), "UK no es código ISO: alias de GB");
        assert_eq!(parse_place("uk/London"), p(Some("GB"), "london"));
        assert_eq!(parse_place("Reino Unido"), p(Some("GB"), ""));
        assert_eq!(parse_place("Japón"), p(Some("JP"), ""));
        assert_eq!(parse_place("Rusia"), p(Some("RU"), ""));
        assert_eq!(parse_place("no"), p(Some("NO"), ""));
    }

    /// Los `data/emisoras/*.json` del repositorio: un fichero por país (`<CC>.json`, `XX.json`
    /// sin país), válidos, cada emisora en el fichero de su país, sin URLs repetidas entre
    /// ficheros (clave `url_key`) y el catálogo combinado ordenado por popularidad.
    #[test]
    fn repo_catalog_parses() {
        use std::collections::HashMap;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data").join(kinamp_stations::DIST_DIR);
        let files = kinamp_stations::dist_files(&dir);
        for (f, min) in [("ES", 2000), ("US", 5000), ("DE", 3000), ("FR", 1000), ("GB", 1000), ("RU", 1000), ("CN", 1000), ("NO", 100), ("JP", 100), ("XX", 100)] {
            assert!(files.iter().any(|p| p.ends_with(format!("{f}.json"))), "falta {f}.json");
            let c = kinamp_stations::load(&dir.join(format!("{f}.json"))).unwrap();
            assert!(c.stations.len() > min, "{f}: {}", c.stations.len());
        }
        assert!(files.len() > 150, "{} ficheros", files.len());
        let mut all = kinamp_stations::Catalog::default();
        let mut seen: HashMap<String, String> = HashMap::new();
        let mut dups = Vec::new();
        for p in &files {
            let stem = p.file_stem().unwrap().to_string_lossy().to_string();
            assert!(stem.len() == 2 && stem.chars().all(|c| c.is_ascii_uppercase()), "nombre no ISO: {}", p.display());
            let c = kinamp_stations::load(p).unwrap();
            for e in &c.stations {
                assert!(e.url.starts_with("http") && e.name.as_deref().is_some_and(|n| !n.trim().is_empty()), "{stem}: {}", e.url);
                let want = (stem != "XX").then_some(stem.as_str());
                assert_eq!(e.country.as_deref(), want, "{stem}: {} en fichero ajeno", e.url);
                // Ni la principal ni las alternativas pueden ser de otra emisora.
                for u in std::iter::once(&e.url).chain(&e.alt) {
                    assert!(u.starts_with("http"), "{stem}: alternativa {u}");
                    if let Some(old) = seen.insert(kinamp_stations::url_key(u), stem.clone()) {
                        dups.push(format!("{u} ({old} y {stem})"));
                    }
                }
            }
            all.stations.extend(c.stations);
        }
        assert!(dups.is_empty(), "{} URLs repetidas entre ficheros: {:?}", dups.len(), &dups[..dups.len().min(5)]);
        let n = all.stations.len();
        let ix = Index::build(kinamp_stations::merge(&all, &kinamp_stations::Catalog::default()));
        assert_eq!(ix.entries.len(), n);
        let v = filter(&ix, "", "", usize::MAX);
        assert_eq!(v.len(), n);
        assert!(v.windows(2).all(|w| w[0].votes >= w[1].votes), "orden por clics descendente");
        let gb = filter(&ix, "", "GB", usize::MAX).len();
        assert!(gb > 1000);
        for alias in ["UK", "uk", "Reino Unido", "United Kingdom", "gran bretaña"] {
            assert_eq!(filter(&ix, "", alias, usize::MAX).len(), gb, "{alias}");
        }
        assert_eq!(filter(&ix, "", "Japón", usize::MAX).len(), filter(&ix, "", "JP", usize::MAX).len());
        assert!(filter(&ix, "", "ES/Valencia", usize::MAX).len() > 50);
        assert!(filter(&ix, "", "XX", usize::MAX).len() > 100, "XX.json: sin país");
    }
}

/// Catálogo real del repositorio (tiempos de carga y búsqueda):
/// `cargo test -p in_http --release live_place -- --ignored --nocapture`.
#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn live_place() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data");
        // SAFETY: test aislado (ignorado, se lanza solo); nadie más lee el entorno a la vez.
        unsafe { std::env::set_var("KINAMP_DATA_DIR", &data) };
        for (t, p) in [("", ""), ("", ""), ("", "ES/Valencia"), ("", "Cataluña"), ("rock", "ES"), ("", "FR"), ("", "UK"), ("", "Japón"), ("jazz", ""), ("", "XX")] {
            let q = kinamp_core::dir_query(t, p);
            let t0 = std::time::Instant::now();
            let v = crate::radio::search(&q, usize::MAX).unwrap();
            let es = v.iter().filter(|e| e.country == "ES").count();
            let chk = v.iter().filter(|e| e.check_online.is_some()).count();
            println!("«{t}» en «{p}»: {} emisoras ({es} ES, {chk} con comprobación) en {:.2} ms; primeras: {:?}", v.len(), t0.elapsed().as_secs_f64() * 1e3, v.iter().take(3).map(|e| format!("{} | {}", e.name, e.region)).collect::<Vec<_>>());
        }
    }
}
