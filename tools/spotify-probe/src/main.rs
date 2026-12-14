//! Prueba de viabilidad de `in_spotify` con librespot 0.8 (no es parte de Kinamp).
//!
//! Mide, con la cuenta del usuario: login (OAuth en el navegador la primera vez, después
//! credenciales reutilizables en caché), lista de listas (rootlist), formatos disponibles de
//! una pista, clave de audio (Vorbis y, si existe, FLAC), descarga + descifrado y
//! decodificación en memoria con Symphonia (la misma vía que usaría el plugin).
//! No escribe audio a disco.
//!
//! Uso: `spotify-probe [--os android] [--keymaster] [--track spotify:track:…] [--secs N]`
//! Caché de credenciales: `%LOCALAPPDATA%\Kinamp\spotify-probe` (o `~/.cache/kinamp/spotify-probe`).

use std::io::{Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::time::Instant;

use librespot_audio::{AudioDecrypt, AudioFile};
use librespot_core::authentication::Credentials;
use librespot_core::cache::Cache;
use librespot_core::config::SessionConfig;
use librespot_core::session::Session;
use librespot_core::spotify_uri::SpotifyUri;
use librespot_metadata::audio::{AudioFileFormat, AudioItem};
use librespot_metadata::playlist::list::SelectedListContent;
use librespot_metadata::{Metadata, Playlist};
use protobuf::Message;

mod diag;

const KEYMASTER_CLIENT_ID: &str = "65b708073fc0480ea92a077233ca87bd";
/// Solo lectura + streaming: lo mínimo para listas y audio.
const SCOPES: &[&str] = &["streaming", "playlist-read-private", "playlist-read-collaborative", "user-library-read", "user-read-private"];
/// Cabecera propia de Spotify antes del primer `OggS` (librespot-playback: SPOTIFY_OGG_HEADER_END).
const OGG_SKIP: u64 = 0xa7;

fn ms(t: Instant) -> String {
    format!("{:.0} ms", t.elapsed().as_secs_f64() * 1e3)
}

fn cache_dir() -> std::path::PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("Kinamp").join("spotify-probe")
}

/// Fichero descifrado visto desde `offset` (Symphonia necesita Read+Seek+Send+Sync).
struct Src {
    inner: Mutex<AudioDecrypt<AudioFile>>,
    offset: u64,
    len: u64,
}

impl Read for Src {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.get_mut().unwrap().read(buf)
    }
}

impl Seek for Src {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        let f = self.inner.get_mut().unwrap();
        let abs = match pos {
            SeekFrom::Start(p) => f.seek(SeekFrom::Start(p + self.offset))?,
            SeekFrom::Current(d) => f.seek(SeekFrom::Current(d))?,
            SeekFrom::End(d) => f.seek(SeekFrom::Start((self.len as i64 + d) as u64))?,
        };
        Ok(abs.saturating_sub(self.offset))
    }
}

impl symphonia::core::io::MediaSource for Src {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len - self.offset)
    }
}

/// kbit/s → bytes/s para el prefetch de librespot.
fn rate(f: AudioFileFormat) -> usize {
    use AudioFileFormat::*;
    let kbps = match f {
        OGG_VORBIS_96 | MP3_96 => 96,
        OGG_VORBIS_160 | MP3_160 => 160,
        MP3_256 => 256,
        OGG_VORBIS_320 | MP3_320 => 320,
        FLAC_FLAC => 900,
        FLAC_FLAC_24BIT => 2300,
        _ => 320,
    };
    kbps * 1000 / 8
}

/// Decodifica hasta `secs` segundos; devuelve (frames, Hz, canales, ms hasta el primer PCM, ms totales, pico, RMS dBFS).
fn decode(src: Src, ext: &str, secs: f64) -> Result<(u64, u32, usize, f64, f64, f32, f64), String> {
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::MetadataOptions;
    let t0 = Instant::now();
    let mss = MediaSourceStream::new(Box::new(src), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let mut reader = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| format!("probe: {e}"))?;
    let track = reader.default_track(TrackType::Audio).ok_or("sin pista de audio")?.clone();
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else { return Err("no es audio".into()) };
    let mut dec = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| format!("decoder: {e}"))?;
    let sr = params.sample_rate.ok_or("sin frecuencia")?;
    let ch = params.channels.as_ref().map(|c| c.count()).unwrap_or(2);
    let (mut frames, mut first, mut peak, mut sq, mut n) = (0u64, None, 0f32, 0f64, 0u64);
    let mut buf: Vec<f32> = Vec::new();
    let want = (secs * sr as f64) as u64;
    while frames < want {
        let pkt = match reader.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(e) => return Err(format!("paquete: {e}")),
        };
        if pkt.track_id != track.id {
            continue;
        }
        let b = match dec.decode(&pkt) {
            Ok(b) => b,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decode: {e}")),
        };
        b.copy_to_vec_interleaved(&mut buf);
        if !buf.is_empty() && first.is_none() {
            first = Some(t0.elapsed().as_secs_f64() * 1e3);
        }
        for &s in &buf {
            peak = peak.max(s.abs());
            sq += (s as f64) * (s as f64);
        }
        n += buf.len() as u64;
        frames += (buf.len() / ch) as u64;
    }
    let rms = if n > 0 { 10.0 * (sq / n as f64).max(1e-20).log10() } else { f64::NEG_INFINITY };
    Ok((frames, sr, ch, first.unwrap_or(f64::NAN), t0.elapsed().as_secs_f64() * 1e3, peak, rms))
}

static PAUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Cierra (con pausa opcional para doble clic) y deja el log completo.
fn finish(code: i32) -> ! {
    out!("fin (código {code})");
    if PAUSE.load(std::sync::atomic::Ordering::Relaxed) {
        println!("Pulse Intro para cerrar…");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    std::process::exit(code)
}

#[tokio::main]
async fn main() {
    let (cfg, cfg_path, cfg_warn) = diag::load_config();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let os_req = arg("--os").unwrap_or_else(|| cfg.os.clone());
    if !os_req.is_empty() {
        // Debe fijarse antes de la primera llamada a `config::os()` (OnceLock).
        unsafe { std::env::set_var("KINAMP_SPOTIFY_OS", &os_req) };
    }
    PAUSE.store(cfg.pause && !args.iter().any(|a| a == "--no-pause"), std::sync::atomic::Ordering::Relaxed);
    let log_path = diag::init(&cfg, &cache_dir());
    out!("spotify-probe {} · equipo {} {} · config {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, cfg_path.display());
    match &log_path {
        Some(p) => out!("log de depuración: {}", p.display()),
        None if cfg.log => fail!("log activado pero no se pudo crear el fichero"),
        None => out!("log de depuración: desactivado (log = false)"),
    }
    for w in cfg_warn {
        fail!("{w}");
    }
    if args.iter().any(|a| a == "--diag-test") {
        // Comprueba el log sin tocar Spotify: ocultación de secretos y captura de pánicos.
        diag::add_secret("usuario_de_prueba".into());
        out!("token falso: BQDx4k9fZqL2mN8pR7sT1vW3yA5cE6gH0jK2lM4nP6qR8sT0uV2wX4yZ (debe salir oculto)");
        out!("usuario: usuario_de_prueba (debe salir oculto)");
        log::debug!(target: "librespot_core::session", "mensaje de librespot de prueba");
        let h = std::thread::Builder::new().name("hilo-de-prueba".into()).spawn(|| {
            let v: Vec<u8> = Vec::new();
            v[3]
        });
        let r = h.unwrap().join();
        out!("pánico capturado: {}", r.is_err());
        finish(if r.is_err() { 0 } else { 1 });
    }
    let secs: f64 = arg("--secs").and_then(|s| s.parse().ok()).unwrap_or(cfg.secs);
    let track_arg = arg("--track").or_else(|| (!cfg.track.is_empty()).then(|| cfg.track.clone()));
    let os = librespot_core::config::os();
    let dir = cache_dir();
    // Credenciales separadas por plataforma: una sesión «android» no reutiliza la de escritorio.
    let cache = Cache::new(Some(dir.join(os)), None, None, None).expect("caché");
    let mut scfg = SessionConfig::default();
    if cfg.keymaster || args.iter().any(|a| a == "--keymaster") {
        scfg.client_id = KEYMASTER_CLIENT_ID.into();
    }
    out!("plataforma declarada: {os} (versión SO declarada {}), client_id {}…", librespot_core::config::os_version(), &scfg.client_id[..8]);

    let t = Instant::now();
    let creds = match cache.credentials() {
        Some(c) => {
            out!("credenciales: en caché ({})", dir.join(os).display());
            c
        }
        None => {
            out!("credenciales: OAuth en el navegador (solo la primera vez)…");
            let client = librespot_oauth::OAuthClientBuilder::new(KEYMASTER_CLIENT_ID, "http://127.0.0.1:8898/login", SCOPES.to_vec())
                .open_in_browser()
                .build()
                .expect("oauth");
            let tok = client.get_access_token_async().await.unwrap_or_else(|e| {
                fail!("OAuth falló: {e}");
                finish(2)
            });
            out!("OAuth: {}", ms(t));
            Credentials::with_access_token(tok.access_token)
        }
    };
    let session = Session::new(scfg, Some(cache));
    let t = Instant::now();
    if let Err(e) = session.connect(creds, true).await {
        fail!("CONEXIÓN RECHAZADA ({}): {e}", ms(t));
        finish(3);
    }
    out!(
        "conexión: {} · cuenta {} · país {}",
        ms(t),
        session.get_user_attribute("type").unwrap_or_else(|| "?".into()),
        session.country()
    );
    diag::add_secret(session.username());

    // Listas del usuario (servicio interno de listas, sin Web API).
    let t = Instant::now();
    let mut first_track = None;
    match session.spclient().get_rootlist(0, Some(500)).await {
        Err(e) => out!("rootlist: ERROR {e} ({})", ms(t)),
        Ok(bytes) => {
            let msg = librespot_protocol::playlist4_external::SelectedListContent::parse_from_bytes(&bytes);
            match msg.as_ref().map_err(|e| e.to_string()).and_then(|m| SelectedListContent::try_from(m).map_err(|e| e.to_string())) {
                Err(e) => out!("rootlist: no se pudo leer: {e}"),
                Ok(root) => {
                    let lists: Vec<SpotifyUri> = root.contents.items.iter().map(|i| i.id.clone()).filter(|u| matches!(u, SpotifyUri::Playlist { .. })).collect();
                    out!("rootlist: {} listas ({} entradas con carpetas) en {}", lists.len(), root.contents.items.len(), ms(t));
                    let t = Instant::now();
                    let mut total = 0usize;
                    for (i, u) in lists.iter().take(10).enumerate() {
                        match Playlist::get(&session, u).await {
                            Ok(p) => {
                                total += p.length.max(0) as usize;
                                out!("  {:>2}. {} · {} pistas", i + 1, p.attributes.name, p.length);
                                if first_track.is_none() {
                                    first_track = p.contents.items.iter().map(|it| it.id.clone()).find(|u| matches!(u, SpotifyUri::Track { .. }));
                                }
                            }
                            Err(e) => out!("  {:>2}. {u:?}: ERROR {e}", i + 1),
                        }
                    }
                    out!("  10 primeras listas ({total} pistas) en {}", ms(t));
                }
            }
        }
    }

    let uri = match track_arg {
        Some(s) => SpotifyUri::from_uri(&s).expect("URI de pista"),
        None => match first_track {
            Some(u) => u,
            None => {
                out!("sin pista que probar (use --track spotify:track:… o track en la config)");
                finish(4);
            }
        },
    };
    let SpotifyUri::Track { id: track_id } = uri.clone() else { unreachable!() };
    let t = Instant::now();
    let item = match AudioItem::get_file(&session, uri.clone()).await {
        Ok(i) => i,
        Err(e) => {
            fail!("metadatos de la pista: ERROR {e}");
            finish(5);
        }
    };
    let mut fmts: Vec<String> = item.files.keys().map(|f| format!("{f:?}")).collect();
    fmts.sort();
    out!("pista: «{}» ({:.1} s) · metadatos {} · formatos: {}", item.name, item.duration_ms as f64 / 1e3, ms(t), fmts.join(", "));

    for fmt in [AudioFileFormat::FLAC_FLAC_24BIT, AudioFileFormat::FLAC_FLAC, AudioFileFormat::OGG_VORBIS_320, AudioFileFormat::OGG_VORBIS_160] {
        let Some(&file_id) = item.files.get(&fmt) else { continue };
        let t0 = Instant::now();
        let key = match session.audio_key().request(track_id, file_id).await {
            Ok(k) => {
                out!("[{fmt:?}] clave de audio: OK en {}", ms(t0));
                Some(k)
            }
            Err(e) => {
                out!("[{fmt:?}] clave de audio: RECHAZADA en {} ({e})", ms(t0));
                None
            }
        };
        let t = Instant::now();
        let file = match AudioFile::open(&session, file_id, rate(fmt)).await {
            Ok(f) => f,
            Err(e) => {
                out!("[{fmt:?}] descarga: ERROR {e}");
                continue;
            }
        };
        let len = file.get_stream_loader_controller().map(|c| c.len() as u64).unwrap_or(0);
        out!("[{fmt:?}] fichero: {:.2} MB, abierto en {}", len as f64 / 1e6, ms(t));
        let is_ogg = AudioFileFormat::OGG_VORBIS_320 == fmt || AudioFileFormat::OGG_VORBIS_160 == fmt;
        let offset = if is_ogg { OGG_SKIP } else { 0 };
        let mut d = AudioDecrypt::new(key, file);
        let magic = tokio::task::spawn_blocking(move || {
            let mut m = [0u8; 4];
            let r = d.seek(SeekFrom::Start(offset)).and_then(|_| d.read_exact(&mut m)).map(|_| m);
            (d, r)
        })
        .await
        .unwrap();
        let (d, m) = magic;
        let m = match m {
            Ok(m) => m,
            Err(e) => {
                out!("[{fmt:?}] lectura: ERROR {e}");
                continue;
            }
        };
        let expect: &[u8; 4] = if is_ogg { b"OggS" } else { b"fLaC" };
        out!("[{fmt:?}] cabecera tras descifrar: {:?} → {}", String::from_utf8_lossy(&m), if &m == expect { "descifrado correcto" } else { "NO coincide (cifrado distinto o DRM)" });
        if &m != expect {
            continue;
        }
        let src = Src { inner: Mutex::new(d), offset, len };
        let ext = if is_ogg { "ogg" } else { "flac" };
        let total = Instant::now();
        match tokio::task::spawn_blocking(move || decode(src, ext, secs)).await.unwrap() {
            Ok((frames, sr, ch, first, all, peak, rms)) => {
                let s = frames as f64 / sr as f64;
                out!(
                    "[{fmt:?}] decodificado: {frames} frames = {s:.2} s a {sr} Hz × {ch} ch · primer PCM a {first:.0} ms · {s:.1} s en {all:.0} ms (×{:.1} tiempo real, red incluida) · pico {peak:.3} · RMS {rms:.1} dBFS",
                    s * 1e3 / all
                );
                out!("[{fmt:?}] desde la petición de clave hasta el primer PCM: {:.0} ms", t0.elapsed().as_secs_f64() * 1e3 - (total.elapsed().as_secs_f64() * 1e3 - first));
            }
            Err(e) => out!("[{fmt:?}] decodificación: ERROR {e}"),
        }
        // Basta con el mejor formato que funcione de cada familia.
        if is_ogg {
            break;
        }
    }
    finish(0);
}
