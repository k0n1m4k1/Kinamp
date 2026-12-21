//! Plugin de salida a dispositivo de audio vía cpal: ALSA (Linux; PulseAudio/PipeWire a través
//! de sus dispositivos ALSA) y CoreAudio (macOS). En Windows no se ofrece: lo hace `out_wasapi`.
//!
//! Selección de dispositivo por nombre: cualquier dispositivo de salida del
//! sistema, incluidos cables virtuales como VB-Audio Cable ("CABLE Input").
//!
//! Frecuencia: en Linux, con «Seguir la frecuencia de la pista» (por defecto activo), se abre a la
//! frecuencia de la fuente si el dispositivo la admite y se pide reabrir
//! (`wants_reopen`) cuando la pista siguiente cambia de frecuencia. Con PipeWire
//! (dispositivo ALSA `pipewire`/`default`), el grafo cambia a esa frecuencia si está en
//! `default.clock.allowed-rates` y ningún otro flujo lo impide; si no, PipeWire remuestrea.
//! Desactivado: frecuencia predeterminada del dispositivo y remuestreo del motor.
//!
//! Hilos: el `cpal::Stream` vive en un hilo propio (no es `Send` en todos los
//! backends); el sink se comunica por un ring SPSC sin bloqueos (rtrb) y atómicos.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat as CpalFormat, SizedSample, StreamConfig};
use kinamp_core::{OutputPlugin, OutputRequest, OutputSink, Result, SampleFormat, StreamSpec, err};
use kinamp_dsp::dither::Quantizer;

pub struct CpalOutput {
    /// Linux: abrir a la frecuencia de cada pista (ajuste `follow_rate`).
    follow: AtomicBool,
}

pub fn plugin() -> Option<Arc<dyn OutputPlugin>> {
    (!cfg!(windows)).then(|| Arc::new(CpalOutput { follow: AtomicBool::new(true) }) as Arc<dyn OutputPlugin>)
}

/// Rangos de frecuencia admitidos por el dispositivo (min, max) para `channels`.
type Rates = Vec<(u32, u32)>;

fn device_name(d: &cpal::Device) -> String {
    d.to_string()
}

fn find_device(name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(n) = name {
        if let Ok(devs) = host.output_devices() {
            for d in devs {
                if device_name(&d) == n {
                    return Ok(d);
                }
            }
        }
        return Err(err!("dispositivo de salida no encontrado: {n}"));
    }
    host.default_output_device().ok_or_else(|| err!("no hay dispositivo de salida"))
}

/// Estado compartido callback ↔ sink.
struct Shared {
    paused: AtomicBool,
    flush: AtomicBool,
    dither: AtomicBool,
    volume: AtomicU64,
    balance: AtomicU64,
    failed: AtomicBool,
    stop: AtomicBool,
    underruns: AtomicU64,
}

fn f(a: &AtomicU64) -> f64 {
    f64::from_bits(a.load(Ordering::Relaxed))
}

trait OutSample: SizedSample + Send + 'static {
    const BITS: u32;
    fn from_f64(x: f64, q: &mut Quantizer) -> Self;
    fn silence() -> Self;
}
impl OutSample for f32 {
    const BITS: u32 = 32;
    fn from_f64(x: f64, _: &mut Quantizer) -> Self {
        x as f32
    }
    fn silence() -> Self {
        0.0
    }
}
impl OutSample for i16 {
    const BITS: u32 = 16;
    fn from_f64(x: f64, q: &mut Quantizer) -> Self {
        q.quantize(x) as i16
    }
    fn silence() -> Self {
        0
    }
}
impl OutSample for i32 {
    const BITS: u32 = 32;
    fn from_f64(x: f64, q: &mut Quantizer) -> Self {
        q.quantize(x)
    }
    fn silence() -> Self {
        0
    }
}

fn build<T: OutSample>(
    dev: &cpal::Device,
    cfg: StreamConfig,
    mut cons: rtrb::Consumer<f64>,
    sh: Arc<Shared>,
) -> std::result::Result<cpal::Stream, String> {
    let ch = cfg.channels as usize;
    // Con los bits reales: con 31, la salida entera de 32 bits sonaba a la mitad (−6 dB).
    let mut q = Quantizer::new(T::BITS);
    // Suavizado de volumen: polo único, τ ≈ 5 ms.
    let k = 1.0 - (-1.0 / (0.005 * cfg.sample_rate as f64)).exp();
    let mut gains = vec![1.0f64; ch];
    let sh_err = sh.clone();
    dev.build_output_stream(
        cfg,
        move |data: &mut [T], _| {
            if sh.flush.load(Ordering::Acquire) {
                let n = cons.slots();
                if let Ok(c) = cons.read_chunk(n) {
                    c.commit_all();
                }
                sh.flush.store(false, Ordering::Release);
            }
            if sh.paused.load(Ordering::Relaxed) {
                data.iter_mut().for_each(|s| *s = T::silence());
                return;
            }
            q.set_dither(sh.dither.load(Ordering::Relaxed));
            let vol = f(&sh.volume);
            let bal = f(&sh.balance);
            // Ley de balance lineal: el canal contrario se atenúa, el propio queda a 1.
            let target = |c: usize| -> f64 {
                if ch < 2 || c > 1 {
                    vol
                } else if c == 0 {
                    vol * (1.0 - bal.max(0.0))
                } else {
                    vol * (1.0 + bal.min(0.0))
                }
            };
            let avail = cons.slots() / ch * ch;
            let need = data.len();
            let take = avail.min(need);
            if take < need {
                sh.underruns.fetch_add(1, Ordering::Relaxed);
            }
            let mut i = 0;
            if let Ok(chunk) = cons.read_chunk(take) {
                let (a, b) = chunk.as_slices();
                for &x in a.iter().chain(b) {
                    let c = i % ch;
                    gains[c] += (target(c) - gains[c]) * k;
                    data[i] = T::from_f64(x * gains[c], &mut q);
                    i += 1;
                }
                chunk.commit_all();
            }
            for s in &mut data[i..] {
                *s = T::silence();
            }
        },
        move |e| {
            eprintln!("out_cpal: error de stream: {e}");
            sh_err.failed.store(true, Ordering::Relaxed);
        },
        None,
    )
    .map_err(|e| e.to_string())
}

pub struct CpalSink {
    spec: StreamSpec,
    format: SampleFormat,
    prod: rtrb::Producer<f64>,
    cap: usize,
    sh: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    /// Con seguimiento de frecuencia: rangos admitidos (para `wants_reopen`).
    follow: Option<Rates>,
}

impl OutputPlugin for CpalOutput {
    fn id(&self) -> &'static str {
        "out_cpal"
    }
    fn name(&self) -> &'static str {
        "Dispositivo de sonido"
    }
    fn description(&self) -> &'static str {
        "Salida por el dispositivo de sonido del sistema (biblioteca cpal, Apache-2.0)."
    }
    fn settings(&self) -> Vec<kinamp_core::SettingDef> {
        use kinamp_core::{SettingDef, SettingKind};
        let mut devs = vec!["(por defecto del sistema)".to_string()];
        devs.extend(self.devices());
        let mut v = vec![
            SettingDef {
                key: "device",
                label: "Dispositivo",
                help: "Dispositivo de salida (VB-Audio Cable aparece aquí si está instalado).",
                kind: SettingKind::Choice(devs),
                default: "(por defecto del sistema)".into(),
            },
            SettingDef {
                key: "buffer_ms",
                label: "Búfer",
                help: "Latencia de salida. Menos = respuesta más rápida; más = más margen ante cortes. Se aplica al reiniciar Kinamp.",
                kind: SettingKind::Int { min: 50, max: 2000, step: 50, unit: "ms" },
                default: "250".into(),
            },
        ];
        {
            v.push(SettingDef {
                key: "follow_rate",
                label: "Seguir la frecuencia de la pista",
                help: "Abre el dispositivo a la frecuencia de cada pista (sin remuestrear) y lo reabre al                        cambiar de 44,1 a 48 kHz, etc. (pausa breve entre esas pistas). Con PipeWire añada las                        frecuencias a default.clock.allowed-rates en pipewire.conf para que el grafo cambie.",
                kind: SettingKind::Bool,
                default: "true".into(),
            });
        }
        v
    }
    fn configure(&self, key: &str, value: &str) {
        if key == "follow_rate" {
            self.follow.store(value == "true", Ordering::Relaxed);
        }
    }
    fn devices(&self) -> Vec<String> {
        cpal::default_host()
            .output_devices()
            .map(|it| it.map(|d| device_name(&d)).collect())
            .unwrap_or_default()
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        let dev_name = req.device.clone();
        let want = req.preferred;
        let follow = self.follow.load(Ordering::Relaxed);
        let rates: Arc<Mutex<Option<Rates>>> = Arc::default();
        let rates2 = rates.clone();
        let buffer_ms = req.buffer_ms.clamp(50, 2000);
        let (tx, rx) = std::sync::mpsc::channel();
        let sh = Arc::new(Shared {
            paused: AtomicBool::new(false),
            flush: AtomicBool::new(false),
            dither: AtomicBool::new(false),
            volume: AtomicU64::new(1f64.to_bits()),
            balance: AtomicU64::new(0f64.to_bits()),
            failed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
        });
        let sh2 = sh.clone();
        let thread = std::thread::Builder::new()
            .name("kinamp-cpal".into())
            .spawn(move || {
                let r = (|| -> std::result::Result<(cpal::Stream, StreamSpec, SampleFormat, rtrb::Producer<f64>, usize), String> {
                    let dev = find_device(dev_name.as_deref()).map_err(|e| e.0)?;
                    let def = dev.default_output_config().map_err(|e| e.to_string())?;
                    let mut rate = def.sample_rate();
                    let mut channels = def.channels();
                    let mut fmt = def.sample_format();
                    if follow
                        && let Ok(ranges) = dev.supported_output_configs()
                    {
                        let ranges: Vec<_> = ranges.collect();
                        // Linux: frecuencia de la fuente si existe, con el formato de más calidad.
                        let rank = |f: CpalFormat| match f {
                            CpalFormat::F32 => 3,
                            CpalFormat::I32 => 2,
                            CpalFormat::I16 => 1,
                            _ => 0,
                        };
                        let best = ranges
                            .iter()
                            .filter(|r| r.min_sample_rate() <= want.sample_rate && want.sample_rate <= r.max_sample_rate())
                            .filter(|r| r.channels() == 2 || r.channels() == want.channels)
                            .max_by_key(|r| rank(r.sample_format()));
                        if let Some(r) = best
                            && rank(r.sample_format()) > 0
                        {
                            rate = want.sample_rate;
                            channels = r.channels();
                            fmt = r.sample_format();
                        }
                        let ok: Rates = ranges
                            .iter()
                            .filter(|r| r.channels() == channels && rank(r.sample_format()) > 0)
                            .map(|r| (r.min_sample_rate(), r.max_sample_rate()))
                            .collect();
                        *rates2.lock().unwrap_or_else(|e| e.into_inner()) = Some(ok);
                    }
                    let cfg = StreamConfig { channels, sample_rate: rate, buffer_size: cpal::BufferSize::Default };
                    let cap = (rate as usize * buffer_ms as usize / 1000).max(1024) * channels as usize;
                    let (prod, cons) = rtrb::RingBuffer::<f64>::new(cap);
                    let (stream, kfmt) = match fmt {
                        CpalFormat::F32 => (build::<f32>(&dev, cfg, cons, sh2.clone())?, SampleFormat::F32),
                        CpalFormat::I32 => (build::<i32>(&dev, cfg, cons, sh2.clone())?, SampleFormat::I32),
                        CpalFormat::I16 => (build::<i16>(&dev, cfg, cons, sh2.clone())?, SampleFormat::I16),
                        other => return Err(format!("formato de dispositivo no soportado: {other}")),
                    };
                    stream.play().map_err(|e| e.to_string())?;
                    Ok((stream, StreamSpec { sample_rate: rate, channels }, kfmt, prod, cap))
                })();
                match r {
                    Ok((stream, spec, fmt, prod, cap)) => {
                        let _ = tx.send(Ok((spec, fmt, prod, cap)));
                        while !sh2.stop.load(Ordering::Relaxed) {
                            std::thread::park_timeout(Duration::from_millis(200));
                        }
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| err!("hilo de audio: {e}"))?;
        let (spec, format, prod, cap) = rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| err!("el dispositivo no respondió en 10 s"))?
            .map_err(|e| err!("out_cpal: {e}"))?;
        let follow = rates.lock().unwrap_or_else(|e| e.into_inner()).take();
        Ok(Box::new(CpalSink { spec, format, prod, cap, sh, thread: Some(thread), follow }))
    }
}

impl CpalSink {
    pub fn underruns(&self) -> u64 {
        self.sh.underruns.load(Ordering::Relaxed)
    }
}

impl OutputSink for CpalSink {
    fn spec(&self) -> StreamSpec {
        self.spec
    }
    fn format(&self) -> SampleFormat {
        self.format
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        let mut x = x;
        let start = Instant::now();
        while !x.is_empty() {
            if self.sh.failed.load(Ordering::Relaxed) {
                return Err(err!("el dispositivo de audio falló (¿desconectado?)"));
            }
            // Tras un flush, esperar a que el callback vacíe antes de escribir.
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
    fn wants_reopen(&self, next: StreamSpec) -> bool {
        next.sample_rate != self.spec.sample_rate
            && self.follow.as_ref().is_some_and(|r| r.iter().any(|&(lo, hi)| lo <= next.sample_rate && next.sample_rate <= hi))
    }
    fn set_paused(&mut self, p: bool) {
        self.sh.paused.store(p, Ordering::Relaxed);
    }
    fn flush(&mut self) {
        self.sh.flush.store(true, Ordering::Release);
        let t = Instant::now();
        while self.sh.flush.load(Ordering::Acquire) && t.elapsed() < Duration::from_millis(500) {
            if self.sh.paused.load(Ordering::Relaxed) {
                break; // el callback sigue llamándose en pausa y atiende el flush
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn drain(&mut self) {
        let t = Instant::now();
        while self.buffered_frames() > 0 && t.elapsed() < Duration::from_secs(5) {
            if self.sh.failed.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // Margen para el buffer interno del dispositivo (no observable desde cpal).
        std::thread::sleep(Duration::from_millis(60));
    }
    fn set_volume(&mut self, volume: f64, balance: f64) {
        self.sh.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.sh.balance.store(balance.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    fn set_dither(&mut self, on: bool) {
        self.sh.dither.store(on, Ordering::Relaxed);
    }
}

impl Drop for CpalSink {
    fn drop(&mut self) {
        self.sh.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

kinamp_core::export_plugins!(output: plugin());

#[cfg(test)]
mod tests {
    use super::*;

    /// Escala completa en cada formato entero: 0,5 es la mitad del máximo, y el máximo no se pasa.
    #[test]
    fn integer_outputs_use_full_scale() {
        let mut q = Quantizer::new(i32::BITS);
        assert_eq!(<i32 as OutSample>::from_f64(0.5, &mut q), 1 << 30);
        assert_eq!(<i32 as OutSample>::from_f64(1.0, &mut q), i32::MAX);
        assert_eq!(<i32 as OutSample>::from_f64(-1.0, &mut q), i32::MIN);
        let mut q = Quantizer::new(i16::BITS);
        assert_eq!(<i16 as OutSample>::from_f64(0.5, &mut q), 1 << 14);
    }
}

