//! macOS: lectura del CD de audio a través de `cddafs`, el sistema de ficheros con el que el
//! propio sistema monta el disco en `/Volumes/<nombre>` (por defecto «Audio CD»).
//!
//! - Un fichero `<n> <nombre>.aiff` por pista de audio (`<n>` = número de pista sin ceros;
//!   el nombre es «Audio Track» o el título que conozca el sistema). Es AIFF-C con compresión
//!   `sowt` (PCM de 16 bit little-endian, los bytes del disco tal cual) y una cabecera que
//!   ocupa justo un sector: los datos empiezan en el byte 2352 y el sector `k` de la pista
//!   está en `2352 × (1 + k)`. La cabecera se analiza igualmente (trozos `COMM` y `SSND`) y,
//!   si fuera AIFF big-endian, se intercambian los bytes.
//! - `.TOC.plist` (oculto, en la raíz): la TOC en XML. Por sesión, `Leadout Block` y
//!   `Track Array` con `Point` (pista), `Start Block` y `Data`; los bloques son direcciones
//!   MSF absolutas en sectores, es decir, LBA + 150.
//!
//! Formatos contrastados con el código de cddafs que publica Apple (`AIFFSupport.c`,
//! `cddafs_util.cpp`, `AppleCDDAFileSystemVNodeOps.c`). No hacen falta ioctl, IOKit ni
//! permisos sobre `/dev/rdisk*`, y el disco sigue montado para el resto del sistema. A cambio
//! no hay CD-Text, y sin disco montado no se ve la unidad.
//!
//! Unidad: el nombre BSD del disco («disk4»), como en la Utilidad de Discos. Los volúmenes
//! se sacan de la salida de `/sbin/mount` (`/dev/disk4 on /Volumes/Audio CD (cddafs, …)`), sin
//! recorrer `/Volumes`: así no se toca ningún otro volumen (red, discos externos).
//!
//! Todo es `std`: el módulo se compila también en las pruebas de Windows y Linux, con una
//! carpeta temporal en lugar del volumen. **Sin probar en un Mac con un disco real.**

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::toc::{PREGAP, SECTOR_BYTES, Toc, TocTrack};

const TOC_FILE: &str = ".TOC.plist";

/// Analiza `.TOC.plist`. Lector mínimo del XML de listas de propiedades: basta con las
/// claves enteras y booleanas de cada `<dict>`; un diccionario con `Point` y `Start Block`
/// es una pista y uno con `Leadout Block`, una sesión.
pub fn parse_toc_plist(xml: &str) -> Result<Toc, String> {
    // Por cada <dict> abierto: sus pares clave → valor y la clave pendiente de valor.
    type Dict = (Vec<(String, i64)>, Option<String>);
    let mut stack: Vec<Dict> = Vec::new();
    let mut toc = Toc::default();
    let mut rest = xml;
    // Texto hasta la etiqueta de cierre `</name>`; avanza `rest` tras ella.
    fn text<'a>(rest: &mut &'a str, name: &str) -> Option<&'a str> {
        let close = format!("</{name}>");
        let i = rest.find(&close)?;
        let t = &rest[..i];
        *rest = &rest[i + close.len()..];
        Some(t.trim())
    }
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(j) = rest.find('>') else { break };
        let tag = rest[..j].trim();
        rest = &rest[j + 1..];
        match tag {
            "dict" => stack.push((Vec::new(), None)),
            "/dict" => {
                let Some((kv, _)) = stack.pop() else { continue };
                let get = |k: &str| kv.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
                let block = |v: i64| (v.max(0) as u64).saturating_sub(PREGAP as u64).min(u32::MAX as u64) as u32;
                if let (Some(point), Some(start)) = (get("Point"), get("Start Block")) {
                    if (1..=99).contains(&point) {
                        toc.tracks.push(TocTrack { number: point as u8, lba: block(start), audio: get("Data").unwrap_or(0) == 0 });
                    }
                } else if let Some(lead) = get("Leadout Block") {
                    toc.leadout = toc.leadout.max(block(lead));
                }
            }
            "key" => {
                let Some(k) = text(&mut rest, "key") else { break };
                if let Some(top) = stack.last_mut() {
                    top.1 = Some(k.to_string());
                }
            }
            "integer" => {
                let Some(v) = text(&mut rest, "integer") else { break };
                if let (Some(top), Ok(n)) = (stack.last_mut(), v.parse::<i64>())
                    && let Some(k) = top.1.take()
                {
                    top.0.push((k, n));
                }
            }
            "true/" | "false/" => {
                if let Some(top) = stack.last_mut()
                    && let Some(k) = top.1.take()
                {
                    top.0.push((k, (tag == "true/") as i64));
                }
            }
            _ => {}
        }
    }
    toc.tracks.sort_by_key(|t| (t.lba, t.number));
    toc.tracks.dedup_by_key(|t| t.number);
    if toc.tracks.is_empty() || toc.leadout <= toc.tracks[0].lba {
        return Err("TOC sin pistas".into());
    }
    Ok(toc)
}

/// Disposición de los datos de audio dentro de un fichero de pista.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AiffLayout {
    /// Primer byte de audio.
    pub data: u64,
    /// `true` = muestras big-endian (AIFF clásico): hay que intercambiar los bytes.
    pub big_endian: bool,
}

/// Analiza la cabecera AIFF/AIFF-C de una pista (trozos `COMM` y `SSND`). Solo se admite lo
/// que es un CD: 2 canales, 16 bit, PCM (`sowt` little-endian; `NONE` o AIFF, big-endian).
pub fn parse_aiff(h: &[u8]) -> Result<AiffLayout, String> {
    if h.len() < 12 || &h[0..4] != b"FORM" {
        return Err("no es un fichero AIFF".into());
    }
    let aifc = match &h[8..12] {
        b"AIFC" => true,
        b"AIFF" => false,
        _ => return Err("no es un fichero AIFF".into()),
    };
    let be32 = |p: usize| h.get(p..p + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let be16 = |p: usize| h.get(p..p + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let (mut pos, mut comm, mut data) = (12usize, None, None);
    while let (Some(id), Some(size)) = (h.get(pos..pos + 4), be32(pos + 4)) {
        let body = pos + 8;
        match id {
            b"COMM" => {
                let (ch, bits) = (be16(body).ok_or("COMM truncado")?, be16(body + 6).ok_or("COMM truncado")?);
                // Tras canales (2), tramas (4), bits (2) y frecuencia (10): tipo de compresión.
                let comp = if aifc { h.get(body + 18..body + 22).ok_or("COMM truncado")? } else { b"NONE" };
                if ch != 2 || bits != 16 {
                    return Err(format!("pista con {ch} canales y {bits} bit (se esperaba CD: 2 y 16)"));
                }
                comm = Some(match comp {
                    b"sowt" => false,
                    b"NONE" | b"twos" => true,
                    c => return Err(format!("compresión AIFF-C no admitida ({})", String::from_utf8_lossy(c))),
                });
            }
            b"SSND" => {
                // offset (4) y blockSize (4); los datos, `offset` bytes después.
                data = Some(body as u64 + 8 + be32(body).ok_or("SSND truncado")? as u64);
                break; // lo que sigue es audio
            }
            _ => {}
        }
        pos = body + size as usize + (size as usize & 1);
    }
    match (comm, data) {
        (Some(big_endian), Some(data)) => Ok(AiffLayout { data, big_endian }),
        _ => Err("cabecera AIFF sin COMM o SSND".into()),
    }
}

/// Número de pista de un fichero de cddafs: `7 Audio Track.aiff` → 7.
pub fn track_of(name: &str) -> Option<u8> {
    let stem = name.strip_suffix(".aiff").or_else(|| name.strip_suffix(".aifc")).or_else(|| name.strip_suffix(".AIFF"))?;
    let (num, _) = stem.split_once(' ')?;
    let n = (num.len() <= 2 && num.bytes().all(|b| b.is_ascii_digit())).then(|| num.parse::<u8>().ok())??;
    (1..=99).contains(&n).then_some(n)
}

/// CD de audio montados según la salida de `mount`: (unidad, punto de montaje). Cada línea
/// es `<dispositivo> on <punto de montaje> (<tipo>, <opciones>…)`; interesan las de tipo
/// `cddafs` con dispositivo `/dev/<unidad>`.
pub fn parse_mounts(text: &str) -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = text
        .lines()
        .filter_map(|l| {
            let (dev, rest) = l.split_once(" on ")?;
            // El punto de montaje puede llevar espacios y paréntesis: las opciones son el último.
            let (mount, opts) = rest.rsplit_once(" (")?;
            let fstype = opts.trim_end_matches(')').split(',').next()?.trim();
            let unit = dev.trim().strip_prefix("/dev/")?;
            (fstype == "cddafs" && !unit.is_empty() && unit.chars().all(|c| c.is_ascii_alphanumeric())).then(|| (unit.to_string(), PathBuf::from(mount)))
        })
        .collect();
    v.sort();
    v
}

fn mounts() -> Vec<(String, PathBuf)> {
    std::process::Command::new("/sbin/mount").stdin(std::process::Stdio::null()).output().map(|o| parse_mounts(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// Unidades con un CD de audio montado («disk4»).
pub fn list_drives() -> Vec<String> {
    mounts().into_iter().map(|m| m.0).collect()
}

struct TrackFile {
    number: u8,
    /// Primer sector (LBA) y cuántos contiene el fichero (incluye el pregap de la siguiente).
    lba: u32,
    sectors: u32,
    path: PathBuf,
    layout: AiffLayout,
}

pub struct Drive {
    toc: Toc,
    /// Pistas de audio con fichero, por LBA.
    files: Vec<TrackFile>,
    /// Fichero abierto de la última pista leída.
    open: Mutex<Option<(u8, File)>>,
}

impl Drive {
    pub fn open(unit: &str) -> Result<Drive, String> {
        let root = Self::find(&mounts(), unit)?;
        Self::open_root(&root)
    }

    /// Punto de montaje de `unit` («disk4» o «/dev/disk4») entre los CD de audio montados.
    pub fn find(mounts: &[(String, PathBuf)], unit: &str) -> Result<PathBuf, String> {
        let u = unit.trim().trim_start_matches("/dev/");
        match mounts.iter().find(|m| m.0 == u) {
            Some(m) => Ok(m.1.clone()),
            None if mounts.is_empty() => Err("no hay ningún CD de audio montado (¿sin disco?)".into()),
            None => Err(format!("no hay un CD de audio montado en «{unit}» (montados: {})", mounts.iter().map(|m| m.0.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }

    /// Abre el volumen de cddafs montado en `root`.
    pub fn open_root(root: &Path) -> Result<Drive, String> {
        let xml = std::fs::read_to_string(root.join(TOC_FILE)).map_err(|e| format!("{}: {e}", root.join(TOC_FILE).display()))?;
        let toc = parse_toc_plist(&xml)?;
        let mut files = Vec::new();
        for e in std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))?.flatten() {
            let Some(number) = e.file_name().to_str().and_then(track_of) else { continue };
            let Some(t) = toc.tracks.iter().find(|t| t.number == number && t.audio) else { continue };
            let path = e.path();
            // Una pista ilegible no impide abrir las demás: se queda sin fichero.
            let Ok((layout, len)) = (|| -> Result<(AiffLayout, u64), String> {
                let mut f = File::open(&path).map_err(|e| e.to_string())?;
                let len = f.metadata().map_err(|e| e.to_string())?.len();
                let mut head = vec![0u8; SECTOR_BYTES.min(len as usize)];
                f.read_exact(&mut head).map_err(|e| e.to_string())?;
                Ok((parse_aiff(&head)?, len))
            })() else {
                continue;
            };
            let sectors = (len.saturating_sub(layout.data) / SECTOR_BYTES as u64).min(u32::MAX as u64) as u32;
            files.push(TrackFile { number, lba: t.lba, sectors, path, layout });
        }
        if files.is_empty() {
            return Err(format!("{}: sin pistas de audio", root.display()));
        }
        files.sort_by_key(|f| f.lba);
        Ok(Drive { toc, files, open: Mutex::new(None) })
    }

    pub fn read_toc(&self) -> Result<Toc, String> {
        Ok(self.toc.clone())
    }

    /// Lee `sectors` sectores CDDA desde `lba` en `buf` (≥ sectors × 2352 B), aunque crucen
    /// de una pista a la siguiente.
    pub fn read_audio(&self, lba: u32, sectors: u32, buf: &mut [u8]) -> Result<(), String> {
        let (mut lba, mut left, mut out) = (lba, sectors, 0usize);
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        while left > 0 {
            let t = self.files.iter().rev().find(|f| f.lba <= lba).filter(|f| lba - f.lba < f.sectors).ok_or_else(|| format!("sector {lba}: fuera de las pistas de audio"))?;
            let off = lba - t.lba;
            let n = left.min(t.sectors - off);
            let len = n as usize * SECTOR_BYTES;
            if open.as_ref().is_none_or(|(num, _)| *num != t.number) {
                *open = Some((t.number, File::open(&t.path).map_err(|e| format!("{}: {e}", t.path.display()))?));
            }
            let f = &mut open.as_mut().unwrap().1;
            let dst = &mut buf[out..out + len];
            let r = f.seek(SeekFrom::Start(t.layout.data + off as u64 * SECTOR_BYTES as u64)).and_then(|_| f.read_exact(dst));
            if let Err(e) = r {
                // Tras un error (disco expulsado…), el próximo intento reabre el fichero.
                *open = None;
                return Err(format!("sector {lba}+{n}: {e}"));
            }
            if t.layout.big_endian {
                dst.chunks_exact_mut(2).for_each(|s| s.swap(0, 1));
            }
            lba += n;
            left -= n;
            out += len;
        }
        Ok(())
    }

    /// cddafs no da acceso al CD-Text.
    pub fn cd_text(&self) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `.TOC.plist` como el que genera cddafs (`CFPropertyListCreateXMLData`): CD-Extra con
    /// 3 pistas de audio en la sesión 1 y una de datos en la 2.
    const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Sessions</key>
	<array>
		<dict>
			<key>First Track</key>
			<integer>1</integer>
			<key>Last Track</key>
			<integer>3</integer>
			<key>Leadout Block</key>
			<integer>450</integer>
			<key>Session Number</key>
			<integer>1</integer>
			<key>Session Type</key>
			<integer>0</integer>
			<key>Track Array</key>
			<array>
				<dict>
					<key>Data</key>
					<false/>
					<key>Point</key>
					<integer>1</integer>
					<key>Pre-Emphasis Enabled</key>
					<false/>
					<key>Session Number</key>
					<integer>1</integer>
					<key>Start Block</key>
					<integer>150</integer>
				</dict>
				<dict>
					<key>Data</key>
					<false/>
					<key>Point</key>
					<integer>2</integer>
					<key>Pre-Emphasis Enabled</key>
					<false/>
					<key>Session Number</key>
					<integer>1</integer>
					<key>Start Block</key>
					<integer>250</integer>
				</dict>
				<dict>
					<key>Data</key>
					<false/>
					<key>Point</key>
					<integer>3</integer>
					<key>Pre-Emphasis Enabled</key>
					<true/>
					<key>Session Number</key>
					<integer>1</integer>
					<key>Start Block</key>
					<integer>300</integer>
				</dict>
			</array>
		</dict>
		<dict>
			<key>First Track</key>
			<integer>4</integer>
			<key>Last Track</key>
			<integer>4</integer>
			<key>Leadout Block</key>
			<integer>12500</integer>
			<key>Session Number</key>
			<integer>2</integer>
			<key>Session Type</key>
			<integer>32</integer>
			<key>Track Array</key>
			<array>
				<dict>
					<key>Data</key>
					<true/>
					<key>Point</key>
					<integer>4</integer>
					<key>Pre-Emphasis Enabled</key>
					<false/>
					<key>Session Number</key>
					<integer>2</integer>
					<key>Start Block</key>
					<integer>11850</integer>
				</dict>
			</array>
		</dict>
	</array>
</dict>
</plist>
"#;

    /// Cabecera AIFF-C de cddafs (`BuildCDAIFFHeader`): FORM/AIFC, FVER, COMM `sowt` y SSND
    /// con `offset` = lo que falta hasta el sector (2352 B). `sowt = false`: AIFF big-endian.
    fn header(sectors: u32, sowt: bool) -> Vec<u8> {
        let mut h = Vec::new();
        let data = sectors * SECTOR_BYTES as u32;
        h.extend_from_slice(b"FORM");
        h.extend_from_slice(&0u32.to_be_bytes()); // tamaño: se rellena al final
        h.extend_from_slice(if sowt { b"AIFC" } else { b"AIFF" });
        if sowt {
            h.extend_from_slice(b"FVER");
            h.extend_from_slice(&4u32.to_be_bytes());
            h.extend_from_slice(&0xA280_5140u32.to_be_bytes());
        }
        h.extend_from_slice(b"COMM");
        h.extend_from_slice(&(if sowt { 24u32 } else { 18 }).to_be_bytes());
        h.extend_from_slice(&2u16.to_be_bytes());
        h.extend_from_slice(&(sectors * 588).to_be_bytes());
        h.extend_from_slice(&16u16.to_be_bytes());
        h.extend_from_slice(&[0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]); // 44 100 Hz, extended de 80 bit
        if sowt {
            h.extend_from_slice(b"sowt");
            h.extend_from_slice(&[0, 0]); // nombre de la compresión: cadena Pascal vacía + relleno
        }
        h.extend_from_slice(b"SSND");
        let pad = SECTOR_BYTES as u32 - (h.len() as u32 + 12);
        h.extend_from_slice(&(8 + pad + data).to_be_bytes());
        h.extend_from_slice(&pad.to_be_bytes());
        h.extend_from_slice(&0u32.to_be_bytes());
        h.resize(SECTOR_BYTES, 0);
        let form = (SECTOR_BYTES as u32 + data - 8).to_be_bytes();
        h[4..8].copy_from_slice(&form);
        h
    }

    /// Sector de prueba: cada muestra de 16 bit (little-endian) = LBA × 7 + índice.
    fn sector(lba: u32) -> Vec<u8> {
        (0..SECTOR_BYTES as u32 / 2).flat_map(|i| ((lba * 7 + i) as u16).to_le_bytes()).collect()
    }

    fn fake_cd(dir: &Path, name: &str, big_endian: bool) -> PathBuf {
        let root = dir.join(name);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(TOC_FILE), PLIST).unwrap();
        // Pistas 1–3: LBA 0, 100 y 150; la última acaba en el lead-out de la sesión (300).
        for (n, title, start, end) in [(1u32, "Audio Track", 0u32, 100u32), (2, "Canción con espacios", 100, 150), (3, "Audio Track", 150, 300)] {
            let mut f = header(end - start, !big_endian);
            for lba in start..end {
                let mut s = sector(lba);
                if big_endian {
                    s.chunks_exact_mut(2).for_each(|b| b.swap(0, 1));
                }
                f.extend_from_slice(&s);
            }
            std::fs::write(root.join(format!("{n} {title}.aiff")), f).unwrap();
        }
        // Lo que no es una pista se ignora.
        std::fs::write(root.join("._1 Audio Track.aiff"), b"x").unwrap();
        std::fs::write(root.join("notas.txt"), b"x").unwrap();
        root
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kinamp-cddafs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn toc_plist() {
        let toc = parse_toc_plist(PLIST).unwrap();
        assert_eq!(toc.tracks.iter().map(|t| (t.number, t.lba, t.audio)).collect::<Vec<_>>(), [(1, 0, true), (2, 100, true), (3, 150, true), (4, 11_700, false)]);
        assert_eq!(toc.leadout, 12_350);
        // CD-Extra: la última pista de audio acaba antes del hueco entre sesiones.
        assert_eq!(toc.span(3), Some((150, 300)));
        assert_eq!(toc.span(4), None);
        assert!(parse_toc_plist("<plist><dict></dict></plist>").is_err());
        assert!(parse_toc_plist("").is_err());
        assert!(parse_toc_plist("<dict><key>Point</key><integer>1").is_err());
    }

    #[test]
    fn aiff_headers() {
        assert_eq!(parse_aiff(&header(10, true)), Ok(AiffLayout { data: SECTOR_BYTES as u64, big_endian: false }));
        assert_eq!(parse_aiff(&header(10, false)), Ok(AiffLayout { data: SECTOR_BYTES as u64, big_endian: true }));
        assert!(parse_aiff(b"RIFF\0\0\0\0WAVE").is_err());
        assert!(parse_aiff(&header(10, true)[..40]).is_err());
        let mut mono = header(10, true);
        mono[33] = 1; // canales (FORM 12 + FVER 12 + cabecera de COMM 8 → 32..34)
        assert!(parse_aiff(&mono).is_err());
        let mut alaw = header(10, true);
        alaw[50..54].copy_from_slice(b"alaw");
        assert!(parse_aiff(&alaw).is_err());
    }

    #[test]
    fn track_names() {
        assert_eq!(track_of("1 Audio Track.aiff"), Some(1));
        assert_eq!(track_of("12 Canción con espacios.aiff"), Some(12));
        assert_eq!(track_of("._1 Audio Track.aiff"), None);
        assert_eq!(track_of("0 x.aiff"), None);
        assert_eq!(track_of("100 x.aiff"), None);
        assert_eq!(track_of("1 Audio Track.mp3"), None);
        assert_eq!(track_of("Audio Track.aiff"), None);
    }

    #[test]
    fn mounted_disc_reads() {
        for big_endian in [false, true] {
            let vol = temp(if big_endian { "be" } else { "le" });
            let root = fake_cd(&vol, "Audio CD", big_endian);
            let d = Drive::open_root(&root).unwrap();
            assert_eq!(d.read_toc().unwrap().tracks.len(), 4);
            // Dentro de una pista, cruzando de la 1 a la 2 y de la 2 a la 3, y el último sector.
            for (lba, n) in [(0u32, 3u32), (42, 27), (90, 27), (149, 2), (299, 1)] {
                let mut buf = vec![0u8; n as usize * SECTOR_BYTES];
                d.read_audio(lba, n, &mut buf).unwrap();
                let want: Vec<u8> = (lba..lba + n).flat_map(sector).collect();
                assert!(buf == want, "sectores {lba}+{n} (big_endian = {big_endian})");
            }
            // Fuera del audio: tras la última pista y en la pista de datos.
            let mut buf = vec![0u8; 2 * SECTOR_BYTES];
            assert!(d.read_audio(299, 2, &mut buf).is_err());
            assert!(d.read_audio(11_700, 1, &mut buf).is_err());
            assert!(d.cd_text().is_none());
            let _ = std::fs::remove_dir_all(&vol);
        }
    }

    #[test]
    fn mount_table() {
        // Salida de `mount` en macOS, con un CD con nombre de álbum (espacios y paréntesis).
        let out = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only, journaled)\n\
devfs on /dev (devfs, local, nobrowse)\n\
/dev/disk3s6 on /System/Volumes/VM (apfs, local, noexec, journaled, noatime, nobrowse)\n\
map auto_home on /System/Volumes/Data/home (autofs, automounted, nobrowse)\n\
/dev/disk5 on /Volumes/Grandes éxitos (en directo) (cddafs, local, nodev, nosuid, read-only, noowners)\n\
/dev/disk4 on /Volumes/Audio CD (cddafs, local, nodev, nosuid, read-only, noowners)\n\
//user@nas/musica on /Volumes/musica (smbfs, nodev, nosuid, mounted by user)\n";
        let m = parse_mounts(out);
        assert_eq!(m, [("disk4".to_string(), PathBuf::from("/Volumes/Audio CD")), ("disk5".to_string(), PathBuf::from("/Volumes/Grandes éxitos (en directo)"))]);
        assert_eq!(Drive::find(&m, "disk5").unwrap(), PathBuf::from("/Volumes/Grandes éxitos (en directo)"));
        assert_eq!(Drive::find(&m, "/dev/disk4").unwrap(), PathBuf::from("/Volumes/Audio CD"));
        assert!(Drive::find(&m, "sr0").unwrap_err().contains("disk4, disk5"));
        assert!(Drive::find(&[], "disk4").unwrap_err().contains("sin disco"));
        assert!(parse_mounts("").is_empty());
        assert!(parse_mounts("basura sin formato\n/dev/disk9 on /x").is_empty());
    }

    #[test]
    fn not_a_disc() {
        let vol = temp("vacio");
        assert!(Drive::open_root(&vol).is_err(), "sin .TOC.plist");
        std::fs::write(vol.join(TOC_FILE), PLIST).unwrap();
        assert!(Drive::open_root(&vol).err().unwrap().contains("sin pistas"));
        let _ = std::fs::remove_dir_all(&vol);
    }
}
