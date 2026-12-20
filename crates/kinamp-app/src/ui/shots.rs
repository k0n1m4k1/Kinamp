//! Dibuja RadioCast en PNG sin abrir ninguna ventana, para revisar su aspecto:
//! `KINAMP_CONFIG_DIR=<carpeta vacía> KINAMP_UI_SHOTS=<carpeta> cargo test -p kinamp-app --release
//! radio_shots -- --ignored` (`KINAMP_UI_SKIN=<skin.wsz>`, `KINAMP_UI_ZOOM=1.5`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kinamp_core::TrackInfo;
use kinamp_skin::classic::{Sheet, main_layout as L};

use super::radio::{Station, View};
use super::*;
use crate::library::{self as index, By, Song};

const ALBUMS: [(&str, &str, &str, &str, &[&str]); 12] = [
    ("Costa Norte", "Marea Baja", "2019", "Indie", &["Lluvia en el puerto", "Faro", "Arena negra", "Boya", "Temporal"]),
    ("Los Tranvías", "Última parada", "2008", "Rock", &["Línea 7", "Andén vacío", "Billete de vuelta"]),
    ("Nadia Ferrer", "Cartas sin sello", "2021", "Canción", &["Querida Elena", "Posdata", "Buzón"]),
    ("Kassel 88", "Motorik", "1981", "Electrónica", &["Autobahn Nacht", "Signal", "Takt", "Neon"]),
    ("Orquesta Lumière", "Nocturnos", "1997", "Clásica", &["Nocturno n.º 1", "Nocturno n.º 2", "Vals triste"]),
    ("Grupo Candil", "Verbena", "1975", "Folk", &["Jota del molino", "Seguidilla"]),
    ("The Paper Boats", "Harbour Songs", "2012", "Indie", &["Anchor", "Low Tide", "Lanterns"]),
    ("Ryo Tanabe", "東京の雨", "2016", "Jazz", &["雨のち晴れ", "終電", "Shibuya 3 A.M."]),
    ("Sol y Sombra", "Verano del 94", "1994", "Pop", &["Verano del 94", "Chiringuito"]),
    ("Dj Bruma", "Niebla", "2023", "Electrónica", &["Calima", "Rocío"]),
    ("Marta Quiroga", "Raíz", "2017", "Fado", &["Raíz", "Saudade", "Ribeira"]),
    ("Hielo Nueve", "Cero absoluto", "2004", "Metal", &["Permafrost", "Deriva", "Glaciar"]),
];

fn save(cv: Canvas, dir: &std::path::Path, name: &str) {
    let img = cv.into_img();
    let px: Vec<u8> = img.px.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect();
    image::RgbImage::from_raw(img.w, img.h, px).unwrap().save(dir.join(format!("{name}.png"))).unwrap();
}

#[test]
#[ignore]
fn radio_shots() {
    let (Some(dir), true) = (std::env::var_os("KINAMP_UI_SHOTS").map(PathBuf::from), std::env::var_os("KINAMP_CONFIG_DIR").is_some()) else {
        panic!("faltan KINAMP_UI_SHOTS y KINAMP_CONFIG_DIR");
    };
    std::fs::create_dir_all(&dir).unwrap();
    let mut b = EventLoop::<UserEv>::with_user_event();
    #[cfg(windows)]
    winit::platform::windows::EventLoopBuilderExtWindows::with_any_thread(&mut b, true);
    let el = b.build().unwrap();
    let (mut cfg, _) = Config::load();
    crate::i18n::init(&mut cfg.language);
    cfg.library_dirs = vec!["D:/Música".into()];
    cfg.skin = std::env::var("KINAMP_UI_SKIN").unwrap_or_default();
    cfg.fm_memory = vec![87_700, 93_200, 98_400, 0, 0, 0];
    let mut app = new_app(State::new(cfg, Vec::new(), || {}), el.create_proxy(), Instant::now());
    let z: f32 = std::env::var("KINAMP_UI_ZOOM").ok().and_then(|v| v.parse().ok()).unwrap_or(1.5);
    app.z = z;
    app.load_skin();
    let songs: Vec<Song> = ALBUMS
        .iter()
        .flat_map(|&(artist, album, year, genre, t)| {
            t.iter().enumerate().map(move |(i, s)| {
                let path = format!("D:/Música/{artist}/{album}/{:02} {s}.flac", i + 1);
                let o = |s: &str| Some(s.to_string());
                Song::online(&path, &TrackInfo { title: o(s), artist: o(artist), album: o(album), date: o(year), genre: o(genre), track_no: Some(i as u32 + 1), duration: Some(150.0 + (s.len() * 13 % 170) as f64), ..Default::default() })
            })
        })
        .collect();
    for s in &songs {
        let o = |s: &str| Some(s.to_string());
        app.st.info.cache.insert((&*s.path).into(), TrackInfo { title: o(s.name()), artist: o(&s.artist), album: o(&s.album), date: Some(s.year.to_string()), genre: o(&s.genre), duration: Some(s.dur as f64), codec: "FLAC".into(), sample_rate: 44_100, channels: 2, bits_per_sample: Some(16), bitrate_kbps: Some(912), ..Default::default() });
    }
    index::save(&songs).unwrap();
    let st = |name: &str, url: &str, tags: &str, country: &str, region: &str, codec: &str, br: u32, votes: u32| Station { name: name.into(), url: url.into(), tags: tags.into(), country: country.into(), region: region.into(), codec: codec.into(), bitrate: Some(br), votes, ..Default::default() };
    let radios = vec![
        st("Radio Faro", "https://r.example/1", "pop", "ES", "Galicia", "MP3", 128, 90),
        st("Jazz a Medianoche", "https://r.example/2", "jazz", "FR", "Bretagne", "AAC", 96, 80),
        st("Onda Puerto", "https://r.example/3", "noticias", "ES", "Cádiz", "MP3", 192, 70),
        st("Klassik Nord", "https://r.example/4", "classical", "DE", "Hamburg", "FLAC", 900, 60),
        st("Indie Bahía", "https://r.example/5", "indie", "PT", "", "OGG", 160, 50),
    ];
    app.radio.results = radios.clone();
    app.radio.store.favorites = radios[..3].to_vec();
    app.radio.fm = [("Radio Faro", "87.7", 31), ("Onda Puerto", "93.2", 26), ("98.4 MHz", "98.4", 14), ("Clásica", "102.1", 22)].iter().map(|(n, f, v)| st(n, &format!("fm://{f}"), "", "", "", "FM", 0, *v)).collect();
    let shot = |app: &mut App, name: &str, (w, h): (i32, i32)| {
        app.st.cfg.radio_size = [w, h];
        // Varias pasadas: las portadas y la ficha llegan de otros hilos.
        let mut cv = Canvas::new((w as f32 * z) as i32, (h as f32 * z) as i32);
        for _ in 0..4 {
            cv = Canvas::new((w as f32 * z) as i32, (h as f32 * z) as i32);
            app.draw_radio(&mut cv);
            app.lib_side_tick();
            std::thread::sleep(Duration::from_millis(250));
            app.lib_poll();
        }
        save(cv, &dir, name);
    };
    let big = (1180, 720);
    app.lib.checked_for_test();
    app.radio_view(View::Library(By::Albums));
    app.lib_rows();
    app.lib_hit(super::library::LHit::Row(3));
    shot(&mut app, "albumes", big);
    app.radio_view(View::Library(By::Songs));
    app.lib_rows();
    app.lib_hit(super::library::LHit::Row(4));
    shot(&mut app, "canciones", big);
    shot(&mut app, "canciones_min", (745, 435));
    app.radio_view(View::Library(By::Folders));
    shot(&mut app, "carpetas", (900, 560));
    app.radio_view(View::Library(By::Albums));
    app.lib_rows();
    app.lib_hit(super::library::LHit::Row(3));
    app.tagger_demo();
    shot(&mut app, "etiquetar", big);
    shot(&mut app, "etiquetar_min", (745, 435));
    app.tagger_leave();
    app.radio.view = View::Directory;
    app.radio.sel = Some("https://r.example/2".into());
    shot(&mut app, "directorio", big);
    shot(&mut app, "directorio_min", (745, 435));
    app.radio.view = View::Fm;
    app.st.status.path = Some("fm://93.2".into());
    app.st.status.state = kinamp_engine::PlayState::Playing;
    app.st.status.info = Some(TrackInfo { channels: 2, sample_rate: 48_000, codec: "FM".into(), ..Default::default() });
    app.st.live_title = Some(("fm://93.2".into(), "Costa Norte - Faro".into()));
    shot(&mut app, "fm", big);
    shot(&mut app, "fm_min", (745, 435));
    app.st.cfg.library_dirs.clear();
    app.radio.view = View::Library(By::Albums);
    shot(&mut app, "vacia", (900, 560));
}

/// Hoja de imágenes del reproductor de la web (`site/player.js`): la ventana principal real, parada,
/// sonando y con los botones pulsados, y debajo las piezas que se mueven. `KINAMP_PLAYER_SHEET=<png>`.
#[test]
#[ignore]
fn player_sheet() {
    let out = PathBuf::from(std::env::var_os("KINAMP_PLAYER_SHEET").expect("falta KINAMP_PLAYER_SHEET"));
    assert!(std::env::var_os("KINAMP_CONFIG_DIR").is_some(), "falta KINAMP_CONFIG_DIR");
    let mut b = EventLoop::<UserEv>::with_user_event();
    #[cfg(windows)]
    winit::platform::windows::EventLoopBuilderExtWindows::with_any_thread(&mut b, true);
    let el = b.build().unwrap();
    let cfg = Config { volume: 0.7, ..Default::default() };
    let mut app = new_app(State::new(cfg, Vec::new(), || {}), el.create_proxy(), Instant::now());
    let z = 3;
    app.z = z as f32;
    app.load_skin();
    app.st.vol.v = 0.7;
    // Sobre negro y sobre blanco: de la diferencia sale la transparencia de cada pieza.
    let mut render = |back: u32| {
        (app.st.status.state, app.st.status.info) = (kinamp_engine::PlayState::Stopped, None);
        let mut sheet = Canvas::new(275 * z, 481 * z);
        sheet.clear(back);
        let main = |app: &mut App, sheet: &mut Canvas, n: i32, pressed: bool| {
            let mut cv = Canvas::new(275 * z, 116 * z);
            app.draw_main(&mut cv);
            app.rt.draw(&mut cv, "MAIN_TITLE_BAR_SELECTED", 0, 0);
            if pressed {
                for (s, r) in [("PREVIOUS", L::PREV), ("PLAY", L::PLAY), ("PAUSE", L::PAUSE), ("STOP", L::STOP), ("NEXT", L::NEXT), ("EJECT", L::EJECT)] {
                    app.rt.draw(&mut cv, &format!("MAIN_{s}_BUTTON_ACTIVE"), r.0, r.1);
                }
            }
            let img = cv.into_img();
            sheet.blit(&img, Rect::new(0, 0, 275 * z, 116 * z), 0, n * 116 * z, 255);
            img
        };
        let idle = main(&mut app, &mut sheet, 0, false);
        app.st.status.state = kinamp_engine::PlayState::Playing;
        app.st.status.info = Some(TrackInfo { channels: 2, sample_rate: 44_100, bitrate_kbps: Some(320), duration: Some(100.0), ..Default::default() });
        main(&mut app, &mut sheet, 1, false);
        main(&mut app, &mut sheet, 2, true);
        for n in 1..3 {
            // Lo que dibuja la web en vivo, en blanco; la barra de posición, sin tirador.
            for r in [Rect::new(24, 26, 78, 33), Rect::new(L::MARQUEE.0, L::MARQUEE.1, L::MARQUEE.2, L::MARQUEE.3)] {
                let r = r.scale(z as f32);
                sheet.blit(&idle, r, r.x, r.y + n * 116 * z, 255);
            }
            let r = Rect::new(L::POSITION.0, L::POSITION.1, L::POSITION.2, L::POSITION.3).scale(z as f32);
            sheet.blit(&idle, r, r.x, r.y + n * 116 * z, 255);
            app.rt.draw(&mut sheet, "MAIN_POSITION_SLIDER_BACKGROUND", L::POSITION.0, L::POSITION.1 + n * 116);
        }
        let rt = &app.rt;
        for d in 0..10 {
            rt.draw(&mut sheet, &format!("DIGIT_{d}{}", if rt.has(Sheet::NumsEx) { "_EX" } else { "" }), d * 9, 348);
        }
        for (s, x) in [("MAIN_PLAYING_INDICATOR", 100), ("MAIN_PAUSED_INDICATOR", 110), ("MAIN_STOPPED_INDICATOR", 120), ("MAIN_POSITION_SLIDER_THUMB", 135), ("MAIN_POSITION_SLIDER_THUMB_SELECTED", 170), ("MAIN_VOLUME_THUMB", 205), ("MAIN_VOLUME_THUMB_SELECTED", 222)] {
            rt.draw(&mut sheet, s, x, 348);
        }
        for f in 0..28 {
            rt.draw_region(&mut sheet, Sheet::Volume, Rect::new(0, f * 15, 68, 13), f % 4 * 68, 364 + f / 4 * 13, 255);
        }
        for (i, t) in ["KINAMP INTRO *** CLASSIC SKINS - MODERN ENGINE - ZERO BLOAT *** ", "KINAMP INTRO *** SKINS CLASICOS - MOTOR MODERNO - CERO LASTRE *** "].iter().enumerate() {
            let t: Vec<char> = t.chars().collect();
            for (j, part) in t.chunks(55).enumerate() {
                rt.text(&mut sheet, &part.iter().collect::<String>(), 0, 457 + (i * 12 + j * 6) as i32, 275, 0);
            }
        }
        sheet.into_img()
    };
    let (black, white) = (render(0xFF00_0000), render(0xFFFF_FFFF));
    println!("viscolor: {}", app.rt.viscolor.iter().map(|c| format!("\"#{:06x}\"", c & 0xFF_FFFF)).collect::<Vec<_>>().join(","));
    let ch = |c: u32, s: u32| (c >> s) & 0xFF;
    let px: Vec<u8> = black
        .px
        .iter()
        .zip(&white.px)
        .flat_map(|(&k, &w)| {
            let a = 255 - ch(w, 8).saturating_sub(ch(k, 8));
            let c = |s| (ch(k, s) * 255 / a.max(1)).min(255) as u8;
            [c(16), c(8), c(0), a as u8]
        })
        .collect();
    image::RgbaImage::from_raw(black.w, black.h, px).unwrap().save(out).unwrap();
}
