//! Selector gráfico del tinte del skin (Preferencias → Skins), como los selectores de color
//! de muchos programas: un panel tono × saturación y una barra de brillo, ambos pintados con
//! el color de referencia del skin ya teñido (se ve el resultado antes de soltar). Arrastrar
//! aplica en vivo (como mucho cada LIVE_MS); soltar guarda.

use std::time::{Duration, Instant};

use kinamp_skin::Tint;

use super::prefs::Hit;
use super::{App, Kind};
use crate::gfx::{Canvas, Rect};
use crate::i18n::tr;
use crate::trf;

/// Tamaño del panel tono × saturación y de la barra de brillo (unidades).
pub const PAD: (i32, i32) = (300, 72);
pub const BAR_H: i32 = 14;
/// Intervalo mínimo entre aplicaciones en vivo mientras se arrastra.
const LIVE_MS: u64 = 60;

/// Color de referencia de un skin: media de sus píxeles con color (saturación ≥ 0,2) de la
/// ventana principal; si es casi gris, un azul medio para que el panel muestre los tonos.
pub fn ref_color(skin: Option<&kinamp_skin::Skin>) -> u32 {
    let fallback = 0xFF_30_60_C0;
    let Some(img) = skin.and_then(|s| s.sheet(kinamp_skin::classic::Sheet::Main)) else { return fallback };
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for &p in img.px.iter().step_by(3) {
        let (pr, pg, pb) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
        let (mx, mn) = (pr.max(pg).max(pb), pr.min(pg).min(pb));
        if mx > 40 && (mx - mn) * 5 >= mx {
            (r, g, b, n) = (r + pr as u64, g + pg as u64, b + pb as u64, n + 1);
        }
    }
    if n < 50 {
        return fallback;
    }
    0xFF00_0000 | ((r / n) as u32) << 16 | ((g / n) as u32) << 8 | (b / n) as u32
}

/// Valores de configuración → tinte.
pub fn tint_of(hue: i32, sat: i32, light: i32) -> Tint {
    Tint { hue: hue as f32, sat: sat as f32 / 100.0, light: light as f32 / 100.0 }
}

/// Píxeles de `r` (px físicos) pintados con `f(u, v)`, u y v en 0..1.
fn paint(cv: &mut Canvas, r: Rect, f: impl Fn(f32, f32) -> u32) {
    for py in r.y.max(0)..(r.y + r.h).min(cv.h) {
        let v = (py - r.y) as f32 / (r.h - 1).max(1) as f32;
        for px in r.x.max(0)..(r.x + r.w).min(cv.w) {
            let u = (px - r.x) as f32 / (r.w - 1).max(1) as f32;
            cv.px[(py * cv.w + px) as usize] = f(u, v);
        }
    }
}

impl App {
    /// Dibuja el selector en (x0, y) y devuelve la altura usada (unidades).
    pub(super) fn draw_tint(&mut self, cv: &mut Canvas, x0: i32, y: i32, z: f32) -> i32 {
        let p = super::prefs::pal();
        let c = &self.st.cfg;
        let (hue, sat, light) = (c.tint_hue, c.tint_sat, c.tint_light);
        let base = self.tint_ref;
        let hs = if hue > 180 { hue - 360 } else { hue };
        self.label(cv, tr("Color del skin"), x0, y, 20, z, p.fg);
        let vals = trf!("Tono {:+}° · Saturación {} % · Brillo {:+} %", hs, sat, light);
        self.label_sz(cv, &vals, x0 + 120, y, 20, z, p.dim, 12.0);
        let y = y + 24;
        // Panel: x = giro de tono (−180…+180), y = saturación (200 % arriba … 0 % abajo).
        let pad = Rect::new(x0, y, PAD.0, PAD.1);
        cv.fill(Rect::new(pad.x - 1, pad.y - 1, pad.w + 2, pad.h + 2).scale(z), p.box_c);
        let l = light as f32 / 100.0;
        paint(cv, pad.scale(z), |u, v| Tint { hue: (u - 0.5) * 360.0, sat: 2.0 * (1.0 - v), light: l }.apply(base));
        let mx = pad.x as f32 + (hs as f32 + 180.0) / 360.0 * (PAD.0 - 1) as f32;
        let my = pad.y as f32 + (1.0 - sat as f32 / 200.0) * (PAD.1 - 1) as f32;
        for (d, col) in [(0.0, 0xFF00_0000u32), (1.0, 0xFFFF_FFFF)] {
            cv.fill(Rect::new((mx - 5.0 - d) as i32, my as i32, 4, 1).scale(z), col);
            cv.fill(Rect::new((mx + 2.0 + d) as i32, my as i32, 4, 1).scale(z), col);
            cv.fill(Rect::new(mx as i32, (my - 5.0 - d) as i32, 1, 4).scale(z), col);
            cv.fill(Rect::new(mx as i32, (my + 2.0 + d) as i32, 1, 4).scale(z), col);
        }
        self.push_hit(Kind::Prefs, pad, Hit::TintPad);
        // Barra de brillo (−50…+50 %) con el tono y la saturación elegidos.
        let bar = Rect::new(x0, y + PAD.1 + 8, PAD.0, BAR_H);
        cv.fill(Rect::new(bar.x - 1, bar.y - 1, bar.w + 2, bar.h + 2).scale(z), p.box_c);
        let t = tint_of(hue, sat, 0);
        paint(cv, bar.scale(z), |u, _| Tint { light: u - 0.5, ..t }.apply(base));
        let bx = bar.x as f32 + (light as f32 + 50.0) / 100.0 * (PAD.0 - 1) as f32;
        cv.fill(Rect::new(bx as i32 - 1, bar.y - 3, 3, bar.h + 6).scale(z), 0xFF00_0000);
        cv.fill(Rect::new(bx as i32, bar.y - 2, 1, bar.h + 4).scale(z), 0xFFFF_FFFF);
        self.push_hit(Kind::Prefs, Rect::new(bar.x, bar.y - 3, bar.w, bar.h + 6), Hit::TintBar);
        // Muestra del resultado y restablecer.
        let sw = Rect::new(x0 + PAD.0 + 12, y, 64, PAD.1);
        cv.fill(sw.scale(z), tint_of(hue, sat, light).apply(base));
        self.button(cv, Kind::Prefs, Rect::new(x0 + PAD.0 + 12, bar.y - 7, 110, 26), tr("Restablecer"), z, (hue, sat, light) != (0, 100, 0), Hit::TintReset);
        24 + PAD.1 + 8 + BAR_H + 10
    }

    /// Pulsar o arrastrar sobre el panel o la barra (`r` = su rectángulo, x/y en unidades).
    pub(super) fn tint_pointer(&mut self, h: Hit, r: Rect, x: f32, y: f32, done: bool) {
        let u = ((x - r.x as f32) / (r.w - 1).max(1) as f32).clamp(0.0, 1.0);
        let v = ((y - r.y as f32) / (r.h - 1).max(1) as f32).clamp(0.0, 1.0);
        let c = &mut self.st.cfg;
        match h {
            Hit::TintPad => {
                // Imán al centro (sin giro) y a 100 %: volver al original sin afinar al píxel.
                let hue = ((u - 0.5) * 360.0).round() as i32;
                let sat = ((1.0 - v) * 200.0).round() as i32;
                c.tint_hue = if hue.abs() <= 3 { 0 } else { hue.rem_euclid(360) };
                c.tint_sat = if (sat - 100).abs() <= 3 { 100 } else { sat };
            }
            Hit::TintBar => {
                let l = ((u - 0.5) * 100.0).round() as i32;
                c.tint_light = if l.abs() <= 2 { 0 } else { l.clamp(-50, 50) };
            }
            _ => return,
        }
        self.st.dirty_cfg = true;
        self.mark(Kind::Prefs);
        let now = Instant::now();
        if done || self.tint_live.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(LIVE_MS)) {
            self.tint_live = Some(now);
            self.apply_tint();
        } else {
            self.tint_dirty = true;
        }
    }

    /// Vuelve a teñir el skin (desde la copia sin teñir en memoria) y redibuja todo.
    pub(super) fn apply_tint(&mut self) {
        self.tint_dirty = false;
        self.load_skin();
        for w in self.wins.iter_mut().flatten() {
            w.dirty = true;
        }
    }
}
