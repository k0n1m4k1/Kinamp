//! Icono, manifiesto e informaciÃ³n de versiÃ³n (autor) de `kinamp.exe` y `kinamp-cli.exe` en
//! Windows: ver `kinamp-winres`. Sin Windows SDK: aviso y ejecutable sin recursos.

use std::path::PathBuf;

fn main() {
    let ico = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../assets/kinamp.ico");
    kinamp_winres::exe("kinamp", "Kinamp - reproductor de audio", Some(&ico));
    kinamp_winres::exe("kinamp-cli", "Kinamp - línea de órdenes", Some(&ico));
}
