//! Servidor HTTP local de pruebas (sin red): radio ICY, redirección + playlist + chunked,
//! fichero con `Range` y HLS (VOD, master, AES-128, fMP4, directo simulado). Las muestras se comparan con la decodificación local.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

use super::*;

fn testdata(f: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/gen").join(f)
}

const METAINT: usize = 8192;

fn serve(mut c: TcpStream, mp3: &[u8], flac: &[u8], port: u16) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut range = None;
    loop {
        let mut h = String::new();
        r.read_line(&mut h).unwrap();
        if h.trim().is_empty() {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
            range = v.trim().trim_end_matches('-').parse::<usize>().ok();
        }
    }
    match path.as_str() {
        "/radio" => {
            // SHOUTcast v1: línea de estado ICY, metadatos cada METAINT bytes.
            c.write_all(format!("ICY 200 OK\r\nicy-name: Emisora de prueba\r\nicy-br: 128\r\ncontent-type: audio/mpeg\r\nicy-metaint: {METAINT}\r\n\r\n").as_bytes()).unwrap();
            // El cliente puede cerrar antes (read_info solo lee cabeceras): sin pánico.
            for (i, chunk) in mp3.chunks(METAINT).enumerate() {
                if c.write_all(chunk).is_err() {
                    return;
                }
                let t = if i < 4 { "Tema 1" } else { "Tema 2" };
                let mut m = format!("StreamTitle='{t}';").into_bytes();
                m.resize(m.len().div_ceil(16) * 16, 0);
                let _ = c.write_all(&[(m.len() / 16) as u8]).and_then(|_| c.write_all(&m));
            }
        }
        "/lista.pls" => {
            // Redirige a una playlist servida en chunked que apunta a /tema.flac.
            c.write_all(b"HTTP/1.1 302 Found\r\nLocation: /real.pls\r\nContent-Length: 0\r\n\r\n").unwrap();
        }
        "/real.pls" => {
            let body = format!("[playlist]\nNumberOfEntries=1\nFile1=http://127.0.0.1:{port}/tema.flac\nTitle1=x\n");
            c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/x-scpls\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
            for part in body.as_bytes().chunks(7) {
                c.write_all(format!("{:x};ext=1\r\n", part.len()).as_bytes()).unwrap();
                c.write_all(part).unwrap();
                c.write_all(b"\r\n").unwrap();
            }
            c.write_all(b"0\r\n\r\n").unwrap();
        }
        "/tema.flac" => {
            let from = range.unwrap_or(0).min(flac.len());
            let st = if range.is_some() { "206 Partial Content" } else { "200 OK" };
            c.write_all(format!("HTTP/1.1 {st}\r\nContent-Type: audio/flac\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n\r\n", flac.len() - from).as_bytes()).unwrap();
            let _ = c.write_all(&flac[from..]);
        }
        _ => c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").unwrap(),
    }
}

fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let mp3 = std::fs::read(testdata("tone.mp3")).unwrap();
    let flac = std::fs::read(testdata("tone.flac")).unwrap();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (m, f) = (mp3.clone(), flac.clone());
            std::thread::spawn(move || serve(c, &m, &f, port));
        }
    });
    port
}

fn decode_all(d: &mut dyn Decoder) -> Vec<f64> {
    let mut v = Vec::new();
    while d.read(&mut v).unwrap() > 0 {}
    v
}

fn local(f: &str) -> SymphoniaDecoder {
    SymphoniaDecoder::open(&testdata(f), "", None).unwrap()
}

#[test]
fn icy_radio_titles_and_samples() {
    let port = server();
    let url = PathBuf::from(format!("icy://127.0.0.1:{port}/radio"));
    assert_eq!(plugin().probe(&url, &[]), 90);
    let info = plugin().read_info(&url, &InputConfig::default()).unwrap();
    assert_eq!(info.title.as_deref(), Some("Emisora de prueba"));
    assert_eq!((info.duration, info.bitrate_kbps), (None, Some(128)));

    let mut d = plugin().open(&url, &InputConfig::default()).unwrap();
    let mut titles = Vec::new();
    let mut got = Vec::new();
    loop {
        let n = d.read(&mut got).unwrap();
        if let Some(t) = d.live_title() {
            titles.push(t);
        }
        if n == 0 {
            break;
        }
    }
    let want = decode_all(&mut local("tone.mp3"));
    println!("ICY: {} muestras (local {}), títulos {titles:?}, codec {}", got.len(), want.len(), d.info().codec);
    assert_eq!(got, want, "mismas muestras que el fichero local");
    assert_eq!(titles, ["Tema 1", "Tema 2"]);
    assert_eq!(d.info().title.as_deref(), Some("Emisora de prueba"));
}

/// Emisora en directo: seek rechazado al instante. Antes «saltaba» leyendo hacia delante a
/// ritmo real (cambiar de salida con la radio sonando colgaba el motor minutos; QA 05-12).
#[test]
fn live_stream_seek_is_refused() {
    let port = server();
    let url = PathBuf::from(format!("icy://127.0.0.1:{port}/radio"));
    let mut d = plugin().open(&url, &InputConfig::default()).unwrap();
    let mut v = Vec::new();
    assert!(d.read(&mut v).unwrap() > 0);
    let t = std::time::Instant::now();
    assert!(d.seek(600.0).is_err());
    assert!(t.elapsed() < std::time::Duration::from_millis(50), "{:?}", t.elapsed());
    v.clear();
    assert!(d.read(&mut v).unwrap() > 0, "tras el seek rechazado sigue sonando");
}

#[test]
fn redirect_playlist_chunked_and_range_seek() {
    let port = server();
    let url = PathBuf::from(format!("http://127.0.0.1:{port}/lista.pls"));
    let mut d = plugin().open(&url, &InputConfig::default()).unwrap();
    assert_eq!(d.info().duration, Some(6.0));
    let mut l = local("tone.flac");
    let a = d.seek(3.0).unwrap();
    let b = l.seek(3.0).unwrap();
    assert_eq!(a, b);
    let (x, y) = (decode_all(&mut *d), decode_all(&mut l));
    println!("Range: seek a {a:.3} s, {} muestras tras el seek", x.len());
    assert_eq!(x, y);
    assert!(!x.is_empty());
}

#[test]
fn playlist_parsing() {
    assert_eq!(first_entry("[playlist]\nFile1=http://a/b\nFile2=http://c\n").unwrap(), "http://a/b");
    assert_eq!(first_entry("#EXTM3U\n#EXTINF:-1,x\nhttp://s:8000/live\n").unwrap(), "http://s:8000/live");
    assert!(first_entry("#EXTM3U\n#EXT-X-TARGETDURATION:6\nseg1.ts\n").is_err());
    assert!(first_entry("[playlist]\nNumberOfEntries=0\n").is_err());
}

#[test]
fn not_found_is_error() {
    let port = server();
    let e = plugin().open(Path::new(&format!("http://127.0.0.1:{port}/nada.mp3")), &InputConfig::default()).err().unwrap();
    assert!(e.to_string().contains("HTTP 404"), "{e}");
}

/// Red real: emisoras «jazz» del catálogo (data/emisoras) por TLS/HTTP. `--ignored`.
#[test]
#[ignore]
fn live_catalog_streams() {
    // SAFETY: test ignorado, se lanza solo; nadie más lee el entorno a la vez.
    unsafe { std::env::set_var("KINAMP_DATA_DIR", Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../data")) };
    let t = std::time::Instant::now();
    let v = plugin().search("jazz", 20).unwrap().unwrap();
    println!("Catálogo «jazz»: {} emisoras en {:.0} ms", v.len(), t.elapsed().as_secs_f64() * 1e3);
    for e in v.iter().take(5) {
        println!("  {} [{} {:?} kbit/s, {}] {}", e.name, e.codec, e.bitrate_kbps, e.country, e.url);
    }
    assert!(!v.is_empty());
    let mut ok = 0;
    for e in v.iter().filter(|e| matches!(e.codec.as_str(), "MP3" | "AAC" | "AAC+" | "OGG")).take(5) {
        let t = std::time::Instant::now();
        match plugin().open(Path::new(&e.url), &InputConfig::default()) {
            Ok(mut d) => {
                let mut buf = Vec::new();
                let mut frames = 0;
                while frames < 48000 * 3 {
                    match d.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => frames += n,
                    }
                }
                println!("  OK {} : {} frames en {:.0} ms, {} Hz, título {:?}", e.name, frames, t.elapsed().as_secs_f64() * 1e3, d.spec().sample_rate, d.live_title());
                ok += 1;
            }
            Err(err) => println!("  FALLO {} : {err}", e.name),
        }
    }
    assert!(ok > 0);
}

// ------------------------------------------------------------------ HLS
//
// Fixtures generados con ffmpeg (una vez por proceso, en un directorio temporal) a partir
// de testdata/gen/tone.wav (6,0 s, 44,1 kHz, estéreo). Sin ffmpeg, los tests se saltan
// con aviso. El servidor local sirve los ficheros y simula el directo.

use std::process::{Command, Stdio};
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::Instant;

use hls::TsDemux;

fn ffmpeg(args: &[&str]) -> Option<()> {
    let st = Command::new("ffmpeg")
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .stdin(Stdio::null())
        .status()
        .ok()?;
    assert!(st.success(), "ffmpeg falló: {args:?}");
    Some(())
}

/// Segmentos (nombre, EXTINF) de una media playlist en disco.
fn segs_of(pl: &Path) -> Vec<(String, String)> {
    let s = std::fs::read_to_string(pl).unwrap();
    let mut v = Vec::new();
    let mut d = None;
    for l in s.lines() {
        if let Some(x) = l.strip_prefix("#EXTINF:") {
            d = Some(x.trim_end_matches(',').to_string());
        } else if !l.starts_with('#') && !l.is_empty() {
            v.push((l.to_string(), d.take().unwrap()));
        }
    }
    v
}

fn adts_frames(es: &[u8]) -> Vec<&[u8]> {
    let mut v = Vec::new();
    let mut i = 0;
    while i + 7 <= es.len() {
        assert_eq!((es[i], es[i + 1] & 0xF6), (0xFF, 0xF0), "sincronía ADTS");
        let n = ((es[i + 3] as usize & 3) << 11) | (es[i + 4] as usize) << 3 | (es[i + 5] as usize) >> 5;
        v.push(&es[i..i + n]);
        i += n;
    }
    v
}

fn hls_root() -> Option<&'static PathBuf> {
    static R: OnceLock<Option<PathBuf>> = OnceLock::new();
    R.get_or_init(|| {
        // ~1,2 MB por ejecución: se borran los de ejecuciones anteriores.
        let tmp = std::env::temp_dir();
        for e in std::fs::read_dir(&tmp).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("kinamp_in_http_hls_") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
        let root = tmp.join(format!("kinamp_in_http_hls_{}", std::process::id()));
        let wav = testdata("tone.wav");
        let wav = wav.to_str().unwrap();
        let p = |s: &str| root.join(s).to_string_lossy().into_owned();
        for d in ["ts", "mp3", "fmp4", "enc", "enciv", "encseq", "packed"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let hls = |dir: &str, codec: &[&str], extra: &[&str]| {
            let mut a = vec!["-i", wav];
            a.extend_from_slice(codec);
            a.extend_from_slice(&["-b:a", "128k", "-f", "hls", "-hls_time", "1", "-hls_playlist_type", "vod"]);
            a.extend_from_slice(extra);
            let seg = p(&format!("{dir}/s%03d.{}", if dir == "fmp4" { "m4s" } else { "ts" }));
            let out = p(&format!("{dir}/a.m3u8"));
            a.extend_from_slice(&["-hls_segment_filename", &seg, &out]);
            ffmpeg(&a)
        };
        if hls("ts", &["-c:a", "aac"], &[]).is_none() {
            eprintln!("AVISO: ffmpeg no está en PATH; tests HLS saltados");
            return None;
        }
        hls("mp3", &["-c:a", "libmp3lame"], &[])?;
        hls("fmp4", &["-c:a", "aac"], &["-hls_segment_type", "fmp4"])?;
        // AES-128 con clave fija. ffmpeg escribe siempre IV= (enc: IV 0 constante, enciv:
        // explícito); encseq se cifra aquí sin IV en la playlist (IV = nº de secuencia
        // big-endian, desde 100).
        let key: Vec<u8> = (0..16u8).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect();
        for (d, iv) in [("enc", ""), ("enciv", "00112233445566778899aabbccddeeff\n")] {
            std::fs::write(root.join(d).join("k.key"), &key).unwrap();
            let info = format!("k.key\n{}\n{iv}", p(&format!("{d}/k.key")));
            std::fs::write(root.join(d).join("keyinfo"), info).unwrap();
            hls(d, &["-c:a", "aac"], &["-hls_key_info_file", &p(&format!("{d}/keyinfo"))])?;
        }
        {
            use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
            let k: [u8; 16] = key.as_slice().try_into().unwrap();
            std::fs::write(root.join("encseq/k.key"), k).unwrap();
            let mut pl = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:100\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.key\"\n");
            for (i, (name, d)) in segs_of(&root.join("ts/a.m3u8")).iter().enumerate() {
                let pt = std::fs::read(root.join("ts").join(name)).unwrap();
                let mut buf = pt.clone();
                buf.resize(pt.len() / 16 * 16 + 16, 0);
                let iv = (100 + i as u128).to_be_bytes();
                let ct = cbc::Encryptor::<aes::Aes128>::new(&k.into(), &iv.into()).encrypt_padded::<Pkcs7>(&mut buf, pt.len()).unwrap().to_vec();
                std::fs::write(root.join("encseq").join(name), ct).unwrap();
                pl.push_str(&format!("#EXTINF:{d},\n{name}\n"));
            }
            pl.push_str("#EXT-X-ENDLIST\n");
            std::fs::write(root.join("encseq/a.m3u8"), pl).unwrap();
        }
        // Audio empaquetado: ADTS en trozos de 43 tramas (~1 s) con ID3 delante.
        ffmpeg(&["-i", wav, "-c:a", "aac", "-b:a", "128k", "-f", "adts", &p("packed/all.aac")])?;
        let all = std::fs::read(root.join("packed/all.aac")).unwrap();
        let mut pl = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:0\n");
        for (i, ch) in adts_frames(&all).chunks(43).enumerate() {
            let mut f = b"ID3\x04\x00\x00\x00\x00\x00\x3F".to_vec();
            let mut priv_ = b"PRIV\x00\x00\x00\x35\x00\x00com.apple.streaming.transportStreamTimestamp\x00".to_vec();
            priv_.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            f.extend_from_slice(&priv_);
            assert_eq!(f.len(), 10 + 0x3F);
            for fr in ch {
                f.extend_from_slice(fr);
            }
            std::fs::write(root.join(format!("packed/s{i:03}.aac")), f).unwrap();
            pl.push_str(&format!("#EXTINF:{:.6},\ns{i:03}.aac\n", ch.len() as f64 * 1024.0 / 44100.0));
        }
        pl.push_str("#EXT-X-ENDLIST\n");
        std::fs::write(root.join("packed/a.m3u8"), pl).unwrap();
        // Master: variantes (la de menos BANDWIDTH apunta a 404) y rendición de audio.
        std::fs::write(
            root.join("master.m3u8"),
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000\nnada/lo.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=192000,CODECS=\"mp4a.40.2\"\nts/a.m3u8\n",
        )
        .unwrap();
        std::fs::write(
            root.join("master_audio.m3u8"),
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Principal\",DEFAULT=YES,URI=\"ts/a.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=900000,AUDIO=\"aud\"\nnada/video.m3u8\n",
        )
        .unwrap();
        println!("fixtures HLS en {}", root.display());
        Some(root)
    })
    .as_ref()
}

/// Directo simulado a partir de ts/: ventana de 3 segmentos que avanza 1 cada 400 ms
/// (TARGETDURATION 1 → el cliente refresca cada 0,5 s); ENDLIST al publicar el último.
fn live_playlist(root: &Path, t0: Instant) -> String {
    let segs = segs_of(&root.join("ts/a.m3u8"));
    let n = segs.len();
    let k = (2 + t0.elapsed().as_millis() as usize / 400).min(n - 1);
    let first = k.saturating_sub(2);
    let mut s = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{first}\n");
    for (name, d) in &segs[first..=k] {
        s.push_str(&format!("#EXTINF:{d},\nts/{name}\n"));
    }
    if k == n - 1 {
        s.push_str("#EXT-X-ENDLIST\n");
    }
    s
}

/// Directo con salto: la 1.ª petición ve 0..=2; las siguientes, 5..=6 + ENDLIST (el
/// servidor retiró 3 y 4 mientras el cliente no refrescaba).
fn jump_playlist(root: &Path, nreq: usize) -> String {
    let segs = segs_of(&root.join("ts/a.m3u8"));
    let r = if nreq == 0 { 0..=2 } else { 5..=6 };
    let mut s = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:{}\n", r.start());
    for i in r.clone() {
        s.push_str(&format!("#EXTINF:{},Tema {i}\nts/{}\n", segs[i].1, segs[i].0));
    }
    if nreq > 0 {
        s.push_str("#EXT-X-ENDLIST\n");
    }
    s
}

struct LiveState {
    t0: Option<Instant>,
    jump_reqs: usize,
    seg_reqs: Vec<String>,
}

fn hls_serve(mut c: TcpStream, root: &Path, st: &StdMutex<LiveState>) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut line = String::new();
    if r.read_line(&mut line).is_err() {
        return;
    }
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
    let body = match path.as_str() {
        "live.m3u8" => {
            let t0 = *st.lock().unwrap().t0.get_or_insert_with(Instant::now);
            Some(live_playlist(root, t0).into_bytes())
        }
        "jump.m3u8" => {
            let n = {
                let mut s = st.lock().unwrap();
                s.jump_reqs += 1;
                s.jump_reqs - 1
            };
            Some(jump_playlist(root, n).into_bytes())
        }
        p if !p.contains("..") => {
            if p.ends_with(".ts") {
                st.lock().unwrap().seg_reqs.push(p.to_string());
            }
            std::fs::read(root.join(p)).ok()
        }
        _ => None,
    };
    let _ = match body {
        Some(b) => {
            let ct = if path.ends_with(".m3u8") { "application/vnd.apple.mpegurl" } else { "application/octet-stream" };
            c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n\r\n", b.len()).as_bytes()).and_then(|_| c.write_all(&b))
        }
        None => c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"),
    };
}

fn hls_server(root: &'static Path) -> (u16, &'static StdMutex<LiveState>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let st: &'static StdMutex<LiveState> = Box::leak(Box::new(StdMutex::new(LiveState { t0: None, jump_reqs: 0, seg_reqs: Vec::new() })));
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            std::thread::spawn(move || hls_serve(c, root, st));
        }
    });
    (port, st)
}

fn rms_db(x: &[f64]) -> f64 {
    10.0 * (x.iter().map(|v| v * v).sum::<f64>() / x.len() as f64).log10()
}

/// Muestras de referencia: tone.wav decodificado en local.
fn wav_ref() -> &'static Vec<f64> {
    static W: OnceLock<Vec<f64>> = OnceLock::new();
    W.get_or_init(|| decode_all(&mut local("tone.wav")))
}

/// Referencia exacta: flujo elemental de todos los segmentos (demux de MPEG-TS en orden o,
/// en `packed`, el ADTS original) decodificado como fichero local.
fn es_ref(root: &Path, dir: &str) -> Vec<f64> {
    let f = if dir == "packed" {
        root.join("packed/all.aac")
    } else {
        let mut dm = TsDemux::default();
        let mut es = Vec::new();
        for (n, _) in segs_of(&root.join(dir).join("a.m3u8")) {
            dm.push(&std::fs::read(root.join(dir).join(n)).unwrap(), &mut es).unwrap();
        }
        let f = root.join(dir).join(format!("es.{}", if dir == "mp3" { "mp3" } else { "aac" }));
        std::fs::write(&f, es).unwrap();
        f
    };
    decode_all(&mut SymphoniaDecoder::open(&f, "", None).unwrap())
}

fn open_hls(port: u16, p: &str) -> Box<dyn Decoder> {
    plugin().open(Path::new(&format!("http://127.0.0.1:{port}/{p}")), &InputConfig::default()).unwrap()
}

/// Decodifica y compara con tone.wav: RMS ±0,5 dB y nº de frames ±1 trama AAC (1024) por
/// segmento. Devuelve las muestras.
fn check_vs_wav(label: &str, d: &mut dyn Decoder, nseg: usize, frame: usize) -> Vec<f64> {
    let got = decode_all(d);
    let want = wav_ref();
    let ch = d.spec().channels as usize;
    let (gf, wf) = (got.len() / ch, want.len() / 2);
    let (a, b) = (rms_db(&got), rms_db(want));
    println!(
        "{label}: {gf} frames (wav {wf}, Δ {:+}), RMS {a:.3} dBFS (wav {b:.3}, Δ {:+.3} dB), {} Hz, {ch} canales, codec {}, duración {:?}, título {:?}",
        gf as i64 - wf as i64,
        a - b,
        d.spec().sample_rate,
        d.info().codec,
        d.info().duration,
        d.info().title
    );
    assert_eq!((d.spec().sample_rate, ch), (44100, 2));
    assert!((a - b).abs() <= 0.5, "{label}: RMS {a:.3} vs {b:.3} dB");
    assert!(gf.abs_diff(wf) <= frame * nseg, "{label}: {gf} vs {wf} frames");
    got
}

#[test]
fn hls_vod_ts_aac_mp3_packed() {
    let Some(root) = hls_root() else { return };
    let (port, _) = hls_server(root);
    for (dir, frame) in [("ts", 1024), ("mp3", 1152), ("packed", 1024)] {
        let nseg = segs_of(&root.join(dir).join("a.m3u8")).len();
        let mut d = open_hls(port, &format!("{dir}/a.m3u8"));
        let sum: f64 = segs_of(&root.join(dir).join("a.m3u8")).iter().map(|s| s.1.parse::<f64>().unwrap()).sum();
        assert!((d.info().duration.unwrap() - sum).abs() < 1e-9, "duración = suma de EXTINF");
        assert_eq!(d.info().title.as_deref(), Some("a"));
        let got = check_vs_wav(&format!("HLS {dir} ({nseg} segmentos)"), &mut *d, nseg, frame);
        assert_eq!(got, es_ref(root, dir), "{dir}: idéntico al flujo elemental decodificado en local");
    }
}

#[test]
fn hls_master_variants_and_audio_rendition() {
    let Some(root) = hls_root() else { return };
    let (port, _) = hls_server(root);
    let base = decode_all(&mut *open_hls(port, "ts/a.m3u8"));
    for m in ["master.m3u8", "master_audio.m3u8"] {
        let mut d = open_hls(port, m);
        let got = decode_all(&mut *d);
        println!("{m}: {} muestras, bitrate {:?} kbit/s, título {:?}", got.len(), d.info().bitrate_kbps, d.info().title);
        assert_eq!(got, base, "{m}: misma media playlist que ts/a.m3u8");
    }
}

#[test]
fn hls_aes128() {
    let Some(root) = hls_root() else { return };
    let (port, _) = hls_server(root);
    let plain = decode_all(&mut *open_hls(port, "ts/a.m3u8"));
    for dir in ["enc", "enciv", "encseq"] {
        let pl = std::fs::read_to_string(root.join(dir).join("a.m3u8")).unwrap();
        assert!(pl.contains("METHOD=AES-128"), "{pl}");
        assert_eq!(pl.contains("IV=0x"), dir != "encseq");
        let nseg = segs_of(&root.join(dir).join("a.m3u8")).len();
        let mut d = open_hls(port, &format!("{dir}/a.m3u8"));
        let got = check_vs_wav(&format!("HLS AES-128 {dir}"), &mut *d, nseg, 1024);
        if dir == "encseq" {
            assert_eq!(got, plain, "encseq cifra los mismos segmentos de ts/");
        }
        println!("  {dir}: idéntico bit a bit a la versión sin cifrar: {}", got == plain);
    }
}

#[test]
fn hls_fmp4() {
    let Some(root) = hls_root() else { return };
    let (port, _) = hls_server(root);
    let nseg = segs_of(&root.join("fmp4/a.m3u8")).len();
    match plugin().open(Path::new(&format!("http://127.0.0.1:{port}/fmp4/a.m3u8")), &InputConfig::default()) {
        Ok(mut d) => {
            let got = check_vs_wav(&format!("HLS fMP4 ({nseg} segmentos)"), &mut *d, nseg, 1024);
            let ts = decode_all(&mut *open_hls(port, "ts/a.m3u8"));
            println!("  fMP4 idéntico bit a bit a la versión MPEG-TS: {}", got == ts);
        }
        Err(e) => {
            println!("HLS fMP4: {e}");
            assert!(e.to_string().contains("HLS fMP4 no soportado"), "{e}");
        }
    }
}

#[test]
fn hls_live_sliding_window() {
    let Some(root) = hls_root() else { return };
    let (port, st) = hls_server(root);
    let vod = decode_all(&mut *open_hls(port, "ts/a.m3u8"));
    st.lock().unwrap().seg_reqs.clear();
    let t = Instant::now();
    let mut d = open_hls(port, "live.m3u8");
    assert_eq!(d.info().duration, None);
    assert!(d.seek(1.0).is_err(), "directo sin seek");
    let got = decode_all(&mut *d);
    let reqs = st.lock().unwrap().seg_reqs.clone();
    println!("HLS directo: {} muestras en {:.0} ms (VOD {}), segmentos pedidos {reqs:?}", got.len(), t.elapsed().as_secs_f64() * 1e3, vod.len());
    assert_eq!(reqs, (0..7).map(|i| format!("ts/s{i:03}.ts")).collect::<Vec<_>>(), "cada segmento una vez, en orden");
    assert_eq!(got, vod, "sin repetir ni saltar segmentos");
}

#[test]
fn hls_live_skips_to_oldest_available() {
    let Some(root) = hls_root() else { return };
    let (port, st) = hls_server(root);
    let vod = decode_all(&mut *open_hls(port, "ts/a.m3u8"));
    let segs = segs_of(&root.join("ts/a.m3u8"));
    let lost: usize = segs[3..5]
        .iter()
        .map(|(n, _)| {
            let mut es = Vec::new();
            TsDemux::default().push(&std::fs::read(root.join("ts").join(n)).unwrap(), &mut es).unwrap();
            adts_frames(&es).len()
        })
        .sum();
    st.lock().unwrap().seg_reqs.clear();
    let mut d = open_hls(port, "jump.m3u8");
    let got = decode_all(&mut *d);
    let reqs = st.lock().unwrap().seg_reqs.clone();
    assert_eq!(d.live_title().as_deref(), Some("Tema 6"), "título de #EXTINF");
    println!("HLS salto: {} frames (VOD {}, perdidas {lost} tramas AAC), segmentos {reqs:?}", got.len() / 2, vod.len() / 2);
    assert_eq!(reqs, ["ts/s000.ts", "ts/s001.ts", "ts/s002.ts", "ts/s005.ts", "ts/s006.ts"]);
    assert_eq!(got.len() / 2, vod.len() / 2 - lost * 1024);
}

#[test]
fn hls_vod_seek_by_segment() {
    let Some(root) = hls_root() else { return };
    let (port, _) = hls_server(root);
    for dir in ["ts", "fmp4"] {
        let pl = format!("{dir}/a.m3u8");
        let vod = decode_all(&mut *open_hls(port, &pl));
        for target in [0.0, 2.5, 3.0, 5.9] {
            let mut d = open_hls(port, &pl);
            let at = d.seek(target).unwrap();
            let got = decode_all(&mut *d);
            let from = (target * 44100.0).round() as usize * 2;
            let want = &vod[from.min(vod.len())..];
            // Tras reabrir, la primera trama AAC sale sin solapamiento previo: se ignoran 2048 frames.
            let skip = (2 * 2048).min(got.len()).min(want.len());
            let n = got.len().min(want.len());
            let maxd = got[skip..n].iter().zip(&want[skip..n]).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            println!(
                "{dir} seek {target:.1} s → {at:.4} s: {} frames (VOD desde ahí {}, Δ {:+}), máx |Δ| tras 2048 frames {maxd:.2e}",
                got.len() / 2,
                want.len() / 2,
                (got.len() as i64 - want.len() as i64) / 2
            );
            assert!((at - target).abs() < 1e-9);
            assert!(got.len().abs_diff(want.len()) / 2 <= 1024);
            if dir == "ts" {
                // MPEG-TS: inicio del segmento por PTS → alineación exacta.
                assert!(maxd < 1e-3, "muestras tras el seek alineadas con el VOD");
            }
        }
    }
}

/// Red real: HLS público de radio por HTTPS (FIP, Radio France: master playlist, AAC en
/// directo). `--ignored`. (BBC World Service por akamaized.net devolvía HTTP 410 el 04-12-2026.)
#[test]
#[ignore]
fn live_hls_public_radio() {
    let urls = ["https://stream.radiofrance.fr/fip/fip.m3u8?id=radiofrance"];
    let mut ok = 0;
    for u in urls {
        let t = Instant::now();
        match plugin().open(Path::new(u), &InputConfig::default()) {
            Ok(mut d) => {
                let mut buf = Vec::new();
                let mut frames = 0;
                while frames < 48000 * 8 {
                    match d.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => frames += n,
                    }
                }
                let ch = d.spec().channels as usize;
                let lt = d.live_title();
                println!(
                    "OK {u}: {frames} frames en {:.0} ms, {} Hz, {ch} canales, codec {}, {:?} kbit/s, RMS {:.1} dBFS, título {:?}",
                    t.elapsed().as_secs_f64() * 1e3,
                    d.spec().sample_rate,
                    d.info().codec,
                    d.info().bitrate_kbps,
                    rms_db(&buf),
                    lt
                );
                ok += 1;
            }
            Err(e) => println!("FALLO {u}: {e}"),
        }
    }
    assert!(ok > 0);
}
