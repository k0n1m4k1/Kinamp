//! Dibujo por CPU: lienzo ARGB, mezcla alfa, sprites pre-escalados y texto.
//! Formato de píxel: 0xAARRGGBB no premultiplicado (softbuffer ignora el byte A).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kinamp_skin::Img;

use crate::lazyfont::LazyFont;

pub type Color = u32;

#[inline]
pub fn argb(a: u8, r: u8, g: u8, b: u8) -> Color {
    u32::from_be_bytes([a, r, g, b])
}
#[inline]
pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    argb(255, r, g, b)
}
#[inline]
pub fn with_alpha(c: Color, a: u8) -> Color {
    (c & 0x00FF_FFFF) | ((a as u32) << 24)
}

/// Mezcla `src` (alfa propio × `k`/255) sobre `dst` opaco.
#[inline]
fn blend(dst: u32, src: u32, k: u32) -> u32 {
    let a = ((src >> 24) * k + 127) / 255;
    if a == 0 {
        return dst;
    }
    if a >= 255 {
        return src | 0xFF00_0000;
    }
    let ia = 255 - a;
    let ch = |s: u32| -> u32 {
        let sv = (src >> s) & 0xFF;
        let dv = (dst >> s) & 0xFF;
        ((sv * a + dv * ia + 127) / 255) << s
    };
    0xFF00_0000 | ch(16) | ch(8) | ch(0)
}

pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let m = |s: u32| {
        let x = ((a >> s) & 0xFF) as f32;
        let y = ((b >> s) & 0xFF) as f32;
        ((x + (y - x) * t).round() as u32) << s
    };
    m(24) | m(16) | m(8) | m(0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn scale(&self, z: f32) -> Rect {
        let x0 = (self.x as f32 * z).round() as i32;
        let y0 = (self.y as f32 * z).round() as i32;
        let x1 = ((self.x + self.w) as f32 * z).round() as i32;
        let y1 = ((self.y + self.h) as f32 * z).round() as i32;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
    pub fn grow(&self, d: i32) -> Rect {
        Rect::new(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }
    pub fn shrink(&self, d: i32) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2 * d).max(0), (self.h - 2 * d).max(0))
    }
}

impl From<(i32, i32, i32, i32)> for Rect {
    fn from(r: (i32, i32, i32, i32)) -> Rect {
        Rect::new(r.0, r.1, r.2, r.3)
    }
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    clip: Rect,
    /// Recorte base (redibujado parcial): `set_clip` no sale de él y `clear` solo lo pinta.
    base: Rect,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        Canvas { w, h, px: vec![0xFF00_0000; (w.max(1) * h.max(1)) as usize], clip: Rect::new(0, 0, w, h), base: Rect::new(0, 0, w, h) }
    }
    pub fn resize(&mut self, w: i32, h: i32) {
        if self.w != w || self.h != h {
            *self = Canvas::new(w, h);
        }
    }
    /// Redibujado parcial: todo lo que se pinte queda dentro de `r` (`None` = lienzo entero).
    pub fn set_base_clip(&mut self, r: Option<Rect>) {
        self.base = Rect::new(0, 0, self.w, self.h);
        self.set_clip(r);
        self.base = self.clip;
    }

    pub fn set_clip(&mut self, r: Option<Rect>) {
        // Siempre dentro del recorte base (el lienzo entero salvo en redibujado parcial).
        let b = self.base;
        let r = r.unwrap_or(b);
        let x0 = r.x.max(b.x);
        let y0 = r.y.max(b.y);
        let x1 = (r.x + r.w).min(b.x + b.w);
        let y1 = (r.y + r.h).min(b.y + b.h);
        self.clip = Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0));
    }

    #[inline]
    fn put(&mut self, x: i32, y: i32, c: Color, k: u32) {
        let cl = self.clip;
        if x < cl.x || y < cl.y || x >= cl.x + cl.w || y >= cl.y + cl.h {
            return;
        }
        let i = (y * self.w + x) as usize;
        self.px[i] = blend(self.px[i], c, k);
    }

    pub fn fill(&mut self, r: Rect, c: Color) {
        let cl = self.clip;
        let x0 = r.x.max(cl.x);
        let y0 = r.y.max(cl.y);
        let x1 = (r.x + r.w).min(cl.x + cl.w);
        let y1 = (r.y + r.h).min(cl.y + cl.h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let opaque = c >> 24 == 255;
        for y in y0..y1 {
            let row = &mut self.px[(y * self.w + x0) as usize..(y * self.w + x1) as usize];
            if opaque {
                row.fill(c);
            } else {
                for p in row {
                    *p = blend(*p, c, 255);
                }
            }
        }
    }

    pub fn clear(&mut self, c: Color) {
        if self.base == Rect::new(0, 0, self.w, self.h) {
            self.px.fill(c | 0xFF00_0000);
        } else {
            let (old, b) = (self.clip, self.base);
            self.clip = b;
            self.fill(b, c | 0xFF00_0000);
            self.clip = old;
        }
    }

    /// Copia `src` (sub-rectángulo `s`) en (dx, dy), con alfa × `alpha`/255.
    pub fn blit(&mut self, img: &Img, s: Rect, dx: i32, dy: i32, alpha: u8) {
        if alpha == 0 {
            return;
        }
        let cl = self.clip;
        // Intersección (una vez por blit) de destino, recorte y límites de la imagen.
        let x0 = dx.max(cl.x).max(dx - s.x);
        let x1 = (dx + s.w).min(cl.x + cl.w).min(dx - s.x + img.w as i32);
        let y0 = dy.max(cl.y).max(dy - s.y);
        let y1 = (dy + s.h).min(cl.y + cl.h).min(dy - s.y + img.h as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let n = (x1 - x0) as usize;
        let k = alpha as u32;
        for ty in y0..y1 {
            let sy = s.y + (ty - dy);
            let so = (sy as u32 * img.w) as usize + (s.x + (x0 - dx)) as usize;
            let src = &img.px[so..so + n];
            let d0 = (ty * self.w + x0) as usize;
            let dst = &mut self.px[d0..d0 + n];
            if k == 255 && src.iter().all(|&p| p >> 24 == 255) {
                dst.copy_from_slice(src);
            } else {
                for (d, &p) in dst.iter_mut().zip(src) {
                    *d = if k == 255 && p >> 24 == 255 { p } else { blend(*d, p, k) };
                }
            }
        }
    }

    /// Repite `s` en mosaico para cubrir `dst`.
    pub fn tile(&mut self, img: &Img, s: Rect, dst: Rect) {
        if s.w <= 0 || s.h <= 0 {
            return;
        }
        let old = self.clip;
        self.set_clip(Some(dst));
        let cl = self.clip;
        self.set_clip(Some(Rect::new(cl.x.max(old.x), cl.y.max(old.y), cl.w, cl.h)));
        let mut y = dst.y;
        while y < dst.y + dst.h {
            let mut x = dst.x;
            while x < dst.x + dst.w {
                self.blit(img, s, x, y, 255);
                x += s.w;
            }
            y += s.h;
        }
        self.clip = old;
    }

    pub fn hline(&mut self, x0: i32, x1: i32, y: i32, c: Color) {
        self.fill(Rect::new(x0.min(x1), y, (x1 - x0).abs() + 1, 1), c);
    }

    /// Línea con antialiasing (Xiaolin Wu simplificado) de grosor ~1 px.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let n = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let x = x0 + dx * t;
            let y = y0 + dy * t;
            if dx.abs() >= dy.abs() {
                let fy = y.floor();
                let f = y - fy;
                self.put(x.round() as i32, fy as i32, c, ((1.0 - f) * 255.0) as u32);
                self.put(x.round() as i32, fy as i32 + 1, c, (f * 255.0) as u32);
            } else {
                let fx = x.floor();
                let f = x - fx;
                self.put(fx as i32, y.round() as i32, c, ((1.0 - f) * 255.0) as u32);
                self.put(fx as i32 + 1, y.round() as i32, c, (f * 255.0) as u32);
            }
        }
    }

    /// Rectángulo con esquinas redondeadas (cobertura AA en esquinas) y gradiente vertical.
    /// Estrella de 5 puntas centrada en (cx, cy), radio exterior `r` en px; borde de
    /// grosor ~1 px si `!filled`. Antialias por supermuestreo 4×4 (16 muestras/píxel).
    pub fn star(&mut self, cx: f32, cy: f32, r: f32, c: Color, filled: bool) {
        let pts: Vec<(f32, f32)> = (0..10)
            .map(|i| {
                let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
                let rr = if i % 2 == 0 { r } else { r * 0.42 };
                (cx + rr * a.cos(), cy + rr * a.sin())
            })
            .collect();
        let inside = |x: f32, y: f32| {
            let mut w = false;
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                if (a.1 > y) != (b.1 > y) && x < a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1) {
                    w = !w;
                }
            }
            w
        };
        // Contorno: dentro de la estrella y fuera de la estrella encogida 1 px (en escala).
        let k = ((r - 1.2) / r).max(0.0);
        let inner = |x: f32, y: f32| inside(cx + (x - cx) / k, cy + (y - cy) / k);
        let (a0, r0, g0, b0) = ((c >> 24) as f32, (c >> 16) & 255, (c >> 8) & 255, c & 255);
        for py in (cy - r).floor() as i32..=(cy + r).ceil() as i32 {
            for px in (cx - r).floor() as i32..=(cx + r).ceil() as i32 {
                let mut n = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let (x, y) = (px as f32 + (sx as f32 + 0.5) / 4.0, py as f32 + (sy as f32 + 0.5) / 4.0);
                        if inside(x, y) && (filled || !inner(x, y)) {
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    let a = (a0 * n as f32 / 16.0) as u8;
                    self.fill(Rect::new(px, py, 1, 1), argb(a, r0 as u8, g0 as u8, b0 as u8));
                }
            }
        }
    }

    pub fn round_rect(&mut self, r: Rect, rad: f32, top: Color, bottom: Color) {

        for yy in 0..r.h {
            let t = if r.h > 1 { yy as f32 / (r.h - 1) as f32 } else { 0.0 };
            let c = lerp_color(top, bottom, t);
            for xx in 0..r.w {
                let cx = (xx as f32 + 0.5).min(r.w as f32 - xx as f32 - 0.5);
                let cy = (yy as f32 + 0.5).min(r.h as f32 - yy as f32 - 0.5);
                let cov = if cx < rad && cy < rad {
                    let d = ((rad - cx).powi(2) + (rad - cy).powi(2)).sqrt();
                    (rad - d + 0.5).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if cov > 0.0 {
                    self.put(r.x + xx, r.y + yy, c, (cov * 255.0) as u32);
                }
            }
        }
    }

    /// Escribe en un `Img` (para generar hojas de skin).
    pub fn into_img(self) -> Img {
        Img { w: self.w as u32, h: self.h as u32, px: self.px }
    }
    pub fn from_img(img: Img) -> Canvas {
        let (w, h) = (img.w as i32, img.h as i32);
        Canvas { w, h, px: img.px, clip: Rect::new(0, 0, w, h), base: Rect::new(0, 0, w, h) }
    }
}

/// Re-escala una hoja por `k` (destino/origen): vecino más cercano si k es entero ≥ 1
/// (pixel art nítido), promedio por área si k < 1, bilineal en otro caso.
pub fn rescale(img: &Img, k: f32) -> Img {
    if (k - 1.0).abs() < 1e-6 {
        return img.clone();
    }
    let w = ((img.w as f32 * k).round() as u32).max(1);
    let h = ((img.h as f32 * k).round() as u32).max(1);
    let mut out = Img::new(w, h, 0);
    let ki = k.round();
    if k > 1.0 && (k - ki).abs() < 1e-6 {
        let ki = ki as u32;
        for y in 0..h {
            for x in 0..w {
                out.px[(y * w + x) as usize] = img.get(x / ki, y / ki);
            }
        }
    } else if k < 1.0 {
        let inv = 1.0 / k;
        for y in 0..h {
            for x in 0..w {
                let sx0 = (x as f32 * inv) as u32;
                let sy0 = (y as f32 * inv) as u32;
                let sx1 = (((x + 1) as f32 * inv).ceil() as u32).min(img.w).max(sx0 + 1);
                let sy1 = (((y + 1) as f32 * inv).ceil() as u32).min(img.h).max(sy0 + 1);
                let (mut a, mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let p = img.get(sx, sy);
                        let pa = p >> 24;
                        a += pa;
                        r += ((p >> 16) & 0xFF) * pa;
                        g += ((p >> 8) & 0xFF) * pa;
                        b += (p & 0xFF) * pa;
                        n += 1;
                    }
                }
                out.px[(y * w + x) as usize] = if a == 0 { 0 } else { ((a / n) << 24) | ((r / a) << 16) | ((g / a) << 8) | (b / a) };
            }
        }
    } else {
        for y in 0..h {
            for x in 0..w {
                let fx = ((x as f32 + 0.5) / k - 0.5).clamp(0.0, img.w as f32 - 1.0);
                let fy = ((y as f32 + 0.5) / k - 0.5).clamp(0.0, img.h as f32 - 1.0);
                let (x0, y0) = (fx as u32, fy as u32);
                let (x1, y1) = ((x0 + 1).min(img.w - 1), (y0 + 1).min(img.h - 1));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let top = lerp_color(img.get(x0, y0), img.get(x1, y0), tx);
                let bot = lerp_color(img.get(x0, y1), img.get(x1, y1), tx);
                out.px[(y * w + x) as usize] = lerp_color(top, bot, ty);
            }
        }
    }
    out
}


/// Scale2x (EPX, Andrea Mazzoleni): amplía ×2 pixel art redondeando diagonales
/// sin introducir colores nuevos ni desenfoque.
pub fn scale2x(img: &Img) -> Img {
    let (w, h) = (img.w, img.h);
    let mut out = Img::new(w * 2, h * 2, 0);
    let g = |x: i64, y: i64| img.get(x.clamp(0, w as i64 - 1) as u32, y.clamp(0, h as i64 - 1) as u32);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let (b, d, e, f, hh) = (g(x, y - 1), g(x - 1, y), g(x, y), g(x + 1, y), g(x, y + 1));
            let (e0, e1, e2, e3) = if b != hh && d != f {
                (if d == b { d } else { e }, if b == f { f } else { e }, if d == hh { d } else { e }, if hh == f { f } else { e })
            } else {
                (e, e, e, e)
            };
            let (ox, oy) = (x as u32 * 2, y as u32 * 2);
            out.px[(oy * out.w + ox) as usize] = e0;
            out.px[(oy * out.w + ox + 1) as usize] = e1;
            out.px[((oy + 1) * out.w + ox) as usize] = e2;
            out.px[((oy + 1) * out.w + ox + 1) as usize] = e3;
        }
    }
    out
}

/// Scale3x (AdvMAME3x).
pub fn scale3x(img: &Img) -> Img {
    let (w, h) = (img.w, img.h);
    let mut out = Img::new(w * 3, h * 3, 0);
    let g = |x: i64, y: i64| img.get(x.clamp(0, w as i64 - 1) as u32, y.clamp(0, h as i64 - 1) as u32);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let (a, b, c) = (g(x - 1, y - 1), g(x, y - 1), g(x + 1, y - 1));
            let (d, e, f) = (g(x - 1, y), g(x, y), g(x + 1, y));
            let (gg, hh, i) = (g(x - 1, y + 1), g(x, y + 1), g(x + 1, y + 1));
            let o = if b != hh && d != f {
                [
                    if d == b { d } else { e },
                    if (d == b && e != c) || (b == f && e != a) { b } else { e },
                    if b == f { f } else { e },
                    if (d == b && e != gg) || (d == hh && e != a) { d } else { e },
                    e,
                    if (b == f && e != i) || (hh == f && e != c) { f } else { e },
                    if d == hh { d } else { e },
                    if (d == hh && e != i) || (hh == f && e != gg) { hh } else { e },
                    if hh == f { f } else { e },
                ]
            } else {
                [e; 9]
            };
            for k in 0..9u32 {
                let (ox, oy) = (x as u32 * 3 + k % 3, y as u32 * 3 + k / 3);
                out.px[(oy * out.w + ox) as usize] = o[k as usize];
            }
        }
    }
    out
}

/// Ampliación de pixel art por factor entero con Scale2x/3x encadenados
/// (4 = 2·2, 6 = 3·2, 8 = 2·2·2, 9 = 3·3); el resto, vecino más cercano.
pub fn upscale_smooth(img: &Img, k: u32) -> Img {
    match k {
        0 | 1 => img.clone(),
        2 => scale2x(img),
        3 => scale3x(img),
        _ if k % 3 == 0 => upscale_smooth(&scale3x(img), k / 3),
        _ if k % 2 == 0 => upscale_smooth(&scale2x(img), k / 2),
        _ => rescale(img, k as f32),
    }
}

// ------------------------------------------------------------------ texto

/// Fuente del sistema rasterizada con fontdue y caché de glifos.
pub struct Font {
    font: fontdue::Font,
    cache: HashMap<(char, u32), (fontdue::Metrics, Vec<u8>)>,
    /// Fuentes de reserva por escritura (`char_script`): una se carga solo cuando aparece un
    /// carácter de esa escritura que la principal no tiene (texto de la interfaz o nombres de
    /// emisoras, pistas…). `None` = buscada y no encontrada (no se vuelve a buscar).
    extra: HashMap<&'static str, Option<LazyFont>>,
}

/// Escritura de un carácter que la fuente principal puede no tener, para elegir la fuente de
/// reserva. Los ideogramas siguen al paquete activo (japonés o chino tradicional); si no, chino
/// simplificado.
fn char_script(c: char) -> Option<&'static str> {
    let u = c as u32;
    let han = || match crate::i18n::script().as_str() {
        "jpan" => "jpan",
        "hant" => "hant",
        _ => "hans",
    };
    Some(match u {
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => "jpan",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF => "kore",
        0x2E80..=0x2FDF | 0x3000..=0x303F | 0x3100..=0x312F | 0x31A0..=0x31BF | 0x3200..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF65 | 0x20000..=0x3FFFF => han(),
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => "hebr",
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => "arab",
        0x0900..=0x097F | 0xA8E0..=0xA8FF => "deva",
        0x0E00..=0x0E7F => "thai",
        _ => return None,
    })
}

/// Fuentes de reserva por escritura: (ruta, índice en la colección).
pub fn script_font_paths(script: &str) -> Vec<(PathBuf, u32)> {
    let win = |f: &str| PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts").join(f);
    let p = |f: &str| PathBuf::from(f);
    let noto_cjk = ["/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc"];
    let mut v = Vec::new();
    match script {
        "hans" | "hant" => {
            if cfg!(windows) {
                v.extend([(win("msyh.ttc"), 0), (win("simsun.ttc"), 0)]);
            } else {
                // Noto Sans CJK: 0 = JP, 1 = KR, 2 = SC, 3 = TC.
                v.extend(noto_cjk.iter().map(|f| (p(f), if script == "hans" { 2 } else { 3 })));
                v.extend([(p("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"), 0), (p("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"), 0)]);
                v.extend([(p("/System/Library/Fonts/Hiragino Sans GB.ttc"), 0), (p("/Library/Fonts/Arial Unicode.ttf"), 0)]);
            }
        }
        "jpan" => {
            if cfg!(windows) {
                v.extend([(win("YuGothM.ttc"), 0), (win("YuGothR.ttc"), 0), (win("meiryo.ttc"), 0), (win("msgothic.ttc"), 0)]);
            } else {
                v.extend(noto_cjk.iter().map(|f| (p(f), 0)));
                v.extend([(p("/usr/share/fonts/truetype/takao-gothic/TakaoPGothic.ttf"), 0), (p("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"), 0)]);
                v.extend([(p("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc"), 0), (p("/Library/Fonts/Arial Unicode.ttf"), 0)]);
            }
        }
        "arab" | "hebr" => {
            if cfg!(windows) {
                v.extend([(win("segoeui.ttf"), 0), (win("tahoma.ttf"), 0), (win("arial.ttf"), 0)]);
            } else {
                v.extend([(p("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"), 0), (p("/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf"), 0)]);
                v.extend([(p("/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf"), 0), (p("/Library/Fonts/Arial Unicode.ttf"), 0)]);
            }
        }
        "kore" => {
            if cfg!(windows) {
                v.extend([(win("malgun.ttf"), 0), (win("gulim.ttc"), 0)]);
            } else {
                v.extend(noto_cjk.iter().map(|f| (p(f), 1)));
                v.extend([(p("/usr/share/fonts/truetype/nanum/NanumGothic.ttf"), 0), (p("/System/Library/Fonts/AppleSDGothicNeo.ttc"), 0)]);
            }
        }
        "thai" => {
            if cfg!(windows) {
                v.extend([(win("LeelawUI.ttf"), 0), (win("LEELAWAD.TTF"), 0), (win("tahoma.ttf"), 0)]);
            } else {
                v.extend([(p("/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf"), 0), (p("/usr/share/fonts/truetype/tlwg/Garuda.ttf"), 0)]);
                v.extend([(p("/System/Library/Fonts/Thonburi.ttc"), 0)]);
            }
        }
        "deva" => {
            if cfg!(windows) {
                v.extend([(win("Nirmala.ttc"), 0), (win("Nirmala.ttf"), 0), (win("mangal.ttf"), 0)]);
            } else {
                v.extend([(p("/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf"), 0), (p("/usr/share/fonts/truetype/lohit-devanagari/Lohit-Devanagari.ttf"), 0)]);
                v.extend([(p("/System/Library/Fonts/Kohinoor.ttc"), 0), (p("/Library/Fonts/Arial Unicode.ttf"), 0)]);
            }
        }
        _ => {}
    }
    v
}

/// Candidatas por plataforma (sin fuentes embebidas: 0 bytes en el binario).
pub fn system_font_paths(preferred: &str) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        let d = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
        if !preferred.is_empty() {
            v.push(d.join(format!("{}.ttf", preferred.to_lowercase().replace(' ', ""))));
        }
        for f in ["segoeui.ttf", "tahoma.ttf", "arial.ttf", "verdana.ttf"] {
            v.push(d.join(f));
        }
    } else {
        for f in [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            // macOS
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Supplemental/Verdana.ttf",
            "/Library/Fonts/Arial.ttf",
            "/System/Library/Fonts/Geneva.ttf",
        ] {
            v.push(PathBuf::from(f));
        }
    }
    v
}

impl Font {
    pub fn load(path: &Path) -> Option<Font> {
        let bytes = std::fs::read(path).ok()?;
        let font = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()?;
        Some(Font { font, cache: HashMap::new(), extra: HashMap::new() })
    }

    pub fn system(preferred: &str) -> Option<Font> {
        system_font_paths(preferred).iter().find_map(|p| Font::load(p))
    }

    fn glyph(&mut self, c: char, px: f32) -> &(fontdue::Metrics, Vec<u8>) {
        let key = (c, (px * 4.0) as u32);
        // Límite de caché: ~4000 glifos (≈ 1 MB con tamaños de 12–24 px).
        if self.cache.len() > 4000 {
            self.cache.clear();
        }
        if !self.cache.contains_key(&key)
            && !c.is_whitespace()
            && !self.font.has_glyph(c)
            && let Some(script) = char_script(c)
        {
            let x = self.extra.entry(script).or_insert_with(|| {
                script_font_paths(script).into_iter().find_map(|(p, idx)| LazyFont::load(&p, idx))
            });
            if let Some(g) = x.as_ref().and_then(|x| x.rasterize(c, px)) {
                return self.cache.entry(key).or_insert(g);
            }
        }
        let f = &self.font;
        self.cache.entry(key).or_insert_with(|| f.rasterize(c, px))
    }

    pub fn ascent(&self, px: f32) -> f32 {
        self.font.horizontal_line_metrics(px).map(|m| m.ascent).unwrap_or(px * 0.8)
    }

    pub fn width(&mut self, s: &str, px: f32) -> f32 {
        let s = crate::shape::visual(s);
        s.chars().map(|c| self.glyph(c, px).0.advance_width).sum()
    }

    /// Dibuja con la línea base en `y + ascent`. Devuelve el ancho.
    pub fn draw(&mut self, cv: &mut Canvas, s: &str, x: f32, y: f32, px: f32, color: Color) -> f32 {
        let base = y + self.ascent(px);
        let mut pen = x;
        let s = crate::shape::visual(s);
        for c in s.chars() {
            if crate::shape::zero_width(c) {
                continue;
            }
            // Por referencia: `cv` no depende de `self` (antes, una copia del glifo por letra).
            let (m, bmp) = self.glyph(c, px);
            let m = *m;
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (base - m.height as f32 - m.ymin as f32).round() as i32;
            for yy in 0..m.height {
                for xx in 0..m.width {
                    let cov = bmp[yy * m.width + xx] as u32;
                    if cov > 0 {
                        cv.put(gx + xx as i32, gy + yy as i32, color, cov);
                    }
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    /// Recorta con "…" para caber en `max_w`.
    pub fn ellipsize(&mut self, s: &str, px: f32, max_w: f32) -> String {
        if self.width(s, px) <= max_w {
            return s.to_string();
        }
        let ell = self.width("…", px);
        if crate::shape::complex(s) {
            // Con formas contextuales el ancho de cada letra depende de sus vecinas: se mide
            // el texto ya recortado.
            let cs: Vec<char> = s.chars().collect();
            let mut n = cs.len();
            while n > 0 && self.width(&cs[..n].iter().collect::<String>(), px) + ell > max_w {
                n -= 1;
            }
            return cs[..n].iter().collect::<String>() + "…";
        }
        let mut out = String::new();
        let mut w = 0.0;
        for c in s.chars() {
            let cw = self.glyph(c, px).0.advance_width;
            if w + cw + ell > max_w {
                break;
            }
            w += cw;
            out.push(c);
        }
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_of_each_character() {
        for (c, s) in [('中', "hans"), ('あ', "jpan"), ('한', "kore"), ('ไ', "thai"), ('न', "deva"), ('ש', "hebr"), ('ع', "arab")] {
            assert_eq!(char_script(c), Some(s), "{c}");
        }
        assert!("añЖΩ♪€".chars().all(|c| char_script(c).is_none()));
    }

    #[test]
    fn blend_and_rescale() {
        assert_eq!(blend(0xFF000000, 0xFFFFFFFF, 255), 0xFFFFFFFF);
        assert_eq!(blend(0xFF000000, 0x80FFFFFF, 255), 0xFF808080);
        let mut img = Img::new(2, 1, 0xFF000000);
        img.px[1] = 0xFFFFFFFF;
        let up = rescale(&img, 3.0);
        assert_eq!((up.w, up.h), (6, 3));
        assert_eq!(up.get(2, 2), 0xFF000000);
        assert_eq!(up.get(3, 0), 0xFFFFFFFF);
        let down = rescale(&up, 1.0 / 3.0);
        assert_eq!(down.px, img.px);
        // Scale2x: diagonal de 2×2 → bordes redondeados, sin colores nuevos.
        let mut d = Img::new(2, 2, 0xFF000000);
        d.px[0] = 0xFFFFFFFF;
        d.px[3] = 0xFFFFFFFF;
        let s2 = scale2x(&d);
        assert_eq!((s2.w, s2.h), (4, 4));
        assert!(s2.px.iter().all(|&p| p == 0xFF000000 || p == 0xFFFFFFFF));
        assert_eq!(upscale_smooth(&d, 6).w, 12);
    }
}
