# Kinamp

[![CI](https://github.com/k0n1m4k1/Kinamp/actions/workflows/ci.yml/badge.svg)](https://github.com/k0n1m4k1/Kinamp/actions/workflows/ci.yml)
[![Release](https://github.com/k0n1m4k1/Kinamp/actions/workflows/release.yml/badge.svg)](https://github.com/k0n1m4k1/Kinamp/actions/workflows/release.yml)
[![Pages](https://github.com/k0n1m4k1/Kinamp/actions/workflows/pages.yml/badge.svg)](https://kinamp.es/)
[![Última versión](https://img.shields.io/github/v/release/k0n1m4k1/Kinamp?label=versi%C3%B3n)](https://github.com/k0n1m4k1/Kinamp/releases/latest)
[![Licencia](https://img.shields.io/badge/licencia-AGPL--3.0--or--later-blue)](#licencia)

[English](README.md) · **Castellano**

**[Web](https://kinamp.es/es/)** · **[Manual](docs/manual.es.md)** ·
**[Descargas](https://github.com/k0n1m4k1/Kinamp/releases/latest)** ·
[Notas técnicas](docs/tecnico.md) · [Avisos y marcas](NOTICE.md)

**Reproductor de audio nativo, escrito en Rust, con el aspecto y los skins del Winamp clásico.**
Ecualizador paramétrico FIR, visualizaciones en GPU, letras sincronizadas, radio por Internet con
más de 62 000 emisoras, Spotify, radio FM con RTL-SDR y un sistema de plugins en el que lo que no
se usa no se carga. Libre y gratuito, para **Windows** y **Linux**; **macOS** en fase experimental.

![Kinamp: ventana principal, ecualizador, lista de reproducción y visualización AVS](docs/img/es/hero.png)

> **Un homenaje a Winamp.** Kinamp existe gracias a [Winamp](https://www.winamp.com), el
> reproductor que Nullsoft lanzó en 1997 y que marcó cómo escuchó música en el PC toda una
> generación, de finales de los 90 a los 2000: skins, ecualizador, lista de reproducción, AVS y
> MilkDrop, SHOUTcast. Kinamp rinde homenaje a ese diseño y mantiene vivos sus skins clásicos, con
> un motor nuevo escrito desde cero. Es un proyecto independiente y sin ánimo de lucro, hecho por
> cariño a aquel reproductor: software libre, sin publicidad, sin versiones de pago y sin ingresos
> de ningún tipo. No contiene código ni logotipos
> de Winamp y no está afiliado a sus titulares ni avalado por ellos. **WINAMP** y **NULLSOFT** son
> marcas de su titular, hoy el grupo Winamp de Llama Group SA (Bélgica); ver
> [NOTICE.md](NOTICE.md#marcas).

## Nativo, privado y sin instalación

**Un reproductor nativo, con su propio motor de audio.** Kinamp no es una interfaz que abre un
navegador por detrás (Electron/Chromium) para reproducir. Tiene su propio motor y su propia
cadena de sonido —decodificación, ecualizador FIR, efectos y limitador—, escritos en Rust y
compilados a código nativo. Esa decisión se nota en el consumo: mientras suena, con sus ventanas
a la vista, ocupa unos **53 MB de memoria** y usa menos del **4 % de un núcleo**
([cifras medidas](#consumo)).

**Privado por diseño.** Kinamp no recopila datos. No lleva telemetría, métricas ni cookies y no
se actualiza solo. Tal como viene, no hace ninguna petición que usted no haya pedido: solo se
conecta cuando reproduce una dirección o una emisora, pulsa un enlace o activa una función en
línea. Las que consultan un servicio —letras en LRCLIB, datos y portadas automáticos, títulos de CD en gnudb, identificar una
canción, scrobbling— vienen desactivadas, y ninguna petición lleva identificadores suyos ni de
su equipo. Funciona sin conexión a Internet: los ficheros locales, el ecualizador, los efectos, las visualizaciones, los skins, las letras `.lrc` y la búsqueda en el catálogo de más de 62 000 emisoras no necesitan red. El manual enumera
[todas las conexiones, qué envían y cómo se activan](docs/manual.es.md#privacidad-y-conexiones).

**Sin instalación.** Kinamp es portable: se descomprime el zip y se ejecuta, también desde un
USB, sin permisos de administrador, sin servicios y sin tareas programadas. Guarda su
configuración en su propia carpeta (o en la de configuración del usuario, si la suya no admite
escritura) y no toca el registro de Windows salvo que usted le pida asociarse a los ficheros de
audio, algo que el mismo botón deshace. Desinstalarlo es borrar la carpeta:
[detalles en el manual](docs/manual.es.md#desinstalar).

## Por qué Kinamp

- **El Winamp de siempre.** Carga los skins clásicos `.wsz` de Winamp 2, con sus ventanas
  acoplables, el modo compacto y los atajos Z X C V B. Trae además un skin vectorial propio,
  nítido a cualquier zoom.
- **Sonido cuidado y medido.** Sin ecualizador, la ruta es bit a bit exacta. El ecualizador es
  un FIR de fase lineal o mínima de hasta 131 071 taps (con 65 535, error de 0,012 dB frente al
  prototipo analógico); hay salidas bit-perfect (WASAPI exclusivo, ALSA directo), reproducción
  sin pausas, fundido cruzado y volumen igualado (ReplayGain 2.0, o continuo para la radio). Las cifras salen de los tests:
  [notas técnicas](docs/tecnico.md).
- **Todo son plugins, y los desactivados no pesan.** Formatos, salidas, efectos, visualización y
  servicios son bibliotecas que se cargan al arrancar. Un plugin desactivado en Preferencias no
  se carga: no ocupa memoria ni CPU.
- **La visualización no puede tirar la música.** Los 28 efectos AVS se dibujan con Vulkan en un
  proceso aparte; si el driver falla, el audio sigue.
- **En su idioma.** 22 idiomas, del catalán, el euskera y el gallego al islandés, el ucraniano, el
  hindi, el japonés e incluso el latín, con el árabe y el hebreo de derecha a izquierda. El cambio
  es inmediato, y un idioma nuevo es un fichero de texto: sin recompilar.
- **Software libre.** Código abierto bajo la AGPL: puede leerlo, compilarlo y cambiarlo.

## Funciones

| | |
|---|---|
| **Formatos** | MP3, FLAC, Ogg Vorbis, Opus, WAV, M4A/MP4 (AAC, ALAC), AAC, WMA (Windows), MIDI (SoundFont, GS Wavetable o puerto MIDI), módulos MOD/XM/S3M/IT y CD de audio |
| **Skins** | clásicos de Winamp 2 (`.wsz`) y skin vectorial propio; zoom 1×–4×, suavizado Scale2x/3x y tinte de color. Miles más en el [Winamp Skin Museum](https://skins.webamp.org/) |
| **Ecualizador** | 10 bandas rápidas y editor paramétrico (pico, shelves, paso alto/bajo, notch, paso banda), fase lineal o mínima, presets y loudness ISO 226, y corrección de auriculares con medidas de [AutoEq](https://github.com/jaakkopasanen/AutoEq) |
| **Efectos (DSP)** | crossfeed, ancho estéreo, compresor, reverb de placa y de salas, realce de graves, excitador y sonido de casete, vinilo o cinta, en una cadena ordenable con un limitador configurable al final |
| **Visualización AVS** | 28 efectos en GPU (Vulkan) que siguen el tempo, diez de ellos al estilo MilkDrop; ventana acoplable y pantalla completa |
| **Letras sincronizadas** | sobre la visualización, desde ficheros `.lrc` o las etiquetas, sin conexión; opcionalmente, de [LRCLIB](https://lrclib.net) |
| **Biblioteca de música** | sus carpetas por canción, álbum, artista, género o carpeta, en filas o en cuadrícula de portadas; busca todas las palabras en cualquier orden, conserva los discos desconectados y no modifica sus ficheros |
| **Etiquetar álbumes** | encuentra el disco entero en MusicBrainz, Apple Music, Spotify y SoundCloud, compara títulos y duraciones y rellena todas las canciones y la portada; lo dudoso lo enseña antes, y se puede deshacer |
| **Buscar en todo** | una sola búsqueda en su música, Spotify, SoundCloud y la radio |
| **Radio por Internet** | ventana RadioCast con un catálogo incluido de 62 094 emisoras de 234 países ([Radio Browser](https://www.radio-browser.info)), búsqueda sin conexión, favoritos y comprobación; Icecast, SHOUTcast, HLS, MMS y RTSP |
| **Spotify** | sus listas y enlaces con una cuenta Premium (librespot, cliente no oficial), a través del ecualizador y los efectos |
| **SoundCloud** | fichas, búsqueda y sus listas con su propia clave de API (Artist Pro); los temas se abren en su web |
| **Ventana Info** | portada, datos completos con su procedencia, letra sincronizada y artista; si lo pide, o solo al cambiar de canción si lo activa (también en la radio), los completa con Apple Music, MusicBrainz, SoundCloud o Spotify; abre la canción en Spotify, YouTube Music, Apple Music, Amazon Music, SoundCloud o YouTube |
| **Radio FM** | sintonizador clásico con dial, mando y seis memorias para un dongle RTL-SDR: estéreo, RDS y barrido de la banda |
| **Grabación** | graba lo que suena o convierte a disco en FLAC o WAV, un fichero por pista con etiquetas y portada |
| **¿Qué suena?** | identifica la canción de una emisora con [AudD](https://audd.io) (con su clave) |
| **Scrobbling** | Last.fm y ListenBrainz, con cola sin conexión |
| **Además** | editor de etiquetas y portadas, detección de BPM, controles multimedia del sistema (SMTC, MPRIS), aviso de cambio de pista, bandeja y barra de tareas en Windows, `kinamp-cli` |
| **Idiomas** | 22: español, inglés, catalán, euskera, gallego, francés, alemán, italiano, portugués, neerlandés, polaco, rumano, noruego, islandés, latín, ruso, ucraniano, árabe, hebreo, hindi, chino y japonés; más con paquetes, sin recompilar |

Todo está explicado en el **[manual](docs/manual.es.md)**.

## Capturas

| | |
|---|---|
| ![Biblioteca de música: portadas de los álbumes](docs/img/es/library.png) | ![Etiquetar un álbum entero](docs/img/es/tag-album.png) |
| Biblioteca: los álbumes, con los datos del elegido | Etiquetar un álbum entero: qué pone cada fichero y cómo queda |
| ![Reproductor, ecualizador, lista, Info y AVS](docs/img/info.png) | ![Directorio de emisoras de radio](docs/img/radio.png) |
| La ventana Info completa la canción que pone una emisora, con su portada | Radio por Internet: el catálogo incluido, con la canción que suena |
| ![Sintonizador de FM clásico](docs/img/es/tuner.png) | ![Cuatro efectos de la visualización AVS](docs/img/avs-effects.jpg) |
| Sintonizador de FM para un dongle RTL-SDR | Visualización AVS: Carretera, Nebulosa, Canica de cristal y Fondo marino |
| ![Editor paramétrico del ecualizador](docs/img/es/eq-editor.png) | ![Skin clásico Ember](docs/img/skin-ember.png) |
| Editor paramétrico del ecualizador | Un skin clásico `.wsz` (Ember, incluido, CC0) |
| ![Visualización Carretera con el colgante del toro](docs/img/avs-road.jpg) | ![Preferencias: lista de plugins](docs/img/es/preferences.png) |
| Carretera: día, atardecer y noche según la hora del sistema, con el colgante del toro | Preferencias: cualquier plugin se puede desactivar |

## Comparativa

Qué ofrece cada reproductor según su web o su README oficial, consultados el 16-12-2026. **«—»
significa que la página consultada no lo menciona, no que el programa no lo tenga**: varios de
ellos amplían funciones con componentes o plugins. La columna de Kinamp sale de este repositorio.

| | Kinamp | [foobar2000](https://www.foobar2000.org) | [VLC](https://www.videolan.org/vlc/features.html) | [Audacious](https://audacious-media-player.org) | [AIMP](https://www.aimp.ru/?do=features) | [Soranix](https://github.com/mixooo/Soranix) |
|---|---|---|---|---|---|---|
| Licencia | código abierto (AGPL-3.0) | gratuito (freeware) | código abierto | código abierto | gratuito | código abierto (MIT) |
| Tecnología | nativo (Rust), motor de audio propio | — | — | — | — | Electron (Chromium) |
| Sistemas | Windows, Linux; macOS experimental | Windows, macOS, Android, iOS | Windows, macOS, Linux, Android, iOS | Linux, BSD, macOS, Windows | Windows (Linux con Wine) | Windows; macOS y Linux en pruebas |
| Skins clásicos de Winamp (`.wsz`) | sí | — | skins propios (`.vlt`; no en macOS) | sí | skins propios | sí |
| Sin pausas y ReplayGain | sí | sí | — | — | — | — |
| Ecualizador | paramétrico FIR, fase lineal o mínima | — | — | — | 20 bandas | 10 bandas |
| Radio por Internet | catálogo incluido de 62 094 emisoras, búsqueda sin conexión | — | flujos de red (HTTP, MMS…) | flujos de Internet | sí, y captura a fichero | Radio Browser, búsqueda en línea |
| Letras | sincronizadas (`.lrc`, etiquetas, LRCLIB) | — | — | sí (plugin) | — | sincronizadas (`.lrc`, LRCLIB) |
| Biblioteca de música | por canción, álbum, artista, género o carpeta, sin conexión | — | — | sí | sí | por canción, álbum, artista o carpeta |
| Edición de etiquetas | sí, con búsqueda en línea; álbumes enteros de una vez, con deshacer | sí | — | — | sí, a partir del nombre del fichero | — |
| Datos de la canción desde servicios en línea | Apple Music, MusicBrainz, Spotify y SoundCloud, también con lo que suena en la radio | — | — | — | — | ficha del artista (MusicBrainz, Wikipedia) |
| Una sola búsqueda en biblioteca, servicios y radio | sí | — | — | — | — | — |
| Efectos de sonido | reverb de placa y de salas, casete, vinilo, cinta, crossfeed, compresor… | sí | filtros de audio | sí | reverb, flanger, chorus, eco, tono… | — |
| Corrección de auriculares (AutoEq) | sí | — | — | — | — | — |
| Grabar y convertir | graba lo que suena; convierte a FLAC o WAV | extrae CD y convierte | — | — | captura la radio, extrae CD y convierte | descarga en M4A o MP3 |
| CD de audio, MIDI y módulos | sí | CD de audio | sí | CD de audio | sí | — |
| Idiomas de la interfaz | 14 | — | sí | sí | varios | 5 |
| Scrobbling | Last.fm, ListenBrainz | — | — | — | Last.fm, Libre.fm, ListenBrainz | Last.fm |
| Plugins | sí; los desactivados no se cargan | sí (componentes) | sí (extensiones) | sí | sí | — |
| Visualización | 28 efectos en GPU (Vulkan), en proceso aparte | — | — | — | — | MilkDrop (Butterchurn) y 17 estilos |
| Spotify | sí, cuenta Premium (cliente no oficial) | — | — | — | — | sí, Premium o gratuita |
| Otros servicios de música en línea | SoundCloud: búsqueda y sus listas con su propia clave; suena en su web | — | — | — | — | YouTube Music, SoundCloud, Pandora, Plex, Navidrome |
| Radio FM con RTL-SDR | sí | — | — | — | — | — |
| Telemetría y actualizaciones | sin telemetría ni actualizaciones automáticas | sin telemetría | — | — | — | sin servidor propio; busca actualizaciones dos veces al día y pregunta antes de instalar |

Lo que Kinamp **no** hace: no reproduce vídeo, no reproduce YouTube Music ni SoundCloud (los abre en
su web), no trae servidores propios como Plex o Navidrome, no
hay versión para móviles y la de macOS no se ha probado en un Mac real.

### Consumo

Medido por nosotros en el mismo equipo (Windows 11, Intel Core Ultra 9 288V), reproduciendo un
fichero local durante 20 s por escenario. La CPU es el porcentaje de **un** núcleo.

| Sonando | Kinamp 1.0.0 | Soranix 1.0.347 |
|---|---|---|
| Con las ventanas visibles | **3,89 %** · **52,7 MB** | 21,0 % · 514 MB |
| Minimizado | **2,03 %** · **52,7 MB** | 6,8 % · 440 MB |

Para leer la tabla con justicia:

- **El método no es idéntico.** Kinamp se midió el 14-12-2026 con la salida de audio nula
  (`out_null`), es decir, sin entregar el sonido al dispositivo; Soranix, en torno al 12-12-2026,
  en modo portable y sonando de verdad. La salida nula ahorra a Kinamp un trabajo que no hemos
  medido, así que las cifras valen como orden de magnitud, no al decimal.
- **Qué se suma.** En Kinamp, la CPU del proceso `kinamp` más la de su proceso de visualización,
  y la memoria privada de `kinamp`. En Soranix, todos sus procesos, con el conjunto de trabajo
  privado.
- **Lo que declara Soranix.** Su README indica alrededor de un 0,5 % de un núcleo minimizado y
  unos 260 MB con ficheros locales. Nuestra medida de su proceso principal, minimizado, fue del
  0,9 %; el resto corresponde a los demás procesos del navegador embebido.
- **No son el mismo tipo de programa.** Soranix reúne servicios de música en línea que Kinamp no
  tiene, y los ofrece sobre un navegador embebido. Kinamp es un reproductor nativo: de ahí la
  diferencia, que es de diseño y no de cuidado.

Otras cifras de Kinamp en la misma sesión: en pausa, 0,78 %; parado, 0,08 % y 43,1 MB; con la
visualización AVS, 6,39 % y 57,6 MB sonando y 0,31 % en pausa; con una lista de 500 pistas con
carátula de 650 KB, 55,6 MB. No se ha medido ningún otro reproductor de la comparativa.

## Descargar

Los zips de cada versión están en **[Releases](https://github.com/k0n1m4k1/Kinamp/releases/latest)**:

| Sistema | Fichero |
|---|---|
| Windows 10/11 x64 | `Kinamp-<versión>-win-x64.zip` |
| Linux x64 (Ubuntu 24.04 o similar) | `Kinamp-<versión>-linux-x64.zip` |
| macOS, Apple Silicon (experimental, sin probar) | `Kinamp-<versión>-macos-arm64.zip` |
| macOS, Intel (experimental, sin probar) | `Kinamp-<versión>-macos-x64.zip` |

Descomprima y ejecute `kinamp`. Los binarios no llevan firma de código: en Windows, SmartScreen
puede avisar la primera vez («Más información» → «Ejecutar de todas formas»). Cada versión
incluye `SHA256SUMS.txt` y una atestación de procedencia
(`gh attestation verify <zip> --repo k0n1m4k1/Kinamp`). La versión de macOS no incluye la
visualización AVS ni el CD de audio. Más detalles en el [manual](docs/manual.es.md#instalación).

## Compilar

Hace falta **Rust 1.85 o posterior** (edición 2024); está probado con Rust 1.100.1. El ejecutable
y los plugins deben compilarse juntos, con el mismo compilador (comparten ABI).

**Windows 10/11**

1. [Visual Studio Build Tools](https://visualstudio.microsoft.com/es/downloads/) con la carga
   «Desarrollo para el escritorio con C++» (MSVC y Windows SDK).
2. [rustup](https://rustup.rs) con el toolchain `stable-msvc`.

**Linux (Ubuntu 24.04)**

```bash
sudo apt install build-essential pkg-config libasound2-dev libssl-dev
curl https://sh.rustup.rs -sSf | sh
```

**macOS (experimental)**

```bash
xcode-select --install
curl https://sh.rustup.rs -sSf | sh
```

**Órdenes**

```bash
cargo build --workspace --release     # ejecutable y plugins en target/release
cargo test --workspace --release      # tests
python tools/dist.py                  # zip de distribución en dist/ (python3 en Linux y macOS)
python tools/build_site.py _site      # web de Pages (portada y manual en HTML)
```

`target/release/kinamp` carga los plugins de su misma carpeta. Algunos tests leen ficheros de
`testdata/gen`, que no está en el repositorio: en local fallan sin esa carpeta, y la integración
continua los salta (lista en [`.github/workflows/ci.yml`](.github/workflows/ci.yml)).

## Contribuir

| Rama | Para qué |
|---|---|
| `develop` | trabajo diario. Los *pull requests* van contra `develop` |
| `main` | lo publicado. Recibe los cambios de `develop` cuando están listos; de aquí sale la web |

- La integración continua compila y prueba en Windows, Linux y macOS en cada *push* y *pull
  request* a `develop` y `main`.
- Las versiones las publica el mantenedor a mano: una etiqueta `v<versión>` sobre `main` (la
  misma versión que `Cargo.toml`) hace que GitHub Actions compile los zips y los adjunte a la
  Release.
- Las contribuciones se aceptan bajo la misma licencia del proyecto (AGPL-3.0-or-later).

## Documentación

- [Manual de usuario](docs/manual.es.md) ([English](docs/manual.md)): instalación, atajos,
  ventanas, radio, visualización, plugins, privacidad y solución de problemas.
- [Notas técnicas](docs/tecnico.md): arquitectura, cadena de audio con cifras medidas y limitaciones conocidas.
- [Avisos](NOTICE.md): código y datos de terceros, skins y marcas.
- [Paquetes de idioma](crates/kinamp-app/lang/README.md) · [Hoja de ruta](ROADMAP.md)

## Licencia

Kinamp es software libre bajo la [GNU Affero General Public License](LICENSE), versión 3 o
posterior (`AGPL-3.0-or-later`). Puede usarlo, estudiarlo, modificarlo y redistribuirlo; si
distribuye una versión modificada, o la ofrece como servicio en red, debe publicar su código
bajo la misma licencia. Se ofrece sin garantía.

El código de terceros, los skins `.wsz`, el catálogo de emisoras y las marcas citadas conservan
sus propias licencias y titulares: están en [NOTICE.md](NOTICE.md). Kinamp no está afiliado a
Winamp, Spotify, Last.fm ni a ninguna de las marcas citadas.

Hecho en España por [@k0n1m4k1](https://github.com/k0n1m4k1) 🇪🇸
