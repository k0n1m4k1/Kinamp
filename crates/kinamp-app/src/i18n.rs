//! Traducción de la interfaz (paquetes de idioma estilo gettext).
//!
//! Los textos fuente del código están en español: `tr("Abrir archivo…")` busca esa cadena en el
//! paquete del idioma activo y, si no está, la devuelve tal cual. El inglés va incrustado
//! (`lang/en.toml`); cualquier otro idioma se aporta sin recompilar con un fichero
//! `lang/<código>.toml` junto al ejecutable o en la carpeta de configuración (gana este).
//!
//! Formato del paquete (ver `lang/README.md`):
//!
//! ```toml
//! [language]
//! name = "Français"          # nombre que se muestra en Preferencias
//! fallback = "en"            # opcional: idioma de reserva (por defecto "en"; "" = español)
//!
//! [strings]
//! "Abrir archivo…" = "Ouvrir un fichier…"
//! "Cambio automático cada {} s" = "Changement automatique toutes les {} s"
//! ```
//!
//! Una cadena sin traducir (ausente o `""`) cae al idioma de reserva y, al final, al español.
//! Las plantillas de [`trf!`](crate::trf) llevan huecos `{}` (con formato opcional: `{:.1}`,
//! `{:02}`…); la traducción puede reordenarlos con `{0}`, `{1}`…

use std::collections::HashMap;
use std::fmt::{Display, Write as _};
use std::path::PathBuf;
use std::sync::Mutex;
#[cfg(not(test))]
use std::sync::RwLock;

/// Paquete inglés incrustado.
const EN_TOML: &str = include_str!("../lang/en.toml");

/// Marca una cadena como traducible sin traducirla (contextos `const`, tablas): el texto se
/// traduce donde se muestra con [`tr`]. La herramienta de extracción la reconoce.
pub const fn n_(s: &'static str) -> &'static str {
    s
}

/// Textos que los plugins entregan al host sin un literal reconocible por el extractor
/// (opciones de `Choice` y ayudas en constantes, estados de `SettingKind::Info`…). El host los
/// traduce al mostrarlos con [`tr`]; aquí solo se declaran para `tools/i18n/extract.py`.
#[allow(dead_code)]
const PLUGIN_KEYS: &[&str] = &[
    // Dispositivos (out_cpal, out_wasapi, in_mid) y unidades de CD.
    n_("(por defecto del sistema)"),
    // out_wasapi
    n_("Compartido"),
    n_("Respuesta rápida"),
    n_("Exclusivo (máxima fidelidad)"),
    n_("(ninguna unidad óptica detectada)"),
    // in_mid
    n_("GS Wavetable de Windows (gm.dls)"),
    n_("Salida MIDI del sistema"),
    // in_sdr
    n_("Asistida"),
    n_("Manual"),
    n_("AGC del sintonizador"),
    n_("50 µs (Europa)"),
    n_("75 µs (América)"),
    n_("Rejilla de 100 kHz (España/Europa). 200 kHz: canal completo, rechaza la emisora a ±200 kHz. 256 kHz: ancho de Carson, mínima distorsión con señal limpia y sin adyacentes. 150 kHz: adyacentes fuertes a ±200 kHz, a costa de distorsión en picos de modulación."),
    // in_spotify
    n_("Automática (FLAC si hay)"),
    n_("Sin sesión"),
    n_("sin credenciales guardadas"),
    n_("se conecta al usar Spotify"),
    // in_soundcloud
    n_("Sesión iniciada"),
    n_("SoundCloud: ponga su Client ID y Client Secret en Preferencias → Plugins de entrada → SoundCloud"),
    n_("SoundCloud: no existe o es privado"),
    n_("SoundCloud: demasiadas peticiones; vuelva a intentarlo más tarde"),
    n_("SoundCloud: no se ha autorizado el acceso"),
    n_("SoundCloud: sesión no válida; ciérrela en la configuración del plugin y vuelva a iniciarla"),
    n_("SoundCloud se escucha en su web: ábralo con su icono en la ventana Info"),
    n_("SoundCloud: el enlace no es un tema"),
    n_("SoundCloud: el enlace no es una lista"),
    // out_disk
    n_("Salida activa = convertir · Ctrl+R = grabar mientras suena"),
    // misc_musicbrainz
    n_("MusicBrainz: datos y portadas para etiquetas"),
    n_("Escriba al menos el título o el artista"),
    n_("MusicBrainz está ocupado; vuelva a intentarlo en unos segundos"),
    // misc_audd
    n_("AudD: ¿qué suena?"),
    // misc_lastfm, misc_listenbrainz y scrobble_common (estados)
    n_("Last.fm: falta la clave y el secreto de API"),
    n_("Last.fm: esperando la autorización en el navegador…"),
    n_("Last.fm: no se pudo autorizar; vuelva a intentarlo"),
    n_("Last.fm: sin autorizar"),
    n_("Last.fm: conectado"),
    n_("ListenBrainz: conectado"),
    n_("ListenBrainz: sin token"),
    n_("Último envío: correcto"),
    n_("Último envío: pendiente, sin conexión (se reintentará)"),
    n_("Último envío: rechazado por el servicio (revise la clave o el token)"),
    // vis_avs
    n_("Donde está la ventana"),
    n_("Principal"),
    n_("Monitor 1"),
    n_("Monitor 2"),
    n_("Monitor 3"),
    n_("Monitor 4"),
    n_("Nunca"),
    n_("Al cambiar de tema"),
    n_("Siempre"),
];

/// Paquete cargado (se guarda para siempre: las cadenas son `&'static`).
pub struct Pack {
    pub code: String,
    pub name: String,
    /// Escritura que pide una fuente de reserva (`hans`, `jpan`, `arab`, `hebr`, `deva`; vacío =
    /// basta la del sistema). `[language] script` del paquete.
    pub script: String,
    map: HashMap<&'static str, &'static str>,
    fallback: Option<&'static Pack>,
    /// Etiquetas de menú compuestas (`texto\tatajo`) ya traducidas.
    composed: Mutex<HashMap<String, &'static str>>,
}

impl Pack {
    fn get(&self, s: &str) -> Option<&'static str> {
        self.map.get(s).copied().or_else(|| self.fallback.and_then(|f| f.get(s)))
    }

    fn tr<'a>(&'static self, s: &'a str) -> &'a str {
        if let Some(t) = self.get(s) {
            return t;
        }
        // Menús: «Texto\tAtajo» → cada parte por separado (el atajo, tecla a tecla).
        let Some((text, keys)) = s.split_once('\t') else { return s };
        if let Some(t) = self.composed.lock().unwrap().get(s) {
            return t;
        }
        let keys: Vec<&str> = keys.split('+').map(|k| self.get(k).unwrap_or(k)).collect();
        let out = format!("{}\t{}", self.get(text).unwrap_or(text), keys.join("+"));
        let out: &'static str = Box::leak(out.into_boxed_str());
        self.composed.lock().unwrap().insert(s.to_string(), out);
        out
    }
}

/// Paquete leído: nombre, idioma de reserva y cadenas traducidas.
type Parsed = (Option<String>, Option<String>, Vec<(String, String)>);

/// Lee un paquete en formato TOML: `(nombre, reserva, cadenas)`.
fn parse_pack(text: &str) -> Result<Parsed, String> {
    let t: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let head = t.get("language").and_then(|v| v.as_table());
    let name = head.and_then(|h| h.get("name")).and_then(|v| v.as_str()).map(str::to_string);
    let fallback = head.and_then(|h| h.get("fallback")).and_then(|v| v.as_str()).map(str::to_string);
    let mut strings = Vec::new();
    if let Some(s) = t.get("strings").and_then(|v| v.as_table()) {
        for (k, v) in s {
            if let Some(v) = v.as_str().filter(|v| !v.is_empty()) {
                strings.push((k.clone(), v.to_string()));
            }
        }
    }
    Ok((name, fallback, strings))
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Carpetas de paquetes externos, de menor a mayor prioridad.
fn pack_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("lang"))) {
        v.push(d);
    }
    let c = crate::config::config_dir().join("lang");
    if !v.contains(&c) {
        v.push(c);
    }
    v
}

/// Ficheros `<código>.toml` de una carpeta.
fn pack_files(dir: &std::path::Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(String, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("toml")))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_ascii_lowercase(), p)))
        .filter(|(c, _)| valid_code(c))
        .collect();
    v.sort();
    v
}

/// Código de idioma admitido como nombre de fichero: `fr`, `pt-br`, `zh_tw`…
fn valid_code(c: &str) -> bool {
    !c.is_empty() && c.len() <= 12 && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_') && c != "auto"
}

/// Paquetes ya cargados (por código).
static PACKS: Mutex<Option<HashMap<String, &'static Pack>>> = Mutex::new(None);
/// Paquete activo; `None` = español (textos fuente).
#[cfg(not(test))]
static CURRENT: RwLock<Option<&'static Pack>> = RwLock::new(None);

#[cfg(not(test))]
fn active() -> Option<&'static Pack> {
    *CURRENT.read().unwrap()
}

#[cfg(not(test))]
fn set_active(p: Option<&'static Pack>) {
    *CURRENT.write().unwrap() = p;
}

// En las pruebas el idioma es de cada hilo: las que cambian de idioma no afectan a las que
// comprueban textos en español.
#[cfg(test)]
thread_local! {
    static CURRENT: std::cell::Cell<Option<&'static Pack>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn active() -> Option<&'static Pack> {
    CURRENT.with(|c| c.get())
}

#[cfg(test)]
fn set_active(p: Option<&'static Pack>) {
    CURRENT.with(|c| c.set(p));
}

/// Construye un paquete con sus cadenas (las de los textos, en orden: las últimas ganan).
fn build(code: &str, texts: &[String], fallback: Option<&'static Pack>, default_name: &str) -> &'static Pack {
    let mut map = HashMap::new();
    let mut name = None;
    let mut script = String::new();
    for t in texts {
        if let Some(sc) = toml::from_str::<toml::Table>(t).ok().and_then(|t| t.get("language")?.get("script")?.as_str().map(str::to_string)) {
            script = sc;
        }
        match parse_pack(t) {
            Ok((n, _, strings)) => {
                name = n.or(name);
                for (k, v) in strings {
                    map.insert(leak(k), leak(v));
                }
            }
            Err(e) => eprintln!("lang/{code}.toml: {e}"),
        }
    }
    Box::leak(Box::new(Pack {
        code: code.to_string(),
        name: name.unwrap_or_else(|| default_name.to_string()),
        script,
        map,
        fallback,
        composed: Mutex::new(HashMap::new()),
    }))
}

/// Textos de los paquetes externos de `code` (de menor a mayor prioridad).
fn external_texts(code: &str) -> Vec<String> {
    pack_dirs()
        .iter()
        .flat_map(|d| pack_files(d))
        .filter(|(c, _)| c == code)
        .filter_map(|(_, p)| std::fs::read_to_string(p).ok())
        .collect()
}

/// Paquete de `code` (cargado una vez). `None` para el español sin paquete externo.
fn pack(code: &str) -> Option<&'static Pack> {
    if let Some(p) = PACKS.lock().unwrap().get_or_insert_with(HashMap::new).get(code) {
        return Some(p);
    }
    let ext = external_texts(code);
    let p = match code {
        "es" if ext.is_empty() => return None,
        "es" => build("es", &ext, None, "Español"),
        "en" => {
            let mut texts = vec![EN_TOML.to_string()];
            texts.extend(ext);
            build("en", &texts, None, "English")
        }
        _ => {
            if ext.is_empty() {
                return pack("en");
            }
            // Reserva declarada en la cabecera del último fichero (por defecto, inglés).
            let fb = ext.iter().rev().find_map(|t| parse_pack(t).ok().and_then(|(_, f, _)| f)).unwrap_or_else(|| "en".into());
            let fallback = if fb.is_empty() || fb == "es" || fb == code { None } else { pack(&fb) };
            build(code, &ext, fallback, code)
        }
    };
    PACKS.lock().unwrap().get_or_insert_with(HashMap::new).insert(code.to_string(), p);
    Some(p)
}

/// Traduce `s` (texto fuente en español) al idioma activo. Sin traducción, devuelve `s`.
pub fn tr(s: &str) -> &str {
    match active() {
        Some(p) => p.tr(s),
        None => s,
    }
}

/// Ajuste de plugin con etiqueta, ayuda, unidad y botón traducidos. La clave, el valor por
/// defecto y las opciones de `Choice` no cambian: son valores que se guardan (las opciones se
/// traducen al mostrarlas).
pub fn tr_setting(mut d: kinamp_core::SettingDef) -> kinamp_core::SettingDef {
    use kinamp_core::SettingKind;
    d.label = tr(d.label);
    d.help = tr(d.help);
    match &mut d.kind {
        SettingKind::Int { unit, .. } | SettingKind::Float { unit, .. } => *unit = tr(unit),
        SettingKind::Action { button } => *button = tr(button),
        _ => {}
    }
    d
}

/// Coma decimal en los números de `s` («0.5» → «0,5»), salvo en inglés (punto decimal).
pub fn decimal_comma(s: String) -> String {
    if current() == "en" { s } else { s.replace('.', ",") }
}

/// «67.244»: separador de miles del idioma (a partir de cinco cifras).
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    if s.len() < 5 {
        return s;
    }
    let sep = if matches!(current().as_str(), "en" | "ja" | "zh-cn" | "he" | "hi" | "ar") { ',' } else if matches!(current().as_str(), "fr" | "ru" | "uk" | "pl" | "nb") { '\u{a0}' } else { '.' };
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// Escritura del idioma activo que necesita fuente de reserva (vacío = ninguna).
pub fn script() -> String {
    active().map(|p| p.script.clone()).unwrap_or_default()
}

/// Código del idioma activo (`es`, `en`, …).
pub fn current() -> String {
    active().map(|p| p.code.clone()).unwrap_or_else(|| "es".into())
}

/// Activa el idioma `code` (`auto` = el del sistema). Devuelve el código efectivo.
pub fn set_language(code: &str) -> String {
    let code = if code.is_empty() || code == "auto" { resolve(&detect_system()) } else { code.to_ascii_lowercase() };
    let p = if code == "es" { pack("es") } else { pack(&code).or_else(|| pack("en")) };
    set_active(p);
    current()
}

/// Primer arranque: sin idioma guardado se detecta el del sistema y se guarda. Devuelve
/// `true` si `cfg_lang` ha cambiado (hay que guardar la configuración).
pub fn init(cfg_lang: &mut String) -> bool {
    if let Ok(v) = std::env::var("KINAMP_LANG")
        && !v.is_empty()
    {
        set_language(&v);
        return false;
    }
    if cfg_lang.is_empty() {
        *cfg_lang = set_language("auto");
        true
    } else {
        set_language(cfg_lang);
        false
    }
}

/// Idioma del sistema tal como lo da el SO (`es-ES`, `en_US.UTF-8`…); vacío si no se sabe.
pub fn detect_system() -> String {
    #[cfg(windows)]
    {
        win_ui_language()
    }
    #[cfg(not(windows))]
    {
        let env = env_locale(|k| std::env::var(k).ok());
        #[cfg(target_os = "macos")]
        if env.is_empty() {
            return std::process::Command::new("defaults")
                .args(["read", "-g", "AppleLocale"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
        }
        env
    }
}

/// Locale de las variables POSIX, por orden de prioridad (`C`/`POSIX` no cuentan).
pub fn env_locale(get: impl Fn(&str) -> Option<String>) -> String {
    for k in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(v) = get(k).filter(|v| !v.is_empty() && v != "C" && v != "POSIX" && !v.starts_with("C.")) {
            return v;
        }
    }
    String::new()
}

#[cfg(windows)]
fn win_ui_language() -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
        fn LCIDToLocaleName(locale: u32, name: *mut u16, cch: i32, flags: u32) -> i32;
    }
    // SAFETY: funciones de kernel32 sin precondiciones; el búfer tiene el tamaño indicado.
    unsafe {
        let id = GetUserDefaultUILanguage();
        let mut buf = [0u16; 85];
        let n = LCIDToLocaleName(id as u32, buf.as_mut_ptr(), buf.len() as i32, 0);
        if n > 1 {
            return String::from_utf16_lossy(&buf[..n as usize - 1]);
        }
        // Sin nombre: idioma primario 0x0A = español.
        if id & 0x3FF == 0x0A { "es".into() } else { String::new() }
    }
}

/// Idioma que se usa para una etiqueta del sistema: `es*` → español; si hay paquete externo,
/// el más concreto (`pt-BR` → `pt-br` y si no `pt`; `zh-Hans-CN` → `zh-cn`); si no, inglés.
pub fn resolve(tag: &str) -> String {
    let codes: Vec<String> = pack_dirs().iter().flat_map(|d| pack_files(d)).map(|(c, _)| c).collect();
    resolve_in(tag, &codes)
}

fn resolve_in(tag: &str, codes: &[String]) -> String {
    // `es_ES.UTF-8@euro` → [`es`, `es`]; `zh-Hans-CN` → [`zh`, `hans`, `cn`].
    let parts: Vec<String> = tag.split(['.', '@']).next().unwrap_or("").split(['-', '_']).filter(|p| !p.is_empty()).map(|p| p.to_ascii_lowercase()).collect();
    let Some(base) = parts.first().cloned() else { return "en".into() };
    if base == "es" {
        return "es".into();
    }
    if base == "en" {
        return "en".into();
    }
    let has = |c: &str| codes.iter().any(|x| x == c);
    // Noruego: `no` (genérico) y `nn` (nynorsk) usan el paquete de bokmål.
    let base = if matches!(base.as_str(), "no" | "nn") && has("nb") { "nb".to_string() } else { base };
    // Región (o escritura) concreta primero, luego el idioma base.
    for p in parts.iter().skip(1) {
        let c = format!("{base}-{p}");
        if has(&c) {
            return c;
        }
    }
    if has(&base) {
        return base;
    }
    // Chino: cualquier variante usa el paquete chino que haya.
    if let Some(c) = codes.iter().find(|c| c.split('-').next() == Some(base.as_str())) {
        return c.clone();
    }
    "en".into()
}

/// Idioma ofrecido en Preferencias.
#[derive(Clone, Debug, PartialEq)]
pub struct LangInfo {
    pub code: String,
    pub name: String,
}

/// Español, inglés y los paquetes externos encontrados (por código).
pub fn available() -> Vec<LangInfo> {
    let mut v = vec![LangInfo { code: "es".into(), name: "Español".into() }, LangInfo { code: "en".into(), name: "English".into() }];
    for d in pack_dirs() {
        for (code, p) in pack_files(&d) {
            if v.iter().any(|l| l.code == code) {
                continue;
            }
            let name = std::fs::read_to_string(&p).ok().and_then(|t| parse_pack(&t).ok()).and_then(|(n, _, _)| n).unwrap_or_else(|| code.clone());
            v.push(LangInfo { code, name });
        }
    }
    v
}

/// Formatea una plantilla de [`trf!`](crate::trf): `{}` toma el siguiente argumento, `{n}` el
/// n-ésimo; admite `:` con alineación (`<`, `>`, `^`), `+`, `0`, ancho y `.precisión`.
/// `{{` y `}}` son llaves literales.
pub fn format(tpl: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let mut next = 0usize;
    let mut it = tpl.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '{' if it.peek().map(|p| p.1) == Some('{') => {
                it.next();
                out.push('{');
            }
            '}' if it.peek().map(|p| p.1) == Some('}') => {
                it.next();
                out.push('}');
            }
            '{' => {
                let Some(end) = tpl[i..].find('}') else {
                    out.push_str(&tpl[i..]);
                    break;
                };
                let inner = &tpl[i + 1..i + end];
                while it.peek().is_some_and(|p| p.0 <= i + end) {
                    it.next();
                }
                let (idx, spec) = inner.split_once(':').unwrap_or((inner, ""));
                let n = if idx.trim().is_empty() {
                    next += 1;
                    next - 1
                } else {
                    idx.trim().parse().unwrap_or(usize::MAX)
                };
                match args.get(n) {
                    Some(a) => out.push_str(&apply_spec(*a, spec)),
                    None => {
                        let _ = write!(out, "{{{inner}}}");
                    }
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn apply_spec(a: &dyn Display, spec: &str) -> String {
    if spec.is_empty() {
        return a.to_string();
    }
    let mut s = spec;
    let mut align = None;
    let mut fill = ' ';
    let mut cs = s.chars();
    if let (Some(f), Some(al)) = (cs.next(), cs.next())
        && matches!(al, '<' | '>' | '^')
    {
        fill = f;
        align = Some(al);
        s = &s[f.len_utf8() + 1..];
    } else if let Some(al) = s.chars().next().filter(|c| matches!(c, '<' | '>' | '^')) {
        align = Some(al);
        s = &s[1..];
    }
    let plus = s.starts_with('+');
    if plus {
        s = &s[1..];
    }
    let zero = s.starts_with('0');
    if zero {
        s = &s[1..];
    }
    let (w, p) = match s.split_once('.') {
        Some((w, p)) => (w, p.parse::<usize>().ok()),
        None => (s, None),
    };
    let width: usize = w.parse().unwrap_or(0);
    let body = match (plus, p) {
        (false, None) => a.to_string(),
        (false, Some(p)) => format!("{a:.p$}"),
        (true, None) => format!("{a:+}"),
        (true, Some(p)) => format!("{a:+.p$}"),
    };
    let len = body.chars().count();
    if len >= width {
        return body;
    }
    let pad = width - len;
    if zero && align.is_none() {
        let (sign, digits) = if body.starts_with(['-', '+']) { body.split_at(1) } else { ("", body.as_str()) };
        return format!("{sign}{}{digits}", "0".repeat(pad));
    }
    // Sin alineación: números a la derecha, texto a la izquierda (como `format!`).
    let align = align.unwrap_or(if body.trim().parse::<f64>().is_ok() { '>' } else { '<' });
    let f: String = std::iter::repeat_n(fill, pad).collect();
    match align {
        '>' => format!("{f}{body}"),
        '^' => {
            let l: String = std::iter::repeat_n(fill, pad / 2).collect();
            let r: String = std::iter::repeat_n(fill, pad - pad / 2).collect();
            format!("{l}{body}{r}")
        }
        _ => format!("{body}{f}"),
    }
}

/// `trf!("Cambio automático cada {} s", secs)`: traduce la plantilla y la rellena (ver
/// [`i18n::format`](crate::i18n::format)). Devuelve `String`.
#[macro_export]
macro_rules! trf {
    ($fmt:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::format($crate::i18n::tr($fmt), &[$(&$arg as &dyn ::std::fmt::Display),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_from(text: &str, fallback: Option<&'static Pack>) -> &'static Pack {
        build("xx", &[text.to_string()], fallback, "xx")
    }

    #[test]
    fn pack_parse_and_fallback() {
        let en = build("en", &[EN_TOML.to_string()], None, "English");
        let fr = pack_from(
            "[language]\nname = \"Français\"\n[strings]\n\"Abrir archivo…\" = \"Ouvrir…\"\n\"Vacío\" = \"\"\n\"Espacio\" = \"Espace\"\n",
            Some(en),
        );
        assert_eq!(fr.name, "Français");
        assert_eq!(fr.tr("Abrir archivo…"), "Ouvrir…");
        // Sin traducir en el paquete → inglés → español.
        assert_eq!(fr.tr("Preferencias…"), en.tr("Preferencias…"));
        assert_ne!(en.tr("Preferencias…"), "Preferencias…");
        assert_eq!(fr.tr("Vacío"), "Vacío");
        assert_eq!(fr.tr("texto que no existe"), "texto que no existe");
        // Menú: texto y atajo por separado.
        assert_eq!(fr.tr("Abrir archivo…\tCtrl+Espacio"), "Ouvrir…\tCtrl+Espace");
        assert!(parse_pack("esto no es toml = = ").is_err());
    }

    #[test]
    fn format_templates() {
        assert_eq!(format("Cada {} s", &[&5]), "Cada 5 s");
        assert_eq!(format("{1} de {0}", &[&"a", &"b"]), "b de a");
        assert_eq!(format("{:.1} dB", &[&-3.25f64]), "-3.2 dB");
        assert_eq!(format("{:+.1} dB", &[&3.0f64]), "+3.0 dB");
        assert_eq!(format("{:02}:{:02}", &[&3, &7]), "03:07");
        assert_eq!(format("[{:>4}][{:<3}][{:^5}]", &[&7, &"a", &"b"]), "[   7][a  ][  b  ]");
        assert_eq!(format("{{x}} {}", &[&1]), "{x} 1");
        assert_eq!(format("falta {}", &[]), "falta {}");
        assert_eq!(format("ñ {} ü", &[&"á"]), "ñ á ü");
        let n = 3;
        assert_eq!(crate::trf!("Cambio automático cada {} s", n), format(tr("Cambio automático cada {} s"), &[&3]));
    }

    #[test]
    fn resolve_tags() {
        let codes: Vec<String> = ["ca", "zh-cn", "pt", "pt-br"].iter().map(|s| s.to_string()).collect();
        assert_eq!(resolve_in("es-ES", &codes), "es");
        assert_eq!(resolve_in("ca-ES-valencia", &codes), "ca");
        assert_eq!(resolve_in("ca_ES.UTF-8", &codes), "ca");
        assert_eq!(resolve_in("zh-CN", &codes), "zh-cn");
        assert_eq!(resolve_in("zh-Hans-CN", &codes), "zh-cn");
        assert_eq!(resolve_in("zh_TW.UTF-8", &codes), "zh-cn");
        assert_eq!(resolve_in("pt-BR", &codes), "pt-br");
        assert_eq!(resolve_in("pt-PT", &codes), "pt");
        assert_eq!(resolve_in("fr-FR", &codes), "en");
        let nb: Vec<String> = ["nb"].iter().map(|s| s.to_string()).collect();
        assert_eq!(resolve_in("nb-NO", &nb), "nb");
        assert_eq!(resolve_in("no_NO.UTF-8", &nb), "nb");
        assert_eq!(resolve_in("nn-NO", &nb), "nb");
        assert_eq!(resolve_in("", &codes), "en");
    }

    #[test]
    fn detect_env() {
        let env = |m: &'static [(&'static str, &'static str)]| move |k: &str| m.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string());
        assert_eq!(env_locale(env(&[("LANG", "es_ES.UTF-8")])), "es_ES.UTF-8");
        assert_eq!(env_locale(env(&[("LANG", "es_ES.UTF-8"), ("LC_ALL", "fr_FR")])), "fr_FR");
        assert_eq!(env_locale(env(&[("LC_ALL", "C"), ("LC_MESSAGES", "de_DE")])), "de_DE");
        assert_eq!(env_locale(env(&[])), "");
        assert_eq!(resolve("es_ES.UTF-8"), "es");
        assert_eq!(resolve("es-419"), "es");
        assert_eq!(resolve("en-GB"), "en");
        assert_eq!(resolve("de_DE"), "en");
        assert_eq!(resolve(""), "en");
    }

    #[test]
    fn global_switch() {
        let mut cfg = String::from("en");
        assert!(!init(&mut cfg) || std::env::var("KINAMP_LANG").is_ok());
        if std::env::var("KINAMP_LANG").is_err() {
            assert_eq!(current(), "en");
            assert_eq!(tr("Preferencias…"), pack("en").unwrap().tr("Preferencias…"));
        }
        set_language("es");
        assert_eq!(current(), "es");
        assert_eq!(tr("Preferencias…"), "Preferencias…");
        let langs = available();
        assert_eq!(langs[0].code, "es");
        assert_eq!(langs[1].code, "en");
    }

    /// `en.toml` es válido y traduce todas las claves del código (mismas reglas que
    /// `tools/i18n/extract.py`, que lo actualiza con `--update`).
    #[test]
    fn en_covers_all_keys() {
        let (name, _, strings) = parse_pack(EN_TOML).expect("lang/en.toml inválido");
        assert_eq!(name.as_deref(), Some("English"));
        let have: std::collections::HashSet<&str> = strings.iter().map(|(k, _)| k.as_str()).collect();
        let keys = scan::collect();
        assert!(keys.len() > 300, "pocas claves: {}", keys.len());
        let missing: Vec<&String> = keys.iter().filter(|k| !have.contains(k.as_str())).collect();
        assert!(missing.is_empty(), "claves sin traducir en lang/en.toml (python tools/i18n/extract.py): {missing:#?}");
        // Los huecos de las plantillas se conservan (mismo número de `{`).
        for (k, v) in &strings {
            assert_eq!(k.matches('{').count(), v.matches('{').count(), "huecos distintos en {k:?} → {v:?}");
        }
    }

    /// Port mínimo del extractor de `tools/i18n/extract.py` (tokens de Rust, sin comentarios).
    mod scan {
        use std::path::{Path, PathBuf};

        #[derive(PartialEq, Debug, Clone)]
        enum Tok {
            Str(String),
            Id(String),
            Op(char),
        }

        fn unescape(s: &str) -> String {
            let mut out = String::new();
            let mut it = s.chars().peekable();
            while let Some(c) = it.next() {
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match it.next() {
                    Some('\n' | '\r') => {
                        while it.peek().is_some_and(|c| c.is_whitespace()) {
                            it.next();
                        }
                    }
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('0') => out.push('\0'),
                    Some('x') => {
                        let h: String = it.by_ref().take(2).collect();
                        out.push(u8::from_str_radix(&h, 16).unwrap() as char);
                    }
                    Some('u') => {
                        let h: String = it.by_ref().skip(1).take_while(|c| *c != '}').collect();
                        out.push(char::from_u32(u32::from_str_radix(&h, 16).unwrap()).unwrap());
                    }
                    Some(o) => out.push(o),
                    None => {}
                }
            }
            out
        }

        fn tokens(src: &str) -> Vec<Tok> {
            let b: Vec<char> = src.chars().collect();
            let n = b.len();
            let at = |i: usize, s: &str| s.chars().enumerate().all(|(k, c)| b.get(i + k) == Some(&c));
            let mut v = Vec::new();
            let mut i = 0;
            while i < n {
                let c = b[i];
                if c.is_whitespace() {
                    i += 1;
                } else if at(i, "//") {
                    while i < n && b[i] != '\n' {
                        i += 1;
                    }
                } else if at(i, "/*") {
                    let mut d = 1;
                    i += 2;
                    while i < n && d > 0 {
                        if at(i, "/*") {
                            d += 1;
                            i += 2;
                        } else if at(i, "*/") {
                            d -= 1;
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                } else if c == '"' || ((c == 'b' || c == 'c') && b.get(i + 1) == Some(&'"')) {
                    let start = i + if c == '"' { 1 } else { 2 };
                    let mut j = start;
                    while j < n && b[j] != '"' {
                        j += if b[j] == '\\' { 2 } else { 1 };
                    }
                    let s: String = b[start..j].iter().collect();
                    v.push(if c == '"' { Tok::Str(unescape(&s)) } else { Tok::Op('"') });
                    i = j + 1;
                } else if (c == 'r' || ((c == 'b' || c == 'c') && b.get(i + 1) == Some(&'r'))) && {
                    let k = i + if c == 'r' { 1 } else { 2 };
                    let h = b[k..].iter().take_while(|c| **c == '#').count();
                    b.get(k + h) == Some(&'"')
                } {
                    let k = i + if c == 'r' { 1 } else { 2 };
                    let h = b[k..].iter().take_while(|c| **c == '#').count();
                    let close: String = std::iter::once('"').chain(std::iter::repeat_n('#', h)).collect();
                    let mut j = k + h + 1;
                    while j < n && !at(j, &close) {
                        j += 1;
                    }
                    let s: String = b[k + h + 1..j].iter().collect();
                    v.push(if c == 'r' { Tok::Str(s) } else { Tok::Op('"') });
                    i = j + close.chars().count();
                } else if c == '\'' {
                    // Carácter o lifetime.
                    if b.get(i + 1) == Some(&'\\') {
                        i += 2;
                        while i < n && b[i] != '\'' {
                            i += 1;
                        }
                        i += 1;
                    } else if b.get(i + 2) == Some(&'\'') {
                        i += 3;
                    } else {
                        i += 1;
                    }
                } else if c.is_alphabetic() || c == '_' {
                    let mut j = i;
                    while j < n && (b[j].is_alphanumeric() || b[j] == '_') {
                        j += 1;
                    }
                    v.push(Tok::Id(b[i..j].iter().collect()));
                    i = j;
                } else {
                    v.push(Tok::Op(c));
                    i += 1;
                }
            }
            v
        }

        fn id(t: Option<&Tok>, s: &str) -> bool {
            matches!(t, Some(Tok::Id(x)) if x == s)
        }

        fn str_at(t: &[Tok], i: usize) -> Option<&String> {
            match t.get(i) {
                Some(Tok::Str(s)) => Some(s),
                _ => None,
            }
        }

        fn app_keys(t: &[Tok], out: &mut Vec<String>) {
            for i in 0..t.len() {
                let Tok::Id(v) = &t[i] else { continue };
                if !matches!(v.as_str(), "tr" | "trf" | "n_") || (i > 0 && t[i - 1] == Tok::Op('.')) {
                    continue;
                }
                let mut j = i + 1;
                if v == "trf" {
                    if t.get(j) != Some(&Tok::Op('!')) {
                        continue;
                    }
                    j += 1;
                }
                if t.get(j) == Some(&Tok::Op('('))
                    && let Some(s) = str_at(t, j + 1)
                {
                    out.push(s.clone());
                }
            }
        }

        fn plugin_keys(t: &[Tok], out: &mut Vec<String>) {
            for i in 0..t.len() {
                let Tok::Id(v) = &t[i] else { continue };
                if matches!(v.as_str(), "label" | "help" | "button" | "unit" | "name" | "description")
                    && t.get(i + 1) == Some(&Tok::Op(':'))
                    && let Some(s) = str_at(t, i + 2)
                    && t.get(i + 3) != Some(&Tok::Op('.'))
                {
                    out.push(s.clone());
                }
                if (v == "float" || v == "boolean") && t.get(i + 1) == Some(&Tok::Op('(')) && (0..3).all(|k| str_at(t, i + 2 + 2 * k).is_some()) {
                    out.push(str_at(t, i + 4).unwrap().clone());
                    out.push(str_at(t, i + 6).unwrap().clone());
                }
                if v == "fn" && (id(t.get(i + 1), "name") || id(t.get(i + 1), "description")) {
                    let mut j = i + 2;
                    while j < t.len() && t[j] != Tok::Op('{') {
                        j += 1;
                    }
                    if let Some(s) = str_at(t, j + 1)
                        && t.get(j + 2) == Some(&Tok::Op('}'))
                    {
                        out.push(s.clone());
                    }
                }
                if v == "EFFECTS" && i > 0 && id(t.get(i - 1), "const") {
                    let mut j = i;
                    while t[j] != Tok::Op('=') {
                        j += 1;
                    }
                    let mut depth = 0;
                    for x in &t[j + 1..] {
                        match x {
                            Tok::Op('[') => depth += 1,
                            Tok::Op(']') => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            Tok::Str(s) if depth == 1 => out.push(s.clone()),
                            _ => {}
                        }
                    }
                }
            }
        }

        fn rs_files(d: &Path, out: &mut Vec<PathBuf>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            v.sort();
            for p in v {
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                if p.is_dir() {
                    if name != "target" && name != "tests" {
                        rs_files(&p, out);
                    }
                } else if name.ends_with(".rs") {
                    out.push(p);
                }
            }
        }

        /// Claves (tras partir las etiquetas de menú `texto\tatajo`).
        pub fn collect() -> Vec<String> {
            let app = Path::new(env!("CARGO_MANIFEST_DIR"));
            let crates = app.parent().unwrap();
            let mut raw = Vec::new();
            let mut files = Vec::new();
            rs_files(&app.join("src"), &mut files);
            for f in &files {
                let src = std::fs::read_to_string(f).unwrap();
                // Las cadenas del módulo de pruebas de i18n.rs son de ejemplo.
                let src = if f.ends_with("i18n.rs") { src.split("#[cfg(test)]").next().unwrap().to_string() } else { src };
                app_keys(&tokens(&src), &mut raw);
            }
            let mut files = Vec::new();
            rs_files(&crates.join("plugins"), &mut files);
            rs_files(&crates.join("vis_avs_proto").join("src"), &mut files);
            for f in files.iter().filter(|f| f.components().any(|c| c.as_os_str() == "src")) {
                plugin_keys(&tokens(&std::fs::read_to_string(f).unwrap()), &mut raw);
            }
            let keep = |k: &str| k.chars().count() == 1 || matches!(k, "Ctrl" | "Alt" | "Shift" | "Cmd" | "Tab" | "Esc") || (k.starts_with('F') && k[1..].parse::<u8>().is_ok());
            let mut keys: Vec<String> = Vec::new();
            for k in raw {
                let parts: Vec<String> = match k.split_once('\t') {
                    None => vec![k],
                    Some((a, b)) => std::iter::once(a.to_string()).chain(b.split('+').filter(|x| !keep(x)).map(str::to_string)).collect(),
                };
                for p in parts {
                    if !p.trim().is_empty() && !keys.contains(&p) {
                        keys.push(p);
                    }
                }
            }
            keys
        }
    }
}
