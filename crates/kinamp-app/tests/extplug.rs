//! Ciclo completo de un plugin externo. Requiere la biblioteca de `ext_tone` ya
//! compilada: `KINAMP_TEST_EXT=<ruta a ext_tone.dll|libext_tone.so>`; sin ella se omite.

use std::path::PathBuf;

use kinamp_app::extplug;
use kinamp_core::InputConfig;

#[test]
fn external_plugin_lifecycle() {
    let Some(lib) = std::env::var_os("KINAMP_TEST_EXT").map(PathBuf::from) else {
        eprintln!("KINAMP_TEST_EXT sin definir: prueba omitida");
        return;
    };
    let tmp = std::env::temp_dir().join(format!("kinamp-ext-{}", std::process::id()));
    let dir = tmp.join("plugins");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(&lib, dir.join(lib.file_name().unwrap())).unwrap();
    let cache = tmp.join("plugins.toml");

    // 1.er escaneo: carga para leer metadatos y descarga.
    let s1 = extplug::scan(&dir, &cache, &["in_mp3"]);
    assert!(s1.errors.is_empty(), "{:?}", s1.errors);
    assert_eq!((s1.probed, s1.set.inputs.len()), (1, 1));
    let p = &s1.set.inputs[0];
    assert_eq!(p.id(), "ext_tone");
    assert_eq!(p.extensions(), &["tone"]);
    assert_eq!(p.settings().len(), 1);
    assert_eq!(extplug::loads(), 0, "metadatos sin carga para uso");

    // 2.º escaneo: desde caché, sin tocar la biblioteca.
    let s2 = extplug::scan(&dir, &cache, &[]);
    assert_eq!((s2.probed, s2.set.inputs.len()), (0, 1));
    let p = s2.set.inputs[0].clone();
    p.configure("amp", "20"); // antes de cargar: queda pendiente
    assert_eq!(extplug::loads(), 0);

    // Uso real: se carga y aplica el ajuste pendiente.
    let f = tmp.join("a.tone");
    std::fs::write(&f, "1000 0.5").unwrap();
    assert!(p.probe(&f, b"1000") > 0);
    assert_eq!(extplug::loads(), 1);
    let mut d = p.open(&f, &InputConfig::default()).unwrap();
    let mut v = Vec::new();
    while d.read(&mut v).unwrap() > 0 {}
    let peak = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    println!("frames {} pico {peak:.4}", v.len() / 2);
    assert_eq!(v.len() / 2, 24000);
    assert!((peak - 0.2).abs() < 1e-3, "amp aplicada: {peak}");

    // Id duplicado frente a uno ya registrado: se ignora con aviso.
    let s3 = extplug::scan(&dir, &cache, &["ext_tone"]);
    assert_eq!(s3.set.inputs.len(), 0);
    assert_eq!(s3.errors.len(), 1);
    let _ = std::fs::remove_dir_all(&tmp);
}
