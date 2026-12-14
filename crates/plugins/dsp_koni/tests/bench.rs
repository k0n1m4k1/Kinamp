//! Coste por trama estéreo a 48 kHz (ejecutar en release):
//! cargo test --release -p dsp_koni --test bench -- --ignored --nocapture

mod common;

use std::time::Instant;

use common::*;

#[test]
#[ignore]
fn bench_ns_per_frame() {
    let fs = 48000u32;
    let ch = 2;
    let blk = 512;
    let secs = 2;
    let x = noise(blk * ch * 64, 0.5, 3);
    println!("{:<10} {:>10} {:>12}", "módulo", "ns/trama", "% núcleo");
    for id in MODULES {
        let mut e = make(id, fs, ch, active_params(id));
        let mut out = Vec::with_capacity(blk * ch);
        let nblk = secs * fs as usize / blk;
        let mut best = f64::MAX;
        // 15 repeticiones de 2 s de audio; se toma la mejor (robusto a carga ajena en la máquina).
        for _ in 0..15 {
            let t = Instant::now();
            for b in 0..nblk {
                out.clear();
                let s = (b % 64) * blk * ch;
                e.process(&x[s..s + blk * ch], &mut out);
            }
            std::hint::black_box(&out);
            best = best.min(t.elapsed().as_nanos() as f64 / (nblk * blk) as f64);
        }
        println!("{id:<10} {best:>10.1} {:>11.3}%", best * fs as f64 / 1e9 * 100.0);
    }
}
