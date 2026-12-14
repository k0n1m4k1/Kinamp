//! Editor de etiquetas (desde la playlist: menú contextual o Alt+3): título, artista,
//! artista del álbum/grupo, álbum, año, pista, disco, género, compositor, comentario y
//! portada. Lectura/escritura con `lofty` (ID3v2 en MP3/WAV/AIFF, Vorbis comments en
//! FLAC/Ogg/Opus, MP4 en M4A, APE…). Formatos sin soporte (WMA, MIDI, MOD) se muestran
//! como no editables.

use std::path::{Path, PathBuf};

use kinamp_skin::Img;
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::Tag;

use super::prefs::Hit;
use super::text::TextField;
use super::{App, Kind};
use crate::gfx::{Canvas, Rect, with_alpha};
use crate::i18n::{n_, tr};
use crate::trf;

pub const TAGS_SIZE: (i32, i32) = (600, 430);
const COVER: i32 = 160;
/// Tope de una portada nueva (bytes).
const MAX_COVER: u64 = 16 << 20;

pub const FIELDS: [(&str, ItemKey); 10] = [
    (n_("Título"), ItemKey::TrackTitle),
    (n_("Artista"), ItemKey::TrackArtist),
    (n_("Artista del álbum / grupo"), ItemKey::AlbumArtist),
    (n_("Álbum"), ItemKey::AlbumTitle),
    (n_("Año"), ItemKey::RecordingDate),
    (n_("Pista"), ItemKey::TrackNumber),
    (n_("Disco"), ItemKey::DiscNumber),
    (n_("Género"), ItemKey::Genre),
    (n_("Compositor"), ItemKey::Composer),
    (n_("Comentario"), ItemKey::Comment),
];

#[derive(Default)]
pub struct TagUi {
    pub path: Option<PathBuf>,
    pub fields: Vec<TextField>,
    /// Valores leídos (para saber si hay cambios).
    pub orig: Vec<String>,
    /// Portada: datos y tipo MIME.
    pub cover: Option<(Vec<u8>, Option<MimeType>)>,
    pub cover_changed: bool,
    pub cover_img: Option<Img>,
    pub editable: bool,
    pub info: String,
    /// Aviso de cambios sin guardar ya mostrado (una segunda pulsación descarta).
    pub warned: bool,
}

/// Lee las etiquetas: (valores de FIELDS, portada, descripción del formato).
/// Carátula: bytes de la imagen y su tipo MIME.
pub type Cover = (Vec<u8>, Option<MimeType>);

pub fn read_tags(path: &Path) -> Result<(Vec<String>, Option<Cover>, String), String> {
    let f = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let kind = format!("{:?} · {} {:?}", f.file_type(), tr("etiqueta"), f.primary_tag_type());
    let tag = f.primary_tag().or_else(|| f.first_tag());
    let vals = FIELDS.iter().map(|(_, k)| tag.and_then(|t| t.get_string(k)).unwrap_or("").to_string()).collect();
    let cover = tag.and_then(|t| {
        let p = t.pictures().iter().find(|p| p.pic_type() == PictureType::CoverFront).or_else(|| t.pictures().first())?;
        Some((p.data().to_vec(), p.mime_type().cloned()))
    });
    Ok((vals, cover, kind))
}

/// Escribe las etiquetas en la etiqueta principal del formato (la crea si no existe).
/// Campos vacíos = se borran. `cover`: `Some(None)` = quitar portada; `None` = no tocar.
pub fn write_tags(path: &Path, vals: &[String], cover: Option<Option<(Vec<u8>, Option<MimeType>)>>) -> Result<(), String> {
    let mut f = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let tt = f.primary_tag_type();
    if f.primary_tag().is_none() {
        f.insert_tag(Tag::new(tt));
    }
    let tag = f.primary_tag_mut().ok_or(tr("sin etiqueta principal"))?;
    for ((_, k), v) in FIELDS.iter().zip(vals) {
        let v = v.trim();
        if v.is_empty() {
            tag.remove_key(k);
        } else {
            tag.insert_text(k.clone(), v.to_string());
        }
    }
    if let Some(c) = cover {
        tag.remove_picture_type(PictureType::CoverFront);
        if let Some((data, mime)) = c {
            tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, mime, None, data));
        }
    }
    tag.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Portada → miniatura `px`×`px` (ARGB, encajada conservando proporción).
fn thumb(data: &[u8], px: u32) -> Option<Img> {
    let img = image::load_from_memory(data).ok()?.thumbnail(px, px).to_rgba8();
    let (w, h) = img.dimensions();
    let mut out = Img::new(w, h, 0);
    for (x, y, p) in img.enumerate_pixels() {
        out.px[(y * w + x) as usize] = u32::from_be_bytes([p[3], p[0], p[1], p[2]]);
    }
    Some(out)
}

fn mime_of(p: &Path) -> Option<MimeType> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(MimeType::Jpeg),
        "png" => Some(MimeType::Png),
        "bmp" => Some(MimeType::Bmp),
        "gif" => Some(MimeType::Gif),
        _ => None,
    }
}

impl TagUi {
    pub fn dirty(&self) -> bool {
        self.cover_changed || self.fields.iter().zip(&self.orig).any(|(f, o)| f.text.trim() != o.trim())
    }
}

impl App {
    /// Abre el editor con la primera pista seleccionada (o la actual) de la playlist.
    pub fn open_tags(&mut self) {
        let p = {
            let pl = self.st.pl.lock().unwrap();
            pl.items.iter().find(|e| e.selected).or_else(|| pl.current.and_then(|i| pl.items.get(i))).map(|e| e.path.clone())
        };
        let Some(p) = p else {
            self.st.msg(tr("SELECCIONE UNA PISTA"));
            return;
        };
        self.tags_load(p);
        if let Some(w) = self.win(Kind::TagEd) {
            w.window.focus_window();
            self.mark(Kind::TagEd);
        } else {
            self.tags_pending = true;
        }
    }

    fn tags_load(&mut self, p: PathBuf) {
        let mut t = TagUi { path: Some(p.clone()), ..Default::default() };
        if kinamp_core::is_url(&p) {
            t.info = tr("Las URLs no tienen etiquetas editables").into();
        } else {
            match read_tags(&p) {
                Ok((vals, cover, kind)) => {
                    t.fields = vals.iter().map(|v| TextField::new(v)).collect();
                    t.orig = vals;
                    t.cover = cover;
                    t.editable = true;
                    t.info = kind;
                }
                Err(e) => t.info = trf!("No editable: {}", e),
            }
        }
        if t.fields.is_empty() {
            t.fields = vec![TextField::default(); FIELDS.len()];
            t.orig = vec![String::new(); FIELDS.len()];
        }
        let z = self.menu_scale();
        t.cover_img = t.cover.as_ref().and_then(|(d, _)| thumb(d, (COVER as f32 * z) as u32));
        self.tags = t;
        self.focus = None;
    }

    fn tags_save(&mut self) {
        let Some(p) = self.tags.path.clone() else { return };
        if !self.tags.editable {
            return;
        }
        if self.st.status.path.as_deref() == Some(p.as_path()) && self.st.playing() {
            self.tags.info = tr("Detenga la reproducción de esta pista para guardar (se reescribe el fichero)").into();
            return;
        }
        let vals: Vec<String> = self.tags.fields.iter().map(|f| f.text.clone()).collect();
        let cover = self.tags.cover_changed.then(|| self.tags.cover.clone());
        let t = std::time::Instant::now();
        match write_tags(&p, &vals, cover) {
            Ok(()) => {
                self.tags.orig = vals.iter().map(|v| v.trim().to_string()).collect();
                self.tags.cover_changed = false;
                self.tags.info = trf!("Guardado en {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
                // La playlist vuelve a leer los metadatos.
                self.st.info.cache.remove(&p);
                self.st.info.request(p);
                self.st.msg(tr("ETIQUETAS GUARDADAS"));
            }
            Err(e) => self.tags.info = trf!("Error al guardar: {}", e),
        }
    }

    /// Siguiente/anterior pista de la playlist (con aviso si hay cambios sin guardar).
    fn tags_step(&mut self, d: i32) {
        if self.tags.dirty() && !self.tags.warned {
            self.tags.warned = true;
            self.tags.info = tr("Hay cambios sin guardar: Guardar, o vuelva a pulsar para descartarlos").into();
            return;
        }
        let next = {
            let pl = self.st.pl.lock().unwrap();
            let cur = self.tags.path.as_ref().and_then(|p| pl.items.iter().position(|e| &e.path == p)).unwrap_or(0) as i32;
            let n = pl.items.len() as i32;
            (n > 0).then(|| pl.items[(cur + d).rem_euclid(n) as usize].path.clone())
        };
        if let Some(p) = next {
            self.tags_load(p);
        }
    }

    pub(super) fn tags_submit(&mut self, id: u8) {
        // Intro: siguiente campo; en el último, guardar.
        if (id as usize) + 1 < FIELDS.len() {
            self.focus = Some((Kind::TagEd, id + 1));
        } else {
            self.tags_save();
        }
    }

    pub(super) fn tags_hit(&mut self, h: Hit) {
        match h {
            Hit::TSave => self.tags_save(),
            Hit::TClose => {
                if self.tags.dirty() && !self.tags.warned {
                    self.tags.warned = true;
                    self.tags.info = tr("Hay cambios sin guardar: Guardar, o vuelva a pulsar para descartarlos").into();
                } else {
                    self.close_win(Kind::TagEd);
                }
            }
            Hit::TPrev => self.tags_step(-1),
            Hit::TNext => self.tags_step(1),
            Hit::TCoverSet => {
                if let Some(f) = rfd::FileDialog::new().add_filter(tr("Imagen"), &["jpg", "jpeg", "png", "bmp", "gif"]).pick_file() {
                    match std::fs::metadata(&f) {
                        Ok(m) if m.len() > MAX_COVER => self.tags.info = trf!("Imagen de {} MB: máximo {} MB", m.len() >> 20, MAX_COVER >> 20),
                        _ => match std::fs::read(&f) {
                            Ok(d) => {
                                let z = self.menu_scale();
                                self.tags.cover_img = thumb(&d, (COVER as f32 * z) as u32);
                                if self.tags.cover_img.is_none() {
                                    self.tags.info = tr("Formato de imagen no reconocido").into();
                                } else {
                                    self.tags.cover = Some((d, mime_of(&f)));
                                    self.tags.cover_changed = true;
                                }
                            }
                            Err(e) => self.tags.info = format!("{}: {e}", f.display()),
                        },
                    }
                }
            }
            Hit::TCoverDel => {
                self.tags.cover = None;
                self.tags.cover_img = None;
                self.tags.cover_changed = true;
            }
            _ => {}
        }
        self.mark(Kind::TagEd);
    }

    pub(super) fn draw_tags(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::TagEd).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::TagEd);
        let (w, h) = TAGS_SIZE;
        let c = self.gen_frame(cv, Kind::TagEd, tr("Etiquetas"), z, w, h);
        let st = self.gen_style();
        let k = Kind::TagEd;
        let name = self.tags.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let name = self.ellipsize_left(&name, (c.w - 16) as f32, z);
        self.label_sz(cv, &name, c.x + 8, c.y + 4, 18, z, st.win_fg, 12.0);
        let lw = 150;
        let fx = c.x + 8 + lw;
        let fw = c.w - 16 - lw - COVER - 16;
        let mut y = c.y + 28;
        let editable = self.tags.editable;
        for (i, (label, _)) in FIELDS.iter().enumerate() {
            self.label_sz(cv, tr(label), c.x + 8, y, 20, z, st.win_fg, 12.0);
            let f = self.tags.fields[i].clone();
            if editable {
                self.gen_field(cv, k, Rect::new(fx, y, fw, 20), i as u8, &f, "", z);
            } else {
                self.label_sz(cv, &f.text, fx, y, 20, z, with_alpha(st.win_fg, 140), 12.0);
            }
            y += 25;
        }
        // Portada.
        let cr = Rect::new(c.x + c.w - 8 - COVER, c.y + 28, COVER, COVER);
        cv.fill(cr.scale(z), st.divider);
        cv.fill(cr.shrink(1).scale(z), st.list_bg);
        match &self.tags.cover_img {
            Some(img) => {
                let s = cr.scale(z);
                let (dx, dy) = (s.x + (s.w - img.w as i32) / 2, s.y + (s.h - img.h as i32) / 2);
                cv.blit(img, Rect::new(0, 0, img.w as i32, img.h as i32), dx, dy, 255);
            }
            None => {
                let t = tr("Sin portada");
                let tw = self.text_w(t, z, 12.0);
                self.label_sz(cv, t, cr.x + (COVER - tw) / 2, cr.y, COVER, z, with_alpha(st.list_fg, 130), 12.0);
            }
        }
        let by = cr.y + COVER + 6;
        let has_cover = self.tags.cover.is_some();
        self.gen_button(cv, k, Rect::new(cr.x, by, (COVER - 6) / 2, 20), tr("Cambiar…"), z, editable, Hit::TCoverSet);
        self.gen_button(cv, k, Rect::new(cr.x + (COVER + 6) / 2, by, (COVER - 6) / 2, 20), tr("Quitar"), z, editable && has_cover, Hit::TCoverDel);
        if let Some((d, m)) = &self.tags.cover {
            let t = format!("{} · {} KB", m.as_ref().map(|m| m.as_str()).unwrap_or("?"), d.len().div_ceil(1024));
            self.label_sz(cv, &t, cr.x, by + 24, 16, z, with_alpha(st.win_fg, 160), 11.0);
        }
        // Pie: estado y botones.
        let fy = c.y + c.h - 52;
        let info = self.tags.info.clone();
        let info = self.ellipsize_left(&info, (c.w - 16) as f32, z);
        self.label_sz(cv, &info, c.x + 8, fy, 18, z, st.win_fg, 11.5);
        let by = c.y + c.h - 28;
        let dirty = self.tags.dirty();
        self.gen_button(cv, k, Rect::new(c.x + 8, by, 90, 20), tr("« Anterior"), z, true, Hit::TPrev);
        self.gen_button(cv, k, Rect::new(c.x + 104, by, 90, 20), tr("Siguiente »")
, z, true, Hit::TNext);
        self.gen_button(cv, k, Rect::new(c.x + c.w - 8 - 196, by, 90, 20), tr("Guardar"), z, editable && dirty, Hit::TSave);
        self.gen_button(cv, k, Rect::new(c.x + c.w - 8 - 100, by, 100, 20), tr("Cerrar"), z, true, Hit::TClose);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Escribe y relee etiquetas y portada en copias de MP3, FLAC, Ogg y WAV de testdata; el audio decodificado debe quedar idéntico (MD5 de ffmpeg) tras guardar.
    #[test]
    fn roundtrip_formats() {
        let dir = std::env::temp_dir().join(format!("kinamp-tags-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gen");
        // Portada PNG 2×2 generada aquí.
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 10, 10, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        for f in ["tone.mp3", "tone.flac", "tone.ogg", "tone.wav"] {
            let p = dir.join(f);
            std::fs::copy(src.join(f), &p).unwrap();
            let before = audio_bytes(&p);
            let vals: Vec<String> = FIELDS.iter().enumerate().map(|(i, (l, _))| match i {
                4 => "1999".into(),
                5 => "7".into(),
                6 => "1".into(),
                _ => format!("{l} ñ€"),
            }).collect();
            write_tags(&p, &vals, Some(Some((png.clone(), Some(MimeType::Png))))).unwrap();
            let (got, cover, kind) = read_tags(&p).unwrap();
            assert!(!before.is_empty() || audio_bytes(&p).is_empty());
            println!("{f}: {kind}; audio {before}; {} campos con valor; portada {:?} B", got.iter().filter(|v| !v.is_empty()).count(), cover.as_ref().map(|c| c.0.len()));
            assert_eq!(got[0], "Título ñ€", "{f}");
            assert_eq!(got[2], "Artista del álbum / grupo ñ€", "{f}");
            assert_eq!(got[4], "1999", "{f}");
            assert_eq!(cover.map(|c| c.0), Some(png.clone()), "{f}");
            // Borrar un campo y la portada.
            let mut v2 = vals.clone();
            v2[9].clear();
            write_tags(&p, &v2, Some(None)).unwrap();
            let (got, cover, _) = read_tags(&p).unwrap();
            assert!(got[9].is_empty() && cover.is_none(), "{f}");
            assert_eq!(audio_bytes(&p), before, "{f}: el audio cambió");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Huella del audio decodificado (MD5 de ffmpeg); vacía si ffmpeg no está.
    fn audio_bytes(p: &Path) -> String {
        let o = std::process::Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-i"]).arg(p).args(["-map", "0:a", "-f", "md5", "-"]).output();
        o.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    }
}
