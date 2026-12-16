//! El plugin de macOS (WMA con FFmpeg por subproceso) contra testdata/gen/chirp.wma, en
//! cualquier sistema que tenga `ffmpeg` y `ffprobe` (PATH o `KINAMP_FFMPEG`); sin ellos, el
//! test se salta con aviso. Comprueba etiquetas, duración y seek; la calidad de la
//! decodificación es cosa de FFmpeg.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use kinamp_core::InputConfig;

fn data(n: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/gen").join(n)
}

fn have_ffmpeg() -> bool {
    let ff = std::env::var_os("KINAMP_FFMPEG").map(PathBuf::from).unwrap_or_else(|| "ffmpeg".into());
    Command::new(ff).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[test]
fn wma_ffmpeg_backend() {
    if !have_ffmpeg() {
        eprintln!("wma_ffmpeg_backend: sin ffmpeg, test saltado");
        return;
    }
    let p = in_wma::ffmpeg_plugin();
    let path = data("chirp.wma");
    let hdr = kinamp_core::read_header(&path).unwrap();
    assert_eq!(p.probe(&path, &hdr), 100);
    assert_eq!(p.probe(std::path::Path::new("x.mp3"), b"ID3"), 0);
    let mut d = p.open(&path, &InputConfig::default()).unwrap();
    let info = d.info().clone();
    println!("{info:?}");
    assert_eq!(info.title.as_deref(), Some("Tono WMA"));
    assert_eq!(info.artist.as_deref(), Some("Kinamp"));
    assert_eq!((info.sample_rate, info.channels), (44100, 2));
    assert!(info.duration.is_some_and(|s| (s - 6.0).abs() < 0.2), "{:?}", info.duration);
    let mut v = Vec::new();
    while d.read(&mut v).unwrap() > 0 {}
    let frames = v.len() / 2;
    assert!((frames as i64 - 264_600).abs() < 4096, "frames {frames}");
    assert!(v.iter().any(|s| s.abs() > 0.05), "silencio");
    // Seek a 3 s: quedan unos 3 s.
    d.seek(3.0).unwrap();
    let mut w = Vec::new();
    while d.read(&mut w).unwrap() > 0 {}
    assert!((w.len() as i64 / 2 - 132_300).abs() < 4096, "frames tras el seek: {}", w.len() / 2);
    // Un fichero que no existe: error, no pánico.
    assert!(p.open(&data("no-existe.wma"), &InputConfig::default()).is_err());
}
