//! «¿Qué suena?» (Ctrl+Shift+I, menú de opciones): pide a un plugin misceláneo activo que lo
//! sepa hacer (`misc_audd`, orden `identify`) que identifique lo que suena, recoge el resultado (`poll`)
//! en cada tick, lo muestra en un aviso y lo apunta en `<config>/identificadas.txt` (fecha
//! local, tema, álbum, enlace y qué sonaba: emisora o fichero).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kinamp_core::MiscPlugin;

use super::App;
use super::state::ToastEv;
use crate::config::config_dir;
use crate::i18n::tr;
use crate::trf;

/// Plazo máximo de una identificación (la petición tiene sus propios tiempos de espera).
const TIMEOUT: Duration = Duration::from_secs(90);

pub struct Pending {
    plugin: Arc<dyn MiscPlugin>,
    since: Instant,
    /// Lo que sonaba al pedirla (título de la playlist).
    source: String,
    /// Fichero o emisora, y su título en vivo: si cambian, el resultado ya es de otra canción.
    on: Option<(PathBuf, Option<String>)>,
}

/// Canción identificada: la ventana «Info» la muestra mientras siga sonando lo mismo.
pub struct Heard {
    path: PathBuf,
    live: Option<String>,
    at: Instant,
    /// «Artista - Título», como lo mandaría la emisora.
    song: String,
}

/// En una emisora que no dice qué suena, lo identificado deja de valer pasado este tiempo.
const HEARD: Duration = Duration::from_secs(5 * 60);

impl Heard {
    pub fn song(&self, path: &Path, live: Option<&str>) -> Option<String> {
        (self.path == path && self.live.as_deref() == live && self.at.elapsed() < HEARD).then(|| self.song.clone())
    }
}

/// Resultado de `poll` ya interpretado.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Found { artist: String, title: String, album: String, date: String, link: String },
    None,
    Error(String),
}

pub fn parse(line: &str) -> Option<Outcome> {
    let mut f = line.split('\t');
    match f.next()? {
        "found" => {
            let mut g = || f.next().unwrap_or("").to_string();
            Some(Outcome::Found { artist: g(), title: g(), album: g(), date: g(), link: g() })
        }
        "none" => Some(Outcome::None),
        "error" => Some(Outcome::Error(f.collect::<Vec<_>>().join(" "))),
        _ => None,
    }
}

impl App {
    pub(super) fn identify(&mut self) {
        if self.identify.is_some() {
            self.st.msg(tr("¿QUÉ SUENA?: YA SE ESTÁ IDENTIFICANDO"));
            return;
        }
        let mut last_err = None;
        let misc: Vec<_> = self.st.reg.misc.iter().filter(|p| self.st.reg.is_enabled(p.id())).cloned().collect();
        for p in misc {
            match p.command("identify", "") {
                Ok(_) => {
                    let source = {
                        let pl = self.st.pl.lock().unwrap();
                        pl.current.and_then(|i| pl.items.get(i)).map(|e| e.title.clone()).unwrap_or_default()
                    };
                    let on = self.heard_on();
                    self.identify = Some(Pending { plugin: p, since: Instant::now(), source, on });
                    self.st.msg(tr("¿QUÉ SUENA?: IDENTIFICANDO…"));
                    return;
                }
                Err(e) if e.0.starts_with("orden no soportada") => {}
                Err(e) => last_err = Some(e.0),
            }
        }
        let e = last_err.unwrap_or_else(|| "No hay ningún plugin de identificación activo (misc_audd: Preferencias → Miscelánea)".into());
        self.st.msg(tr("¿QUÉ SUENA?: NO SE PUDO PEDIR (VER AVISO)"));
        self.st.toast_ev.push(ToastEv::Notice(tr("¿Qué suena?"), tr("No se pudo identificar").into(), e, String::new()));
    }

    /// Recoge el resultado (cada tick mientras hay una en curso).
    pub(super) fn identify_tick(&mut self) {
        let Some(p) = &self.identify else { return };
        let line = p.plugin.command("poll", "").unwrap_or_default();
        let out = match parse(&line) {
            Some(o) => o,
            None if p.since.elapsed() > TIMEOUT => Outcome::Error(tr("AudD no respondió a tiempo").into()),
            None => return,
        };
        let p = self.identify.take().unwrap();
        match out {
            Outcome::Found { artist, title, album, date, link } => {
                let song = match (artist.is_empty(), title.is_empty()) {
                    (false, false) => format!("{artist} – {title}"),
                    (true, _) => title.clone(),
                    (_, true) => artist.clone(),
                };
                let year = date.get(..4).unwrap_or("");
                let line2 = match (album.is_empty(), year.is_empty()) {
                    (false, false) => format!("{album} ({year})"),
                    (false, true) => album.clone(),
                    _ => String::new(),
                };
                if !artist.is_empty() && !title.is_empty() && p.on == self.heard_on()
                    && let Some((path, live)) = p.on
                {
                    self.info_heard(&path, &title, &artist, &album, &date);
                    self.identified = Some(Heard { path, live, at: p.since, song: format!("{artist} - {title}") });
                }
                let saved = self.identify_log(&song, &line2, &link, &p.source);
                self.st.msg(trf!("¿QUÉ SUENA?: {}", song.to_uppercase()));
                let line3 = if saved { tr("Anotado en el historial (Preferencias → Miscelánea → Ver historial)").to_string() } else { link };
                self.st.toast_ev.push(ToastEv::Notice(tr("¿Qué suena?"), song, line2, line3));
            }
            Outcome::None => {
                self.st.msg(tr("¿QUÉ SUENA?: NO RECONOCIDA"));
                self.st.toast_ev.push(ToastEv::Notice(tr("¿Qué suena?"), tr("No reconocida").into(), tr("AudD no encontró el tema en el fragmento").into(), tr("Pruebe de nuevo sin locución encima").into()));
            }
            Outcome::Error(e) => {
                self.st.msg(tr("¿QUÉ SUENA?: ERROR (VER AVISO)"));
                crate::dlog!("WARN", "identificación: {e}");
                self.st.toast_ev.push(ToastEv::Notice(tr("¿Qué suena?"), tr("No se pudo identificar").into(), e, String::new()));
            }
        }
    }

    /// Lo que suena ahora: ruta y título en vivo.
    fn heard_on(&self) -> Option<(PathBuf, Option<String>)> {
        let p = self.st.status.path.clone()?;
        let t = self.st.live_title.as_ref().filter(|(lp, _)| *lp == p).map(|(_, t)| t.clone());
        Some((p, t))
    }

    pub(super) fn identifying(&self) -> bool {
        self.identify.is_some()
    }

    /// Añade una línea al historial; `false` si no se pudo escribir.
    fn identify_log(&self, song: &str, album: &str, link: &str, source: &str) -> bool {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M");
        let path = config_dir().join("identificadas.txt");
        // Fichero nuevo: cabecera (columnas separadas por tabuladores; se abre bien en una hoja de cálculo).
        let head = if path.is_file() { "" } else { "fecha\ttema\tálbum\tenlace\tsonaba\n" };
        let line = format!("{head}{now}\t{song}\t{album}\t{link}\t{source}\n");
        std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.write_all(line.as_bytes())).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heard_lasts_while_the_same_plays() {
        let h = Heard { path: "http://r".into(), live: Some("Radio".into()), at: Instant::now(), song: "A - B".into() };
        assert_eq!(h.song(Path::new("http://r"), Some("Radio")).as_deref(), Some("A - B"));
        assert_eq!(h.song(Path::new("http://r"), Some("C - D")), None);
        assert_eq!(h.song(Path::new("http://otra"), Some("Radio")), None);
    }

    #[test]
    fn parse_lines() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("none"), Some(Outcome::None));
        assert_eq!(parse("error\tAudD #900: clave"), Some(Outcome::Error("AudD #900: clave".into())));
        assert_eq!(
            parse("found\tA\tT\tAl\t2014-09-18\thttps://lis.tn/x\t02:32"),
            Some(Outcome::Found { artist: "A".into(), title: "T".into(), album: "Al".into(), date: "2014-09-18".into(), link: "https://lis.tn/x".into() })
        );
    }
}
