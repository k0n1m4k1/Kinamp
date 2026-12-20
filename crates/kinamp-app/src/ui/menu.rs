//! Menú emergente: ventana sin marco propia (puede salir de las ventanas del skin),
//! con fuente TTF y los colores de `pledit.txt` del skin activo.
//!
//! Submenús en cascada, como los menús contextuales nativos: el menú sigue abierto y el
//! submenú se abre en una segunda ventana (`Kind::SubMenu`) a la derecha de su fila (a la
//! izquierda si no cabe en el área de trabajo; más arriba si se saldría por abajo). Se abre
//! al dejar el puntero `HOVER_DELAY` sobre la fila o al pulsarla; pasar a otra fila del menú
//! lo cierra (con el mismo retardo) y entrar en él lo mantiene. La fila dueña queda
//! resaltada. Un solo nivel de submenú: es el máximo que usan los menús de Kinamp (el de la
//! visualización, `vis_win.rs`). Elegir una acción en cualquier nivel cierra todos; Esc o
//! ← cierran el submenú (→ lo abre); perder el foco a una ventana que no sea del menú
//! cierra todos (`menu_timer`). El submenú se muestra sin activarse (el menú conserva el
//! foco); si se activa al pulsarlo, el paso del foco entre niveles no cierra nada. Si un menú no cabe en el alto del área de trabajo, se
//! reparte en columnas.

use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use super::{Action, App, Ctl, Kind};
use crate::gfx::{Canvas, Rect, lerp_color};
use crate::i18n::tr;

#[derive(Clone, Debug)]
pub struct MenuItem {
    pub label: String,
    pub act: Option<Action>,
    pub check: Option<bool>,
    pub sep: bool,
    /// Submenú (se abre en cascada junto a la fila).
    pub sub: Option<Vec<MenuItem>>,
}

impl MenuItem {
    pub fn new(label: &str, a: Action) -> MenuItem {
        MenuItem { label: label.into(), act: Some(a), check: None, sep: false, sub: None }
    }
    pub fn check(label: &str, on: bool, a: Action) -> MenuItem {
        MenuItem { label: label.into(), act: Some(a), check: Some(on), sep: false, sub: None }
    }
    pub fn header(label: &str) -> MenuItem {
        MenuItem { label: label.into(), act: None, check: None, sep: false, sub: None }
    }
    pub fn sep() -> MenuItem {
        MenuItem { label: String::new(), act: None, check: None, sep: true, sub: None }
    }
    /// Elemento que abre un submenú (se dibuja con «›»).
    pub fn submenu(label: &str, items: Vec<MenuItem>) -> MenuItem {
        MenuItem { label: label.into(), act: None, check: None, sep: false, sub: Some(items) }
    }
    /// ¿Se puede elegir (acción o submenú)?
    fn active(&self) -> bool {
        self.act.is_some() || self.sub.is_some()
    }
    /// Con flecha «›» a la derecha (abre un submenú).
    fn arrow(&self) -> bool {
        self.sub.is_some()
    }
}

/// Un nivel del menú en cascada (0 = `Kind::Menu`, 1 = `Kind::SubMenu`).
#[derive(Default)]
pub struct MenuLevel {
    pub items: Vec<MenuItem>,
    /// Fila bajo el puntero.
    pub hover: Option<usize>,
    /// Posición de cada elemento (columna, y lógica) y ancho de columna: el menú se reparte
    /// en columnas si no cabe en el alto de la pantalla.
    pub pos: Vec<(u16, f32)>,
    pub col_w: f32,
}

/// Nivel de la ventana de menú `k`.
pub(super) fn level(k: Kind) -> usize {
    usize::from(k == Kind::SubMenu)
}

// Unidades = px lógicos del sistema (×factor DPI): tamaño de menú nativo (~22 px por ítem, 14 px de texto).
const ITEM_H: f32 = 22.0;
const SEP_H: f32 = 9.0;
const PAD: f32 = 4.0;
const FONT: f32 = 14.0;
/// Puntero quieto sobre una fila antes de abrir (o cambiar) el submenú, como en Windows.
const HOVER_DELAY: Duration = Duration::from_millis(250);
/// Margen para que lleguen los cambios de foco entre los niveles antes de decidir si el
/// foco ha salido del menú.
const BLUR_DELAY: Duration = Duration::from_millis(60);

impl App {
    /// Programa la apertura (la ventana se crea en `about_to_wait`, que tiene el event loop).
    pub fn open_menu(&mut self, items: Vec<MenuItem>) {
        // Lo que se elija en un menú de la ficha de RadioCast es para esa ficha.
        self.menu_side = self.ik != Kind::Info;
        let items = self.prune_menu(items);
        self.menus[0] = MenuLevel { items, ..MenuLevel::default() };
        self.menu_pending = true;
    }

    /// Tras crear la ventana del menú. Depuración (capturas): KINAMP_DEBUG_SUBMENU=<n> abre,
    /// en el primer menú, el submenú del elemento n (contando cabecera y separadores), p. ej.
    /// con KINAMP_DEBUG_MENU=vis.
    pub(super) fn menu_spawned(&mut self) {
        static SUB: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
        static USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if let Some(n) = *SUB.get_or_init(|| std::env::var("KINAMP_DEBUG_SUBMENU").ok().and_then(|v| v.trim().parse().ok()))
            && self.menus[0].items.get(n).is_some_and(MenuItem::arrow)
            && !USED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            self.open_sub(n);
        }
    }

    /// Fuera lo que depende de plugins desactivados, los submenús que se quedan sin nada
    /// que elegir y los separadores que sobren.
    fn prune_menu(&self, items: Vec<MenuItem>) -> Vec<MenuItem> {
        let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
        for mut it in items {
            if it.act.as_ref().is_some_and(|a| !self.action_available(a)) {
                continue;
            }
            if let Some(sub) = it.sub.take() {
                let sub = self.prune_menu(sub);
                if !sub.iter().any(MenuItem::active) {
                    continue;
                }
                it.sub = Some(sub);
            }
            if it.sep && out.last().is_none_or(|l| l.sep) {
                continue;
            }
            out.push(it);
        }
        while out.last().is_some_and(|l| l.sep) {
            out.pop();
        }
        out
    }

    /// Tamaño lógico del nivel `lvl`. Reparte los elementos en columnas si la lista no cabe
    /// en el alto del área de trabajo del monitor que contiene `at` (px físicos).
    pub(super) fn menu_size(&mut self, lvl: usize, at: (i32, i32)) -> (i32, i32) {
        let z = self.menu_scale();
        let px = FONT * z;
        let mut w = 120.0f32;
        for it in &self.menus[lvl].items {
            if it.sep {
                continue;
            }
            if let Some(f) = self.font.as_mut() {
                let mut parts = it.label.split('\t');
                let a = f.width(parts.next().unwrap_or(""), px) / z;
                let b = parts.next().map(|s| f.width(s, px) / z + 12.0).unwrap_or(0.0);
                let arrow = if it.arrow() { 16.0 } else { 0.0 };
                w = w.max(a + b + arrow + 44.0);
            }
        }
        // Alto útil: el área de trabajo (sin barra de tareas) del monitor donde se abre.
        let max_h = self
            .work_h_at(at, z)
            .or_else(|| self.win(Kind::Main).and_then(|w| w.window.current_monitor()).map(|m| m.size().height as f32 / z * 0.92))
            .map(|h| h - 8.0)
            .unwrap_or(f32::MAX)
            .max(ITEM_H * 8.0);
        let m = &mut self.menus[lvl];
        m.pos.clear();
        let (mut col, mut y, mut h) = (0u16, PAD, PAD * 2.0);
        for it in &m.items {
            let ih = if it.sep { SEP_H } else { ITEM_H };
            if y + ih + PAD > max_h && y > PAD {
                col += 1;
                y = PAD;
            }
            // Un separador no abre columna.
            if it.sep && y == PAD && col > 0 {
                m.pos.push((col, y));
                continue;
            }
            m.pos.push((col, y));
            y += ih;
            h = h.max(y + PAD);
        }
        m.col_w = w.ceil();
        ((m.col_w * f32::from(col + 1)).ceil() as i32, h.ceil() as i32)
    }

    pub(super) fn menu_hit(&self, k: Kind, x: f32, y: f32) -> Ctl {
        let m = &self.menus[level(k)];
        let col = if m.col_w > 0.0 { (x / m.col_w).floor().max(0.0) as u16 } else { 0 };
        for (i, it) in m.items.iter().enumerate() {
            let Some(&(c, top)) = m.pos.get(i) else { break };
            let h = if it.sep { SEP_H } else { ITEM_H };
            if c == col && y >= top && y < top + h && !(it.sep && top == PAD && c > 0) {
                return if it.active() { Ctl::MenuItem(i as u16) } else { Ctl::None };
            }
        }
        Ctl::None
    }

    /// Puntero sobre la ventana de menú `k` (sin botón pulsado).
    pub(super) fn menu_hover_at(&mut self, k: Kind, x: f32, y: f32) {
        let lvl = level(k);
        let nh = if let Ctl::MenuItem(i) = self.menu_hit(k, x, y) { Some(i as usize) } else { None };
        if lvl == 1 {
            // Dentro del submenú: se queda abierto.
            self.sub_timer = None;
        }
        if nh == self.menus[lvl].hover {
            return;
        }
        self.menus[lvl].hover = nh;
        self.mark(k);
        // En las capturas el puntero real no cambia el submenú de KINAMP_DEBUG_SUBMENU.
        if lvl == 0 && self.shot.is_none() {
            let has_sub = |i: usize| self.menus[0].items.get(i).is_some_and(MenuItem::arrow);
            self.sub_timer = match nh {
                // De vuelta a la fila dueña, o fuera de las filas: lo abierto se queda.
                None => None,
                Some(i) if self.sub_owner == Some(i) => None,
                Some(i) if self.sub_owner.is_none() && !has_sub(i) => None,
                Some(i) => Some((Some(i), Instant::now() + HOVER_DELAY)),
            };
        }
    }

    /// El puntero sale de la ventana de menú `k`.
    pub(super) fn menu_left(&mut self, k: Kind) {
        let lvl = level(k);
        if self.menus[lvl].hover.take().is_some() {
            self.mark(k);
        }
        if lvl == 0 {
            self.sub_timer = None;
        }
    }

    /// Clic en la fila `i` del menú `k`: abre su submenú o ejecuta la acción y cierra todo.
    pub(super) fn menu_pick(&mut self, k: Kind, i: usize) {
        let lvl = level(k);
        let Some(it) = self.menus[lvl].items.get(i).cloned() else { return };
        if it.sub.is_some() {
            // Un nivel de submenú: más hondo no hay en los menús de Kinamp.
            if lvl == 0 {
                self.sub_timer = None;
                if self.sub_owner != Some(i) || (self.win(Kind::SubMenu).is_none() && !self.sub_pending) {
                    self.open_sub(i);
                }
            }
            return;
        }
        self.close_win(Kind::Menu);
        if let Some(a) = it.act {
            self.act(a);
        }
    }

    /// Programa el submenú de la fila `i` del menú (se crea en `about_to_wait`).
    fn open_sub(&mut self, i: usize) {
        let Some(sub) = self.menus[0].items.get(i).and_then(|it| it.sub.clone()) else { return };
        self.menus[1] = MenuLevel { items: sub, ..MenuLevel::default() };
        self.sub_owner = Some(i);
        self.sub_pending = true;
        self.mark(Kind::Menu);
    }

    /// Cierra el submenú; si tenía el foco, lo devuelve al menú.
    fn close_sub(&mut self) {
        let had_focus = self.win(Kind::SubMenu).is_some_and(|w| w.focused);
        self.close_win(Kind::SubMenu);
        if had_focus && let Some(w) = self.win(Kind::Menu) {
            w.window.focus_window();
        }
        self.mark(Kind::Menu);
    }

    /// Limpia el estado del submenú (al cerrar su ventana o la del menú).
    pub(super) fn reset_sub(&mut self) {
        self.menus[1] = MenuLevel::default();
        self.sub_owner = None;
        self.sub_pending = false;
        self.sub_timer = None;
    }

    /// Crea la ventana del submenú junto a la fila dueña: a la derecha, a la izquierda si no
    /// cabe, y desplazada hacia arriba si se saldría por abajo del área de trabajo.
    pub(super) fn spawn_submenu(&mut self, el: &ActiveEventLoop) {
        let Some(i) = self.sub_owner else { return };
        let Some((ppos, pzs)) = self.win(Kind::Menu).map(|w| (w.pos, w.zs)) else {
            self.reset_sub();
            return;
        };
        let Some(&(col, top)) = self.menus[0].pos.get(i) else { return };
        let cw = self.menus[0].col_w * pzs;
        let right = ppos.0 + ((f32::from(col) + 1.0) * cw).round() as i32;
        let left = ppos.0 + (f32::from(col) * cw).round() as i32;
        // La primera fila del submenú, a la altura de la fila dueña.
        let mut y = ppos.1 + ((top - PAD) * pzs).round() as i32;
        let (lw, lh) = self.menu_size(1, (right, y));
        let z = self.menu_scale();
        let (pw, ph) = ((lw as f32 * z).round() as i32, (lh as f32 * z).round() as i32);
        // Solapa el borde del menú, como los nativos.
        let ov = (2.0 * z).round() as i32;
        let mut x = right - ov;
        if let Some((l, t, r, b)) = self.work_area_at((right, y)) {
            if x + pw > r {
                x = left - pw + ov;
            }
            x = x.min(r - pw).max(l);
            y = y.min(b - ph).max(t);
        }
        self.wins[Kind::SubMenu as usize] = None;
        self.create_win(el, Kind::SubMenu, lw, lh, (x, y), tr("Kinamp menú"));
        self.redraw(Kind::SubMenu);
        self.set_visible(Kind::SubMenu, true);
        self.mark(Kind::Menu);
    }

    /// Teclas en una ventana de menú: Esc cierra el nivel más hondo, ← el submenú y → abre
    /// el de la fila bajo el puntero.
    pub(super) fn menu_key(&mut self, key: &Key) {
        let sub_open = self.sub_owner.is_some();
        match key {
            Key::Named(NamedKey::Escape) if sub_open => self.close_sub(),
            Key::Named(NamedKey::Escape) => self.close_win(Kind::Menu),
            Key::Named(NamedKey::ArrowLeft) if sub_open => self.close_sub(),
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(i) = self.menus[0].hover.filter(|&i| self.menus[0].items.get(i).is_some_and(MenuItem::arrow))
                    && self.sub_owner != Some(i)
                {
                    self.sub_timer = None;
                    self.open_sub(i);
                }
            }
            _ => {}
        }
    }

    /// Una ventana de menú pierde el foco: si no pasa a otro nivel del menú (lo comprueba
    /// `menu_timer` tras `BLUR_DELAY`), se cierra todo.
    pub(super) fn menu_focus_lost(&mut self) {
        if self.shot.is_none() {
            self.menu_blur = Some(Instant::now() + BLUR_DELAY);
        }
    }

    /// Plazos del menú (desde `about_to_wait`): cierre por pérdida de foco y apertura o
    /// cambio del submenú por el puntero. Devuelve el próximo plazo pendiente.
    pub(super) fn menu_timer(&mut self, now: Instant) -> Option<Instant> {
        if let Some(t) = self.menu_blur
            && now >= t
        {
            self.menu_blur = None;
            let focused = [Kind::Menu, Kind::SubMenu].iter().any(|k| self.win(*k).is_some_and(|w| w.focused));
            if !focused && self.win(Kind::Menu).is_some() {
                self.close_win(Kind::Menu);
            }
        }
        if let Some((target, t)) = self.sub_timer
            && now >= t
        {
            self.sub_timer = None;
            match target {
                Some(i) if self.menus[0].items.get(i).is_some_and(MenuItem::arrow) => {
                    if self.sub_owner != Some(i) {
                        self.open_sub(i);
                    }
                }
                _ => {
                    if self.sub_owner.is_some() {
                        self.close_sub();
                    }
                }
            }
        }
        [self.menu_blur, self.sub_timer.map(|(_, t)| t)].into_iter().flatten().min()
    }

    pub(super) fn draw_menu(&mut self, k: Kind, cv: &mut Canvas) {
        let lvl = level(k);
        let z = self.win(k).map(|w| w.zs).unwrap_or(1.0);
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
        let m = &self.menus[lvl];
        let cw = if m.col_w > 0.0 { (m.col_w * z) as i32 } else { w };
        // Línea entre columnas.
        for c in 1..(w / cw.max(1)) {
            cv.fill(Rect::new(c * cw, (PAD * z) as i32, t, h - (2.0 * PAD * z) as i32), lerp_color(bg, fg, 0.3));
        }
        // La fila dueña del submenú abierto sigue resaltada.
        let owner = if lvl == 0 { self.sub_owner } else { None };
        let Some(font) = self.font.as_mut() else { return };
        let m = &self.menus[lvl];
        for (i, it) in m.items.iter().enumerate() {
            let Some(&(col, ly)) = m.pos.get(i) else { break };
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
            let hov = (m.hover == Some(i) || owner == Some(i)) && it.active();
            if hov {
                cv.round_rect(Rect::new(x0 + t * 2, top as i32, cw - t * 4, rh as i32), 3.0 * z, hi, hi);
            }
            let col = if it.active() { fg } else { head };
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
            if it.arrow() {
                // Flecha del submenú, dibujada (no depende de los glifos de la fuente).
                let (ax, ay) = ((x0 + cw) as f32 - 14.0 * z, top + rh / 2.0);
                for k in 0..((z * 1.2).round().max(1.0) as i32) {
                    let o = k as f32;
                    cv.line(ax + o, ay - 4.0 * z, ax + 4.0 * z + o, ay, col);
                    cv.line(ax + 4.0 * z + o, ay, ax + o, ay + 4.0 * z, col);
                }
            }
        }
    }
}
