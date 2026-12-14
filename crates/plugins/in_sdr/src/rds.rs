//! RDS (EN 50067 / IEC 62106): subportadora de 57 kHz, BPSK bifase a 1187,5 bit/s,
//! bloques de 26 bits (16 de datos + 10 de control con palabra de desplazamiento) y grupos
//! de 4 bloques. Decodifica PI, PTY, PS (0A/0B), RadioText (2A/2B) y RadioText+ (ODA
//! 0x4BD7 anunciada en el grupo 3A).
//!
//! Tablas de caracteres, PTY y diseño de RT+ contrastados con redsea (windytan/redsea,
//! `src/text/rdsstring.cc`, `src/tables.cc`, `src/station.cc`, licencia ISC/MIT-like).

use crate::dsp::{Decim, kaiser_lp, ntaps};
use std::f64::consts::PI;

// ------------------------------------------------------------------ codificación

pub mod coding {
    /// g(x) = x¹⁰ + x⁸ + x⁷ + x⁵ + x⁴ + x³ + 1.
    pub const POLY: u32 = 0x5B9;
    /// Palabras de desplazamiento A, B, C, C', D (IEC 62106 tabla B.1).
    pub const OFFSETS: [u32; 5] = [0x0FC, 0x198, 0x168, 0x350, 0x1B4];
    pub const A: usize = 0;
    pub const B: usize = 1;
    pub const C: usize = 2;
    pub const CP: usize = 3;
    pub const D: usize = 4;

    /// Resto de `v` (≤ 26 bits) módulo g(x).
    pub fn rem(mut v: u32) -> u32 {
        for bit in (10..26).rev() {
            if v & (1 << bit) != 0 {
                v ^= POLY << (bit - 10);
            }
        }
        v & 0x3FF
    }

    /// Bloque transmitido: datos·x¹⁰ + (datos·x¹⁰ mod g) ⊕ desplazamiento.
    pub fn encode(data: u16, offset: usize) -> u32 {
        let m = (data as u32) << 10;
        m | (rem(m) ^ OFFSETS[offset])
    }

    /// Síndrome con respecto al desplazamiento `offset` (0 = bloque válido).
    pub fn syndrome(block: u32, offset: usize) -> u32 {
        rem(block & 0x3FF_FFFF) ^ OFFSETS[offset]
    }
}

/// Patrones de error corregibles (ráfagas de 1 y 2 bits) indexados por su síndrome.
/// Con 2 bits el riesgo de corrección falsa es bajo; más bits (el código admite 5) subiría
/// los falsos positivos.
fn burst_table() -> Vec<(u32, u32)> {
    let mut v = Vec::new();
    for p in 0..26 {
        v.push((coding::rem(1 << p), 1 << p));
        if p < 25 {
            v.push((coding::rem(3 << p), 3 << p));
        }
    }
    v
}

// ------------------------------------------------------------------ juego de caracteres

/// EN 50067 anexo E (tabla G0), 0x20–0xFF. Igual que redsea `codetable_G0`.
const G0_HIGH: [char; 128] = [
    'á', 'à', 'é', 'è', 'í', 'ì', 'ó', 'ò', 'ú', 'ù', 'Ñ', 'Ç', 'Ş', 'β', '¡', 'Ĳ', //
    'â', 'ä', 'ê', 'ë', 'î', 'ï', 'ô', 'ö', 'û', 'ü', 'ñ', 'ç', 'ş', 'ǧ', 'ı', 'ĳ', //
    'ª', 'α', '©', '‰', 'Ǧ', 'ě', 'ň', 'ő', 'π', '€', '£', '$', '←', '↑', '→', '↓', //
    'º', '¹', '²', '³', '±', 'İ', 'ń', 'ű', 'µ', '¿', '÷', '°', '¼', '½', '¾', '§', //
    'Á', 'À', 'É', 'È', 'Í', 'Ì', 'Ó', 'Ò', 'Ú', 'Ù', 'Ř', 'Č', 'Š', 'Ž', 'Ð', 'Ŀ', //
    'Â', 'Ä', 'Ê', 'Ë', 'Î', 'Ï', 'Ô', 'Ö', 'Û', 'Ü', 'ř', 'č', 'š', 'ž', 'đ', 'ŀ', //
    'Ã', 'Å', 'Æ', 'Œ', 'ŷ', 'Ý', 'Õ', 'Ø', 'Þ', 'Ŋ', 'Ŕ', 'Ć', 'Ś', 'Ź', 'Ŧ', 'ð', //
    'ã', 'å', 'æ', 'œ', 'ŵ', 'ý', 'õ', 'ø', 'þ', 'ŋ', 'ŕ', 'ć', 'ś', 'ź', 'ŧ', ' ', //
];

pub fn rds_char(b: u8) -> char {
    match b {
        0x24 => '¤',
        0x5E => '―',
        0x60 => '‖',
        0x7E => '¯',
        0x7F => ' ',
        0x20..=0x7D => b as char,
        0x80..=0xFF => G0_HIGH[(b - 0x80) as usize],
        _ => ' ',
    }
}

fn decode_text(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| rds_char(b)).collect::<String>()
}

/// Tipos de programa (RDS europeo), EN 50067 anexo F.
pub const PTY_ES: [&str; 32] = [
    "", "Noticias", "Actualidad", "Información", "Deportes", "Educación", "Drama", "Cultura", "Ciencia", "Variado", "Pop",
    "Rock", "Música ligera", "Clásica ligera", "Clásica", "Otra música", "Meteorología", "Economía", "Infantil",
    "Sociedad", "Religión", "Participación", "Viajes", "Ocio", "Jazz", "Country", "Música nacional", "Oldies", "Folk",
    "Documental", "Prueba de alarma", "Alarma",
];

// ------------------------------------------------------------------ datos decodificados

/// Etiqueta RT+ (tipo de contenido, inicio y longitud dentro del RadioText).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtpTag {
    pub kind: u8,
    pub start: u8,
    pub len: u8,
}

#[derive(Debug, Clone, Default)]
pub struct RdsData {
    pub pi: Option<u16>,
    pub pty: Option<u8>,
    /// Nombre de la emisora confirmado (dos recepciones completas iguales seguidas).
    pub ps: Option<String>,
    /// Último RadioText completo.
    pub rt: Option<String>,
    /// Artista y título por RT+ (referidos al `rt` actual).
    pub artist: Option<String>,
    pub title: Option<String>,
    /// Bloques válidos / recibidos (calidad de la recepción).
    pub blocks_ok: u64,
    pub blocks: u64,
}

impl RdsData {
    /// Texto para mostrar como título en vivo: «Artista - Título» (RT+) o el RadioText.
    pub fn live_title(&self) -> Option<String> {
        match (&self.artist, &self.title) {
            (Some(a), Some(t)) => Some(format!("{a} - {t}")),
            (None, Some(t)) => Some(t.clone()),
            _ => self.rt.clone(),
        }
    }
}

/// Decodificador de grupos (independiente de la demodulación, para tests).
pub struct GroupDecoder {
    pub data: RdsData,
    ps_buf: [u8; 8],
    ps_mask: u8,
    ps_last: Option<[u8; 8]>,
    rt_buf: [u8; 64],
    rt_mask: u16,
    rt_ab: Option<bool>,
    rt_len: Option<usize>,
    rtp_group: Option<u8>,
    rtp_tags: Vec<RtpTag>,
    pub changed: bool,
}

impl Default for GroupDecoder {
    fn default() -> Self {
        GroupDecoder {
            data: RdsData::default(),
            ps_buf: [b' '; 8],
            ps_mask: 0,
            ps_last: None,
            rt_buf: [b' '; 64],
            rt_mask: 0,
            rt_ab: None,
            rt_len: None,
            rtp_group: None,
            rtp_tags: Vec::new(),
            changed: false,
        }
    }
}

impl GroupDecoder {
    /// Grupo con bloques A–D (`None` = bloque no recibido o incorregible).
    pub fn group(&mut self, b: [Option<u16>; 4]) {
        if let Some(pi) = b[0] {
            self.set_pi(pi);
        }
        let Some(bb) = b[1] else { return };
        let gtype = (bb >> 12) as u8;
        let version_b = bb & 0x0800 != 0;
        if version_b && let Some(pi) = b[2] {
            self.set_pi(pi);
        }
        let pty = ((bb >> 5) & 0x1F) as u8;
        if self.data.pty != Some(pty) {
            self.data.pty = Some(pty);
            self.changed = true;
        }
        let code = gtype << 1 | version_b as u8;
        match (gtype, version_b) {
            (0, _) => {
                let Some(d) = b[3] else { return };
                let seg = (bb & 3) as usize;
                self.ps_buf[seg * 2] = (d >> 8) as u8;
                self.ps_buf[seg * 2 + 1] = d as u8;
                self.ps_mask |= 1 << seg;
                if self.ps_mask == 0xF {
                    self.ps_mask = 0;
                    if self.ps_last == Some(self.ps_buf) {
                        let s = decode_text(&self.ps_buf).trim().to_string();
                        if !s.is_empty() && self.data.ps.as_deref() != Some(&s) {
                            self.data.ps = Some(s);
                            self.changed = true;
                        }
                    }
                    self.ps_last = Some(self.ps_buf);
                }
            }
            (2, _) => {
                let ab = bb & 0x10 != 0;
                if self.rt_ab.is_some_and(|x| x != ab) {
                    self.rt_buf = [b' '; 64];
                    self.rt_mask = 0;
                    self.rt_len = None;
                }
                self.rt_ab = Some(ab);
                let seg = (bb & 0xF) as usize;
                let chars: Vec<u8> = if !version_b {
                    let (Some(c), Some(d)) = (b[2], b[3]) else { return };
                    vec![(c >> 8) as u8, c as u8, (d >> 8) as u8, d as u8]
                } else {
                    let Some(d) = b[3] else { return };
                    vec![(d >> 8) as u8, d as u8]
                };
                let base = seg * chars.len();
                for (k, &ch) in chars.iter().enumerate() {
                    if base + k < 64 {
                        self.rt_buf[base + k] = ch;
                        if ch == 0x0D {
                            self.rt_len = Some(base + k);
                        }
                    }
                }
                self.rt_mask |= 1 << seg;
                // Completo: todos los segmentos hasta el fin de texto (o los 16 / 32 caracteres).
                let per = chars.len();
                let need = match self.rt_len {
                    Some(l) => l / per + 1,
                    None => 16,
                };
                let mask: u16 = if need >= 16 { 0xFFFF } else { (1u16 << need) - 1 };
                if self.rt_mask & mask == mask {
                    let len = self.rt_len.unwrap_or(if version_b { 32 } else { 64 });
                    let s = decode_text(&self.rt_buf[..len]).trim().to_string();
                    if !s.is_empty() && self.data.rt.as_deref() != Some(&s) {
                        self.data.rt = Some(s);
                        self.data.artist = None;
                        self.data.title = None;
                        self.apply_rtplus();
                        self.changed = true;
                    }
                }
            }
            (3, false) => {
                // ODA: tipo de grupo de la aplicación en B (5 bits), AID en D.
                let (Some(d), app) = (b[3], (bb & 0x1F) as u8) else { return };
                if d == 0x4BD7 {
                    self.rtp_group = Some(app);
                }
            }
            _ if self.rtp_group == Some(code) => {
                let (Some(c), Some(d)) = (b[2], b[3]) else { return };
                // 37 bits: B[4:0] C D (redsea parseRadioTextPlus).
                let bits: u64 = ((bb as u64 & 0x1F) << 32) | ((c as u64) << 16) | d as u64;
                let f = |hi: u32, n: u32| ((bits >> (hi + 1 - n)) & ((1 << n) - 1)) as u8;
                let tags = [
                    RtpTag { kind: f(34, 6), start: f(28, 6), len: f(22, 6) + 1 },
                    RtpTag { kind: f(16, 6), start: f(10, 6), len: f(4, 5) + 1 },
                ];
                self.rtp_tags = tags.into_iter().filter(|t| t.kind != 0).collect();
                self.apply_rtplus();
            }
            _ => {}
        }
    }

    fn set_pi(&mut self, pi: u16) {
        if self.data.pi != Some(pi) {
            if self.data.pi.is_some() {
                // Otra emisora (multitrayecto o cambio de frecuencia): datos nuevos.
                *self = GroupDecoder { data: RdsData { blocks_ok: self.data.blocks_ok, blocks: self.data.blocks, ..Default::default() }, ..Default::default() };
            }
            self.data.pi = Some(pi);
            self.changed = true;
        }
    }

    /// Extrae artista/título del RadioText actual con las etiquetas RT+.
    fn apply_rtplus(&mut self) {
        let Some(rt) = self.data.rt.clone() else { return };
        // Las posiciones RT+ son de caracteres del RadioText sin recortar.
        let raw: Vec<char> = decode_text(&self.rt_buf[..self.rt_len.unwrap_or(64)]).chars().collect();
        let _ = rt;
        let (mut artist, mut title) = (None, None);
        for t in &self.rtp_tags {
            let (s, e) = (t.start as usize, t.start as usize + t.len as usize);
            if e > raw.len() {
                continue;
            }
            let v: String = raw[s..e].iter().collect::<String>().trim().to_string();
            if v.is_empty() {
                continue;
            }
            match t.kind {
                1 => title = Some(v),
                4 | 9 => artist = Some(v),
                _ => {}
            }
        }
        if (artist.is_some() || title.is_some()) && (self.data.artist != artist || self.data.title != title) {
            self.data.artist = artist;
            self.data.title = title;
            self.changed = true;
        }
    }
}

// ------------------------------------------------------------------ sincronía de bloques

pub struct BlockSync {
    reg: u32,
    nbits: u64,
    synced: bool,
    /// Índice esperado del próximo bloque (0..4) y bits que faltan para completarlo.
    slot: usize,
    left: u32,
    group: [Option<u16>; 4],
    cands: Vec<(u64, usize)>,
    recent: u32,
    bursts: Vec<(u32, u32)>,
}

impl Default for BlockSync {
    fn default() -> Self {
        BlockSync { reg: 0, nbits: 0, synced: false, slot: 0, left: 0, group: [None; 4], cands: Vec::new(), recent: 0, bursts: burst_table() }
    }
}

fn slot_of(offset: usize) -> usize {
    match offset {
        coding::A => 0,
        coding::B => 1,
        coding::C | coding::CP => 2,
        _ => 3,
    }
}

impl BlockSync {
    pub fn synced(&self) -> bool {
        self.synced
    }

    /// Añade un bit; entrega grupos completos al decodificador.
    pub fn push(&mut self, bit: bool, dec: &mut GroupDecoder) {
        self.reg = ((self.reg << 1) | bit as u32) & 0x3FF_FFFF;
        self.nbits += 1;
        if !self.synced {
            if self.nbits < 26 {
                return;
            }
            for off in 0..5 {
                if coding::syndrome(self.reg, off) == 0 {
                    let s = slot_of(off);
                    // ¿Otro bloque válido a 26·k bits con el orden de ranura correcto?
                    let hit = self.cands.iter().any(|&(p, s0)| {
                        let d = self.nbits - p;
                        d.is_multiple_of(26) && d / 26 <= 4 && (s0 + (d / 26) as usize) % 4 == s
                    });
                    self.cands.push((self.nbits, s));
                    if hit {
                        self.synced = true;
                        self.recent = 0;
                        self.group = [None; 4];
                        self.group[s] = Some((self.reg >> 10) as u16);
                        self.slot = (s + 1) % 4;
                        self.left = 26;
                        if s == 3 {
                            self.flush(dec);
                        }
                        self.cands.clear();
                        return;
                    }
                }
            }
            self.cands.retain(|&(p, _)| self.nbits - p <= 4 * 26);
            return;
        }
        self.left -= 1;
        if self.left > 0 {
            return;
        }
        self.left = 26;
        let slot = self.slot;
        let offs: &[usize] = match slot {
            0 => &[coding::A],
            1 => &[coding::B],
            2 => &[coding::C, coding::CP],
            _ => &[coding::D],
        };
        let mut val = None;
        for &o in offs {
            let s = coding::syndrome(self.reg, o);
            if s == 0 {
                val = Some((self.reg >> 10) as u16);
                break;
            }
            if let Some(&(_, e)) = self.bursts.iter().find(|(sy, _)| *sy == s) {
                val = Some(((self.reg ^ e) >> 10) as u16);
                break;
            }
        }
        dec.data.blocks += 1;
        self.recent = (self.recent << 1) | val.is_none() as u32;
        if val.is_some() {
            dec.data.blocks_ok += 1;
        }
        self.group[slot] = val;
        self.slot = (slot + 1) % 4;
        if slot == 3 {
            self.flush(dec);
        }
        // Pérdida de sincronía: ≥ 12 bloques erróneos de los últimos 20.
        if (self.recent & 0xFFFFF).count_ones() >= 12 {
            self.synced = false;
            self.cands.clear();
            self.recent = 0;
        }
    }

    fn flush(&mut self, dec: &mut GroupDecoder) {
        dec.group(self.group);
        self.group = [None; 4];
    }
}

// ------------------------------------------------------------------ demodulación

/// Demodulador RDS a partir del MPX (tasa `fs1`) y la fase del piloto.
pub struct RdsDemod {
    fs1: f64,
    nco: f64,
    nco_step: f64,
    d1i: Decim,
    d1q: Decim,
    d2i: Decim,
    d2q: Decim,
    bi: Vec<f32>,
    bq: Vec<f32>,
    ci: Vec<f32>,
    cq: Vec<f32>,
    xi: Vec<f32>,
    xq: Vec<f32>,
    // Costas (BPSK)
    th: f64,
    fr: f64,
    ca: f64,
    cb: f64,
    agc: f64,
    // bifase + reloj
    hist: Vec<f64>,
    hpos: usize,
    half: usize,
    sum_new: f64,
    sum_old: f64,
    bph: f64,
    bstep: f64,
    energy: Vec<f64>,
    target: f64,
    prev_frac: f64,
    last_bit: bool,
    pub sync: BlockSync,
    pub dec: GroupDecoder,
}

const NBINS: usize = 16;

impl RdsDemod {
    pub fn new(fs1: f64) -> Self {
        let fs_mid = fs1 / 4.0;
        let fs_r = fs_mid / 5.0;
        // Etapa 1: ÷4, pasa ±4 kHz, rechaza lo que se pliega sobre ±4 kHz (≥ fs_mid − 4 kHz).
        let h1 = kaiser_lp(fs_mid / 2.0, fs1, ntaps(60.0, fs_mid - 8e3, fs1), 60.0);
        // Etapa 2: ÷5, pasa ±2,4 kHz (espectro RDS), rechaza desde 4 kHz (borde de L−R a 53 kHz).
        let h2 = kaiser_lp(3.2e3, fs_mid, ntaps(50.0, 1.6e3, fs_mid), 50.0);
        let sps = fs_r / 1187.5;
        let half = (sps / 2.0).round() as usize;
        // Costas: ancho de lazo ≈ 15 Hz, ζ = 0,707 (ganancia del detector ≈ 1 tras el AGC).
        let wn = 2.0 * PI * 15.0 / fs_r;
        RdsDemod {
            fs1,
            nco: 0.0,
            nco_step: 2.0 * PI * 57e3 / fs1,
            d1i: Decim::new(h1.clone(), 4),
            d1q: Decim::new(h1, 4),
            d2i: Decim::new(h2.clone(), 5),
            d2q: Decim::new(h2, 5),
            bi: Vec::new(),
            bq: Vec::new(),
            ci: Vec::new(),
            cq: Vec::new(),
            xi: Vec::new(),
            xq: Vec::new(),
            th: 0.0,
            fr: 0.0,
            ca: 2.0 * 0.707 * wn,
            cb: wn * wn,
            agc: 1e-3,
            hist: vec![0.0; 2 * half],
            hpos: 0,
            half,
            sum_new: 0.0,
            sum_old: 0.0,
            bph: 0.0,
            bstep: 1187.5 / fs_r,
            energy: vec![0.0; NBINS],
            target: 0.5,
            prev_frac: 0.0,
            last_bit: false,
            sync: BlockSync::default(),
            dec: GroupDecoder::default(),
        }
    }

    pub fn fs1(&self) -> f64 {
        self.fs1
    }

    /// Mezcla a banda base un bloque de MPX. `phase3[k]` = 3·fase del piloto si está enganchado.
    pub fn push(&mut self, mpx: &[f32], pilot_phase: &[f64], locked: bool) {
        self.xi.clear();
        self.xq.clear();
        for (k, &m) in mpx.iter().enumerate() {
            let ph = if locked {
                // Portadora = 3.er armónico del piloto (fase arbitraria: el Costas la resuelve).
                self.nco = 3.0 * pilot_phase[k];
                self.nco
            } else {
                self.nco = (self.nco + self.nco_step) % (2.0 * PI);
                self.nco
            };
            let (s, c) = ph.sin_cos();
            self.xi.push(m * c as f32);
            self.xq.push(-m * s as f32);
        }
        self.bi.clear();
        self.bq.clear();
        self.d1i.run(&self.xi, &mut self.bi);
        self.d1q.run(&self.xq, &mut self.bq);
        self.ci.clear();
        self.cq.clear();
        self.d2i.run(&self.bi, &mut self.ci);
        self.d2q.run(&self.bq, &mut self.cq);
        for k in 0..self.ci.len() {
            let (i, q) = (self.ci[k] as f64, self.cq[k] as f64);
            self.symbol_sample(i, q);
        }
    }

    fn symbol_sample(&mut self, i: f64, q: f64) {
        // AGC lento (τ ≈ 0,1 s) para que la ganancia del Costas no dependa del nivel.
        let p = i * i + q * q;
        self.agc += (p - self.agc) * 0.0005;
        let g = 1.0 / (self.agc.sqrt() + 1e-12);
        let (s, c) = self.th.sin_cos();
        let re = (i * c + q * s) * g;
        let im = (q * c - i * s) * g;
        let err = (re * im).clamp(-1.0, 1.0);
        self.fr = (self.fr + self.cb * err).clamp(-0.02, 0.02);
        self.th = (self.th + self.fr + self.ca * err) % (2.0 * PI);
        // Filtro adaptado bifase: suma de la mitad reciente − mitad anterior.
        let h = self.half;
        let old_half = self.hist[(self.hpos + h) % (2 * h)];
        let oldest = self.hist[self.hpos];
        self.sum_new += re - old_half;
        self.sum_old += old_half - oldest;
        self.hist[self.hpos] = re;
        self.hpos = (self.hpos + 1) % (2 * h);
        let y = self.sum_new - self.sum_old;
        // Reloj de bit: energía media por fase; se muestrea en la fase de máxima energía.
        self.bph += self.bstep;
        let frac = self.bph.fract();
        let bin = ((frac * NBINS as f64) as usize).min(NBINS - 1);
        self.energy[bin] = self.energy[bin] * 0.995 + y * y * 0.005;
        let crossed = if self.prev_frac <= frac { self.prev_frac < self.target && frac >= self.target } else { self.prev_frac < self.target || frac >= self.target };
        self.prev_frac = frac;
        if crossed {
            let best = (0..NBINS).max_by(|&a, &b| self.energy[a].total_cmp(&self.energy[b])).unwrap_or(0);
            let tgt = (best as f64 + 0.5) / NBINS as f64;
            // Mueve el objetivo poco a poco (evita saltar un bit entero de golpe).
            let mut d = tgt - self.target;
            if d > 0.5 {
                d -= 1.0;
            } else if d < -0.5 {
                d += 1.0;
            }
            self.target = (self.target + d.clamp(-0.1, 0.1)).rem_euclid(1.0);
            let b = y > 0.0;
            // Decodificación diferencial: el bit es el cambio de polaridad.
            let bit = b != self.last_bit;
            self.last_bit = b;
            self.sync.push(bit, &mut self.dec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Matriz de comprobación de redsea (`block_sync.cc`, EN 50067 B.1.1).
    const H: [u32; 26] = [
        0b1000000000, 0b0100000000, 0b0010000000, 0b0001000000, 0b0000100000, 0b0000010000, 0b0000001000, 0b0000000100,
        0b0000000010, 0b0000000001, 0b1011011100, 0b0101101110, 0b0010110111, 0b1010000111, 0b1110011111, 0b1100010011,
        0b1101010101, 0b1101110110, 0b0110111011, 0b1000000001, 0b1111011100, 0b0111101110, 0b0011110111, 0b1010100111,
        0b1110001111, 0b1100011011,
    ];

    /// Síndrome a la manera de redsea: fila k de H para el bit 25 − k (MSB primero).
    fn redsea_syndrome(block: u32) -> u32 {
        let mut s = 0;
        for (k, row) in H.iter().enumerate() {
            if block & (1 << (25 - k)) != 0 {
                s ^= row;
            }
        }
        s
    }

    #[test]
    fn encoder_matches_iec_syndromes() {
        // Síndromes de la tabla B.1 (A, B, C, C', D) según redsea.
        let expect = [0x3D8, 0x3D4, 0x25C, 0x3CC, 0x258];
        for (off, &e) in expect.iter().enumerate() {
            for data in [0u16, 1, 0x1234, 0xE2C5, 0xFFFF] {
                let b = coding::encode(data, off);
                assert_eq!(redsea_syndrome(b), e, "offset {off} data {data:04X}");
                assert_eq!(coding::syndrome(b, off), 0);
            }
        }
    }

    #[test]
    fn burst_errors_corrected() {
        let t = burst_table();
        let b = coding::encode(0xBEEF, coding::B);
        for &(_, e) in &t {
            let s = coding::syndrome(b ^ e, coding::B);
            let (_, fix) = t.iter().find(|(sy, _)| *sy == s).expect("corregible");
            assert_eq!((b ^ e ^ fix) >> 10, 0xBEEF);
        }
        // Síndromes distintos para las 51 ráfagas (sin ambigüedad).
        let mut sy: Vec<u32> = t.iter().map(|x| x.0).collect();
        sy.sort();
        sy.dedup();
        assert_eq!(sy.len(), t.len());
    }

    #[test]
    fn charset_spanish() {
        let s = decode_text(&[0x8E, 0x48, 0x6F, 0x6C, 0x61, 0x21, 0x20, 0xB9, 0x9A, 0x80, 0x82, 0x84, 0x86, 0x88, 0x99, 0x3F]);
        assert_eq!(s, "¡Hola! ¿ñáéíóúü?");
        assert_eq!(rds_char(0x24), '¤');
        assert_eq!(rds_char(0xAB), '$');
    }

    fn blocks(g: [u16; 4], ver_b: bool) -> Vec<bool> {
        let offs = [coding::A, coding::B, if ver_b { coding::CP } else { coding::C }, coding::D];
        let mut v = Vec::new();
        for (d, o) in g.iter().zip(offs) {
            let b = coding::encode(*d, o);
            for k in (0..26).rev() {
                v.push(b & (1 << k) != 0);
            }
        }
        v
    }

    #[test]
    fn groups_ps_rt_rtplus() {
        let pi = 0xE2C5u16;
        let pty = 10u16;
        let mut bits = vec![true, false, true, true, false]; // basura antes de sincronizar
        let ps = b"LOS40   ";
        let rt = b"Rosal\x84a - Despech\x80\x0D";
        for _rep in 0..2 {
            for seg in 0..4u16 {
                let b = (pty << 5) | seg; // grupo 0A
                bits.extend(blocks([pi, b, 0, u16::from_be_bytes([ps[seg as usize * 2], ps[seg as usize * 2 + 1]])], false));
            }
        }
        // 3A anuncia RT+ en el grupo 11A (código 22).
        bits.extend(blocks([pi, (3 << 12) | (pty << 5) | 22, 0, 0x4BD7], false));
        let mut rtb = rt.to_vec();
        rtb.resize(rtb.len().div_ceil(4) * 4, b' ');
        for seg in 0..rtb.len() / 4 {
            let s = &rtb[seg * 4..seg * 4 + 4];
            bits.extend(blocks([pi, (2 << 12) | (pty << 5) | seg as u16, u16::from_be_bytes([s[0], s[1]]), u16::from_be_bytes([s[2], s[3]])], false));
        }
        // RT+: artista (4) en 0..7, título (1) en 10..18.
        let tag = |kind: u64, start: u64, len: u64, lb: u32| (kind << (6 + lb)) | (start << lb) | (len - 1);
        let bits37: u64 = (tag(4, 0, 7, 6) << 17) | tag(1, 10, 8, 5);
        let (b5, c, d) = ((bits37 >> 32) as u16 & 0x1F, (bits37 >> 16) as u16, bits37 as u16);
        bits.extend(blocks([pi, (11 << 12) | (pty << 5) | b5, c, d], false));
        let mut sync = BlockSync::default();
        let mut dec = GroupDecoder::default();
        for b in bits {
            sync.push(b, &mut dec);
        }
        let d = &dec.data;
        assert_eq!(d.pi, Some(pi));
        assert_eq!(d.pty, Some(10));
        assert_eq!(d.ps.as_deref(), Some("LOS40"));
        assert_eq!(d.rt.as_deref(), Some("Rosalía - Despechá"));
        assert_eq!(d.artist.as_deref(), Some("Rosalía"));
        assert_eq!(d.title.as_deref(), Some("Despechá"));
        assert_eq!(d.live_title().as_deref(), Some("Rosalía - Despechá"));
    }
}
