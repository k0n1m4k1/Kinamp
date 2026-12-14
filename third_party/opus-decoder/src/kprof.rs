//! KINAMP: cronometraje por sección, solo con `--cfg kinamp_opus_prof` (coste cero sin él).

#[cfg(kinamp_opus_prof)]
mod imp {
    use core::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    pub(crate) const NAMES: [&str; 24] = [
        "decode(total)", "celt_frame", "silk_frame", "coarse+tf+alloc+fine", "quant_all_bands",
        "anti_collapse+finalise", "denormalise", "mdct_backward", "fft", "postfilter(comb)",
        "deemph+i16", "otros", "L:cabecera", "L:energia+alloc", "L:pre-bands", "L:bands",
        "L:collapse-probe", "L:finalise", "L:denorm+estereo", "L:mem-shift", "L:sintesis",
        "L:postfilter", "L:estado-energia", "L:salida",
    ];
    static ACC: [AtomicU64; 24] = [const { AtomicU64::new(0) }; 24];
    static CNT: [AtomicU64; 24] = [const { AtomicU64::new(0) }; 24];

    /// Cronómetro por vueltas: `mark(i)` suma lo transcurrido desde la marca anterior.
    pub(crate) struct Lap(Instant);
    impl Lap {
        #[inline]
        pub(crate) fn new() -> Self {
            Self(Instant::now())
        }
        #[inline]
        pub(crate) fn mark(&mut self, i: usize) {
            let now = Instant::now();
            ACC[i].fetch_add((now - self.0).as_nanos() as u64, Ordering::Relaxed);
            CNT[i].fetch_add(1, Ordering::Relaxed);
            self.0 = now;
        }
    }

    pub(crate) struct Scope(usize, Instant);
    impl Scope {
        #[inline]
        pub(crate) fn new(i: usize) -> Self {
            Self(i, Instant::now())
        }
    }
    impl Drop for Scope {
        #[inline]
        fn drop(&mut self) {
            ACC[self.0].fetch_add(self.1.elapsed().as_nanos() as u64, Ordering::Relaxed);
            CNT[self.0].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn report() {
        let total = ACC[0].load(Ordering::Relaxed).max(1) as f64;
        let mut s = String::from("kprof:");
        for (i, n) in NAMES.iter().enumerate() {
            let a = ACC[i].load(Ordering::Relaxed) as f64;
            let c = CNT[i].load(Ordering::Relaxed);
            if c > 0 {
                s += &format!(" | {n}={:.1}ms {:.1}% n={c}", a / 1e6, 100.0 * a / total);
            }
        }
        eprintln!("{s}");
    }
}

#[cfg(not(kinamp_opus_prof))]
mod imp {
    pub(crate) struct Scope;
    impl Scope {
        #[inline(always)]
        pub(crate) fn new(_i: usize) -> Self {
            Self
        }
    }
    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn report() {}

    pub(crate) struct Lap;
    impl Lap {
        #[inline(always)]
        pub(crate) fn new() -> Self {
            Self
        }
        #[inline(always)]
        pub(crate) fn mark(&mut self, _i: usize) {}
    }
}

#[allow(unused_imports)]
pub(crate) use imp::{Lap, Scope, report};
