//! Backend FFmpeg por subproceso: `ffprobe` da formato y metadatos; `ffmpeg` entrega la
//! primera pista de audio como PCM f32 little-endian a su frecuencia y canales nativos
//! (sin remuestreo: `-f f32le -c:a pcm_f32le`). Seek = relanzar con `-ss`.
//!
//! La salida de `ffmpeg` se lee en un hilo aparte: si deja de mandar audio sin terminar (stream
//! atascado), `read` se rinde a los [`STALL`] segundos con un error en vez de bloquear el motor,
//! que así atiende Stop y el cierre; al soltar el decoder se mata el proceso.
//!
//! Lo usan `in_net` (mms:// y rtsp://: en Linux y macOS, y en Windows con
//! `KINAMP_NET_BACKEND=ffmpeg`) e `in_wma` en macOS (ficheros: [`FfDecoder::open_file`]).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kinamp_core::{Decoder, Result, StreamSpec, TrackInfo, err};

const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// Sin audio de `ffmpeg` durante este tiempo: el stream se da por atascado (como `in_http`).
pub const STALL: Duration = Duration::from_secs(10);

/// Trozos de la salida de `ffmpeg`; uno vacío = fin. Cola corta: el hilo no lee más de lo que
/// el motor va pidiendo.
type Chunks = Receiver<std::io::Result<Vec<u8>>>;

fn reader(mut out: ChildStdout) -> Chunks {
    let (tx, rx) = sync_channel(4);
    let _ = std::thread::Builder::new().name("kinamp-ffmpeg-read".into()).spawn(move || {
        loop {
            let mut b = vec![0u8; 64 * 1024];
            match out.read(&mut b) {
                Ok(n) => {
                    b.truncate(n);
                    if tx.send(Ok(b)).is_err() || n == 0 {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });
    rx
}

fn tool(name: &str) -> PathBuf {
    match std::env::var_os("KINAMP_FFMPEG").map(PathBuf::from) {
        Some(ff) if name == "ffmpeg" => ff,
        Some(ff) => ff.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
        None => {
            let macos = cfg!(target_os = "macos");
            let in_path = macos && std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
            mac_fallback(name, in_path, macos, &MAC_BIN_DIRS).unwrap_or_else(|| PathBuf::from(name))
        }
    }
}

/// Donde instalan FFmpeg Homebrew (Apple Silicon e Intel) y MacPorts.
const MAC_BIN_DIRS: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"];

/// macOS: una aplicación abierta desde Finder o el Dock no hereda el `PATH` de la terminal
/// (solo `/usr/bin:/bin:/usr/sbin:/sbin`), así que el FFmpeg de Homebrew no se encontraría
/// por su nombre. Si no está en el `PATH`, se busca en `dirs`. En los demás sistemas, nada.
fn mac_fallback(name: &str, in_path: bool, macos: bool, dirs: &[&str]) -> Option<PathBuf> {
    if !macos || in_path {
        return None;
    }
    dirs.iter().map(|d| PathBuf::from(d).join(name)).find(|p| p.is_file())
}

/// Título por defecto de un stream: último segmento de la ruta o el host.
pub fn url_title(url: &str) -> String {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let seg = path.rsplit('/').find(|s| !s.is_empty()).unwrap_or("");
    if seg.is_empty() { host.to_string() } else { seg.replace("%20", " ") }
}

fn transport_args(url: &str) -> Vec<&'static str> {
    if url.to_ascii_lowercase().starts_with("rtsp") { vec!["-rtsp_transport", "tcp"] } else { Vec::new() }
}

/// URLs a probar: FFmpeg no registra `mms://`; se prueba mmsh y después mmst.
fn candidates(url: &str) -> Vec<String> {
    match url.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("mms") => vec![format!("mmsh://{r}"), format!("mmst://{r}")],
        Some((s, r)) if s.eq_ignore_ascii_case("rtspt") || s.eq_ignore_ascii_case("rtspu") => vec![format!("rtsp://{r}")],
        _ => vec![url.to_string()],
    }
}

struct Probe {
    sample_rate: u32,
    channels: u16,
    codec: String,
    duration: Option<f64>,
    bitrate: Option<u32>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
}

fn run_probe(url: &str) -> Result<Probe> {
    let mut cmd = Command::new(tool("ffprobe"));
    cmd.args(["-v", "error"])
        .args(transport_args(url))
        .args(["-select_streams", "a:0", "-show_entries", "stream=sample_rate,channels,codec_name,bit_rate:format=duration,bit_rate:format_tags=title,icy-name,artist,album", "-of", "default=noprint_wrappers=1", url])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| err!("no se pudo ejecutar ffprobe ({e}); instale FFmpeg o defina KINAMP_FFMPEG"))?;
    let t = Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if t.elapsed() > PROBE_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err!("ffprobe: sin respuesta en {} s", PROBE_TIMEOUT.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(err!("ffprobe: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let mut p = Probe { sample_rate: 0, channels: 0, codec: String::new(), duration: None, bitrate: None, title: None, artist: None, album: None };
    for l in text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let num = v.trim().parse::<f64>().ok();
        match k.trim() {
            "sample_rate" => p.sample_rate = num.unwrap_or(0.0) as u32,
            "channels" => p.channels = num.unwrap_or(0.0) as u16,
            "codec_name" => p.codec = v.trim().to_ascii_uppercase(),
            "duration" => p.duration = num.filter(|d| *d > 0.0),
            "bit_rate" => p.bitrate = p.bitrate.or(num.map(|b| (b / 1000.0).round() as u32)),
            "TAG:title" | "TAG:icy-name" if !v.trim().is_empty() => p.title = Some(v.trim().to_string()),
            "TAG:artist" if !v.trim().is_empty() => p.artist = Some(v.trim().to_string()),
            "TAG:album" if !v.trim().is_empty() => p.album = Some(v.trim().to_string()),
            _ => {}
        }
    }
    if p.sample_rate == 0 || p.channels == 0 {
        return Err(err!("ffprobe: sin pista de audio en {url}"));
    }
    Ok(p)
}

pub struct FfDecoder {
    url: String,
    child: Child,
    out: Chunks,
    err: Arc<Mutex<String>>,
    info: TrackInfo,
    spec: StreamSpec,
    pending: Vec<u8>,
    frames: u64,
    stall: Duration,
}

fn spawn(url: &str, from: f64) -> Result<(Child, Chunks, Arc<Mutex<String>>)> {
    let mut cmd = Command::new(tool("ffmpeg"));
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error"]).args(transport_args(url));
    if from > 0.0 {
        cmd.args(["-ss", &format!("{from:.6}")]);
    }
    cmd.args(["-i", url, "-vn", "-map", "0:a:0", "-f", "f32le", "-c:a", "pcm_f32le", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| err!("no se pudo ejecutar ffmpeg ({e}); instale FFmpeg o defina KINAMP_FFMPEG"))?;
    let out = child.stdout.take().ok_or_else(|| err!("ffmpeg sin stdout"))?;
    let err = Arc::new(Mutex::new(String::new()));
    if let Some(mut e) = child.stderr.take() {
        let sink = err.clone();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            *sink.lock().unwrap() = s;
        });
    }
    Ok((child, reader(out), err))
}

impl FfDecoder {
    pub fn open(url: &str) -> Result<FfDecoder> {
        let mut last = err!("sin candidatos");
        for u in candidates(url) {
            match run_probe(&u) {
                Ok(p) => {
                    let (child, out, err) = spawn(&u, 0.0)?;
                    let info = TrackInfo {
                        title: p.title.or_else(|| Some(url_title(url))),
                        duration: p.duration,
                        sample_rate: p.sample_rate,
                        channels: p.channels,
                        bitrate_kbps: p.bitrate,
                        codec: p.codec,
                        ..Default::default()
                    };
                    let spec = StreamSpec { sample_rate: p.sample_rate, channels: p.channels };
                    return Ok(FfDecoder { url: u, child, out, err, info, spec, pending: Vec::new(), frames: 0, stall: STALL });
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Fichero local (WMA en macOS): como [`Self::open`], más artista y álbum de las etiquetas;
    /// sin título, el nombre del fichero. La ruta se pasa absoluta para que FFmpeg no tome un
    /// nombre con «:» por un protocolo ni uno que empiece por «-» por una opción.
    pub fn open_file(path: &Path) -> Result<FfDecoder> {
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let url = abs.to_string_lossy().into_owned();
        let p = run_probe(&url)?;
        let (child, out, err) = spawn(&url, 0.0)?;
        let info = TrackInfo {
            title: p.title.or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned())),
            artist: p.artist,
            album: p.album,
            duration: p.duration,
            sample_rate: p.sample_rate,
            channels: p.channels,
            bitrate_kbps: p.bitrate,
            codec: p.codec,
            ..Default::default()
        };
        let spec = StreamSpec { sample_rate: p.sample_rate, channels: p.channels };
        Ok(FfDecoder { url, child, out, err, info, spec, pending: Vec::new(), frames: 0, stall: STALL })
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Decoder for FfDecoder {
    fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn spec(&self) -> StreamSpec {
        self.spec
    }
    fn read(&mut self, out: &mut Vec<f64>) -> Result<usize> {
        let frame = 4 * self.spec.channels as usize;
        loop {
            let buf = match self.out.recv_timeout(self.stall) {
                Ok(r) => r?,
                Err(RecvTimeoutError::Disconnected) => Vec::new(),
                Err(RecvTimeoutError::Timeout) => {
                    self.stop();
                    return Err(err!("ffmpeg: no llega audio desde hace {} s", self.stall.as_secs()));
                }
            };
            let n = buf.len();
            if n == 0 {
                let st = self.child.wait()?;
                if !st.success() && self.frames == 0 {
                    // Esperar al hilo de stderr unos ms para dar el mensaje real.
                    std::thread::sleep(Duration::from_millis(50));
                    return Err(err!("ffmpeg: {}", self.err.lock().unwrap().trim()));
                }
                return Ok(0);
            }
            self.pending.extend_from_slice(&buf[..n]);
            let whole = self.pending.len() / frame * frame;
            if whole == 0 {
                continue;
            }
            out.extend(self.pending[..whole].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b) as f64));
            self.pending.drain(..whole);
            let frames = whole / frame;
            self.frames += frames as u64;
            return Ok(frames);
        }
    }
    fn seek(&mut self, secs: f64) -> Result<f64> {
        if self.info.duration.is_none() {
            return Err(err!("stream en directo: sin seek"));
        }
        self.stop();
        let (child, out, err) = spawn(&self.url, secs.max(0.0))?;
        (self.child, self.out, self.err) = (child, out, err);
        self.pending.clear();
        self.frames = 0;
        Ok(secs.max(0.0))
    }
}

impl Drop for FfDecoder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un proceso que deja su salida abierta sin mandar nada: `read` se rinde con un error al
    /// plazo, no se queda esperando, y soltar el decoder no espera al proceso.
    #[test]
    fn stalled_ffmpeg_does_not_block() {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command", "Start-Sleep 30"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
        let out = reader(child.stdout.take().unwrap());
        let spec = StreamSpec { sample_rate: 44100, channels: 2 };
        let mut d = FfDecoder {
            url: String::new(),
            child,
            out,
            err: Default::default(),
            info: TrackInfo::default(),
            spec,
            pending: Vec::new(),
            frames: 0,
            stall: Duration::from_millis(300),
        };
        let t = Instant::now();
        let e = d.read(&mut Vec::new()).unwrap_err();
        assert!(e.to_string().contains("no llega audio"), "{e}");
        drop(d);
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[test]
    fn homebrew_fallback_only_on_macos_and_outside_path() {
        let dir = std::env::temp_dir().join(format!("kinamp-ffbin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ffmpeg"), b"").unwrap();
        let d = dir.to_str().unwrap();
        let dirs = ["/no/existe", d];
        assert_eq!(mac_fallback("ffmpeg", false, true, &dirs), Some(dir.join("ffmpeg")));
        assert_eq!(mac_fallback("ffprobe", false, true, &dirs), None, "no instalado ahí");
        assert_eq!(mac_fallback("ffmpeg", true, true, &dirs), None, "el del PATH manda");
        assert_eq!(mac_fallback("ffmpeg", false, false, &dirs), None, "solo macOS");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
