//! Icono de bandeja del sistema (Windows, Shell_NotifyIconW).
//!
//! Ventana *message-only* propia: el bucle de winit ya bombea los mensajes del hilo,
//! así que su wndproc recibe los clics del icono y los reenvía como `UserEv::Tray`.
//! Si Explorer se reinicia ("TaskbarCreated") el icono se vuelve a añadir.
//! Linux: pendiente (StatusNotifierItem por D-Bus).

use std::sync::Mutex;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateIcon, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GetCursorPos, GetSystemMetrics, HICON, HWND_MESSAGE, SM_CXSMICON,
    RegisterClassW, RegisterWindowMessageW, WM_APP, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};
use winit::event_loop::EventLoopProxy;

use super::UserEv;

const WM_TRAY: u32 = WM_APP + 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEv {
    Left,
    /// Clic derecho en (x, y) físicos de pantalla.
    Right(i32, i32),
    /// Explorer se reinició: hay que volver a añadir el icono.
    Recreate,
}

static PROXY: OnceLock<Mutex<EventLoopProxy<UserEv>>> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let send = |e: TrayEv| {
        if let Some(p) = PROXY.get() {
            let _ = p.lock().unwrap().send_event(UserEv::Tray(e));
        }
    };
    if msg == WM_TRAY {
        match lp as u32 {
            WM_LBUTTONUP => send(TrayEv::Left),
            WM_RBUTTONUP => {
                let mut pt = POINT { x: 0, y: 0 };
                unsafe { GetCursorPos(&mut pt) };
                send(TrayEv::Right(pt.x, pt.y));
            }
            _ => {}
        }
        return 0;
    }
    if Some(&msg) == TASKBAR_CREATED.get() {
        send(TrayEv::Recreate);
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

/// Icono de la app al tamaño de icono pequeño del sistema (16 px a 100 %, 24 a 150 %…).
fn make_icon() -> HICON {
    let n = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 256);
    if let Some(mut px) = crate::icon::rgba(n as u32) {
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2); // RGBA → BGRA
        }
        let and = vec![0u8; (n * n / 8) as usize];
        let h = unsafe { CreateIcon(GetModuleHandleW(std::ptr::null()), n, n, 1, 32, and.as_ptr(), px.as_ptr()) };
        if h != 0 {
            return h;
        }
    }
    fallback_icon()
}

/// Respaldo 32×32 generado: disco con el color de acento y una "K".
fn fallback_icon() -> HICON {
    const N: i32 = 32;
    let mut bgra = vec![0u8; (N * N * 4) as usize];
    let seg = |px: f32, py: f32, (ax, ay): (f32, f32), (bx, by): (f32, f32)| {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
    };
    for y in 0..N {
        for x in 0..N {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let r = ((px - 16.0).powi(2) + (py - 16.0).powi(2)).sqrt();
            let disc = (15.5 - r).clamp(0.0, 1.0);
            let d = seg(px, py, (11.0, 8.0), (11.0, 24.0)).min(seg(px, py, (21.0, 8.0), (12.0, 16.5))).min(seg(px, py, (13.5, 15.0), (21.5, 24.0)));
            let k = (2.3 - d).clamp(0.0, 1.0);
            // Acento (#3CC8B4) con la K en gris muy oscuro.
            let (cr, cg, cb) = (0x3C as f32, 0xC8 as f32, 0xB4 as f32);
            let mix = |c: f32| (c * (1.0 - k) + 24.0 * k) as u8;
            let i = ((y * N + x) * 4) as usize;
            bgra[i] = mix(cb);
            bgra[i + 1] = mix(cg);
            bgra[i + 2] = mix(cr);
            bgra[i + 3] = (disc * 255.0) as u8;
        }
    }
    let and = vec![0u8; (N * N / 8) as usize];
    unsafe { CreateIcon(GetModuleHandleW(std::ptr::null()), N, N, 1, 32, and.as_ptr(), bgra.as_ptr()) }
}

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    shown: bool,
}

impl Tray {
    pub fn new(proxy: EventLoopProxy<UserEv>) -> Option<Tray> {
        let _ = PROXY.set(Mutex::new(proxy));
        unsafe {
            let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w("TaskbarCreated").as_ptr()));
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = w("KinampTray");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = hinst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, 0, hinst, std::ptr::null());
            if hwnd == 0 {
                return None;
            }
            Some(Tray { hwnd, icon: make_icon(), shown: false })
        }
    }

    fn data(&self, tip: &str) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = self.hwnd;
        d.uID = 1;
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = self.icon;
        for (i, c) in tip.encode_utf16().take(127).enumerate() {
            d.szTip[i] = c;
        }
        d
    }

    /// Añade o actualiza el icono con el texto emergente `tip`. `false` si el shell lo rechaza.
    pub fn show(&mut self, tip: &str) -> bool {
        let d = self.data(tip);
        let ok = unsafe { (self.shown && Shell_NotifyIconW(NIM_MODIFY, &d) != 0) || Shell_NotifyIconW(NIM_ADD, &d) != 0 };
        self.shown = ok;
        if std::env::var_os("KINAMP_DEBUG_TRAY").is_some() {
            eprintln!("tray: Shell_NotifyIconW → {ok}");
        }
        ok
    }

    pub fn hide(&mut self) {
        if self.shown {
            let d = self.data("");
            unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
            self.shown = false;
        }
    }

    /// Tras reiniciarse Explorer el icono desaparece: se vuelve a añadir.
    pub fn recreate(&mut self, tip: &str) {
        if self.shown {
            self.shown = false;
            self.show(tip);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.hide();
        unsafe {
            DestroyIcon(self.icon);
            DestroyWindow(self.hwnd);
        }
    }
}
