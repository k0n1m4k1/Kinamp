//! `vis_avs-render`: renderizador de la visualización AVS de Kinamp (fase 0).
//!
//! Proceso aparte, lanzado por el plugin `vis_avs` con `--shm <nombre> --parent <pid>`. Lee
//! control y audio de la memoria compartida (`vis_avs_proto`), dibuja con Vulkan (ash) y deja
//! los fotogramas en esa misma memoria para la ventana acoplada de Kinamp. La pantalla completa
//! la hace aquí, en su propia ventana (winit) con swapchain.
//!
//! - Sin Vulkan (sin biblioteca, sin driver, sin GPU): publica el error en la memoria
//!   compartida y sale con código 3 (`EXIT_UNAVAILABLE`).
//! - `--probe`: solo comprueba Vulkan y escribe el dispositivo o el error (diagnóstico).
//! - macOS: Vulkan es MoltenVK (ver `gpu.rs`). El proceso es una aplicación «accesoria» (sin
//!   icono en el Dock ni barra de menús, y no quita el foco a Kinamp al arrancar) y la pantalla
//!   completa es la «simple» de winit: la ventana cubre la pantalla en el mismo espacio, sin
//!   la animación ni el espacio aparte de la pantalla completa nativa, para que los menús de
//!   Kinamp se vean encima. Sin probar en un Mac.
//!
//! Efectos: uno por fichero en `shaders/fx/<n>_<nombre>.glsl` (con `fx/common.glsl` delante),
//! en el orden de `vis_avs_proto::EFFECTS`. El host elige el efecto (`effect`) y manda el
//! título de lo que suena; aquí se rasteriza (`title.rs`) y se calculan graves, medios,
//! agudos, golpes, picos y la fase del tempo (con el BPM que manda Kinamp) para los shaders.
//! En pantalla completa: Espacio/→/N siguiente, Retroceso/←/P anterior, R aleatorio, clic
//! derecho = menú de Kinamp (petición por la memoria compartida).
//!
//! Shaders: GLSL 450, compilados a SPIR-V con naga-cli 31 (`cargo install naga-cli`) y
//! versionados (`*.spv`, incluidos con `include_bytes!`); no hace falta toolchain C++ ni
//! glslang para compilar Kinamp. Tras editar un shader: `python shaders/build_fx.py`.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod gpu;
mod title;

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use vis_avs_proto::{Audio, EFFECTS, EXIT_UNAVAILABLE, MAX_H, MAX_W, Mapping, Region, SPEC_N, WAVE_N, req, state};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
#[cfg(not(target_os = "macos"))]
use winit::window::Fullscreen;
use winit::window::{Window, WindowId};

/// Hora local del sistema (0..24) para los efectos que siguen el día (Carretera: de día,
/// atardecer y noche con faros). Se consulta al SO como mucho una vez por minuto.
/// `KINAMP_AVS_HOUR=<h>` la fija (capturas).
fn local_hour() -> f32 {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, f32)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    match *c {
        Some((t, h)) if t.elapsed() < Duration::from_secs(60) => h,
        _ => {
            let h = query_local_hour();
            *c = Some((Instant::now(), h));
            h
        }
    }
}

fn query_local_hour() -> f32 {
    if let Some(h) = std::env::var("KINAMP_AVS_HOUR").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
        return h.rem_euclid(24.0);
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTime {
            year: u16,
            month: u16,
            dow: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            ms: u16,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocalTime(t: *mut SystemTime);
        }
        let mut t = SystemTime { year: 0, month: 0, dow: 0, day: 0, hour: 0, minute: 0, second: 0, ms: 0 };
        // SAFETY: GetLocalTime rellena la estructura (SYSTEMTIME, 8 × u16) y no falla.
        unsafe { GetLocalTime(&mut t) };
        t.hour as f32 + t.minute as f32 / 60.0 + t.second as f32 / 3600.0
    }
    #[cfg(unix)]
    {
        // SAFETY: time/localtime_r con punteros válidos a variables locales.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return 12.0;
            }
            tm.tm_hour as f32 + tm.tm_min as f32 / 60.0 + tm.tm_sec as f32 / 3600.0
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        12.0
    }
}

use gpu::{Gpu, LYRIC_H, LYRIC_W, Swap, TITLE_H, TITLE_W, UBO_FLOATS, UBO_INFO};

/// Parámetro de configuración de MoltenVK (ver `main`).
const MVK_ARG_BUFFERS: &str = "MVK_CONFIG_USE_METAL_ARGUMENT_BUFFERS";

/// Diagnóstico por stderr (misma variable que Kinamp).
fn timing() -> bool {
    std::env::var_os("KINAMP_TIMING").is_some()
}

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}

fn main() {
    // macOS: MoltenVK sin «argument buffers» de Metal (enlaza cada recurso por separado, su
    // camino clásico). Con ellos, `vkCreateInstance` aborta el proceso en la GPU paravirtual de
    // las máquinas virtuales Intel (su driver no implementa `newArgumentEncoderWithArguments`,
    // CI del 16-12-2026), y este render solo enlaza un UBO y unas pocas texturas. Se respeta el
    // valor que venga en el entorno. Va lo primero: aún no hay más hilos que lean el entorno.
    if cfg!(target_os = "macos") && std::env::var_os(MVK_ARG_BUFFERS).is_none() {
        unsafe { std::env::set_var(MVK_ARG_BUFFERS, "0") };
    }
    if std::env::args().any(|a| a == "--probe") {
        match Gpu::new() {
            Ok(g) => {
                println!("Vulkan OK: {} (pantalla completa: {})", g.name, if g.fullscreen_supported() { "sí" } else { "no" });
                if timing() {
                    eprintln!("vis_avs-render: dispositivo {:.1} ms, pipelines {:.1} ms", g.init_ms.0, g.init_ms.1);
                }
                std::process::exit(0);
            }
            Err(e) => {
                println!("Vulkan no disponible: {e}");
                std::process::exit(EXIT_UNAVAILABLE);
            }
        }
    }
    let Some(name) = arg("--shm") else {
        eprintln!("uso: vis_avs-render --shm <nombre> --parent <pid> | --probe");
        std::process::exit(2);
    };
    let parent: u32 = arg("--parent").and_then(|p| p.parse().ok()).unwrap_or(0);
    let map = match Mapping::open(&name) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("vis_avs-render: memoria compartida {name}: {e}");
            std::process::exit(2);
        }
    };
    let reg = map.region();
    if let Err(e) = reg.check() {
        reg.set_error(&e);
        std::process::exit(EXIT_UNAVAILABLE);
    }
    let t_init = Instant::now();
    let gpu = match Gpu::new() {
        Ok(g) => {
            if timing() {
                eprintln!("vis_avs-render: Vulkan listo en {:.1} ms: dispositivo {:.1} ms, pipelines {:.1} ms ({})", t_init.elapsed().as_secs_f64() * 1e3, g.init_ms.0, g.init_ms.1, g.name);
            }
            g
        }
        Err(e) => {
            reg.set_error(&format!("Vulkan no disponible: {e}"));
            std::process::exit(EXIT_UNAVAILABLE);
        }
    };
    reg.hdr().state.store(state::RUNNING, Ordering::Release);
    let mut app = App::new(map, gpu, parent);
    // Sin servidor gráfico (Linux sin DISPLAY) no hay bucle de ventanas: solo la acoplada.
    let el = {
        #[cfg(target_os = "linux")]
        {
            use winit::platform::x11::EventLoopBuilderExtX11;
            EventLoop::builder().with_x11().build()
        }
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            EventLoop::builder().with_activation_policy(ActivationPolicy::Accessory).with_default_menu(false).with_activate_ignoring_other_apps(false).build()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            EventLoop::new()
        }
    };
    let code = match el {
        Ok(el) => {
            let _ = el.run_app(&mut app);
            app.exit_code
        }
        Err(_) => {
            while !app.should_quit() {
                app.step(None);
                let now = Instant::now();
                if app.next > now {
                    std::thread::sleep(app.next - now);
                }
            }
            app.exit_code
        }
    };
    drop(app);
    std::process::exit(code);
}

struct Fs {
    window: Window,
    swap: Option<Swap>,
    /// Puntero (px de la ventana) y último movimiento: se oculta tras 2 s quieto.
    cursor: (f64, f64),
    moved: Instant,
    cursor_shown: bool,
}

/// Segundos que se ve el título tras cambiar (modo «al cambiar de tema»).
const TITLE_SECS: f32 = 10.0;
/// Segundos que una marca de pico se queda quieta antes de caer.
const PEAK_HOLD: f32 = 0.5;

fn hf(a: &std::sync::atomic::AtomicU32) -> f32 {
    let v = f32::from_bits(a.load(Ordering::Relaxed));
    if v.is_finite() { v } else { 0.0 }
}

/// Bandas y golpe para los efectos.
#[derive(Default)]
struct Bands {
    bass: f32,
    mid: f32,
    treble: f32,
    /// Media lenta de los graves (referencia del golpe).
    avg: f32,
    beat: f32,
    since_beat: f32,
    /// Fase musical: avanza más deprisa con graves fuertes (o con el tempo, si se conoce).
    phase: f32,
    /// Tiempos de compás contados desde el inicio (fracción = posición dentro del tiempo),
    /// enganchados a los golpes detectados. Solo avanza con BPM conocido.
    beats: f32,
    /// Pulso del tempo (1 en cada tiempo, decae).
    pulse: f32,
}

struct App {
    map: Mapping,
    gpu: Gpu,
    parent: u32,
    fs: Option<Fs>,
    /// macOS: había pantalla completa en la vuelta anterior del bucle (ver `about_to_wait`).
    #[cfg(target_os = "macos")]
    had_fs: bool,
    /// Último valor visto de `fs_toggle`.
    fs_seen: u32,
    audio: Audio,
    /// Espectro suavizado (0–1): sube al instante, cae `bar_fall`/s.
    bars: [f32; SPEC_N],
    /// Marcas de pico: se quedan `PEAK_HOLD` s y caen `peak_fall`/s.
    peaks: [f32; SPEC_N],
    peak_age: [f32; SPEC_N],
    /// Tiempo de animación (s, escalado por `speed`).
    anim_t: f32,
    ubo: Box<[f32; UBO_FLOATS]>,
    t0: Instant,
    last: Instant,
    pub next: Instant,
    frame_no: u64,
    last_click: Option<Instant>,
    bands: Bands,
    effect: usize,
    effect_t0: Instant,
    seed: f32,
    font: Option<title::TitleFont>,
    title_seq: u64,
    title_px: Vec<u8>,
    /// Letra: secuencia leída, mapa, ancho usado, si hay letra y desde cuándo (fundidos).
    lyric_seq: u64,
    lyric_px: Vec<u8>,
    lyric_w: f32,
    lyric_on: bool,
    lyric_t0: Instant,
    title_w: f32,
    /// Fila del mapa donde empieza el título (0 = sin línea de artista).
    title_split: f32,
    /// Momento del último cambio de título.
    title_t0: Instant,
    /// (µs acumulados, fotogramas) para `KINAMP_TIMING`.
    cost: (u64, u64),
    exit_code: i32,
    quit: bool,
}

impl App {
    fn new(map: Mapping, gpu: Gpu, parent: u32) -> App {
        let fs_seen = map.region().hdr().fs_toggle.load(Ordering::Acquire);
        let now = Instant::now();
        App {
            map,
            gpu,
            parent,
            fs: None,
            #[cfg(target_os = "macos")]
            had_fs: false,
            fs_seen,
            audio: Audio::default(),
            bars: [0.0; SPEC_N],
            peaks: [0.0; SPEC_N],
            peak_age: [0.0; SPEC_N],
            anim_t: 0.0,
            ubo: Box::new([0.0; UBO_FLOATS]),
            t0: now,
            last: now,
            next: now,
            frame_no: 0,
            last_click: None,
            bands: Bands::default(),
            effect: usize::MAX,
            effect_t0: now,
            seed: 0.0,
            font: None,
            title_seq: 0,
            title_px: vec![0; TITLE_W * TITLE_H],
            lyric_seq: 0,
            lyric_px: vec![0; LYRIC_W * LYRIC_H],
            lyric_w: 0.0,
            lyric_on: false,
            lyric_t0: now,
            title_w: 0.0,
            title_split: 0.0,
            title_t0: now,
            cost: (0, 0),
            exit_code: 0,
            quit: false,
        }
    }

    fn reg(&self) -> Region {
        self.map.region()
    }

    fn should_quit(&self) -> bool {
        self.quit || self.reg().hdr().quit.load(Ordering::Acquire) != 0 || !parent_alive(self.parent)
    }

    /// Un fotograma: latido, audio, control y dibujo.
    fn step(&mut self, el: Option<&ActiveEventLoop>) {
        let t_step = Instant::now();
        let reg = self.reg();
        let h = reg.hdr();
        h.heartbeat.fetch_add(1, Ordering::Release);
        if self.should_quit() {
            self.quit = true;
            return;
        }
        let fps = h.fps.load(Ordering::Relaxed).clamp(10, 120);
        let period = Duration::from_secs_f64(1.0 / fps as f64);
        self.next = (self.next + period).max(t_step);
        // Pantalla completa pedida por Kinamp (doble clic o F11 en la ventana acoplada).
        let tog = h.fs_toggle.load(Ordering::Acquire);
        if tog != self.fs_seen {
            self.fs_seen = tog;
            match el {
                Some(el) if self.fs.is_none() => self.enter_fullscreen(el),
                _ => self.leave_fullscreen(),
            }
        }
        // Kinamp minimizado: nadie ve la ventana acoplada; en espera hasta que vuelva.
        if self.fs.is_none() && h.hidden.load(Ordering::Relaxed) != 0 {
            self.next = t_step + Duration::from_millis(100);
            return;
        }
        let eff = (h.effect.load(Ordering::Relaxed) as usize).min(EFFECTS.len() - 1);
        if eff != self.effect {
            if self.effect != usize::MAX {
                self.gpu.reset_feedback();
            }
            self.effect = eff;
            self.effect_t0 = t_step;
            self.seed = (t_step.duration_since(self.t0).as_nanos() % 1000) as f32 / 1000.0;
        }
        if let Some((seq, text)) = reg.read_title(self.title_seq) {
            self.title_seq = seq;
            if self.font.is_none() {
                self.font = title::TitleFont::load();
            }
            (self.title_w, self.title_split) = self.font.as_ref().map(|f| f.render(&text, &mut self.title_px)).unwrap_or((0.0, 0.0));
            self.gpu.set_title(&self.title_px);
            self.title_t0 = t_step;
        }
        if let Some((seq, text)) = reg.read_lyric(self.lyric_seq) {
            self.lyric_seq = seq;
            if text.trim().is_empty() {
                // Se apaga con fundido sobre el último mapa.
                if self.lyric_on {
                    self.lyric_on = false;
                    self.lyric_t0 = t_step;
                }
            } else {
                if self.font.is_none() {
                    self.font = title::TitleFont::load();
                }
                self.lyric_w = self.font.as_ref().map(|f| f.render_lyric(&text, &mut self.lyric_px)).unwrap_or(0.0);
                self.gpu.set_lyric(&self.lyric_px);
                self.lyric_on = true;
                self.lyric_t0 = t_step;
            }
        }
        let ls = t_step.duration_since(self.lyric_t0).as_secs_f32();
        let lop = if self.lyric_on { (ls / 0.18).min(1.0) } else { (1.0 - ls / 0.4).max(0.0) };
        self.gpu.lyric_pc = [lop, self.lyric_w, 0.0, 0.0];
        self.update_audio();
        let fx: &[gpu::PostFx] = if h.post.load(Ordering::Relaxed) & vis_avs_proto::post::FXAA != 0 { &[gpu::PostFx::Fxaa] } else { &[] };
        self.gpu.set_post(fx);
        let r = if let Some(fs) = &mut self.fs {
            if fs.cursor_shown && t_step.duration_since(fs.moved) > Duration::from_secs(2) {
                fs.window.set_cursor_visible(false);
                fs.cursor_shown = false;
            }
            match fs.swap.as_ref() {
                Some(s) => match self.gpu.render_to_swap(s, self.effect, &self.ubo) {
                    Ok(true) => Ok(()),
                    Ok(false) => {
                        let sz = fs.window.inner_size();
                        let mut s = fs.swap.take().unwrap();
                        let r = self.gpu.rebuild_swap(&mut s, sz.width, sz.height);
                        fs.swap = Some(s);
                        r
                    }
                    Err(e) => Err(e),
                },
                None => Ok(()),
            }
        } else {
            let (w, hh) = (h.req_w.load(Ordering::Relaxed), h.req_h.load(Ordering::Relaxed));
            let (w, hh) = if w == 0 || hh == 0 { (256, 128) } else { (w.clamp(16, MAX_W), hh.clamp(16, MAX_H)) };
            self.frame_no += 1;
            let n = self.frame_no;
            self.gpu.render_to_host(w, hh, self.effect, &self.ubo, |px| reg.write_frame(w, hh, n, |dst| dst.copy_from_slice(px)))
        };
        if let Err(e) = r {
            // Dispositivo perdido, GPU colgada…: Kinamp verá el fin del proceso y ofrecerá reiniciar.
            eprintln!("vis_avs-render: {e}");
            self.exit_code = 4;
            self.quit = true;
        }
        let us = t_step.elapsed().as_micros().min(u32::MAX as u128) as u32;
        h.render_us.store(us, Ordering::Relaxed);
        self.cost.0 += us as u64;
        self.cost.1 += 1;
        if timing() && self.cost.1.is_multiple_of(150) {
            eprintln!(
                "vis_avs-render: {} fotogramas en {:.2} s; {:.0} µs/fotograma (dibujo + copia a memoria compartida)",
                self.cost.1,
                self.t0.elapsed().as_secs_f64(),
                self.cost.0 as f64 / self.cost.1 as f64
            );
        }
    }

    fn update_audio(&mut self) {
        let reg = self.reg();
        reg.read_audio(&mut self.audio);
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32().min(0.25);
        self.last = now;
        let playing = self.audio.playing;
        let hd0 = reg.hdr();
        let bar_fall = hf(&hd0.bar_fall).clamp(0.05, 10.0);
        let peak_fall = hf(&hd0.peak_fall).clamp(0.01, 10.0);
        let (fade, blur, speed, bpm) = (hf(&hd0.fade).clamp(0.0, 1.0), hf(&hd0.blur).clamp(0.0, 0.9), hf(&hd0.speed).clamp(0.1, 4.0), hf(&hd0.bpm));
        for (i, db) in self.audio.spec.iter().enumerate() {
            // −70…−10 dBFS → 0…1 (mismo criterio que el analizador de la ventana principal).
            let v = if playing { ((db + 70.0) / 60.0).clamp(0.0, 1.0) } else { 0.0 };
            let b = &mut self.bars[i];
            *b = if v > *b { v } else { (*b - bar_fall * dt).max(v) };
            let (p, age) = (&mut self.peaks[i], &mut self.peak_age[i]);
            if *b >= *p {
                *p = *b;
                *age = 0.0;
            } else {
                *age += dt;
                if *age > PEAK_HOLD {
                    *p = (*p - peak_fall * dt).max(*b);
                }
            }
        }
        let u = &mut self.ubo;
        for i in 0..WAVE_N {
            u[i] = if playing { self.audio.wave[i] } else { 0.0 };
        }
        u[WAVE_N..WAVE_N + SPEC_N].copy_from_slice(&self.bars);
        u[WAVE_N + SPEC_N..WAVE_N + 2 * SPEC_N].copy_from_slice(&self.peaks);
        let (w, h) = match self.fs.as_ref().and_then(|f| f.swap.as_ref()) {
            Some(s) => (s.extent.width as f32, s.extent.height as f32),
            None => (reg.hdr().req_w.load(Ordering::Relaxed).max(16) as f32, reg.hdr().req_h.load(Ordering::Relaxed).max(16) as f32),
        };
        // Bandas: graves (≈ 20–250 Hz), medios y agudos sobre las 128 bandas logarítmicas.
        let mean = |r: std::ops::Range<usize>| self.bars[r.clone()].iter().sum::<f32>() / r.len() as f32;
        let b = &mut self.bands;
        let (bass, mid, treble) = (mean(0..20), mean(20..70), mean(70..SPEC_N));
        let k = 1.0 - (-dt * 12.0).exp();
        b.bass += (bass - b.bass) * k;
        b.mid += (mid - b.mid) * k;
        b.treble += (treble - b.treble) * k;
        b.avg += (bass - b.avg) * (1.0 - (-dt * 1.5).exp());
        b.since_beat += dt;
        let onset = playing && bass > 0.25 && bass > b.avg * 1.25 + 0.04 && b.since_beat > 0.25;
        if onset {
            b.beat = 1.0;
            b.since_beat = 0.0;
        }
        b.beat *= (-dt * 5.0).exp();
        let bpm = if (40.0..=250.0).contains(&bpm) && playing { bpm } else { 0.0 };
        if bpm > 0.0 {
            // Reloj del tempo enganchado (suavemente) a los golpes detectados.
            let before = b.beats;
            b.beats += dt * bpm / 60.0;
            if onset {
                let err = b.beats.round() - b.beats;
                b.beats += err * 0.35;
            }
            if b.beats.floor() > before.floor() {
                b.pulse = 1.0;
            }
            b.pulse *= (-dt * 6.0).exp();
            b.phase += dt * speed * (bpm / 120.0) * (0.45 + 1.1 * b.bass);
        } else {
            b.pulse = b.beat;
            b.phase += dt * speed * (0.15 + 1.6 * b.bass);
        }
        if playing {
            self.anim_t += dt * speed;
        }
        // Opacidad del título según el modo.
        let reg = self.map.region();
        let hd = reg.hdr();
        let since = now.duration_since(self.title_t0).as_secs_f32();
        let mode = hd.title_mode.load(Ordering::Relaxed);
        let always = mode == vis_avs_proto::title::ALWAYS || (mode != vis_avs_proto::title::NEVER && self.effect == 8);
        let alpha = if self.title_w <= 0.0 || mode == vis_avs_proto::title::NEVER {
            0.0
        } else if always {
            (since / 0.6).min(1.0)
        } else {
            (since / 0.6).min(1.0) * ((TITLE_SECS - since) / 1.5).clamp(0.0, 1.0)
        };
        let t = self.anim_t;
        let ef = now.duration_since(self.effect_t0).as_secs_f32();
        let b = &self.bands;
        // Golpe para los efectos: con tempo conocido, el pulso del tempo (rítmico, sin fallos)
        // y, a media fuerza, los golpes detectados.
        let rhythm = if bpm > 0.0 { b.pulse.max(b.beat * 0.5) } else { b.beat };
        u[UBO_INFO..].copy_from_slice(&[
            t,
            playing as u32 as f32,
            h,
            w,
            b.bass,
            b.mid,
            b.treble,
            rhythm,
            self.title_w,
            TITLE_H as f32,
            alpha,
            since,
            ef,
            self.seed,
            b.phase,
            b.beat,
            fade,
            blur,
            speed,
            bpm,
            b.beats,
            b.pulse,
            self.title_split,
            b.beats / 4.0,
            local_hour(),
            0.0,
            0.0,
            0.0,
        ]);
    }

    fn enter_fullscreen(&mut self, el: &ActiveEventLoop) {
        if !self.gpu.fullscreen_supported() {
            return;
        }
        let h = self.reg();
        let h = h.hdr();
        let (mon, dx, dy) = (h.monitor.load(Ordering::Relaxed), h.dock_x.load(Ordering::Relaxed), h.dock_y.load(Ordering::Relaxed));
        let monitor = match mon {
            0 => el.available_monitors().find(|m| {
                let (p, s) = (m.position(), m.size());
                dx >= p.x && dy >= p.y && dx < p.x + s.width as i32 && dy < p.y + s.height as i32
            }),
            1 => el.primary_monitor(),
            n => el.available_monitors().nth(n as usize - 2),
        }
        .or_else(|| el.primary_monitor());
        let attrs = Window::default_attributes().with_title("Kinamp AVS").with_decorations(false);
        #[cfg(not(target_os = "macos"))]
        let attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(monitor)));
        // macOS: ventana sin bordes en el monitor elegido; después, pantalla completa «simple»
        // (cubre la pantalla de la ventana y oculta Dock y barra de menús, sin espacio aparte).
        #[cfg(target_os = "macos")]
        let attrs = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            let attrs = attrs.with_borderless_game(true);
            match &monitor {
                Some(m) => attrs.with_position(m.position()).with_inner_size(m.size()),
                None => attrs,
            }
        };
        let window = match el.create_window(attrs) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("vis_avs-render: ventana: {e}");
                return;
            }
        };
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowExtMacOS;
            window.set_simple_fullscreen(true);
        }
        window.set_cursor_visible(false);
        match self.gpu.create_swap(&window) {
            Ok(s) => {
                window.focus_window();
                self.fs = Some(Fs { window, swap: Some(s), cursor: (0.0, 0.0), moved: Instant::now(), cursor_shown: false });
                h.fullscreen.store(1, Ordering::Release);
            }
            Err(e) => eprintln!("vis_avs-render: pantalla completa: {e}"),
        }
    }

    fn leave_fullscreen(&mut self) {
        if let Some(mut fs) = self.fs.take() {
            if let Some(s) = fs.swap.take() {
                self.gpu.destroy_swap(s);
            }
            // Devuelve el Dock y la barra de menús antes de cerrar la ventana.
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::WindowExtMacOS;
                fs.window.set_simple_fullscreen(false);
            }
            drop(fs.window);
        }
        self.reg().hdr().fullscreen.store(0, Ordering::Release);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, _el: &ActiveEventLoop) {}

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => self.leave_fullscreen(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => match &event.logical_key {
                Key::Named(NamedKey::F11) | Key::Named(NamedKey::Escape) => self.leave_fullscreen(),
                Key::Named(NamedKey::ArrowRight | NamedKey::Space) => self.reg().request(req::NEXT, 0, 0),
                Key::Named(NamedKey::ArrowLeft | NamedKey::Backspace) => self.reg().request(req::PREV, 0, 0),
                Key::Character(c) => match c.to_lowercase().as_str() {
                    "n" => self.reg().request(req::NEXT, 0, 0),
                    "p" => self.reg().request(req::PREV, 0, 0),
                    "r" => self.reg().request(req::RANDOM, 0, 0),
                    "f" => self.reg().request(req::FAV, 0, 0),
                    "[" => self.reg().request(req::LYRIC_EARLIER, 0, 0),
                    "]" => self.reg().request(req::LYRIC_LATER, 0, 0),
                    _ => {}
                },
                _ => {}
            },
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(fs) = &mut self.fs {
                    let moved = (position.x - fs.cursor.0).abs() + (position.y - fs.cursor.1).abs() > 1.0;
                    fs.cursor = (position.x, position.y);
                    if moved {
                        fs.moved = Instant::now();
                        if !fs.cursor_shown {
                            fs.window.set_cursor_visible(true);
                            fs.cursor_shown = true;
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. } => {
                // Menú contextual: lo abre Kinamp (sus menús se ven encima de la pantalla completa).
                if let Some(fs) = &mut self.fs {
                    let o = fs.window.inner_position().unwrap_or_default();
                    let (x, y) = (o.x + fs.cursor.0 as i32, o.y + fs.cursor.1 as i32);
                    fs.moved = Instant::now();
                    if !fs.cursor_shown {
                        fs.window.set_cursor_visible(true);
                        fs.cursor_shown = true;
                    }
                    self.reg().request(req::MENU, x, y);
                }
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let now = Instant::now();
                if self.last_click.is_some_and(|t| now.duration_since(t) < Duration::from_millis(400)) {
                    self.last_click = None;
                    self.leave_fullscreen();
                } else {
                    self.last_click = Some(now);
                }
            }
            WindowEvent::Resized(sz) => {
                if let Some(fs) = &mut self.fs
                    && let Some(mut s) = fs.swap.take()
                {
                    if let Err(e) = self.gpu.rebuild_swap(&mut s, sz.width, sz.height) {
                        eprintln!("vis_avs-render: swapchain: {e}");
                    }
                    fs.swap = Some(s);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if Instant::now() >= self.next {
            self.step(Some(el));
        }
        if self.quit {
            self.leave_fullscreen();
            el.exit();
            return;
        }
        // macOS: al cerrar la pantalla completa este proceso sigue siendo la aplicación activa,
        // ya sin ventanas; se oculta para que el sistema devuelva el foco a la anterior (Kinamp).
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::ActiveEventLoopExtMacOS;
            if self.had_fs && self.fs.is_none() {
                el.hide_application();
            }
            self.had_fs = self.fs.is_some();
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next));
    }
}

/// `false` si el proceso padre (Kinamp) ya no existe. Windows: lo cubre el Job Object.
fn parent_alive(parent: u32) -> bool {
    #[cfg(unix)]
    {
        parent == 0 || unsafe { libc::getppid() } as u32 == parent
    }
    #[cfg(not(unix))]
    {
        let _ = parent;
        true
    }
}
