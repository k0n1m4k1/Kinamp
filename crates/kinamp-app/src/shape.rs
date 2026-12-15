//! Escrituras complejas para el dibujo de texto (fontdue no da forma ni ordena):
//! - árabe: formas contextuales (Formas de presentación B, U+FE70…U+FEFF, y ligaduras lam-alif);
//! - árabe y hebreo: orden visual de derecha a izquierda simplificado (tramos de dirección; los
//!   números y el texto latino dentro de un párrafo RTL conservan su orden);
//! - devanagari: la «i» breve (ि) se dibuja delante de su consonante. Sin conjuntos (la virama
//!   queda visible): haría falta un motor de formas completo.
//! Con texto latino, cirílico o CJK no hace nada.

use std::borrow::Cow;

/// Forma aislada en Formas de presentación B y número de formas (2 = solo se une por la
/// derecha; 4 = por los dos lados) de U+0621…U+064A. 0 = no tiene formas.
const FORMS: [(u16, u8); 42] = [
    (0xFE80, 1), (0xFE81, 2), (0xFE83, 2), (0xFE85, 2), (0xFE87, 2), (0xFE89, 4), (0xFE8D, 2), // ء…ا
    (0xFE8F, 4), (0xFE93, 2), (0xFE95, 4), (0xFE99, 4), (0xFE9D, 4), (0xFEA1, 4), (0xFEA5, 4), // ب…خ
    (0xFEA9, 2), (0xFEAB, 2), (0xFEAD, 2), (0xFEAF, 2), (0xFEB1, 4), (0xFEB5, 4), (0xFEB9, 4), // د…ص
    (0xFEBD, 4), (0xFEC1, 4), (0xFEC5, 4), (0xFEC9, 4), (0xFECD, 4), // ض…غ
    (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), // U+063B…U+063F
    (0, 0xFF), // ـ (tatweel): une por los dos lados, sin formas
    (0xFED1, 4), (0xFED5, 4), (0xFED9, 4), (0xFEDD, 4), (0xFEE1, 4), (0xFEE5, 4), (0xFEE9, 4), // ف…ه
    (0xFEED, 2), (0xFEEF, 2), (0xFEF1, 4), // و ى ي
];

fn forms(c: char) -> Option<(u16, u8)> {
    let u = c as u32;
    if (0x621..=0x64A).contains(&u) {
        let f = FORMS[(u - 0x621) as usize];
        if f.1 != 0 {
            return Some(f);
        }
    }
    None
}

/// Signos que no cuentan para unir (harakat, alif superíndice).
fn transparent(c: char) -> bool {
    matches!(c as u32, 0x64B..=0x65F | 0x670 | 0x6D6..=0x6ED)
}

fn joins_left(c: char) -> bool {
    forms(c).is_some_and(|f| f.1 == 4 || f.1 == 0xFF)
}

fn joins_right(c: char) -> bool {
    forms(c).is_some_and(|f| f.1 >= 2)
}

pub fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

fn is_ltr(c: char) -> bool {
    c.is_alphanumeric() && !is_rtl(c)
}

/// Formas contextuales (orden lógico).
fn shape_arabic(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let prev_of = |i: usize| s[..i].iter().rev().find(|c| !transparent(**c)).copied();
    let next_of = |i: usize| s[i + 1..].iter().find(|c| !transparent(**c)).copied();
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        let Some((iso, n)) = forms(c) else {
            out.push(c);
            i += 1;
            continue;
        };
        let from_prev = prev_of(i).is_some_and(joins_left);
        // Lam + alif → ligadura.
        if c == '\u{644}'
            && let Some(j) = (i + 1..s.len()).find(|&j| !transparent(s[j]))
            && let Some(lig) = match s[j] {
                '\u{622}' => Some(0xFEF5u32),
                '\u{623}' => Some(0xFEF7),
                '\u{625}' => Some(0xFEF9),
                '\u{627}' => Some(0xFEFB),
                _ => None,
            }
        {
            out.push(char::from_u32(lig + from_prev as u32).unwrap_or(c));
            out.extend(&s[i + 1..j]);
            i = j + 1;
            continue;
        }
        if n == 0xFF {
            out.push(c);
            i += 1;
            continue;
        }
        let to_next = n == 4 && next_of(i).is_some_and(joins_right);
        let off = match (from_prev, to_next) {
            (true, true) => 3,
            (false, true) => 2,
            (true, false) if n >= 2 => 1,
            _ => 0,
        };
        out.push(char::from_u32(iso as u32 + off).unwrap_or(c));
        i += 1;
    }
    out
}

fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => c,
    }
}

fn is_deva(c: char) -> bool {
    matches!(c as u32, 0x900..=0x97F)
}

/// Tiene algo que reordenar o dar forma.
pub fn complex(s: &str) -> bool {
    s.chars().any(|c| is_rtl(c) || is_deva(c))
}

/// Marcas que no se dibujan (controles de dirección, unión).
pub fn zero_width(c: char) -> bool {
    matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069 | 0xFEFF)
}

/// Devanagari: la matra ि (U+093F) va delante del grupo consonántico al que sigue.
fn deva_reorder(s: &[char]) -> Vec<char> {
    let cons = |c: char| matches!(c as u32, 0x915..=0x939 | 0x958..=0x95F);
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    for &c in s {
        if c == '\u{93F}' {
            // Inicio del grupo: consonantes unidas por virama (्) y nukta (़).
            let mut k = out.len();
            while k > 0 {
                let p = out[k - 1];
                if cons(p) || p == '\u{93C}' {
                    k -= 1;
                    if k > 0 && out[k - 1] == '\u{94D}' {
                        k -= 1;
                        continue;
                    }
                    if cons(p) {
                        break;
                    }
                } else {
                    break;
                }
            }
            out.insert(k, c);
        } else {
            out.push(c);
        }
    }
    out
}

/// Texto en orden visual (de izquierda a derecha en pantalla). Sin escrituras complejas, `s`
/// tal cual.
pub fn visual(s: &str) -> Cow<'_, str> {
    if !complex(s) {
        return Cow::Borrowed(s);
    }
    if !s.chars().any(is_rtl) {
        return Cow::Owned(deva_reorder(&s.chars().collect::<Vec<_>>()).into_iter().collect());
    }
    let shaped = shape_arabic(&s.chars().collect::<Vec<_>>());
    // Dirección del párrafo: la del primer carácter fuerte.
    let rtl_par = shaped.iter().find(|c| is_rtl(**c) || is_ltr(**c)).is_some_and(|c| is_rtl(*c));
    // Tramos: true = RTL. Los neutros toman la dirección de sus vecinos si coinciden; si no,
    // la del párrafo.
    let n = shaped.len();
    let strong: Vec<Option<bool>> = shaped.iter().map(|&c| if is_rtl(c) { Some(true) } else if is_ltr(c) { Some(false) } else { None }).collect();
    let mut dir = vec![rtl_par; n];
    for i in 0..n {
        dir[i] = match strong[i] {
            Some(d) => d,
            None => {
                let p = strong[..i].iter().rev().find_map(|x| *x).unwrap_or(rtl_par);
                let q = strong[i + 1..].iter().find_map(|x| *x).unwrap_or(rtl_par);
                if p == q { p } else { rtl_par }
            }
        };
    }
    // Tramos consecutivos de la misma dirección.
    let mut runs: Vec<(bool, Vec<char>)> = Vec::new();
    for (i, &c) in shaped.iter().enumerate() {
        match runs.last_mut() {
            Some((d, v)) if *d == dir[i] => v.push(c),
            _ => runs.push((dir[i], vec![c])),
        }
    }
    for (d, v) in runs.iter_mut() {
        if *d {
            v.reverse();
            for c in v.iter_mut() {
                *c = mirror(*c);
            }
        }
    }
    if rtl_par {
        runs.reverse();
    } else {
        // Párrafo LTR: solo se invierten los tramos RTL (ya hecho).
    }
    Cow::Owned(runs.into_iter().flat_map(|(_, v)| v).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devanagari_short_i() {
        // कि → ि क ; स्थिति → ि स्थ ि त
        assert_eq!(visual("कि"), "\u{93F}क");
        assert_eq!(visual("स्थिति"), "\u{93F}स्थ\u{93F}त");
    }

    #[test]
    fn latin_untouched() {
        assert!(matches!(visual("Hola (1)"), Cow::Borrowed(_)));
    }

    #[test]
    fn arabic_forms_and_order() {
        // «سلام»: س inicial, ل medial, ا final (ligadura lam-alif final), م aislada.
        let v: Vec<char> = visual("سلام").chars().collect();
        // Visual: م, ligadura لا final, س inicial.
        assert_eq!(v, vec!['\u{FEE1}', '\u{FEFC}', '\u{FEB3}']);
        // Números dentro de árabe conservan su orden; el tramo árabe se invierte.
        let v = visual("عدد 128");
        assert!(v.starts_with("128 "), "{v}");
        // Párrafo latino con una palabra árabe: el latín queda a la izquierda.
        let v = visual("Kinamp: سلام");
        assert!(v.starts_with("Kinamp: "), "{v}");
    }
}
