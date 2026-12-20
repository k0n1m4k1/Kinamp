//! Interfaz nativa: ventanas sin marco (principal, EQ, playlist) acoplables, más
//! menús emergentes y el editor paramétrico del EQ. Dibujo en CPU (softbuffer) con
//! las hojas del skin pre-escaladas a la escala `z` (px físicos por unidad de skin).
//!
//! Planificación: 0 fps en reposo, 30 fps reproduciendo, 60 fps con animaciones.

mod about;
mod autoinfo;
mod band_ed;
mod eq_win;
mod fxpage;
mod genwin;
mod info_card;
mod info_win;
mod library;
mod look;
mod online;
#[cfg(test)]
mod shots;
mod tuner;
mod radio;
mod tags;
pub(crate) use tags::FIELDS as TAG_FIELDS;
mod text;
mod tint;
mod toast;
mod main_win;
mod menu;
mod pl_win;
mod prefs;
mod scroll;
mod shade;
mod vis_win;
mod album_tag;
mod autoeq_ui;
mod identify;
#[cfg(windows)]
mod tray;
mod media;
#[cfg(windows)]
mod taskbar;
pub mod skinrt;
pub mod state;

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use kinamp_dsp::EqParams;
use kinamp_engine::Command;
use kinamp_skin::Skin;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use crate::config::{Config, DiskFmt, config_dir};
use crate::gfx::{Canvas, Font, Rect};
use crate::playlist::Repeat;
use menu::MenuItem;
use skinrt::SkinRt;
use state::State;
use crate::i18n::tr;
use crate::trf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Main = 0,
    Eq = 1,
    Pl = 2,
    Menu = 3,
    Band = 4,
    Prefs = 5,
    PlugDlg = 6,
    /// RadioCast: radio por Internet (directorio y favoritos), Spotify y FM.
    Radio = 7,
    /// Editor de etiquetas.
    TagEd = 8,
    /// «Acerca de Kinamp».
    About = 9,
    /// Aviso de cambio de pista (esquina del área de trabajo).
    Toast = 10,
    /// Visualización acoplada (plugin `vis_*`, Ctrl+Shift+K).
    Vis = 11,
    /// «Info»: portada y etiquetas de lo que suena (acoplable, botón «I»).
    Info = 12,
    /// Submenú en cascada del menú emergente (`menu.rs`).
    SubMenu = 13,
}

const KINDS: usize = 14;

/// Ventanas de diálogo (escala del sistema, regiones `Hit`, Esc cierra).
fn is_dialog(k: Kind) -> bool {
    matches!(k, Kind::Prefs | Kind::PlugDlg | Kind::Radio | Kind::TagEd | Kind::About)
}

/// Controles de todas las ventanas (resultado del hit-test).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Ctl {
    None,
    Move,
    // principal
    Options,
    Minimize,
    Shade,
    Close,
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Shuffle,
    Repeat,
    EqBtn,
    PlBtn,
    About,
    Volume,
    Balance,
    Position,
    Vis,
    Time,
    Clutter(u8),
    // modo compacto
    ShadePos,
    ShadeVol,
    ShadeBal,
    // EQ
    EqOn,
    EqAuto,
    EqPresets,
    EqClose,
    EqSlider(u8),
    /// Rótulos +12 / 0 / −12 de la escala: todas las bandas a ese valor (como Winamp).
    EqScale(i8),
    EqGraph,
    // playlist
    PlClose,
    PlShade,
    PlRow,
    PlScroll,
    /// Flechas de scroll bajo la barra (true = arriba): una fila por clic.
    PlArrow(bool),
    PlResize,
    PlMenu(u8),
    PlMenuItem(u8, u8),
    PlMini(u8),
    // menú emergente
    MenuItem(u16),
    // editor de bandas
    Band(u8),
    // preferencias / diálogos (índice en la lista de regiones)
    Ui(u16),
    /// Barra de desplazamiento de Preferencias o del diálogo de plugin (`scroll.rs`).
    VScroll,
    // visualización
    VisClose,
    VisResize,
    VisArea,
    // RadioCast: esquina de redimensionado
    RadioResize,
    /// RadioCast: barra de desplazamiento (0 = lista, 1 = carpetas de la izquierda).
    RadioScroll(u8),
    BandResize,
    TagResize,
    PrefsResize,
    // ventana «Info»
    InfoClose,
    InfoResize,
    InfoBtn(info_card::InfoBtn),
}

/// Acciones (botones, teclado y menús pasan por aquí).
#[derive(Clone, Debug)]
pub enum Action {
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    /// «Abrir» (reproductor): reemplaza la playlist y reproduce.
    OpenFiles,
    OpenDir,
    /// «Añadir» (menús de la playlist): encola al final.
    AddFiles,
    AddDir,
    /// Añadir a la lista la URL del portapapeles.
    AddUrl,
    /// Reproducir la URL del portapapeles (Ctrl+L, como «Open location» de Winamp).
    OpenUrl,
    /// Ventana de radio por Internet (Alt+R).
    Radio,
    /// Menú contextual de RadioCast (emisoras y carpetas de favoritos).
    RadioAct(radio::RAct),
    /// Editor de etiquetas de la pista seleccionada (Alt+3, como en Winamp).
    Tags,
    About,
    Shuffle,
    Repeat,
    ToggleEq,
    TogglePl,
    Minimize,
    AlwaysOnTop,
    /// Volver de la bandeja.
    Restore,
    Quit,
    /// X de la ventana principal / Alt+F4: a la bandeja si está activado, si no sale.
    Close,
    /// Oculta las ventanas y deja el icono de la bandeja.
    HideToTray,
    OptionsMenu,
    SeekRel(f64),
    VolRel(f64),
    TimeMode,
    EqOn,
    EqAuto,
    EqPreset(usize),
    EqUserPreset(usize),
    EqSavePreset,
    EqDeleteUserPresets,
    BandEditor(usize),
    PlRemoveSel,
    PlRemoveAll,
    PlCrop,
    /// Copia al portapapeles la URL/ruta de las seleccionadas (una por línea).
    PlCopy,
    PlSelAll,
    PlSelNone,
    PlSelInv,
    PlSortTitle,
    PlSortPath,
    PlReverse,
    PlRandomize,
    PlNew,
    PlSave,
    PlLoad,
    PlFileInfo,
    PlSortMenu,
    PlMiscMenu,
    Output(String, Option<String>),
    Record,
    DiskFormat(DiskFmt),
    OpenRecDir,
    Skin(String),
    OpenSkinDir,
    Smooth,
    /// Tinte del skin: (tono °, saturación %, brillo %).
    Tint(i32, i32, i32),
    Zoom(f32),
    SoundFont,
    VisMode,
    Prefs(u8),
    /// Mostrar/ocultar la ventana de visualización (Ctrl+Shift+K, como en Winamp).
    ToggleVis,
    /// Menú contextual de la visualización.
    Vis(vis_win::VisAct),
    /// «¿Qué suena?»: identificar lo que suena (plugin misceláneo `misc_audd`; Ctrl+Shift+I).
    Identify,
    /// Abrir el historial `identificadas.txt`.
    IdentifyHistory,
    /// Mostrar/ocultar la ventana «Info» (botón «I» de la principal).
    ToggleInfo,
    /// Opción elegida en un desplegable de esta ventana (`None`: la que ya estaba).
    Pick(Kind, Option<prefs::Hit>),
    /// Ventana «Info» con la pista seleccionada de la lista, aunque no suene.
    InfoTrack,
    /// «Info» vuelve a lo que suena.
    InfoNow,
    /// Editor de etiquetas de la pista que muestra «Info».
    InfoTags,
    /// «Info»: completar los datos con MusicBrainz, elegir una letra de LRCLIB, vista compacta o
    /// ampliada y fondo con el color de la portada.
    InfoComplete,
    /// Buscar la pista en Spotify (0) o SoundCloud (1), usar el enlace copiado, elegir resultado.
    InfoFind(u8),
    InfoLink,
    InfoPick(usize),
    InfoLyric(usize),
    InfoBig,
    InfoTint,
}

pub enum UserEv {
    Wake,
    /// Lote de rutas de «Abrir con» / línea de órdenes (vacío = traer al frente).
    Open(Vec<PathBuf>),
    #[cfg(windows)]
    Tray(tray::TrayEv),
    /// Botón de los controles multimedia del sistema (SMTC, MPRIS, Now Playing).
    Media(souvlaki::MediaControlEvent),
    /// Botón de la miniatura de la barra de tareas (`taskbar::PREV`…).
    #[cfg(windows)]
    Thumb(u32),
}

pub struct Win {
    pub kind: Kind,
    pub window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    pub cv: Canvas,
    /// Posición exterior en px físicos (la que hemos pedido / la última notificada).
    pub pos: (i32, i32),
    /// Tamaño en unidades de skin.
    pub lw: i32,
    pub lh: i32,
    /// Píxeles físicos por unidad: z en las ventanas del skin; factor DPI del sistema
    /// en el menú (siempre a tamaño 1× legible, independiente del zoom del skin).
    pub zs: f32,
    /// Cursor en unidades de skin (coordenadas locales).
    pub cursor: (f32, f32),
    pub focused: bool,
    pub dirty: bool,
    /// Redibujado parcial pendiente (px del lienzo); solo cuenta si `!dirty`.
    pub damage: Vec<Rect>,
    pub shown: bool,
}

impl Win {
    pub fn phys(&self) -> (i32, i32) {
        ((self.lw as f32 * self.zs).round() as i32, (self.lh as f32 * self.zs).round() as i32)
    }
}

struct Press {
    kind: Kind,
    ctl: Ctl,
    x0: f32,
    y0: f32,
    v0: f64,
    v1: f64,
    moved: bool,
}

/// Arrastre de ventana(s): miembros del grupo con su posición inicial.
struct MoveDrag {
    group: Vec<(Kind, (i32, i32))>,
    /// Cursor en pantalla al empezar (px físicos).
    start: (f64, f64),
}

pub struct App {
    pub st: State,
    pub wins: [Option<Win>; KINDS],
    pub rt: SkinRt,
    pub font: Option<Font>,
    pub z: f32,
    pub skins: Vec<kinamp_skin::SkinEntry>,
    press: Option<Press>,
    /// (x0, y0, v0, v1) de la última pulsación ya soltada (para `on_release`).
    pub press_vals_last: (f32, f32, f64, f64),
    mv: Option<MoveDrag>,
    last_click: Option<(Kind, Ctl, Instant)>,
    pub mods: ModifiersState,
    last_tick: Instant,
    started: Instant,
    first_present: Option<Duration>,
    /// Fase del parpadeo del tiempo en pausa (0/1): se redibuja solo al cambiar.
    blink_phase: u8,
    shot: Option<PathBuf>,
    /// Intensidad (0–1) del sprite "pulsado" por control: fundido al soltar.
    pub fades: HashMap<(Kind, Ctl), f32>,
    /// Menú de sprites de la playlist abierto: (menú, armado).
    pub pl_menu: Option<(u8, bool)>,
    /// Niveles del menú en cascada: 0 = menú, 1 = submenú (`menu.rs`).
    pub menus: [menu::MenuLevel; 2],
    pub menu_pending: bool,
    /// Fila del menú cuyo submenú está abierto (o por crear: `sub_pending`).
    pub sub_owner: Option<usize>,
    pub sub_pending: bool,
    /// Apertura/cambio (fila con submenú) o cierre (otra fila) del submenú programado por el
    /// puntero, y su plazo.
    pub sub_timer: Option<(Option<usize>, Instant)>,
    /// Plazo para comprobar si el foco salió del menú (`menu_timer`).
    pub menu_blur: Option<Instant>,
    pub band_pending: bool,
    pub prefs_pending: bool,
    pub dlg_pending: bool,
    pub prefs: prefs::PrefsUi,
    pub prefs_click: Option<(bool, usize, Instant)>,
    pub radio: radio::RadioUi,
    pub radio_pending: bool,
    pub lib: library::LibUi,
    /// Iconos ya dibujados (dibujo, lado en px, color).
    icos: HashMap<(look::Ico, u32, crate::gfx::Color), std::sync::Arc<kinamp_skin::Img>>,
    /// Ficha lateral de RadioCast: su estado, su sitio, la ventana de la ficha en curso (Info o
    /// RadioCast) y si el menú abierto es suyo.
    side: info_win::InfoUi,
    side_rect: Rect,
    ik: Kind,
    menu_side: bool,
    pub tags: tags::TagUi,
    pub tags_pending: bool,
    pub about_pending: bool,
    pub about_logo: Option<kinamp_skin::Img>,
    /// Skin cargado sin teñir (ruta, skin): cambiar el tinte no relee el fichero.
    skin_raw: Option<(String, Skin)>,
    /// Color de referencia del skin para el selector de tinte.
    pub tint_ref: u32,
    /// Última aplicación del tinte mientras se arrastra, y si queda una pendiente.
    pub tint_live: Option<Instant>,
    pub tint_dirty: bool,
    pub toast: toast::ToastUi,
    pub vis: vis_win::VisUi,
    pub vis_pending: bool,
    pub info: info_win::InfoUi,
    pub info_pending: bool,
    /// «¿Qué suena?» en curso.
    autoeq: autoeq_ui::AutoEqUi,
    /// Letra de la barra O-A-I-D-V bajo el puntero.
    clutter_hover: Option<u8>,
    /// Ventanas con el puntero de cambiar el tamaño puesto.
    grip_cursor: HashSet<Kind>,
    /// RadioCast se abre sola (arranque, vuelta de la bandeja): no se queda con el foco.
    radio_quiet: bool,
    identify: Option<identify::Pending>,
    auto: autoinfo::AutoInfo,
    /// Última canción identificada, para la ventana «Info».
    identified: Option<identify::Heard>,
    /// Campo de texto con foco: (ventana, índice).
    pub focus: Option<(Kind, u8)>,
    gen_src: Option<genwin::GenSrc>,
    gen_cache: Option<genwin::GenCache>,
    /// Última pulsación en coordenadas de pantalla (px): ancla de menús.
    pub last_screen: (i32, i32),
    pub band_sel: usize,
    /// Base (cursor, valor) del campo arrastrado en el editor de bandas.
    pub band_drag: Option<(u8, f32, f64)>,
    /// Arrastre de nodo en la gráfica: (banda, x0, y0, frecuencia0, ganancia0).
    pub node_drag: Option<(usize, f32, f32, f64, f64)>,
    /// Espectro del editor paramétrico (dBFS por banda) y fs/2 de la fuente.
    pub spec: Vec<f32>,
    pub spec_hi: f32,
    /// Picos sostenidos del espectro del editor paramétrico: (nivel dB, segundos de espera).
    pub spec_peak: Vec<(f32, f32)>,
    quitting: bool,
    /// Próximo tick de animación/estado y si el último tenía animaciones activas.
    next_tick: Instant,
    anim: bool,
    /// Depuración (KINAMP_TIMING): eventos por tipo y redibujados por ventana.
    stats: Option<HashMap<String, u64>>,
    #[cfg(windows)]
    tray: Option<tray::Tray>,
    proxy: EventLoopProxy<UserEv>,
    media: media::MediaUi,
    /// Letras sincronizadas (búsqueda en segundo plano y caché).
    pub lyrics: crate::lyrics::LyricsService,
    #[cfg(windows)]
    taskbar: taskbar::Taskbar,
}

pub fn run(files: Vec<PathBuf>) -> Result<(), String> {
    let t0 = Instant::now();
    let mut b = EventLoop::<UserEv>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        // Wayland no permite posicionar ventanas: el acoplamiento requiere X11 (XWayland).
        use winit::platform::x11::EventLoopBuilderExtX11;
        b.with_x11();
    }
    let el = b.build().map_err(|e| e.to_string())?;
    let proxy = el.create_proxy();
    // Instancia única: si ya hay una, se le entregan las rutas y se sale.
    // Primer arranque (sin config.toml) y sin ficheros que abrir: suena el intro, como la demo
    // de Winamp. Nunca en capturas/pruebas automáticas (KINAMP_SCREENSHOT, KINAMP_NO_INTRO).
    let intro = (!Config::path().exists() && files.is_empty() && std::env::var_os("KINAMP_SCREENSHOT").is_none() && std::env::var_os("KINAMP_NO_INTRO").is_none())
        .then(intro_path)
        .flatten();
    let primary = match crate::instance::acquire(&crate::config::config_dir(), &files) {
        crate::instance::Role::Forwarded => return Ok(()),
        crate::instance::Role::Primary(p) => p,
    };
    match primary {
        Some(p) => {
            if !files.is_empty() {
                p.push_own(files);
            }
            let px = proxy.clone();
            p.run_batcher(move |b| {
                let _ = px.send_event(UserEv::Open(b));
            });
        }
        None if !files.is_empty() => {
            let _ = proxy.send_event(UserEv::Open(files));
        }
        None => {}
    }
    let files: Vec<PathBuf> = Vec::new();
    crate::diag::install_panic_hook();
    let (mut cfg, cfg_err) = Config::load();
    if crate::i18n::init(&mut cfg.language) && cfg_err.is_none() {
        let _ = cfg.save();
    }
    let log_err = if cfg.debug_log { crate::diag::set_enabled(true).err() } else { None };
    let p2 = proxy.clone();
    let wake = move || {
        let _ = p2.send_event(UserEv::Wake);
    };
    let mut st = State::new(cfg, files, wake);
    if let Some(e) = log_err {
        st.errors.push(format!("log de depuración: {e}"));
    }
    if let Some(e) = cfg_err {
        st.errors.push(e);
    }
    let mut app = new_app(st, proxy.clone(), t0);
    if let Some(p) = intro {
        let _ = proxy.send_event(UserEv::Open(vec![p]));
    }
    el.run_app(&mut app).map_err(|e| e.to_string())
}

fn new_app(st: State, proxy: EventLoopProxy<UserEv>, t0: Instant) -> App {
    App {
        st,
        wins: Default::default(),

        rt: SkinRt::build(None, 1.0, false, None),
        font: None,
        z: 1.0,
        skins: Vec::new(),
        press: None,
        press_vals_last: (0.0, 0.0, 0.0, 0.0),
        mv: None,
        last_click: None,
        mods: ModifiersState::empty(),
        last_tick: Instant::now(),
        started: t0,
        first_present: None,
        blink_phase: 0,
        shot: std::env::var_os("KINAMP_SCREENSHOT").map(PathBuf::from),
        fades: HashMap::new(),
        pl_menu: None,
        menus: Default::default(),
        menu_pending: false,
        sub_owner: None,
        sub_pending: false,
        sub_timer: None,
        menu_blur: None,
        band_pending: false,
        prefs_pending: false,
        dlg_pending: false,
        prefs: prefs::PrefsUi::default(),
        prefs_click: None,
        radio: radio::RadioUi::default(),
        radio_pending: false,
        lib: library::LibUi::default(),
        icos: HashMap::new(),
        side: info_win::InfoUi::default(),
        side_rect: Rect::new(0, 0, 0, 0),
        ik: Kind::Info,
        menu_side: false,
        tags: tags::TagUi::default(),
        tags_pending: false,
        about_pending: false,
        about_logo: None,
        skin_raw: None,
        tint_ref: tint::ref_color(None),
        tint_live: None,
        tint_dirty: false,
        toast: toast::ToastUi::default(),
        vis: vis_win::VisUi::default(),
        vis_pending: false,
        info: info_win::InfoUi::default(),
        info_pending: false,
        autoeq: Default::default(),
        clutter_hover: None,
        grip_cursor: HashSet::new(),
        radio_quiet: false,
        identify: None,
        auto: Default::default(),
        identified: None,
        focus: None,
        gen_src: None,
        gen_cache: None,
        last_screen: (100, 100),
        band_sel: 0,
        band_drag: None,
        node_drag: None,
        spec: Vec::new(),
        spec_hi: 22050.0,
        spec_peak: Vec::new(),
        quitting: false,
        next_tick: Instant::now(),
        anim: false,
        stats: std::env::var_os("KINAMP_TIMING").map(|_| HashMap::new()),
        #[cfg(windows)]
        tray: tray::Tray::new(proxy.clone()),
        proxy: proxy.clone(),
        media: Default::default(),
        lyrics: crate::lyrics::LyricsService::new(&crate::config::config_dir()),
        #[cfg(windows)]
        taskbar: Default::default(),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

impl App {
    // ------------------------------------------------------------ ventanas

    pub fn win(&self, k: Kind) -> Option<&Win> {
        self.wins[k as usize].as_ref()
    }
    pub fn win_mut(&mut self, k: Kind) -> Option<&mut Win> {
        self.wins[k as usize].as_mut()
    }
    pub fn mark(&mut self, k: Kind) {
        if let Some(w) = self.win_mut(k) {
            w.dirty = true;
        }
    }
    /// Marca solo `r` (unidades lógicas de la ventana) para redibujar: animaciones que cambian
    /// una zona pequeña (analizador, marquesina, tiempo) no repintan ni copian la ventana entera.
    pub fn mark_rect(&mut self, k: Kind, r: Rect) {
        if let Some(w) = self.win_mut(k) {
            if w.dirty {
                return;
            }
            let r = r.scale(w.zs).grow(1);
            if w.damage.len() >= 12 {
                w.dirty = true;
                w.damage.clear();
            } else if !w.damage.contains(&r) {
                w.damage.push(r);
            }
        }
    }
    pub fn mark_all(&mut self) {
        for w in self.wins.iter_mut().flatten() {
            w.dirty = true;
        }
    }
    /// Principal minimizada u oculta (bandeja): las ventanas del reproductor no se ven (las
    /// «owned» se ocultan con ella). Se deja de dibujar y de analizar para ellas.
    pub fn player_hidden(&self) -> bool {
        self.win(Kind::Main).is_none_or(|w| !w.shown || w.window.is_minimized().unwrap_or(false))
    }
    pub fn any_focused(&self) -> bool {
        self.wins.iter().flatten().any(|w| w.focused)
    }

    #[cfg_attr(not(windows), allow(unused_mut))]
    fn owner_attrs(&self, mut a: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
        #[cfg(windows)]
        if let Some(m) = self.win(Kind::Main) {
            use winit::platform::windows::WindowAttributesExtWindows;
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = m.window.window_handle()
                && let RawWindowHandle::Win32(h) = h.as_raw()
            {
                // Ventana "owned": sin entrada propia en la barra de tareas; se minimiza con la principal.
                a = a.with_owner_window(h.hwnd.get());
            }
        }
        a
    }

    pub fn create_win(&mut self, el: &ActiveEventLoop, kind: Kind, lw: i32, lh: i32, pos: (i32, i32), title: &str) {
        let zs = self.scale_for(kind);
        let (pw, ph) = ((lw as f32 * zs).round() as u32, (lh as f32 * zs).round() as u32);
        let mut a = Window::default_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false)
            .with_inner_size(PhysicalSize::new(pw, ph))
            .with_position(PhysicalPosition::new(pos.0, pos.1));
        // Menú: siempre encima (también de la barra de tareas al abrirlo desde la bandeja)
        // y sin dueño si la principal está oculta/minimizada: Windows oculta las ventanas
        // «owned» de un dueño oculto.
        let main_hidden = self.win(Kind::Main).is_none_or(|w| !w.shown || w.window.is_minimized().unwrap_or(false));
        if kind == Kind::Menu {
            a = a.with_window_level(winit::window::WindowLevel::AlwaysOnTop);
        }
        // Submenú: encima y sin activarse al mostrarse (el menú conserva el foco y el teclado).
        if kind == Kind::SubMenu {
            a = a.with_window_level(winit::window::WindowLevel::AlwaysOnTop).with_active(false);
        }
        // Aviso: encima, sin activarse al mostrarse, sin dueño (una «owned» se ocultaría con
        // la principal minimizada o en la bandeja) y sin entrada en la barra de tareas.
        if kind == Kind::Toast {
            a = a.with_window_level(winit::window::WindowLevel::AlwaysOnTop).with_active(false);
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                a = a.with_skip_taskbar(true).with_class_name("KinampToast");
            }
            #[cfg(target_os = "linux")]
            {
                use winit::platform::x11::{WindowAttributesExtX11, WindowType};
                a = a.with_x11_window_type(vec![WindowType::Notification]);
            }
        }
        if kind != Kind::Main && kind != Kind::Toast && !(matches!(kind, Kind::Menu | Kind::SubMenu) && main_hidden) {
            a = self.owner_attrs(a);
        }

        if kind == Kind::Main {
            a = a.with_window_icon(crate::icon::window_icon());
        }
        let window = match el.create_window(a) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                self.st.errors.push(format!("ventana: {e}"));
                return;
            }
        };
        let ctx = softbuffer::Context::new(window.clone()).expect("softbuffer");
        let surface = softbuffer::Surface::new(&ctx, window.clone()).expect("softbuffer");
        self.wins[kind as usize] = Some(Win {
            kind,
            window,
            surface,
            cv: Canvas::new(pw as i32, ph as i32),
            pos,
            lw,
            lh,
            zs,
            cursor: (-1.0, -1.0),
            focused: false,
            dirty: true,
            damage: Vec::new(),
            shown: false,
        });
    }

    /// Crea un menú o el editor de bandas junto al cursor, dentro del monitor.
    fn spawn_popup(&mut self, el: &ActiveEventLoop, k: Kind) {
        let (lw, lh) = match k {
            Kind::Menu => self.menu_size(0, self.last_screen),
            Kind::Prefs => self.prefs_size(),
            Kind::PlugDlg => self.dlg_size(),
            Kind::Radio => self.radio_size(),
            Kind::TagEd => self.tags_size(),
            Kind::About => about::ABOUT_SIZE,
            _ => self.band_size(),
        };
        let existing = self.win(k).map(|w| w.pos);
        self.close_win(k);
        // Dentro del área de trabajo del monitor; Preferencias y el diálogo de plugin se
        // acortan si no caben (scroll.rs).
        let (lh, p) = self.popup_place(el, k, lw, lh, existing);
        let title = match k {
            Kind::Menu => tr("Kinamp menú"),
            Kind::Prefs => tr("Preferencias de Kinamp"),
            Kind::PlugDlg => tr("Configurar plugin"),
            Kind::Radio => tr("Kinamp: RadioCast y biblioteca"),
            Kind::TagEd => tr("Kinamp: etiquetas"),
            Kind::About => tr("Acerca de Kinamp"),
            _ => tr("Kinamp EQ paramétrico"),
        };
        self.create_win(el, k, lw, lh, p, title);
        self.redraw(k);
        self.set_visible(k, true);
        let f = if k == Kind::Radio && std::mem::take(&mut self.radio_quiet) { Kind::Main } else { k };
        if let Some(w) = self.win(f) {
            w.window.focus_window();
        }
    }

    /// Escala de una ventana: el menú usa el factor DPI del sistema (1× legible).
    pub fn scale_for(&self, k: Kind) -> f32 {
        if matches!(k, Kind::Menu | Kind::SubMenu | Kind::Band | Kind::Toast) || is_dialog(k) { self.menu_scale() } else { self.z }
    }

    pub fn menu_scale(&self) -> f32 {
        self.win(Kind::Main).map(|w| w.window.scale_factor() as f32).unwrap_or(1.0).max(1.0)
    }

    pub fn close_win(&mut self, k: Kind) {
        self.wins[k as usize] = None;
        self.grip_cursor.remove(&k);
        if k == Kind::Radio {
            self.lib_drop();
        }
        // Cerrar el menú cierra también su submenú.
        if k == Kind::Menu {
            self.wins[Kind::SubMenu as usize] = None;
            self.menu_blur = None;
        }
        if matches!(k, Kind::Menu | Kind::SubMenu) {
            self.reset_sub();
        }
    }

    /// Cierre pedido por el usuario (×, Escape, sistema). Al ir a la bandeja se usa `close_win`,
    /// que no olvida que RadioCast estaba abierta.
    pub(super) fn user_close(&mut self, k: Kind) {
        if k == Kind::Radio {
            self.save_positions();
            self.st.cfg.radio_show = false;
            self.st.dirty_cfg = true;
            self.mark(Kind::Prefs);
        }
        self.close_win(k);
    }

    fn kind_of(&self, id: WindowId) -> Option<Kind> {
        self.wins.iter().flatten().find(|w| w.window.id() == id).map(|w| w.kind)
    }

    /// Nivel de ventana de principal, EQ y playlist según `always_on_top`.
    fn apply_window_level(&self) {
        let lvl = if self.st.cfg.always_on_top { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal };
        for k in [Kind::Main, Kind::Eq, Kind::Pl, Kind::Vis, Kind::Info] {
            if let Some(w) = self.win(k) {
                w.window.set_window_level(lvl);
            }
        }
    }

    pub fn set_visible(&mut self, k: Kind, v: bool) {
        // Capturas (KINAMP_SCREENSHOT): las ventanas se dibujan sin llegar a verse ni tomar el foco.
        let shot = self.shot.is_some();
        if let Some(w) = self.win_mut(k) {
            w.window.set_visible(v && !shot);
            w.shown = v;
            w.dirty = true;
        }
    }

    pub fn resize_win(&mut self, k: Kind, lw: i32, lh: i32) {
        if let Some(w) = self.win_mut(k) {
            if (w.lw, w.lh) == (lw, lh) {
                return;
            }
            w.lw = lw;
            w.lh = lh;
            let (pw, ph) = w.phys();
            let _ = w.window.request_inner_size(PhysicalSize::new(pw as u32, ph as u32));
            w.cv.resize(pw, ph);
            w.dirty = true;
        }
    }

    /// Zoom del skin. «Automático» (`cfg.zoom == 0`): 2 × escala del sistema, 2× como mínimo
    /// (petición del usuario, 14-12-2026; del 05-12 al 14-12 fue 3× mínimo): 100 % → 2×,
    /// 200 % → 4×. Un paso menos mientras principal + EQ + playlist apiladas (3 × 116
    /// unidades) no quepan en el 90 % del alto del monitor.
    fn compute_z(&self, sf: f64, mon_h: Option<u32>) -> f32 {
        if self.st.cfg.zoom > 0.0 {
            return self.st.cfg.zoom;
        }
        let mut z = (2.0 * sf).round().max(2.0);
        if let Some(h) = mon_h {
            while z > 1.0 && 3.0 * 116.0 * z > 0.9 * f64::from(h) {
                z -= 1.0;
            }
        }
        z as f32
    }

    /// Carga el skin configurado y pre-escala sus hojas a `z`.
    fn load_skin(&mut self) {
        let t = Instant::now();
        self.skins = kinamp_skin::discover(&kinamp_skin::skin_dirs(&config_dir()));
        let skin = if self.st.cfg.skin.is_empty() {
            None
        } else {
            let cached = self.skin_raw.as_ref().filter(|(p, _)| *p == self.st.cfg.skin).map(|(_, s)| Ok(s.clone()));
            match cached.unwrap_or_else(|| Skin::load(std::path::Path::new(&self.st.cfg.skin))) {
                Ok(mut s) => {
                    if self.skin_raw.as_ref().is_none_or(|(p, _)| *p != self.st.cfg.skin) {
                        self.tint_ref = tint::ref_color(Some(&s));
                        self.skin_raw = Some((self.st.cfg.skin.clone(), s.clone()));
                    }
                    let c = &self.st.cfg;
                    s.tint(tint::tint_of(c.tint_hue, c.tint_sat, c.tint_light));
                    Some(s)
                }
                Err(e) => {
                    self.st.msg(tr("SKIN NO VÁLIDO"));
                    self.st.errors.push(format!("skin {}: {e}", self.st.cfg.skin));
                    None
                }
            }
        };
        let pl_font = skin.as_ref().and_then(|s| s.pledit.as_ref()).map(|p| p.font.clone()).unwrap_or_default();
        if self.font.is_none() {
            self.font = Font::system(&pl_font);
        }
        self.rt = SkinRt::build(skin.as_ref(), self.z, self.st.cfg.smooth, self.font.as_mut());
        self.set_gen_source(skin.as_ref());
        if std::env::var_os("KINAMP_TIMING").is_some() {
            eprintln!("skin '{}' a z={}: {:.1} ms", self.rt.name, self.z, ms(t.elapsed()));
        }
        for w in &self.rt.warnings {
            self.st.errors.push(w.clone());
        }
    }

    /// Cambio de escala o de skin: reconstruye sprites y re-dimensiona ventanas.
    fn rescale_all(&mut self) {
        let old = self.z;
        let sf = self.win(Kind::Main).map(|w| w.window.scale_factor()).unwrap_or(1.0);
        let mon_h = self.win(Kind::Main).and_then(|w| w.window.current_monitor()).map(|m| m.size().height);
        self.z = self.compute_z(sf, mon_h);
        self.load_skin();
        let k = self.z / old;
        let z = self.z;
        let main_pos = self.win(Kind::Main).map(|w| w.pos).unwrap_or((0, 0));
        for w in self.wins.iter_mut().flatten() {
            if matches!(w.kind, Kind::Menu | Kind::SubMenu | Kind::Band | Kind::Toast) || is_dialog(w.kind) {
                continue;
            }
            // Posición relativa a la principal escalada con el zoom (el grupo se mantiene unido).
            if w.kind != Kind::Main {
                let nx = main_pos.0 + ((w.pos.0 - main_pos.0) as f32 * k).round() as i32;
                let ny = main_pos.1 + ((w.pos.1 - main_pos.1) as f32 * k).round() as i32;
                w.pos = (nx, ny);
                w.window.set_outer_position(PhysicalPosition::new(nx, ny));
            }
            w.zs = z;
            let (pw, ph) = w.phys();
            let _ = w.window.request_inner_size(PhysicalSize::new(pw as u32, ph as u32));
            w.cv.resize(pw, ph);
            w.dirty = true;
        }
        self.close_win(Kind::Menu);
        self.close_win(Kind::Band);
    }

    // ------------------------------------------------------------ acoplamiento

    fn rect(&self, k: Kind) -> Option<(i32, i32, i32, i32)> {
        let w = self.win(k).filter(|w| w.shown)?;
        let (pw, ph) = w.phys();
        Some((w.pos.0, w.pos.1, pw, ph))
    }

    /// Ventanas unidas a la principal (bordes en contacto ±1 px y solape en el otro eje);
    /// la de Radio también sigue a la principal, como la Media Library de Winamp.
    fn docked_group(&self) -> Vec<Kind> {
        let touch = |a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)| {
            let vo = a.1 < b.1 + b.3 && b.1 < a.1 + a.3;
            let ho = a.0 < b.0 + b.2 && b.0 < a.0 + a.2;
            (vo && ((a.0 + a.2 - b.0).abs() <= 1 || (b.0 + b.2 - a.0).abs() <= 1))
                || (ho && ((a.1 + a.3 - b.1).abs() <= 1 || (b.1 + b.3 - a.1).abs() <= 1))
        };
        let mut g = vec![Kind::Main];
        let mut i = 0;
        while i < g.len() {
            let a = self.rect(g[i]);
            for k in [Kind::Eq, Kind::Pl, Kind::Vis, Kind::Info, Kind::Radio] {
                if !g.contains(&k)
                    && let (Some(a), Some(b)) = (a, self.rect(k))
                    && touch(a, b)
                {
                    g.push(k);
                }
            }
            i += 1;
        }
        g
    }

    /// Ventanas a las que se pegan las demás, salvo las de `except`.
    fn snap_targets(&self, except: &[Kind]) -> Vec<(i32, i32, i32, i32)> {
        [Kind::Main, Kind::Eq, Kind::Pl, Kind::Vis, Kind::Info, Kind::Radio].into_iter().filter(|g| !except.contains(g)).filter_map(|g| self.rect(g)).collect()
    }

    /// Imán al cambiar el tamaño de `k` (`w`, `h`: unidades pedidas): el borde derecho y el
    /// inferior se pegan a los bordes de las ventanas cercanas y de la pantalla, y el ancho y el
    /// alto a los de las demás ventanas.
    pub(super) fn snap_size(&self, k: Kind, w: f32, h: f32, min: [i32; 2]) -> (i32, i32) {
        let free = ((w.round() as i32).max(min[0]), (h.round() as i32).max(min[1]));
        let Some(win) = self.win(k) else { return free };
        let (zs, (x, y)) = (win.zs, win.pos);
        let snap = (8.0 * self.z) as i32;
        let (pw, ph) = ((free.0 as f32 * zs).round() as i32, (free.1 as f32 * zs).round() as i32);
        let (mut cw, mut ch) = (Vec::new(), Vec::new());
        let mut edges = |t: (i32, i32, i32, i32)| {
            if y < t.1 + t.3 + snap && t.1 < y + ph + snap {
                cw.extend([t.0 - x, t.0 + t.2 - x]);
            }
            if x < t.0 + t.2 + snap && t.0 < x + pw + snap {
                ch.extend([t.1 - y, t.1 + t.3 - y]);
            }
        };
        let targets = self.snap_targets(&[k]);
        targets.iter().for_each(|t| edges(*t));
        if let Some((l, t, r, b)) = self.work_area_at((x + pw / 2, y + ph / 2)) {
            edges((l, t, r - l, b - t));
        }
        // Los bordes mandan sobre las medidas iguales, que solo se miran si no hay ninguno cerca.
        let near = |c: &[i32], now: i32, min: i32| c.iter().copied().filter(|v| (v - now).abs() <= snap && (*v as f32 / zs).round() as i32 >= min).min_by_key(|v| (v - now).abs());
        let same = |f: fn(&(i32, i32, i32, i32)) -> i32| targets.iter().map(f).collect::<Vec<_>>();
        let units = |v: Option<i32>, free: i32| v.map_or(free, |v| (v as f32 / zs).round() as i32);
        (
            units(near(&cw, pw, min[0]).or_else(|| near(&same(|t| t.2), pw, min[0])), free.0),
            units(near(&ch, ph, min[1]).or_else(|| near(&same(|t| t.3), ph, min[1])), free.1),
        )
    }

    /// Primer arranque: todas las ventanas abiertas, pegadas y alineadas, centradas en la
    /// pantalla. Columnas: principal + EQ + lista, visualización + Info y RadioCast. Si no caben
    /// baja el zoom (hasta 2×) y, si aun así no, RadioCast se queda cerrada.
    fn first_layout(&mut self, el: &ActiveEventLoop, sf: f64) -> Option<[(i32, i32); 3]> {
        const W: i32 = 275;
        const H: i32 = 464;
        const RADIO_W: i32 = 745;
        let m = el.primary_monitor()?;
        let (mp, ms) = (m.position(), m.size());
        let (mw, mh) = (ms.width as i32, ms.height as i32);
        let mg = mh * 4 / 100;
        let (l, t, r, b) = self.work_area_at((mp.x + mw / 2, mp.y + mh / 2)).unwrap_or((mp.x, mp.y + mg, mp.x + mw, mp.y + mh - mg));
        let sf = sf.max(1.0) as f32;
        let px = |u: i32, z: f32| (u as f32 * z).round() as i32;
        let radio_h = |z: f32| (px(H, z) as f32 / sf).round() as i32;
        let fits = |z: f32, radio: bool| {
            let w = 2 * px(W, z) + if radio { px(RADIO_W, sf) } else { 0 };
            w <= r - l && px(H, z) <= b - t && (!radio || radio_h(z) >= crate::config::RADIO_SIZE_MIN[1])
        };
        let auto = self.z;
        let zooms: Vec<f32> = std::iter::successors(Some(auto), |z| Some(z - 1.0)).take_while(|z| *z >= auto.min(2.0)).collect();
        let with_radio = self.plugin_on("in_http");
        let (z, radio) = [true, false]
            .into_iter()
            .filter(|radio| with_radio || !radio)
            .find_map(|radio| zooms.iter().find(|z| fits(**z, radio)).map(|z| (*z, radio)))?;
        let total = 2 * px(W, z) + if radio { px(RADIO_W, sf) } else { 0 };
        let (x, y) = (l + (r - l - total) / 2, t + (b - t - px(H, z)) / 2);
        let pos = [(x, y), (x, y + px(116, z)), (x, y + px(232, z))];
        let x2 = x + px(W, z);
        let vis = self.st.reg.active_vis().is_some();
        let c = &mut self.st.cfg;
        if z != auto {
            c.zoom = z;
        }
        c.win_pos = pos.iter().map(|p| [p.0, p.1]).collect();
        c.pl_size = [W, 232];
        let vis_h = if vis { 184 } else { 0 };
        if vis {
            (c.vis_show, c.vis_pos, c.vis_size) = (true, Some([x2, y]), [W, vis_h]);
        }
        (c.info_show, c.info_pos, c.info_size) = (true, Some([x2, y + px(vis_h, z)]), [W, H - vis_h]);
        if radio {
            (c.radio_show, c.radio_pos, c.radio_size) = (true, Some([x2 + px(W, z), y]), [RADIO_W, radio_h(z)]);
        }
        self.st.dirty_cfg = true;
        self.z = z;
        Some(pos)
    }

    fn begin_move(&mut self, k: Kind, local: (f32, f32)) {
        let group = if k == Kind::Main { self.docked_group() } else { vec![k] };
        let Some(w) = self.win(k) else { return };
        let start = (w.pos.0 as f64 + local.0 as f64 * w.zs as f64, w.pos.1 as f64 + local.1 as f64 * w.zs as f64);
        let group = group.into_iter().filter_map(|g| self.win(g).map(|w| (g, w.pos))).collect();
        self.mv = Some(MoveDrag { group, start });
    }

    /// `local` = cursor en la ventana `k` (unidades de skin). Cursor en pantalla =
    /// posición actual + local; desplazamiento = pantalla − inicio. Imán de 10 unidades
    /// a bordes de otras ventanas y del monitor.
    fn do_move(&mut self, k: Kind, local: (f32, f32)) {
        let Some(mv) = &self.mv else { return };
        let Some(w) = self.win(k) else { return };
        let z = w.zs as f64;
        let scr = (w.pos.0 as f64 + local.0 as f64 * z, w.pos.1 as f64 + local.1 as f64 * z);
        let (mut dx, mut dy) = ((scr.0 - mv.start.0).round() as i32, (scr.1 - mv.start.1).round() as i32);
        let members: Vec<Kind> = mv.group.iter().map(|g| g.0).collect();
        let snap = (10.0 * z) as i32;
        let mut targets = self.snap_targets(&members);
        if let Some(m) = w.window.current_monitor() {
            let (p, s) = (m.position(), m.size());
            targets.push((p.x, p.y, s.width as i32, s.height as i32));
        }
        if let Some((l, t, r, b)) = self.work_area_at((scr.0 as i32, scr.1 as i32)) {
            targets.push((l, t, r - l, b - t));
        }
        let (mut bx, mut by) = (snap + 1, snap + 1);
        for (g, p0) in &mv.group {
            let Some(r) = self.rect(*g) else { continue };
            let (x, y, ww, hh) = (p0.0 + dx, p0.1 + dy, r.2, r.3);
            for t in &targets {
                let near_v = y < t.1 + t.3 + snap && t.1 < y + hh + snap;
                let near_h = x < t.0 + t.2 + snap && t.0 < x + ww + snap;
                if near_v {
                    for d in [t.0 - x, t.0 + t.2 - x, t.0 - (x + ww), t.0 + t.2 - (x + ww)] {
                        if d.abs() < bx.abs() {
                            bx = d;
                        }
                    }
                }
                if near_h {
                    for d in [t.1 - y, t.1 + t.3 - y, t.1 - (y + hh), t.1 + t.3 - (y + hh)] {
                        if d.abs() < by.abs() {
                            by = d;
                        }
                    }
                }
            }
        }
        if bx.abs() <= snap {
            dx += bx;
        }
        if by.abs() <= snap {
            dy += by;
        }
        let moves: Vec<(Kind, (i32, i32))> = mv.group.iter().map(|(g, p0)| (*g, (p0.0 + dx, p0.1 + dy))).collect();
        for (g, p) in moves {
            if let Some(w) = self.win_mut(g)
                && w.pos != p
            {
                w.pos = p;
                w.window.set_outer_position(PhysicalPosition::new(p.0, p.1));
            }
        }
    }

    fn default_positions(&self, el: &ActiveEventLoop) -> [(i32, i32); 3] {
        let z = self.z;
        let h = (116.0 * z).round() as i32;
        let (x, y) = el
            .primary_monitor()
            .map(|m| {
                let (p, s) = (m.position(), m.size());
                (p.x + (s.width as i32 - (275.0 * z) as i32) / 2, p.y + (s.height as i32 - 3 * h).max(0) / 3)
            })
            .unwrap_or((100, 100));
        [(x, y), (x, y + h), (x, y + 2 * h)]
    }

    fn save_positions(&mut self) {
        let v: Vec<[i32; 2]> = [Kind::Main, Kind::Eq, Kind::Pl].iter().filter_map(|k| self.win(*k).map(|w| [w.pos.0, w.pos.1])).collect();
        if v.len() == 3 && v != self.st.cfg.win_pos {
            self.st.cfg.win_pos = v;
            self.st.dirty_cfg = true;
        }
        if let Some(w) = self.win(Kind::Vis)
            && self.st.cfg.vis_pos != Some([w.pos.0, w.pos.1])
        {
            self.st.cfg.vis_pos = Some([w.pos.0, w.pos.1]);
            self.st.dirty_cfg = true;
        }
        if let Some(w) = self.win(Kind::Info)
            && self.st.cfg.info_pos != Some([w.pos.0, w.pos.1])
        {
            self.st.cfg.info_pos = Some([w.pos.0, w.pos.1]);
            self.st.dirty_cfg = true;
        }
        if let Some(w) = self.win(Kind::Radio)
            && self.st.cfg.radio_pos != Some([w.pos.0, w.pos.1])
        {
            self.st.cfg.radio_pos = Some([w.pos.0, w.pos.1]);
            self.st.dirty_cfg = true;
        }
    }

    // ------------------------------------------------------------ dibujo

    /// Dibuja la ventana `k` en `cv` (entera, o lo que deje el recorte base).
    fn draw_kind(&mut self, k: Kind, cv: &mut Canvas) {
        match k {
            Kind::Main | Kind::Eq | Kind::Pl if self.shaded(k) => self.draw_shade(k, cv),
            Kind::Main => self.draw_main(cv),
            Kind::Eq => self.draw_eq(cv),
            Kind::Pl => self.draw_pl(cv),
            Kind::Menu | Kind::SubMenu => self.draw_menu(k, cv),
            Kind::Band => self.draw_band(cv),
            Kind::Prefs | Kind::PlugDlg => self.draw_scrolled(k, cv),
            Kind::Radio => {
                self.draw_radio(cv);
                let z = self.win(k).map_or(1.0, |w| w.zs);
                genwin::draw_grip(cv, z, self.gen_style().win_fg);
            }
            Kind::TagEd => self.draw_tags(cv),
            Kind::About => self.draw_about(cv),
            Kind::Toast => self.draw_toast(cv),
            Kind::Vis => self.draw_vis_win(cv),
            Kind::Info => self.draw_info(cv),
        }
    }

    fn redraw(&mut self, k: Kind) {
        let Some(w) = self.win_mut(k) else { return };
        let (pw, ph) = (w.cv.w, w.cv.h);
        if pw <= 0 || ph <= 0 {
            return;
        }
        let mut cv = std::mem::replace(&mut w.cv, Canvas::new(0, 0));
        // Parcial: solo si el lienzo conserva el fotograma anterior (mismo tamaño, no marcado).
        let partial = (!w.dirty && !w.damage.is_empty() && cv.w == pw && cv.h == ph).then(|| std::mem::take(&mut w.damage));
        w.damage.clear();
        let t_draw = Instant::now();
        match &partial {
            Some(rects) => {
                for r in rects {
                    cv.set_base_clip(Some(*r));
                    self.draw_kind(k, &mut cv);
                }
                cv.set_base_clip(None);
            }
            None => self.draw_kind(k, &mut cv),
        }
        if let Some(st) = &mut self.stats {
            *st.entry(format!("{k:?}.us_draw")).or_default() += t_draw.elapsed().as_micros() as u64;
            if partial.is_some() {
                *st.entry(format!("{k:?}.partial")).or_default() += 1;
            }
        }
        let first = self.first_present.is_none();
        let w = self.wins[k as usize].as_mut().unwrap();
        let ok = (|| -> Option<()> {
            w.surface.resize(NonZeroU32::new(pw as u32)?, NonZeroU32::new(ph as u32)?).ok()?;
            let mut buf = w.surface.buffer_mut().ok()?;
            if buf.len() != cv.px.len() {
                return buf.present().ok();
            }
            // El búfer conserva lo presentado (age 1, Windows): copiar y presentar solo lo
            // dañado. Si no (Linux/macOS según backend, o recién creado), todo.
            if let Some(rects) = partial.as_ref().filter(|_| buf.age() == 1) {
                let mut dmg = Vec::with_capacity(rects.len());
                for r in rects {
                    let (x0, y0) = (r.x.max(0), r.y.max(0));
                    let (x1, y1) = ((r.x + r.w).min(pw), (r.y + r.h).min(ph));
                    if x0 >= x1 || y0 >= y1 {
                        continue;
                    }
                    for y in y0..y1 {
                        let i = (y * pw) as usize;
                        for (d, s) in buf[i + x0 as usize..i + x1 as usize].iter_mut().zip(&cv.px[i + x0 as usize..i + x1 as usize]) {
                            *d = s & 0x00FF_FFFF;
                        }
                    }
                    dmg.push(softbuffer::Rect { x: x0 as u32, y: y0 as u32, width: NonZeroU32::new((x1 - x0) as u32)?, height: NonZeroU32::new((y1 - y0) as u32)? });
                }
                return buf.present_with_damage(&dmg).ok();
            }
            for (d, s) in buf.iter_mut().zip(&cv.px) {
                *d = s & 0x00FF_FFFF;
            }
            buf.present().ok()
        })();
        w.cv = cv;
        w.dirty = false;
        if let Some(st) = &mut self.stats {
            *st.entry(format!("{k:?}.us_total")).or_default() += t_draw.elapsed().as_micros() as u64;
            *st.entry(format!("{k:?}.frames")).or_default() += 1;
        }
        if ok.is_some() && first && k == Kind::Main {
            self.first_present = Some(self.started.elapsed());
            if std::env::var_os("KINAMP_TIMING").is_some() {
                eprintln!("primer fotograma: {:.1} ms desde main()", ms(self.started.elapsed()));
            }
        }
    }

    /// Captura de depuración: compone las ventanas visibles en un PNG.
    fn screenshot(&mut self, path: &std::path::Path) {
        let ws: Vec<&Win> = [Kind::Main, Kind::Eq, Kind::Pl, Kind::Vis, Kind::Info, Kind::Band, Kind::Prefs, Kind::PlugDlg, Kind::Radio, Kind::TagEd, Kind::About, Kind::Menu, Kind::SubMenu, Kind::Toast].iter().filter_map(|k| self.win(*k)).filter(|w| w.shown).collect();
        if ws.is_empty() {
            return;
        }
        if std::env::var_os("KINAMP_TIMING").is_some() {
            for w in &ws {
                eprintln!("{:?}: pos {:?} lógico {}x{} lienzo {}x{}", w.kind, w.pos, w.lw, w.lh, w.cv.w, w.cv.h);
            }
        }
        let x0 = ws.iter().map(|w| w.pos.0).min().unwrap();
        let y0 = ws.iter().map(|w| w.pos.1).min().unwrap();
        let x1 = ws.iter().map(|w| w.pos.0 + w.cv.w).max().unwrap();
        let y1 = ws.iter().map(|w| w.pos.1 + w.cv.h).max().unwrap();
        let (cw, ch) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let mut img = image::RgbaImage::new(cw, ch);
        for w in ws {
            for y in 0..w.cv.h {
                for x in 0..w.cv.w {
                    let p = w.cv.px[(y * w.cv.w + x) as usize];
                    let (ix, iy) = ((w.pos.0 - x0 + x) as u32, (w.pos.1 - y0 + y) as u32);
                    if ix < cw && iy < ch {
                        img.put_pixel(ix, iy, image::Rgba([(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]));
                    }
                }
            }
        }
        if let Err(e) = img.save(path) {
            eprintln!("captura: {e}");
        }
        // Con KINAMP_DEBUG_TOAST, además el aviso solo: <captura>_toast.png.
        if std::env::var_os("KINAMP_DEBUG_TOAST").is_some()
            && let Some(w) = self.win(Kind::Toast).filter(|w| w.shown)
        {
            let mut t = image::RgbaImage::new(w.cv.w as u32, w.cv.h as u32);
            for (i, p) in w.cv.px.iter().enumerate() {
                t.put_pixel(i as u32 % w.cv.w as u32, i as u32 / w.cv.w as u32, image::Rgba([(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]));
            }
            let tp = path.with_file_name(format!("{}_toast.png", path.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default()));
            if let Err(e) = t.save(&tp) {
                eprintln!("captura del aviso: {e}");
            }
        }
    }

    // ------------------------------------------------------------ entrada

    pub fn fade(&self, k: Kind, c: Ctl) -> u8 {
        self.fades.get(&(k, c)).map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8).unwrap_or(0)
    }

    pub fn pressed(&self, k: Kind, c: Ctl) -> bool {
        self.press.as_ref().is_some_and(|p| p.kind == k && p.ctl == c)
    }

    fn hit(&self, k: Kind, x: f32, y: f32) -> Ctl {
        if self.shaded(k) {
            return self.shade_hit(k, x, y);
        }
        match k {
            Kind::Main => main_win::hit(x, y),
            Kind::Eq => eq_win::hit(x, y),
            Kind::Pl => self.pl_hit(x, y),
            Kind::Menu | Kind::SubMenu => self.menu_hit(k, x, y),
            Kind::Band => self.band_hit(x, y),
            Kind::Radio => self.radio_ctl(x, y),
            Kind::TagEd if self.tags_grip(x, y) => Ctl::TagResize,
            Kind::Prefs if self.prefs_grip(x, y) => Ctl::PrefsResize,
            Kind::Prefs | Kind::PlugDlg | Kind::TagEd | Kind::About => self.ui_hit(k, x, y),
            Kind::Toast => Ctl::None,
            Kind::Vis => self.vis_hit(x, y),
            Kind::Info => self.info_hit(x, y),
        }
    }

    fn mouse_down(&mut self, k: Kind, right: bool) {
        let Some(w) = self.win(k) else { return };
        let (x, y) = w.cursor;
        self.last_screen = (w.pos.0 + (x * w.zs) as i32, w.pos.1 + (y * w.zs) as i32);
        if right {
            match k {
                Kind::Main => self.act(Action::OptionsMenu),
                Kind::Eq => {
                    if let Ctl::EqSlider(i) = self.hit(k, x, y)
                        && i > 0
                    {
                        self.act(Action::BandEditor(i as usize - 1));
                    } else {
                        self.eq_presets_menu();
                    }
                }
                Kind::Pl => self.pl_context(x, y),
                Kind::Band => self.band_right(x, y),
                Kind::Vis => self.vis_menu(),
                Kind::Info => self.info_menu(),
                Kind::Radio => self.radio_context(x, y),
                _ => {}
            }
            return;
        }
        // Menú de sprites de la playlist abierto: el clic va a él o lo cierra.
        let mut ctl = self.hit(k, x, y);
        if k == Kind::Pl
            && let Some((m, _)) = self.pl_menu
        {
            match self.pl_menu_hit(m, x, y) {
                Some(i) => ctl = Ctl::PlMenuItem(m, i),
                None => {
                    self.pl_menu = None;
                    self.mark(Kind::Pl);
                }
            }
        }
        let now = Instant::now();
        let dbl = self.last_click.is_some_and(|(lk, lc, t)| lk == k && lc == ctl && now.duration_since(t).as_millis() < 400);
        self.last_click = if dbl { None } else { Some((k, ctl, now)) };
        self.press = Some(Press { kind: k, ctl, x0: x, y0: y, v0: 0.0, v1: 0.0, moved: false });
        self.fades.insert((k, ctl), 1.0);
        if ctl == Ctl::Move {
            // Doble clic en la barra de título (14 unidades, como Winamp) = plegar/desplegar.
            if dbl && y < 14.0 && matches!(k, Kind::Main | Kind::Eq | Kind::Pl) {
                self.press = None;
                self.toggle_shade(k);
            } else if dbl && k == Kind::Main && main_win::on_title(x, y) {
                // Doble clic en el título que pasa, como en Winamp: su información.
                self.press = None;
                self.act(Action::ToggleInfo);
            } else {
                self.begin_move(k, (x, y));
            }
        } else {
            self.on_press(k, ctl, x, y, dbl);
        }
        self.mark(k);
    }

    fn mouse_up(&mut self, k: Kind) {
        let Some(p) = self.press.take() else { return };
        self.press_vals_last = (p.x0, p.y0, p.v0, p.v1);
        let Some(w) = self.win(p.kind) else { return };
        let (x, y) = w.cursor;
        if p.ctl == Ctl::Move {
            self.mv = None;
            self.save_positions();
        } else {
            let inside = p.kind == k && self.hit(p.kind, x, y) == p.ctl
                || matches!(p.ctl, Ctl::PlMenuItem(..) | Ctl::PlMenu(_));
            self.on_release(p.kind, p.ctl, x, y, inside, p.moved);
        }
        self.mark(p.kind);
    }

    fn mouse_move(&mut self, k: Kind, x: f32, y: f32) {
        if let Some(w) = self.win_mut(k) {
            w.cursor = (x, y);
        }
        let Some(p) = &mut self.press else {
            if matches!(k, Kind::Menu | Kind::SubMenu) {
                self.menu_hover_at(k, x, y);
            }
            // Puntero de cambiar el tamaño sobre la esquina (Info lleva el suyo).
            if !matches!(k, Kind::Info | Kind::Menu | Kind::SubMenu | Kind::Toast) {
                let on = matches!(self.hit(k, x, y), Ctl::PlResize | Ctl::VisResize | Ctl::RadioResize | Ctl::BandResize | Ctl::TagResize | Ctl::PrefsResize);
                if on != self.grip_cursor.contains(&k) {
                    if let Some(w) = self.win(k) {
                        w.window.set_cursor(if on { winit::window::CursorIcon::SeResize } else { winit::window::CursorIcon::Default });
                    }
                    if on {
                        self.grip_cursor.insert(k);
                    } else {
                        self.grip_cursor.remove(&k);
                    }
                }
            }
            if k == Kind::Main {
                let i = match self.hit(k, x, y) {
                    Ctl::Clutter(i) => Some(i),
                    _ => None,
                };
                if i != self.clutter_hover {
                    self.clutter_hover = i;
                    if let Some(i) = i {
                        self.st.msg(main_win::clutter_hint(i));
                        self.mark(k);
                    }
                }
            }
            if (k == Kind::Pl && self.pl_menu.is_some()) || k == Kind::Band || is_dialog(k) {
                self.mark(k);
            }
            return;
        };
        if p.kind != k {
            return;
        }
        if (x - p.x0).abs() + (y - p.y0).abs() > 1.5 {
            p.moved = true;
        }
        let ctl = p.ctl;
        if ctl == Ctl::Move {
            self.do_move(k, (x, y));
        } else {
            self.on_drag(k, ctl, x, y);
        }
        self.mark(k);
    }

    fn press_vals(&self) -> (f32, f32, f64, f64) {
        self.press.as_ref().map(|p| (p.x0, p.y0, p.v0, p.v1)).unwrap_or_default()
    }
    fn set_press_vals(&mut self, v0: f64, v1: f64) {
        if let Some(p) = &mut self.press {
            p.v0 = v0;
            p.v1 = v1;
        }
    }

    fn on_press(&mut self, k: Kind, ctl: Ctl, x: f32, y: f32, dbl: bool) {
        if self.shade_press(ctl, x) {
            return;
        }
        match k {
            Kind::Main => self.main_press(ctl, x, y, dbl),
            Kind::Eq => self.eq_press(ctl, x, y, dbl),
            Kind::Pl => self.pl_press(ctl, x, y, dbl),
            Kind::Band => self.band_press(ctl, x, y, dbl),
            Kind::Vis => self.vis_press(ctl, x, y, dbl),
            Kind::Radio => self.radio_press(ctl, x, y),
            Kind::TagEd => self.tags_press(ctl, x, y),
            Kind::Prefs if ctl == Ctl::PrefsResize => self.prefs_resize(true, x, y),
            Kind::Prefs | Kind::PlugDlg => self.prefs_pointer(k, ctl, x, y, false),
            Kind::Info => self.info_press(ctl, x, y),
            Kind::Menu | Kind::SubMenu | Kind::About | Kind::Toast => {}
        }
    }

    fn on_drag(&mut self, k: Kind, ctl: Ctl, x: f32, y: f32) {
        if self.shade_drag(ctl, x) {
            return;
        }
        match k {
            Kind::Main => self.main_drag(ctl, x, y),
            Kind::Eq => self.eq_drag(ctl, x, y),
            Kind::Pl => self.pl_drag(ctl, x, y),
            Kind::Band => self.band_drag(ctl, x, y),
            Kind::Vis => self.vis_drag(ctl, x, y),
            Kind::Radio => self.radio_drag(ctl, x, y),
            Kind::TagEd => self.tags_drag(ctl, x, y),
            Kind::Prefs if ctl == Ctl::PrefsResize => self.prefs_resize(false, x, y),
            Kind::Prefs | Kind::PlugDlg => self.prefs_pointer(k, ctl, x, y, false),
            Kind::Info => self.info_drag(ctl, x, y),
            Kind::Menu | Kind::SubMenu | Kind::About | Kind::Toast => {}
        }
    }

    fn on_release(&mut self, k: Kind, ctl: Ctl, x: f32, y: f32, inside: bool, moved: bool) {
        if self.shade_release(ctl) {
            return;
        }
        match k {
            Kind::Main => self.main_release(ctl, x, y, inside),
            Kind::Eq => self.eq_release(ctl, inside),
            Kind::Pl => self.pl_release(ctl, x, y, inside, moved),
            Kind::Band => {
                self.band_release();
                if let Ctl::Ui(_) = ctl {
                    self.ui_release(k, ctl, inside);
                }
            }
            Kind::Prefs | Kind::PlugDlg | Kind::Radio | Kind::TagEd | Kind::About => {
                // RadioCast: soltar lo arrastrado (emisoras o carpetas) no es un clic.
                if k == Kind::Radio
                    && let Ctl::InfoBtn(b) = ctl
                {
                    if inside {
                        self.info_in_side(|s| s.info_click(b));
                    }
                    return;
                }
                if k == Kind::Radio && self.radio_release(x, y, moved) {
                    return;
                }
                if k == Kind::Prefs && self.tint_dirty {
                    self.apply_tint();
                }
                self.ui_release(k, ctl, inside)
            }
            Kind::Menu | Kind::SubMenu => {
                if let Ctl::MenuItem(i) = ctl
                    && inside
                {
                    self.menu_pick(k, i as usize);
                }
            }
            Kind::Toast => {}
            Kind::Vis => self.vis_release(ctl, inside, moved),
            Kind::Info => self.info_release(ctl, inside),
        }
    }

    fn wheel(&mut self, k: Kind, d: f32) {
        let Some(w) = self.win(k) else { return };
        let (x, y) = w.cursor;
        match k {
            Kind::Main => self.act(Action::VolRel(d as f64 * 0.02)),
            Kind::Eq => self.eq_wheel(x, y, d),
            Kind::Pl => self.pl_wheel(d),
            Kind::Band => self.band_wheel(x, y, d),
            // Listas de plugins y skins, o la ventana entera si no cabe (scroll.rs).
            Kind::Prefs | Kind::PlugDlg => self.dlg_wheel(k, x, y, d),
            Kind::Radio => self.radio_wheel(d),
            Kind::TagEd => self.tags_wheel(d),
            Kind::Menu | Kind::SubMenu | Kind::About | Kind::Toast | Kind::Vis => {}
            Kind::Info => self.info_wheel(d),
        }
    }

    /// Tecla con un campo de texto enfocado.
    fn field_key(&mut self, k: Kind, key: &Key, text: Option<&str>) {
        let Some((_, id)) = self.focus else { return };
        let ctrl = self.mods.control_key();
        let f = match k {
            Kind::Radio => self.radio.fields.get_mut(id as usize),
            Kind::TagEd => self.tags.fields.get_mut(id as usize),
            Kind::PlugDlg => Some(&mut self.prefs.dlg_field),
            Kind::Prefs => Some(&mut self.autoeq.field),
            _ => None,
        };
        let Some(f) = f else {
            self.focus = None;
            return;
        };
        let r = f.key(key, text, ctrl, crate::clip::text);
        if k == Kind::PlugDlg {
            self.dlg_field_key(id as usize, r);
            return;
        }
        if k == Kind::Prefs {
            self.autoeq_key(r);
            return;
        }
        match r {
            text::FieldKey::Submit => match k {
                Kind::Radio => self.radio_submit(id),
                Kind::TagEd => self.tags_submit(id),
                _ => {}
            },
            text::FieldKey::Cancel => {
                self.focus = None;
                // Esc al renombrar una carpeta de RadioCast: deja el nombre como estaba.
                if k == Kind::Radio {
                    self.radio.editing = None;
                }
            }
            text::FieldKey::Ignored if matches!(key, Key::Named(NamedKey::Tab)) && k == Kind::TagEd => {
                let n = self.tags.fields.len() as u8;
                let back = self.mods.shift_key();
                self.focus = Some((k, if back { (id + n - 1) % n } else { (id + 1) % n }));
            }
            _ => {}
        }
        self.mark(k);
    }

    fn key(&mut self, k: Kind, key: &Key) {

        let ctrl = self.mods.control_key();
        let alt = self.mods.alt_key();
        if matches!(k, Kind::Menu | Kind::SubMenu) {
            self.menu_key(key);
            return;
        }
        if k == Kind::Pl && self.pl_key(key) {
            return;
        }
        if self.dlg_scroll_key(k, key) {
            return;
        }
        if k == Kind::Radio && self.lib_key(key, ctrl) {
            return;
        }
        if k == Kind::Radio && ctrl && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("c")) {
            self.radio_copy();
            return;
        }
        if ctrl && self.mods.shift_key() && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("i")) {
            self.act(Action::Identify);
            return;
        }
        if ctrl && self.mods.shift_key() && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("k")) {
            self.act(Action::ToggleVis);
            return;
        }
        if k == Kind::Vis && matches!(key, Key::Named(NamedKey::F11)) {
            self.vis_fullscreen();
            return;
        }
        // AVS: Espacio = siguiente efecto, Retroceso = anterior (como en Winamp).
        if k == Kind::Vis && !ctrl && !alt {
            let a = match key {
                Key::Named(NamedKey::Space) => Some(vis_win::VisAct::Next),
                Key::Named(NamedKey::Backspace) => Some(vis_win::VisAct::Prev),
                _ => None,
            };
            if let Some(a) = a {
                self.act(Action::Vis(a));
                return;
            }
        }
        if k == Kind::Vis
            && !ctrl
            && !alt
            && let Key::Character(c) = key
        {
            let a = match c.to_lowercase().as_str() {
                "n" => Some(vis_win::VisAct::Next),
                "p" => Some(vis_win::VisAct::Prev),
                "r" => Some(vis_win::VisAct::Random),
                "f" => Some(vis_win::VisAct::Fav),
                "[" => Some(vis_win::VisAct::LyricShift(1)),
                "]" => Some(vis_win::VisAct::LyricShift(-1)),
                _ => None,
            };
            if let Some(a) = a {
                self.act(Action::Vis(a));
                return;
            }
        }
        match key {
            Key::Named(NamedKey::ArrowLeft) => self.act(Action::SeekRel(-5.0)),
            Key::Named(NamedKey::ArrowRight) => self.act(Action::SeekRel(5.0)),
            Key::Named(NamedKey::ArrowUp) if k != Kind::Pl => self.act(Action::VolRel(0.02)),
            Key::Named(NamedKey::ArrowDown) if k != Kind::Pl => self.act(Action::VolRel(-0.02)),
            Key::Named(NamedKey::Escape) if k == Kind::Band || is_dialog(k) => self.user_close(k),
            Key::Named(NamedKey::Space) => self.act(Action::Pause),
            Key::Character(c) => match (c.to_lowercase().as_str(), ctrl, alt) {
                ("z", false, false) => self.act(Action::Prev),
                ("x", false, false) => self.act(Action::Play),
                ("c", false, false) => self.act(Action::Pause),
                ("v", false, false) => self.act(Action::Stop),
                ("b", false, false) => self.act(Action::Next),
                ("l", false, false) => self.act(Action::OpenFiles),
                ("l", false, true) => self.act(Action::OpenDir),
                ("l", true, false) => self.act(Action::OpenUrl),
                ("r", false, true) => self.act(Action::Radio),
                ("3", false, true) => self.act(Action::Tags),
                ("i", false, true) => self.act(Action::ToggleInfo),
                ("s", false, false) => self.act(Action::Shuffle),
                ("r", false, false) => self.act(Action::Repeat),
                ("g", false, true) => self.act(Action::ToggleEq),
                ("e", false, true) => self.act(Action::TogglePl),
                ("p", true, false) => self.act(Action::Prefs(0)),
                ("r", true, false) => self.act(Action::Record),
                ("q", true, false) => self.act(Action::Quit),
                _ => {}
            },
            _ => {}
        }
    }

    // ------------------------------------------------------------ acciones

    pub fn act(&mut self, a: Action) {
        if self.menu_side && self.ik == Kind::Info && matches!(a, Action::InfoTags | Action::InfoComplete | Action::InfoFind(_) | Action::InfoLink | Action::InfoPick(_) | Action::InfoLyric(_)) {
            return self.info_in_side(|s| s.act(a));
        }
        // Atajos de algo cuyo plugin está desactivado: no hacen nada (ni cargan el plugin).
        if !self.action_available(&a) {
            if matches!(a, Action::Record) && self.st.cfg.record {
                // Apagar sí: que no quede grabando con out_disk desactivado.
            } else {
                self.st.msg(tr("PLUGIN DESACTIVADO EN PREFERENCIAS → PLUGINS"));
                return;
            }
        }
        let st = &mut self.st;
        match a {
            Action::Play => st.play(),
            Action::Pause => st.pause(),
            Action::Stop => st.stop(),
            Action::Next => st.next(),
            Action::Prev => st.prev(),
            Action::OpenFiles | Action::AddFiles => {
                let mut exts = st.reg.supported_extensions();
                exts.extend(["m3u", "m3u8"]);
                if let Some(v) = rfd::FileDialog::new().add_filter("Audio", &exts).pick_files() {
                    if matches!(a, Action::OpenFiles) {
                        st.replace_paths(v);
                    } else {
                        let was_empty = st.pl.lock().unwrap().items.is_empty();
                        let n0 = st.pl.lock().unwrap().items.len();
                        if st.add_paths(v) > 0 && (was_empty || !st.playing()) {
                            st.play_index(n0);
                        }
                    }
                }
            }
            Action::OpenDir | Action::AddDir => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    if matches!(a, Action::OpenDir) {
                        st.replace_paths(vec![d]);
                    } else {
                        st.add_paths(vec![d]);
                    }
                }
            }
            Action::Radio => self.open_radio(),
            Action::RadioAct(a) => self.radio_act(a),
            Action::PlCopy => self.pl_copy(),
            Action::Tags => self.open_tags(),
            Action::About => self.open_about(),
            Action::AddUrl | Action::OpenUrl => match crate::clip::url() {
                Some(u) if matches!(a, Action::OpenUrl) => {
                    st.replace_paths(vec![PathBuf::from(u)]);
                }
                Some(u) => {
                    st.add_paths(vec![PathBuf::from(u)]);
                }

                None => st.msg(tr("COPIE UNA URL (HTTP, HTTPS, MMS, RTSP) Y REPITA")),
            },
            Action::Shuffle => {
                let mut p = st.pl.lock().unwrap();
                p.shuffle = !p.shuffle;
                if p.shuffle {
                    p.reshuffle();
                }
                let on = p.shuffle;
                drop(p);
                st.msg(if on { "ALEATORIO: SÍ" } else { "ALEATORIO: NO" });
                st.dirty_cfg = true;
            }
            Action::Repeat => {
                let mut p = st.pl.lock().unwrap();
                p.repeat = match p.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
                let r = p.repeat;
                drop(p);
                st.msg(match r {
                    Repeat::Off => "REPETIR: NO",
                    Repeat::All => "REPETIR: LISTA",
                    Repeat::One => "REPETIR: PISTA",
                });
                st.dirty_cfg = true;
            }
            Action::ToggleEq => {
                st.cfg.show_eq = !st.cfg.show_eq;
                st.dirty_cfg = true;
                let v = st.cfg.show_eq;
                self.set_visible(Kind::Eq, v);
            }
            Action::TogglePl => {
                st.cfg.show_playlist = !st.cfg.show_playlist;
                st.dirty_cfg = true;
                let v = st.cfg.show_playlist;
                self.set_visible(Kind::Pl, v);
            }
            Action::Close => {
                #[cfg(windows)]
                if st.cfg.close_to_tray && self.tray.is_some() {
                    self.act(Action::HideToTray);
                    return;
                }
                self.quitting = true;
            }
            #[cfg(windows)]
            Action::HideToTray if self.tray.is_some() => {
                self.save_positions();
                let tip = self.tray_tip();
                for k in [Kind::Menu, Kind::SubMenu, Kind::Band, Kind::PlugDlg, Kind::Prefs, Kind::Radio, Kind::TagEd, Kind::About] {
                    self.close_win(k);
                }
                for k in [Kind::Main, Kind::Eq, Kind::Pl, Kind::Vis, Kind::Info] {
                    if let Some(w) = self.win(k) {
                        w.window.set_visible(false);
                    }
                }
                if let Some(t) = self.tray.as_mut() {
                    t.show(&tip);
                }
            }
            Action::Restore => {
                #[cfg(windows)]
                if let Some(t) = self.tray.as_mut() {
                    t.hide();
                }
                let vis = [(Kind::Main, true), (Kind::Eq, self.st.cfg.show_eq), (Kind::Pl, self.st.cfg.show_playlist), (Kind::Vis, true), (Kind::Info, true)];
                for (k, v) in vis {
                    if let Some(w) = self.win_mut(k) {
                        w.window.set_visible(v);
                        w.window.set_minimized(false);
                        w.dirty = true;
                    }
                }
                if self.st.cfg.radio_show {
                    self.radio_quiet = true;
                    self.open_radio();
                }
                if let Some(w) = self.win(Kind::Main) {
                    w.window.focus_window();
                }
            }
            // Sin icono de bandeja (Linux, o falló al crearse): minimizar normal.
            Action::HideToTray => self.act(Action::Minimize),
            #[cfg(windows)]
            Action::Minimize if st.cfg.tray_on_minimize && self.tray.is_some() => self.act(Action::HideToTray),
            Action::Minimize => {
                for w in self.wins.iter().flatten() {
                    if cfg!(windows) && w.kind != Kind::Main {
                        continue; // las owned se minimizan con su dueña
                    }
                    w.window.set_minimized(true);
                }
            }
            Action::Quit => self.quitting = true,
            Action::OptionsMenu => self.options_menu(),
            Action::SeekRel(d) => {
                if st.playing() {
                    let t = (st.status.position + d).max(0.0);
                    st.seek(t);
                }
            }
            Action::VolRel(d) => {
                let v = (st.cfg.volume + d).clamp(0.0, 1.0);
                let b = st.cfg.balance;
                st.set_volume(v, b);
                st.vol.set(v as f32);
                st.msg(trf!("VOLUMEN: {}%", (v * 100.0).round()));
            }
            Action::TimeMode => {
                st.cfg.time_remaining = !st.cfg.time_remaining;
                st.dirty_cfg = true;
            }
            Action::EqOn => {
                let mut eq = st.cfg.eq.clone();
                eq.enabled = !eq.enabled;
                st.set_eq(eq);
                st.flush_eq(true);
            }
            Action::EqAuto => {
                st.cfg.eq_auto = !st.cfg.eq_auto;
                let mut eq = st.cfg.eq.clone();
                // Al activarlo se guarda el preamp manual; al desactivarlo vuelve ese valor
                // (no el último calculado, que confunde).
                if st.cfg.eq_auto {
                    st.cfg.eq_manual_preamp = eq.preamp_db;
                } else {
                    eq.preamp_db = st.cfg.eq_manual_preamp;
                }
                st.set_eq(eq);
                st.sync_eq_sliders(false);
                st.msg(if st.cfg.eq_auto { tr("PREAMP AUTOMÁTICO: SÍ") } else { tr("PREAMP AUTOMÁTICO: NO") });
            }
            Action::EqPreset(i) => {
                let (name, g) = crate::presets::BUILTIN[i];
                let eq = crate::presets::apply(&st.cfg.eq, &g);
                st.set_eq(eq);
                st.sync_eq_sliders(true);
                st.msg(format!("EQ: {}", name.to_uppercase()));
            }
            Action::EqUserPreset(i) => {
                if let Some(p) = st.cfg.presets.get(i).cloned() {
                    let en = st.cfg.eq.enabled;
                    st.set_eq(EqParams { enabled: en, ..p.eq });
                    st.sync_eq_sliders(true);
                    st.msg(format!("EQ: {}", p.name.to_uppercase()));
                }
            }
            Action::EqSavePreset => {
                let n = st.cfg.presets.len() + 1;
                let name = trf!("Usuario {}", n);
                st.cfg.presets.push(crate::config::UserPreset { name: name.clone(), eq: st.cfg.eq.clone() });
                st.dirty_cfg = true;
                st.msg(trf!("GUARDADO: {}", name.to_uppercase()));
            }
            Action::EqDeleteUserPresets => {
                st.cfg.presets.clear();
                st.dirty_cfg = true;
            }
            Action::BandEditor(i) => self.open_band_editor(i),
            Action::PlRemoveSel => self.pl_edit(|p| p.remove_selected()),
            Action::PlRemoveAll | Action::PlNew => self.pl_edit(|p| p.clear()),
            Action::PlCrop => self.pl_edit(|p| {
                for e in &mut p.items {
                    e.selected = !e.selected;
                }
                p.remove_selected();
                for e in &mut p.items {
                    e.selected = true;
                }
            }),
            Action::PlSelAll => self.pl_edit(|p| p.items.iter_mut().for_each(|e| e.selected = true)),
            Action::PlSelNone => self.pl_edit(|p| p.items.iter_mut().for_each(|e| e.selected = false)),
            Action::PlSelInv => self.pl_edit(|p| p.items.iter_mut().for_each(|e| e.selected = !e.selected)),
            Action::PlSortTitle => self.pl_edit(|p| p.sort_by_title()),
            Action::PlSortPath => self.pl_edit(|p| p.sort_by_path()),
            Action::PlReverse => self.pl_edit(|p| pl_win::permute(p, |n| (0..n).rev().collect())),
            Action::PlRandomize => self.pl_edit(|p| {
                let mut seed = Instant::now().elapsed().as_nanos() as u64 ^ 0x9E37_79B9_7F4A_7C15 ^ p.items.len() as u64;
                pl_win::permute(p, |n| {
                    let mut v: Vec<usize> = (0..n).collect();
                    for i in (1..n).rev() {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        v.swap(i, (seed % (i as u64 + 1)) as usize);
                    }
                    v
                })
            }),
            Action::PlSave => {
                if let Some(f) = rfd::FileDialog::new().add_filter("M3U", &["m3u8", "m3u"]).set_file_name("playlist.m3u8").save_file() {
                    let items = st.pl.lock().unwrap().items.clone();
                    match crate::playlist::save_m3u(&f, &items) {
                        Ok(()) => st.msg(tr("LISTA GUARDADA")),
                        Err(e) => st.msg(trf!("ERROR: {}", e)),
                    }
                }
            }
            Action::PlLoad => {
                if let Some(f) = rfd::FileDialog::new().add_filter("M3U", &["m3u8", "m3u"]).pick_file() {
                    st.pl.lock().unwrap().clear();
                    st.add_paths(vec![f]);
                }
            }
            Action::PlFileInfo => {
                let sel = {
                    let p = st.pl.lock().unwrap();
                    p.items.iter().find(|e| e.selected).or(p.current.and_then(|c| p.items.get(c))).map(|e| e.path.clone())
                };
                if let Some(path) = sel {
                    let s = match st.info.cache.get(&path) {
                        Some(i) => format!(
                            "{} · {} Hz · {} ch{}{}",
                            i.codec,
                            i.sample_rate,
                            i.channels,
                            i.bits_per_sample.map(|b| format!(" · {b} bit")).unwrap_or_default(),
                            i.bitrate_kbps.map(|b| format!(" · {b} kbps")).unwrap_or_default()
                        ),
                        None => tr("sin metadatos").into(),
                    };
                    let items = vec![
                        MenuItem::header(&path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()),
                        MenuItem::header(&s),
                        MenuItem::header(&path.parent().map(|d| d.display().to_string()).unwrap_or_default()),
                    ];
                    self.open_menu(items);
                }
            }
            Action::PlSortMenu => {
                let items = vec![
                    MenuItem::new(tr("Ordenar por título"), Action::PlSortTitle),
                    MenuItem::new(tr("Ordenar por ruta"), Action::PlSortPath),
                    MenuItem::new(tr("Invertir lista"), Action::PlReverse),
                    MenuItem::new(tr("Mezclar lista"), Action::PlRandomize),
                ];
                self.open_menu(items);
            }
            Action::PlMiscMenu => {
                let rem = st.cfg.time_remaining;
                let items = vec![
                    MenuItem::check(tr("Mostrar tiempo restante"), rem, Action::TimeMode),
                    MenuItem::new(tr("Información del fichero"), Action::PlFileInfo),
                ];
                self.open_menu(items);
            }
            Action::Output(plugin, device) => {
                // Salida a disco = convertir (sin sonido, más rápido que el tiempo real). Se
                // avisa al elegirla porque se confundía con «Grabar mientras suena» (QA 05-12).
                if plugin == "out_disk" && st.cfg.output != "out_disk" {
                    st.msg(tr("A DISCO: NO SUENA, CONVIERTE"));
                    crate::dlog!("INFO", "salida a disco: convierte la lista a ficheros sin sonar; para oír y grabar: Grabar mientras suena (Ctrl+R)");
                }
                st.cfg.output = plugin.clone();
                if plugin == crate::config::DEVICE_OUTPUT {
                    st.cfg.device = device.clone();
                }
                st.engine.send(Command::SetOutput { plugin, device });
                st.dirty_cfg = true;
            }
            Action::Record => {
                st.cfg.record = !st.cfg.record;
                st.engine.send(Command::SetRecord(st.cfg.record));
                st.msg(match (st.cfg.record, st.converting()) {
                    (true, true) => tr("REC: LA SALIDA YA ES A DISCO"),
                    (true, false) => tr("GRABAR MIENTRAS SUENA: SÍ"),
                    (false, _) => tr("GRABAR MIENTRAS SUENA: NO"),
                });
                st.dirty_cfg = true;
            }
            Action::DiskFormat(f) => {
                st.cfg.disk_format = f;
                crate::configure_disk(&st.reg, &st.cfg);

                st.dirty_cfg = true;
            }
            Action::OpenRecDir => {
                let _ = std::fs::create_dir_all(&st.cfg.disk_dir);
                open_path(&st.cfg.disk_dir);
            }
            Action::Skin(s) => {
                st.cfg.skin = s;
                st.dirty_cfg = true;
                self.rescale_all();
                self.st.msg(trf!("SKIN: {}", self.rt.name.to_uppercase()));
            }
            Action::OpenSkinDir => {
                let d = config_dir().join("skins");
                let _ = std::fs::create_dir_all(&d);
                open_path(&d);
            }
            Action::Smooth => {
                st.cfg.smooth = !st.cfg.smooth;
                st.dirty_cfg = true;
                self.rescale_all();
            }
            Action::Tint(h, s, l) => {
                (st.cfg.tint_hue, st.cfg.tint_sat, st.cfg.tint_light) = (h.rem_euclid(360), s.clamp(0, 200), l.clamp(-50, 50));
                st.dirty_cfg = true;
                self.apply_tint();
            }
            Action::Zoom(z) => {
                st.cfg.zoom = z;
                st.dirty_cfg = true;
                self.rescale_all();
            }
            Action::SoundFont => {
                if let Some(f) = rfd::FileDialog::new().add_filter("SoundFont", &["sf2"]).pick_file() {
                    st.cfg.soundfont = Some(f.clone());
                    let ic = {
                        let mut ic = st.input_cfg.lock().unwrap();
                        ic.soundfont = Some(f);
                        ic.clone()
                    };
                    st.engine.send(Command::SetInputConfig(ic));
                    st.dirty_cfg = true;
                }
            }
            Action::Prefs(p) => self.open_prefs(p),
            Action::AlwaysOnTop => {
                st.cfg.always_on_top = !st.cfg.always_on_top;
                st.dirty_cfg = true;
                self.apply_window_level();
                let on = self.st.cfg.always_on_top;
                self.st.msg(if on { tr("SIEMPRE ENCIMA: SÍ") } else { tr("SIEMPRE ENCIMA: NO") });
                self.mark(Kind::Main);
            }
            Action::VisMode => {
                st.cfg.vis_mode = (st.cfg.vis_mode + 1) % 3;
                st.dirty_cfg = true;
            }
            Action::ToggleVis => self.toggle_vis(),
            Action::Vis(a) => self.vis_act(a),
            Action::ToggleInfo => self.toggle_info(),
            Action::Pick(k, h) => {
                if let Some(h) = h
                    && self.win(k).is_some()
                {
                    self.hit_do(k, h);
                    self.mark(k);
                }
            }
            Action::InfoTrack => self.info_track_sel(),
            Action::InfoNow => self.info.pin = None,
            Action::InfoTags => self.info_edit_tags(),
            Action::InfoComplete => self.info_complete(),
            Action::InfoFind(s) => self.info_find(s),
            Action::InfoLink => self.info_link(),
            Action::InfoPick(i) => self.info_pick(i),
            Action::InfoLyric(i) => self.info_pick_lyric(i),
            Action::InfoBig => self.info_toggle_big(),
            Action::InfoTint => {
                self.st.cfg.info_tint = !self.st.cfg.info_tint;
                self.st.dirty_cfg = true;
                self.mark(Kind::Info);
            }
            Action::Identify => self.identify(),
            Action::IdentifyHistory => {
                let p = crate::config::config_dir().join("identificadas.txt");
                if p.is_file() {
                    open_path(&p);
                } else {
                    self.st.msg(tr("AÚN NO HAY TEMAS IDENTIFICADOS"));
                }
            }
        }
        self.mark_all();
    }

    fn pl_edit(&mut self, f: impl FnOnce(&mut crate::playlist::Playlist)) {
        f(&mut self.st.pl.lock().unwrap());
        self.st.pl_changed = true;
        self.st.dirty_cfg = true;
    }

    /// ¿Está instalado y activado el plugin `id`? Lo que depende de un plugin desactivado no
    /// sale en los menús y su atajo no hace nada (el plugin ni siquiera se carga: `extplug`).
    pub fn plugin_on(&self, id: &str) -> bool {
        let r = &self.st.reg;
        let present = r.inputs.iter().any(|p| p.id() == id)
            || r.outputs.iter().any(|p| p.id() == id)
            || r.dsps.iter().any(|p| p.id() == id)
            || r.vis.iter().any(|p| p.id() == id)
            || r.misc.iter().any(|p| p.id() == id);
        present && r.is_enabled(id)
    }

    /// Si la acción depende de un plugin que no está (o está desactivado).
    pub fn action_available(&self, a: &Action) -> bool {
        match a {
            Action::OpenUrl | Action::AddUrl => self.plugin_on("in_http") || self.plugin_on("in_spotify"),
            Action::Identify => self.plugin_on("misc_audd"),
            Action::Record => self.plugin_on("out_disk"),
            Action::ToggleVis => self.win(Kind::Vis).is_some() || self.st.reg.active_vis().is_some(),
            _ => true,
        }
    }

    /// Menú rápido; la configuración vive en Preferencias (diálogos por plugin).
    fn options_menu(&mut self) {
        let st = &self.st;
        let v = vec![
            // Abrir.
            MenuItem::new(tr("Abrir ficheros…\tL"), Action::OpenFiles),
            MenuItem::new(tr("Abrir carpeta…\tAlt+L"), Action::OpenDir),
            MenuItem::new(tr("Abrir URL del portapapeles\tCtrl+L"), Action::OpenUrl),
            MenuItem::new(tr("RadioCast / Biblioteca…\tAlt+R"), Action::Radio),
            MenuItem::sep(),
            // Lo que suena.
            MenuItem::check(tr("Info: lo que suena\tAlt+I"), self.win(Kind::Info).is_some(), Action::ToggleInfo),
            MenuItem::new(tr("Editar etiquetas…\tAlt+3"), Action::Tags),
            MenuItem::new(tr("¿Qué suena?\tCtrl+Shift+I"), Action::Identify),
            MenuItem::check(tr("Grabar mientras suena\tCtrl+R"), st.cfg.record, Action::Record),
            MenuItem::sep(),
            // Ventanas y vista.
            MenuItem::check(tr("Visualización (AVS)\tCtrl+Shift+K"), self.win(Kind::Vis).is_some(), Action::ToggleVis),
            MenuItem::new(tr("Editor paramétrico del EQ…"), Action::BandEditor(self.band_sel)),
            MenuItem::check(tr("Tiempo restante"), st.cfg.time_remaining, Action::TimeMode),
            MenuItem::sep(),
            MenuItem::new(tr("Preferencias…\tCtrl+P"), Action::Prefs(0)),
            MenuItem::new(tr("Acerca de Kinamp…"), Action::About),
            MenuItem::sep(),
            MenuItem::new(tr("Salir\tCtrl+Q"), Action::Quit),
        ];
        self.open_menu(v);
    }

    pub fn eq_presets_menu(&mut self) {
        let mut v = vec![MenuItem::header(tr("Presets"))];
        for (i, (n, _)) in crate::presets::BUILTIN.iter().enumerate() {
            v.push(MenuItem::new(n, Action::EqPreset(i)));
        }
        if !self.st.cfg.presets.is_empty() {
            v.push(MenuItem::sep());
            for (i, p) in self.st.cfg.presets.iter().enumerate() {
                v.push(MenuItem::new(&p.name, Action::EqUserPreset(i)));
            }
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::new(tr("Guardar curva actual como preset"), Action::EqSavePreset));
        if !self.st.cfg.presets.is_empty() {
            v.push(MenuItem::new(tr("Borrar presets de usuario"), Action::EqDeleteUserPresets));
        }
        v.push(MenuItem::new(tr("Editor paramétrico…"), Action::BandEditor(self.band_sel)));
        self.open_menu(v);
    }

    // ------------------------------------------------------------ tick

    /// Avanza animaciones; devuelve `true` si alguna sigue activa.
    fn tick(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        let mut anim = false;
        if self.st.poll() {
            self.mark(Kind::Main);
        }
        if self.st.pl_changed {
            self.st.pl_changed = false;
            self.mark(Kind::Pl);
        }
        // Fundidos de botones (125 ms) salvo el pulsado.
        let held = self.press.as_ref().map(|p| (p.kind, p.ctl));
        let mut ended = Vec::new();
        for (key, v) in self.fades.iter_mut() {
            if Some(*key) != held {
                *v -= dt * 8.0;
                if *v <= 0.0 {
                    ended.push(*key);
                }
            }
        }
        for key in ended {
            self.fades.remove(&key);
            self.mark(key.0);
        }
        if !self.fades.is_empty() {
            anim = true;
            let ks: Vec<Kind> = self.fades.keys().map(|k| k.0).collect();
            ks.into_iter().for_each(|k| self.mark(k));
        }
        let st = &mut self.st;
        // La posición se mueve siempre al reproducir: redibuja a 30 fps, no cuenta como animación.
        let pos_moving = st.pos_disp.step(dt);
        let main_anim = st.vol.step(dt) | st.bal.step(dt);
        let mut eq_anim = false;
        for s in &mut st.eq_sl {
            eq_anim |= s.step(dt);
        }
        let pl_anim = st.pl_scroll.step(dt);
        let _ = st;
        if self.band_tick(dt) {
            self.mark(Kind::Band);
        }
        if self.tags_tick() {
            self.mark(Kind::TagEd);
        }
        self.prefs_fit();
        let hidden = self.player_hidden();
        let st = &mut self.st;
        let vis = !hidden && st.update_vis(dt);
        let playing = st.playing();
        let msg = st.msg_active() || st.msg.is_some();
        if st.msg.is_some() && !st.msg_active() {
            st.msg = None;
        }
        if playing {
            st.marquee += dt * 30.0;
        }
        st.flush_eq(false);
        // Solo las zonas que se mueven: analizador, tiempo (y punto REC, indicador), marquesina,
        // kbps/kHz y barra de posición. En pausa basta el parpadeo del tiempo (2 Hz).
        let paused = self.st.status.state == kinamp_engine::PlayState::Paused;
        let blink = paused && {
            let ph = (self.started.elapsed().as_millis() / 500) % 2;
            std::mem::replace(&mut self.blink_phase, ph as u8) != ph as u8
        };
        if main_anim || self.shaded(Kind::Main) && (vis || playing || msg || pos_moving) {
            self.mark(Kind::Main);
        } else {
            use kinamp_skin::classic::main_layout as L;
            let r = |t: kinamp_skin::classic::R| Rect::new(t.0, t.1, t.2, t.3);
            if vis {
                self.mark_rect(Kind::Main, r(L::VISUALIZER));
            }
            if playing && !paused || blink {
                self.mark_rect(Kind::Main, Rect::new(19, 24, 84, 16));
            }
            if playing && !paused || msg {
                self.mark_rect(Kind::Main, Rect::new(L::MARQUEE.0, L::MARQUEE.1 - 3, L::MARQUEE.2, L::MARQUEE.3 + 6));
            }
            if playing && !paused {
                self.mark_rect(Kind::Main, Rect::new(L::KBPS.0, L::KBPS.1 - 1, L::MONO.0 - L::KBPS.0, L::KBPS.3 + 2));
            }
            if playing && !paused || pos_moving {
                self.mark_rect(Kind::Main, r(L::POSITION));
            }
        }
        if eq_anim {
            self.mark(Kind::Eq);
        }
        if pl_anim {
            self.mark(Kind::Pl);
        }
        self.vis_tick();
        self.info_tick();
        self.lib_side_tick();
        self.identify_tick();
        self.auto_tick();
        self.autoeq_tick();
        self.media_tick();
        anim |= main_anim || eq_anim || pl_anim || self.st.eq_pending || self.press.is_some();
        // Guardado diferido de configuración (≥ 2 s entre escrituras).
        if self.st.dirty_cfg && self.st.last_save.elapsed().as_secs() >= 2 && self.press.is_none() {
            self.st.save_config();
        }
        anim
    }
}

pub fn disk_label(f: DiskFmt) -> &'static str {
    f.label()
}

/// Abre un fichero, carpeta o URL con el programa del sistema.
pub(super) fn open_path(p: &std::path::Path) {
    let cmd = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(cmd).arg(p).spawn();
}

impl ApplicationHandler<UserEv> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win(Kind::Main).is_some() {
            return;
        }
        let mon = el.primary_monitor();
        let sf = mon.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
        self.z = self.compute_z(sf, mon.map(|m| m.size().height));
        // Sin posiciones guardadas (primer arranque). Las capturas siguen con las tres de siempre.
        let first = if self.st.cfg.win_pos.is_empty() && self.shot.is_none() { self.first_layout(el, sf) } else { None };
        self.load_skin();
        let mut pos = first.unwrap_or_else(|| self.default_positions(el));
        if self.st.cfg.win_pos.len() == 3 {
            // Solo si la principal cae dentro de algún monitor actual.
            let p = self.st.cfg.win_pos[0];
            let visible = el.available_monitors().any(|m| {
                let (mp, ms) = (m.position(), m.size());
                p[0] >= mp.x - 50 && p[1] >= mp.y - 10 && p[0] < mp.x + ms.width as i32 - 50 && p[1] < mp.y + ms.height as i32 - 30
            });
            if visible {
                for (i, q) in self.st.cfg.win_pos.iter().enumerate() {
                    pos[i] = (q[0], q[1]);
                }
            }
        }
        let (mw, mh) = self.skin_size(Kind::Main);
        let (ew, eh) = self.skin_size(Kind::Eq);
        let (pw, ph) = self.skin_size(Kind::Pl);
        self.create_win(el, Kind::Main, mw, mh, pos[0], "Kinamp");
        self.create_win(el, Kind::Eq, ew, eh, pos[1], "Kinamp EQ");
        self.create_win(el, Kind::Pl, pw, ph, pos[2], "Kinamp Playlist");
        self.apply_window_level();
        for k in [Kind::Main, Kind::Eq, Kind::Pl] {
            self.redraw(k);
        }
        self.set_visible(Kind::Main, true);
        self.media_apply();
        if self.st.cfg.toast || std::env::var_os("KINAMP_DEBUG_TOAST").is_some() {
            self.toast.preload();
        }
        let (e, p) = (self.st.cfg.show_eq, self.st.cfg.show_playlist);
        self.set_visible(Kind::Eq, e);
        self.set_visible(Kind::Pl, p);
        if self.shot.is_none()
            && let Some(w) = self.win(Kind::Main)
        {
            w.window.focus_window();
        }
        // Visualización abierta al cerrar: se reabre (si el plugin sigue activo).
        if self.st.cfg.vis_show && self.st.reg.active_vis().is_some() {
            self.vis_pending = true;
        }
        // Ventana «Info» abierta al cerrar: se reabre. KINAMP_DEBUG_INFO=<ancho>x<alto> (o
        // vacío) la abre siempre (capturas con KINAMP_SCREENSHOT).
        if let Ok(v) = std::env::var("KINAMP_DEBUG_INFO") {
            if let Some((w, h)) = v.split_once('x').and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?))) {
                self.st.cfg.info_size = [w, h];
            }
            self.info_pending = true;
        }
        if self.st.cfg.info_show {
            self.info_pending = true;
        }
        // Igual con RadioCast (el catálogo es local: no usa la red).
        if self.st.cfg.radio_show && self.plugin_on("in_http") && self.shot.is_none() {
            self.radio_quiet = true;
            self.open_radio();
        }
        if let Some(e) = self.st.errors.first() {
            let e = e.clone();
            self.st.msg(trf!("AVISO: {}", e));
        }
        for e in &self.st.errors {
            if crate::diag::current().is_some() {
                crate::dlog!("WARN", "{e}");
            } else {
                eprintln!("kinamp: {e}");
            }
        }

        // Depuración: KINAMP_DEBUG_MENU abre el menú de opciones (para capturas).
        if std::env::var_os("KINAMP_DEBUG_MENU").is_some_and(|v| v != "vis")
            && let Some(w) = self.win(Kind::Main)
        {
            self.last_screen = (w.pos.0 + (w.cv.w * 2) / 3, w.pos.1 + w.cv.h / 4);
            self.act(Action::OptionsMenu);
        }
        // Depuración: KINAMP_DEBUG_SHADE=1 alterna el modo compacto de las 3 ventanas.
        if std::env::var_os("KINAMP_DEBUG_SHADE").is_some() {
            for k in [Kind::Main, Kind::Eq, Kind::Pl] {
                self.toggle_shade(k);
            }
        }
        // Depuración: KINAMP_DEBUG_TRAY minimiza a la bandeja al arrancar.
        #[cfg(windows)]
        if std::env::var_os("KINAMP_DEBUG_TRAY").is_some() {
            self.st.cfg.close_to_tray = true;
            self.act(Action::Close);
        }
        if std::env::var_os("KINAMP_DEBUG_BAND").is_some() {
            self.open_band_editor(2);
        }
        // KINAMP_DEBUG_RADIO=<búsqueda> abre la radio; KINAMP_DEBUG_TAGS abre el editor
        // de etiquetas sobre la última pista de la lista.
        // KINAMP_DEBUG_ABOUT abre «Acerca de» (capturas).
        if std::env::var_os("KINAMP_DEBUG_ABOUT").is_some() {
            self.open_about();
        }
        if let Ok(q) = std::env::var("KINAMP_DEBUG_RADIO") {
            self.radio.fields[0].set(&q);
            // KINAMP_DEBUG_RADIO_PLACE=<lugar>: filtro de país/región («ES/Valencia»).
            if let Ok(p) = std::env::var("KINAMP_DEBUG_RADIO_PLACE") {
                self.radio.fields[2].set(&p);
            }
            self.open_radio();
        }
        // KINAMP_DEBUG_RADIO_VIEW=<n> abre la radio en la vista n (0 directorio, 1 Spotify, 2 SoundCloud, 3 FM…).
        if let Some(n) = std::env::var("KINAMP_DEBUG_RADIO_VIEW").ok().and_then(|v| v.parse::<usize>().ok()) {
            self.open_radio();
            self.radio_debug_view(n);
        }
        // KINAMP_DEBUG_TAGS: editor de etiquetas con la última pista; `all`: con todas.
        if let Ok(v) = std::env::var("KINAMP_DEBUG_TAGS") {
            if v == "all" {
                self.st.pl.lock().unwrap().items.iter_mut().for_each(|e| e.selected = true);
            } else if let Some(e) = self.st.pl.lock().unwrap().items.last_mut() {

                e.selected = true;
            }
            self.open_tags();
            // KINAMP_DEBUG_TAGS_SEARCH=<0…5>: pulsa ese botón de búsqueda.
            if let Some(s) = std::env::var("KINAMP_DEBUG_TAGS_SEARCH").ok().and_then(|s| s.parse().ok()) {
                self.tags_hit(prefs::Hit::TSearch(s));
            }
        }

        // KINAMP_DEBUG_BAND=<ancho>x<alto> (o vacío): abre el editor paramétrico (capturas).
        if let Ok(v) = std::env::var("KINAMP_DEBUG_BAND") {
            if let Some((w, h)) = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) {
                self.st.cfg.band_size = [w, h];
            }
            self.act(Action::BandEditor(0));
        }
        if let Some(p) = std::env::var("KINAMP_DEBUG_PREFS").ok().and_then(|v| v.parse::<u8>().ok()) {
            self.open_prefs(p);
            // KINAMP_DEBUG_AUTOEQ=<modelo>: lo busca (con KINAMP_DEBUG_PREFS=3).
            if let Ok(q) = std::env::var("KINAMP_DEBUG_AUTOEQ") {
                self.autoeq.field.set(&q);
                self.autoeq_search();
            }
            // KINAMP_DEBUG_DLG=<n>: diálogo del plugin n de la página; v<n>: de visualización.
            if let Ok(v) = std::env::var("KINAMP_DEBUG_DLG") {
                let vis = v.starts_with('v');
                if let Ok(i) = v.trim_start_matches(['v', 'm']).parse::<usize>() {
                    // m<n>: plugin misceláneo.
                    let misc = v.starts_with('m');
                    self.prefs.dlg = Some((p == 2 && !vis && !misc, i));
                    self.prefs.dlg_vis = vis;
                    self.prefs.dlg_misc = misc;
                    self.dlg_pending = true;
                }
            }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, e: UserEv) {
        #[cfg(windows)]
        if let UserEv::Tray(t) = e {
            self.tray_event(t);
            return;
        }
        #[cfg(windows)]
        if let UserEv::Thumb(id) = e {
            self.thumb_event(id);
            return;
        }
        if let UserEv::Media(m) = e {
            self.media_event(m);
            return;
        }
        if let UserEv::Open(paths) = e {
            // Doble clic en un fichero asociado / «Abrir con» / `kinamp fichero…`: como «Abrir»,
            // la lista pasa a ser esos ficheros y suena el primero (QA 05-12: no encolar).
            if !paths.is_empty() {
                self.st.replace_paths(paths);
            }
            self.act(Action::Restore);
            if let Some(w) = self.win(Kind::Main) {
                w.window.focus_window();
            }
            self.mark(Kind::Main);
            self.mark(Kind::Pl);
            return;
        }
        if self.st.poll() {
            self.mark(Kind::Main);
        }
        if self.st.pl_changed {
            self.st.pl_changed = false;
            self.mark(Kind::Pl);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        let Some(k) = self.kind_of(id) else { return };
        let z = self.win(k).map(|w| w.zs).unwrap_or(self.z);
        if let Some(st) = &mut self.stats {
            let name = format!("{ev:?}");
            let name = name.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_string();
            *st.entry(format!("{k:?}.{name}")).or_default() += 1;
        }
        // Aviso: clic = traer Kinamp al frente (izquierdo) o descartarlo; puntero encima = no se va.
        if k == Kind::Toast {
            match ev {
                WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => self.toast_click(button == MouseButton::Left),
                WindowEvent::CursorMoved { .. } => self.toast.hover = true,
                WindowEvent::CursorLeft { .. } => self.toast.hover = false,
                WindowEvent::CloseRequested => self.toast_close(),
                WindowEvent::RedrawRequested => self.redraw(k),
                WindowEvent::Moved(p) => {
                    if let Some(w) = self.win_mut(k) {
                        w.pos = (p.x, p.y);
                    }
                }
                _ => {}
            }
            return;
        }
        match ev {
            WindowEvent::CloseRequested => {
                if k == Kind::Main {
                    self.act(Action::Close);
                } else {
                    self.user_close(k);
                }
            }
            WindowEvent::RedrawRequested => self.redraw(k),
            WindowEvent::Resized(s) => {
                if let Some(w) = self.win_mut(k) {
                    // El tamaño lo fijan las unidades del skin × z; un Resized distinto
                    // (tamaño por defecto al crear, gestor de ventanas) se corrige.
                    let (pw, ph) = w.phys();
                    if (s.width as i32, s.height as i32) != (pw, ph) {
                        let _ = w.window.request_inner_size(PhysicalSize::new(pw as u32, ph as u32));
                    }
                    if (w.cv.w, w.cv.h) != (pw, ph) {
                        w.cv.resize(pw, ph);
                    }
                    w.dirty = true;
                }
            }
            WindowEvent::Moved(p) => {
                if let Some(w) = self.win_mut(k) {
                    w.pos = (p.x, p.y);
                }
            }
            WindowEvent::Focused(f) => {
                if let Some(w) = self.win_mut(k) {
                    w.focused = f;
                }
                // El foco puede pasar entre el menú y su submenú: se cierra si no queda en
                // ninguno (`menu_timer`).
                if !f && matches!(k, Kind::Menu | Kind::SubMenu) {
                    self.menu_focus_lost();
                }
                self.mark(Kind::Main);
                self.mark(Kind::Eq);
                self.mark(Kind::Pl);
                self.mark(Kind::Info);
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if self.st.cfg.zoom == 0.0 {
                    self.rescale_all();
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_move(k, position.x as f32 / z, position.y as f32 / z);
                if k == Kind::Info {
                    self.info_cursor();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                let free = self.press.is_none();
                if let Some(w) = self.win_mut(k)
                    && free
                {
                    w.cursor = (-1.0, -1.0);
                    w.dirty = true;
                }
                if matches!(k, Kind::Menu | Kind::SubMenu) {
                    self.menu_left(k);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (state, button) {
                (ElementState::Pressed, MouseButton::Left) => self.mouse_down(k, false),
                (ElementState::Pressed, MouseButton::Right) => self.mouse_down(k, true),
                (ElementState::Released, MouseButton::Left) => self.mouse_up(k),
                _ => {}
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
                };
                self.wheel(k, d);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    if self.focus.is_some_and(|(fk, _)| fk == k) {
                        self.field_key(k, &event.logical_key, event.text.as_deref());
                    } else {
                        self.key(k, &event.logical_key);
                    }
                }
            }

            WindowEvent::DroppedFile(p) => {
                let n0 = self.st.pl.lock().unwrap().items.len();
                let empty = n0 == 0;
                if self.st.add_paths(vec![p]) > 0 && (empty || !self.st.playing()) && k != Kind::Pl {
                    self.st.play_index(n0);
                }
            }
            _ => {}
        }
        if self.quitting {
            el.exit();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(st) = &mut self.stats {
            *st.entry("about_to_wait".into()).or_default() += 1;
        }
        if self.quitting {
            el.exit();
            return;
        }
        // El tick (estado, animaciones) solo al vencer su plazo: los eventos intermedios
        // (ratón, redibujados) no lo adelantan; si no, redibujar → about_to_wait → tick
        // → redibujar giraría sin espera (medido: 94 % de un núcleo).
        let now = Instant::now();
        if now >= self.next_tick {
            self.anim = self.tick();
            // Minimizado (sin pantalla completa de la visualización): 10 ticks/s bastan para el
            // estado, la lista, los controles del sistema y el aviso.
            let fs = self.vis.status == kinamp_core::VisStatus::Fullscreen;
            let idle = self.player_hidden() && !fs;
            // Sin sonar ni nada en marcha: 10 Hz bastan (parpadeo de pausa, mensajes que caducan).
            let quiet = self.st.status.state != kinamp_engine::PlayState::Playing
                && self.st.msg.is_none()
                && self.radio.rx.is_none()
                && !self.radio.fm_scanning
                && !self.identifying()
                && !self.autoeq_busy()
                && !fs;
            let ms = if idle || quiet && !self.anim { 100 } else if self.anim { 16 } else { 33 };
            self.next_tick = (self.next_tick + Duration::from_millis(ms)).max(now);
        }
        let anim = self.anim;
        let menu_wake = self.menu_timer(now);
        if self.menu_pending {
            self.menu_pending = false;
            self.spawn_popup(el, Kind::Menu);
            self.menu_spawned();
        }
        if self.sub_pending {
            self.sub_pending = false;
            self.spawn_submenu(el);
        }
        if self.band_pending {
            self.band_pending = false;
            self.spawn_popup(el, Kind::Band);
        }
        if self.prefs_pending {
            self.prefs_pending = false;
            self.spawn_popup(el, Kind::Prefs);
        }
        if self.dlg_pending {
            self.dlg_pending = false;
            self.spawn_popup(el, Kind::PlugDlg);
        }
        if self.radio_pending {
            self.radio_pending = false;
            self.spawn_popup(el, Kind::Radio);
        }
        if self.tags_pending {
            self.tags_pending = false;
            self.spawn_popup(el, Kind::TagEd);
        }
        if self.about_pending {
            self.about_pending = false;
            self.spawn_popup(el, Kind::About);
        }
        if self.vis_pending {
            self.vis_pending = false;
            self.spawn_vis(el);
        }
        if self.info_pending {
            self.info_pending = false;
            self.spawn_info(el);
        }
        let toast_wake = match (self.toast_step(el), menu_wake) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.fm_poll();
        self.lib_poll();
        if self.radio.poll() {
            // Depuración: KINAMP_DEBUG_RADIO_CHECK comprueba las emisoras al llegar los resultados.
            if self.radio.rx.is_none() && self.radio.checking.1 == 0 && !self.radio.results.is_empty() && std::env::var_os("KINAMP_DEBUG_RADIO_CHECK").is_some() {
                self.radio_check();
            }
            // Depuración: KINAMP_DEBUG_RADIO_COPY=<n> copia la URL de la primera fila (n = 1) o
            // de las n primeras marcadas, al llegar los resultados.
            if let Some(n) = std::env::var("KINAMP_DEBUG_RADIO_COPY").ok().and_then(|v| v.parse::<usize>().ok())
                && self.radio.rx.is_none()
                && self.radio.sel.is_none()
                && !self.radio.results.is_empty()
            {
                let rows = self.radio.rows();
                self.radio.sel = rows.first().map(|r| r.st.url.clone());
                if n > 1 {
                    self.radio.marked = rows.iter().take(n).map(|r| r.st.url.clone()).collect();
                }
                self.radio.rows_cache = rows;
                self.radio_copy();
            }
            self.mark(Kind::Radio);
        }

        // Minimizado: solo el aviso y el menú (abierto desde la bandeja) se ven; el resto queda
        // marcado y se pinta al volver.
        let hidden = self.player_hidden();
        for w in self.wins.iter().flatten() {
            if hidden && !matches!(w.kind, Kind::Toast | Kind::Menu | Kind::SubMenu) {
                continue;
            }
            if (w.dirty || !w.damage.is_empty()) && (w.shown || matches!(w.kind, Kind::Menu | Kind::SubMenu | Kind::Band)) {
                w.window.request_redraw();
            }
        }
        if let Some(p) = self.shot.clone()
            && self.started.elapsed().as_millis() > std::env::var("KINAMP_SHOT_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(2500)

        {
            for k in [Kind::Main, Kind::Eq, Kind::Pl, Kind::Vis, Kind::Info, Kind::Band, Kind::Prefs, Kind::PlugDlg, Kind::Radio, Kind::TagEd, Kind::About, Kind::Menu, Kind::SubMenu, Kind::Toast] {
                self.redraw(k);
            }
            self.screenshot(&p);
            el.exit();
            return;
        }
        let period = if anim {
            Some(16)
        } else if self.st.playing() || self.st.msg.is_some() || self.shot.is_some() || self.radio.rx.is_some() || self.radio.fm_scanning || self.win(Kind::Vis).is_some() || self.identifying() || self.autoeq_busy() || self.info_waiting() || self.lib_side_waiting() {
            Some(33)
        } else {
            None
        };
        // El aviso despierta solo en sus fundidos (16 ms) y al vencer sus plazos.
        match (period, toast_wake) {
            (Some(_), w) => el.set_control_flow(ControlFlow::WaitUntil(w.map_or(self.next_tick, |w| w.min(self.next_tick)))),
            (None, w) => {
                // Reposo: sin temporizador; el próximo evento hará tick inmediato.
                self.next_tick = Instant::now();
                el.set_control_flow(w.map_or(ControlFlow::Wait, ControlFlow::WaitUntil))
            }
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(st) = &self.stats {
            let mut v: Vec<_> = st.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            let secs = self.started.elapsed().as_secs_f64();
            for (k, n) in v.iter().take(20) {
                eprintln!("{k}: {n} ({:.1}/s)", **n as f64 / secs);
            }
            self.vis_cost_report();
        }
        self.save_positions();
        if let Some(w) = self.win(Kind::Pl).filter(|_| !self.shaded(Kind::Pl)) {
            self.st.cfg.pl_size = [w.lw, w.lh];
        }
        // Termina el render de la visualización antes de salir (también lo haría el SO).
        self.vis = vis_win::VisUi::default();
        self.st.flush_eq(true);
        self.st.save_config();
        self.media.stop();
        self.st.engine.send(Command::Quit);
    }
}

#[cfg(windows)]
impl App {
    fn tray_tip(&self) -> String {
        let t = self.st.status.path.as_ref().map(|p| self.st.status.info.as_ref().map(|i| i.display_title(p)).unwrap_or_default());
        match t {
            Some(t) if !t.is_empty() => format!("Kinamp · {t}"),
            _ => "Kinamp".into(),
        }
    }

    fn tray_event(&mut self, e: tray::TrayEv) {
        match e {
            tray::TrayEv::Left => self.act(Action::Restore),
            tray::TrayEv::Right(x, y) => {
                self.last_screen = (x, y);
                let playing = self.st.playing();
                self.open_menu(vec![
                    MenuItem::header("Kinamp"),
                    MenuItem::new(tr("Restaurar"), Action::Restore),
                    MenuItem::sep(),
                    MenuItem::new(if playing { tr("Pausa") } else { tr("Reproducir") }, if playing { Action::Pause } else { Action::Play }),
                    MenuItem::new(tr("Detener"), Action::Stop),
                    MenuItem::new(tr("Anterior"), Action::Prev),
                    MenuItem::new(tr("Siguiente"), Action::Next),
                    MenuItem::sep(),
                    MenuItem::new(tr("Salir"), Action::Quit),
                ]);
            }
            tray::TrayEv::Recreate => {
                let tip = self.tray_tip();
                if let Some(t) = self.tray.as_mut() {
                    t.recreate(&tip);
                }
            }
        }
    }
}

/// `intro.mp3` junto al ejecutable (zip) o, compilando, en `assets/` del repositorio
/// (`target/<perfil>/kinamp` → `../../assets`).
fn intro_path() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    [dir.join("intro.mp3"), dir.join("../../assets/intro.mp3")].into_iter().find(|p| p.is_file())
}
