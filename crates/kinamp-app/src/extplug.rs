//! Carga de plugins externos (`<exe>/plugins/*.dll|*.so`) con ABI de Rust.
//!
//! - Descubrimiento: una biblioteca nueva o modificada se carga UNA vez para leer sus
//!   metadatos (id, nombre, extensiones, ajustes), que se guardan en `plugins.toml`;
//!   después se descarga.
//! - En el registro solo hay proxies con esos metadatos. La biblioteca se carga la
//!   primera vez que el plugin se usa de verdad (probe/open/ajustes): el registro solo
//!   llama a los plugins activados, así que un plugin desactivado no se carga nunca.
//! - Seguridad de ABI: `kinamp_abi` (ABI C) debe coincidir con `ABI_TAG` del host
//!   (versión de kinamp-core + rustc exacto) antes de llamar a `kinamp_plugins`.
//! - Una biblioteca cargada para uso no se descarga (su código respalda los vtables).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use kinamp_core::ext::{ABI_TAG, PluginSet, PluginsFn};
use kinamp_core::{Decoder, DirEntry, InputConfig,
 InputPlugin, OutputPlugin, OutputRequest, OutputSink, Result, SettingDef, SettingKind, TrackInfo, err};
use serde::{Deserialize, Serialize};

// ------------------------------------------------------------ carga nativa

struct Lib(*mut std::ffi::c_void);
// SAFETY: un módulo cargado es global al proceso; el puntero solo se usa para dlsym.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

#[cfg(windows)]
mod native {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    pub unsafe fn open(p: &std::path::Path) -> *mut std::ffi::c_void {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { LoadLibraryW(w.as_ptr()) as *mut _ }
    }
    pub unsafe fn sym(h: *mut std::ffi::c_void, name: &str) -> *const std::ffi::c_void {
        let n = std::ffi::CString::new(name).unwrap();
        unsafe { GetProcAddress(h as _, n.as_ptr() as _).map(|f| f as *const std::ffi::c_void).unwrap_or(std::ptr::null()) }
    }
    pub unsafe fn close(h: *mut std::ffi::c_void) {
        unsafe { FreeLibrary(h as _) };
    }
    pub const EXT: &str = "dll";
}

#[cfg(unix)]
mod native {
    pub unsafe fn open(p: &std::path::Path) -> *mut std::ffi::c_void {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
        unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }
    }
    pub unsafe fn sym(h: *mut std::ffi::c_void, name: &str) -> *const std::ffi::c_void {
        let n = std::ffi::CString::new(name).unwrap();
        unsafe { libc::dlsym(h, n.as_ptr()) as *const _ }
    }
    pub unsafe fn close(h: *mut std::ffi::c_void) {
        unsafe { libc::dlclose(h) };
    }
    #[cfg(target_os = "macos")]
    pub const EXT: &str = "dylib";
    #[cfg(not(target_os = "macos"))]
    pub const EXT: &str = "so";
}

/// Carga la biblioteca, comprueba la ABI y obtiene sus plugins.
fn load(p: &Path) -> std::result::Result<(Lib, PluginSet), String> {
    unsafe {
        let h = native::open(p);
        if h.is_null() {
            return Err(format!("{}: no se pudo cargar", p.display()));
        }
        let abi = native::sym(h, "kinamp_abi");
        if abi.is_null() {
            native::close(h);
            return Err(format!("{}: no es un plugin de Kinamp (sin kinamp_abi)", p.display()));
        }
        let f: extern "C" fn() -> *const std::ffi::c_char = std::mem::transmute(abi);
        let tag = std::ffi::CStr::from_ptr(f()).to_string_lossy().into_owned();
        if tag != ABI_TAG {
            native::close(h);
            return Err(format!("{}: ABI {tag} ≠ host {ABI_TAG} (recompilar con el mismo rustc y kinamp-core)", p.display()));
        }
        let ps = native::sym(h, "kinamp_plugins");
        if ps.is_null() {
            native::close(h);
            return Err(format!("{}: falta kinamp_plugins", p.display()));
        }
        let f: PluginsFn = std::mem::transmute(ps);
        Ok((Lib(h), f()))
    }
}

// ------------------------------------------------------------ metadatos (caché)

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
enum KindMeta {
    Bool,
    Choice(Vec<String>),
    Int { min: i64, max: i64, step: i64, unit: String },
    Float { min: f64, max: f64, step: f64, unit: String },
    File { filter: Vec<String> },
    Dir,
    Info,
    Action { button: String },
    Secret,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct SetMeta {
    key: String,
    label: String,
    help: String,
    kind: KindMeta,
    default: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct PlugMeta {
    id: String,
    name: String,
    desc: String,
    exts: Vec<String>,
    settings: Vec<SetMeta>,
    #[serde(default)]
    directory: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct LibMeta {
    size: u64,
    mtime: u64,
    abi: String,
    inputs: Vec<PlugMeta>,
    outputs: Vec<PlugMeta>,
    /// Ids de plugins DSP (se cargan al arrancar: la cadena los necesita enseguida).
    #[serde(default)]
    dsps: Vec<String>,
    /// Visualizaciones (se cargan al abrir su ventana).
    #[serde(default)]
    vis: Vec<PlugMeta>,
    /// Ids de plugins misceláneos (se cargan al arrancar, como los DSP).
    #[serde(default)]
    misc: Vec<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    libs: BTreeMap<String, LibMeta>,
}

fn set_meta(d: &SettingDef) -> SetMeta {
    SetMeta {
        key: d.key.into(),
        label: d.label.into(),
        help: d.help.into(),
        kind: match &d.kind {
            SettingKind::Bool => KindMeta::Bool,
            SettingKind::Choice(v) => KindMeta::Choice(v.clone()),
            SettingKind::Int { min, max, step, unit } => KindMeta::Int { min: *min, max: *max, step: *step, unit: unit.to_string() },
            SettingKind::Float { min, max, step, unit } => KindMeta::Float { min: *min, max: *max, step: *step, unit: unit.to_string() },
            SettingKind::File { filter } => KindMeta::File { filter: filter.iter().map(|s| s.to_string()).collect() },
            SettingKind::Dir => KindMeta::Dir,
            SettingKind::Info => KindMeta::Info,
            SettingKind::Action { button } => KindMeta::Action { button: button.to_string() },
            SettingKind::Secret => KindMeta::Secret,
        },
        default: d.default.clone(),
    }
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn setting_def(m: &SetMeta) -> SettingDef {
    SettingDef {
        key: leak(&m.key),
        label: leak(&m.label),
        help: leak(&m.help),
        kind: match &m.kind {
            KindMeta::Bool => SettingKind::Bool,
            KindMeta::Choice(v) => SettingKind::Choice(v.clone()),
            KindMeta::Int { min, max, step, unit } => SettingKind::Int { min: *min, max: *max, step: *step, unit: leak(unit) },
            KindMeta::Float { min, max, step, unit } => SettingKind::Float { min: *min, max: *max, step: *step, unit: leak(unit) },

            KindMeta::File { filter } => SettingKind::File { filter: Box::leak(filter.iter().map(|s| leak(s)).collect::<Vec<_>>().into_boxed_slice()) },
            KindMeta::Dir => SettingKind::Dir,
            KindMeta::Info => SettingKind::Info,
            KindMeta::Action { button } => SettingKind::Action { button: leak(button) },
            KindMeta::Secret => SettingKind::Secret,
        },
        default: m.default.clone(),
    }
}

fn stamp(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs()))
}

// ------------------------------------------------------------ proxies

/// Biblioteca cargada bajo demanda, compartida por todos sus proxies.
struct Lazy {
    path: PathBuf,
    set: OnceLock<std::result::Result<(Lib, PluginSet), String>>,
    /// Ajustes recibidos antes de cargar: (id de plugin, clave, valor).
    pending: Mutex<Vec<(String, String, String)>>,
}

impl Lazy {
    fn get(&self) -> std::result::Result<&PluginSet, String> {
        let r = self.set.get_or_init(|| {
            let r = load(&self.path);
            LOADS.fetch_add(r.is_ok() as usize, std::sync::atomic::Ordering::Relaxed);
            if let Ok((_, set)) = &r {
                for (id, k, v) in self.pending.lock().unwrap().drain(..) {
                    set.inputs.iter().filter(|p| p.id() == id).for_each(|p| p.configure(&k, &v));
                    set.outputs.iter().filter(|p| p.id() == id).for_each(|p| p.configure(&k, &v));
                    set.vis.iter().filter(|p| p.id() == id).for_each(|p| p.configure(&k, &v));
                }
            }
            r
        });
        r.as_ref().map(|x| &x.1).map_err(|e| e.clone())
    }
    fn loaded(&self) -> Option<&PluginSet> {
        self.set.get().and_then(|r| r.as_ref().ok()).map(|x| &x.1)
    }
}

struct Common {
    lazy: Arc<Lazy>,
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    exts: &'static [&'static str],
    settings: Vec<SettingDef>,
    directory: bool,
}

impl Common {
    fn new(lazy: Arc<Lazy>, m: &PlugMeta) -> Common {
        Common {
            lazy,
            id: leak(&m.id),
            name: leak(&m.name),
            desc: leak(&m.desc),
            exts: Box::leak(m.exts.iter().map(|s| leak(s)).collect::<Vec<_>>().into_boxed_slice()),
            settings: m.settings.iter().map(setting_def).collect(),
            directory: m.directory,
        }
    }
    fn configure(&self, key: &str, value: &str) {
        match self.lazy.loaded() {
            Some(s) => {
                s.inputs.iter().filter(|p| p.id() == self.id).for_each(|p| p.configure(key, value));
                s.outputs.iter().filter(|p| p.id() == self.id).for_each(|p| p.configure(key, value));
                s.vis.iter().filter(|p| p.id() == self.id).for_each(|p| p.configure(key, value));
            }
            None => self.lazy.pending.lock().unwrap().push((self.id.into(), key.into(), value.into())),
        }
    }
}

/// Plugin DSP de una biblioteca: mantiene viva la biblioteca mientras exista.
pub struct ExtDsp {
    _lib: Arc<Lazy>,
    inner: Arc<dyn kinamp_core::DspPlugin>,
}

impl kinamp_core::DspPlugin for ExtDsp {
    fn id(&self) -> &'static str {
        self.inner.id()
    }
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn description(&self) -> &'static str {
        self.inner.description()
    }
    fn modules(&self) -> Vec<kinamp_core::DspModuleInfo> {
        self.inner.modules()
    }
    fn create(&self, module: &str) -> Option<Box<dyn kinamp_core::DspEffect>> {
        self.inner.create(module)
    }
}

/// Plugin misceláneo de una biblioteca: mantiene viva la biblioteca mientras exista.
pub struct ExtMisc {
    _lib: Arc<Lazy>,
    inner: Arc<dyn kinamp_core::MiscPlugin>,
}

impl kinamp_core::MiscPlugin for ExtMisc {
    fn id(&self) -> &'static str {
        self.inner.id()
    }
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn description(&self) -> &'static str {
        self.inner.description()
    }
    fn settings(&self) -> Vec<SettingDef> {
        self.inner.settings()
    }
    fn configure(&self, key: &str, value: &str) {
        self.inner.configure(key, value)
    }
    fn wants_audio(&self) -> bool {
        self.inner.wants_audio()
    }
    fn audio(&self, rate: u32, samples: &[f32]) {
        self.inner.audio(rate, samples)
    }
    fn command(&self, cmd: &str, arg: &str) -> Result<String> {
        self.inner.command(cmd, arg)
    }
}

pub struct ExtInput(Common);

/// Visualización de una biblioteca: se carga al arrancar su primera sesión.
pub struct ExtVis(Common);

impl ExtVis {
    fn real(&self) -> Result<Arc<dyn kinamp_core::VisPlugin>> {
        let s = self.0.lazy.get().map_err(|e| err!("{e}"))?;
        s.vis.iter().find(|p| p.id() == self.0.id).cloned().ok_or_else(|| err!("{}: el plugin ya no existe en la biblioteca", self.0.id))
    }
}

impl kinamp_core::VisPlugin for ExtVis {
    fn id(&self) -> &'static str {
        self.0.id
    }
    fn name(&self) -> &'static str {
        self.0.name
    }
    fn description(&self) -> &'static str {
        self.0.desc
    }
    fn settings(&self) -> Vec<SettingDef> {
        self.0.settings.clone()
    }
    fn configure(&self, key: &str, value: &str) {
        self.0.configure(key, value)
    }
    fn start(&self, req: &kinamp_core::VisRequest) -> Result<Box<dyn kinamp_core::VisSession>> {
        // La sesión puede sobrevivir a su proxy; la biblioteca cargada no se descarga nunca.
        self.real()?.start(req)
    }
}

pub struct ExtOutput(Common);

impl ExtInput {
    fn real(&self) -> Result<Arc<dyn InputPlugin>> {
        let s = self.0.lazy.get().map_err(|e| err!("{e}"))?;
        s.inputs.iter().find(|p| p.id() == self.0.id).cloned().ok_or_else(|| err!("{}: el plugin ya no existe en la biblioteca", self.0.id))
    }
}

impl InputPlugin for ExtInput {
    fn id(&self) -> &'static str {
        self.0.id
    }
    fn name(&self) -> &'static str {
        self.0.name
    }
    fn description(&self) -> &'static str {
        self.0.desc
    }
    fn settings(&self) -> Vec<SettingDef> {
        // Con ajustes informativos (estado de la sesión…) la caché quedaría vieja: se carga.
        let live = self.0.settings.iter().any(|d| matches!(d.kind, SettingKind::Info));
        match self.0.lazy.loaded() {
            Some(_) => self.real().map(|p| p.settings()).unwrap_or_default(),
            None if live => self.real().map(|p| p.settings()).unwrap_or_else(|_| self.0.settings.clone()),
            None => self.0.settings.clone(),
        }
    }
    fn configure(&self, key: &str, value: &str) {
        self.0.configure(key, value)
    }
    fn release(&self) {
        if self.0.lazy.loaded().is_some()
            && let Ok(p) = self.real()
        {
            p.release();
        }
    }
    fn extensions(&self) -> &'static [&'static str] {
        self.0.exts
    }
    fn probe(&self, path: &Path, header: &[u8]) -> u8 {
        self.real().map(|p| p.probe(path, header)).unwrap_or(0)
    }
    fn open(&self, path: &Path, cfg: &InputConfig) -> Result<Box<dyn Decoder>> {
        self.real()?.open(path, cfg)
    }
    fn read_info(&self, path: &Path, cfg: &InputConfig) -> Result<TrackInfo> {
        self.real()?.read_info(path, cfg)
    }
    fn details(&self, path: &Path) -> Option<Result<TrackInfo>> {
        match self.real() {
            Ok(p) => p.details(path),
            Err(e) => Some(Err(e)),
        }
    }
    fn artist(&self, path: &Path) -> Option<Result<kinamp_core::ArtistInfo>> {
        match self.real() {
            Ok(p) => p.artist(path),
            Err(e) => Some(Err(e)),
        }
    }
    fn find(&self, title: &str, artist: &str, limit: usize) -> Option<Result<Vec<(String, TrackInfo)>>> {
        match self.real() {
            Ok(p) => p.find(title, artist, limit),
            Err(e) => Some(Err(e)),
        }
    }
    fn has_directory(&self) -> bool {
        self.0.directory
    }
    fn search(&self, query: &str, limit: usize) -> Option<Result<Vec<DirEntry>>> {
        if !self.0.directory {
            return None;
        }
        match self.real() {
            Ok(p) => p.search(query, limit),
            Err(e) => Some(Err(e)),
        }
    }
    fn directory_status(&self) -> Option<(bool, String)> {
        if !self.0.directory {
            return None;
        }
        self.real().ok()?.directory_status()
    }
    fn expands(&self, path: &Path) -> bool {
        // Solo URLs: un fichero local nunca carga la biblioteca por esto.
        kinamp_core::is_url(path) && self.real().is_ok_and(|p| p.expands(path))
    }
    fn expand(&self, path: &Path) -> Option<Result<Vec<DirEntry>>> {
        match self.real() {
            Ok(p) => p.expand(path),
            Err(e) => Some(Err(e)),
        }
    }
}


impl ExtOutput {
    fn real(&self) -> Result<Arc<dyn OutputPlugin>> {
        let s = self.0.lazy.get().map_err(|e| err!("{e}"))?;
        s.outputs.iter().find(|p| p.id() == self.0.id).cloned().ok_or_else(|| err!("{}: el plugin ya no existe en la biblioteca", self.0.id))
    }
}

impl OutputPlugin for ExtOutput {
    fn id(&self) -> &'static str {
        self.0.id
    }
    fn name(&self) -> &'static str {
        self.0.name
    }
    fn description(&self) -> &'static str {
        self.0.desc
    }
    fn settings(&self) -> Vec<SettingDef> {
        // Con ajustes informativos (estado de la sesión…) la caché quedaría vieja: se carga.
        let live = self.0.settings.iter().any(|d| matches!(d.kind, SettingKind::Info));
        match self.0.lazy.loaded() {
            Some(_) => self.real().map(|p| p.settings()).unwrap_or_default(),
            None if live => self.real().map(|p| p.settings()).unwrap_or_else(|_| self.0.settings.clone()),
            None => self.0.settings.clone(),
        }
    }
    fn configure(&self, key: &str, value: &str) {
        self.0.configure(key, value)
    }
    fn devices(&self) -> Vec<String> {
        self.real().map(|p| p.devices()).unwrap_or_default()
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        self.real()?.open(req)
    }
}

// ------------------------------------------------------------ descubrimiento

/// Carpeta de plugins: `KINAMP_PLUGIN_DIR` si está definida; si no, `<exe>/plugins`
/// (distribución portable); si no existe y el exe está en un directorio de salida de
/// cargo (`target/<perfil>/`, con `.cargo-lock`), ese mismo directorio, donde cargo
/// deja los cdylib del workspace.
pub fn plugin_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("KINAMP_PLUGIN_DIR") {
        return Some(d.into());
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let p = dir.join("plugins");
    if !p.is_dir() && dir.join(".cargo-lock").is_file() {

        return Some(dir.to_path_buf());
    }
    Some(p)
}

/// Fuera de una carpeta llamada `plugins` solo se cargan bibliotecas con nombre de
/// plugin (`in_*`, `out_*`, `ext_*`, `dsp_*`, `vis_*`, `misc_*`, con o sin prefijo `lib`): evita abrir cualquier
/// otra DLL/.so que haya junto al exe.
fn plugin_named(dir: &Path, f: &Path) -> bool {
    let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = stem.strip_prefix("lib").unwrap_or(&stem);
    // Plugins retirados que pueden quedar en una instalación copiada encima o en `target/`.
    if OBSOLETE.contains(&stem) {
        return false;
    }
    if dir.file_name().is_some_and(|n| n == "plugins") {
        return true;
    }
    ["in_", "out_", "ext_", "dsp_", "vis_", "misc_"].iter().any(|p| stem.starts_with(p))
}

/// `misc_scrobble` se partió en `misc_lastfm` y `misc_listenbrainz` (15-12-2026).
const OBSOLETE: &[&str] = &["misc_scrobble"];

/// Resultado del escaneo: proxies, errores y nº de bibliotecas cargadas para leer metadatos.
pub struct Scan {
    pub set: PluginSet,
    pub errors: Vec<String>,
    pub probed: usize,
}

/// Escanea `dir` usando/actualizando la caché `cache_path`. `known` = ids ya
/// registrados (los duplicados se ignoran con aviso).
pub fn scan(dir: &Path, cache_path: &Path, known: &[&str]) -> Scan {
    let mut cache: Cache = std::fs::read_to_string(cache_path).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default();
    let mut out = Scan { set: PluginSet::default(), errors: Vec::new(), probed: 0 };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(native::EXT)) && plugin_named(dir, p)).collect())

        .unwrap_or_default();
    files.sort();
    let mut seen: Vec<String> = known.iter().map(|s| s.to_string()).collect();
    let mut fresh = BTreeMap::new();
    for f in files {
        let key = f.file_name().unwrap().to_string_lossy().into_owned();
        let Some((size, mtime)) = stamp(&f) else { continue };
        let meta = match cache.libs.remove(&key).filter(|m| m.size == size && m.mtime == mtime && m.abi == ABI_TAG) {
            Some(m) => m,
            None => {
                out.probed += 1;
                // En un hilo propio: `settings()` de algunas salidas enumera dispositivos e
                // inicializa COM (MTA) en el hilo que llama; en el principal impediría el
                // `OleInitialize` (STA) de winit al crear las ventanas.
                let r = std::thread::scope(|s| s.spawn(|| read_meta(&f, size, mtime)).join()).unwrap_or_else(|_| Err(format!("{key}: pánico al leer metadatos")));
                match r {
                    Ok(m) => m,
                    Err(e) => {
                        out.errors.push(e);
                        continue;
                    }
                }
            }
        };
        let lazy = Arc::new(Lazy { path: f.clone(), set: OnceLock::new(), pending: Mutex::new(Vec::new()) });
        for m in &meta.inputs {
            if seen.contains(&m.id) {
                out.errors.push(format!("{key}: id duplicado {} (ignorado)", m.id));
                continue;
            }
            seen.push(m.id.clone());
            out.set.inputs.push(Arc::new(ExtInput(Common::new(lazy.clone(), m))));
        }
        for m in &meta.outputs {
            if seen.contains(&m.id) {
                out.errors.push(format!("{key}: id duplicado {} (ignorado)", m.id));
                continue;
            }
            seen.push(m.id.clone());
            out.set.outputs.push(Arc::new(ExtOutput(Common::new(lazy.clone(), m))));
        }
        for m in &meta.vis {
            if seen.contains(&m.id) {
                out.errors.push(format!("{key}: id duplicado {} (ignorado)", m.id));
                continue;
            }
            seen.push(m.id.clone());
            out.set.vis.push(Arc::new(ExtVis(Common::new(lazy.clone(), m))));
        }
        if !meta.dsps.is_empty() || !meta.misc.is_empty() {
            match lazy.get() {
                Ok(set) => {
                    for d in &set.dsps {
                        if seen.iter().any(|s| s == d.id()) {
                            out.errors.push(format!("{key}: id duplicado {} (ignorado)", d.id()));
                            continue;
                        }
                        seen.push(d.id().to_string());
                        out.set.dsps.push(Arc::new(ExtDsp { _lib: lazy.clone(), inner: d.clone() }));
                    }
                    for m in &set.misc {
                        if seen.iter().any(|s| s == m.id()) {
                            out.errors.push(format!("{key}: id duplicado {} (ignorado)", m.id()));
                            continue;
                        }
                        seen.push(m.id().to_string());
                        out.set.misc.push(Arc::new(ExtMisc { _lib: lazy.clone(), inner: m.clone() }));
                    }
                }
                Err(e) => out.errors.push(e),
            }
        }
        fresh.insert(key, meta);
    }
    // La caché refleja solo lo presente (bibliotecas borradas desaparecen).
    let c = Cache { libs: fresh };
    if let Ok(s) = toml::to_string(&c) {
        let _ = std::fs::write(cache_path, s);
    }
    out
}

/// Carga la biblioteca, copia sus metadatos y la descarga.
fn read_meta(f: &Path, size: u64, mtime: u64) -> std::result::Result<LibMeta, String> {
    let (lib, set) = load(f)?;
    let pm = |id: &str, name: &str, desc: &str, exts: Vec<String>, s: Vec<SettingDef>, directory: bool| PlugMeta {
        id: id.into(),
        name: name.into(),
        desc: desc.into(),
        exts,
        settings: s.iter().map(set_meta).collect(),
        directory,
    };
    let m = LibMeta {
        size,
        mtime,
        abi: ABI_TAG.into(),
        inputs: set.inputs.iter().map(|p| pm(p.id(), p.name(), p.description(), p.extensions().iter().map(|s| s.to_string()).collect(), p.settings(), p.has_directory())).collect(),
        outputs: set.outputs.iter().map(|p| pm(p.id(), p.name(), p.description(), Vec::new(), p.settings(), false)).collect(),
        dsps: set.dsps.iter().map(|p| p.id().to_string()).collect(),
        vis: set.vis.iter().map(|p| pm(p.id(), p.name(), p.description(), Vec::new(), p.settings(), false)).collect(),
        misc: set.misc.iter().map(|p| p.id().to_string()).collect(),
    };
    // Soltar los objetos ANTES de descargar el código que los respalda.
    drop(set);
    unsafe { native::close(lib.0) };
    Ok(m)
}

/// Bibliotecas cargadas para uso (no para descubrimiento) desde el arranque.
static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn loads() -> usize {
    LOADS.load(std::sync::atomic::Ordering::Relaxed)
}
