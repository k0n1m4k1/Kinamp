//! Grabación paralela asíncrona: el sink de disco se escribe en un hilo propio.
//!
//! El hilo del motor solo copia el bloque (≈ 4096 frames) y lo envía por un canal; la E/S
//! (codificación FLAC, vaciado del `BufWriter`, un USB o un antivirus lentos) ya no frena la
//! reproducción. Orden garantizado: bloques y cambios de dither viajan por el mismo canal.
//!
//! Invariantes:
//! - La reproducción nunca espera al disco: `write` no bloquea (copia + `send`).
//! - Memoria acotada: si lo pendiente supera `cap` bytes, `write` devuelve error y el motor
//!   cierra la grabación (lo ya aceptado se escribe y el fichero se finaliza).
//! - Nunca se trunca: `close` deja que el hilo escriba todo lo pendiente y suelte el sink
//!   (su `Drop` finaliza el fichero); quien quiera esperar hace `join` del `JoinHandle`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use kinamp_core::OutputSink;

/// Tope de audio pendiente de escribir: 512 MiB = 536 870 912 B ≈ 699 s (11,6 min) de
/// retraso en f64 estéreo a 48 kHz (768 000 B/s) antes de abortar la grabación.
pub const REC_QUEUE_CAP: usize = 512 << 20;

enum Msg {
    Block(Vec<f64>),
    Dither(bool),
}

pub struct AsyncRec {
    tx: Option<Sender<Msg>>,
    /// Vectores ya escritos que vuelven para reutilizarse (sin asignar por bloque).
    ret: Receiver<Vec<f64>>,
    pending: Arc<AtomicUsize>,
    failed: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
    cap: usize,
}

impl AsyncRec {
    pub fn new(sink: Box<dyn OutputSink>, cap: usize) -> AsyncRec {
        let (tx, rx) = channel::<Msg>();
        let (rtx, ret) = channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(Mutex::new(None));
        let (p, f) = (pending.clone(), failed.clone());
        let thread = std::thread::Builder::new()
            .name("kinamp-rec".into())
            .spawn(move || writer(sink, rx, rtx, p, f))
            .expect("hilo de grabación");
        AsyncRec { tx: Some(tx), ret, pending, failed, thread: Some(thread), cap }
    }

    /// Encola una copia de `x`. Error = hay que cerrar la grabación (disco que falla o
    /// que no da abasto); la reproducción sigue.
    pub fn write(&mut self, x: &[f64]) -> Result<(), String> {
        if let Some(e) = self.error() {
            return Err(e);
        }
        let bytes = std::mem::size_of_val(x);
        if self.pending.load(Ordering::Acquire) + bytes > self.cap {
            return Err(format!(
                "grabación abortada: el disco no da abasto ({} MiB pendientes)",
                self.pending.load(Ordering::Relaxed) >> 20
            ));
        }
        let mut v = self.ret.try_recv().unwrap_or_default();
        v.clear();
        v.extend_from_slice(x);
        self.pending.fetch_add(bytes, Ordering::AcqRel);
        if let Some(tx) = &self.tx
            && tx.send(Msg::Block(v)).is_err()
        {
            return Err(self.error().unwrap_or_else(|| "grabación: el hilo de escritura terminó".into()));
        }
        Ok(())
    }

    pub fn set_dither(&mut self, on: bool) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Msg::Dither(on));
        }
    }

    /// Error de escritura ocurrido en el hilo (se informa una vez por grabación).
    pub fn error(&self) -> Option<String> {
        self.failed.lock().unwrap().clone()
    }

    /// Bytes encolados aún sin escribir.
    #[cfg(test)]
    pub fn pending_bytes(&self) -> usize {
        self.pending.load(Ordering::Acquire)
    }

    /// Cierra sin esperar: el hilo termina de escribir lo pendiente y finaliza el fichero.
    pub fn close(mut self) -> Option<JoinHandle<()>> {
        self.tx = None;
        self.thread.take()
    }
}

impl Drop for AsyncRec {
    /// Soltar sin `close` = cerrar y esperar (nunca truncar).
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn writer(
    mut sink: Box<dyn OutputSink>,
    rx: Receiver<Msg>,
    ret: Sender<Vec<f64>>,
    pending: Arc<AtomicUsize>,
    failed: Arc<Mutex<Option<String>>>,
) {
    let mut ok = true;
    // Termina cuando el motor suelta el emisor y la cola está vacía.
    for m in rx {
        match m {
            Msg::Dither(on) => sink.set_dither(on),
            Msg::Block(v) => {
                if ok && let Err(e) = sink.write(&v) {
                    *failed.lock().unwrap() = Some(format!("grabación: {e}"));
                    ok = false;
                }
                pending.fetch_sub(std::mem::size_of_val(v.as_slice()), Ordering::AcqRel);
                let _ = ret.send(v);
            }
        }
    }
    drop(sink); // finaliza el fichero (cabecera/STREAMINFO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kinamp_core::{Error, SampleFormat, StreamSpec};
    use std::time::{Duration, Instant};

    #[derive(Debug, PartialEq, Clone)]
    enum Op {
        W(Vec<f64>),
        D(bool),
        Closed,
    }
    struct Fake {
        log: Arc<Mutex<Vec<Op>>>,
        delay: Duration,
        fail_at: Option<usize>,
        n: usize,
    }
    impl OutputSink for Fake {
        fn spec(&self) -> StreamSpec {
            StreamSpec { sample_rate: 48000, channels: 2 }
        }
        fn format(&self) -> SampleFormat {
            SampleFormat::I16
        }
        fn write(&mut self, x: &[f64]) -> kinamp_core::Result<()> {
            std::thread::sleep(self.delay);
            self.n += 1;
            if self.fail_at == Some(self.n) {
                return Err(Error("E/S simulada".into()));
            }
            self.log.lock().unwrap().push(Op::W(x.to_vec()));
            Ok(())
        }
        fn buffered_frames(&self) -> usize {
            0
        }
        fn set_paused(&mut self, _: bool) {}
        fn flush(&mut self) {}
        fn drain(&mut self) {}
        fn set_dither(&mut self, on: bool) {
            self.log.lock().unwrap().push(Op::D(on));
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.log.lock().unwrap().push(Op::Closed);
        }
    }
    fn fake(delay_ms: u64, fail_at: Option<usize>) -> (Box<dyn OutputSink>, Arc<Mutex<Vec<Op>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (Box::new(Fake { log: log.clone(), delay: Duration::from_millis(delay_ms), fail_at, n: 0 }), log)
    }

    #[test]
    fn keeps_order_of_blocks_and_dither() {
        let (s, log) = fake(2, None);
        let mut r = AsyncRec::new(s, REC_QUEUE_CAP);
        r.write(&[1.0, 2.0]).unwrap();
        r.set_dither(true);
        r.write(&[3.0]).unwrap();
        r.set_dither(false);
        r.write(&[4.0, 5.0]).unwrap();
        r.close().unwrap().join().unwrap();
        assert_eq!(
            *log.lock().unwrap(),
            vec![Op::W(vec![1.0, 2.0]), Op::D(true), Op::W(vec![3.0]), Op::D(false), Op::W(vec![4.0, 5.0]), Op::Closed]
        );
    }

    /// Sink de 300 ms por bloque: `write` del motor no espera (medido: µs por bloque).
    #[test]
    fn write_never_waits_for_disk() {
        let (s, log) = fake(300, None);
        let mut r = AsyncRec::new(s, REC_QUEUE_CAP);
        let block = vec![0.25; 4096 * 2];
        let mut t = Vec::new();
        for _ in 0..20 {
            let t0 = Instant::now();
            r.write(&block).unwrap();
            t.push(t0.elapsed().as_secs_f64() * 1e6);
        }
        t.sort_by(f64::total_cmp);
        eprintln!("AsyncRec::write 4096×2 f64 con sink de 300 ms: p50 {:.1} µs, máx {:.1} µs", t[10], t[19]);
        assert!(t[19] < 20_000.0, "máx {} µs", t[19]);
        assert!(r.pending_bytes() > 0);
        // Drop = esperar a vaciar: los 20 bloques escritos y el fichero cerrado.
        drop(r);
        let l = log.lock().unwrap();
        assert_eq!(l.iter().filter(|o| matches!(o, Op::W(_))).count(), 20);
        assert_eq!(l.last(), Some(&Op::Closed));
    }

    #[test]
    fn disk_error_is_reported_and_file_closed() {
        let (s, log) = fake(0, Some(2));
        let mut r = AsyncRec::new(s, REC_QUEUE_CAP);
        r.write(&[1.0]).unwrap();
        r.write(&[2.0]).unwrap();
        let t0 = Instant::now();
        while r.error().is_none() {
            assert!(t0.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(r.write(&[3.0]).unwrap_err().contains("E/S simulada"));
        r.close().unwrap().join().unwrap();
        assert_eq!(*log.lock().unwrap(), vec![Op::W(vec![1.0]), Op::Closed]);
    }

    #[test]
    fn overflow_aborts_but_keeps_accepted_audio() {
        let (s, log) = fake(50, None);
        // Tope de 3 bloques de 1000 f64.
        let mut r = AsyncRec::new(s, 3 * 8000);
        let b = vec![0.5; 1000];
        let mut ok = 0;
        let err = loop {
            match r.write(&b) {
                Ok(()) => ok += 1,
                Err(e) => break e,
            }
        };
        assert!(err.contains("no da abasto"), "{err}");
        assert!((3..=4).contains(&ok), "{ok}");
        r.close().unwrap().join().unwrap();
        let l = log.lock().unwrap();
        assert_eq!(l.iter().filter(|o| matches!(o, Op::W(_))).count(), ok);
        assert_eq!(l.last(), Some(&Op::Closed));
    }
}
