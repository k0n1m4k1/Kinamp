# Kinamp: notas técnicas

Arquitectura, cifras medidas y limitaciones. Para usar el programa, vea el
[manual](manual.es.md) ([English](manual.md)); para compilarlo, el [README](../README.es.md).

## Arquitectura

```
crates/
  kinamp-core     contratos: InputPlugin/Decoder, OutputPlugin/OutputSink, PluginRegistry
  kinamp-dsp      EQ FIR (fase lineal/mínima), convolución UPOLS, remuestreo, dither TPDF, analizador
  kinamp-engine   hilo de reproducción: decoder → canales → remuestreo → EQ → cadena DSP → sink
                  (+ grabación y visualizador, ambos tras todo el proceso)
  kinamp-skin     skins: clásicos `.wsz` y carpeta (skin.toml + PNG); integrado nativo en kinamp-app
  kinamp-app      GUI (winit + softbuffer, binario `kinamp`) y CLI (`kinamp-cli`)
  plugins/        uno por crate, cada uno una biblioteca dinámica (cdylib)
    in_mp3 in_flac in_ogg in_wav   Symphonia (Rust puro, MPL-2.0), base común en in_symphonia_common;
                                    Ogg Opus con opus-decoder (Rust puro, MIT/Apache-2.0;
                                    parcheado en third_party/opus-decoder: FFT, ×413 tiempo real)
    in_m4a                          AAC/ALAC en MP4 (Symphonia)
    in_wma                          WMA vía Media Foundation (solo Windows)
    in_mid                          SMF 0/1: SoundFont (rustysynth, MIT), GS Wavetable (gm.dls →
                                    SF2, Windows) o puerto MIDI del sistema (winmm / ALSA seq)
    in_mod                          MOD/XM/S3M/IT (xmrs + xmrsplayer, MIT)
    in_http                         http(s)://, icy://: ficheros remotos (seek por Range), radio
                                    Icecast/SHOUTcast con título ICY, playlists .pls/.m3u;
                                    HLS (.m3u8: TS AAC/MP3, audio empaquetado, fMP4, AES-128,
                                    directo y VOD con seek); TLS rustls + graviola (X25519MLKEM768,
                                    sin C); directorio de emisoras (catálogo JSON)
    in_net (in_mms, in_rtsp)        mms://, rtsp://: Media Foundation (Windows) o FFmpeg (Linux)
    in_spotify                      Spotify Premium con librespot 0.8 (MIT): spotify:track/
                                    playlist/album y enlaces open.spotify.com; FLAC o Vorbis 320
    in_soundcloud                   SoundCloud: fichas, búsqueda y listas del usuario con su API (OAuth
                                    2.1 + PKCE, clave del usuario); sin clave, oEmbed. No reproduce
    in_sdr                          radio FM con RTL-SDR (R820T/R820T2/R828D; rtl-sdr-rs, MPL-2.0):
                                    fm://98.4, estéreo, RDS (PS, RadioText, RT+, PTY), barrido
    mf_common                       lector Media Foundation compartido (in_wma, in_net)
    out_cpal                        dispositivo: CoreAudio (macOS), ALSA/PipeWire (Linux;
                                    sigue la frecuencia de la pista si PipeWire la permite)
    out_wasapi                      WASAPI compartido, de baja latencia o exclusivo (solo Windows)
    out_alsa                        ALSA `hw:` directo, sin remuestreo (solo Linux)
    out_disk                        WAV 16/24/32f, FLAC 16/24 (flacenc, Apache-2.0); etiquetas y
                                    portada de la pista (FLAC: VORBIS_COMMENT + PICTURE; WAV:
                                    LIST/INFO + chunk `id3 ` v2.4 con APIC)
    dsp_koni                        efectos de sonido: crossfeed, ancho estéreo, nivelador
                                    (Preferencias → Volumen, modo continuo; va antes del EQ),
                                    compresor, realce de graves, excitador (×8), reverb (placa de
                                    Dattorro de KoniSynth y red FDN de 8 líneas para las salas) y
                                    casete/vinilo/cinta (también de KoniSynth)
    out_null                        descarte a ritmo de tiempo real (pruebas)
    in_cdaudio                      CD de audio (CDDA) con títulos de gnudb/CD-Text (Windows y Linux)
    vis_avs                         visualización AVS: 28 efectos en GPU (Vulkan) en el proceso
                                    aparte vis_avs-render (crates vis_avs_proto y vis_avs_render)
    misc_audd                       «¿Qué suena?»: identifica el tema con AudD
    misc_lastfm, misc_listenbrainz  scrobbling a Last.fm y a ListenBrainz (un plugin por servicio,
                                    desactivados por defecto); base común en scrobble_common
                                    (seguimiento, umbrales, cola sin conexión, HTTPS)
    ext_tone                        ejemplo de plugin de terceros (.tone → seno)
skins/            skins incluidos (se copian junto al ejecutable)
```

Cada plugin es un crate `cdylib` independiente que solo depende de `kinamp-core` y exporta
sus plugins con `kinamp_core::export_plugins!`. El ejecutable no lleva ninguno: todos se
cargan en tiempo de ejecución (sin ninguna salida, reproducir informa «salida no registrada»)
desde, por orden:

1. `KINAMP_PLUGIN_DIR`, si está definida;
2. `<exe>/plugins/` (distribución);
3. si no existe y el exe está en `target/<perfil>/` de cargo, ese mismo directorio (solo
   ficheros `in_*`, `out_*`, `ext_*`, `dsp_*`).

ABI de Rust: exe y plugins deben salir del mismo `rustc` y la misma versión de
`kinamp-core` (si no, el plugin se rechaza con aviso). Un plugin desactivado en Preferencias
no se carga. Los metadatos se guardan en `plugins.toml` (carpeta de configuración).

## Cadena de audio y calidad (cifras medidas con los tests)

| Etapa | Implementación | Medida |
|---|---|---|
| Ruta sin EQ, misma fs | sin procesado; dither solo en salidas de 16 bits, si hay alteración o el fichero tiene más bits (configurable) | WAV 16 bit → disco: **bit-exacto** (529 200 muestras) |
| EQ | prototipos analógicos de 2.º orden (sin bilineal) → FIR por muestreo en frecuencia, f64 | error vs analógico, 10 bandas, 20 Hz–20 kHz: lineal L=65535 **0,012 dB**; mínima **0,0001 dB** |
| EQ, caso extremo | pico 30 Hz +12 dB Q4 a 44,1 kHz, L=32767 | lineal 0,94 dB (→ usar 131071 taps o fase mínima: 0,005 dB) |
| Convolución | overlap-save particionado (B=2048), latencia compensada | vs convolución directa: 2,3e-14; ×105 tiempo real con 131071 taps estéreo |
| Cambio de curva | crossfade coseno de un bloque (42,7 ms a 48 kHz) | sin discontinuidad (Δ máx 0,0059 en seno de 100 Hz) |
| Remuestreo | rubato FFT síncrono, solo si el dispositivo no acepta la fs | 44,1→48 kHz: corte 22 013 Hz, residuo −224 dB |
| Cuantización | TPDF ±1 LSB, solo si la señal fue alterada | media sin sesgo (test) |

En Windows la salida se abre siempre a la frecuencia de mezcla del dispositivo: si no, cpal
activa `AUTOCONVERTPCM` y el remuestreo lo haría Windows con calidad por defecto.

## Tamaño de los plugins

`cargo build` de todo el workspace unifica las features de `symphonia`, así que cada plugin
symphonia lleva todos los códecs (Windows, medido: 4 × 2,62 MB + 2,63 MB). Compilados uno a uno
con `-p` ocupan 5,9 MB en total; para distribuir:
```
for p in in_mp3 in_flac in_ogg in_wav in_m4a; do cargo build --release -p $p; done
```
Para la distribución, los plugins van en `plugins/` junto al ejecutable. En Windows no se
copian `out_alsa` ni `out_cpal`; en Linux, ni `in_wma` ni `out_wasapi` (son plugins vacíos en el otro SO).
Copie `skins/` junto al ejecutable para tener los skins incluidos.

## Detalle de funciones

El [manual](manual.es.md) es la referencia de uso; aquí queda el detalle técnico de cada función.

- GUI: `kinamp [ficheros|carpetas|.m3u8…]`. Arrastrar y soltar en la ventana.
  Instancia única por carpeta de configuración: «Abrir con» sobre 1 fichero lo reproduce;
  sobre varios (lote de peticiones a menos de 350 ms) los añade al final de la lista y, si
  no sonaba nada, empieza por el primero.
  Teclas: Z anterior, X play, C/espacio pausa, V stop, B siguiente, L abrir, S aleatorio,
  R repetir, ←/→ ±5 s, ↑/↓ volumen, Supr quitar, Ctrl+A todo, Intro reproducir selección.
- EQ: arrastre los puntos de la curva (frecuencia/ganancia), rueda sobre un punto = Q,
  clic en la etiqueta de una banda = tipo (Peak, shelves, LP/HP, notch, band pass), frecuencia, Q.
  AUTO = preamp −pico de la curva. LIN/MIN = fase. Menú de taps. Presets integrados y de usuario.
- Salida y dispositivo: botón ☰ → Opciones. Los cables virtuales (VB-Audio Cable: «CABLE Input»)
  aparecen como un dispositivo más.
- Grabar mientras se escucha: menú Opciones → «Grabar mientras suena» o Ctrl+R (apagado al
  arrancar; el visualizador muestra ● REC mientras graba; escribe en un hilo aparte, sin frenar el
  audio). Convertir a disco sin sonar: salida activa «Guardar en fichero» (el visualizador muestra
  «A DISCO» y el %; sin ritmo de tiempo real, un fichero por pista). Formato y carpeta en Opciones. Cada pista va
  a su propio fichero «Artista - Título»; la radio en directo, un fichero por emisión. Si ya
  existe un fichero con ese nombre, se añade la fecha y hora local («Artista - Título
  2026-12-06 14.05.33.flac»; si aun así coincide, « (2)»…). Se copian
  título, artista, álbum, artista del álbum, fecha, nº de pista y disco, género y portada.
- Efectos: Opciones → Efectos (DSP). Módulos de los plugins `dsp_*` en una cadena ordenable
  (Subir/Bajar) tras el EQ; todos apagados por defecto (salida bit a bit idéntica). Los cambios
  se oyen al momento, con fundido de 20 ms al activar o desactivar. El
  limitador final (Preferencias → Volumen) y su techo son configurables.
- Radio FM (RTL-SDR, plugin `in_sdr`): RadioCast (Alt+R) → «Radio FM (SDR)».
  «Barrer banda» recorre 87,5–108 MHz (≈ 2 s; 12 ventanas de 1,8 MHz) y lista las emisoras
  con su relación señal/ruido; los nombres RDS (PS) llegan en segundo plano (3 s por ventana
  con emisoras) y se guardan en `<config>/sdr/emisoras.tsv`. Sintonizar: escriba la
  frecuencia (98.4 o 98,4) e Intro o «Sintonizar»; «« −0,1» / «+0,1 »» pasan al canal vecino
  (rejilla de 100 kHz). Título en vivo: RT+ («Artista - Título») o el RadioText; PTY →
  género. Ajustes (Preferencias → Plugins de entrada → Radio FM): dispositivo (lista de los
  conectados), ganancia (asistida: pico del ADC a −8 dBFS), ppm, 2,4/1,92 MS/s, desénfasis
  50/75 µs, estéreo, ancho de filtro (200 kHz por defecto: con una emisora +10 dB a 200 kHz
  da 48 dB de SINAD frente a 5,7 dB con 256 kHz, medido con IQ sintético) y margen (−3 dBFS
  al 100 % de modulación). Windows: controlador WinUSB con Zadig («Interface 0»). Linux:
  `sudo cp rtl-sdr.rules /etc/udev/rules.d/` y `blacklist dvb_usb_rtl28xxu` en
  `/etc/modprobe.d/` (ver LEEME). El NESDR XTR (E4000) no está soportado.
- MIDI: tres motores (Opciones → plugin MIDI): SoundFont `.sf2` (Opciones, o
  `KINAMP_SOUNDFONT`, o `%APPDATA%\Kinamp\soundfonts`, `~/.config/kinamp/soundfonts`,
  `/usr/share/sounds/sf2/`; en Ubuntu `sudo apt install fluid-soundfont-gm`), GS Wavetable de
  Windows (`gm.dls`) o un puerto MIDI del sistema (el audio no pasa por el EQ ni se graba).
- URLs: `kinamp https://…/tema.flac`, «Abrir con», o copie la URL y pulse Ctrl+L (reproduce)
  o ADD → URL en la playlist (añade). Esquemas: http, https, icy, mms/mmsh/mmst,
  rtsp/rtsps/rtspt/rtspu. En Linux, mms/rtsp necesitan `sudo apt install ffmpeg` (o
  `KINAMP_FFMPEG=/ruta/ffmpeg`); el portapapeles, `wl-clipboard` o `xclip`.
- Doble clic en la barra de título: plegar/desplegar (principal, EQ y playlist).
- RadioCast (radio por Internet; Alt+R, menú de opciones o menú contextual de la playlist):
  al abrir muestra todo el catálogo de emisoras (`data/emisoras/<CC>.json`, un fichero por país
  ISO 3166-1, `XX.json` sin país: 62 094 emisoras de 234 países el 06-12-2026, volcado
  completo de Radio Browser con `tools/radio_browser/import_all.py`; España fusiona además el
  recorrido de emisora.org.es; duplicados unidos en una emisora con URLs alternativas `alt`,
  que se prueban si la principal falla; más las altas/correcciones del usuario en
  `<config>/emisoras.json`; única fuente, sin consultas en vivo), ordenado por popularidad
  (clics en Radio Browser); busca por nombre/género y país/región (código, «UK» = GB, o
  nombre: «Japón», «Reino Unido»), filtra por códec, bitrate mínimo y orden;
  favoritos (estrella) con categorías; «Comprobar» conecta con hasta 300 emisoras (8 en paralelo) y marca las caídas;
  «Ocultar caídas» y «Quitar caídas» las descartan. Favoritos en `radio.toml`. Con skin
  clásico usa `gen.bmp`/`genex.bmp` (marco, fuente del título y colores); sin ellos, estilo nativo.
  Se acopla a la principal, al EQ y a la playlist, y acoplada se mueve con la principal.
  Redimensionable desde la esquina inferior derecha (mínimo 740×320; `radio_size`).
- Spotify: RadioCast (Alt+R) → «Spotify: mis listas». La primera vez abre el
  navegador para iniciar sesión (cuenta Premium); las credenciales reutilizables quedan en
  `<config>/spotify/` (Preferencias → Plugins de entrada → Spotify → «Cerrar sesión» las
  borra). Doble clic o «Añadir a lista» despliega la lista en pistas con título, artista,
  álbum y duración. También vale pegar `spotify:…` o un enlace de open.spotify.com (Ctrl+L).
  Calidad (mismo panel): Automática (FLAC si la cuenta lo ofrece y la clave se concede; si
  no, Vorbis 320) o Vorbis 320. El audio pasa por el motor, EQ, DSP y grabación de Kinamp.
- Registro de depuración: Preferencias → General → «Registro de depuración» (o
  `debug_log = true`). Escribe `<config>/logs/kinamp-AAAAMMDD-HHMMSS.log` (UTC): cabecera,
  avisos y errores, pistas, stderr de la app y de los plugins, pánicos con backtrace. Ruta del
  perfil sustituida por `~`; 10 MB por fichero; se conservan los 10 últimos.
- Editor de etiquetas (Alt+3 o menú contextual de la playlist → «Editar etiquetas…»):
  título, artista, artista del álbum, álbum, año, pista, disco, género, compositor,
  comentario y carátula (JPEG/PNG; cambiar o quitar). MP3/FLAC/Ogg/Opus/M4A/WAV vía lofty
  (MIT/Apache-2.0); solo modifica las etiquetas (audio decodificado idéntico, MD5 en tests).
  No guarda sobre la pista que suena. Los botones Anterior/Siguiente recorren la playlist.
- Visualización AVS (Ctrl+Shift+K o menú de opciones; plugin `vis_avs`): ventana acoplable y
  redimensionable con 28 efectos propios en GPU (Vulkan, proceso aparte `vis_avs-render`: un
  fallo suyo o del driver no afecta al audio): espectro y osciloscopio (con marcas de pico),
  estelas, espectro radial, túnel, campo de estrellas, plasma de graves, caleidoscopio, fuego,
  marquesina de neón, ondas de agua, espiral hipnótica, paisaje de espectro (synthwave),
  superscope, canica de cristal (una canica de vidrio que salta de cubo en cubo a cada tiempo;
  los cubos son el espectro), torre en espiral (la canica baja saltando a cada tiempo, de lado a
  lado, por los peldaños de una torre que llena la pantalla; cada peldaño es una nota, como un
  xilófono, y su largo sigue su banda del espectro), jardín (seis árboles procedurales que crecen
  durante cada tema, brotan, echan hojas y florecen; la música es el viento que los mece),
  fondo marino (kelp, anémonas, corales, bancos de peces, medusas, una tortuga y burbujas; a cada
  tiempo, sin sacudidas, la corriente empuja, los peces aceleran y las anémonas sueltan burbujas) y carretera (desde el puesto del conductor por una carretera de montaña,
  por su carril; el velocímetro marca el BPM y la radio-CD con pletina muestra el osciloscopio). Reaccionan a graves, medios, agudos, golpes y al **tempo**: el BPM
  del tema (análisis en segundo plano de los ficheros locales) o, en radios/Spotify/FM, estimado
  en directo con los últimos 8 s de audio (copia del tap del motor; no toca la reproducción).
  Muestran **artista y título en dos líneas** (artista arriba, más fino; título en negrita),
  enteros (la letra se reduce para que quepan), y laten con el ritmo. Ajustes: caída de barras
  y de picos, persistencia de las estelas (fade), desenfoque de movimiento y velocidad de las
  animaciones. Clic derecho: menú con siguiente/anterior/aleatorio, lista de efectos, cambio
  automático cada N s, cuándo mostrar el título (nunca, al cambiar de tema, siempre), pantalla
  completa, siempre encima, FXAA y configuración. Teclado (ventana y pantalla completa):
  **Espacio** siguiente efecto, **Retroceso** anterior, R aleatorio (también flechas/N/P).
  Pantalla completa: doble clic o F11; la ventana acoplada se oculta mientras tanto y las
  ventanas del reproductor quedan encima (la visualización hace de escritorio). En ella, clic
  derecho abre el mismo menú, Esc/F11/doble clic vuelve; el puntero se oculta a los 2 s.
- ¿Qué suena? (Ctrl+Shift+I o menú de opciones; plugin misceláneo `misc_audd`:
  Preferencias → Miscelánea → Configurar…, escribir o pegar la clave de audd.io en su campo): guarda en
  memoria los últimos segundos de lo que suena (10 por defecto, 3–20) y, al pedirlo, los envía a
  AudD (api.audd.io) para identificar el tema. El resultado sale en un aviso y se apunta en
  `identificadas.txt` de la carpeta de configuración (columnas: fecha, tema, álbum, enlace y lo
  que sonaba), que se abre con «Ver historial» junto a «Configurar…» en Preferencias →
  Miscelánea. Solo se envía audio al pedirlo.
- Plugins misceláneos (`misc_*`, Preferencias → Miscelánea): servicios que no son entrada,
  salida, efecto ni visualización (los «General Purpose» de Winamp). Pueden recibir el audio que
  suena (mono, tras el EQ) desde un hilo de Kinamp, sin tocar la reproducción.
- Scrobbling (`misc_lastfm`, `misc_listenbrainz`): `MiscPlugin::wants_tracks` solo es `true` con
  credenciales completas, y el host solo manda `track`/`state` a plugins activos; sin eso no se
  crea el hilo de trabajo ni se hace ninguna petición. Hasta el 15-12-2026 eran un solo plugin,
  `misc_scrobble`: `Config::load` reparte sus ajustes (`lf_*` → Last.fm, `lb_*` → ListenBrainz,
  `now_playing` y `radio` a los dos) y deja activo cada uno solo si `misc_scrobble` lo estaba y
  tenía credenciales; cada plugin recoge al recibir `kinamp.config_dir` su parte de
  `<config>/scrobble/` (sesión `lastfm.txt` → `lastfm/session.txt`, líneas de `pendientes.tsv`).
  El host ignora un `misc_scrobble.dll` que quede en `plugins/` o en `target/` (`extplug::OBSOLETE`).

- CLI: `kinamp-cli devices | info F… | play [--device N] [--eq] [--rec] F… | render [--format flac16|flac24|wav16|wav24|wavf32] [--dir D] [--eq] F…`

Configuración: `%APPDATA%\Kinamp\config.toml` (Windows), `~/.config/kinamp/config.toml` (Linux).

## Idiomas

La interfaz está en español (textos fuente) e inglés (incrustado en el ejecutable). En el primer
arranque se elige según el idioma del sistema (Windows: idioma de la interfaz del usuario; Linux
y macOS: `LC_ALL`, `LC_MESSAGES` o `LANG`; en macOS, si no hay, `AppleLocale`): español si
empieza por `es`, inglés en otro caso (o el paquete externo de ese idioma, si lo hay), y se
guarda en `config.toml` (`language`). Preferencias → General → «Idioma» lo cambia en caliente:
«Automático (…)» (`language = "auto"`, se detecta en cada arranque), Español, English y los
paquetes externos encontrados. `KINAMP_LANG=en` lo fuerza sin tocar la configuración (pruebas).

Paquetes externos, sin recompilar: `lang/<código>.toml` junto al ejecutable o en la carpeta de
configuración (gana este). Formato estilo gettext, clave = texto original en español:

```toml
[language]
name = "Français"   # nombre en el selector
fallback = "en"     # reserva para lo no traducido ("" = español); por defecto "en"

[strings]
"Abrir ficheros…" = "Ouvrir des fichiers…"
"Cambio automático cada {} s" = "Changement automatique toutes les {} s"
```

Lo que falte o esté vacío cae al idioma de reserva y, al final, al español. Las plantillas con
huecos `{}` (con formato opcional: `{:.1}`, `{:+}`…) admiten reordenarlos con `{0}`, `{1}`.
Las etiquetas de menú se traducen sin el atajo, y cada tecla del atajo aparte (`Supr`, `Espacio`,
`Retroceso`). Los nombres, descripciones y ajustes de los plugins también se traducen en el
host con la misma tabla. `python tools/i18n/extract.py --template fr` genera la plantilla con
todas las claves (y el inglés en comentario); detalle en `crates/kinamp-app/lang/README.md`.

## Tinte de skins

Tinte (como los temas de color de Winamp 5): Preferencias → Skins → «Color del skin»: panel
tono × saturación (horizontal: giro de tono ±180°; vertical: saturación 0–200 %) y barra de
brillo (±50 %), pintados con el color del propio skin ya teñido; arrastrar aplica en vivo y
el centro y el 100 % «enganchan» para volver al original; «Restablecer» también. Se aplica a
todas las hojas de un skin clásico (`.wsz`, también `gen.bmp`/`genex.bmp`) y a los colores de
`pledit.txt` y `viscolor.txt`; no al skin vectorial integrado. Se guarda en `config.toml`
(`tint_hue`, `tint_sat`, `tint_light`).

## Limitaciones conocidas

- MOD: xmrsplayer afina **+0,94 % (+16 cents)** respecto a ProTracker PAL (tabla de periodos
  propia, no configurable); interpolación lineal y mezcla a 16 bit. Alternativa: libopenmpt
  (C++, requiere DLL en Windows y `libopenmpt-dev` en Ubuntu). Pendiente de decisión.
- MIDI: rustysynth interpola en lineal; sin SysEx (reset GM/GS/XG) ni formato 2.
- Streaming: Media Foundation tarda ≈ 5 s en dar audio RTSP (búfer de red por defecto;
  FFmpeg: 30–40 ms, medidos con el servidor RTSP de los tests). MMS sin probar: no hay
  servidor MMS local. HLS sin `EXT-X-BYTERANGE`, SAMPLE-AES/DRM, AAC LATM, AC-3 ni ABR (la
  variante se elige al abrir). graviola exige x86_64 con AVX2/ADX/BMI2 (≈ 2014+) o aarch64:
  sin ellos, HTTPS da error (HTTP sí funciona). `cargo check` cruzado a Linux: excluir
  `out_alsa`, `out_cpal`, `in_mid` (alsa-sys) e `in_spotify` (openssl-sys): necesitan el pkg-config del sistema destino.
- Opus: opus-decoder 0.1.1 parcheado (`third_party/opus-decoder/KINAMP_PATCHES.md`):
  ×413 tiempo real en estéreo (0,24 % de un núcleo) y ×132 en 5.1, medido en release;
  ≤ 1 LSB frente a libopus; familias de mapeo 0 y 1; salida de 16 bit. El crate original
  intentaba abrir un fichero de log en una ruta del autor en cada trama: eliminado. Ogg
  encadenado (radios Icecast Opus/Vorbis que cambian de serial por canción) sin verificar.
- Spotify (`in_spotify`): cliente no oficial (librespot); solo cuentas Premium.
   Sin Spotify Connect (no aparece como dispositivo). La búsqueda en el catálogo
  (`InputPlugin::find`) solo se usa para completar datos y etiquetas. Sin «Canciones que te gustan». En Linux
  usa OpenSSL (`libssl`); el `cargo check` cruzado también excluye `in_spotify`.


- Sin ASIO (descartado).
 `out_alsa` y el seguimiento de frecuencia de PipeWire solo están
  comprobados con `cargo check` para Linux, no en un Linux real.
- `out_disk` escribe en STREAMINFO bloque mínimo = máximo (como libFLAC; flacenc contaba el
  último bloque corto y symphonia no abría el fichero). Los FLAC grabados antes de este cambio
  se reparan copiando los bytes 10–11 del fichero sobre los bytes 8–9.

- Con grabación activa, las transiciones entre pistas no son gapless (cada pista a su fichero).

Ideas anotadas: ver `ROADMAP.md` (Spotify Connect, `in_sdr`).
