//! Recursos de Windows para los binarios de Kinamp, desde `build.rs`: información de versión
//! (VERSIONINFO, con autor), y en ejecutables icono y manifiesto. Se compilan con `rc.exe` del
//! Windows SDK y se enlazan con `link.exe` de MSVC. En otros SO o sin SDK no hace nada (aviso).
//!
//! Por qué: un binario sin VERSIONINFO ni manifiesto puntúa peor en la heurística en la nube
//! de Defender (`Trojan:Win32/Bearfoos.B!ml` sobre kinamp.exe en otro equipo, 05-12-2026).
//! Firma de código (Authenticode): no hecha; ver docs/manual.md / manual.es.md (SmartScreen).

use std::path::{Path, PathBuf};
use std::process::Command;

/// Autor que figura en «Empresa» y en el copyright (petición expresa del usuario).
pub const AUTHOR: &str = "Luis Andrés González Picazo @k0n1m4k1";
pub const PRODUCT: &str = "Kinamp";
pub const LICENSE: &str = "AGPL-3.0-or-later";

/// Plugin `cdylib`: «Kinamp: plugin <crate>» y `<crate>.dll`.
pub fn plugin() {
    let name = env("CARGO_PKG_NAME");
    embed(&format!("{PRODUCT}: plugin {name}"), &format!("{name}.dll"), Target::Dll);
}

/// Un ejecutable del crate (`[[bin]]` llamado `bin`), con icono opcional y manifiesto
/// `asInvoker`. Un `.res` por binario: cada uno lleva su propio `OriginalFilename`.
pub fn exe(bin: &str, description: &str, icon: Option<&Path>) {
    embed(description, &format!("{bin}.exe"), Target::Exe { bin: bin.to_owned(), icon: icon.map(Path::to_path_buf) });
}

enum Target {
    Exe { bin: String, icon: Option<PathBuf> },
    Dll,
}

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RC") {
        return Some(p.into());
    }
    let arch = match env("CARGO_CFG_TARGET_ARCH").as_str() {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };
    let root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut vers: Vec<PathBuf> = std::fs::read_dir(&root).ok()?.flatten().map(|e| e.path()).filter(|p| p.join(arch).join("rc.exe").exists()).collect();
    vers.sort();
    vers.pop().map(|v| v.join(arch).join("rc.exe"))
}

/// Ruta para un `.rc` (barras invertidas dobles, sin prefijo `\\?\`).
fn rc_path(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "\\\\")
}

/// Texto del `.rc` (público para el test; no depende del entorno de cargo).
pub fn script(version: &str, description: &str, original: &str, dll: bool, icon: Option<&str>, manifest: Option<&str>) -> String {
    let mut n: Vec<u16> = version.split(['.', '-', '+']).take(3).map(|x| x.parse().unwrap_or(0)).collect();
    n.resize(4, 0);
    let (a, b, c, d) = (n[0], n[1], n[2], n[3]);
    let mut s = String::from("#pragma code_page(65001)\n");
    if let Some(i) = icon {
        s += &format!("1 ICON \"{i}\"\n");
    }
    if let Some(m) = manifest {
        s += &format!("1 24 \"{m}\"\n");
    }
    let filetype = if dll { "0x2" } else { "0x1" };
    s += &format!(
        r#"1 VERSIONINFO
FILEVERSION {a},{b},{c},{d}
PRODUCTVERSION {a},{b},{c},{d}
FILEOS 0x40004
FILETYPE {filetype}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "0C0A04B0"
    BEGIN
      VALUE "CompanyName", "{AUTHOR}"
      VALUE "FileDescription", "{description}"
      VALUE "FileVersion", "{version}"
      VALUE "OriginalFilename", "{original}"
      VALUE "ProductName", "{PRODUCT}"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "© 2026 {AUTHOR} · {LICENSE}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0C0A, 1200
  END
END
"#
    );
    s
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Kinamp.Player" version="1.0.0.0" processorArchitecture="amd64"/>
  <description>Kinamp, reproductor de audio</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
  </compatibility>
</assembly>
"#;

fn embed(description: &str, original: &str, target: Target) {
    println!("cargo:rerun-if-env-changed=RC");
    if env("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe no encontrado: {original} sin información de versión");
        return;
    };
    let out = PathBuf::from(env("OUT_DIR"));
    let stem = match &target {
        Target::Dll => "kinamp".to_owned(),
        Target::Exe { bin, .. } => bin.clone(),
    };
    let (dll, icon, manifest) = match &target {
        Target::Dll => (true, None, None),
        Target::Exe { icon, .. } => {
            let m = out.join("kinamp.manifest");
            std::fs::write(&m, MANIFEST).unwrap();
            let icon = icon.as_ref().and_then(|i| {
                println!("cargo:rerun-if-changed={}", i.display());
                i.canonicalize().ok()
            });
            (false, icon.map(|i| rc_path(&i)), Some(rc_path(&m)))
        }
    };
    let script_path = out.join(format!("{stem}.rc"));
    std::fs::write(&script_path, script(&env("CARGO_PKG_VERSION"), description, original, dll, icon.as_deref(), manifest.as_deref())).unwrap();
    let res = out.join(format!("{stem}.res"));
    let ok = Command::new(rc).arg("/nologo").arg("/fo").arg(&res).arg(&script_path).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        println!("cargo:warning=rc.exe falló: {original} sin información de versión");
        return;
    }
    match target {
        Target::Dll => println!("cargo:rustc-link-arg-cdylib={}", res.display()),
        Target::Exe { bin, .. } => println!("cargo:rustc-link-arg-bin={bin}={}", res.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_has_author_version_and_type() {
        let s = script("1.2.3", "Kinamp: plugin in_mp3", "in_mp3.dll", true, None, None);
        assert!(s.contains("FILEVERSION 1,2,3,0") && s.contains("FILETYPE 0x2"));
        assert!(s.contains(&format!("\"CompanyName\", \"{AUTHOR}\"")));
        assert!(s.contains("\"OriginalFilename\", \"in_mp3.dll\""));
        assert!(!s.contains("ICON") && !s.contains("1 24"));
        let e = script("1.0.0", "Kinamp", "kinamp.exe", false, Some("a.ico"), Some("m.manifest"));
        assert!(e.contains("1 ICON \"a.ico\"") && e.contains("1 24 \"m.manifest\"") && e.contains("FILETYPE 0x1"));
    }
}
