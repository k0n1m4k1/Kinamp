//! Conversor DLS nivel 1 (p. ej. `gm.dls`, el banco del "Microsoft GS Wavetable
//! Synth" de Windows) → SoundFont 2.01 en memoria, para cargarlo en rustysynth.
//!
//! Correspondencia:
//! - Instrumento DLS → instrumento SF2 + preset (programa; banco = MSB de `ulBank`;
//!   percusión → banco 128).
//! - Región → zona: `keyRange`, `velRange`, raíz (`overridingRootKey`), afinación fina,
//!   atenuación, bucle (`sampleModes`, offsets de bucle respecto a la muestra) y grupo
//!   exclusivo (`usKeyGroup`).
//! - Articulación `art1` (instrumento, sobrescrita por la de región): EG1 (ataque,
//!   caída, sostenimiento, relevo), atenuación, panorama, afinación y tecla→caída.
//!   Los tiempos DLS y SF2 usan la misma unidad (timecents absolutos).
//! - NO se traducen: LFO, EG2 (envolvente de modulación) ni conexiones con
//!   controladores; el SF2 resultante usa los moduladores por defecto de SF2
//!   (velocidad→atenuación, CC1→vibrato, CC7/CC10/CC11, CC91/CC93).
//! - Muestras PCM de 8 o 16 bits mono; 8 bits se amplían a 16.

use std::collections::HashMap;

fn u16le(d: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([d[i], d[i + 1]])
}
fn u32le(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}
fn i32le(d: &[u8], i: usize) -> i32 {
    u32le(d, i) as i32
}

/// Fragmento RIFF: (fourcc, tipo de LIST si lo es, datos).
struct Chunk<'a> {
    id: [u8; 4],
    list: Option<[u8; 4]>,
    data: &'a [u8],
}

fn chunks(d: &[u8]) -> Vec<Chunk<'_>> {
    let mut v = Vec::new();
    let mut i = 0;
    while i + 8 <= d.len() {
        let id = [d[i], d[i + 1], d[i + 2], d[i + 3]];
        let n = u32le(d, i + 4) as usize;
        let s = i + 8;
        let e = (s + n).min(d.len());
        let (list, data) = if (&id == b"LIST" || &id == b"RIFF") && e >= s + 4 {
            (Some([d[s], d[s + 1], d[s + 2], d[s + 3]]), &d[s + 4..e])
        } else {
            (None, &d[s..e])
        };
        v.push(Chunk { id, list, data });
        i = s + n + (n & 1);
    }
    v
}

fn find<'a>(c: &'a [Chunk<'a>], id: &[u8; 4]) -> Option<&'a Chunk<'a>> {
    c.iter().find(|x| &x.id == id)
}
fn find_list<'a>(c: &'a [Chunk<'a>], ty: &[u8; 4]) -> Option<&'a Chunk<'a>> {
    c.iter().find(|x| x.list.as_ref() == Some(ty))
}

#[derive(Clone, Copy, Default, Debug)]
struct Wsmp {
    unity: u16,
    fine: i16,
    /// Ganancia DLS (1/65536 de 0,1 dB).
    gain: i32,
    loop_: Option<(u32, u32)>,
}

fn parse_wsmp(d: &[u8]) -> Option<Wsmp> {
    if d.len() < 20 {
        return None;
    }
    let cb = u32le(d, 0) as usize;
    let unity = u16le(d, 4);
    let fine = u16le(d, 6) as i16;
    let gain = i32le(d, 8);
    let loops = u32le(d, 16);
    let loop_ = (loops > 0 && d.len() >= cb + 16).then(|| (u32le(d, cb + 8), u32le(d, cb + 12)));
    Some(Wsmp { unity, fine, gain, loop_ })
}

/// Generadores SF2 derivados de una articulación (oper → amount).
fn parse_art(d: &[u8], g: &mut HashMap<u16, i16>) {
    if d.len() < 8 {
        return;
    }
    let cb = u32le(d, 0) as usize;
    let n = u32le(d, 4) as usize;
    let tc = |v: i32| -> i16 { ((v as f64 / 65536.0).round() as i64).clamp(-12000, 8000) as i16 };
    for k in 0..n {
        let o = cb + k * 12;
        if o + 12 > d.len() {
            break;
        }
        let (src, ctl, dst) = (u16le(d, o), u16le(d, o + 2), u16le(d, o + 4));
        let scale = i32le(d, o + 8);
        if ctl != 0 {
            continue;
        }
        match (src, dst) {
            (0, 0x206) => {
                g.insert(34, tc(scale)); // attackVolEnv
            }
            (0, 0x207) => {
                g.insert(36, tc(scale)); // decayVolEnv
            }
            (0, 0x209) => {
                g.insert(38, tc(scale)); // releaseVolEnv
            }
            (0, 0x20A) => {
                // Sostenimiento en 0,1 % → atenuación en cB.
                let lvl = scale as f64 / 65536.0 / 1000.0;
                let cb = if lvl <= 0.0 { 1440.0 } else { (-200.0 * lvl.log10()).clamp(0.0, 1440.0) };
                g.insert(37, cb.round() as i16);
            }
            (0, 0x001) => {
                g.insert(48, ((-(scale as f64) / 65536.0).round() as i64).clamp(0, 1440) as i16);
            }
            (0, 0x004) => {
                g.insert(17, ((scale as f64 / 65536.0).round() as i64).clamp(-500, 500) as i16);
            }
            (0, 0x003) => {
                let cents = (scale as f64 / 65536.0).round() as i64;
                g.insert(51, (cents / 100) as i16);
                g.insert(52, (cents % 100) as i16);
            }
            (3, 0x207) => {
                // Tecla → caída: DLS en timecents sobre 128 teclas; SF2 por tecla.
                g.insert(40, ((scale as f64 / 65536.0 / 128.0).round() as i64).clamp(-1200, 1200) as i16);
            }
            _ => {}
        }
    }
}

fn art_of(c: &[Chunk]) -> HashMap<u16, i16> {
    let mut g = HashMap::new();
    if let Some(l) = find_list(c, b"lart").or_else(|| find_list(c, b"lar2")) {
        for a in chunks(l.data) {
            if &a.id == b"art1" || &a.id == b"art2" {
                parse_art(a.data, &mut g);
            }
        }
    }
    g
}

struct Wave {
    rate: u32,
    pcm: Vec<i16>,
    wsmp: Option<Wsmp>,
}

fn parse_wave(d: &[u8]) -> Option<Wave> {
    let c = chunks(d);
    let fmt = find(&c, b"fmt ")?.data;
    let data = find(&c, b"data")?.data;
    let (tag, ch, rate, bits) = (u16le(fmt, 0), u16le(fmt, 2), u32le(fmt, 4), u16le(fmt, 14));
    if tag != 1 || ch != 1 {
        return None;
    }
    let pcm = match bits {
        16 => data.as_chunks::<2>().0.iter().map(|&b| i16::from_le_bytes(b)).collect(),
        8 => data.iter().map(|&b| ((b as i16) - 128) << 8).collect(),
        _ => return None,
    };
    Some(Wave { rate, pcm, wsmp: find(&c, b"wsmp").and_then(|w| parse_wsmp(w.data)) })
}

struct Zone {
    key: (u8, u8),
    vel: (u8, u8),
    wave: usize,
    wsmp: Wsmp,
    gens: HashMap<u16, i16>,
    group: u16,
}

struct Instr {
    name: String,
    bank: u16,
    program: u16,
    zones: Vec<Zone>,
}

fn name20(s: &str) -> [u8; 20] {
    let mut b = [0u8; 20];
    for (i, c) in s.bytes().filter(|c| c.is_ascii()).take(19).enumerate() {
        b[i] = c;
    }
    b
}

/// Convierte un fichero DLS a bytes SF2. Error si no es DLS o no tiene instrumentos.
pub fn dls_to_sf2(d: &[u8]) -> Result<Vec<u8>, String> {
    let top = chunks(d);
    let riff = top.first().filter(|c| &c.id == b"RIFF" && c.list == Some(*b"DLS ")).ok_or("no es un fichero DLS")?;
    let c = chunks(riff.data);
    let ptbl = find(&c, b"ptbl").ok_or("DLS sin ptbl")?.data;
    let cues: Vec<usize> = (0..u32le(ptbl, 4) as usize).map(|k| u32le(ptbl, u32le(ptbl, 0) as usize + k * 4) as usize).collect();
    let wvpl = find_list(&c, b"wvpl").ok_or("DLS sin wvpl")?.data;
    // Offsets de ptbl: relativos al inicio de los datos de wvpl (tras el fourcc).
    let waves: Vec<Option<Wave>> = cues
        .iter()
        .map(|&o| {
            let ch = chunks(wvpl.get(o..)?);
            let w = ch.first().filter(|x| x.list == Some(*b"wave"))?;
            parse_wave(w.data)
        })
        .collect();
    let lins = find_list(&c, b"lins").ok_or("DLS sin lins")?;
    let mut instrs = Vec::new();
    for ins in chunks(lins.data).iter().filter(|x| x.list == Some(*b"ins ")) {
        let ic = chunks(ins.data);
        let Some(insh) = find(&ic, b"insh") else { continue };
        let (bank_raw, prog) = (u32le(insh.data, 4), u32le(insh.data, 8));
        let drum = bank_raw & 0x8000_0000 != 0;
        let bank = if drum { 128 } else { ((bank_raw >> 8) & 0x7F) as u16 };
        let name = find_list(&ic, b"INFO")
            .and_then(|l| chunks(l.data).into_iter().find(|x| &x.id == b"INAM").map(|x| String::from_utf8_lossy(x.data).trim_end_matches('\0').to_string()))
            .unwrap_or_else(|| format!("P{prog}"));
        let iart = art_of(&ic);
        let mut zones = Vec::new();
        if let Some(lrgn) = find_list(&ic, b"lrgn") {
            for r in chunks(lrgn.data).iter().filter(|x| x.list == Some(*b"rgn ") || x.list == Some(*b"rgn2")) {
                let rc = chunks(r.data);
                let (Some(h), Some(wl)) = (find(&rc, b"rgnh"), find(&rc, b"wlnk")) else { continue };
                let wave = u32le(wl.data, 8) as usize;
                let Some(Some(w)) = waves.get(wave) else { continue };
                let wsmp = find(&rc, b"wsmp").and_then(|x| parse_wsmp(x.data)).or(w.wsmp).unwrap_or(Wsmp { unity: 60, ..Default::default() });
                let mut gens = iart.clone();
                gens.extend(art_of(&rc));
                zones.push(Zone {
                    key: (u16le(h.data, 0).min(127) as u8, u16le(h.data, 2).min(127) as u8),
                    vel: (u16le(h.data, 4).min(127) as u8, u16le(h.data, 6).min(127) as u8),
                    wave,
                    wsmp,
                    gens,
                    group: u16le(h.data, 10),
                });
            }
        }
        if !zones.is_empty() {
            instrs.push(Instr { name, bank, program: prog as u16 & 0x7F, zones });
        }
    }
    if instrs.is_empty() {
        return Err("DLS sin instrumentos utilizables".into());
    }
    Ok(write_sf2(&waves, &instrs))
}

fn write_sf2(waves: &[Option<Wave>], instrs: &[Instr]) -> Vec<u8> {
    // smpl: cada muestra seguida de 46 ceros (requisito SF2).
    let mut smpl: Vec<i16> = Vec::new();
    let mut shdr = Vec::new();
    let mut sample_of = vec![u16::MAX; waves.len()];
    for (k, w) in waves.iter().enumerate() {
        let Some(w) = w else { continue };
        let start = smpl.len() as u32;
        smpl.extend_from_slice(&w.pcm);
        let end = smpl.len() as u32;
        smpl.extend(std::iter::repeat_n(0, 46));
        let ws = w.wsmp.unwrap_or(Wsmp { unity: 60, ..Default::default() });
        let (ls, le) = ws.loop_.map(|(s, l)| (start + s, start + s + l)).unwrap_or((start, end));
        sample_of[k] = (shdr.len() / 46) as u16;
        shdr.extend_from_slice(&name20(&format!("w{k}")));
        for v in [start, end, ls, le.min(end), w.rate] {
            shdr.extend_from_slice(&v.to_le_bytes());
        }
        shdr.push(ws.unity.min(127) as u8);
        shdr.push(0); // corrección de afinación: va en la zona
        shdr.extend_from_slice(&0u16.to_le_bytes());
        shdr.extend_from_slice(&1u16.to_le_bytes()); // mono
    }
    shdr.extend_from_slice(&name20("EOS"));
    shdr.extend(std::iter::repeat_n(0, 26));

    let (mut inst, mut ibag, mut igen) = (Vec::new(), Vec::new(), Vec::new());
    let put_gen = |v: &mut Vec<u8>, op: u16, amt: i16| {
        v.extend_from_slice(&op.to_le_bytes());
        v.extend_from_slice(&amt.to_le_bytes());
    };
    let gen_range = |v: &mut Vec<u8>, op: u16, lo: u8, hi: u8| {
        v.extend_from_slice(&op.to_le_bytes());
        v.push(lo);
        v.push(hi);
    };
    for i in instrs {
        inst.extend_from_slice(&name20(&i.name));
        inst.extend_from_slice(&((ibag.len() / 4) as u16).to_le_bytes());
        for z in &i.zones {
            ibag.extend_from_slice(&((igen.len() / 4) as u16).to_le_bytes());
            ibag.extend_from_slice(&0u16.to_le_bytes());
            gen_range(&mut igen, 43, z.key.0, z.key.1);
            gen_range(&mut igen, 44, z.vel.0, z.vel.1);
            let mut g = z.gens.clone();
            // Atenuación de la muestra/región (wsmp) sumada a la de articulación.
            let att = g.get(&48).copied().unwrap_or(0) as i64 + (-(z.wsmp.gain as f64) / 65536.0).round() as i64;
            g.insert(48, att.clamp(0, 1440) as i16);
            let fine = g.get(&52).copied().unwrap_or(0) as i64 + z.wsmp.fine as i64;
            g.insert(52, fine.clamp(-99, 99) as i16);
            if z.group != 0 {
                g.insert(57, z.group as i16);
            }
            let ws = waves[z.wave].as_ref().and_then(|w| w.wsmp);
            if let Some((s, l)) = z.wsmp.loop_ {
                g.insert(54, 1);
                // Offsets del bucle de la región respecto al de la muestra.
                let (bs, bl) = ws.and_then(|w| w.loop_).unwrap_or((0, waves[z.wave].as_ref().map(|w| w.pcm.len() as u32).unwrap_or(0)));
                let ds = s as i64 - bs as i64;
                let de = (s + l) as i64 - (bs + bl) as i64;
                for (fine_op, coarse_op, d) in [(2u16, 45u16, ds), (3, 50, de)] {
                    if d != 0 {
                        g.insert(coarse_op, (d.div_euclid(32768)) as i16);
                        g.insert(fine_op, (d.rem_euclid(32768)) as i16);
                    }
                }
            }
            g.insert(58, z.wsmp.unity.min(127) as i16);
            let mut ops: Vec<_> = g.into_iter().collect();
            ops.sort();
            for (op, amt) in ops {
                put_gen(&mut igen, op, amt);
            }
            put_gen(&mut igen, 53, sample_of[z.wave] as i16);
        }
    }
    inst.extend_from_slice(&name20("EOI"));
    inst.extend_from_slice(&((ibag.len() / 4) as u16).to_le_bytes());
    ibag.extend_from_slice(&((igen.len() / 4) as u16).to_le_bytes());
    ibag.extend_from_slice(&0u16.to_le_bytes());
    igen.extend_from_slice(&[0, 0, 0, 0]);

    let (mut phdr, mut pbag, mut pgen) = (Vec::new(), Vec::new(), Vec::new());
    let mut order: Vec<usize> = (0..instrs.len()).collect();
    order.sort_by_key(|&k| (instrs[k].bank, instrs[k].program));
    for k in order {
        let i = &instrs[k];
        phdr.extend_from_slice(&name20(&i.name));
        phdr.extend_from_slice(&i.program.to_le_bytes());
        phdr.extend_from_slice(&i.bank.to_le_bytes());
        phdr.extend_from_slice(&((pbag.len() / 4) as u16).to_le_bytes());
        phdr.extend(std::iter::repeat_n(0, 12));
        pbag.extend_from_slice(&((pgen.len() / 4) as u16).to_le_bytes());
        pbag.extend_from_slice(&0u16.to_le_bytes());
        put_gen(&mut pgen, 41, k as i16);
    }
    phdr.extend_from_slice(&name20("EOP"));
    phdr.extend(std::iter::repeat_n(0, 4));
    phdr.extend_from_slice(&((pbag.len() / 4) as u16).to_le_bytes());
    phdr.extend(std::iter::repeat_n(0, 12));
    pbag.extend_from_slice(&((pgen.len() / 4) as u16).to_le_bytes());
    pbag.extend_from_slice(&0u16.to_le_bytes());
    pgen.extend_from_slice(&[0, 0, 0, 0]);
    let pmod = vec![0u8; 10];
    let imod = vec![0u8; 10];

    let ck = |id: &[u8; 4], d: &[u8]| -> Vec<u8> {
        let mut v = id.to_vec();
        v.extend_from_slice(&(d.len() as u32).to_le_bytes());
        v.extend_from_slice(d);
        if d.len() % 2 == 1 {
            v.push(0);
        }
        v
    };
    let list = |ty: &[u8; 4], parts: &[Vec<u8>]| -> Vec<u8> {
        let mut body = ty.to_vec();
        for p in parts {
            body.extend_from_slice(p);
        }
        ck(b"LIST", &body)
    };
    let info = list(b"INFO", &[ck(b"ifil", &[2, 0, 1, 0]), ck(b"isng", b"EMU8000\0"), ck(b"INAM", b"gm.dls (convertido)\0")]);
    let smpl_b: Vec<u8> = smpl.iter().flat_map(|s| s.to_le_bytes()).collect();
    let sdta = list(b"sdta", &[ck(b"smpl", &smpl_b)]);
    let pdta = list(
        b"pdta",
        &[ck(b"phdr", &phdr), ck(b"pbag", &pbag), ck(b"pmod", &pmod), ck(b"pgen", &pgen), ck(b"inst", &inst), ck(b"ibag", &ibag), ck(b"imod", &imod), ck(b"igen", &igen), ck(b"shdr", &shdr)],
    );
    let mut body = b"sfbk".to_vec();
    body.extend(info);
    body.extend(sdta);
    body.extend(pdta);
    ck(b"RIFF", &body)
}

/// Ruta del banco GS de Windows.
pub fn system_dls() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from)?;
    let p = root.join("System32").join("drivers").join("gm.dls");
    p.exists().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
    use std::sync::Arc;

    fn render(sf: &Arc<SoundFont>, ch: i32, prog: i32, key: i32, secs: f64) -> Vec<f32> {
        let s = SynthesizerSettings::new(48000);
        let mut syn = Synthesizer::new(sf, &s).unwrap();
        syn.process_midi_message(ch, 0xC0, prog, 0);
        syn.note_on(ch, key, 100);
        let n = (secs * 48000.0) as usize;
        let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
        syn.render(&mut l, &mut r);
        l.iter().zip(&r).map(|(a, b)| (a + b) / 2.0).collect()
    }

    /// Frecuencia fundamental por autocorrelación (50–2000 Hz) con interpolación parabólica.
    fn f0(x: &[f32]) -> f64 {
        let fs = 48000.0;
        let ac = |l: usize| x[..x.len() - l].iter().zip(&x[l..]).map(|(a, b)| (*a * *b) as f64).sum::<f64>();
        let (lo, hi) = ((fs / 2000.0) as usize, (fs / 50.0) as usize);
        let v: Vec<f64> = (lo..=hi).map(ac).collect();
        // Primer máximo local por encima del 80 % del global (evita escoger la octava inferior).
        let m = v.iter().cloned().fold(f64::MIN, f64::max);
        let i = (1..v.len() - 1).find(|&i| v[i] > 0.8 * m && v[i] >= v[i - 1] && v[i] >= v[i + 1]).unwrap();
        let d = (v[i - 1] - v[i + 1]) / (2.0 * (v[i - 1] - 2.0 * v[i] + v[i + 1]));
        fs / ((lo + i) as f64 + d)
    }

    #[test]
    fn gm_dls_converts_and_plays() {
        let Some(p) = system_dls() else {
            eprintln!("sin gm.dls: omitido");
            return;
        };
        let d = std::fs::read(&p).unwrap();
        let t = std::time::Instant::now();
        let sf2 = dls_to_sf2(&d).unwrap();
        let t_conv = t.elapsed();
        let t = std::time::Instant::now();
        let sf = Arc::new(SoundFont::new(&mut &sf2[..]).expect("rustysynth acepta el SF2"));
        println!("DLS {} B → SF2 {} B: conversión {t_conv:?}, carga {:?}; {} presets, {} instrumentos, {} muestras",
            d.len(), sf2.len(), t.elapsed(), sf.get_presets().len(), sf.get_instruments().len(), sf.get_sample_headers().len());
        // Piano (programa 0), La4 = 440 Hz: medir sobre 0,2–0,7 s.
        let x = render(&sf, 0, 0, 69, 0.8);
        let seg = &x[9600..33600];
        let rms = (seg.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / seg.len() as f64).sqrt();
        let f = f0(seg);
        let cents = 1200.0 * (f / 440.0).log2();
        println!("piano La4: f0 {f:.2} Hz ({cents:+.1} cents), RMS {:.1} dBFS", 20.0 * rms.log10());
        assert!(rms > 1e-3, "silencio");
        assert!(cents.abs() < 10.0, "afinación {cents} cents");
        // Percusión: canal 10 (índice 9), caja 38.
        let y = render(&sf, 9, 0, 38, 0.3);
        let pk = y.iter().fold(0f32, |m, v| m.max(v.abs()));
        println!("caja (canal 10): pico {:.1} dBFS", 20.0 * (pk as f64).log10());
        assert!(pk > 1e-2);
    }
}
