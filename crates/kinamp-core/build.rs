//! Etiqueta de ABI para plugins dinámicos: versión exacta de rustc usada al compilar y
//! huella de las fuentes de kinamp-core (cambia el trait → cambia la etiqueta → el host
//! rechaza la DLL vieja en vez de saltar a un vtable desalineado).
fn main() {
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let v = std::process::Command::new(rustc)
        .arg("-V")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "rustc-desconocido".into());
    println!("cargo:rustc-env=KINAMP_RUSTC={v}");
    println!("cargo:rustc-env=KINAMP_CORE_HASH={:016x}", source_hash());
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");
}

/// FNV-1a de 64 bit sobre `Cargo.toml` y `src/**/*.rs` (orden por ruta relativa, CRLF → LF
/// para que Windows y Linux den la misma huella con el mismo código).
fn source_hash() -> u64 {
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let mut files = vec![root.join("Cargo.toml")];
    walk(&root.join("src"), &mut files);
    files.sort();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for &c in bytes {
            h ^= c as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for f in files {
        let rel = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        eat(rel.as_bytes());
        eat(&[0]);
        let data = std::fs::read(&f).unwrap_or_default();
        let lf: Vec<u8> = data.iter().enumerate().filter(|&(i, &c)| !(c == b'\r' && data.get(i + 1) == Some(&b'\n'))).map(|(_, &c)| c).collect();
        eat(&lf);
        eat(&[0]);
    }
    h
}
