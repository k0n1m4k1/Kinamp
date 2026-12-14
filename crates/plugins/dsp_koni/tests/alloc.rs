//! Ninguna reserva de memoria en `process`/`set` en régimen estable (asignador global con contador
//! activado solo en el hilo y el tramo medidos).

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if ON.with(|o| o.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if ON.with(|o| o.get()) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

#[test]
fn no_allocations_in_process() {
    for id in MODULES {
        for ch in [1usize, 2, 6] {
            let mut e = make(id, 48000, ch, active_params(id));
            let x = noise(512 * ch, 0.8, 1);
            let mut out = Vec::with_capacity(x.len());
            e.process(&x, &mut out); // calentamiento
            let settings = dsp_koni::plugin().modules().into_iter().find(|m| m.id == id).unwrap().settings;
            ALLOCS.store(0, Ordering::Relaxed);
            ON.with(|o| o.set(true));
            for i in 0..400 {
                if i % 50 == 0 {
                    // set() también ocurre en el hilo de audio: valores por defecto y alternativos.
                    for s in &settings {
                        e.set(s.key, if i % 100 == 0 { s.default.as_str() } else { "0.5" });
                    }
                }
                out.clear();
                e.process(&x, &mut out);
            }
            ON.with(|o| o.set(false));
            let n = ALLOCS.load(Ordering::Relaxed);
            println!("{id:<10} ch={ch}: {n} reservas en 400 bloques de 512 tramas");
            assert_eq!(n, 0, "{id} ch={ch}");
        }
    }
}
