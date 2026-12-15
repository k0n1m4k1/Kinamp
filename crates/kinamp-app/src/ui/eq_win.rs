//! Ventana del EQ (275×116). Los 10 sliders clásicos controlan la ganancia de las
//! bandas 1–10 del EQ paramétrico (FIR) con resolución de 0,1 dB; la gráfica muestra
//! la respuesta real de todas las bandas. Clic derecho en un slider → editor paramétrico.

use kinamp_dsp::eq::CLASSIC_10;
use kinamp_dsp::{Band, EqParams};
use kinamp_skin::classic::{self, R, Sheet, eq_layout as L};

use super::state::EQ_SLIDER_DB;
use super::{Action, App, Ctl, Kind};
use crate::gfx::{Canvas, Rect};
use crate::i18n::tr;

fn inr(r: R, x: f32, y: f32) -> bool {
    x >= r.0 as f32 && x < (r.0 + r.2) as f32 && y >= r.1 as f32 && y < (r.1 + r.3) as f32
}

fn slider_x(i: u8) -> i32 {
    if i == 0 { L::PREAMP_X } else { L::BAND_X0 + L::BAND_DX * (i as i32 - 1) }
}

pub fn hit(x: f32, y: f32) -> Ctl {
    for (r, c) in [((254, 3, 9, 9), Ctl::Shade), (L::CLOSE, Ctl::EqClose), (L::ON, Ctl::EqOn), (L::AUTO, Ctl::EqAuto), (L::PRESETS, Ctl::EqPresets), (L::GRAPH, Ctl::EqGraph)] {
        if inr(r, x, y) {
            return c;
        }
    }
    for i in 0..11u8 {
        if inr((slider_x(i), L::SLIDER_Y, L::SLIDER_W, L::SLIDER_H), x, y) {
            return Ctl::EqSlider(i);
        }
    }
    // Rótulos de la escala entre el preamp y la primera banda.
    for (y0, v) in [(34, 1i8), (60, 0), (89, -1)] {
        if inr((38, y0, 38, 14), x, y) {
            return Ctl::EqScale(v);
        }
    }
    Ctl::Move
}

/// dB del cursor en un slider: thumb de 11 unidades en un recorrido de 63−11 = 52.
fn slider_db(y: f32) -> f64 {
    let t = ((y - L::SLIDER_Y as f32 - 5.5) / 52.0).clamp(0.0, 1.0) as f64;
    ((EQ_SLIDER_DB - t * 2.0 * EQ_SLIDER_DB) * 10.0).round() / 10.0
}

fn freq_label(f: f64) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if (k - k.round()).abs() < 0.05 { format!("{}K", k.round()) } else { format!("{k:.1}K") }
    } else {
        format!("{}", f.round())
    }
}

impl App {
    pub(super) fn draw_eq(&mut self, cv: &mut Canvas) {
        let rt = &self.rt;
        let st = &self.st;
        let z = rt.z;
        let eq = &st.cfg.eq;
        cv.clear(0xFF000000);
        rt.draw(cv, "EQ_WINDOW_BACKGROUND", 0, 0);
        rt.draw(cv, if self.any_focused() { "EQ_TITLE_BAR_SELECTED" } else { "EQ_TITLE_BAR" }, 0, 0);
        let a = self.fade(Kind::Eq, Ctl::EqClose);
        if a > 0 {
            rt.draw_a(cv, "EQ_CLOSE_BUTTON_ACTIVE", L::CLOSE.0, L::CLOSE.1, a);
        }
        for (c, base, r, on) in [(Ctl::EqOn, "EQ_ON_BUTTON", L::ON, eq.enabled), (Ctl::EqAuto, "EQ_AUTO_BUTTON", L::AUTO, st.cfg.eq_auto)] {
            let s = if on { "_SELECTED" } else { "" };
            rt.draw(cv, &format!("{base}{s}"), r.0, r.1);
            let a = self.fade(Kind::Eq, c);
            if a > 0 {
                rt.draw_a(cv, &format!("{base}{s}_DEPRESSED"), r.0, r.1, a);
            }
        }
        rt.draw(cv, "EQ_PRESETS_BUTTON", L::PRESETS.0, L::PRESETS.1);
        let a = self.fade(Kind::Eq, Ctl::EqPresets);
        if a > 0 {
            rt.draw_a(cv, "EQ_PRESETS_BUTTON_SELECTED", L::PRESETS.0, L::PRESETS.1, a);
        }

        // Gráfica: fondo, línea de preamp y respuesta real |H(f)| (sin preamp) a resolución física.
        rt.draw(cv, "EQ_GRAPH_BACKGROUND", L::GRAPH.0, L::GRAPH.1);
        let gy = |db: f64| (9.0 - db / EQ_SLIDER_DB * 9.0).clamp(0.0, 18.0) as f32;
        let py = gy(st.eq_sl[0].v as f64).round() as i32;
        rt.draw(cv, "EQ_PREAMP_LINE", L::GRAPH.0, L::GRAPH.1 + py);
        let area = Rect::new(L::GRAPH.0, L::GRAPH.1, L::GRAPH.2, L::GRAPH.3).scale(z);
        cv.set_clip(Some(area));
        // Curva con los valores animados de los sliders (bandas 1–10) y el resto tal cual.
        let mut shown = eq.clone();
        for (i, b) in shown.bands.iter_mut().take(10).enumerate() {
            b.gain_db = st.eq_sl[i + 1].v as f64;
        }
        let n = area.w.max(2);
        let mut pts = Vec::with_capacity(n as usize);
        for i in 0..n {
            let f = 20.0 * 1000f64.powf(i as f64 / (n - 1) as f64);
            let db: f64 = shown.bands.iter().map(|b| 20.0 * b.magnitude(f).max(1e-9).log10()).sum();
            pts.push((area.x as f32 + i as f32 + 0.5, area.y as f32 + (gy(db) + 0.5) * z));
        }
        let thick = (z * 0.8).round().max(1.0) as i32;
        let alpha = if eq.enabled { 255 } else { 110 };
        for w in pts.windows(2) {
            let row = ((w[0].1 - area.y as f32) / z) as i32;
            let c = rt.sprite_px("EQ_GRAPH_LINE_COLORS", 0, row.clamp(0, 18));
            let c = (c & 0x00FF_FFFF) | ((alpha as u32) << 24);
            for k in 0..thick {
                let o = k as f32 - (thick - 1) as f32 / 2.0;
                cv.line(w[0].0, w[0].1 + o, w[1].0, w[1].1 + o, c);
            }
        }
        cv.set_clip(None);

        // Sliders.
        let (bx, by) = classic::sprite("EQ_SLIDER_BACKGROUND").map(|s| (s.2 as i32, s.3 as i32)).unwrap_or((13, 164));
        for i in 0..11u8 {
            let active = i == 0 || eq.bands.get(i as usize - 1).is_some_and(|b| b.kind.has_gain() && b.enabled);
            let db = st.eq_sl[i as usize].v as f64;
            let v = ((db + EQ_SLIDER_DB) / (2.0 * EQ_SLIDER_DB) * 100.0).clamp(0.0, 100.0);
            let (fx, fy) = classic::eq_frame(v);
            let x = slider_x(i);
            rt.draw_region(cv, Sheet::Eqmain, Rect::new(bx + fx as i32, by + fy as i32, 14, 63), x, L::SLIDER_Y, 255);
            let ty = rt.px(L::SLIDER_Y) + ((1.0 - v as f32 / 100.0) * 52.0 * z).round() as i32;
            let n = if self.pressed(Kind::Eq, Ctl::EqSlider(i)) { "EQ_SLIDER_THUMB_SELECTED" } else { "EQ_SLIDER_THUMB" };
            rt.draw_px(cv, n, rt.px(x + 1), ty, if active { 255 } else { 90 });
        }
    }

    fn band_msg(&mut self, i: u8) {
        let st = &mut self.st;
        let s = if i == 0 {
            format!("PREAMP: {:+.1} DB", st.cfg.eq.preamp_db)
        } else if let Some(b) = st.cfg.eq.bands.get(i as usize - 1) {
            format!("{} HZ {}: {:+.1} DB  Q {:.2}", freq_label(b.freq), b.kind.label().to_uppercase(), b.gain_db, b.q)
        } else {
            tr("BANDA VACÍA").into()
        };
        st.msg(s);
    }

    /// Fija la ganancia de un slider (0 = preamp). Crea bandas hasta i si faltan.
    fn set_slider(&mut self, i: u8, db: f64) {
        let mut eq: EqParams = self.st.cfg.eq.clone();
        if i == 0 {
            eq.preamp_db = db;
            if self.st.cfg.eq_auto {
                self.st.cfg.eq_auto = false;
                self.st.msg(tr("PREAMP MANUAL"));
            }
        } else {
            let k = i as usize - 1;
            while eq.bands.len() <= k {
                let f = CLASSIC_10[eq.bands.len().min(9)];
                eq.bands.push(Band::peak(f, 0.0, std::f64::consts::SQRT_2));
            }
            eq.bands[k].gain_db = db;
        }
        self.st.set_eq(eq);
        self.band_msg(i);
        self.mark(Kind::Band);
    }

    pub(super) fn eq_press(&mut self, ctl: Ctl, _x: f32, y: f32, dbl: bool) {
        if let Ctl::EqSlider(i) = ctl {
            let prev = self.st.eq_sl[i as usize].v;
            let db = if dbl { 0.0 } else { slider_db(y) };
            self.set_slider(i, db);
            // Animación del salto al punto pulsado.
            self.st.eq_sl[i as usize].v = prev;
            self.st.eq_sl[i as usize].t = db as f32;
            if i > 0 {
                self.band_sel = i as usize - 1;
            }
        }
    }

    pub(super) fn eq_drag(&mut self, ctl: Ctl, _x: f32, y: f32) {
        if let Ctl::EqSlider(i) = ctl {
            let db = slider_db(y);
            self.set_slider(i, db);
        }
    }

    pub(super) fn eq_release(&mut self, ctl: Ctl, inside: bool) {
        if let Ctl::EqSlider(_) = ctl {
            self.st.flush_eq(true);
            return;
        }
        if !inside {
            return;
        }
        match ctl {
            Ctl::EqClose => self.act(Action::ToggleEq),
            Ctl::Shade => self.toggle_shade(Kind::Eq),
            Ctl::EqOn => self.act(Action::EqOn),
            Ctl::EqAuto => self.act(Action::EqAuto),
            Ctl::EqPresets => self.eq_presets_menu(),
            Ctl::EqScale(v) => {
                let db = v as f64 * EQ_SLIDER_DB;
                let prev: Vec<f32> = self.st.eq_sl.iter().map(|s| s.v).collect();
                for i in 1..=10u8 {
                    self.set_slider(i, db);
                }
                // Animación del salto, como al pulsar un slider.
                for i in 1..=10usize {
                    self.st.eq_sl[i].v = prev[i];
                    self.st.eq_sl[i].t = db as f32;
                }
                self.st.flush_eq(true);
            }
            Ctl::EqGraph => self.act(Action::BandEditor(self.band_sel)),
            _ => {}
        }
    }

    pub(super) fn eq_wheel(&mut self, x: f32, y: f32, d: f32) {
        if let Ctl::EqSlider(i) = hit(x, y) {
            let cur = if i == 0 { self.st.cfg.eq.preamp_db } else { self.st.cfg.eq.bands.get(i as usize - 1).map(|b| b.gain_db).unwrap_or(0.0) };
            let step = if self.mods.shift_key() { 0.1 } else { 0.5 };
            let db = ((cur + d.signum() as f64 * step) * 10.0).round() / 10.0;
            self.set_slider(i, db.clamp(-EQ_SLIDER_DB, EQ_SLIDER_DB));
            self.st.flush_eq(false);
        }
    }
}
