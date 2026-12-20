//! Preferencias (como el diálogo de Winamp): secciones a la izquierda; en Plugins,
//! lista por tipo con activar/desactivar y un diálogo de configuración por plugin
//! generado a partir de su esquema (`SettingDef`). Ambas ventanas se dibujan a
//! escala 1× del sistema (factor DPI), legibles con cualquier zoom de skin.

use kinamp_core::{SettingDef, SettingKind};
use kinamp_engine::Command;

use super::{Action, App, Ctl, Kind, disk_label};
use crate::config::{DiskFmt, config_dir};
use crate::defskin::PAL;
use crate::gfx::{Canvas, Color, Rect, lerp_color, with_alpha};
use crate::i18n::{n_, tr};
use crate::trf;

pub const PREFS_SIZE: (i32, i32) = (690, 490);
/// Filas visibles de las listas de plugins (el resto con la rueda).
const LIST_ROWS: usize = 8;
/// Filas visibles de la lista de skins.
const SKIN_ROWS: usize = 7;
/// Ayuda en diálogos de plugin: tamaño y altura de línea.
const HELP_PX: f32 = 11.5;
const HELP_LH: i32 = 16;
pub(super) const TITLE_H: i32 = 30;
pub(super) const NAV_W: i32 = 160;
const ROW_H: i32 = 30;
const FONT: f32 = 14.0;
/// Duraciones de crossfade ofrecidas (s); 0 = gapless.
const XFADE: [f64; 11] = [0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0];

/// Páginas, por su número interno (el que usan `Action::Prefs` y `KINAMP_DEBUG_PREFS`).
pub(super) const PAGES: [&str; 11] = [
    n_("General"),
    n_("Plugins de entrada"),
    n_("Plugins de salida"),
    n_("Ecualizador"),
    n_("Efectos (DSP)"),
    n_("Reproducción"),
    n_("Skins"),
    n_("Visualización"),
    n_("Miscelánea"),
    n_("Volumen"),
    n_("Biblioteca"),
];
/// Orden en que se muestran (navegación y menú): uso diario, sonido, plugins y aspecto.
pub(super) const NAV_ORDER: [u8; 11] = [0, 10, 5, 3, 9, 4, 1, 2, 7, 6, 8];

/// Opciones del selector de idioma, en el orden de `step_language`, y cuál es la guardada.
fn language_options(code: &str) -> (Vec<String>, usize) {
    let langs = crate::i18n::available();
    let cur = langs.iter().position(|l| l.code == code).map_or(0, |i| i + 1);
    let auto = if cur == 0 {
        let eff = crate::i18n::current();
        let name = langs.iter().find(|l| l.code == eff).map(|l| l.name.clone()).unwrap_or(eff);
        trf!("Automático ({})", name)
    } else {
        tr("Automático").to_string()
    };
    (std::iter::once(auto).chain(langs.into_iter().map(|l| l.name)).collect(), cur)
}

/// Preamp/fallback de ReplayGain ofrecidos (dB).
/// Opacidad del texto de una opción que depende de otra apagada.
const OFF_ALPHA: u8 = 95;
const RG_DB: [f64; 13] = [-12.0, -9.0, -6.0, -4.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 6.0];

/// Regiones activas (se recalculan en cada dibujo; coordenadas en unidades).
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Close,
    /// Biblioteca (RadioCast y su página de Preferencias).
    Lib(super::library::LHit),
    /// Desplegable: opciones con lo que hace cada una, y la actual.
    Select(Vec<(String, Hit)>, usize),
    /// «Acerca de»: enlace al repositorio.
    AboutRepo,
    Nav(u8),
    /// Fila de plugin: (salida?, índice).
    Row(bool, usize),
    Toggle(bool, usize),
    Radio(usize),
    Configure,
    TimeRem,
    ShowEq,
    ShowPl,
    ShowInfo,
    ShowRadio,
    OpenCfgDir,
    DebugLog,
    OpenLogs,
    SysMedia,
    Resume,
    /// Idioma de la interfaz: anterior/siguiente.
    Lang(i8),
    // Efectos (DSP)
    FxSel(usize),
    FxToggle(usize),
    FxUp(usize),
    FxDown(usize),
    FxPrev(usize),
    FxNext(usize),
    /// Ajuste del efecto: avanza tantas opciones.
    FxStep(usize, i32),
    FxHelp(usize),
    /// Clave secreta de un módulo: pegar del portapapeles / borrar.
    FxPaste(usize),
    FxClear(usize),
    FxReset,
    EqOn,
    EqEdit,
    Loud,
    LoudDb(i8),
    LoudFollow,
    /// Corrección de auriculares: buscar, elegir resultado y leer un fichero.
    AeqSearch,
    AeqPick(usize),
    AeqFile,
    /// Limitador final y su techo (±0,1 dB).
    FxLimiter,
    FxCeil(i32),
    /// Salida: canales (automático/estéreo) y dither.
    OutChans,
    OutDither(i32),
    Skin(usize),
    Smooth,
    /// Tinte: panel tono × saturación, barra de brillo (arrastrables) y restablecer.
    TintPad,
    TintBar,
    TintReset,
    ZoomPrev,
    ZoomNext,
    OpenSkinDir,
    SkinSite,
    XfPrev,
    SysReg,
    SysDefaults,
    Tray,
    TrayMin,
    XfNext,
    RgMode(i8),
    LevPreset(i8),
    /// Valor personalizado del modo continuo: (cuál, ± un paso).
    LevSet(usize, i8),
    RgPre(i8),
    RgClip,
    RgScan,
    XfCurve,
    Bpm,
    // Aviso de cambio de pista
    ToastOn,
    ToastSecs(i8),
    ToastCorner(i8),
    ToastReset,
    // Visualización (plugins vis_*)
    VisToggle(usize),
    VisConfigure(usize),
    VisReset(usize),
    VisShow,
    // Miscelánea (plugins misc_*)
    MiscToggle(usize),
    /// Fila de la lista de plugins misceláneos (selección; doble clic = configurar).
    MiscRow(usize),
    MiscConfigure(usize),
    MiscReset(usize),
    /// Historial de identificaciones (plugin de «¿Qué suena?»).
    MiscHistory,
    // Diálogo de plugin
    SetPrev(usize),
    SetNext(usize),
    SetStep(usize, i32),
    SetToggle(usize),
    SetBrowse(usize),
    SetClear(usize),
    // Editor paramétrico
    BType(i8),
    /// Campo arrastrable: 0 frecuencia, 1 ganancia, 2 Q, 3 preamp.
    BField(u8),
    BEnabled,
    BPhase(bool),
    BTaps(i8),
    BAdd,
    BDel,
    BEqOn,
    BAuto,
    /// Menú de presets de EQ desde el editor paramétrico.
    BPresets,
    // Ventanas genéricas
    /// Pedir datos y portada al cambiar de canción, y a qué servicio.
    AutoInfo,
    AutoFrom(i8),
    LyricsOnline,
    /// Campo de texto (índice en su ventana).
    Field(u8),
    // Radio
    RNav(usize),
    RSearch,
    /// FM: sintonizar la frecuencia escrita.
    RTune,
    /// Dial, emisora anterior/siguiente y memorias del sintonizador.
    RDial(super::tuner::Dial),
    /// Menú con el resto de órdenes de las emisoras.
    RMore,
    /// FM: ±100 kHz desde la emisora que suena.
    RStep(i8),
    RRow(usize),
    RStar(usize),
    RPlay,
    RAdd,
    RFav,
    RCheck,
    RCodec(i8),
    RBitrate(i8),
    RSort(i8),
    RHideOff,
    /// Cabecera de columna: ordenar por ella (1 nombre, 2 códec, 3 kbps, 4 país, 5 estado).
    RCol(u8),
    // Etiquetas
    TSave,
    TClose,
    TPrev,
    TNext,
    TCoverSet,
    TCoverDel,
    /// Buscar en: 0 MusicBrainz, 1 Spotify, 2 SoundCloud, 3 Apple Music, 4 todos, 5 enlace copiado.
    TSearch(u8),
    TResult(u8),
}

#[derive(Default)]
pub struct PrefsUi {
    pub page: u8,
    pub sel: [usize; 2],
    /// Primera fila visible de las listas: plugins de entrada, de salida, skins y misceláneos.
    pub scroll: [usize; 4],
    /// Plugin misceláneo seleccionado.
    pub misc_sel: usize,
    /// Lo que se dibuja ahora depende de una opción apagada: se ve atenuado y no responde.
    pub off: bool,
    /// Al mostrar la página de skins, desplazar la lista hasta la skin activa.
    pub skin_reveal: bool,
    /// Plugin del diálogo abierto: (salida?, índice).
    pub dlg: Option<(bool, usize)>,
    /// El diálogo abierto es de una visualización (`dlg.1` indexa `reg.vis`).
    pub dlg_vis: bool,
    /// El diálogo abierto es de un plugin misceláneo (`dlg.1` indexa `reg.misc`).
    pub dlg_misc: bool,
    /// Campo de texto del diálogo (ajustes `Secret`) con el foco, y su valor al tomarlo
    /// (Esc lo restaura).
    pub dlg_field: super::text::TextField,
    pub dlg_field_orig: String,
    pub hits: Vec<(Kind, Rect, Hit)>,
    /// Efectos: módulo seleccionado y parámetro cuya ayuda se muestra.
    pub fx_sel: usize,
    pub fx_help: Option<usize>,
    /// Desplazamiento vertical (unidades) y su máximo (0 = cabe entera) de Preferencias [0]
    /// y del diálogo de plugin [1] cuando no caben en el monitor (`scroll.rs`).
    pub vscroll: [i32; 2],
    pub vmax: [i32; 2],
    /// Alto del contenido de la página de Preferencias (medido al dibujarla) y si hay que
    /// ajustar la ventana a él.
    pub page_h: i32,
    pub want_fit: bool,
    /// Lienzos altos (uno por ventana) en los que se dibuja el contenido entero antes de
    /// copiar la franja visible.
    pub tall: [Option<Canvas>; 2],
    /// Lista con desplazamiento propio de la página actual (unidades del contenido): la
    /// rueda encima de ella mueve la lista y no la ventana.
    pub list_area: Option<Rect>,
}

pub(super) struct Pal {
    pub bg: Color,
    pub panel: Color,
    pub fg: Color,
    pub dim: Color,
    pub acc: Color,
    pub box_c: Color,
    pub sel: Color,
}

pub(super) fn pal() -> Pal {
    let bg = 0xFF1C1F24;
    Pal {
        bg,
        panel: 0xFF23272D,
        fg: 0xFFE3E7EC,
        dim: 0xFF959CA8,
        acc: PAL.title_on,
        box_c: 0xFF2E333A,
        sel: lerp_color(bg, PAL.title_on, 0.22),
    }
}

impl App {
    pub fn open_prefs(&mut self, page: u8) {
        self.prefs.page = page;
        self.prefs.skin_reveal = true;
        if let Some(w) = self.win(Kind::Prefs) {
            w.window.focus_window();
            self.mark(Kind::Prefs);
        } else {
            self.prefs_pending = true;
        }
    }

    /// Columna de los controles del diálogo: tras la etiqueta más larga (mín. 170), para que
    /// ninguna etiqueta quede debajo de su casilla o selector.
    pub(super) fn dlg_cx(&mut self) -> i32 {
        let mut cx = 170;
        for d in self.dlg_settings() {
            cx = cx.max(16 + self.text_w(d.label, 1.0, FONT) + 14);
        }
        cx
    }

    pub(super) fn dlg_size(&mut self) -> (i32, i32) {
        let cx = self.dlg_cx();
        let wd: i32 = 480.max(cx + 300);
        let mut h = TITLE_H + 42 + 10;
        for d in self.dlg_settings() {
            h += 30 + self.wrap_lines(d.help, wd - 32, HELP_PX).len() as i32 * HELP_LH + 10;
        }
        (wd, h)
    }

    /// Parte `s` en líneas de ancho ≤ `w` (unidades); las palabras más largas que `w`
    /// (rutas) se parten por caracteres.
    pub(super) fn wrap_lines(&mut self, s: &str, w: i32, sz: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in s.split_whitespace() {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if self.text_w(&cand, 1.0, sz) <= w {
                line = cand;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for ch in word.chars() {
                line.push(ch);
                if self.text_w(&line, 1.0, sz) > w {
                    line.pop();
                    lines.push(std::mem::take(&mut line));
                    line.push(ch);
                }
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        lines
    }

    /// Ajustes del plugin del diálogo, con etiquetas y ayudas traducidas (claves y valores, no).
    fn dlg_settings(&self) -> Vec<SettingDef> {
        self.dlg_settings_src().into_iter().map(crate::i18n::tr_setting).collect()
    }

    fn dlg_settings_src(&self) -> Vec<SettingDef> {
        if self.prefs.dlg_misc {
            return self.prefs.dlg.and_then(|(_, i)| self.st.reg.misc.get(i)).map(|p| p.settings()).unwrap_or_default();
        }
        if self.prefs.dlg_vis {
            return self.prefs.dlg.and_then(|(_, i)| self.st.reg.vis.get(i)).map(|p| p.settings()).unwrap_or_default();
        }
        match self.prefs.dlg {
            Some((false, i)) => self.st.reg.inputs.get(i).map(|p| p.settings()).unwrap_or_default(),
            Some((true, i)) => self.st.reg.outputs.get(i).map(|p| p.settings()).unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// Id del plugin del diálogo abierto (entrada, salida o visualización).
    fn dlg_pid(&self) -> Option<&'static str> {
        let (out, i) = self.prefs.dlg?;
        if self.prefs.dlg_misc {
            self.st.reg.misc.get(i).map(|p| p.id())
        } else if self.prefs.dlg_vis {
            self.st.reg.vis.get(i).map(|p| p.id())
        } else {
            self.plugin_id(out, i)
        }
    }

    fn plugin_id(&self, out: bool, i: usize) -> Option<&'static str> {
        if out { self.st.reg.outputs.get(i).map(|p| p.id()) } else { self.st.reg.inputs.get(i).map(|p| p.id()) }
    }

    // ------------------------------------------------------------ ajustes ↔ configuración

    /// Valor actual de un ajuste (texto). Mapea a los campos existentes de `Config`.
    fn get_setting(&self, pid: &str, key: &str) -> String {
        let c = &self.st.cfg;
        match (pid, key) {
            ("in_mid", "soundfont") => c.soundfont.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            ("in_mid", "synth_rate") => c.synth_rate.to_string(),
            (crate::config::DEVICE_OUTPUT, "device") => c.device.clone().unwrap_or_else(|| "(por defecto del sistema)".into()),
            (crate::config::DEVICE_OUTPUT, "buffer_ms") => c.buffer_ms.to_string(),
            ("out_disk", "format") => disk_label(c.disk_format).into(),
            ("out_disk", "dir") => c.disk_dir.display().to_string(),
            _ => c.plugin_settings.get(pid).and_then(|m| m.get(key)).cloned().unwrap_or_else(|| self.setting_default(pid, key)),
        }
    }

    fn sys_exts(&self) -> Vec<&'static str> {
        let mut v = self.st.reg.supported_extensions();
        v.extend(["m3u", "m3u8", "pls"]);
        v.sort();
        v.dedup();
        v
    }

    fn sys_registered(&self) -> bool {
        let Ok(exe) = std::env::current_exe() else { return false };
        #[cfg(windows)]
        {
            crate::sysreg::win::registered("Software", &exe)
        }
        #[cfg(not(windows))]
        {
            let _ = exe;
            crate::sysreg::xdg_data_home().is_some_and(|d| d.join("applications/kinamp.desktop").exists())
        }
    }

    fn sys_register_toggle(&mut self) {
        let Ok(exe) = std::env::current_exe() else { return };
        let exts = self.sys_exts();
        let reg = self.sys_registered();
        #[cfg(windows)]
        let r: std::result::Result<(), String> = if reg {
            crate::sysreg::win::unregister("Software", &exts);
            Ok(())
        } else {
            crate::sysreg::win::register("Software", &exe, &exts)
        };
        #[cfg(not(windows))]
        let r: std::result::Result<(), String> = match crate::sysreg::xdg_data_home() {
            // macOS asocia tipos de fichero a paquetes .app (Info.plist), no a un ejecutable
            // suelto: registrar un .desktop de XDG no serviría de nada. Quitar uno ya escrito, sí.
            Some(_) if !reg && cfg!(target_os = "macos") => Err(tr("en macOS aún no se pueden registrar los tipos de archivo").into()),
            Some(d) if reg => crate::sysreg::unregister_xdg(&d).map_err(|e| e.to_string()),
            Some(d) => crate::sysreg::register_xdg(&d, &exe, &exts, crate::icon::PNG).map(|_| ()).map_err(|e| e.to_string()),
            None => Err(tr("sin HOME").into()),
        };
        match r {
            Ok(()) => self.st.msg(if reg { tr("REGISTRO QUITADO") } else { tr("TIPOS DE ARCHIVO REGISTRADOS") }),
            Err(e) => self.st.msg(trf!("ERROR: {}", e)),
        }
    }

    /// Valor por defecto declarado por el plugin para `key`.
    fn setting_default(&self, pid: &str, key: &str) -> String {
        let defs = match self.st.reg.inputs.iter().find(|p| p.id() == pid) {
            Some(p) => p.settings(),
            None => match self.st.reg.outputs.iter().find(|p| p.id() == pid) {
                Some(p) => p.settings(),
                None => match self.st.reg.vis.iter().find(|p| p.id() == pid) {
                    Some(p) => p.settings(),
                    None => self.st.reg.misc.iter().find(|p| p.id() == pid).map(|p| p.settings()).unwrap_or_default(),
                },
            },
        };
        defs.into_iter().find(|d| d.key == key).map(|d| d.default).unwrap_or_default()
    }

    pub(super) fn set_setting(&mut self, pid: &str, key: &str, v: String) {
        let st = &mut self.st;
        match (pid, key) {
            ("in_mid", "soundfont") | ("in_mid", "synth_rate") => {
                if key == "soundfont" {
                    st.cfg.soundfont = (!v.is_empty()).then(|| v.into());
                } else if let Ok(r) = v.parse() {
                    st.cfg.synth_rate = r;
                }
                let ic = {
                    let mut ic = st.input_cfg.lock().unwrap();
                    ic.soundfont = st.cfg.soundfont.clone();
                    ic.synth_rate = st.cfg.synth_rate;
                    ic.clone()
                };
                st.engine.send(Command::SetInputConfig(ic));
            }
            (crate::config::DEVICE_OUTPUT, "device") => {
                st.cfg.device = (!v.starts_with('(')).then_some(v);
                if st.cfg.output == pid {
                    st.engine.send(Command::SetOutput { plugin: pid.into(), device: st.cfg.device.clone() });
                }
            }
            (crate::config::DEVICE_OUTPUT, "buffer_ms") => {
                if let Ok(b) = v.parse() {
                    st.cfg.buffer_ms = b;
                }
            }
            ("out_disk", "format") => {
                if let Some(f) = DiskFmt::ALL.into_iter().find(|f| disk_label(*f) == v) {
                    st.cfg.disk_format = f;
                }
                crate::configure_disk(&st.reg, &st.cfg);
            }
            ("out_disk", "dir") => {
                st.cfg.disk_dir = v.into();
                crate::configure_disk(&st.reg, &st.cfg);

            }
            _ => {
                st.cfg.plugin_settings.entry(pid.to_string()).or_default().insert(key.to_string(), v.clone());
                if key == "device" && st.cfg.output == pid {
                    st.engine.send(Command::SetOutput { plugin: pid.into(), device: st.cfg.device_for(pid) });
                }
                // Plugins externos: el valor también se entrega al plugin.
                if let Some(p) = st.reg.inputs.iter().find(|p| p.id() == pid) {
                    p.configure(key, &v);
                } else if let Some(p) = st.reg.outputs.iter().find(|p| p.id() == pid) {
                    p.configure(key, &v);
                    // WASAPI compartido ↔ exclusivo: se reabre al momento.
                    if key == "mode" && st.cfg.output == pid {
                        st.engine.send(Command::SetOutput { plugin: pid.into(), device: st.cfg.device_for(pid) });
                    }
                } else if let Some(p) = st.reg.vis.iter().find(|p| p.id() == pid) {
                    // Visualización: el plugin lo aplica en vivo a la sesión abierta.
                    p.configure(key, &v);
                } else if let Some(p) = st.reg.misc.iter().find(|p| p.id() == pid) {
                    p.configure(key, &v);
                }
            }
        }
        st.dirty_cfg = true;
        self.mark(Kind::Prefs);
        self.mark(Kind::PlugDlg);
    }

    fn toggle_plugin(&mut self, out: bool, i: usize) {
        let Some(id) = self.plugin_id(out, i) else { return };
        let on = !self.st.reg.is_enabled(id);
        if !on && out && self.st.reg.outputs.iter().filter(|p| self.st.reg.is_enabled(p.id())).count() <= 1 {
            self.st.msg(tr("DEBE QUEDAR UNA SALIDA ACTIVA"));
            return;
        }
        self.st.reg.set_enabled(id, on);
        let d = &mut self.st.cfg.disabled_plugins;
        d.retain(|x| x != id);
        if !on {
            d.push(id.to_string());
        }
        // Salida activa desactivada → primera salida activa.
        if out && !on && self.st.cfg.output == id
            && let Some(p) = self.st.reg.outputs.iter().find(|p| self.st.reg.is_enabled(p.id()))
        {
            let pid = p.id().to_string();
            self.act(Action::Output(pid, None));
        }
        self.st.dirty_cfg = true;
        self.st.pl_changed = true;
    }

    // ------------------------------------------------------------ entrada

    /// Región `i` de la ventana `k`. El índice cuenta solo las de esa ventana: la lista es común y
    /// se reordena cuando se redibuja otra (Info, AVS…), y un clic a medias apuntaría a otra región.
    pub(super) fn hit_at(&self, k: Kind, i: u16) -> Option<(Kind, Rect, Hit)> {
        self.prefs.hits.iter().filter(|h| h.0 == k).nth(i as usize).cloned()
    }

    pub(super) fn ui_hit(&self, k: Kind, x: f32, y: f32) -> Ctl {
        if self.on_vbar(k, x, y) {
            return Ctl::VScroll;
        }
        // Ventana desplazada: en la barra de título solo cuentan sus controles (no lo que
        // ha subido por debajo de ella).
        let title_only = matches!(k, Kind::Prefs | Kind::PlugDlg) && self.prefs.vmax[super::scroll::vslot(k)] > 0 && y < TITLE_H as f32;
        for (i, (_, r, _)) in self.prefs.hits.iter().filter(|h| h.0 == k).enumerate() {
            if title_only && r.y + r.h > TITLE_H {
                continue;
            }
            if x >= r.x as f32 && x < (r.x + r.w) as f32 && y >= r.y as f32 && y < (r.y + r.h) as f32 {
                return Ctl::Ui(i as u16);
            }
        }
        if y < TITLE_H as f32 { Ctl::Move } else { Ctl::None }
    }

    /// Pulsar/arrastrar en Preferencias o en el diálogo de plugin: solo los controles
    /// arrastrables (barra de desplazamiento, selector de tinte).
    pub(super) fn prefs_pointer(&mut self, k: Kind, ctl: Ctl, x: f32, y: f32, done: bool) {
        if ctl == Ctl::VScroll {
            self.vbar_pointer(k, y);
            return;
        }
        let Ctl::Ui(i) = ctl else { return };
        if let Some((_, r, h @ (Hit::TintPad | Hit::TintBar))) = self.hit_at(k, i) {
            self.tint_pointer(h, r, x, y, done);
        }
    }

    pub(super) fn ui_release(&mut self, k: Kind, ctl: Ctl, inside: bool) {
        let Ctl::Ui(i) = ctl else { return };
        if !inside {
            return;
        }
        let Some((_, r, h)) = self.hit_at(k, i) else { return };
        if let Hit::Select(opts, cur) = h {
            self.open_select(k, r, opts, cur);
            return;
        }
        self.hit_do(k, h);
    }

    /// Lista de un desplegable, pegada a la esquina inferior izquierda de su campo.
    fn open_select(&mut self, k: Kind, r: Rect, opts: Vec<(String, Hit)>, cur: usize) {
        let Some(w) = self.win(k) else { return };
        self.last_screen = (w.pos.0 + (r.x as f32 * w.zs) as i32, w.pos.1 + ((r.y + r.h) as f32 * w.zs) as i32);
        let items = opts.into_iter().enumerate().map(|(i, (t, h))| super::MenuItem::check(&t, i == cur, super::Action::Pick(k, (i != cur).then_some(h)))).collect();
        self.open_menu(items);
    }

    /// Ejecuta la acción de una región (pulsada, o elegida en un desplegable).
    pub(super) fn hit_do(&mut self, k: Kind, h: Hit) {
        if matches!(k, Kind::Radio | Kind::TagEd | Kind::About) {
            match h {
                Hit::Field(id) => {
                    self.focus = Some((k, id));
                    let f = if k == Kind::Radio { self.radio.fields.get_mut(id as usize) } else { self.tags.fields.get_mut(id as usize) };
                    if let Some(f) = f {
                        f.caret = f.text.len();
                        f.all = false;
                    }
                    self.mark(k);
                }
                Hit::Close if k == Kind::TagEd => self.tags_hit(Hit::TClose),
                Hit::Close => self.user_close(k),
                Hit::AboutRepo => super::open_path(std::path::Path::new(super::about::REPO)),
                _ if k == Kind::About => {}
                h => {
                    self.focus = None;
                    if k == Kind::Radio { self.radio_hit(h) } else { self.tags_hit(h) }
                }
            }
            return;
        }
        // Clic fuera del campo de texto del diálogo: suelta el foco (lo escrito ya está guardado).
        if matches!(k, Kind::PlugDlg | Kind::Prefs) && !matches!(h, Hit::Field(_)) && self.focus.is_some_and(|(fk, _)| fk == k) {
            self.focus = None;
        }
        match h {
            Hit::Close => self.close_win(k),
            Hit::Select(..) => {}
            Hit::Lib(h) => self.lib_hit(h),

            Hit::Nav(p) => {
                if self.prefs.page != p {
                    // Página nueva: desde arriba (si la ventana se desplaza).
                    self.prefs.vscroll[0] = 0;
                }
                self.prefs.page = p;
                self.prefs.skin_reveal = true;
            }
            Hit::Row(out, i) => {
                let now = std::time::Instant::now();
                let dbl = self.prefs_click.is_some_and(|(o, j, t)| o == out && j == i && now.duration_since(t).as_millis() < 400);
                self.prefs.sel[out as usize] = i;
                self.prefs_click = Some((out, i, now));
                if dbl {
                    self.open_plugin_dialog(out, i);
                }
            }
            Hit::Toggle(out, i) => self.toggle_plugin(out, i),
            Hit::Radio(i) => {
                if let Some(id) = self.plugin_id(true, i)
                    && self.st.reg.is_enabled(id)
                {
                    let dev = self.st.cfg.device_for(id);
                    self.act(Action::Output(id.into(), dev));
                }
                self.prefs.sel[1] = i;
            }
            Hit::Configure => {
                let out = self.prefs.page == 2;
                let i = self.prefs.sel[out as usize];
                self.open_plugin_dialog(out, i);
            }
            Hit::TimeRem => self.act(Action::TimeMode),
            Hit::Lang(d) => self.step_language(d),
            Hit::SysReg => self.sys_register_toggle(),
            Hit::SysDefaults => {
                if cfg!(windows) {
                    let _ = std::process::Command::new("explorer").arg("ms-settings:defaultapps").spawn();
                } else {
                    self.st.msg(tr("ELIGE EL REPRODUCTOR EN LA CONFIGURACIÓN DEL ESCRITORIO"));
                }
            }
            Hit::TrayMin => {
                self.st.cfg.tray_on_minimize = !self.st.cfg.tray_on_minimize;
                self.st.dirty_cfg = true;
            }
            Hit::Tray => {
                self.st.cfg.close_to_tray = !self.st.cfg.close_to_tray;
                self.st.dirty_cfg = true;
            }
            Hit::SysMedia => {
                self.st.cfg.system_media = !self.st.cfg.system_media;
                self.st.dirty_cfg = true;
                self.media_apply();
            }
            Hit::Resume => {
                self.st.cfg.resume = !self.st.cfg.resume;
                self.st.dirty_cfg = true;
            }
            Hit::ShowEq => self.act(Action::ToggleEq),
            Hit::ShowPl => self.act(Action::TogglePl),
            Hit::ShowInfo => self.act(Action::ToggleInfo),
            Hit::ShowRadio if self.win(Kind::Radio).is_some() => self.user_close(Kind::Radio),
            Hit::ShowRadio => self.act(Action::Radio),
            Hit::AeqSearch | Hit::AeqPick(_) | Hit::AeqFile => {
                self.focus = None;
                self.autoeq_hit(&h);
                return;
            }
            Hit::Field(id) if k == Kind::Prefs => {
                let f = &mut self.autoeq.field;
                f.caret = f.text.len();
                f.all = !f.text.is_empty();
                self.focus = Some((k, id));
            }
            Hit::FxLimiter | Hit::FxCeil(_) | Hit::FxSel(_) | Hit::FxToggle(_) | Hit::FxUp(_) | Hit::FxDown(_) | Hit::FxPrev(_) | Hit::FxNext(_) | Hit::FxStep(..) | Hit::FxHelp(_) | Hit::FxPaste(_) | Hit::FxClear(_) | Hit::FxReset => {
                self.fx_hit(&h);
                return;
            }
            Hit::DebugLog => {

                let on = !self.st.cfg.debug_log;
                match crate::diag::set_enabled(on) {
                    Ok(()) => {
                        self.st.cfg.debug_log = on;
                        self.st.dirty_cfg = true;
                        self.st.msg(if on { tr("REGISTRO DE DEPURACIÓN ACTIVADO") } else { tr("REGISTRO DE DEPURACIÓN DESACTIVADO") });
                    }
                    Err(e) => self.st.msg(format!("LOG: {e}")),
                }
            }
            Hit::OpenLogs => {
                let d = crate::diag::logs_dir();
                let _ = std::fs::create_dir_all(&d);
                super::open_path(&d);
            }
            Hit::OpenCfgDir => {

                let d = config_dir();
                let _ = std::fs::create_dir_all(&d);
                super::open_path(&d);
            }
            Hit::EqOn => self.act(Action::EqOn),
            Hit::Loud => {
                let mut eq = self.st.cfg.eq.clone();
                eq.loudness = !eq.loudness;
                self.st.set_eq(eq);
                self.st.loudness_follow();
            }
            Hit::LoudDb(d) => {
                let mut eq = self.st.cfg.eq.clone();
                eq.loudness_db = (eq.loudness_db + 2.0 * d as f64).clamp(0.0, kinamp_dsp::iso226::MAX_DEPTH_DB);
                self.st.set_eq(eq);
            }
            Hit::LoudFollow => {
                self.st.cfg.loudness_follow = !self.st.cfg.loudness_follow;
                self.st.dirty_cfg = true;
                self.st.loudness_follow();
            }
            Hit::EqEdit => self.act(Action::BandEditor(self.band_sel)),
            Hit::Skin(i) => {
                let s = if i == 0 { String::new() } else { self.skins.get(i - 1).map(|s| s.path.to_string_lossy().to_string()).unwrap_or_default() };
                self.act(Action::Skin(s));
            }
            Hit::Smooth => self.act(Action::Smooth),
            Hit::TintReset => self.act(Action::Tint(0, 100, 0)),
            // Se aplican al pulsar y arrastrar (prefs_pointer).
            Hit::TintPad | Hit::TintBar => {}
            Hit::ZoomPrev | Hit::ZoomNext => {
                let opts = [0.0f32, 1.0, 2.0, 3.0, 4.0];
                let cur = opts.iter().position(|&z| z == self.st.cfg.zoom).unwrap_or(0) as i32;
                let d = if h == Hit::ZoomNext { 1 } else { -1 };
                let z = opts[(cur + d).clamp(0, opts.len() as i32 - 1) as usize];
                self.act(Action::Zoom(z));
            }
            Hit::OpenSkinDir => self.act(Action::OpenSkinDir),
            Hit::SkinSite => super::open_path(std::path::Path::new("https://skins.webamp.org/")),
            Hit::XfPrev | Hit::XfNext => {
                let cur = XFADE.iter().position(|&v| v == self.st.cfg.crossfade).unwrap_or(0) as i32;
                let d = if h == Hit::XfNext { 1 } else { -1 };
                self.st.cfg.crossfade = XFADE[(cur + d).clamp(0, XFADE.len() as i32 - 1) as usize];
                self.st.send_crossfade();
            }
            Hit::OutChans => {
                self.st.cfg.out_stereo = !self.st.cfg.out_stereo;
                self.st.out_apply();
            }
            Hit::OutDither(d) => {
                self.st.cfg.out_dither = (self.st.cfg.out_dither as i32 + d).rem_euclid(3) as u8;
                self.st.out_apply();
            }
            Hit::RgMode(d) => {
                // El modo continuo necesita el plugin de efectos.
                let n = if self.fx_base() == 1 { 4 } else { 3 };
                self.st.cfg.rg_mode = (self.st.cfg.rg_mode as i8 + d).rem_euclid(n) as u8;
                self.st.send_rg();
            }
            Hit::LevPreset(d) => {
                self.st.cfg.level_preset = (self.st.cfg.level_preset as i8 + d).rem_euclid(4) as u8;
                self.st.send_rg();
            }
            Hit::LevSet(i, d) => {
                let (lo, hi, step) = [(0.0, 24.0, 1.0), (1.0, 30.0, 1.0), (0.0, 1.0, 0.05)][i];
                let v = &mut self.st.cfg.level_user[i];
                *v = ((*v / step).round() + d as f64) * step;
                *v = ((*v * 100.0).round() / 100.0).clamp(lo, hi);
                self.st.send_rg();
            }
            Hit::RgPre(d) => {
                let v = &mut self.st.cfg.rg_preamp;
                let i = RG_DB.iter().position(|x| x == v).unwrap_or(7) as i32;
                *v = RG_DB[(i + d as i32).clamp(0, RG_DB.len() as i32 - 1) as usize];
                self.st.send_rg();
            }
            Hit::RgClip => {
                self.st.cfg.rg_clip = !self.st.cfg.rg_clip;
                self.st.send_rg();
            }
            Hit::RgScan => {
                self.st.cfg.rg_scan = !self.st.cfg.rg_scan;
                self.st.send_rg();
            }
            Hit::XfCurve => {
                self.st.cfg.fade_linear = !self.st.cfg.fade_linear;
                self.st.send_crossfade();
            }
            Hit::Bpm => {
                self.st.cfg.show_bpm = !self.st.cfg.show_bpm;
                self.mark(Kind::Main);
            }
            Hit::AutoInfo => {
                self.st.cfg.auto_info = !self.st.cfg.auto_info;
                self.st.dirty_cfg = true;
                self.auto.again();
            }
            Hit::AutoFrom(d) => {
                let s = &super::info_card::SOURCES;
                let i = (self.auto_source() as i32 + d as i32).rem_euclid(s.len() as i32);
                self.st.cfg.auto_info_from = s[i as usize].0.into();
                self.st.dirty_cfg = true;
                self.auto.again();
            }
            Hit::LyricsOnline => self.vis_act(super::vis_win::VisAct::LyricsOnline),
            Hit::ToastOn => {
                self.st.cfg.toast = !self.st.cfg.toast;
                self.st.dirty_cfg = true;
                if !self.st.cfg.toast {
                    self.toast_close();
                }
            }
            Hit::ToastSecs(d) => {
                self.st.cfg.toast_secs = (self.st.cfg.toast_secs.round() + d as f32).clamp(1.0, 15.0);
                self.st.dirty_cfg = true;
            }
            Hit::ToastCorner(d) => {
                self.st.cfg.toast_corner = (self.st.cfg.toast_corner as i8 + d).rem_euclid(4) as u8;
                self.st.dirty_cfg = true;
            }
            Hit::ToastReset => {
                let (on, secs, corner) = crate::config::TOAST_DEFAULT;
                (self.st.cfg.toast, self.st.cfg.toast_secs, self.st.cfg.toast_corner) = (on, secs, corner);
                self.st.dirty_cfg = true;
            }
            Hit::SetPrev(j) | Hit::SetNext(j) | Hit::SetStep(j, _) | Hit::SetToggle(j) | Hit::SetBrowse(j) | Hit::SetClear(j) => self.dlg_edit(&h, j),
            Hit::MiscToggle(i) => {
                if let Some(id) = self.st.reg.misc.get(i).map(|p| p.id()) {
                    let on = !self.st.reg.is_enabled(id);
                    self.st.reg.set_enabled(id, on);
                    let d = &mut self.st.cfg.disabled_plugins;
                    d.retain(|x| x != id);
                    if !on {
                        d.push(id.to_string());
                    }
                    self.st.dirty_cfg = true;
                }
            }
            Hit::MiscRow(i) => {
                let now = std::time::Instant::now();
                // `prefs_click` con «salida» = true e índice desplazado: no se confunde con las
                // listas de entrada y salida (otra página).
                let key = 10_000 + i;
                let dbl = self.prefs_click.is_some_and(|(o, j, t)| o && j == key && now.duration_since(t).as_millis() < 400);
                self.prefs.misc_sel = i;
                self.prefs_click = Some((true, key, now));
                if dbl {
                    self.on_prefs_hit_misc_configure(i);
                }
            }
            Hit::MiscConfigure(i) => {
                if self.st.reg.misc.get(i).is_some_and(|p| !p.settings().is_empty()) {
                    self.prefs.dlg = Some((false, i));
                    self.prefs.dlg_vis = false;
                    self.prefs.dlg_misc = true;
                    self.close_win(Kind::PlugDlg);
                    self.dlg_pending = true;
                }
            }
            Hit::MiscHistory => self.act(Action::IdentifyHistory),
            Hit::MiscReset(i) => {
                if let Some(p) = self.st.reg.misc.get(i).cloned() {
                    // La clave no se borra con «valores por defecto».
                    for d in p.settings().into_iter().filter(|d| d.kind.stored() && !matches!(d.kind, SettingKind::Secret)) {
                        self.set_setting(p.id(), d.key, d.default);
                    }
                    self.st.msg(tr("MISCELÁNEA: VALORES POR DEFECTO"));
                }
            }
            Hit::Field(j) if k == Kind::PlugDlg => {
                let Some(pid) = self.dlg_pid() else { return };
                if let Some(d) = self.dlg_settings().get(j as usize) {
                    let cur = self.get_setting(pid, d.key);
                    self.prefs.dlg_field.set(&cur);
                    self.prefs.dlg_field.all = !cur.is_empty();
                    self.prefs.dlg_field_orig = cur;
                    self.focus = Some((Kind::PlugDlg, j));
                }
            }
            Hit::VisToggle(i) => self.toggle_vis_plugin(i),
            Hit::VisConfigure(i) => {
                if self.st.reg.vis.get(i).is_some_and(|p| !p.settings().is_empty()) {
                    self.prefs.dlg = Some((false, i));
                    self.prefs.dlg_misc = false;
                    self.prefs.dlg_vis = true;
                    self.close_win(Kind::PlugDlg);
                    self.dlg_pending = true;
                }
            }
            Hit::VisReset(i) => {
                if let Some(p) = self.st.reg.vis.get(i).cloned() {
                    for d in p.settings().into_iter().filter(|d| d.kind.stored()) {
                        self.set_setting(p.id(), d.key, d.default);
                    }
                    self.st.msg(tr("VISUALIZACIÓN: VALORES POR DEFECTO"));
                }
            }
            Hit::VisShow => self.act(Action::ToggleVis),
            Hit::BType(_) | Hit::BField(_) | Hit::BEnabled | Hit::BPhase(_) | Hit::BTaps(_) | Hit::BAdd | Hit::BDel | Hit::BEqOn | Hit::BAuto | Hit::BPresets => {
                self.band_click(&h)
            }
            _ => {}
        }
        self.mark(Kind::Prefs);

        self.mark(Kind::PlugDlg);
        self.mark(Kind::Band);
    }

    fn open_plugin_dialog(&mut self, out: bool, i: usize) {
        let has = if out { self.st.reg.outputs.get(i).map(|p| !p.settings().is_empty()) } else { self.st.reg.inputs.get(i).map(|p| !p.settings().is_empty()) };
        if has != Some(true) {
            self.st.msg(tr("ESTE PLUGIN NO TIENE AJUSTES"));
            self.mark(Kind::Prefs);
            return;
        }
        self.prefs.dlg = Some((out, i));
        self.prefs.dlg_vis = false;
        self.prefs.dlg_misc = false;
        self.close_win(Kind::PlugDlg);
        self.dlg_pending = true;
    }

    /// Tecla en el campo de texto del diálogo (ajuste `Secret`): cada cambio se guarda al
    /// momento; Intro suelta el foco y Esc restaura el valor que tenía al tomarlo.
    pub(super) fn dlg_field_key(&mut self, j: usize, r: super::text::FieldKey) {
        use super::text::FieldKey;
        let (Some(pid), Some(d)) = (self.dlg_pid(), self.dlg_settings().get(j).cloned()) else {
            self.focus = None;
            return;
        };
        match r {
            FieldKey::Edited => {
                let t: String = self.prefs.dlg_field.text.trim().to_string();
                self.set_setting(pid, d.key, t);
            }
            FieldKey::Submit => self.focus = None,
            FieldKey::Cancel => {
                let o = self.prefs.dlg_field_orig.clone();
                self.set_setting(pid, d.key, o);
                self.focus = None;
            }
            _ => {}
        }
        self.mark(Kind::PlugDlg);
    }

    fn dlg_edit(&mut self, h: &Hit, j: usize) {
        let Some((out, i)) = self.prefs.dlg else { return };
        let Some(pid) = self.dlg_pid() else { return };
        let defs = self.dlg_settings();
        let Some(d) = defs.get(j) else { return };
        let cur = self.get_setting(pid, d.key);
        let v = match (&d.kind, h) {
            (SettingKind::Bool, _) => (cur != "true").to_string(),
            (SettingKind::Choice(opts), Hit::SetStep(_, dlt)) if !opts.is_empty() => {
                let k = opts.iter().position(|o| *o == cur).unwrap_or(0) as i32;
                opts[(k + dlt).rem_euclid(opts.len() as i32) as usize].clone()
            }
            (SettingKind::Int { min, max, step, .. }, Hit::SetPrev(_) | Hit::SetNext(_)) => {
                let c: i64 = cur.parse().unwrap_or(*min);
                let dlt = if matches!(h, Hit::SetNext(_)) { *step } else { -*step };
                (c + dlt).clamp(*min, *max).to_string()
            }
            (SettingKind::Float { min, max, step, .. }, Hit::SetPrev(_) | Hit::SetNext(_)) => {
                let dlt = if matches!(h, Hit::SetNext(_)) { 1.0 } else { -1.0 };
                float_step(&cur, *min, *max, *step, dlt)
            }
            (SettingKind::File { filter }, Hit::SetBrowse(_)) => match rfd::FileDialog::new().add_filter(d.label, filter).pick_file() {
                Some(f) => f.display().to_string(),
                None => return,
            },
            (SettingKind::Dir, Hit::SetBrowse(_)) => match rfd::FileDialog::new().pick_folder() {
                Some(f) => f.display().to_string(),
                None => return,
            },
            (SettingKind::File { .. } | SettingKind::Dir, Hit::SetClear(_)) => d.default.clone(),
            (SettingKind::Secret, Hit::SetBrowse(_)) => match crate::clip::text().map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && !t.contains(char::is_whitespace)) {
                Some(t) => t,
                None => {
                    self.st.msg(tr("COPIE LA CLAVE (SIN ESPACIOS) Y PULSE PEGAR"));
                    return;
                }
            },
            (SettingKind::Secret, Hit::SetClear(_)) => String::new(),
            // Acción: se ejecuta en el plugin, sin guardar nada; el diálogo se redibuja con
            // el estado nuevo (p. ej. «Sin sesión» tras cerrarla).
            (SettingKind::Action { .. }, Hit::SetBrowse(_)) => {
                if self.prefs.dlg_misc {
                    if let Some(p) = self.st.reg.misc.get(i) {
                        p.configure(d.key, "run");
                    }
                } else if self.prefs.dlg_vis {
                    if let Some(p) = self.st.reg.vis.get(i) {
                        p.configure(d.key, "run");
                    }
                } else if out {
                    if let Some(p) = self.st.reg.outputs.get(i) {
                        p.configure(d.key, "run");
                    }
                } else if let Some(p) = self.st.reg.inputs.get(i) {
                    p.configure(d.key, "run");
                }
                self.mark(Kind::PlugDlg);
                return;
            }
            _ => return,
        };
        self.set_setting(pid, d.key, v);
    }

    // ------------------------------------------------------------ dibujo


    pub(super) fn push_hit(&mut self, k: Kind, r: Rect, h: Hit) {
        // Atenuado: región vacía (no responde, pero cuenta para medir el alto de la página).
        let r = if self.prefs.off { Rect::new(r.x, r.y, 0, r.h) } else { r };
        self.prefs.hits.push((k, r, h));
    }

    pub(super) fn draw_prefs(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::Prefs).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::Prefs);
        self.prefs.list_area = None;
        self.prefs.off = false;
        let p = pal();
        let (w, h) = (self.prefs_w(), self.prefs_content_h());
        // Borde inferior visible (si la ventana se ha acortado y se desplaza): mensajes y ayudas.
        let vb = self.view_bottom(Kind::Prefs, h);
        cv.clear(p.bg);
        self.frame(cv, Kind::Prefs, tr("Preferencias de Kinamp"), z, w, h);
        // Navegación.
        cv.fill(Rect::new(0, TITLE_H, NAV_W, h - TITLE_H).scale(z), p.panel);
        for (row, &pg) in NAV_ORDER.iter().enumerate() {
            let r = Rect::new(6, TITLE_H + 8 + row as i32 * ROW_H, NAV_W - 12, ROW_H - 4);
            if self.prefs.page == pg {
                cv.round_rect(r.scale(z), 4.0 * z, p.sel, p.sel);
            }
            self.label(cv, tr(PAGES[pg as usize]), r.x + 10, r.y, r.h, z, if self.prefs.page == pg { p.fg } else { p.dim });
            self.push_hit(Kind::Prefs, r, Hit::Nav(pg));
        }
        let x0 = NAV_W + 16;
        let cw = w - x0 - 16;
        let mut y = TITLE_H + 12;
        // Ayudas emergentes de los controles que las declaran: (zona, texto).
        let mut tips: Vec<(Rect, String)> = Vec::new();
        let head = tr(PAGES[self.prefs.page as usize]);
        self.label_sz(cv, head, x0, y, 26, z, p.acc, 17.0);
        y += 34;
        match self.prefs.page {
            0 => {
                // Idioma, en la línea del título de la página.
                let (lw, ly) = (230, TITLE_H + 12);
                let lx = x0 + cw - lw;
                let lt = tr("Idioma");
                let ltw = self.text_w(lt, z, FONT);
                self.label(cv, lt, lx - ltw - 10, ly, 26, z, p.fg);
                let (langs, cur) = language_options(&self.st.cfg.language);
                self.select(cv, Kind::Prefs, lx, ly, lw, langs, cur, z, |d| Hit::Lang(d as i8));
                tips.push((
                    Rect::new(lx, ly, lw, 26),
                    tr("Idioma de la interfaz. Automático: el del sistema (español si el sistema está en español; si no, inglés o el paquete lang/<código>.toml que coincida). Se aplica al momento; los títulos de las ventanas abiertas cambian al reabrirlas.").into(),
                ));
                // Ventanas.
                self.label(cv, tr("Ventanas"), x0, y, 24, z, p.fg);
                y += 28;
                let items: [(&str, bool, Hit); 5] = [
                    (tr("Mostrar ecualizador"), self.st.cfg.show_eq, Hit::ShowEq),
                    (tr("Mostrar playlist"), self.st.cfg.show_playlist, Hit::ShowPl),
                    (tr("Mostrar información de lo que suena"), self.st.cfg.info_show, Hit::ShowInfo),
                    (tr("Mostrar RadioCast / Biblioteca"), self.st.cfg.radio_show, Hit::ShowRadio),
                    (tr("Mostrar tiempo restante"), self.st.cfg.time_remaining, Hit::TimeRem),
                ];
                for (t, on, hh) in items {
                    self.checkbox(cv, x0, y, t, on, z, hh);
                    y += ROW_H;
                }
                // La bandeja solo existe en Windows.
                self.prefs.off = !cfg!(windows);
                self.checkbox(cv, x0, y, tr("Minimizar a la bandeja (junto al reloj)"), self.st.cfg.tray_on_minimize, z, Hit::TrayMin);
                y += ROW_H;
                self.checkbox(cv, x0, y, tr("Cerrar a la bandeja (para salir, use los menús)"), self.st.cfg.close_to_tray, z, Hit::Tray);
                y += ROW_H;
                self.prefs.off = false;
                // Sistema: integración, carpetas y registro.
                y += 8;
                self.label(cv, tr("Sistema"), x0, y, 24, z, p.fg);
                y += 28;
                let reg = self.sys_registered();
                let t = if reg { tr("Quitar registro") } else { tr("Registrar tipos de archivo") };
                let rr = Rect::new(x0, y, 210, 28);
                self.button(cv, Kind::Prefs, rr, t, z, true, Hit::SysReg);
                let n = self.st.reg.supported_extensions().len();
                tips.push((
                    rr,
                    if reg {
                        trf!("Registrado: {} extensiones en «Abrir con». El predeterminado lo eliges tú en el sistema.", n)
                    } else {
                        trf!("Declara al sistema los {} formatos que Kinamp abre, sin hacerse predeterminado.", n)
                    },
                ));
                self.button(cv, Kind::Prefs, Rect::new(x0 + 222, y, 210, 28), tr("Elegir predeterminados…"), z, true, Hit::SysDefaults);
                y += 38;
                self.button(cv, Kind::Prefs, Rect::new(x0, y, 210, 28), tr("Abrir carpeta de configuración"), z, true, Hit::OpenCfgDir);
                self.button(cv, Kind::Prefs, Rect::new(x0 + 222, y, 210, 28), tr("Abrir carpeta de logs"), z, true, Hit::OpenLogs);
                y += 36;
                let sm = if cfg!(windows) {
                    tr("Panel multimedia de Windows, teclas multimedia y barra de tareas")
                } else if cfg!(target_os = "macos") {
                    tr("Controles multimedia del sistema (Now Playing, teclas multimedia)")
                } else {
                    tr("Controles multimedia del escritorio (MPRIS, teclas multimedia)")
                };
                self.checkbox(cv, x0, y, sm, self.st.cfg.system_media, z, Hit::SysMedia);
                y += ROW_H;
                self.checkbox(cv, x0, y, tr("Registro de depuración (errores, fallos y mensajes de plugins)"), self.st.cfg.debug_log, z, Hit::DebugLog);
                y += ROW_H + 4;
                let cfgp = crate::config::Config::path().display().to_string();
                self.wrap(cv, &trf!("Configuración: {}", cfgp), x0, y, cw, z, p.dim);
            }
            1 | 2 => {
                let out = self.prefs.page == 2;
                let n = if out { self.st.reg.outputs.len() } else { self.st.reg.inputs.len() };
                let sel = self.prefs.sel[out as usize].min(n.saturating_sub(1));
                // Cabecera de columnas.
                let cols = if out { tr("Activa · Habilitado · Plugin") } else { tr("Habilitado · Plugin · Extensiones") };
                self.label_sz(cv, cols, x0, y, 18, z, p.dim, 12.0);
                y += 22;
                let vis = n.min(LIST_ROWS);
                let top = self.prefs.scroll[out as usize].min(n - vis);
                self.prefs.scroll[out as usize] = top;
                let list = Rect::new(x0, y, cw, ROW_H * vis as i32 + 4);
                self.prefs.list_area = Some(list);
                cv.round_rect(list.scale(z), 4.0 * z, p.panel, p.panel);
                if n > vis {
                    // Barra de desplazamiento (solo indicador; se mueve con la rueda).
                    let th = (list.h - 8) * vis as i32 / n as i32;
                    let ty = list.y + 4 + (list.h - 8 - th) * top as i32 / (n - vis) as i32;
                    cv.round_rect(Rect::new(list.x + list.w - 6, ty, 3, th).scale(z), 1.5 * z, p.dim, p.dim);
                }
                for i in top..top + vis {
                    let (id, name, extra) = if out {
                        let pl = &self.st.reg.outputs[i];
                        (pl.id(), tr(pl.name()).to_string(), String::new())
                    } else {
                        let pl = &self.st.reg.inputs[i];
                        (pl.id(), tr(pl.name()).to_string(), pl.extensions().join(", "))
                    };
                    let enabled = self.st.reg.is_enabled(id);
                    let ry = y + 2 + (i - top) as i32 * ROW_H;
                    let row = Rect::new(x0 + 2, ry, cw - 4, ROW_H);
                    if i == sel {
                        cv.round_rect(row.scale(z), 3.0 * z, p.sel, p.sel);
                    }
                    self.push_hit(Kind::Prefs, row, Hit::Row(out, i));
                    let mut cx = x0 + 10;
                    if out {
                        let active = self.st.cfg.output == id;
                        self.radio(cv, cx, ry, active, enabled, z);
                        self.push_hit(Kind::Prefs, Rect::new(cx - 4, ry, 26, ROW_H), Hit::Radio(i));
                        cx += 28;
                    }
                    self.check_box(cv, cx, ry + (ROW_H - 16) / 2, enabled, z);
                    self.push_hit(Kind::Prefs, Rect::new(cx - 4, ry, 26, ROW_H), Hit::Toggle(out, i));
                    cx += 28;
                    let col = if enabled { p.fg } else { p.dim };
                    self.label(cv, &name, cx, ry, ROW_H, z, col);
                    if !extra.is_empty() {
                        let ew = self.text_w(&extra, z, 12.0);
                        self.label_sz(cv, &extra, x0 + cw - 14 - ew, ry, ROW_H, z, p.dim, 12.0);
                    }
                }
                // Hit-tests más específicos primero: se reordenan casilla/radio antes que fila.
                let hs = &mut self.prefs.hits;
                hs.sort_by_key(|h| matches!(h.2, Hit::Row(..)));
                y += list.h + 12;
                let (has, desc, id) = if out {
                    let pl = &self.st.reg.outputs[sel];
                    (!pl.settings().is_empty(), tr(pl.description()), pl.id())
                } else {
                    let pl = &self.st.reg.inputs[sel];
                    (!pl.settings().is_empty(), tr(pl.description()), pl.id())
                };
                self.button(cv, Kind::Prefs, Rect::new(x0, y, 130, 28), tr("Configurar…"), z, has, Hit::Configure);
                y += 40;
                self.wrap(cv, desc, x0, y, cw, z, p.dim);
                if out {
                    y += 18 * self.wrap_lines(desc, cw, 12.0).len() as i32 + 30;
                    self.label(cv, tr("Formato de salida"), x0, y, 24, z, p.fg);
                    y += 30;
                    self.label_sz(cv, tr("Canales"), x0, y, 28, z, p.fg, 13.0);
                    let t = [tr("Automático"), tr("Estéreo")].map(String::from).to_vec();
                    self.select(cv, Kind::Prefs, x0 + 110, y, 180, t, self.st.cfg.out_stereo as usize, z, |_| Hit::OutChans);
                    y += 34;
                    self.label_sz(cv, tr("Dither"), x0, y, 28, z, p.fg, 13.0);
                    let t = [tr("Automático"), tr("Siempre"), tr("Nunca")].map(String::from).to_vec();
                    self.select(cv, Kind::Prefs, x0 + 110, y, 180, t, self.st.cfg.out_dither.min(2) as usize, z, |d| Hit::OutDither(d as _));
                    y += 36;
                    let t = tr("Canales: en automático suenan los del fichero si el dispositivo los admite; en estéreo se mezcla todo a dos. Dither: ruido mínimo que evita la distorsión al reducir bits; en automático, solo cuando hace falta.");
                    self.wrap(cv, t, x0, y, cw, z, p.dim);
                    // Región vacía: la página mide su alto por las regiones activas.
                    let h = 18 * self.wrap_lines(t, cw, 12.0).len() as i32;
                    self.push_hit(Kind::Prefs, Rect::new(x0, y, 0, h), Hit::OutChans);
                }
            }
            3 => {
                let eq = self.st.cfg.eq.clone();
                self.checkbox(cv, x0, y, tr("EQ paramétrico FIR"), eq.enabled, z, Hit::EqOn);
                y += ROW_H + 6;
                let ph = if eq.phase == kinamp_dsp::Phase::Linear { tr("fase lineal") } else { tr("fase mínima") };
                let s = trf!("{} bandas · {} taps · {}", eq.bands.len(), eq.taps, ph);
                self.label(cv, &s, x0, y, 24, z, p.dim);
                y += 34;
                self.button(cv, Kind::Prefs, Rect::new(x0, y, 170, 28), tr("Editor paramétrico…"), z, true, Hit::EqEdit);
                y += 44;
                self.label(cv, tr("Loudness (contornos de igual sonoridad ISO 226:2003)"), x0, y, 24, z, p.fg);
                y += 28;
                self.prefs.off = !eq.enabled;
                self.checkbox(cv, x0, y, tr("Compensar graves y agudos a bajo volumen"), eq.loudness, z, Hit::Loud);
                y += ROW_H + 4;
                let fol = self.st.cfg.loudness_follow;
                let dl = trf!("Escucha {:.0} dB por debajo de 80 phon", eq.loudness_db);
                let off = !(eq.enabled && eq.loudness);
                // Siguiendo el volumen, la cifra cambia sola: se ve, pero no se toca.
                self.prefs.off = off || fol;
                self.stepper(cv, Kind::Prefs, x0, y, 300, &dl, z, Hit::LoudDb(-1), Hit::LoudDb(1));
                self.prefs.off = off;
                self.checkbox(cv, x0 + 316, y - 2, tr("Seguir el volumen"), fol, z, Hit::LoudFollow);
                self.prefs.off = false;
                y += 34;
                self.wrap(cv, tr("Apagado por defecto (fidelidad). Funciona con el EQ activado; a 0 dB no cambia nada."), x0, y, cw, z, p.dim);
                y += 46;
                self.draw_autoeq(cv, x0, y, cw, z);
            }
            10 => self.draw_lib_prefs(cv, x0, y, cw, z),
            9 => {
                self.label(cv, tr("Igualar el volumen"), x0, y, 24, z, p.fg);
                y += 30;
                let c = self.st.cfg.clone();
                let modes = [
                    (n_("Apagado"), n_("Cada canción suena con el volumen con el que se grabó.")),
                    (n_("Por canción"), n_("Todas las canciones suenan igual de fuerte, sin cambiar su dinámica (ReplayGain). No actúa en la radio.")),
                    (n_("Por álbum"), n_("Iguala los discos entre sí y respeta las diferencias entre sus canciones (ReplayGain). No actúa en la radio.")),
                    (n_("Continuo"), n_("Ajusta el volumen poco a poco mientras suena: canciones, radio y locuciones.")),
                ];
                let m = c.rg_mode.min(3) as usize;
                let mt = modes[m].1;
                // El modo continuo necesita el plugin de efectos.
                let n = if self.fx_base() == 1 { 4 } else { 3 };
                let t = modes[..n.max(m + 1)].iter().map(|x| tr(x.0).to_string()).collect();
                self.select(cv, Kind::Prefs, x0, y, 220, t, m, z, |d| Hit::RgMode(d as i8));
                let gl = match self.st.status.gain {
                    Some((db, src)) => {
                        let o = match src {
                            kinamp_engine::GainSource::TrackTag => tr("etiqueta de pista"),
                            kinamp_engine::GainSource::AlbumTag => tr("etiqueta de álbum"),
                            kinamp_engine::GainSource::Scan => "R128",
                            kinamp_engine::GainSource::Fallback => tr("sin datos"),
                        };
                        trf!("Ahora: {:+.2} dB ({})", db, o)
                    }
                    None => String::new(),
                };
                self.label_sz(cv, &gl, x0 + 232, y, 28, z, p.dim, 12.0);
                y += 32;
                // Alto fijo (2 líneas): cambiar de modo no mueve lo de abajo.
                self.wrap(cv, tr(mt), x0, y, cw, z, p.dim);
                y += 42;
                self.prefs.off = c.rg_mode == 0;
                self.label(cv, tr("Ganancia extra"), x0, y, 28, z, p.fg);
                self.stepper(cv, Kind::Prefs, x0 + 220, y, 120, &format!("{:+} dB", c.rg_preamp), z, Hit::RgPre(-1), Hit::RgPre(1));
                y += 34;
                self.prefs.off = !matches!(c.rg_mode, 1 | 2);
                self.checkbox(cv, x0, y, tr("Evitar recorte (limitar por el pico)"), c.rg_clip, z, Hit::RgClip);
                y += ROW_H + 2;
                self.checkbox(cv, x0, y, tr("Medir pistas sin etiquetas (actual + 2 siguientes)"), c.rg_scan, z, Hit::RgScan);
                y += ROW_H + 4;
                // Modo continuo: ajustes hechos y uno libre.
                self.prefs.off = c.rg_mode != 3;
                self.label(cv, tr("Modo continuo"), x0, y, 28, z, p.fg);
                let t = [tr("Suave"), tr("Normal"), tr("Noche"), tr("Personalizado")].map(String::from).to_vec();
                let lp = c.level_preset.min(3);
                self.select(cv, Kind::Prefs, x0 + 220, y, 200, t, lp as usize, z, |d| Hit::LevPreset(d as i8));
                tips.push((
                    Rect::new(x0, y, 420, 26),
                    tr("Suave: conserva parte de las diferencias. Normal: iguala del todo, despacio. Noche: sube más lo flojo y reacciona antes, para escuchar bajito. Personalizado: los valores que elijas tú.").into(),
                ));
                y += 32;
                self.prefs.off = c.rg_mode != 3 || lp != 3;
                let v = c.level_values();
                let colw = (cw - 24) / 3;
                for (i, (t, help, val)) in [
                    (tr("Subida máxima"), tr("Cuánto puede subir lo que suena flojo."), format!("{:.0} dB", v[0])),
                    (tr("Tiempo"), tr("Lo que tarda en subir el volumen; bajarlo es cuatro veces más rápido."), format!("{:.0} s", v[1])),
                    (tr("Intensidad"), tr("0 = original sin tocar; 1 = iguala del todo."), format!("{:.2}", v[2])),
                ]
                .into_iter()
                .enumerate()
                {
                    let cx = x0 + i as i32 * (colw + 12);
                    self.label_sz(cv, t, cx, y, 18, z, p.dim, 12.0);
                    self.stepper(cv, Kind::Prefs, cx, y + 19, colw, &val, z, Hit::LevSet(i, -1), Hit::LevSet(i, 1));
                    tips.push((Rect::new(cx, y, colw, 45), help.into()));
                }
                self.prefs.off = false;
                y += 56;
                self.label(cv, tr("Protección contra distorsión"), x0, y, 24, z, p.fg);
                y += 28;
                self.checkbox(cv, x0, y, tr("Limitador final"), c.fx_limiter, z, Hit::FxLimiter);
                self.prefs.off = !c.fx_limiter;
                let t = trf!("Techo {} dBFS", format!("{:.1}", c.fx_ceiling));
                self.stepper(cv, Kind::Prefs, x0 + 220, y, 200, &t, z, Hit::FxCeil(-1), Hit::FxCeil(1));
                self.prefs.off = false;
                y += 36;
                let t = tr("Solo frena los picos que el ecualizador o los efectos harían llegar distorsionados a la salida; el resto del sonido no lo toca.");
                self.wrap(cv, t, x0, y, cw, z, p.dim);
                let h = 18 * self.wrap_lines(t, cw, 12.0).len() as i32;
                self.push_hit(Kind::Prefs, Rect::new(x0, y, 0, h), Hit::FxLimiter);
            }
            4 => self.draw_fx_page(cv, x0, y, cw, z),
            7 => self.draw_vis_prefs(cv, x0, y, cw, z, &mut tips),
            8 => self.draw_misc_prefs(cv, x0, y, cw, z, &mut tips),
            5 => {
                self.label(cv, tr("Transición entre pistas"), x0, y, 24, z, p.fg);
                y += 30;
                let xf = self.st.cfg.crossfade;
                let xl = if xf == 0.0 { tr("Gapless (sin fundido)").to_string() } else { trf!("Crossfade {} s", xf) };
                self.stepper(cv, Kind::Prefs, x0, y, 220, &xl, z, Hit::XfPrev, Hit::XfNext);
                self.prefs.off = xf == 0.0;
                self.checkbox(cv, x0 + 236, y + 2, tr("Curva lineal"), self.st.cfg.fade_linear, z, Hit::XfCurve);
                self.prefs.off = false;
                y += 32;
                self.label_sz(cv, tr("Sin fundido al grabar o con salida a disco: cada fichero = una pista."), x0, y, 20, z, p.dim, 12.0);
                y += 30;
                self.label(cv, tr("Tempo"), x0, y, 24, z, p.fg);
                y += 28;
                self.checkbox(cv, x0, y, tr("Detectar el tempo (BPM) y mostrarlo en el player"), self.st.cfg.show_bpm, z, Hit::Bpm);
                y += ROW_H;
                self.label_sz(cv, tr("La visualización usa el tempo aunque no se muestre."), x0 + 26, y, 20, z, p.dim, 12.0);
                y += 30;
                self.label(cv, tr("Al arrancar"), x0, y, 24, z, p.fg);
                y += 28;
                self.checkbox(cv, x0, y, tr("Reanudar: Play sigue la última pista donde se quedó"), self.st.cfg.resume, z, Hit::Resume);
                y += ROW_H + 6;
                self.label(cv, tr("Al cambiar de pista"), x0, y, 24, z, p.fg);
                self.draw_toast_prefs(cv, x0, y + 28, cw, z, &mut tips);
                y += 28 + ROW_H + 2 + 34;
                let on = self.st.cfg.auto_info;
                let t = tr("Completar datos y portada con");
                self.checkbox(cv, x0, y, t, on, z, Hit::AutoInfo);
                let wl = 26 + self.text_w(t, z, FONT) + 12;
                self.prefs.off = !on;
                let names = super::info_card::SOURCES.iter().map(|s| s.0.to_string()).collect();
                let cur = self.auto_source();
                self.select(cv, Kind::Prefs, x0 + wl, y, 170.min(cw - wl), names, cur, z, |d| Hit::AutoFrom(d as i8));
                self.prefs.off = false;
                tips.push((
                    Rect::new(x0 - 4, y, wl + 170, ROW_H),
                    tr("Se envían al servicio el título y el artista (a MusicBrainz, también el álbum y la duración). Si hay varias coincidencias se toma la primera; para pedirlos a otro, clic derecho en la ventana Info. MusicBrainz necesita su plugin activo; Spotify, la sesión iniciada; SoundCloud, su clave. Por defecto: desactivado.").into(),
                ));
                y += ROW_H + 2;
                let t = match &self.auto.err {
                    Some(e) if on => trf!("La última petición falló: {}", e),
                    _ => tr("También en las radios que dicen qué canción suena. Solo si falta algo y una vez por canción; lo usan la ventana Info, el aviso y el editor de etiquetas.").to_string(),
                };
                self.wrap(cv, &t, x0 + 26, y, cw - 26, z, p.dim);
                y += 42;
                let t = tr("Buscar letras en LRCLIB (Internet)");
                self.checkbox(cv, x0, y, t, self.st.cfg.lyrics_online, z, Hit::LyricsOnline);
                tips.push((
                    Rect::new(x0 - 4, y, 34 + self.text_w(t, z, FONT), ROW_H),
                    tr("Al cambiar de canción, si no hay letra en el fichero ni guardada. Se pide una vez y sirve para la visualización y la ventana Info. Se envían el título, el artista, el álbum y la duración. Por defecto: desactivado.").into(),
                ));
            }
            _ => {
                let mut names = vec![(tr("Kinamp (vectorial, cualquier escala)").to_string(), self.st.cfg.skin.is_empty())];
                for s in &self.skins {
                    names.push((s.name.clone(), self.st.cfg.skin == s.path.to_string_lossy()));
                }
                // Lista con desplazamiento (rueda); al entrar en la página, la skin activa a la vista.
                let n = names.len();
                let vis = n.min(SKIN_ROWS);
                if self.prefs.skin_reveal {
                    self.prefs.skin_reveal = false;
                    let cur = names.iter().position(|(_, on)| *on).unwrap_or(0);
                    self.prefs.scroll[2] = cur.saturating_sub(vis / 2);
                }
                let top = self.prefs.scroll[2].min(n - vis);
                self.prefs.scroll[2] = top;
                let list = Rect::new(x0, y, cw, ROW_H * vis as i32 + 4);
                self.prefs.list_area = Some(list);
                cv.round_rect(list.scale(z), 4.0 * z, p.panel, p.panel);
                if n > vis {
                    let th = (list.h - 8) * vis as i32 / n as i32;
                    let ty = list.y + 4 + (list.h - 8 - th) * top as i32 / (n - vis) as i32;
                    cv.round_rect(Rect::new(list.x + list.w - 6, ty, 3, th).scale(z), 1.5 * z, p.dim, p.dim);
                }
                for (i, (name, on)) in names.iter().enumerate().skip(top).take(vis) {
                    let ry = y + 2 + (i - top) as i32 * ROW_H;
                    if *on {
                        cv.round_rect(Rect::new(x0 + 2, ry, cw - 12, ROW_H).scale(z), 3.0 * z, p.sel, p.sel);
                    }
                    self.radio(cv, x0 + 10, ry, *on, true, z);
                    self.label(cv, name, x0 + 38, ry, ROW_H, z, p.fg);
                    self.push_hit(Kind::Prefs, Rect::new(x0 + 2, ry, cw - 12, ROW_H), Hit::Skin(i));
                }
                let more = if n > vis { trf!("{} skins · rueda del ratón para ver más", n) } else { trf!("{} skins", n) };
                let mw = self.text_w(&more, z, 11.5);
                self.label_sz(cv, &more, x0 + cw - mw - 4, list.y + list.h, 18, z, p.dim, 11.5);
                y += 8;
                y += list.h + 10;
                self.checkbox(cv, x0, y, tr("Suavizar skins clásicos (Scale2x/3x por sprite)"), self.st.cfg.smooth, z, Hit::Smooth);
                y += ROW_H + 4;
                // Tinte (como los temas de color de Winamp 5): solo skins clásicos.
                y += self.draw_tint(cv, x0, y, z);
                let zl = if self.st.cfg.zoom == 0.0 { trf!("Automático ({}×)", self.z) } else { format!("{}×", self.st.cfg.zoom) };
                self.label(cv, tr("Zoom"), x0, y, 28, z, p.fg);
                self.stepper(cv, Kind::Prefs, x0 + 90, y, 200, &zl, z, Hit::ZoomPrev, Hit::ZoomNext);
                y += 40;
                self.button(cv, Kind::Prefs, Rect::new(x0, y, 190, 28), tr("Abrir carpeta de skins"), z, true, Hit::OpenSkinDir);
                // Más skins clásicos: el archivo de Webamp (Winamp Skin Museum), en el navegador.
                self.button(cv, Kind::Prefs, Rect::new(x0 + 200, y, 230, 28), tr("Más skins (skins.webamp.org)"), z, true, Hit::SkinSite);
            }
        }
        let msg = self.st.msg.as_ref().filter(|_| self.st.msg_active()).map(|m| m.0.clone());
        if let Some(m) = msg {
            self.label_sz(cv, &m, NAV_W + 16, vb - 30, 24, z, p.acc, 12.0);
        }
        // Ayuda del control bajo el puntero (sin botón pulsado). Depuración (capturas):
        // KINAMP_DEBUG_PREFS_HOVER=x,y simula el puntero.
        let mut cur = self.win(Kind::Prefs).map(|w| w.cursor).unwrap_or((-1.0, -1.0));
        if cur.0 < 0.0
            && let Some((x, y)) = std::env::var("KINAMP_DEBUG_PREFS_HOVER").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))))
        {
            cur = (x, y);
        }
        if self.press.is_none()
            && let Some((_, t)) = tips.iter().rev().find(|(r, _)| r.contains(cur.0 as i32, cur.1 as i32))
        {
            let t = t.clone();
            self.draw_tip(cv, &t, cur, z, (w, vb));
        }
    }

    /// Idioma siguiente/anterior: «Automático», español, inglés y los paquetes externos. Se
    /// aplica en caliente (menús y diálogos se construyen al abrirse; esta ventana se redibuja).
    fn step_language(&mut self, d: i8) {
        let mut codes = vec!["auto".to_string()];
        codes.extend(crate::i18n::available().into_iter().map(|l| l.code));
        let cur = codes.iter().position(|c| *c == self.st.cfg.language).unwrap_or(0) as i32;
        let code = codes[(cur + d as i32).rem_euclid(codes.len() as i32) as usize].clone();
        crate::i18n::set_language(&code);
        self.st.cfg.language = code;
        self.st.dirty_cfg = true;
        if let Some(w) = self.win(Kind::Prefs) {
            w.window.set_title(tr("Preferencias de Kinamp"));
        }
    }

    /// Activa/desactiva un plugin de visualización; desactivarlo cierra su ventana.
    fn toggle_vis_plugin(&mut self, i: usize) {
        let Some(id) = self.st.reg.vis.get(i).map(|p| p.id()) else { return };
        let on = !self.st.reg.is_enabled(id);
        self.st.reg.set_enabled(id, on);
        let d = &mut self.st.cfg.disabled_plugins;
        d.retain(|x| x != id);
        if !on {
            d.push(id.to_string());
            if self.win(Kind::Vis).is_some() && self.st.reg.active_vis().is_none() {
                self.close_vis();
                self.st.cfg.vis_show = false;
            }
        }
        self.st.dirty_cfg = true;
    }

    /// Preferencias → Miscelánea.
    /// Abre el diálogo de ajustes del plugin misceláneo `i` (si tiene).
    fn on_prefs_hit_misc_configure(&mut self, i: usize) {
        if self.st.reg.misc.get(i).is_some_and(|p| !p.settings().is_empty() && self.st.reg.is_enabled(p.id())) {
            self.prefs.dlg = Some((false, i));
            self.prefs.dlg_vis = false;
            self.prefs.dlg_misc = true;
            self.close_win(Kind::PlugDlg);
            self.dlg_pending = true;
        }
    }

    /// Preferencias → Miscelánea: lista con desplazamiento (como entrada y salida) y, debajo,
    /// identificador, botones y descripción del plugin seleccionado.
    fn draw_misc_prefs(&mut self, cv: &mut Canvas, x0: i32, mut y: i32, cw: i32, z: f32, tips: &mut Vec<(Rect, String)>) {
        let p = pal();
        let plugins = self.st.reg.misc.clone();
        if plugins.is_empty() {
            self.wrap(cv, tr("No hay plugins misceláneos (misc_*) en la carpeta de plugins."), x0, y, cw, z, p.dim);
            return;
        }
        self.label_sz(cv, tr("Servicios que no son entrada, salida, efecto ni visualización."), x0, y, 18, z, p.dim, 12.0);
        y += 22;
        let n = plugins.len();
        let sel = self.prefs.misc_sel.min(n - 1);
        self.prefs.misc_sel = sel;
        let vis = n.min(LIST_ROWS);
        let top = self.prefs.scroll[3].min(n - vis);
        self.prefs.scroll[3] = top;
        let list = Rect::new(x0, y, cw, ROW_H * vis as i32 + 4);
        self.prefs.list_area = Some(list);
        cv.round_rect(list.scale(z), 4.0 * z, p.panel, p.panel);
        if n > vis {
            let th = (list.h - 8) * vis as i32 / n as i32;
            let ty = list.y + 4 + (list.h - 8 - th) * top as i32 / (n - vis) as i32;
            cv.round_rect(Rect::new(list.x + list.w - 6, ty, 3, th).scale(z), 1.5 * z, p.dim, p.dim);
        }
        for i in top..top + vis {
            let pl = &plugins[i];
            let on = self.st.reg.is_enabled(pl.id());
            let ry = y + 2 + (i - top) as i32 * ROW_H;
            let row = Rect::new(x0 + 2, ry, cw - 4, ROW_H);
            if i == sel {
                cv.round_rect(row.scale(z), 3.0 * z, p.sel, p.sel);
            }
            self.push_hit(Kind::Prefs, row, Hit::MiscRow(i));
            let cx = x0 + 10;
            self.check_box(cv, cx, ry + (ROW_H - 16) / 2, on, z);
            let cb = Rect::new(cx - 4, ry, 26, ROW_H);
            self.push_hit(Kind::Prefs, cb, Hit::MiscToggle(i));
            tips.push((cb, trf!("Activa o desactiva {}.", pl.id())));
            let idw = self.text_w(pl.id(), z, 12.0);
            let name = self.ellipsize_right(tr(pl.name()), (cw - 60 - idw) as f32, z);
            self.label(cv, &name, cx + 28, ry, ROW_H, z, if on { p.fg } else { p.dim });
            self.label_sz(cv, pl.id(), x0 + cw - 14 - idw, ry, ROW_H, z, p.dim, 12.0);
        }
        // Casilla antes que fila.
        let hs = &mut self.prefs.hits;
        hs.sort_by_key(|h| matches!(h.2, Hit::MiscRow(..)));
        y += list.h + 12;
        // Detalle del seleccionado.
        let pl = plugins[sel].clone();
        let on = self.st.reg.is_enabled(pl.id());
        let defs = pl.settings();
        let rc = Rect::new(x0, y, 130, 28);
        self.button(cv, Kind::Prefs, rc, tr("Configurar…"), z, on && !defs.is_empty(), Hit::MiscConfigure(sel));
        let rr = Rect::new(rc.x + rc.w + 10, y, 160, 28);
        self.button(cv, Kind::Prefs, rr, tr("Valores por defecto"), z, on, Hit::MiscReset(sel));
        let dl: Vec<String> = defs.iter().filter(|d| d.kind.stored() && !matches!(d.kind, SettingKind::Secret)).map(|d| format!("{}: {}", tr(d.label).to_lowercase(), tr(&d.default))).collect();
        tips.push((rr, trf!("Restablece {} (las claves se conservan).", dl.join(", "))));
        let mut bx = rr.x + rr.w + 10;
        // El plugin de «¿Qué suena?»: historial de lo identificado (lo escribe Kinamp).
        if pl.id() == "misc_audd" {
            let rh = Rect::new(bx, y, 120, 28);
            self.button(cv, Kind::Prefs, rh, tr("Ver historial"), z, true, Hit::MiscHistory);
            tips.push((rh, tr("Abre identificadas.txt (carpeta de configuración): fecha, tema, álbum, enlace y lo que sonaba, separados por tabuladores.").into()));
            bx += 130;
        }
        // Estado junto a los botones solo si cabe (el id ya está en la lista y la casilla dice
        // si está activado).
        let st = if on { tr("activado") } else { tr("desactivado") };
        let info = format!("{} · {}", pl.id(), st);
        if bx + 6 + self.text_w(&info, z, 12.0) <= x0 + cw {
            self.label_sz(cv, &info, bx + 6, y, 28, z, p.dim, 12.0);
        }
        y += 40;
        self.wrap(cv, tr(pl.description()), x0, y, cw, z, p.dim);
    }

    /// Preferencias → Visualización.
    fn draw_vis_prefs(&mut self, cv: &mut Canvas, x0: i32, mut y: i32, cw: i32, z: f32, tips: &mut Vec<(Rect, String)>) {
        let p = pal();
        let plugins = self.st.reg.vis.clone();
        if plugins.is_empty() {
            self.wrap(cv, tr("No hay plugins de visualización: falta vis_avs (vis_avs.dll / libvis_avs.so) en la carpeta de plugins."), x0, y, cw, z, p.dim);
            return;
        }
        for (i, pl) in plugins.iter().enumerate() {
            let on = self.st.reg.is_enabled(pl.id());
            let name = tr(pl.name());
            self.checkbox(cv, x0, y, name, on, z, Hit::VisToggle(i));
            let wl = 26 + self.text_w(name, z, FONT) + 8;
            tips.push((Rect::new(x0 - 4, y, wl, ROW_H), trf!("Activa o desactiva {}. Desactivado no se carga ni lanza su render y la ventana se cierra. Por defecto: activado.", pl.id())));
            y += ROW_H + 2;
            self.label_sz(cv, pl.id(), x0 + 26, y, 18, z, p.dim, 12.0);
            y += 22;
            let lines = self.wrap_lines(tr(pl.description()), cw - 26, 12.5);
            for l in &lines {
                self.label_sz(cv, l, x0 + 26, y, 18, z, p.dim, 12.5);
                y += 18;
            }
            y += 8;
            let defs = pl.settings();
            let rc = Rect::new(x0 + 26, y, 130, 28);
            self.button(cv, Kind::Prefs, rc, tr("Configurar…"), z, on && !defs.is_empty(), Hit::VisConfigure(i));
            tips.push((rc, tr("Fotogramas por segundo, resolución interna de la ventana acoplada y monitor de pantalla completa. Los cambios se aplican en vivo.").into()));
            let rr = Rect::new(x0 + 26 + 142, y, 160, 28);
            self.button(cv, Kind::Prefs, rr, tr("Valores por defecto"), z, on, Hit::VisReset(i));
            let dl: Vec<String> = defs.iter().filter(|d| d.kind.stored()).map(|d| format!("{}: {}", tr(d.label).to_lowercase(), tr(&d.default))).collect();
            tips.push((rr, trf!("Restablece {}.", dl.join(", "))));
            y += 44;
        }
        let open = self.win(Kind::Vis).is_some();
        let rb = Rect::new(x0, y, 260, 28);
        self.button(cv, Kind::Prefs, rb, if open { tr("Ocultar ventana (Ctrl+Shift+K)") } else { tr("Mostrar ventana (Ctrl+Shift+K)") }, z, self.st.reg.active_vis().is_some(), Hit::VisShow);
        tips.push((rb, tr("Ventana acoplable y redimensionable (esquina inferior derecha). Doble clic o F11 en ella: pantalla completa en el monitor elegido. Por defecto: oculta.").into()));
        y += 40;
        if open {
            let s = match &self.vis.status {
                kinamp_core::VisStatus::Starting => tr("Estado: iniciando").to_string(),
                kinamp_core::VisStatus::Running => tr("Estado: en marcha").to_string(),
                kinamp_core::VisStatus::Fullscreen => tr("Estado: pantalla completa").to_string(),
                kinamp_core::VisStatus::Unavailable(e) => trf!("Estado: no disponible ({})", tr(e)),
                kinamp_core::VisStatus::Stopped(e) => trf!("Estado: detenida ({})", tr(e)),
            };
            self.wrap(cv, &s, x0, y, cw, z, p.dim);
        }
    }

    /// Preferencias → Reproducción: aviso de cambio de pista.
    fn draw_toast_prefs(&mut self, cv: &mut Canvas, x0: i32, mut y: i32, cw: i32, z: f32, tips: &mut Vec<(Rect, String)>) {
        let p = pal();
        let c = self.st.cfg.clone();
        let (d_on, d_secs, d_corner) = crate::config::TOAST_DEFAULT;
        let t = tr("Aviso de cambio de pista");
        self.checkbox(cv, x0, y, t, c.toast, z, Hit::ToastOn);
        let wl = 26 + self.text_w(t, z, FONT) + 8;
        tips.push((
            Rect::new(x0 - 4, y, wl, ROW_H),
            trf!(
                "Muestra portada, título y artista al empezar cada pista, y al cambiar el título en vivo de una emisora (como mucho uno nuevo cada 10 s). No aparece si Kinamp está en primer plano ni con la salida a disco. Clic: trae Kinamp al frente. Por defecto: {}.",
                if d_on { tr("activado") } else { tr("desactivado") }
            ),
        ));
        let rb = Rect::new(x0 + cw - 150, y + 1, 150, 26);
        self.button(cv, Kind::Prefs, rb, tr("Valores por defecto"), z, true, Hit::ToastReset);
        tips.push((rb, trf!("Restablece el aviso: {}, {} s, {}.", if d_on { tr("activado") } else { tr("desactivado") }, d_secs, tr(super::toast::CORNERS[d_corner as usize]).to_lowercase())));
        y += ROW_H + 2;
        self.prefs.off = !c.toast;
        self.label(cv, tr("Duración"), x0 + 26, y, 26, z, p.fg);
        let sr = Rect::new(x0 + 94, y, 86, 26);
        self.stepper(cv, Kind::Prefs, sr.x, sr.y, sr.w, &format!("{} s", c.toast_secs.round()), z, Hit::ToastSecs(-1), Hit::ToastSecs(1));
        tips.push((sr, trf!("Segundos que el aviso queda visible, sin contar los fundidos (0,18 s de entrada y 0,32 s de salida). Con el puntero encima no se va. De 1 a 15 s; por defecto {} s.", d_secs)));
        self.label(cv, tr("Esquina"), x0 + 196, y, 26, z, p.fg);
        let er = Rect::new(x0 + 258, y, cw - 258, 26);
        let t = super::toast::CORNERS.iter().map(|x| tr(x).to_string()).collect();
        self.select(cv, Kind::Prefs, er.x, er.y, er.w, t, c.toast_corner.min(3) as usize, z, |d| Hit::ToastCorner(d as i8));
        self.prefs.off = false;
        tips.push((
            er,
            trf!(
                "Esquina del área de trabajo (sin la barra de tareas) del monitor donde está la ventana principal. Por defecto: {}.",
                tr(super::toast::CORNERS[d_corner as usize]).to_lowercase()
            ),
        ));
    }

    pub(super) fn draw_dlg(&mut self, cv: &mut Canvas) {
        let z = self.win(Kind::PlugDlg).map(|w| w.zs).unwrap_or(1.0);
        self.prefs.hits.retain(|h| h.0 != Kind::PlugDlg);
        let p = pal();
        let (w, h) = self.dlg_size();
        cv.clear(p.bg);
        let Some((out, i)) = self.prefs.dlg else { return };
        let Some(pid) = self.dlg_pid() else { return };
        let name = tr(if self.prefs.dlg_misc {
            self.st.reg.misc[i].name()
        } else if self.prefs.dlg_vis {
            self.st.reg.vis[i].name()
        } else if out {
            self.st.reg.outputs[i].name()
        } else {
            self.st.reg.inputs[i].name()
        });
        self.frame(cv, Kind::PlugDlg, &trf!("Configurar: {}", name), z, w, h);
        let defs = self.dlg_settings();
        let cx = self.dlg_cx();
        let x0 = 16;
        let mut y = TITLE_H + 14;
        self.label_sz(cv, pid, x0, y, 18, z, p.dim, 12.0);
        y += 28;
        for (j, d) in defs.iter().enumerate() {
            let v = self.get_setting(pid, d.key);
            self.label(cv, d.label, x0, y, 26, z, p.fg);
            let cw = w - cx - 16;
            match &d.kind {
                SettingKind::Bool => {
                    self.check_box(cv, cx, y + 5, v == "true", z);
                    self.push_hit(Kind::PlugDlg, Rect::new(cx - 4, y, cw, 26), Hit::SetToggle(j));
                }
                SettingKind::Choice(o) => {
                    let cur = o.iter().position(|x| *x == v).unwrap_or(0);
                    let t = o.iter().map(|x| tr(x).to_string()).collect();
                    self.select(cv, Kind::PlugDlg, cx, y, cw, t, cur, z, |d| Hit::SetStep(j, d));
                }
                SettingKind::Int { unit, .. } | SettingKind::Float { unit, .. } => self.stepper(cv, Kind::PlugDlg, cx, y, cw, &format!("{v} {unit}"), z, Hit::SetPrev(j), Hit::SetNext(j)),
                SettingKind::File { .. } | SettingKind::Dir => {
                    // Carpeta: sin "Quitar" (una ruta vacía no es un destino válido).
                    let is_file = matches!(d.kind, SettingKind::File { .. });
                    let bw = 84;
                    let nb = if is_file { 2 } else { 1 };
                    let field = Rect::new(cx, y, cw - bw * nb - 4 * nb, 26);
                    cv.round_rect(field.scale(z), 3.0 * z, p.box_c, p.box_c);
                    let shown = if v.is_empty() { tr("(sin definir)").to_string() } else { v.clone() };
                    let shown = self.ellipsize_left(&shown, (field.w - 12) as f32, z);
                    self.label_sz(cv, &shown, field.x + 6, y, 26, z, if v.is_empty() { p.dim } else { p.fg }, 12.0);
                    let bx = cx + cw - bw * nb - 4 * (nb - 1);
                    self.button(cv, Kind::PlugDlg, Rect::new(bx, y, bw, 26), tr("Examinar…"), z, true, Hit::SetBrowse(j));
                    if is_file {
                        self.button(cv, Kind::PlugDlg, Rect::new(cx + cw - bw, y, bw, 26), tr("Quitar"), z, !v.is_empty(), Hit::SetClear(j));
                    }
                }
                SettingKind::Info => {
                    let t = self.ellipsize_right(tr(&d.default), (cw - 4) as f32, z);
                    self.label_sz(cv, &t, cx, y, 26, z, p.fg, 12.0);
                }
                SettingKind::Action { button } => self.button(cv, Kind::PlugDlg, Rect::new(cx, y, 140, 26), button, z, true, Hit::SetBrowse(j)),
                SettingKind::Secret => {
                    // Campo de texto: con el foco se ve y edita en claro; sin él, enmascarado.
                    let bw = 84;
                    let field = Rect::new(cx, y, cw - bw - 6, 26);
                    let focused = self.focus == Some((Kind::PlugDlg, j as u8));
                    cv.round_rect(field.scale(z), 3.0 * z, if focused { p.acc } else { p.box_c }, p.box_c);
                    cv.fill(field.shrink(1).scale(z), p.box_c);
                    let pad = 6;
                    if focused {
                        let f = self.prefs.dlg_field.clone();
                        let before = self.text_w(&f.text[..f.caret], z, 12.0);
                        let off = (before - (field.w - 2 * pad) + 2).max(0);
                        cv.set_clip(Some(field.shrink(1).scale(z)));
                        if f.all && !f.text.is_empty() {
                            let tw = self.text_w(&f.text, z, 12.0);
                            cv.fill(Rect::new(field.x + pad - off, y + 4, tw, 18).scale(z), with_alpha(p.acc, 90));
                        }
                        self.label_sz(cv, &f.text, field.x + pad - off, y, 26, z, p.fg, 12.0);
                        cv.fill(Rect::new(field.x + pad + before - off, y + 4, 1, 18).scale(z), p.fg);
                        cv.set_clip(None);
                    } else {
                        let shown = if v.is_empty() { tr("(sin definir: clic para escribir o pegar)").to_string() } else { super::fxpage::mask_secret(&v) };
                        self.label_sz(cv, &shown, field.x + pad, y, 26, z, if v.is_empty() { p.dim } else { p.fg }, 12.0);
                    }
                    self.push_hit(Kind::PlugDlg, field, Hit::Field(j as u8));
                    self.button(cv, Kind::PlugDlg, Rect::new(cx + cw - bw, y, bw, 26), tr("Borrar"), z, !v.is_empty(), Hit::SetClear(j));
                }
            }
            let lines = self.wrap_lines(d.help, w - 32, HELP_PX);
            for (k, l) in lines.iter().enumerate() {
                self.label_sz(cv, l, x0, y + 28 + k as i32 * HELP_LH, HELP_LH, z, p.dim, HELP_PX);
            }
            y += 30 + lines.len() as i32 * HELP_LH + 10;
        }
    }

    // ------------------------------------------------------------ widgets

    pub(super) fn frame(&mut self, cv: &mut Canvas, k: Kind, title: &str, z: f32, w: i32, h: i32) {
        let p = pal();
        cv.fill(Rect::new(0, 0, w, TITLE_H).scale(z), lerp_color(p.panel, p.acc, 0.12));
        self.label(cv, title, 12, 0, TITLE_H, z, p.fg);
        let t = z.round().max(1.0) as i32;
        let (pw, ph) = (cv.w, cv.h);
        for r in [Rect::new(0, 0, pw, t), Rect::new(0, ph - t, pw, t), Rect::new(0, 0, t, ph), Rect::new(pw - t, 0, t, ph)] {
            cv.fill(r, lerp_color(p.bg, p.fg, 0.3));
        }
        let cb = Rect::new(w - TITLE_H, 0, TITLE_H, TITLE_H);
        let hov = self.win(k).map(|wn| wn.cursor).is_some_and(|(x, y)| x >= cb.x as f32 && y < TITLE_H as f32);
        if hov {
            cv.fill(cb.scale(z), 0xFFC4314B);
        }
        let c = cb.scale(z);
        let (cx, cy, s) = (c.x as f32 + c.w as f32 / 2.0, c.y as f32 + c.h as f32 / 2.0, 5.0 * z);
        for o in 0..(z.round().max(1.0) as i32) {
            let o = o as f32;
            cv.line(cx - s + o, cy - s, cx + s + o, cy + s, p.fg);
            cv.line(cx - s + o, cy + s, cx + s + o, cy - s, p.fg);
        }
        let _ = h;
        self.push_hit(k, cb, Hit::Close);
    }

    pub(super) fn text_w(&mut self, s: &str, z: f32, sz: f32) -> i32 {
        self.font.as_mut().map(|f| (f.width(s, sz * z) / z).ceil() as i32).unwrap_or(0)
    }

    pub(super) fn label(&mut self, cv: &mut Canvas, s: &str, x: i32, y: i32, h: i32, z: f32, c: Color) {
        self.label_sz(cv, s, x, y, h, z, c, FONT);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn label_sz(&mut self, cv: &mut Canvas, s: &str, x: i32, y: i32, h: i32, z: f32, c: Color, sz: f32) {
        let c = if self.prefs.off { with_alpha(c, OFF_ALPHA) } else { c };
        // Depuración (KINAMP_DEBUG_OVERFLOW): texto que se sale del lienzo (margen 6) o de la
        // zona de recorte activa.
        static OVERFLOW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *OVERFLOW.get_or_init(|| std::env::var_os("KINAMP_DEBUG_OVERFLOW").is_some()) {
            let tw = self.text_w(s, z, sz);
            let (cw, ch) = ((cv.w as f32 / z) as i32, (cv.h as f32 / z) as i32);
            if x + tw > cw - 6 || y + h > ch {
                eprintln!("overflow: {s:?} x {x}..{} y {y}..{} lienzo {cw}×{ch}", x + tw, y + h);
            }
        }
        if let Some(f) = self.font.as_mut() {
            let px = sz * z;
            f.draw(cv, s, x as f32 * z, y as f32 * z + (h as f32 * z - px * 1.2) / 2.0, px, c);
        }
    }

    /// Recorta por la derecha con «…» (nombres: lo significativo va al principio).
    pub(super) fn ellipsize_right(&mut self, s: &str, max_w: f32, z: f32) -> String {
        match self.font.as_mut() {
            Some(f) => f.ellipsize(s, 12.0 * z, max_w * z),
            None => s.into(),
        }
    }

    pub(super) fn ellipsize_left(&mut self, s: &str, max_w: f32, z: f32) -> String {

        let Some(f) = self.font.as_mut() else { return s.into() };
        let px = 12.0 * z;
        if f.width(s, px) <= max_w * z {
            return s.into();
        }
        let chars: Vec<char> = s.chars().collect();
        for k in 0..chars.len() {
            let t: String = std::iter::once('…').chain(chars[k..].iter().copied()).collect();
            if f.width(&t, px) <= max_w * z {
                return t;
            }
        }
        "…".into()
    }

    pub(super) fn wrap(&mut self, cv: &mut Canvas, s: &str, x: i32, y: i32, w: i32, z: f32, c: Color) {
        let lines = self.wrap_lines(s, w, 12.5);
        let lh = 12.5 * 1.45;
        let bottom = y as f32 + lines.len() as f32 * lh;
        if bottom > cv.h as f32 / z && std::env::var_os("KINAMP_DEBUG_OVERFLOW").is_some() {
            eprintln!("overflow: texto de {} líneas termina en y {bottom:.0} > {}", lines.len(), cv.h as f32 / z);
        }
        let Some(f) = self.font.as_mut() else { return };
        for (k, l) in lines.iter().enumerate() {
            f.draw(cv, l, x as f32 * z, (y as f32 + k as f32 * lh) * z, 12.5 * z, c);
        }
    }

    pub(super) fn check_box(&mut self, cv: &mut Canvas, x: i32, y: i32, on: bool, z: f32) {
        let p = pal();
        let r = Rect::new(x, y, 16, 16).scale(z);
        let acc = if self.prefs.off { lerp_color(p.bg, p.acc, 0.35) } else { p.acc };
        cv.round_rect(r, 3.0 * z, if on { acc } else { p.box_c }, if on { lerp_color(acc, p.bg, 0.25) } else { p.box_c });
        if on {
            let (x0, y0) = (r.x as f32, r.y as f32);
            for o in 0..((1.6 * z).round().max(1.0) as i32) {
                let o = o as f32;
                cv.line(x0 + 3.5 * z, y0 + 8.0 * z + o, x0 + 6.8 * z, y0 + 11.5 * z + o, p.bg);
                cv.line(x0 + 6.8 * z, y0 + 11.5 * z + o, x0 + 12.5 * z, y0 + 4.5 * z + o, p.bg);
            }
        }
    }

    pub(super) fn checkbox(&mut self, cv: &mut Canvas, x: i32, y: i32, text: &str, on: bool, z: f32, h: Hit) {
        self.check_box(cv, x, y + (ROW_H - 16) / 2, on, z);
        self.label(cv, text, x + 26, y, ROW_H, z, pal().fg);
        let w = 26 + self.text_w(text, z, FONT) + 8;
        self.push_hit(Kind::Prefs, Rect::new(x - 4, y, w, ROW_H), h);
    }

    pub(super) fn radio(&mut self, cv: &mut Canvas, x: i32, y: i32, on: bool, enabled: bool, z: f32) {
        let p = pal();
        let r = Rect::new(x, y + (ROW_H - 16) / 2, 16, 16).scale(z);
        let ring = if enabled { p.dim } else { lerp_color(p.bg, p.dim, 0.4) };
        cv.round_rect(r, 8.0 * z, ring, ring);
        cv.round_rect(r.shrink((1.5 * z) as i32), 6.5 * z, p.panel, p.panel);
        if on {
            cv.round_rect(r.shrink((4.0 * z) as i32), 4.0 * z, p.acc, p.acc);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn button(&mut self, cv: &mut Canvas, k: Kind, r: Rect, text: &str, z: f32, enabled: bool, h: Hit) {
        let p = pal();
        let hov = enabled && self.win(k).map(|w| w.cursor).is_some_and(|(x, y)| r.contains(x as i32, y as i32));
        let c = if hov { lerp_color(p.box_c, p.acc, 0.25) } else { p.box_c };
        cv.round_rect(r.scale(z), 4.0 * z, lerp_color(c, 0xFFFFFFFF, 0.04), c);
        let tw = self.text_w(text, z, 13.0);
        if tw > r.w - 8 && std::env::var_os("KINAMP_DEBUG_OVERFLOW").is_some() {
            eprintln!("overflow: botón {text:?} texto {tw} > caja {}", r.w - 8);
        }
        let col = if enabled { p.fg } else { with_alpha(p.dim, 140) };
        self.label_sz(cv, text, r.x + (r.w - tw) / 2, r.y, r.h, z, col, 13.0);
        if enabled {
            self.push_hit(k, r, h);
        }
    }

    /// Desplegable: la opción actual y, al pulsar, la lista completa. `step(d)` es la acción de
    /// la opción que está `d` puestos más allá de la actual.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn select(&mut self, cv: &mut Canvas, k: Kind, x: i32, y: i32, w: i32, opts: Vec<String>, cur: usize, z: f32, step: impl Fn(i32) -> Hit) {
        let p = pal();
        let r = Rect::new(x, y, w, 26);
        let hov = !self.prefs.off && self.win(k).map(|w| w.cursor).is_some_and(|(x, y)| r.contains(x as i32, y as i32));
        let c = if hov { lerp_color(p.box_c, p.acc, 0.25) } else { p.box_c };
        cv.round_rect(r.scale(z), 3.0 * z, c, c);
        let t = opts.get(cur).cloned().unwrap_or_default();
        let t = self.ellipsize_right(&t, (w - 38) as f32, z);
        self.label_sz(cv, &t, x + 10, y, 26, z, p.fg, 13.0);
        // Punta de flecha hacia abajo.
        let col = if self.prefs.off { lerp_color(p.bg, p.acc, 0.35) } else { p.acc };
        let (ax, ay) = ((x + w - 20) as f32 * z, (y + 11) as f32 * z);
        for o in 0..((1.6 * z).round().max(1.0) as i32) {
            let o = o as f32;
            cv.line(ax, ay + o, ax + 4.5 * z, ay + 4.5 * z + o, col);
            cv.line(ax + 4.5 * z, ay + 4.5 * z + o, ax + 9.0 * z, ay + o, col);
        }
        let hits = opts.into_iter().enumerate().map(|(i, t)| (t, step(i as i32 - cur as i32))).collect();
        self.push_hit(k, r, Hit::Select(hits, cur));
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn stepper(&mut self, cv: &mut Canvas, k: Kind, x: i32, y: i32, w: i32, value: &str, z: f32, prev: Hit, next: Hit) {
        let p = pal();
        let field = Rect::new(x, y, w, 26);
        cv.round_rect(field.scale(z), 3.0 * z, p.box_c, p.box_c);
        let tw = self.text_w(value, z, 13.0);
        if tw > w - 60 && std::env::var_os("KINAMP_DEBUG_OVERFLOW").is_some() {
            eprintln!("overflow: selector {value:?} texto {tw} > caja {} (se recorta con …)", w - 60);
        }
        let shown = if tw > w - 60 { self.ellipsize_left(value, (w - 60) as f32, z) } else { value.to_string() };
        let tw = self.text_w(&shown, z, 13.0);
        self.label_sz(cv, &shown, x + (w - tw) / 2, y, 26, z, p.fg, 13.0);
        let (l, r) = (Rect::new(x, y, 26, 26), Rect::new(x + w - 26, y, 26, 26));
        for (rr, g) in [(l, "‹"), (r, "›")] {
            let gw = self.text_w(g, z, 18.0);
            self.label_sz(cv, g, rr.x + (26 - gw) / 2, rr.y - 2, 26, z, p.acc, 18.0);
        }
        self.push_hit(k, l, prev);
        self.push_hit(k, r, next);
    }
}

/// Decimales que muestra un paso real (0,05 → 2; 0,5 → 1; 1 → 0).
pub(super) fn step_decimals(step: f64) -> usize {
    let mut d = 0;
    let mut s = step.abs();
    while d < 6 && (s - s.round()).abs() > 1e-9 {
        s *= 10.0;
        d += 1;
    }
    d
}

/// Siguiente valor de un ajuste real: múltiplo de `step` más cercano ± 1 paso, acotado
/// (sin acumular errores de coma flotante: se redondea al paso).
pub(super) fn float_step(cur: &str, min: f64, max: f64, step: f64, dir: f64) -> String {
    let c: f64 = cur.parse().unwrap_or(min);
    let n = ((c - min) / step).round() + dir;
    let v = (min + n * step).clamp(min, max);
    format!("{v:.*}", step_decimals(step))
}

#[cfg(test)]
mod float_tests {
    use super::*;

    #[test]
    fn float_steps() {
        assert_eq!(float_step("0.15", 0.0, 1.0, 0.05, 1.0), "0.20");
        assert_eq!(float_step("1.0", 0.0, 1.0, 0.05, 1.0), "1.00");
        assert_eq!(float_step("-24", -60.0, 0.0, 0.5, -1.0), "-24.5");
        assert_eq!(float_step("x", 1.0, 20.0, 0.1, 1.0), "1.1");
        assert_eq!(float_step("700", 300.0, 2000.0, 10.0, 1.0), "710");
        assert_eq!(step_decimals(0.25), 2);
    }
}
