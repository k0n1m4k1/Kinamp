//! Ventana principal (275×116 unidades): transporte, tiempo, marquee, visualizador,
//! volumen/balance y posición. Coordenadas de `kinamp_skin::classic::main_layout`.

use kinamp_engine::PlayState;
use kinamp_skin::classic::{self, R, Sheet, main_layout as L};

use super::{Action, App, Ctl, Kind};
use crate::gfx::{Canvas, Rect, lerp_color};
use crate::i18n::tr;
use crate::trf;

fn inr(r: R, x: f32, y: f32) -> bool {
    x >= r.0 as f32 && x < (r.0 + r.2) as f32 && y >= r.1 as f32 && y < (r.1 + r.3) as f32
}

pub fn hit(x: f32, y: f32) -> Ctl {
    let table: [(R, Ctl); 22] = [
        (L::OPTIONS, Ctl::Options),
        (L::MINIMIZE, Ctl::Minimize),
        (L::SHADE, Ctl::Shade),
        (L::CLOSE, Ctl::Close),
        // Con margen a los lados: la barra solo mide 8 de ancho.
        ((L::CLUTTER.0 - 2, L::CLUTTER.1, L::CLUTTER.2 + 5, L::CLUTTER.3), Ctl::Clutter(0)),
        (L::VISUALIZER, Ctl::Vis),
        ((36, 26, 63, 13), Ctl::Time),
        (L::VOLUME, Ctl::Volume),
        (L::BALANCE, Ctl::Balance),
        (L::EQ_BUTTON, Ctl::EqBtn),
        (L::PL_BUTTON, Ctl::PlBtn),
        (L::POSITION, Ctl::Position),
        (L::PREV, Ctl::Prev),
        (L::PLAY, Ctl::Play),
        (L::PAUSE, Ctl::Pause),
        (L::STOP, Ctl::Stop),
        (L::NEXT, Ctl::Next),
        (L::EJECT, Ctl::Eject),
        (L::SHUFFLE, Ctl::Shuffle),
        (L::REPEAT, Ctl::Repeat),
        (L::ABOUT, Ctl::About),
        (L::MARQUEE, Ctl::Move),
    ];
    for (r, c) in table {
        if inr(r, x, y) {
            if c == Ctl::Clutter(0) {
                // Barra O-A-I-D-V: tramos verticales 3/11/18/25/33 (main-window.css de Webamp).
                let dy = y - r.1 as f32;
                let i = [11.0, 18.0, 25.0, 33.0].iter().filter(|&&b| dy >= b).count() as u8;
                return Ctl::Clutter(i);
            }
            return c;
        }
    }
    Ctl::Move
}

/// Zona del título que pasa, con margen: doble clic = ventana «Info».
pub fn on_title(x: f32, y: f32) -> bool {
    let (mx, my, mw, mh) = L::MARQUEE;
    inr((mx, my - 4, mw, mh + 8), x, y)
}

/// Qué hace cada letra de la barra O-A-I-D-V (se lee en el visor al pasar por encima).
pub fn clutter_hint(i: u8) -> &'static str {
    match i {
        0 => tr("O: MENÚ DE OPCIONES"),
        1 => tr("A: SIEMPRE ENCIMA"),
        2 => tr("I: INFO DE LO QUE SUENA"),
        3 => tr("D: TAMAÑO DOBLE"),
        _ => tr("V: MODO DEL VISUALIZADOR"),
    }
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

impl App {
    fn marquee_text(&self) -> String {
        let p = self.st.pl.lock().unwrap();
        let Some(i) = p.current else { return "KINAMP".into() };
        let Some(e) = p.items.get(i) else { return "KINAMP".into() };
        let d = e.duration.map(|d| format!(" ({})", fmt_time(d))).unwrap_or_default();
        format!("{}. {}{}", i + 1, e.title, d)
    }

    pub(super) fn draw_main(&mut self, cv: &mut Canvas) {
        let rt = &self.rt;
        let st = &self.st;
        let z = rt.z;
        cv.clear(0xFF000000);
        rt.draw(cv, "MAIN_WINDOW_BACKGROUND", 0, 0);
        rt.draw(cv, if self.any_focused() { "MAIN_TITLE_BAR_SELECTED" } else { "MAIN_TITLE_BAR" }, 0, 0);
        for (c, n, r) in [
            (Ctl::Options, "MAIN_OPTIONS_BUTTON_DEPRESSED", L::OPTIONS),
            (Ctl::Minimize, "MAIN_MINIMIZE_BUTTON_DEPRESSED", L::MINIMIZE),
            (Ctl::Shade, "MAIN_SHADE_BUTTON_DEPRESSED", L::SHADE),
            (Ctl::Close, "MAIN_CLOSE_BUTTON_DEPRESSED", L::CLOSE),
        ] {
            let a = self.fade(Kind::Main, c);
            if a > 0 {
                rt.draw_a(cv, n, r.0, r.1, a);
            }
        }
        rt.draw(cv, "MAIN_CLUTTER_BAR_BACKGROUND", L::CLUTTER.0, L::CLUTTER.1);
        // Estado: A (siempre encima), I (ventana «Info» abierta) y D (tamaño doble) fijos;
        // O y V mientras se pulsan.
        // D alterna entre zoom automático (0) y el doble del actual: activo = zoom fijado.
        // «D» encendida = tamaño grande (3×); apagada = 2×.
        let doubled = self.z >= 3.0;
        for (i, letter, dy, on) in [
            (0u8, "O", 3, false),
            (1, "A", 11, self.st.cfg.always_on_top),
            (2, "I", 18, self.win(Kind::Info).is_some()),
            (3, "D", 25, doubled),
            (4, "V", 33, false),
        ] {
            let a = if on { 255 } else { self.fade(Kind::Main, Ctl::Clutter(i)) };
            if a > 0 {
                rt.draw_a(cv, &format!("MAIN_CLUTTER_BAR_BUTTON_{letter}_SELECTED"), L::CLUTTER.0, L::CLUTTER.1 + dy, a);
            }
        }

        let state = st.status.state;
        let blink_off = state == PlayState::Paused && (self.started.elapsed().as_millis() / 500) % 2 == 1;
        rt.draw(
            cv,
            match state {
                PlayState::Playing => "MAIN_PLAYING_INDICATOR",
                PlayState::Paused => "MAIN_PAUSED_INDICATOR",
                PlayState::Stopped => "MAIN_STOPPED_INDICATOR",
            },
            L::PLAYPAUSE.0,
            L::PLAYPAUSE.1,
        );

        // Tiempo (en pausa parpadea a 1 Hz).
        if state != PlayState::Stopped && !blink_off {
            let ex = rt.has(Sheet::NumsEx);
            let sfx = if ex { "_EX" } else { "" };
            let dur = st.duration();
            let rem = st.cfg.time_remaining && dur.is_some();
            let t = if rem { dur.unwrap() - st.status.position } else { st.status.position }.max(0.0) as u64;
            let (m, s) = ((t / 60) % 100, t % 60);
            for (i, d) in [m / 10, m % 10, s / 10, s % 10].into_iter().enumerate() {
                rt.draw(cv, &format!("DIGIT_{d}{sfx}"), L::TIME_DIGITS_X[i], L::TIME_Y);
            }
            let minus = if rem { "MINUS_SIGN" } else { "NO_MINUS_SIGN" };
            if ex {
                rt.draw(cv, &format!("{minus}_EX"), L::TIME_MINUS_X, L::TIME_Y);
            } else if rem {
                rt.draw(cv, minus, L::TIME_MINUS_X + 2, L::TIME_Y + 6);
            }
        }

        self.draw_vis(cv);
        self.draw_rec_badge(cv);

        // Marquee: mensaje temporal o título con desplazamiento sub-píxel.
        let (mx, my, mw, _) = L::MARQUEE;
        if let Some((m, _)) = st.msg.as_ref().filter(|_| st.msg_active()) {
            rt.text(cv, &m.to_uppercase(), mx, my, mw, 0);
        } else {
            let t = self.marquee_text();
            let cw = 5.0 * z;
            if t.chars().count() as f32 * 5.0 <= mw as f32 {
                rt.text(cv, &t, mx, my, mw, 0);
            } else {
                let full = format!("{t}  ***  ");
                let period = full.chars().count() as f32 * cw;
                let off = ((st.marquee * z) % period).floor() as i32;
                rt.text(cv, &format!("{full}{full}"), mx, my, mw, off);
            }
        }
        if state != PlayState::Stopped
            && let Some(i) = &st.status.info
        {
            if let Some(k) = i.bitrate_kbps {
                rt.text(cv, &format!("{:>3}", k.min(999)), L::KBPS.0, L::KBPS.1, L::KBPS.2, 0);
            }
            rt.text(cv, &format!("{:>2}", (i.sample_rate / 1000).min(99)), L::KHZ.0, L::KHZ.1, L::KHZ.2, 0);
        }
        // Tempo entre "kHz" y MONO. Los skins clásicos pintan "kHz" hasta x≈185: ahí
        // solo caben 3 dígitos (x 190–204); el skin nativo deja sitio para "BPM".
        if state != PlayState::Stopped
            && st.cfg.show_bpm
            && let Some(b) = st.status.path.as_deref().and_then(|p| st.tempo.get(p))
        {
            let n = b.round().min(999.0) as u32;
            if st.cfg.skin.is_empty() {
                rt.text(cv, &format!("{n:>3}BPM"), 182, 43, 30, 0);
            } else {
                rt.text(cv, &format!("{n:>3}"), 190, 43, 15, 0);
            }
        }
        let ch = st.status.info.as_ref().filter(|_| state != PlayState::Stopped).map(|i| i.channels).unwrap_or(0);
        rt.draw(cv, if ch == 1 { "MAIN_MONO_SELECTED" } else { "MAIN_MONO" }, L::MONO.0, L::MONO.1);
        rt.draw(cv, if ch >= 2 { "MAIN_STEREO_SELECTED" } else { "MAIN_STEREO" }, L::STEREO.0, L::STEREO.1);

        // Volumen y balance: fondo por fotograma + thumb con posición física sub-unidad.
        let v = st.vol.v.clamp(0.0, 1.0) as f64;
        let f = classic::vol_frame(v) as i32;
        rt.draw_region(cv, Sheet::Volume, Rect::new(0, f * 15, 68, 13), L::VOLUME.0, L::VOLUME.1, 255);
        let tx = rt.px(L::VOLUME.0) + (v as f32 * 54.0 * z).round() as i32;
        let thumb = if self.pressed(Kind::Main, Ctl::Volume) { "MAIN_VOLUME_THUMB_SELECTED" } else { "MAIN_VOLUME_THUMB" };
        rt.draw_px(cv, thumb, tx, rt.px(L::VOLUME.1 + 1), 255);
        let b = st.bal.v.clamp(-1.0, 1.0) as f64;
        let f = classic::vol_frame(b.abs()) as i32;
        rt.draw_region(cv, Sheet::Balance, Rect::new(9, f * 15, 38, 13), L::BALANCE.0, L::BALANCE.1, 255);
        let tx = rt.px(L::BALANCE.0) + (((b + 1.0) / 2.0) as f32 * 24.0 * z).round() as i32;
        let thumb = if self.pressed(Kind::Main, Ctl::Balance) { "MAIN_BALANCE_THUMB_ACTIVE" } else { "MAIN_BALANCE_THUMB" };
        rt.draw_px(cv, thumb, tx, rt.px(L::BALANCE.1 + 1), 255);

        for (c, base, r, sel) in [
            (Ctl::EqBtn, "MAIN_EQ_BUTTON", L::EQ_BUTTON, st.cfg.show_eq),
            (Ctl::PlBtn, "MAIN_PLAYLIST_BUTTON", L::PL_BUTTON, st.cfg.show_playlist),
        ] {
            let s = if sel { "_SELECTED" } else { "" };
            rt.draw(cv, &format!("{base}{s}"), r.0, r.1);
            let a = self.fade(Kind::Main, c);
            if a > 0 {
                rt.draw_a(cv, &format!("{base}_DEPRESSED{s}"), r.0, r.1, a);
            }
        }

        // Posición.
        if let Some(d) = st.duration().filter(|_| state != PlayState::Stopped) {
            rt.draw(cv, "MAIN_POSITION_SLIDER_BACKGROUND", L::POSITION.0, L::POSITION.1);
            let t = if self.pressed(Kind::Main, Ctl::Position) { self.press_vals().3 } else { st.pos_disp.v as f64 };
            let fr = (t / d).clamp(0.0, 1.0) as f32;
            let tx = rt.px(L::POSITION.0) + (fr * 219.0 * z).round() as i32;
            let n = if self.pressed(Kind::Main, Ctl::Position) { "MAIN_POSITION_SLIDER_THUMB_SELECTED" } else { "MAIN_POSITION_SLIDER_THUMB" };
            rt.draw_px(cv, n, tx, rt.px(L::POSITION.1), 255);
        }

        for (c, n, r) in [
            (Ctl::Prev, "MAIN_PREVIOUS_BUTTON", L::PREV),
            (Ctl::Play, "MAIN_PLAY_BUTTON", L::PLAY),
            (Ctl::Pause, "MAIN_PAUSE_BUTTON", L::PAUSE),
            (Ctl::Stop, "MAIN_STOP_BUTTON", L::STOP),
            (Ctl::Next, "MAIN_NEXT_BUTTON", L::NEXT),
            (Ctl::Eject, "MAIN_EJECT_BUTTON", L::EJECT),
        ] {
            rt.draw(cv, n, r.0, r.1);
            let a = self.fade(Kind::Main, c);
            if a > 0 {
                rt.draw_a(cv, &format!("{n}_ACTIVE"), r.0, r.1, a);
            }
        }
        let (sh, rp) = {
            let p = st.pl.lock().unwrap();
            (p.shuffle, p.repeat != crate::playlist::Repeat::Off)
        };
        for (c, base, r, on) in [(Ctl::Shuffle, "MAIN_SHUFFLE_BUTTON", L::SHUFFLE, sh), (Ctl::Repeat, "MAIN_REPEAT_BUTTON", L::REPEAT, rp)] {
            let s = if on { "_SELECTED" } else { "" };
            rt.draw(cv, &format!("{base}{s}"), r.0, r.1);
            let a = self.fade(Kind::Main, c);
            if a > 0 {
                rt.draw_a(cv, &format!("{base}{s}_DEPRESSED"), r.0, r.1, a);
            }
        }
    }

    /// Visualizador a resolución física: barras con altura fraccionaria y degradado
    /// entre los colores de `viscolor.txt`; osciloscopio con línea AA.
    fn draw_vis(&self, cv: &mut Canvas) {
        let rt = &self.rt;
        let st = &self.st;
        let z = rt.z;
        let vc = &rt.viscolor;
        let area = Rect::new(L::VISUALIZER.0, L::VISUALIZER.1, L::VISUALIZER.2, L::VISUALIZER.3).scale(z);
        cv.set_clip(Some(area));
        cv.fill(area, vc[0]);
        // Rejilla de puntos (color 1) en píxeles lógicos impares.
        let d = z.round().max(1.0) as i32;
        for ly in (1..16).step_by(2) {
            for lx in (1..76).step_by(2) {
                cv.fill(Rect::new(area.x + (lx as f32 * z) as i32, area.y + (ly as f32 * z) as i32, d, d), vc[1]);
            }
        }
        let smooth = z > 1.0;
        match st.cfg.vis_mode {
            0 => {
                let hp = area.h as f32;
                for (i, (&b, &p)) in st.bars.iter().zip(&st.peaks).enumerate() {
                    let x0 = area.x + (i as f32 * 4.0 * z).round() as i32;
                    let w = (3.0 * z).round() as i32;
                    let top = hp - b / 16.0 * hp;
                    for py in (top.floor() as i32).max(0)..area.h {
                        let r = py as f32 / z;
                        let idx = (r as usize).min(15);
                        let mut c = if smooth { lerp_color(vc[2 + idx], vc[2 + (idx + 1).min(15)], r.fract()) } else { vc[2 + idx] };
                        if (py as f32) < top {
                            // Fila parcial: cobertura fraccionaria (antialias vertical).
                            let cov = 1.0 - (top - py as f32);
                            c = lerp_color(vc[0], c, cov);
                        }
                        cv.fill(Rect::new(x0, area.y + py, w, 1), c);
                    }
                    if p > 0.5 {
                        let py = (hp - p / 16.0 * hp).round() as i32;
                        cv.fill(Rect::new(x0, area.y + py.clamp(0, area.h - d), w, d), vc[23]);
                    }
                }
            }
            1 => {
                let mid = area.y as f32 + area.h as f32 / 2.0;
                let pts: Vec<(f32, f32)> = st
                    .osc
                    .iter()
                    .enumerate()
                    .map(|(i, &s)| (area.x as f32 + (i as f32 + 0.5) * z, mid - s.clamp(-1.0, 1.0) * area.h as f32 / 2.0))
                    .collect();
                let thick = (z * 0.75).max(1.0);
                for w in pts.windows(2) {
                    let dev = ((w[0].1 - mid).abs() / (area.h as f32 / 2.0) * 4.0).min(4.0) as usize;
                    let c = vc[18 + dev];
                    let mut o = -(thick - 1.0) / 2.0;
                    while o <= (thick - 1.0) / 2.0 + 1e-3 {
                        cv.line(w[0].0, w[0].1 + o, w[1].0, w[1].1 + o, c);
                        o += 1.0;
                    }
                }
            }
            _ => {}
        }
        self.draw_disk_badge(cv, area);
        cv.set_clip(None);
    }

    /// Salida activa = disco (conversión): «A DISCO» y el progreso de la pista en el
    /// visualizador, que está apagado porque no hay nada que oír.
    fn draw_disk_badge(&self, cv: &mut Canvas, area: Rect) {
        let st = &self.st;
        if !st.converting() {
            return;
        }
        let rt = &self.rt;
        let z = rt.z;
        let (vx, vy, vw, _) = L::VISUALIZER;
        let label = match (st.status.state, st.duration()) {
            (PlayState::Stopped, _) | (_, None) => "A DISCO".to_string(),
            (_, Some(d)) => format!("A DISCO {:>3}%", ((st.status.position / d.max(1e-9)) * 100.0).clamp(0.0, 100.0) as u32),
        };
        let w = label.chars().count() as i32 * 5 + 2;
        cv.fill(Rect::new(area.x, area.y, (w as f32 * z).round() as i32, (8.0 * z).round() as i32), rt.viscolor[0]);
        rt.text(cv, &label, vx + 1, vy + 1, vw - 1, 0);
    }

    /// «Grabar mientras suena» (QA 05-12: no se veía): a la izquierda del tiempo, encima del
    /// indicador play/pausa (unidades del skin, ×zoom; igual en el nativo y en .wsz).
    /// - grabando: punto rojo (parpadea a 1 Hz) + «REC»;
    /// - armado sin fichero abierto (parado): «REC» sin punto.
    fn draw_rec_badge(&self, cv: &mut Canvas) {
        let st = &self.st;
        if st.converting() || !(st.status.recording.is_some() || st.cfg.record) {
            return;
        }
        let rt = &self.rt;
        let z = rt.z;
        // Hueco entre la barra O-A-I-D-V (x 10–18) y el tiempo (x ≥ 36, y ≥ 26); el triángulo
        // de play ocupa (26, 28, 9, 9). Punto 3×3 en x 19–22 y «REC» (3×5 unidades) en x 23–38,
        // y 20–26: no pisa el tiempo (empieza en y 26) ni el triángulo.
        const DOT: (i32, i32) = (19, 21);
        const TXT: (i32, i32) = (23, 20);
        if st.status.recording.is_some() && (self.started.elapsed().as_millis() / 500).is_multiple_of(2) {
            let d = (3.0 * z).round().max(2.0) as i32;
            cv.fill(Rect::new(rt.px(DOT.0), rt.px(DOT.1), d, d), 0xFFE02828);
        }
        rt.text(cv, "REC", TXT.0, TXT.1, 15, 0);
    }

    // ------------------------------------------------------------ interacción

    pub(super) fn main_press(&mut self, ctl: Ctl, x: f32, _y: f32, dbl: bool) {
        match ctl {
            Ctl::Volume => {
                let v = ((x - L::VOLUME.0 as f32 - 7.0) / 54.0).clamp(0.0, 1.0) as f64;
                let b = self.st.cfg.balance;
                self.st.set_volume(v, b);
                self.st.vol.set(v as f32);
                self.st.msg(trf!("VOLUMEN: {}%", (v * 100.0).round()));
            }
            Ctl::Balance => {
                let mut b = ((x - L::BALANCE.0 as f32 - 7.0) / 12.0 - 1.0).clamp(-1.0, 1.0) as f64;
                if b.abs() < 0.08 || dbl {
                    b = 0.0; // retén en el centro
                }
                let v = self.st.cfg.volume;
                self.st.set_volume(v, b);
                self.st.bal.set(b as f32);
                self.bal_msg(b);
            }
            Ctl::Position => {
                if let Some(d) = self.st.duration() {
                    let t = ((x - L::POSITION.0 as f32 - 14.5) / 219.0).clamp(0.0, 1.0) as f64 * d;
                    self.set_press_vals(d, t);
                    self.st.msg(trf!("IR A: {}/{}", fmt_time(t), fmt_time(d)));
                }
            }
            _ => {}
        }
    }

    fn bal_msg(&mut self, b: f64) {
        let p = (b.abs() * 100.0).round();
        self.st.msg(if p == 0.0 {
            "BALANCE: CENTRO".to_string()
        } else {
            format!("BALANCE: {p}% {}", if b < 0.0 { "IZQUIERDA" } else { "DERECHA" })
        });
    }

    pub(super) fn main_drag(&mut self, ctl: Ctl, x: f32, _y: f32) {
        match ctl {
            Ctl::Volume => {
                let v = ((x - L::VOLUME.0 as f32 - 7.0) / 54.0).clamp(0.0, 1.0) as f64;
                let b = self.st.cfg.balance;
                self.st.set_volume(v, b);
                self.st.vol.snap(v as f32);
                self.st.msg(trf!("VOLUMEN: {}%", (v * 100.0).round()));
            }
            Ctl::Balance => {
                let mut b = ((x - L::BALANCE.0 as f32 - 7.0) / 12.0 - 1.0).clamp(-1.0, 1.0) as f64;
                if b.abs() < 0.08 {
                    b = 0.0;
                }
                let v = self.st.cfg.volume;
                self.st.set_volume(v, b);
                self.st.bal.snap(b as f32);
                self.bal_msg(b);
            }
            Ctl::Position => {
                let (_, _, d, _) = self.press_vals();
                if d > 0.0 {
                    let t = ((x - L::POSITION.0 as f32 - 14.5) / 219.0).clamp(0.0, 1.0) as f64 * d;
                    self.set_press_vals(d, t);
                    self.st.msg(trf!("IR A: {}/{}", fmt_time(t), fmt_time(d)));
                }
            }
            _ => {}
        }
    }

    pub(super) fn main_release(&mut self, ctl: Ctl, _x: f32, _y: f32, inside: bool) {
        if ctl == Ctl::Position {
            let (_, _, d, t) = self.press_vals_last;
            if d > 0.0 {
                self.st.seek(t);
            }
            self.st.msg = None;
            return;
        }
        if !inside {
            return;
        }
        let a = match ctl {
            Ctl::Options => Action::OptionsMenu,
            Ctl::Minimize => Action::Minimize,
            Ctl::Close => Action::Close,
            Ctl::Shade => {
                self.toggle_shade(Kind::Main);
                return;
            }
            Ctl::Prev => Action::Prev,
            Ctl::Play => Action::Play,
            Ctl::Pause => Action::Pause,
            Ctl::Stop => Action::Stop,
            Ctl::Next => Action::Next,
            Ctl::Eject => Action::OpenFiles,
            Ctl::Shuffle => Action::Shuffle,
            Ctl::Repeat => Action::Repeat,
            Ctl::EqBtn => Action::ToggleEq,
            Ctl::PlBtn => Action::TogglePl,
            Ctl::Vis => Action::VisMode,
            Ctl::Time => Action::TimeMode,
            // Logo de la esquina inferior derecha, como en Winamp 2.x.
            Ctl::About => Action::About,
            Ctl::Clutter(i) => match i {
                0 => Action::OptionsMenu,
                1 => Action::AlwaysOnTop,
                // «I»: muestra/oculta la ventana «Info» (lo que suena).
                2 => Action::ToggleInfo,
                // «D» conmuta entre 2× y 3× (decisión del usuario, 15-12-2026).
                3 => Action::Zoom(if self.z >= 3.0 { 2.0 } else { 3.0 }),
                _ => Action::VisMode,
            },
            _ => return,
        };
        self.act(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_is_easy_to_hit() {
        // Letra «I» y 2 unidades a los lados; el título que pasa, con margen.
        assert!([(9.0, 43.0), (14.0, 43.0), (20.0, 43.0)].iter().all(|&(x, y)| hit(x, y) == Ctl::Clutter(2)));
        assert!(hit(40.0, 30.0) == Ctl::Time);
        assert!(on_title(180.0, 24.0) && on_title(180.0, 36.0) && !on_title(180.0, 45.0) && !on_title(180.0, 10.0));
        assert!(hit(180.0, 30.0) == Ctl::Move);
    }
}
