//! Fuente de reserva que dibuja los glifos de uno en uno. `fontdue` procesa la fuente entera al
//! abrirla: con una china o japonesa son ~170–200 MB y ~300 ms (medido, `cost`). Aquí solo se
//! guarda el fichero (13–19 MB) y se traza cada carácter cuando aparece.

use std::path::Path;

pub struct LazyFont {
    bytes: Vec<u8>,
    index: u32,
}

impl LazyFont {
    pub fn load(path: &Path, index: u32) -> Option<LazyFont> {
        let bytes = std::fs::read(path).ok()?;
        ttf_parser::Face::parse(&bytes, index).ok()?;
        Some(LazyFont { bytes, index })
    }

    /// Cobertura del glifo, con el mismo formato que `fontdue::Font::rasterize`. `None` si la
    /// fuente no tiene el carácter.
    pub fn rasterize(&self, c: char, px: f32) -> Option<(fontdue::Metrics, Vec<u8>)> {
        let face = ttf_parser::Face::parse(&self.bytes, self.index).ok()?;
        let id = face.glyph_index(c)?;
        let scale = px / face.units_per_em() as f32;
        let mut o = Outline { scale, ..Default::default() };
        face.outline_glyph(id, &mut o);
        let mut m = fontdue::Metrics { advance_width: face.glyph_hor_advance(id).unwrap_or(0) as f32 * scale, ..Default::default() };
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in o.lines.iter().flatten() {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        if o.lines.is_empty() {
            return Some((m, Vec::new()));
        }
        (m.xmin, m.ymin) = (x0.floor() as i32, y0.floor() as i32);
        m.width = (x1.ceil() as i32 - m.xmin) as usize;
        m.height = (y1.ceil() as i32 - m.ymin) as usize;
        m.bounds = fontdue::OutlineBounds { xmin: x0, ymin: y0, width: x1 - x0, height: y1 - y0 };
        // Al bitmap: origen arriba a la izquierda, con la y hacia abajo.
        let (ox, oy) = (m.xmin as f32, m.ymin as f32 + m.height as f32);
        let mut cov = Coverage::new(m.width, m.height);
        for [a, b] in &o.lines {
            cov.line((a.0 - ox, oy - a.1), (b.0 - ox, oy - b.1));
        }
        Some((m, cov.finish()))
    }
}

type P = (f32, f32);

/// Contorno ya escalado y con las curvas partidas en segmentos (error < 0,1 px).
#[derive(Default)]
struct Outline {
    scale: f32,
    start: P,
    cur: P,
    lines: Vec<[P; 2]>,
}

impl Outline {
    fn to(&mut self, p: P) {
        self.lines.push([self.cur, p]);
        self.cur = p;
    }
    /// Segmentos para una curva cuya segunda diferencia máxima es `d` píxeles.
    fn steps(d: P, k: f32) -> u32 {
        ((d.0.hypot(d.1) * k).sqrt().ceil() as u32).clamp(1, 64)
    }
    fn scaled(&self, x: f32, y: f32) -> P {
        (x * self.scale, y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.cur = self.scaled(x, y);
        self.start = self.cur;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to(self.scaled(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, b, c) = (self.cur, self.scaled(x1, y1), self.scaled(x, y));
        let n = Self::steps((a.0 - 2.0 * b.0 + c.0, a.1 - 2.0 * b.1 + c.1), 2.5);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let f = |a: f32, b: f32, c: f32| u * u * a + 2.0 * u * t * b + t * t * c;
            self.to((f(a.0, b.0, c.0), f(a.1, b.1, c.1)));
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.cur, self.scaled(x1, y1), self.scaled(x2, y2), self.scaled(x, y));
        let e = |p: P, q: P, r: P| ((p.0 - 2.0 * q.0 + r.0).abs(), (p.1 - 2.0 * q.1 + r.1).abs());
        let (e1, e2) = (e(a, b, c), e(b, c, d));
        let n = Self::steps((e1.0.max(e2.0), e1.1.max(e2.1)), 7.5);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let f = |a: f32, b: f32, c: f32, d: f32| u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d;
            self.to((f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1)));
        }
    }
    fn close(&mut self) {
        self.to(self.start);
    }
}

/// Cobertura exacta por acumulación: cada segmento suma su área con signo en las celdas que cruza y
/// la suma acumulada de cada fila da la cobertura.
struct Coverage {
    w: usize,
    h: usize,
    stride: usize,
    acc: Vec<f32>,
}

impl Coverage {
    fn new(w: usize, h: usize) -> Coverage {
        let stride = w + 2; // un segmento en el borde derecho toca hasta dos celdas más
        Coverage { w, h, stride, acc: vec![0.0; stride * h] }
    }

    fn line(&mut self, a: P, b: P) {
        if a.1 == b.1 {
            return;
        }
        let (dir, a, b) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (b.0 - a.0) / (b.1 - a.1);
        let mut x = a.0;
        for y in a.1.max(0.0) as usize..self.h.min(b.1.ceil().max(0.0) as usize) {
            let dy = (y as f32 + 1.0).min(b.1) - (y as f32).max(a.1);
            let next = x + slope * dy;
            self.row(y, dir * dy, x.min(next), x.max(next));
            x = next;
        }
    }

    /// Tramo dentro de una fila: `d` es su altura con signo, de `x0` a `x1`.
    fn row(&mut self, y: usize, d: f32, x0: f32, x1: f32) {
        let lim = self.w as f32;
        let (x0, x1) = (x0.clamp(0.0, lim), x1.clamp(0.0, lim));
        let row = &mut self.acc[y * self.stride..(y + 1) * self.stride];
        let (i0, i1) = (x0 as usize, x1.ceil() as usize);
        if i1 <= i0 + 1 {
            let right = d * ((x0 + x1) * 0.5 - i0 as f32);
            row[i0] += d - right;
            row[i0 + 1] += right;
            return;
        }
        // Área a la derecha del tramo acumulada hasta el borde derecho de cada celda.
        let k = d / (x1 - x0);
        let area = |e: f32| {
            let t = (e - x0).max(0.0);
            if e <= x1 { 0.5 * k * t * t } else { d * (e - (x0 + x1) * 0.5) }
        };
        let (mut prev, mut before) = (0.0, 0.0);
        for (i, cell) in row.iter_mut().enumerate().take(i1 + 1).skip(i0) {
            let a = area(i as f32 + 1.0);
            let c = a - before; // cobertura de la celda
            *cell += c - prev;
            (prev, before) = (c, a);
        }
    }

    fn finish(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.w * self.h);
        for row in self.acc.chunks_exact(self.stride) {
            let mut s = 0.0;
            out.extend(row[..self.w].iter().map(|v| {
                s += v;
                (s.abs().min(1.0) * 255.0 + 0.5) as u8
            }));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_system_font() -> Option<std::path::PathBuf> {
        crate::gfx::system_font_paths("").into_iter().find(|p| p.exists())
    }

    #[test]
    fn rectangle_coverage() {
        // Cuadrado de 0,5 a 2,5: bordes al 50 %, esquinas al 25 %, centro lleno.
        let mut c = Coverage::new(3, 3);
        let p = [(0.5, 0.5), (2.5, 0.5), (2.5, 2.5), (0.5, 2.5)];
        for i in 0..4 {
            c.line(p[i], p[(i + 1) % 4]);
        }
        assert_eq!(c.finish(), [64, 128, 64, 128, 255, 128, 64, 128, 64]);
        // Triángulo: la mitad del área del cuadrado que lo contiene.
        let mut c = Coverage::new(8, 8);
        for (a, b) in [((0.0, 0.0), (8.0, 8.0)), ((8.0, 8.0), (0.0, 8.0)), ((0.0, 8.0), (0.0, 0.0))] {
            c.line(a, b);
        }
        let sum: u32 = c.finish().iter().map(|&v| v as u32).sum();
        assert!((sum as f32 / 255.0 - 32.0).abs() < 0.1, "{sum}");
    }

    /// Frente a la cobertura real, contada con 32 x 32 muestras por píxel sobre el mismo contorno, con
    /// la fuente del sistema (se salta si no hay ninguna). fontdue se usa para los avances.
    #[test]
    fn matches_supersampling() {
        let Some(path) = first_system_font() else { return };
        let lazy = LazyFont::load(&path, 0).unwrap();
        let full = fontdue::Font::from_bytes(std::fs::read(&path).unwrap(), fontdue::FontSettings::default()).unwrap();
        for c in "AgQ@ñ8&Ωж".chars().filter(|c| full.has_glyph(*c)) {
            for px in [11.0, 16.0, 33.5] {
                let g = lazy.rasterize(c, px).unwrap();
                let f = full.rasterize(c, px);
                assert!((g.0.advance_width - f.0.advance_width).abs() < 0.01, "{c} {px}");
                let (mine, ink) = error(&lazy, c, px, &g);
                let (theirs, _) = error(&lazy, c, px, &f);
                println!("{c} {px}: error {:.2} %, fontdue {:.2} %", mine * 100.0 / ink, theirs * 100.0 / ink);
                assert!(mine <= ink * 0.02, "{c} {px}: {mine} de {ink}");
            }
        }
        assert!(lazy.rasterize('\u{E123}', 16.0).is_none());
    }

    /// (suma de diferencias, tinta total) de un bitmap frente al sobremuestreo, en niveles de 0 a 255.
    fn error(font: &LazyFont, c: char, px: f32, g: &(fontdue::Metrics, Vec<u8>)) -> (f32, f32) {
        const N: i32 = 32;
        let face = ttf_parser::Face::parse(&font.bytes, font.index).unwrap();
        let mut o = Outline { scale: px / face.units_per_em() as f32, ..Default::default() };
        face.outline_glyph(face.glyph_index(c).unwrap(), &mut o);
        let (m, n) = (&g.0, px as i32 * 2);
        let (mut diff, mut ink) = (0.0, 0.0);
        for y in -n..n {
            let mut hits = vec![0; (2 * n) as usize];
            for sy in 0..N {
                let fy = y as f32 + (sy as f32 + 0.5) / N as f32;
                // Cruces de la horizontal con el contorno: regla de giro distinto de cero.
                let mut cross: Vec<(f32, i32)> = o.lines.iter().filter(|[a, b]| (a.1 <= fy) != (b.1 <= fy))
                    .map(|[a, b]| (a.0 + (fy - a.1) * (b.0 - a.0) / (b.1 - a.1), if a.1 < b.1 { 1 } else { -1 })).collect();
                cross.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (mut k, mut wind) = (0, 0);
                for i in 0..2 * n * N {
                    let fx = -n as f32 + (i as f32 + 0.5) / N as f32;
                    while k < cross.len() && cross[k].0 <= fx {
                        wind += cross[k].1;
                        k += 1;
                    }
                    hits[(i / N) as usize] += (wind != 0) as i32;
                }
            }
            for x in -n..n {
                let real = hits[(x + n) as usize] as f32 * 255.0 / (N * N) as f32;
                let (cx, cy) = (x - m.xmin, m.ymin + m.height as i32 - 1 - y);
                let inside = cx >= 0 && cy >= 0 && cx < m.width as i32 && cy < m.height as i32;
                let v = if inside { g.1[cy as usize * m.width + cx as usize] as f32 } else { 0.0 };
                diff += (v - real).abs();
                ink += real;
            }
        }
        (diff, ink)
    }

    /// Coste frente a fontdue con las fuentes grandes de Windows. `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn cost() {
        for (f, text) in [("msyh.ttc", "中文广播电台音乐"), ("YuGothR.ttc", "日本語ラジオ放送"), ("malgun.ttf", "한국어라디오")] {
            let path = Path::new("C:\\Windows\\Fonts").join(f);
            let t = std::time::Instant::now();
            let lazy = LazyFont::load(&path, 0).unwrap();
            let load = t.elapsed();
            let t = std::time::Instant::now();
            let g: Vec<_> = text.chars().map(|c| lazy.rasterize(c, 16.0).unwrap()).collect();
            println!("{f}: {} KB en memoria, abrir {load:?}, {} glifos {:?}", lazy.bytes.len() / 1024, g.len(), t.elapsed());
            let full = fontdue::Font::from_bytes(std::fs::read(&path).unwrap(), fontdue::FontSettings::default()).unwrap();
            for (c, g) in text.chars().zip(&g) {
                let (mine, ink) = error(&lazy, c, 16.0, g);
                let (theirs, _) = error(&lazy, c, 16.0, &full.rasterize(c, 16.0));
                println!("  {c}: error {:.2} %, fontdue {:.2} %", mine * 100.0 / ink, theirs * 100.0 / ink);
            }
        }
    }
}
