//! `misc_listenbrainz`: registra lo que se escucha («scrobbling») en ListenBrainz.
//!
//! Desactivado por defecto. Solo necesita el token del usuario (listenbrainz.org/settings),
//! que se guarda en `config.toml` y solo se envía a api.listenbrainz.org. Sin token no pide los
//! temas al host, no crea hilos ni hace peticiones. Seguimiento, umbrales y cola de pendientes
//! (`<config>/listenbrainz/pendientes.tsv`): `scrobble_common`.

use std::path::Path;
use std::sync::{Arc, Mutex};

use kinamp_core::{MiscPlugin, Result, SettingDef, SettingKind, err};
use scrobble_common::{Scrobbler, Sent, Service, Track, https};

const HOST: &str = "api.listenbrainz.org";

#[derive(Default)]
struct ListenBrainz {
    token: Mutex<String>,
}

impl ListenBrainz {
    fn send(&self, kind: &str, t: &Track, ts: Option<u64>) -> Sent {
        let token = self.token.lock().unwrap().clone();
        let mut meta = serde_json::json!({
            "artist_name": t.artist,
            "track_name": t.title,
            "additional_info": {
                "media_player": "Kinamp",
                "submission_client": "Kinamp",
                "submission_client_version": env!("CARGO_PKG_VERSION"),
            }
        });
        if !t.album.is_empty() {
            meta["release_name"] = t.album.clone().into();
        }
        if let Some(d) = t.dur {
            meta["additional_info"]["duration_ms"] = ((d * 1000.0) as u64).into();
        }
        let mut listen = serde_json::json!({ "track_metadata": meta });
        if let Some(ts) = ts {
            listen["listened_at"] = ts.into();
        }
        let body = serde_json::json!({ "listen_type": kind, "payload": [listen] }).to_string();
        let head = format!("Authorization: Token {token}\r\nContent-Type: application/json\r\n");
        match https(HOST, "/1/submit-listens", &head, body.as_bytes()) {
            Err(_) => Sent::Retry,
            Ok((200, _)) => Sent::Ok,
            Ok((429 | 500..=599, _)) => Sent::Retry,
            Ok(_) => Sent::Rejected,
        }
    }
}

impl Service for ListenBrainz {
    const TAG: &'static str = "listenbrainz";
    fn ready(&self) -> bool {
        !self.token.lock().unwrap().is_empty()
    }
    fn now_playing(&self, t: &Track) {
        let _ = self.send("playing_now", t, None);
    }
    fn submit(&self, t: &Track, ts: u64) -> Sent {
        self.send("single", t, Some(ts))
    }
}

pub struct Plugin {
    sc: Scrobbler<ListenBrainz>,
}

pub fn plugin() -> Arc<dyn MiscPlugin> {
    Arc::new(Plugin::new())
}

kinamp_core::export_plugins!(misc: plugin());

impl Plugin {
    fn new() -> Plugin {
        Plugin { sc: Scrobbler::new(ListenBrainz::default()) }
    }
}

impl MiscPlugin for Plugin {
    fn id(&self) -> &'static str {
        "misc_listenbrainz"
    }
    fn name(&self) -> &'static str {
        "Scrobbling: ListenBrainz"
    }
    fn description(&self) -> &'static str {
        "Registra en ListenBrainz los temas que escucha (scrobbling): un tema cuenta cuando se ha oído la mitad o 4 minutos. Solo envía artista, título, álbum, duración y hora. Necesita el token de su cuenta. Sin conexión, guarda los pendientes y los reenvía después."
    }
    fn settings(&self) -> Vec<SettingDef> {
        let status = if self.sc.service().ready() { "ListenBrainz: conectado" } else { "ListenBrainz: sin token" };
        let mut v = vec![
            SettingDef { key: "lb_status", label: "ListenBrainz", help: "", kind: SettingKind::Info, default: status.into() },
            SettingDef {
                key: "lb_token",
                label: "Token de ListenBrainz",
                help: "Token de usuario de listenbrainz.org/settings (se pega con Ctrl+V). Solo se envía a api.listenbrainz.org.",
                kind: SettingKind::Secret,
                default: String::new(),
            },
        ];
        v.extend(self.sc.settings());
        v
    }
    fn configure(&self, key: &str, value: &str) {
        if self.sc.configure(key, value) {
            return;
        }
        match key {
            "kinamp.config_dir" => {
                self.sc.set_config_dir(Path::new(value), &[]);
            }
            "lb_token" => *self.sc.service().token.lock().unwrap() = value.trim().to_string(),
            _ => {}
        }
    }
    fn wants_tracks(&self) -> bool {
        self.sc.service().ready()
    }
    fn command(&self, cmd: &str, arg: &str) -> Result<String> {
        match cmd {
            "track" => self.sc.on_track(arg),
            "state" => self.sc.on_state(arg),
            _ => return Err(err!("orden no soportada: {cmd}")),
        }
        Ok(String::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_token() {
        let p = Plugin::new();
        assert!(!p.wants_tracks());
        p.configure("lb_token", " x ");
        assert!(p.wants_tracks());
        p.configure("lb_token", "");
        assert!(!p.wants_tracks());
    }
}
