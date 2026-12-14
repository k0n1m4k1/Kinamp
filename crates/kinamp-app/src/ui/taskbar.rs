//! Barra de tareas de Windows (ITaskbarList3): botones ⏮ ⏯ ⏭ en la miniatura de la ventana
//! principal y progreso de la pista en su botón (verde al sonar, amarillo en pausa).
//!
//! Los clics llegan como `WM_COMMAND` (`THBN_CLICKED`) a la ventana principal, cuyo wndproc es
//! de winit: se subclasifica (`SetWindowSubclass`) y se reenvían como `UserEv::Thumb`. Si el
//! botón de la barra se vuelve a crear (volver de la bandeja, Explorer reiniciado) llega
//! «TaskbarButtonCreated» y los botones se añaden de nuevo.

use std::sync::{Mutex, OnceLock};

use kinamp_engine::PlayState;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::{
    ITaskbarList3, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TBPFLAG, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON,
    TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIcon, GetSystemMetrics, RegisterWindowMessageW, SM_CXSMICON, WM_COMMAND};
use winit::event_loop::EventLoopProxy;
use winit::window::Window;

use super::{Action, App, Kind, UserEv};
use crate::i18n::tr;

/// Identificadores de los botones; `RECREATE`: hay que volver a añadirlos.
pub const PREV: u32 = 1;
pub const PLAY: u32 = 2;
pub const NEXT: u32 = 3;
pub const RECREATE: u32 = 0xffff;

const SUBCLASS_ID: usize = 0x4b41_4d50; // "KAMP"

static PROXY: OnceLock<Mutex<EventLoopProxy<UserEv>>> = OnceLock::new();
static BUTTON_CREATED: OnceLock<u32> = OnceLock::new();

unsafe extern "system" fn subclass(h: windows_sys::Win32::Foundation::HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    let send = |id: u32| {
        if let Some(p) = PROXY.get() {
            let _ = p.lock().unwrap().send_event(UserEv::Thumb(id));
        }
    };
    if msg == WM_COMMAND && ((wp >> 16) & 0xffff) as u32 == THBN_CLICKED {
        send((wp & 0xffff) as u32);
        return 0;
    }
    if Some(&msg) == BUTTON_CREATED.get() {
        send(RECREATE);
    }
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

#[derive(Default)]
pub struct Taskbar {
    list: Option<ITaskbarList3>,
    hwnd: isize,
    added: bool,
    /// Último intento fallido de añadir los botones (se reintenta cada 2 s como mucho, o al
    /// llegar «TaskbarButtonCreated»).
    tried: Option<std::time::Instant>,
    /// Iconos: anterior, play, pausa, siguiente.
    icons: Vec<isize>,
    /// Último estado mostrado: botón en «pausa» y (estado, paso de 200) del progreso: más pasos
    /// solo serían más llamadas a Explorer.
    shown_pause: Option<bool>,
    prog: Option<(i32, u64)>,
}

fn hwnd_of(w: &Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Glifo blanco antialiasado (4×4 muestras) a tamaño de icono pequeño del sistema.
fn glyph(kind: u32) -> isize {
    let n = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let tri = |p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        let e = |u: (f32, f32), v: (f32, f32)| (v.0 - u.0) * (p.1 - u.1) - (v.1 - u.1) * (p.0 - u.0);
        let (d1, d2, d3) = (e(a, b), e(b, c), e(c, a));
        (d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0) || (d1 <= 0.0 && d2 <= 0.0 && d3 <= 0.0)
    };
    let rect = |p: (f32, f32), x0: f32, x1: f32| p.0 >= x0 && p.0 <= x1 && p.1 >= 0.22 && p.1 <= 0.78;
    let inside = |p: (f32, f32)| match kind {
        0 => rect(p, 0.2, 0.3) || tri(p, (0.8, 0.22), (0.8, 0.78), (0.32, 0.5)),
        1 => tri(p, (0.3, 0.2), (0.3, 0.8), (0.8, 0.5)),
        2 => rect(p, 0.27, 0.43) || rect(p, 0.57, 0.73),
        _ => rect(p, 0.7, 0.8) || tri(p, (0.2, 0.22), (0.2, 0.78), (0.68, 0.5)),
    };
    let mut px = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let mut hit = 0;
            for sy in 0..4 {
                for sx in 0..4 {
                    let p = ((x as f32 + (sx as f32 + 0.5) / 4.0) / n as f32, (y as f32 + (sy as f32 + 0.5) / 4.0) / n as f32);
                    hit += inside(p) as u32;
                }
            }
            let a = (hit * 255 / 16) as u8;
            let i = ((y * n + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[a, a, a, a]); // BGRA premultiplicado: blanco
        }
    }
    let and = vec![0u8; (n * n / 8) as usize];
    unsafe { CreateIcon(GetModuleHandleW(std::ptr::null()), n, n, 1, 32, and.as_ptr(), px.as_ptr()) }
}

fn tip(s: &str) -> [u16; 260] {
    let mut t = [0u16; 260];
    for (i, c) in s.encode_utf16().take(259).enumerate() {
        t[i] = c;
    }
    t
}

impl Taskbar {
    fn start(&mut self, main: &Window, proxy: EventLoopProxy<UserEv>) {
        if self.list.is_some() {
            return;
        }
        let Some(h) = hwnd_of(main) else { return };
        // winit ya inicializa OLE en este hilo (arrastrar y soltar); si no, esto lo hace.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let list: ITaskbarList3 = match unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) } {
            Ok(l) => l,
            Err(e) => {
                crate::dlog!("WARN", "barra de tareas: {e}");
                return;
            }
        };
        if unsafe { list.HrInit() }.is_err() {
            return;
        }
        let _ = PROXY.set(Mutex::new(proxy));
        let _ = BUTTON_CREATED.get_or_init(|| {
            let w: Vec<u16> = "TaskbarButtonCreated\0".encode_utf16().collect();
            unsafe { RegisterWindowMessageW(w.as_ptr()) }
        });
        unsafe { SetWindowSubclass(h, Some(subclass), SUBCLASS_ID, 0) };
        if self.icons.is_empty() {
            self.icons = (0..4).map(glyph).collect();
        }
        self.list = Some(list);
        self.hwnd = h;
        self.added = false;
        self.tried = None;
        self.shown_pause = None;
        self.prog = None;
    }

    fn stop(&mut self) {
        if let Some(l) = self.list.take() {
            let h = HWND(self.hwnd as *mut _);
            unsafe {
                let _ = l.SetProgressState(h, TBPF_NOPROGRESS);
                RemoveWindowSubclass(self.hwnd, Some(subclass), SUBCLASS_ID);
            }
            // Los botones de la miniatura no se pueden quitar: quedan hasta cerrar.
        }
    }

    fn buttons(&self, pause: bool) -> [THUMBBUTTON; 3] {
        let b = |id: u32, icon: usize, t: &str| THUMBBUTTON {
            dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
            iId: id,
            iBitmap: 0,
            hIcon: HICON(self.icons[icon] as *mut _),
            szTip: tip(t),
            dwFlags: THBF_ENABLED,
        };
        [b(PREV, 0, tr("Anterior")), if pause { b(PLAY, 2, tr("Pausa")) } else { b(PLAY, 1, tr("Reproducir")) }, b(NEXT, 3, tr("Siguiente"))]
    }

    /// Botón ⏯ y progreso según el estado (solo si cambian).
    fn update(&mut self, state: PlayState, pos: f64, dur: Option<f64>) {
        let Some(l) = self.list.clone() else { return };
        let h = HWND(self.hwnd as *mut _);
        let pause = state == PlayState::Playing;
        if !self.added {
            if self.tried.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)) {
                return;
            }
            if unsafe { l.ThumbBarAddButtons(h, &self.buttons(pause)) }.is_err() {
                self.tried = Some(std::time::Instant::now());
                return; // el botón de la barra aún no existe: llegará «TaskbarButtonCreated»
            }
            self.added = true;
            self.shown_pause = Some(pause);
            self.prog = None;
        }
        if self.shown_pause != Some(pause) {
            self.shown_pause = Some(pause);
            let _ = unsafe { l.ThumbBarUpdateButtons(h, &self.buttons(pause)) };
        }
        let (flag, v): (TBPFLAG, u64) = match (state, dur) {
            (PlayState::Stopped, _) | (_, None) => (TBPF_NOPROGRESS, 0),
            (PlayState::Playing, Some(d)) => (TBPF_NORMAL, (pos / d * 200.0).clamp(0.0, 200.0) as u64),
            (PlayState::Paused, Some(d)) => (TBPF_PAUSED, (pos / d * 200.0).clamp(0.0, 200.0) as u64),
        };
        if self.prog != Some((flag.0, v)) {
            let state_changed = self.prog.is_none_or(|(f, _)| f != flag.0);
            self.prog = Some((flag.0, v));
            unsafe {
                if state_changed {
                    let _ = l.SetProgressState(h, flag);
                }
                if flag != TBPF_NOPROGRESS {
                    let _ = l.SetProgressValue(h, v, 200);
                }
            }
        }
    }
}

impl App {
    pub(super) fn taskbar_apply(&mut self) {
        let want = self.st.cfg.system_media && self.shot.is_none();
        if want && self.taskbar.list.is_none() {
            if let Some(w) = self.win(Kind::Main) {
                let win = w.window.clone();
                self.taskbar.start(&win, self.proxy.clone());
            }
        } else if !want {
            self.taskbar.stop();
        }
    }

    pub(super) fn taskbar_tick(&mut self) {
        let (state, pos, dur) = (self.st.status.state, self.st.status.position, self.st.duration());
        self.taskbar.update(state, pos, dur);
    }

    pub(super) fn thumb_event(&mut self, id: u32) {
        match id {
            PREV => self.act(Action::Prev),
            NEXT => self.act(Action::Next),
            PLAY => match self.st.status.state {
                PlayState::Stopped => self.act(Action::Play),
                _ => self.act(Action::Pause),
            },
            RECREATE => {
                self.taskbar.added = false;
                self.taskbar.tried = None;
                self.taskbar_tick();
            }
            _ => {}
        }
        self.mark(Kind::Main);
    }
}
