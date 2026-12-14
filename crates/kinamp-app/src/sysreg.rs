//! Registro de Kinamp en el sistema como aplicación capaz de abrir sus formatos,
//! SIN imponerse como predeterminada (la elección la hace el usuario en el SO).
//!
//! Windows (HKCU, sin privilegios):
//! - `Software\Classes\Kinamp.AudioFile` (ProgID: icono, `open` → `kinamp.exe "%1"`).
//! - `Software\Classes\.<ext>\OpenWithProgids\Kinamp.AudioFile` → aparece en «Abrir con».
//! - `Software\Classes\Applications\kinamp.exe\SupportedTypes`.
//! - `Software\Kinamp\Capabilities` (FileAssociations + MimeAssociations) y
//!   `Software\RegisteredApplications\Kinamp` → aparece en «Aplicaciones predeterminadas».
//!
//! Linux (XDG): `~/.local/share/applications/kinamp.desktop` con `MimeType=` e icono en
//! `~/.local/share/icons/hicolor/256x256/apps/kinamp.png`; `update-desktop-database`.
//!
//! Distribución portable: la ruta del ejecutable queda escrita; si se mueve la carpeta
//! (USB con otra letra) hay que volver a registrar.

use std::path::{Path, PathBuf};

pub const PROGID: &str = "Kinamp.AudioFile";

/// Tipo MIME de una extensión (IANA si existe; si no, el `x-` de uso común).
pub fn mime(ext: &str) -> String {
    match ext {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "wav" | "wave" => "audio/wav",
        "mid" | "midi" | "kar" => "audio/midi",
        "m4a" | "m4b" | "mp4" => "audio/mp4",
        "aac" => "audio/aac",
        "wma" | "asf" => "audio/x-ms-wma",
        "mod" => "audio/x-mod",
        "xm" => "audio/x-xm",
        "s3m" => "audio/x-s3m",
        "it" => "audio/x-it",
        "m3u" => "audio/x-mpegurl",
        "m3u8" => "application/vnd.apple.mpegurl",
        "pls" => "audio/x-scpls",
        e => return format!("audio/x-{e}"),
    }
    .into()
}

/// Contenido del fichero `.desktop` (Linux).
pub fn desktop_entry(exe: &Path, exts: &[&str]) -> String {
    let mut mimes: Vec<String> = exts.iter().map(|e| mime(e)).collect();
    mimes.sort();
    mimes.dedup();
    format!(
        "[Desktop Entry]\nType=Application\nName=Kinamp\nGenericName=Reproductor de audio\nComment=Reproductor de audio con skins clásicos\nExec=\"{}\" %F\nIcon=kinamp\nTerminal=false\nCategories=AudioVideo;Audio;Player;\nMimeType={};\n",
        exe.display(),
        mimes.join(";")
    )
}

// ------------------------------------------------------------ Linux / XDG

/// Escribe `.desktop` e icono bajo `data_home` (normalmente `~/.local/share`).
pub fn register_xdg(data_home: &Path, exe: &Path, exts: &[&str], icon_png: &[u8]) -> std::io::Result<Vec<PathBuf>> {
    let apps = data_home.join("applications");
    let icons = data_home.join("icons/hicolor/256x256/apps");
    std::fs::create_dir_all(&apps)?;
    std::fs::create_dir_all(&icons)?;
    let d = apps.join("kinamp.desktop");
    std::fs::write(&d, desktop_entry(exe, exts))?;
    let i = icons.join("kinamp.png");
    std::fs::write(&i, icon_png)?;
    // Actualiza la caché de tipos si la herramienta existe (opcional).
    let _ = std::process::Command::new("update-desktop-database").arg(&apps).status();
    Ok(vec![d, i])
}

pub fn unregister_xdg(data_home: &Path) -> std::io::Result<()> {
    for p in [data_home.join("applications/kinamp.desktop"), data_home.join("icons/hicolor/256x256/apps/kinamp.png")] {
        if p.exists() {
            std::fs::remove_file(p)?;
        }
    }
    let _ = std::process::Command::new("update-desktop-database").arg(data_home.join("applications")).status();
    Ok(())
}

pub fn xdg_data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

// ------------------------------------------------------------ Windows

#[cfg(windows)]
pub mod win {
    use std::path::Path;

    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};

    use super::{PROGID, mime};

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Crea `sub` (bajo HKCU) y fija el valor `name` (`None` = valor por defecto).
    fn set(sub: &str, name: Option<&str>, val: Option<&str>) -> Result<(), String> {
        unsafe {
            let mut k: HKEY = 0;
            let r = RegCreateKeyExW(HKEY_CURRENT_USER, w(sub).as_ptr(), 0, std::ptr::null(), REG_OPTION_NON_VOLATILE, KEY_ALL_ACCESS, std::ptr::null(), &mut k, std::ptr::null_mut());
            if r != 0 {
                return Err(format!("RegCreateKeyExW({sub}) = {r}"));
            }
            let n = name.map(w);
            let np = n.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
            let r = match val {
                Some(v) => {
                    let d = w(v);
                    RegSetValueExW(k, np, 0, REG_SZ, d.as_ptr() as *const u8, (d.len() * 2) as u32)
                }
                None => RegSetValueExW(k, np, 0, REG_NONE, std::ptr::null(), 0),
            };
            RegCloseKey(k);
            if r != 0 { Err(format!("RegSetValueExW({sub}) = {r}")) } else { Ok(()) }
        }
    }

    fn del_tree(sub: &str) {
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, w(sub).as_ptr());
            // RegDeleteTreeW vacía la clave; se borra la clave misma.
            let (parent, leaf) = sub.rsplit_once('\\').unwrap_or(("", sub));
            let mut k: HKEY = 0;
            if RegOpenKeyExW(HKEY_CURRENT_USER, w(parent).as_ptr(), 0, KEY_ALL_ACCESS, &mut k) == 0 {
                RegDeleteTreeW(k, w(leaf).as_ptr());
                windows_sys::Win32::System::Registry::RegDeleteKeyW(k, w(leaf).as_ptr());
                RegCloseKey(k);
            }
        }
    }

    fn del_value(sub: &str, name: &str) {
        unsafe {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, w(sub).as_ptr(), w(name).as_ptr());
        }
    }

    pub fn get(sub: &str, name: Option<&str>) -> Option<String> {
        unsafe {
            let n = name.map(w);
            let np = n.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
            let mut buf = vec![0u16; 1024];
            let mut len = (buf.len() * 2) as u32;
            let r = RegGetValueW(HKEY_CURRENT_USER, w(sub).as_ptr(), np, RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr() as _, &mut len);
            (r == 0).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
        }
    }

    /// Registra bajo `root` (normalmente `Software`; los tests usan una rama aislada).
    pub fn register(root: &str, exe: &Path, exts: &[&str]) -> Result<(), String> {
        let exe = exe.display().to_string();
        let cmd = format!("\"{exe}\" \"%1\"");
        let classes = format!("{root}\\Classes");
        let prog = format!("{classes}\\{PROGID}");
        set(&prog, None, Some("Audio (Kinamp)"))?;
        set(&format!("{prog}\\DefaultIcon"), None, Some(&format!("\"{exe}\",0")))?;
        set(&format!("{prog}\\shell\\open\\command"), None, Some(&cmd))?;
        let app = format!("{classes}\\Applications\\kinamp.exe");
        set(&format!("{app}\\shell\\open\\command"), None, Some(&cmd))?;
        set(&app, Some("FriendlyAppName"), Some("Kinamp"))?;
        let caps = format!("{root}\\Kinamp\\Capabilities");
        set(&caps, Some("ApplicationName"), Some("Kinamp"))?;
        set(&caps, Some("ApplicationDescription"), Some("Reproductor de audio con skins clásicos"))?;
        set(&caps, Some("ApplicationIcon"), Some(&format!("\"{exe}\",0")))?;
        for e in exts {
            let dot = format!(".{e}");
            set(&format!("{classes}\\{dot}\\OpenWithProgids"), Some(PROGID), None)?;
            set(&format!("{app}\\SupportedTypes"), Some(&dot), Some(""))?;
            set(&format!("{caps}\\FileAssociations"), Some(&dot), Some(PROGID))?;
            set(&format!("{caps}\\MimeAssociations"), Some(&mime(e)), Some(PROGID))?;
        }
        set(&format!("{root}\\RegisteredApplications"), Some("Kinamp"), Some(&format!("{root}\\Kinamp\\Capabilities")))?;
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
        Ok(())
    }

    /// Deshace `register` (no toca la elección de predeterminados del usuario).
    pub fn unregister(root: &str, exts: &[&str]) {
        let classes = format!("{root}\\Classes");
        for e in exts {
            del_value(&format!("{classes}\\.{e}\\OpenWithProgids"), PROGID);
        }
        del_tree(&format!("{classes}\\{PROGID}"));
        del_tree(&format!("{classes}\\Applications\\kinamp.exe"));
        del_tree(&format!("{root}\\Kinamp\\Capabilities"));
        del_value(&format!("{root}\\RegisteredApplications"), "Kinamp");
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    }

    /// ¿Registrado y apuntando a `exe`?
    pub fn registered(root: &str, exe: &Path) -> bool {
        get(&format!("{root}\\Classes\\{PROGID}\\shell\\open\\command"), None).is_some_and(|c| c.contains(&exe.display().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_and_desktop() {
        assert_eq!(mime("mp3"), "audio/mpeg");
        assert_eq!(mime("opus"), "audio/x-opus");
        let d = desktop_entry(Path::new("/opt/kinamp/kinamp"), &["mp3", "flac", "oga", "ogg"]);
        assert!(d.contains("Exec=\"/opt/kinamp/kinamp\" %F"));
        assert!(d.contains("MimeType=audio/flac;audio/mpeg;audio/ogg;\n"), "{d}");
    }

    #[test]
    fn xdg_roundtrip() {
        let t = std::env::temp_dir().join(format!("kinamp-xdg-{}", std::process::id()));
        let files = register_xdg(&t, Path::new("/opt/kinamp/kinamp"), &["mp3"], b"png").unwrap();
        assert!(files.iter().all(|f| f.exists()));
        unregister_xdg(&t).unwrap();
        assert!(files.iter().all(|f| !f.exists()));
        let _ = std::fs::remove_dir_all(&t);
    }

    /// Escribe en una rama aislada de HKCU (`Software\KinampTest-<pid>`) y la borra.
    #[cfg(windows)]
    #[test]
    fn windows_registry_sandbox() {
        let root = format!("Software\\KinampTest-{}", std::process::id());
        let exe = Path::new(r"C:\Kinamp\kinamp.exe");
        win::register(&root, exe, &["mp3", "flac"]).unwrap();
        assert!(win::registered(&root, exe));
        assert_eq!(win::get(&format!("{root}\\Kinamp\\Capabilities\\FileAssociations"), Some(".flac")).as_deref(), Some(PROGID));
        assert_eq!(win::get(&format!("{root}\\Kinamp\\Capabilities\\MimeAssociations"), Some("audio/mpeg")).as_deref(), Some(PROGID));
        win::unregister(&root, &["mp3", "flac"]);
        assert!(!win::registered(&root, exe));
        // Limpieza total de la rama de prueba.
        unsafe {
            let w: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            windows_sys::Win32::System::Registry::RegDeleteTreeW(windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, w.as_ptr());
            let k: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            windows_sys::Win32::System::Registry::RegDeleteKeyW(windows_sys::Win32::System::Registry::HKEY_CURRENT_USER, k.as_ptr());
        }
    }
}
