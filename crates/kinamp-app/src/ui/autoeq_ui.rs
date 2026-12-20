//! Preferencias → Ecualizador: buscar el modelo de auriculares en AutoEq y aplicar su corrección
//! al ecualizador paramétrico (también desde un fichero de filtros). Ver [`crate::autoeq`].

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use super::prefs::{Hit, pal};
use super::text::{FieldKey, TextField};
use super::{App, Kind};
use crate::autoeq::{self, Curve, Model};
use crate::config::UserPreset;
use crate::gfx::{Canvas, Rect};
use crate::i18n::tr;
use crate::trf;

/// Resultados a la vista: con más, se pide afinar la búsqueda.
const ROWS: usize = 6;
const ROW: i32 = 24;

enum Job {
    Index(Result<Vec<Model>, String>),
    Curve(String, Result<Curve, String>),
}

#[derive(Default)]
pub struct AutoEqUi {
    pub field: TextField,
    index: Option<Arc<Vec<Model>>>,
    hits: Vec<usize>,
    rx: Option<Receiver<Job>>,
    note: String,
}

impl App {
    pub(super) fn autoeq_busy(&self) -> bool {
        self.autoeq.rx.is_some()
    }

    pub(super) fn draw_autoeq(&mut self, cv: &mut Canvas, x0: i32, mut y: i32, cw: i32, z: f32) -> i32 {
        let p = pal();
        self.label(cv, tr("Corrección de auriculares (AutoEq)"), x0, y, 24, z, p.fg);
        y += 28;
        let (bw, fw) = (90, 150);
        let r = Rect::new(x0, y, cw - bw - fw - 16, 28);
        let f = std::mem::take(&mut self.autoeq.field);
        self.gen_field(cv, Kind::Prefs, r, 0, &f, tr("Marca y modelo"), z);
        self.autoeq.field = f;
        let busy = self.autoeq_busy();
        self.button(cv, Kind::Prefs, Rect::new(r.x + r.w + 8, y, bw, 28), tr("Buscar"), z, !busy, Hit::AeqSearch);
        self.button(cv, Kind::Prefs, Rect::new(x0 + cw - fw, y, fw, 28), tr("Desde fichero…"), z, !busy, Hit::AeqFile);
        y += 34;
        let shown = self.autoeq.hits.len().min(ROWS);
        if let Some(ix) = self.autoeq.index.clone()
            && shown > 0
        {
            let list = Rect::new(x0, y, cw, ROW * shown as i32 + 4);
            cv.round_rect(list.scale(z), 4.0 * z, p.panel, p.panel);
            let cursor = self.win(Kind::Prefs).map(|w| w.cursor).unwrap_or_default();
            for k in 0..shown {
                let m = &ix[self.autoeq.hits[k]];
                let rr = Rect::new(x0 + 2, y + 2 + k as i32 * ROW, cw - 4, ROW);
                if rr.contains(cursor.0 as i32, cursor.1 as i32) {
                    cv.round_rect(rr.scale(z), 3.0 * z, p.sel, p.sel);
                }
                let src = trf!("medido por {}", m.source);
                let sw = self.text_w(&src, z, 12.0).min(cw / 2);
                let name = self.ellipsize_right(&m.name, (cw - sw - 36) as f32, z);
                self.label_sz(cv, &name, x0 + 10, rr.y, ROW, z, p.fg, 13.0);
                self.label_sz(cv, &src, x0 + cw - sw - 10, rr.y, ROW, z, p.dim, 12.0);
                self.push_hit(Kind::Prefs, rr, Hit::AeqPick(k));
            }
            y += list.h + 6;
        }
        let more = self.autoeq.hits.len() - shown;
        let note = if !self.autoeq.note.is_empty() {
            self.autoeq.note.clone()
        } else if more > 0 {
            trf!("y {} más: escriba algo más del modelo", more)
        } else {
            tr("Busque sus auriculares y pulse el modelo: su corrección pasa al ecualizador y queda como preset. Descarga las medidas de GitHub solo al buscar.").to_string()
        };
        let n = self.wrap_lines(&note, cw, 12.0).len() as i32;
        self.wrap(cv, &note, x0, y, cw, z, p.dim);
        // Región vacía: la página mide su alto por las regiones activas.
        self.push_hit(Kind::Prefs, Rect::new(x0, y, 0, n * 18), Hit::AeqSearch);
        y + n * 18 + 12
    }

    pub(super) fn autoeq_key(&mut self, r: FieldKey) {
        match r {
            FieldKey::Submit => self.autoeq_search(),
            FieldKey::Cancel => self.focus = None,
            // Con el índice ya cargado, se busca mientras se escribe.
            FieldKey::Edited if self.autoeq.index.is_some() => self.autoeq_filter(),
            _ => {}
        }
        self.prefs.want_fit = true;
        self.mark(Kind::Prefs);
    }

    fn autoeq_filter(&mut self) {
        let a = &mut self.autoeq;
        let Some(ix) = &a.index else { return };
        a.hits = autoeq::search(ix, &a.field.text);
        a.note = if a.hits.is_empty() && !a.field.text.trim().is_empty() { tr("Ningún modelo coincide. Pruebe con menos palabras.").into() } else { String::new() };
    }

    pub(super) fn autoeq_search(&mut self) {
        if self.autoeq.field.text.trim().is_empty() || self.autoeq_busy() {
            return;
        }
        if self.autoeq.index.is_some() {
            self.autoeq_filter();
        } else {
            self.autoeq_job(|| Job::Index(autoeq::index()));
            self.autoeq.note = tr("Descargando la lista de auriculares…").into();
        }
    }

    fn autoeq_job(&mut self, f: impl FnOnce() -> Job + Send + 'static) {
        let (tx, rx) = channel();
        self.autoeq.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
    }

    pub(super) fn autoeq_hit(&mut self, h: &Hit) {
        match *h {
            Hit::AeqSearch => self.autoeq_search(),
            Hit::AeqPick(k) => {
                let Some(m) = self.autoeq.hits.get(k).and_then(|&i| self.autoeq.index.as_ref()?.get(i)).cloned() else { return };
                if self.autoeq_busy() {
                    return;
                }
                self.autoeq.note = trf!("Descargando la corrección de {}…", m.name);
                self.autoeq_job(move || Job::Curve(m.name.clone(), autoeq::curve(&m)));
            }
            Hit::AeqFile => {
                if let Some(f) = rfd::FileDialog::new().add_filter("ParametricEQ", &["txt"]).pick_file() {
                    let name = f.file_stem().map(|s| s.to_string_lossy().replace(" ParametricEQ", "")).unwrap_or_default();
                    let r = std::fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| autoeq::parse(&t).ok_or_else(|| tr("ese fichero no tiene filtros de AutoEq ni de Equalizer APO").into()));
                    self.autoeq_apply(name, r);
                }
            }
            _ => {}
        }
        self.prefs.want_fit = true;
        self.mark(Kind::Prefs);
    }

    pub(super) fn autoeq_tick(&mut self) {
        let Some(rx) = &self.autoeq.rx else { return };
        let job = match rx.try_recv() {
            Ok(j) => j,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.autoeq.rx = None;
                return;
            }
        };
        self.autoeq.rx = None;
        match job {
            Job::Index(Ok(v)) => {
                self.autoeq.index = Some(Arc::new(v));
                self.autoeq_filter();
            }
            Job::Index(Err(e)) => self.autoeq.note = trf!("No se pudo descargar la lista: {}", e),
            Job::Curve(name, r) => self.autoeq_apply(name, r),
        }
        self.prefs.want_fit = true;
        self.mark(Kind::Prefs);
    }

    /// Curva nueva en el ecualizador, encendido, y guardada como preset. La que hubiera, si no
    /// estaba guardada, queda en «Antes de AutoEq».
    fn autoeq_apply(&mut self, name: String, r: Result<Curve, String>) {
        let c = match r {
            Ok(c) => c,
            Err(e) => {
                self.autoeq.note = trf!("No se pudo leer la corrección: {}", e);
                return;
            }
        };
        let old = self.st.cfg.eq.clone();
        let save = |v: &mut Vec<UserPreset>, name: String, eq: kinamp_dsp::EqParams| match v.iter_mut().find(|p| p.name == name) {
            Some(p) => p.eq = eq,
            None => v.push(UserPreset { name, eq }),
        };
        let flat = old.bands.iter().all(|b| b.kind.has_gain() && b.gain_db == 0.0);
        if !flat && !self.st.cfg.presets.iter().any(|p| p.eq.bands == old.bands) {
            save(&mut self.st.cfg.presets, tr("Antes de AutoEq").into(), old.clone());
        }
        let eq = kinamp_dsp::EqParams { enabled: true, preamp_db: c.preamp, bands: c.bands, ..old };
        save(&mut self.st.cfg.presets, name.clone(), eq.clone());
        self.st.set_eq(eq);
        self.st.flush_eq(true);
        self.band_sel = 0;
        self.autoeq.note = trf!("Aplicada la corrección de {}. Está en PRESETS, en el ecualizador.", name);
        self.st.msg(format!("EQ: {}", name.to_uppercase()));
        self.mark(Kind::Eq);
        self.mark(Kind::Band);
    }
}
