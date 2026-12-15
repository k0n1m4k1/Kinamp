//! Acceso a la unidad óptica: TOC, lectura digital de audio (CDDA) y CD-Text.
//!
//! - Windows: `DeviceIoControl` sobre `\\.\D:` (`IOCTL_CDROM_READ_TOC`, `IOCTL_CDROM_RAW_READ`,
//!   `IOCTL_CDROM_READ_TOC_EX` formato CD-Text). Unidad = letra («D»).
//! - Linux: ioctls `CDROMREADTOCHDR`, `CDROMREADTOCENTRY`, `CDROMREADAUDIO` sobre `/dev/<unidad>`
//!   («sr0»). Sin CD-Text (haría falta SG_IO con READ TOC/PMA/ATIP en bruto).
//! - macOS: el volumen que monta el sistema (cddafs), sin ioctl: ver [`crate::cddafs`].
//!   Unidad = nombre BSD del disco («disk4»). Sin CD-Text.
//!
//! Ni windows-sys 0.52 ni libc declaran estas estructuras: se definen aquí `#[repr(C)]` con
//! el mismo diseño que `ntddcdrm.h` y `linux/cdrom.h` (tamaños comprobados en compilación).

use crate::toc::{Toc, TocTrack, msf_to_lba};

/// Parsea la salida de `IOCTL_CDROM_READ_TOC` (CDROM_TOC, direcciones MSF): cabecera de 4 B
/// (longitud BE, primera, última) y entradas TRACK_DATA de 8 B
/// `[res, Control(nibble bajo)|Adr<<4, pista, res, 0, M, S, F]`, la última = lead-out (0xAA).
pub fn parse_win_toc(buf: &[u8]) -> Result<Toc, String> {
    if buf.len() < 4 {
        return Err("TOC corta".into());
    }
    let (first, last) = (buf[2], buf[3]);
    if first == 0 || last < first || last > 99 {
        return Err(format!("TOC no válida (pistas {first}..{last})"));
    }
    let n = (last - first) as usize + 2;
    let mut toc = Toc::default();
    for i in 0..n {
        let e = buf.get(4 + i * 8..4 + i * 8 + 8).ok_or("TOC truncada")?;
        let lba = msf_to_lba(e[5], e[6], e[7]);
        if e[2] == 0xAA || i == n - 1 {
            toc.leadout = lba;
            break;
        }
        toc.tracks.push(TocTrack { number: e[2], lba, audio: e[1] & 0x04 == 0 });
    }
    if toc.tracks.is_empty() || toc.leadout <= toc.tracks[0].lba {
        return Err("TOC sin pistas".into());
    }
    Ok(toc)
}

#[cfg(windows)]
pub use win::{Drive, list_drives};

#[cfg(target_os = "linux")]
pub use linux::{Drive, list_drives};

#[cfg(target_os = "macos")]
pub use crate::cddafs::{Drive, list_drives};

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub use other::{Drive, list_drives};

// ------------------------------------------------------------------ otros (BSD…)

/// Sin lectura de CD de audio en este sistema: compila, no lista unidades y abrir falla.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod other {
    use super::Toc;

    pub struct Drive;

    impl Drive {
        pub fn open(_unit: &str) -> Result<Drive, String> {
            Err("CD de audio no disponible en este sistema".into())
        }
        pub fn read_toc(&self) -> Result<Toc, String> {
            Err("CD de audio no disponible en este sistema".into())
        }
        pub fn read_audio(&self, _lba: u32, _sectors: u32, _buf: &mut [u8]) -> Result<(), String> {
            Err("CD de audio no disponible en este sistema".into())
        }
        pub fn cd_text(&self) -> Option<Vec<u8>> {
            None
        }
    }

    pub fn list_drives() -> Vec<String> {
        Vec::new()
    }
}

// ------------------------------------------------------------------ Windows

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives, OPEN_EXISTING};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    use crate::toc::{SECTOR_BYTES, Toc};

    const fn ctl_code(device: u32, function: u32, method: u32, access: u32) -> u32 {
        (device << 16) | (access << 14) | (function << 2) | method
    }
    const FILE_DEVICE_CD_ROM: u32 = 0x02;
    const FILE_READ_ACCESS: u32 = 0x01;
    const METHOD_BUFFERED: u32 = 0;
    const METHOD_OUT_DIRECT: u32 = 2;
    const IOCTL_CDROM_READ_TOC: u32 = ctl_code(FILE_DEVICE_CD_ROM, 0x0000, METHOD_BUFFERED, FILE_READ_ACCESS);
    const IOCTL_CDROM_RAW_READ: u32 = ctl_code(FILE_DEVICE_CD_ROM, 0x000F, METHOD_OUT_DIRECT, FILE_READ_ACCESS);
    const IOCTL_CDROM_READ_TOC_EX: u32 = ctl_code(FILE_DEVICE_CD_ROM, 0x0015, METHOD_BUFFERED, FILE_READ_ACCESS);
    // Valores de ntddcdrm.h.
    const _: () = assert!(IOCTL_CDROM_READ_TOC == 0x24000 && IOCTL_CDROM_RAW_READ == 0x2403E && IOCTL_CDROM_READ_TOC_EX == 0x24054);
    const DRIVE_CDROM: u32 = 5;
    /// TRACK_MODE_TYPE::CDDA.
    const CDDA: i32 = 2;
    const CDROM_READ_TOC_EX_FORMAT_CDTEXT: u8 = 0x05;
    /// sizeof(CDROM_TOC) = 4 + 100 × 8.
    const TOC_BYTES: usize = 804;

    /// RAW_READ_INFO.
    #[repr(C)]
    #[allow(dead_code)] // campos leídos por el driver, no por Rust
    struct RawReadInfo {
        /// Desplazamiento en bytes «cocinados»: LBA × 2048.
        disk_offset: i64,
        sector_count: u32,
        track_mode: i32,
    }
    const _: () = assert!(size_of::<RawReadInfo>() == 16);

    pub struct Drive {
        h: HANDLE,
    }

    // Un HANDLE de fichero se puede usar desde cualquier hilo.
    unsafe impl Send for Drive {}

    impl Drop for Drive {
        fn drop(&mut self) {
            // SAFETY: handle propio, abierto con CreateFileW y no cerrado antes.
            unsafe { CloseHandle(self.h) };
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// Letra de unidad válida («D», «d», «D:») → «D».
    fn letter(unit: &str) -> Option<char> {
        let u = unit.trim_end_matches(':');
        let mut c = u.chars();
        let l = c.next()?;
        (c.next().is_none() && l.is_ascii_alphabetic()).then(|| l.to_ascii_uppercase())
    }

    impl Drive {
        pub fn open(unit: &str) -> Result<Drive, String> {
            let l = letter(unit).ok_or_else(|| format!("unidad «{unit}» no válida (use una letra: D)"))?;
            let path = wide(&format!(r"\\.\{l}:"));
            // SAFETY: ruta terminada en NUL; sin atributos de seguridad ni plantilla.
            let h = unsafe { CreateFileW(path.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, 0) };
            if h == INVALID_HANDLE_VALUE {
                return Err(format!("{l}: no se puede abrir la unidad: {}", std::io::Error::last_os_error()));
            }
            Ok(Drive { h })
        }

        fn ioctl(&self, code: u32, input: &[u8], out: &mut [u8]) -> Result<usize, std::io::Error> {
            let mut ret = 0u32;
            // SAFETY: búferes válidos con sus longitudes; llamada síncrona (sin OVERLAPPED).
            let ok = unsafe {
                DeviceIoControl(
                    self.h,
                    code,
                    if input.is_empty() { std::ptr::null() } else { input.as_ptr() as *const c_void },
                    input.len() as u32,
                    out.as_mut_ptr() as *mut c_void,
                    out.len() as u32,
                    &mut ret,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 { Err(std::io::Error::last_os_error()) } else { Ok(ret as usize) }
        }

        pub fn read_toc(&self) -> Result<Toc, String> {
            let mut buf = vec![0u8; TOC_BYTES];
            let n = self.ioctl(IOCTL_CDROM_READ_TOC, &[], &mut buf).map_err(|e| format!("lectura de la TOC (¿sin disco?): {e}"))?;
            super::parse_win_toc(&buf[..n])
        }

        /// Lee `sectors` sectores CDDA desde `lba` en `buf` (≥ sectors × 2352 B).
        /// `buf` alineado a 16 B (requisito de METHOD_OUT_DIRECT según la unidad; el
        /// asignador de Windows da 16 y 2352 es múltiplo de 16).
        pub fn read_audio(&self, lba: u32, sectors: u32, buf: &mut [u8]) -> Result<(), String> {
            let len = sectors as usize * SECTOR_BYTES;
            let info = RawReadInfo { disk_offset: lba as i64 * 2048, sector_count: sectors, track_mode: CDDA };
            // SAFETY: RawReadInfo es repr(C) sin relleno (16 B comprobados arriba).
            let input = unsafe { std::slice::from_raw_parts(&info as *const RawReadInfo as *const u8, size_of::<RawReadInfo>()) };
            let got = self.ioctl(IOCTL_CDROM_RAW_READ, input, &mut buf[..len]).map_err(|e| format!("sector {lba}+{sectors}: {e}"))?;
            if got < len {
                return Err(format!("sector {lba}+{sectors}: lectura corta ({got} de {len} B)"));
            }
            Ok(())
        }

        /// Descriptores CD-Text (paquetes de 18 B) o `None` si el disco no lleva.
        pub fn cd_text(&self) -> Option<Vec<u8>> {
            let input = [CDROM_READ_TOC_EX_FORMAT_CDTEXT, 0, 0, 0];
            // Hasta 8 bloques × 256 paquetes: 4 + 2048 × 18 B ≈ 36 KB.
            let mut buf = vec![0u8; 4 + 2048 * 18];
            let n = self.ioctl(IOCTL_CDROM_READ_TOC_EX, &input, &mut buf).ok()?;
            if n < 4 {
                return None;
            }
            // Longitud BE = bytes que siguen al propio campo (incluye 2 reservados).
            let len = (u16::from_be_bytes([buf[0], buf[1]]) as usize).saturating_sub(2).min(n - 4);
            (len >= 18).then(|| buf[4..4 + len].to_vec())
        }
    }

    /// Letras de las unidades ópticas («D», «E»…).
    pub fn list_drives() -> Vec<String> {
        // SAFETY: sin argumentos.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| (b'A' + i) as char)
            .filter(|l| {
                let root = wide(&format!(r"{l}:\"));
                // SAFETY: ruta terminada en NUL.
                unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_CDROM }
            })
            .map(|l| l.to_string())
            .collect()
    }
}

// ------------------------------------------------------------------ Linux

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{File, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    use crate::toc::{SECTOR_BYTES, Toc, TocTrack};

    // linux/cdrom.h
    const CDROMREADTOCHDR: u64 = 0x5305;
    const CDROMREADTOCENTRY: u64 = 0x5306;
    const CDROMREADAUDIO: u64 = 0x530E;
    const CDROM_LBA: u8 = 0x01;
    const CDROM_LEADOUT: u8 = 0xAA;
    const CDROM_DATA_TRACK: u8 = 0x04;

    #[repr(C)]
    #[derive(Default)]
    struct TocHdr {
        trk0: u8,
        trk1: u8,
    }

    /// struct cdrom_tocentry: `cdte_adr:4` (nibble bajo, GCC little-endian) y `cdte_ctrl:4`;
    /// la unión cdrom_addr (msf de 3 B | int lba) ocupa 4 B alineados a 4.
    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)] // campos escritos/leídos por el kernel
    struct TocEntry {
        track: u8,
        adr_ctrl: u8,
        format: u8,
        addr: i32,
        datamode: u8,
    }
    const _: () = assert!(size_of::<TocEntry>() == 12);

    /// struct cdrom_read_audio.
    #[repr(C)]
    #[allow(dead_code)] // campos leídos por el kernel
    struct ReadAudio {
        addr: i32,
        addr_format: u8,
        nframes: i32,
        buf: *mut u8,
    }

    pub struct Drive {
        f: File,
    }

    fn dev_path(unit: &str) -> Result<String, String> {
        let u = unit.trim();
        if u.starts_with("/dev/") {
            return Ok(u.to_string());
        }
        if u.is_empty() || !u.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!("unidad «{unit}» no válida (use sr0)"));
        }
        Ok(format!("/dev/{u}"))
    }

    impl Drive {
        pub fn open(unit: &str) -> Result<Drive, String> {
            let p = dev_path(unit)?;
            let f = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&p).map_err(|e| format!("{p}: {e}"))?;
            Ok(Drive { f })
        }

        fn ioctl<T>(&self, req: u64, arg: &mut T) -> Result<(), std::io::Error> {
            // SAFETY: `arg` es la estructura repr(C) que espera `req` (linux/cdrom.h).
            let r = unsafe { libc::ioctl(self.f.as_raw_fd(), req as _, arg as *mut T) };
            if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
        }

        pub fn read_toc(&self) -> Result<Toc, String> {
            let mut h = TocHdr::default();
            self.ioctl(CDROMREADTOCHDR, &mut h).map_err(|e| format!("lectura de la TOC (¿sin disco?): {e}"))?;
            if h.trk0 == 0 || h.trk1 < h.trk0 || h.trk1 > 99 {
                return Err(format!("TOC no válida (pistas {}..{})", h.trk0, h.trk1));
            }
            let mut toc = Toc::default();
            for n in (h.trk0..=h.trk1).chain(Some(CDROM_LEADOUT)) {
                let mut e = TocEntry { track: n, format: CDROM_LBA, ..Default::default() };
                self.ioctl(CDROMREADTOCENTRY, &mut e).map_err(|err| format!("entrada {n} de la TOC: {err}"))?;
                let lba = e.addr.max(0) as u32;
                if n == CDROM_LEADOUT {
                    toc.leadout = lba;
                } else {
                    toc.tracks.push(TocTrack { number: n, lba, audio: (e.adr_ctrl >> 4) & CDROM_DATA_TRACK == 0 });
                }
            }
            if toc.tracks.is_empty() || toc.leadout <= toc.tracks[0].lba {
                return Err("TOC sin pistas".into());
            }
            Ok(toc)
        }

        /// Lee `sectors` (≤ 75, límite del kernel) sectores CDDA desde `lba`.
        pub fn read_audio(&self, lba: u32, sectors: u32, buf: &mut [u8]) -> Result<(), String> {
            let len = sectors as usize * SECTOR_BYTES;
            assert!(buf.len() >= len && sectors <= 75);
            let mut ra = ReadAudio { addr: lba as i32, addr_format: CDROM_LBA, nframes: sectors as i32, buf: buf.as_mut_ptr() };
            self.ioctl(CDROMREADAUDIO, &mut ra).map_err(|e| format!("sector {lba}+{sectors}: {e}"))
        }

        /// Sin CD-Text en Linux por ahora (pendiente: SG_IO + READ TOC formato 5).
        pub fn cd_text(&self) -> Option<Vec<u8>> {
            None
        }
    }

    /// `sr0`, `sr1`… presentes en /dev.
    pub fn list_drives() -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir("/dev")
            .map(|d| {
                d.filter_map(|e| e.ok()?.file_name().into_string().ok())
                    .filter(|n| n.len() > 2 && n.starts_with("sr") && n[2..].chars().all(|c| c.is_ascii_digit()))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }
}
