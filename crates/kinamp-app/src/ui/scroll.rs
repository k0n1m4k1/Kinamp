//! Ventanas emergentes dentro del área de trabajo del monitor donde se abren, y
//! desplazamiento vertical de Preferencias y del diálogo de plugin cuando no caben
//! (pantallas pequeñas o escala del sistema alta: 1366×768 o 1280×720 al 125–150 %).
//!
//! El contenido se dibuja entero en un lienzo alto (las funciones de dibujo no cambian)
//! y se copia la franja visible; la barra de título queda fija, y en Preferencias también
//! la navegación de la izquierda. Las regiones activas se trasladan a coordenadas de la
//! ventana. En pantallas grandes (todo cabe) no cambia nada: se dibuja directamente.

use winit::event_loop::ActiveEventLoop;

use super::prefs::{NAV_W, PREFS_SIZE, TITLE_H, pal};
use super::{App, Ctl, Kind};
use crate::gfx::{Canvas, Rect, lerp_color};

/// Ancho de la barra de desplazamiento (unidades), en el margen derecho del contenido.
pub(super) const SB_W: i32 = 16;
/// Alto mínimo de la ventana acortada (título + algo de contenido).
const MIN_LH: i32 = TITLE_H + 160;
/// Desplazamiento por paso de la rueda (unidades).
const WHEEL_STEP: f32 = 48.0;

/// Índice de la ventana desplazable en `PrefsUi::vscroll`/`vmax`.
pub(super) fn vslot(k: Kind) -> usize {
    if k == Kind::PlugDlg { 1 } else { 0 }
}

#[cfg(windows)]
fn os_work_area(p: (i32, i32)) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    // SAFETY: MonitorFromPoint con NEAREST siempre devuelve un monitor; MONITORINFO con
    // cbSize correcto.
    unsafe {
        let m = MonitorFromPoint(POINT { x: p.0, y: p.1 }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m, &mut mi) == 0 {
            return None;
        }
        let RECT { left, top, right, bottom } = mi.rcWork;
        (right > left && bottom > top).then_some((left, top, right, bottom))
    }
}

#[cfg(not(windows))]
fn os_work_area(_p: (i32, i32)) -> Option<(i32, i32, i32, i32)> {
    None
}

impl App {
    /// Área de trabajo (px físicos: izq, arr, dcha, abajo) del monitor que contiene `p`.
    /// Windows: sin la barra de tareas (`rcWork`). Otros sistemas (winit no la da): el
    /// monitor con un margen del 4 % arriba y abajo para paneles y docks.
    /// Depuración (capturas): `KINAMP_DEBUG_WORKAREA=<ancho>x<alto>` (px) simula un área
    /// más pequeña desde la esquina del área real (p. ej. 910x480 ≈ 1366×768 al 150 %).
    pub(super) fn work_area_at(&self, p: (i32, i32)) -> Option<(i32, i32, i32, i32)> {
        let r = self.real_work_area_at(p)?;
        static SIM: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
        let sim = *SIM.get_or_init(|| {
            let v = std::env::var("KINAMP_DEBUG_WORKAREA").ok()?;
            let (w, h) = v.trim().split_once(['x', 'X'])?;
            Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
        });
        Some(match sim {
            Some((w, h)) => (r.0, r.1, r.0 + w, r.1 + h),
            None => r,
        })
    }

    fn real_work_area_at(&self, p: (i32, i32)) -> Option<(i32, i32, i32, i32)> {
        if let Some(r) = os_work_area(p) {
            return Some(r);
        }
        let main = self.win(Kind::Main)?;
        let m = main
            .window
            .available_monitors()
            .find(|m| {
                let (mp, ms) = (m.position(), m.size());
                p.0 >= mp.x && p.0 < mp.x + ms.width as i32 && p.1 >= mp.y && p.1 < mp.y + ms.height as i32
            })
            .or_else(|| main.window.current_monitor())?;
        let (mp, ms) = (m.position(), m.size());
        let (w, h) = (ms.width as i32, ms.height as i32);
        let mg = h * 4 / 100;
        Some((mp.x, mp.y + mg, mp.x + w, mp.y + h - mg))
    }

    /// Alto lógico máximo de un menú de escala `z` abierto en `p` (para repartirlo en columnas).
    pub(super) fn work_h_at(&self, p: (i32, i32), z: f32) -> Option<f32> {
        self.work_area_at(p).map(|(_, t, _, b)| (b - t) as f32 / z)
    }

    /// Alto (unidades) y posición (px) de una ventana emergente de tamaño lógico `lw`×`lh`:
    /// dentro del área de trabajo del monitor donde se abre. Preferencias y el diálogo de
    /// plugin, si son más altos que esa área, se acortan y su contenido se desplaza.
    pub(super) fn popup_place(&mut self, el: &ActiveEventLoop, k: Kind, lw: i32, lh: i32, existing: Option<(i32, i32)>) -> (i32, (i32, i32)) {
        let zs = self.scale_for(k);
        let pw = (lw as f32 * zs) as i32;
        let mut p = existing.filter(|_| k == Kind::Band).unwrap_or(self.last_screen);
        let centered = matches!(k, Kind::Prefs | Kind::Radio | Kind::TagEd | Kind::About);
        if k == Kind::PlugDlg
            && let Some(pw0) = self.win(Kind::Prefs)
        {
            p = (pw0.pos.0 + (40.0 * pw0.zs) as i32, pw0.pos.1 + (60.0 * pw0.zs) as i32);
        }
        // RadioCast vuelve a donde estaba.
        let saved = self.st.cfg.radio_pos.filter(|_| k == Kind::Radio).map(|[x, y]| (x, y));
        // Las centradas van al monitor de la ventana principal; el resto, al del punto de apertura.
        let anchor = if let Some(s) = saved {
            s
        } else if centered {
            self.win(Kind::Main)
                .map(|w| {
                    let (a, b) = w.phys();
                    (w.pos.0 + a / 2, w.pos.1 + b / 2)
                })
                .unwrap_or(p)
        } else {
            p
        };
        let wa = self.work_area_at(anchor).or_else(|| {
            let m = el.primary_monitor()?;
            let (mp, ms) = (m.position(), m.size());
            Some((mp.x, mp.y, mp.x + ms.width as i32, mp.y + ms.height as i32))
        });
        let mut lh = lh;
        if matches!(k, Kind::Prefs | Kind::PlugDlg) {
            // Depuración (capturas): KINAMP_DEBUG_SCROLL=<unidades> abre ya desplazada.
            let s0 = std::env::var("KINAMP_DEBUG_SCROLL").ok().and_then(|v| v.trim().parse::<i32>().ok()).unwrap_or(0);
            self.prefs.vscroll[vslot(k)] = s0.max(0);
        }
        let Some((l, t, r, b)) = wa else { return (lh, p) };
        if matches!(k, Kind::Prefs | Kind::PlugDlg) {
            let mut max_lh = ((b - t) as f32 / zs).floor() as i32 - 6;
            // El diálogo de un plugin con muchos ajustes (AVS) no ocupa más de la mitad del
            // alto de la pantalla: el resto se desplaza.
            if k == Kind::PlugDlg {
                max_lh = max_lh / 2;
            }
            lh = lh.min(max_lh.max(MIN_LH));
        }
        let ph = (lh as f32 * zs) as i32;
        if let Some(s) = saved {
            p = s;
        } else if centered {
            p = (l + (r - l - pw) / 2, t + (b - t - ph) / 2);
        }
        p.0 = p.0.min(r - pw).max(l);
        p.1 = p.1.min(b - ph).max(t);
        (lh, p)
    }

    /// Alto total del contenido (unidades) de Preferencias o del diálogo de plugin.
    fn content_h(&mut self, k: Kind) -> i32 {
        if k == Kind::PlugDlg { self.dlg_size().1 } else { self.prefs_content_h() }
    }

    /// Borde inferior visible (unidades del contenido): para colocar mensajes y ayudas.
    pub(super) fn view_bottom(&self, k: Kind, full: i32) -> i32 {
        let i = vslot(k);
        match self.win(k) {
            Some(w) if self.prefs.vmax[i] > 0 => self.prefs.vscroll[i] + w.lh,
            _ => full,
        }
    }

    /// Dibuja Preferencias o el diálogo de plugin; con desplazamiento si no caben.
    pub(super) fn draw_scrolled(&mut self, k: Kind, cv: &mut Canvas) {
        let draw = |app: &mut App, c: &mut Canvas| {
            if k == Kind::PlugDlg {
                app.draw_dlg(c)
            } else {
                app.draw_prefs(c)
            }
        };
        let Some((zs, lw, lh, cur)) = self.win(k).map(|w| (w.zs, w.lw, w.lh, w.cursor)) else { return };
        let full = self.content_h(k);
        let i = vslot(k);
        if full <= lh {
            self.prefs.vscroll[i] = 0;
            self.prefs.vmax[i] = 0;
            self.prefs.tall[i] = None;
            draw(self, cv);
            if k == Kind::Prefs {
                self.prefs_measure();
                self.prefs_grip_draw(cv, zs);
            }
            return;
        }
        let max = full - lh;
        let s = self.prefs.vscroll[i].clamp(0, max);
        self.prefs.vscroll[i] = s;
        self.prefs.vmax[i] = max;
        let fixed = if k == Kind::Prefs { NAV_W } else { 0 };
        // Puntero en coordenadas del contenido mientras se dibuja (resaltado y ayudas).
        let shift = cur.1 >= TITLE_H as f32 && cur.0 >= fixed as f32 && cur.0 < (lw - SB_W) as f32;
        if shift && let Some(w) = self.win_mut(k) {
            w.cursor.1 += s as f32;
        }
        let th = (full as f32 * zs).round() as i32;
        let mut tall = match self.prefs.tall[i].take() {
            Some(c) if c.w == cv.w && c.h == th => c,
            _ => Canvas::new(cv.w, th),
        };
        draw(self, &mut tall);
        if k == Kind::Prefs {
            self.prefs_measure();
        }
        if shift && let Some(w) = self.win_mut(k) {
            w.cursor.1 -= s as f32;
        }
        // Copia: título (y navegación) sin desplazar; el resto, desde `s`.
        let w = cv.w.max(0) as usize;
        let title_px = (TITLE_H as f32 * zs).round() as i32;
        let s_px = (s as f32 * zs).round() as i32;
        let fixed_px = ((fixed as f32 * zs).round() as usize).min(w);
        let last = tall.h - 1;
        for y in 0..cv.h {
            let d = y as usize * w;
            let a = y.min(last) as usize * w;
            let b = if y < title_px { a } else { (y + s_px).min(last) as usize * w };
            if d + w > cv.px.len() || a + w > tall.px.len() || b + w > tall.px.len() {
                break;
            }
            cv.px[d..d + fixed_px].copy_from_slice(&tall.px[a..a + fixed_px]);
            cv.px[d + fixed_px..d + w].copy_from_slice(&tall.px[b + fixed_px..b + w]);
        }
        self.prefs.tall[i] = Some(tall);
        // Regiones activas del contenido: a coordenadas de la ventana.
        for (hk, r, _) in self.prefs.hits.iter_mut() {
            if *hk == k && r.y >= TITLE_H && r.x + r.w > fixed {
                r.y -= s;
            }
        }
        // Borde (el del lienzo alto queda fuera) y barra de desplazamiento.
        let p = pal();
        let t = zs.round().max(1.0) as i32;
        let (pw, ph) = (cv.w, cv.h);
        for r in [Rect::new(0, ph - t, pw, t), Rect::new(0, 0, t, ph), Rect::new(pw - t, 0, t, ph)] {
            cv.fill(r, lerp_color(p.bg, p.fg, 0.3));
        }
        let (tb_y, tb_h) = self.vthumb(k);
        let view_h = lh - TITLE_H;
        // Carril con borde y pulgar ancho y con contraste (que se vea que hay más contenido).
        let track = Rect::new(lw - SB_W, TITLE_H, SB_W - 1, view_h - 1);
        cv.fill(track.scale(zs), lerp_color(p.bg, p.panel, 0.9));
        cv.fill(Rect::new(lw - SB_W, TITLE_H, 1, view_h - 1).scale(zs), lerp_color(p.bg, p.fg, 0.25));
        let hot = self.pressed(k, Ctl::VScroll) || (cur.0 >= (lw - SB_W) as f32 && cur.1 >= tb_y as f32 && cur.1 < (tb_y + tb_h) as f32);
        let c = if hot { p.acc } else { lerp_color(p.dim, p.fg, 0.45) };
        cv.round_rect(Rect::new(lw - SB_W + 3, tb_y + 2, SB_W - 7, tb_h - 4).scale(zs), 4.0 * zs, c, c);
        // Estrías en el centro del pulgar.
        if tb_h > 30 {
            let g = lerp_color(c, p.bg, 0.45);
            for i in -1..=1 {
                cv.fill(Rect::new(lw - SB_W + 6, tb_y + tb_h / 2 + i * 4, SB_W - 13, 1).scale(zs), g);
            }
        }
        if k == Kind::Prefs {
            self.prefs_grip_draw(cv, zs);
        }
    }

    // ------------------------------------------------------------------ Preferencias: tamaño

    /// Ancho lógico de Preferencias (redimensionable; mínimo `PREFS_SIZE`).
    pub(super) fn prefs_w(&self) -> i32 {
        self.win(Kind::Prefs).map(|w| w.lw).unwrap_or(PREFS_SIZE.0).max(PREFS_SIZE.0)
    }

    /// Alto del contenido: el de la página (medido al dibujarla) o el de la ventana, si es mayor.
    pub(super) fn prefs_content_h(&self) -> i32 {
        let lh = self.win(Kind::Prefs).map(|w| w.lh).unwrap_or(PREFS_SIZE.1);
        lh.max(self.prefs.page_h)
    }

    /// Tamaño con el que se abre: el elegido por el usuario o el mínimo (luego se ajusta a la página).
    pub(super) fn prefs_size(&self) -> (i32, i32) {
        let [w, h] = self.st.cfg.prefs_size;
        (w.max(PREFS_SIZE.0), if h > 0 { h.max(MIN_LH) } else { PREFS_SIZE.1.max(self.prefs.page_h) })
    }

    /// Mide el alto de la página recién dibujada (regiones activas, incluida la navegación).
    fn prefs_measure(&mut self) {
        let b = self.prefs.hits.iter().filter(|h| h.0 == Kind::Prefs).map(|h| h.1.y + h.1.h).max().unwrap_or(0) + 40;
        let b = b.max(PREFS_SIZE.1);
        if b != self.prefs.page_h {
            self.prefs.page_h = b;
            self.prefs.want_fit = true;
            self.mark(Kind::Prefs);
        }
    }

    /// Sin tamaño elegido por el usuario: la ventana crece hasta el alto de la página,
    /// sin pasar del área de trabajo (lo que no quepa se desplaza).
    pub(super) fn prefs_fit(&mut self) {
        if !std::mem::take(&mut self.prefs.want_fit) || self.st.cfg.prefs_size[1] > 0 {
            return;
        }
        let Some((pos, zs, lw, lh)) = self.win(Kind::Prefs).map(|w| (w.pos, w.zs, w.lw, w.lh)) else { return };
        let mut want = self.prefs.page_h;
        if let Some((_, t, _, b)) = self.work_area_at((pos.0 + (lw as f32 * zs) as i32 / 2, pos.1)) {
            want = want.min(((b - t) as f32 / zs).floor() as i32 - 6).max(MIN_LH);
            // Si al crecer se sale por abajo, sube la ventana.
            let bottom = pos.1 + (want as f32 * zs) as i32;
            if bottom > b
                && let Some(w) = self.win(Kind::Prefs)
            {
                w.window.set_outer_position(winit::dpi::PhysicalPosition::new(pos.0, (b - (want as f32 * zs) as i32).max(t)));
            }
        }
        // Solo crece (cambiar de página no hace saltar la ventana).
        if want > lh {
            self.resize_win(Kind::Prefs, lw, want);
        }
    }

    pub(super) fn prefs_grip(&self, x: f32, y: f32) -> bool {
        self.win(Kind::Prefs).is_some_and(|w| x >= (w.lw - super::genwin::GRIP) as f32 && y >= (w.lh - super::genwin::GRIP) as f32)
    }

    pub(super) fn prefs_resize(&mut self, press: bool, x: f32, y: f32) {
        let Some((lw, lh)) = self.win(Kind::Prefs).map(|w| (w.lw, w.lh)) else { return };
        if press {
            self.set_press_vals((lw as f32 - x) as f64, (lh as f32 - y) as f64);
            return;
        }
        let (_, _, ox, oy) = self.press_vals();
        let (nw, nh) = self.snap_size(Kind::Prefs, x + ox as f32, y + oy as f32, [PREFS_SIZE.0, MIN_LH]);
        if (nw, nh) != (lw, lh) {
            self.resize_win(Kind::Prefs, nw, nh);
            self.prefs.tall[0] = None;
            self.st.cfg.prefs_size = [nw, nh];
            self.st.dirty_cfg = true;
            self.mark(Kind::Prefs);
        }
    }

    fn prefs_grip_draw(&self, cv: &mut Canvas, zs: f32) {
        let p = pal();
        super::genwin::draw_grip(cv, zs, lerp_color(p.bg, p.fg, 0.6));
    }

    /// Posición y alto del tirador de la barra (unidades de la ventana).
    fn vthumb(&self, k: Kind) -> (i32, i32) {
        let i = vslot(k);
        let (s, max) = (self.prefs.vscroll[i], self.prefs.vmax[i].max(1));
        let lh = self.win(k).map(|w| w.lh).unwrap_or(0);
        let view_h = (lh - TITLE_H).max(1);
        let total = view_h + max;
        let tb_h = (view_h * view_h / total).clamp(24.min(view_h), view_h);
        (TITLE_H + (view_h - tb_h) * s / max, tb_h)
    }

    /// ¿Está el punto (ventana) sobre la barra de desplazamiento?
    pub(super) fn on_vbar(&self, k: Kind, x: f32, y: f32) -> bool {
        matches!(k, Kind::Prefs | Kind::PlugDlg)
            && self.prefs.vmax[vslot(k)] > 0
            && y >= TITLE_H as f32
            && self.win(k).is_some_and(|w| x >= (w.lw - SB_W) as f32)
    }

    /// Pulsar o arrastrar la barra: el tirador sigue al puntero (clic en la pista: el
    /// tirador se centra ahí). En la pulsación guarda dónde se agarró (`press_vals`).
    pub(super) fn vbar_pointer(&mut self, k: Kind, y: f32) {
        let i = vslot(k);
        let max = self.prefs.vmax[i];
        if max <= 0 {
            return;
        }
        let (tb_y, tb_h) = self.vthumb(k);
        let (_, _, _, grabbed) = self.press_vals();
        let grab = if grabbed > 0.5 {
            self.press_vals().2 as f32
        } else {
            let g = if y >= tb_y as f32 && y < (tb_y + tb_h) as f32 { y - tb_y as f32 } else { tb_h as f32 / 2.0 };
            self.set_press_vals(f64::from(g), 1.0);
            g
        };
        let lh = self.win(k).map(|w| w.lh).unwrap_or(0);
        let room = (lh - TITLE_H - tb_h).max(1) as f32;
        let ns = (((y - grab - TITLE_H as f32) / room) * max as f32).round() as i32;
        let ns = ns.clamp(0, max);
        if ns != self.prefs.vscroll[i] {
            self.prefs.vscroll[i] = ns;
            self.mark(k);
        }
    }

    /// Rueda en Preferencias o en el diálogo de plugin. Sobre una lista con desplazamiento
    /// propio (plugins, skins) la mueve a ella; si no, desplaza la ventana si no cabe.
    pub(super) fn dlg_wheel(&mut self, k: Kind, x: f32, y: f32, d: f32) {
        let i = vslot(k);
        let (s, max) = (self.prefs.vscroll[i], self.prefs.vmax[i]);
        if k == Kind::Prefs && matches!(self.prefs.page, 1 | 2 | 6 | 8) {
            let cy = if y >= TITLE_H as f32 && x >= NAV_W as f32 { y + s as f32 } else { y };
            let over = self.prefs.list_area.is_some_and(|r| r.contains(x as i32, cy as i32));
            if over || max == 0 {
                let li = match self.prefs.page {
                    1 => 0,
                    2 => 1,
                    8 => 3,
                    _ => 2,
                };
                let sc = &mut self.prefs.scroll[li];
                *sc = if d > 0.0 { sc.saturating_sub(1) } else { *sc + 1 };
                self.mark(k);
                return;
            }
        }
        if max > 0 {
            let ns = (s - (d * WHEEL_STEP).round() as i32).clamp(0, max);
            if ns != s {
                self.prefs.vscroll[i] = ns;
                self.mark(k);
            }
        }
    }

    /// Teclas de desplazamiento (Re Pág, Av Pág, Inicio, Fin) en una ventana desplazable.
    /// Devuelve `true` si la tecla se usó.
    pub(super) fn dlg_scroll_key(&mut self, k: Kind, key: &winit::keyboard::Key) -> bool {
        use winit::keyboard::{Key, NamedKey};
        if !matches!(k, Kind::Prefs | Kind::PlugDlg) {
            return false;
        }
        let i = vslot(k);
        let (s, max) = (self.prefs.vscroll[i], self.prefs.vmax[i]);
        if max <= 0 {
            return false;
        }
        let page = self.win(k).map(|w| w.lh - TITLE_H - 40).unwrap_or(200).max(40);
        let ns = match key {
            Key::Named(NamedKey::PageDown) => s + page,
            Key::Named(NamedKey::PageUp) => s - page,
            Key::Named(NamedKey::Home) => 0,
            Key::Named(NamedKey::End) => max,
            _ => return false,
        };
        self.prefs.vscroll[i] = ns.clamp(0, max);
        self.mark(k);
        true
    }
}
