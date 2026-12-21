//! Estado del reproductor independiente de las ventanas: motor, playlist,
//! configuración, analizador y animaciones de valores.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use kinamp_core::{InputConfig, PluginRegistry};
use kinamp_dsp::EqParams;
use kinamp_dsp::analyzer::Analyzer;
use kinamp_engine::{Command, Engine, EngineConfig, Event, PlayState, Status};

use crate::config::Config;

use crate::playlist::{InfoLoader, Playlist, expand};
use crate::i18n::tr;
use crate::trf;

/// Valor con seguimiento exponencial (τ ≈ 40 ms): animación de sliders.
#[derive(Clone, Copy, Debug)]
pub struct Smooth {
    pub v: f32,
    pub t: f32,
}

impl Smooth {
    pub fn new(v: f32) -> Smooth {
        Smooth { v, t: v }
    }
    pub fn set(&mut self, t: f32) {
        self.t = t;
    }
    /// Salta sin animar (arrastre directo).
    pub fn snap(&mut self, t: f32) {
        self.t = t;
        self.v = t;
    }
    /// `true` mientras se mueve.
    pub fn step(&mut self, dt: f32) -> bool {
        if (self.t - self.v).abs() < 1e-4 {
            self.v = self.t;
            return false;
        }
        self.v += (self.t - self.v) * (1.0 - (-dt * 25.0).exp());
        true
    }
}

pub const VIS_BARS: usize = 19;
/// Rango de los sliders clásicos del EQ (±12 dB, el del sprite).
pub const EQ_SLIDER_DB: f64 = 12.0;

pub struct State {
    pub cfg: Config,
    pub reg: PluginRegistry,
    pub engine: Engine,

    events: Receiver<Event>,
    pub pl: Arc<Mutex<Playlist>>,
    pub info: InfoLoader,
    pub input_cfg: Arc<Mutex<InputConfig>>,
    pub status: Status,
    analyzer: Analyzer,
    tap_buf: Vec<f32>,
    pub bars: [f32; VIS_BARS],
    pub peaks: [f32; VIS_BARS],
    pub osc: Vec<f32>,
    /// Desplazamiento del marquee en unidades lógicas.
    pub marquee: f32,
    pub msg: Option<(String, Instant)>,
    pub vol: Smooth,
    pub bal: Smooth,
    /// Preamp + 10 sliders, en dB.
    pub eq_sl: [Smooth; 11],
    pub pos_disp: Smooth,
    pub eq_pending: bool,
    pub eq_sent: Instant,
    pub dirty_cfg: bool,
    pub last_save: Instant,
    pub pl_scroll: Smooth,
    pub anchor: Option<usize>,
    /// Una pista cambió: la playlist debe redibujarse.
    pub pl_changed: bool,
    /// Cambios de pista/título para el aviso emergente (los consume la UI en cada vuelta).
    pub toast_ev: Vec<ToastEv>,
    pub errors: Vec<String>,
    pub tempo: crate::tempo::TempoService,
    pub loud: crate::loudness::LoudnessCache,
    /// Listas/álbumes de plugins (Spotify…) que se despliegan en un hilo (red).
    expand_tx: std::sync::mpsc::Sender<Expanded>,
    expand_rx: Receiver<Expanded>,
    pub wake: Arc<Mutex<Box<dyn Fn() + Send>>>,
    /// Último título en vivo (ICY, RadioText) de la emisora que suena.
    pub live_title: Option<(PathBuf, String)>,
    /// Pista pedida que el motor aún está abriendo.
    pub opening: Option<PathBuf>,
    /// Última pista que se intentó poner en esta sesión.
    pub last_play: Option<PathBuf>,
    /// Última pista que no se pudo abrir y el motivo (hasta que suene otra).
    pub failed: Option<(PathBuf, String)>,
    /// Reanudar: (pista, segundos) que el primer Play retoma; se olvida al reproducir otra.
    pub resume: Option<(PathBuf, f64)>,
}

/// Suceso que puede mostrar el aviso de cambio de pista.
#[derive(Debug, Clone, PartialEq)]
pub enum ToastEv {
    /// Empieza a oírse una pista (fichero o emisora).
    Track(PathBuf),
    /// Título en vivo (ICY) de una emisora.
    Title(PathBuf, String),
    /// Error del motor al abrir o reproducir (la marquesina sola pasaba inadvertida).
    Error(String),
    /// Aviso genérico (resultado de «¿Qué suena?»…): rótulo, título y dos líneas.
    Notice(&'static str, String, String, String),
}

/// Resultado de desplegar un contenedor: pistas y si hay que reproducir la primera.
type Expanded = (String, Result<Vec<kinamp_core::DirEntry>, String>, bool);

fn empty_status() -> Status {
    Status {
        state: PlayState::Stopped,
        path: None,
        info: None,
        position: 0.0,
        out_spec: None,
        output_name: String::new(),
        resampling: None,
        recording: None,
        heard_frame: 0,
        heard_at: Instant::now(),
        gain: None,
        play: 0,
    }
}

impl State {
    pub fn new(mut cfg: Config, files: Vec<PathBuf>, wake: impl Fn() + Send + Clone + 'static) -> State {
        let mut reg = crate::registry();
        let ext_errors = crate::add_external(&mut reg);
        // Primero el dispositivo de sonido; después, las salidas especiales.
        reg.outputs.sort_by_key(|p| [crate::config::DEVICE_OUTPUT, "out_alsa", "out_disk"].iter().position(|x| *x == p.id()).unwrap_or(3));
        crate::configure_disk(&reg, &cfg);
        // Ajustes guardados de plugins genéricos/externos (los externos los reciben al cargarse).
        for (pid, kv) in &cfg.plugin_settings {
            for (k, v) in kv {
                reg.inputs.iter().filter(|p| p.id() == pid).for_each(|p| p.configure(k, v));
                reg.outputs.iter().filter(|p| p.id() == pid).for_each(|p| p.configure(k, v));
                reg.vis.iter().filter(|p| p.id() == pid).for_each(|p| p.configure(k, v));
                reg.misc.iter().filter(|p| p.id() == pid).for_each(|p| p.configure(k, v));
            }
        }
        for id in &cfg.disabled_plugins {
            reg.set_enabled(id, false);
        }
        reconcile_dsp(&mut cfg, &reg);
        // (La migración de AudD puede haber dejado ajustes nuevos de misceláneos.)
        for p in &reg.misc {
            for (k, v) in cfg.plugin_settings.get(p.id()).into_iter().flatten() {
                p.configure(k, v);
            }
        }
        // «Grabar mientras suena» es de sesión: un interruptor olvidado no debe llenar el disco
        // en el arranque siguiente sin que se vea (QA 05-12). Valor por defecto: apagado.
        // `KINAMP_DEBUG_RECORD=1` lo arma al arrancar (verificación sin pulsar Ctrl+R).
        cfg.record = std::env::var_os("KINAMP_DEBUG_RECORD").is_some();
        let input_cfg = Arc::new(Mutex::new(InputConfig { soundfont: cfg.soundfont.clone(), synth_rate: cfg.synth_rate }));
        let pl = Arc::new(Mutex::new(Playlist::default()));
        let mut resume = None;
        {
            let mut p = pl.lock().unwrap();
            p.shuffle = cfg.shuffle;
            p.repeat = cfg.repeat;
            if files.is_empty() {
                // Las URLs (radio, Spotify) no «existen» en disco pero se conservan.
                p.add(cfg.playlist.iter().filter(|x| x.exists() || kinamp_core::is_url(x)).cloned());
                p.current = cfg.current.filter(|&i| i < p.items.len());
                if cfg.resume
                    && let (Some(i), Some(t)) = (p.current, cfg.resume_pos)
                {
                    resume = Some((p.items[i].path.clone(), t));
                }
            } else {
                p.add(expand(&files, &reg.supported_extensions()));
                p.current = (!p.items.is_empty()).then_some(0);
            }
            p.queued = p.current;
        }
        // Carpeta de configuración para plugins que guardan estado propio (credenciales…).
        let cdir = crate::config::config_dir().to_string_lossy().into_owned();
        reg.inputs.iter().for_each(|p| p.configure("kinamp.config_dir", &cdir));
        reg.misc.iter().for_each(|p| p.configure("kinamp.config_dir", &cdir));
        let loud = crate::loudness::LoudnessCache::new(reg.clone());
        let (xtx, xrx) = channel();
        let wake_box: Arc<Mutex<Box<dyn Fn() + Send>>> = Arc::new(Mutex::new(Box::new(wake.clone())));
        let (etx, erx) = channel();
        let pl2 = pl.clone();
        let w1 = wake.clone();
        let engine = Engine::new(
            reg.clone(),
            EngineConfig {
                output: cfg.output.clone(),
                device: cfg.device_for(&cfg.output),
                eq: cfg.eq.clone(),
                volume: cfg.volume,
                balance: cfg.balance,
                buffer_ms: cfg.buffer_ms,
                input: input_cfg.lock().unwrap().clone(),
                recorder: if cfg.record { reg.output("out_disk") } else { None },
                rg: cfg.rg_config(), loudness: Some(loud.lookup_fn()), dsp: dsp_slots(&cfg), fx: fx_options(&cfg), out: out_options(&cfg), crossfade: cfg.crossfade, fade_curve: if cfg.fade_linear { kinamp_engine::FadeCurve::Linear } else { kinamp_engine::FadeCurve::EqualPower },
            },
            Box::new(move || {
                let mut p = pl2.lock().unwrap();
                let from = p.queued;
                let n = p.next_index(from, false)?;
                p.queued = Some(n);
                Some(p.items[n].path.clone())
            }),
            Box::new(move |e| {
                let _ = etx.send(e);
                w1();
            }),
        );
        spawn_misc_audio(reg.clone(), engine.tap().clone());
        let info = InfoLoader::new(reg.clone(), input_cfg.clone(), wake);
        for e in &pl.lock().unwrap().items {
            info.request(e.path.clone());
        }
        let mut eq_sl = [Smooth::new(0.0); 11];
        eq_sl[0] = Smooth::new(cfg.eq.preamp_db as f32);
        for (i, b) in cfg.eq.bands.iter().take(10).enumerate() {
            eq_sl[i + 1] = Smooth::new(b.gain_db as f32);
        }
        let start = !files.is_empty();
        let mut st = State {
            vol: Smooth::new(cfg.volume as f32),
            bal: Smooth::new(cfg.balance as f32),
            cfg,
            reg,
            engine,
            events: erx,
            pl,
            info,
            input_cfg,
            status: empty_status(),
            analyzer: Analyzer::new(2048),
            tap_buf: vec![0.0; 2048],
            bars: [0.0; VIS_BARS],
            peaks: [0.0; VIS_BARS],
            osc: vec![0.0; 76],
            marquee: 0.0,
            msg: None,
            eq_sl,
            pos_disp: Smooth::new(0.0),
            eq_pending: false,
            eq_sent: Instant::now(),
            dirty_cfg: false,
            last_save: Instant::now(),
            pl_scroll: Smooth::new(0.0),
            anchor: None,
            pl_changed: true,
            toast_ev: Vec::new(),
            errors: ext_errors,
            tempo: Default::default(),
            loud,
            expand_tx: xtx,
            expand_rx: xrx,
            wake: wake_box,
            live_title: None,
            opening: None,
            last_play: None,
            failed: None,
            resume,
        };
        if start {
            st.play_index(0);
        }
        st
    }

    pub fn msg(&mut self, s: impl Into<String>) {
        self.msg = Some((s.into(), Instant::now()));
    }

    pub fn msg_active(&self) -> bool {
        self.msg.as_ref().is_some_and(|(_, t)| t.elapsed().as_secs_f32() < 1.6)
    }

    pub fn playing(&self) -> bool {
        self.status.state != PlayState::Stopped
    }

    pub fn play_index(&mut self, i: usize) {
        let path = {
            let mut p = self.pl.lock().unwrap();
            let Some(e) = p.items.get(i) else { return };
            let path = e.path.clone();
            p.queued = Some(i);
            p.current = Some(i);
            path
        };
        self.failed = None;
        self.opening = Some(path.clone());
        self.last_play = Some(path.clone());
        let resume = self.resume.take().filter(|(rp, _)| *rp == path).map(|(_, t)| t);
        self.engine.send(Command::Play(path));
        if let Some(t) = resume {
            // El motor abre la pista al procesar Play; el Seek siguiente ya la encuentra abierta.
            self.engine.send(Command::Seek(t));
            self.pos_disp.snap(t as f32);
        }
        self.marquee = 0.0;
        self.pl_changed = true;
        self.dirty_cfg = true;
    }

    pub fn play(&mut self) {
        match self.status.state {
            PlayState::Paused => self.engine.send(Command::Pause(false)),
            PlayState::Playing => self.engine.send(Command::Seek(0.0)),
            PlayState::Stopped => {
                let i = {
                    let mut p = self.pl.lock().unwrap();
                    p.current.or_else(|| p.next_index(None, true))
                };
                if let Some(i) = i {
                    self.play_index(i);
                }
            }
        }
    }

    pub fn pause(&mut self) {
        match self.status.state {
            PlayState::Playing => self.engine.send(Command::Pause(true)),
            PlayState::Paused => self.engine.send(Command::Pause(false)),
            PlayState::Stopped => {}
        }
    }

    pub fn stop(&mut self) {
        self.engine.send(Command::Stop);
    }

    pub fn next(&mut self) {
        let i = {
            let mut p = self.pl.lock().unwrap();
            let cur = p.current;
            p.next_index(cur, true)
        };
        if let Some(i) = i {
            self.play_index(i);
        }
    }

    pub fn prev(&mut self) {
        if self.status.position > 3.0 {
            self.engine.send(Command::Seek(0.0));
            return;
        }
        let i = {
            let mut p = self.pl.lock().unwrap();
            let cur = p.current;
            p.prev_index(cur)
        };
        if let Some(i) = i {
            self.play_index(i);
        }
    }

    pub fn seek(&mut self, t: f64) {
        self.engine.send(Command::Seek(t.max(0.0)));
        self.pos_disp.snap(t as f32);
    }

    pub fn duration(&self) -> Option<f64> {
        self.status.info.as_ref().and_then(|i| i.duration).filter(|&d| d > 0.0)
    }

    /// Añade y reproduce sin vaciar la lista: un solo elemento → reproducirlo (la entrada
    /// existente si ya está); varios → encolarlos al final (y empezar por el primero si no
    /// suena nada). Lo usa la radio ([`Self::play_stream`]); «Abrir con» usa
    /// [`Self::replace_paths`].
    pub fn open_batch(&mut self, paths: Vec<PathBuf>) {
        let paths = self.split_containers(paths, true);
        if paths.is_empty() {
            return;
        }
        let files = expand(&paths, &self.reg.supported_extensions());
        if files.is_empty() {
            self.msg(tr("FORMATO NO SOPORTADO"));
            return;
        }
        let (idx, added) = {
            let mut p = self.pl.lock().unwrap();
            if let [f] = files.as_slice()
                && let Some(i) = p.items.iter().position(|e| &e.path == f)
            {
                (i, Vec::new())
            } else {
                let first = p.items.len();
                (first, p.add(files))
            }
        };
        let n = added.len();
        for f in added {
            self.info.request(f);
        }
        self.pl_changed = true;
        self.dirty_cfg = true;
        if n <= 1 {
            self.play_index(idx);
        } else {
            if !self.playing() {
                self.play_index(idx);
            }
            self.msg(trf!("{} PISTAS EN COLA", n));
        }
    }

    /// Separa los contenedores de plugins (listas de Spotify…) y los despliega en un hilo;
    /// devuelve el resto. `play`: reproducir la primera pista si no queda nada más.
    fn split_containers(&mut self, paths: Vec<PathBuf>, play: bool) -> Vec<PathBuf> {
        let mut rest = Vec::new();
        let mut jobs = Vec::new();
        for p in paths {
            let plug = kinamp_core::is_url(&p).then(|| self.reg.inputs.iter().find(|x| self.reg.is_enabled(x.id()) && x.expands(&p)).cloned()).flatten();
            match plug {
                Some(x) => jobs.push((x, p)),
                None => rest.push(p),
            }
        }
        let play = play && rest.is_empty();
        for (i, (plug, p)) in jobs.into_iter().enumerate() {
            let tx = self.expand_tx.clone();
            let wake = self.wake.clone();
            let name = p.to_string_lossy().into_owned();
            let first = play && i == 0;
            crate::dlog!("INFO", "desplegando {name} con {}", plug.id());
            let _ = std::thread::Builder::new().name("kinamp-expand".into()).spawn(move || {
                let r = plug.expand(&p).unwrap_or_else(|| Err(kinamp_core::err!("el plugin no despliega esta URL"))).map_err(|e| e.to_string());
                let _ = tx.send((name, r, first));
                if let Ok(w) = wake.lock() {
                    w();
                }
            });
            self.msg(tr("CARGANDO LISTA…"));
        }
        rest
    }

    /// «Abrir» del reproductor: la playlist pasa a ser `paths` (una pista o varias) y suena
    /// la primera. Si nada es reproducible la playlist no se toca. Las listas de plugins
    /// (Spotify…) se despliegan en segundo plano y suenan al llegar si no hay más.
    pub fn replace_paths(&mut self, paths: Vec<PathBuf>) {
        let n_in = paths.len();
        let rest = self.split_containers(paths, true);
        let containers = n_in - rest.len();
        let files = expand(&rest, &self.reg.supported_extensions());
        if files.is_empty() && containers == 0 {
            self.msg(tr("FORMATO NO SOPORTADO"));
            return;
        }
        let added = {
            let mut p = self.pl.lock().unwrap();
            p.clear();
            p.add(files)
        };
        let n = added.len();
        for f in added {
            self.info.request(f);
        }
        self.pl_changed = true;
        self.dirty_cfg = true;
        if n > 0 {
            self.play_index(0);
            if n > 1 {
                self.msg(trf!("LISTA: {} PISTAS", n));
            }
        }
    }

    /// Reproduce una emisora (radio por Internet, FM) sin ir encolando: reemplaza la emisora
    /// que suena o, si suena otra cosa, la última emisora de la playlist; solo si no hay
    /// ninguna se añade una entrada.
    pub fn play_stream(&mut self, path: PathBuf) {
        let is_stream = |e: &crate::playlist::Entry| kinamp_core::is_url(&e.path) && !matches!(kinamp_core::url_scheme(&e.path), Some("spotify" | "cdda")) && super::radio::soundcloud(&e.path.to_string_lossy()).is_none();
        let reuse = {
            let mut pl = self.pl.lock().unwrap();
            let i = pl.current.filter(|&i| pl.items.get(i).is_some_and(is_stream)).or_else(|| pl.items.iter().rposition(is_stream));
            if let Some(i) = i {
                pl.items[i].path = path.clone();
                pl.items[i].title = path.to_string_lossy().into_owned();
                pl.items[i].duration = None;
            }
            i
        };
        match reuse {
            Some(i) => {
                self.info.request(path);
                self.pl_changed = true;
                self.dirty_cfg = true;
                self.play_index(i);
            }
            None => self.open_batch(vec![path]),
        }
    }

    pub fn add_paths(&mut self, paths: Vec<PathBuf>) -> usize {
        let paths = self.split_containers(paths, false);
        if paths.is_empty() {
            return 0;
        }
        let files = expand(&paths, &self.reg.supported_extensions());
        if files.is_empty() {
            self.msg(tr("FORMATO NO SOPORTADO"));
            return 0;
        }
        let added = self.pl.lock().unwrap().add(files);
        let n = added.len();
        for p in added {
            self.info.request(p);
        }
        self.pl_changed = true;
        self.dirty_cfg = true;
        n
    }

    /// Envía la cadena de efectos al motor (orden o activación cambiados).
    pub fn dsp_apply(&mut self) {
        self.engine.send(Command::SetDsp(dsp_slots(&self.cfg)));
        self.dirty_cfg = true;
    }

    pub fn out_apply(&mut self) {
        self.engine.send(Command::SetOut(out_options(&self.cfg)));
        self.dirty_cfg = true;
    }

    pub fn fx_apply(&mut self) {
        self.engine.send(Command::SetFx(fx_options(&self.cfg)));
        self.dirty_cfg = true;
    }

    /// Parámetro en vivo del módulo `i` de la cadena.
    pub fn dsp_param(&mut self, i: usize, k: &str, v: String) {
        let Some(m) = self.cfg.dsp.get_mut(i) else { return };
        m.params.insert(k.to_string(), v.clone());
        let key = m.key.clone();
        crate::dlog!("INFO", "efecto {key}: {k} = {v}");
        self.engine.send(Command::DspParam(key, k.to_string(), v));
        self.dirty_cfg = true;
    }

    /// Como [`dsp_param`](Self::dsp_param), sin escribir el valor en el registro (claves).
    pub fn dsp_param_secret(&mut self, i: usize, k: &str, v: String) {
        let Some(m) = self.cfg.dsp.get_mut(i) else { return };
        m.params.insert(k.to_string(), v.clone());
        let key = m.key.clone();
        crate::dlog!("INFO", "efecto {key}: {k} = {}", if v.is_empty() { "(borrada)" } else { "(oculta)" });
        self.engine.send(Command::DspParam(key, k.to_string(), v));
        self.dirty_cfg = true;
    }

    pub fn set_volume(&mut self, v: f64, b: f64) {
        self.cfg.volume = v.clamp(0.0, 1.0);
        self.cfg.balance = b.clamp(-1.0, 1.0);
        self.engine.send(Command::SetVolume(self.cfg.volume, self.cfg.balance));
        self.dirty_cfg = true;
        self.loudness_follow();
    }

    /// Con «seguir el volumen»: profundidad de loudness = atenuación del volumen, en pasos
    /// de 1 dB (el FIR solo se rediseña al cambiar de paso, y como mucho cada 100 ms).
    pub fn loudness_follow(&mut self) {
        if !(self.cfg.loudness_follow && self.cfg.eq.loudness) {
            return;
        }
        let db = EqParams::loudness_step((-20.0 * self.cfg.volume.max(1e-6).log10()).clamp(0.0, kinamp_dsp::iso226::MAX_DEPTH_DB));
        if db != self.cfg.eq.loudness_db {
            let mut eq = self.cfg.eq.clone();
            eq.loudness_db = db;
            self.set_eq(eq);
        }
    }

    /// Cambia el EQ; el envío al motor se agrupa (≤ 1 cada 100 ms: rediseño medido de 18–87 ms con 65535–131071 taps) porque cada
    /// curva nueva rediseña un FIR de hasta 131071 taps.
    pub fn set_eq(&mut self, eq: EqParams) {
        self.cfg.eq = eq;
        if self.cfg.eq_auto {
            self.cfg.eq.preamp_db = self.cfg.eq.auto_preamp_db(48000.0);
        }
        self.sync_eq_sliders(false);
        self.eq_pending = true;
        self.dirty_cfg = true;
    }

    pub fn sync_eq_sliders(&mut self, animate: bool) {
        let mut t = [0f32; 11];
        t[0] = self.cfg.eq.preamp_db as f32;
        for (i, b) in self.cfg.eq.bands.iter().take(10).enumerate() {
            t[i + 1] = b.gain_db as f32;
        }
        for (s, v) in self.eq_sl.iter_mut().zip(t) {
            if animate { s.set(v) } else { s.snap(v) }
        }
    }

    pub fn flush_eq(&mut self, force: bool) {
        if self.eq_pending && (force || self.eq_sent.elapsed().as_millis() >= 100) {
            self.engine.send(Command::SetEq(self.cfg.eq.clone()));
            self.eq_pending = false;
            self.eq_sent = Instant::now();
        }
    }

    /// Mide (en segundo plano) la sonoridad de pistas sin etiquetas ReplayGain.
    pub fn scan_loudness(&self, paths: &[PathBuf]) {
        if !self.cfg.rg_scan || !matches!(self.cfg.rg_mode, 1 | 2) {
            return;
        }
        let icfg = self.input_cfg.lock().unwrap().clone();
        for p in paths {
            self.loud.request(p, icfg.clone());
        }
    }

    pub fn send_rg(&mut self) {
        self.dirty_cfg = true;
        self.engine.send(Command::SetReplayGain(self.cfg.rg_config()));
        let level = level_sync(&mut self.cfg);
        if !level.is_empty() {
            self.engine.send(Command::SetDsp(dsp_slots(&self.cfg)));
        }
        for (k, v) in level {
            self.engine.send(Command::DspParam(kinamp_engine::LEVEL_KEY.into(), k.into(), v));
        }
        let ahead: Vec<PathBuf> = {
            let p = self.pl.lock().unwrap();
            p.current.map(|i| p.items.iter().skip(i).take(3).map(|e| e.path.clone()).collect()).unwrap_or_default()
        };
        self.scan_loudness(&ahead);
    }

    pub fn send_crossfade(&mut self) {
        let c = if self.cfg.fade_linear { kinamp_engine::FadeCurve::Linear } else { kinamp_engine::FadeCurve::EqualPower };
        self.dirty_cfg = true;
        self.engine.send(Command::SetCrossfade(self.cfg.crossfade, c));
    }

    /// Posición que guardar para reanudar: la de la pista actual si suena o está en pausa (no
    /// en directo, ni en los 3 primeros ni en los 5 últimos segundos); sin haber tocado Play
    /// desde el arranque, la que ya estaba guardada.
    fn resume_point(&self, current: Option<&Path>) -> Option<f64> {
        let cur = current?;
        if !self.cfg.resume {
            return None;
        }
        if let Some((p, t)) = &self.resume
            && p == cur
        {
            return Some(*t);
        }
        if self.status.state == PlayState::Stopped || self.status.path.as_deref() != Some(cur) {
            return None;
        }
        let (t, d) = (self.status.position, self.duration()?);
        (t > 3.0 && t < d - 5.0).then_some(t)
    }

    pub fn save_config(&mut self) {
        {
            let p = self.pl.lock().unwrap();
            self.cfg.playlist = p.items.iter().map(|e| e.path.clone()).collect();
            self.cfg.current = p.current;
            self.cfg.shuffle = p.shuffle;
            self.cfg.repeat = p.repeat;
            let rp = self.resume_point(p.current.and_then(|i| p.items.get(i)).map(|e| e.path.as_path()));
            self.cfg.resume_pos = rp;
        }
        if let Err(e) = self.cfg.save() {
            crate::dlog!("ERROR", "no se pudo guardar la configuración: {e}");
            self.errors.push(format!("no se pudo guardar la configuración: {e}"));

        }
        self.dirty_cfg = false;
        self.last_save = Instant::now();
    }

    /// Procesa eventos del motor y metadatos. Devuelve `true` si algo cambió.
    pub fn poll(&mut self) -> bool {
        // Solo se enseñan al arrancar: en sesiones largas (radio con errores) no acumular.
        if self.errors.len() > 64 {
            let n = self.errors.len() - 64;
            self.errors.drain(..n);
        }
        let mut changed = self.tempo.poll();
        while let Ok((name, r, play)) = self.expand_rx.try_recv() {
            changed = true;
            match r {
                Ok(v) if !v.is_empty() => {
                    let files: Vec<PathBuf> = v.into_iter().map(|e| PathBuf::from(e.url)).collect();
                    let (first, added) = {
                        let mut p = self.pl.lock().unwrap();
                        (p.items.len(), p.add(files))
                    };
                    crate::dlog!("INFO", "{name}: {} pistas", added.len());
                    self.msg(trf!("{} PISTAS AÑADIDAS", added.len()));
                    for f in added {
                        self.info.request(f);
                    }
                    self.pl_changed = true;
                    self.dirty_cfg = true;
                    if play {
                        self.play_index(first);
                    }
                }
                Ok(_) => self.msg(tr("LISTA VACÍA")),
                Err(e) => {
                    crate::dlog!("ERROR", "{name}: {e}");
                    self.msg(trf!("ERROR: {}", e));
                    self.errors.push(format!("{name}: {e}"));
                }
            }
        }

        if self.cfg.show_bpm
            && let Some(p) = self.status.path.clone()
        {
            let icfg = self.input_cfg.lock().unwrap().clone();
            self.tempo.request(&p, &self.reg, icfg);
        }
        while let Ok(e) = self.events.try_recv() {
            changed = true;
            match e {
                Event::TrackStarted(path) => {
                    self.failed = None;
                    self.opening = None;
                    self.last_play = Some(path.clone());
                    crate::dlog!("INFO", "suena: {} · salida {}", path.display(), self.cfg.output);
                    let mut p = self.pl.lock().unwrap();
                    let idx = match p.queued {
                        Some(q) if p.items.get(q).is_some_and(|e| e.path == path) => Some(q),
                        _ => p.items.iter().position(|e| e.path == path),
                    };
                    p.current = idx;
                    self.marquee = 0.0;
                    self.pl_changed = true;
                    let ahead: Vec<PathBuf> = idx.map(|i| p.items.iter().skip(i).take(3).map(|e| e.path.clone()).collect()).unwrap_or_default();
                    drop(p);
                    self.scan_loudness(&ahead);
                    if self.live_title.as_ref().is_some_and(|(p, _)| *p != path) {
                        self.live_title = None;
                    }
                    self.toast_ev.push(ToastEv::Track(path));
                }
                Event::Title(path, t) => {
                    self.live_title = Some((path.clone(), t.clone()));
                    self.toast_ev.push(ToastEv::Title(path.clone(), t.clone()));
                    let mut p = self.pl.lock().unwrap();
                    for e in p.items.iter_mut().filter(|e| e.path == path) {
                        e.title = t.clone();
                    }
                    self.marquee = 0.0;
                    self.pl_changed = true;
                }
                Event::Finished => {}

                Event::Error(s) => {
                    crate::dlog!("ERROR", "motor: {s}");
                    // Error con una pista abriéndose: es la que no suena.
                    if let Some(p) = self.opening.take() {
                        self.failed = Some((p, s.clone()));
                    }
                    self.msg(trf!("ERROR: {}", s));
                    self.toast_ev.push(ToastEv::Error(s.clone()));
                    self.errors.push(s);
                }
                Event::RecordingTo(p) => {
                    crate::dlog!("INFO", "grabación: empieza {}", p.display());
                    self.msg(trf!("REC: {}", p.file_name().map(|f| f.to_string_lossy()).unwrap_or_default()));
                }
                Event::RecordingDone(p) => {
                    crate::dlog!("INFO", "grabación: cerrada {}", p.display());
                    self.msg(trf!("GRABADO: {}", p.file_name().map(|f| f.to_string_lossy()).unwrap_or_default()));
                }
            }
        }
        while let Ok((path, r)) = self.info.rx.try_recv() {
            changed = true;
            if let Ok(i) = r {
                let mut p = self.pl.lock().unwrap();
                for e in p.items.iter_mut().filter(|e| e.path == path) {
                    e.title = i.display_title(&path);
                    e.duration = i.duration;
                }
                self.info.cache.insert(path, i);
                self.pl_changed = true;
            }
        }
        // Lista vaciada o sustituida: fuera la info de pistas que ya no están.
        if changed && self.info.cache.len() > 256 {
            let p = self.pl.lock().unwrap();
            if self.info.cache.len() > p.items.len() * 2 + 256 {
                let keep: std::collections::HashSet<&std::path::Path> = p.items.iter().map(|e| e.path.as_path()).collect();
                self.info.cache.retain(|k, _| keep.contains(k.as_path()));
            }
        }
        let prev = (self.status.state, self.status.path.clone());
        self.status = self.engine.status();
        if prev != (self.status.state, self.status.path.clone()) {
            changed = true;
            self.pl_changed = true;
        }
        self.pos_disp.set(self.status.position as f32);
        if (self.pos_disp.v - self.pos_disp.t).abs() > 1.0 {
            self.pos_disp.snap(self.pos_disp.t);
        }
        changed
    }

    /// Salida activa = disco: conversión sin sonido y más rápida que el tiempo real (no hay
    /// «lo que suena»: el visualizador se apaga y la ventana muestra el progreso).
    pub fn converting(&self) -> bool {
        self.cfg.output == "out_disk"
    }

    /// Frame que suena *ahora*: el motor publica `heard_frame` una vez por vuelta (cada
    /// ≤ 43 ms con dispositivo; en directo, al ritmo de la red), así que se extrapola con el
    /// reloj desde `heard_at`, sin pasar de lo ya procesado (`tap.next`). Δt acotado a 0,25 s
    /// por si el motor se queda sin audio (no inventar más de un fotograma largo).
    fn heard_now(&self, tap: &kinamp_engine::Tap) -> u64 {
        let s = &self.status;
        if s.state != PlayState::Playing {
            return s.heard_frame.min(tap.next);
        }
        let dt = s.heard_at.elapsed().as_secs_f64().min(0.25);
        (s.heard_frame + (dt * tap.rate as f64) as u64).min(tap.next)
    }

    /// Espectro de `n` bandas log 20 Hz–fs/2 (dBFS) de lo que suena, para el editor
    /// paramétrico. `None` si no hay audio. Coste: una FFT de 2048 puntos.
    pub fn spectrum(&mut self, n: usize) -> Option<(Vec<f32>, f32)> {
        if self.status.state != PlayState::Playing || self.converting() {
            return None;
        }
        let (ok, rate) = {
            let tap = self.engine.tap().lock().unwrap();
            let end = self.heard_now(&tap);
            (tap.window(end, &mut self.tap_buf), tap.rate as f32)
        };
        if !ok {
            return None;
        }
        let mut out = Vec::new();
        self.analyzer.bands(&self.tap_buf, rate, n, &mut out);
        Some((out, rate))
    }

    /// Audio para el plugin de visualización, del mismo tap que el analizador: las últimas
    /// `wave.len()` muestras que se oyen y `spec_bands` bandas en dBFS (log 20 Hz–fs/2).
    /// `None` si no suena nada (parado, pausa, conversión a disco). Coste: una FFT de 2048.
    pub fn vis_audio(&mut self, wave: &mut [f32], spec: &mut Vec<f32>, spec_bands: usize) -> Option<u32> {
        if self.status.state != PlayState::Playing || self.converting() {
            return None;
        }
        let (ok, rate) = {
            let tap = self.engine.tap().lock().unwrap();
            let end = self.heard_now(&tap);
            (tap.window(end, &mut self.tap_buf), tap.rate)
        };
        if !ok {
            return None;
        }
        let n = self.tap_buf.len();
        let k = wave.len().min(n);
        wave[..k].copy_from_slice(&self.tap_buf[n - k..]);
        self.analyzer.bands(&self.tap_buf, rate as f32, spec_bands, spec);
        Some(rate)
    }

    /// Analizador: subida inmediata, caída 30 filas/s (bars) y 10 filas/s (picos),
    /// en filas del visualizador (0–16).
    pub fn update_vis(&mut self, dt: f32) -> bool {
        let playing = self.status.state == PlayState::Playing && !self.converting();
        let mut target = [0f32; VIS_BARS];
        if playing {
            let ok = {
                let tap = self.engine.tap().lock().unwrap();
                let rate = tap.rate as f32;
                let end = self.heard_now(&tap);
                let ok = tap.window(end, &mut self.tap_buf);
                (ok, rate)
            };
            if ok.0 {
                if self.cfg.vis_mode == 0 {
                    let mut out = Vec::new();
                    self.analyzer.bands(&self.tap_buf, ok.1, VIS_BARS, &mut out);
                    for (t, db) in target.iter_mut().zip(out) {
                        // −70…−10 dBFS → 0…16 filas (estimado para música a nivel típico).
                        *t = ((db + 70.0) / 60.0).clamp(0.0, 1.0) * 16.0;
                    }
                } else if self.cfg.vis_mode == 1 {
                    let n = self.tap_buf.len();
                    let span = 576.min(n);
                    for (i, o) in self.osc.iter_mut().enumerate() {
                        *o = self.tap_buf[n - span + i * span / 76];
                    }
                }
            }
        } else {
            self.osc.iter_mut().for_each(|o| *o = 0.0);
        }
        let mut active = playing;
        for i in 0..VIS_BARS {
            let b = &mut self.bars[i];
            *b = if target[i] > *b { target[i] } else { (*b - 30.0 * dt).max(target[i]) };
            let p = &mut self.peaks[i];
            *p = if *b > *p { *b } else { (*p - 10.0 * dt).max(0.0) };
            active |= *b > 0.0 || *p > 0.0;
        }
        active
    }
}

/// Orden por defecto de los módulos conocidos: corrección/imagen → dinámica → ancho →
/// realce → reverb (la reverb al final para no comprimir ni realzar su cola).
const DSP_ORDER: [&str; 8] = ["crossfeed", "leveler", "compressor", "width", "bass", "exciter", "media", "reverb"];

/// Añade a la cadena (apagados, con sus valores por defecto) los módulos instalados que la
/// configuración aún no tiene; conserva el orden y los ajustes guardados.
fn fx_options(cfg: &Config) -> kinamp_engine::FxOptions {
    kinamp_engine::FxOptions { limiter: cfg.fx_limiter.then_some(cfg.fx_ceiling) }
}

fn out_options(cfg: &Config) -> kinamp_engine::OutOptions {
    use kinamp_engine::Dither;
    let dither = match cfg.out_dither {
        1 => Dither::Always,
        2 => Dither::Never,
        _ => Dither::Auto,
    };
    kinamp_engine::OutOptions { stereo: cfg.out_stereo, dither }
}

pub fn reconcile_dsp(cfg: &mut Config, reg: &PluginRegistry) {
    // AudD fue un módulo DSP (`dsp_audd/identify`) hasta el 06-12-2026; ahora es el plugin
    // misceláneo `misc_audd`: su clave y sus segundos pasan a él y el módulo sale de la cadena.
    if let Some(i) = cfg.dsp.iter().position(|d| d.key == "dsp_audd/identify") {
        let old = cfg.dsp.remove(i);
        let dst = cfg.plugin_settings.entry("misc_audd".into()).or_default();
        for (k, v) in old.params {
            if !v.is_empty() {
                dst.entry(k).or_insert(v);
            }
        }
    }
    // El virtualizador (`dsp_koni/spatial`) se retiró el 16-12-2026: quien lo tuviera encendido
    // pasa al crossfeed, que hace lo mismo con auriculares.
    if let Some(i) = cfg.dsp.iter().position(|d| d.key == "dsp_koni/spatial") {
        let old = cfg.dsp.remove(i);
        if old.enabled && let Some(d) = cfg.dsp.iter_mut().find(|d| d.key == "dsp_koni/crossfeed") {
            d.enabled = true;
        }
    }
    let mut new = Vec::new();
    for p in &reg.dsps {
        for m in p.modules() {
            let key = format!("{}/{}", p.id(), m.id);
            if cfg.dsp.iter().any(|d| d.key == key) {
                continue;
            }
            let params = m.settings.iter().map(|s| (s.key.to_string(), s.default.clone())).collect();
            let rank = DSP_ORDER.iter().position(|x| *x == m.id).unwrap_or(DSP_ORDER.len());
            new.push((rank, crate::config::DspCfg { key, enabled: false, params }));
        }
    }
    new.sort_by_key(|(r, _)| *r);
    // Cada módulo nuevo entra en su sitio, no al final: el nivelador detrás de la reverb o de los
    // graves volvería a bajar lo que ellos suben.
    let rank = |k: &str| DSP_ORDER.iter().position(|x| k.strip_prefix("dsp_koni/") == Some(x)).unwrap_or(DSP_ORDER.len());
    for (r, d) in new {
        let at = cfg.dsp.iter().position(|o| rank(&o.key) > r).unwrap_or(cfg.dsp.len());
        cfg.dsp.insert(at, d);
    }
    // El nivelador se maneja en Preferencias → Volumen: va el primero y quien lo tuviera
    // encendido en la lista de efectos pasa al modo continuo.
    if let Some(i) = cfg.dsp.iter().position(|d| d.key == kinamp_engine::LEVEL_KEY) {
        let d = cfg.dsp.remove(i);
        if d.enabled && cfg.rg_mode == 0 {
            cfg.rg_mode = 3;
        }
        // Valores cambiados en la antigua lista de efectos: son los personalizados.
        let d0 = cfg.level_values();
        let mut v = d0;
        for (x, k) in v.iter_mut().zip(LEVEL_KEYS) {
            *x = d.params.get(k).and_then(|s| s.parse().ok()).unwrap_or(*x);
        }
        if v != d0 {
            (cfg.level_preset, cfg.level_user) = (3, v);
        }
        cfg.dsp.insert(0, d);
    }
    level_sync(cfg);
}

/// Pone el módulo del volumen continuo como pide `rg_mode`, con la misma referencia que
/// ReplayGain 2.0 (−18 LUFS) más la ganancia extra, y el ajuste elegido. Devuelve los
/// parámetros puestos (vacío = sin módulo).
fn level_sync(cfg: &mut Config) -> Vec<(&'static str, String)> {
    let (on, vals) = (cfg.rg_mode == 3, cfg.level_values());
    let mut out = vec![("target", format!("{:.1}", (cfg.rg_preamp - 18.0).clamp(-30.0, -10.0)))];
    out.extend(LEVEL_KEYS.iter().zip(vals).map(|(k, v)| (*k, format!("{v:.2}"))));
    let Some(d) = cfg.dsp.iter_mut().find(|d| d.key == kinamp_engine::LEVEL_KEY) else { return Vec::new() };
    d.enabled = on;
    for (k, v) in &out {
        d.params.insert((*k).into(), v.clone());
    }
    out
}

/// Parámetros del módulo que fija `Config::level_values`, en su orden.
const LEVEL_KEYS: [&str; 3] = ["boost", "speed", "strength"];

/// Hilo que pasa a los plugins misceláneos activos que lo piden (`wants_audio`) el audio nuevo
/// del tap del motor (mono tras el EQ), cada 250 ms. Solo lee el tap: no toca la reproducción.
/// Sin plugins misceláneos activos, no arranca (preguntar `wants_audio` a uno desactivado
/// cargaría su biblioteca). Mientras ninguno lo pida (p. ej. AudD sin clave), mira cada 2 s.
fn spawn_misc_audio(reg: kinamp_core::PluginRegistry, tap: Arc<Mutex<kinamp_engine::Tap>>) {
    if !reg.misc.iter().any(|p| reg.is_enabled(p.id())) {
        return;
    }
    let _ = std::thread::Builder::new().name("kinamp-misc-audio".into()).spawn(move || {
        let len = kinamp_engine::TAP_LEN as u64;
        let mut seen = tap.lock().unwrap().next;
        let mut buf: Vec<f32> = Vec::new();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let plugins: Vec<_> = reg.misc.iter().filter(|p| reg.is_enabled(p.id()) && p.wants_audio()).collect();
            if plugins.is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(1750));
            }
            buf.clear();
            let rate = {
                let t = tap.lock().unwrap();
                let from = seen.max(t.next.saturating_sub(len - 1));
                if !plugins.is_empty() {
                    buf.extend((from..t.next).map(|i| t.buf[(i % len) as usize]));
                }
                seen = t.next;
                t.rate
            };
            if !buf.is_empty() {
                for p in plugins {
                    p.audio(rate, &buf);
                }
            }
        }
    });
}

pub fn dsp_slots(cfg: &Config) -> Vec<kinamp_engine::DspSlot> {
    cfg.dsp
        .iter()
        .map(|d| kinamp_engine::DspSlot { key: d.key.clone(), enabled: d.enabled, params: d.params.iter().map(|(k, v)| (k.clone(), v.clone())).collect() })
        .collect()
}
