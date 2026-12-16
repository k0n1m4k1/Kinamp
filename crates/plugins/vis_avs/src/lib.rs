//! `vis_avs`: visualización AVS (port de Advanced Visualization Studio de Winamp).
//!
//! Este plugin vive dentro del proceso de Kinamp y no usa la GPU: lanza el renderizador
//! `vis_avs-render(.exe)` (Vulkan, otro proceso, junto a la biblioteca en `plugins/`), le pasa
//! el audio y recoge sus fotogramas por memoria compartida (`vis_avs_proto`). Si el render
//! muere, se cuelga o no hay Vulkan, el audio de Kinamp no se entera: la sesión lo informa
//! por [`VisSession::status`] y la ventana acoplada lo muestra.
//!
//! Efectos (`vis_avs_proto::EFFECTS`), cambio automático y título: ajustes del plugin; Kinamp
//! los cambia también desde el menú contextual con [`VisSession::command`]:
//!
//! | Orden | Respuesta |
//! |---|---|
//! | `effects` | nombres, uno por línea |
//! | `effect` | índice del efecto activo |
//! | `next` / `prev` / `random` / `set <i>` | nombre del efecto nuevo |
//! | `fav` | marca o desmarca el efecto activo como favorito; devuelve la lista (ajuste `favs`) |
//! | `favs` | favoritos: nombres separados por `;` |
//! | `title <texto>` | — (título de lo que suena para los efectos) |
//! | `lyric <texto>` | — (letra: línea que se canta y, tras `\n`, la siguiente; vacío = ninguna) |
//! | `hidden 0/1` | — (1: la ventana acoplada no se ve; el render deja de dibujar salvo en pantalla completa) |
//! | `poll` | petición pendiente del render: `menu x y`, `next`, `prev`, `random`, `fav`, `lyric_earlier`, `lyric_later` o vacío |
//!
//! Favoritos: ajuste interno `favs` (nombres separados por `;`, no sale en el diálogo; Kinamp lo
//! guarda con la respuesta de `fav`). Con «Solo favoritos» (`only_favs`), siguiente, anterior,
//! aleatorio, el cambio automático y el de cada canción (`on_track`) se quedan entre ellos.
//!
//! Procesos huérfanos: en Windows el render va en un Job Object con
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (si Kinamp muere, el SO cierra el handle y lo mata);
//! en Linux, `PR_SET_PDEATHSIG = SIGKILL` (atado al hilo que lo lanza: el de la UI, que vive lo
//! que el proceso) y además el render sale si su padre cambia (`getppid`); en macOS, solo esto
//! último (lo comprueba en cada fotograma).
//!
//! macOS: el render usa MoltenVK como Vulkan (ver `vis_avs_render::gpu`); nada cambia aquí.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use kinamp_core::{Result, SettingDef, SettingKind, VisAudio, VisFrame, VisPlugin, VisRequest, VisSession, VisStatus, err};
use vis_avs_proto::{EFFECTS, EXIT_UNAVAILABLE, Mapping, Watchdog, state};

/// Nombre del ejecutable del renderizador.
pub const RENDER_EXE: &str = if cfg!(windows) { "vis_avs-render.exe" } else { "vis_avs-render" };

pub const FPS_DEFAULT: u32 = 30;
pub const RES_OPTS: [&str; 4] = ["1:1", "1/2", "1/3", "1/4"];
pub const RES_DEFAULT: &str = "1/2";
pub const MON_OPTS: [&str; 6] = ["Donde está la ventana", "Principal", "Monitor 1", "Monitor 2", "Monitor 3", "Monitor 4"];
/// Modos del título (índice = `vis_avs_proto::title`).
pub const TITLE_OPTS: [&str; 3] = ["Nunca", "Al cambiar de tema", "Siempre"];
pub const AUTO_SECS_DEFAULT: u32 = 30;

/// Ajustes vivos (los lee la sesión en cada fotograma).
struct Shared {
    fps: AtomicU32,
    /// Divisor de la resolución interna (1–4).
    div: AtomicU32,
    /// Índice en [`MON_OPTS`] (= campo `monitor` del protocolo).
    monitor: AtomicU32,
    /// Bits de post-proceso (`vis_avs_proto::post`).
    post: AtomicU32,
    /// Efecto activo (índice en `EFFECTS`).
    effect: AtomicU32,
    /// Cambio automático (0/1) y cada cuántos segundos.
    auto: AtomicU32,
    auto_secs: AtomicU32,
    /// Modo del título (`vis_avs_proto::title`).
    title: AtomicU32,
    /// Dinámica (f32 en bits): caída de barras y picos, estela, desenfoque, velocidad.
    bar_fall: AtomicU32,
    peak_fall: AtomicU32,
    fade: AtomicU32,
    blur: AtomicU32,
    speed: AtomicU32,
    /// Tempo de lo que suena (f32 en bits; 0 = desconocido). Lo manda Kinamp (`bpm`).
    bpm: AtomicU32,
    /// Favoritos (bit i = `EFFECTS[i]`), «solo favoritos» y efecto nuevo con cada canción (0/1).
    favs: AtomicU64,
    only_favs: AtomicU32,
    on_track: AtomicU32,
}

/// Ajustes reales: (clave, mín, máx, defecto). Se guardan en bits en `Shared`.
pub const FLOATS: [(&str, f64, f64, f64); 5] = [("bar_fall", 0.2, 4.0, 1.2), ("peak_fall", 0.05, 2.0, 0.5), ("fade", 0.0, 1.0, 0.6), ("blur", 0.0, 0.9, 0.0), ("speed", 0.25, 3.0, 1.0)];

impl Shared {
    fn new() -> Shared {
        Shared {
            fps: AtomicU32::new(FPS_DEFAULT),
            div: AtomicU32::new(2),
            monitor: AtomicU32::new(0),
            post: AtomicU32::new(0),
            effect: AtomicU32::new(0),
            auto: AtomicU32::new(0),
            auto_secs: AtomicU32::new(AUTO_SECS_DEFAULT),
            title: AtomicU32::new(vis_avs_proto::title::ON_CHANGE),
            bar_fall: AtomicU32::new(1.2f32.to_bits()),
            peak_fall: AtomicU32::new(0.5f32.to_bits()),
            fade: AtomicU32::new(0.6f32.to_bits()),
            blur: AtomicU32::new(0f32.to_bits()),
            speed: AtomicU32::new(1f32.to_bits()),
            bpm: AtomicU32::new(0),
            favs: AtomicU64::new(0),
            only_favs: AtomicU32::new(0),
            on_track: AtomicU32::new(0),
        }
    }

    /// Efectos entre los que se elige: los favoritos con «Solo favoritos» (si hay alguno),
    /// si no todos.
    fn pool(&self) -> Vec<u32> {
        let favs = self.favs.load(Ordering::Relaxed);
        let all: Vec<u32> = (0..EFFECTS.len() as u32).collect();
        if self.only_favs.load(Ordering::Relaxed) == 0 || favs == 0 {
            return all;
        }
        all.into_iter().filter(|&i| favs >> i & 1 == 1).collect()
    }

    /// Favoritos como texto (`;` entre nombres), el valor del ajuste `favs`.
    fn favs_text(&self) -> String {
        let f = self.favs.load(Ordering::Relaxed);
        EFFECTS.iter().enumerate().filter(|(i, _)| f >> i & 1 == 1).map(|(_, n)| *n).collect::<Vec<_>>().join(";")
    }

    /// Cambia de efecto: `+1`/`-1` (siguiente/anterior) o `0` = aleatorio distinto del actual.
    fn float(&self, key: &str) -> Option<&AtomicU32> {
        Some(match key {
            "bar_fall" => &self.bar_fall,
            "peak_fall" => &self.peak_fall,
            "fade" => &self.fade,
            "blur" => &self.blur,
            "speed" => &self.speed,
            _ => return None,
        })
    }

    fn step_effect(&self, dir: i32) -> u32 {
        let pool = self.pool();
        let n = pool.len();
        let cur = self.effect.load(Ordering::Relaxed);
        // Posición del actual en la lista; si no está (no es favorito), el siguiente/anterior
        // es el primero por encima/debajo de él.
        let at = pool.iter().position(|&i| i == cur);
        let next = match dir {
            0 => {
                let r = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() ^ (d.as_secs() as u32).wrapping_mul(2654435761)).unwrap_or(7) as usize;
                match at {
                    Some(a) if n > 1 => pool[(a + 1 + r % (n - 1)) % n],
                    _ => pool[r % n],
                }
            }
            d if d > 0 => match at {
                Some(a) => pool[(a + 1) % n],
                None => pool.iter().copied().find(|&i| i > cur).unwrap_or(pool[0]),
            },
            _ => match at {
                Some(a) => pool[(a + n - 1) % n],
                None => pool.iter().rev().copied().find(|&i| i < cur).unwrap_or(pool[n - 1]),
            },
        };
        self.effect.store(next, Ordering::Relaxed);
        next
    }
}

pub struct AvsPlugin {
    cfg: Arc<Shared>,
}

pub fn plugin() -> Arc<dyn VisPlugin> {
    Arc::new(AvsPlugin { cfg: Arc::new(Shared::new()) })
}

kinamp_core::export_plugins!(vis: plugin());

impl VisPlugin for AvsPlugin {
    fn id(&self) -> &'static str {
        "vis_avs"
    }
    fn name(&self) -> &'static str {
        "AVS (Advanced Visualization Studio)"
    }
    fn description(&self) -> &'static str {
        "Visualización en GPU (Rust + Vulkan) al estilo del AVS de Winamp: 28 efectos propios (espectro, estelas, túnel, estrellas, plasma, caleidoscopio, fuego, neón, agua, espiral, paisaje, superscope, canica de cristal, torre en espiral, jardín, fondo marino, carretera y diez al estilo de MilkDrop: remolino, espejo líquido, nebulosa, hipertúnel, tinta, explosión estelar, fractal de Julia, onda eléctrica, mosaico de ecos y aurora) que reaccionan a graves, golpes y al tempo (BPM) y muestran artista y título de lo que suena. El render va en otro proceso (vis_avs-render): un fallo suyo o del driver no afecta al audio. Clic derecho: menú con efectos y opciones. Espacio = siguiente efecto, Retroceso = anterior, R = aleatorio (ventana y pantalla completa). Pantalla completa: doble clic o F11; Esc vuelve."
    }
    fn settings(&self) -> Vec<SettingDef> {
        vec![
            SettingDef {
                key: "effect",
                label: "Efecto",
                help: "Efecto que se muestra. También desde el menú contextual (clic derecho en la ventana) y con el teclado: Espacio siguiente, Retroceso anterior, R aleatorio (también las flechas).",
                kind: SettingKind::Choice(EFFECTS.iter().map(|s| s.to_string()).collect()),
                default: EFFECTS[0].into(),
            },
            SettingDef {
                key: "auto",
                label: "Cambio automático de efecto",
                help: "Pasa a otro efecto al azar cada cierto tiempo. Por defecto: desactivado.",
                kind: SettingKind::Bool,
                default: "false".into(),
            },
            SettingDef {
                key: "auto_secs",
                label: "Intervalo del cambio automático",
                help: "Segundos entre cambios automáticos de efecto. Por defecto: 30.",
                kind: SettingKind::Int { min: 5, max: 600, step: 5, unit: "s" },
                default: AUTO_SECS_DEFAULT.to_string(),
            },
            SettingDef {
                key: "on_track",
                label: "Efecto nuevo con cada canción",
                help: "Al cambiar de tema (también el título en vivo de una emisora) pasa a otro efecto al azar. Por defecto: desactivado.",
                kind: SettingKind::Bool,
                default: "false".into(),
            },
            SettingDef {
                key: "only_favs",
                label: "Solo efectos favoritos",
                help: "Siguiente, anterior, aleatorio y los cambios automáticos eligen solo entre los favoritos (♥). Se marcan con F o desde el menú contextual. Sin favoritos, se usan todos. Por defecto: desactivado.",
                kind: SettingKind::Bool,
                default: "false".into(),
            },
            SettingDef {
                key: "title",
                label: "Título de lo que suena",
                help: "Los efectos integran el título (artista – tema o el título de la emisora): estelas, túnel, estrellas, fuego… «Al cambiar de tema» lo muestra unos segundos en cada cambio. La marquesina de neón lo muestra siempre salvo con «Nunca». Por defecto: al cambiar de tema.",
                kind: SettingKind::Choice(TITLE_OPTS.iter().map(|s| s.to_string()).collect()),
                default: TITLE_OPTS[1].into(),
            },
            SettingDef {
                key: "fps",
                label: "Fotogramas por segundo",
                help: "Ritmo objetivo del render. La ventana acoplada de Kinamp se refresca a 30 fps como mucho (ritmo de su interfaz); en pantalla completa manda este valor, limitado por el refresco del monitor. Por defecto: 30.",
                kind: SettingKind::Int { min: 10, max: 120, step: 5, unit: "fps" },
                default: FPS_DEFAULT.to_string(),
            },
            SettingDef {
                key: "res",
                label: "Resolución interna",
                help: "Fracción del tamaño de la ventana acoplada a la que dibuja el render; Kinamp amplía el resultado. 1/2 cuesta 1/4 de píxeles que 1:1. Por defecto: 1/2.",
                kind: SettingKind::Choice(RES_OPTS.iter().map(|s| s.to_string()).collect()),
                default: RES_DEFAULT.into(),
            },
            SettingDef {
                key: "monitor",
                label: "Monitor de pantalla completa",
                help: "Dónde se abre la pantalla completa (doble clic o F11 en la ventana; doble clic, F11 o Esc para volver). Por defecto: donde está la ventana acoplada.",
                kind: SettingKind::Choice(MON_OPTS.iter().map(|s| s.to_string()).collect()),
                default: MON_OPTS[0].into(),
            },
            SettingDef {
                key: "fxaa",
                label: "Suavizado FXAA",
                help: "Pasada de post-proceso FXAA en la GPU: suaviza los bordes dentados de líneas y barras (ventana acoplada y pantalla completa). Es un embellecimiento, no está en el AVS original. Por defecto: desactivado.",
                kind: SettingKind::Bool,
                default: "false".into(),
            },
            SettingDef {
                key: "bar_fall",
                label: "Caída de las barras",
                help: "Velocidad a la que bajan las barras del espectro (fracción de su altura por segundo). Más bajo = más lento y suave. Por defecto: 1,2.",
                kind: SettingKind::Float { min: 0.2, max: 4.0, step: 0.1, unit: "/s" },
                default: "1.2".into(),
            },
            SettingDef {
                key: "peak_fall",
                label: "Caída de los picos",
                help: "Velocidad a la que bajan las marcas de pico sobre las barras (tras medio segundo quietas). Por defecto: 0,5.",
                kind: SettingKind::Float { min: 0.05, max: 2.0, step: 0.05, unit: "/s" },
                default: "0.5".into(),
            },
            SettingDef {
                key: "fade",
                label: "Persistencia de las estelas (fade)",
                help: "Cuánto tardan en apagarse las estelas de los efectos con memoria (estelas, caleidoscopio, agua, superscope…). 0 = se borran enseguida, 1 = duran mucho. Por defecto: 0,6.",
                kind: SettingKind::Float { min: 0.0, max: 1.0, step: 0.05, unit: "" },
                default: "0.6".into(),
            },
            SettingDef {
                key: "blur",
                label: "Desenfoque de movimiento",
                help: "Mezcla cada fotograma con el anterior (motion blur) en todos los efectos. 0 = desactivado. Por defecto: 0.",
                kind: SettingKind::Float { min: 0.0, max: 0.9, step: 0.05, unit: "" },
                default: "0".into(),
            },
            SettingDef {
                key: "speed",
                label: "Velocidad de las animaciones",
                help: "Multiplica la velocidad de rotaciones, avances y fases. Si se conoce el tempo (BPM del tema, o estimado de la radio tras unos segundos), los efectos van además a su ritmo. Por defecto: 1.",
                kind: SettingKind::Float { min: 0.25, max: 3.0, step: 0.05, unit: "×" },
                default: "1".into(),
            },
        ]
    }
    fn configure(&self, key: &str, value: &str) {
        match key {
            "fps" => {
                if let Ok(v) = value.trim().parse::<u32>() {
                    self.cfg.fps.store(v.clamp(10, 120), Ordering::Relaxed);
                }
            }
            "res" => {
                if let Some(i) = RES_OPTS.iter().position(|o| *o == value) {
                    self.cfg.div.store(i as u32 + 1, Ordering::Relaxed);
                }
            }
            "fxaa" => {
                let bit = vis_avs_proto::post::FXAA;
                if value == "true" {
                    self.cfg.post.fetch_or(bit, Ordering::Relaxed);
                } else {
                    self.cfg.post.fetch_and(!bit, Ordering::Relaxed);
                }
            }
            "monitor" => {
                if let Some(i) = MON_OPTS.iter().position(|o| *o == value) {
                    self.cfg.monitor.store(i as u32, Ordering::Relaxed);
                }
            }
            "effect" => {
                if let Some(i) = EFFECTS.iter().position(|o| *o == value) {
                    self.cfg.effect.store(i as u32, Ordering::Relaxed);
                }
            }
            "auto" => self.cfg.auto.store((value == "true") as u32, Ordering::Relaxed),
            "on_track" => self.cfg.on_track.store((value == "true") as u32, Ordering::Relaxed),
            "only_favs" => self.cfg.only_favs.store((value == "true") as u32, Ordering::Relaxed),
            "favs" => {
                let m = value.split(';').filter_map(|n| EFFECTS.iter().position(|e| *e == n.trim())).fold(0u64, |m, i| m | 1 << i);
                self.cfg.favs.store(m, Ordering::Relaxed);
            }
            "auto_secs" => {
                if let Ok(v) = value.trim().parse::<u32>() {
                    self.cfg.auto_secs.store(v.clamp(5, 600), Ordering::Relaxed);
                }
            }
            "title" => {
                if let Some(i) = TITLE_OPTS.iter().position(|o| *o == value) {
                    self.cfg.title.store(i as u32, Ordering::Relaxed);
                }
            }
            k => {
                if let (Some(a), Some(&(_, lo, hi, _))) = (self.cfg.float(k), FLOATS.iter().find(|f| f.0 == k))
                    && let Ok(v) = value.trim().replace(',', ".").parse::<f64>()
                {
                    a.store((v.clamp(lo, hi) as f32).to_bits(), Ordering::Relaxed);
                }
            }
        }
    }
    fn start(&self, req: &VisRequest) -> Result<Box<dyn VisSession>> {
        let mut s = AvsSession { cfg: self.cfg.clone(), req: req.clone(), run: None, status: VisStatus::Starting, req_seen: 0, auto_t0: Instant::now(), title: String::new(), hidden: false, lyric: String::new() };
        s.launch();
        Ok(Box::new(s))
    }
}

/// Render en marcha.
struct Running {
    map: Mapping,
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<win::Job>,
    wd: Watchdog,
}

impl Drop for Running {
    /// Pide salir y, en un hilo aparte (sin bloquear la UI), espera hasta 500 ms antes de
    /// matarlo. En Windows el cierre del Job Object lo mata igualmente.
    fn drop(&mut self) {
        self.map.region().hdr().quit.store(1, Ordering::Release);
        let child = self.child.take();
        #[cfg(windows)]
        let job = self.job.take();
        std::thread::spawn(move || {
            if let Some(mut c) = child {
                let t0 = Instant::now();
                while t0.elapsed() < Duration::from_millis(500) {
                    if let Ok(Some(_)) = c.try_wait() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = c.kill();
                let _ = c.wait();
            }
            #[cfg(windows)]
            drop(job);
        });
    }
}

struct AvsSession {
    cfg: Arc<Shared>,
    req: VisRequest,
    run: Option<Running>,
    status: VisStatus,
    /// Última petición del render vista (`req_seq`).
    req_seen: u32,
    /// Último cambio de efecto (para el automático).
    auto_t0: Instant,
    /// La ventana acoplada no se ve (orden `hidden`).
    hidden: bool,
    /// Letra publicada (orden `lyric`).
    lyric: String,
    /// Título actual (se reenvía si el render se reinicia).
    title: String,
}

static SESSION_N: AtomicU32 = AtomicU32::new(0);

impl AvsSession {
    fn exe(&self) -> Option<PathBuf> {
        let mut dirs: Vec<PathBuf> = self.req.plugin_dir.iter().cloned().collect();
        if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
            dirs.push(d.join("plugins"));
            dirs.push(d);
        }
        dirs.into_iter().map(|d| d.join(RENDER_EXE)).find(|p| p.is_file())
    }

    fn launch(&mut self) {
        self.run = None;
        self.status = match self.try_launch() {
            Ok(r) => {
                r.map.region().write_title(&self.title);
                r.map.region().write_lyric(&self.lyric);
                self.req_seen = 0;
                self.run = Some(r);
                self.write_control();
                VisStatus::Starting
            }
            Err(e) => VisStatus::Unavailable(e),
        };
    }

    fn try_launch(&self) -> std::result::Result<Running, String> {
        let exe = self.exe().ok_or_else(|| format!("no se encuentra {RENDER_EXE} junto al plugin"))?;
        let name = vis_avs_proto::unique_name(std::process::id(), SESSION_N.fetch_add(1, Ordering::Relaxed));
        let map = Mapping::create(&name).map_err(|e| format!("memoria compartida {name}: {e}"))?;
        map.region().init();
        let mut cmd = Command::new(&exe);
        cmd.arg("--shm").arg(&name).arg("--parent").arg(std::process::id().to_string()).stdin(Stdio::null()).stdout(Stdio::null());
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            let parent = std::process::id() as libc::pid_t;
            // SAFETY: solo llamadas async-signal-safe entre fork y exec.
            unsafe {
                cmd.pre_exec(move || {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    if libc::getppid() != parent {
                        libc::_exit(1);
                    }
                    Ok(())
                });
            }
        }
        // macOS: MoltenVK escribe su versión y la GPU por stderr en cada arranque; solo errores,
        // salvo que se pida diagnóstico (KINAMP_TIMING) o el usuario ya lo haya configurado.
        if cfg!(target_os = "macos") && std::env::var_os("MVK_CONFIG_LOG_LEVEL").is_none() && std::env::var_os("KINAMP_TIMING").is_none() {
            cmd.env("MVK_CONFIG_LOG_LEVEL", "1");
        }
        let child = cmd.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        #[cfg(windows)]
        let job = win::Job::kill_on_close(&child).ok();
        Ok(Running {
            map,
            child: Some(child),
            #[cfg(windows)]
            job,
            wd: Watchdog::new(Instant::now()),
        })
    }

    /// Control host → render: tamaño (ya dividido), fps, monitor y posición de la ventana.
    fn write_control(&self) {
        let Some(r) = &self.run else { return };
        let h = r.map.region();
        let h = h.hdr();
        let div = self.cfg.div.load(Ordering::Relaxed).clamp(1, 4);
        h.req_w.store((self.req.width / div).max(1), Ordering::Relaxed);
        h.req_h.store((self.req.height / div).max(1), Ordering::Relaxed);
        h.fps.store(self.cfg.fps.load(Ordering::Relaxed), Ordering::Relaxed);
        h.monitor.store(self.cfg.monitor.load(Ordering::Relaxed), Ordering::Relaxed);
        h.post.store(self.cfg.post.load(Ordering::Relaxed), Ordering::Relaxed);
        h.effect.store(self.cfg.effect.load(Ordering::Relaxed), Ordering::Relaxed);
        h.title_mode.store(self.cfg.title.load(Ordering::Relaxed), Ordering::Relaxed);
        let c = &self.cfg;
        for (d, s) in [(&h.bar_fall, &c.bar_fall), (&h.peak_fall, &c.peak_fall), (&h.fade, &c.fade), (&h.blur, &c.blur), (&h.speed, &c.speed), (&h.bpm, &c.bpm)] {
            d.store(s.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        h.hidden.store(self.hidden as u32, Ordering::Relaxed);
        h.dock_x.store(self.req.screen_pos.0, Ordering::Relaxed);
        h.dock_y.store(self.req.screen_pos.1, Ordering::Release);
    }
}

impl VisSession for AvsSession {
    fn push_audio(&mut self, a: &VisAudio) {
        // Cambio automático (solo sonando: en pausa no tiene sentido ir cambiando).
        let secs = self.cfg.auto_secs.load(Ordering::Relaxed).max(5) as u64;
        if self.cfg.auto.load(Ordering::Relaxed) == 0 || !a.playing {
            self.auto_t0 = Instant::now();
        } else if self.auto_t0.elapsed() >= Duration::from_secs(secs) {
            self.cfg.step_effect(0);
            self.auto_t0 = Instant::now();
        }
        self.write_control();
        if let Some(r) = &self.run {
            r.map.region().write_audio(a.rate, a.playing, a.wave, a.spectrum);
        }
    }

    fn frame(&mut self, since: u64, out: &mut Vec<u32>) -> Option<VisFrame> {
        let r = self.run.as_ref()?;
        let reg = r.map.region();
        if reg.hdr().fullscreen.load(Ordering::Relaxed) != 0 {
            return None;
        }
        reg.read_frame(since, out).map(|(width, height, number)| VisFrame { width, height, number })
    }

    fn resize(&mut self, width: u32, height: u32, screen_pos: (i32, i32)) {
        self.req.width = width;
        self.req.height = height;
        self.req.screen_pos = screen_pos;
        self.write_control();
    }

    fn toggle_fullscreen(&mut self) {
        if let Some(r) = &self.run {
            r.map.region().hdr().fs_toggle.fetch_add(1, Ordering::Release);
        }
    }

    fn status(&mut self) -> VisStatus {
        let Some(r) = &mut self.run else { return self.status.clone() };
        let reg = r.map.region();
        let exited = r.child.as_mut().and_then(|c| c.try_wait().ok().flatten());
        if let Some(code) = exited {
            let failed = reg.hdr().state.load(Ordering::Acquire) == state::ERROR || code.code() == Some(EXIT_UNAVAILABLE);
            self.status = if failed {
                VisStatus::Unavailable(reg.error().unwrap_or_else(|| "el renderizador no pudo iniciar Vulkan".into()))
            } else {
                VisStatus::Stopped(match code.code() {
                    Some(c) => format!("el renderizador terminó (código {c})"),
                    None => "el renderizador terminó por una señal".into(),
                })
            };
            self.run = None;
            return self.status.clone();
        }
        let hb = reg.hdr().heartbeat.load(Ordering::Acquire);
        if !r.wd.alive(hb, Instant::now()) {
            if let Some(c) = r.child.as_mut() {
                let _ = c.kill();
            }
            self.status = VisStatus::Stopped(if hb == 0 { format!("el renderizador no arrancó en {} s", vis_avs_proto::START_TIMEOUT.as_secs()) } else { "el renderizador no responde (3 s sin latido)".into() });
            self.run = None;
            return self.status.clone();
        }
        let h = reg.hdr();
        self.status = if h.fullscreen.load(Ordering::Relaxed) != 0 {
            VisStatus::Fullscreen
        } else if h.state.load(Ordering::Relaxed) == state::RUNNING && h.latest.load(Ordering::Relaxed) <= 1 {
            VisStatus::Running
        } else {
            VisStatus::Starting
        };
        self.status.clone()
    }

    fn command(&mut self, cmd: &str, arg: &str) -> Result<String> {
        let name = |i: u32| EFFECTS[(i as usize).min(EFFECTS.len() - 1)].to_string();
        let r = match cmd {
            "effects" => EFFECTS.join("\n"),
            "effect" => self.cfg.effect.load(Ordering::Relaxed).to_string(),
            "next" => name(self.cfg.step_effect(1)),
            "prev" => name(self.cfg.step_effect(-1)),
            "random" => name(self.cfg.step_effect(0)),
            "set" => {
                let i: u32 = arg.trim().parse().map_err(|_| err!("índice de efecto no válido: {arg}"))?;
                if i as usize >= EFFECTS.len() {
                    return Err(err!("índice de efecto no válido: {arg}"));
                }
                self.cfg.effect.store(i, Ordering::Relaxed);
                name(i)
            }
            "lyric" => {
                if arg != self.lyric {
                    self.lyric = arg.to_string();
                    if let Some(r) = &self.run {
                        r.map.region().write_lyric(arg);
                    }
                }
                String::new()
            }
            "hidden" => {
                self.hidden = arg.trim() == "1";
                self.write_control();
                String::new()
            }
            "fav" => {
                let i = self.cfg.effect.load(Ordering::Relaxed) as usize % EFFECTS.len();
                self.cfg.favs.fetch_xor(1 << i, Ordering::Relaxed);
                self.cfg.favs_text()
            }
            "favs" => self.cfg.favs_text(),
            "title" => {
                if arg != self.title {
                    // Otro tema (no el primero de la sesión): efecto nuevo si se pidió.
                    let changed = !self.title.is_empty() && !arg.is_empty();
                    self.title = arg.to_string();
                    if let Some(r) = &self.run {
                        r.map.region().write_title(arg);
                    }
                    if changed && self.cfg.on_track.load(Ordering::Relaxed) == 1 {
                        self.cfg.step_effect(0);
                        self.auto_t0 = Instant::now();
                        self.write_control();
                    }
                }
                String::new()
            }
            "bpm" => {
                let v: f32 = arg.trim().parse().unwrap_or(0.0);
                let v = if (40.0..=250.0).contains(&v) { v } else { 0.0 };
                self.cfg.bpm.store(v.to_bits(), Ordering::Relaxed);
                String::new()
            }
            "poll" => {
                let Some(r) = &self.run else { return Ok(String::new()) };
                match r.map.region().take_request(&mut self.req_seen) {
                    Some((vis_avs_proto::req::MENU, x, y)) => format!("menu {x} {y}"),
                    Some((vis_avs_proto::req::NEXT, ..)) => "next".into(),
                    Some((vis_avs_proto::req::PREV, ..)) => "prev".into(),
                    Some((vis_avs_proto::req::RANDOM, ..)) => "random".into(),
                    Some((vis_avs_proto::req::FAV, ..)) => "fav".into(),
                    Some((vis_avs_proto::req::LYRIC_EARLIER, ..)) => "lyric_earlier".into(),
                    Some((vis_avs_proto::req::LYRIC_LATER, ..)) => "lyric_later".into(),
                    _ => String::new(),
                }
            }
            _ => return Err(err!("orden no soportada: {cmd}")),
        };
        if matches!(cmd, "next" | "prev" | "random" | "set") {
            self.auto_t0 = Instant::now();
            self.write_control();
        }
        Ok(r)
    }

    fn restart(&mut self) -> Result<()> {
        self.launch();
        match &self.status {
            VisStatus::Unavailable(e) => Err(err!("{e}")),
            _ => Ok(()),
        }
    }
}

#[cfg(windows)]
mod win {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// Job Object propio: al cerrarse su handle (también si Kinamp muere) el SO mata el render.
    pub struct Job(HANDLE);

    unsafe impl Send for Job {}

    impl Job {
        pub fn kill_on_close(child: &std::process::Child) -> std::io::Result<Job> {
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let job = Job(h);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const std::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 || AssignProcessToJobObject(h, child.as_raw_handle() as HANDLE) == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_pool() {
        let p = AvsPlugin { cfg: Arc::new(Shared::new()) };
        // Sin «solo favoritos»: todos, en orden.
        p.configure("favs", &format!("{};{};no existe", EFFECTS[2], EFFECTS[5]));
        assert_eq!(p.cfg.favs_text(), format!("{};{}", EFFECTS[2], EFFECTS[5]));
        assert_eq!(p.cfg.step_effect(1), 1);
        p.configure("only_favs", "true");
        // Desde 1 (no favorito): siguiente = primer favorito por encima; luego alterna.
        assert_eq!(p.cfg.step_effect(1), 2);
        assert_eq!(p.cfg.step_effect(1), 5);
        assert_eq!(p.cfg.step_effect(1), 2);
        assert_eq!(p.cfg.step_effect(-1), 5);
        for _ in 0..20 {
            assert!([2, 5].contains(&p.cfg.step_effect(0)));
        }
        // Aleatorio con dos favoritos: siempre el otro.
        let a = p.cfg.effect.load(Ordering::Relaxed);
        assert_ne!(p.cfg.step_effect(0), a);
        // Sin favoritos, «solo favoritos» no deja la lista vacía.
        p.configure("favs", "");
        assert_eq!(p.cfg.pool().len(), EFFECTS.len());
    }

    #[test]
    fn settings_parse_and_defaults() {
        let p = AvsPlugin { cfg: Arc::new(Shared::new()) };
        // Los valores por defecto declarados coinciden con el estado inicial.
        for d in p.settings() {
            p.configure(d.key, &d.default);
        }
        assert_eq!((p.cfg.fps.load(Ordering::Relaxed), p.cfg.div.load(Ordering::Relaxed), p.cfg.monitor.load(Ordering::Relaxed)), (30, 2, 0));
        p.configure("fps", "500");
        assert_eq!(p.cfg.fps.load(Ordering::Relaxed), 120, "acotado");
        p.configure("res", "1/4");
        p.configure("monitor", "Monitor 2");
        assert_eq!((p.cfg.div.load(Ordering::Relaxed), p.cfg.monitor.load(Ordering::Relaxed)), (4, 3));
        p.configure("res", "basura");
        assert_eq!(p.cfg.div.load(Ordering::Relaxed), 4, "valor desconocido: sin cambios");
        // FXAA: apagado por defecto (regla de fidelidad); se activa y desactiva por bit.
        assert_eq!(p.cfg.post.load(Ordering::Relaxed), 0);
        p.configure("fxaa", "true");
        assert_eq!(p.cfg.post.load(Ordering::Relaxed), vis_avs_proto::post::FXAA);
        p.configure("fxaa", "false");
        assert_eq!(p.cfg.post.load(Ordering::Relaxed), 0);
        // Efecto, cambio automático y título.
        assert_eq!((p.cfg.effect.load(Ordering::Relaxed), p.cfg.auto.load(Ordering::Relaxed), p.cfg.title.load(Ordering::Relaxed)), (0, 0, 1));
        p.configure("effect", EFFECTS[3]);
        p.configure("auto", "true");
        p.configure("auto_secs", "1");
        p.configure("title", "Siempre");
        assert_eq!((p.cfg.effect.load(Ordering::Relaxed), p.cfg.auto.load(Ordering::Relaxed), p.cfg.auto_secs.load(Ordering::Relaxed), p.cfg.title.load(Ordering::Relaxed)), (3, 1, 5, 2));
        // Reales: defecto declarado = estado inicial, coma decimal y acotado.
        let f = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Relaxed));
        for (k, _, _, d) in FLOATS {
            assert_eq!(f(p.cfg.float(k).unwrap()), d as f32, "{k}");
        }
        p.configure("fade", "0,25");
        p.configure("speed", "99");
        assert_eq!((f(&p.cfg.fade), f(&p.cfg.speed)), (0.25, 3.0));
    }

    #[test]
    fn effect_navigation() {
        let s = Shared::new();
        let n = EFFECTS.len() as u32;
        assert_eq!(s.step_effect(-1), n - 1, "anterior desde el primero: el último");
        assert_eq!(s.step_effect(1), 0);
        for _ in 0..50 {
            let before = s.effect.load(Ordering::Relaxed);
            let r = s.step_effect(0);
            assert!(r < n && r != before, "aleatorio: otro efecto válido");
        }
    }

    /// Capturas de cada efecto con audio sintético (bombo a 120 ppm + barrido), con el render
    /// real de `target/<perfil>`: `KINAMP_AVS_SHOTS=<carpeta> cargo test --release -p vis_avs
    /// -- --ignored effect_shots`. Escribe `fx<n>.bgra` (u32 ancho, u32 alto, píxeles BGRA).
    #[test]
    #[ignore]
    fn effect_shots() {
        let Some(out) = std::env::var_os("KINAMP_AVS_SHOTS").map(PathBuf::from) else { return };
        std::fs::create_dir_all(&out).unwrap();
        // El binario de pruebas está en target/<perfil>/deps o, con el build-dir nuevo de cargo, más abajo.
        let exe = std::env::current_exe().unwrap();
        let exe_dir = exe.ancestors().find(|d| d.join(RENDER_EXE).is_file()).expect("compila antes vis_avs_render").to_path_buf();
        let p = AvsPlugin { cfg: Arc::new(Shared::new()) };
        p.configure("title", "Siempre");
        p.configure("res", "1:1");
        // KINAMP_AVS_SIZE=<ancho>x<alto>: tamaño del fotograma (por defecto 640x400).
        let (width, height) = std::env::var("KINAMP_AVS_SIZE")
            .ok()
            .and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?))))
            .unwrap_or((640, 400));
        let req = VisRequest { plugin_dir: Some(exe_dir), width, height, ..Default::default() };
        // KINAMP_AVS_ONLY=14,15: solo esos efectos. KINAMP_AVS_FRAMES=n: n fotogramas cada 0,4 s
        // (fx<n>_1.bgra, fx<n>_2.bgra… y el último, fx<n>.bgra) para ver el movimiento.
        let only: Option<Vec<usize>> = std::env::var("KINAMP_AVS_ONLY").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect());
        let shots: u32 = std::env::var("KINAMP_AVS_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
        for (n, _) in EFFECTS.iter().enumerate() {
            if only.as_ref().is_some_and(|o| !o.contains(&n)) {
                continue;
            }
            let mut s = p.start(&req).unwrap();
            s.command("set", &n.to_string()).unwrap();
            s.command("title", "Artista de prueba – Canción de ejemplo").unwrap();
            s.command("bpm", "120").unwrap();
            let rate = 48000.0f32;
            let mut frame = Vec::new();
            let mut got = None;
            // El tiempo de la captura cuenta desde el primer fotograma, no desde el arranque:
            // el render tarda de décimas a varios segundos en estar listo (en macOS, MoltenVK
            // compila los shaders a Metal). Sin fotogramas se espera lo mismo que el plugin
            // (`START_TIMEOUT`), o hasta que el render muera.
            let begun = Instant::now();
            let mut t0 = begun;
            let mut st = VisStatus::Starting;
            let mut k = 0u32;
            let mut shot = 0u32;
            let save = |name: String, fr: &kinamp_core::VisFrame, frame: &[u32]| {
                let mut bytes = Vec::with_capacity(8 + frame.len() * 4);
                bytes.extend_from_slice(&fr.width.to_le_bytes());
                bytes.extend_from_slice(&fr.height.to_le_bytes());
                for px in frame {
                    bytes.extend_from_slice(&px.to_le_bytes());
                }
                std::fs::write(out.join(name), bytes).unwrap();
            };
            loop {
                if got.is_none() {
                    if begun.elapsed() > vis_avs_proto::START_TIMEOUT + Duration::from_secs(5) || matches!(st, VisStatus::Unavailable(_) | VisStatus::Stopped(_)) {
                        break;
                    }
                } else if t0.elapsed() >= Duration::from_millis(3500 + 400 * (shots as u64 - 1)) {
                    break;
                }
                if shot + 1 < shots && t0.elapsed() >= Duration::from_millis(3500 + 400 * shot as u64) {
                    if let Some(fr) = &got {
                        shot += 1;
                        save(format!("fx{n}_{shot}.bgra"), fr, &frame);
                    }
                }
                let t = k as f32 / 30.0;
                let beat = (-(t % 0.5) * 9.0).exp();
                let f = 200.0 + 1800.0 * (0.5 + 0.5 * (t * 0.7).sin());
                let wave: Vec<f32> = (0..WAVE_N_T)
                    .map(|i| {
                        let x = t + i as f32 / rate;
                        0.7 * beat * (x * 60.0 * std::f32::consts::TAU).sin() + 0.3 * (x * f * std::f32::consts::TAU).sin()
                    })
                    .collect();
                let spec: Vec<f32> = (0..SPEC_N_T)
                    .map(|b| {
                        let fb = b as f32 / SPEC_N_T as f32;
                        let bass = if fb < 0.15 { 50.0 * beat } else { 0.0 };
                        -60.0 + bass + 30.0 * (1.0 - fb) * (0.6 + 0.4 * (t * 2.0 + fb * 9.0).sin()).max(0.0)
                    })
                    .collect();
                s.push_audio(&VisAudio { rate: 48000, playing: true, wave: &wave, spectrum: &spec });
                st = s.status();
                if let Some(fr) = s.frame(0, &mut frame) {
                    if got.is_none() {
                        if std::env::var_os("KINAMP_TIMING").is_some() {
                            eprintln!("fx{n}: primer fotograma a los {:.0} ms", begun.elapsed().as_secs_f64() * 1e3);
                        }
                        t0 = Instant::now();
                    }
                    got = Some(fr);
                }
                k += 1;
                std::thread::sleep(Duration::from_millis(33));
            }
            let fr = got.unwrap_or_else(|| panic!("fx{n}: sin fotogramas del render en {:.1} s: {st:?} ({})", begun.elapsed().as_secs_f64(), req.plugin_dir.as_ref().unwrap().display()));
            save(format!("fx{n}.bgra"), &fr, &frame);
        }
    }

    const WAVE_N_T: usize = 576;
    const SPEC_N_T: usize = 128;

    #[test]
    fn missing_renderer_is_unavailable() {
        let p = plugin();
        let req = VisRequest { plugin_dir: Some(std::env::temp_dir().join("no-existe-kinamp")), ..Default::default() };
        let mut s = p.start(&req).unwrap();
        // En el árbol de cargo puede existir target/<perfil>/vis_avs-render: solo se comprueba
        // el caso sin render (el de deps/ no lo tiene al lado).
        if let VisStatus::Unavailable(e) = s.status() {
            assert!(e.contains(RENDER_EXE), "{e}");
        }
    }
}
