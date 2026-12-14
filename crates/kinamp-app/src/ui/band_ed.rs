//! Editor paramétrico gráfico del EQ, independiente del skin y a escala 1× del
//! sistema (como menús y Preferencias). Gráfica: respuesta |H(f)| de todas las bandas
//! sobre rejilla log-frecuencia × dB, nodos arrastrables por banda y espectro en vivo.
//! Panel inferior: valores numéricos de la banda seleccionada y parámetros globales.
//!
//! Gráfica: arrastrar nodo = frecuencia/ganancia (Mayús ×0,1); rueda = Q;
//! doble clic en hueco = banda nueva; doble clic en nodo = 0 dB; clic derecho = borrar.

use kinamp_dsp::eq::{CLASSIC_10, FIR_LENGTHS};
use kinamp_dsp::{Band, BandType, Phase};

use super::prefs::{Hit, Pal, pal};
use super::{App, Ctl, Kind};
use crate::gfx::{Canvas, Color, Rect, lerp_color, with_alpha};
use crate::i18n::tr;
use crate::trf;

/// Tamaño mínimo (y por defecto) en unidades; la ventana se agranda desde la esquina.
pub const SIZE: (i32, i32) = (740, 414);
/// Alto fijo del panel de controles bajo la gráfica, incluidas las etiquetas del eje.
const PANEL_H: i32 = 184;
/// Esquina de redimensionado (unidades).
const GRIP: i32 = 12;

/// Tamaño actual de la ventana (unidades), para la geometría de la gráfica.
static DIMS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(((SIZE.0 as u64) << 32) | SIZE.1 as u64);

fn set_dims(w: i32, h: i32) {
    DIMS.store(((w as u64) << 32) | (h as u32) as u64, std::sync::atomic::Ordering::Relaxed);
}

/// Área de la gráfica (unidades = px lógicos del sistema): crece con la ventana.
fn g() -> Rect {
    let d = DIMS.load(std::sync::atomic::Ordering::Relaxed);
    let (w, h) = ((d >> 32) as i32, (d & 0xFFFF_FFFF) as i32);
    Rect::new(46, 40, w - 60, h - PANEL_H)
}
/// Rango vertical mostrado: ±18 dB.
const DBR: f64 = 18.0;
const F_LO: f64 = 20.0;
const DECADES: f64 = 3.0; // 20 Hz … 20 kHz
const GRAPH: u8 = 250;
const NODE_R: f32 = 7.0;
pub const SPEC_BANDS: usize = 96;

const COLORS: [Color; 10] =
    [0xFFE8C85A, 0xFFF08A3C, 0xFFF05A6C, 0xFFD45AE8, 0xFF8A6CF0, 0xFF3B8FE8, 0xFF3CC8E8, 0xFF2FD08A, 0xFF8AD83C, 0xFFC8D83C];

/// Luminancia aproximada (0…1) de un color ARGB.
fn luma(c: Color) -> f32 {
    let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

/// Acento legible sobre el fondo de la gráfica: el del skin si contrasta; si no (p. ej. el
/// verde oscuro del skin propio, pensado para paneles claros), mezclado hacia el texto.
fn graph_accent(acc: Color, bg: Color, fg: Color) -> Color {
    let mut c = acc;
    for _ in 0..4 {
        if (luma(c) - luma(bg)).abs() >= 0.38 {
            break;
        }
        c = lerp_color(c, fg, 0.35);
    }
    c
}

fn band_color(i: usize) -> Color {
    COLORS[i % COLORS.len()]
}

fn gx(f: f64) -> f32 {
    g().x as f32 + ((f / F_LO).log10() / DECADES).clamp(-0.02, 1.02) as f32 * g().w as f32
}
fn gy(db: f64) -> f32 {
    g().y as f32 + g().h as f32 / 2.0 - (db / DBR) as f32 * g().h as f32 / 2.0
}
fn fx(x: f32) -> f64 {
    F_LO * 10f64.powf(((x - g().x as f32) / g().w as f32) as f64 * DECADES)
}
fn dby(y: f32) -> f64 {
    (g().y as f32 + g().h as f32 / 2.0 - y) as f64 / (g().h as f64 / 2.0) * DBR
}

fn fmt_num(v: f64, dec: usize) -> String {
    format!("{v:.dec$}").replace('.', ",")
}

fn fmt_freq(f: f64) -> String {
    if f >= 1000.0 { format!("{} kHz", fmt_num(f / 1000.0, if f >= 10000.0 { 2 } else { 3 })) } else { format!("{} Hz", fmt_num(f, 1)) }
}

fn clamp_band(b: &mut Band) {
    b.freq = b.freq.clamp(10.0, 24000.0);
    b.gain_db = (b.gain_db.clamp(-24.0, 24.0) * 100.0).round() / 100.0;
    b.q = b.q.clamp(0.1, 40.0);
}

impl App {
    pub(super) fn open_band_editor(&mut self, i: usize) {
        let n = self.st.cfg.eq.bands.len();
        self.band_sel = i.min(n.saturating_sub(1));
        if let Some(w) = self.win(Kind::Band) {
            w.window.focus_window();
            self.mark(Kind::Band);
        } else {
            self.band_pending = true;
        }
    }

    fn edit_band(&mut self, i: usize, f: impl FnOnce(&mut Band)) {
        let mut eq = self.st.cfg.eq.clone();
        if let Some(b) = eq.bands.get_mut(i) {
            f(b);
            clamp_band(b);
        }
        self.st.set_eq(eq);
        self.mark(Kind::Eq);
        self.mark(Kind::Band);
    }

    fn set_structure(&mut self, phase: Option<Phase>, taps_step: i32) {
        let mut eq = self.st.cfg.eq.clone();
        if let Some(p) = phase {
            eq.phase = p;
        }
        if taps_step != 0 {
            let i = FIR_LENGTHS.iter().position(|&t| t == eq.taps).unwrap_or(3) as i32;
            eq.taps = FIR_LENGTHS[(i + taps_step).clamp(0, FIR_LENGTHS.len() as i32 - 1) as usize];
        }
        self.st.set_eq(eq);
        self.st.flush_eq(true);
        self.mark(Kind::Band);
    }

    fn add_band(&mut self, f: f64, g: f64) {
        let mut eq = self.st.cfg.eq.clone();
        let mut b = Band::peak(f, g, std::f64::consts::SQRT_2);
        clamp_band(&mut b);
        eq.bands.push(b);
        self.band_sel = eq.bands.len() - 1;
        self.st.set_eq(eq);
        self.st.flush_eq(true);
        self.mark(Kind::Eq);
    }

    fn del_band(&mut self, i: usize) {
        let mut eq = self.st.cfg.eq.clone();
        if eq.bands.len() > 1 && i < eq.bands.len() {
            eq.bands.remove(i);
            self.band_sel = self.band_sel.min(eq.bands.len() - 1);
            self.st.set_eq(eq);
            self.st.flush_eq(true);
            self.mark(Kind::Eq);
        }
        self.mark(Kind::Band);
    }

    fn node_pos(b: &Band) -> (f32, f32) {
        let db = if b.kind.has_gain() { b.gain_db } else { 0.0 };
        (gx(b.freq), gy(db).clamp(g().y as f32, (g().y + g().h) as f32))
    }

    /// Hit-test: nodos (dentro de la gráfica) > controles > gráfica > barra de título.
    pub(super) fn band_hit(&self, x: f32, y: f32) -> Ctl {
        if self.win(Kind::Band).is_some_and(|w| x >= (w.lw - GRIP) as f32 && y >= (w.lh - GRIP) as f32) {
            return Ctl::BandResize;
        }
        let mut best: Option<(f32, usize)> = None;
        for (i, b) in self.st.cfg.eq.bands.iter().enumerate() {
            let (nx, ny) = Self::node_pos(b);
            let d = ((nx - x).powi(2) + (ny - y).powi(2)).sqrt();
            if d <= NODE_R + 4.0 && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, i));
            }
        }
        if let Some((_, i)) = best {
            return Ctl::Band(i.min(GRAPH as usize - 1) as u8);
        }
        match self.ui_hit(Kind::Band, x, y) {
            Ctl::Ui(i) => Ctl::Ui(i),
            _ if g().contains(x as i32, y as i32) => Ctl::Band(GRAPH),
            other => other,
        }
    }

    fn field_value(&self, f: u8) -> f64 {
        let eq = &self.st.cfg.eq;
        let b = eq.bands.get(self.band_sel);
        match f {
            0 => b.map(|b| b.freq).unwrap_or(1000.0),
            1 => b.map(|b| b.gain_db).unwrap_or(0.0),
            2 => b.map(|b| b.q).unwrap_or(1.0),
            _ => eq.preamp_db,
        }
    }

    fn set_field(&mut self, f: u8, v: f64) {
        let i = self.band_sel;
        match f {
            0 => self.edit_band(i, |b| b.freq = v),
            1 => self.edit_band(i, |b| b.gain_db = v),
            2 => self.edit_band(i, |b| b.q = v),
            _ => {
                let mut eq = self.st.cfg.eq.clone();
                eq.preamp_db = (v.clamp(-24.0, 24.0) * 10.0).round() / 10.0;
                self.st.cfg.eq_auto = false;
                self.st.set_eq(eq);
                self.mark(Kind::Eq);
                self.mark(Kind::Band);
            }
        }
    }

    pub(super) fn band_press(&mut self, ctl: Ctl, x: f32, y: f32, dbl: bool) {
        match ctl {
            Ctl::BandResize => {
                if let Some(w) = self.win(Kind::Band) {
                    let (lw, lh) = (w.lw as f32, w.lh as f32);
                    self.set_press_vals((lw - x) as f64, (lh - y) as f64);
                }
            }
            Ctl::Band(GRAPH) => {
                if dbl {
                    self.add_band(fx(x), dby(y));
                    let b = self.st.cfg.eq.bands[self.band_sel];
                    self.node_drag = Some((self.band_sel, x, y, b.freq, b.gain_db));
                }
            }
            Ctl::Band(i) => {
                let i = i as usize;
                self.band_sel = i;
                if dbl {
                    self.edit_band(i, |b| b.gain_db = 0.0);
                    self.st.flush_eq(true);
                } else if let Some(b) = self.st.cfg.eq.bands.get(i) {
                    self.node_drag = Some((i, x, y, b.freq, b.gain_db));
                }
            }
            Ctl::Ui(j) => {
                if let Some((_, _, Hit::BField(f))) = self.prefs.hits.get(j as usize).cloned() {
                    if dbl {
                        let sel = self.band_sel;
                        let v = match f {
                            0 => CLASSIC_10.get(sel).copied().unwrap_or(1000.0),
                            2 => std::f64::consts::SQRT_2,
                            _ => 0.0,
                        };
                        self.set_field(f, v);
                        self.st.flush_eq(true);
                    } else {
                        self.band_drag = Some((f, x, self.field_value(f)));
                    }
                }
            }
            _ => {}
        }
        self.mark(Kind::Band);
    }

    /// Tamaño guardado (unidades), no menor que el mínimo.
    pub(super) fn band_size(&self) -> (i32, i32) {
        let [w, h] = self.st.cfg.band_size;
        (w.max(SIZE.0), h.max(SIZE.1))
    }

    pub(super) fn band_drag(&mut self, ctl: Ctl, x: f32, y: f32) {
        if ctl == Ctl::BandResize {
            let (_, _, ox, oy) = self.press_vals();
            let lw = ((x + ox as f32).round() as i32).max(SIZE.0);
            let lh = ((y + oy as f32).round() as i32).max(SIZE.1);
            set_dims(lw, lh);
            self.resize_win(Kind::Band, lw, lh);
            self.st.cfg.band_size = [lw, lh];
            self.st.dirty_cfg = true;
            self.mark(Kind::Band);
            return;
        }
        let fine = if self.mods.shift_key() { 0.1 } else { 1.0 };
        if let Some((i, x0, y0, f0, g0)) = self.node_drag {
            let dx = (x - x0) as f64 / g().w as f64 * DECADES * fine;
            let dy = (y - y0) as f64 / (g().h as f64 / 2.0) * DBR * fine;
            let has_gain = self.st.cfg.eq.bands.get(i).is_some_and(|b| b.kind.has_gain());
            self.edit_band(i, |b| {
                b.freq = f0 * 10f64.powf(dx);
                if has_gain {
                    b.gain_db = ((g0 - dy) * 10.0).round() / 10.0;
                }
            });
            let b = self.st.cfg.eq.bands[i];
            self.st.msg(format!("{} · {:+.1} dB", fmt_freq(b.freq), b.gain_db));
            return;
        }
        let Some((f, x0, v0)) = self.band_drag else { return };
        let dx = (x - x0) as f64 * fine;
        let v = match f {
            0 => v0 * 2f64.powf(dx / 60.0),
            1 | 3 => v0 + dx * 0.05,
            _ => v0 * 2f64.powf(dx / 80.0),
        };
        self.set_field(f, v);
    }

    pub(super) fn band_release(&mut self) {
        if self.node_drag.take().is_some() | self.band_drag.take().is_some() {
            self.st.flush_eq(true);
        }
    }

    pub(super) fn band_right(&mut self, x: f32, y: f32) {
        if let Ctl::Band(i) = self.band_hit(x, y)
            && i != GRAPH
        {
            self.del_band(i as usize);
        }
    }

    pub(super) fn band_wheel(&mut self, x: f32, y: f32, d: f32) {
        let s = d.signum() as f64;
        let fine = self.mods.shift_key();
        match self.band_hit(x, y) {
            Ctl::Ui(j) => {
                if let Some((_, _, Hit::BField(f))) = self.prefs.hits.get(j as usize).cloned() {
                    let v = self.field_value(f);
                    let nv = match f {
                        0 => v * 2f64.powf(s / if fine { 48.0 } else { 12.0 }),
                        2 => v * 2f64.powf(s / if fine { 24.0 } else { 6.0 }),
                        _ => v + s * if fine { 0.1 } else { 0.5 },
                    };
                    self.set_field(f, nv);
                }
            }
            hit => {
                if let Ctl::Band(i) = hit
                    && i != GRAPH
                {
                    self.band_sel = i as usize;
                }
                let v = self.field_value(2);
                self.set_field(2, v * 2f64.powf(s / if fine { 24.0 } else { 6.0 }));
                let q = self.field_value(2);
                self.st.msg(format!("Q {}", fmt_num(q, 3)));
            }
        }
        self.st.flush_eq(false);
        self.mark(Kind::Band);
    }

    /// Botones del panel (llamado desde `ui_release`).
    pub(super) fn band_click(&mut self, h: &Hit) {
        let i = self.band_sel;
        match *h {
            Hit::BType(d) => self.edit_band(i, |b| {
                let k = BandType::ALL.iter().position(|&t| t == b.kind).unwrap_or(0) as i32;
                b.kind = BandType::ALL[(k + d as i32).rem_euclid(BandType::ALL.len() as i32) as usize];
            }),
            Hit::BEnabled => self.edit_band(i, |b| b.enabled = !b.enabled),
            Hit::BPhase(lin) => self.set_structure(Some(if lin { Phase::Linear } else { Phase::Minimum }), 0),
            Hit::BTaps(d) => self.set_structure(None, d as i32),
            Hit::BAdd => self.add_band(1000.0, 0.0),
            Hit::BDel => self.del_band(i),
            Hit::BEqOn => self.act(super::Action::EqOn),
            Hit::BAuto => self.act(super::Action::EqAuto),
            Hit::BPresets => self.eq_presets_menu(),
            _ => {}
        }
        self.st.flush_eq(true);
    }

    /// Espectro en vivo (llamado en cada tick con el editor abierto). `true` = redibujar.
    pub(super) fn band_tick(&mut self, dt: f32) -> bool {
        if self.win(Kind::Band).is_none() {
            return false;
        }
        if self.spec.len() != SPEC_BANDS {
            self.spec = vec![-120.0; SPEC_BANDS];
            self.spec_peak = vec![(-120.0, 0.0); SPEC_BANDS];
        }
        let cur = self.st.spectrum(SPEC_BANDS);
        let mut live = false;
        for k in 0..SPEC_BANDS {
            let t = cur.as_ref().map(|(v, _)| v[k]).unwrap_or(-120.0);
            let s = &mut self.spec[k];
            *s = if t > *s { t } else { (*s - 45.0 * dt).max(t) };
            // Pico: se sostiene 1,5 s y luego cae a 15 dB/s.
            let pk = &mut self.spec_peak[k];
            if *s >= pk.0 {
                *pk = (*s, 1.5);
            } else if pk.1 > 0.0 {
                pk.1 -= dt;
            } else {
                pk.0 = (pk.0 - 15.0 * dt).max(*s);
            }
            live |= *s > -100.0 || pk.0 > -100.0;
        }
        if let Some((_, rate)) = cur {
            self.spec_hi = rate / 2.0;
        }
        live
    }

    // ------------------------------------------------------------ dibujo

    /// Colores del editor: los de las ventanas genéricas del skin (gen/genex: el plateado del
    /// skin propio o los del skin de Winamp) o, sin ellas, los de Preferencias. Devuelve
    /// además el color del texto dentro de la gráfica (sobre el fondo de lista).
    fn band_pal(&self) -> (Pal, Color) {
        if self.gen_src.is_none() {
            let p = pal();
            let f = p.fg;
            return (p, f);
        }
        let st = self.gen_style();
        let acc = if self.st.cfg.skin.is_empty() { 0xFF137264 } else { lerp_color(st.sel_bg, st.win_fg, 0.25) };
        let p = Pal {
            bg: st.win_bg,
            panel: st.list_bg,
            fg: st.win_fg,
            dim: lerp_color(st.win_bg, st.win_fg, 0.65),
            acc,
            box_c: st.hdr_bg,
            sel: st.sel_bg,
        };
        (p, st.list_fg)
    }

    pub(super) fn draw_band(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::Band).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::Band);
        let (p, gfg) = self.band_pal();
        let (w, h) = self.win(Kind::Band).map(|w| (w.lw, w.lh)).unwrap_or_else(|| self.band_size());
        set_dims(w, h);
        cv.clear(p.bg);
        let eq = self.st.cfg.eq.clone();
        let n = eq.bands.len();
        let sel = self.band_sel.min(n.saturating_sub(1));
        let state = if eq.enabled { "ON" } else { "OFF" };
        let title = trf!("EQ paramétrico FIR · {} · {} bandas", state, n);
        if self.gen_src.is_some() {
            self.gen_frame(cv, Kind::Band, &title, z, w, h);
        } else {
            self.frame(cv, Kind::Band, &title, z, w, h);
        }

        // ---- gráfica
        let gp = g().scale(z);
        // Fondo oscuro de arriba abajo (antes degradaba hacia el color de la ventana y, con skins
        // claros, el espectro se perdía en la mitad inferior).
        cv.round_rect(gp, 4.0 * z, lerp_color(p.panel, 0xFF000000, 0.15), lerp_color(p.panel, gfg, 0.06));
        let gacc = if self.st.cfg.skin.is_empty() && self.gen_src.is_some() { 0xFF4FD8C4 } else { graph_accent(p.acc, p.panel, gfg) };
        let px1 = z.round().max(1.0) as i32;
        cv.set_clip(Some(gp));
        // Espectro en vivo: −90…0 dBFS → abajo…arriba.
        if self.spec.iter().any(|&v| v > -100.0) {
            let hi = self.spec_hi.max(1000.0) as f64;
            let ratio = (hi / F_LO).ln();
            // Relleno suave y borde superior marcado: se lee sin tapar la curva.
            let col = with_alpha(gacc, 64);
            let edge = with_alpha(gacc, 170);
            let peak = with_alpha(lerp_color(gacc, gfg, 0.5), 150);
            for px in gp.x..gp.x + gp.w {
                let f = fx(px as f32 / z);
                let k = ((f / F_LO).ln() / ratio * SPEC_BANDS as f64 - 0.5).clamp(0.0, (SPEC_BANDS - 1) as f64);
                let (k0, fr) = (k.floor() as usize, k.fract() as f32);
                let v = self.spec[k0] * (1.0 - fr) + self.spec[(k0 + 1).min(SPEC_BANDS - 1)] * fr;
                let t = ((v + 90.0) / 90.0).clamp(0.0, 1.0);
                let top = gp.y + ((1.0 - t) * gp.h as f32) as i32;
                cv.fill(Rect::new(px, top, 1, gp.y + gp.h - top), col);
                cv.fill(Rect::new(px, top, 1, px1), edge);
                if let Some(pk) = self.spec_peak.get(k0) {
                    let pv = pk.0 * (1.0 - fr) + self.spec_peak.get((k0 + 1).min(SPEC_BANDS - 1)).map_or(pk.0, |q| q.0) * fr;
                    if pv > -100.0 {
                        let pt = ((pv + 90.0) / 90.0).clamp(0.0, 1.0);
                        let py = gp.y + ((1.0 - pt) * gp.h as f32) as i32;
                        cv.fill(Rect::new(px, py, 1, px1), peak);
                    }
                }
            }
        }
        // Rejilla.
        let grid = with_alpha(gfg, 40);
        // Con la ventana agrandada, rejilla fina: 30…90 Hz por década y cada 3 dB.
        let minor = with_alpha(gfg, 16);
        if gp.w as f32 / z > 900.0 {
            for dec in [10.0, 100.0, 1000.0] {
                for m in [3.0, 4.0, 6.0, 7.0, 8.0, 9.0] {
                    let f = dec * m;
                    if f > F_LO && f < 20000.0 {
                        cv.fill(Rect::new((gx(f) * z) as i32, gp.y, px1, gp.h), minor);
                    }
                }
            }
        }
        if gp.h as f32 / z > 330.0 {
            for db in [-15, -9, -3, 3, 9, 15] {
                cv.fill(Rect::new(gp.x, (gy(db as f64) * z) as i32, gp.w, px1), minor);
            }
        }
        for f in [20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 20000.0] {
            let x = (gx(f) * z) as i32;
            cv.fill(Rect::new(x, gp.y, px1, gp.h), grid);
        }
        for db in [-18, -12, -6, 0, 6, 12, 18] {
            let y = (gy(db as f64) * z) as i32;
            cv.fill(Rect::new(gp.x, y, gp.w, px1), if db == 0 { with_alpha(gfg, 100) } else { grid });
        }
        // Preamp.
        let py = gy(eq.preamp_db) * z;
        let mut x = gp.x as f32;
        while x < (gp.x + gp.w) as f32 {
            cv.line(x, py, x + 4.0 * z, py, with_alpha(p.dim, 160));
            x += 8.0 * z;
        }
        // Curva de la banda seleccionada (relleno) y total.
        let cols = gp.w.max(2);
        let freqs: Vec<f64> = (0..cols).map(|i| fx((gp.x + i) as f32 / z)).collect();
        if let Some(b) = eq.bands.get(sel) {
            let c = with_alpha(band_color(sel), 80);
            let y0 = gy(0.0) * z;
            for (i, &f) in freqs.iter().enumerate() {
                let y = gy(20.0 * b.magnitude(f).max(1e-9).log10()) * z;
                let (a, bb) = if y < y0 { (y, y0) } else { (y0, y) };
                cv.fill(Rect::new(gp.x + i as i32, a as i32, 1, (bb - a).max(1.0) as i32), c);
            }
        }
        let total: Vec<f32> = freqs.iter().map(|&f| gy(eq.bands.iter().map(|b| 20.0 * b.magnitude(f).max(1e-9).log10()).sum()) * z).collect();
        let tc = if eq.enabled { lerp_color(gacc, gfg, 0.25) } else { lerp_color(p.dim, gfg, 0.55) };
        let thick = (2.0 * z).round().max(1.0) as i32;
        for i in 1..total.len() {
            for k in 0..thick {
                let o = k as f32 - (thick - 1) as f32 / 2.0;
                cv.line((gp.x + i as i32 - 1) as f32, total[i - 1] + o, (gp.x + i as i32) as f32, total[i] + o, tc);
            }
        }
        // Nodos.
        for (i, b) in eq.bands.iter().enumerate() {
            let (nx, ny) = Self::node_pos(b);
            let r = NODE_R * if i == sel { 1.25 } else { 1.0 };
            let rr = Rect::new(((nx - r) * z) as i32, ((ny - r) * z) as i32, (2.0 * r * z) as i32, (2.0 * r * z) as i32);
            let c = band_color(i);
            if i == sel {
                cv.round_rect(rr.shrink(-(2.0 * z) as i32), (r + 2.0) * z, gfg, gfg);
            }
            cv.round_rect(rr, r * z, c, lerp_color(c, 0xFF000000, 0.25));
            if !b.enabled {
                cv.round_rect(rr.shrink((2.0 * z) as i32), (r - 2.0) * z, p.panel, p.panel);
            }
            let num = (i + 1).to_string();
            let tw = self.text_w(&num, z, 10.0);
            self.label_sz(cv, &num, (nx as i32) - tw / 2, (ny - r - 15.0) as i32, 12, z, with_alpha(gfg, 200), 10.0);
        }
        cv.set_clip(None);
        // Etiquetas de ejes.
        for (f, l) in [(20.0, "20"), (50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10000.0, "10k"), (20000.0, "20k")] {
            let tw = self.text_w(l, z, 11.0);
            let x = (gx(f) as i32 - tw / 2).clamp(g().x, g().x + g().w - tw);
            self.label_sz(cv, l, x, g().y + g().h + 1, 16, z, p.dim, 11.0);
        }
        for db in [-18, -12, -6, 0, 6, 12, 18] {
            let l = if db > 0 { format!("+{db}") } else { db.to_string() };
            let tw = self.text_w(&l, z, 11.0);
            self.label_sz(cv, &l, g().x - 6 - tw, gy(db as f64) as i32 - 8, 16, z, p.dim, 11.0);
        }

        // ---- panel: banda seleccionada
        let y1 = h - 116;
        let Some(b) = eq.bands.get(sel).copied() else { return };
        let dot = Rect::new(14, y1 + 7, 12, 12).scale(z);
        cv.round_rect(dot, 6.0 * z, band_color(sel), band_color(sel));
        self.label(cv, &trf!("Banda {} de {}", sel + 1, n), 32, y1, 26, z, p.fg);
        self.stepper(cv, Kind::Band, 150, y1, 170, b.kind.label(), z, Hit::BType(-1), Hit::BType(1));
        self.check_box(cv, 336, y1 + 5, b.enabled, z);
        self.label(cv, tr("Activa"), 360, y1, 26, z, p.fg);
        self.push_hit(Kind::Band, Rect::new(332, y1, 90, 26), Hit::BEnabled);
        // Volver a un preset tras editar mucho (QA 05-12): mismo menú que la ventana EQ.
        self.button(cv, Kind::Band, Rect::new(430, y1, 96, 26), tr("Presets…"), z, true, Hit::BPresets);
        self.button(cv, Kind::Band, Rect::new(534, y1, 92, 26), tr("+ Banda"), z, true, Hit::BAdd);
        self.button(cv, Kind::Band, Rect::new(634, y1, 92, 26), tr("− Banda"), z, n > 1, Hit::BDel);

        let y2 = y1 + 38;
        let gain_s = if b.kind.has_gain() { format!("{} dB", fmt_num(b.gain_db, 2)) } else { "—".into() };
        let pre_s = format!("{} dB{}", fmt_num(eq.preamp_db, 1), if self.st.cfg.eq_auto { tr(" (auto)") } else { "" });
        let q_s = fmt_num(b.q, 3);
        let fq_s = fmt_freq(b.freq);
        for (lx, label, fx0, fw, val, f) in [
            (14, tr("Frec."), 64, 130, fq_s.as_str(), 0u8),
            (208, tr("Ganancia"), 278, 110, gain_s.as_str(), 1),
            (402, "Q", 422, 80, q_s.as_str(), 2),
            (516, tr("Preamp"), 576, 150, pre_s.as_str(), 3),
        ] {
            self.label(cv, label, lx, y2, 26, z, p.dim);
            self.drag_field(cv, Rect::new(fx0, y2, fw, 26), val, z, f);
        }

        // ---- panel: global
        let y3 = y2 + 38;
        self.check_box(cv, 14, y3 + 5, eq.enabled, z);
        self.label(cv, tr("EQ activo"), 38, y3, 26, z, p.fg);
        self.push_hit(Kind::Band, Rect::new(10, y3, 110, 26), Hit::BEqOn);
        self.check_box(cv, 130, y3 + 5, self.st.cfg.eq_auto, z);
        self.label(cv, tr("Preamp auto"), 154, y3, 26, z, p.fg);
        self.push_hit(Kind::Band, Rect::new(126, y3, 130, 26), Hit::BAuto);
        self.label(cv, tr("Fase"), 270, y3, 26, z, p.dim);
        for (x, l, lin) in [(310, tr("Lineal"), true), (392, tr("Mínima"), false)] {
            let r = Rect::new(x, y3, 78, 26);
            let on = (eq.phase == Phase::Linear) == lin;
            let c = if on { lerp_color(p.box_c, p.acc, 0.45) } else { p.box_c };
            cv.round_rect(r.scale(z), 4.0 * z, c, c);
            let tw = self.text_w(l, z, 13.0);
            self.label_sz(cv, l, x + (78 - tw) / 2, y3, 26, z, p.fg, 13.0);
            self.push_hit(Kind::Band, r, Hit::BPhase(lin));
        }
        self.label(cv, tr("Taps"), 486, y3, 26, z, p.dim);
        // Latencia de grupo a 48 kHz: (L−1)/2 muestras en fase lineal.
        let lat = if eq.phase == Phase::Linear { format!("{} ms", ((eq.taps - 1) as f64 / 96.0).round()) } else { "≈0 ms".into() };
        self.stepper(cv, Kind::Band, 526, y3, 200, &format!("{} · {lat}", eq.taps), z, Hit::BTaps(-1), Hit::BTaps(1));

        // Esquina de redimensionado: tres trazos diagonales.
        let (gx1, gy1) = (w as f32 * z, h as f32 * z);
        for k in 1..=3 {
            let d = (k as f32 * 3.5 + 1.0) * z;
            cv.line(gx1 - d, gy1 - 2.0 * z, gx1 - 2.0 * z, gy1 - d, with_alpha(p.dim, 170));
        }
        let msg = self.st.msg.as_ref().filter(|_| self.st.msg_active()).map(|m| m.0.clone());
        if let Some(m) = msg {
            let tw = self.text_w(&m, z, 12.0);
            self.label_sz(cv, &m, g().x + g().w - tw - 8, g().y + 4, 18, z, gfg, 12.0);
        }
    }

    fn drag_field(&mut self, cv: &mut Canvas, r: Rect, val: &str, z: f32, f: u8) {
        let p = self.band_pal().0;
        let hov = self.win(Kind::Band).map(|w| w.cursor).is_some_and(|(x, y)| r.contains(x as i32, y as i32));
        let c = if hov { lerp_color(p.box_c, p.acc, 0.18) } else { p.box_c };
        cv.round_rect(r.scale(z), 4.0 * z, c, c);
        let tw = self.text_w(val, z, 13.0);
        self.label_sz(cv, val, r.x + (r.w - tw) / 2, r.y, r.h, z, p.fg, 13.0);
        // Indicador de arrastre ↔.
        let (y, x0, x1) = ((r.y as f32 + r.h as f32 - 5.0) * z, (r.x as f32 + r.w as f32 / 2.0 - 6.0) * z, (r.x as f32 + r.w as f32 / 2.0 + 6.0) * z);
        cv.line(x0, y, x1, y, with_alpha(p.dim, 120));
        self.push_hit(Kind::Band, r, Hit::BField(f));
    }
}
