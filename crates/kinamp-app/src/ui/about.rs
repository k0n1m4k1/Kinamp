//! «Acerca de Kinamp»: se abre desde el logo de la esquina inferior derecha de la ventana
//! principal (como en Winamp 2.x) o desde el menú de opciones.

use kinamp_skin::Img;

use super::prefs::Hit;
use super::{App, Kind};
use crate::gfx::{Rect, with_alpha};
use crate::gfx::Canvas;
use crate::i18n::tr;
use crate::trf;

pub const ABOUT_SIZE: (i32, i32) = (440, 270);
/// Lado del logo en unidades (×`zs` en píxeles).
const LOGO: i32 = 128;
pub const AUTHOR: &str = "k0n1m4k1";
/// Repositorio del proyecto (enlace de «@k0n1m4k1» en el diálogo).
pub const REPO: &str = "https://github.com/k0n1m4k1/Kinamp";
pub const YEAR: &str = "2026";

/// Logo embebido (assets/kinamp.png) a `px`×`px`, en ARGB con alfa sin premultiplicar.
fn logo(px: u32) -> Option<Img> {
    let rgba = crate::icon::rgba(px)?;
    let mut out = Img::new(px, px, 0);
    for (i, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
        out.px[i] = u32::from_be_bytes([p[3], p[0], p[1], p[2]]);
    }
    Some(out)
}

impl App {
    pub fn open_about(&mut self) {
        if let Some(w) = self.win(Kind::About) {
            w.window.focus_window();
            self.mark(Kind::About);
        } else {
            self.about_pending = true;
        }
    }

    pub(super) fn draw_about(&mut self, cv: &mut Canvas) {
        let k = Kind::About;
        let z = self.win(k).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != k);
        let (w, h) = ABOUT_SIZE;
        let c = self.gen_frame(cv, k, tr("Acerca de Kinamp"), z, w, h);
        let st = self.gen_style();
        // Logo (caché por tamaño en píxeles: cambia con la escala del monitor).
        let px = (LOGO as f32 * z).round() as u32;
        if self.about_logo.as_ref().is_none_or(|i| i.w != px) {
            self.about_logo = logo(px);
        }
        let lx = c.x + 16;
        let ly = c.y + 16;
        if let Some(img) = &self.about_logo {
            let r = Rect::new(lx, ly, LOGO, LOGO).scale(z);
            cv.blit(img, Rect::new(0, 0, img.w as i32, img.h as i32), r.x, r.y, 255);
        }
        // Texto a la derecha del logo.
        let tx = lx + LOGO + 20;
        let mut y = ly + 4;
        self.label_sz(cv, "KINAMP", tx, y, 34, z, st.win_fg, 28.0);
        y += 38;
        self.label_sz(cv, &trf!("Versión {}", env!("CARGO_PKG_VERSION")), tx, y, 20, z, st.win_fg, 14.0);
        y += 24;
        self.label_sz(cv, &format!("© {YEAR}"), tx, y, 20, z, st.win_fg, 14.0);
        // «@k0n1m4k1»: enlace al repositorio, con el mismo color y letra que el resto de la
        // línea; solo un subrayado tenue lo indica (clic = navegador).
        let at = format!("@{AUTHOR}");
        let ax = tx + self.text_w(&format!("© {YEAR} "), z, 14.0);
        let aw = self.text_w(&at, z, 14.0);
        let link = st.win_fg;
        self.label_sz(cv, &at, ax, y, 20, z, link, 14.0);
        cv.fill(Rect::new(ax, y + 17, aw, 1).scale(z), with_alpha(link, 90));
        self.push_hit(k, Rect::new(ax, y, aw, 20), Hit::AboutRepo);
        y += 22;
        self.label_sz(cv, "github.com/k0n1m4k1/Kinamp", tx, y, 16, z, with_alpha(st.win_fg, 140), 10.5);
        y += 24;
        let dim = with_alpha(st.win_fg, 160);
        self.label_sz(cv, tr("Reproductor de audio en Rust"), tx, y, 18, z, dim, 12.0);
        y += 18;
        self.label_sz(cv, tr("para Windows, Linux y macOS"), tx, y, 18, z, dim, 12.0);
        // Pie: plataforma y plugins cargados.
        let reg = &self.st.reg;
        let plug = trf!("Plugins: {} de entrada · {} de salida · {} de efectos", reg.inputs.len(), reg.outputs.len(), reg.dsps.len());
        let plat = format!("{} {} · {}", std::env::consts::OS, std::env::consts::ARCH, if cfg!(debug_assertions) { "debug" } else { "release" });
        let fy = c.y + c.h - 72;
        self.label_sz(cv, &plug, c.x + 16, fy, 18, z, dim, 11.5);
        self.label_sz(cv, &plat, c.x + 16, fy + 18, 18, z, dim, 11.5);
        let by = c.y + c.h - 30;
        self.gen_button(cv, k, Rect::new(c.x + c.w - 16 - 100, by, 100, 22), tr("Cerrar"), z, true, Hit::Close);
    }
}
