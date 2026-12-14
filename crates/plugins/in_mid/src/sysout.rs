//! Motor "Salida MIDI del sistema": los eventos van a un puerto MIDI del SO (Windows:
//! winmm, p. ej. "Microsoft GS Wavetable Synth" o un sinte/interfaz externo; Linux:
//! secuenciador ALSA, p. ej. FluidSynth/TiMidity o un puerto hardware).
//!
//! El decoder entrega silencio al motor (mantiene duración, posición, seek y la cadena
//! de salida) y un hilo secuenciador envía los eventos según el reloj de pared, anclado a
//! la posición *oída* que el motor publica con [`Decoder::heard`]. Así el MIDI sale
//! alineado con lo que suena, no con lo que se decodifica (que va por delante el
//! tamaño del buffer de salida).
//!
//! - Re-anclaje: solo si el error entre reloj de pared y posición oída supera
//!   [`RESYNC_SECS`] (la posición oída avanza a saltos de bloque del dispositivo).
//! - Saltos (seek, o avance > 0,1 s): all-notes-off + *chase* de programa/CC/pitch bend.
//! - Pausa/stop/fin: all-notes-off. El puerto se abre en el primer `heard(_, true)`: los
//!   análisis en segundo plano (BPM, R128) abren el decoder pero nunca lo oyen.

use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kinamp_core::{Decoder, Result, StreamSpec, TrackInfo};

/// Umbral de re-anclaje del reloj (s).
pub const RESYNC_SECS: f64 = 0.03;
/// Avance que se trata como salto (seek o hilo parado): all-notes-off + chase en vez de
/// soltar en ráfaga las notas intermedias. El avance normal entre vueltas es ≤ 20 ms.
const JUMP_SECS: f64 = 0.1;
const CHUNK: usize = 1024;

/// Nombre que la UI muestra para "dispositivo por defecto".
pub const DEFAULT_DEVICE: &str = "(por defecto del sistema)";

// ---------------------------------------------------------------- puertos

/// Puertos de salida MIDI disponibles (nombres tal como los da el SO).
pub fn devices() -> Vec<String> {
    imp::devices()
}

trait Port {
    fn send(&mut self, st: u8, d1: u8, d2: u8);
    fn flush(&mut self) {}
}

/// Silencia todo y deja los controladores en su estado inicial (GM: CC121 no toca
/// volumen CC7 ni pan CC10, por eso se reponen a 100 y 64).
fn reset_all<P: Port + ?Sized>(p: &mut P) {
    for ch in 0..16u8 {
        p.send(0xB0 | ch, 120, 0); // all sound off
        p.send(0xB0 | ch, 123, 0); // all notes off
        p.send(0xB0 | ch, 121, 0); // reset all controllers
        p.send(0xB0 | ch, 7, 100);
        p.send(0xB0 | ch, 10, 64);
        p.send(0xB0 | ch, 0, 0);
        p.send(0xB0 | ch, 32, 0);
        p.send(0xC0 | ch, 0, 0);
        p.send(0xE0 | ch, 0, 64);
    }
    p.flush();
}

fn notes_off<P: Port + ?Sized>(p: &mut P) {
    for ch in 0..16u8 {
        p.send(0xB0 | ch, 64, 0); // sustain off
        p.send(0xB0 | ch, 120, 0);
        p.send(0xB0 | ch, 123, 0);
    }
    p.flush();
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Media::Audio::*;

    const MIDI_MAPPER: u32 = u32::MAX;

    pub fn devices() -> Vec<String> {
        let n = unsafe { midiOutGetNumDevs() };
        (0..n)
            .filter_map(|i| {
                let mut caps: MIDIOUTCAPSW = unsafe { std::mem::zeroed() };
                let r = unsafe { midiOutGetDevCapsW(i as usize, &mut caps, std::mem::size_of::<MIDIOUTCAPSW>() as u32) };
                (r == 0).then(|| {
                    let name = caps.szPname; // copia: el struct es packed
                    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                    String::from_utf16_lossy(&name[..len])
                })
            })
            .collect()
    }

    pub struct WinPort(HMIDIOUT);

    // SAFETY: el handle de winmm es utilizable desde cualquier hilo; solo lo usa el hilo
    // secuenciador.
    unsafe impl Send for WinPort {}

    pub fn open(name: &str) -> Result<WinPort, String> {
        let id = if name.is_empty() || name == super::DEFAULT_DEVICE {
            MIDI_MAPPER
        } else {
            devices().iter().position(|d| d == name).map(|i| i as u32).ok_or_else(|| format!("puerto MIDI «{name}» no encontrado"))?
        };
        let mut h: HMIDIOUT = 0;
        let r = unsafe { midiOutOpen(&mut h, id, 0, 0, CALLBACK_NULL) };
        if r != 0 {
            return Err(format!("midiOutOpen({name}) = MMSYSERR {r}"));
        }
        Ok(WinPort(h))
    }

    impl super::Port for WinPort {
        fn send(&mut self, st: u8, d1: u8, d2: u8) {
            let msg = u32::from(st) | (u32::from(d1) << 8) | (u32::from(d2) << 16);
            unsafe { midiOutShortMsg(self.0, msg) };
        }
    }

    impl Drop for WinPort {
        fn drop(&mut self) {
            unsafe {
                midiOutReset(self.0);
                midiOutClose(self.0);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use alsa::seq::{ClientIter, MidiEvent, PortCap, PortIter, PortSubscribe, PortType, Seq};
    use std::ffi::CString;

    /// Puertos con escritura suscribible, excepto los del propio cliente y "System".
    fn ports(seq: &Seq) -> Vec<(String, alsa::seq::Addr)> {
        let want = PortCap::WRITE | PortCap::SUBS_WRITE;
        let me = seq.client_id().unwrap_or(-1);
        let mut v = Vec::new();
        for c in ClientIter::new(seq) {
            if c.get_client() == me || c.get_client() == 0 {
                continue;
            }
            for p in PortIter::new(seq, c.get_client()) {
                if p.get_capability().contains(want) {
                    let name = format!("{}:{} {}", c.get_client(), p.get_port(), p.get_name().unwrap_or(""));
                    v.push((name, p.addr()));
                }
            }
        }
        v
    }

    pub fn devices() -> Vec<String> {
        Seq::open(None, Some(alsa::Direction::Playback), false).map(|s| ports(&s).into_iter().map(|p| p.0).collect()).unwrap_or_default()
    }

    pub struct AlsaPort {
        seq: Seq,
        port: i32,
        enc: MidiEvent,
    }

    pub fn open(name: &str) -> Result<AlsaPort, String> {
        let e = |x: alsa::Error| format!("ALSA seq: {x}");
        let seq = Seq::open(None, Some(alsa::Direction::Playback), false).map_err(e)?;
        seq.set_client_name(&CString::new("Kinamp").unwrap()).map_err(e)?;
        let port = seq
            .create_simple_port(&CString::new("MIDI out").unwrap(), PortCap::READ | PortCap::SUBS_READ, PortType::MIDI_GENERIC | PortType::APPLICATION)
            .map_err(e)?;
        let all = ports(&seq);
        let dest = if name.is_empty() || name == super::DEFAULT_DEVICE {
            // Por defecto: el primer sintetizador (FluidSynth/TiMidity) o, si no hay, el primer puerto.
            all.iter().find(|p| p.0.contains("FLUID") || p.0.contains("TiMidity")).or(all.first())
        } else {
            all.iter().find(|p| p.0 == name)
        }
        .ok_or_else(|| format!("puerto MIDI «{name}» no encontrado"))?
        .1;
        let sub = PortSubscribe::empty().map_err(e)?;
        sub.set_sender(alsa::seq::Addr { client: seq.client_id().map_err(e)?, port });
        sub.set_dest(dest);
        seq.subscribe_port(&sub).map_err(e)?;
        let enc = MidiEvent::new(16).map_err(e)?;
        Ok(AlsaPort { seq, port, enc })
    }

    impl super::Port for AlsaPort {
        fn send(&mut self, st: u8, d1: u8, d2: u8) {
            let n = if matches!(st & 0xF0, 0xC0 | 0xD0) { 2 } else { 3 };
            let buf = [st, d1, d2];
            self.enc.reset_encode();
            if let Ok((_, Some(mut ev))) = self.enc.encode(&buf[..n]) {
                ev.set_source(self.port);
                ev.set_subs();
                ev.set_direct();
                let _ = self.seq.event_output_direct(&mut ev);
            }
        }
        fn flush(&mut self) {
            let _ = self.seq.drain_output();
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub fn devices() -> Vec<String> {
        Vec::new()
    }
    pub struct NoPort;
    pub fn open(_: &str) -> Result<NoPort, String> {
        Err("salida MIDI del sistema no disponible en esta plataforma".into())
    }
    impl super::Port for NoPort {
        fn send(&mut self, _: u8, _: u8, _: u8) {}
    }
}

// ---------------------------------------------------------------- secuenciador

#[derive(Default)]
struct Shared {
    /// (instante de pared, segundos de la pista oídos en ese instante).
    anchor: Option<(Instant, f64)>,
    quit: bool,
    /// Último error de apertura (diagnóstico).
    error: Option<String>,
}

type Sync2 = Arc<(Mutex<Shared>, Condvar)>;

/// Evento de canal: (segundos, status, d1, d2).
type Ev = (f64, u8, u8, u8);

fn sequencer(events: Arc<Vec<Ev>>, device: String, sh: Sync2) {
    match imp::open(&device) {
        Ok(p) => run(events, p, sh),
        Err(e) => {
            eprintln!("in_mid: {e}");
            sh.0.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e);
        }
    }
}

/// Resolución del temporizador del SO a 1 ms mientras vive (Windows: por defecto 15,6 ms;
/// medido sin ella: error medio +8,6 ms, máx. 14,4 ms en el test de timing).
struct TimerRes;
impl TimerRes {
    fn new() -> TimerRes {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Media::timeBeginPeriod(1);
        }
        TimerRes
    }
}
impl Drop for TimerRes {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Media::timeEndPeriod(1);
        }
    }
}

fn run<P: Port>(events: Arc<Vec<Ev>>, mut port: P, sh: Sync2) {
    let _res = TimerRes::new();
    reset_all(&mut port);
    let mut idx = 0usize;
    let mut last_t = f64::NEG_INFINITY;
    let mut sounding = false;
    let (m, cv) = &*sh;
    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if g.quit {
            break;
        }
        let Some((inst, s0)) = g.anchor else {
            if sounding {
                notes_off(&mut port);
                sounding = false;
            }
            g = cv.wait_timeout(g, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
            continue;
        };
        let t = s0 + inst.elapsed().as_secs_f64();
        if t < last_t - RESYNC_SECS || t > last_t + JUMP_SECS {
            // Salto: silencio y chase del estado de canal hasta t (sin notas).
            reset_all(&mut port);
            idx = events.partition_point(|e| e.0 < t);
            for &(_, st, d1, d2) in &events[..idx] {
                if !matches!(st & 0xF0, 0x80 | 0x90 | 0xA0) {
                    port.send(st, d1, d2);
                }
            }
        }
        while let Some(&(et, st, d1, d2)) = events.get(idx) {
            if et > t {
                break;
            }
            port.send(st, d1, d2);
            idx += 1;
            sounding = true;
        }
        port.flush();
        last_t = t;
        // Dormir hasta el siguiente evento (máx. 20 ms para atender re-anclajes y pausa).
        let wait = events.get(idx).map_or(0.02, |e| (e.0 - t).clamp(0.0005, 0.02));
        g = cv.wait_timeout(g, Duration::from_secs_f64(wait)).unwrap_or_else(|e| e.into_inner()).0;
    }
    drop(g);
    notes_off(&mut port);
}

// ---------------------------------------------------------------- decoder

pub struct SysOutDecoder {
    info: TrackInfo,
    sr: u32,
    pos: u64,
    total: u64,
    events: Arc<Vec<Ev>>,
    device: String,
    sh: Sync2,
    thread: Option<JoinHandle<()>>,
}

impl SysOutDecoder {
    pub fn new(events: Vec<Ev>, duration: f64, sr: u32, info: TrackInfo, device: String) -> Self {
        Self {
            info,
            sr,
            pos: 0,
            total: (duration * f64::from(sr)).round() as u64,
            events: Arc::new(events),
            device,
            sh: Arc::new((Mutex::new(Shared::default()), Condvar::new())),
            thread: None,
        }
    }

    /// Último error del puerto (p. ej. dispositivo ocupado).
    pub fn error(&self) -> Option<String> {
        self.sh.0.lock().unwrap_or_else(|e| e.into_inner()).error.clone()
    }
}

impl Decoder for SysOutDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        StreamSpec { sample_rate: self.sr, channels: 2 }
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        // Puerto que no abre (ocupado, desconectado): error visible en la UI.
        if let Some(e) = self.error() {
            return Err(kinamp_core::err!("MIDI: {e}"));
        }
        let n = (CHUNK as u64).min(self.total - self.pos) as usize;
        out.resize(out.len() + 2 * n, 0.0);
        self.pos += n as u64;
        Ok(n)
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        self.pos = ((secs.max(0.0) * f64::from(self.sr)).round() as u64).min(self.total);
        Ok(self.pos as f64 / f64::from(self.sr))
    }
    fn heard(&mut self, secs: f64, playing: bool) {
        if playing && self.thread.is_none() {
            let (ev, dev, sh) = (self.events.clone(), self.device.clone(), self.sh.clone());
            self.thread = std::thread::Builder::new().name("kinamp-midi-out".into()).spawn(move || sequencer(ev, dev, sh)).ok();
        }
        let (m, cv) = &*self.sh;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let next = if !playing {
            None
        } else {
            match g.anchor {
                Some((i, s0)) if (s0 + now.duration_since(i).as_secs_f64() - secs).abs() <= RESYNC_SECS => g.anchor,
                _ => Some((now, secs)),
            }
        };
        if next != g.anchor {
            g.anchor = next;
            cv.notify_all();
        }
    }
}

impl Drop for SysOutDecoder {
    fn drop(&mut self) {
        {
            let mut g = self.sh.0.lock().unwrap_or_else(|e| e.into_inner());
            g.quit = true;
            self.sh.1.notify_all();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Puerto que registra (instante, mensaje).
    struct Rec(Arc<Mutex<Vec<(Instant, u8, u8, u8)>>>);
    impl Port for Rec {
        fn send(&mut self, st: u8, d1: u8, d2: u8) {
            self.0.lock().unwrap().push((Instant::now(), st, d1, d2));
        }
    }

    /// Timing contra reloj anclado, chase tras seek y silencio en pausa.
    #[test]
    fn sequencer_timing_seek_pause() {
        // Programa 5 en t=0; notas cada 50 ms de 0,1 a 1,0 s; programa 9 en 0,6 s.
        let mut ev: Vec<Ev> = vec![(0.0, 0xC0, 5, 0), (0.6, 0xC0, 9, 0)];
        for k in 2..=20 {
            ev.push((k as f64 * 0.05, 0x90, 60, 100));
        }
        ev.sort_by(|a, b| a.0.total_cmp(&b.0));
        let ev = Arc::new(ev);
        let log = Arc::new(Mutex::new(Vec::new()));
        let sh: Sync2 = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
        let t0 = Instant::now();
        sh.0.lock().unwrap().anchor = Some((t0, 0.0));
        let th = {
            let (ev, sh, rec) = (ev.clone(), sh.clone(), Rec(log.clone()));
            std::thread::spawn(move || run(ev, rec, sh))
        };
        std::thread::sleep(Duration::from_millis(420));
        // Error de cada nota-on respecto a su instante ideal.
        let errs: Vec<f64> = log
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.1 == 0x90)
            .enumerate()
            .map(|(i, m)| m.0.duration_since(t0).as_secs_f64() - (i + 2) as f64 * 0.05)
            .collect();
        let max = errs.iter().fold(0.0f64, |a, &e| a.max(e.abs()));
        let mean = errs.iter().sum::<f64>() / errs.len() as f64;
        println!("notas a tiempo: {} (esperadas 7), error medio {:.3} ms, máx {:.3} ms", errs.len(), mean * 1e3, max * 1e3);
        assert_eq!(errs.len(), 7);
        assert!(max < 0.005, "error máx {max}");

        // Seek a 0,8 s: reset + chase debe dejar programa 9 sin repetir notas pasadas.
        let n0 = log.lock().unwrap().len();
        {
            let mut g = sh.0.lock().unwrap();
            g.anchor = Some((Instant::now(), 0.8));
            sh.1.notify_all();
        }
        std::thread::sleep(Duration::from_millis(30));
        let after: Vec<_> = log.lock().unwrap()[n0..].to_vec();
        let pcs: Vec<u8> = after.iter().filter(|m| m.1 == 0xC0).map(|m| m.2).collect();
        let notes = after.iter().filter(|m| m.1 == 0x90).count();
        println!("tras seek: programas {pcs:?} (último debe ser 9), notas {notes}");
        assert_eq!(pcs.last(), Some(&9));
        assert!(notes <= 1, "solo la nota de 0,80 s");

        // Pausa: all-notes-off en < 250 ms y ninguna nota más.
        let tp = Instant::now();
        {
            let mut g = sh.0.lock().unwrap();
            g.anchor = None;
            sh.1.notify_all();
        }
        std::thread::sleep(Duration::from_millis(300));
        let l = log.lock().unwrap().clone();
        let off = l.iter().find(|m| m.0 >= tp && m.1 == 0xB0 && m.2 == 123).map(|m| m.0.duration_since(tp).as_secs_f64());
        let late = l.iter().filter(|m| m.0 >= tp && m.1 == 0x90).count();
        println!("pausa: all-notes-off a {:.2} ms, notas después {late}", off.unwrap_or(f64::NAN) * 1e3);
        assert!(off.is_some_and(|d| d < 0.25) && late == 0);

        sh.0.lock().unwrap().quit = true;
        sh.1.notify_all();
        th.join().unwrap();
    }

    /// Puertos reales del sistema: enumerar y abrir/cerrar el puerto por defecto.
    #[test]
    fn system_ports() {
        let d = devices();
        println!("puertos MIDI: {d:?}");
        match imp::open(DEFAULT_DEVICE) {
            Ok(p) => {
                drop(p);
                println!("apertura del puerto por defecto: ok");
            }
            Err(e) => println!("apertura del puerto por defecto: {e}"),
        }
    }
}
