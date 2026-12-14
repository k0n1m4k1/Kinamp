//! Rasteriza lo que suena en un mapa de cobertura (1 B/px, `TITLE_W`×`TITLE_H`) que los efectos
//! leen de un búfer de almacenamiento (`title_at` en `shaders/fx/common.glsl`).
//!
//! Dos líneas, centradas: arriba el artista (más pequeño, letra fina) y debajo el título (negrita).
//! El texto se separa por `\n`, « – », « — » o « - » (el primero que aparezca). Sin artista, el
//! título ocupa todo el mapa. Cada línea se reduce hasta que cabe entera; solo si aun así no cabe
//! (textos muy largos) se corta con «…».

use crate::gpu::{LYRIC_H, LYRIC_SPLIT, LYRIC_W, TITLE_H, TITLE_W};

/// Fila del mapa donde empieza la línea del título cuando hay artista.
pub const SPLIT: usize = 96;
/// Altura de letra preferida y mínima (px del mapa): artista, título con artista, título solo.
const ARTIST_PX: (f32, f32) = (70.0, 28.0);
const TITLE_PX: (f32, f32) = (124.0, 40.0);
const ALONE_PX: (f32, f32) = (150.0, 44.0);
/// Margen horizontal (px del mapa).
const MARGIN: f32 = 12.0;

pub struct TitleFont {
    bold: fontdue::Font,
    light: Option<fontdue::Font>,
}

fn load(names: &[&str]) -> Option<fontdue::Font> {
    let paths: Vec<std::path::PathBuf> = if cfg!(windows) {
        let d = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        names.iter().map(|f| d.join(f)).collect()
    } else {
        names.iter().map(|f| f.into()).collect()
    };
    paths.iter().find_map(|p| std::fs::read(p).ok()).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
}

/// Separa «artista – título». `None` de artista si no hay separador.
pub fn split(text: &str) -> (Option<&str>, &str) {
    let text = text.trim();
    for sep in ["\n", " – ", " — ", " - "] {
        if let Some((a, t)) = text.split_once(sep) {
            let (a, t) = (a.trim(), t.trim());
            if !a.is_empty() && !t.is_empty() {
                return (Some(a), t);
            }
        }
    }
    (None, text)
}

impl TitleFont {
    pub fn load() -> Option<TitleFont> {
        let (bold, light): (&[&str], &[&str]) = if cfg!(windows) {
            (&["segoeuib.ttf", "arialbd.ttf", "tahomabd.ttf", "segoeui.ttf", "arial.ttf"], &["segoeuisl.ttf", "segoeuil.ttf", "segoeui.ttf", "arial.ttf"])
        } else {
            (
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                    "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                    "/Library/Fonts/Arial Bold.ttf",
                ],
                &[
                    "/usr/share/fonts/truetype/ubuntu/Ubuntu-L.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans-ExtraLight.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/usr/share/fonts/TTF/DejaVuSans.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    "/System/Library/Fonts/Supplemental/Arial.ttf",
                ],
            )
        };
        Some(TitleFont { bold: load(bold)?, light: load(light) })
    }

    /// Dibuja `text` en `out` (se vacía antes). Devuelve (ancho usado en px del mapa, fila
    /// donde empieza el título: 0 si no hay línea de artista). (0, 0) si no hay texto.
    pub fn render(&self, text: &str, out: &mut [u8]) -> (f32, f32) {
        out.fill(0);
        let (artist, title) = split(text);
        if title.is_empty() {
            return (0.0, 0.0);
        }
        let light = self.light.as_ref().unwrap_or(&self.bold);
        let avail = TITLE_W as f32 - 2.0 * MARGIN;
        let mut lines: Vec<(&fontdue::Font, String, f32, (usize, usize))> = Vec::new();
        if let Some(a) = artist {
            let (s, px) = fit(light, a, ARTIST_PX, avail);
            lines.push((light, s, px, (0, SPLIT)));
            let (s, px) = fit(&self.bold, title, TITLE_PX, avail);
            lines.push((&self.bold, s, px, (SPLIT, TITLE_H)));
        } else {
            let (s, px) = fit(&self.bold, title, ALONE_PX, avail);
            lines.push((&self.bold, s, px, (0, TITLE_H)));
        }
        let used = lines.iter().map(|(f, s, px, _)| width(f, s, *px)).fold(0.0f32, f32::max) + 2.0 * MARGIN;
        for (f, s, px, band) in &lines {
            let x0 = ((used - width(f, s, *px)) / 2.0).max(MARGIN);
            draw(f, s, *px, x0, *band, out);
        }
        (used.min(TITLE_W as f32), if artist.is_some() { SPLIT as f32 } else { 0.0 })
    }
}

impl TitleFont {
    /// Letra en `out` (`LYRIC_W`×`LYRIC_H`, se vacía antes): `text` = línea que se canta y,
    /// tras `\n`, la siguiente (más pequeña, fina). Devuelve el ancho usado (0 = nada).
    pub fn render_lyric(&self, text: &str, out: &mut [u8]) -> f32 {
        out.fill(0);
        let (cur, next) = text.split_once('\n').unwrap_or((text, ""));
        let (cur, next) = (cur.trim(), next.trim());
        if cur.is_empty() && next.is_empty() {
            return 0.0;
        }
        // Las dos en negrita: la fina no se lee en la ventana acoplada (media resolución).
        let avail = LYRIC_W as f32 - 2.0 * MARGIN;
        let mut lines: Vec<(&fontdue::Font, String, f32, (usize, usize))> = Vec::new();
        if !cur.is_empty() {
            let (s, px) = fit(&self.bold, cur, (78.0, 30.0), avail);
            lines.push((&self.bold, s, px, (0, LYRIC_SPLIT)));
        }
        if !next.is_empty() {
            let (s, px) = fit(&self.bold, next, (54.0, 24.0), avail);
            lines.push((&self.bold, s, px, (LYRIC_SPLIT, LYRIC_H)));
        }
        let used = lines.iter().map(|(f, s, px, _)| width(f, s, *px)).fold(0.0f32, f32::max) + 2.0 * MARGIN;
        for (f, s, px, band) in &lines {
            let x0 = ((used - width(f, s, *px)) / 2.0).max(MARGIN);
            draw(f, s, *px, x0, *band, out);
        }
        used.min(LYRIC_W as f32)
    }
}

// `draw` indexa con TITLE_W: el mapa de la letra tiene el mismo ancho.
const _: () = assert!(LYRIC_W == TITLE_W);

fn width(f: &fontdue::Font, s: &str, px: f32) -> f32 {
    s.chars().map(|c| f.metrics(c, px).advance_width).sum()
}

/// Reduce la letra (de `px.0` hasta `px.1`) para que `text` quepa en `avail`; si no, corta con «…».
fn fit(f: &fontdue::Font, text: &str, px: (f32, f32), avail: f32) -> (String, f32) {
    let w = width(f, text, px.0);
    let size = if w > avail { (px.0 * avail / w).max(px.1) } else { px.0 };
    if width(f, text, size) <= avail {
        return (text.into(), size);
    }
    let ell = width(f, "…", size);
    let mut acc = 0.0;
    let mut cut = String::new();
    for c in text.chars() {
        let a = f.metrics(c, size).advance_width;
        if acc + a + ell > avail {
            break;
        }
        acc += a;
        cut.push(c);
    }
    (cut.trim_end().to_string() + "…", size)
}

/// Dibuja una línea centrada verticalmente en las filas `band` del mapa.
fn draw(f: &fontdue::Font, s: &str, px: f32, x0: f32, band: (usize, usize), out: &mut [u8]) {
    let (asc, desc) = f.horizontal_line_metrics(px).map(|m| (m.ascent, m.descent)).unwrap_or((px * 0.8, -px * 0.2));
    let base = (band.0 as f32 + ((band.1 - band.0) as f32 - (asc - desc)) / 2.0 + asc).round();
    let mut x = x0;
    for c in s.chars() {
        let (m, bmp) = f.rasterize(c, px);
        let gx = (x + m.xmin as f32).round() as i32;
        let gy = (base - m.height as f32 - m.ymin as f32).round() as i32;
        for row in 0..m.height {
            let y = gy + row as i32;
            if y < band.0 as i32 || y >= band.1 as i32 {
                continue;
            }
            for col in 0..m.width {
                let xx = gx + col as i32;
                if xx < 0 || xx >= TITLE_W as i32 {
                    continue;
                }
                let d = &mut out[y as usize * TITLE_W + xx as usize];
                *d = (*d).max(bmp[row * m.width + col]);
            }
        }
        x += m.advance_width;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_artist_title() {
        assert_eq!(split("Daft Punk – One More Time"), (Some("Daft Punk"), "One More Time"));
        assert_eq!(split("A - B - C"), (Some("A"), "B - C"));
        assert_eq!(split("Artista\nTema – con guion"), (Some("Artista"), "Tema – con guion"));
        assert_eq!(split("Radio Clásica"), (None, "Radio Clásica"));
        assert_eq!(split(" - Tema"), (None, "- Tema"));
    }

    #[test]
    fn long_titles_fit_whole() {
        let Some(f) = TitleFont::load() else { return };
        let mut m = vec![0u8; TITLE_W * TITLE_H];
        let (w, s) = f.render("Una banda con nombre largo – Un título bastante largo para una canción (Remastered 2011)", &mut m);
        assert!(w > 0.0 && w <= TITLE_W as f32 && s == SPLIT as f32);
        assert!(m[..SPLIT * TITLE_W].iter().any(|&v| v > 128) && m[SPLIT * TITLE_W..].iter().any(|&v| v > 128), "las dos líneas tienen tinta");
        let (_, s) = f.render("Solo un título", &mut m);
        assert_eq!(s, 0.0);
    }
}
