//! Directorio de emisoras: solo el catálogo JSON ([`crate::catalog`]: distribución
//! `data/emisoras/*.json` + usuario `<config>/emisoras.json`). Sin consultas en vivo: las
//! emisoras de Radio Browser se vuelcan al catálogo, un fichero por país, con
//! `tools/radio_browser/import_all.py`.

use kinamp_core::{DirEntry, Result};

/// Nombre de país (español o inglés, con o sin tildes, sin distinguir mayúsculas) o alias
/// de dos letras que no es código ISO («UK») → código ISO 3166-1 alfa-2 de los ficheros
/// `data/emisoras/<CC>.json`. Los demás códigos de dos letras se usan tal cual.
pub fn country_es(name: &str) -> Option<&'static str> {
    // Claves ya plegadas con `fold` (minúsculas, sin tildes).
    const MAP: &[(&str, &str)] = &[
        ("uk", "GB"), ("reino unido", "GB"), ("gran bretana", "GB"), ("inglaterra", "GB"), ("escocia", "GB"), ("gales", "GB"),
        ("united kingdom", "GB"), ("great britain", "GB"), ("england", "GB"), ("britain", "GB"),
        ("espana", "ES"), ("spain", "ES"), ("francia", "FR"), ("france", "FR"), ("portugal", "PT"), ("alemania", "DE"), ("germany", "DE"),
        ("italia", "IT"), ("italy", "IT"), ("irlanda", "IE"), ("ireland", "IE"), ("andorra", "AD"), ("estados unidos", "US"), ("eeuu", "US"),
        ("usa", "US"), ("united states", "US"), ("mexico", "MX"), ("argentina", "AR"), ("colombia", "CO"), ("chile", "CL"), ("peru", "PE"),
        ("venezuela", "VE"), ("cuba", "CU"), ("marruecos", "MA"), ("morocco", "MA"), ("paises bajos", "NL"), ("holanda", "NL"),
        ("netherlands", "NL"), ("belgica", "BE"), ("belgium", "BE"), ("suiza", "CH"), ("switzerland", "CH"), ("austria", "AT"),
        ("noruega", "NO"), ("norway", "NO"), ("suecia", "SE"), ("sweden", "SE"), ("dinamarca", "DK"), ("denmark", "DK"),
        ("finlandia", "FI"), ("finland", "FI"), ("islandia", "IS"), ("iceland", "IS"), ("polonia", "PL"), ("poland", "PL"),
        ("grecia", "GR"), ("greece", "GR"), ("turquia", "TR"), ("turkey", "TR"), ("rusia", "RU"), ("russia", "RU"), ("ucrania", "UA"),
        ("ukraine", "UA"), ("rumania", "RO"), ("romania", "RO"), ("hungria", "HU"), ("hungary", "HU"), ("chequia", "CZ"),
        ("republica checa", "CZ"), ("czechia", "CZ"), ("china", "CN"), ("japon", "JP"), ("japan", "JP"), ("corea del sur", "KR"),
        ("corea", "KR"), ("south korea", "KR"), ("india", "IN"), ("australia", "AU"), ("nueva zelanda", "NZ"), ("new zealand", "NZ"),
        ("canada", "CA"), ("brasil", "BR"), ("brazil", "BR"), ("uruguay", "UY"), ("paraguay", "PY"), ("bolivia", "BO"), ("ecuador", "EC"),
        ("republica dominicana", "DO"), ("puerto rico", "PR"), ("guatemala", "GT"), ("costa rica", "CR"), ("panama", "PA"),
        ("argelia", "DZ"), ("egipto", "EG"), ("egypt", "EG"), ("sudafrica", "ZA"), ("south africa", "ZA"), ("israel", "IL"),
        ("indonesia", "ID"), ("filipinas", "PH"), ("philippines", "PH"), ("tailandia", "TH"), ("thailand", "TH"), ("vietnam", "VN"),
        ("taiwan", "TW"), ("sin pais", "XX"),
    ];
    let n = kinamp_stations::fold(name.trim());
    MAP.iter().find(|(k, _)| *k == n).map(|(_, c)| *c)
}

/// Emisoras del catálogo para la consulta ([`kinamp_core::dir_query`]: texto y lugar);
/// vacía = todo el catálogo, hasta `limit`, en el orden de los ficheros.
pub fn search(query: &str, limit: usize) -> Result<Vec<DirEntry>> {
    let (text, place) = kinamp_core::split_dir_query(query);
    Ok(crate::catalog::search(text, place, limit))
}
