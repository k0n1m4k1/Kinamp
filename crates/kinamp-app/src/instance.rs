//! Instancia única por carpeta de configuración.
//!
//! - La primera instancia toma un cerrojo exclusivo (`instance.lock`, `File::try_lock`:
//!   LockFileEx / flock; el SO lo suelta aunque el proceso muera) y escucha en
//!   `127.0.0.1:<puerto efímero>`; puerto, token aleatorio de 128 bits y PID van en
//!   `instance.port`.
//! - Las siguientes envían sus rutas (absolutas: el cwd difiere) y salen.
//! - Agrupado: «Abrir con» sobre N ficheros en el Explorador lanza N procesos con un
//!   fichero cada uno; Linux (`%F`) lanza uno con todos. Las peticiones que llegan con
//!   menos de [`GAP`] entre sí forman un lote (tope [`MAX_BATCH`]); la UI decide con el
//!   tamaño del lote: 1 fichero → reproducirlo; varios → encolarlos.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Hueco máximo entre peticiones del mismo lote.
pub const GAP: Duration = Duration::from_millis(350);
/// Duración máxima de un lote.
pub const MAX_BATCH: Duration = Duration::from_secs(3);
const MAGIC: &str = "KINAMP1";

pub struct Primary {
    _lock: File,
    rx: mpsc::Receiver<Vec<PathBuf>>,
    tx: mpsc::Sender<Vec<PathBuf>>,
}

pub enum Role {
    /// Esta es la instancia principal (o no hay instancia única posible: `None` en `Primary`).
    Primary(Option<Primary>),
    /// Las rutas se entregaron a la instancia principal: salir.
    Forwarded,
}

fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut s = String::new();
    for i in 0..2u64 {
        // RandomState se siembra con aleatoriedad del SO por proceso.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(Instant::now().elapsed().as_nanos() ^ u128::from(std::process::id()));
        s.push_str(&format!("{:016x}", h.finish()));
    }
    s
}

fn absolute(p: &Path) -> PathBuf {
    if p.is_absolute() || kinamp_core::is_url(p) {

        return p.to_path_buf();
    }
    std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| p.to_path_buf())
}

/// Decide el papel de este proceso. `files` son los argumentos de la línea de órdenes.
pub fn acquire(dir: &Path, files: &[PathBuf]) -> Role {
    let _ = std::fs::create_dir_all(dir);
    let Ok(lock) = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("instance.lock")) else {
        return Role::Primary(None);
    };
    match lock.try_lock() {
        Ok(()) => Role::Primary(serve(dir, lock)),
        Err(std::fs::TryLockError::WouldBlock) => {
            // La principal puede estar arrancando y aún no haber escrito el puerto: reintentar.
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(3) {
                if forward(dir, files).is_ok() {
                    return Role::Forwarded;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Role::Primary(None)
        }
        Err(_) => Role::Primary(None),
    }
}

fn serve(dir: &Path, lock: File) -> Option<Primary> {
    let l = TcpListener::bind("127.0.0.1:0").ok()?;
    let port = l.local_addr().ok()?.port();
    let tok = token();
    let tmp = dir.join("instance.port.tmp");
    std::fs::write(&tmp, format!("{port} {tok} {}\n", std::process::id())).ok()?;
    std::fs::rename(&tmp, dir.join("instance.port")).ok()?;
    let (tx, rx) = mpsc::channel();
    let tx2 = tx.clone();
    std::thread::Builder::new()
        .name("kinamp-instance".into())
        .spawn(move || {
            for c in l.incoming().flatten() {
                if let Some(v) = receive(c, &tok) {
                    let _ = tx2.send(v);
                }
            }
        })
        .ok()?;
    Some(Primary { _lock: lock, rx, tx })
}

fn receive(mut c: TcpStream, tok: &str) -> Option<Vec<PathBuf>> {
    c.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut data = Vec::new();
    (&mut c).take(1 << 20).read_to_end(&mut data).ok()?;
    let mut lines = BufReader::new(&data[..]).lines().map_while(|l| l.ok());
    if lines.next()? != format!("{MAGIC} {tok}") {
        return None;
    }
    let v = lines.filter(|l| !l.is_empty()).map(PathBuf::from).collect();
    let _ = c.write_all(b"ok\n");
    Some(v)
}

fn forward(dir: &Path, files: &[PathBuf]) -> std::io::Result<()> {
    let s = std::fs::read_to_string(dir.join("instance.port"))?;
    let mut it = s.split_whitespace();
    let bad = || std::io::Error::other("instance.port corrupto");
    let port: u16 = it.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let tok = it.next().ok_or_else(bad)?;
    let pid: u32 = it.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let mut c = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500))?;
    // Permite que la principal pase a primer plano (Windows lo impide a procesos en
    // segundo plano salvo que el proceso en primer plano lo autorice).
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
    let _ = pid;
    let mut msg = format!("{MAGIC} {tok}\n");
    for f in files {
        msg.push_str(&absolute(f).to_string_lossy());
        msg.push('\n');
    }
    c.write_all(msg.as_bytes())?;
    c.shutdown(std::net::Shutdown::Write)?;
    c.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut ack = String::new();
    c.read_to_string(&mut ack)?;
    if ack.trim() == "ok" { Ok(()) } else { Err(std::io::Error::other("sin confirmación")) }
}

impl Primary {
    /// Las rutas de la propia línea de órdenes entran en el mismo lote que las reenviadas.
    pub fn push_own(&self, files: Vec<PathBuf>) {
        let _ = self.tx.send(files.iter().map(|f| absolute(f)).collect());
    }

    /// Hilo agrupador: llama a `deliver` una vez por lote. Una petición sin rutas
    /// (segunda ejecución sin argumentos) produce un lote vacío: traer al frente.
    pub fn run_batcher(self, deliver: impl Fn(Vec<PathBuf>) + Send + 'static) {
        let Primary { _lock, rx, tx } = self;
        drop(tx);
        let _ = std::thread::Builder::new().name("kinamp-batch".into()).spawn(move || {
            let _lock = _lock; // el cerrojo vive lo que el proceso
            while let Ok(first) = rx.recv() {
                let t0 = Instant::now();
                let mut batch = first;
                while t0.elapsed() < MAX_BATCH {
                    match rx.recv_timeout(GAP) {
                        Ok(v) => batch.extend(v),
                        Err(_) => break,
                    }
                }
                deliver(batch);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 principal + 5 procesos «simulados» (hilos) que reenvían a la vez → un solo lote
    /// con las 6 rutas; después una petición aislada → lote de 1.
    #[test]
    fn forward_and_batch() {
        let dir = std::env::temp_dir().join(format!("kinamp-inst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let Role::Primary(Some(p)) = acquire(&dir, &[]) else { panic!("debía ser principal") };
        p.push_own(vec![PathBuf::from("/m/0.mp3")]);
        let (btx, brx) = mpsc::channel();
        p.run_batcher(move |b| btx.send((Instant::now(), b)).unwrap());
        let t = Instant::now();
        let hs: Vec<_> = (1..6)
            .map(|i| {
                let d = dir.clone();
                std::thread::spawn(move || matches!(acquire(&d, &[PathBuf::from(format!("/m/{i}.mp3"))]), Role::Forwarded))
            })
            .collect();
        assert!(hs.into_iter().all(|h| h.join().unwrap()));
        let fwd_ms = t.elapsed().as_secs_f64() * 1e3;
        let (at, mut b) = brx.recv_timeout(Duration::from_secs(5)).unwrap();
        b.sort();
        println!("5 reenvíos en {fwd_ms:.1} ms; lote de {} entregado a {:.0} ms", b.len(), at.duration_since(t).as_secs_f64() * 1e3);
        assert_eq!(b.len(), 6);
        assert!(matches!(acquire(&dir, &[dir.join("solo.mp3")]), Role::Forwarded));
        let (_, b) = brx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(b, vec![dir.join("solo.mp3")]);
        // Token incorrecto: rechazado sin lote.
        let s = std::fs::read_to_string(dir.join("instance.port")).unwrap();
        let port: u16 = s.split_whitespace().next().unwrap().parse().unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(b"KINAMP1 malo\n/m/x.mp3\n").unwrap();
        c.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(brx.recv_timeout(Duration::from_millis(800)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
