//! Protocolo de memoria compartida entre el plugin `vis_avs` (dentro de Kinamp) y el
//! renderizador `vis_avs-render` (proceso aparte, Vulkan).
//!
//! Una sola región con nombre (Windows: `CreateFileMappingW` con el fichero de paginación;
//! Linux: `shm_open` + `mmap`). Disposición (offsets en bytes):
//!
//! | Zona | Offset | Tamaño | Escribe |
//! |---|---|---|---|
//! | Cabecera | 0 | 4 KiB | control: host; estado: render |
//! | Audio | 4 KiB | 8 × 4 KiB (anillo) | host |
//! | Fotogramas | 36 KiB | 2 × (64 B + 1920·1440·4 B) | render |
//!
//! Total: 36 KiB + 2 × 11 059 264 B ≈ 22,2 MB de espacio reservado; solo se tocan las páginas
//! del tamaño realmente usado (275×116 px a 1/2 de 550×232 ≈ 125 KB por fotograma).
//!
//! Sincronización sin esperas (ningún lado bloquea al otro):
//! - **Fotogramas**: doble búfer + seqlock por ranura. El render escribe en la ranura que no es
//!   `latest`, y al terminar publica `latest`. El host copia `latest` y valida con el seqlock;
//!   solo choca si tarda en copiar más que un fotograma entero del render (se queda con el
//!   anterior, sin reintentar).
//! - **Audio**: anillo de 8 ranuras con seqlock; el host escribe la `audio_head % 8` y publica
//!   `audio_head`; el render lee la más nueva.
//! - **Latido**: el render incrementa `heartbeat` en cada vuelta de su bucle; el host lo vigila
//!   con [`Watchdog`] y da el render por colgado si no cambia en [`HANG_TIMEOUT`].

use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering, fence};
use std::time::{Duration, Instant};

pub const MAGIC: u32 = u32::from_le_bytes(*b"KAVS");
/// Sube con cualquier cambio de disposición o de significado de un campo.
pub const VERSION: u32 = 5;

/// Tamaño máximo de fotograma de la ventana acoplada (px). El host escala lo que reciba.
pub const MAX_W: u32 = 1920;
pub const MAX_H: u32 = 1440;
/// Muestras de onda por bloque (como `waveform` de 576 del AVS de Winamp).
pub const WAVE_N: usize = 576;
/// Bandas de espectro por bloque (dBFS, log 20 Hz–fs/2).
pub const SPEC_N: usize = 128;
pub const AUDIO_SLOTS: usize = 8;
pub const ERR_LEN: usize = 512;

const PAGE: usize = 4096;
const OFF_AUDIO: usize = PAGE;
const AUDIO_SLOT: usize = PAGE;
const OFF_FRAMES: usize = OFF_AUDIO + AUDIO_SLOTS * AUDIO_SLOT;
const FRAME_HDR: usize = 64;
const FRAME_SLOT: usize = FRAME_HDR + (MAX_W * MAX_H * 4) as usize;
/// Tamaño total de la región.
pub const SIZE: usize = OFF_FRAMES + 2 * FRAME_SLOT;

/// Sin latido durante este tiempo = render colgado.
pub const HANG_TIMEOUT: Duration = Duration::from_secs(3);
/// Margen del primer latido (cargar Vulkan, crear dispositivo y pipeline). En macOS, más:
/// MoltenVK traduce cada shader a Metal y lo compila al crear su pipeline.
pub const START_TIMEOUT: Duration = Duration::from_secs(if cfg!(target_os = "macos") { 30 } else { 10 });

/// Estados que publica el render en `state`.
pub mod state {
    pub const STARTING: u32 = 0;
    pub const RUNNING: u32 = 1;
    /// No puede funcionar (sin Vulkan…): mensaje en la zona de error; sale con código 3.
    pub const ERROR: u32 = 2;
}

/// Bits de `Header::post` (orden de aplicación = orden de los bits).
pub mod post {
    /// Antialiasing FXAA.
    pub const FXAA: u32 = 1;
}

/// Efectos incorporados (índice = campo `effect`). Los nombres son los del menú de Kinamp.
pub const EFFECTS: [&str; 28] = [
    "Espectro y osciloscopio",
    "Estelas",
    "Espectro radial",
    "Túnel",
    "Campo de estrellas",
    "Plasma de graves",
    "Caleidoscopio",
    "Fuego",
    "Marquesina de neón",
    "Ondas de agua",
    "Espiral hipnótica",
    "Paisaje de espectro",
    "Superscope",
    "Canica de cristal",
    "Torre en espiral",
    "Jardín",
    "Fondo marino",
    "Carretera",
    // Al estilo de MilkDrop (realimentación del fotograma anterior con zoom, giro y deformación).
    "Remolino",
    "Espejo líquido",
    "Nebulosa",
    "Hipertúnel",
    "Tinta",
    "Explosión estelar",
    "Fractal de Julia",
    "Onda eléctrica",
    "Mosaico de ecos",
    "Aurora",
];

/// Modos de `Header::title_mode`: cuándo se dibuja el título de lo que suena.
pub mod title {
    pub const NEVER: u32 = 0;
    /// Unos segundos al cambiar de tema (o de título de la emisora).
    pub const ON_CHANGE: u32 = 1;
    pub const ALWAYS: u32 = 2;
}

/// Peticiones del render al host (`Header::req`), p. ej. desde la pantalla completa.
pub mod req {
    /// Abrir el menú contextual en (`req_x`, `req_y`), px físicos de pantalla.
    pub const MENU: u32 = 1;
    pub const NEXT: u32 = 2;
    pub const PREV: u32 = 3;
    pub const RANDOM: u32 = 4;
    /// Marcar/desmarcar el efecto activo como favorito (tecla F).
    pub const FAV: u32 = 5;
    /// Letra: adelantar / retrasar 0,5 s (teclas [ y ]).
    pub const LYRIC_EARLIER: u32 = 6;
    pub const LYRIC_LATER: u32 = 7;
}

/// Bytes máximos del título (UTF-8).
pub const TITLE_LEN: usize = 1024;
/// Bytes máximos de la letra (UTF-8): dos líneas.
pub const LYRIC_LEN: usize = 1024;

/// Código de salida del render cuando no puede funcionar en este equipo.
pub const EXIT_UNAVAILABLE: i32 = 3;

/// Cabecera (en el offset 0). Todo atómico: la comparten dos procesos.
#[repr(C)]
pub struct Header {
    pub magic: AtomicU32,
    pub version: AtomicU32,
    pub size: AtomicU64,
    // ---- host → render
    /// Tamaño pedido para la ventana acoplada (px, ya dividido por la resolución interna).
    pub req_w: AtomicU32,
    pub req_h: AtomicU32,
    pub fps: AtomicU32,
    /// Contador: cada incremento pide alternar la pantalla completa.
    pub fs_toggle: AtomicU32,
    /// Monitor de pantalla completa: 0 = el de la ventana acoplada, 1 = principal, n ≥ 2 = el
    /// n−1 de la lista del sistema (base 1).
    pub monitor: AtomicU32,
    /// Posición en pantalla de la ventana acoplada (px físicos).
    pub dock_x: AtomicI32,
    pub dock_y: AtomicI32,
    /// ≠ 0: terminar.
    pub quit: AtomicU32,
    /// Pasadas de post-proceso activas (bits de [`post`]).
    pub post: AtomicU32,
    // ---- render → host
    pub heartbeat: AtomicU64,
    pub state: AtomicU32,
    /// ≠ 0: en pantalla completa.
    pub fullscreen: AtomicU32,
    /// Ranura (0/1) del último fotograma completo; `u32::MAX` = ninguno.
    pub latest: AtomicU32,
    pub err_len: AtomicU32,
    pub audio_head: AtomicU64,
    /// Coste del último fotograma en el render (µs: render + copia a memoria del host).
    pub render_us: AtomicU32,
    // ---- versión 3: efectos, título y peticiones del render
    /// host → render: efecto activo (índice en [`EFFECTS`]).
    pub effect: AtomicU32,
    /// host → render: cuándo dibujar el título ([`title`]).
    pub title_mode: AtomicU32,
    /// host → render: seqlock del texto del título (impar = escribiendo) y su longitud.
    pub title_seq: AtomicU64,
    pub title_len: AtomicU32,
    /// render → host: contador de peticiones; la última, en `req` / `req_x` / `req_y`
    /// (si llegan dos antes de que el host mire, gana la última).
    pub req_seq: AtomicU32,
    pub req: AtomicU32,
    pub req_x: AtomicI32,
    pub req_y: AtomicI32,
    // ---- versión 4: ajustes de dinámica y tempo (host → render; f32 en bits, `f32::to_bits`)
    /// Caída de las barras y de las marcas de pico (fracción de altura por segundo).
    pub bar_fall: AtomicU32,
    pub peak_fall: AtomicU32,
    /// Persistencia de las estelas (0–1) y desenfoque de movimiento (0–0,9).
    pub fade: AtomicU32,
    pub blur: AtomicU32,
    /// Velocidad de las animaciones (1 = normal).
    pub speed: AtomicU32,
    /// Tempo de lo que suena (BPM; 0 = desconocido).
    pub bpm: AtomicU32,
    // ---- versión 5: letra sincronizada (host → render), como el título: seqlock + longitud.
    /// Texto: línea que se canta y, tras `\n`, la siguiente; vacío = sin letra.
    pub lyric_seq: AtomicU64,
    pub lyric_len: AtomicU32,
    /// host → render: ≠ 0 = la ventana acoplada no se ve (Kinamp minimizado o en la bandeja):
    /// fuera de la pantalla completa, el render no dibuja (solo mantiene el latido).
    pub hidden: AtomicU32,
}

/// Cabecera de una ranura de fotograma.
#[repr(C)]
struct FrameHdr {
    seq: AtomicU64,
    w: AtomicU32,
    h: AtomicU32,
    number: AtomicU64,
}

/// Cabecera de una ranura de audio (le siguen `WAVE_N` + `SPEC_N` f32).
#[repr(C)]
struct AudioHdr {
    seq: AtomicU64,
    rate: AtomicU32,
    playing: AtomicU32,
}
const AUDIO_DATA: usize = 16;
const ERR_OFF: usize = 1024;
const TITLE_OFF: usize = 2048;
const LYRIC_OFF: usize = 3072;

const _: () = assert!(std::mem::size_of::<Header>() <= ERR_OFF);
const _: () = assert!(ERR_OFF + ERR_LEN <= TITLE_OFF);
const _: () = assert!(TITLE_OFF + TITLE_LEN <= LYRIC_OFF);
const _: () = assert!(LYRIC_OFF + LYRIC_LEN <= PAGE);
const _: () = assert!(AUDIO_DATA + (WAVE_N + SPEC_N) * 4 <= AUDIO_SLOT);

/// Bloque de audio leído por el render.
#[derive(Clone)]
pub struct Audio {
    pub seq: u64,
    pub rate: u32,
    pub playing: bool,
    pub wave: [f32; WAVE_N],
    pub spec: [f32; SPEC_N],
}

impl Default for Audio {
    fn default() -> Self {
        Audio { seq: 0, rate: 0, playing: false, wave: [0.0; WAVE_N], spec: [-120.0; SPEC_N] }
    }
}

/// Vista tipada sobre la región (de cualquiera de los dos lados).
///
/// SAFETY: `base` apunta a `SIZE` bytes mapeados, alineados a página, que viven lo que `Region`.
pub struct Region {
    base: *mut u8,
}

unsafe impl Send for Region {}

impl Region {
    /// # Safety
    /// `base` debe apuntar a una región de al menos [`SIZE`] bytes, alineada a 8, válida
    /// mientras viva el `Region`.
    pub unsafe fn new(base: *mut u8) -> Region {
        Region { base }
    }

    pub fn hdr(&self) -> &Header {
        unsafe { &*(self.base as *const Header) }
    }

    /// Inicializa la cabecera (host, región recién creada y a cero).
    pub fn init(&self) {
        let h = self.hdr();
        h.size.store(SIZE as u64, Ordering::Relaxed);
        h.version.store(VERSION, Ordering::Relaxed);
        h.latest.store(u32::MAX, Ordering::Relaxed);
        h.fps.store(30, Ordering::Relaxed);
        h.title_mode.store(title::ON_CHANGE, Ordering::Relaxed);
        for (a, v) in [(&h.bar_fall, 1.2f32), (&h.peak_fall, 0.5), (&h.fade, 0.6), (&h.blur, 0.0), (&h.speed, 1.0), (&h.bpm, 0.0)] {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
        h.magic.store(MAGIC, Ordering::Release);
    }

    /// Comprueba magia, versión y tamaño (render, al abrir).
    pub fn check(&self) -> Result<(), String> {
        let h = self.hdr();
        let (m, v, s) = (h.magic.load(Ordering::Acquire), h.version.load(Ordering::Relaxed), h.size.load(Ordering::Relaxed));
        if m != MAGIC {
            return Err(format!("memoria compartida sin la marca KAVS ({m:#x})"));
        }
        if v != VERSION || s != SIZE as u64 {
            return Err(format!("versión de protocolo {v} ({s} B) ≠ {VERSION} ({SIZE} B): plugin y render de compilaciones distintas"));
        }
        Ok(())
    }

    // ------------------------------------------------------------ error

    /// Publica un mensaje de error (render) y el estado `ERROR`.
    pub fn set_error(&self, msg: &str) {
        let b = msg.as_bytes();
        let mut n = b.len().min(ERR_LEN);
        while !msg.is_char_boundary(n) {
            n -= 1;
        }
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), self.base.add(ERR_OFF), n) };
        self.hdr().err_len.store(n as u32, Ordering::Release);
        self.hdr().state.store(state::ERROR, Ordering::Release);
    }

    pub fn error(&self) -> Option<String> {
        let n = self.hdr().err_len.load(Ordering::Acquire) as usize;
        if n == 0 {
            return None;
        }
        let mut v = vec![0u8; n.min(ERR_LEN)];
        unsafe { std::ptr::copy_nonoverlapping(self.base.add(ERR_OFF), v.as_mut_ptr(), v.len()) };
        Some(String::from_utf8_lossy(&v).into_owned())
    }

    // ------------------------------------------------------------ título y peticiones

    /// Host: publica el título de lo que suena (recortado a [`TITLE_LEN`] bytes).
    pub fn write_title(&self, s: &str) {
        let h = self.hdr();
        self.write_text(&h.title_seq, &h.title_len, TITLE_OFF, TITLE_LEN, s);
    }

    /// Render: el título si su secuencia ≠ `since` (y la nueva secuencia).
    pub fn read_title(&self, since: u64) -> Option<(u64, String)> {
        let h = self.hdr();
        self.read_text(&h.title_seq, &h.title_len, TITLE_OFF, TITLE_LEN, since)
    }

    /// Host: publica la letra (línea actual y, tras `\n`, la siguiente; vacío = ninguna).
    pub fn write_lyric(&self, s: &str) {
        let h = self.hdr();
        self.write_text(&h.lyric_seq, &h.lyric_len, LYRIC_OFF, LYRIC_LEN, s);
    }

    /// Render: la letra si su secuencia ≠ `since` (y la nueva secuencia).
    pub fn read_lyric(&self, since: u64) -> Option<(u64, String)> {
        let h = self.hdr();
        self.read_text(&h.lyric_seq, &h.lyric_len, LYRIC_OFF, LYRIC_LEN, since)
    }

    fn write_text(&self, seq: &AtomicU64, len: &AtomicU32, off: usize, max: usize, s: &str) {
        let mut n = s.len().min(max);
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        seq_begin(seq);
        unsafe {
            let dst = self.base.add(off);
            for (i, b) in s.as_bytes()[..n].iter().enumerate() {
                dst.add(i).write_volatile(*b);
            }
        }
        len.store(n as u32, Ordering::Relaxed);
        seq_end(seq);
    }

    fn read_text(&self, seq: &AtomicU64, len: &AtomicU32, off: usize, max: usize, since: u64) -> Option<(u64, String)> {
        let s1 = seq_read_begin(seq)?;
        if s1 == since {
            return None;
        }
        let n = (len.load(Ordering::Relaxed) as usize).min(max);
        let mut v = vec![0u8; n];
        unsafe {
            let src = self.base.add(off);
            for (i, b) in v.iter_mut().enumerate() {
                *b = src.add(i).read_volatile();
            }
        }
        seq_read_end(seq, s1).then(|| (s1, String::from_utf8_lossy(&v).into_owned()))
    }

    /// Render: publica una petición para el host ([`req`]).
    pub fn request(&self, code: u32, x: i32, y: i32) {
        let h = self.hdr();
        h.req.store(code, Ordering::Relaxed);
        h.req_x.store(x, Ordering::Relaxed);
        h.req_y.store(y, Ordering::Relaxed);
        h.req_seq.fetch_add(1, Ordering::Release);
    }

    /// Host: la última petición si `req_seq` ≠ `*seen` (y lo actualiza).
    pub fn take_request(&self, seen: &mut u32) -> Option<(u32, i32, i32)> {
        let h = self.hdr();
        let s = h.req_seq.load(Ordering::Acquire);
        if s == *seen {
            return None;
        }
        *seen = s;
        Some((h.req.load(Ordering::Relaxed), h.req_x.load(Ordering::Relaxed), h.req_y.load(Ordering::Relaxed)))
    }

    // ------------------------------------------------------------ audio

    fn audio_slot(&self, i: usize) -> (&AudioHdr, *mut f32) {
        let p = unsafe { self.base.add(OFF_AUDIO + (i % AUDIO_SLOTS) * AUDIO_SLOT) };
        unsafe { (&*(p as *const AudioHdr), p.add(AUDIO_DATA) as *mut f32) }
    }

    /// Host: publica un bloque. `wave`/`spec` más cortos se rellenan (0 / −120 dBFS).
    pub fn write_audio(&self, rate: u32, playing: bool, wave: &[f32], spec: &[f32]) {
        let head = self.hdr().audio_head.load(Ordering::Relaxed) + 1;
        let (h, data) = self.audio_slot(head as usize);
        seq_begin(&h.seq);
        h.rate.store(rate, Ordering::Relaxed);
        h.playing.store(playing as u32, Ordering::Relaxed);
        unsafe {
            for i in 0..WAVE_N {
                data.add(i).write_volatile(wave.get(i).copied().unwrap_or(0.0));
            }
            for i in 0..SPEC_N {
                data.add(WAVE_N + i).write_volatile(spec.get(i).copied().unwrap_or(-120.0));
            }
        }
        seq_end(&h.seq);
        self.hdr().audio_head.store(head, Ordering::Release);
    }

    /// Render: copia el bloque más nuevo si es distinto de `out.seq`. `false` si no hay
    /// nada nuevo o el host lo estaba reescribiendo (se conserva el anterior).
    pub fn read_audio(&self, out: &mut Audio) -> bool {
        let head = self.hdr().audio_head.load(Ordering::Acquire);
        if head == 0 || head == out.seq {
            return false;
        }
        let (h, data) = self.audio_slot(head as usize);
        let Some(s1) = seq_read_begin(&h.seq) else { return false };
        let rate = h.rate.load(Ordering::Relaxed);
        let playing = h.playing.load(Ordering::Relaxed) != 0;
        let mut wave = [0f32; WAVE_N];
        let mut spec = [0f32; SPEC_N];
        unsafe {
            for (i, w) in wave.iter_mut().enumerate() {
                *w = data.add(i).read_volatile();
            }
            for (i, s) in spec.iter_mut().enumerate() {
                *s = data.add(WAVE_N + i).read_volatile();
            }
        }
        if !seq_read_end(&h.seq, s1) {
            return false;
        }
        *out = Audio { seq: head, rate, playing, wave, spec };
        true
    }

    // ------------------------------------------------------------ fotogramas

    fn frame_slot(&self, i: u32) -> (&FrameHdr, *mut u32) {
        let p = unsafe { self.base.add(OFF_FRAMES + (i as usize & 1) * FRAME_SLOT) };
        unsafe { (&*(p as *const FrameHdr), p.add(FRAME_HDR) as *mut u32) }
    }

    /// Render: escribe un fotograma `w`×`h` (≤ MAX) con `fill(destino)` en la ranura libre y lo
    /// publica. `fill` recibe `w·h` píxeles 0xAARRGGBB.
    pub fn write_frame(&self, w: u32, h: u32, number: u64, fill: impl FnOnce(&mut [u32])) {
        let (w, h) = (w.min(MAX_W), h.min(MAX_H));
        let latest = self.hdr().latest.load(Ordering::Relaxed);
        let slot = if latest == 0 { 1 } else { 0 };
        let (fh, px) = self.frame_slot(slot);
        seq_begin(&fh.seq);
        fh.w.store(w, Ordering::Relaxed);
        fh.h.store(h, Ordering::Relaxed);
        fh.number.store(number, Ordering::Relaxed);
        // SAFETY: la ranura tiene MAX_W·MAX_H píxeles; el lector solo la copia (seqlock).
        fill(unsafe { std::slice::from_raw_parts_mut(px, (w * h) as usize) });
        seq_end(&fh.seq);
        self.hdr().latest.store(slot, Ordering::Release);
    }

    /// Host: copia el último fotograma si su número es > `since`.
    pub fn read_frame(&self, since: u64, out: &mut Vec<u32>) -> Option<(u32, u32, u64)> {
        let latest = self.hdr().latest.load(Ordering::Acquire);
        if latest > 1 {
            return None;
        }
        let (fh, px) = self.frame_slot(latest);
        let s1 = seq_read_begin(&fh.seq)?;
        let (w, h, n) = (fh.w.load(Ordering::Relaxed), fh.h.load(Ordering::Relaxed), fh.number.load(Ordering::Relaxed));
        if n <= since || w > MAX_W || h > MAX_H {
            return None;
        }
        let len = (w * h) as usize;
        out.resize(len, 0);
        unsafe { std::ptr::copy_nonoverlapping(px as *const u32, out.as_mut_ptr(), len) };
        seq_read_end(&fh.seq, s1).then_some((w, h, n))
    }
}

// ------------------------------------------------------------ seqlock

fn seq_begin(seq: &AtomicU64) {
    let s = seq.load(Ordering::Relaxed);
    seq.store(s | 1, Ordering::Relaxed);
    fence(Ordering::Release);
}

fn seq_end(seq: &AtomicU64) {
    let s = seq.load(Ordering::Relaxed);
    seq.store((s | 1) + 1, Ordering::Release);
}

fn seq_read_begin(seq: &AtomicU64) -> Option<u64> {
    let s = seq.load(Ordering::Acquire);
    (s & 1 == 0).then_some(s)
}

fn seq_read_end(seq: &AtomicU64, s1: u64) -> bool {
    fence(Ordering::Acquire);
    seq.load(Ordering::Relaxed) == s1
}

// ------------------------------------------------------------ latido

/// Vigilancia del latido del render desde el host.
#[derive(Debug, Clone)]
pub struct Watchdog {
    last: u64,
    since: Instant,
    seen: bool,
}

impl Watchdog {
    pub fn new(now: Instant) -> Watchdog {
        Watchdog { last: 0, since: now, seen: false }
    }

    /// Registra el valor actual del latido; `true` = vivo. Antes del primer cambio el margen
    /// es [`START_TIMEOUT`]; después, [`HANG_TIMEOUT`] sin cambios = colgado.
    pub fn alive(&mut self, hb: u64, now: Instant) -> bool {
        if hb != self.last {
            self.last = hb;
            self.since = now;
            self.seen = true;
            return true;
        }
        let limit = if self.seen { HANG_TIMEOUT } else { START_TIMEOUT };
        now.saturating_duration_since(self.since) < limit
    }
}

// ------------------------------------------------------------ mapeo del SO

/// Región con nombre mapeada en este proceso.
pub struct Mapping {
    ptr: *mut u8,
    name: String,
    owner: bool,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

unsafe impl Send for Mapping {}

impl Mapping {
    pub fn region(&self) -> Region {
        unsafe { Region::new(self.ptr) }
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Nombre único por proceso y sesión.
///
/// macOS limita los nombres de `shm_open` a 31 caracteres (`PSHMNAMLEN`). Este cabe: 12 de
/// «/kinamp-avs-», el pid (5 cifras como mucho en macOS: el máximo es 99998), un guion y el
/// contador de sesiones (hasta 10 cifras) suman 28.
pub fn unique_name(pid: u32, n: u32) -> String {
    if cfg!(windows) { format!("Local\\kinamp-avs-{pid}-{n}") } else { format!("/kinamp-avs-{pid}-{n}") }
}

#[cfg(windows)]
mod os {
    use super::{Mapping, SIZE};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    impl Mapping {
        /// Crea la región (host). Windows la pone a cero.
        pub fn create(name: &str) -> std::io::Result<Mapping> {
            let w = wide(name);
            unsafe {
                let h = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, (SIZE as u64 >> 32) as u32, SIZE as u32, w.as_ptr());
                if h == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if std::io::Error::last_os_error().raw_os_error() == Some(183) {
                    // ERROR_ALREADY_EXISTS: otro proceso usa el nombre.
                    CloseHandle(h);
                    return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
                }
                Self::map(h, name, true)
            }
        }

        /// Abre una región existente (render).
        pub fn open(name: &str) -> std::io::Result<Mapping> {
            let w = wide(name);
            unsafe {
                let h = OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, w.as_ptr());
                if h == 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Self::map(h, name, false)
            }
        }

        unsafe fn map(h: isize, name: &str, owner: bool) -> std::io::Result<Mapping> {
            let v = unsafe { MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, SIZE) };
            if v.Value.is_null() {
                let e = std::io::Error::last_os_error();
                unsafe { CloseHandle(h) };
                return Err(e);
            }
            Ok(Mapping { ptr: v.Value as *mut u8, name: name.into(), owner, handle: h })
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            let _ = self.owner;
            unsafe {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.ptr as _ });
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(unix)]
mod os {
    use super::{Mapping, SIZE};
    use std::ffi::CString;

    impl Mapping {
        /// Crea la región (host). `ftruncate` la deja a cero.
        pub fn create(name: &str) -> std::io::Result<Mapping> {
            Self::map(name, true)
        }

        /// Abre una región existente (render) y retira el nombre: si el host muere, el SO
        /// libera la memoria al cerrarse el último mapeo.
        pub fn open(name: &str) -> std::io::Result<Mapping> {
            Self::map(name, false)
        }

        fn map(name: &str, owner: bool) -> std::io::Result<Mapping> {
            let c = CString::new(name).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
            unsafe {
                let flags = if owner { libc::O_CREAT | libc::O_EXCL | libc::O_RDWR } else { libc::O_RDWR };
                let fd = libc::shm_open(c.as_ptr(), flags, 0o600);
                if fd < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if owner && libc::ftruncate(fd, SIZE as libc::off_t) != 0 {
                    let e = std::io::Error::last_os_error();
                    libc::close(fd);
                    libc::shm_unlink(c.as_ptr());
                    return Err(e);
                }
                let p = libc::mmap(std::ptr::null_mut(), SIZE, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
                libc::close(fd);
                if p == libc::MAP_FAILED {
                    let e = std::io::Error::last_os_error();
                    if owner {
                        libc::shm_unlink(c.as_ptr());
                    }
                    return Err(e);
                }
                if !owner {
                    libc::shm_unlink(c.as_ptr());
                }
                Ok(Mapping { ptr: p as *mut u8, name: name.into(), owner })
            }
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                libc::munmap(self.ptr as *mut libc::c_void, SIZE);
                if self.owner
                    && let Ok(c) = CString::new(self.name.as_str())
                {
                    libc::shm_unlink(c.as_ptr());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Región en memoria del proceso (alineada a 8) para probar el protocolo sin el SO.
    fn local() -> (Vec<u64>, Region) {
        let mut v = vec![0u64; SIZE / 8 + 1];
        let r = unsafe { Region::new(v.as_mut_ptr() as *mut u8) };
        r.init();
        (v, r)
    }

    #[test]
    fn header_check() {
        let (_v, r) = local();
        assert!(r.check().is_ok());
        r.hdr().version.store(VERSION + 1, Ordering::Relaxed);
        assert!(r.check().unwrap_err().contains("versión"));
    }

    #[test]
    fn frames_double_buffer() {
        let (_v, r) = local();
        let mut out = Vec::new();
        assert_eq!(r.read_frame(0, &mut out), None, "sin fotogramas");
        r.write_frame(4, 2, 1, |px| px.iter_mut().enumerate().for_each(|(i, p)| *p = i as u32));
        assert_eq!(r.read_frame(0, &mut out), Some((4, 2, 1)));
        assert_eq!(out, (0..8).collect::<Vec<u32>>());
        assert_eq!(r.hdr().latest.load(Ordering::Relaxed), 0);
        // Ya visto: nada nuevo.
        assert_eq!(r.read_frame(1, &mut out), None);
        r.write_frame(2, 1, 2, |px| px.fill(7));
        assert_eq!(r.hdr().latest.load(Ordering::Relaxed), 1, "alterna de ranura");
        assert_eq!(r.read_frame(1, &mut out), Some((2, 1, 2)));
        assert_eq!(out, vec![7, 7]);
        // Recorte al máximo.
        r.write_frame(MAX_W + 10, 1, 3, |px| assert_eq!(px.len(), MAX_W as usize));
    }

    #[test]
    fn frame_torn_read_rejected() {
        let (_v, r) = local();
        r.write_frame(2, 2, 1, |px| px.fill(1));
        // Escritura a medias en la ranura publicada (seq impar): el lector la descarta.
        let (fh, _) = r.frame_slot(0);
        seq_begin(&fh.seq);
        let mut out = Vec::new();
        assert_eq!(r.read_frame(0, &mut out), None);
        seq_end(&fh.seq);
        assert_eq!(r.read_frame(0, &mut out), Some((2, 2, 1)));
        // Cambio de secuencia durante la copia: simulado leyendo, avanzando y validando.
        let s1 = seq_read_begin(&fh.seq).unwrap();
        seq_begin(&fh.seq);
        seq_end(&fh.seq);
        assert!(!seq_read_end(&fh.seq, s1));
    }

    #[test]
    fn audio_ring() {
        let (_v, r) = local();
        let mut a = Audio::default();
        assert!(!r.read_audio(&mut a), "vacío");
        let wave: Vec<f32> = (0..WAVE_N).map(|i| i as f32 / WAVE_N as f32).collect();
        r.write_audio(48000, true, &wave, &[-6.0; 4]);
        assert!(r.read_audio(&mut a));
        assert_eq!((a.seq, a.rate, a.playing), (1, 48000, true));
        assert_eq!(a.wave[575], 575.0 / 576.0);
        assert_eq!(&a.spec[..5], &[-6.0, -6.0, -6.0, -6.0, -120.0], "relleno a −120 dBFS");
        assert!(!r.read_audio(&mut a), "mismo bloque");
        // 20 bloques: el anillo da vueltas; se lee siempre el último.
        for i in 0..20 {
            r.write_audio(44100, i % 2 == 0, &[i as f32], &[]);
        }
        assert!(r.read_audio(&mut a));
        assert_eq!((a.seq, a.wave[0], a.playing), (21, 19.0, false));
    }

    #[test]
    fn error_message_utf8_cut() {
        let (_v, r) = local();
        assert_eq!(r.error(), None);
        let long = "ñ".repeat(ERR_LEN); // 2 bytes por carácter: corte en frontera
        r.set_error(&long);
        let e = r.error().unwrap();
        assert_eq!(e.len(), ERR_LEN);
        assert!(e.chars().all(|c| c == 'ñ'));
        assert_eq!(r.hdr().state.load(Ordering::Relaxed), state::ERROR);
    }

    #[test]
    fn title_and_requests() {
        let (_v, r) = local();
        assert_eq!(r.read_title(0), None, "sin título");
        r.write_title("Artista – Canción");
        let (s, t) = r.read_title(0).unwrap();
        assert_eq!(t, "Artista – Canción");
        assert_eq!(r.read_title(s), None, "ya visto");
        r.write_title(&"é".repeat(TITLE_LEN)); // corte en frontera UTF-8
        let (_, t) = r.read_title(s).unwrap();
        assert!(t.len() <= TITLE_LEN && t.chars().all(|c| c == 'é'));
        let mut seen = 0;
        assert_eq!(r.take_request(&mut seen), None);
        r.request(req::MENU, 10, -20);
        assert_eq!(r.take_request(&mut seen), Some((req::MENU, 10, -20)));
        assert_eq!(r.take_request(&mut seen), None);
    }

    #[test]
    fn watchdog_timeouts() {
        let t0 = Instant::now();
        let mut w = Watchdog::new(t0);
        // Arranque: sin latido, vivo hasta START_TIMEOUT.
        assert!(w.alive(0, t0 + START_TIMEOUT - Duration::from_millis(1)));
        assert!(!w.alive(0, t0 + START_TIMEOUT));
        // Primer latido: a partir de ahí, HANG_TIMEOUT.
        let t1 = t0 + Duration::from_secs(1);
        let mut w = Watchdog::new(t0);
        assert!(w.alive(1, t1));
        assert!(w.alive(1, t1 + HANG_TIMEOUT - Duration::from_millis(1)));
        assert!(!w.alive(1, t1 + HANG_TIMEOUT));
        // Vuelve a latir: vivo otra vez.
        assert!(w.alive(2, t1 + HANG_TIMEOUT + Duration::from_millis(5)));
    }

    #[test]
    fn os_mapping_roundtrip() {
        let name = unique_name(std::process::id(), 9999);
        let host = Mapping::create(&name).expect("crear");
        host.region().init();
        let other = Mapping::open(&name).expect("abrir");
        assert!(other.region().check().is_ok());
        other.region().write_frame(3, 1, 5, |px| px.fill(0xFF00FF00));
        let mut out = Vec::new();
        assert_eq!(host.region().read_frame(0, &mut out), Some((3, 1, 5)));
        assert_eq!(out, vec![0xFF00FF00; 3]);
        drop(other);
        drop(host);
        // Nombre liberado: se puede volver a crear.
        assert!(Mapping::create(&name).is_ok());
    }
}
