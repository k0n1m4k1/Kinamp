//! WAV con la longitud RIFF más corta que el fichero (bucles de ReCycle y otros): deben sonar.

use in_symphonia_common::SymphoniaDecoder;
use kinamp_core::Decoder;

#[test]
fn short_riff_length_still_plays() {
    let frames = 4410u32;
    let data: Vec<u8> = (0..frames * 2).flat_map(|i| ((i as i16).wrapping_mul(7)).to_le_bytes()).collect();
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 2] {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w.extend_from_slice(&44_100u32.to_le_bytes());
    w.extend_from_slice(&176_400u32.to_le_bytes());
    w.extend_from_slice(&4u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"atem");
    w.extend_from_slice(&10u32.to_le_bytes());
    w.extend_from_slice(&[0; 10]);
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    // Longitud declarada sin el bloque `atem` (18 bytes): termina antes que `data`.
    let short = (w.len() - 8 - 18) as u32;
    w[4..8].copy_from_slice(&short.to_le_bytes());
    let path = std::env::temp_dir().join(format!("kinamp-short-riff-{}.wav", std::process::id()));
    std::fs::write(&path, &w).unwrap();
    let mut dec = SymphoniaDecoder::open(&path, "PCM", None).expect("abre el WAV");
    let mut out = Vec::new();
    let mut n = 0;
    while let Ok(k) = dec.read(&mut out) {
        if k == 0 {
            break;
        }
        n += k;
    }
    std::fs::remove_file(&path).ok();
    assert_eq!(n, frames as usize);
}

#[test]
#[ignore]
fn real_file() {
    let p = std::path::PathBuf::from(std::env::var_os("KINAMP_WAV").unwrap());
    let mut d = SymphoniaDecoder::open(&p, "PCM", None).unwrap();
    let mut out = Vec::new();
    let mut n = 0;
    while let Ok(k) = d.read(&mut out) {
        if k == 0 {
            break;
        }
        n += k;
    }
    println!("frames {n}");
}
