//! Menú emergente: ventana sin marco propia (puede salir de las ventanas del skin),
//! con fuente TTF y los colores de `pledit.txt` del skin activo.

use super::{Action, App, Ctl, Kind};
use crate::gfx::{Canvas, Rect, lerp_color};

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub act: Option<Action>,
    pub check: Option<bool>,
    pub sep: bool,
}

impl MenuItem {
    pub fn new(label: &str, a: Action) -> MenuItem {
        MenuItem { label: label.into(), act: Some(a), check: None, sep: false }
    }
    pub fn check(label: &str, on: bool, a: Action) -> MenuItem {
        MenuItem { label: label.into(), act: Some(a), check: Some(on), sep: false }
    }
    pub fn header(label: &str) -> MenuItem {
        MenuItem { label: label.into(), act: None, check: None, sep: false }
    }
    pub fn sep() -> MenuItem {
        MenuItem { label: String::new(), act: None, check: None, sep: true }
    }
}

// Unidades = px lógicos del sistema (×factor DPI): tamaño de menú nativo (~22 px por ítem, 14 px de texto).
const ITEM_H: f32 = 22.0;
const SEP_H: f32 = 9.0;
const PAD: f32 = 4.0;
const FONT: f32 = 14.0;

impl App {
    /// Programa la apertura (la ventana se crea en `about_to_wait`, que tiene el event loop).
    pub fn open_menu(&mut self, mut items: Vec<MenuItem>) {
        // Fuera lo que depende de plugins desactivados, y los separadores que sobren.
        items.retain(|it| it.act.as_ref().is_none_or(|a| self.action_available(a)));
        let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
        for it in items {
            if it.sep && out.last().is_none_or(|l| l.sep) {
                continue;
            }
            out.push(it);
        }
        while out.last().is_some_and(|l| l.sep) {
            out.pop();
        }
        self.menu_items = out;
        self.menu_hover = None;
        self.menu_pending = true;
    }

    /// Tamaño lógico del menú. Reparte los elementos en columnas si la lista no cabe en el
    /// 92 % del alto del monitor (`menu_pos`, `menu_col_w`).
    pub(super) fn menu_size(&mut self) -> (i32, i32) {
        let z = self.menu_scale();
        let px = FONT * z;
        let mut w = 120.0f32;
        for it in &self.menu_items {
            if it.sep {
                continue;
            }
            if let Some(f) = self.font.as_mut() {
                let mut parts = it.label.split('\t');
                let a = f.width(parts.next().unwrap_or(""), px) / z;
                let b = parts.next().map(|s| f.width(s, px) / z + 12.0).unwrap_or(0.0);
                w = w.max(a + b + 44.0);
            }
        }
        let max_h = self
            .win(Kind::Main)
            .and_then(|w| w.window.current_monitor())
            .map(|m| m.size().height as f32 / z * 0.92)
            .unwrap_or(f32::MAX)
            .max(ITEM_H * 8.0);
        self.menu_pos.clear();
        let (mut col, mut y, mut h) = (0u16, PAD, PAD * 2.0);
        for it in &self.menu_items {
            let ih = if it.sep { SEP_H } else { ITEM_H };
            if y + ih + PAD > max_h && y > PAD {
                col += 1;
                y = PAD;
            }
            // Un separador no abre columna.
            if it.sep && y == PAD && col > 0 {
                self.menu_pos.push((col, y));
                continue;
            }
            self.menu_pos.push((col, y));
            y += ih;
            h = h.max(y + PAD);
        }
        self.menu_col_w = w.ceil();
        ((self.menu_col_w * f32::from(col + 1)).ceil() as i32, h.ceil() as i32)
    }

    pub(super) fn menu_hit(&self, x: f32, y: f32) -> Ctl {
        let col = if self.menu_col_w > 0.0 { (x / self.menu_col_w).floor().max(0.0) as u16 } else { 0 };
        for (i, it) in self.menu_items.iter().enumerate() {
            let Some(&(c, top)) = self.menu_pos.get(i) else { break };
            let h = if it.sep { SEP_H } else { ITEM_H };
            if c == col && y >= top && y < top + h && !(it.sep && top == PAD && c > 0) {
                return if it.act.is_some() { Ctl::MenuItem(i as u16) } else { Ctl::None };
            }
        }
        Ctl::None
    }

    pub(super) fn menu_pick(&mut self, i: usize) {
        let a = self.menu_items.get(i).and_then(|m| m.act.clone());
        self.close_win(Kind::Menu);
        if let Some(a) = a {
            self.act(a);
        }
    }

    pub(super) fn draw_menu(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::Menu).map(|w| w.zs).unwrap_or(1.0);
        let pl = self.rt.pl.clone();
        let bg = pl.normal_bg | 0xFF00_0000;
        let fg = pl.normal | 0xFF00_0000;
        let hi = pl.selected_bg | 0xFF00_0000;
        let head = pl.current | 0xFF00_0000;
        cv.clear(bg);
        let border = lerp_color(bg, fg, 0.45);
        let (w, h) = (cv.w, cv.h);
        let t = z.round().max(1.0) as i32;
        cv.fill(Rect::new(0, 0, w, t), border);
        cv.fill(Rect::new(0, h - t, w, t), border);
        cv.fill(Rect::new(0, 0, t, h), border);
        cv.fill(Rect::new(w - t, 0, t, h), border);
        let px = FONT * z;
        let cw = if self.menu_col_w > 0.0 { (self.menu_col_w * z) as i32 } else { w };
        // Línea entre columnas.
        for c in 1..(w / cw.max(1)) {
            cv.fill(Rect::new(c * cw, (PAD * z) as i32, t, h - (2.0 * PAD * z) as i32), lerp_color(bg, fg, 0.3));
        }
        let Some(font) = self.font.as_mut() else { return };
        for (i, it) in self.menu_items.iter().enumerate() {
            let Some(&(col, ly)) = self.menu_pos.get(i) else { break };
            let top = ly * z;
            let x0 = i32::from(col) * cw;
            if it.sep {
                if !(ly == PAD && col > 0) {
                    let y = (top + SEP_H * z / 2.0) as i32;
                    cv.fill(Rect::new(x0 + (10.0 * z) as i32, y, cw - (20.0 * z) as i32, t), lerp_color(bg, fg, 0.3));
                }
                continue;
            }
            let rh = ITEM_H * z;
            let hov = self.menu_hover == Some(i) && it.act.is_some();
            if hov {
                cv.round_rect(Rect::new(x0 + t * 2, top as i32, cw - t * 4, rh as i32), 3.0 * z, hi, hi);
            }
            let col = if it.act.is_none() { head } else { fg };
            let ty = top + (rh - px * 1.2) / 2.0;
            if it.check == Some(true) {
                // Marca ✓ dibujada (no depende de la cobertura de glifos de la fuente).
                let (cx, cy) = (x0 as f32 + 12.0 * z, top + rh / 2.0);
                for k in 0..((z * 1.2).round().max(1.0) as i32) {
                    let o = k as f32;
                    cv.line(cx - 5.0 * z, cy + o, cx - 1.6 * z, cy + 3.6 * z + o, col);
                    cv.line(cx - 1.6 * z, cy + 3.6 * z + o, cx + 5.6 * z, cy - 4.4 * z + o, col);
                }
            }
            let mut parts = it.label.split('\t');
            let a = parts.next().unwrap_or("");
            font.draw(cv, a, x0 as f32 + 24.0 * z, ty, px, col);
            if let Some(b) = parts.next() {
                let bw = font.width(b, px);
                font.draw(cv, b, (x0 + cw) as f32 - bw - 12.0 * z, ty, px, lerp_color(bg, col, 0.7));
            }
        }
    }
}
