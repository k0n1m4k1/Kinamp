//! Sintonizador FM con aspecto de radio antigua: dial con aguja, mando giratorio, memorias y
//! luces. Se dibuja sobre la lista de emisoras de RadioCast → Radio FM.

use kinamp_skin::Img;

use super::look::{Ico, SUB};
use super::prefs::Hit;
use super::radio::{FM_MAX_KHZ, FM_MIN_KHZ, fm_mhz_str};
use super::{App, Kind};
use crate::gfx::{Canvas, Color, Rect, lerp_color, with_alpha};
use crate::i18n::tr;

/// Alto del sintonizador (unidades).
pub(super) const TUNER_H: i32 = 168;
const CREAM: Color = 0xFFEF_E3C4;
const AMBER: Color = 0xFFFF_C766;

/// Lo que se puede pulsar en el sintonizador.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dial {
    /// El cristal: sintoniza donde se suelta.
    Glass,
    /// Emisora conocida anterior o siguiente.
    Seek(i8),
    Memory(u8),
}

fn circle(cv: &mut Canvas, cx: f32, cy: f32, r: f32, top: Color, bot: Color) {
    let d = (2.0 * r).round() as i32;
    cv.round_rect(Rect::new((cx - r).round() as i32, (cy - r).round() as i32, d, d), r, top, bot);
}

/// Cristal iluminado: luz ámbar desde el centro, con las esquinas redondeadas.
fn glass(w: u32, h: u32, rad: f32) -> Img {
    let mut out = Img::new(w, h, 0);
    for (i, p) in out.px.iter_mut().enumerate() {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let (ex, ey) = (x.min(w as f32 - x), y.min(h as f32 - y));
        if ex < rad && ey < rad && (rad - ex).hypot(rad - ey) > rad {
            continue;
        }
        let d = ((x / w as f32 - 0.5) / 0.62).hypot((y / h as f32 - 0.55) / 0.85);
        *p = lerp_color(0xFF8A_4B0C, 0xFF17_0A02, (d * 1.15).min(1.0).powf(0.8));
    }
    out
}

impl App {
    /// kHz de la emisora FM que suena.
    pub(super) fn fm_now(&self) -> Option<u32> {
        super::radio::fm_khz(&self.st.status.path.as_ref()?.to_string_lossy())
    }

    /// Tramo útil del dial (x, ancho), en unidades.
    fn dial_span(g: Rect) -> (i32, i32) {
        (g.x + 22, g.w - 44)
    }

    fn dial_khz(&self, x: f32) -> u32 {
        let (x0, w) = Self::dial_span(self.radio.dial);
        let k = ((x - x0 as f32) / w.max(1) as f32).clamp(0.0, 1.0);
        let khz = FM_MIN_KHZ as f32 + k * (FM_MAX_KHZ - FM_MIN_KHZ) as f32;
        // Cerca de una emisora conocida, esa.
        let near = self.radio.fm.iter().filter_map(|s| super::radio::fm_khz(&s.url)).min_by_key(|f| (*f as f32 - khz).abs() as u32);
        near.filter(|f| (*f as f32 - khz).abs() <= 130.0).unwrap_or(((khz / 100.0).round() * 100.0) as u32)
    }

    pub(super) fn dial_hit(&mut self, d: Dial) {
        match d {
            Dial::Glass => {
                let Some(x) = self.win(Kind::Radio).map(|w| w.cursor.0) else { return };
                let f = self.dial_khz(x);
                self.fm_play(f);
            }
            Dial::Seek(s) => {
                let cur = self.fm_now().unwrap_or(if s > 0 { 0 } else { u32::MAX });
                let mut v: Vec<u32> = self.radio.fm.iter().filter_map(|s| super::radio::fm_khz(&s.url)).collect();
                v.sort_unstable();
                let next = if s > 0 { v.iter().find(|f| **f > cur).or(v.first()) } else { v.iter().rev().find(|f| **f < cur).or(v.last()) };
                match next {
                    Some(&f) => self.fm_play(f),
                    None => self.radio.info = tr("Sin emisoras guardadas: pulse «Barrer banda» (RTL-SDR conectado)").into(),
                }
            }
            Dial::Memory(i) => match self.st.cfg.fm_memory.get(i as usize).copied().unwrap_or(0) {
                0 => self.dial_store(i),
                f => self.fm_play(f),
            },
        }
    }

    /// Guarda en la memoria `i` la emisora que suena.
    pub(super) fn dial_store(&mut self, i: u8) {
        let Some(f) = self.fm_now() else {
            self.radio.info = tr("Sintonice una emisora y pulse la memoria para guardarla").into();
            return;
        };
        self.st.cfg.fm_memory.resize(6, 0);
        self.st.cfg.fm_memory[i as usize] = f;
        self.st.dirty_cfg = true;
        self.radio.info = crate::trf!("Memoria {}: {} MHz", i + 1, fm_mhz_str(f));
    }

    pub(super) fn draw_tuner(&mut self, cv: &mut Canvas, r: Rect, z: f32, tips: &mut Vec<(Rect, &'static str)>) {
        let k = Kind::Radio;
        let e = z.round().max(1.0) as i32;
        // Caja de madera, con veta.
        let p = r.scale(z);
        cv.round_rect(p, 9.0 * z, 0xFF1C_0E05, 0xFF1C_0E05);
        cv.round_rect(p.shrink(e), 8.0 * z, 0xFF6B_4020, 0xFF3C_210F);
        cv.set_clip(Some(p.shrink(3 * e)));
        for i in 0..(r.h / 3) {
            let h = (i as u32).wrapping_mul(2_654_435_761) >> 24;
            let y = p.y + (i as f32 * 3.0 * z) as i32 + (h % 3) as i32;
            let c = if h & 1 == 0 { 0xFF00_0000 } else { 0xFFFF_C890 };
            cv.line(p.x as f32, y as f32, (p.x + p.w) as f32, y as f32 + (h % 5) as f32 * z - 2.0 * z, with_alpha(c, 10 + (h % 16) as u8));
        }
        cv.set_clip(None);
        // Cristal con marco de latón.
        let knob = 112;
        let g = Rect::new(r.x + 14, r.y + 13, r.w - 28 - knob, r.h - 13 - 12 - 27 - 10);
        self.radio.dial = g;
        let q = g.scale(z);
        cv.round_rect(q, 6.0 * z, 0xFFD9_BC7C, 0xFF7E_6330);
        let q = q.shrink((2.5 * z).round() as i32);
        cv.round_rect(q, 4.0 * z, 0xFF2A_1403, 0xFF12_0802);
        if self.radio.glass.as_ref().is_none_or(|i| (i.w, i.h) != (q.w as u32, q.h as u32)) {
            self.radio.glass = Some(glass(q.w.max(1) as u32, q.h.max(1) as u32, 4.0 * z));
        }
        if let Some(i) = &self.radio.glass {
            cv.blit(i, Rect::new(0, 0, q.w, q.h), q.x, q.y, 255);
        }
        let (dx, dw) = Self::dial_span(g);
        let at = |khz: u32| dx as f32 + (khz.clamp(FM_MIN_KHZ, FM_MAX_KHZ) - FM_MIN_KHZ) as f32 / (FM_MAX_KHZ - FM_MIN_KHZ) as f32 * dw as f32;
        let base = g.y + g.h - 34;
        cv.fill(Rect::new(dx, base, dw, 1).scale(z), with_alpha(CREAM, 150));
        for m in 88..=108 {
            let x = (at(m * 1000) * z) as i32;
            let even = m % 2 == 0;
            let h = ((if even { 10.0 } else { 5.0 }) * z) as i32;
            cv.fill(Rect::new(x, (base as f32 * z) as i32 - h, e, h), with_alpha(CREAM, if even { 230 } else { 140 }));
            if even && (dw >= 330 || m % 4 == 0) {
                self.txt_c(cv, &m.to_string(), Rect::new(at(m * 1000) as i32 - 15, base + 3, 30, 15), z, CREAM, 12.0);
            }
        }
        self.txt(cv, "FM", Rect::new(g.x + 10, g.y + 7, 24, 14), z, with_alpha(CREAM, 170), 11.5);
        self.txt_r(cv, "MHz", Rect::new(g.x + g.w - 46, g.y + g.h - 17, 38, 13), z, with_alpha(CREAM, 170), 10.5);
        // Emisoras conocidas, como puntos de luz.
        for s in &self.radio.fm {
            if let Some(f) = super::radio::fm_khz(&s.url) {
                circle(cv, at(f) * z, (base as f32 + 22.0) * z, 2.2 * z, with_alpha(AMBER, if s.votes >= 20 { 255 } else { 150 }), with_alpha(AMBER, if s.votes >= 20 { 255 } else { 150 }));
            }
        }
        // Aguja: la que suena o, arrastrando, donde caería.
        let now = self.fm_now();
        let drag = self.press.as_ref().filter(|p| p.kind == k && g.contains(p.x0 as i32, p.y0 as i32)).and_then(|_| self.win(k).map(|w| w.cursor.0)).map(|x| self.dial_khz(x));
        let shown = drag.or(now);
        if let Some(f) = shown {
            let x = at(f) * z;
            let (y0, h) = (((g.y + 24) as f32 * z) as i32, ((g.h - 32) as f32 * z) as i32);
            let w = (2.4 * z).round().max(2.0) as i32;
            cv.fill(Rect::new(x as i32 - w * 2, y0, w * 5, h), with_alpha(0xFFFF_4020, 34));
            cv.fill(Rect::new(x as i32 - w / 2, y0, w, h), 0xFFF0_3A20);
        }
        // Frecuencia, nombre y texto de la emisora.
        let name = now.and_then(|f| self.radio.fm.iter().find(|s| super::radio::fm_khz(&s.url) == Some(f))).map(|s| s.name.clone()).filter(|n| !n.ends_with(" MHz"));
        let rds = self.st.status.path.as_ref().filter(|_| now.is_some()).and_then(|p| self.st.live_title.as_ref().filter(|t| t.0 == *p)).map(|t| t.1.clone());
        let freq = shown.map_or("– –".to_string(), |f| crate::i18n::decimal_comma(fm_mhz_str(f)));
        let fw = self.bold(cv, &freq, Rect::new(g.x + 36, g.y + 5, 90, 26), z, AMBER, 21.0);
        let line = [name, rds].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let line = if line.is_empty() && shown.is_none() { tr("Pulse en el dial para sintonizar").to_string() } else { line };
        let lamps = self.text_w(tr("ESTÉREO"), z, 9.5) + self.text_w(tr("SINTONÍA"), z, 9.5) + 66;
        self.txt(cv, &line, Rect::new(g.x + 36 + fw + 12, g.y + 8, g.w - 36 - fw - 12 - lamps, 20), z, CREAM, 13.5);
        // Luces: sintonizada y estéreo.
        let playing = now.is_some() && self.st.playing();
        let stereo = playing && self.st.status.info.as_ref().is_some_and(|i| i.channels >= 2);
        let mut lx = g.x + g.w - 14;
        for (t, on, c) in [(tr("ESTÉREO"), stereo, 0xFFFF_5038), (tr("SINTONÍA"), playing, 0xFF6C_E05A)] {
            let w = self.text_w(t, z, 9.5);
            lx -= w;
            self.txt(cv, t, Rect::new(lx, g.y + 13, w + 2, 12), z, with_alpha(CREAM, if on { 230 } else { 110 }), 9.5);
            lx -= 10;
            let (cx, cy) = ((lx + 3) as f32 * z, (g.y + 19) as f32 * z);
            if on {
                circle(cv, cx, cy, 6.0 * z, with_alpha(c, 50), with_alpha(c, 50));
            }
            let c = if on { c } else { 0xFF3A_2412 };
            circle(cv, cx, cy, 3.2 * z, lerp_color(c, 0xFFFF_FFFF, if on { 0.45 } else { 0.1 }), c);
            lx -= 12;
        }
        // Brillo del cristal.
        cv.round_rect(Rect::new(q.x + e, q.y + e, q.w - 2 * e, q.h * 2 / 5), 4.0 * z, with_alpha(0xFFFF_FFFF, 22), with_alpha(0xFFFF_FFFF, 3));
        self.push_hit(k, g, Hit::RDial(Dial::Glass));
        tips.push((g, tr("Pulse o arrastre para sintonizar. Los puntos son las emisoras encontradas")));
        // Mando: media vuelta de 87,5 a 108.
        let (cx, cy) = ((r.x + r.w - 12 - knob / 2) as f32, (g.y + g.h / 2) as f32);
        let rad = (g.h as f32 / 2.0).min(knob as f32 / 2.0 - 6.0);
        circle(cv, cx * z, (cy + 3.0) * z, (rad + 1.0) * z, with_alpha(0xFF00_0000, 110), with_alpha(0xFF00_0000, 150));
        circle(cv, cx * z, cy * z, rad * z, 0xFFE3_C98E, 0xFF6E_5426);
        circle(cv, cx * z, cy * z, (rad - 3.0) * z, 0xFF2B_2622, 0xFF12_0F0D);
        for i in 0..36 {
            let a = i as f32 * std::f32::consts::TAU / 36.0;
            let (s, c) = a.sin_cos();
            cv.line((cx + c * (rad - 8.0)) * z, (cy + s * (rad - 8.0)) * z, (cx + c * (rad - 4.0)) * z, (cy + s * (rad - 4.0)) * z, with_alpha(0xFFFF_FFFF, 60));
        }
        circle(cv, cx * z, cy * z, (rad - 10.0) * z, 0xFF55_4C44, 0xFF1E_1A17);
        circle(cv, cx * z, cy * z, (rad - 12.0) * z, 0xFF3B_352F, 0xFF2A_2521);
        let turn = shown.map_or(0.0, |f| (f.clamp(FM_MIN_KHZ, FM_MAX_KHZ) - FM_MIN_KHZ) as f32 / (FM_MAX_KHZ - FM_MIN_KHZ) as f32);
        let a = (135.0 + 270.0 * turn).to_radians();
        circle(cv, (cx + a.cos() * (rad - 19.0)) * z, (cy + a.sin() * (rad - 19.0)) * z, 3.4 * z, AMBER, 0xFFE0_8A1A);
        let kr = Rect::new((cx - rad) as i32, (cy - rad) as i32, rad as i32, 2 * rad as i32);
        for (x, d) in [(kr.x, -1), (kr.x + kr.w, 1)] {
            let h = Rect::new(x, kr.y, kr.w, kr.h);
            self.push_hit(k, h, Hit::RStep(d));
            tips.push((h, tr("Mando de sintonía: a la izquierda baja 0,1 MHz y a la derecha lo sube (también con la rueda)")));
        }
        self.radio.knob = Rect::new(kr.x, kr.y, 2 * kr.w, kr.h);
        // Teclas color crema.
        let y = r.y + r.h - 12 - 27;
        let scan = self.radio.fm_scanning;
        let mut x = r.x + 14;
        let mem = self.st.cfg.fm_memory.clone();
        let mut keys: Vec<(String, i32, bool, Hit, &'static str)> = vec![
            ("«".into(), 30, false, Hit::RDial(Dial::Seek(-1)), tr("Emisora anterior de las encontradas")),
            (crate::i18n::decimal_comma("−0.1".into()), 42, false, Hit::RStep(-1), tr("Baja 100 kHz desde la emisora que suena (o la escrita/seleccionada)")),
            (crate::i18n::decimal_comma("+0.1".into()), 42, false, Hit::RStep(1), tr("Sube 100 kHz desde la emisora que suena (o la escrita/seleccionada)")),
            ("»".into(), 30, false, Hit::RDial(Dial::Seek(1)), tr("Emisora siguiente de las encontradas")),
        ];
        for i in 0..6u8 {
            let f = mem.get(i as usize).copied().unwrap_or(0);
            let wide = r.w >= 640;
            let t = if f > 0 && wide { crate::i18n::decimal_comma(fm_mhz_str(f)) } else { (i + 1).to_string() };
            keys.push((t, if wide { 48 } else { 30 }, f > 0 && now == Some(f), Hit::RDial(Dial::Memory(i)), if f > 0 { tr("Memoria: pulse para sintonizarla. Clic derecho: guardar aquí la que suena o vaciarla") } else { tr("Memoria vacía: pulse para guardar la emisora que suena") }));
        }
        let t = if scan { tr("Detener barrido") } else { tr("Barrer banda") };
        for (i, (t, w, on, h, tip)) in keys.into_iter().enumerate() {
            if i == 4 {
                x += 8;
            }
            let empty = matches!(h, Hit::RDial(Dial::Memory(m)) if mem.get(m as usize).copied().unwrap_or(0) == 0);
            self.cream(cv, Rect::new(x, y, w, 27), &t, z, on, empty, h);
            tips.push((Rect::new(x, y, w, 27), tip));
            x += w + 4;
        }
        let w = (self.text_w(t, z, SUB) + 22).min(r.x + r.w - 14 - x - 4).max(40);
        let b = Rect::new(r.x + r.w - 14 - w, y, w, 27);
        self.cream(cv, b, t, z, scan, false, Hit::RSearch);
        tips.push((b, if scan { tr("Detiene el barrido de la banda FM") } else { tr("Recorre 87,5–108 MHz con el RTL-SDR y guarda las emisoras encontradas") }));
    }

    /// Tecla de radio antigua.
    #[allow(clippy::too_many_arguments)]
    fn cream(&mut self, cv: &mut Canvas, r: Rect, t: &str, z: f32, on: bool, empty: bool, h: Hit) {
        let k = Kind::Radio;
        let inside = self.win(k).is_some_and(|w| r.contains(w.cursor.0 as i32, w.cursor.1 as i32));
        let down = on || (inside && self.press.is_some());
        let (mut a, mut b) = (0xFFFB_F3DE, 0xFFC9_B88F);
        if down {
            (a, b) = (0xFFBE_AC82, 0xFFE4_D6B2);
        } else if inside {
            (a, b) = (0xFFFF_FFFF, 0xFFDC_CCA4);
        }
        let p = r.scale(z);
        let e = z.round().max(1.0) as i32;
        cv.round_rect(p, 4.0 * z, 0xFF14_0A03, 0xFF14_0A03);
        cv.round_rect(p.shrink(e), 3.0 * z, a, b);
        let ink = if on { 0xFFB0_2A10 } else { 0xFF3A_2210 };
        let ink = if empty { with_alpha(ink, 130) } else { ink };
        if t == "«" || t == "»" {
            let i = if t == "«" { Ico::Prev } else { Ico::Next };
            for d in [-4, 3] {
                self.ico(cv, i, Rect::new(r.x + r.w / 2 - 6 + d, r.y + 7, 13, 13), z, ink);
            }
        } else {
            self.txt_c(cv, t, Rect::new(r.x + 3, r.y, r.w - 6, r.h), z, ink, SUB);
        }
        self.push_hit(k, r, h);
    }
}
