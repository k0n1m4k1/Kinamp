use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kinamp_core::{OutputPlugin, OutputRequest, OutputSink, Result, SampleFormat, SettingDef, SettingKind, StreamSpec, err};
use kinamp_dsp::dither::Quantizer;
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ};
use windows::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, WaitForSingleObject};
use windows::core::{GUID, w};

use super::Pack;

pub struct WasapiOutput;

const DEFAULT_DEV: &str = "(por defecto del sistema)";
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SUB_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const SUB_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };
/// Frecuencias probadas si la de la fuente no está disponible (en este orden).
const RATES: [u32; 6] = [48000, 44100, 96000, 88200, 192000, 176400];
const PACKS: [Pack; 5] = [Pack::F32, Pack::I32, Pack::I24In32, Pack::I24, Pack::I16];

fn com() {
    // RPC_E_CHANGED_MODE (hilo STA de la UI): COM ya iniciado, sirve igual.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn friendly(d: &IMMDevice) -> Option<String> {
    unsafe {
        let st = d.OpenPropertyStore(STGM_READ).ok()?;
        let v = st.GetValue(&PKEY_FRIENDLY_NAME).ok()?;
        Some(v.to_string())
    }
}

fn list() -> Vec<(String, IMMDevice)> {
    com();
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = enumerator() else { return out };
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..col.GetCount().unwrap_or(0) {
            if let Ok(d) = col.Item(i)
                && let Some(n) = friendly(&d)
            {
                out.push((n, d));
            }
        }
    }
    out
}

fn find(name: Option<&str>) -> Result<IMMDevice> {
    match name.filter(|n| *n != DEFAULT_DEV) {
        Some(n) => list().into_iter().find(|(m, _)| m == n).map(|x| x.1).ok_or_else(|| err!("dispositivo no encontrado: {n}")),
        None => {
            com();
            unsafe { enumerator().and_then(|e| e.GetDefaultAudioEndpoint(eRender, eConsole)).map_err(|e| err!("sin dispositivo de salida: {e}")) }
        }
    }
}

fn wfx(rate: u32, ch: u16, p: Pack) -> WAVEFORMATEXTENSIBLE {
    let bytes = p.bytes() as u16;
    let mut f = WAVEFORMATEXTENSIBLE::default();
    f.Format.wFormatTag = WAVE_FORMAT_EXTENSIBLE;
    f.Format.nChannels = ch;
    f.Format.nSamplesPerSec = rate;
    f.Format.wBitsPerSample = bytes * 8;
    f.Format.nBlockAlign = ch * bytes;
    f.Format.nAvgBytesPerSec = rate * (ch * bytes) as u32;
    f.Format.cbSize = 22;
    f.Samples.wValidBitsPerSample = p.valid_bits() as u16;
    f.dwChannelMask = match ch {
        1 => 0x4,
        2 => 0x3,
        4 => 0x33,
        6 => 0x3F,
        8 => 0x63F,
        _ => 0,
    };
    f.SubFormat = if p == Pack::F32 { SUB_FLOAT } else { SUB_PCM };
    f
}

fn supported(c: &IAudioClient, rate: u32, ch: u16, p: Pack) -> bool {
    let f = wfx(rate, ch, p);
    unsafe { c.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &f.Format, None).0 == 0 }
}

/// Formato exclusivo: fuente primero, después frecuencias habituales; canales de la
/// fuente o estéreo; el empaquetado de más resolución disponible.
fn negotiate(c: &IAudioClient, want: StreamSpec) -> Option<(u32, u16, Pack)> {
    let rates = std::iter::once(want.sample_rate).chain(RATES.iter().copied().filter(|&r| r != want.sample_rate));
    for rate in rates {
        for ch in [want.channels, 2] {
            for p in PACKS {
                if supported(c, rate, ch, p) {
                    return Some((rate, ch, p));
                }
            }
        }
    }
    None
}

struct Shared {
    paused: AtomicBool,
    flush: AtomicBool,
    dither: AtomicBool,
    volume: AtomicU64,
    balance: AtomicU64,
    failed: AtomicBool,
    stop: AtomicBool,
}

fn f(a: &AtomicU64) -> f64 {
    f64::from_bits(a.load(Ordering::Relaxed))
}

struct Opened {
    spec: StreamSpec,
    pack: Pack,
    prod: rtrb::Producer<f64>,
    cap: usize,
    rates: Vec<u32>,
}

/// Hilo de render: abre, negocia, rellena por eventos hasta `stop`.
fn render(dev: Option<String>, want: StreamSpec, buffer_ms: u32, sh: Arc<Shared>, tx: std::sync::mpsc::Sender<std::result::Result<Opened, String>>) {
    com();
    let r = (|| -> std::result::Result<_, String> {
        let dev = find(dev.as_deref()).map_err(|e| e.0)?;
        unsafe {
            let mut client: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
            let (rate, ch, pack) = negotiate(&client, want).ok_or("el dispositivo no acepta ningún formato PCM en modo exclusivo")?;
            let rates: Vec<u32> = std::iter::once(want.sample_rate).chain(RATES).filter(|&r| supported(&client, r, ch, pack)).collect();
            let fmt = wfx(rate, ch, pack);
            let mut period = 0i64;
            client.GetDevicePeriod(Some(&mut period), None).map_err(|e| e.to_string())?;
            let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
            if let Err(e) = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, flags, period, period, &fmt.Format, None) {
                if e.code() != AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                    return Err(format!("Initialize: {e} (¿otra aplicación usa el dispositivo en exclusivo?)"));
                }
                // Periodo alineado al tamaño de búfer que propone el driver.
                let n = client.GetBufferSize().map_err(|e| e.to_string())?;
                period = (1e7 * n as f64 / rate as f64).round() as i64;
                client = dev.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
                client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, flags, period, period, &fmt.Format, None).map_err(|e| format!("Initialize alineado: {e}"))?;
            }
            let event = CreateEventW(None, false, false, None).map_err(|e| e.to_string())?;
            client.SetEventHandle(event).map_err(|e| e.to_string())?;
            let rc: IAudioRenderClient = client.GetService().map_err(|e| e.to_string())?;
            let frames = client.GetBufferSize().map_err(|e| e.to_string())?;
            let cap = (rate as usize * buffer_ms as usize / 1000).max(frames as usize * 2) * ch as usize;
            let (prod, cons) = rtrb::RingBuffer::<f64>::new(cap);
            Ok((client, rc, event, frames, StreamSpec { sample_rate: rate, channels: ch }, pack, prod, cons, cap, rates))
        }
    })();
    let (client, rc, event, frames, spec, pack, prod, mut cons, cap, rates) = match r {
        Ok(v) => v,
        Err(e) => {
            let _ = tx.send(Err(e));
            return;
        }
    };
    let ch = spec.channels as usize;
    let bpf = pack.bytes() * ch;
    let mut q = Quantizer::new(pack.valid_bits());
    let k = 1.0 - (-1.0f64 / (0.005 * spec.sample_rate as f64)).exp();
    let mut gains = vec![1.0f64; ch];
    let mut task = 0u32;
    let mm = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.ok();
    let mut fill = |buf: &mut [u8], cons: &mut rtrb::Consumer<f64>| {
        if sh.flush.load(Ordering::Acquire) {
            let n = cons.slots();
            if let Ok(c) = cons.read_chunk(n) {
                c.commit_all();
            }
            sh.flush.store(false, Ordering::Release);
        }
        buf.fill(0);
        if sh.paused.load(Ordering::Relaxed) {
            return;
        }
        q.set_dither(sh.dither.load(Ordering::Relaxed));
        let (vol, bal) = (f(&sh.volume), f(&sh.balance));
        let target = |c: usize| if ch < 2 || c > 1 { vol } else if c == 0 { vol * (1.0 - bal.max(0.0)) } else { vol * (1.0 + bal.min(0.0)) };
        let n = (cons.slots() / ch * ch).min(buf.len() / pack.bytes());
        if let Ok(chunk) = cons.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            for (i, &x) in a.iter().chain(b).enumerate() {
                let c = i % ch;
                gains[c] += (target(c) - gains[c]) * k;
                // Ganancia exactamente 1: sin multiplicación (ruta bit-exacta).
                let y = if gains[c] == 1.0 || (gains[c] - 1.0).abs() < 1e-12 { x } else { x * gains[c] };
                let qv = if pack == Pack::F32 { 0 } else { q.quantize(y) };
                pack.put(&mut buf[i * pack.bytes()..], y, qv);
            }
            chunk.commit_all();
        }
    };
    unsafe {
        // Prellenado con silencio y arranque.
        if let Ok(p) = rc.GetBuffer(frames) {
            std::slice::from_raw_parts_mut(p, frames as usize * bpf).fill(0);
            let _ = rc.ReleaseBuffer(frames, 0);
        }
        if let Err(e) = client.Start() {
            let _ = tx.send(Err(format!("Start: {e}")));
            let _ = CloseHandle(event);
            return;
        }
    }
    let _ = tx.send(Ok(Opened { spec, pack, prod, cap, rates }));
    while !sh.stop.load(Ordering::Relaxed) {
        let w = unsafe { WaitForSingleObject(event, 500) };
        if w != WAIT_OBJECT_0 {
            continue;
        }
        unsafe {
            match rc.GetBuffer(frames) {
                Ok(p) => {
                    fill(std::slice::from_raw_parts_mut(p, frames as usize * bpf), &mut cons);
                    let _ = rc.ReleaseBuffer(frames, 0);
                }
                Err(e) => {
                    eprintln!("out_wasapi: GetBuffer: {e}");
                    sh.failed.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
    }
    unsafe {
        let _ = client.Stop();
        let _ = CloseHandle(event);
        if let Some(h) = mm {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
    }
}

pub struct WasapiSink {
    spec: StreamSpec,
    pack: Pack,
    prod: rtrb::Producer<f64>,
    cap: usize,
    rates: Vec<u32>,
    sh: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl OutputPlugin for WasapiOutput {
    fn id(&self) -> &'static str {
        "out_wasapi"
    }
    fn name(&self) -> &'static str {
        "WASAPI exclusivo (bit-perfect)"
    }
    fn description(&self) -> &'static str {
        "Acceso exclusivo al dispositivo: sin mezclador ni remuestreo de Windows. Abre a la frecuencia de cada pista si el dispositivo la admite (cambia entre pistas). Otras aplicaciones no suenan mientras tanto."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let mut devs = vec![DEFAULT_DEV.to_string()];
        devs.extend(self.devices());
        vec![SettingDef {
            key: "device",
            label: "Dispositivo",
            help: "Dispositivo que se usará en exclusivo.",
            kind: SettingKind::Choice(devs),
            default: DEFAULT_DEV.into(),
        }]
    }
    fn devices(&self) -> Vec<String> {
        list().into_iter().map(|x| x.0).collect()
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        let sh = Arc::new(Shared {
            paused: AtomicBool::new(false),
            flush: AtomicBool::new(false),
            dither: AtomicBool::new(false),
            volume: AtomicU64::new(1f64.to_bits()),
            balance: AtomicU64::new(0f64.to_bits()),
            failed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let (dev, want, ms, sh2) = (req.device.clone(), req.preferred, req.buffer_ms.clamp(50, 2000), sh.clone());
        let thread = std::thread::Builder::new()
            .name("kinamp-wasapi".into())
            .spawn(move || render(dev, want, ms, sh2, tx))
            .map_err(|e| err!("hilo de audio: {e}"))?;
        let o = rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| err!("el dispositivo no respondió en 10 s"))?
            .map_err(|e| err!("out_wasapi: {e}"))?;
        Ok(Box::new(WasapiSink { spec: o.spec, pack: o.pack, prod: o.prod, cap: o.cap, rates: o.rates, sh, thread: Some(thread) }))
    }
}

impl OutputSink for WasapiSink {
    fn spec(&self) -> StreamSpec {
        self.spec
    }
    fn format(&self) -> SampleFormat {
        match self.pack {
            Pack::F32 => SampleFormat::F32,
            Pack::I32 => SampleFormat::I32,
            Pack::I24In32 | Pack::I24 => SampleFormat::I24,
            Pack::I16 => SampleFormat::I16,
        }
    }
    fn wants_reopen(&self, next: StreamSpec) -> bool {
        next.sample_rate != self.spec.sample_rate && self.rates.contains(&next.sample_rate)
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        let mut x = x;
        let start = Instant::now();
        while !x.is_empty() {
            if self.sh.failed.load(Ordering::Relaxed) {
                return Err(err!("el dispositivo de audio falló (¿desconectado?)"));
            }
            let free = if self.sh.flush.load(Ordering::Acquire) { 0 } else { self.prod.slots() };
            let n = free.min(x.len());
            if n > 0 {
                if let Ok(mut c) = self.prod.write_chunk_uninit(n) {
                    let (a, b) = c.as_mut_slices();
                    let (xa, xb) = x[..n].split_at(a.len());
                    for (d, s) in a.iter_mut().zip(xa) {
                        d.write(*s);
                    }
                    for (d, s) in b.iter_mut().zip(xb) {
                        d.write(*s);
                    }
                    unsafe { c.commit_all() };
                }
                x = &x[n..];
            } else {
                // Anillo lleno: esperar a que se vacíe un cuarto en vez de despertar cada 2 ms
                // (≈ 500 veces/s mientras suena). Lo que falte por escribir no cuenta: con trozos
                // pequeños la espera saldría de 1 ms.
                let target = (self.cap / 4).max(1);
                let missing = target.saturating_sub(free);
                let frames = missing / (self.spec.channels as usize).max(1);
                let ms = (frames as u64 * 1000 / (self.spec.sample_rate as u64).max(1)).clamp(1, 20);
                std::thread::sleep(Duration::from_millis(ms));
                if start.elapsed() > Duration::from_secs(5) {
                    return Err(err!("el dispositivo no consume audio (5 s)"));
                }
            }
        }
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        (self.cap - self.prod.slots()) / self.spec.channels as usize
    }
    fn set_paused(&mut self, p: bool) {
        self.sh.paused.store(p, Ordering::Relaxed);
    }
    fn flush(&mut self) {
        self.sh.flush.store(true, Ordering::Release);
        let t = Instant::now();
        while self.sh.flush.load(Ordering::Acquire) && t.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn drain(&mut self) {
        let t = Instant::now();
        while self.buffered_frames() > 0 && t.elapsed() < Duration::from_secs(5) && !self.sh.failed.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Un periodo de dispositivo (≤ 20 ms típico) más margen.
        std::thread::sleep(Duration::from_millis(40));
    }
    fn set_volume(&mut self, volume: f64, balance: f64) {
        self.sh.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.sh.balance.store(balance.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    fn set_dither(&mut self, on: bool) {
        self.sh.dither.store(on, Ordering::Relaxed);
    }
}

impl Drop for WasapiSink {
    fn drop(&mut self) {
        self.sh.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// HANDLE se usa en firmas de `windows`; se importa para claridad del tipo del evento.
#[allow(dead_code)]
type Event = HANDLE;

/// Diagnóstico sin abrir el dispositivo: (frecuencia, canales, empaquetado) que el
/// driver declara aceptar en modo exclusivo.
pub fn exclusive_formats(dev: Option<&str>) -> Result<Vec<(u32, u16, Pack)>> {
    let d = find(dev)?;
    let c: IAudioClient = unsafe { d.Activate(CLSCTX_ALL, None) }.map_err(|e| err!("{e}"))?;
    let mut v = Vec::new();
    for rate in [44100, 48000, 88200, 96000, 176400, 192000] {
        for ch in [2u16] {
            for p in PACKS {
                if supported(&c, rate, ch, p) {
                    v.push((rate, ch, p));
                }
            }
        }
    }
    Ok(v)
}
