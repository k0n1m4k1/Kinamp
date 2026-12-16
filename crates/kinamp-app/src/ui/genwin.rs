//! Ventanas genéricas con skin (Radio, editor de etiquetas): marco y título de `gen.bmp`,
//! botones y colores de `genex.bmp`, como la Media Library de Winamp 2.9/5. Si el skin no
//! trae esas hojas (o es el nativo), estilo nativo de Preferencias.
//! Escala: la del sistema (`menu_scale`), como Preferencias; las dos hojas se reescalan a
//! esa escala bajo demanda (caché por escala).

use kinamp_skin::Img;
use kinamp_skin::classic::{self, Sheet};

use super::prefs::{Hit, pal};
use super::text::TextField;
use super::{App, Kind};
use crate::gfx::{Canvas, Color, Rect, lerp_color, rescale, with_alpha};

/// Hojas originales del skin (escala `s`) y letras del título medidas en unidades.
pub struct GenSrc {
    gen_img: Img,
    genex: Img,
    s: f32,
    /// (x, ancho) de A..Z en la fila de la fuente; `None` si no se pudieron separar 26.
    letters: Option<Vec<(i32, i32)>>,
    colors: [Color; 26],
}

/// Piezas reescaladas a la escala `z`, cada una recortada antes de reescalar: si se
/// reescalara la hoja entera, a escala no entera (1,25…) el filtro mezclaría en los bordes
/// la rejilla de separación de la hoja (línea de color repetida en cada tesela).
pub struct GenCache {
    z: f32,
    pieces: std::collections::HashMap<(bool, i32, i32, i32, i32), Img>,
}

impl GenCache {
    /// Pieza `r` (unidades) de genex (`ex`) o gen, ya a escala `z`.
    fn piece(&mut self, src: &GenSrc, ex: bool, r: Rect) -> Img {
        let z = self.z;
        self.pieces
            .entry((ex, r.x, r.y, r.w, r.h))
            .or_insert_with(|| {
                let sheet = if ex { &src.genex } else { &src.gen_img };
                rescale(&crop(sheet, r.scale(src.s)), z / src.s)
            })
            .clone()
    }
}

fn crop(img: &Img, r: Rect) -> Img {
    let x0 = r.x.clamp(0, img.w as i32) as u32;
    let y0 = r.y.clamp(0, img.h as i32) as u32;
    let w = (r.w.max(1) as u32).min(img.w.saturating_sub(x0)).max(1);
    let h = (r.h.max(1) as u32).min(img.h.saturating_sub(y0)).max(1);
    let mut out = Img::new(w, h, 0);
    for y in 0..h {
        for x in 0..w {
            if x0 + x < img.w && y0 + y < img.h {
                out.px[(y * w + x) as usize] = img.get(x0 + x, y0 + y);
            }
        }
    }
    out
}

/// Rectángulo completo de una pieza.
fn whole(p: &Img) -> Rect {
    Rect::new(0, 0, p.w as i32, p.h as i32)
}

#[derive(Clone, Copy)]
pub struct GenStyle {
    pub list_bg: Color,
    pub list_fg: Color,
    pub win_bg: Color,
    pub btn_fg: Color,
    pub win_fg: Color,
    pub divider: Color,
    pub sel_bg: Color,
    pub sel_fg: Color,
    pub hdr_bg: Color,
    pub hdr_fg: Color,
}

/// Bordes del marco con skin (unidades): título, izquierda, derecha, abajo.
pub const SK_TOP: i32 = 20;
pub const SK_LEFT: i32 = 11;
pub const SK_RIGHT: i32 = 8;
pub const SK_BOTTOM: i32 = 14;
/// Ancho de la zona de cerrar, en la esquina superior derecha.
pub const CLOSE_W: i32 = 26;
/// Esquina inferior derecha que cambia el tamaño (unidades), en todas las ventanas que se dejan.
pub const GRIP: i32 = 16;

/// Marca de esa esquina: tres trazos diagonales.
pub(super) fn draw_grip(cv: &mut Canvas, z: f32, col: Color) {
    let (x1, y1) = (cv.w as f32, cv.h as f32);
    let m = 2.0 * z;
    for i in 1..=3 {
        let d = (i as f32 * 3.5 + 1.0) * z;
        for o in 0..z.round().max(1.0) as i32 {
            let o = o as f32 * 0.7;
            cv.line(x1 - d - o, y1 - m, x1 - m, y1 - d - o, with_alpha(col, 180));
        }
    }
}

fn sample(img: &Img, s: f32, lx: f32, ly: f32) -> u32 {
    let x = ((lx * s + s * 0.5) as u32).min(img.w.saturating_sub(1));
    let y = ((ly * s + s * 0.5) as u32).min(img.h.saturating_sub(1));
    img.get(x, y)
}

impl GenSrc {
    pub fn new(gen_img: &Img, genex: &Img, s: f32) -> GenSrc {
        let s = s.max(0.25);
        let mut colors = [0u32; 26];
        for (i, c) in colors.iter_mut().enumerate() {
            *c = sample(genex, s, 48.0 + 2.0 * i as f32, 0.0) | 0xFF00_0000;
        }
        // Letras: columnas que en las 7 filas tienen el color de fondo separan letras.
        let bg = sample(gen_img, s, 193.0, 88.0);
        let blank: Vec<bool> = (0..194).map(|x| (88..95).all(|y| sample(gen_img, s, x as f32, y as f32) == bg)).collect();
        let mut runs = Vec::new();
        let mut x = 0;
        while x < 194 {
            if blank[x] {
                x += 1;
                continue;
            }
            let x0 = x;
            while x < 194 && !blank[x] {
                x += 1;
            }
            runs.push((x0 as i32, (x - x0) as i32));
        }
        let letters = (runs.len() == 26).then_some(runs);
        GenSrc { gen_img: gen_img.clone(), genex: genex.clone(), s, letters, colors }
    }

    pub fn style(&self) -> GenStyle {
        let c = &self.colors;
        // Skins de Winamp 2.9 no traen colores de selección activa (x 84/86 = fondo de la hoja).
        let sel_fg = if c[18] != c[25] && c[19] != c[25] { c[18] } else { c[1] };
        GenStyle {
            list_bg: c[0],
            list_fg: c[1],
            win_bg: c[2],
            btn_fg: c[3],
            win_fg: c[4],
            divider: c[5],
            sel_bg: c[6],
            sel_fg,
            hdr_bg: c[7],
            hdr_fg: c[8],
        }
    }
}

pub fn native_style() -> GenStyle {
    let p = pal();
    GenStyle {
        list_bg: p.panel,
        list_fg: p.fg,
        win_bg: p.bg,
        btn_fg: p.fg,
        win_fg: p.fg,
        divider: lerp_color(p.bg, p.fg, 0.22),
        sel_bg: p.sel,
        sel_fg: p.fg,
        hdr_bg: p.box_c,
        hdr_fg: p.dim,
    }
}

impl App {
    /// Guarda gen/genex del skin recién cargado (o nada si no las trae).
    pub(super) fn set_gen_source(&mut self, skin: Option<&kinamp_skin::Skin>) {
        self.gen_src = match skin {
            Some(s) => (|| Some(GenSrc::new(s.sheet(Sheet::Gen)?, s.sheet(Sheet::GenEx)?, s.scale)))(),
            // Skin propio: sus hojas gen/genex generadas (a 3×; se reescalan por piezas).
            None => {
                let (g, x) = crate::defskin::gen_sheets(3.0);
                Some(GenSrc::new(&g, &x, 3.0))
            }
        };
        self.gen_cache = None;
    }

    pub(super) fn gen_style(&self) -> GenStyle {
        self.gen_src.as_ref().map(GenSrc::style).unwrap_or_else(native_style)
    }

    fn gen_cache_for(&mut self, z: f32) -> Option<GenCache> {
        self.gen_src.as_ref()?;
        match self.gen_cache.take() {
            Some(c) if (c.z - z).abs() < 1e-4 => Some(c),
            _ => Some(GenCache { z, pieces: Default::default() }),
        }
    }

    /// Marco de la ventana; devuelve el área de contenido (unidades).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gen_frame(&mut self, cv: &mut Canvas, k: Kind, title: &str, z: f32, w: i32, h: i32) -> Rect {
        let st = self.gen_style();
        let Some(mut c) = self.gen_cache_for(z) else {
            cv.clear(st.win_bg);
            self.frame(cv, k, title, z, w, h);
            return Rect::new(0, super::prefs::TITLE_H, w, h - super::prefs::TITLE_H);
        };
        let src = self.gen_src.take().expect("gen_cache_for exige gen_src");
        let focused = self.win(k).is_some_and(|wn| wn.focused);
        let spr = |name: &str| {
            let d = classic::sprite(name).unwrap();
            let sel = if focused && d.1.starts_with("GEN_TOP") { classic::sprite(&format!("{name}_SELECTED")).unwrap_or(d) } else { d };
            Rect::new(sel.2 as i32, sel.3 as i32, sel.4 as i32, sel.5 as i32)
        };
        let px = |u: i32| (u as f32 * z) as i32;
        cv.clear(st.win_bg);
        // Título: medir el texto (fuente del skin o del sistema).
        let up: String = title.to_uppercase();
        let tw = match &src.letters {
            Some(l) => up.chars().map(|ch| if ch.is_ascii_uppercase() { l[(ch as u8 - b'A') as usize].1 + 1 } else { 4 }).sum::<i32>(),
            None => self.text_w(title, z, 11.0),
        };
        let fill_w = ((tw + 10).max(25) + 24) / 25 * 25;
        let cx = ((w - fill_w) / 2).max(50);
        let mut tile = |cv: &mut Canvas, name: &str, x0: i32, x1: i32, y: i32, hh: i32| {
            if x1 > x0 {
                let p = c.piece(&src, false, spr(name));
                cv.tile(&p, whole(&p), Rect::new(x0, y, x1 - x0, hh).scale(z));
            }
        };
        tile(cv, "GEN_TOP_LEFT_RIGHT_FILL", 25, cx - 25, 0, 20);
        tile(cv, "GEN_TOP_LEFT_RIGHT_FILL", cx + fill_w + 25, w - 25, 0, 20);
        tile(cv, "GEN_TOP_CENTER_FILL", cx, cx + fill_w, 0, 20);
        // Laterales y fondo.
        let body = h - SK_TOP - SK_BOTTOM;
        tile(cv, "GEN_MIDDLE_LEFT", 0, SK_LEFT, SK_TOP, body - 24);
        tile(cv, "GEN_MIDDLE_RIGHT", w - SK_RIGHT, w, SK_TOP, body - 24);
        tile(cv, "GEN_BOTTOM_FILL", 125, w - 125, h - SK_BOTTOM, SK_BOTTOM);
        let mut put = |cv: &mut Canvas, ex: bool, r: Rect, x: i32, y: i32| {
            let p = c.piece(&src, ex, r);
            cv.blit(&p, whole(&p), px(x), px(y), 255);
        };
        for (name, x) in [("GEN_TOP_LEFT", 0), ("GEN_TOP_LEFT_END", cx - 25), ("GEN_TOP_RIGHT_END", cx + fill_w), ("GEN_TOP_RIGHT", w - 25)] {
            put(cv, false, spr(name), x, 0);
        }
        put(cv, false, spr("GEN_MIDDLE_LEFT_BOTTOM"), 0, h - SK_BOTTOM - 24);
        put(cv, false, spr("GEN_MIDDLE_RIGHT_BOTTOM"), w - SK_RIGHT, h - SK_BOTTOM - 24);
        put(cv, false, spr("GEN_BOTTOM_LEFT"), 0, h - SK_BOTTOM);
        put(cv, false, spr("GEN_BOTTOM_RIGHT"), w - 125, h - SK_BOTTOM);
        // Cerrar: el icono está en la pieza derecha; pulsado = GEN_CLOSE_SELECTED.
        // Los 9×9 del skin son muy poco para acertar: se dibuja más grande encima del original (los
        // diálogos van a la escala del sistema, menor que la del skin) y se pulsa la esquina entera.
        let hit = Rect::new(w - CLOSE_W, 0, CLOSE_W, SK_TOP);
        let down = self.press.is_some() && self.win(k).is_some_and(|wn| hit.contains(wn.cursor.0 as i32, wn.cursor.1 as i32));
        {
            let s = if matches!(k, Kind::Info | Kind::Vis) { 12 } else { 15 };
            let icon = if down {
                spr("GEN_CLOSE_SELECTED")
            } else {
                let r = spr("GEN_TOP_RIGHT");
                Rect::new(r.x + 14, r.y + 3, 9, 9)
            };
            let p = rescale(&crop(&src.gen_img, icon.scale(src.s)), z / src.s * s as f32 / 9.0);
            cv.blit(&p, whole(&p), px(w - 2 - s), px(2), 255);
        }
        // Texto del título.
        let tx = cx + (fill_w - tw) / 2;
        let skin_font = src.letters.is_some();
        if let Some(l) = &src.letters {
            let row = if focused { 88 } else { 96 };
            let mut x = tx;
            for ch in up.chars() {
                if ch.is_ascii_uppercase() {
                    let (lx, lw) = l[(ch as u8 - b'A') as usize];
                    put(cv, false, Rect::new(lx, row, lw, 7), x, 6);
                    x += lw + 1;
                } else {
                    x += 4;
                }
            }
        }
        self.gen_src = Some(src);
        self.gen_cache = Some(c);
        if !skin_font {
            self.label_sz(cv, title, tx, 0, 20, z, st.win_fg, 11.0);
        }
        self.push_hit(k, hit, Hit::Close);
        Rect::new(SK_LEFT, SK_TOP, w - SK_LEFT - SK_RIGHT, body)
    }

    /// Botón: el de genex (extremos de 4 unidades, centro repetido) o el nativo.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gen_button(&mut self, cv: &mut Canvas, k: Kind, r: Rect, text: &str, z: f32, enabled: bool, h: Hit) {
        let st = self.gen_style();
        let Some(mut c) = self.gen_cache_for(z) else {
            self.button(cv, k, r, text, z, enabled, h);
            return;
        };
        let pressed = enabled && self.press.is_some() && self.win(k).map(|w| w.cursor).is_some_and(|(x, y)| r.contains(x as i32, y as i32));
        let name = if pressed { "GENEX_BUTTON_PRESSED" } else { "GENEX_BUTTON" };
        let d = classic::sprite(name).unwrap();
        let (sx, sy) = (d.2 as i32, d.3 as i32);
        let bh = 15.min(r.h);
        let y = r.y + (r.h - bh) / 2;
        let src = self.gen_src.as_ref().expect("gen_cache_for exige gen_src");
        let (l, m, rt) = (c.piece(src, true, Rect::new(sx, sy, 4, bh)), c.piece(src, true, Rect::new(sx + 4, sy, 39, bh)), c.piece(src, true, Rect::new(sx + 43, sy, 4, bh)));
        cv.blit(&l, whole(&l), (r.x as f32 * z) as i32, (y as f32 * z) as i32, 255);
        cv.tile(&m, whole(&m), Rect::new(r.x + 4, y, r.w - 8, bh).scale(z));
        cv.blit(&rt, whole(&rt), ((r.x + r.w - 4) as f32 * z) as i32, (y as f32 * z) as i32, 255);
        self.gen_cache = Some(c);
        let tw = self.text_w(text, z, 11.0);
        let col = if enabled { st.btn_fg } else { with_alpha(st.btn_fg, 110) };
        self.label_sz(cv, text, r.x + (r.w - tw) / 2 + pressed as i32, y + pressed as i32, bh, z, col, 11.0);
        if enabled {
            self.push_hit(k, r, h);
        }
    }

    /// Campo de texto (`id` = índice del campo en la ventana).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gen_field(&mut self, cv: &mut Canvas, k: Kind, r: Rect, id: u8, f: &TextField, placeholder: &str, z: f32) {
        let st = self.gen_style();
        let focused = self.focus == Some((k, id));
        cv.fill(r.scale(z), if focused { lerp_color(st.divider, st.list_fg, 0.5) } else { st.divider });
        cv.fill(r.shrink(1).scale(z), st.list_bg);
        // Campos altos (editor de etiquetas): letra mayor.
        let (pad, sz) = if r.h >= 24 { (7, 14.0) } else { (4, 12.0) };
        let inner_w = r.w - 2 * pad;
        if f.text.is_empty() && !focused {
            self.label_sz(cv, placeholder, r.x + pad, r.y, r.h, z, with_alpha(st.list_fg, 110), sz);
        } else {
            // Desplazamiento horizontal para que el cursor quede visible.
            let before = self.text_w(&f.text[..f.caret], z, sz);
            let off = if focused { (before - inner_w + 2).max(0) } else { 0 };
            cv.set_clip(Some(r.shrink(1).scale(z)));
            if f.all && !f.text.is_empty() {
                let tw = self.text_w(&f.text, z, sz);
                cv.fill(Rect::new(r.x + pad - off, r.y + 3, tw, r.h - 6).scale(z), st.sel_bg);
            }
            self.label_sz(cv, &f.text, r.x + pad - off, r.y, r.h, z, if f.all { st.sel_fg } else { st.list_fg }, sz);
            if focused {
                cv.fill(Rect::new(r.x + pad + before - off, r.y + 3, 1, r.h - 6).scale(z), st.list_fg);
            }
            cv.set_clip(None);
        }
        self.push_hit(k, r, Hit::Field(id));
    }

    /// Casilla con texto (en ventanas genéricas).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gen_check(&mut self, cv: &mut Canvas, k: Kind, x: i32, y: i32, hh: i32, text: &str, on: bool, z: f32, h: Hit) {
        let st = self.gen_style();
        let b = Rect::new(x, y + (hh - 11) / 2, 11, 11);
        cv.fill(b.scale(z), st.divider);
        cv.fill(b.shrink(1).scale(z), st.list_bg);
        if on {
            cv.fill(b.shrink(3).scale(z), st.list_fg);
        }
        self.label_sz(cv, text, x + 16, y, hh, z, st.win_fg, 11.5);
        let w = 16 + self.text_w(text, z, 11.5) + 4;
        self.push_hit(k, Rect::new(x - 2, y, w, hh), h);
    }

    /// Selector «‹ valor ›».
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gen_stepper(&mut self, cv: &mut Canvas, k: Kind, r: Rect, value: &str, z: f32, prev: Hit, next: Hit) {
        let st = self.gen_style();
        cv.fill(r.scale(z), st.divider);
        cv.fill(r.shrink(1).scale(z), st.list_bg);
        let shown = self.ellipsize_left(value, (r.w - 34) as f32, z);
        let tw = self.text_w(&shown, z, 11.5);
        self.label_sz(cv, &shown, r.x + (r.w - tw) / 2, r.y, r.h, z, st.list_fg, 11.5);
        for (x, g) in [(r.x + 3, "‹"), (r.x + r.w - 11, "›")] {
            self.label_sz(cv, g, x, r.y - 1, r.h, z, st.list_fg, 14.0);
        }
        self.push_hit(k, Rect::new(r.x, r.y, 16, r.h), prev);
        self.push_hit(k, Rect::new(r.x + r.w - 16, r.y, 16, r.h), next);
    }
}
