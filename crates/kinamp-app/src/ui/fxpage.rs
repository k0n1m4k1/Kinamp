//! Preferencias → Efectos (DSP): cadena de módulos de los plugins `dsp_*`.
//!
//! Lista en orden de proceso (casilla = activo; Subir/Bajar = orden) y, debajo, los
//! parámetros del módulo seleccionado. Todo cambio va al motor en el acto: se oye
//! mientras suena (con la latencia del búfer de salida).

use kinamp_core::{DspModuleInfo, SettingDef, SettingKind};

use crate::gfx::{Canvas, Rect};
use super::prefs::{Hit, float_step, pal};
use super::{App, Kind};
use crate::i18n::tr;
use crate::trf;

const ROW: i32 = 26;
const LIST_MAX: usize = 8;

impl App {
    /// Información de módulo para la clave "plugin/módulo".
    fn fx_info(&self, key: &str) -> Option<(String, DspModuleInfo)> {
        let (pid, mid) = key.split_once('/')?;
        let p = self.st.reg.dsps.iter().find(|p| p.id() == pid)?;
        p.modules().into_iter().find(|m| m.id == mid).map(|m| (p.name().to_string(), m))
    }

    /// Primer módulo de la lista: el del volumen continuo va delante y se maneja en Volumen.
    pub(super) fn fx_base(&self) -> usize {
        self.st.cfg.dsp.first().is_some_and(|d| d.key == kinamp_engine::LEVEL_KEY) as usize
    }

    pub(super) fn draw_fx_page(&mut self, cv: &mut Canvas, x0: i32, mut y: i32, cw: i32, z: f32) {
        let p = pal();
        let base = self.fx_base();
        if self.st.cfg.dsp.len() <= base {
            self.wrap(cv, tr("No hay plugins de efectos (dsp_*) instalados en la carpeta de plugins."), x0, y, cw, z, p.dim);
            return;
        }
        self.label_sz(cv, tr("Orden de proceso (de arriba abajo, después del EQ). Todo apagado = salida sin tocar."), x0, y, 18, z, p.dim, 12.0);
        y += 22;
        let n = self.st.cfg.dsp.len();
        let sel = self.prefs.fx_sel.clamp(base, n - 1);
        self.prefs.fx_sel = sel;
        let list = Rect::new(x0, y, cw, ROW * (n - base).min(LIST_MAX) as i32 + 4);
        cv.round_rect(list.scale(z), 4.0 * z, p.panel, p.panel);
        let rows: Vec<(String, bool, bool)> = self
            .st
            .cfg
            .dsp
            .iter()
            .map(|d| {
                let name = self.fx_info(&d.key).map(|(_, m)| tr(m.name).to_string()).unwrap_or_else(|| trf!("{} (no instalado)", d.key));
                (name, d.enabled, self.fx_info(&d.key).is_some())
            })
            .collect();
        for (i, (name, on, ok)) in rows.iter().enumerate().skip(base).take(LIST_MAX) {
            let ry = y + 2 + (i - base) as i32 * ROW;
            let r = Rect::new(x0 + 2, ry, cw - 4, ROW);
            if i == sel {
                cv.round_rect(r.scale(z), 3.0 * z, p.sel, p.sel);
            }
            self.check_box(cv, x0 + 8, ry + (ROW - 16) / 2, *on, z);
            self.push_hit(Kind::Prefs, Rect::new(x0 + 2, ry, 26, ROW), Hit::FxToggle(i));
            let t = self.ellipsize_right(name, (cw - 180) as f32, z);
            self.label_sz(cv, &t, x0 + 32, ry, ROW, z, if *ok { p.fg } else { p.dim }, 12.5);
            self.push_hit(Kind::Prefs, Rect::new(x0 + 30, ry, cw - 170, ROW), Hit::FxSel(i));
            self.button(cv, Kind::Prefs, Rect::new(x0 + cw - 132, ry + 2, 62, ROW - 4), tr("Subir"), z, i > base, Hit::FxUp(i));
            self.button(cv, Kind::Prefs, Rect::new(x0 + cw - 66, ry + 2, 62, ROW - 4), tr("Bajar"), z, i + 1 < n, Hit::FxDown(i));
        }
        y += list.h + 8;
        // Parámetros del seleccionado.
        let Some(d) = self.st.cfg.dsp.get(sel).cloned() else { return };
        let Some((_, m)) = self.fx_info(&d.key) else { return };
        self.label(cv, &trf!("{} — parámetros", tr(m.name)), x0, y, 24, z, p.fg);
        self.button(cv, Kind::Prefs, Rect::new(x0 + cw - 150, y, 150, 24), tr("Valores por defecto"), z, true, Hit::FxReset);
        y += 26;
        if !m.description.is_empty() {
            let lines = self.wrap_lines(tr(m.description), cw, 11.5);
            for (k, l) in lines.iter().take(2).enumerate() {
                self.label_sz(cv, l, x0, y + k as i32 * 15, 15, z, p.dim, 11.5);
            }
            y += 15 * lines.len().min(2) as i32 + 6;
        }
        let colw = (cw - 12) / 2;
        // Dos columnas; los desplegables ocupan la fila entera (sus textos son más largos).
        let mut cell = 0;
        for (j, s) in m.settings.iter().enumerate() {
            let wide = matches!(s.kind, SettingKind::Choice(_));
            if wide {
                cell += cell % 2;
            }
            let cx = x0 + cell % 2 * (colw + 12);
            let cy = y + cell / 2 * 30;
            cell += if wide { 2 } else { 1 };
            let v = d.params.get(s.key).cloned().unwrap_or_else(|| s.default.clone());
            let lw = 104;
            let lt = self.ellipsize_right(tr(s.label), (lw - 4) as f32, z);
            self.label_sz(cv, &lt, cx, cy, 26, z, p.fg, 12.0);
            // Ayuda del parámetro al pasar el ratón por la etiqueta.
            self.push_hit(Kind::Prefs, Rect::new(cx, cy, lw, 26), Hit::FxHelp(j));
            match &s.kind {
                SettingKind::Bool => {
                    self.check_box(cv, cx + lw, cy + 5, v == "true", z);
                    self.push_hit(Kind::Prefs, Rect::new(cx + lw - 4, cy, colw - lw, 26), Hit::FxNext(j));
                }
                SettingKind::Float { unit, .. } | SettingKind::Int { unit, .. } => {
                    self.stepper(cv, Kind::Prefs, cx + lw, cy, colw - lw, &format!("{v} {}", tr(unit)), z, Hit::FxPrev(j), Hit::FxNext(j))
                }
                SettingKind::Choice(o) => {
                    let cur = o.iter().position(|x| *x == v).unwrap_or(0);
                    let t = o.iter().map(|x| tr(x).to_string()).collect();
                    self.select(cv, Kind::Prefs, cx + lw, cy, 250, t, cur, z, |d| Hit::FxStep(j, d));
                }
                SettingKind::File { .. } | SettingKind::Dir => self.label_sz(cv, &v, cx + lw, cy, 26, z, p.dim, 11.5),
                SettingKind::Info => self.label_sz(cv, tr(&s.default), cx + lw, cy, 26, z, p.dim, 11.5),
                SettingKind::Action { .. } => {}
                SettingKind::Secret => {
                    let bw = 56;
                    self.label_sz(cv, &mask_secret(&v), cx + lw, cy, 26, z, if v.is_empty() { p.dim } else { p.fg }, 12.0);
                    self.button(cv, Kind::Prefs, Rect::new(cx + colw - 2 * bw - 4, cy, bw, 26), tr("Pegar"), z, true, Hit::FxPaste(j));
                    self.button(cv, Kind::Prefs, Rect::new(cx + colw - bw, cy, bw, 26), tr("Borrar"), z, !v.is_empty(), Hit::FxClear(j));
                }
            }
        }
        y += (cell + 1) / 2 * 30 + 4;
        if let Some(j) = self.prefs.fx_help
            && let Some(s) = m.settings.get(j)
        {
            let lines = self.wrap_lines(tr(s.help), cw, 11.5);
            for (k, l) in lines.iter().take(3).enumerate() {
                self.label_sz(cv, l, x0, y + k as i32 * 15, 15, z, p.dim, 11.5);
            }
        }
    }

    pub(super) fn fx_hit(&mut self, h: &Hit) {
        let n = self.st.cfg.dsp.len();
        match *h {
            Hit::FxLimiter => {
                self.st.cfg.fx_limiter = !self.st.cfg.fx_limiter;
                self.st.fx_apply();
            }
            Hit::FxCeil(d) => {
                let v = self.st.cfg.fx_ceiling + 0.1 * d as f64;
                self.st.cfg.fx_ceiling = (v.clamp(-6.0, 0.0) * 10.0).round() / 10.0;
                self.st.fx_apply();
            }
            Hit::FxSel(i) => {
                self.prefs.fx_sel = i;
                self.prefs.fx_help = None;
            }
            Hit::FxToggle(i) if i < n => {
                let d = &mut self.st.cfg.dsp[i];
                d.enabled = !d.enabled;
                let (on, key) = (d.enabled, d.key.clone());
                self.prefs.fx_sel = i;
                crate::dlog!("INFO", "efecto {key}: {}", if on { "activado" } else { "desactivado" });
                self.st.dsp_apply();
            }
            Hit::FxUp(i) if i > self.fx_base() && i < n => {
                self.st.cfg.dsp.swap(i, i - 1);
                self.prefs.fx_sel = i - 1;
                self.st.dsp_apply();
            }
            Hit::FxDown(i) if i + 1 < n => {
                self.st.cfg.dsp.swap(i, i + 1);
                self.prefs.fx_sel = i + 1;
                self.st.dsp_apply();
            }
            Hit::FxHelp(j) => self.prefs.fx_help = Some(j),
            Hit::FxPrev(j) | Hit::FxNext(j) | Hit::FxStep(j, _) => {
                let i = self.prefs.fx_sel;
                let Some(d) = self.st.cfg.dsp.get(i).cloned() else { return };
                let Some((_, m)) = self.fx_info(&d.key) else { return };
                let Some(s) = m.settings.get(j) else { return };
                let cur = d.params.get(s.key).cloned().unwrap_or_else(|| s.default.clone());
                let dir = match h {
                    Hit::FxStep(_, d) => *d,
                    Hit::FxNext(_) => 1,
                    _ => -1,
                };
                if let Some(v) = step_setting(s, &cur, dir) {
                    self.prefs.fx_help = Some(j);
                    self.st.dsp_param(i, s.key, v);
                }
            }
            Hit::FxPaste(j) | Hit::FxClear(j) => {
                let i = self.prefs.fx_sel;
                let Some(d) = self.st.cfg.dsp.get(i).cloned() else { return };
                let Some((_, m)) = self.fx_info(&d.key) else { return };
                let Some(s) = m.settings.get(j) else { return };
                let v = if matches!(h, Hit::FxPaste(_)) {
                    match crate::clip::text().map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && !t.contains(char::is_whitespace)) {
                        Some(t) => t,
                        None => {
                            self.st.msg(tr("COPIE LA CLAVE (SIN ESPACIOS) Y PULSE PEGAR"));
                            return;
                        }
                    }
                } else {
                    String::new()
                };
                self.prefs.fx_help = Some(j);
                self.st.dsp_param_secret(i, s.key, v);
            }
            Hit::FxReset => {
                let i = self.prefs.fx_sel;
                let Some(d) = self.st.cfg.dsp.get(i).cloned() else { return };
                let Some((_, m)) = self.fx_info(&d.key) else { return };
                // La clave no se borra con «Valores por defecto».
                for s in m.settings.iter().filter(|s| !matches!(s.kind, SettingKind::Secret)) {
                    self.st.dsp_param(i, s.key, s.default.clone());
                }
            }
            _ => {}
        }
        self.mark(Kind::Prefs);
    }
}

/// Clave enmascarada para mostrarla: solo los 4 últimos caracteres.
pub fn mask_secret(v: &str) -> String {
    let n = v.chars().count();
    if n == 0 {
        return tr("(sin definir)").into();
    }
    let tail: String = v.chars().skip(n.saturating_sub(4)).collect();
    format!("••••••{tail}")
}

/// Valor siguiente/anterior de un ajuste (`None` si el tipo no se recorre con flechas).
pub fn step_setting(s: &SettingDef, cur: &str, dir: i32) -> Option<String> {
    Some(match &s.kind {
        SettingKind::Bool => (cur != "true").to_string(),
        SettingKind::Choice(opts) if !opts.is_empty() => {
            let k = opts.iter().position(|o| o == cur).unwrap_or(0) as i32;
            opts[(k + dir).rem_euclid(opts.len() as i32) as usize].clone()
        }
        SettingKind::Int { min, max, step, .. } => {
            let c: i64 = cur.parse().unwrap_or(*min);
            (c + step * dir as i64).clamp(*min, *max).to_string()
        }
        SettingKind::Float { min, max, step, .. } => float_step(cur, *min, *max, *step, dir as f64),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_each_kind() {
        let f = SettingDef { key: "t", label: "", help: "", kind: SettingKind::Float { min: -60.0, max: 0.0, step: 0.5, unit: "dB" }, default: "-24.0".into() };
        assert_eq!(step_setting(&f, "-24.0", 1).as_deref(), Some("-23.5"));
        assert_eq!(step_setting(&f, "0.0", 1).as_deref(), Some("0.0"));
        let b = SettingDef { kind: SettingKind::Bool, ..f.clone() };
        assert_eq!(step_setting(&b, "false", 1).as_deref(), Some("true"));
        let c = SettingDef { kind: SettingKind::Choice(vec!["a".into(), "b".into()]), ..f };
        assert_eq!(step_setting(&c, "a", -1).as_deref(), Some("b"));
    }

    #[test]
    fn secret_masked() {
        assert_eq!(mask_secret(""), "(sin definir)");
        assert_eq!(mask_secret("abc"), "••••••abc");
        assert_eq!(mask_secret("0123456789abcdef"), "••••••cdef");
    }
}
