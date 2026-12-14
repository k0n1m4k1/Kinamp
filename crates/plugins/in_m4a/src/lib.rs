//! Plugin de entrada MPEG-4 audio (Symphonia): AAC-LC y ALAC en contenedor
//! MP4/M4A, y AAC en bruto (ADTS). Sin HE-AAC (SBR/PS): Symphonia no lo implementa,
//! esos ficheros suenan solo con la banda base (≈ mitad superior del espectro ausente).

use std::sync::Arc;

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use in_symphonia_common::{SymphoniaInput, Trim};
use kinamp_core::InputPlugin;

fn magic(h: &[u8]) -> bool {
    // MP4: caja `ftyp` en el byte 4. ADTS: sincronía 0xFFF con layer = 00.
    (h.len() >= 8 && &h[4..8] == b"ftyp") || (h.len() >= 2 && h[0] == 0xFF && (h[1] & 0xF6) == 0xF0)
}

pub fn plugin() -> Arc<dyn InputPlugin> {
    SymphoniaInput { id: "in_m4a", name: "MPEG-4 audio (AAC/ALAC, M4A)", extensions: &["m4a", "m4b", "mp4", "aac"], magic, codec: "AAC", trim: Some(gapless) }
        .into_plugin()
}

// ---------------------------------------------------------------- gapless MP4

/// Cajas hijas de `data` (cabecera de 8 bytes; tamaño 1 = 64 bits; 0 = hasta el final).
fn boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut v = Vec::new();
    let mut i = 0usize;
    while i + 8 <= data.len() {
        let mut size = u32::from_be_bytes(data[i..i + 4].try_into().unwrap()) as u64;
        let typ: [u8; 4] = data[i + 4..i + 8].try_into().unwrap();
        let mut hdr = 8usize;
        if size == 1 && i + 16 <= data.len() {
            size = u64::from_be_bytes(data[i + 8..i + 16].try_into().unwrap());
            hdr = 16;
        } else if size == 0 {
            size = (data.len() - i) as u64;
        }
        if size < hdr as u64 || i as u64 + size > data.len() as u64 {
            break;
        }
        v.push((typ, &data[i + hdr..i + size as usize]));
        i += size as usize;
    }
    v
}

fn child<'a>(data: &'a [u8], t: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).into_iter().find(|(ty, _)| ty == t).map(|(_, b)| b)
}

fn be32(b: &[u8], o: usize) -> Option<u64> {
    b.get(o..o + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()) as u64)
}
fn be64(b: &[u8], o: usize) -> Option<u64> {
    b.get(o..o + 8).map(|x| u64::from_be_bytes(x.try_into().unwrap()))
}

/// Escala de tiempo de `mvhd`/`mdhd` (versión 0: 32 bits; 1: 64 bits en las fechas).
fn timescale(full: &[u8]) -> Option<u64> {
    if *full.first()? == 1 { be32(full, 20) } else { be32(full, 12) }
}

/// Lee `moov` sin cargar `mdat` (los audiolibros .m4b pueden pesar cientos de MB).
fn read_moov(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    while pos + 8 <= len {
        let mut h = [0u8; 16];
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes(h[0..4].try_into().unwrap()) as u64;
        let mut hdr = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().unwrap());
            hdr = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < hdr {
            return None;
        }
        if &h[4..8] == b"moov" {
            // Límite de 64 MiB: un moov mayor no es un fichero de audio razonable.
            if size > 64 << 20 {
                return None;
            }
            let mut b = vec![0u8; (size - hdr) as usize];
            f.read_exact(&mut b).ok()?;
            return Some(b);
        }
        pos += size;
    }
    None
}

/// `iTunSMPB` (Apple): " 00000000 DDDDDDDD PPPPPPPP NNNNNNNNNNNNNNNN ..." en hex:
/// priming, padding y muestras originales.
fn itunsmpb(moov: &[u8]) -> Option<(u64, u64)> {
    let k = moov.windows(8).position(|w| w == b"iTunSMPB")?;
    let rest = &moov[k..];
    let d = rest.windows(4).position(|w| w == b"data")?;
    let txt = std::str::from_utf8(rest.get(d + 12..(d + 12 + 120).min(rest.len()))?).ok()?;
    let f: Vec<u64> = txt.split_whitespace().take(4).filter_map(|x| u64::from_str_radix(x, 16).ok()).collect();
    (f.len() == 4).then(|| (f[1], f[3]))
}

/// Recorte gapless: `iTunSMPB` si existe; si no, la lista de edición `elst` de la
/// primera pista de sonido (media_time = priming; segment_duration = duración).
pub fn gapless(path: &Path) -> Option<Trim> {
    let moov = read_moov(path)?;
    let movie_ts = timescale(child(&moov, b"mvhd")?)? as f64;
    for (t, trak) in boxes(&moov) {
        if &t != b"trak" {
            continue;
        }
        let mdia = child(trak, b"mdia")?;
        let hdlr = child(mdia, b"hdlr")?;
        if hdlr.get(8..12) != Some(b"soun") {
            continue;
        }
        let media_ts = timescale(child(mdia, b"mdhd")?)? as f64;
        if let Some((delay, n)) = itunsmpb(&moov) {
            return Some(Trim { delay_s: delay as f64 / media_ts, dur_s: Some(n as f64 / media_ts) });
        }
        let elst = child(child(trak, b"edts")?, b"elst")?;
        let v1 = *elst.first()? == 1;
        let n = be32(elst, 4)? as usize;
        let mut o = 8;
        for _ in 0..n {
            let (dur, mt) = if v1 { (be64(elst, o)?, be64(elst, o + 8)? as i64) } else { (be32(elst, o)?, be32(elst, o + 4)? as u32 as i32 as i64) };
            o += if v1 { 20 } else { 12 };
            if mt >= 0 {
                return Some(Trim { delay_s: mt as f64 / media_ts, dur_s: (dur > 0).then(|| dur as f64 / movie_ts) });
            }
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::magic;

    #[test]
    fn recognizes_headers() {
        assert!(magic(b"\0\0\0\x20ftypM4A \0\0\0\0"));
        assert!(magic(&[0xFF, 0xF1, 0x50, 0x80]));
        assert!(!magic(&[0xFF, 0xFB, 0x90, 0x00])); // MP3 (layer III)
        assert!(!magic(b"RIFF\0\0\0\0WAVE"));
    }
}

kinamp_core::export_plugins!(input: plugin());
