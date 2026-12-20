use alsa::device_name::HintIter;
use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr};
use kinamp_core::{OutputPlugin, OutputRequest, OutputSink, Result, SampleFormat, StreamSpec, err};
use kinamp_dsp::dither::Quantizer;

use super::Fmt;

pub struct AlsaOutput;

const ORDER: [(Format, Fmt); 4] = [(Format::S32LE, Fmt::S32), (Format::S243LE, Fmt::S24In3), (Format::S24LE, Fmt::S24In4), (Format::S16LE, Fmt::S16)];
/// Frecuencias que se comprueban para `wants_reopen`.
const RATES: [u32; 10] = [32000, 44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000, 768000];

fn hw_devices() -> Vec<String> {
    let Ok(it) = HintIter::new_str(None, "pcm") else { return Vec::new() };
    it.filter(|h| h.direction != Some(Direction::Capture))
        .filter_map(|h| h.name)
        .filter(|n| n.starts_with("hw:"))
        .collect()
}

fn e(dev: &str) -> impl Fn(alsa::Error) -> kinamp_core::Error + '_ {
    move |x| err!("ALSA {dev}: {x}")
}

impl OutputPlugin for AlsaOutput {
    fn id(&self) -> &'static str {
        "out_alsa"
    }
    fn name(&self) -> &'static str {
        "Dispositivo de sonido, acceso directo"
    }
    fn description(&self) -> &'static str {
        "Escribe en la tarjeta (hw:) sin dmix/plug ni remuestreo de ALSA, a la frecuencia de \
         cada pista. Ocupa la tarjeta en exclusiva: PipeWire/PulseAudio no suenan en ella mientras."
    }
    fn settings(&self) -> Vec<kinamp_core::SettingDef> {
        use kinamp_core::{SettingDef, SettingKind};
        let devs = hw_devices();
        vec![SettingDef {
            key: "device",
            label: "Tarjeta",
            help: "Dispositivo hw:CARD=…,DEV=…. Si PipeWire la está usando, la apertura falla («busy»): \
                   elija otra o libérela (p. ej. perfil «Off» de esa tarjeta en pavucontrol).",
            default: devs.first().cloned().unwrap_or_default(),
            kind: SettingKind::Choice(devs),
        }]
    }
    fn devices(&self) -> Vec<String> {
        hw_devices()
    }
    fn open(&self, req: &OutputRequest) -> Result<Box<dyn OutputSink>> {
        let dev = match req.device.clone().filter(|d| !d.is_empty()) {
            Some(d) => d,
            None => hw_devices().into_iter().next().ok_or_else(|| err!("ALSA: no hay dispositivos hw:"))?,
        };
        let want = req.preferred;
        let pcm = PCM::new(&dev, Direction::Playback, false).map_err(|x| err!("ALSA {dev}: {x} (¿la usa PipeWire/PulseAudio?)"))?;
        let (spec, fmt, rates) = {
            let hwp = HwParams::any(&pcm).map_err(e(&dev))?;
            hwp.set_rate_resample(false).map_err(e(&dev))?;
            hwp.set_access(Access::RWInterleaved).map_err(e(&dev))?;
            let &(af, fmt) = ORDER.iter().find(|f| hwp.test_format(f.0).is_ok()).ok_or_else(|| err!("ALSA {dev}: sin formato entero S16/S24/S32"))?;
            hwp.set_format(af).map_err(e(&dev))?;
            let ch = [u32::from(want.channels), 2].into_iter().find(|&c| hwp.test_channels(c).is_ok());
            let ch = match ch {
                Some(c) => c,
                None => hwp.get_channels_min().map_err(e(&dev))?,
            };
            hwp.set_channels(ch).map_err(e(&dev))?;
            let rates: Vec<u32> = RATES.into_iter().filter(|&r| hwp.test_rate(r).is_ok()).collect();
            let rate = if hwp.test_rate(want.sample_rate).is_ok() {
                hwp.set_rate(want.sample_rate, ValueOr::Nearest).map_err(e(&dev))?;
                want.sample_rate
            } else {
                hwp.set_rate_near(want.sample_rate, ValueOr::Nearest).map_err(e(&dev))?
            };
            let us = req.buffer_ms.clamp(50, 2000) * 1000;
            hwp.set_buffer_time_near(us, ValueOr::Nearest).map_err(e(&dev))?;
            hwp.set_period_time_near(us / 4, ValueOr::Nearest).map_err(e(&dev))?;
            pcm.hw_params(&hwp).map_err(e(&dev))?;
            (StreamSpec { sample_rate: rate, channels: ch as u16 }, fmt, rates)
        };
        {
            // Arranque con medio búfer lleno: evita un underrun en el primer periodo.
            let hwp = pcm.hw_params_current().map_err(e(&dev))?;
            let buf = hwp.get_buffer_size().map_err(e(&dev))?;
            let swp = pcm.sw_params_current().map_err(e(&dev))?;
            swp.set_start_threshold(buf / 2).map_err(e(&dev))?;
            pcm.sw_params(&swp).map_err(e(&dev))?;
        }
        let can_pause = pcm.hw_params_current().map(|h| h.can_pause()).unwrap_or(false);
        Ok(Box::new(AlsaSink { pcm, dev, spec, fmt, rates, q: Quantizer::new(fmt.bits()), vol: 1.0, bal: 0.0, bytes: Vec::new(), can_pause }))
    }
}

pub struct AlsaSink {
    pcm: PCM,
    dev: String,
    spec: StreamSpec,
    fmt: Fmt,
    rates: Vec<u32>,
    q: Quantizer,
    vol: f64,
    bal: f64,
    bytes: Vec<u8>,
    can_pause: bool,
}

impl OutputSink for AlsaSink {
    fn spec(&self) -> StreamSpec {
        self.spec
    }
    fn format(&self) -> SampleFormat {
        self.fmt.core()
    }
    fn write(&mut self, x: &[f64]) -> Result<()> {
        let ch = self.spec.channels as usize;
        // Ley de balance lineal (igual que out_cpal): el canal contrario se atenúa.
        let g = |c: usize| -> f64 {
            if ch < 2 || c > 1 {
                self.vol
            } else if c == 0 {
                self.vol * (1.0 - self.bal.max(0.0))
            } else {
                self.vol * (1.0 + self.bal.min(0.0))
            }
        };
        let gains: Vec<f64> = (0..ch).map(g).collect();
        self.bytes.clear();
        for (i, &v) in x.iter().enumerate() {
            let s = self.q.quantize(v * gains[i % ch]);
            self.fmt.put(s, &mut self.bytes);
        }
        let fb = ch * self.fmt.bytes();
        let io = self.pcm.io_bytes();
        let mut off = 0;
        let mut retries = 0;
        while off < self.bytes.len() {
            match io.writei(&self.bytes[off..]) {
                Ok(n) => off += n * fb,
                Err(err) if retries < 8 => {
                    // EPIPE (underrun) / ESTRPIPE (suspensión): recuperar y seguir.
                    retries += 1;
                    self.pcm.try_recover(err, true).map_err(e(&self.dev))?;
                }
                Err(err) => return Err(e(&self.dev)(err)),
            }
        }
        Ok(())
    }
    fn buffered_frames(&self) -> usize {
        self.pcm.delay().map(|d| d.max(0) as usize).unwrap_or(0)
    }
    fn set_paused(&mut self, p: bool) {
        if self.can_pause {
            let _ = self.pcm.pause(p);
        } else if p {
            // Sin pausa por hardware: se descarta lo encolado (≤ búfer).
            let _ = self.pcm.drop();
            let _ = self.pcm.prepare();
        }
    }
    fn flush(&mut self) {
        let _ = self.pcm.drop();
        let _ = self.pcm.prepare();
    }
    fn drain(&mut self) {
        let _ = self.pcm.drain();
        let _ = self.pcm.prepare();
    }
    fn set_volume(&mut self, volume: f64, balance: f64) {
        self.vol = volume.clamp(0.0, 1.0);
        self.bal = balance.clamp(-1.0, 1.0);
    }
    fn set_dither(&mut self, on: bool) {
        self.q.set_dither(on);
    }
    fn wants_reopen(&self, next: StreamSpec) -> bool {
        next.sample_rate != self.spec.sample_rate && self.rates.contains(&next.sample_rate)
    }
}
