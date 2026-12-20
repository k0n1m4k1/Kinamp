//! Aviso de cambio de pista («toast»): ventana sin marco en una esquina del área de trabajo
//! del monitor de la ventana principal, con portada, título en negrita, artista · álbum y
//! duración/formato. Fundido de entrada y salida; no roba el foco; clic = traer Kinamp al
//! frente y cerrarlo; con el puntero encima no se va.
//!
//! - Windows: `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED` (sin foco, sin Alt+Tab
//!   ni barra de tareas), opacidad con `SetLayeredWindowAttributes`, esquinas redondeadas y
//!   borde de DWM (Windows 11; en Windows 10 la llamada falla sin efecto: esquinas rectas).
//! - Linux: Kinamp fuerza X11 (`run`: también bajo Wayland va por XWayland), así que la
//!   posición se respeta; X11 sin compositor no tiene opacidad por ventana en winit →
//!   deslizamiento corto (24 px) en vez de fundido; tipo de ventana `Notification`.
//!
//! Coste: un dibujado por aviso (contenido estático) + cambios de opacidad (sin redibujar)
//! a 60 Hz solo durante los fundidos (180 + 320 ms); durante la espera, 0 trabajo
//! (despertar único al vencer el plazo). Nada toca el hilo de audio.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kinamp_skin::Img;
use winit::event_loop::ActiveEventLoop;

use super::state::ToastEv;
use super::{App, Kind};
use crate::gfx::{Canvas, Color, Font, Rect, lerp_color};
use crate::i18n::{n_, tr};

/// Tamaño en unidades (× factor DPI del sistema).
pub const TOAST_SIZE: (i32, i32) = (360, 92);
const PAD: i32 = 12;
const COVER: i32 = TOAST_SIZE.1 - 2 * PAD;
const FADE_IN: f32 = 0.18;
const FADE_OUT: f32 = 0.32;
/// Margen respecto al borde del área de trabajo (unidades).
const MARGIN: i32 = 12;
/// Títulos en vivo de emisoras: como mucho un aviso nuevo cada 10 s (las hay que rotan el
/// título cada pocos segundos con anuncios o «ahora en antena»). El último pendiente se
/// muestra al cumplirse el plazo.
const TITLE_MIN_GAP: Duration = Duration::from_secs(10);
/// Espera máxima a los metadatos de una pista nueva antes de mostrar el nombre de fichero.
const INFO_WAIT: Duration = Duration::from_millis(1500);

pub const CORNERS: [&str; 4] = [n_("Abajo a la derecha"), n_("Abajo a la izquierda"), n_("Arriba a la derecha"), n_("Arriba a la izquierda")];

struct Content {
    path: PathBuf,
    caption: &'static str,
    title: String,
    line2: String,
    line3: String,
    cover: Option<Arc<[u8]>>,
    /// Portada decodificada al tamaño en px de la ventana actual (y ese tamaño).
    cover_img: Option<(Img, i32)>,
}

#[derive(Default)]
pub struct ToastUi {
    content: Option<Content>,
    /// Inicio del fundido de entrada (se reinicia al actualizar el contenido o con el
    /// puntero encima).
    shown_at: Option<Instant>,
    pub hover: bool,
    spawn: bool,
    /// Último nivel aplicado (0–255) para no repetir llamadas al sistema.
    applied: Option<u8>,
    /// Posición final (sin desplazamiento de la animación), px físicos.
    home: (i32, i32),
    /// Pista nueva a la espera de metadatos.
    pending_track: Option<(PathBuf, Instant)>,
    /// Último título en vivo retenido por el límite de frecuencia.
    pending_title: Option<(PathBuf, String)>,
    last_title_at: Option<Instant>,
    last_title: Option<(PathBuf, String)>,
    /// Nombre de la emisora (al empezar el stream, antes de los títulos en vivo).
    station: Option<(PathBuf, String)>,
    bold: Option<Font>,
    bold_tried: bool,
    /// Carga de la negrita en segundo plano (≈ 28 ms medidos en el primer dibujo si no).
    bold_job: Option<std::thread::JoinHandle<Option<Font>>>,
}

impl ToastUi {
    /// Precarga la fuente negrita en un hilo (al arrancar, si el aviso está activado).
    pub fn preload(&mut self) {
        if self.bold_job.is_none() && !self.bold_tried {
            self.bold_job = std::thread::Builder::new().name("toast-font".into()).spawn(bold_font).ok();
        }
    }
}

/// Curva suave 0→1 (smoothstep).
fn ease(a: f32) -> f32 {
    let a = a.clamp(0.0, 1.0);
    a * a * (3.0 - 2.0 * a)
}

/// Opacidad (0–1) a los `t` s de aparecer con `hold` s de espera; `None` = terminado.
pub fn level_at(t: f32, hold: f32) -> Option<f32> {
    if t < FADE_IN {
        Some(ease(t / FADE_IN))
    } else if t < FADE_IN + hold {
        Some(1.0)
    } else if t < FADE_IN + hold + FADE_OUT {
        Some(ease(1.0 - (t - FADE_IN - hold) / FADE_OUT))
    } else {
        None
    }
}

fn fmt_dur(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// «44,1 kHz» / «48 kHz» (coma decimal).
fn fmt_khz(hz: u32) -> String {
    if hz.is_multiple_of(1000) { format!("{} kHz", hz / 1000) } else { format!("{:.1} kHz", hz as f64 / 1000.0).replace('.', ",") }
}

/// Título en vivo «Artista - Canción» → (canción, artista). Sin separador: (todo, "").
pub fn split_live(t: &str) -> (String, String) {
    match t.split_once(" - ") {
        Some((a, s)) if !a.trim().is_empty() && !s.trim().is_empty() => (s.trim().into(), a.trim().into()),
        _ => (t.trim().into(), String::new()),
    }
}

fn host_of(p: &Path) -> String {
    let s = p.to_string_lossy();
    let rest = s.split_once("://").map(|x| x.1).unwrap_or(&s);
    rest.split(['/', '?', ':']).next().unwrap_or(rest).to_string()
}

/// Portada recortada a cuadrado de `px` con esquinas redondeadas (radio `r` px) en el alfa.
fn cover_img(data: &[u8], px: u32, r: f32) -> Option<Img> {
    let img = image::load_from_memory(data).ok()?.resize_to_fill(px, px, image::imageops::FilterType::Triangle).to_rgba8();
    let (w, h) = img.dimensions();
    let mut out = Img::new(w, h, 0);
    for (x, y, p) in img.enumerate_pixels() {
        let cx = (x as f32 + 0.5).min(w as f32 - x as f32 - 0.5);
        let cy = (y as f32 + 0.5).min(h as f32 - y as f32 - 0.5);
        let cov = if cx < r && cy < r { (r - ((r - cx).powi(2) + (r - cy).powi(2)).sqrt() + 0.5).clamp(0.0, 1.0) } else { 1.0 };
        out.px[(y * w + x) as usize] = u32::from_be_bytes([(p[3] as f32 * cov) as u8, p[0], p[1], p[2]]);
    }
    Some(out)
}

fn bold_font() -> Option<Font> {
    let paths: &[&str] = if cfg!(windows) {
        &["segoeuib.ttf", "tahomabd.ttf", "arialbd.ttf"]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/Library/Fonts/Arial Bold.ttf",
        ]
    };
    let dir = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    paths.iter().find_map(|p| if cfg!(windows) { Font::load(&dir.join(p)) } else { Font::load(Path::new(p)) })
}

fn debug_toast() -> bool {
    std::env::var_os("KINAMP_DEBUG_TOAST").is_some()
}

impl App {
    /// ¿Se puede mostrar un aviso ahora? Activado, sin conversión a disco (sin sonido, más
    /// rápida que el tiempo real: un aviso por fichero sería ruido) y sin Kinamp en primer
    /// plano (el usuario ya lo está viendo). En capturas solo con `KINAMP_DEBUG_TOAST`.
    fn toast_allowed(&self) -> bool {
        if debug_toast() {
            return true;
        }
        if !self.st.cfg.toast || self.st.converting() || self.shot.is_some() {
            return false;
        }
        let main_visible = self.win(Kind::Main).is_some_and(|w| w.shown && !w.window.is_minimized().unwrap_or(false));
        !(main_visible && self.any_focused())
    }

    /// Metadatos de `path`: los del motor si es la que suena, si no los de la caché de la lista.
    fn track_info(&self, path: &Path) -> Option<kinamp_core::TrackInfo> {
        if self.st.status.path.as_deref() == Some(path)
            && let Some(i) = &self.st.status.info
        {
            return Some(i.clone());
        }
        self.st.info.cache.get(path).cloned()
    }

    fn content_for_track(&mut self, path: &Path) -> Content {
        let info = self.track_info(path).unwrap_or_default();
        let live = kinamp_core::is_url(path) && info.duration.is_none();
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let nonempty = |s: &Option<String>| s.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
        if live {
            let pl_title = self.st.pl.lock().unwrap().items.iter().find(|e| e.path == path).map(|e| e.title.clone()).filter(|t| !t.is_empty());
            let station = nonempty(&info.title).or(nonempty(&info.album)).or(pl_title).unwrap_or_else(|| host_of(path));
            self.toast.station = Some((path.to_path_buf(), station.clone()));
            let mut l3 = vec![tr("En directo").to_string()];
            if !info.codec.is_empty() {
                l3.push(info.codec.clone());
            }
            if let Some(b) = info.bitrate_kbps {
                l3.push(format!("{b} kbit/s"));
            }
            return Content {
                path: path.to_path_buf(),
                caption: "Radio",
                title: station,
                line2: host_of(path),
                line3: l3.join(" · "),
                cover: info.cover.map(|c| c.data),
                cover_img: None,
            };
        }
        // Lo que falte, de la ficha guardada (petición automática o «Completar datos»).
        let (card, saved) = super::info_win::naming(path, &info, false, None).ask.cached();
        let card = card.unwrap_or_default();
        let some = |s: &String| Some(s.clone()).filter(|s| !s.is_empty());
        let artist = nonempty(&info.artist).or(nonempty(&info.album_artist));
        let named = if artist.is_none() && !card.artist.is_empty() { some(&card.title) } else { None };
        let title = named.or(nonempty(&info.title)).unwrap_or(stem);
        let line2 = [artist.or(some(&card.artist)), nonempty(&info.album).or(some(&card.album))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let mut l3 = Vec::new();
        if let Some(d) = info.duration {
            l3.push(fmt_dur(d));
        }
        if !info.codec.is_empty() {
            l3.push(info.codec.clone());
        }
        if info.sample_rate > 0 {
            l3.push(fmt_khz(info.sample_rate));
        }
        if let Some(y) = nonempty(&info.date).or(some(&card.date)) {
            l3.push(y.chars().take(4).collect());
        }
        let folder = if info.cover.is_some() || kinamp_core::is_url(path) { None } else { self.info_folder(path) };
        let cover = info.cover.map(|c| c.data).or(folder).or(saved.map(Arc::from));
        Content { path: path.to_path_buf(), caption: tr("Ahora suena"), title, line2, line3: l3.join(" · "), cover, cover_img: None }
    }

    fn content_for_title(&mut self, path: &Path, t: &str) -> Content {
        let mut c = match self.toast.content.take().filter(|c| c.path == path) {
            Some(c) => c,
            None => self.content_for_track(path),
        };
        let station = self.toast.station.as_ref().filter(|s| s.0 == path).map(|s| s.1.clone()).unwrap_or_else(|| host_of(path));
        let (song, artist) = split_live(t);
        // La portada de la canción, si se conoce; si no, la imagen de la emisora.
        let ask = crate::musicbrainz::Ask { title: song.clone(), artist: artist.clone(), ..Default::default() };
        c.cover = ask.cached().1.map(Arc::from).or_else(|| self.track_info(path).and_then(|i| i.cover).map(|c| c.data));
        c.cover_img = None;
        c.caption = tr("Radio · ahora suena");
        c.title = song;
        c.line2 = if artist.is_empty() { station } else { format!("{artist} · {station}") };
        c
    }

    /// Aviso de error: «uri: uri: motivo. detalle» → título = primera frase del motivo.
    fn content_for_error(&self, s: &str) -> Content {
        let mut msg = s.trim();
        // Quitar los prefijos «ruta: » repetidos (motor y plugin anteponen la pista).
        while let Some(i) = msg.find(": ") {
            let head = &msg[..i];
            if head.contains("://") || head.starts_with("spotify:") || head.contains(['\\', '/']) {
                msg = msg[i + 2..].trim_start();
            } else {
                break;
            }
        }
        let (title, rest) = match msg.find(". ") {
            Some(i) => (msg[..i].to_string(), msg[i + 2..].to_string()),
            None => (msg.to_string(), String::new()),
        };
        let hint = if self.st.cfg.debug_log { tr("Detalle en el registro de depuración (carpeta logs)") } else { tr("Más detalle: Preferencias → General → Registro de depuración") };
        Content { path: PathBuf::new(), caption: "Error", title, line2: rest, line3: hint.into(), cover: None, cover_img: None }
    }

    /// Consume los sucesos de `State` y decide qué mostrar.
    pub(super) fn toast_events(&mut self) {
        let evs = std::mem::take(&mut self.st.toast_ev);
        for e in evs {
            match e {
                ToastEv::Track(p) => {
                    self.toast.pending_title = None;
                    self.toast.last_title = None;
                    self.toast.pending_track = Some((p, Instant::now()));
                }
                ToastEv::Title(p, t) => {
                    if t.trim().is_empty() || self.toast.last_title.as_ref().is_some_and(|(lp, lt)| *lp == p && *lt == t) {
                        continue;
                    }
                    self.toast.pending_title = Some((p, t));
                }
                ToastEv::Notice(caption, title, line2, line3) => {
                    // Lo ha pedido el usuario: se muestra también con la ventana enfocada.
                    if (self.st.cfg.toast || debug_toast()) && self.shot.is_none() {
                        self.toast_show(Content { path: PathBuf::new(), caption, title, line2, line3, cover: None, cover_img: None });
                    }
                }
                ToastEv::Error(s) => {
                    // Con la ventana enfocada también: un error no se ve en la marquesina.
                    if (self.st.cfg.toast || debug_toast()) && !self.st.converting() && self.shot.is_none() {
                        let c = self.content_for_error(&s);
                        self.toast_show(c);
                    }
                }
            }
        }
        let now = Instant::now();
        // Pista nueva: con metadatos (o tras INFO_WAIT, con lo que haya).
        if let Some((p, t0)) = self.toast.pending_track.clone() {
            let ready = self.track_info(&p).is_some() || now.duration_since(t0) >= INFO_WAIT;
            if ready {
                self.toast.pending_track = None;
                if self.toast_allowed() {
                    let c = self.content_for_track(&p);
                    self.toast_show(c);
                } else if kinamp_core::is_url(&p) {
                    // Sin aviso, pero el nombre de la emisora sirve a los títulos en vivo.
                    let _ = self.content_for_track(&p);
                }
            }
        }
        // Título en vivo: en el aviso visible de la misma emisora se actualiza en el acto;
        // si no, uno nuevo como mucho cada TITLE_MIN_GAP.
        if self.toast.pending_track.is_none()
            && let Some((p, t)) = self.toast.pending_title.clone()
        {
            let visible_same = self.win(Kind::Toast).is_some() && self.toast.content.as_ref().is_some_and(|c| c.path == p);
            let gap_ok = self.toast.last_title_at.is_none_or(|t0| now.duration_since(t0) >= TITLE_MIN_GAP);
            if self.st.status.path.as_deref() != Some(p.as_path()) {
                self.toast.pending_title = None; // la emisora ya no suena
            } else if visible_same || gap_ok {
                self.toast.pending_title = None;
                self.toast.last_title = Some((p.clone(), t.clone()));
                if self.toast_allowed() {
                    self.toast.last_title_at = Some(now);
                    let c = self.content_for_title(&p, &t);
                    self.toast_show(c);
                }
            }
        }
    }

    /// Llegaron los datos de lo que suena: si el aviso sigue a la vista, se completa.
    pub(super) fn toast_refresh(&mut self, path: &Path) {
        let Some(old) = self.toast.content.as_ref().filter(|c| c.path == path).map(|c| (c.cover.clone(), c.line2.clone())) else { return };
        let c = match self.toast.last_title.clone().filter(|(p, _)| p == path) {
            Some((p, t)) => self.content_for_title(&p, &t),
            None => self.content_for_track(path),
        };
        if c.cover.as_deref() != old.0.as_deref() || c.line2 != old.1 {
            self.toast_show(c);
        } else {
            self.toast.content = Some(c);
        }
    }

    fn toast_show(&mut self, c: Content) {
        if std::env::var_os("KINAMP_TIMING").is_some() {
            eprintln!("aviso: {} | {} | {} | portada {:?} B", c.title, c.line2, c.line3, c.cover.as_ref().map(|d| d.len()));
        }
        self.toast.content = Some(c);
        if self.win(Kind::Toast).is_some() {
            // Ya visible: contenido nuevo sin volver a fundir.
            self.toast.shown_at = Some(Instant::now() - Duration::from_secs_f32(FADE_IN));
            self.mark(Kind::Toast);
        } else {
            self.toast.spawn = true;
        }
    }

    pub(super) fn toast_close(&mut self) {
        self.close_win(Kind::Toast);
        self.toast.content = None;
        self.toast.shown_at = None;
        self.toast.applied = None;
        self.toast.hover = false;
    }

    /// Clic en el aviso: Kinamp al frente (como el icono de la bandeja) y fuera el aviso.
    pub(super) fn toast_click(&mut self, left: bool) {
        self.toast_close();
        if left {
            self.act(super::Action::Restore);
        }
    }

    fn toast_pos(&self, el: &ActiveEventLoop, pw: i32, ph: i32, zs: f32) -> (i32, i32) {
        let wa = self.win(Kind::Main).and_then(|w| plat::work_area(&w.window)).or_else(|| {
            let m = self.win(Kind::Main).and_then(|w| w.window.current_monitor()).or_else(|| el.primary_monitor())?;
            let (p, s) = (m.position(), m.size());
            Some((p.x, p.y, p.x + s.width as i32, p.y + s.height as i32))
        });
        let (l, t, r, b) = wa.unwrap_or((0, 0, 1280, 720));
        let m = (MARGIN as f32 * zs).round() as i32;
        let corner = if debug_toast() { 0 } else { self.st.cfg.toast_corner };
        let x = if corner % 2 == 0 { r - pw - m } else { l + m };
        let y = if corner < 2 { b - ph - m } else { t + m };
        (x, y)
    }

    fn toast_spawn(&mut self, el: &ActiveEventLoop) {
        self.close_win(Kind::Toast);
        let (lw, lh) = TOAST_SIZE;
        let zs = self.scale_for(Kind::Toast);
        let (pw, ph) = ((lw as f32 * zs).round() as i32, (lh as f32 * zs).round() as i32);
        let home = self.toast_pos(el, pw, ph, zs);
        self.toast.home = home;
        let start = if cfg!(windows) { home } else { (home.0 + self.toast_slide(0.0, zs), home.1) };
        self.create_win(el, Kind::Toast, lw, lh, start, "Kinamp: ahora suena");
        let Some(w) = self.win(Kind::Toast) else { return };
        plat::style(&w.window, lerp_color(BG, FG, 0.16));
        self.toast.applied = Some(0);
        self.toast.shown_at = Some(Instant::now());
        self.redraw(Kind::Toast);
        // Windows: ShowWindow propio (SW_SHOWNOACTIVATE). `set_visible` de winit reescribe
        // GWL_EXSTYLE después de mostrar y quitaría WS_EX_LAYERED/NOACTIVATE (medido:
        // exstyle 0x40118 con él): la ventana saldría opaca y activable.
        if cfg!(windows) {
            if let Some(w) = self.win_mut(Kind::Toast) {
                plat::show(&w.window);
                w.shown = true;
            }
        } else {
            self.set_visible(Kind::Toast, true);
        }
    }

    /// Desplazamiento horizontal (px) del deslizamiento en plataformas sin opacidad.
    fn toast_slide(&self, level: f32, zs: f32) -> i32 {
        let d = ((1.0 - level) * 24.0 * zs).round() as i32;
        if self.st.cfg.toast_corner % 2 == 0 { d } else { -d }
    }

    /// Avance de la animación; devuelve el próximo instante en que hay que despertar.
    pub(super) fn toast_step(&mut self, el: &ActiveEventLoop) -> Option<Instant> {
        self.toast_events();
        let now = Instant::now();
        if self.toast.spawn {
            self.toast.spawn = false;
            self.toast_spawn(el);
        }
        let mut wake = self.toast.pending_track.as_ref().map(|(_, t0)| *t0 + INFO_WAIT);
        if self.toast.pending_title.is_some()
            && let Some(t0) = self.toast.last_title_at
        {
            let t = t0 + TITLE_MIN_GAP;
            wake = Some(wake.map_or(t, |w| w.min(t)));
        }
        let Some((win, zs)) = self.win(Kind::Toast).map(|w| (w.window.clone(), w.zs)) else { return wake };
        let hold = self.st.cfg.toast_secs.clamp(1.0, 15.0);
        if self.toast.hover {
            // Con el puntero encima no se va (ni se desvanece).
            self.toast.shown_at = Some(now - Duration::from_secs_f32(FADE_IN));
        }
        let t = self.toast.shown_at.map(|s| now.duration_since(s).as_secs_f32()).unwrap_or(0.0);
        let Some(level) = level_at(t, hold) else {
            self.toast_close();
            return wake;
        };
        let a = (level * 255.0).round() as u8;
        if self.toast.applied != Some(a) {
            self.toast.applied = Some(a);
            if cfg!(windows) {
                plat::set_alpha(&win, a);
            } else {
                let x = self.toast.home.0 + self.toast_slide(level, zs);
                win.set_outer_position(winit::dpi::PhysicalPosition::new(x, self.toast.home.1));
            }
        }
        let next = if level < 1.0 || t < FADE_IN {
            now + Duration::from_millis(16)
        } else {
            // Espera: un solo despertar, al empezar el fundido de salida.
            self.toast.shown_at.unwrap_or(now) + Duration::from_secs_f32(FADE_IN + hold)
        };
        Some(wake.map_or(next, |w| w.min(next)))
    }

    pub(super) fn draw_toast(&mut self, cv: &mut Canvas) {
        let t_draw = Instant::now();
        let z = self.win(Kind::Toast).map(|w| w.zs).unwrap_or(1.0);
        let (w, h) = TOAST_SIZE;
        let Some(mut c) = self.toast.content.take() else {
            cv.clear(BG);
            return;
        };
        // Fondo: degradado vertical muy leve y borde de 1 px.
        cv.round_rect(Rect::new(0, 0, w, h).scale(z), 0.0, lerp_color(BG, FG, 0.045), BG);
        let t = z.round().max(1.0) as i32;
        let (pw, ph) = (cv.w, cv.h);
        let edge = lerp_color(BG, FG, 0.16);
        for r in [Rect::new(0, 0, pw, t), Rect::new(0, ph - t, pw, t), Rect::new(0, 0, t, ph), Rect::new(pw - t, 0, t, ph)] {
            cv.fill(r, edge);
        }
        // Portada (o marcador sobrio).
        let cpx = (COVER as f32 * z).round() as i32;
        if c.cover_img.as_ref().is_none_or(|(_, s)| *s != cpx)
            && let Some(d) = &c.cover
        {
            let t0 = Instant::now();
            c.cover_img = cover_img(d, cpx as u32, 6.0 * z).map(|i| (i, cpx));
            if std::env::var_os("KINAMP_TIMING").is_some() {
                eprintln!("aviso: portada {} B → {cpx}×{cpx} px en {:.2} ms", d.len(), t0.elapsed().as_secs_f64() * 1e3);
            }
        }
        let cr = Rect::new(PAD, PAD, COVER, COVER).scale(z);
        match &c.cover_img {
            Some((img, _)) => cv.blit(img, Rect::new(0, 0, img.w as i32, img.h as i32), cr.x, cr.y, 255),
            None => {
                cv.round_rect(cr, 6.0 * z, lerp_color(BG, FG, 0.12), lerp_color(BG, FG, 0.06));
                if let Some(f) = self.font.as_mut() {
                    let px = 34.0 * z;
                    let g = "♪";
                    let gw = f.width(g, px);
                    f.draw(cv, g, cr.x as f32 + (cr.w as f32 - gw) / 2.0, cr.y as f32 + (cr.h as f32 - px * 1.2) / 2.0, px, lerp_color(BG, ACC, 0.85));
                }
            }
        }
        // Texto.
        let x0 = PAD + COVER + 14;
        let tw = (w - x0 - PAD) as f32 * z;
        if !self.toast.bold_tried {
            self.toast.bold_tried = true;
            self.toast.bold = match self.toast.bold_job.take() {
                Some(j) => j.join().ok().flatten(),
                None => bold_font(),
            };
        }
        let line = |f: &mut Font, cv: &mut Canvas, s: &str, y: i32, hh: i32, sz: f32, col: Color, maxw: f32| {
            let px = sz * z;
            let s = f.ellipsize(s, px, maxw);
            f.draw(cv, &s, x0 as f32 * z, y as f32 * z + (hh as f32 * z - px * 1.2) / 2.0, px, col);
        };
        if let Some(f) = self.font.as_mut() {
            line(f, cv, c.caption, 11, 14, 10.5, ACC, tw * 0.7);
            let brand = "Kinamp";
            let bw = f.width(brand, 10.5 * z);
            f.draw(cv, brand, (w - PAD) as f32 * z - bw, 11.0 * z + (14.0 * z - 10.5 * z * 1.2) / 2.0, 10.5 * z, lerp_color(BG, FG, 0.35));
            line(f, cv, &c.line2, 49, 18, 12.5, lerp_color(BG, FG, 0.78), tw);
            line(f, cv, &c.line3, 67, 15, 11.0, lerp_color(BG, FG, 0.5), tw);
        }
        let mut bold = self.toast.bold.take();
        match bold.as_mut().or(self.font.as_mut()) {
            Some(f) => line(f, cv, &c.title, 26, 22, 15.0, FG, tw),
            None => {}
        }
        self.toast.bold = bold;
        self.toast.content = Some(c);
        if std::env::var_os("KINAMP_TIMING").is_some() {
            eprintln!("aviso: dibujo {}×{} px en {:.2} ms", cv.w, cv.h, t_draw.elapsed().as_secs_f64() * 1e3);
        }
    }
}

const BG: Color = 0xFF1C1F24;
const FG: Color = 0xFFE3E7EC;
const ACC: Color = crate::defskin::PAL.title_on;

#[cfg(windows)]
mod plat {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SW_SHOWNOACTIVATE, SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow, WS_EX_APPWINDOW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    fn hwnd(w: &Window) -> Option<HWND> {
        match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }

    /// Área de trabajo (sin barra de tareas) del monitor de `w`: (izq, arr, dcha, abajo) px.
    pub fn work_area(w: &Window) -> Option<(i32, i32, i32, i32)> {
        let h = hwnd(w)?;
        // SAFETY: HWND válido (ventana viva); MONITORINFO con cbSize correcto.
        unsafe {
            let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m, &mut mi) == 0 {
                return None;
            }
            let RECT { left, top, right, bottom } = mi.rcWork;
            Some((left, top, right, bottom))
        }
    }

    /// Sin activación ni Alt+Tab, por capas (opacidad 0 al crear), esquinas redondeadas y
    /// borde `edge` de DWM (Windows 11; en 10 las dos llamadas DWM fallan sin efecto).
    pub fn style(w: &Window, edge: u32) {
        let Some(h) = hwnd(w) else { return };
        // SAFETY: HWND válido; atributos DWM con el tamaño de su tipo (u32/i32).
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let ex = (ex & !(WS_EX_APPWINDOW as isize)) | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED) as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
            SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA);
            let pref = DWMWCP_ROUND;
            DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &pref as *const i32 as *const _, 4);
            // COLORREF = 0x00BBGGRR.
            let c: u32 = ((edge & 0xFF) << 16) | (edge & 0xFF00) | ((edge >> 16) & 0xFF);
            DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as u32, &c as *const u32 as *const _, 4);
        }
    }

    /// Mostrar sin activar (ni pasar por los estilos de winit).
    pub fn show(w: &Window) {
        if let Some(h) = hwnd(w) {
            // SAFETY: HWND válido.
            unsafe {
                ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
    }

    pub fn set_alpha(w: &Window, a: u8) {
        if let Some(h) = hwnd(w) {
            // SAFETY: HWND válido con WS_EX_LAYERED.
            unsafe {
                SetLayeredWindowAttributes(h, 0, a, LWA_ALPHA);
            }
        }
    }
}

#[cfg(not(windows))]
mod plat {
    use winit::window::Window;
    /// winit no da el área de trabajo en X11: se usa el monitor entero.
    pub fn work_area(_w: &Window) -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn style(_w: &Window, _edge: u32) {}
    pub fn set_alpha(_w: &Window, _a: u8) {}
    /// Solo se llama en Windows (`cfg!(windows)` compila ambas ramas); aquí no hace nada.
    pub fn show(_w: &Window) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_and_text() {
        assert_eq!(level_at(0.0, 4.0), Some(0.0));
        assert_eq!(level_at(FADE_IN, 4.0), Some(1.0));
        assert_eq!(level_at(FADE_IN + 4.0 - 0.01, 4.0), Some(1.0));
        let mid = level_at(FADE_IN + 4.0 + FADE_OUT / 2.0, 4.0).unwrap();
        assert!((mid - 0.5).abs() < 1e-3, "{mid}");
        assert_eq!(level_at(FADE_IN + 4.0 + FADE_OUT + 0.001, 4.0), None);
        assert_eq!(split_live("Queen - Bohemian Rhapsody"), ("Bohemian Rhapsody".into(), "Queen".into()));
        assert_eq!(split_live("Noticias 24h"), ("Noticias 24h".into(), String::new()));
        assert_eq!(split_live(" - x"), ("- x".into(), String::new()));
        assert_eq!(fmt_dur(225.4), "3:45");
        assert_eq!(fmt_dur(3725.0), "1:02:05");
        assert_eq!(fmt_khz(44100), "44,1 kHz");
        assert_eq!(fmt_khz(48000), "48 kHz");
        assert_eq!(host_of(Path::new("http://radio.example.com:8000/stream")), "radio.example.com");
    }
}
