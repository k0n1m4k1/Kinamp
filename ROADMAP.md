# Kinamp — hoja de ruta

## Hecho el 14-12-2026
- Letras sincronizadas sobre el AVS (`.lrc` junto al fichero → etiqueta → caché → LRCLIB),
  desfase ±0,5 s (`[` `]`). Sin probar contra LRCLIB real.
- Plugins desactivados: no se cargan ni ocupan memoria, y sus entradas desaparecen de los menús.
- Optimización de memoria y CPU (repintado parcial, ticks de 100 ms en reposo, caché de
  información acotada): lista de 500 temas 372 → 55 MB.
- Traducciones: español e inglés (`lang/en.toml`, `tools/i18n/extract.py`), idioma del sistema
  al primer arranque y selector en Preferencias.
- Intro del primer arranque (`assets/intro.mp3`; `KINAMP_NO_INTRO` lo evita).
- Skin propio gris plata con textura de aluminio, medallón con la bandera (abre «Acerca de»),
  hojas `gen`/`genex` propias (radio, etiquetas y editor paramétrico con su aspecto). Zoom
  automático 2×.
- Scrobbling en dos plugins independientes, desactivados por defecto (15-12-2026; antes
  `misc_scrobble`, con migración de ajustes, sesión y cola): `misc_lastfm` (clave de API del
  usuario + autorización web) y `misc_listenbrainz` (token), base común `scrobble_common`, cola
  sin conexión. Sin probar contra los servicios reales.
- Diez efectos AVS al estilo MilkDrop (propios, no ports de presets) y menú del AVS en
  columnas y en orden alfabético.
- DSP: realce de graves con low-shelf, excitador sin hueco en 4–8 kHz, ancho normalizado por
  energía, reverb con original a nivel completo hasta mezcla 0,5, limitador de seguridad
  (−0,3 dBFS) al final de la cadena. Diagnóstico y propuestas de un agente Fable.
- Repositorio preparado para GitHub (CI Windows/Linux/macOS, release, Pages, README, manual).

### Pendiente
- macOS: compila y pasa los tests en la CI de GitHub, pero **nada se ha ejecutado en un Mac
  con pantalla y sonido**. Comprobado en la CI (16-12-2026; `macos-latest` arm64 y
  `macos-15-intel`, GPU paravirtual de Apple, MoltenVK 1.4.2 de Homebrew): la visualización AVS
  sin ventana (`vis_avs-render --probe`, los 28 efectos de `effect_shots` y
  `tools/check_avs_shots.py`; los PNG quedan en el artefacto `avs-frames-*`). El render desactiva
  los «argument buffers» de MoltenVK (con ellos abortaba en la GPU paravirtual de Intel). En esas
  máquinas el arranque tarda décimas de segundo, pero algunas veces de 5 a 15 s (compilación de
  los shaders a Metal al crear los pipelines); el plugin espera 30 s. Posible mejora: crear solo
  el pipeline del efecto en uso. Escrito sin poder probarlo: la pantalla completa del AVS
  (superficie Metal con `raw-window-metal`, proceso «accesorio» sin icono en el Dock y pantalla
  completa simple), el CD de audio leyendo el volumen que monta el sistema (`in_cdaudio/src/cddafs.rs`,
  probado con un disco simulado en una carpeta), WMA con el FFmpeg del usuario (`in_wma/src/ff.rs`
  sobre `ff_common`, probado en Windows) y la búsqueda de FFmpeg en Homebrew. Falta: probar la pantalla
  completa del AVS y el CD en un Mac; decidir si el zip lleva MoltenVK (`KINAMP_MOLTENVK` en
  `tools/dist.py`, paso comentado en `release.yml`) o se pide instalarla con Homebrew; registro de
  tipos de fichero (necesita un paquete `.app` y atender el evento «abrir documento», que winit 0.30
  no expone); bandeja del sistema y puerto MIDI del sistema (CoreMIDI); banco GS del sistema
  (`gs_instruments.dls`) como alternativa al SoundFont; CD-Text.
- Probar `misc_lastfm`, `misc_listenbrainz`, LRCLIB y AudD contra los servicios reales.
- La CI salta dos tests de tiempo real (`sequencer_timing_seek_pause` de `in_mid` y
  `heard_tracks_wall_clock_and_pause` de `kinamp-engine`): fallan en las máquinas virtuales de
  GitHub. Se ejecutan en local; en macOS, comprobarlos en un Mac real. En los dos macOS salta
  además `slow_recorder_never_starves_output` y `disk_error_stops_recording_not_playback`
  (`kinamp-engine`): miden huecos con el reloj de pared sobre una salida simulada, sin tocar
  Core Audio, y allí pasan unas veces y otras no.
- CI, Windows: los tests de `in_mid` terminaron dos veces con `STATUS_ACCESS_VIOLATION`
  (16-12-2026) con el mismo binario que otras veces pasa, cada vez durante un test distinto de
  los que abren el sintetizador del sistema (`system_ports`, `engine_selection`). No se
  reproduce en local (25 pasadas). Por investigar.
- Firma de código (Authenticode): sin hacer; el manual explica el aviso de SmartScreen.
- macOS, empaquetado: `tools/dist.py` solo deja fuera del zip de macOS las salidas de otros
  sistemas (`out_wasapi`, `out_alsa`). CI y release compilan Apple Silicon (`macos-latest`) e
  Intel (`macos-15-intel`) como experimentales (`continue-on-error`). El código de macOS
  (`cfg(target_os = "macos")`) solo se compila en la CI: en local solo está instalado el target
  de Windows.
- GitHub: flujo `develop` → `main` → etiqueta `v*` (la pone el usuario). Antes del primer
  commit, renombrar la rama local `master`; en GitHub, `main` como rama por defecto (el entorno
  `github-pages` solo admite despliegues desde ella) y Pages con origen «GitHub Actions».
  Ningún workflow se ha ejecutado todavía.
- CI salta los 22 tests que leen `testdata/gen` (`SKIP_WITHOUT_TESTDATA` en `ci.yml`, lista
  sacada por análisis estático). Test nuevo que lea `testdata/`: añadirlo ahí.
- `NOTICE.md`: confirmar la licencia de los datos de Radio Browser y el titular actual de la
  marca SHOUTcast (sus webs no lo indican); origen y derechos de `assets/intro.mp3`.
- Consumo publicado en README y web: Kinamp medido con salida nula (`out_null`) y Soranix con
  audio real; repetir Kinamp con salida real para que la comparación sea del mismo método.
- Descartado: descarga de skins del Winamp Skin Museum.

## Biblioteca y RadioCast Library: hecho en la 1.1.0 (16-12-2026)

1. **Índice de la biblioteca local.** Carpetas elegidas en Preferencias → Biblioteca o con el «+» de
   RadioCast. Primera lectura en segundo plano, sin parar la música y con progreso; después, solo lo
   nuevo o modificado. No modifica los ficheros: índice y miniaturas en la carpeta de configuración.
   Disco o NAS desconectado: conserva sus temas, marcados «sin conexión». Sin Internet. Memoria: solo
   las miniaturas visibles; medirla con una biblioteca grande. Formato propio en Rust, sin SQLite.
   (`library.rs`, `ui/library.rs`)
2. **RadioCast Library.** Biblioteca (temas, álbumes, artistas, géneros, carpetas), Spotify y
   SoundCloud (listas y «me gusta»), radio por Internet (directorio, favoritas, «Ha sonado») y radio
   FM (SDR), cada una en su apartado. Filas compactas con miniatura o cuadrícula de portadas; ficha
   lateral, la misma que Info. La casilla «Mostrar RadioCast» pasa a «RadioCast / Librería».
   - **Etiquetar un álbum entero:** se elige la carpeta, se busca el disco como conjunto (número de
     pistas y duraciones) cruzando todos los servicios, una sola portada; guarda si todo casa, enseña
     lo que no, y se puede deshacer. (`album.rs`, `ui/album_tag.rs`)
3. **Sintonizador FM vintage:** dial con aguja, mando giratorio, buscar ◀◀ ▶▶, ajuste fino ±0,1, seis
   memorias, luces de estéreo y sintonizada, señal y texto RDS.
4. **Búsquedas:** en todo el catálogo de Spotify y «Buscar en todo».

Pendiente: medir la memoria con una biblioteca grande; probar el etiquetado con SoundCloud (sin cuenta).

Después, sin fecha: Navidrome/Subsonic, sonido espacial HRIR, efecto multibanda.

### Letras para fans del anime (pedido el 16-12-2026, tras la biblioteca)

Referencia del usuario: lo que **hace** Soranix con las letras (la función), no su aspecto. Mirar qué
ofrece antes de proponer nada. Para la ventana Info, por concretar con el usuario: sincronizar la letra a mano al ritmo de la canción,
cambiar el tipo de letra y los temas, japonés, coreano y mandarín, y extras frikis. Ya hay: LRC, caché en
`letras/`, desfase por canción y fuentes de reserva CJK (`lazyfont.rs`).

## Ideas anotadas (sin empezar)

### Identificar la canción que suena en una emisora (deseable, 06-12-2026)
Primero, gratis y ya hecho: el título ICY (`StreamTitle`) que mandan casi todas las emisoras
Icecast/SHOUTcast (aviso «Radio · ahora suena» y playlist). Para las que no lo mandan:

| Vía | Coste / licencia | Encaje |
|---|---|---|
| AcoustID + Chromaprint | gratis uso no comercial (clave de aplicación) | malo: identifica canciones completas, no fragmentos con locución encima |
| AudD (API) | 300 peticiones de prueba; luego ≈ 5 USD / 1000 | bueno: fragmentos de ~10 s; requiere clave del usuario y enviar audio a un tercero |
| ACRCloud | prueba limitada, después de pago | bueno; mismo esquema que AudD |
| SongRec / songrec-lib (Rust) | GPL-3.0; usa el API no documentado de Shazam | funciona bien, pero GPL-3 obligaría a aislarlo (proceso aparte) y va contra los términos de Shazam |

Propuesta: botón «¿Qué suena?» que guarde ~10 s del audio ya decodificado (habría que
añadir ese búfer al motor) y los mande a AudD con la clave del usuario, solo bajo demanda.
Decidido (06-12-2026): AudD, como plugin con la clave (api token) del usuario en su
configuración (el usuario se registra). Caso de uso: identificar el tema que ha llamado la
atención en ese momento y del que no hay información. **Hecho**: plugin misceláneo
`misc_audd` (Preferencias → Miscelánea; recibe el audio del tap del motor), «¿Qué suena?»
con Ctrl+Shift+I, historial `identificadas.txt` y copia al portapapeles. Pendiente: probarlo
contra la API real con la clave del usuario (¿acepta WAV 16 bit mono? la doc no lo detalla).

### Remasterizar skins clásicos a alta resolución (decidido 06-12-2026, sin empezar)
Híbrido: texturas (fondos, marcos) ampliadas fuera de línea con Real-ESRGAN y fuentes de
bitmap y botones con un escalado de pixel art (xBR/MMPX), a un skin HD (`skin.toml`,
`scale=N`). Real-ESRGAN es una herramienta externa: instalarla requiere autorización previa.

### Pedidos el 04-12-2026 (pendientes)
- Ventana «Radio» con soporte de skin: directorio Radio Browser (ya disponible vía
  `InputPlugin::search` de `in_http`), organizar, filtrar, categorizar, favoritos y
  descartar emisoras caídas (comprobación de conexión).
- Campo de texto propio para «Abrir URL» (ahora: URL desde el portapapeles, Ctrl+L).
- Editor de etiquetas desde la playlist: título, artista, artista del álbum/grupo, álbum,
  año, género, pista, portada (imagen).
- Plugin de metadatos de Spotify (Web API: búsqueda de pista → artista, álbum, año,
  portada). Requiere credenciales de aplicación (client id/secret) del usuario.

### Plugin de entrada Spotify (petición del usuario, 2026-12-04)
Objetivo: reproducir las listas propias de Spotify desde Kinamp, sin la app oficial.

| Vía | Qué da | Requisitos / riesgo |
|---|---|---|
| `librespot` (Rust, MIT) como plugin `in_spotify` | audio decodificado (Vorbis 320 kbit/s en Premium) que entraría al motor como un `Decoder` más → EQ, disk writer, VB-Cable | cuenta **Premium**; cliente no oficial: va contra los términos de Spotify (riesgo de bloqueo de cuenta, a decidir por el usuario); el API interno cambia y rompe versiones |
| Spotify Web API (oficial) | listas, búsqueda, control de reproducción (Spotify Connect) | no entrega audio: solo control remoto de otro reproductor; el EQ de Kinamp no actuaría |
| Web Playback SDK (oficial) | reproducción en navegador | solo JavaScript/navegador; no integrable en el motor nativo |

Notas: grabar a disco audio de Spotify (disk writer) también lo prohíben sus términos.

Estado de `librespot` consultado el 2026-12-04 (issues de GitHub, no comunicado oficial):
el README confirma que solo funciona con Premium. Desde mediados de 2026 Spotify rechaza la
clave de audio («error audio key 0 1») a cuentas nuevas y a subcuentas Family, en todas las
versiones incluida la 0.8.0 (seguimiento: librespot#1649). Último push a `dev`: 2026-10-21.
Antes de invertir: probar `librespot` 0.8 suelto con la cuenta del usuario. Si la clave de
audio llega, `in_spotify` = listas del usuario (Web API) en la playlist + audio vía
librespot como `Decoder` (pasa por el DSP de Kinamp). Si no llega, solo listas y metadatos.

### Hecho el 04-12-2026
- `dsp_koni` (7 módulos portados de KoniEqualizer) y página «Efectos (DSP)»: cadena ordenable
  tras el EQ, apagada por defecto, cambios en vivo. Visualizador y grabación ven la señal procesada.
- Grabación con metadatos completos y portada (FLAC: VORBIS_COMMENT + PICTURE; WAV: LIST/INFO +
  `id3 `). Lectura de artista del álbum, fecha, pista, disco, género y portada en
  `in_symphonia_common` e `in_spotify` (portada de Spotify ≤ 640 px; plazo 3 s al abrir).
- A decidir: excitador con sobremuestreo ×8 (aliasing −111,9 dBFS a 0 dBFS, 2,17 % de un
  núcleo) frente a ×4 (−90,0 dBFS, 1,19 %). Cambio de una constante (`STAGE0_I`).

### `in_sdr` hecho (05-12-2026) — pendiente de probar con el dongle
- Diseño contrastado con un agente Fable (informe del 05-12-2026): rtl-sdr-rs 0.4.3 tras un
  trait `IqSource`; 2,4 MS/s → 480 kS/s → 48 kHz; RDS propio; barrido en dos fases con caché.
- Parámetros de España (petición del usuario): rejilla de 100 kHz, desénfasis 50 µs, RDS
  europeo, filtro de canal de 200 kHz por defecto (medido: ±128 kHz se hunde a 5,7 dB de
  SINAD con una adyacente +10 dB a 200 kHz; ±100 kHz da 48,0 dB).
- Medido con IQ sintético de 8 bits: SINAD 62,4 dB y separación 57,5 dB (±100 kHz); 71,8 y
  78,6 dB (±128 kHz); desénfasis ±0,002 dB de 100 Hz a 15 kHz; RDS 180/180 bloques en
  estéreo y en mono; PS/RT/RT+ con acentos; 2 emisoras nombradas de una captura de 3 s en
  0,30 s; coste 24 ns por muestra IQ (5,8 % de un núcleo, perfil de tests).
- Sin verificar (requiere el NESDR SMArt): pérdidas USB a 2,4 MS/s con WinUSB, tiempos de
  resintonía, ganancia asistida y control de deriva con un dongle real.

### Plugin de entrada `in_sdr` (idea del usuario, 2026-12-04)
FM broadcast con un SDR, reutilizando la ventana de Radio: el plugin implementa
`has_directory`/`search` y devuelve como `DirEntry` las emisoras de un barrido de banda
(87,5–108 MHz, URL `fm://98.4`), con nombre RDS (PS) y título en vivo (RadioText → `live_title`,
igual que el ICY). Favoritos y categorías funcionan sin cambios; «Comprobar» = nivel de señal.
Cadena: IQ 2,4 MS/s → decimación a ~240 kS/s → discriminador de cuadratura → desénfasis
50 µs (Europa) → estéreo por piloto 19 kHz (PLL) → 48 kHz. Pendiente: qué SDR tiene el
usuario (RTL-SDR: librtlsdr, C, GPL-2.0; o SoapySDR, Boost-1.0) — licencia a decidir.
Hardware del usuario: NESDR SMArt (R820T2) y NESDR XTR (E4000). `rtl-sdr-rs` (Rust, MPL-2.0)
cubre R820T/R820T2; el E4000 solo está en librtlsdr (GPL-2.0+).

