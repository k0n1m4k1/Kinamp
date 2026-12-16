//! Playlist: única ventana redimensionable (pasos de 25×29 unidades). Marco en
//! mosaico de sprites, lista con fuente TTF a resolución física, menús de sprites
//! (ADD/REM/SEL/MISC/LIST), reordenación por arrastre y selección con Ctrl/Mayús.

use kinamp_skin::classic::pl_layout as L;
use winit::keyboard::{Key, NamedKey};

use super::main_win::fmt_time;
use super::{Action, App, Ctl, Kind};
use crate::gfx::{Canvas, Rect};
use crate::playlist::Playlist;
use crate::i18n::tr;
use crate::trf;

/// Menús de sprites: (x del botón; None = alineado a la derecha, barra, ítems de arriba abajo).
const MENUS: [(i32, &str, &[&str]); 5] = [
    (14, "PLAYLIST_ADD_MENU_BAR", &["PLAYLIST_ADD_URL", "PLAYLIST_ADD_DIR", "PLAYLIST_ADD_FILE"]),
    (43, "PLAYLIST_REMOVE_MENU_BAR", &["PLAYLIST_REMOVE_MISC", "PLAYLIST_REMOVE_ALL", "PLAYLIST_CROP", "PLAYLIST_REMOVE_SELECTED"]),
    (72, "PLAYLIST_SELECT_MENU_BAR", &["PLAYLIST_INVERT_SELECTION", "PLAYLIST_SELECT_ZERO", "PLAYLIST_SELECT_ALL"]),
    (101, "PLAYLIST_MISC_MENU_BAR", &["PLAYLIST_SORT_LIST", "PLAYLIST_FILE_INFO", "PLAYLIST_MISC_OPTIONS"]),
    (-46, "PLAYLIST_LIST_BAR", &["PLAYLIST_NEW_LIST", "PLAYLIST_SAVE_LIST", "PLAYLIST_LOAD_LIST"]),
];

const MENU_ACTIONS: [&[Action]; 5] = [
    &[Action::AddUrl, Action::AddDir, Action::AddFiles],
    &[Action::PlCrop, Action::PlRemoveAll, Action::PlCrop, Action::PlRemoveSel],
    &[Action::PlSelInv, Action::PlSelNone, Action::PlSelAll],
    &[Action::PlSortMenu, Action::PlFileInfo, Action::PlMiscMenu],
    &[Action::PlNew, Action::PlSave, Action::PlLoad],
];

/// Reordena la playlist con una permutación `perm[i] = índice antiguo` conservando
/// pista actual y en cola.
pub fn permute(p: &mut Playlist, f: impl FnOnce(usize) -> Vec<usize>) {
    let n = p.items.len();
    let perm = f(n);
    debug_assert_eq!(perm.len(), n);
    let old = std::mem::take(&mut p.items);
    let pos = |o: Option<usize>| o.and_then(|c| perm.iter().position(|&i| i == c));
    p.current = pos(p.current);
    p.queued = pos(p.queued);
    p.items = perm.iter().map(|&i| old[i].clone()).collect();
    if p.shuffle {
        p.reshuffle();
    }
}

impl App {
    fn pl_dims(&self) -> (i32, i32) {
        self.win(Kind::Pl).map(|w| (w.lw, w.lh)).unwrap_or((275, 116))
    }

    /// Filas visibles completas del área de lista.
    fn pl_rows(&self) -> usize {
        let (_, h) = self.pl_dims();
        ((h - L::TOP_H - L::BOTTOM_H) / L::TRACK_H).max(1) as usize
    }

    fn menu_x(&self, m: u8) -> i32 {
        let x = MENUS[m as usize].0;
        if x < 0 { self.pl_dims().0 + x } else { x }
    }

    pub(super) fn pl_menu_hit(&self, m: u8, x: f32, y: f32) -> Option<u8> {
        let (_, h) = self.pl_dims();
        let items = MENUS[m as usize].2;
        let mx = self.menu_x(m) as f32;
        if x < mx - 3.0 || x >= mx + 22.0 {
            return None;
        }
        let bottom = (h - 30 + 18) as f32;
        let top = bottom - 18.0 * items.len() as f32;
        if y < top || y >= bottom {
            return None;
        }
        Some(((y - top) / 18.0) as u8)
    }

    pub(super) fn pl_hit(&self, x: f32, y: f32) -> Ctl {
        let (w, h) = self.pl_dims();
        let (wf, hf) = (w as f32, h as f32);
        if y < L::TOP_H as f32 {
            if x >= wf - 11.0 && x < wf - 2.0 && (3.0..12.0).contains(&y) {
                return Ctl::PlClose;
            }
            if x >= wf - 20.0 && x < wf - 11.0 && (3.0..12.0).contains(&y) {
                return Ctl::PlShade;
            }
            return Ctl::Move;
        }
        if x >= wf - 20.0 && y >= hf - 20.0 {
            return Ctl::PlResize;
        }
        // Flechas de pledit.bmp en la esquina inferior derecha (x w−15..w−7; arriba
        // y h−37..h−31, abajo h−31..h−25; medido sobre base-2.91 a escala 3).
        if x >= wf - 15.0 && x < wf - 7.0 && y >= hf - 37.0 && y < hf - 25.0 {
            return Ctl::PlArrow(y < hf - 31.0);
        }
        if y < hf - L::BOTTOM_H as f32 {
            if x >= L::LEFT_W as f32 && x < wf - L::RIGHT_W as f32 {
                return Ctl::PlRow;
            }
            if x >= wf - 15.0 && x < wf - 7.0 {
                return Ctl::PlScroll;
            }
            return Ctl::Move;
        }
        if y >= hf - 30.0 && y < hf - 12.0 {
            for m in 0..5u8 {
                let mx = self.menu_x(m) as f32;
                if x >= mx && x < mx + 22.0 {
                    return Ctl::PlMenu(m);
                }
            }
        }
        // Mini transporte (NO VERIFICADO contra Webamp): 6 botones de 9 unidades desde w−144, y = h−16.
        if y >= hf - 16.0 && y < hf - 8.0 && x >= wf - 144.0 && x < wf - 144.0 + 54.0 {
            return Ctl::PlMini(((x - (wf - 144.0)) / 9.0) as u8);
        }
        Ctl::Move
    }

    pub(super) fn draw_pl(&mut self, cv: &mut Canvas) {
        let (w, h) = self.pl_dims();
        let focused = self.any_focused();
        let rt = &self.rt;
        let z = rt.z;
        let sel = if focused { "_SELECTED" } else { "" };
        cv.clear(rt.pl.normal_bg | 0xFF00_0000);
        // Marco superior.
        let mut x = 25;
        while x < w - 25 {
            rt.draw(cv, &format!("PLAYLIST_TOP_TILE{sel}"), x, 0);
            x += 25;
        }
        rt.draw(cv, if focused { "PLAYLIST_TOP_LEFT_SELECTED" } else { "PLAYLIST_TOP_LEFT_CORNER" }, 0, 0);
        rt.draw(cv, &format!("PLAYLIST_TITLE_BAR{sel}"), (w - 100) / 2, 0);
        rt.draw(cv, &format!("PLAYLIST_TOP_RIGHT_CORNER{sel}"), w - 25, 0);
        for (c, n, dx) in [(Ctl::PlClose, "PLAYLIST_CLOSE_SELECTED", 11), (Ctl::PlShade, "PLAYLIST_COLLAPSE_SELECTED", 20)] {
            let a = self.fade(Kind::Pl, c);
            if a > 0 {
                rt.draw_a(cv, n, w - dx, 3, a);
            }
        }
        // Laterales.
        let mut y = L::TOP_H;
        while y < h - L::BOTTOM_H {
            rt.draw(cv, "PLAYLIST_LEFT_TILE", 0, y);
            rt.draw(cv, "PLAYLIST_RIGHT_TILE", w - L::RIGHT_W, y);
            y += L::SEG_H;
        }
        // Inferior.
        let mut x = 125;
        while x < w - 150 {
            rt.draw(cv, "PLAYLIST_BOTTOM_TILE", x, h - L::BOTTOM_H);
            x += 25;
        }
        rt.draw(cv, "PLAYLIST_BOTTOM_LEFT_CORNER", 0, h - L::BOTTOM_H);
        rt.draw(cv, "PLAYLIST_BOTTOM_RIGHT_CORNER", w - 150, h - L::BOTTOM_H);
        if w >= 350 {
            rt.draw(cv, "PLAYLIST_VISUALIZER_BACKGROUND", w - 225, h - L::BOTTOM_H);
        }

        // Lista.
        let st = &self.st;
        let p = st.pl.lock().unwrap();
        let list = Rect::new(L::LEFT_W, L::TOP_H, w - L::LEFT_W - L::RIGHT_W, h - L::TOP_H - L::BOTTOM_H).scale(z);
        cv.set_clip(Some(list));
        cv.fill(list, rt.pl.normal_bg | 0xFF00_0000);
        let row_h = L::TRACK_H as f32 * z;
        let scroll = st.pl_scroll.v;
        let first = scroll.floor().max(0.0) as usize;
        let rows = self.pl_rows() + 2;
        let px = 9.0 * z;
        let playing_path = st.status.path.clone();
        if let Some(font) = self.font.as_mut() {
            let num_w = font.width(&format!("{}. ", p.items.len()), px);
            let sp_w = font.width(" ", px);
            for i in first..(first + rows).min(p.items.len()) {
                let e = &p.items[i];
                let ry = list.y as f32 + (i as f32 - scroll) * row_h;
                if e.selected {
                    cv.fill(Rect::new(list.x, ry.round() as i32, list.w, row_h.round() as i32), rt.pl.selected_bg | 0xFF00_0000);
                }
                let cur = p.current == Some(i) && playing_path.is_some();
                let col = if cur { rt.pl.current } else { rt.pl.normal } | 0xFF00_0000;
                let ty = ry + (row_h - px * 1.2) / 2.0;
                let dur = e.duration.map(fmt_time).unwrap_or_default();
                let dw = font.width(&dur, px);
                let num = format!("{}.", i + 1);
                let nw = font.width(&num, px);
                font.draw(cv, &num, list.x as f32 + 2.0 * z + num_w - nw - sp_w, ty, px, col);
                let tx = list.x as f32 + 2.0 * z + num_w;
                let max = list.w as f32 - (tx - list.x as f32) - dw - 6.0 * z;
                let t = font.ellipsize(&e.title, px, max);
                font.draw(cv, &t, tx, ty, px, col);
                font.draw(cv, &dur, (list.x + list.w) as f32 - dw - 2.0 * z, ty, px, col);
            }
            if p.items.is_empty() {
                let msg = tr("Arrastra ficheros o carpetas aquí");
                let mw = font.width(msg, px);
                font.draw(cv, msg, list.x as f32 + (list.w as f32 - mw) / 2.0, list.y as f32 + list.h as f32 / 2.0 - px / 2.0, px, rt.pl.normal | 0xFF00_0000);
            }
        }
        cv.set_clip(None);
        // Scroll.
        let n = p.items.len();
        let vis = self.pl_rows();
        let track = (h - L::TOP_H - L::BOTTOM_H - 18) as f32;
        let fr = if n > vis { (scroll / (n - vis) as f32).clamp(0.0, 1.0) } else { 0.0 };
        let hy = rt.px(L::TOP_H) + (fr * track * z).round() as i32;
        let hn = if self.pressed(Kind::Pl, Ctl::PlScroll) { "PLAYLIST_SCROLL_HANDLE_SELECTED" } else { "PLAYLIST_SCROLL_HANDLE" };
        rt.draw_px(cv, hn, rt.px(w - 15), hy, 255);

        // Tiempo total (seleccionadas/total) y de la pista (NO VERIFICADO: posiciones).
        let (tot, _) = p.total_duration();
        let seldur: f64 = p.items.iter().filter(|e| e.selected).filter_map(|e| e.duration).sum();
        drop(p);
        rt.text(cv, &format!("{}/{}", fmt_time(seldur), fmt_time(tot)), w - 143, h - 28, 85, 0);
        if st.playing() {
            rt.text(cv, &format!("{:>6}", fmt_time(st.status.position)), w - 87, h - 15, 30, 0);
        }

        // Menú de sprites abierto.
        if let Some((m, _)) = self.pl_menu {
            let (_, bar, items) = MENUS[m as usize];
            let mx = self.menu_x(m);
            let top = h - 30 + 18 - 18 * items.len() as i32;
            rt.draw(cv, bar, mx - 3, top);
            let cur = self.win(Kind::Pl).map(|w| w.cursor).unwrap_or((-1.0, -1.0));
            let hov = self.pl_menu_hit(m, cur.0, cur.1);
            for (i, it) in items.iter().enumerate() {
                let s = if hov == Some(i as u8) { "_SELECTED" } else { "" };
                rt.draw(cv, &format!("{it}{s}"), mx, top + 18 * i as i32);
            }
        }
    }

    fn row_at(&self, y: f32) -> Option<usize> {
        let r = ((y - L::TOP_H as f32) / L::TRACK_H as f32 + self.st.pl_scroll.v).floor();
        let n = self.st.pl.lock().unwrap().items.len();
        (r >= 0.0 && (r as usize) < n).then_some(r as usize)
    }

    fn clamp_scroll(&mut self, t: f32) -> f32 {
        let n = self.st.pl.lock().unwrap().items.len();
        t.clamp(0.0, n.saturating_sub(self.pl_rows()) as f32)
    }

    pub(super) fn pl_wheel(&mut self, d: f32) {
        let t = self.clamp_scroll(self.st.pl_scroll.t - d * 3.0);
        self.st.pl_scroll.set(t);
        self.mark(Kind::Pl);
    }

    fn ensure_visible(&mut self, i: usize) {
        let vis = self.pl_rows() as f32;
        let s = self.st.pl_scroll.t;
        let t = if (i as f32) < s { i as f32 } else if i as f32 >= s + vis { i as f32 - vis + 1.0 } else { s };
        let t = self.clamp_scroll(t);
        self.st.pl_scroll.set(t);
    }

    pub(super) fn pl_press(&mut self, ctl: Ctl, x: f32, y: f32, dbl: bool) {
        match ctl {
            Ctl::PlMenu(m) => {
                self.pl_menu = Some((m, false));
            }
            Ctl::PlRow => {
                let Some(i) = self.row_at(y) else {
                    self.act(Action::PlSelNone);
                    return;
                };
                if dbl {
                    self.st.play_index(i);
                    return;
                }
                let (ctrl, shift) = (self.mods.control_key(), self.mods.shift_key());
                let anchor = self.st.anchor;
                {
                    let mut p = self.st.pl.lock().unwrap();
                    if shift && let Some(a) = anchor {
                        let (lo, hi) = (a.min(i), a.max(i));
                        for (k, e) in p.items.iter_mut().enumerate() {
                            e.selected = (lo..=hi).contains(&k) || (ctrl && e.selected);
                        }
                    } else if ctrl {
                        p.items[i].selected = !p.items[i].selected;
                    } else if !p.items[i].selected {
                        for (k, e) in p.items.iter_mut().enumerate() {
                            e.selected = k == i;
                        }
                    }
                }
                if !shift {
                    self.st.anchor = Some(i);
                }
                self.set_press_vals(i as f64, 0.0);
            }
            Ctl::PlScroll => self.pl_scroll_to(y),
            Ctl::PlArrow(up) => self.pl_wheel(if up { 1.0 / 3.0 } else { -1.0 / 3.0 }),
            Ctl::PlResize => {
                let (w, h) = self.pl_dims();
                self.set_press_vals((w as f32 - x) as f64, (h as f32 - y) as f64);
            }
            _ => {}
        }
    }

    fn pl_scroll_to(&mut self, y: f32) {
        let (_, h) = self.pl_dims();
        let track = (h - L::TOP_H - L::BOTTOM_H - 18) as f32;
        let fr = ((y - L::TOP_H as f32 - 9.0) / track).clamp(0.0, 1.0);
        let n = self.st.pl.lock().unwrap().items.len();
        let t = fr * n.saturating_sub(self.pl_rows()) as f32;
        self.st.pl_scroll.snap(t);
    }

    pub(super) fn pl_drag(&mut self, ctl: Ctl, x: f32, y: f32) {
        match ctl {
            Ctl::PlScroll => self.pl_scroll_to(y),
            Ctl::PlResize => {
                let (_, _, ox, oy) = self.press_vals();
                let tw = x + ox as f32;
                let th = y + oy as f32;
                let lw = 275 + (((tw - 275.0) / 25.0).round().max(0.0) as i32) * 25;
                let lh = 116 + (((th - 116.0) / 29.0).round().max(0.0) as i32) * 29;
                self.resize_win(Kind::Pl, lw, lh);
                self.st.cfg.pl_size = [lw, lh];
                self.st.dirty_cfg = true;
            }
            Ctl::PlRow => {
                // Arrastre de la selección: se mueve fila a fila.
                let (_, _, last, _) = self.press_vals();
                let r = ((y - L::TOP_H as f32) / L::TRACK_H as f32 + self.st.pl_scroll.v).floor();
                let n = self.st.pl.lock().unwrap().items.len();
                let r = r.clamp(0.0, n.saturating_sub(1) as f32) as i64;
                let d = r - last as i64;
                if d != 0 && self.mods.control_key() == false && self.mods.shift_key() == false {
                    let moved = {
                        let mut p = self.st.pl.lock().unwrap();
                        let sel: Vec<usize> = p.items.iter().enumerate().filter(|e| e.1.selected).map(|e| e.0).collect();
                        let lo = *sel.first().unwrap_or(&0) as i64;
                        let hi = *sel.last().unwrap_or(&0) as i64;
                        if sel.is_empty() || lo + d < 0 || hi + d >= n as i64 {
                            false
                        } else {
                            permute(&mut p, |n| {
                                let mut out = vec![usize::MAX; n];
                                for &s in &sel {
                                    out[(s as i64 + d) as usize] = s;
                                }
                                let mut rest = (0..n).filter(|i| !p_sel(&sel, *i));
                                for o in out.iter_mut().filter(|o| **o == usize::MAX) {
                                    *o = rest.next().unwrap();
                                }
                                out
                            });
                            true
                        }
                    };
                    if moved {
                        self.set_press_vals(r as f64, 0.0);
                        self.st.pl_changed = true;
                        self.st.dirty_cfg = true;
                        self.ensure_visible(r as usize);
                    }
                }
                let _ = x;
            }
            Ctl::PlMenuItem(m, _) | Ctl::PlMenu(m) => {
                if let Some((om, armed)) = &mut self.pl_menu
                    && *om == m
                    && !*armed
                {
                    *armed = true;
                }
            }
            _ => {}
        }
    }

    pub(super) fn pl_release(&mut self, ctl: Ctl, x: f32, y: f32, inside: bool, moved: bool) {
        match ctl {
            Ctl::PlMenu(m) | Ctl::PlMenuItem(m, _) => {
                let item = self.pl_menu_hit(m, x, y);
                let armed = self.pl_menu.is_some_and(|(_, a)| a) || moved;
                if let Some(i) = item.filter(|_| armed || matches!(ctl, Ctl::PlMenuItem(..))) {
                    self.pl_menu = None;
                    if m == 1 && i == 0 {
                        // REMOVE MISC: quita entradas cuyo fichero ya no existe.
                        self.pl_edit(|p| {
                            for e in &mut p.items {
                                e.selected = !e.path.exists();
                            }
                            p.remove_selected();
                        });
                        self.mark_all();
                    } else {
                        self.act(MENU_ACTIONS[m as usize][i as usize].clone());
                    }
                } else if item.is_none() && moved {
                    self.pl_menu = None;
                } else if let Some((_, a)) = &mut self.pl_menu {
                    *a = true;
                }
                self.mark(Kind::Pl);
            }
            Ctl::PlRow if !moved && !self.mods.control_key() && !self.mods.shift_key() => {
                // Clic simple sin arrastre sobre una fila ya seleccionada: deja solo esa.
                if let Some(i) = self.row_at(y) {
                    let mut p = self.st.pl.lock().unwrap();
                    for (k, e) in p.items.iter_mut().enumerate() {
                        e.selected = k == i;
                    }
                }
            }
            Ctl::PlClose if inside => self.act(Action::TogglePl),
            Ctl::PlShade if inside => self.toggle_shade(Kind::Pl),
            Ctl::PlMini(i) if inside => {
                let a = [Action::Prev, Action::Play, Action::Pause, Action::Stop, Action::Next, Action::OpenFiles];
                if let Some(a) = a.get(i as usize) {
                    self.act(a.clone());
                }
            }
            _ => {}
        }
    }

    pub(super) fn pl_context(&mut self, _x: f32, y: f32) {
        if let Some(i) = self.row_at(y) {
            let mut p = self.st.pl.lock().unwrap();
            if !p.items[i].selected {
                for (k, e) in p.items.iter_mut().enumerate() {
                    e.selected = k == i;
                }
            }
        }
        use super::menu::MenuItem;
        let v = vec![
            MenuItem::new(tr("Ver en la ventana Info"), Action::InfoTrack),
            MenuItem::new(tr("Información del fichero"), Action::PlFileInfo),
            MenuItem::new(tr("Editar etiquetas…\tAlt+3"), Action::Tags),
            MenuItem::new(tr("Copiar URL / ruta\tCtrl+C"), Action::PlCopy),
            MenuItem::new(tr("Quitar seleccionadas\tSupr"), Action::PlRemoveSel),
            MenuItem::new(tr("Recortar (dejar seleccionadas)"), Action::PlCrop),
            MenuItem::sep(),
            MenuItem::new(tr("Seleccionar todo\tCtrl+A"), Action::PlSelAll),
            MenuItem::new(tr("Invertir selección"), Action::PlSelInv),
            MenuItem::sep(),
            MenuItem::new(tr("Ordenar por título"), Action::PlSortTitle),
            MenuItem::new(tr("Ordenar por ruta"), Action::PlSortPath),
            MenuItem::new(tr("Invertir lista"), Action::PlReverse),
            MenuItem::new(tr("Mezclar lista"), Action::PlRandomize),
            MenuItem::sep(),
            MenuItem::new(tr("Añadir ficheros…"), Action::AddFiles),
            MenuItem::new(tr("Añadir carpeta…"), Action::AddDir),
            MenuItem::new(tr("Añadir URL del portapapeles"), Action::AddUrl),
            MenuItem::new(tr("RadioCast / Biblioteca…\tAlt+R"), Action::Radio),

            MenuItem::new(tr("Guardar lista…"), Action::PlSave),
            MenuItem::new(tr("Cargar lista…"), Action::PlLoad),
        ];
        self.mark(Kind::Pl);
        self.open_menu(v);
    }

    /// «Copiar URL / ruta»: las seleccionadas (o la del cursor si no hay) al portapapeles, una
    /// por línea; confirmación en el visor del principal.
    pub(super) fn pl_copy(&mut self) {
        let v: Vec<String> = {
            let p = self.st.pl.lock().unwrap();
            let sel: Vec<String> = p.items.iter().filter(|e| e.selected).map(|e| e.path.to_string_lossy().into_owned()).collect();
            if sel.is_empty() { self.st.anchor.and_then(|i| p.items.get(i)).map(|e| e.path.to_string_lossy().into_owned()).into_iter().collect() } else { sel }
        };
        let msg = match v.len() {
            0 => tr("SELECCIONE UNA ENTRADA").to_string(),
            n => match crate::clip::set_text(&v.join("\n")) {
                Err(e) => trf!("NO SE PUDO COPIAR: {}", e),
                Ok(()) if n > 1 => trf!("{} URL/RUTAS COPIADAS", n),
                Ok(()) if kinamp_core::is_url(std::path::Path::new(&v[0])) => tr("URL COPIADA").into(),
                Ok(()) => tr("RUTA COPIADA").into(),
            },
        };
        self.st.msg(msg);
        self.mark(Kind::Main);
    }

    /// Teclas propias de la playlist; `true` si se consumió.
    pub(super) fn pl_key(&mut self, key: &Key) -> bool {
        let ctrl = self.mods.control_key();
        let n = self.st.pl.lock().unwrap().items.len();
        if n == 0 {
            return false;
        }
        let cur = self.st.anchor.unwrap_or(0).min(n - 1);
        let go = |app: &mut App, i: usize| {
            {
                let mut p = app.st.pl.lock().unwrap();
                for (k, e) in p.items.iter_mut().enumerate() {
                    e.selected = k == i;
                }
            }
            app.st.anchor = Some(i);
            app.ensure_visible(i);
        };
        match key {
            Key::Named(NamedKey::ArrowUp) => go(self, cur.saturating_sub(1)),
            Key::Named(NamedKey::ArrowDown) => go(self, (cur + 1).min(n - 1)),
            Key::Named(NamedKey::PageUp) => go(self, cur.saturating_sub(self.pl_rows())),
            Key::Named(NamedKey::PageDown) => go(self, (cur + self.pl_rows()).min(n - 1)),
            Key::Named(NamedKey::Home) => go(self, 0),
            Key::Named(NamedKey::End) => go(self, n - 1),
            Key::Named(NamedKey::Enter) => self.st.play_index(cur),
            Key::Named(NamedKey::Delete) => self.act(Action::PlRemoveSel),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => self.act(Action::PlSelAll),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("c") => self.act(Action::PlCopy),
            _ => return false,
        }
        self.st.pl_changed = true;
        true
    }
}

fn p_sel(sel: &[usize], i: usize) -> bool {
    sel.binary_search(&i).is_ok()
}
