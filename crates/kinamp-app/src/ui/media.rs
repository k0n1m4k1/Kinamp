//! Controles multimedia del sistema con `souvlaki`:
//! - Windows: SMTC (panel multimedia de la barra de tareas y del volumen, pantalla de bloqueo
//!   y teclas multimedia del teclado, que Windows entrega a la sesión SMTC activa).
//! - Linux: MPRIS por D-Bus (applets de GNOME/KDE, `playerctl`, teclas multimedia del escritorio).
//! - macOS: Now Playing (centro de control, teclas multimedia).
//!
//! Los botones del sistema llegan como `UserEv::Media` (hilo de souvlaki → bucle de winit).
//! Los metadatos se publican al cambiar de pista o de título en vivo; la posición, al
//! cambiar de estado, al saltar (seek) y cada 5 s mientras suena.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kinamp_engine::PlayState;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

use super::{Action, App, Kind, UserEv};

/// Lo que se muestra: cambia → se vuelve a publicar.
#[derive(Clone, PartialEq, Default)]
struct Shown {
    path: PathBuf,
    title: String,
    artist: String,
    album: String,
    duration: Option<f64>,
    cover: usize,
}

#[derive(Default)]
pub struct MediaUi {
    ctl: Option<MediaControls>,
    shown: Option<Shown>,
    state: Option<PlayState>,
    /// Última posición publicada y cuándo.
    pos: (f64, Option<Instant>),
    /// Alterna entre dos ficheros de carátula: el SMTC no relee una ruta que ya cargó.
    cover_n: u8,
    /// Último tema y estado comunicados a los plugins de scrobbling.
    /// Último tema y estado enviados a los plugins de scrobbling, con el número de reproducción
    /// (repetir el mismo tema es una escucha nueva).
    scrob: Option<(Option<String>, &'static str, u64)>,
}

/// Carpeta de las carátulas temporales (`<temp>/kinamp-<pid>`), borrada al salir.
fn cover_dir() -> PathBuf {
    std::env::temp_dir().join(format!("kinamp-{}", std::process::id()))
}

/// Borra las `<temp>/kinamp-<pid>` de procesos que ya no existen (Kinamp cerrado a la fuerza).
/// Solo carpetas con ese nombre exacto y únicamente con ficheros `cover*`/`kinamp.png` dentro.
fn clean_stale_dirs() {
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix("kinamp-").and_then(|p| p.parse::<u32>().ok()) else { continue };
        if pid == std::process::id() || pid_alive(pid) || !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let ours = std::fs::read_dir(e.path()).map(|d| {
            d.flatten().all(|f| {
                let n = f.file_name().to_string_lossy().into_owned();
                n.starts_with("cover") || n == "kinamp.png"
            })
        });
        if ours.unwrap_or(false) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => {
            let _ = unsafe { CloseHandle(h) };
            true
        }
        // Sin permiso para abrirlo también es que existe; solo «no existe» da error 87.
        Err(e) => e.code().0 as u32 != 0x8007_0057,
    }
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists() || !cfg!(target_os = "linux")
}

#[cfg(windows)]
fn hwnd_of(w: &Window) -> Option<*mut std::ffi::c_void> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

#[cfg(not(windows))]
fn hwnd_of(_w: &Window) -> Option<*mut std::ffi::c_void> {
    None
}

impl MediaUi {
    /// Crea los controles (tras crear la ventana principal: el SMTC va ligado a su HWND).
    pub fn start(&mut self, main: &Window, proxy: EventLoopProxy<UserEv>) {
        if self.ctl.is_some() {
            return;
        }
        let hwnd = hwnd_of(main);
        if cfg!(windows) && hwnd.is_none() {
            return;
        }
        let _ = std::thread::Builder::new().name("kinamp-tmp".into()).spawn(clean_stale_dirs);
        let cfg = PlatformConfig { display_name: "Kinamp", dbus_name: "kinamp", hwnd };
        let mut ctl = match MediaControls::new(cfg) {
            Ok(c) => c,
            Err(e) => {
                crate::dlog!("WARN", "controles multimedia del sistema: {e:?}");
                return;
            }
        };
        let r = ctl.attach(move |e| {
            let _ = proxy.send_event(UserEv::Media(e));
        });
        if let Err(e) = r {
            crate::dlog!("WARN", "controles multimedia del sistema: {e:?}");
            return;
        }
        self.ctl = Some(ctl);
        self.shown = None;
        self.state = None;
    }

    pub fn stop(&mut self) {
        if let Some(mut c) = self.ctl.take() {
            let _ = c.detach();
        }
        let _ = std::fs::remove_dir_all(cover_dir());
    }

    pub fn active(&self) -> bool {
        self.ctl.is_some()
    }

    /// Escribe la carátula a un fichero temporal y devuelve su URL `file://`.
    fn cover_url(&mut self, data: &[u8], mime: &str) -> Option<String> {
        let dir = cover_dir();
        std::fs::create_dir_all(&dir).ok()?;
        let ext = if mime.contains("png") { "png" } else { "jpg" };
        self.cover_n ^= 1;
        let f = dir.join(format!("cover{}.{ext}", self.cover_n));
        std::fs::write(&f, data).ok()?;
        Some(file_url(&f))
    }

    /// Icono de Kinamp (sin carátula: radio, MIDI…), generado una vez.
    fn icon_url(&self) -> Option<String> {
        let f = cover_dir().join("kinamp.png");
        if !f.exists() {
            std::fs::create_dir_all(cover_dir()).ok()?;
            let px = crate::icon::rgba(256)?;
            image::save_buffer(&f, &px, 256, 256, image::ExtendedColorType::Rgba8).ok()?;
        }
        Some(file_url(&f))
    }
}

/// `file://` + ruta: souvlaki la quita en Windows y macOS (lee el fichero); en Linux queda
/// `file:///home/…`, que es lo que pide MPRIS (`mpris:artUrl`).
fn file_url(p: &Path) -> String {
    format!("file://{}", p.to_string_lossy())
}

impl App {
    /// Arranca o para los controles según `system_media` (al iniciar y desde Preferencias).
    pub(super) fn media_apply(&mut self) {
        let want = self.st.cfg.system_media && self.shot.is_none();
        if want && !self.media.active() {
            if let Some(w) = self.win(Kind::Main) {
                let win = w.window.clone();
                self.media.start(&win, self.proxy.clone());
            }
        } else if !want && self.media.active() {
            self.media.stop();
        }
        #[cfg(windows)]
        self.taskbar_apply();
    }

    /// Metadatos de lo que suena para el sistema.
    fn media_shown(&self) -> Option<Shown> {
        let path = self.st.status.path.clone()?;
        let def = kinamp_core::TrackInfo::default();
        let info = self.st.status.info.as_ref().unwrap_or(&def);
        let ne = |s: &Option<String>| s.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
        let live = kinamp_core::is_url(&path) && info.duration.is_none();
        let cover = info.cover.as_ref().map(|c| c.data.len()).unwrap_or(0);
        if live {
            let pl_title = self.st.pl.lock().unwrap().items.iter().find(|e| e.path == path).map(|e| e.title.clone()).filter(|t| !t.is_empty());
            let station = ne(&info.title).or(ne(&info.album)).or(pl_title).unwrap_or_else(|| path.to_string_lossy().into_owned());
            let lt = self.st.live_title.as_ref().filter(|(p, _)| *p == path).map(|(_, t)| t.clone());
            let (title, artist) = match lt {
                Some(t) => {
                    let (song, artist) = super::toast::split_live(&t);
                    (song, artist)
                }
                None => (station.clone(), String::new()),
            };
            return Some(Shown { path, title, artist, album: station, duration: None, cover });
        }
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Some(Shown {
            title: ne(&info.title).unwrap_or(stem),
            artist: ne(&info.artist).or(ne(&info.album_artist)).unwrap_or_default(),
            album: ne(&info.album).unwrap_or_default(),
            duration: info.duration.filter(|&d| d > 0.0),
            cover,
            path,
        })
    }

    /// Publica cambios de pista, estado y posición (desde el tick).
    pub(super) fn media_tick(&mut self) {
        #[cfg(windows)]
        self.taskbar_tick();
        self.scrobble_tick();
        if !self.media.active() {
            return;
        }
        let state = self.st.status.state;
        let shown = if state == PlayState::Stopped { None } else { self.media_shown() };
        if shown != self.media.shown {
            self.media.shown = shown.clone();
            let cover_url = match &shown {
                Some(_) => match self.st.status.info.as_ref().and_then(|i| i.cover.clone()) {
                    Some(c) => self.media.cover_url(&c.data, &c.mime),
                    None => self.media.icon_url(),
                },
                None => None,
            };
            let empty = Shown::default();
            let s = shown.as_ref().unwrap_or(&empty);
            let meta = MediaMetadata {
                title: Some(&s.title),
                artist: Some(&s.artist),
                album: Some(&s.album),
                cover_url: cover_url.as_deref(),
                duration: s.duration.map(Duration::from_secs_f64),
            };
            if let Some(c) = self.media.ctl.as_mut()
                && let Err(e) = c.set_metadata(meta)
            {
                crate::dlog!("WARN", "controles multimedia: metadatos: {e:?}");
            }
            self.media.state = None;
        }
        let pos = self.st.status.position;
        let (last, at) = self.media.pos;
        let expected = match (at, state) {
            (Some(t), PlayState::Playing) => last + t.elapsed().as_secs_f64(),
            _ => last,
        };
        let stale = at.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) && state == PlayState::Playing;
        if self.media.state != Some(state) || (pos - expected).abs() > 1.5 || stale {
            self.media.state = Some(state);
            self.media.pos = (pos, Some(Instant::now()));
            let progress = self.media.shown.as_ref().and_then(|s| s.duration).map(|_| MediaPosition(Duration::from_secs_f64(pos.max(0.0))));
            let pb = match state {
                PlayState::Playing => MediaPlayback::Playing { progress },
                PlayState::Paused => MediaPlayback::Paused { progress },
                PlayState::Stopped => MediaPlayback::Stopped,
            };
            if let Some(c) = self.media.ctl.as_mut()
                && let Err(e) = c.set_playback(pb)
            {
                crate::dlog!("WARN", "controles multimedia: estado: {e:?}");
            }
        }
    }

    /// Avisa a los plugins misceláneos que siguen lo que suena (`wants_tracks`: scrobbling) de
    /// los cambios de tema y de estado. Sin ninguno activo no calcula nada.
    fn scrobble_tick(&mut self) {
        let reg = &self.st.reg;
        let plugins: Vec<_> = reg.misc.iter().filter(|p| reg.is_enabled(p.id()) && p.wants_tracks()).cloned().collect();
        if plugins.is_empty() {
            self.media.scrob = None;
            return;
        }
        let state = self.st.status.state;
        let st = match state {
            PlayState::Playing => "playing",
            PlayState::Paused => "paused",
            PlayState::Stopped => "stopped",
        };
        let line = if state == PlayState::Stopped { None } else { self.media_shown() }.map(|s| {
            let live = s.duration.is_none() && kinamp_core::is_url(&s.path);
            let dur = s.duration.map(|d| format!("{d:.0}")).unwrap_or_default();
            format!("{}\t{}\t{}\t{dur}\t{}", s.artist, s.title, s.album, if live { "1" } else { "0" })
        });
        let play = self.st.status.play;
        let (prev_line, prev_st, prev_play) = self.media.scrob.take().unwrap_or((None, "stopped", 0));
        let changed = prev_line != line || (line.is_some() && prev_play != play);
        if changed {
            for p in &plugins {
                let _ = p.command("track", line.as_deref().unwrap_or(""));
            }
        }
        if changed || prev_st != st {
            for p in &plugins {
                let _ = p.command("state", st);
            }
        }
        self.media.scrob = Some((line, st, play));
    }

    /// Botón del sistema (panel, teclas multimedia, MPRIS).
    pub(super) fn media_event(&mut self, e: MediaControlEvent) {
        let state = self.st.status.state;
        match e {
            MediaControlEvent::Play if state != PlayState::Playing => self.act(play_or_resume(state)),
            MediaControlEvent::Pause if state == PlayState::Playing => self.act(Action::Pause),
            MediaControlEvent::Toggle => self.act(play_or_resume(state)),
            MediaControlEvent::Next => self.act(Action::Next),
            MediaControlEvent::Previous => self.act(Action::Prev),
            MediaControlEvent::Stop => self.act(Action::Stop),
            MediaControlEvent::Seek(d) => self.act(Action::SeekRel(sign(d) * 10.0)),
            MediaControlEvent::SeekBy(d, by) => self.act(Action::SeekRel(sign(d) * by.as_secs_f64())),
            MediaControlEvent::SetPosition(MediaPosition(t)) => self.st.seek(t.as_secs_f64()),
            MediaControlEvent::SetVolume(v) => {
                let b = self.st.cfg.balance;
                self.st.set_volume(v.clamp(0.0, 1.0), b);
            }
            MediaControlEvent::OpenUri(u) => self.st.open_batch(vec![PathBuf::from(u)]),
            MediaControlEvent::Raise => {
                self.act(Action::Restore);
                if let Some(w) = self.win(Kind::Main) {
                    w.window.focus_window();
                }
            }
            MediaControlEvent::Quit => self.act(Action::Quit),
            _ => {}
        }
        self.mark(Kind::Main);
    }
}

/// Play desde el sistema: en pausa reanuda; parada empieza (nunca reinicia la pista).
fn play_or_resume(state: PlayState) -> Action {
    match state {
        PlayState::Stopped => Action::Play,
        _ => Action::Pause,
    }
}

fn sign(d: SeekDirection) -> f64 {
    match d {
        SeekDirection::Forward => 1.0,
        SeekDirection::Backward => -1.0,
    }
}
