//! Skin en tiempo de ejecución: hojas pre-escaladas a la escala de ventana `z`
//! (píxeles por unidad lógica). Hojas ausentes en el skin → las del skin por defecto.
//! Coste: un re-escalado por hoja al cargar; cada fotograma son copias 1:1.

use std::collections::{HashMap, HashSet};

use kinamp_skin::classic::{self, Sheet};
use kinamp_skin::{Img, PlStyle, Skin};

use crate::defskin;
use crate::gfx::{Canvas, Font, Rect, rescale, upscale_smooth};

pub struct SkinRt {
    pub z: f32,
    pub name: String,
    sheets: HashMap<Sheet, Img>,
    pub viscolor: Vec<u32>,
    pub pl: PlStyle,
    /// Polígonos de forma de ventana (region.txt), en unidades lógicas.
    pub regions: HashMap<String, Vec<Vec<(i32, i32)>>>,
    pub warnings: Vec<String>,
    /// Hojas que aporta el skin (el resto vienen del skin por defecto).
    own: HashSet<Sheet>,
}

impl SkinRt {
    /// `skin = None` → skin por defecto generado a escala `z`.
    /// `smooth`: amplía skins de baja resolución con Scale2x/3x en vez de vecino más cercano.
    pub fn build(skin: Option<&Skin>, z: f32, smooth: bool, font: Option<&mut Font>) -> SkinRt {
        let def = defskin::generate(z, font);
        let mut sheets = HashMap::new();
        let mut warnings = Vec::new();
        let mut own = HashSet::new();
        for sh in Sheet::ALL {
            // gen/genex: el skin por defecto no las genera; sin ellas, estilo nativo.
            let generic = matches!(sh, Sheet::Gen | Sheet::GenEx);
            if (skin.is_none() && !generic) || skin.is_some_and(|s| s.sheet(sh).is_some()) {
                own.insert(sh);
            }

            let img = match skin.and_then(|s| s.sheet(sh).map(|i| (i, s.scale))) {
                Some((img, s)) => {
                    let k = z / s;
                    let ki = k.round();
                    if smooth && k > 1.0 && (k - ki).abs() < 1e-6 { smooth_sheet(sh, img, s, ki as u32) } else { rescale(img, k) }
                }
                None => def.sheet(sh).cloned().unwrap_or_else(|| Img::new(1, 1, 0)),
            };
            sheets.insert(sh, img);
        }
        if let Some(s) = skin {
            warnings.extend(s.warnings.iter().cloned());
        }
        let mut viscolor = skin.and_then(|s| s.viscolor.clone()).unwrap_or_default();
        let dv = def.viscolor.clone().unwrap_or_default();
        while viscolor.len() < 24 {
            viscolor.push(dv[viscolor.len()]);
        }
        SkinRt {
            z,
            name: skin.map(|s| s.manifest.name.clone()).unwrap_or_else(|| "Kinamp".into()),
            sheets,
            viscolor,
            pl: skin.and_then(|s| s.pledit.clone()).or(def.pledit.clone()).unwrap_or_default(),
            regions: skin.map(|s| s.regions.clone()).unwrap_or_default(),
            warnings,
            own,
        }
    }

    /// ¿La hoja viene del propio skin (o es el skin por defecto)?
    pub fn has(&self, sh: Sheet) -> bool {
        self.own.contains(&sh)
    }

    pub fn sheet(&self, sh: Sheet) -> &Img {
        &self.sheets[&sh]
    }

    /// Rectángulo en píxeles (de la hoja escalada) de un sprite.
    pub fn src(&self, name: &str) -> Option<(Sheet, Rect)> {
        let s = classic::sprite(name)?;
        Some((s.0, Rect::new(s.2 as i32, s.3 as i32, s.4 as i32, s.5 as i32).scale(self.z)))
    }

    /// Dibuja un sprite en la posición lógica (x, y) de la ventana.
    pub fn draw(&self, cv: &mut Canvas, name: &str, x: i32, y: i32) {
        self.draw_a(cv, name, x, y, 255);
    }

    pub fn draw_a(&self, cv: &mut Canvas, name: &str, x: i32, y: i32, alpha: u8) {
        if let Some((sh, r)) = self.src(name) {
            cv.blit(self.sheet(sh), r, self.px(x), self.px(y), alpha);
        }
    }

    /// Sprite en posición física (px), para movimientos sub-unidad (thumbs, animaciones).
    pub fn draw_px(&self, cv: &mut Canvas, name: &str, x: i32, y: i32, alpha: u8) {
        if let Some((sh, r)) = self.src(name) {
            cv.blit(self.sheet(sh), r, x, y, alpha);
        }
    }

    /// Color de un píxel lógico (lx, ly) dentro de un sprite (tiras de color del skin).
    pub fn sprite_px(&self, name: &str, lx: i32, ly: i32) -> u32 {
        let Some(s) = classic::sprite(name) else { return 0xFF00FF00 };
        let img = self.sheet(s.0);
        let x = ((s.2 as i32 + lx) as f32 * self.z + self.z * 0.5) as u32;
        let y = ((s.3 as i32 + ly) as f32 * self.z + self.z * 0.5) as u32;
        if x < img.w && y < img.h { img.get(x, y) } else { 0xFF00FF00 }
    }

    /// Sub-rectángulo lógico arbitrario de una hoja (fotogramas de sliders, etc.).
    pub fn draw_region(&self, cv: &mut Canvas, sh: Sheet, src: Rect, x: i32, y: i32, alpha: u8) {
        cv.blit(self.sheet(sh), src.scale(self.z), self.px(x), self.px(y), alpha);
    }

    /// Mosaico de un sprite sobre un rectángulo lógico.
    pub fn tile(&self, cv: &mut Canvas, name: &str, dst: Rect) {
        if let Some((sh, r)) = self.src(name) {
            cv.tile(self.sheet(sh), r, dst.scale(self.z));
        }
    }

    #[inline]
    pub fn px(&self, v: i32) -> i32 {
        (v as f32 * self.z).round() as i32
    }

    /// Texto con la fuente bitmap de TEXT (celdas 5×6), desplazado `off_px` píxeles físicos.
    pub fn text(&self, cv: &mut Canvas, s: &str, x: i32, y: i32, clip_w: i32, off_px: i32) {
        let z = self.z;
        let old_clip = Rect::new(self.px(x), self.px(y), self.px(clip_w), self.px(6));
        cv.set_clip(Some(old_clip));
        let cw = (5.0 * z).round() as i32;
        let mut px = self.px(x) - off_px;
        for ch in s.chars() {
            if px > old_clip.x + old_clip.w {
                break;
            }
            if px + cw >= old_clip.x {
                let (col, row) = classic::text_cell(ch).unwrap_or((30, 0));
                let src = Rect::new(col as i32 * 5, row as i32 * 6, 5, 6).scale(z);
                cv.blit(self.sheet(Sheet::Text), src, px, self.px(y), 255);
            }
            px += cw;
        }
        cv.set_clip(None);
    }
}

fn crop(img: &Img, x: u32, y: u32, w: u32, h: u32) -> Img {
    let mut out = Img::new(w, h, 0);
    for yy in 0..h {
        for xx in 0..w {
            out.px[(yy * w + xx) as usize] = img.get((x + xx).min(img.w - 1), (y + yy).min(img.h - 1));
        }
    }
    out
}

fn paste(dst: &mut Img, src: &Img, x: u32, y: u32) {
    for yy in 0..src.h.min(dst.h.saturating_sub(y)) {
        for xx in 0..src.w.min(dst.w.saturating_sub(x)) {
            dst.px[((y + yy) * dst.w + x + xx) as usize] = src.px[(yy * src.w + xx) as usize];
        }
    }
}

/// Scale2x/3x por sprite (y por fotograma en sliders): recortar antes de ampliar evita
/// que el algoritmo mezcle el borde de un sprite con píxeles del vecino en la hoja.
fn smooth_sheet(sh: Sheet, img: &Img, s: f32, k: u32) -> Img {
    let mut out = rescale(img, k as f32);
    let mut rects: Vec<(u32, u32, u32, u32)> =
        classic::SPRITES.iter().filter(|d| d.0 == sh).map(|d| (d.2, d.3, d.4, d.5)).collect();
    match sh {
        Sheet::Volume => rects.extend((0..28).map(|f| (0, f * 15, 68, 13))),
        Sheet::Balance => rects.extend((0..28).map(|f| (9, f * 15, 38, 13))),
        Sheet::Eqmain => rects.extend((0..28).map(|n| (13 + (n % 14) * 15, 164 + (n / 14) * 65, 14, 63))),
        _ => {}
    }
    for (x, y, w, h) in rects {
        let (sx, sy) = ((x as f32 * s).round() as u32, (y as f32 * s).round() as u32);
        let (sw, sh_) = ((w as f32 * s).round() as u32, (h as f32 * s).round() as u32);
        if sx >= img.w || sy >= img.h || sw == 0 || sh_ == 0 {
            continue;
        }
        let up = upscale_smooth(&crop(img, sx, sy, sw.min(img.w - sx), sh_.min(img.h - sy)), k);
        paste(&mut out, &up, sx * k, sy * k);
    }
    out
}
