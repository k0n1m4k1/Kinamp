//! Skin por defecto «Kinamp», generado por código a la escala pedida.
//! Produce las mismas hojas y coordenadas que un `.wsz` clásico (ver
//! `kinamp_skin::classic`), así que el renderizador no distingue orígenes.
//! Vectorial: nítido a cualquier escala, sin bitmaps embebidos (0 bytes de recursos).

use kinamp_skin::classic::{Sheet, sprite, text_cell};
use kinamp_skin::{Img, Skin};

use crate::gfx::{Canvas, Color, Font, Rect, lerp_color, with_alpha};

pub struct Pal {
    pub panel_top: Color,
    pub panel_bot: Color,
    pub edge_hi: Color,
    pub edge_lo: Color,
    pub lcd: Color,
    pub lcd_text: Color,
    pub lcd_dim: Color,
    pub accent: Color,
    pub btn_top: Color,
    pub btn_bot: Color,
    pub btn_text: Color,
    pub title_on: Color,
    pub title_off: Color,
}

pub const PAL: Pal = Pal {
    panel_top: 0xFFD6D7DB,
    panel_bot: 0xFFAFB1B7,
    edge_hi: 0xFFF4F5F7,
    edge_lo: 0xFF6C6F76,
    lcd: 0xFF06090B,
    lcd_text: 0xFF6CE8D4,
    lcd_dim: 0xFF24524B,
    accent: 0xFFE8C85A,
    btn_top: 0xFFF0F1F3,
    btn_bot: 0xFFC3C5CA,
    btn_text: 0xFF2B2D33,
    title_on: 0xFF6CE8D4,
    title_off: 0xFF3A3D44,
};

/// Gris plata: los textos «encendidos» sobre panel claro van en verde agua oscuro (el claro
/// de las pantallas, `PAL.lcd_text`, no se leería). Marco de las pantallas LCD, oscuro.
const TEAL_DARK: Color = 0xFF0B5E52;
const LCD_FRAME: Color = 0xFF2A2B30;

/// 24 colores del visualizador: 0 fondo, 1 puntos, 2..17 espectro (arriba→abajo),
/// 18..22 osciloscopio, 23 picos. (Significado según la convención de viscolor.txt.)
pub fn viscolor() -> Vec<u32> {
    let mut v = vec![PAL.lcd, PAL.lcd_dim];
    for i in 0..16 {
        let t = i as f32 / 15.0;
        // rojo arriba → ámbar → verde-cian abajo
        let c = if t < 0.5 { lerp_color(0xFFF05A3C, 0xFFE8C85A, t * 2.0) } else { lerp_color(0xFFE8C85A, 0xFF2FD08A, (t - 0.5) * 2.0) };
        v.push(c);
    }
    for i in 0..5 {
        v.push(lerp_color(0xFFFFFFFF, PAL.lcd_text, i as f32 / 4.0));
    }
    v.push(0xFFD8E8F0);
    v
}

struct G<'a> {
    z: f32,
    font: Option<&'a mut Font>,
}

impl G<'_> {
    fn r(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let z = self.z;
        let x0 = (x * z).round() as i32;
        let y0 = (y * z).round() as i32;
        Rect::new(x0, y0, ((x + w) * z).round() as i32 - x0, ((y + h) * z).round() as i32 - y0)
    }
    fn sp(&self, name: &str) -> Rect {
        let s = sprite(name).unwrap_or_else(|| panic!("sprite {name}"));
        self.r(s.2 as f32, s.3 as f32, s.4 as f32, s.5 as f32)
    }
    fn canvas(&self, sh: Sheet) -> Canvas {
        let (w, h) = sh.min_size();
        let (w, h) = if sh == Sheet::Text { (155, 18) } else { (w, h) };
        let mut c = Canvas::new((w as f32 * self.z).ceil() as i32, (h as f32 * self.z).ceil() as i32);
        c.px.fill(0);
        c
    }

    fn text(&mut self, cv: &mut Canvas, s: &str, r: Rect, size: f32, color: Color, center: bool) {
        let z = self.z;
        let Some(f) = self.font.as_deref_mut() else { return };
        let px = size * z;
        let w = f.width(s, px);
        let x = if center { r.x as f32 + (r.w as f32 - w) / 2.0 } else { r.x as f32 };
        let y = r.y as f32 + (r.h as f32 - px * 1.15) / 2.0;
        f.draw(cv, s, x, y, px, color);
    }

    /// Panel con bisel: luz arriba-izquierda, sombra abajo-derecha.
    fn bevel(&self, cv: &mut Canvas, r: Rect, top: Color, bot: Color, pressed: bool) {
        let rad = (1.6 * self.z).min(r.h as f32 / 3.0);
        cv.round_rect(r, rad, top, bot);
        let (hi, lo) = if pressed { (PAL.edge_lo, PAL.edge_hi) } else { (with_alpha(0xFFFFFFFF, 60), with_alpha(0xFF000000, 120)) };
        let t = (self.z * 0.5).max(1.0) as i32;
        cv.fill(Rect::new(r.x + 1, r.y, r.w - 2, t), hi);
        cv.fill(Rect::new(r.x + 1, r.y + r.h - t, r.w - 2, t), lo);
    }

    /// Pantalla LCD: marco oscuro, fondo con leve resplandor interior verde agua (arriba) y
    /// sombra interior en el borde superior.
    fn lcd(&self, cv: &mut Canvas, r: Rect) {
        let z = self.z;
        let rad = 1.5 * z;
        cv.round_rect(r, rad, LCD_FRAME, LCD_FRAME);
        let inner = r.shrink((z * 0.6).max(1.0) as i32);
        cv.round_rect(inner, rad, PAL.lcd, 0xFF0B1114);
        let glow = Rect::new(inner.x, inner.y, inner.w, inner.h * 3 / 5);
        cv.round_rect(glow, rad, with_alpha(PAL.lcd_text, 16), with_alpha(PAL.lcd_text, 0));
        let t = (0.8 * z).max(1.0) as i32;
        cv.fill(Rect::new(inner.x + 1, inner.y, inner.w - 2, t), with_alpha(0xFF000000, 150));
        cv.fill(Rect::new(r.x + 1, r.y + r.h, r.w - 2, t), with_alpha(0xFFFFFFFF, 22));
    }

    /// Panel de ventana: degradado suave, brillo fino arriba y velo de luz en el tercio superior.
    fn panel(&self, cv: &mut Canvas, r: Rect) {
        let z = self.z;
        cv.round_rect(r, 0.0, PAL.panel_top, PAL.panel_bot);
        brushed(cv, r, z, 1.0);
        cv.round_rect(Rect::new(r.x, r.y, r.w, r.h / 3), 0.0, with_alpha(0xFFFFFFFF, 30), with_alpha(0xFFFFFFFF, 0));
        // Bisel del chasis: luz arriba/izquierda, sombra abajo/derecha.
        let t = (0.8 * z).max(1.0) as i32;
        cv.fill(Rect::new(r.x, r.y, r.w, t), with_alpha(0xFFFFFFFF, 150));
        cv.fill(Rect::new(r.x, r.y, t, r.h), with_alpha(0xFFFFFFFF, 90));
        cv.fill(Rect::new(r.x, r.y + r.h - t, r.w, t), with_alpha(0xFF000000, 110));
        cv.fill(Rect::new(r.x + r.w - t, r.y, t, r.h), with_alpha(0xFF000000, 70));
    }

    /// Ranura hundida: fondo oscuro, sombra interior arriba y filo de luz debajo.
    fn groove(&self, cv: &mut Canvas, r: Rect, rad: f32, top: Color, bot: Color) {
        let z = self.z;
        cv.round_rect(r, rad, top, bot);
        let t = (0.7 * z).max(1.0) as i32;
        cv.round_rect(Rect::new(r.x, r.y, r.w, (r.h / 2).max(t)), rad, with_alpha(0xFF000000, 120), with_alpha(0xFF000000, 0));
        cv.fill(Rect::new(r.x + (rad as i32).max(1), r.y + r.h, r.w - 2 * (rad as i32).max(1), t), with_alpha(0xFFFFFFFF, 26));
    }

    /// Tirador metálico con reflejo en la mitad superior.
    fn thumb(&self, cv: &mut Canvas, r: Rect, sel: bool) {
        self.bevel(cv, r, if sel { 0xFFECEDF0 } else { 0xFFCFCDD2 }, 0xFF8E8B93, false);
        let rad = (1.6 * self.z).min(r.h as f32 / 3.0);
        cv.round_rect(Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h * 2 / 5), rad, with_alpha(0xFFFFFFFF, 110), with_alpha(0xFFFFFFFF, 10));
    }

    /// Polígono convexo con antialiasing por supermuestreo 4×4 (solo al generar).
    fn poly(&self, cv: &mut Canvas, pts: &[(f32, f32)], ox: i32, oy: i32, color: Color) {
        let z = self.z;
        let p: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (ox as f32 + x * z, oy as f32 + y * z)).collect();
        let minx = p.iter().map(|q| q.0).fold(f32::MAX, f32::min).floor() as i32;
        let maxx = p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil() as i32;
        let miny = p.iter().map(|q| q.1).fold(f32::MAX, f32::min).floor() as i32;
        let maxy = p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil() as i32;
        let inside = |x: f32, y: f32| {
            let n = p.len();
            let mut sign = 0.0f32;
            for i in 0..n {
                let (ax, ay) = p[i];
                let (bx, by) = p[(i + 1) % n];
                let c = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
                if c != 0.0 {
                    if sign == 0.0 {
                        sign = c.signum();
                    } else if c.signum() != sign {
                        return false;
                    }
                }
            }
            true
        };
        for y in miny..maxy {
            for x in minx..maxx {
                let mut n = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        if inside(x as f32 + (sx as f32 + 0.5) / 4.0, y as f32 + (sy as f32 + 0.5) / 4.0) {
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    cv.put_pub(x, y, color, (n * 255 / 16) as u32);
                }
            }
        }
    }
}

impl Canvas {
    pub fn put_pub(&mut self, x: i32, y: i32, c: Color, k: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            let i = (y * self.w + x) as usize;
            let a = ((c >> 24) * k + 127) / 255;
            let d = self.px[i];
            // Composición "over" con alfa de destino (las hojas tienen transparencia).
            let da = d >> 24;
            let oa = a + da * (255 - a) / 255;
            if oa == 0 {
                return;
            }
            let ch = |s: u32| {
                let sc = (c >> s) & 0xFF;
                let dc = (d >> s) & 0xFF;
                ((sc * a + dc * da * (255 - a) / 255) / oa) << s
            };
            self.px[i] = (oa << 24) | ch(16) | ch(8) | ch(0);
        }
    }
}

/// Aluminio cepillado: vetas horizontales largas (ruido por fila suavizado a lo largo de x) que
/// aclaran u oscurecen un poco el panel. Determinista; solo al generar el skin.
fn brushed(cv: &mut Canvas, r: Rect, z: f32, amount: f32) {
    let h = |a: u32, b: u32| -> f32 {
        let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B);
        x ^= x >> 15;
        x = x.wrapping_mul(0x2C1B_3C6D);
        x ^= x >> 12;
        (x & 0xFFFF) as f32 / 65535.0 * 2.0 - 1.0
    };
    // Vetas de ~0,35 unidades de alto y tramos de ~40 unidades a lo largo.
    let seg = (40.0 * z).max(8.0);
    for y in 0..r.h {
        let row = (y as f32 / (0.35 * z).max(1.0)) as u32;
        let base = h(row, 7) * 0.6;
        for x in 0..r.w {
            let u = x as f32 / seg;
            let (i, f) = (u.floor() as u32, u.fract());
            let f = f * f * (3.0 - 2.0 * f);
            let along = h(row, i + 11) * (1.0 - f) + h(row, i + 12) * f;
            let v = (base + along * 0.4) * amount;
            let (c, k) = if v > 0.0 { (0xFFFFFFFF, v * 34.0) } else { (0xFF000000, -v * 26.0) };
            if k >= 1.0 {
                cv.put_pub(r.x + x, r.y + y, c, k as u32);
            }
        }
    }
}

/// Medallón con la bandera de España (rojo-gualda-rojo, 1:2:1) en tonos apagados para no
/// saturar sobre el panel gris: volumen con luz arriba-izquierda, borde fino oscuro, brillo
/// suave y sombra. Centro y radio en unidades de skin; supermuestreo 4×4.
fn flag_badge(g: &G, cv: &mut Canvas, cx: f32, cy: f32, r: f32) {
    let z = g.z;
    let (cx, cy, r) = (cx * z, cy * z, r * z);
    let red = (0xA8u8, 0x4A, 0x44);
    let gold = (0xCC, 0xA9, 0x55);
    let pad = (1.5 * z).ceil() as i32;
    let (x0, y0) = ((cx - r) as i32 - pad, (cy - r) as i32 - pad);
    let (x1, y1) = ((cx + r) as i32 + pad + 1, (cy + r) as i32 + pad + 1);
    // Sombra: disco desplazado abajo-derecha con borde difuso.
    let (sx, sy, soft) = (cx + 0.45 * z, cy + 0.7 * z, 1.1 * z);
    for y in y0..y1 {
        for x in x0..x1 {
            let d = (((x as f32 + 0.5) - sx).powi(2) + ((y as f32 + 0.5) - sy).powi(2)).sqrt();
            let a = ((r + soft - d) / (2.0 * soft)).clamp(0.0, 1.0);
            if a > 0.0 {
                cv.put_pub(x, y, 0xFF000000, (a * 110.0) as u32);
            }
        }
    }
    for y in y0..y1 {
        for x in x0..x1 {
            let (mut n, mut acc) = (0u32, [0f32; 3]);
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0 - cx;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0 - cy;
                    let d = (px * px + py * py).sqrt();
                    if d > r {
                        continue;
                    }
                    n += 1;
                    let (nx, ny) = (px / r, py / r);
                    let base = if ny.abs() < 0.5 { gold } else { red };
                    // Volumen: luz desde arriba-izquierda y caída hacia el borde.
                    let lit = 1.0 + 0.16 * (-nx - ny) * 0.7 - 0.22 * (nx * nx + ny * ny);
                    // Borde fino oscuro y brillo especular suave.
                    let rim = ((d - (r - 0.55 * z)) / (0.55 * z)).clamp(0.0, 1.0);
                    let spec = (1.0 - (((nx + 0.38).powi(2) + (ny + 0.42).powi(2)).sqrt() / 0.42)).clamp(0.0, 1.0).powi(2) * 0.35;
                    for (i, c) in [base.0, base.1, base.2].into_iter().enumerate() {
                        let v = c as f32 * lit;
                        let v = v * (1.0 - 0.45 * rim);
                        acc[i] += v + (255.0 - v) * spec;
                    }
                }
            }
            if n > 0 {
                let ch = |v: f32| (v / n as f32).clamp(0.0, 255.0) as u32;
                let col = 0xFF00_0000 | (ch(acc[0]) << 16) | (ch(acc[1]) << 8) | ch(acc[2]);
                cv.put_pub(x, y, col, n * 255 / 16);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Ico {
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
}

fn icon(g: &G, cv: &mut Canvas, r: Rect, ico: Ico, col: Color) {
    let (cx, cy) = ((r.x as f32 + r.w as f32 / 2.0) / g.z, (r.y as f32 + r.h as f32 / 2.0) / g.z);
    let s = 2.9f32;
    let tri = |x0: f32, d: f32| vec![(x0, cy - s), (x0 + d * s * 1.5, cy), (x0, cy + s)];
    match ico {
        Ico::Play => g.poly(cv, &tri(cx - 2.0, 1.0), 0, 0, col),
        Ico::Pause => {
            g.poly(cv, &[(cx - 2.6, cy - s), (cx - 1.0, cy - s), (cx - 1.0, cy + s), (cx - 2.6, cy + s)], 0, 0, col);
            g.poly(cv, &[(cx + 1.0, cy - s), (cx + 2.6, cy - s), (cx + 2.6, cy + s), (cx + 1.0, cy + s)], 0, 0, col);
        }
        Ico::Stop => g.poly(cv, &[(cx - s, cy - s), (cx + s, cy - s), (cx + s, cy + s), (cx - s, cy + s)], 0, 0, col),
        Ico::Next => {
            g.poly(cv, &tri(cx - 3.5, 1.0), 0, 0, col);
            g.poly(cv, &[(cx + 1.6, cy - s), (cx + 2.6, cy - s), (cx + 2.6, cy + s), (cx + 1.6, cy + s)], 0, 0, col);
        }
        Ico::Prev => {
            g.poly(cv, &tri(cx + 3.5, -1.0), 0, 0, col);
            g.poly(cv, &[(cx - 2.6, cy - s), (cx - 1.6, cy - s), (cx - 1.6, cy + s), (cx - 2.6, cy + s)], 0, 0, col);
        }
        Ico::Eject => {
            g.poly(cv, &[(cx - 4.0, cy + 0.5), (cx, cy - 3.5), (cx + 4.0, cy + 0.5)], 0, 0, col);
            g.poly(cv, &[(cx - 4.0, cy + 1.8), (cx + 4.0, cy + 1.8), (cx + 4.0, cy + 3.2), (cx - 4.0, cy + 3.2)], 0, 0, col);
        }
    }
}

/// Dígito de 7 segmentos en una celda lógica de 9×13.
fn digit(g: &G, cv: &mut Canvas, ox: f32, oy: f32, d: Option<u8>, col: Color, dim: Color) {
    // Segmentos: a b c d e f g
    const MAP: [u8; 10] = [0b1111110, 0b0110000, 0b1101101, 0b1111001, 0b0110011, 0b1011011, 0b1011111, 0b1110000, 0b1111111, 0b1111011];
    let on = d.map(|d| MAP[d as usize]).unwrap_or(0);
    let (x0, x1, y0, ym, y1, t) = (ox + 1.2, ox + 7.8, oy + 0.8, oy + 6.5, oy + 12.2, 1.25f32);
    let seg = |i: u8| -> Vec<(f32, f32)> {
        match i {
            0 => vec![(x0 + 0.6, y0), (x1 - 0.6, y0), (x1 - 0.6 - t, y0 + t), (x0 + 0.6 + t, y0 + t)],
            1 => vec![(x1, y0 + 0.6), (x1, ym - 0.4), (x1 - t, ym - 0.4 - t * 0.5), (x1 - t, y0 + 0.6 + t)],
            2 => vec![(x1, ym + 0.4), (x1, y1 - 0.6), (x1 - t, y1 - 0.6 - t), (x1 - t, ym + 0.4 + t * 0.5)],
            3 => vec![(x0 + 0.6 + t, y1 - t), (x1 - 0.6 - t, y1 - t), (x1 - 0.6, y1), (x0 + 0.6, y1)],
            4 => vec![(x0, ym + 0.4), (x0 + t, ym + 0.4 + t * 0.5), (x0 + t, y1 - 0.6 - t), (x0, y1 - 0.6)],
            5 => vec![(x0, y0 + 0.6), (x0 + t, y0 + 0.6 + t), (x0 + t, ym - 0.4 - t * 0.5), (x0, ym - 0.4)],
            _ => vec![(x0 + 0.6, ym), (x0 + 0.6 + t, ym - t * 0.5), (x1 - 0.6 - t, ym - t * 0.5), (x1 - 0.6, ym), (x1 - 0.6 - t, ym + t * 0.5), (x0 + 0.6 + t, ym + t * 0.5)],
        }
    };
    for i in 0..7u8 {
        let lit = on & (1 << (6 - i)) != 0;
        g.poly(cv, &seg(i), 0, 0, if lit { col } else { dim });
    }
}

/// Genera todas las hojas a escala `z` (píxeles por unidad lógica).
/// Botón de ventana dibujado con geometría (sin depender de glifos de la fuente):
/// 0 = opciones (≡), 1 = minimizar, 2 = compacto, 3 = cerrar.
fn win_btn(g: &G, cv: &mut Canvas, r: Rect, kind: u8, pressed: bool) {
    let z = g.z;
    g.bevel(cv, r, if pressed { PAL.btn_bot } else { PAL.btn_top }, if pressed { PAL.btn_top } else { PAL.btn_bot }, pressed);
    let (x0, y0) = (r.x as f32, r.y as f32);
    let (w, h) = (r.w as f32, r.h as f32);
    let t = (0.8 * z).max(1.0);
    let c = PAL.btn_text;
    let hl = |cv: &mut Canvas, y: f32, xa: f32, xb: f32| cv.fill(Rect::new((x0 + xa) as i32, (y0 + y) as i32, (xb - xa).max(1.0) as i32, t as i32), c);
    match kind {
        0 => {
            for k in 0..3 {
                hl(cv, h * (0.28 + 0.22 * k as f32), w * 0.25, w * 0.75);
            }
        }
        1 => hl(cv, h * 0.66, w * 0.25, w * 0.75),
        2 => {
            hl(cv, h * 0.28, w * 0.25, w * 0.75);
            hl(cv, h * 0.66, w * 0.25, w * 0.75);
            cv.fill(Rect::new((x0 + w * 0.25) as i32, (y0 + h * 0.28) as i32, t as i32, (h * 0.38 + t) as i32), c);
            cv.fill(Rect::new((x0 + w * 0.75 - t) as i32, (y0 + h * 0.28) as i32, t as i32, (h * 0.38 + t) as i32), c);
        }
        _ => {
            let (a, b) = (0.27, 0.73);
            let n = t.round().max(1.0) as i32;
            for k in 0..n {
                let o = k as f32 - (n - 1) as f32 / 2.0;
                cv.line(x0 + w * a + o, y0 + h * a, x0 + w * b + o, y0 + h * b, c);
                cv.line(x0 + w * a + o, y0 + h * b, x0 + w * b + o, y0 + h * a, c);
            }
        }
    }
}

/// Hojas `gen` y `genex` del skin propio (escala `z`), para que las ventanas genéricas (radio,
/// editor de etiquetas…) lleven su aspecto como con los skins de Winamp que las traen. Sin
/// letras en la fila del título: se escribe con la fuente del sistema.
pub fn gen_sheets(z: f32) -> (Img, Img) {
    let g = G { z, font: None };
    let mut cv = g.canvas(Sheet::Gen);
    let bar = |cv: &mut Canvas, r: Rect, on: bool| {
        cv.round_rect(r, 0.0, if on { 0xFFE8E9EC } else { 0xFFDCDDE0 }, if on { 0xFFC8CACF } else { 0xFFC3C5CA });
        brushed(cv, r, z, 0.8);
        let t = (0.6 * z).max(1.0) as i32;
        cv.fill(Rect::new(r.x, r.y, r.w, t), with_alpha(0xFFFFFFFF, 150));
    };
    for sfx in ["_SELECTED", ""] {
        let on = !sfx.is_empty();
        for n in ["GEN_TOP_LEFT", "GEN_TOP_LEFT_END", "GEN_TOP_CENTER_FILL", "GEN_TOP_RIGHT_END", "GEN_TOP_LEFT_RIGHT_FILL", "GEN_TOP_RIGHT"] {
            let r = g.sp(&format!("{n}{sfx}"));
            bar(&mut cv, r, on);
            // Rayas finas a los lados del título (como la barra de la lista).
            if n == "GEN_TOP_LEFT_RIGHT_FILL" || n == "GEN_TOP_LEFT_END" || n == "GEN_TOP_RIGHT_END" {
                let ly = r.y + (10.0 * z) as i32;
                cv.fill(Rect::new(r.x, ly, r.w, (0.5 * z).max(1.0) as i32), with_alpha(if on { PAL.accent } else { PAL.edge_lo }, 110));
            }
        }
        // Botón de cerrar en la esquina derecha (x 14, y 3 de la pieza).
        let r = g.sp(&format!("GEN_TOP_RIGHT{sfx}"));
        win_btn(&g, &mut cv, Rect::new(r.x + (14.0 * z) as i32, r.y + (3.0 * z) as i32, (9.0 * z) as i32, (9.0 * z) as i32), 3, false);
    }
    win_btn(&g, &mut cv, g.sp("GEN_CLOSE_SELECTED"), 3, true);
    // Laterales y pie: panel plateado con bisel.
    let side = lerp_color(PAL.panel_top, PAL.panel_bot, 0.5);
    let t = (0.6 * z).max(1.0) as i32;
    for n in ["GEN_MIDDLE_LEFT", "GEN_MIDDLE_LEFT_BOTTOM", "GEN_MIDDLE_RIGHT", "GEN_MIDDLE_RIGHT_BOTTOM"] {
        let r = g.sp(n);
        cv.fill(r, side);
        let left = n.contains("LEFT");
        let (outer, inner) = if left { (r.x, r.x + r.w - t) } else { (r.x + r.w - t, r.x) };
        cv.fill(Rect::new(outer, r.y, t, r.h), with_alpha(PAL.edge_hi, 160));
        cv.fill(Rect::new(inner, r.y, t, r.h), PAL.edge_lo);
    }
    for n in ["GEN_BOTTOM_LEFT", "GEN_BOTTOM_RIGHT", "GEN_BOTTOM_FILL"] {
        let r = g.sp(n);
        cv.round_rect(r, 0.0, side, PAL.panel_bot);
        brushed(&mut cv, r, z, 0.6);
        cv.fill(Rect::new(r.x, r.y, r.w, t), PAL.edge_lo);
        cv.fill(Rect::new(r.x, r.y + r.h - t, r.w, t), with_alpha(0xFF000000, 90));
    }
    let gen_img = cv.into_img();

    let mut cv = g.canvas(Sheet::GenEx);
    for (n, pressed) in [("GENEX_BUTTON", false), ("GENEX_BUTTON_PRESSED", true)] {
        let r = g.sp(n).shrink((0.5 * z) as i32);
        g.bevel(&mut cv, r, if pressed { PAL.btn_bot } else { PAL.btn_top }, PAL.btn_bot, pressed);
    }
    for (n, up, pressed) in [("GENEX_SCROLL_UP", true, false), ("GENEX_SCROLL_DOWN", false, false), ("GENEX_SCROLL_UP_PRESSED", true, true), ("GENEX_SCROLL_DOWN_PRESSED", false, true)] {
        let r = g.sp(n);
        g.bevel(&mut cv, r.shrink((0.5 * z) as i32), if pressed { PAL.btn_bot } else { PAL.btn_top }, PAL.btn_bot, pressed);
        let (cx, cy) = ((r.x as f32 + r.w as f32 / 2.0) / z, (r.y as f32 + r.h as f32 / 2.0) / z);
        let d = if up { -1.0 } else { 1.0 };
        g.poly(&mut cv, &[(cx - 3.0, cy - 1.5 * d), (cx + 3.0, cy - 1.5 * d), (cx, cy + 1.5 * d)], 0, 0, PAL.btn_text);
    }
    for (n, pressed) in [("GENEX_VSCROLL_THUMB", false), ("GENEX_VSCROLL_THUMB_PRESSED", true)] {
        g.thumb(&mut cv, g.sp(n).shrink((1.0 * z) as i32), pressed);
    }
    // Colores (x = 48 + 2·i, fila 0): lista oscura como la del skin, ventana plateada.
    let cols: [(usize, Color); 11] = [
        (0, 0xFF0B0F12),
        (1, 0xFFE6E8EE),
        (2, 0xFFC9CBD0),
        (3, PAL.btn_text),
        (4, 0xFF26282D),
        (5, 0xFF8D9096),
        (6, 0xFF1F5A52),
        (7, 0xFFDCDDE0),
        (8, 0xFF26282D),
        (18, 0xFFFFFFFF),
        (19, 0xFF2A7A6E),
    ];
    for (i, c) in cols {
        let x = ((48 + 2 * i) as f32 * z).round() as i32;
        cv.fill(Rect::new(x, 0, (2.0 * z).ceil() as i32, (1.0 * z).ceil() as i32), c);
    }
    (gen_img, cv.into_img())
}

pub fn generate(z: f32, font: Option<&mut Font>) -> Skin {
    let mut g = G { z, font };
    let mut skin = Skin::empty();
    skin.scale = z;
    skin.viscolor = Some(viscolor());
    skin.pledit = Some(kinamp_skin::PlStyle {
        normal: PAL.lcd_text,
        current: 0xFFFFFFFF,
        normal_bg: PAL.lcd,
        selected_bg: 0xFF1F3D5C,
        font: String::new(),
    });

    // ---------------- MAIN
    let mut cv = g.canvas(Sheet::Main);
    let full = g.r(0.0, 0.0, 275.0, 116.0);
    g.panel(&mut cv, full);
    // Pantalla izquierda: contiene la barra O-A-I-D-V (10,22 8×43 → hasta y 65) con margen;
    // antes acababa en y 63 y la barra asomaba por debajo.
    let lcd_l = g.r(8.0, 19.0, 97.0, 48.0);
    g.lcd(&mut cv, lcd_l);
    let lcd_r = g.r(108.0, 22.0, 162.0, 33.0);
    g.lcd(&mut cv, lcd_r);
    // Rótulos fijos de la pantalla: entre el segmento apagado y el texto, para que se lean.
    let lbl = lerp_color(PAL.lcd_dim, PAL.lcd_text, 0.45);
    g.text(&mut cv, "kbps", g.r(127.0, 41.5, 22.0, 9.0), 5.5, lbl, false);
    g.text(&mut cv, "kHz", g.r(167.0, 41.5, 20.0, 9.0), 5.5, lbl, false);
    // Surcos de volumen/balance y barra de posición.
    for r in [g.r(105.0, 56.0, 72.0, 15.0), g.r(175.0, 56.0, 42.0, 15.0), g.r(14.0, 71.0, 252.0, 12.0)] {
        g.groove(&mut cv, r, 2.0 * z, 0xFF8D9096, 0xFFB2B4BA);
    }
    // Esquina inferior derecha (botón «Acerca de», 253,91 13×15): medallón con la bandera.
    flag_badge(&g, &mut cv, 259.5, 98.5, 6.2);
    skin.set_sheet(Sheet::Main, cv.into_img());

    // ---------------- TITLEBAR
    let mut cv = g.canvas(Sheet::Titlebar);
    for (name, on) in [("MAIN_TITLE_BAR_SELECTED", true), ("MAIN_TITLE_BAR", false)] {
        let r = g.sp(name);
        cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
        let line = if on { PAL.accent } else { PAL.edge_hi };
        let ly = r.y + r.h / 2;
        cv.fill(Rect::new(r.x + (22.0 * z) as i32, ly, (70.0 * z) as i32, (0.5 * z).max(1.0) as i32), with_alpha(line, 120));
        cv.fill(Rect::new(r.x + (183.0 * z) as i32, ly, (52.0 * z) as i32, (0.5 * z).max(1.0) as i32), with_alpha(line, 120));
        g.text(&mut cv, "K I N A M P", Rect::new(r.x + (92.0 * z) as i32, r.y, (91.0 * z) as i32, r.h), 6.5, if on { TEAL_DARK } else { PAL.title_off }, true);
    }
    for (kind, base) in ["MAIN_OPTIONS_BUTTON", "MAIN_MINIMIZE_BUTTON", "MAIN_SHADE_BUTTON", "MAIN_CLOSE_BUTTON"].into_iter().enumerate() {
        for (suffix, pressed) in [("", false), ("_DEPRESSED", true)] {
            win_btn(&g, &mut cv, g.sp(&format!("{base}{suffix}")), kind as u8, pressed);
        }
    }
    // Como en los skins clásicos, la barra de título lleva los botones pintados
    // (el motor solo superpone la versión pulsada).
    for name in ["MAIN_TITLE_BAR_SELECTED", "MAIN_TITLE_BAR"] {
        let r = g.sp(name);
        for (kind, x) in [(0u8, 6.0), (1, 244.0), (2, 254.0), (3, 264.0)] {
            win_btn(&g, &mut cv, Rect::new(r.x + (x * z) as i32, r.y + (3.0 * z) as i32, (9.0 * z) as i32, (9.0 * z) as i32), kind, false);
        }
    }
    // Barra O-A-I-D-V: letras en los tramos de Webamp (y 3/11/18/25/33, alto 8/7/7/8/7).
    let letters = [("O", 3.0, 8.0), ("A", 11.0, 7.0), ("I", 18.0, 7.0), ("D", 25.0, 8.0), ("V", 33.0, 7.0)];
    // Dentro de la pantalla: fondo oscuro como ella, letras grises y la activa en verde agua.
    let clutter_txt = 0xFF7E838C;
    for (name, col) in [("MAIN_CLUTTER_BAR_BACKGROUND", clutter_txt), ("MAIN_CLUTTER_BAR_BACKGROUND_DISABLED", with_alpha(clutter_txt, 90))] {
        let r = g.sp(name);
        cv.round_rect(r, 1.0 * z, 0xFF16181C, 0xFF0E1013);
        for (l, dy, h) in letters {
            g.text(&mut cv, l, Rect::new(r.x, r.y + (dy * z) as i32, r.w, (h * z) as i32), 6.0, col, true);
        }
    }
    for (l, _, h) in letters {
        let r = g.sp(&format!("MAIN_CLUTTER_BAR_BUTTON_{l}_SELECTED"));
        let _ = h;
        cv.round_rect(r, 1.0 * z, 0xFF16181C, 0xFF0E1013);
        cv.round_rect(r, 1.0 * z, with_alpha(PAL.lcd_text, 40), with_alpha(PAL.lcd_text, 40));
        g.text(&mut cv, l, r, 6.0, PAL.lcd_text, true);
    }
    // Modo compacto: barra con botones, ventanas LCD (visualizador 79,5 y tiempo 127,4),
    // mini transporte (169–225) y surco de posición (226,4).
    for (name, on) in [("MAIN_SHADE_BACKGROUND_SELECTED", true), ("MAIN_SHADE_BACKGROUND", false)] {
        let r = g.sp(name);
        let at = |x: f32, y: f32, w: f32, h: f32| Rect::new(r.x + (x * z) as i32, r.y + (y * z) as i32, (w * z) as i32, (h * z) as i32);
        cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
        g.text(&mut cv, "KINAMP", at(18.0, 0.0, 56.0, 14.0), 5.5, if on { TEAL_DARK } else { PAL.title_off }, true);
        for rr in [at(78.0, 4.0, 40.0, 7.0), at(125.0, 3.0, 30.0, 8.0)] {
            cv.round_rect(rr, 1.0 * z, PAL.lcd, PAL.lcd);
        }
        for (x, w, ico) in [(169.0, 7.0, Ico::Prev), (176.0, 10.0, Ico::Play), (186.0, 9.0, Ico::Pause), (195.0, 9.0, Ico::Stop), (204.0, 10.0, Ico::Next), (215.0, 10.0, Ico::Eject)] {
            icon(&g, &mut cv, at(x, 3.0, w, 8.0), ico, if on { TEAL_DARK } else { PAL.title_off });
        }
        for (kind, x) in [(0u8, 6.0), (1, 244.0), (2, 254.0), (3, 264.0)] {
            win_btn(&g, &mut cv, at(x, 3.0, 9.0, 9.0), kind, false);
        }
    }
    for (name, pressed) in [("MAIN_SHADE_BUTTON_SELECTED", false), ("MAIN_SHADE_BUTTON_SELECTED_DEPRESSED", true)] {
        win_btn(&g, &mut cv, g.sp(name), 2, pressed);
    }
    let r = g.sp("MAIN_SHADE_POSITION_BACKGROUND");
    cv.round_rect(r, 1.0 * z, 0xFF8D9096, 0xFFB2B4BA);
    for name in ["MAIN_SHADE_POSITION_THUMB", "MAIN_SHADE_POSITION_THUMB_LEFT", "MAIN_SHADE_POSITION_THUMB_RIGHT"] {
        cv.round_rect(g.sp(name), 1.0 * z, PAL.accent, PAL.accent);
    }
    skin.set_sheet(Sheet::Titlebar, cv.into_img());

    // ---------------- CBUTTONS
    let mut cv = g.canvas(Sheet::Cbuttons);
    for (base, ico) in [
        ("MAIN_PREVIOUS_BUTTON", Ico::Prev),
        ("MAIN_PLAY_BUTTON", Ico::Play),
        ("MAIN_PAUSE_BUTTON", Ico::Pause),
        ("MAIN_STOP_BUTTON", Ico::Stop),
        ("MAIN_NEXT_BUTTON", Ico::Next),
        ("MAIN_EJECT_BUTTON", Ico::Eject),
    ] {
        for (suffix, pressed) in [("", false), ("_ACTIVE", true)] {
            // Fondo opaco del panel bajo el botón: las esquinas suavizadas no se mezclan con el
            // transparente de la hoja (dejaban un halo oscuro). y ≈ 88–106 de 116.
            cv.fill(g.sp(&format!("{base}{suffix}")), lerp_color(PAL.panel_top, PAL.panel_bot, 0.84));
            let r = g.sp(&format!("{base}{suffix}")).shrink((0.5 * z) as i32);
            let rad = 3.2 * z;
            if pressed {
                // Hundido: más oscuro, sombra interior arriba e icono desplazado medio punto.
                cv.round_rect(r, rad, 0xFFA9ABB1, 0xFFC6C8CD);
                cv.round_rect(Rect::new(r.x, r.y, r.w, r.h / 3), rad, with_alpha(0xFF000000, 130), with_alpha(0xFF000000, 0));
                let rr = Rect::new(r.x + (0.5 * z) as i32, r.y + (0.5 * z) as i32, r.w, r.h);
                icon(&g, &mut cv, rr, ico, TEAL_DARK);
            } else {
                // Sombra proyectada en el margen inferior y contorno fino: el botón «flota».
                let m = (0.5 * z).max(1.0) as i32;
                cv.round_rect(Rect::new(r.x, r.y + m, r.w, r.h), rad, with_alpha(0xFF000000, 70), with_alpha(0xFF000000, 70));
                cv.round_rect(r, rad, 0xFF8E9197, 0xFF7A7D84);
                let r = r.shrink((0.5 * z).max(1.0) as i32);
                cv.round_rect(r, rad, PAL.btn_top, PAL.btn_bot);
                cv.round_rect(Rect::new(r.x + 1, r.y + 1, r.w - 2, r.h / 2), rad, with_alpha(0xFFFFFFFF, 34), with_alpha(0xFFFFFFFF, 4));
                let t = (0.5 * z).max(1.0) as i32;
                cv.fill(Rect::new(r.x + (rad as i32), r.y + r.h - t, r.w - 2 * rad as i32, t), with_alpha(0xFF000000, 110));
                icon(&g, &mut cv, r, ico, PAL.btn_text);
            }
        }
    }
    skin.set_sheet(Sheet::Cbuttons, cv.into_img());

    // ---------------- SHUFREP (shuffle, repeat, EQ, PL)
    let mut cv = g.canvas(Sheet::Shufrep);
    for (base, label) in [("MAIN_SHUFFLE_BUTTON", "SHUFFLE"), ("MAIN_REPEAT_BUTTON", "REP"), ("MAIN_EQ_BUTTON", "EQ"), ("MAIN_PLAYLIST_BUTTON", "PL")] {
        let states: &[(&str, bool, bool)] = if base.contains("EQ_") || base.contains("PLAYLIST") {
            &[("", false, false), ("_SELECTED", false, true), ("_DEPRESSED", true, false), ("_DEPRESSED_SELECTED", true, true)]
        } else {
            &[("", false, false), ("_DEPRESSED", true, false), ("_SELECTED", false, true), ("_SELECTED_DEPRESSED", true, true)]
        };
        for &(suffix, pressed, sel) in states {
            let y = if base.contains("EQ_") || base.contains("PLAYLIST") { 0.5 } else { 0.84 };
            cv.fill(g.sp(&format!("{base}{suffix}")), lerp_color(PAL.panel_top, PAL.panel_bot, y));
            let r = g.sp(&format!("{base}{suffix}")).shrink((0.5 * z) as i32);
            g.bevel(&mut cv, r, if pressed { PAL.btn_bot } else { PAL.btn_top }, PAL.btn_bot, pressed);
            let led = Rect::new(r.x + (2.5 * z) as i32, r.y + r.h / 2 - (1.2 * z) as i32, (2.4 * z) as i32, (2.4 * z) as i32);
            cv.round_rect(led, 1.2 * z, if sel { PAL.lcd_text } else { 0xFF20262A }, if sel { 0xFF3FA898 } else { 0xFF161A1C });
            let tr = Rect::new(r.x + (5.0 * z) as i32, r.y, r.w - (5.0 * z) as i32, r.h);
            g.text(&mut cv, label, tr, 5.5, if sel { TEAL_DARK } else { PAL.btn_text }, true);
        }
    }
    skin.set_sheet(Sheet::Shufrep, cv.into_img());

    // ---------------- POSBAR
    let mut cv = g.canvas(Sheet::Posbar);
    let r = g.sp("MAIN_POSITION_SLIDER_BACKGROUND");
    g.groove(&mut cv, r.shrink((2.0 * z) as i32), 1.5 * z, 0xFF101114, 0xFF19181C);
    for (name, sel) in [("MAIN_POSITION_SLIDER_THUMB", false), ("MAIN_POSITION_SLIDER_THUMB_SELECTED", true)] {
        let r = g.sp(name);
        g.thumb(&mut cv, r, sel);
        cv.fill(Rect::new(r.x + r.w / 2, r.y + (2.0 * z) as i32, (0.6 * z).max(1.0) as i32, r.h - (4.0 * z) as i32), PAL.btn_bot);
    }
    skin.set_sheet(Sheet::Posbar, cv.into_img());

    // ---------------- VOLUME / BALANCE (28 fotogramas cada 15 px)
    for (sh, base, x0, w) in [(Sheet::Volume, "MAIN_VOLUME", 0.0, 68.0), (Sheet::Balance, "MAIN_BALANCE", 9.0, 38.0)] {
        let mut cv = g.canvas(sh);
        for n in 0..28 {
            let f = n as f32 / 27.0;
            let r = g.r(x0, n as f32 * 15.0, w, 13.0);
            let track = r.shrink((3.0 * z) as i32);
            g.groove(&mut cv, track, 1.5 * z, 0xFF101114, 0xFF19181C);
            let fill_c = if sh == Sheet::Volume { lerp_color(0xFF2FD08A, 0xFFF05A3C, f) } else { lerp_color(0xFF6CE8D4, 0xFFE8C85A, f) };
            let fw = if sh == Sheet::Volume { (track.w as f32 * f) as i32 } else { (track.w as f32 * 0.5 * f) as i32 };
            let fx = if sh == Sheet::Volume { track.x } else { track.x + track.w / 2 - fw / 2 };
            cv.round_rect(Rect::new(fx, track.y, fw.max(1), track.h), 1.5 * z, fill_c, lerp_color(fill_c, 0xFF000000, 0.35));
        }
        for (suffix, sel) in [("_THUMB", false), (if sh == Sheet::Volume { "_THUMB_SELECTED" } else { "_THUMB_ACTIVE" }, true)] {
            let r = g.sp(&format!("{base}{suffix}"));
            g.thumb(&mut cv, r, sel);
        }
        skin.set_sheet(sh, cv.into_img());
    }

    // ---------------- NUMBERS / NUMS_EX
    for (sh, suf) in [(Sheet::Numbers, ""), (Sheet::NumsEx, "_EX")] {
        let mut cv = g.canvas(sh);
        for d in 0..10u8 {
            let s = sprite(&format!("DIGIT_{d}{suf}")).unwrap();
            digit(&g, &mut cv, s.2 as f32, s.3 as f32, Some(d), PAL.lcd_text, with_alpha(PAL.lcd_dim, 70));
        }
        if sh == Sheet::NumsEx {
            for (name, minus) in [("NO_MINUS_SIGN_EX", false), ("MINUS_SIGN_EX", true)] {
                let s = sprite(name).unwrap();
                let r = g.r(s.2 as f32 + 1.5, s.3 as f32 + 6.0, 6.0, 1.3);
                cv.fill(r, if minus { PAL.lcd_text } else { with_alpha(PAL.lcd_dim, 70) });
            }
        } else {
            for (name, minus) in [("NO_MINUS_SIGN", false), ("MINUS_SIGN", true)] {
                let r = g.sp(name);
                cv.fill(r, if minus { PAL.lcd_text } else { 0 });
            }
        }
        skin.set_sheet(sh, cv.into_img());
    }

    // ---------------- TEXT (celdas 5×6)
    let mut cv = g.canvas(Sheet::Text);
    let chars = "abcdefghijklmnopqrstuvwxyz\"@ 0123456789….:()-'!_+\\/[]^&%,=$#åöä?*";
    for ch in chars.chars() {
        if let Some((col, row)) = text_cell(ch) {
            let r = g.r(col as f32 * 5.0, row as f32 * 6.0, 5.0, 6.0);
            let s = ch.to_uppercase().to_string();
            let tr = Rect::new(r.x, r.y - (0.3 * z) as i32, r.w, r.h);
            // Halo tenue: la letra en baja opacidad desplazada alrededor, luego la nítida.
            let d = (0.45 * z).round().max(1.0) as i32;
            for (dx, dy) in [(-d, 0), (d, 0), (0, -d), (0, d)] {
                g.text(&mut cv, &s, Rect::new(tr.x + dx, tr.y + dy, tr.w, tr.h), 6.2, with_alpha(PAL.lcd_text, 38), true);
            }
            g.text(&mut cv, &s, tr, 6.2, PAL.lcd_text, true);
        }
    }
    skin.set_sheet(Sheet::Text, cv.into_img());

    // ---------------- MONOSTER / PLAYPAUS
    let mut cv = g.canvas(Sheet::Monoster);
    for (name, label, on) in [("MAIN_STEREO", "STEREO", false), ("MAIN_STEREO_SELECTED", "STEREO", true), ("MAIN_MONO", "MONO", false), ("MAIN_MONO_SELECTED", "MONO", true)] {
        let r = g.sp(name);
        g.text(&mut cv, label, r, 5.5, if on { PAL.lcd_text } else { with_alpha(PAL.lcd_dim, 200) }, true);
    }
    skin.set_sheet(Sheet::Monoster, cv.into_img());
    let mut cv = g.canvas(Sheet::Playpaus);
    for (name, ico) in [("MAIN_PLAYING_INDICATOR", Some(Ico::Play)), ("MAIN_PAUSED_INDICATOR", Some(Ico::Pause)), ("MAIN_STOPPED_INDICATOR", Some(Ico::Stop))] {
        let r = g.sp(name);
        if let Some(i) = ico {
            icon(&g, &mut cv, r.shrink((1.5 * z) as i32), i, PAL.lcd_text);
        }
    }
    skin.set_sheet(Sheet::Playpaus, cv.into_img());

    // ---------------- EQMAIN
    let mut cv = g.canvas(Sheet::Eqmain);
    let bg = g.sp("EQ_WINDOW_BACKGROUND");
    g.panel(&mut cv, bg);
    for (name, on) in [("EQ_TITLE_BAR_SELECTED", true), ("EQ_TITLE_BAR", false)] {
        let r = g.sp(name);
        cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
        g.text(&mut cv, "EQUALIZER", r, 6.5, if on { TEAL_DARK } else { PAL.title_off }, true);
        for (kind, x) in [(2u8, 254.0), (3, 264.0)] {
            win_btn(&g, &mut cv, Rect::new(r.x + (x * z) as i32, r.y + (3.0 * z) as i32, (9.0 * z) as i32, (9.0 * z) as i32), kind, false);
        }
    }
    // El fondo de ventana incluye su barra de título activa (se sobrescribe al dibujar).
    let tb = g.sp("EQ_TITLE_BAR_SELECTED");
    let tbi = Img { w: cv.w as u32, h: cv.h as u32, px: cv.px.clone() };
    cv.blit(&tbi, tb, 0, 0, 255);
    g.lcd(&mut cv, g.r(84.0, 15.0, 117.0, 23.0));
    for (txt, y) in [("+12", 36.0), ("0", 64.0), ("-12", 95.0)] {
        g.text(&mut cv, txt, g.r(45.0, y, 22.0, 8.0), 5.5, PAL.title_off, true);
    }
    g.text(&mut cv, "PREAMP", g.r(10.0, 103.0, 36.0, 9.0), 5.5, PAL.title_off, true);
    for (i, f) in ["60", "170", "310", "600", "1K", "3K", "6K", "12K", "14K", "16K"].iter().enumerate() {
        g.text(&mut cv, f, g.r(74.0 + 18.0 * i as f32, 103.0, 22.0, 9.0), 5.5, PAL.title_off, true);
    }
    for n in 0..28u32 {
        let x = 13.0 + (n % 14) as f32 * 15.0;
        let y = 164.0 + (n / 14) as f32 * 65.0;
        let r = g.r(x, y, 14.0, 63.0);
        let track = g.r(x + 5.5, y + 1.0, 3.0, 61.0);
        g.groove(&mut cv, track, 1.5 * z, 0xFF0C0C0F, 0xFF161519);
        let f = n as f32 / 27.0;
        let mid = track.y + track.h / 2;
        let lvl = track.y + ((1.0 - f) * track.h as f32) as i32;
        let c = lerp_color(0xFF2FD08A, if f > 0.5 { 0xFFF05A3C } else { 0xFF3B8FE8 }, (f - 0.5).abs() * 2.0);
        cv.fill(Rect::new(track.x, lvl.min(mid), track.w, (lvl - mid).abs().max(1)), c);
        let _ = r;
    }
    for (name, sel) in [("EQ_SLIDER_THUMB", false), ("EQ_SLIDER_THUMB_SELECTED", true)] {
        let r = g.sp(name);
        g.thumb(&mut cv, r, sel);
    }
    for (base, label) in [("EQ_ON_BUTTON", "ON"), ("EQ_AUTO_BUTTON", "AUTO")] {
        for (suffix, pressed, sel) in [("", false, false), ("_DEPRESSED", true, false), ("_SELECTED", false, true), ("_SELECTED_DEPRESSED", true, true)] {
            let r = g.sp(&format!("{base}{suffix}"));
            cv.fill(r, lerp_color(PAL.panel_top, PAL.panel_bot, 0.15));
            g.bevel(&mut cv, r, if pressed { PAL.btn_bot } else { PAL.btn_top }, PAL.btn_bot, pressed);
            let led = Rect::new(r.x + (2.5 * z) as i32, r.y + r.h / 2 - (1.2 * z) as i32, (2.4 * z) as i32, (2.4 * z) as i32);
            cv.round_rect(led, 1.2 * z, if sel { PAL.lcd_text } else { 0xFF20262A }, if sel { 0xFF3FA898 } else { 0xFF161A1C });
            g.text(&mut cv, label, Rect::new(r.x + (4.0 * z) as i32, r.y, r.w - (4.0 * z) as i32, r.h), 5.5, if sel { TEAL_DARK } else { PAL.btn_text }, true);
        }
    }
    for (name, sel) in [("EQ_PRESETS_BUTTON", false), ("EQ_PRESETS_BUTTON_SELECTED", true)] {
        let r = g.sp(name);
        g.bevel(&mut cv, r, if sel { PAL.btn_bot } else { PAL.btn_top }, PAL.btn_bot, sel);
        g.text(&mut cv, "PRESETS", r, 5.5, PAL.btn_text, true);
    }
    for (name, pressed) in [("EQ_CLOSE_BUTTON", false), ("EQ_CLOSE_BUTTON_ACTIVE", true)] {
        win_btn(&g, &mut cv, g.sp(name), 3, pressed);
    }
    let gr = g.sp("EQ_GRAPH_BACKGROUND");
    cv.fill(gr, PAL.lcd);
    cv.fill(Rect::new(gr.x, gr.y + gr.h / 2, gr.w, (0.5 * z).max(1.0) as i32), PAL.lcd_dim);
    let lc = g.sp("EQ_GRAPH_LINE_COLORS");
    for yy in 0..lc.h {
        let t = yy as f32 / (lc.h - 1).max(1) as f32;
        let c = if t < 0.5 { lerp_color(0xFFF05A3C, 0xFF6CE8D4, t * 2.0) } else { lerp_color(0xFF6CE8D4, 0xFF3B8FE8, (t - 0.5) * 2.0) };
        cv.fill(Rect::new(lc.x, lc.y + yy, lc.w, 1), c);
    }
    let pl = g.sp("EQ_PREAMP_LINE");
    cv.fill(pl, with_alpha(PAL.accent, 160));
    skin.set_sheet(Sheet::Eqmain, cv.into_img());

    // ---------------- EQ_EX (modo compacto)
    let mut cv = g.canvas(Sheet::EqEx);
    for (name, on) in [("EQ_SHADE_BACKGROUND_SELECTED", true), ("EQ_SHADE_BACKGROUND", false)] {
        let r = g.sp(name);
        cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
        let at = |x: f32, y: f32, w: f32, h: f32| Rect::new(r.x + (x * z) as i32, r.y + (y * z) as i32, (w * z) as i32, (h * z) as i32);
        g.text(&mut cv, "EQ", at(18.0, 0.0, 30.0, 14.0), 5.5, if on { TEAL_DARK } else { PAL.title_off }, true);
        // Surcos de volumen (61,4,97) y balance (164,4,43).
        for rr in [at(61.0, 5.0, 97.0, 5.0), at(164.0, 5.0, 43.0, 5.0)] {
            cv.round_rect(rr, 1.0 * z, 0xFF8D9096, 0xFFB2B4BA);
        }
        for (kind, x) in [(2u8, 254.0), (3, 264.0)] {
            win_btn(&g, &mut cv, at(x, 3.0, 9.0, 9.0), kind, false);
        }
    }
    for base in ["EQ_SHADE_VOLUME_SLIDER", "EQ_SHADE_BALANCE_SLIDER"] {
        for p in ["LEFT", "CENTER", "RIGHT"] {
            cv.round_rect(g.sp(&format!("{base}_{p}")), 1.0 * z, PAL.accent, PAL.accent);
        }
    }
    for (name, kind, pressed) in [
        ("EQ_MAXIMIZE_BUTTON_ACTIVE", 2u8, true),
        ("EQ_MINIMIZE_BUTTON_ACTIVE", 2, true),
        ("EQ_SHADE_CLOSE_BUTTON", 3, false),
        ("EQ_SHADE_CLOSE_BUTTON_ACTIVE", 3, true),
    ] {
        win_btn(&g, &mut cv, g.sp(name), kind, pressed);
    }
    skin.set_sheet(Sheet::EqEx, cv.into_img());

    // ---------------- PLEDIT
    let mut cv = g.canvas(Sheet::Pledit);
    for (sfx, on) in [("_SELECTED", true), ("", false)] {
        let tl = if on { "PLAYLIST_TOP_LEFT_SELECTED".to_string() } else { "PLAYLIST_TOP_LEFT_CORNER".into() };
        let tr = if on { "PLAYLIST_TOP_RIGHT_CORNER_SELECTED".to_string() } else { "PLAYLIST_TOP_RIGHT_CORNER".into() };
        for n in [tl, format!("PLAYLIST_TOP_TILE{sfx}"), tr] {
            let r = g.sp(&n);
            cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
            let ly = r.y + r.h / 2;
            cv.fill(Rect::new(r.x, ly, r.w, (0.5 * z).max(1.0) as i32), with_alpha(if on { PAL.accent } else { PAL.edge_hi }, 110));
        }
        let r = g.sp(&format!("PLAYLIST_TITLE_BAR{sfx}"));
        cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
        g.text(&mut cv, "PLAYLIST", r, 6.5, if on { TEAL_DARK } else { PAL.title_off }, true);
    }
    // Laterales: invariantes en vertical (se repiten cada 29 unidades sin costuras).
    // Degradado horizontal + bisel exterior claro e interior oscuro junto a la lista.
    let side = lerp_color(PAL.panel_top, PAL.panel_bot, 0.5);
    let px1 = (0.5 * z).max(1.0) as i32;
    for name in ["PLAYLIST_LEFT_TILE", "PLAYLIST_RIGHT_TILE"] {
        let r = g.sp(name);
        let left = name == "PLAYLIST_LEFT_TILE";
        for xx in 0..r.w {
            let t = xx as f32 / (r.w - 1).max(1) as f32;
            let t = if left { 1.0 - t } else { t };
            cv.fill(Rect::new(r.x + xx, r.y, 1, r.h), lerp_color(side, PAL.panel_bot, t * 0.6));
        }
        let (outer, inner) = if left { (r.x, r.x + r.w - px1) } else { (r.x + r.w - px1, r.x) };
        cv.fill(Rect::new(outer, r.y, px1, r.h), with_alpha(PAL.edge_hi, 150));
        cv.fill(Rect::new(inner, r.y, px1, r.h), 0xFF0E1013);
        if !left {
            // Surco del scroll (x 5–13, donde va PLAYLIST_SCROLL_HANDLE).
            let gx = r.x + (5.0 * z) as i32;
            let gw = (8.0 * z) as i32;
            cv.fill(Rect::new(gx, r.y, gw, r.h), 0xFF121418);
            cv.fill(Rect::new(gx, r.y, px1, r.h), 0xFF08090B);
            cv.fill(Rect::new(gx + gw - px1, r.y, px1, r.h), with_alpha(PAL.edge_hi, 90));
        }
    }
    for name in ["PLAYLIST_BOTTOM_TILE", "PLAYLIST_BOTTOM_LEFT_CORNER", "PLAYLIST_BOTTOM_RIGHT_CORNER", "PLAYLIST_VISUALIZER_BACKGROUND"] {
        let r = g.sp(name);
        cv.round_rect(r, 0.0, PAL.panel_top, PAL.panel_bot);
    }
    // Botones de menú impresos en las esquinas, como en pledit.bmp (los clásicos los
    // traen en el bitmap): ADD/REM/SEL/MISC en x 14/43/72/101 de la esquina izquierda y
    // LIST OPTS en x 104 de la derecha; 22×18 en y 8. Mismas zonas que `pl_hit`/`MENUS`.
    let bl = g.sp("PLAYLIST_BOTTOM_LEFT_CORNER");
    let br = g.sp("PLAYLIST_BOTTOM_RIGHT_CORNER");
    let at = |c: Rect, x: f32, y: f32, w: f32, h: f32| Rect::new(c.x + (x * z) as i32, c.y + (y * z) as i32, (w * z) as i32, (h * z) as i32);
    for (c, x, label) in [(bl, 14.0, "ADD"), (bl, 43.0, "REM"), (bl, 72.0, "SEL"), (bl, 101.0, "MISC"), (br, 104.0, "LIST")] {
        let b = at(c, x, 8.0, 22.0, 18.0);
        g.bevel(&mut cv, b, PAL.btn_top, PAL.btn_bot, false);
        g.text(&mut cv, label, b, 5.0, PAL.btn_text, true);
    }
    // Zona de tiempo y mini-transporte en la esquina inferior derecha.
    g.lcd(&mut cv, Rect::new(br.x + (5.0 * z) as i32, br.y + (8.0 * z) as i32, (82.0 * z) as i32, (11.0 * z) as i32));
    // LCD del tiempo de la pista (texto en x 63, y 23 de la esquina: ver `draw_pl`).
    g.lcd(&mut cv, at(br, 60.0, 21.0, 37.0, 10.0));
    // Flechas de scroll (x 135–143; arriba y 1–7, abajo y 7–13) y agarre de tamaño.
    let (bx, by) = (br.x as f32 / z, br.y as f32 / z);
    g.poly(&mut cv, &[(bx + 136.0, by + 6.0), (bx + 139.0, by + 2.5), (bx + 142.0, by + 6.0)], 0, 0, PAL.btn_text);
    g.poly(&mut cv, &[(bx + 136.0, by + 8.0), (bx + 142.0, by + 8.0), (bx + 139.0, by + 11.5)], 0, 0, PAL.btn_text);
    for k in 0..4 {
        let d = 4.0 + 4.0 * k as f32;
        let t = 0.8;
        g.poly(&mut cv, &[(bx + 148.0 - d, by + 36.0), (bx + 148.0, by + 36.0 - d), (bx + 148.0, by + 36.0 - d + t), (bx + 148.0 - d + t, by + 36.0)], 0, 0, PAL.edge_hi);
    }
    // Iconos sobre la rejilla de `pl_hit`: 6 celdas de 9 unidades desde x 6, y 22–30.
    for (i, ico) in [Ico::Prev, Ico::Play, Ico::Pause, Ico::Stop, Ico::Next, Ico::Eject].iter().enumerate() {
        let r = Rect::new(br.x + ((6.0 + 9.0 * i as f32) * z) as i32, br.y + (21.0 * z) as i32, (9.0 * z) as i32, (10.0 * z) as i32);
        let saved = g.z;
        g.z = z * 0.55;
        let rr = Rect::new(r.x, r.y, r.w, r.h);
        icon(&g, &mut cv, rr, *ico, PAL.btn_text);
        g.z = saved;
    }
    for (name, sel) in [("PLAYLIST_SCROLL_HANDLE", false), ("PLAYLIST_SCROLL_HANDLE_SELECTED", true)] {
        let r = g.sp(name);
        g.bevel(&mut cv, r, if sel { 0xFFE6EAF0 } else { 0xFFAEB3BD }, 0xFF6E7480, false);
    }
    let menu: &[(&str, &str)] = &[
        ("PLAYLIST_ADD_URL", "URL"),
        ("PLAYLIST_ADD_DIR", "DIR"),
        ("PLAYLIST_ADD_FILE", "FILE"),
        ("PLAYLIST_REMOVE_ALL", "ALL"),
        ("PLAYLIST_CROP", "CROP"),
        ("PLAYLIST_REMOVE_SELECTED", "SEL"),
        ("PLAYLIST_REMOVE_MISC", "MISC"),
        ("PLAYLIST_INVERT_SELECTION", "INV"),
        ("PLAYLIST_SELECT_ZERO", "NONE"),
        ("PLAYLIST_SELECT_ALL", "ALL"),
        ("PLAYLIST_SORT_LIST", "SORT"),
        ("PLAYLIST_FILE_INFO", "INFO"),
        ("PLAYLIST_MISC_OPTIONS", "OPTS"),
        ("PLAYLIST_NEW_LIST", "NEW"),
        ("PLAYLIST_SAVE_LIST", "SAVE"),
        ("PLAYLIST_LOAD_LIST", "LOAD"),
    ];
    for (base, label) in menu {
        for (sfx, sel) in [("", false), ("_SELECTED", true)] {
            let r = g.sp(&format!("{base}{sfx}"));
            g.bevel(&mut cv, r, if sel { 0xFF2F6F68 } else { PAL.btn_top }, if sel { 0xFF235550 } else { PAL.btn_bot }, false);
            g.text(&mut cv, label, r, 5.0, PAL.btn_text, true);
        }
    }
    for name in ["PLAYLIST_ADD_MENU_BAR", "PLAYLIST_REMOVE_MENU_BAR", "PLAYLIST_SELECT_MENU_BAR", "PLAYLIST_MISC_MENU_BAR", "PLAYLIST_LIST_BAR"] {
        let r = g.sp(name);
        cv.fill(r, PAL.accent);
    }
    // Modo compacto: izquierda 25, mosaico 25, derecha 50 con compactar (x 29) y cerrar (x 39).
    for name in ["PLAYLIST_SHADE_BACKGROUND_LEFT", "PLAYLIST_SHADE_BACKGROUND"] {
        cv.round_rect(g.sp(name), 0.0, 0xFFE4E5E8, 0xFFC8CACF);
    }
    for name in ["PLAYLIST_SHADE_BACKGROUND_RIGHT_SELECTED", "PLAYLIST_SHADE_BACKGROUND_RIGHT"] {
        let r = g.sp(name);
        cv.round_rect(r, 0.0, 0xFFE4E5E8, 0xFFC8CACF);
        brushed(&mut cv, r, z, 0.8);
        for (dx, kind) in [(29.0, 2u8), (39.0, 3)] {
            win_btn(&g, &mut cv, Rect::new(r.x + (dx * z) as i32, r.y + (3.0 * z) as i32, (9.0 * z) as i32, (9.0 * z) as i32), kind, false);
        }
    }
    win_btn(&g, &mut cv, g.sp("PLAYLIST_EXPAND_SELECTED"), 2, true);
    for (name, kind) in [("PLAYLIST_CLOSE_SELECTED", 3u8), ("PLAYLIST_COLLAPSE_SELECTED", 2)] {
        win_btn(&g, &mut cv, g.sp(name), kind, true);
    }
    // Cerrar/compactar pintados en la esquina superior derecha (25 unidades):
    // compactar en x+5, cerrar en x+14 (ventana: w−20 y w−11).
    for name in ["PLAYLIST_TOP_RIGHT_CORNER_SELECTED", "PLAYLIST_TOP_RIGHT_CORNER"] {
        let r = g.sp(name);
        for (dx, kind) in [(5.0, 2u8), (14.0, 3)] {
            let b = Rect::new(r.x + (dx * z) as i32, r.y + (3.0 * z) as i32, (9.0 * z) as i32, (9.0 * z) as i32);
            win_btn(&g, &mut cv, b, kind, false);
        }
    }
    skin.set_sheet(Sheet::Pledit, cv.into_img());
    skin
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_all_sheets_at_any_scale() {
        let mut font = Font::system("");
        for z in [1.0f32, 2.0, 3.0, 2.5] {
            let t = std::time::Instant::now();
            let s = generate(z, font.as_mut());
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let mut bytes = 0usize;
            // Gen/GenEx no se generan: las ventanas genéricas usan `native_style()`.
            for sh in Sheet::ALL.into_iter().filter(|s| !matches!(s, Sheet::Gen | Sheet::GenEx)) {
                let img = s.sheet(sh).unwrap_or_else(|| panic!("falta {sh:?}"));

                let (w, h) = sh.min_size();
                if sh != Sheet::Text {
                    assert!(img.w as f32 >= w as f32 * z - 0.5 && img.h as f32 >= h as f32 * z - 0.5, "{sh:?} {}x{}", img.w, img.h);
                }
                bytes += img.px.len() * 4;
            }
            println!("escala {z}: {ms:.1} ms, {:.2} MB de hojas", bytes as f64 / 1048576.0);
        }
    }
}
