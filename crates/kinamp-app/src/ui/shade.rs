//! Modo compacto ("windowshade", 14 unidades de alto) de principal, EQ y playlist.
//!
//! Coordenadas de sprites y controles tomadas de Webamp (`skinSprites.ts`,
//! `main-window.css`, `equalizer-window.css`, `playlist-window.css`, rama master,
//! consultadas el 04-12-2026). Mini visualizador 38×5 en (79,5): convención de
//! Winamp 2, el CSS solo fija la posición.

use kinamp_engine::PlayState;

use super::main_win::fmt_time;
use super::{App, Ctl, Kind};
use crate::gfx::{Canvas, Rect};
use crate::trf;

pub const SHADE_H: i32 = 14;

type R = (i32, i32, i32, i32);
fn inr(r: R, x: f32, y: f32) -> bool {
    x >= r.0 as f32 && x < (r.0 + r.2) as f32 && y >= r.1 as f32 && y < (r.1 + r.3) as f32
}

const M_OPTIONS: R = (6, 3, 9, 9);
const M_MIN: R = (244, 3, 9, 9);
const M_SHADE: R = (254, 3, 9, 9);
const M_CLOSE: R = (264, 3, 9, 9);
const M_VIS: R = (79, 5, 38, 5);
const M_TIME: R = (127, 4, 25, 6);
const M_POS: R = (226, 4, 17, 7);
const M_TRANSPORT: [(R, Ctl); 6] = [
    ((169, 2, 7, 10), Ctl::Prev),
    ((176, 2, 10, 10), Ctl::Play),
    ((186, 2, 9, 10), Ctl::Pause),
    ((195, 2, 9, 10), Ctl::Stop),
    ((204, 2, 10, 10), Ctl::Next),
    ((215, 2, 10, 10), Ctl::Eject),
];
const E_VOL: R = (61, 4, 97, 7);
const E_BAL: R = (164, 4, 43, 7);

impl App {
    pub(super) fn shaded(&self, k: Kind) -> bool {
        matches!(k, Kind::Main | Kind::Eq | Kind::Pl) && self.st.cfg.shade.get(k as usize).copied().unwrap_or(false)
    }

    /// Tamaño lógico normal (sin compactar) de las ventanas del skin.
    pub(super) fn full_size(&self, k: Kind) -> (i32, i32) {
        match k {
            Kind::Pl => {
                let [pw, ph] = self.st.cfg.pl_size;
                (275 + ((pw.max(275) - 275) / 25) * 25, 116 + ((ph.max(116) - 116) / 29) * 29)
            }
            _ => (275, 116),
        }
    }

    pub(super) fn skin_size(&self, k: Kind) -> (i32, i32) {
        let (w, h) = self.full_size(k);
        (w, if self.shaded(k) { SHADE_H } else { h })
    }

    /// Alterna el modo compacto; las ventanas acopladas debajo suben o bajan con ella.
    pub(super) fn toggle_shade(&mut self, k: Kind) {
        let Some(old) = self.win(k).map(|w| (w.pos, w.phys())) else { return };
        let i = k as usize;
        self.st.cfg.shade[i] = !self.st.cfg.shade[i];
        self.st.dirty_cfg = true;
        let (lw, lh) = self.skin_size(k);
        self.resize_win(k, lw, lh);
        let Some(new_h) = self.win(k).map(|w| w.phys().1) else { return };
        let dh = new_h - old.1.1;
        // Cadena hacia abajo: ventanas cuyo borde superior toca el inferior de una ya movida.
        let mut edges = vec![(old.0.0, old.0.1 + old.1.1, old.1.0)];
        let mut moved = vec![k];
        while let Some((x, bottom, w)) = edges.pop() {
            for o in [Kind::Main, Kind::Eq, Kind::Pl] {
                if moved.contains(&o) {
                    continue;
                }
                let Some((pos, (ow, oh))) = self.win(o).filter(|w| w.shown).map(|w| (w.pos, w.phys())) else { continue };
                if (pos.1 - bottom).abs() <= 2 && pos.0 < x + w && x < pos.0 + ow {
                    moved.push(o);
                    edges.push((pos.0, pos.1 + oh, ow));
                    let np = (pos.0, pos.1 + dh);
                    if let Some(win) = self.win_mut(o) {
                        win.pos = np;
                        win.window.set_outer_position(winit::dpi::PhysicalPosition::new(np.0, np.1));
                    }
                }
            }
        }
        self.mark(k);
    }

    pub(super) fn shade_hit(&self, k: Kind, x: f32, y: f32) -> Ctl {
        match k {
            Kind::Main => {
                for (r, c) in [(M_OPTIONS, Ctl::Options), (M_MIN, Ctl::Minimize), (M_SHADE, Ctl::Shade), (M_CLOSE, Ctl::Close)] {
                    if inr(r, x, y) {
                        return c;
                    }
                }
                for (r, c) in M_TRANSPORT {
                    if inr(r, x, y) {
                        return c;
                    }
                }
                if inr(M_POS, x, y) {
                    return Ctl::ShadePos;
                }
                if inr(M_VIS, x, y) {
                    return Ctl::Vis;
                }
                if inr(M_TIME, x, y) {
                    return Ctl::Time;
                }
                Ctl::Move
            }
            Kind::Eq => {
                if inr(M_SHADE, x, y) {
                    return Ctl::Shade;
                }
                if inr(M_CLOSE, x, y) {
                    return Ctl::EqClose;
                }
                if inr(E_VOL, x, y) {
                    return Ctl::ShadeVol;
                }
                if inr(E_BAL, x, y) {
                    return Ctl::ShadeBal;
                }
                Ctl::Move
            }
            _ => {
                let w = self.win(Kind::Pl).map(|w| w.lw).unwrap_or(275);
                if inr((w - 11, 3, 9, 9), x, y) {
                    return Ctl::PlClose;
                }
                if inr((w - 21, 3, 9, 9), x, y) {
                    return Ctl::PlShade;
                }
                Ctl::Move
            }
        }
    }

    pub(super) fn draw_shade(&mut self, k: Kind, cv: &mut Canvas) {
        cv.clear(0xFF000000);
        let on = self.any_focused();
        match k {
            Kind::Main => self.draw_main_shade(cv, on),
            Kind::Eq => self.draw_eq_shade(cv, on),
            _ => self.draw_pl_shade(cv, on),
        }
    }

    fn draw_main_shade(&mut self, cv: &mut Canvas, on: bool) {
        let rt = &self.rt;
        let st = &self.st;
        rt.draw(cv, if on { "MAIN_SHADE_BACKGROUND_SELECTED" } else { "MAIN_SHADE_BACKGROUND" }, 0, 0);
        let a = self.fade(Kind::Main, Ctl::Shade);
        rt.draw(cv, "MAIN_SHADE_BUTTON_SELECTED", M_SHADE.0, M_SHADE.1);
        if a > 0 {
            rt.draw_a(cv, "MAIN_SHADE_BUTTON_SELECTED_DEPRESSED", M_SHADE.0, M_SHADE.1, a);
        }
        for (c, n, r) in [
            (Ctl::Options, "MAIN_OPTIONS_BUTTON_DEPRESSED", M_OPTIONS),
            (Ctl::Minimize, "MAIN_MINIMIZE_BUTTON_DEPRESSED", M_MIN),
            (Ctl::Close, "MAIN_CLOSE_BUTTON_DEPRESSED", M_CLOSE),
        ] {
            let a = self.fade(Kind::Main, c);
            if a > 0 {
                rt.draw_a(cv, n, r.0, r.1, a);
            }
        }
        let state = st.status.state;
        // Mini visualizador: 19 barras de 2 unidades × 5 de alto.
        if st.cfg.vis_mode == 0 && state == PlayState::Playing {
            let z = rt.z;
            let area = Rect::new(M_VIS.0, M_VIS.1, M_VIS.2, M_VIS.3).scale(z);
            let vc = &rt.viscolor;
            for (i, &b) in st.bars.iter().enumerate() {
                let h = (b / 16.0 * area.h as f32).round() as i32;
                if h <= 0 {
                    continue;
                }
                let x0 = area.x + (i as f32 * 2.0 * z).round() as i32;
                let w = (z * 1.0).round().max(1.0) as i32;
                let lvl = ((16.0 - b).clamp(0.0, 15.0)) as usize;
                cv.fill(Rect::new(x0, area.y + area.h - h, w, h), vc[2 + lvl]);
            }
        }
        // Tiempo con la fuente de texto del skin.
        let blink_off = state == PlayState::Paused && (self.started.elapsed().as_millis() / 500) % 2 == 1;
        if state != PlayState::Stopped && !blink_off {
            let dur = st.duration();
            let rem = st.cfg.time_remaining && dur.is_some();
            let t = if rem { dur.unwrap() - st.status.position } else { st.status.position }.max(0.0) as u64;
            let (m, s) = ((t / 60) % 100, t % 60);
            let txt = if rem { format!("-{m:>1}:{s:02}") } else { format!("{m:>2}:{s:02}") };
            let txt = if txt.len() > 5 { format!("{m:02}:{s:02}") } else { txt };
            rt.text(cv, &txt, M_TIME.0, M_TIME.1, M_TIME.2, 0);
        }
        // Posición: fondo 17×7 y thumb 3×7 (variantes en los extremos).
        if let Some(d) = st.duration().filter(|_| state != PlayState::Stopped) {
            rt.draw(cv, "MAIN_SHADE_POSITION_BACKGROUND", M_POS.0, M_POS.1);
            let t = if self.pressed(Kind::Main, Ctl::ShadePos) { self.press_vals().3 } else { st.pos_disp.v as f64 };
            let fr = (t / d).clamp(0.0, 1.0) as f32;
            let off = (fr * 14.0).round() as i32;
            let n = match off {
                0 => "MAIN_SHADE_POSITION_THUMB_LEFT",
                14 => "MAIN_SHADE_POSITION_THUMB_RIGHT",
                _ => "MAIN_SHADE_POSITION_THUMB",
            };
            rt.draw(cv, n, M_POS.0 + off, M_POS.1);
        }
    }

    fn draw_eq_shade(&mut self, cv: &mut Canvas, on: bool) {
        let rt = &self.rt;
        rt.draw(cv, if on { "EQ_SHADE_BACKGROUND_SELECTED" } else { "EQ_SHADE_BACKGROUND" }, 0, 0);
        for (c, n, r) in [(Ctl::Shade, "EQ_MAXIMIZE_BUTTON_ACTIVE", M_SHADE), (Ctl::EqClose, "EQ_SHADE_CLOSE_BUTTON_ACTIVE", M_CLOSE)] {
            let a = self.fade(Kind::Eq, c);
            if a > 0 {
                rt.draw_a(cv, n, r.0, r.1, a);
            }
        }
        // Thumb: izquierda/centro/derecha según el tercio del recorrido (como Winamp).
        let part = |f: f32| if f < 1.0 / 3.0 { "LEFT" } else if f < 2.0 / 3.0 { "CENTER" } else { "RIGHT" };
        let v = self.st.vol.v.clamp(0.0, 1.0);
        rt.draw(cv, &format!("EQ_SHADE_VOLUME_SLIDER_{}", part(v)), E_VOL.0 + (v * (E_VOL.2 - 3) as f32).round() as i32, E_VOL.1);
        let b = ((self.st.bal.v + 1.0) / 2.0).clamp(0.0, 1.0);
        let bp = if (b - 0.5).abs() < 0.04 { "CENTER" } else { part(b) };
        rt.draw(cv, &format!("EQ_SHADE_BALANCE_SLIDER_{bp}"), E_BAL.0 + (b * (E_BAL.2 - 3) as f32).round() as i32, E_BAL.1);
    }

    fn draw_pl_shade(&mut self, cv: &mut Canvas, on: bool) {
        let w = self.win(Kind::Pl).map(|w| w.lw).unwrap_or(275);
        let rt = &self.rt;
        rt.draw(cv, "PLAYLIST_SHADE_BACKGROUND_LEFT", 0, 0);
        let mut x = 25;
        while x < w - 50 {
            rt.draw(cv, "PLAYLIST_SHADE_BACKGROUND", x, 0);
            x += 25;
        }
        rt.draw(cv, if on { "PLAYLIST_SHADE_BACKGROUND_RIGHT_SELECTED" } else { "PLAYLIST_SHADE_BACKGROUND_RIGHT" }, w - 50, 0);
        for (c, n, dx) in [(Ctl::PlClose, "PLAYLIST_CLOSE_SELECTED", 11), (Ctl::PlShade, "PLAYLIST_EXPAND_SELECTED", 21)] {
            let a = self.fade(Kind::Pl, c);
            if a > 0 {
                rt.draw_a(cv, n, w - dx, 3, a);
            }
        }
        let (title, dur) = {
            let p = self.st.pl.lock().unwrap();
            match p.current.and_then(|i| p.items.get(i).map(|e| (i, e))) {
                Some((i, e)) => (format!("{}. {}", i + 1, e.title), e.duration),
                None => ("KINAMP".into(), None),
            }
        };
        let tstr = dur.map(fmt_time).unwrap_or_default();
        let tw = tstr.chars().count() as i32 * 5;
        let tx = w - 30 - tw;
        rt.text(cv, &title.to_uppercase(), 5, 4, (tx - 3 - 5).max(0), 0);
        rt.text(cv, &tstr, tx, 4, tw, 0);
    }

    pub(super) fn shade_press(&mut self, ctl: Ctl, x: f32) -> bool {
        self.shade_drag(ctl, x)
    }

    pub(super) fn shade_drag(&mut self, ctl: Ctl, x: f32) -> bool {
        match ctl {
            Ctl::ShadePos => {
                if let Some(d) = self.st.duration() {
                    let t = ((x - M_POS.0 as f32 - 1.5) / 14.0).clamp(0.0, 1.0) as f64 * d;
                    self.set_press_vals(d, t);
                    self.st.msg(trf!("IR A: {}/{}", fmt_time(t), fmt_time(d)));
                }
            }
            Ctl::ShadeVol => {
                let v = ((x - E_VOL.0 as f32 - 1.5) / (E_VOL.2 - 3) as f32).clamp(0.0, 1.0) as f64;
                let b = self.st.cfg.balance;
                self.st.set_volume(v, b);
                self.st.vol.snap(v as f32);
                self.st.msg(trf!("VOLUMEN: {}%", (v * 100.0).round()));
            }
            Ctl::ShadeBal => {
                let mut b = ((x - E_BAL.0 as f32 - 1.5) / (E_BAL.2 - 3) as f32 * 2.0 - 1.0).clamp(-1.0, 1.0) as f64;
                if b.abs() < 0.08 {
                    b = 0.0;
                }
                let v = self.st.cfg.volume;
                self.st.set_volume(v, b);
                self.st.bal.snap(b as f32);
            }
            _ => return false,
        }
        self.mark(Kind::Main);
        self.mark(Kind::Eq);
        true
    }

    pub(super) fn shade_release(&mut self, ctl: Ctl) -> bool {
        if ctl != Ctl::ShadePos {
            return matches!(ctl, Ctl::ShadeVol | Ctl::ShadeBal);
        }
        let (_, _, d, t) = self.press_vals_last;
        if d > 0.0 {
            self.st.seek(t);
        }
        self.st.msg = None;
        true
    }
}
