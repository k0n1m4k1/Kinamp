//! Plugins de visualización (`vis_*`), como los de Winamp (AVS, MilkDrop).
//!
//! Modelo: el host crea una [`VisSession`] con [`VisPlugin::start`] al mostrar la ventana
//! acoplada y la suelta al ocultarla (soltarla termina todo lo que el plugin haya lanzado).
//! Por cada fotograma de la UI el host:
//! 1. entrega el audio que suena con [`VisSession::push_audio`] (onda y espectro sacados del
//!    mismo tap que el analizador de la ventana principal, NO del hilo de audio);
//! 2. consulta [`VisSession::status`] y copia el último fotograma con [`VisSession::frame`]
//!    para dibujarlo en su ventana (CPU).
//!
//! Contrato de tiempo: ninguna llamada bloquea al host. Un plugin cuyo render puede fallar o
//! colgarse (GPU, drivers) debe hacerlo en otro proceso y comunicarse sin esperas (p. ej.
//! memoria compartida); si ese proceso muere o deja de responder, la sesión lo informa con
//! [`VisStatus::Stopped`] y el host ofrece reiniciar con [`VisSession::restart`].
//!
//! Previsto para fases posteriores (sin implementar en la fase 0): presets
//! ([`VisPlugin::preset_extensions`], [`VisSession::load_preset`]) y órdenes del editor
//! ([`VisSession::command`]).

use std::path::{Path, PathBuf};

use crate::{Result, SettingDef, err};

/// Lo que el host pasa al arrancar una sesión.
#[derive(Debug, Clone, Default)]
pub struct VisRequest {
    /// Carpeta de plugins del host (donde están la biblioteca y sus ejecutables auxiliares).
    pub plugin_dir: Option<PathBuf>,
    /// Carpeta de configuración del host (presets, caché).
    pub config_dir: Option<PathBuf>,
    /// Área de dibujo de la ventana acoplada, en px físicos.
    pub width: u32,
    pub height: u32,
    /// Esquina superior izquierda de la ventana acoplada en la pantalla (px físicos): el
    /// plugin elige con ella el monitor de pantalla completa «donde está la ventana».
    pub screen_pos: (i32, i32),
}

/// Bloque de audio de un fotograma de la UI.
#[derive(Debug, Clone, Copy)]
pub struct VisAudio<'a> {
    /// Frecuencia de la señal de la que salen `wave` y `spectrum` (Hz).
    pub rate: u32,
    /// `false` en pausa, parado o convirtiendo a disco (`wave` y `spectrum` vienen vacíos).
    pub playing: bool,
    /// Últimas muestras mono que se oyen, [-1, 1] nominal (576 como el AVS de Winamp).
    pub wave: &'a [f32],
    /// Espectro en dBFS por banda, bandas logarítmicas de 20 Hz a fs/2.
    pub spectrum: &'a [f32],
}

/// Estado de una sesión.
#[derive(Debug, Clone, PartialEq)]
pub enum VisStatus {
    /// Arrancando (aún sin fotogramas).
    Starting,
    /// Dando fotogramas a la ventana acoplada.
    Running,
    /// El render está en pantalla completa (la ventana acoplada no recibe fotogramas).
    Fullscreen,
    /// El render no puede funcionar en este equipo (sin Vulkan, sin GPU…): mensaje para el
    /// usuario. Reintentar no sirve hasta cambiar algo del sistema.
    Unavailable(String),
    /// El render murió o dejó de responder: motivo. [`VisSession::restart`] lo relanza.
    Stopped(String),
}

/// Fotograma copiado por [`VisSession::frame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisFrame {
    pub width: u32,
    pub height: u32,
    /// Número de fotograma del render (creciente).
    pub number: u64,
}

/// Sesión viva de un plugin de visualización. Soltarla (`Drop`) la detiene.
pub trait VisSession: Send {
    /// Entrega el audio del fotograma actual. No bloquea.
    fn push_audio(&mut self, audio: &VisAudio);
    /// Si hay un fotograma más nuevo que `since`, lo copia en `out` (píxeles 0xAARRGGBB,
    /// filas de `width` sin relleno) y devuelve sus datos. No bloquea.
    fn frame(&mut self, since: u64, out: &mut Vec<u32>) -> Option<VisFrame>;
    /// Nuevo tamaño del área de dibujo (px físicos) y posición en pantalla de la ventana.
    fn resize(&mut self, width: u32, height: u32, screen_pos: (i32, i32));
    /// Alterna la pantalla completa (la hace el propio render, en su ventana).
    fn toggle_fullscreen(&mut self);
    /// Estado actual (comprueba si el render sigue vivo). Barato: se llama en cada fotograma.
    fn status(&mut self) -> VisStatus;
    /// Relanza el render tras [`VisStatus::Stopped`] o [`VisStatus::Unavailable`].
    fn restart(&mut self) -> Result<()>;
    /// Carga un preset (fase 1: `.avs`). Por defecto: no soportado.
    fn load_preset(&mut self, path: &Path) -> Result<()> {
        Err(err!("{}: los presets aún no están soportados", path.display()))
    }
    /// Orden genérica para el editor (fases posteriores). Por defecto: no soportada.
    fn command(&mut self, cmd: &str, arg: &str) -> Result<String> {
        let _ = arg;
        Err(err!("orden no soportada: {cmd}"))
    }
}

/// Plugin de visualización (`vis_*`).
pub trait VisPlugin: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str {
        ""
    }
    /// Ajustes (diálogo del plugin); se reciben con [`configure`](Self::configure) también
    /// con una sesión en marcha (el plugin los aplica en vivo si puede).
    fn settings(&self) -> Vec<SettingDef> {
        Vec::new()
    }
    fn configure(&self, key: &str, value: &str) {
        let _ = (key, value);
    }
    /// Extensiones de preset que abre (fase 1: `["avs"]`).
    fn preset_extensions(&self) -> &'static [&'static str] {
        &[]
    }
    /// Arranca una sesión (lanza el render). No debe bloquear más que lo que cueste lanzar un
    /// proceso; los fallos posteriores llegan por [`VisSession::status`].
    fn start(&self, req: &VisRequest) -> Result<Box<dyn VisSession>>;
}
