//! Aspecto de RadioCast (maqueta `design/library.html`): colores sacados del skin, botones con
//! cuerpo, textos legibles y portadas dibujadas para lo que no tiene imagen.

use std::sync::Arc;

use kinamp_skin::Img;

use super::prefs::Hit;
use super::{App, Kind};
use crate::gfx::{Canvas, Color, Rect, lerp_color, with_alpha};

/// Tamaño del texto normal y del secundario (unidades).
pub(super) const TXT: f32 = 13.5;
pub(super) const SUB: f32 = 12.5;
/// Alto de botones y campos, y separación entre ellos.
pub(super) const BTN_H: i32 = 27;
pub(super) const GAP: i32 = 6;

#[derive(Clone, Copy)]
pub(super) struct Look {
    pub bg: Color,
    pub fg: Color,
    /// Texto secundario y números.
    pub dim: Color,
    pub faint: Color,
    /// Títulos de apartado, «+», botón activo y progreso.
    pub acc: Color,
    pub sel: Color,
    pub sel_fg: Color,
    pub hover: Color,
    /// Filas alternas.
    pub alt: Color,
    pub head: Color,
    pub line: Color,
    /// Texto sobre el fondo de la ventana.
    pub win_fg: Color,
    pub win_bg: Color,
    btn: (Color, Color, Color),
}

fn luma(c: Color) -> f32 {
    (0.299 * ((c >> 16) & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * (c & 255) as f32) / 255.0
}

/// Qué hace de un botón: normal, el que está puesto, o el de la acción principal.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Btn {
    Off,
    Normal,
    On,
}

impl App {
    pub(super) fn look(&self) -> Look {
        let s = self.gen_style();
        let dark = luma(s.list_bg) < 0.5;
        let mix = |k: f32| lerp_color(s.list_bg, s.list_fg, k);
        let (top, bot) = self.gen_src.as_ref().map(|g| g.button_colors()).unwrap_or((lerp_color(s.win_bg, 0xFFFF_FFFF, 0.2), lerp_color(s.win_bg, 0xFFFF_FFFF, 0.08)));
        // El skin puede traer un texto de botón pensado para otro fondo: que se lea siempre.
        let face = luma(lerp_color(top, bot, 0.5));
        let ink = if (luma(s.btn_fg) - face).abs() >= 0.35 { s.btn_fg } else if face > 0.5 { 0xFF15_151F } else { 0xFFF2_F4FA };
        Look {
            bg: s.list_bg,
            fg: s.list_fg,
            dim: mix(0.66),
            faint: mix(0.48),
            acc: if dark { 0xFFFF_B338 } else { 0xFFB4_5F00 },
            sel: s.sel_bg,
            sel_fg: s.sel_fg,
            hover: mix(0.09),
            alt: mix(0.03),
            head: mix(0.12),
            line: mix(0.18),
            win_fg: s.win_fg,
            win_bg: s.win_bg,
            btn: (top, bot, ink),
        }
    }

    /// Texto centrado en alto por sus mayúsculas (cada fuente reparte de otra forma su caja).
    #[allow(clippy::too_many_arguments)]
    fn mid(&mut self, cv: &mut Canvas, s: &str, x: f32, y: i32, h: i32, z: f32, c: Color, sz: f32) {
        if let Some(f) = self.font.as_mut() {
            let px = sz * z;
            let y = (y as f32 + h as f32 / 2.0) * z + 0.36 * px - f.ascent(px);
            f.draw(cv, s, x * z, y, px, c);
        }
    }

    /// Recorta por la derecha con «…», con el tamaño de letra `sz`.
    pub(super) fn cut(&mut self, s: &str, w: i32, z: f32, sz: f32) -> String {
        match self.font.as_mut() {
            Some(f) => f.ellipsize(s, sz * z, w.max(0) as f32 * z),
            None => s.into(),
        }
    }

    /// Texto recortado a `w`; devuelve lo que ocupa.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn txt(&mut self, cv: &mut Canvas, s: &str, r: Rect, z: f32, c: Color, sz: f32) -> i32 {
        let s = self.cut(s, r.w, z, sz);
        self.mid(cv, &s, r.x as f32, r.y, r.h, z, c, sz);
        self.text_w(&s, z, sz)
    }

    /// Alineado a la derecha.
    pub(super) fn txt_r(&mut self, cv: &mut Canvas, s: &str, r: Rect, z: f32, c: Color, sz: f32) {
        let s = self.cut(s, r.w, z, sz);
        let w = self.text_w(&s, z, sz);
        self.mid(cv, &s, (r.x + r.w - w) as f32, r.y, r.h, z, c, sz);
    }

    /// Centrado.
    pub(super) fn txt_c(&mut self, cv: &mut Canvas, s: &str, r: Rect, z: f32, c: Color, sz: f32) {
        let s = self.cut(s, r.w, z, sz);
        let w = self.text_w(&s, z, sz);
        self.mid(cv, &s, (r.x + (r.w - w) / 2) as f32, r.y, r.h, z, c, sz);
    }

    /// Como `txt`, en negrita (la fuente solo trae un grosor: se dibuja dos veces).
    pub(super) fn bold(&mut self, cv: &mut Canvas, s: &str, r: Rect, z: f32, c: Color, sz: f32) -> i32 {
        let s = self.cut(s, r.w, z, sz);
        for d in [0.0, (sz * 0.035).max(0.5 / z)] {
            self.mid(cv, &s, r.x as f32 + d, r.y, r.h, z, c, sz);
        }
        self.text_w(&s, z, sz)
    }

    pub(super) fn hovered(&self, k: Kind, r: Rect) -> bool {
        self.press.is_none() && self.win(k).is_some_and(|w| r.contains(w.cursor.0 as i32, w.cursor.1 as i32))
    }

    pub(super) fn btn_w(&mut self, t: &str) -> i32 {
        self.text_w(t, 1.0, SUB) + 22
    }

    /// Botón con relieve en los colores del skin; el que está puesto, en ámbar.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn btn(&mut self, cv: &mut Canvas, k: Kind, r: Rect, t: &str, ico: Option<Ico>, z: f32, b: Btn, h: Hit) {
        let l = self.look();
        let (mut top, mut bot, mut ink) = l.btn;
        if b == Btn::On {
            (top, bot, ink) = (0xFFFF_D27A, 0xFFE8_9A1C, 0xFF15_151F);
        }
        let inside = self.win(k).is_some_and(|w| r.contains(w.cursor.0 as i32, w.cursor.1 as i32));
        let down = b != Btn::Off && inside && self.press.is_some();
        if b == Btn::Off {
            (top, bot) = (lerp_color(top, l.win_bg, 0.6), lerp_color(bot, l.win_bg, 0.6));
            ink = with_alpha(ink, 120);
        } else if down {
            (top, bot) = (bot, top);
        } else if self.hovered(k, r) {
            (top, bot) = (lerp_color(top, 0xFFFF_FFFF, 0.22), lerp_color(bot, 0xFFFF_FFFF, 0.22));
        }
        let p = r.scale(z);
        let e = z.round().max(1.0) as i32;
        let edge = if b == Btn::Off { lerp_color(0xFF12_121A, l.win_bg, 0.6) } else { 0xFF12_121A };
        cv.round_rect(p, 4.0 * z, edge, edge);
        let q = Rect::new(p.x + e, p.y + e, p.w - 2 * e, p.h - 2 * e);
        cv.round_rect(q, 3.0 * z, top, bot);
        if b != Btn::Off && !down {
            cv.fill(Rect::new(q.x + 2 * e, q.y, q.w - 4 * e, e), with_alpha(0xFFFF_FFFF, 90));
        }
        let iw = if ico.is_none() { 0 } else if t.is_empty() { 14 } else { 19 };
        let t = self.cut(t, r.w - 8 - iw, z, SUB);
        let w = self.text_w(&t, z, SUB) + iw;
        let (x, y) = (r.x + (r.w - w) / 2, r.y + down as i32);
        if let Some(i) = ico {
            self.ico(cv, i, Rect::new(x, y + (r.h - 14) / 2, 14, 14), z, ink);
        }
        self.mid(cv, &t, (x + iw) as f32, y, r.h, z, ink, SUB);
        if b != Btn::Off {
            self.push_hit(k, r, h);
        }
    }

    /// Reparte anchos en líneas: (x, línea) de cada uno y número de líneas.
    pub(super) fn flow(ws: &[i32], w: i32) -> (Vec<(i32, i32)>, i32) {
        let (mut x, mut line) = (0, 0);
        let mut at = Vec::new();
        for &bw in ws {
            if x > 0 && x + bw > w {
                (x, line) = (0, line + 1);
            }
            at.push((x, line));
            x += bw + GAP;
        }
        (at, line + 1)
    }

    /// Pie de un panel: el texto a la izquierda y los botones a la derecha; si no caben juntos, el
    /// texto encima y los botones en las líneas que hagan falta. Devuelve dónde empieza.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn foot(&mut self, cv: &mut Canvas, k: Kind, r: Rect, info: &str, mut v: Vec<FootBtn>, z: f32, tips: &mut Vec<(Rect, &'static str)>) -> i32 {
        let l = self.look();
        // Estrecho: sin iconos, por si así caben en una línea.
        let full: i32 = v.iter().map(|b| self.btn_w(&b.0) + GAP + if b.1.is_some() { 19 } else { 0 }).sum();
        if full - GAP > r.w {
            v.iter_mut().for_each(|b| b.1 = None);
        }
        let ws: Vec<i32> = v.iter().map(|b| (self.btn_w(&b.0) + if b.1.is_some() { 19 } else { 0 }).min(r.w)).collect();
        let sum = ws.iter().sum::<i32>() + GAP * (ws.len() as i32 - 1).max(0);
        let bottom = r.y + r.h;
        let one = sum + 210 <= r.w;
        let (at, lines) = Self::flow(&ws, r.w);
        let btop = bottom - lines * BTN_H - (lines - 1) * GAP;
        let top = if one {
            self.txt(cv, info, Rect::new(r.x + 2, btop, r.w - sum - 14, BTN_H), z, l.win_fg, SUB);
            btop
        } else {
            self.txt(cv, info, Rect::new(r.x + 2, btop - 22, r.w - 4, 20), z, l.win_fg, SUB);
            btop - 22
        };
        for ((b, (x, line)), w) in v.into_iter().zip(at).zip(ws) {
            let q = Rect::new(r.x + x + if one { r.w - sum } else { 0 }, btop + line * (BTN_H + GAP), w, BTN_H);
            self.btn(cv, k, q, &b.0, b.1, z, if b.2 { Btn::Normal } else { Btn::Off }, b.3);
            tips.push((q, b.4));
        }
        top - 7
    }

    /// Valor con flechas a los lados para cambiarlo.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn spin(&mut self, cv: &mut Canvas, k: Kind, r: Rect, t: &str, z: f32, prev: Hit, next: Hit) {
        let l = self.look();
        cv.round_rect(r.scale(z), 4.0 * z, l.line, l.line);
        cv.round_rect(r.scale(z).shrink(z.round().max(1.0) as i32), 3.0 * z, l.bg, l.bg);
        self.txt_c(cv, t, Rect::new(r.x + 20, r.y, r.w - 40, r.h), z, l.fg, SUB);
        for (x, i, h) in [(r.x, Ico::Prev, prev), (r.x + r.w - 20, Ico::Next, next)] {
            let b = Rect::new(x, r.y, 20, r.h);
            let c = if self.hovered(k, b) { l.acc } else { l.dim };
            self.ico(cv, i, Rect::new(x + 4, r.y + (r.h - 12) / 2, 12, 12), z, c);
            self.push_hit(k, b, h);
        }
    }

    /// Casilla con texto sobre el fondo de la ventana. Devuelve su ancho.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn check(&mut self, cv: &mut Canvas, k: Kind, x: i32, y: i32, t: &str, on: bool, z: f32, h: Hit) -> i32 {
        let l = self.look();
        let b = Rect::new(x, y + (BTN_H - 16) / 2, 16, 16);
        cv.round_rect(b.scale(z), 3.0 * z, l.line, l.line);
        cv.round_rect(b.scale(z).shrink(z.round().max(1.0) as i32), 2.0 * z, if on { l.acc } else { l.bg }, if on { l.acc } else { l.bg });
        if on {
            self.ico(cv, Ico::Tick, b.shrink(2), z, 0xFF15_151F);
        }
        let w = 22 + self.txt(cv, t, Rect::new(x + 22, y, 400, BTN_H), z, l.win_fg, SUB);
        self.push_hit(k, Rect::new(x, y, w, BTN_H), h);
        w
    }

    /// Icono dibujado, en el color `c`.
    pub(super) fn ico(&mut self, cv: &mut Canvas, i: Ico, r: Rect, z: f32, c: Color) {
        let p = r.scale(z);
        let px = p.w.min(p.h).max(1) as u32;
        let key = (i, px, c);
        let img = match self.icos.get(&key) {
            Some(i) => i.clone(),
            None => {
                if self.icos.len() > 200 {
                    self.icos.clear();
                }
                let img = Arc::new(draw_ico(i, px, c));
                self.icos.insert(key, img.clone());
                img
            }
        };
        cv.blit(&img, Rect::new(0, 0, px as i32, px as i32), p.x, p.y, 255);
    }

    /// Fondo de un panel: hundido en la ventana.
    pub(super) fn panel(&self, cv: &mut Canvas, r: Rect, z: f32) {
        let l = self.look();
        let e = z.round().max(1.0) as i32;
        cv.round_rect(r.scale(z), 4.0 * z, lerp_color(l.bg, 0xFF00_0000, 0.6), l.line);
        cv.round_rect(r.scale(z).shrink(e), 3.0 * z, l.bg, l.bg);
    }

    /// Cabecera de una tabla.
    pub(super) fn table_head(&self, cv: &mut Canvas, r: Rect, z: f32) {
        let l = self.look();
        cv.round_rect(r.scale(z), 0.0, lerp_color(l.head, 0xFFFF_FFFF, 0.04), l.head);
        cv.fill(Rect::new(r.x, r.y + r.h - 1, r.w, 1).scale(z), l.line);
    }

    /// Fondo de una fila: elegida (2), elegida de fondo (1), bajo el puntero o alterna.
    pub(super) fn row_back(&self, cv: &mut Canvas, k: Kind, r: Rect, z: f32, mark: u8, odd: bool) {
        let l = self.look();
        let c = match mark {
            2 => l.sel,
            1 => with_alpha(l.sel, 120),
            _ if self.hovered(k, r) => l.hover,
            _ if odd => l.alt,
            _ => return,
        };
        cv.fill(r.scale(z), c);
    }
}

/// Botón del pie: texto, icono, activo, qué hace y su ayuda.
pub(super) type FootBtn = (String, Option<Ico>, bool, Hit, &'static str);

// ---------------------------------------------------------------- iconos

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Ico {
    Songs,
    Albums,
    Artists,
    Genres,
    Folders,
    Find,
    Spotify,
    SoundCloud,
    Globe,
    Star,
    Dial,
    Plus,
    Play,
    Info,
    Pen,
    Rows,
    Grid,
    Back,
    Prev,
    Next,
    Tick,
    Reload,
    Web,
    Note,
}

fn seg(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - a.0 - t * dx).hypot(y - a.1 - t * dy)
}

fn inside(i: Ico, x: f32, y: f32) -> bool {
    const W: f32 = 0.055;
    let d = |cx: f32, cy: f32| (x - cx).hypot(y - cy);
    let ring = |cx: f32, cy: f32, r: f32| (d(cx, cy) - r).abs() <= W;
    let s = |a: (f32, f32), b: (f32, f32)| seg(x, y, a, b) <= W;
    let bx = |x0: f32, y0: f32, x1: f32, y1: f32| (x0..=x1).contains(&x) && (y0..=y1).contains(&y);
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32| bx(x0 - W, y0 - W, x1 + W, y1 + W) && !bx(x0 + W, y0 + W, x1 - W, y1 - W);
    match i {
        Ico::Songs | Ico::Note => {
            let head = |cx: f32, cy: f32| ((x - cx) / 0.15).powi(2) + ((y - cy) / 0.115).powi(2) <= 1.0;
            head(0.26, 0.79) || head(0.72, 0.70) || s((0.37, 0.20), (0.37, 0.79)) || s((0.83, 0.12), (0.83, 0.70)) || ((0.34..=0.87).contains(&x) && (0.12..=0.30).contains(&(y + (x - 0.83) * 0.17)))
        }
        Ico::Albums => ring(0.5, 0.5, 0.42) || d(0.5, 0.5) <= 0.11 || (ring(0.5, 0.5, 0.26) && x > 0.5 && y < 0.5),
        Ico::Artists => d(0.5, 0.28) <= 0.19 || (((x - 0.5) / 0.38).powi(2) + ((y - 0.95) / 0.40).powi(2) <= 1.0 && y <= 0.94),
        Ico::Genres => {
            // Etiqueta colgada de una esquina.
            let (u, v) = (x - 0.10, y - 0.10);
            let body = u >= 0.0 && v >= 0.0 && u + v <= 1.18 && u <= 0.82 && v <= 0.82 && (u - v).abs() <= 0.46;
            body && d(0.28, 0.28) > 0.085
        }
        Ico::Folders => bx(0.06, 0.18, 0.42, 0.34) || bx(0.06, 0.28, 0.94, 0.82),
        Ico::Find => ring(0.42, 0.42, 0.29) || seg(x, y, (0.64, 0.64), (0.90, 0.90)) <= 0.075,
        Ico::Spotify => {
            d(0.5, 0.5) <= 0.48
                && ![(0.33, 0.31, 0.052), (0.50, 0.26, 0.045), (0.65, 0.21, 0.038)].iter().any(|&(cy, w, t)| {
                    let u: f32 = (x - 0.49) / w;
                    u.abs() <= 1.0 && (y - (cy + 0.055 * u * u + 0.03 * u)).abs() <= t
                })
        }
        Ico::SoundCloud => {
            let c = |cx: f32, cy: f32, r: f32| d(cx, cy) <= r;
            (x >= 0.44 && (c(0.58, 0.46, 0.22) || c(0.82, 0.58, 0.15))) || bx(0.44, 0.48, 0.82, 0.73) || [(0.06, 0.58), (0.18, 0.46), (0.30, 0.40)].iter().any(|&(a, top)| bx(a - 0.035, top, a + 0.035, 0.73))
        }
        Ico::Globe => ring(0.5, 0.5, 0.42) || (bx(0.08, 0.45, 0.92, 0.55) && d(0.5, 0.5) < 0.42) || ((((x - 0.5) / 0.20).hypot((y - 0.5) / 0.42)) - 1.0).abs() <= 0.2 && d(0.5, 0.5) < 0.44,
        Ico::Star => {
            let a = (y - 0.53).atan2(x - 0.5) + std::f32::consts::FRAC_PI_2;
            let k = std::f32::consts::TAU / 5.0;
            let t = (a.rem_euclid(k) - k / 2.0).abs() / (k / 2.0);
            d(0.5, 0.53) <= 0.20 + 0.28 * t.powf(1.35)
        }
        Ico::Dial => ring(0.5, 0.56, 0.36) || s((0.5, 0.56), (0.68, 0.32)) || d(0.5, 0.56) <= 0.09 || s((0.12, 0.10), (0.12, 0.22)) || s((0.5, 0.03), (0.5, 0.12)) || s((0.88, 0.10), (0.88, 0.22)),
        Ico::Plus => bx(0.42, 0.12, 0.58, 0.88) || bx(0.12, 0.42, 0.88, 0.58),
        Ico::Play => (0.20..=0.88).contains(&x) && (y - 0.5).abs() <= (0.88 - x) * 0.60,
        Ico::Info => ring(0.5, 0.5, 0.42) || d(0.5, 0.29) <= 0.075 || bx(0.44, 0.43, 0.56, 0.75),
        Ico::Pen => seg(x, y, (0.32, 0.68), (0.80, 0.20)) <= 0.115 || (x - 0.08).min(0.92 - y) >= 0.0 && x + (1.0 - y) <= 0.36,
        Ico::Rows => (0.06..=0.94).contains(&x) && [0.20, 0.50, 0.80].iter().any(|c| (y - c).abs() <= 0.07),
        Ico::Grid => [(0.08, 0.08), (0.56, 0.08), (0.08, 0.56), (0.56, 0.56)].iter().any(|&(a, b)| bx(a, b, a + 0.36, b + 0.36)),
        Ico::Back | Ico::Prev => seg(x, y, (0.66, 0.16), (0.32, 0.5)).min(seg(x, y, (0.32, 0.5), (0.66, 0.84))) <= 0.075,
        Ico::Next => seg(x, y, (0.34, 0.16), (0.68, 0.5)).min(seg(x, y, (0.68, 0.5), (0.34, 0.84))) <= 0.075,
        Ico::Tick => seg(x, y, (0.14, 0.54), (0.40, 0.80)).min(seg(x, y, (0.40, 0.80), (0.88, 0.20))) <= 0.095,
        Ico::Reload => (ring(0.5, 0.5, 0.34) && !(x > 0.5 && y < 0.5)) || ((0.50..=0.80).contains(&x) && (y - 0.16).abs() <= (0.80 - x) * 0.75),
        Ico::Web => (frame(0.14, 0.26, 0.74, 0.86) && !(x > 0.46 && y < 0.54)) || s((0.46, 0.54), (0.90, 0.10)) || s((0.60, 0.10), (0.90, 0.10)) || s((0.90, 0.10), (0.90, 0.40)),
    }
}

fn draw_ico(i: Ico, px: u32, c: Color) -> Img {
    let mut out = Img::new(px, px, 0);
    let a = c >> 24;
    for (n, p) in out.px.iter_mut().enumerate() {
        let (ix, iy) = (n as u32 % px, n as u32 / px);
        let hits = (0..16).filter(|k| inside(i, (ix as f32 + (k % 4) as f32 / 4.0 + 0.125) / px as f32, (iy as f32 + (k / 4) as f32 / 4.0 + 0.125) / px as f32)).count() as u32;
        if hits > 0 {
            *p = with_alpha(c, (hits * a / 16) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------- portadas dibujadas

const INK: [(u32, u32, u32); 8] = [
    (0x0F3438, 0xE8C95A, 0x2B6A6E),
    (0x4A1832, 0xF08A4B, 0x8E2F52),
    (0x14284F, 0x7FA8E8, 0x2C4C8C),
    (0x2E1E4C, 0xF06C83, 0x5B3E8C),
    (0x1F3A1C, 0xB9D77A, 0x3F6B38),
    (0x18343F, 0x67C9B8, 0x2F5E70),
    (0x46280F, 0xF2C98A, 0x83501F),
    (0x33203A, 0xD9A6F0, 0x6A4278),
];

/// Portada dibujada a partir de `seed` (el álbum): siempre la misma para el mismo disco.
pub(super) fn art(seed: u64, px: u32) -> Img {
    let h = (seed ^ (seed >> 31)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let h = (h ^ (h >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let h = h ^ (h >> 32);
    let (back, fore, mid) = INK[(h % 8) as usize];
    let kind = (h >> 8) % 5;
    let n = |k: u32| ((h >> (16 + 5 * k)) & 31) as f32 / 31.0;
    let hit = |x: f32, y: f32| -> u32 {
        match kind {
            // Sol sobre el agua.
            0 => {
                let cy = 0.52 + n(0) * 0.08;
                if y < 0.72 && (x - 0.5).hypot(y - cy) < 0.27 {
                    fore
                } else if y >= 0.72 && ((y - 0.72) * 14.0).fract() < 0.22 {
                    fore
                } else if y >= 0.72 {
                    mid
                } else {
                    back
                }
            }
            // Ondas concéntricas.
            1 => {
                let d = (x - 0.15 - n(0) * 0.2).hypot(y - 0.85 + n(1) * 0.2);
                if (d * 9.0).fract() < 0.34 { fore } else if d < 0.45 { mid } else { back }
            }
            // Montañas.
            2 => {
                let m = |cx: f32, top: f32, k: f32| y > top + (x - cx).abs() * k;
                if m(0.36 + n(0) * 0.1, 0.38, 1.3) { fore } else if m(0.72, 0.5, 1.1) { mid } else { back }
            }
            // Ecualizador.
            3 => {
                let x = (x - 0.12) / 0.76;
                let i = (x.max(0.0) * 6.0) as u32;
                let top = 0.25 + ((h >> (i * 4)) & 15) as f32 / 15.0 * 0.5;
                if (0.0..1.0).contains(&x) && (x * 6.0).fract() < 0.72 && (top..0.86).contains(&y) { fore } else if y > 0.86 && y < 0.89 { mid } else { back }
            }
            // Disco.
            _ => {
                let d = (x - 0.5).hypot(y - 0.5);
                if d < 0.05 { back } else if d < 0.15 { fore } else if d < 0.4 { if (d * 26.0).fract() < 0.25 { back } else { mid } } else { back }
            }
        }
    };
    let mut out = Img::new(px, px, 0);
    for y in 0..px {
        for x in 0..px {
            let mut s = [0u32; 3];
            for k in 0..9 {
                let (fx, fy) = ((x as f32 + (k % 3) as f32 / 3.0 + 0.17) / px as f32, (y as f32 + (k / 3) as f32 / 3.0 + 0.17) / px as f32);
                let c = hit(fx, fy);
                s[0] += c >> 16 & 255;
                s[1] += c >> 8 & 255;
                s[2] += c & 255;
            }
            out.px[(y * px + x) as usize] = 0xFF00_0000 | (s[0] / 9) << 16 | (s[1] / 9) << 8 | (s[2] / 9);
        }
    }
    out
}
