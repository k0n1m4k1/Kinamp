//! Fuente de IQ detrás de un trait: el RTL-SDR real (`rtl-sdr-rs`) o una fuente de pruebas.

use rtl_sdr_rs::error::RtlsdrError;
use std::time::{Duration, Instant};

use rtl_sdr_rs::{AsyncReadControlHandle, AsyncReadEvent, AsyncReadHandle, RtlSdr, TunerGain};

/// Bloque USB: 16 384 B = 8192 muestras complejas = 3,41 ms a 2,4 MS/s (el valor por
/// defecto del driver, 256 KiB, serían 54,6 ms de latencia).
pub const BUF_LEN: usize = 16_384;
/// Transferencias en vuelo: 32 × 3,41 ms = 109 ms de margen ante pausas del consumidor.
pub const BUF_NUM: usize = 32;
/// Sin ningún evento del driver durante este tiempo = dispositivo perdido (un bloque llega
/// cada 3,41 ms: 2 s son ≈ 590 bloques seguidos sin datos).
pub const NO_DATA: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum IqEvent {
    /// Muestras u8 entrelazadas (I, Q) bajo la configuración `generation`.
    Samples { generation: u64, data: Vec<u8> },
    /// Límite exacto: a partir de aquí todo es de la configuración `generation`.
    Retuned(u64),
}

pub trait IqSource: Send {
    /// Bloquea hasta el siguiente evento; `Err` = dispositivo perdido o detenido.
    fn recv(&mut self) -> Result<IqEvent, String>;
    /// Sintoniza `hz`; devuelve la generación que marcará el cambio.
    fn retune(&mut self, hz: u32) -> Result<u64, String>;
    /// `None` = AGC del sintonizador; `Some(décimas de dB)` = manual.
    fn set_gain(&mut self, tenth_db: Option<i32>) -> Result<u64, String>;
    /// Ganancias admitidas (décimas de dB, ascendentes).
    fn gains(&self) -> &[i32];
    /// Bloques descartados por cola llena desde el inicio.
    fn dropped(&self) -> u64;
}

pub struct RtlSource {
    h: AsyncReadHandle,
    ctl: AsyncReadControlHandle,
    gains: Vec<i32>,
}

/// Mensaje de error con la causa más probable según la plataforma.
fn open_hint(e: &str) -> String {
    let low = e.to_lowercase();
    let busy = low.contains("busy") || low.contains("access") || low.contains("permission");
    let missing = low.contains("not found") || low.contains("no device") || low.contains("notfound");
    if cfg!(windows) {
        if missing {
            format!("no se encuentra el RTL-SDR ({e}). ¿Está conectado? En Windows necesita el controlador WinUSB (Zadig: «Bulk-In, Interface (Interface 0)» → WinUSB)")
        } else {
            format!("no se puede abrir el RTL-SDR ({e}). En Windows instale WinUSB con Zadig en «Interface 0»; si ya lo está, ciérrelo en otros programas (SDR#, etc.)")
        }
    } else if busy {
        format!("RTL-SDR ocupado o sin permiso ({e}). Ponga en lista negra el módulo dvb_usb_rtl28xxu y añada la regla udev de 0bda:2838 (ver LEEME); o ciérrelo en otros programas")
    } else if missing {
        format!("no se encuentra el RTL-SDR ({e}). ¿Está conectado?")
    } else {
        format!("no se puede abrir el RTL-SDR ({e})")
    }
}

fn es(e: RtlsdrError) -> String {
    e.to_string()
}

pub struct OpenParams {
    pub index: usize,
    pub rate: u32,
    pub ppm: i32,
    pub center_hz: u32,
    pub gain: Option<i32>,
}

impl RtlSource {
    pub fn open(p: &OpenParams) -> Result<RtlSource, String> {
        // El driver hace `panic!` con sintonizadores que no conoce (E4000, FC0012…): se
        // convierte en error legible (el NESDR XTR lleva E4000; opción A = no soportado).
        let idx = p.index;
        let opened = std::panic::catch_unwind(move || RtlSdr::open_with_index(idx));
        let mut sdr = match opened {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => return Err(open_hint(&es(e))),
            Err(_) => return Err("sintonizador no soportado (solo R820T/R820T2/R828D; el E4000 del NESDR XTR no está soportado)".into()),
        };
        sdr.set_sample_rate(p.rate).map_err(es)?;
        // |ppm| ≥ 128 desborda el cálculo del driver (128·2²⁴ = 2³¹): se limita a ±100.
        if p.ppm != 0 {
            sdr.set_freq_correction(p.ppm.clamp(-100, 100)).map_err(es)?;
        }
        sdr.set_center_freq(p.center_hz).map_err(es)?;
        let gains = sdr.get_tuner_gains().map_err(es)?;
        sdr.set_tuner_gain(match p.gain {
            Some(g) => TunerGain::Manual(nearest(&gains, g)),
            None => TunerGain::Auto,
        })
        .map_err(es)?;
        let h = sdr.into_async_reader(BUF_NUM, BUF_LEN).map_err(es)?;
        let ctl = h.control_handle();
        Ok(RtlSource { h, ctl, gains })
    }
}

/// Ganancia admitida más cercana a `g` (décimas de dB).
pub fn nearest(gains: &[i32], g: i32) -> i32 {
    gains.iter().copied().min_by_key(|x| (x - g).abs()).unwrap_or(g)
}

impl IqSource for RtlSource {
    fn recv(&mut self) -> Result<IqEvent, String> {
        // `AsyncReadHandle::recv` bloquea sin límite: si el USB deja de entregar (dongle
        // desenchufado) el hilo quedaría colgado sin ver la cancelación. Sondeo cada 1 ms
        // (≤ 1/3 de bloque) con límite `NO_DATA`.
        let t0 = Instant::now();
        loop {
            match self.h.try_recv() {
                Some(Ok(AsyncReadEvent::Samples { generation, data })) => return Ok(IqEvent::Samples { generation, data }),
                Some(Ok(AsyncReadEvent::Reconfigured { generation, .. })) => return Ok(IqEvent::Retuned(generation)),
                Some(Ok(_)) => return Ok(IqEvent::Samples { generation: 0, data: Vec::new() }),
                Some(Err(e)) => return Err(format!("RTL-SDR: {e} (¿desconectado?)")),
                None if t0.elapsed() > NO_DATA => return Err(format!("RTL-SDR: sin datos en {} s (¿desconectado?)", NO_DATA.as_secs())),
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
    fn retune(&mut self, hz: u32) -> Result<u64, String> {
        self.ctl.tune(hz).map_err(es)
    }
    fn set_gain(&mut self, tenth_db: Option<i32>) -> Result<u64, String> {
        let g = match tenth_db {
            Some(g) => TunerGain::Manual(nearest(&self.gains, g)),
            None => TunerGain::Auto,
        };
        self.ctl.set_tuner_gain(g).map_err(es)
    }
    fn gains(&self) -> &[i32] {
        &self.gains
    }
    fn dropped(&self) -> u64 {
        self.h.dropped_chunks()
    }
}

impl Drop for RtlSource {
    fn drop(&mut self) {
        self.h.stop();
    }
}
