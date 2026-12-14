//! Texto del portapapeles: leer (para «Abrir URL») y escribir («Copiar URL»). Windows: API
//! Win32 (CF_UNICODETEXT). Linux: `wl-paste`/`wl-copy` (Wayland) o `xclip`/`xsel` (X11) si
//! están instalados.

#[cfg(windows)]
pub fn text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(0) == 0 {
            return None;
        }
        let mut out = None;
        let h = GetClipboardData(CF_UNICODETEXT);
        if h != 0 {
            let p = GlobalLock(h as _) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 && n < 1 << 20 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h as _);
            }
        }
        CloseClipboard();
        out
    }
}

#[cfg(not(windows))]
pub fn text() -> Option<String> {
    let tries: [(&str, &[&str]); 4] = [("pbpaste", &[]), ("wl-paste", &["--no-newline"]), ("xclip", &["-o", "-selection", "clipboard"]), ("xsel", &["--clipboard", "--output"])];
    for (cmd, args) in tries {
        if let Ok(o) = std::process::Command::new(cmd).args(args).output()
            && o.status.success()
        {
            return Some(String::from_utf8_lossy(&o.stdout).into_owned());
        }
    }
    None
}

/// Pone `s` en el portapapeles como texto.
#[cfg(windows)]
pub fn set_text(s: &str) -> Result<(), String> {
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    let w: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: llamadas Win32 documentadas; el bloque se copia con su longitud exacta (con el
    // 0 final) y, si SetClipboardData lo acepta, pasa a ser del sistema (no se libera).
    unsafe {
        if OpenClipboard(0) == 0 {
            return Err("portapapeles ocupado".into());
        }
        let r = (|| {
            if EmptyClipboard() == 0 {
                return Err("no se pudo vaciar el portapapeles".to_string());
            }
            let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
            if h.is_null() {
                return Err("sin memoria".into());
            }
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                GlobalFree(h);
                return Err("sin memoria".into());
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            GlobalUnlock(h);
            if SetClipboardData(CF_UNICODETEXT, h as isize) == 0 {
                GlobalFree(h);
                return Err("SetClipboardData falló".into());
            }
            Ok(())
        })();
        CloseClipboard();
        r
    }
}

#[cfg(not(windows))]
pub fn set_text(s: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let tries: [(&str, &[&str]); 4] = [("pbcopy", &[]), ("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])];
    for (cmd, args) in tries {
        let Ok(mut c) = Command::new(cmd).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { continue };
        let wrote = c.stdin.take().is_some_and(|mut i| i.write_all(s.as_bytes()).is_ok());
        // wl-copy y xclip se quedan en segundo plano (dueños de la selección): el proceso
        // lanzado termina al leer la entrada.
        if c.wait().is_ok_and(|st| st.success()) && wrote {
            return Ok(());
        }
    }
    Err(crate::i18n::tr("instale wl-clipboard (Wayland) o xclip/xsel (X11)").into())
}

/// Primera línea del portapapeles si es una URL que Kinamp sabe abrir.
pub fn url() -> Option<String> {
    let t = text()?;
    let l = t.lines().map(str::trim).find(|l| !l.is_empty())?.to_string();
    kinamp_core::is_url(std::path::Path::new(&l)).then_some(l)
}
