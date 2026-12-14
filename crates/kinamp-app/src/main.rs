#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Kinamp: GUI. Argumentos = ficheros/carpetas/M3U a cargar y reproducir.

fn main() {
    let files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    if let Err(e) = kinamp_app::ui::run(files) {
        eprintln!("kinamp: {e}");
        std::process::exit(1);
    }
}
