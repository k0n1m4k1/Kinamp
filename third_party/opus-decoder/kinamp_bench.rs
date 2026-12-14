//! Cronometraje temporal (KINAMP opus-decoder patch): ×tiempo real y latencia seek+read.
use std::path::PathBuf;
use std::time::Instant;

use kinamp_core::InputConfig;

// Contador de asignaciones (solo medición en este ejemplo temporal).
struct Count;
static ALLOCS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
unsafe impl std::alloc::GlobalAlloc for Count {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(p, l) }
    }
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.realloc(p, l, n) }
    }
}
#[global_allocator]
static GLOBAL: Count = Count;

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/gen");
    let reps: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(5);
    let p = in_ogg::plugin();
    if let Some(dump) = std::env::args().nth(2) {
        // Volcado f64 LE de la decodificación completa de cada fixture.
        for n in ["tone.opus", "tone_mono.opus", "tone_odd.opus", "clicks.opus", "chirp.opus", "tone_gain.opus", "tone51.opus"] {
            let mut d = p.open(&dir.join(n), &InputConfig::default()).unwrap();
            let mut v = Vec::new();
            while d.read(&mut v).unwrap() > 0 {}
            let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            std::fs::write(PathBuf::from(&dump).join(format!("{n}.f64")), b).unwrap();
        }
        return;
    }
    for n in ["tone.opus", "tone51.opus", "tone_mono.opus", "clicks.opus", "chirp.opus"] {
        let path = dir.join(n);
        let mut times = Vec::new();
        let mut frames = 0usize;
        {
            let mut d = p.open(&path, &InputConfig::default()).unwrap();
            let mut v = Vec::with_capacity(48_000 * 8 * 8);
            let a0 = ALLOCS.load(std::sync::atomic::Ordering::Relaxed);
            while d.read(&mut v).unwrap() > 0 {}
            let a = ALLOCS.load(std::sync::atomic::Ordering::Relaxed) - a0;
            let pk = (v.len() / d.info().channels as usize) as f64 / 960.0;
            println!("{n}: {a} asignaciones en la decodificación completa ({:.1} por paquete de 20 ms)", a as f64 / pk);
        }
        let mut ch = 0usize;
        for _ in 0..reps {
            let mut d = p.open(&path, &InputConfig::default()).unwrap();
            ch = d.info().channels as usize;
            let mut v = Vec::new();
            let t = Instant::now();
            while d.read(&mut v).unwrap() > 0 {}
            times.push(t.elapsed().as_secs_f64());
            frames = v.len() / ch;
        }
        times.sort_by(f64::total_cmp);
        let med = times[times.len() / 2];
        let dur = frames as f64 / 48_000.0;
        // Latencia seek + primer read (pre-roll incluido), mediana de 21.
        let mut d = p.open(&path, &InputConfig::default()).unwrap();
        let mut lat = Vec::new();
        for k in 0..21 {
            let s = 0.5 + (k % 7) as f64 * 0.2;
            let mut v = Vec::new();
            let t = Instant::now();
            d.seek(s).unwrap();
            d.read(&mut v).unwrap();
            lat.push(t.elapsed().as_secs_f64() * 1e3);
        }
        lat.sort_by(f64::total_cmp);
        println!(
            "{n:15} ch={ch} dur={dur:.3}s  decode med={:.2} ms (min {:.2}, max {:.2})  x{:.1} tiempo real  {:.2} % de un núcleo  seek+read med={:.3} ms max={:.3} ms",
            med * 1e3, times[0] * 1e3, times[times.len() - 1] * 1e3, dur / med, 100.0 * med / dur, lat[10], lat[20]
        );
    }
}
