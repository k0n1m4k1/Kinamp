//! Skins de Kinamp.
//!
//! Formato: el de los skins clásicos (`.wsz` = zip de BMP con nombres fijos:
//! main, cbuttons, titlebar, …, más `pledit.txt`, `viscolor.txt`, `region.txt`),
//! **sin límite de resolución**: un skin propio añade `kinamp.toml` con
//! `scale = N` y sus bitmaps miden N veces el tamaño clásico (PNG con alfa o BMP).
//! Un `.wsz` clásico es el caso `scale = 1` sin manifiesto.
//!
//! Este crate solo carga y valida; no dibuja. Las hojas que falten se toman del
//! skin por defecto (lo decide la UI con `Skin::sheet(...) == None`).

pub mod classic;

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

pub use classic::Sheet;
use serde::Deserialize;

/// Imagen ARGB no premultiplicada (0xAARRGGBB), fila a fila.
#[derive(Clone)]
pub struct Img {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

impl std::fmt::Debug for Img {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Img({}x{})", self.w, self.h)
    }
}

impl Img {
    pub fn new(w: u32, h: u32, fill: u32) -> Img {
        Img { w, h, px: vec![fill; (w * h) as usize] }
    }
    #[inline]
    pub fn get(&self, x: u32, y: u32) -> u32 {
        self.px[(y * self.w + x) as usize]
    }
}

/// Límite de lado por imagen (16384 px) y de memoria decodificada (256 MiB por imagen y 512 MiB
/// por skin). Se comprueban antes de reservar: un skin roto o malicioso no agota la memoria.
const MAX_SIDE: u32 = 16384;
const MAX_BYTES: u64 = 256 << 20;
const SKIN_BYTES: u64 = 512 << 20;

pub fn decode_image(bytes: &[u8], name: &str) -> Result<Img, String> {
    decode_image_within(bytes, name, MAX_BYTES)
}

/// Como [`decode_image`], sin reservar más de `max` bytes para la imagen.
fn decode_image_within(bytes: &[u8], name: &str, max: u64) -> Result<Img, String> {
    let max = max.min(MAX_BYTES);
    // BMP con compresión RLE (4 u 8 bits): decodificador propio y tolerante, como el de Windows
    // (el de `image` rechaza ficheros que Winamp abre, p. ej. 2a03.wsz).
    if let Some(r) = decode_bmp_rle(bytes, max) {
        return r.map_err(|e| format!("{name}: {e}"));
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| format!("{name}: {e}"))?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(MAX_SIDE);
    lim.max_image_height = Some(MAX_SIDE);
    lim.max_alloc = Some(max);
    r.limits(lim);
    let img = r.decode().map_err(|e| format!("{name}: {e}"))?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || (w as u64 * h as u64 * 4) > max {
        return Err(format!("{name}: tamaño no admitido {w}×{h}"));
    }
    let rgba = img.to_rgba8();
    let px = rgba.pixels().map(|p| u32::from_be_bytes([p[3], p[0], p[1], p[2]])).collect();
    Ok(Img { w, h, px })
}

/// BMP RLE8/RLE4 → `Img`. `None` si no es un BMP con esa compresión. Tolerante: un flujo que
/// se sale de la imagen o termina sin «fin de imagen» deja el resto con el color 0 de la paleta.
fn decode_bmp_rle(b: &[u8], max: u64) -> Option<Result<Img, String>> {
    let u16le = |o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    let u32le = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    if b.get(0..2) != Some(b"BM") {
        return None;
    }
    let comp = u32le(30)?;
    let bpp = u16le(28)?;
    if !((comp == 1 && bpp == 8) || (comp == 2 && bpp == 4)) {
        return None;
    }
    Some((|| {
        let off = u32le(10).ok_or("cabecera corta")? as usize;
        let info = u32le(14).ok_or("cabecera corta")? as usize;
        let w = u32le(18).ok_or("cabecera corta")? as i32;
        let h = u32le(22).ok_or("cabecera corta")? as i32;
        // Índices (1 byte) y píxeles (4 bytes) a la vez.
        if w <= 0 || h == 0 || w as u32 > MAX_SIDE || h.unsigned_abs() > MAX_SIDE || w as u64 * h.unsigned_abs() as u64 * 5 > max {
            return Err(format!("tamaño no admitido {w}×{h}"));
        }
        let (w, top_down, h) = (w as usize, h < 0, h.unsigned_abs() as usize);
        let used = u32le(46).unwrap_or(0) as usize;
        let ncol = if used == 0 { 1usize << bpp } else { used.min(256) };
        let pal: Vec<u32> = (0..ncol)
            .map(|i| {
                let o = 14 + info + i * 4;
                b.get(o..o + 3).map(|c| 0xFF00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32).unwrap_or(0xFF00_0000)
            })
            .collect();
        let mut idx = vec![0u8; w * h];
        let (mut x, mut y) = (0usize, 0usize); // y = fila desde abajo
        let mut i = off;
        let mut put = |x: &mut usize, y: usize, v: u8| {
            if *x < w && y < h {
                idx[y * w + *x] = v;
            }
            *x += 1;
        };
        while i + 1 < b.len() && y < h {
            let (n, v) = (b[i] as usize, b[i + 1]);
            i += 2;
            if n > 0 {
                for k in 0..n {
                    let px = if bpp == 8 { v } else if k % 2 == 0 { v >> 4 } else { v & 15 };
                    put(&mut x, y, px);
                }
                continue;
            }
            match v {
                0 => {
                    x = 0;
                    y += 1;
                }
                1 => break,
                2 => {
                    let (dx, dy) = (*b.get(i).unwrap_or(&0) as usize, *b.get(i + 1).unwrap_or(&0) as usize);
                    i += 2;
                    x += dx;
                    y += dy;
                }
                n => {
                    let n = n as usize;
                    let bytes = if bpp == 8 { n } else { n.div_ceil(2) };
                    for k in 0..n {
                        let byte = *b.get(i + if bpp == 8 { k } else { k / 2 }).unwrap_or(&0);
                        let px = if bpp == 8 { byte } else if k % 2 == 0 { byte >> 4 } else { byte & 15 };
                        put(&mut x, y, px);
                    }
                    i += bytes + (bytes & 1); // alineado a 16 bits
                }
            }
        }
        let mut px = vec![0u32; w * h];
        for row in 0..h {
            let dst = if top_down { row } else { h - 1 - row };
            for col in 0..w {
                px[dst * w + col] = *pal.get(idx[row * w + col] as usize).unwrap_or(&0xFF00_0000);
            }
        }
        Ok(Img { w: w as u32, h: h as u32, px })
    })())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    /// Píxeles de imagen por píxel lógico clásico. 1 = clásico. Sin límite superior
    /// salvo el tamaño de imagen; admite fraccionarios (p. ej. 2.5).
    pub scale: f32,
}

/// Colores de la playlist (`pledit.txt`, sección [Text]).
#[derive(Debug, Clone)]
pub struct PlStyle {
    pub normal: u32,
    pub current: u32,
    pub normal_bg: u32,
    pub selected_bg: u32,
    pub font: String,
}

impl Default for PlStyle {
    fn default() -> Self {
        PlStyle { normal: 0xFF6CE8D4, current: 0xFFFFFFFF, normal_bg: 0xFF0B0D10, selected_bg: 0xFF1F3D5C, font: String::new() }
    }
}

/// Origen de los ficheros de un skin.
enum Source {
    Dir(PathBuf),
    Zip(Vec<u8>),
}

#[derive(Clone)]
pub struct Skin {
    pub path: Option<PathBuf>,
    pub manifest: Manifest,
    pub scale: f32,
    sheets: HashMap<Sheet, Img>,
    /// 24 colores del visualizador (`viscolor.txt`); `None` = los del skin por defecto.
    pub viscolor: Option<Vec<u32>>,
    pub pledit: Option<PlStyle>,
    /// Polígonos por sección de `region.txt` (normal, equalizer, windowshade, equalizerws).
    pub regions: HashMap<String, Vec<Vec<(i32, i32)>>>,
    /// Avisos no fatales (hojas pequeñas, ficheros ilegibles…).
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for Skin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Skin").field("name", &self.manifest.name).field("scale", &self.scale).field("sheets", &self.sheets.len()).finish()
    }
}

impl Skin {
    /// Skin vacío (todo se toma del skin por defecto que genera la UI).
    pub fn empty() -> Skin {
        Skin {
            path: None,
            manifest: Manifest { name: "Kinamp".into(), scale: 1.0, ..Default::default() },
            scale: 1.0,
            sheets: HashMap::new(),
            viscolor: None,
            pledit: None,
            regions: HashMap::new(),
            warnings: Vec::new(),
        }
    }

    pub fn sheet(&self, s: Sheet) -> Option<&Img> {
        self.sheets.get(&s)
    }

    pub fn set_sheet(&mut self, s: Sheet, img: Img) {
        self.sheets.insert(s, img);
    }

    /// Carga un skin desde carpeta, `.wsz` o `.zip`.
    pub fn load(path: &Path) -> Result<Skin, String> {
        let src = if path.is_dir() {
            Source::Dir(path.to_path_buf())
        } else {
            Source::Zip(std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)
        };
        let files = list_files(&src)?;
        let read = |stem: &str, exts: &[&str]| -> Option<(String, Vec<u8>)> {
            for e in exts {
                let key = format!("{stem}.{e}");
                if let Some(real) = files.get(&key) {
                    return read_file(&src, real).ok().map(|b| (real.clone(), b));
                }
            }
            None
        };

        let mut skin = Skin::empty();
        skin.path = Some(path.to_path_buf());
        skin.manifest.name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some((_, b)) = read("kinamp", &["toml"]) {
            let t = String::from_utf8_lossy(&b);
            let m: Manifest = toml::from_str(&t).map_err(|e| format!("kinamp.toml: {e}"))?;
            if m.scale != 0.0 && !(m.scale.is_finite() && m.scale >= 0.25) {
                return Err(format!("kinamp.toml: scale = {} no válido (≥ 0,25)", m.scale));
            }
            skin.scale = if m.scale == 0.0 { 1.0 } else { m.scale };
            if !m.name.is_empty() {
                skin.manifest.name = m.name.clone();
            }
            skin.manifest = Manifest { name: skin.manifest.name.clone(), scale: skin.scale, ..m };
        }
        let mut left = SKIN_BYTES;
        for sh in Sheet::ALL {
            let Some((real, bytes)) = read(sh.file(), &["png", "bmp"]) else { continue };
            match decode_image_within(&bytes, &real, left) {
                Ok(img) => {
                    left = left.saturating_sub(img.w as u64 * img.h as u64 * 4);
                    let (mw, mh) = sh.min_size();
                    let need = ((mw as f32 * skin.scale).floor() as u32, (mh as f32 * skin.scale).floor() as u32);
                    if img.w < need.0 || img.h < need.1 {
                        skin.warnings.push(format!("{real}: {}×{} menor que {}×{} (escala {})", img.w, img.h, need.0, need.1, skin.scale));
                    }
                    skin.sheets.insert(sh, img);
                }
                Err(e) => skin.warnings.push(e),
            }
        }
        if skin.sheets.is_empty() {
            return Err(format!("{}: no contiene bitmaps de skin (main.bmp/png…)", path.display()));
        }
        if let Some((_, b)) = read("viscolor", &["txt"]) {
            skin.viscolor = Some(parse_viscolor(&String::from_utf8_lossy(&b)));
        }
        if let Some((_, b)) = read("pledit", &["txt"]) {
            skin.pledit = parse_pledit(&String::from_utf8_lossy(&b));
        }
        if let Some((_, b)) = read("region", &["txt"]) {
            skin.regions = parse_region(&String::from_utf8_lossy(&b));
        }
        Ok(skin)
    }
}

/// Nombre en minúsculas (sin carpetas) → nombre real.
fn list_files(src: &Source) -> Result<HashMap<String, String>, String> {
    let mut m = HashMap::new();
    match src {
        Source::Dir(d) => {
            for e in std::fs::read_dir(d).map_err(|e| e.to_string())?.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                m.insert(n.to_lowercase(), n);
            }
        }
        Source::Zip(b) => {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(b.as_slice())).map_err(|e| format!("zip: {e}"))?;
            for i in 0..z.len() {
                let f = z.by_index(i).map_err(|e| format!("zip: {e}"))?;
                if f.is_dir() {
                    continue;
                }
                let Ok(full) = f.name().map(|n| n.to_string()) else { continue };
                let base = full.rsplit(['/', '\\']).next().unwrap_or(&full).to_lowercase();
                // Si el mismo nombre aparece en varias carpetas, gana el primero.
                m.entry(base).or_insert(full);
            }
        }
    }
    Ok(m)
}

fn read_file(src: &Source, real: &str) -> Result<Vec<u8>, String> {
    match src {
        Source::Dir(d) => std::fs::read(d.join(real)).map_err(|e| e.to_string()),
        Source::Zip(b) => {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(b.as_slice())).map_err(|e| e.to_string())?;
            let mut f = z.by_name(real).map_err(|e| e.to_string())?;
            if f.size() > MAX_BYTES {
                return Err(format!("{real}: demasiado grande"));
            }
            let mut v = Vec::with_capacity(f.size() as usize);
            f.read_to_end(&mut v).map_err(|e| e.to_string())?;
            Ok(v)
        }
    }
}

/// Tinte del skin, como los temas de color de Winamp 5: giro de tono (grados), saturación
/// (1 = sin cambio) y brillo (−1…1; 0 = sin cambio). Respeta el alfa.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    pub hue: f32,
    pub sat: f32,
    pub light: f32,
}

impl Tint {
    pub const NONE: Tint = Tint { hue: 0.0, sat: 1.0, light: 0.0 };

    pub fn is_none(&self) -> bool {
        self.hue.rem_euclid(360.0) == 0.0 && self.sat == 1.0 && self.light == 0.0
    }

    /// Aplica el tinte a un color 0xAARRGGBB (HSL).
    pub fn apply(&self, c: u32) -> u32 {
        let a = c & 0xFF00_0000;
        let (r, g, b) = (((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0);
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let mut l = (mx + mn) / 2.0;
        let d = mx - mn;
        let (mut h, mut s) = (0.0f32, 0.0f32);
        if d > 1e-6 {
            s = if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) };
            h = if mx == r {
                (g - b) / d + if g < b { 6.0 } else { 0.0 }
            } else if mx == g {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            } * 60.0;
        }
        h = (h + self.hue).rem_euclid(360.0);
        s = (s * self.sat).clamp(0.0, 1.0);
        l = if self.light >= 0.0 { l + (1.0 - l) * self.light } else { l * (1.0 + self.light) }.clamp(0.0, 1.0);
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        let ch = |t: f32| {
            let t = (t / 360.0).rem_euclid(1.0);
            let v = if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            };
            (v * 255.0).round().clamp(0.0, 255.0) as u32
        };
        a | (ch(h + 120.0) << 16) | (ch(h) << 8) | ch(h - 120.0)
    }
}

impl Skin {
    /// Tiñe todas las hojas y los colores de texto (playlist, visualizador).
    pub fn tint(&mut self, t: Tint) {
        if t.is_none() {
            return;
        }
        // Las hojas repiten mucho los mismos colores: caché por color.
        let mut memo: HashMap<u32, u32> = HashMap::new();
        let mut f = |c: u32| *memo.entry(c).or_insert_with(|| t.apply(c));
        for img in self.sheets.values_mut() {
            for p in img.px.iter_mut() {
                *p = f(*p);
            }
        }
        if let Some(v) = self.viscolor.as_mut() {
            for c in v.iter_mut() {
                *c = f(*c);
            }
        }
        if let Some(pl) = self.pledit.as_mut() {
            for c in [&mut pl.normal, &mut pl.current, &mut pl.normal_bg, &mut pl.selected_bg] {
                *c = f(*c);
            }
        }
    }
}

/// `viscolor.txt`: hasta 24 líneas "R,G,B" (comas opcionales, comentarios tras `//`).
pub fn parse_viscolor(t: &str) -> Vec<u32> {
    let mut v = Vec::new();
    for line in t.lines() {
        let nums: Vec<u32> = line
            .split("//")
            .next()
            .unwrap_or("")
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .take(3)
            .filter_map(|s| s.parse().ok())
            .collect();
        if nums.len() == 3 {
            v.push(0xFF00_0000 | (nums[0].min(255) << 16) | (nums[1].min(255) << 8) | nums[2].min(255));
        }
        if v.len() == 24 {
            break;
        }
    }
    v
}

fn ini(t: &str) -> HashMap<String, HashMap<String, String>> {
    let mut out: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut sec = String::new();
    for line in t.lines() {
        let l = line.trim();
        if l.starts_with('[') && l.ends_with(']') {
            sec = l[1..l.len() - 1].trim().to_lowercase();
        } else if let Some((k, v)) = l.split_once('=') {
            let v = v.split('=').next().unwrap_or("").trim().trim_matches('"').to_string();
            out.entry(sec.clone()).or_default().insert(k.trim().to_lowercase(), v);
        }
    }
    out
}

fn hex_color(s: &str) -> Option<u32> {
    let h = s.trim().trim_start_matches('#');
    let h = h.get(0..6)?;
    u32::from_str_radix(h, 16).ok().map(|v| 0xFF00_0000 | v)
}

/// `pledit.txt` [Text]: Normal, Current, NormalBG, SelectedBG, Font.
pub fn parse_pledit(t: &str) -> Option<PlStyle> {
    let i = ini(t);
    let s = i.get("text")?;
    let d = PlStyle::default();
    Some(PlStyle {
        normal: s.get("normal").and_then(|v| hex_color(v)).unwrap_or(d.normal),
        current: s.get("current").and_then(|v| hex_color(v)).unwrap_or(d.current),
        normal_bg: s.get("normalbg").and_then(|v| hex_color(v)).unwrap_or(d.normal_bg),
        selected_bg: s.get("selectedbg").and_then(|v| hex_color(v)).unwrap_or(d.selected_bg),
        font: s.get("font").cloned().unwrap_or_default(),
    })
}

/// `region.txt` (regionParser.ts de Webamp): por sección, NumPoints y PointList;
/// polígonos con < 3 puntos se descartan.
pub fn parse_region(t: &str) -> HashMap<String, Vec<Vec<(i32, i32)>>> {
    let mut out = HashMap::new();
    for (sec, kv) in ini(t) {
        let (Some(np), Some(pl)) = (kv.get("numpoints"), kv.get("pointlist")) else { continue };
        let counts: Vec<usize> = np.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        let nums: Vec<i32> = pl.split([',', ' ']).filter(|s| !s.trim().is_empty()).filter_map(|s| s.trim().parse().ok()).collect();
        let pts: Vec<(i32, i32)> = nums.chunks_exact(2).map(|c| (c[0], c[1])).collect();
        let mut idx = 0;
        let mut polys = Vec::new();
        for n in counts {
            if idx + n > pts.len() {
                break;
            }
            if n >= 3 {
                polys.push(pts[idx..idx + n].to_vec());
            }
            idx += n;
        }
        if !polys.is_empty() {
            out.insert(sec, polys);
        }
    }
    out
}

#[derive(Debug, Clone)]
pub struct SkinEntry {
    pub name: String,
    pub path: PathBuf,
}

/// Carpetas de skins: `skins/` junto al ejecutable y la del usuario.
pub fn skin_dirs(user_config_dir: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        v.push(d.join("skins"));
    }
    // En modo portable la carpeta de configuración es la del exe: sin duplicados.
    let u = user_config_dir.join("skins");
    if !v.contains(&u) {
        v.push(u);
    }
    v
}

/// Lista skins (`.wsz`, `.zip`, carpetas con main.bmp/png) sin decodificarlos:
/// barato, para el menú. Ordenados por nombre; los del usuario sustituyen a los
/// incluidos con el mismo nombre.
pub fn discover(dirs: &[PathBuf]) -> Vec<SkinEntry> {
    let mut out: Vec<SkinEntry> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let ok = if p.is_dir() {
                std::fs::read_dir(&p)
                    .map(|r| r.flatten().any(|f| {
                        let n = f.file_name().to_string_lossy().to_lowercase();
                        n == "main.bmp" || n == "main.png"
                    }))
                    .unwrap_or(false)
            } else {
                matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(), Some("wsz" | "zip"))
            };
            if ok {
                let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                out.retain(|x| x.name != name);
                out.push(SkinEntry { name, path: p });
            }
        }
    }
    out.sort_by_key(|e| e.name.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn tint_hsl() {
        use super::Tint;
        let c = 0x80_20_60_C0u32;
        assert_eq!(Tint::NONE.apply(c), c, "sin tinte: idéntico");
        // Giro de 120°: azul → rojo (alfa intacto).
        let t = Tint { hue: 120.0, sat: 1.0, light: 0.0 }.apply(0xFF_00_00_FF);
        assert_eq!(t, 0xFF_FF_00_00);
        // Saturación 0 → gris; brillo +1 → blanco, −1 → negro.
        let g = Tint { hue: 0.0, sat: 0.0, light: 0.0 }.apply(0xFF_FF_00_00);
        assert!((g >> 16 & 0xFF) == (g >> 8 & 0xFF) && (g >> 8 & 0xFF) == (g & 0xFF));
        assert_eq!(Tint { hue: 0.0, sat: 1.0, light: 1.0 }.apply(c), 0x80_FF_FF_FF);
        assert_eq!(Tint { hue: 0.0, sat: 1.0, light: -1.0 }.apply(c), 0x80_00_00_00);
        // Ida y vuelta de tono: error de redondeo ≤ 1 por canal.
        let back = Tint { hue: -45.0, sat: 1.0, light: 0.0 }.apply(Tint { hue: 45.0, sat: 1.0, light: 0.0 }.apply(c));
        for sh in [0, 8, 16, 24] {
            assert!(((back >> sh & 0xFF) as i32 - (c >> sh & 0xFF) as i32).abs() <= 1, "{back:08x} vs {c:08x}");
        }
    }

    use super::*;
    use std::io::Write;

    fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }
    fn bmp(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([10, 20, 30]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Bmp).unwrap();
        out
    }

    #[test]
    fn parsers() {
        let v = parse_viscolor("0,0,0 // fondo\n24, 33, 41\n255 255 255\nbasura\n");
        assert_eq!(v, vec![0xFF000000, 0xFF182129, 0xFFFFFFFF]);
        let p = parse_pledit("[Text]\nNormal=#00FF00\nCurrent=FFFFFF\nNormalBG=#000000\nSelectedBG=#0000C6\nFont=Arial\n").unwrap();
        assert_eq!((p.normal, p.current, p.selected_bg), (0xFF00FF00, 0xFFFFFFFF, 0xFF0000C6));
        assert_eq!(p.font, "Arial");
        let r = parse_region("[Normal]\nNumPoints=4, 2\nPointList=0,0, 275,0, 275,116, 0,116, 1,1, 2,2\n");
        assert_eq!(r["normal"], vec![vec![(0, 0), (275, 0), (275, 116), (0, 116)]]);
    }

    /// `.wsz` clásico (BMP, mayúsculas, subcarpeta) y skin HD (PNG ×4 con manifiesto).
    #[test]
    fn bmp_rle4() {
        // 4×2, paleta de 2 colores; fila inferior: tramo de 4 píxeles 0,1,0,1; superior: modo
        // absoluto 3 píxeles (1,1,0) + fin de línea; fin de imagen.
        let mut b = vec![0u8; 54];
        b[0..2].copy_from_slice(b"BM");
        b[10..14].copy_from_slice(&(54u32 + 8).to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&4i32.to_le_bytes());
        b[22..26].copy_from_slice(&2i32.to_le_bytes());
        b[28..30].copy_from_slice(&4u16.to_le_bytes());
        b[30..34].copy_from_slice(&2u32.to_le_bytes());
        b[46..50].copy_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]); // negro, blanco
        b.extend_from_slice(&[4, 0x01, 0, 0, 0, 3, 0x11, 0x00, 0, 0, 0, 1]);
        let img = super::decode_image(&b, "t.bmp").unwrap();
        let (k, wh) = (0xFF00_0000u32, 0xFFFF_FFFFu32);
        assert_eq!((img.w, img.h), (4, 2));
        assert_eq!(img.px, vec![wh, wh, k, k, k, wh, k, wh]);
    }

    /// Un BMP que declara 16384×16384 (1,25 GiB decodificado) se rechaza sin reservar nada, en
    /// RLE y sin comprimir, y el tope del skin entero limita también imágenes pequeñas.
    #[test]
    fn huge_bitmaps_are_refused_before_allocating() {
        for (comp, bpp) in [(1u32, 8u16), (0, 24)] {
            let mut b = vec![0u8; 54];
            b[0..2].copy_from_slice(b"BM");
            b[10..14].copy_from_slice(&54u32.to_le_bytes());
            b[14..18].copy_from_slice(&40u32.to_le_bytes());
            b[18..22].copy_from_slice(&16384i32.to_le_bytes());
            b[22..26].copy_from_slice(&16384i32.to_le_bytes());
            b[26..28].copy_from_slice(&1u16.to_le_bytes());
            b[28..30].copy_from_slice(&bpp.to_le_bytes());
            b[30..34].copy_from_slice(&comp.to_le_bytes());
            b.extend_from_slice(&[0; 1024]);
            assert!(super::decode_image(&b, "t.bmp").is_err(), "compresión {comp}");
        }
        let mut b = vec![0u8; 54];
        b[0..2].copy_from_slice(b"BM");
        b[10..14].copy_from_slice(&(54u32 + 8).to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes());
        b[18..22].copy_from_slice(&4i32.to_le_bytes());
        b[22..26].copy_from_slice(&2i32.to_le_bytes());
        b[28..30].copy_from_slice(&4u16.to_le_bytes());
        b[30..34].copy_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&[0; 20]);
        assert!(super::decode_image_within(&b, "t.bmp", 39).is_err(), "4×2 necesita 40 bytes");
        assert!(super::decode_image_within(&b, "t.bmp", 40).is_ok());
    }

    /// Todas las skins que se distribuyen (`skins/` del repositorio) cargan; los avisos se
    /// imprimen (`--nocapture`) pero no fallan: muchas skins clásicas omiten hojas opcionales.
    #[test]
    fn repo_skins_load() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skins");
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        let mut n = 0;
        let mut bad = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            let ok_ext = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wsz") || x.eq_ignore_ascii_case("zip"));
            // Carpetas con skin.toml: temas propios (colores), no bitmaps.
            if !(ok_ext || p.is_dir()) || p.join("skin.toml").is_file() {
                continue;
            }
            n += 1;
            match super::Skin::load(&p) {
                Ok(s) => {
                    if !s.warnings.is_empty() {
                        println!("{}: {}", p.display(), s.warnings.join("; "));
                    }
                }
                Err(e) => bad.push(format!("{}: {e}", p.display())),
            }
        }
        println!("{n} skins");
        assert!(bad.is_empty(), "skins que no cargan:\n{}", bad.join("\n"));
    }

    #[test]
    fn load_classic_and_hd() {
        let dir = std::env::temp_dir().join("kinamp_wsz_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wsz = dir.join("Clasico.wsz");
        {
            let f = std::fs::File::create(&wsz).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            z.start_file("Clasico/MAIN.BMP", o).unwrap();
            z.write_all(&bmp(275, 116)).unwrap();
            z.start_file("Clasico/CButtons.bmp", o).unwrap();
            z.write_all(&bmp(100, 36)).unwrap(); // pequeño: aviso
            z.start_file("Clasico/VISCOLOR.TXT", o).unwrap();
            z.write_all(b"1,2,3\n").unwrap();
            z.finish().unwrap();
        }
        let s = Skin::load(&wsz).unwrap();
        assert_eq!(s.scale, 1.0);
        assert_eq!(s.sheet(Sheet::Main).unwrap().w, 275);
        assert_eq!(s.sheet(Sheet::Main).unwrap().get(0, 0), 0xFF0A141E);
        assert_eq!(s.viscolor.as_ref().unwrap()[0], 0xFF010203);
        assert!(s.warnings.iter().any(|w| w.contains("CButtons")), "{:?}", s.warnings);

        let hd = dir.join("HD");
        std::fs::create_dir_all(&hd).unwrap();
        std::fs::write(hd.join("kinamp.toml"), "name = \"HD\"\nscale = 4\n").unwrap();
        std::fs::write(hd.join("main.png"), png(1100, 464, [1, 2, 3, 128])).unwrap();
        let s = Skin::load(&hd).unwrap();
        assert_eq!((s.scale, s.manifest.name.as_str()), (4.0, "HD"));
        assert_eq!(s.sheet(Sheet::Main).unwrap().get(5, 5), 0x80010203);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);

        std::fs::write(hd.join("kinamp.toml"), "scale = -1\n").unwrap();
        assert!(Skin::load(&hd).is_err());
        let names: Vec<_> = discover(std::slice::from_ref(&dir)).into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec!["Clasico", "HD"]);
    }
}
