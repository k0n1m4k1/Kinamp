//! Tests deterministas: sin unidad óptica, sin disco y sin red.

use super::*;
use crate::cddb::{Match, dechunk, parse_query, parse_read, parse_xmcd, query_path};
use crate::cdtext::PACK_BYTES;
use crate::drive::parse_win_toc;
use crate::toc::{TocTrack, cdda_to_f64};

fn toc(offsets_frames: &[u32], leadout_frames: u32) -> Toc {
    // Offsets en tramas MSF (como en CDDB, incluyen los 150 del pregap) → LBA.
    Toc {
        tracks: offsets_frames.iter().enumerate().map(|(i, &o)| TocTrack { number: i as u8 + 1, lba: o - 150, audio: true }).collect(),
        leadout: leadout_frames - 150,
    }
}

#[test]
fn cda_file() {
    // Track03.cda: RIFF(36) CDDA fmt (24) versión 1, pista 3, serie, LBA, longitud, MSF.
    let mut h = Vec::new();
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&36u32.to_le_bytes());
    h.extend_from_slice(b"CDDAfmt ");
    h.extend_from_slice(&24u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&3u16.to_le_bytes());
    h.extend_from_slice(&0x1234_5678u32.to_le_bytes());
    h.extend_from_slice(&25_887u32.to_le_bytes());
    h.extend_from_slice(&13_410u32.to_le_bytes());
    h.extend_from_slice(&[12, 45, 5, 0, 60, 58, 2, 0]);
    assert_eq!(h.len(), 44);
    assert_eq!(parse_cda(&h), Some(3));
    // Cabecera ajena o pista fuera de rango.
    let mut bad = h.clone();
    bad[8..12].copy_from_slice(b"WAVE");
    assert_eq!(parse_cda(&bad), None);
    let mut zero = h.clone();
    zero[22] = 0;
    assert_eq!(parse_cda(&zero), None);
    assert_eq!(parse_cda(&h[..20]), None);
    assert_eq!(cda_unit(Path::new(r"d:\Track03.cda")).as_deref(), Some("D"));
    assert_eq!(CdInput.probe(Path::new(r"D:\Track03.cda"), &h), 100);
    assert_eq!(CdInput.probe(Path::new(r"D:\Track03.cda"), b"xx"), 50);
    assert_eq!(CdInput.probe(Path::new(r"D:\x.wav"), &h), 0);
}

#[test]
fn disc_id_published() {
    // TOC del test de libdiscid (test/test_put.c): 22 pistas, lead-out 303602; su freedb ID
    // publicado es 370fce16.
    let t = toc(
        &[150, 9700, 25887, 39297, 53795, 63735, 77517, 94877, 107270, 123552, 135522, 148422, 161197, 174790, 192022, 205545, 218010, 228700, 239590, 255470, 266932, 288750],
        303_602,
    );
    assert_eq!(t.disc_id(), 0x370f_ce16);
    let args = t.cddb_query_args();
    assert!(args.starts_with("370fce16+22+150+9700+"), "{args}");
    assert!(args.ends_with("+288750+4048"), "{args}");
}

#[test]
fn disc_id_by_hand() {
    // Cálculo a mano (algoritmo freedb):
    //   pista 1: offset 150 tramas   → 150/75   = 2 s   → dígitos 2
    //   pista 2: offset 22 500 tramas → 22500/75 = 300 s → dígitos 3+0+0 = 3
    //   n = 2 + 3 = 5;  n mod 255 = 5 = 0x05
    //   lead-out 45 000 tramas → 600 s;  t = 600 − 2 = 598 = 0x0256
    //   pistas = 2 = 0x02
    //   id = 0x05 << 24 | 0x0256 << 8 | 0x02 = 0x05025602
    let t = toc(&[150, 22_500], 45_000);
    assert_eq!(t.disc_id(), 0x0502_5602);
    assert_eq!(t.cddb_query_args(), "05025602+2+150+22500+600");
    assert_eq!(query_path(&t), "/~cddb/cddb.cgi?cmd=cddb+query+05025602+2+150+22500+600&hello=kinamp+kinamp+Kinamp+1.0&proto=6");
    // Duración exacta: (22350 − 0) sectores / 75 = 298 s.
    assert_eq!(t.duration(1), Some(298.0));
    assert_eq!(t.duration(2), Some(300.0));
    assert_eq!(Toc::default().disc_id(), 0);
}

#[test]
fn spans_skip_data_tracks() {
    // CD-Extra: 2 de audio + 1 de datos en la segunda sesión.
    let t = Toc {
        tracks: vec![
            TocTrack { number: 1, lba: 0, audio: true },
            TocTrack { number: 2, lba: 15_000, audio: true },
            TocTrack { number: 3, lba: 40_000, audio: false },
        ],
        leadout: 60_000,
    };
    assert_eq!(t.span(1), Some((0, 15_000)));
    assert_eq!(t.span(2), Some((15_000, 40_000 - 11_400)));
    assert_eq!(t.span(3), None);
    assert_eq!(t.span(4), None);
    assert_eq!(t.audio_tracks().count(), 2);
}

#[test]
fn cddb_query_responses() {
    let m = |c: &str, i: &str, t: &str| Match { category: c.into(), id: i.into(), title: t.into() };
    assert_eq!(parse_query("200 rock 05025602 Artista / Álbum\r\n").unwrap(), vec![m("rock", "05025602", "Artista / Álbum")]);
    let exact = "210 Found exact matches, list follows (until terminating `.')\r\nrock 05025602 A / B\r\nmisc 05025602 A / B (otra)\r\n.\r\n";
    assert_eq!(parse_query(exact).unwrap(), vec![m("rock", "05025602", "A / B"), m("misc", "05025602", "A / B (otra)")]);
    let inexact = "211 Found inexact matches, list follows (until terminating `.')\nblues 0502560a C / D\n.\n";
    assert_eq!(parse_query(inexact).unwrap(), vec![m("blues", "0502560a", "C / D")]);
    assert_eq!(parse_query("202 No match found\r\n").unwrap(), vec![]);
    assert!(parse_query("403 Database entry is corrupt\r\n").is_err());
    assert!(parse_query("").is_err());
    // Respuesta real de gnudb a un cliente no registrado (05-12-2026).
    let rej = "210 Found exact matches, list follows (until terminating `.')\ndata 0000021 500 Unknown application / developer email for Kinamp 1.0 see https://gnudb.org/howtognudb.php\n.\n";
    let r = parse_query(rej).unwrap();
    assert!(r[0].is_rejection());
    assert!(!m("rock", "1", "Pink Floyd / Animals").is_rejection());
}

const XMCD: &str = "# xmcd\r\n#\r\n# Track frame offsets:\r\n#\t150\r\n#\t22500\r\n#\r\n# Disc length: 600 seconds\r\n#\r\nDISCID=05025602\r\nDTITLE=Los Artistas / Un Álbum\r\nDTITLE= Muy Largo\r\nDYEAR=1997\r\nDGENRE=Pop\r\nTTITLE0=Primera\\tcanción\r\nTTITLE1=Segunda canción con un título que no cabe en una línea y sigue en la \r\nTTITLE1=siguiente\r\nEXTD=Notas\\ndel disco\r\nEXTT0=\r\nEXTT1=Bonus\r\nPLAYORDER=\r\n";

#[test]
fn xmcd_parse() {
    let m = parse_xmcd(XMCD);
    assert_eq!(m.artist.as_deref(), Some("Los Artistas"));
    assert_eq!(m.album.as_deref(), Some("Un Álbum Muy Largo"));
    assert_eq!(m.year.as_deref(), Some("1997"));
    assert_eq!(m.genre.as_deref(), Some("Pop"));
    assert_eq!(m.titles, vec![Some("Primera\tcanción".into()), Some("Segunda canción con un título que no cabe en una línea y sigue en la siguiente".into())]);
    assert_eq!(m.track_artists, vec![None, None]);
    assert_eq!(m.extd.as_deref(), Some("Notas\ndel disco"));
    assert_eq!(m.extt, vec![None, Some("Bonus".into())]);
    assert_eq!(m.source, "CDDB");

    // Respuesta de `cddb read` → xmcd → TrackInfo.
    let resp = format!("210 rock 05025602 CD database entry follows (until terminating `.')\r\n{XMCD}.\r\n");
    let x = parse_read(&resp).unwrap();
    assert_eq!(parse_xmcd(&x), m);
    assert!(parse_read("401 rock 05025602 No such CD entry in database.\r\n").is_err());
    let t = toc(&[150, 22_500], 45_000);
    let i = track_info(&t, &m, 2);
    assert_eq!(i.title.as_deref(), Some(m.titles[1].as_deref().unwrap()));
    assert_eq!(i.artist.as_deref(), Some("Los Artistas"));
    assert_eq!(i.album_artist.as_deref(), Some("Los Artistas"));
    assert_eq!(i.track_no, Some(2));
    assert_eq!(i.duration, Some(300.0));
    assert_eq!((i.sample_rate, i.channels, i.bits_per_sample), (44_100, 2, Some(16)));
}

#[test]
fn xmcd_compilation_and_no_separator() {
    let m = parse_xmcd("DTITLE=Various / Éxitos\nTTITLE0=Grupo A / Canción A\nTTITLE1=Sin separador\n");
    assert_eq!(m.track_artists, vec![Some("Grupo A".into()), None]);
    assert_eq!(m.titles, vec![Some("Canción A".into()), Some("Sin separador".into())]);
    let m = parse_xmcd("DTITLE=Solo Un Título\n");
    assert_eq!((m.artist.as_deref(), m.album.as_deref()), (Some("Solo Un Título"), Some("Solo Un Título")));
    assert!(parse_xmcd("").is_empty());
}

#[test]
fn fallback_without_metadata() {
    let t = toc(&[150, 22_500], 45_000);
    let i = track_info(&t, &DiscMeta::default(), 1);
    assert_eq!(i.title.as_deref(), Some("Pista 1"));
    assert_eq!(i.artist, None);
    assert_eq!(i.duration, Some(298.0));
}

#[test]
fn cdda_bytes_to_f64() {
    // L = 0x7FFF (máx.), R = 0x8000 (mín.), L = 0, R = −1, byte suelto ignorado.
    let bytes = [0xFF, 0x7F, 0x00, 0x80, 0x00, 0x00, 0xFF, 0xFF, 0x12];
    let mut out = vec![9.0];
    cdda_to_f64(&bytes, &mut out);
    assert_eq!(out, vec![9.0, 32767.0 / 32768.0, -1.0, 0.0, -1.0 / 32768.0]);
    // Un sector completo = 588 tramas estéreo = 1176 muestras.
    let mut s = Vec::new();
    cdda_to_f64(&[0u8; SECTOR_BYTES], &mut s);
    assert_eq!(s.len(), 1176);
}

#[test]
fn urls() {
    let u = |unit: &str, track: Option<u8>| Some(CdUrl { unit: unit.into(), track });
    assert_eq!(parse_url(Path::new("cdda://D/3")), u("D", Some(3)));
    assert_eq!(parse_url(Path::new("CDDA://d:/03/")), u("D", Some(3)));
    assert_eq!(parse_url(Path::new("cdda://sr0/12")), u("sr0", Some(12)));
    assert_eq!(parse_url(Path::new("cdda://D")), u("D", None));
    assert_eq!(parse_url(Path::new("cdda://sr1/")), u("sr1", None));
    assert_eq!(parse_url(Path::new("cdda://")), u("", None));
    assert_eq!(parse_url(Path::new("cdda://D/0")), None);
    assert_eq!(parse_url(Path::new("cdda://D/100")), None);
    assert_eq!(parse_url(Path::new("cdda://D/x")), None);
    assert_eq!(parse_url(Path::new("cdda://../3")), None);
    assert_eq!(parse_url(Path::new("http://D/3")), None);
    assert_eq!(CdUrl { unit: "sr0".into(), track: Some(7) }.to_url(), "cdda://sr0/7");
    assert!(kinamp_core::is_url(Path::new("cdda://D/3")));
    assert!(CdInput.expands(Path::new("cdda://D")));
    assert!(!CdInput.expands(Path::new("cdda://D/1")));
    assert_eq!(CdInput.probe(Path::new("cdda://D/1"), &[]), 200);
    assert_eq!(CdInput.probe(Path::new("cdda://D"), &[]), 0);
}

#[test]
fn windows_toc_buffer() {
    // CDROM_TOC: 2 pistas de audio + 1 de datos; MSF 00:02:00 = LBA 0.
    let mut b = vec![0, 26, 1, 3];
    let e = |ctrl: u8, n: u8, m: u8, s: u8, f: u8| [0, 0x10 | ctrl, n, 0, 0, m, s, f];
    b.extend(e(0x0, 1, 0, 2, 0));
    b.extend(e(0x0, 2, 5, 2, 0)); // 5 min → LBA 22 500
    b.extend(e(0x4, 3, 30, 0, 74)); // datos
    b.extend(e(0x4, 0xAA, 40, 0, 0));
    let t = parse_win_toc(&b).unwrap();
    assert_eq!(t.tracks, vec![TocTrack { number: 1, lba: 0, audio: true }, TocTrack { number: 2, lba: 22_500, audio: true }, TocTrack { number: 3, lba: 30 * 60 * 75 + 74 - 150, audio: false }]);
    assert_eq!(t.leadout, 40 * 60 * 75 - 150);
    assert!(parse_win_toc(&b[..12]).is_err());
    assert!(parse_win_toc(&[0, 2, 0, 0]).is_err());
}

fn pack(kind: u8, track: u8, seq: u8, text: &[u8]) -> [u8; PACK_BYTES] {
    assert!(text.len() <= 12, "el texto de un paquete CD-Text ocupa 12 B");
    let mut p = [0u8; PACK_BYTES];
    p[0] = kind;
    p[1] = track;
    p[2] = seq;
    p[4..4 + text.len()].copy_from_slice(text);
    p
}

#[test]
fn cd_text() {
    // Títulos «Álbum\0Uno\0Dos\0» (ISO-8859-1: Á = 0xC1) partidos en dos paquetes; intérpretes
    // «Grupo\0\t\0Invitado\0» (la pista 1 repite el del disco con «\t»).
    let mut d = Vec::new();
    d.extend(pack(0x80, 0, 0, b"\xC1lbum\0Uno\0Do"));
    d.extend(pack(0x80, 2, 1, b"s\0"));
    d.extend(pack(0x81, 0, 2, b"Grupo\0\t\0Invi"));
    d.extend(pack(0x81, 2, 3, b"tado\0"));
    d.extend(pack(0x8F, 0, 4, &[1; 12])); // información de tamaño: ignorada
    let t = cdtext::parse(&d);
    assert_eq!(t.titles.get(&0).map(String::as_str), Some("Álbum"));
    assert_eq!(t.titles.get(&1).map(String::as_str), Some("Uno"));
    assert_eq!(t.titles.get(&2).map(String::as_str), Some("Dos"));
    assert_eq!(t.titles.len(), 3);
    assert_eq!(t.performers.get(&1).map(String::as_str), Some("Grupo"));
    assert_eq!(t.performers.get(&2).map(String::as_str), Some("Invitado"));
    let m = meta_from_cdtext(&toc(&[150, 22_500], 45_000), &t);
    assert_eq!((m.album.as_deref(), m.artist.as_deref()), (Some("Álbum"), Some("Grupo")));
    assert_eq!(m.track_artists, vec![None, Some("Invitado".into())]);
    assert_eq!(track_info(&toc(&[150, 22_500], 45_000), &m, 2).artist.as_deref(), Some("Invitado"));
    assert!(cdtext::parse(&[]).titles.is_empty());
}

#[test]
fn http_chunked() {
    assert_eq!(dechunk(b"4\r\n200 \r\n6;x=1\r\nrock 1\r\n0\r\n\r\n").as_deref(), Some(&b"200 rock 1"[..]));
    assert_eq!(dechunk(b"zz\r\n"), None);
    assert_eq!(dechunk(b"10\r\nabc"), None);
}

#[test]
fn best_match_by_majority() {
    // Respuesta real de gnudb (05-12-2026) para la TOC de `disc_id_published`.
    let real = "210 Found exact matches, list follows (until terminating `.')\r\ndata 370fcd81 Beastie boys / Hello boys\r\ndata 370fce82 Beastie Boys / Hello Nasty\r\ndata 370fd080 Beastie Boys / Hello Nasty\r\ndata 370fd282 Beastie Boys / Hello Nasty\r\ndata 380fcf81 Beastie Boys / Hello Nasty [RM 2009 CD 1]\r\ndata 330fd080 Beastie Boys / Hello Nasty\r\n.\r\n";
    let m = parse_query(real).unwrap();
    assert_eq!(m.len(), 6);
    assert_eq!(cddb::best_match(&m).map(|x| x.id.as_str()), Some("370fce82"));
    // Empate → la primera; rechazos e ids con caracteres raros, fuera.
    let mk = |c: &str, i: &str, t: &str| Match { category: c.into(), id: i.into(), title: t.into() };
    assert_eq!(cddb::best_match(&[mk("rock", "1", "A / B"), mk("rock", "2", "C / D")]).map(|x| x.id.as_str()), Some("1"));
    assert_eq!(cddb::best_match(&[mk("rock", "1&x=y", "A / B"), mk("data", "2", "Unknown application / x")]), None);
    assert_eq!(cddb::best_match(&[]), None);
}
