//! RTSP de extremo a extremo contra un servidor RTSP mínimo en el propio test (L16).
//! El backend FFmpeg necesita `ffmpeg`/`ffprobe` en el PATH o `KINAMP_FFMPEG`; si no
//! están, ese test se salta con aviso.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;

fn testdata(f: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/gen").join(f)
}

fn have_ffmpeg() -> bool {
    Command::new(ffmpeg_path()).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn ffmpeg_path() -> PathBuf {
    std::env::var_os("KINAMP_FFMPEG").map(PathBuf::from).unwrap_or_else(|| "ffmpeg".into())
}

/// Servidor RTSP mínimo (pruebas): OPTIONS, DESCRIBE, SETUP (RTP intercalado en TCP o
/// UDP), PLAY, GET_PARAMETER, TEARDOWN. Audio L16 big-endian 44,1 kHz estéreo (RFC 3551)
/// en paquetes de 10 ms a ritmo real, en bucle sobre `tone.wav`.
struct Server(Arc<AtomicBool>);
impl Drop for Server {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn pcm_be() -> Vec<u8> {
    let b = std::fs::read(testdata("tone.wav")).unwrap();
    b[44..].as_chunks::<2>().0.iter().flat_map(|c| [c[1], c[0]]).collect()
}

fn rtsp_session(c: std::net::TcpStream, url: String, stop: Arc<AtomicBool>, pcm: Arc<Vec<u8>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut w = c;
    let playing = Arc::new(AtomicBool::new(false));
    let mut udp_dst: Option<std::net::SocketAddr> = None;
    let mut interleaved = false;
    loop {
        let mut head = Vec::new();
        loop {
            let mut l = String::new();
            if r.read_line(&mut l).unwrap_or(0) == 0 {
                playing.store(false, Ordering::Relaxed);
                return;
            }
            if l.trim().is_empty() {
                break;
            }
            head.push(l.trim().to_string());
        }
        let hv = |n: &str| head.iter().find_map(|h| h.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.trim().to_string()));
        if let Some(n) = hv("Content-Length").and_then(|n| n.parse::<usize>().ok()) {
            let mut b = vec![0; n];
            let _ = r.read_exact(&mut b);
        }
        let method = head[0].split_whitespace().next().unwrap_or("").to_string();
        let cseq = hv("CSeq").unwrap_or_default();
        let mut extra = String::new();
        let mut body = String::new();
        match method.as_str() {
            "OPTIONS" => extra.push_str("Public: OPTIONS, DESCRIBE, SETUP, PLAY, GET_PARAMETER, TEARDOWN\r\n"),
            "DESCRIBE" => {
                body = "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=Kinamp test\r\nc=IN IP4 0.0.0.0\r\nt=0 0\r\nm=audio 0 RTP/AVP 97\r\na=rtpmap:97 L16/44100/2\r\na=control:trackID=0\r\n".to_string();
                extra.push_str(&format!("Content-Base: {url}/\r\nContent-Type: application/sdp\r\n"));
            }
            "SETUP" => {
                let tr = hv("Transport").unwrap_or_default();
                if tr.contains("interleaved") || tr.contains("/TCP") {
                    interleaved = true;
                    extra.push_str("Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n");
                } else if let Some(cp) = tr.split(';').find_map(|p| p.strip_prefix("client_port=")) {
                    let a: u16 = cp.split('-').next().unwrap().parse().unwrap();
                    udp_dst = Some(([127, 0, 0, 1], a).into());
                    extra.push_str(&format!("Transport: RTP/AVP;unicast;client_port={cp};server_port=6970-6971\r\n"));
                }
                extra.push_str("Session: 12345678;timeout=60\r\n");
            }
            "PLAY" => {
                extra.push_str("Session: 12345678\r\n");
                if !playing.swap(true, Ordering::Relaxed) {
                    let (mut tcp, dst, pl, st, pcm) = (w.try_clone().unwrap(), udp_dst, playing.clone(), stop.clone(), pcm.clone());
                    let inter = interleaved;
                    std::thread::spawn(move || {
                        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
                        let (pkt, t0) = (441 * 4, Instant::now());
                        let (mut seq, mut off, mut k) = (0u16, 0usize, 0u64);
                        while pl.load(Ordering::Relaxed) && !st.load(Ordering::Relaxed) {
                            let mut rtp = vec![0x80, 97];
                            rtp.extend(seq.to_be_bytes());
                            rtp.extend(((k * 441) as u32).to_be_bytes());
                            rtp.extend(0x4b494e41u32.to_be_bytes());
                            for _ in 0..pkt {
                                rtp.push(pcm[off]);
                                off = (off + 1) % pcm.len();
                            }
                            let ok = if inter {
                                let mut f = vec![b'$', 0];
                                f.extend((rtp.len() as u16).to_be_bytes());
                                f.extend(&rtp);
                                tcp.write_all(&f).is_ok()
                            } else {
                                dst.is_some_and(|d| udp.send_to(&rtp, d).is_ok())
                            };
                            if !ok {
                                return;
                            }
                            seq = seq.wrapping_add(1);
                            k += 1;
                            // Ritmo real con 200 ms de adelanto inicial.
                            let due = t0 + Duration::from_millis((k * 10).saturating_sub(200));
                            if let Some(d) = due.checked_duration_since(Instant::now()) {
                                std::thread::sleep(d);
                            }
                        }
                    });
                }
            }
            "TEARDOWN" => playing.store(false, Ordering::Relaxed),
            _ => {}
        }
        let resp = format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len());
        if w.write_all(resp.as_bytes()).is_err() {
            playing.store(false, Ordering::Relaxed);
            return;
        }
    }
}

fn rtsp_server() -> (String, Server) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("rtsp://127.0.0.1:{}/live", l.local_addr().unwrap().port());
    let stop = Arc::new(AtomicBool::new(false));
    let pcm = Arc::new(pcm_be());
    let (u, s) = (url.clone(), stop.clone());
    l.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        while !s.load(Ordering::Relaxed) {
            match l.accept() {
                Ok((c, _)) => {
                    c.set_nonblocking(false).unwrap();
                    let (u, s, p) = (u.clone(), s.clone(), pcm.clone());
                    std::thread::spawn(move || rtsp_session(c, u, s, p));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    (url, Server(stop))
}

fn rms(x: &[f64]) -> f64 {
    (x.iter().map(|v| v * v).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

fn reference_rms() -> f64 {
    // tone.wav: PCM 16 bit estéreo con cabecera de 44 bytes.
    let b = std::fs::read(testdata("tone.wav")).unwrap();
    let s: Vec<f64> = b[44..].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f64 / 32768.0).collect();
    rms(&s)
}

/// Lee `secs` de audio; devuelve (muestras, ms hasta el primer audio).
fn pull(d: &mut dyn Decoder, secs: f64) -> (Vec<f64>, f64) {
    let t = Instant::now();
    let mut first = None;
    let mut v = Vec::new();
    let want = (secs * d.spec().sample_rate as f64) as usize * d.spec().channels as usize;
    while v.len() < want {
        if d.read(&mut v).unwrap() == 0 {
            break;
        }
        first.get_or_insert(t.elapsed().as_secs_f64() * 1e3);
    }
    (v, first.unwrap_or(f64::NAN))
}

#[test]
fn probe_schemes() {
    let p = |u: &str, x: &NetInput| x.probe(Path::new(u), &[]);
    assert_eq!(p("mms://h/x", &MMS), 90);
    assert_eq!(p("MMSH://h/x", &MMS), 90);
    assert_eq!(p("rtsp://h/x", &MMS), 0);
    assert_eq!(p("rtsps://h/x", &RTSP), 90);
    assert_eq!(p("http://h/x.mp3", &RTSP), 0);
    assert_eq!(p("C:/m/a.mp3", &RTSP), 0);
    assert_eq!(ffmpeg::url_title("rtsp://h:554/cam/audio?x=1"), "audio");
    assert_eq!(ffmpeg::url_title("mms://media.ex.org"), "media.ex.org");
}

fn check(name: &str, d: &mut dyn Decoder) {
    let (x, first_ms) = pull(d, 2.0);
    let (r, want) = (rms(&x), reference_rms());
    let db = 20.0 * (r / want).log10();
    println!("{name}: {} Hz {} ch {:?}, {} muestras, primer audio a {first_ms:.0} ms, RMS {:+.2} dB vs original", d.spec().sample_rate, d.spec().channels, d.info().codec, x.len(), db);
    // La última lectura puede pasarse un bloque del decoder.
    assert!(x.len() >= 2 * d.spec().sample_rate as usize * d.spec().channels as usize);
    assert!(db.abs() < 1.0, "nivel {db:+.2} dB");
}

#[test]
fn rtsp_ffmpeg_backend() {
    if !have_ffmpeg() {
        eprintln!("ffmpeg no disponible: test omitido");
        return;
    }
    let (url, _s) = rtsp_server();
    let mut d = ffmpeg::FfDecoder::open(&url).unwrap();
    assert_eq!(d.info().duration, None, "directo");
    assert!(d.seek(1.0).is_err(), "sin seek en directo");
    check("RTSP/FFmpeg (L16)", &mut d);
}

#[cfg(windows)]
#[test]
fn rtsp_media_foundation_backend() {
    let (url, _s) = rtsp_server();
    let mut d = RTSP.open(Path::new(&url), &InputConfig::default()).unwrap();
    assert_eq!(d.info().title.as_deref(), Some("live"));
    check("RTSP/Media Foundation (L16)", &mut *d);
}
