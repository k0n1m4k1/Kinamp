//! Parser de CD-Text (paquetes de 18 B del lead-in, MMC-3 anexo J / Red Book).
//!
//! Paquete: `[tipo, pista|ext<<7, secuencia, pos|bloque<<4|dbcs<<7, texto[12], crc[2]]`.
//! Por tipo (0x80 título, 0x81 intérprete), el texto de todos los paquetes del bloque 0, en
//! orden de secuencia, es una lista de cadenas terminadas en NUL: la primera es de la pista
//! indicada en el primer paquete (0 = disco) y cada NUL pasa a la pista siguiente. Una
//! cadena «\t» = igual que la anterior. Codificación del bloque 0: ISO-8859-1 (los discos
//! DBCS/MS-JIS no se decodifican: se descarta el bloque).

use std::collections::BTreeMap;

pub const PACK_BYTES: usize = 18;
const TYPE_TITLE: u8 = 0x80;
const TYPE_PERFORMER: u8 = 0x81;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CdText {
    /// Pista 0 = disco (álbum / artista del álbum).
    pub titles: BTreeMap<u8, String>,
    pub performers: BTreeMap<u8, String>,
}

fn strings_of(packs: &[[u8; PACK_BYTES]], kind: u8) -> BTreeMap<u8, String> {
    let mut sel: Vec<&[u8; PACK_BYTES]> = packs.iter().filter(|p| p[0] == kind && (p[3] >> 4) & 7 == 0 && p[3] & 0x80 == 0).collect();
    sel.sort_by_key(|p| p[2]);
    let mut out = BTreeMap::new();
    let Some(first) = sel.first() else { return out };
    let mut track = first[1] & 0x7F;
    let mut cur: Vec<u8> = Vec::new();
    let mut prev = String::new();
    for p in &sel {
        for &b in &p[4..16] {
            if b != 0 {
                cur.push(b);
                continue;
            }
            // ISO-8859-1 → Unicode: cada byte es su punto de código.
            let s: String = cur.iter().map(|&c| c as char).collect();
            let s = if s == "\t" { prev.clone() } else { s.trim().to_string() };
            if !cur.is_empty() && !s.is_empty() {
                out.insert(track, s.clone());
            }
            if !cur.is_empty() {
                prev = s;
            }
            cur.clear();
            track = track.saturating_add(1);
        }
    }
    out
}

/// Parsea los descriptores (sin la cabecera de 4 B de READ TOC formato 5).
pub fn parse(descr: &[u8]) -> CdText {
    let packs = descr.as_chunks::<PACK_BYTES>().0;
    CdText { titles: strings_of(packs, TYPE_TITLE), performers: strings_of(packs, TYPE_PERFORMER) }
}
