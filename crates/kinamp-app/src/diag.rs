//! Registro de depuración opcional (Preferencias → General, `debug_log` en la config).
//!
//! Activo: `<carpeta de config>/logs/kinamp-AAAAMMDD-HHMMSS.log` (hora UTC) con
//! - cabecera (versión, SO, rutas, plugins cargados),
//! - avisos y errores de la aplicación y del motor, pistas que empiezan a sonar,
//! - stderr del proceso redirigido al fichero (mensajes de la app y de los plugins DLL),
//! - pánicos de cualquier hilo con backtrace (el gancho se instala siempre; sin log activo
//!   se comporta como el de Rust).
//!
//! Privacidad: la ruta del perfil del usuario se sustituye por `~` en las líneas propias.
//! Límites: 10 MB por fichero (después se anota el corte) y se conservan los 10 más recientes.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const MAX_BYTES: u64 = 10 * 1024 * 1024;
const KEEP: usize = 10;

struct Sink {
    file: Option<File>,
    path: Option<PathBuf>,
    written: u64,
    home: Option<String>,
    /// stderr original (para restaurarlo al desactivar).
    #[cfg(windows)]
    old_stderr: Option<isize>,
    #[cfg(unix)]
    old_stderr: Option<i32>,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();
static T0: OnceLock<Instant> = OnceLock::new();

fn sink() -> &'static Mutex<Sink> {
    SINK.get_or_init(|| {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(|h| h.to_string_lossy().into_owned())
            .filter(|h| h.len() > 3);
        Mutex::new(Sink { file: None, path: None, written: 0, home, old_stderr: None })
    })
}

pub fn logs_dir() -> PathBuf {
    crate::config::config_dir().join("logs")
}

/// Ruta del log activo.
pub fn current() -> Option<PathBuf> {
    sink().lock().ok().and_then(|s| s.path.clone())
}

/// Escribe una línea (si el log está activo). `kind`: INFO, WARN, ERROR, PANIC…
pub fn line(kind: &str, msg: &str) {
    let t = T0.get_or_init(Instant::now).elapsed().as_secs_f64();
    let Ok(mut s) = sink().lock() else { return };
    if s.file.is_none() {
        return;
    }
    let mut text = msg.to_string();
    if let Some(h) = &s.home {
        text = text.replace(h.as_str(), "~");
    }
    let mut buf = String::new();
    for l in text.lines() {
        buf.push_str(&format!("[{t:10.3}] {kind:5} {l}\n"));
    }
    if s.written + buf.len() as u64 > MAX_BYTES {
        if s.written <= MAX_BYTES {
            let note = format!("[{t:10.3}] WARN  log cortado al llegar a {} MB\n", MAX_BYTES >> 20);
            if let Some(f) = s.file.as_mut() {
                let _ = f.write_all(note.as_bytes());
            }
            s.written = MAX_BYTES + 1;
        }
        return;
    }
    s.written += buf.len() as u64;
    if let Some(f) = s.file.as_mut() {
        let _ = f.write_all(buf.as_bytes());
        let _ = f.flush();
    }
}

#[macro_export]
macro_rules! dlog {
    ($kind:literal, $($a:tt)*) => { $crate::diag::line($kind, &format!($($a)*)) };
}

/// Fecha UTC «AAAAMMDD-HHMMSS» (algoritmo civil de H. Hinnant; sin dependencias).
pub fn utc_stamp(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Borra los logs más antiguos dejando `keep` (orden por nombre = orden temporal).
fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("kinamp-") && n.ends_with(".log")))
        .collect();
    v.sort();
    let n = v.len().saturating_sub(keep);
    for p in v.into_iter().take(n) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(windows)]
fn redirect_stderr(f: &File) -> Option<isize> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, SetStdHandle};
    // SAFETY: llamadas Win32 sin punteros; el handle del fichero vive en `Sink.file`
    // (no se cierra mientras está instalado: se restaura antes de soltarlo).
    unsafe {
        let old = GetStdHandle(STD_ERROR_HANDLE);
        (SetStdHandle(STD_ERROR_HANDLE, f.as_raw_handle() as isize) != 0).then_some(old)
    }
}

#[cfg(windows)]
fn restore_stderr(old: isize) {
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    // SAFETY: restaura el handle que devolvió GetStdHandle.
    unsafe {
        SetStdHandle(STD_ERROR_HANDLE, old);
    }
}

#[cfg(unix)]
fn redirect_stderr(f: &File) -> Option<i32> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: dup/dup2 sobre descriptores válidos; el original se guarda para restaurarlo.
    unsafe {
        let old = libc::dup(2);
        if old < 0 {
            return None;
        }
        if libc::dup2(f.as_raw_fd(), 2) < 0 {
            libc::close(old);
            return None;
        }
        Some(old)
    }
}

#[cfg(unix)]
fn restore_stderr(old: i32) {
    // SAFETY: `old` es el duplicado de stderr creado en `redirect_stderr`.
    unsafe {
        libc::dup2(old, 2);
        libc::close(old);
    }
}

/// Activa o desactiva el log. Idempotente. Devuelve error si no se puede crear el fichero.
pub fn set_enabled(on: bool) -> Result<(), String> {
    T0.get_or_init(Instant::now);
    let mut s = sink().lock().map_err(|_| "log bloqueado".to_string())?;
    if on == s.file.is_some() {
        return Ok(());
    }
    if !on {
        if let Some(old) = s.old_stderr.take() {
            restore_stderr(old);
        }
        if let Some(f) = s.file.as_mut() {
            let _ = writeln!(f, "registro desactivado");
        }
        s.file = None;
        s.path = None;
        return Ok(());
    }
    let dir = logs_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    prune(&dir, KEEP - 1);
    let path = dir.join(format!("kinamp-{}.log", utc_stamp(now_secs())));
    // Modo append: las escrituras propias y las de stderr (otro handle al mismo fichero)
    // van siempre al final, sin pisarse.
    let f = OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let err = f.try_clone().map_err(|e| e.to_string())?;
    s.old_stderr = redirect_stderr(&err);
    // El clon queda abierto mientras dure el proceso o hasta desactivar (lo usa stderr).
    std::mem::forget(err);
    s.file = Some(f);
    s.path = Some(path);
    s.written = 0;
    drop(s);
    header();
    Ok(())
}

fn header() {
    line("INFO", &format!("Kinamp {} · {} {} · ABI {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, kinamp_core::ext::ABI_TAG));
    line("INFO", &format!("ejecutable: {}", std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()));
    line("INFO", &format!("configuración: {}", crate::config::config_dir().display()));
    line("INFO", &format!("plugins: {}", crate::extplug::plugin_dir().map(|p| p.display().to_string()).unwrap_or_else(|| "(sin carpeta)".into())));
    line("INFO", "stderr de la aplicación y de los plugins redirigido a este fichero");
}

/// Gancho de pánicos: al log (si está activo) con backtrace; siempre también al gancho
/// por defecto (consola en debug).
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if current().is_some() {
            let bt = std::backtrace::Backtrace::force_capture();
            let th = std::thread::current();
            line("PANIC", &format!("hilo «{}»: {info}\n{bt}", th.name().unwrap_or("sin nombre")));
        }
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_known_dates() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(951_782_400), "20000229-000000");
        // 2026-12-04 21:55:02 UTC
        assert_eq!(utc_stamp(1_796_421_302), "20261204-215502");
    }

    #[test]
    fn prune_keeps_newest() {
        let d = std::env::temp_dir().join(format!("kinamp_diag_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for i in 0..14 {
            std::fs::write(d.join(format!("kinamp-2026120{}-0000{:02}.log", i / 10, i)), "x").unwrap();
        }
        std::fs::write(d.join("otro.txt"), "x").unwrap();
        prune(&d, 9);
        let mut v: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        assert_eq!(v.len(), 10);
        assert_eq!(v[0], "kinamp-20261200-000005.log");
        assert!(v.contains(&"otro.txt".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
