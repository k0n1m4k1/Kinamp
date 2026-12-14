//! Configuración (`spotify-probe.toml` junto al .exe) y registro de depuración.
//!
//! - `log = true|false` activa el fichero `logs/spotify-probe-AAAAMMDD-HHMMSS.log` (hora UTC)
//!   junto al .exe (o en la carpeta de caché si no se puede escribir ahí).
//! - Todo lo que se muestra en consola va también al log, más los mensajes de librespot al
//!   nivel `log_level` y los pánicos con backtrace.
//! - Se ocultan los secretos: secuencias de ≥ 32 caracteres tipo base64/hex (tokens, blobs de
//!   credenciales) y el nombre de usuario de la cuenta.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub struct Config {
    pub log: bool,
    pub log_level: log::LevelFilter,
    pub os: String,
    pub keymaster: bool,
    pub secs: f64,
    pub track: String,
    pub pause: bool,
}

const DEFAULT: &str = r#"# Configuración de spotify-probe. Los argumentos de línea de órdenes tienen prioridad.

# Registro de depuración en logs\ junto al .exe: true o false.
log = true
# Detalle de los mensajes de librespot en el log: error, warn, info, debug, trace.
# (trace puede incluir datos de protocolo; los secretos se ocultan igualmente).
log_level = "debug"

# Plataforma que se declara a Spotify: "" = la del sistema, "android" = móvil Android.
os = ""
# true: usa el client_id de escritorio (keymaster) también en modo android.
keymaster = false

# Segundos de audio a decodificar en memoria (no se guarda audio).
secs = 30
# Pista concreta (spotify:track:…); vacío = la primera de su primera lista.
track = ""

# Esperar Intro antes de cerrar (útil al lanzarlo con doble clic).
pause = true
"#;

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_else(|| PathBuf::from("."))
}

/// Lee `spotify-probe.toml` (lo crea con valores por defecto si no existe). Formato
/// `clave = valor` por línea; un valor inválido se informa y se usa el de por defecto.
pub fn load_config() -> (Config, PathBuf, Vec<String>) {
    let path = exe_dir().join("spotify-probe.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => {
            let _ = std::fs::write(&path, DEFAULT);
            DEFAULT.to_string()
        }
    };
    let mut c = Config { log: true, log_level: log::LevelFilter::Debug, os: String::new(), keymaster: false, secs: 30.0, track: String::new(), pause: true };
    let mut warn = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            warn.push(format!("config línea {}: sin «=»", n + 1));
            continue;
        };
        let (k, v) = (k.trim(), v.trim().trim_matches('"'));
        let ok = match k {
            "log" => v.parse().map(|b| c.log = b).is_ok(),
            "log_level" => v.parse().map(|l| c.log_level = l).is_ok(),
            "os" => {
                c.os = v.to_string();
                true
            }
            "keymaster" => v.parse().map(|b| c.keymaster = b).is_ok(),
            "secs" => v.parse::<f64>().ok().filter(|s| *s > 0.0 && *s <= 600.0).map(|s| c.secs = s).is_some(),
            "track" => {
                c.track = v.to_string();
                true
            }
            "pause" => v.parse().map(|b| c.pause = b).is_ok(),
            _ => {
                warn.push(format!("config línea {}: clave desconocida «{k}»", n + 1));
                true
            }
        };
        if !ok {
            warn.push(format!("config línea {}: valor inválido para {k}: «{v}»", n + 1));
        }
    }
    (c, path, warn)
}

struct Sink {
    file: Option<File>,
    secrets: Vec<String>,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();
static T0: OnceLock<Instant> = OnceLock::new();

fn sink() -> &'static Mutex<Sink> {
    SINK.get_or_init(|| Mutex::new(Sink { file: None, secrets: Vec::new() }))
}

/// Oculta secuencias largas tipo token y los secretos registrados.
pub fn redact(s: &str, secrets: &[String]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 32 {
            out.push_str("<OCULTO>");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || "+/=_-".contains(ch) {
            run.push(ch);
        } else {
            flush(&mut run, &mut out);
            out.push(ch);
        }
    }
    flush(&mut run, &mut out);
    for sec in secrets.iter().filter(|s| s.len() >= 3) {
        out = out.replace(sec.as_str(), "<USUARIO>");
    }
    out
}

/// Escribe una línea en consola y en el log (si está activo).
pub fn line(kind: &str, msg: &str) {
    let t = T0.get_or_init(Instant::now).elapsed().as_secs_f64();
    if let Ok(mut s) = sink().lock() {
        let text = redact(msg, &s.secrets);
        if kind == "OUT" {
            println!("{text}");
        } else if kind == "ERR" || kind == "PANIC" {
            eprintln!("{text}");
        }
        if let Some(f) = s.file.as_mut() {
            for l in text.lines() {
                let _ = writeln!(f, "[{t:9.3}] {kind:5} {l}");
            }
            let _ = f.flush();
        }
    }
}

/// Nombre que no debe aparecer en el log (usuario de la cuenta).
pub fn add_secret(s: String) {
    if let Ok(mut k) = sink().lock() {
        k.secrets.push(s);
    }
}

#[macro_export]
macro_rules! out {
    ($($a:tt)*) => { $crate::diag::line("OUT", &format!($($a)*)) };
}
#[macro_export]
macro_rules! fail {
    ($($a:tt)*) => { $crate::diag::line("ERR", &format!($($a)*)) };
}

struct LibLog;

impl log::Log for LibLog {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            line(r.level().as_str(), &format!("{}: {}", r.target(), r.args()));
        }
    }
    fn flush(&self) {}
}

/// Fecha UTC «AAAAMMDD-HHMMSS» sin dependencias (algoritmo civil de H. Hinnant).
fn utc_stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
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

/// Activa el log (si `cfg.log`), el puente de `log` para librespot y el gancho de pánicos.
/// Devuelve la ruta del fichero de log.
pub fn init(cfg: &Config, fallback_dir: &std::path::Path) -> Option<PathBuf> {
    T0.get_or_init(Instant::now);
    let mut path = None;
    if cfg.log {
        let name = format!("spotify-probe-{}.log", utc_stamp());
        for dir in [exe_dir().join("logs"), fallback_dir.join("logs")] {
            if std::fs::create_dir_all(&dir).is_ok()
                && let Ok(f) = File::create(dir.join(&name))
            {
                sink().lock().unwrap().file = Some(f);
                path = Some(dir.join(&name));
                break;
            }
        }
        let _ = log::set_boxed_logger(Box::new(LibLog));
        log::set_max_level(cfg.log_level);
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let th = std::thread::current();
        line("PANIC", &format!("pánico en el hilo «{}»: {info}\n{bt}", th.name().unwrap_or("?")));
        if !sink().lock().map(|s| s.file.is_some()).unwrap_or(false) {
            prev(info);
        }
    }));
    path
}
