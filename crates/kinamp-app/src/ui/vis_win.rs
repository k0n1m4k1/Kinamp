//! Ventana acoplada de visualización (plugins `vis_*`; hoy `vis_avs`), como la del AVS de
//! Winamp: ventana del skin (marco de `gen.bmp` si el skin lo trae; si no, nativo), acoplable
//! a principal/EQ/playlist y redimensionable desde la esquina inferior derecha.
//!
//! Kinamp no dibuja la visualización: el plugin la recibe de su render (otro proceso, GPU) y
//! aquí solo se copia el último fotograma y se escala al lienzo (CPU, vecino más cercano). Si
//! el render falla, la ventana lo dice y un clic lo reinicia; el audio no se entera.
//!
//! Clic derecho (aquí o en la pantalla completa del render, que lo pide por la memoria
//! compartida): menú con los efectos y opciones del plugin. En pantalla completa la ventana
//! acoplada se oculta (no aporta nada) y vuelve al salir. Kinamp manda al plugin el título de
//! lo que suena para que los efectos lo integren.

use std::time::Instant;

use kinamp_core::{VisAudio, VisRequest, VisSession, VisStatus};

use super::genwin::{SK_BOTTOM, SK_LEFT, SK_RIGHT, SK_TOP};
use super::menu::MenuItem;
use super::{Action, App, Ctl, Kind};
use crate::config::{VIS_SIZE_DEFAULT, VIS_SIZE_MIN, config_dir};
use crate::defskin::PAL;
use crate::gfx::{Canvas, Rect, lerp_color};
use crate::i18n::tr;
use crate::trf;

/// Muestras de onda y bandas de espectro por bloque (las del protocolo de `vis_avs`).
const WAVE_N: usize = 576;
const SPEC_N: usize = 128;
/// Marco nativo (unidades): barra de título y borde.
const NT_TOP: i32 = 14;
const NT_EDGE: i32 = 3;
/// Esquina de redimensionado (unidades).
const GRIP: i32 = 10;

/// Acciones del menú contextual de la visualización.
#[derive(Clone, Debug)]
pub enum VisAct {
    Next,
    Prev,
    Random,
    Set(usize),
    /// Activa/desactiva el cambio automático de efecto.
    Auto,
    /// Marca/desmarca el efecto activo como favorito (F).
    Fav,
    /// «Solo favoritos» en siguiente/anterior/aleatorio/automático.
    OnlyFavs,
    /// Efecto nuevo con cada canción.
    OnTrack,
    /// Letra sobre la visualización (sí/no) y búsqueda en LRCLIB (sí/no).
    Lyrics,
    LyricsOnline,
    /// Desfase de la letra de la pista actual: +1 adelantar, −1 retrasar (0,5 s).
    LyricShift(i8),
    /// Modo del título (índice de las opciones del ajuste `title`).
    Title(usize),
    Fxaa,
    Fullscreen,
    Settings,
}

pub struct VisUi {
    session: Option<Box<dyn VisSession>>,
    /// Último `hidden` enviado a la sesión: Kinamp minimizado, o sin sonar desde hace 2 s
    /// (el render se congela en el último fotograma; en pantalla completa sigue).
    hidden: bool,
    /// Desde cuándo no suena (parado o en pausa).
    quiet_since: Option<Instant>,
    /// Última letra enviada a la sesión (línea actual y siguiente).
    lyric: Option<String>,
    pub status: VisStatus,
    /// Último fotograma recibido (0xAARRGGBB) y su tamaño/número.
    frame: Vec<u32>,
    fw: u32,
    fh: u32,
    fno: u64,
    wave: Vec<f32>,
    spec: Vec<f32>,
    /// Último tamaño/posición comunicado a la sesión.
    sent: (u32, u32, (i32, i32)),
    /// Medidas en el proceso de Kinamp: (µs de copia, fotogramas copiados, µs de escalado, dibujos).
    pub cost: (u64, u64, u64, u64),
    /// Último título enviado al plugin.
    title: Option<String>,
    /// Ventana acoplada oculta por estar el render en pantalla completa.
    hidden_fs: bool,
    /// Tempo estimado en directo (fuentes que no se pueden reabrir) y último BPM enviado.
    live: crate::tempo::LiveTempo,
    bpm_sent: Option<f64>,
}

impl Default for VisUi {
    fn default() -> Self {
        VisUi {
            session: None,
            status: VisStatus::Starting,
            frame: Vec::new(),
            fw: 0,
            fh: 0,
            fno: 0,
            wave: vec![0.0; WAVE_N],
            spec: Vec::with_capacity(SPEC_N),
            sent: (0, 0, (0, 0)),
            cost: (0, 0, 0, 0),
            title: None,
            hidden_fs: false,
            live: Default::default(),
            bpm_sent: None,
            hidden: false,
            quiet_since: None,
            lyric: None,
        }
    }
}

impl App {
    /// Muestra u oculta la ventana (Ctrl+Shift+K, menú, Preferencias).
    pub(super) fn toggle_vis(&mut self) {
        if self.win(Kind::Vis).is_some() {
            self.close_vis();
            self.st.cfg.vis_show = false;
            self.st.dirty_cfg = true;
            return;
        }
        if self.st.reg.active_vis().is_none() {
            self.st.msg(tr("VISUALIZACIÓN: PLUGIN VIS_AVS NO INSTALADO O DESACTIVADO"));
            return;
        }
        self.st.cfg.vis_show = true;
        self.st.dirty_cfg = true;
        self.vis_pending = true;
    }

    /// Cierra la ventana y termina la sesión (el render sale o se mata en ≤ 0,5 s).
    pub(super) fn close_vis(&mut self) {
        if let Some(w) = self.win(Kind::Vis) {
            self.st.cfg.vis_pos = Some([w.pos.0, w.pos.1]);
        }
        self.vis.session = None;
        self.vis.frame.clear();
        self.vis.fno = 0;
        self.vis.title = None;
        self.vis.hidden_fs = false;
        self.close_win(Kind::Vis);
    }

    pub(super) fn spawn_vis(&mut self, el: &winit::event_loop::ActiveEventLoop) {
        if self.win(Kind::Vis).is_some() || self.win(Kind::Main).is_none() {
            return;
        }
        let [lw, lh] = self.st.cfg.vis_size;
        let (lw, lh) = (lw.max(VIS_SIZE_MIN[0]), lh.max(VIS_SIZE_MIN[1]));
        let pos = match self.st.cfg.vis_pos {
            Some([x, y]) => (x, y),
            None => {
                let m = self.win(Kind::Main).unwrap();
                (m.pos.0 + m.phys().0, m.pos.1)
            }
        };
        self.create_win(el, Kind::Vis, lw, lh, pos, "Kinamp AVS");
        if self.st.cfg.always_on_top
            && let Some(w) = self.win(Kind::Vis)
        {
            w.window.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
        }
        self.vis_start();
        self.redraw(Kind::Vis);
        self.set_visible(Kind::Vis, true);
    }

    /// Área de la visualización (unidades) dentro del marco.
    fn vis_content(&self) -> Rect {
        let (w, h) = self.win(Kind::Vis).map(|w| (w.lw, w.lh)).unwrap_or((VIS_SIZE_DEFAULT[0], VIS_SIZE_DEFAULT[1]));
        if self.gen_skinned() {
            Rect::new(SK_LEFT, SK_TOP, w - SK_LEFT - SK_RIGHT, h - SK_TOP - SK_BOTTOM)
        } else {
            Rect::new(NT_EDGE, NT_TOP, w - 2 * NT_EDGE, h - NT_TOP - NT_EDGE)
        }
    }

    /// Tamaño del área en px físicos y posición de la ventana en pantalla.
    fn vis_geometry(&self) -> (u32, u32, (i32, i32)) {
        let r = self.vis_content().scale(self.z);
        let pos = self.win(Kind::Vis).map(|w| w.pos).unwrap_or_default();
        (r.w.max(1) as u32, r.h.max(1) as u32, pos)
    }

    fn vis_start(&mut self) {
        self.vis.session = None;
        self.vis.fno = 0;
        self.vis.title = None;
        self.vis.hidden = false;
        self.vis.lyric = None;
        let Some(p) = self.st.reg.active_vis() else {
            self.vis.status = VisStatus::Unavailable(tr("plugin de visualización desactivado").into());
            return;
        };
        let (width, height, screen_pos) = self.vis_geometry();
        let req = VisRequest { plugin_dir: crate::extplug::plugin_dir(), config_dir: Some(config_dir()), width, height, screen_pos };
        self.vis.sent = (width, height, screen_pos);
        match p.start(&req) {
            Ok(s) => {
                self.vis.session = Some(s);
                self.vis.status = VisStatus::Starting;
            }
            Err(e) => self.vis.status = VisStatus::Unavailable(e.0),
        }
    }

    fn vis_restart(&mut self) {
        self.vis.fno = 0;
        self.vis.frame.clear();
        match self.vis.session.as_mut() {
            Some(s) => {
                if let Err(e) = s.restart() {
                    self.vis.status = VisStatus::Unavailable(e.0);
                } else {
                    self.vis.status = VisStatus::Starting;
                }
            }
            None => self.vis_start(),
        }
        self.mark(Kind::Vis);
    }

    /// BPM de lo que suena, si se conoce.
    fn vis_bpm(&mut self) -> Option<f64> {
        if !self.st.playing() {
            return None;
        }
        let path = self.st.status.path.clone()?;
        if crate::tempo::analyzable(&path) {
            let icfg = self.st.input_cfg.lock().unwrap().clone();
            self.st.tempo.request(&path, &self.st.reg, icfg);
            return self.st.tempo.get(&path);
        }
        {
            let tap = self.st.engine.tap().lock().unwrap();
            self.vis.live.feed(&tap, &path);
        }
        self.vis.live.poll();
        self.vis.live.bpm()
    }

    /// Un paso por tick de la UI con la ventana abierta: geometría, audio, estado y fotograma.
    pub(super) fn vis_tick(&mut self) {
        if self.win(Kind::Vis).is_none() {
            return;
        }
        let geo = self.vis_geometry();
        let playing = {
            let v = &mut self.vis;
            self.st.vis_audio(&mut v.wave, &mut v.spec, SPEC_N)
        };
        let quiet = if self.st.status.state == kinamp_engine::PlayState::Playing {
            self.vis.quiet_since = None;
            false
        } else {
            self.vis.quiet_since.get_or_insert_with(Instant::now).elapsed().as_secs_f32() > 2.0
        };
        let hidden = self.player_hidden() || quiet;
        let lyric = self.lyric_text();
        let v = &mut self.vis;
        let Some(s) = v.session.as_mut() else { return };
        if v.lyric.as_deref() != Some(lyric.as_str()) {
            let _ = s.command("lyric", &lyric);
            v.lyric = Some(lyric);
        }
        if hidden != v.hidden {
            v.hidden = hidden;
            let _ = s.command("hidden", if hidden { "1" } else { "0" });
        }
        if geo != v.sent {
            v.sent = geo;
            s.resize(geo.0, geo.1, geo.2);
        }
        let empty: [f32; 0] = [];
        let audio = match playing {
            Some(rate) => VisAudio { rate, playing: true, wave: &v.wave, spectrum: &v.spec },
            None => VisAudio { rate: 0, playing: false, wave: &empty, spectrum: &empty },
        };
        s.push_audio(&audio);
        let st = s.status();
        let dirty = st != v.status;
        v.status = st;
        let t = Instant::now();
        let mut fresh = false;
        if let Some(f) = s.frame(v.fno, &mut v.frame) {
            v.cost.0 += t.elapsed().as_micros() as u64;
            v.cost.1 += 1;
            let resized = (v.fw, v.fh) != (f.width, f.height);
            (v.fw, v.fh, v.fno) = (f.width, f.height, f.number);
            fresh = !resized;
            if resized {
                self.mark(Kind::Vis);
            }
        }
        if dirty {
            self.mark(Kind::Vis);
        } else if fresh {
            // Solo la imagen: ni el marco se repinta ni se presenta la ventana entera.
            let area = self.vis_content();
            self.mark_rect(Kind::Vis, area);
        }
        // Pantalla completa: la ventana acoplada sobra; vuelve al salir.
        let fs = self.vis.status == VisStatus::Fullscreen;
        if fs != self.vis.hidden_fs {
            self.vis.hidden_fs = fs;
            self.set_visible(Kind::Vis, !fs);
        }
        // Tempo para que los efectos vayan a ritmo: de la pista (análisis en segundo plano) o,
        // en radios/Spotify/FM, estimado en directo con los últimos segundos del tap.
        let bpm = self.vis_bpm();
        if bpm != self.vis.bpm_sent
            && let Some(s) = self.vis.session.as_mut()
        {
            let _ = s.command("bpm", &bpm.map(|b| format!("{b:.2}")).unwrap_or_else(|| "0".into()));
            self.vis.bpm_sent = bpm;
        }
        // Título de lo que suena (vacío parado).
        let title = if self.st.playing() {
            let p = self.st.pl.lock().unwrap();
            p.current.and_then(|i| p.items.get(i)).map(|e| e.title.clone()).unwrap_or_default()
        } else {
            String::new()
        };
        if self.vis.title.as_ref() != Some(&title)
            && let Some(s) = self.vis.session.as_mut()
        {
            let _ = s.command("title", &title);
            self.vis.title = Some(title);
        }
        // Depuración: KINAMP_DEBUG_MENU=vis abre este menú en cuanto hay imagen (capturas).
        static DEBUG_ENV: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        static DEBUG_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if self.vis.status == VisStatus::Running
            && *DEBUG_ENV.get_or_init(|| std::env::var_os("KINAMP_DEBUG_MENU").is_some_and(|v| v == "vis"))
            && !DEBUG_MENU.swap(true, std::sync::atomic::Ordering::Relaxed)
            && let Some(w) = self.win(Kind::Vis)
        {
            self.last_screen = (w.pos.0 + w.cv.w / 3, w.pos.1 + 30);
            self.vis_menu();
        }
        // Peticiones del render (pantalla completa: clic derecho y teclas).
        let poll = self.vis.session.as_mut().and_then(|s| s.command("poll", "").ok()).unwrap_or_default();
        let mut it = poll.split_whitespace();
        match it.next() {
            Some("menu") => {
                let x = it.next().and_then(|v| v.parse().ok()).unwrap_or(self.last_screen.0);
                let y = it.next().and_then(|v| v.parse().ok()).unwrap_or(self.last_screen.1);
                self.last_screen = (x, y);
                self.vis_menu();
            }
            Some("next") => self.vis_act(VisAct::Next),
            Some("prev") => self.vis_act(VisAct::Prev),
            Some("random") => self.vis_act(VisAct::Random),
            Some("fav") => self.vis_act(VisAct::Fav),
            Some("lyric_earlier") => self.vis_act(VisAct::LyricShift(1)),
            Some("lyric_later") => self.vis_act(VisAct::LyricShift(-1)),
            _ => {}
        }
    }

    /// Valor de un ajuste del plugin de visualización activo (guardado o por defecto) y sus
    /// opciones si es una lista.
    fn vis_setting(&self, key: &str) -> (String, Vec<String>) {
        let Some(p) = self.st.reg.active_vis() else { return (String::new(), Vec::new()) };
        let def = p.settings().into_iter().find(|d| d.key == key);
        let opts = match def.as_ref().map(|d| &d.kind) {
            Some(kinamp_core::SettingKind::Choice(o)) => o.clone(),
            _ => Vec::new(),
        };
        let v = self.st.cfg.plugin_settings.get(p.id()).and_then(|m| m.get(key)).cloned().or_else(|| def.map(|d| d.default)).unwrap_or_default();
        (v, opts)
    }

    /// Guarda y aplica un ajuste del plugin de visualización activo.
    fn vis_set(&mut self, key: &str, v: String) {
        if let Some(id) = self.st.reg.active_vis().map(|p| p.id()) {
            self.set_setting(id, key, v);
        }
    }

    /// Menú contextual (clic derecho en la ventana o en la pantalla completa).
    pub(super) fn vis_menu(&mut self) {
        if self.st.reg.active_vis().is_none() {
            return;
        }
        let names: Vec<String> = self.vis.session.as_mut().and_then(|s| s.command("effects", "").ok()).map(|t| t.lines().map(String::from).collect()).unwrap_or_default();
        let cur: Option<usize> = self.vis.session.as_mut().and_then(|s| s.command("effect", "").ok()).and_then(|t| t.trim().parse().ok());
        let (auto, _) = self.vis_setting("auto");
        let (secs, _) = self.vis_setting("auto_secs");
        let (title, title_opts) = self.vis_setting("title");
        let (fxaa, _) = self.vis_setting("fxaa");
        let favs: Vec<String> = self.vis_setting("favs").0.split(';').filter(|s| !s.is_empty()).map(String::from).collect();
        let only_favs = self.vis_setting("only_favs").0 == "true";
        let on_track = self.vis_setting("on_track").0 == "true";
        let fs = self.vis.status == VisStatus::Fullscreen;
        let head = match cur.and_then(|i| names.get(i)) {
            Some(n) => format!("AVS · {}", tr(n)),
            None => "AVS".into(),
        };
        let mut v = vec![MenuItem::header(&head)];
        if !names.is_empty() {
            v.push(MenuItem::new(tr("Siguiente efecto\tEspacio"), Action::Vis(VisAct::Next)));
            v.push(MenuItem::new(tr("Efecto anterior\tRetroceso"), Action::Vis(VisAct::Prev)));
            v.push(MenuItem::new(tr("Efecto aleatorio\tR"), Action::Vis(VisAct::Random)));
            let cur_fav = cur.and_then(|i| names.get(i)).is_some_and(|n| favs.contains(n));
            v.push(MenuItem::check(tr("Favorito (♥)\tF"), cur_fav, Action::Vis(VisAct::Fav)));
            v.push(MenuItem::sep());
            // Orden alfabético del nombre mostrado (sin distinguir acentos ni mayúsculas); el
            // índice sigue siendo el del efecto.
            let fold = |s: &str| -> String {
                s.to_lowercase()
                    .chars()
                    .map(|c| match c {
                        'á' | 'à' | 'ä' | 'â' => 'a',
                        'é' | 'è' | 'ë' | 'ê' => 'e',
                        'í' | 'ì' | 'ï' | 'î' => 'i',
                        'ó' | 'ò' | 'ö' | 'ô' => 'o',
                        'ú' | 'ù' | 'ü' | 'û' => 'u',
                        'ñ' => 'n',
                        c => c,
                    })
                    .collect()
            };
            // Submenús: la lista de efectos (larga), el cambio de efecto, letras y título; el
            // menú principal queda corto y cabe en pantallas pequeñas.
            let mut order: Vec<(usize, &String)> = names.iter().enumerate().collect();
            order.sort_by_cached_key(|(_, n)| fold(tr(n)));
            let mut fx = Vec::with_capacity(order.len());
            for (i, n) in order {
                let l = if favs.contains(n) { format!("{}  ♥", tr(n)) } else { tr(n).to_string() };
                fx.push(MenuItem::check(&l, cur == Some(i), Action::Vis(VisAct::Set(i))));
            }
            v.push(MenuItem::submenu(&trf!("Efectos ({})", names.len()), fx));
            let nf = favs.len();
            let ol = if nf == 0 { tr("Solo favoritos (marque alguno con F)").to_string() } else { trf!("Solo favoritos ({})", nf) };
            v.push(MenuItem::submenu(
                tr("Cambio de efecto"),
                vec![
                    MenuItem::check(&ol, only_favs, Action::Vis(VisAct::OnlyFavs)),
                    MenuItem::check(tr("Efecto nuevo con cada canción"), on_track, Action::Vis(VisAct::OnTrack)),
                    MenuItem::check(&trf!("Cambio automático cada {} s", secs), auto == "true", Action::Vis(VisAct::Auto)),
                ],
            ));
            let mut ly = vec![
                MenuItem::header(&self.lyric_status()),
                MenuItem::check(tr("Mostrar la letra"), self.st.cfg.lyrics, Action::Vis(VisAct::Lyrics)),
                MenuItem::check(tr("Buscar letras en LRCLIB (Internet)"), self.st.cfg.lyrics_online, Action::Vis(VisAct::LyricsOnline)),
            ];
            if self.current_lyrics().is_some_and(|l| l.synced) {
                ly.push(MenuItem::new(tr("Letra: adelantar 0,5 s\t["), Action::Vis(VisAct::LyricShift(1))));
                ly.push(MenuItem::new(tr("Letra: retrasar 0,5 s\t]"), Action::Vis(VisAct::LyricShift(-1))));
            }
            v.push(MenuItem::submenu(tr("Letra"), ly));
            let labels = [tr("Título: nunca"), tr("Título: al cambiar de tema"), tr("Título: siempre")];
            let mut ti = Vec::new();
            for (i, o) in title_opts.iter().enumerate() {
                let l = labels.get(i).map(|s| s.to_string()).unwrap_or_else(|| trf!("Título: {}", tr(o)));
                ti.push(MenuItem::check(&l, title == *o, Action::Vis(VisAct::Title(i))));
            }
            v.push(MenuItem::submenu(tr("Título de lo que suena"), ti));
            v.push(MenuItem::sep());
        }
        v.push(MenuItem::check(tr("Pantalla completa\tF11"), fs, Action::Vis(VisAct::Fullscreen)));
        v.push(MenuItem::check(tr("Siempre encima (todas las ventanas)"), self.st.cfg.always_on_top, Action::AlwaysOnTop));
        v.push(MenuItem::check(tr("Suavizado FXAA"), fxaa == "true", Action::Vis(VisAct::Fxaa)));
        v.push(MenuItem::sep());
        v.push(MenuItem::new(tr("Configuración de la visualización…"), Action::Vis(VisAct::Settings)));
        v.push(MenuItem::new(tr("Cerrar la visualización\tCtrl+Shift+K"), Action::ToggleVis));
        self.open_menu(v);
    }

    pub(super) fn vis_act(&mut self, a: VisAct) {
        let step = |s: &mut Box<dyn VisSession>, cmd: &str, arg: &str| s.command(cmd, arg).ok();
        let name = match &a {
            VisAct::Next => self.vis.session.as_mut().and_then(|s| step(s, "next", "")),
            VisAct::Prev => self.vis.session.as_mut().and_then(|s| step(s, "prev", "")),
            VisAct::Random => self.vis.session.as_mut().and_then(|s| step(s, "random", "")),
            VisAct::Set(i) => self.vis.session.as_mut().and_then(|s| step(s, "set", &i.to_string())),
            VisAct::Auto => {
                let on = self.vis_setting("auto").0 == "true";
                self.vis_set("auto", (!on).to_string());
                None
            }
            VisAct::Lyrics => {
                self.st.cfg.lyrics = !self.st.cfg.lyrics;
                self.st.dirty_cfg = true;
                None
            }
            VisAct::LyricsOnline => {
                self.st.cfg.lyrics_online = !self.st.cfg.lyrics_online;
                self.st.dirty_cfg = true;
                // Las «no encontradas» sin conexión se vuelven a buscar.
                self.lyrics.cache.retain(|_, l| l.is_some());
                None
            }
            VisAct::LyricShift(d) => {
                if let Some(p) = self.st.status.path.clone() {
                    let v = self.lyrics.nudge(&p, *d as f64 * 0.5);
                    self.st.msg(crate::i18n::decimal_comma(trf!("LETRA: DESFASE {:+.1} S", v)));
                }
                None
            }
            VisAct::OnlyFavs | VisAct::OnTrack => {
                let k = if matches!(a, VisAct::OnlyFavs) { "only_favs" } else { "on_track" };
                let on = self.vis_setting(k).0 == "true";
                self.vis_set(k, (!on).to_string());
                None
            }
            VisAct::Fav => {
                let r = self.vis.session.as_mut().map(|s| (s.command("fav", ""), s.command("effect", ""), s.command("effects", "")));
                if let Some((Ok(favs), Ok(cur), Ok(names))) = r {
                    let n = cur.trim().parse::<usize>().ok().and_then(|i| names.lines().nth(i).map(String::from)).unwrap_or_default();
                    let on = favs.split(';').any(|f| f == n);
                    self.vis_set("favs", favs);
                    self.st.msg(if on { trf!("AVS FAVORITO: {}", tr(&n).to_uppercase()) } else { trf!("AVS NO FAVORITO: {}", tr(&n).to_uppercase()) });
                }
                None
            }
            VisAct::Title(i) => {
                if let Some(o) = self.vis_setting("title").1.get(*i).cloned() {
                    self.vis_set("title", o);
                }
                None
            }
            VisAct::Fxaa => {
                let on = self.vis_setting("fxaa").0 == "true";
                self.vis_set("fxaa", (!on).to_string());
                None
            }
            VisAct::Fullscreen => {
                self.vis_fullscreen();
                None
            }
            VisAct::Settings => {
                let id = self.st.reg.active_vis().map(|p| p.id());
                if let Some(i) = id.and_then(|id| self.st.reg.vis.iter().position(|p| p.id() == id)) {
                    self.prefs.dlg = Some((false, i));
                    self.prefs.dlg_vis = true;
                    self.prefs.dlg_misc = false;
                    self.close_win(Kind::PlugDlg);
                    self.dlg_pending = true;
                }
                None
            }
        };
        // Efecto elegido a mano: se recuerda (el automático no) y se anuncia.
        if let Some(n) = name {
            self.vis_set("effect", n.clone());
            self.st.msg(format!("AVS: {}", tr(&n).to_uppercase()));
        }
    }

    pub(super) fn vis_hit(&self, x: f32, y: f32) -> Ctl {
        let Some(w) = self.win(Kind::Vis) else { return Ctl::None };
        let (lw, lh) = (w.lw as f32, w.lh as f32);
        if x >= lw - 14.0 && y < 14.0 {
            return Ctl::VisClose;
        }
        if x >= lw - GRIP as f32 && y >= lh - GRIP as f32 {
            return Ctl::VisResize;
        }
        if self.vis_content().contains(x as i32, y as i32) {
            return Ctl::VisArea;
        }
        Ctl::Move
    }

    pub(super) fn vis_press(&mut self, ctl: Ctl, x: f32, y: f32, dbl: bool) {
        match ctl {
            Ctl::VisResize => {
                if let Some(w) = self.win(Kind::Vis) {
                    let (lw, lh) = (w.lw as f32, w.lh as f32);
                    self.set_press_vals((lw - x) as f64, (lh - y) as f64);
                }
            }
            Ctl::VisArea if dbl => self.vis_fullscreen(),
            _ => {}
        }
    }

    pub(super) fn vis_drag(&mut self, ctl: Ctl, x: f32, y: f32) {
        if ctl != Ctl::VisResize {
            return;
        }
        let (_, _, ox, oy) = self.press_vals();
        let lw = ((x + ox as f32).round() as i32).max(VIS_SIZE_MIN[0]);
        let lh = ((y + oy as f32).round() as i32).max(VIS_SIZE_MIN[1]);
        self.resize_win(Kind::Vis, lw, lh);
        self.st.cfg.vis_size = [lw, lh];
        self.st.dirty_cfg = true;
    }

    pub(super) fn vis_release(&mut self, ctl: Ctl, inside: bool, moved: bool) {
        match ctl {
            Ctl::VisClose if inside => self.toggle_vis(),
            Ctl::VisArea if inside && !moved && matches!(self.vis.status, VisStatus::Stopped(_) | VisStatus::Unavailable(_)) => self.vis_restart(),
            _ => {}
        }
    }

    /// Doble clic o F11: el render abre (o cierra) su ventana de pantalla completa.
    pub(super) fn vis_fullscreen(&mut self) {
        match &self.vis.status {
            VisStatus::Running | VisStatus::Fullscreen | VisStatus::Starting => {
                if let Some(s) = self.vis.session.as_mut() {
                    s.toggle_fullscreen();
                }
            }
            _ => {}
        }
    }

    /// El skin trae `gen.bmp`/`genex.bmp`: marco de Winamp (como el AVS original).
    fn gen_skinned(&self) -> bool {
        self.gen_src.is_some()
    }

    pub(super) fn draw_vis_win(&mut self, cv: &mut Canvas) {
        let Some(w) = self.win(Kind::Vis) else { return };
        let (lw, lh, z, focused, cursor) = (w.lw, w.lh, w.zs, w.focused, w.cursor);
        // gen_frame registra su botón de cerrar en las regiones de diálogos: no acumularlas.
        self.prefs.hits.retain(|h| h.0 != Kind::Vis);
        if self.gen_skinned() {
            self.gen_frame(cv, Kind::Vis, "AVS", z, lw, lh);
        } else {
            self.native_vis_frame(cv, lw, z, focused);
        }
        let area = self.vis_content();
        let ar = area.scale(z);
        let v = &self.vis;
        let showing = matches!(v.status, VisStatus::Running | VisStatus::Starting) && v.fw > 0 && v.fh > 0 && v.frame.len() == (v.fw * v.fh) as usize;
        if showing {
            let t = Instant::now();
            blit_scaled(cv, ar, &v.frame, v.fw as i32, v.fh as i32);
            self.vis.cost.2 += t.elapsed().as_micros() as u64;
            self.vis.cost.3 += 1;
        } else {
            cv.fill(ar, PAL.lcd);
            let (l1, l2) = match &self.vis.status {
                VisStatus::Starting => (tr("Iniciando visualización…").to_string(), String::new()),
                VisStatus::Running => (tr("Esperando fotogramas…").to_string(), String::new()),
                VisStatus::Fullscreen => (tr("En pantalla completa").to_string(), tr("Doble clic, F11 o Esc en ella para volver").to_string()),
                VisStatus::Unavailable(e) => (tr("Visualización no disponible · clic para reintentar").to_string(), tr(e).to_string()),
                VisStatus::Stopped(e) => (tr("Visualización detenida · clic para reiniciar").to_string(), tr(e).to_string()),
            };
            let maxw = (area.w - 8) as f32;
            let l1 = self.ellipsize_px(&l1, maxw, z, 8.0);
            let l2 = self.ellipsize_px(&l2, maxw, z, 7.0);
            let cy = area.y + area.h / 2;
            self.label_sz(cv, &l1, area.x + 4, cy - 12, 12, z, PAL.lcd_text, 8.0);
            self.label_sz(cv, &l2, area.x + 4, cy + 1, 12, z, lerp_color(PAL.lcd_text, PAL.lcd, 0.4), 7.0);
        }
        // Ayuda de los controles del marco (solo cerrar y redimensionar: sobre la imagen, nada).
        let tip = match self.vis_hit(cursor.0, cursor.1) {
            _ if cursor.0 < 0.0 || self.press.is_some() => None,
            Ctl::VisClose => Some(tr("Cerrar la visualización (Ctrl+Shift+K)")),
            Ctl::VisResize => Some(tr("Arrastrar para cambiar el tamaño")),
            _ => None,
        };
        if let Some(t) = tip {
            self.vis_tip(cv, t, cursor, z, (lw, lh));
        }
    }

    fn native_vis_frame(&mut self, cv: &mut Canvas, w: i32, z: f32, focused: bool) {
        cv.clear(PAL.panel_bot);
        cv.fill(Rect::new(0, 0, w, NT_TOP).scale(z), PAL.panel_top);
        let t = z.round().max(1.0) as i32;
        let (pw, ph) = (cv.w, cv.h);
        cv.fill(Rect::new(0, 0, pw, t), PAL.edge_hi);
        cv.fill(Rect::new(0, 0, t, ph), PAL.edge_hi);
        cv.fill(Rect::new(0, ph - t, pw, t), PAL.edge_lo);
        cv.fill(Rect::new(pw - t, 0, t, ph), PAL.edge_lo);
        let title = "AVS";
        let tw = self.text_w(title, z, 8.0);
        self.label_sz(cv, title, (w - tw) / 2, 0, NT_TOP, z, if focused { PAL.title_on } else { PAL.title_off }, 8.0);
        // Cerrar (×) y agarre de redimensionado.
        let c = Rect::new(w - 11, 3, 8, 8).scale(z);
        let (x0, y0, x1, y1) = (c.x as f32, c.y as f32, (c.x + c.w) as f32, (c.y + c.h) as f32);
        for o in 0..t {
            let o = o as f32;
            cv.line(x0 + o, y0, x1 + o, y1, PAL.btn_text);
            cv.line(x0 + o, y1, x1 + o, y0, PAL.btn_text);
        }
        for k in 1..=3 {
            let d = (k * 3) as f32 * z;
            cv.line(pw as f32 - d, ph as f32 - 1.0, pw as f32 - 1.0, ph as f32 - d, PAL.edge_hi);
        }
    }

    fn vis_tip(&mut self, cv: &mut Canvas, t: &str, cur: (f32, f32), z: f32, win: (i32, i32)) {
        let tw = self.text_w(t, z, 7.0);
        let (bw, bh) = (tw + 6, 11);
        let x = (cur.0 as i32 - bw).max(1).min(win.0 - bw - 1);
        let y = if cur.1 as i32 + 14 + bh <= win.1 { cur.1 as i32 + 14 } else { (cur.1 as i32 - bh - 4).max(1) };
        let r = Rect::new(x, y, bw, bh);
        cv.fill(r.scale(z), PAL.edge_lo);
        cv.fill(r.shrink(1).scale(z), PAL.panel_top);
        self.label_sz(cv, t, x + 3, y, bh, z, PAL.btn_text, 7.0);
    }

    fn ellipsize_px(&mut self, s: &str, max_w: f32, z: f32, sz: f32) -> String {
        match self.font.as_mut() {
            Some(f) => f.ellipsize(s, sz * z, max_w * z),
            None => s.into(),
        }
    }

    /// Resumen de las medidas (con `KINAMP_TIMING`).
    pub(super) fn vis_cost_report(&self) {
        let (cu, cn, bu, bn) = self.vis.cost;
        if cn + bn > 0 {
            eprintln!(
                "vis: copia memoria compartida → Kinamp {:.1} µs/fotograma ({cn} fotogramas, {}×{} px); escalado al lienzo {:.1} µs/dibujo ({bn} dibujos)",
                cu as f64 / cn.max(1) as f64,
                self.vis.fw,
                self.vis.fh,
                bu as f64 / bn.max(1) as f64
            );
        }
    }
}

/// Escala `src` (`sw`×`sh`) a `dst` del lienzo, vecino más cercano (sin alfa).
fn blit_scaled(cv: &mut Canvas, dst: Rect, src: &[u32], sw: i32, sh: i32) {
    let x0 = dst.x.max(0);
    let y0 = dst.y.max(0);
    let x1 = (dst.x + dst.w).min(cv.w);
    let y1 = (dst.y + dst.h).min(cv.h);
    if x1 <= x0 || y1 <= y0 || dst.w <= 0 || dst.h <= 0 {
        return;
    }
    let xs: Vec<usize> = (x0..x1).map(|x| (((x - dst.x) as i64 * sw as i64 / dst.w as i64) as i32).clamp(0, sw - 1) as usize).collect();
    for y in y0..y1 {
        let sy = (((y - dst.y) as i64 * sh as i64 / dst.h as i64) as i32).clamp(0, sh - 1) as usize;
        let srow = &src[sy * sw as usize..(sy + 1) * sw as usize];
        let drow = &mut cv.px[(y * cv.w + x0) as usize..(y * cv.w + x1) as usize];
        for (d, &sx) in drow.iter_mut().zip(&xs) {
            *d = srow[sx] | 0xFF00_0000;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blit_scales_nearest_and_clips() {
        let mut cv = Canvas::new(6, 4);
        // 2×2 → 4×2 en (1,1): cada píxel se duplica en horizontal.
        blit_scaled(&mut cv, Rect::new(1, 1, 4, 2), &[1, 2, 3, 4], 2, 2);
        let row = |y: i32| cv.px[(y * 6) as usize..(y * 6 + 6) as usize].iter().map(|p| p & 0xFF).collect::<Vec<_>>();
        assert_eq!(row(0), [0, 0, 0, 0, 0, 0]);
        assert_eq!(row(1), [0, 1, 1, 2, 2, 0]);
        assert_eq!(row(2), [0, 3, 3, 4, 4, 0]);
        // Destino que se sale del lienzo: se recorta sin pánico.
        blit_scaled(&mut cv, Rect::new(4, 3, 10, 10), &[9], 1, 1);
        assert_eq!(cv.px[(3 * 6 + 5) as usize] & 0xFF, 9);
    }
}

impl App {
    /// Consulta de letra para lo que suena (`None`: parado o en directo).
    fn lyric_query(&self) -> Option<crate::lyrics::Query> {
        if self.st.status.state == kinamp_engine::PlayState::Stopped {
            return None;
        }
        let path = self.st.status.path.clone()?;
        let def = kinamp_core::TrackInfo::default();
        let info = self.st.status.info.as_ref().unwrap_or(&def);
        if kinamp_core::is_url(&path) && info.duration.is_none() {
            return None;
        }
        let ne = |s: &Option<String>| s.as_ref().map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
        let (mut title, mut artist) = (ne(&info.title).unwrap_or_default(), ne(&info.artist).or(ne(&info.album_artist)).unwrap_or_default());
        // Sin etiquetas: «Artista - Título» del nombre del fichero.
        if title.is_empty() {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            match stem.split_once(" - ") {
                Some((a, t)) if artist.is_empty() => (artist, title) = (a.trim().into(), t.trim().into()),
                _ => title = stem,
            }
        }
        Some(crate::lyrics::Query { path, title, artist, album: ne(&info.album).unwrap_or_default(), duration: info.duration, online: self.st.cfg.lyrics_online, force: false })
    }

    /// Letra ya conocida de lo que suena (sin lanzar búsquedas).
    fn current_lyrics(&self) -> Option<std::sync::Arc<crate::lyrics::Lyrics>> {
        let p = self.st.status.path.as_ref()?;
        self.lyrics.cache.get(p).cloned().flatten()
    }

    /// Texto para el render: línea actual y siguiente, o vacío.
    fn lyric_text(&mut self) -> String {
        if !self.st.cfg.lyrics {
            return String::new();
        }
        let Some(q) = self.lyric_query() else { return String::new() };
        let off = self.lyrics.offset(&q.path);
        match self.lyrics.get(q) {
            Some(Some(l)) => l.display_at(self.st.status.position + off),
            _ => String::new(),
        }
    }

    /// Rótulo de estado de la letra para el menú.
    fn lyric_status(&self) -> String {
        if self.lyric_query().is_none() {
            return tr("Letra: nada sonando (o radio en directo)").into();
        }
        let p = self.st.status.path.clone().unwrap_or_default();
        match self.lyrics.cache.get(&p) {
            None => tr("Letra: buscando…").into(),
            Some(None) => tr("Letra: no encontrada").into(),
            Some(Some(l)) if !l.synced => trf!("Letra: sin tiempos ({}), no se muestra", tr(l.source)),
            Some(Some(l)) => {
                let o = self.lyrics.offset(&p);
                if o == 0.0 { trf!("Letra: {}", tr(l.source)) } else { crate::i18n::decimal_comma(trf!("Letra: {} · desfase {:+.1} s", tr(l.source), o)) }
            }
        }
    }
}
