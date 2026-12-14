//! Tabla de contenidos (TOC) del disco, disc ID de CDDB y conversión de muestras CDDA.
//!
//! Unidades: todas las posiciones son LBA (sector lógico, 0 = inicio de la pista 1 tras el
//! pregap de 2 s). Un sector CDDA = 2352 B = 588 tramas estéreo de 16 bit a 44 100 Hz =
//! 1/75 s exacto (588 × 75 = 44 100).

/// Bytes de audio por sector (588 tramas × 2 canales × 2 B).
pub const SECTOR_BYTES: usize = 2352;
/// Tramas estéreo por sector.
pub const FRAMES_PER_SECTOR: u32 = 588;
/// Sectores por segundo.
pub const SECTORS_PER_SEC: u32 = 75;
pub const SAMPLE_RATE: u32 = 44_100;
/// Pregap de 2 s (150 sectores) entre la dirección MSF absoluta y la LBA.
pub const PREGAP: u32 = 150;
/// Hueco entre la sesión de audio y la de datos de un CD-Extra (Blue Book): 11 400 sectores
/// = 152 s (lead-out 6750 + lead-in 4500 + pregap 150).
pub const SESSION_GAP: u32 = 11_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TocTrack {
    pub number: u8,
    /// Inicio en LBA.
    pub lba: u32,
    /// `false` = pista de datos (bit 2 del campo Control).
    pub audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Toc {
    /// Pistas en orden del disco (audio y datos).
    pub tracks: Vec<TocTrack>,
    /// Inicio del lead-out (LBA): fin del disco.
    pub leadout: u32,
}

impl Toc {
    pub fn index_of(&self, n: u8) -> Option<usize> {
        self.tracks.iter().position(|t| t.number == n)
    }

    /// Sectores `[inicio, fin)` de la pista `n`; `None` si no existe o es de datos.
    ///
    /// Fin = inicio de la pista siguiente (o lead-out). Si a una pista de audio le sigue la
    /// última pista y es de datos (CD-Extra), se restan los 11 400 sectores del hueco entre
    /// sesiones: si no, se leerían 152 s de lead-out/lead-in ilegibles. Es la heurística
    /// habitual (cdparanoia); un CD «mixed mode» con datos al final en la misma sesión
    /// (raro) perdería esos 152 s finales.
    pub fn span(&self, n: u8) -> Option<(u32, u32)> {
        let i = self.index_of(n)?;
        let t = self.tracks[i];
        if !t.audio {
            return None;
        }
        let next = self.tracks.get(i + 1);
        let mut end = next.map(|x| x.lba).unwrap_or(self.leadout);
        if let Some(x) = next
            && !x.audio
            && i + 2 == self.tracks.len()
            && end >= t.lba + SESSION_GAP
        {
            end -= SESSION_GAP;
        }
        (end > t.lba).then_some((t.lba, end))
    }

    /// Duración en segundos (exacta: sectores / 75).
    pub fn duration(&self, n: u8) -> Option<f64> {
        self.span(n).map(|(a, b)| (b - a) as f64 / SECTORS_PER_SEC as f64)
    }

    pub fn audio_tracks(&self) -> impl Iterator<Item = &TocTrack> {
        self.tracks.iter().filter(|t| t.audio)
    }

    /// Disc ID de CDDB/freedb (32 bit):
    /// - `n` = Σ suma_de_dígitos(⌊offset_i / 75⌋), con offset en tramas MSF (LBA + 150);
    /// - `t` = ⌊leadout / 75⌋ − ⌊offset_1 / 75⌋ (segundos de disco);
    /// - `id = (n mod 255) << 24 | t << 8 | número_de_pistas`.
    ///
    /// Cuenta todas las pistas, también las de datos (así lo calculan los clientes CDDB).
    pub fn disc_id(&self) -> u32 {
        let Some(first) = self.tracks.first() else { return 0 };
        let n: u32 = self.tracks.iter().map(|t| digit_sum((t.lba + PREGAP) / SECTORS_PER_SEC)).sum();
        let t = ((self.leadout + PREGAP) / SECTORS_PER_SEC).saturating_sub((first.lba + PREGAP) / SECTORS_PER_SEC);
        ((n % 255) << 24) | ((t & 0xFFFF) << 8) | (self.tracks.len() as u32 & 0xFF)
    }

    /// Argumentos de `cddb query`: `discid npistas off1 … offN segundos_totales` con `+`.
    pub fn cddb_query_args(&self) -> String {
        let mut s = format!("{:08x}+{}", self.disc_id(), self.tracks.len());
        for t in &self.tracks {
            s += &format!("+{}", t.lba + PREGAP);
        }
        s += &format!("+{}", (self.leadout + PREGAP) / SECTORS_PER_SEC);
        s
    }
}

fn digit_sum(mut v: u32) -> u32 {
    let mut s = 0;
    while v > 0 {
        s += v % 10;
        v /= 10;
    }
    s
}

/// MSF (minuto, segundo, trama) absoluta → LBA. Saturante: MSF < 00:02:00 → 0.
pub fn msf_to_lba(m: u8, s: u8, f: u8) -> u32 {
    ((m as u32 * 60 + s as u32) * SECTORS_PER_SEC + f as u32).saturating_sub(PREGAP)
}

/// PCM CDDA (16 bit con signo, little-endian, L/R entrelazado) → `f64` en [-1, 1).
/// Añade `bytes.len() / 2` muestras a `out`; un byte suelto final se ignora.
pub fn cdda_to_f64(bytes: &[u8], out: &mut Vec<f64>) {
    out.extend(bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f64 / 32768.0));
}
