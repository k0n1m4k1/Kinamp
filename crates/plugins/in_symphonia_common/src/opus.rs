//! Decodificación Opus (RFC 6716/8251) con `opus-decoder` (Rust puro, sin unsafe).
//!
//! Symphonia 0.6.1 demuxa Ogg Opus (cabecera `OpusHead` en `extra_data`, marcas de
//! tiempo = granulepos, que incluye el pre-skip) pero no trae decodificador Opus.
//! Aquí se interpreta `OpusHead` (RFC 7845 §5.1) y se decodifica cada paquete a
//! 48 kHz en el orden de canales WAVE que espera el motor (FL FR FC LFE BL BR SL SR).
//!
//! Multistream (familia 1) se desentrama aquí y no con `OpusMultistreamDecoder` de
//! opus-decoder 0.1.1: este lee el tamaño auto-delimitado como prefijo del
//! sub-paquete, pero RFC 6716 ap. B lo sitúa tras el TOC (y tras el byte de nº de
//! tramas y el relleno en código 3); con ficheros de libopus devuelve `InvalidPacket`.

use kinamp_core::{Result, err};
use opus_decoder::OpusDecoder;

/// Pre-roll tras un seek: frames que se decodifican y descartan antes del punto
/// buscado. RFC 7845 §4.6 pide al menos 80 ms (3840), pero la predicción de energía
/// de CELT converge a ≈ 6 dB por trama de 20 ms (medido frente a decodificación
/// continua, 20 seeks): con 80 ms el error RMS del primer bloque tras el seek es
/// −29,7 dBFS en un barrido y −57 dBFS en clics; con 320 ms, −98,5 y −111 dBFS
/// (suelo de cuantización a 16 bits). 320 ms = 15360 frames.
pub const PREROLL: u64 = 15_360;

/// Muestras por canal de un paquete Opus máximo (120 ms a 48 kHz).
const MAX_FRAMES: usize = 5760;

/// Campos de `OpusHead` que afectan a la decodificación.
#[derive(Debug, Clone, PartialEq)]
pub struct OpusHead {
    pub channels: usize,
    /// Muestras (a 48 kHz) a descartar al inicio del stream.
    pub pre_skip: u64,
    /// Ganancia de salida en dB, Q7.8 con signo.
    pub gain_q78: i16,
    pub family: u8,
    pub streams: usize,
    pub coupled: usize,
    /// `mapping[i]` = canal decodificado que va al canal de salida `i` (orden Vorbis).
    pub mapping: Vec<u8>,
}

impl OpusHead {
    /// Interpreta el paquete de identificación (RFC 7845 §5.1).
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 19 || &b[..8] != b"OpusHead" {
            return Err(err!("opus: cabecera OpusHead ausente o corta ({} bytes)", b.len()));
        }
        // Versión: el nibble alto es la versión mayor; solo se admite la 0 (0..=15).
        if b[8] >> 4 != 0 {
            return Err(err!("opus: versión de OpusHead no soportada ({})", b[8]));
        }
        let channels = b[9] as usize;
        let pre_skip = u16::from_le_bytes([b[10], b[11]]) as u64;
        let gain_q78 = i16::from_le_bytes([b[16], b[17]]);
        let family = b[18];
        if channels == 0 {
            return Err(err!("opus: 0 canales"));
        }
        let (streams, coupled, mapping) = match family {
            0 => {
                if channels > 2 {
                    return Err(err!("opus: familia 0 con {channels} canales (máx. 2)"));
                }
                (1, channels - 1, (0..channels as u8).collect())
            }
            1 => {
                if channels > 8 {
                    return Err(err!("opus: familia 1 con {channels} canales (máx. 8)"));
                }
                if b.len() < 21 + channels {
                    return Err(err!("opus: tabla de mapeo de canales truncada"));
                }
                (b[19] as usize, b[20] as usize, b[21..21 + channels].to_vec())
            }
            f => return Err(err!("opus: familia de mapeo de canales {f} no soportada (solo 0 y 1)")),
        };
        if streams == 0 || coupled > streams || streams + coupled > 255 {
            return Err(err!("opus: {streams} streams / {coupled} acoplados inválidos"));
        }
        if let Some(&m) = mapping.iter().find(|&&m| m != 255 && m as usize >= streams + coupled) {
            return Err(err!("opus: mapeo de canal {m} fuera de rango"));
        }
        Ok(OpusHead { channels, pre_skip, gain_q78, family, streams, coupled, mapping })
    }

    /// Factor lineal de la ganancia de salida: 10^(gain/(256·20)).
    pub fn gain(&self) -> f64 {
        10f64.powf(self.gain_q78 as f64 / (256.0 * 20.0))
    }
}

/// Posición en orden Vorbis (RFC 7845 §5.1.1.2) de cada canal de salida en orden WAVE.
/// Ej. 5.1: Vorbis = FL C FR RL RR LFE → WAVE = FL FR FC LFE BL BR.
fn vorbis_to_wave(channels: usize) -> &'static [usize] {
    match channels {
        1 => &[0],
        2 => &[0, 1],
        3 => &[0, 2, 1],                   // L C R → FL FR FC
        4 => &[0, 1, 2, 3],                // FL FR RL RR
        5 => &[0, 2, 1, 3, 4],             // FL C FR RL RR → FL FR FC BL BR
        6 => &[0, 2, 1, 5, 3, 4],          // + LFE
        7 => &[0, 2, 1, 6, 5, 3, 4],       // FL C FR SL SR RC LFE → FL FR FC LFE BC SL SR
        8 => &[0, 2, 1, 7, 5, 6, 3, 4],    // FL C FR SL SR RL RR LFE → FL FR FC LFE BL BR SL SR
        _ => unreachable!("canales validados en OpusHead::parse"),
    }
}

/// Tamaño de trama (RFC 6716 §3.2.1): (bytes de datos, bytes del campo).
fn frame_len(b: &[u8]) -> Option<(usize, usize)> {
    let b0 = *b.first()? as usize;
    if b0 < 252 { Some((b0, 1)) } else { Some((b0 + 4 * *b.get(1)? as usize, 2)) }
}

/// Lee un paquete auto-delimitado (RFC 6716 ap. B) al principio de `d`, lo deja en
/// `out` en formato normal (sin el campo de tamaño extra) y devuelve los bytes que ocupa.
fn self_delimited(d: &[u8], out: &mut Vec<u8>) -> Option<usize> {
    let toc = *d.first()?;
    out.clear();
    out.push(toc);
    let mut i = 1;
    let data = match toc & 3 {
        // Código 0: 1 trama; código 1: 2 tramas iguales. Solo sobra el tamaño.
        c @ (0 | 1) => {
            let (n, u) = frame_len(d.get(i..)?)?;
            i += u;
            n * (c as usize + 1)
        }
        // Código 2: N1 (también en formato normal) + N2 (sobra).
        2 => {
            let (n1, u1) = frame_len(d.get(i..)?)?;
            out.extend_from_slice(d.get(i..i + u1)?);
            i += u1;
            let (n2, u2) = frame_len(d.get(i..)?)?;
            i += u2;
            n1 + n2
        }
        // Código 3: byte de nº de tramas, longitud de relleno y M−1 tamaños (VBR) en
        // formato normal; sobra el último tamaño (VBR) o el tamaño común (CBR).
        _ => {
            let fc = *d.get(1)?;
            let m = (fc & 0x3F) as usize;
            if m == 0 {
                return None;
            }
            out.push(fc);
            i = 2;
            let mut pad = 0;
            if fc & 0x40 != 0 {
                loop {
                    let p = *d.get(i)?;
                    out.push(p);
                    i += 1;
                    pad += if p == 255 { 254 } else { p as usize };
                    if p != 255 {
                        break;
                    }
                }
            }
            let mut total = 0;
            if fc & 0x80 != 0 {
                for _ in 0..m - 1 {
                    let (n, u) = frame_len(d.get(i..)?)?;
                    out.extend_from_slice(d.get(i..i + u)?);
                    i += u;
                    total += n;
                }
                let (n, u) = frame_len(d.get(i..)?)?;
                i += u;
                total += n;
            } else {
                let (n, u) = frame_len(d.get(i..)?)?;
                i += u;
                total = n * m;
            }
            total + pad
        }
    };
    out.extend_from_slice(d.get(i..i + data)?);
    Some(i + data)
}

/// Decodificador Opus: paquete → PCM f64 entrelazado (orden WAVE) con la ganancia aplicada.
pub struct OpusDec {
    /// Un decoder por stream elemental: los `coupled` primeros estéreo, el resto mono.
    decs: Vec<OpusDecoder>,
    /// Por canal de salida (orden WAVE): canal decodificado, o 255 = silencio.
    map: Vec<u8>,
    head: OpusHead,
    gain: f64,
    bufs: Vec<Vec<f32>>,
    tmp: Vec<u8>,
}

impl OpusDec {
    pub fn new(extra_data: Option<&[u8]>) -> Result<Self> {
        let head = OpusHead::parse(extra_data.ok_or_else(|| err!("opus: falta OpusHead en extra_data"))?)?;
        let sch = |s: usize| if s < head.coupled { 2 } else { 1 };
        let decs = (0..head.streams)
            .map(|s| OpusDecoder::new(48_000, sch(s)).map_err(|e| err!("opus: {e:?}")))
            .collect::<Result<Vec<_>>>()?;
        // Orden Vorbis → WAVE permutando la tabla de mapeo (familia 0: identidad).
        let map = vorbis_to_wave(head.channels).iter().map(|&v| head.mapping[v]).collect();
        let bufs = (0..head.streams).map(|s| vec![0.0; MAX_FRAMES * sch(s)]).collect();
        Ok(OpusDec { decs, map, gain: head.gain(), head, bufs, tmp: Vec::new() })
    }

    pub fn head(&self) -> &OpusHead {
        &self.head
    }

    pub fn reset(&mut self) {
        self.decs.iter_mut().for_each(OpusDecoder::reset);
    }

    /// Decodifica un paquete y deja las muestras en `out` (reemplaza su contenido).
    /// Devuelve frames por canal.
    pub fn decode(&mut self, packet: &[u8], out: &mut Vec<f64>) -> Result<usize> {
        let ns = self.decs.len();
        let mut off = 0;
        let mut frames = None;
        for s in 0..ns {
            // Todos los streams salvo el último van auto-delimitados (RFC 7845 §5.1.1).
            let pkt = if s + 1 < ns {
                let used = self_delimited(&packet[off..], &mut self.tmp)
                    .ok_or_else(|| err!("opus: sub-paquete {s} auto-delimitado inválido"))?;
                off += used;
                &self.tmp[..]
            } else {
                &packet[off..]
            };
            let (dec, buf) = (&mut self.decs[s], &mut self.bufs[s]);
            // opus-decoder 0.1.1 puede entrar en pánico (p. ej. `1u8 << i` con i ≥ 8 en
            // celt/vq.rs:118 si hay overflow-checks): se trata como paquete corrupto y
            // se reinicia el estado en vez de tumbar el reproductor.
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dec.decode_float(pkt, buf, false)));
            let n = match r {
                Ok(r) => r.map_err(|e| err!("opus: {e:?}"))?,
                Err(_) => {
                    self.reset();
                    return Err(err!("opus: pánico del decodificador en el stream {s}"));
                }
            };
            if *frames.get_or_insert(n) != n {
                return Err(err!("opus: streams con distinta duración en un paquete"));
            }
        }
        let n = frames.unwrap_or(0);
        let c2 = 2 * self.head.coupled;
        out.clear();
        out.reserve(n * self.map.len());
        for f in 0..n {
            for &slot in &self.map {
                let slot = slot as usize;
                let v = match slot {
                    255 => 0.0,
                    _ if slot < c2 => self.bufs[slot / 2][f * 2 + slot % 2],
                    _ => self.bufs[self.head.coupled + slot - c2][f],
                };
                out.push(v as f64 * self.gain);
            }
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(ch: u8, fam: u8, extra: &[u8]) -> Vec<u8> {
        let mut b = b"OpusHead".to_vec();
        b.extend_from_slice(&[1, ch, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0x00, 0xFA, fam]);
        b.extend_from_slice(extra);
        b
    }

    #[test]
    fn parse_family0_y_ganancia() {
        let h = OpusHead::parse(&head(2, 0, &[])).unwrap();
        assert_eq!((h.channels, h.pre_skip, h.gain_q78, h.streams, h.coupled), (2, 312, -1536, 1, 1));
        // −1536/256 = −6 dB → 10^(−0,3) = 0,501187…
        assert!((h.gain() - 0.501_187_233_627_272_3).abs() < 1e-15);
    }

    #[test]
    fn parse_errores() {
        assert!(OpusHead::parse(b"OpusHea").is_err());
        assert!(OpusHead::parse(&head(3, 0, &[])).is_err());
        assert!(OpusHead::parse(&head(0, 0, &[])).is_err());
        assert!(OpusHead::parse(&head(9, 1, &[5, 4, 0, 1, 2, 3, 4, 5, 6, 7, 8])).is_err());
        assert!(OpusHead::parse(&head(6, 1, &[4, 2, 0, 4, 1])).is_err()); // tabla corta
        let e = OpusHead::parse(&head(4, 2, &[1, 1, 0, 1, 2, 3])).unwrap_err().to_string();
        assert!(e.contains("familia"), "{e}");
    }

    #[test]
    fn mapeo_51_a_wave() {
        // libopus 5.1: 4 streams, 2 acoplados, mapping Vorbis [0,4,1,2,3,5].
        let h = head(6, 1, &[4, 2, 0, 4, 1, 2, 3, 5]);
        let d = OpusDec::new(Some(&h)).unwrap();
        assert_eq!(d.head().mapping, [0, 4, 1, 2, 3, 5]);
        // FL=0, FR=1, FC=4, LFE=5, BL=2, BR=3.
        assert_eq!(d.map, [0, 1, 4, 5, 2, 3]);
    }

    #[test]
    fn auto_delimitado() {
        let mut o = Vec::new();
        // Código 0: TOC, N=3, 3 bytes; sigue el siguiente stream.
        assert_eq!(self_delimited(&[0xF8, 3, 1, 2, 3, 9, 9], &mut o), Some(5));
        assert_eq!(o, [0xF8, 1, 2, 3]);
        // Código 1: N=2 por trama → 4 bytes.
        assert_eq!(self_delimited(&[0xF9, 2, 1, 2, 3, 4, 9], &mut o), Some(6));
        assert_eq!(o, [0xF9, 1, 2, 3, 4]);
        // Código 2: N1=1 se conserva, N2=2 sobra.
        assert_eq!(self_delimited(&[0xFA, 1, 2, 7, 8, 9, 5], &mut o), Some(6));
        assert_eq!(o, [0xFA, 1, 7, 8, 9]);
        // Código 3 VBR con relleno de 1 byte, M=2: N1=1 se conserva, N2=2 sobra.
        assert_eq!(self_delimited(&[0xFB, 0xC2, 1, 1, 2, 7, 8, 9, 0, 5], &mut o), Some(9));
        assert_eq!(o, [0xFB, 0xC2, 1, 1, 7, 8, 9, 0]);
        // Código 3 CBR, M=3, N=1 → 3 bytes.
        assert_eq!(self_delimited(&[0xFB, 0x03, 1, 7, 8, 9], &mut o), Some(6));
        assert_eq!(o, [0xFB, 0x03, 7, 8, 9]);
        // Tamaño de 2 bytes: 252 + 4·1 = 256.
        let mut p = vec![0xF8, 252, 1];
        p.extend(std::iter::repeat_n(5, 256));
        assert_eq!(self_delimited(&p, &mut o), Some(259));
        assert_eq!(o.len(), 257);
        // Truncado.
        assert_eq!(self_delimited(&[0xF8, 3, 1], &mut o), None);
        assert_eq!(self_delimited(&[0xFB, 0x00], &mut o), None);
    }
}
