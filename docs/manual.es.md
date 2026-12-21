# Manual de Kinamp

[English](manual.md) · **Castellano**

Kinamp es un reproductor de audio escrito en Rust, con el aspecto y los skins del Winamp clásico,
un ecualizador paramétrico de precisión, visualizaciones en GPU, biblioteca de música, radio por Internet y un sistema
de plugins. Es nativo, con su propio motor de audio, y no recopila datos (vea
[Privacidad y conexiones](#privacidad-y-conexiones)). Este manual describe la versión 1.1 para
Windows y Linux; la de macOS es experimental.

![Kinamp con la ventana principal, el ecualizador, la lista y la visualización AVS](img/es/hero.png)

## Instalación

Kinamp es **portable**: no tiene instalador ni necesita permisos de administrador, y
[desinstalarlo](#desinstalar) es borrar su carpeta. Descargue el zip de su sistema desde
[Releases](https://github.com/k0n1m4k1/Kinamp/releases/latest), descomprímalo donde quiera
(también en un USB) y ejecute `kinamp`.

| Sistema | Fichero | Ejecutable |
|---|---|---|
| Windows 10/11 x64 | `Kinamp-<versión>-win-x64.zip` | `Kinamp\kinamp.exe` |
| Linux x64 (Ubuntu 24.04 o similar) | `Kinamp-<versión>-linux-x64.zip` | `Kinamp/kinamp` |
| macOS, Apple Silicon (experimental) | `Kinamp-<versión>-macos-arm64.zip` | `Kinamp/kinamp` |
| macOS, Intel (experimental) | `Kinamp-<versión>-macos-x64.zip` | `Kinamp/kinamp` |

La carpeta contiene:

| Elemento | Contenido |
|---|---|
| `kinamp` / `kinamp.exe` | el reproductor |
| `kinamp-cli` | la línea de comandos (ver [Línea de comandos](#línea-de-comandos)) |
| `plugins/` | formatos, salidas, efectos, visualización y servicios |
| `skins/` | skins clásicos `.wsz` |
| `data/emisoras/` | el catálogo de emisoras, un JSON por país |
| `intro.mp3` | la intro del primer arranque |
| `LEEME.txt` | notas de la versión |
| `LICENSE.txt`, `NOTICE.md`, `THIRD-PARTY-LICENSES.txt` | licencia de Kinamp (AGPL-3.0), avisos de terceros y marcas, y licencias de las bibliotecas |

### Windows

No necesita nada más. El ejecutable no está firmado todavía: la primera vez, SmartScreen puede
avisar («Windows protegió su PC»). Vea [Solución de problemas](#solución-de-problemas).

### Linux

Bibliotecas del sistema que usa (Ubuntu 24.04 las trae casi todas):

```
sudo apt install libasound2t64 libssl3t64          # audio (ALSA/PipeWire) y Spotify
sudo apt install mesa-vulkan-drivers               # visualización AVS (o el driver de su GPU)
sudo apt install wl-clipboard xclip                # portapapeles (Wayland / X11)
sudo apt install ffmpeg fluid-soundfont-gm         # opcionales: mms/rtsp y SoundFont para MIDI
```

Kinamp usa X11 (en Wayland, a través de XWayland), porque las ventanas acopladas necesitan
colocarse en pantalla. Para el dongle RTL-SDR, vea [Radio FM](#radio-fm-con-rtl-sdr).

### macOS (experimental)

La versión de macOS se compila en GitHub Actions y **no se ha probado en un Mac real**. Lleva
firma ad hoc, no de desarrollador: si macOS impide abrirla, quite la cuarentena desde Terminal:

```
xattr -dr com.apple.quarantine /ruta/a/Kinamp
```

Hay un zip para Apple Silicon y otro para Intel, con el mismo programa que en Windows y Linux
salvo las salidas WASAPI y ALSA, que son de esos sistemas:

- **Visualización AVS.** Dibuja con Vulkan, que en macOS da MoltenVK. El zip no la incluye:
  instálela con `brew install molten-vk` ([Homebrew](https://brew.sh)).
- **WMA** suena con el FFmpeg instalado en el Mac (`brew install ffmpeg`).
- **CD de audio:** se lee del disco que macOS monta al introducirlo.

Las pruebas de GitHub comprueban, sin pantalla, que los 28 efectos dibujan en los dos tipos de
Mac. La pantalla completa, el CD de audio y WMA aún no se han probado en un Mac real.

### Desinstalar

Kinamp no instala nada en el sistema: no tiene servicios ni tareas programadas, y no pide
permisos de administrador. Para quitarlo:

1. Si pulsó «Registrar tipos de archivo», pulse antes «Quitar registro» en Preferencias →
   General. Es lo único que Kinamp escribe fuera de sus carpetas, y solo si usted lo pide: unas
   claves del registro de su usuario en Windows (`HKEY_CURRENT_USER`), o `kinamp.desktop` y el
   icono en `~/.local/share` en Linux.
2. Borre la carpeta de Kinamp. Con ella se va la configuración, que se guarda junto al
   ejecutable.
3. Solo si esa carpeta no admitía escritura (por ejemplo, dentro de «Archivos de programa»), la
   configuración está en `%APPDATA%\Kinamp` en Windows o en `~/.config/kinamp` en Linux y
   macOS: bórrela también. Preferencias → General muestra cuál se está usando.

Las grabaciones que haya hecho siguen donde las guardó (por defecto, `Music/Kinamp`).

## Primera ejecución

- **Ventanas.** La primera vez se abren todas, pegadas y alineadas: principal, ecualizador y lista;
  visualización e Info; y RadioCast, si cabe en la pantalla. Después, Kinamp recuerda cuáles dejó
  abiertas, dónde y con qué tamaño.
- **Intro.** La primera vez (cuando aún no existe `config.toml`) y si no se abre ningún fichero,
  suena `intro.mp3`, como la demo del Winamp. No vuelve a sonar.
- **Idioma.** Se elige según el idioma del sistema (también la región: `pt-BR`, `zh-CN`…) entre
  los incluidos; inglés si no hay paquete para él. Se cambia en Preferencias → General → «Idioma».
- **Instancia única.** Si Kinamp ya está abierto, abrir otro fichero («Abrir con», doble clic) lo
  envía a la ventana existente.
- **Asociación de ficheros.** Kinamp no se registra solo. Preferencias → General → «Registrar tipos
  de archivo» lo añade a «Abrir con» y a las aplicaciones predeterminadas del sistema, sin
  imponerse como predeterminado. Si mueve la carpeta, repita el registro.
- **Añadir música.** Arrastre ficheros o carpetas a cualquier ventana, pulse <kbd>L</kbd> o use
  el botón de expulsar.

## Ventanas

Kinamp tiene tres ventanas principales, que se acoplan entre sí como en el Winamp clásico:

| Ventana | Qué muestra | Mostrar u ocultar |
|---|---|---|
| Principal | transporte, tiempo, título, espectro, volumen, balance, kbps, kHz, BPM | siempre |
| Ecualizador | 10 deslizadores, curva real del filtro, ON, AUTO y PRESETS | <kbd>Alt</kbd>+<kbd>G</kbd> |
| Lista de reproducción | las pistas, con su duración | <kbd>Alt</kbd>+<kbd>E</kbd> |

Además: RadioCast / Biblioteca (<kbd>Alt</kbd>+<kbd>R</kbd>), Visualización AVS
(<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd>), Preferencias (<kbd>Ctrl</kbd>+<kbd>P</kbd>),
editor paramétrico del ecualizador, editor de etiquetas (<kbd>Alt</kbd>+<kbd>3</kbd>) y «Acerca de».

- **Mover y acoplar.** Arrastrar la ventana principal mueve todo el grupo acoplado. Las ventanas
  se pegan entre sí al acercarlas, y también al cambiarles el tamaño: se ajustan a los bordes y a
  las medidas de las demás.
- **Modo compacto.** Doble clic en la barra de título de la principal, el ecualizador o la lista
  las pliega a una sola barra.
- **Tamaño.** La lista, RadioCast, la visualización e Info se redimensionan desde la esquina inferior
  derecha, marcada con tres rayas. El zoom general (1× a 4×, o automático) está en Preferencias → Skins.
- **Menú principal.** Botón ☰, botón «O» o clic derecho en la ventana principal.
- **Pantallas pequeñas.** Menús y ventanas emergentes se abren dentro del área de trabajo del
  monitor (sin la barra de tareas); un menú que no cabe de alto se reparte en columnas. Si
  Preferencias o la configuración de un plugin (p. ej. la de la visualización) no caben, se
  acortan y su contenido se desplaza con la rueda, la barra de la derecha o <kbd>Re Pág</kbd>,
  <kbd>Av Pág</kbd>, <kbd>Inicio</kbd> y <kbd>Fin</kbd>.
- **Ventana principal.** La rueda cambia el volumen. Un clic en el tiempo alterna entre
  transcurrido y restante. Un clic en el espectro cambia entre espectro, osciloscopio y apagado.
  Los botones laterales O-A-I-D-V abren el menú, fijan «siempre encima», muestran u ocultan la
  ventana «Info», cambian el zoom y el modo del visualizador.
- **Ventana «Info».** <kbd>Alt</kbd>+<kbd>I</kbd>, doble clic en el título del visor, botón «I» o «Info: lo que
  suena» en el menú principal. Muestra la portada
  (la incrustada o, si no hay, `cover.jpg`/`folder.jpg` de la carpeta), el título, el artista y el
  álbum de lo que suena; en la radio, el título en emisión. Se acopla como la lista, se agranda
  desde la esquina inferior derecha y recuerda posición y tamaño. Ampliada, es una ficha completa
  de la pista: vea [Ventana Info](#ventana-info).
- **Aviso de cambio de pista.** Un aviso con la portada, el título y el artista aparece al cambiar
  de tema cuando Kinamp no está en primer plano. Se configura en Preferencias → Reproducción.
- **Datos y portada automáticos.** Vienen desactivados. En Preferencias → Reproducción, active
  «Completar datos y portada con» y elija Apple Music, MusicBrainz, SoundCloud o Spotify. Al cambiar
  de canción, también en las radios que la anuncian como «Artista - Título», Kinamp pide a ese
  servicio lo que falte y usa la primera coincidencia con el mismo título y artista. Una petición
  sirve para la ventana Info, el aviso y el editor de etiquetas. Para pedirlos a otro servicio, haga
  clic derecho en la ventana Info.
- **Windows.** Botones de anterior, pausa y siguiente en la miniatura de la barra de tareas,
  progreso en el botón de la barra y, si se activa «Minimizar a la bandeja» o
  «Cerrar a la bandeja» en Preferencias → General, icono junto al reloj con su menú.
- **Controles multimedia del sistema.** Las teclas multimedia y el panel del sistema (SMTC en
  Windows, MPRIS en Linux, Now Playing en macOS) controlan Kinamp.

## Atajos de teclado

Los atajos valen en cualquier ventana de Kinamp, salvo cuando se está escribiendo en un campo de texto.

### Reproducción

| Tecla | Acción |
|---|---|
| <kbd>Z</kbd> | Pista anterior |
| <kbd>X</kbd> | Reproducir |
| <kbd>C</kbd> o <kbd>Espacio</kbd> | Pausa |
| <kbd>V</kbd> | Detener |
| <kbd>B</kbd> | Pista siguiente |
| <kbd>←</kbd> / <kbd>→</kbd> | Retroceder o avanzar 5 s |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Volumen ±2 % (en la lista mueven la selección) |
| <kbd>S</kbd> | Aleatorio sí/no |
| <kbd>R</kbd> | Repetir: no → lista → pista |

### Abrir y ventanas

| Tecla | Acción |
|---|---|
| <kbd>L</kbd> | Abrir ficheros (sustituye la lista) |
| <kbd>Alt</kbd>+<kbd>L</kbd> | Abrir carpeta |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | Abrir la URL del portapapeles |
| <kbd>Alt</kbd>+<kbd>R</kbd> | RadioCast: biblioteca, servicios y radio |
| <kbd>Alt</kbd>+<kbd>G</kbd> | Mostrar u ocultar el ecualizador |
| <kbd>Alt</kbd>+<kbd>E</kbd> | Mostrar u ocultar la lista |
| <kbd>Alt</kbd>+<kbd>3</kbd> | Editar etiquetas |
| <kbd>Alt</kbd>+<kbd>I</kbd> | Mostrar u ocultar la ventana Info |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> | Preferencias |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | Grabar mientras suena |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> | ¿Qué suena? (AudD) |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> | Mostrar u ocultar la visualización AVS |
| <kbd>Esc</kbd> | Cerrar el menú, el diálogo o el editor abierto |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Salir |

### Lista de reproducción

| Tecla | Acción |
|---|---|
| <kbd>↑</kbd> / <kbd>↓</kbd>, <kbd>RePág</kbd> / <kbd>AvPág</kbd>, <kbd>Inicio</kbd> / <kbd>Fin</kbd> | Mover la selección |
| <kbd>Intro</kbd> | Reproducir la pista seleccionada |
| <kbd>Supr</kbd> | Quitar las seleccionadas |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> | Seleccionar todo |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copiar la URL o la ruta |

### Visualización AVS (ventana y pantalla completa)

| Tecla | Acción |
|---|---|
| <kbd>Espacio</kbd> o <kbd>N</kbd> | Efecto siguiente (en pantalla completa también <kbd>→</kbd>) |
| <kbd>Retroceso</kbd> o <kbd>P</kbd> | Efecto anterior (en pantalla completa también <kbd>←</kbd>) |
| <kbd>R</kbd> | Efecto aleatorio |
| <kbd>F</kbd> | Marcar o desmarcar el efecto como favorito |
| <kbd>[</kbd> / <kbd>]</kbd> | Adelantar o retrasar la letra 0,5 s |
| <kbd>F11</kbd> o doble clic | Pantalla completa (<kbd>Esc</kbd> también vuelve) |

### Otras ventanas

| Dónde | Tecla | Acción |
|---|---|---|
| Radio | <kbd>Intro</kbd> | Buscar (o sintonizar, en la vista FM) |
| Radio | <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copiar la URL de la emisora |
| Etiquetas | <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> | Campo siguiente o anterior |
| Etiquetas | <kbd>Intro</kbd> | Campo siguiente; en el último, guardar |
| Campos de texto | <kbd>Ctrl</kbd>+<kbd>V</kbd>, <kbd>Ctrl</kbd>+<kbd>A</kbd> | Pegar, seleccionar todo |

## Lista de reproducción

- **Añadir.** Arrastre ficheros, carpetas o listas `.m3u`/`.m3u8`; o use el botón ADD (URL,
  carpeta, ficheros). Soltarlos sobre la propia lista los añade sin interrumpir lo que suena.
- **Seleccionar.** Clic, <kbd>Ctrl</kbd>+clic para alternar y <kbd>Shift</kbd>+clic para un rango.
  Arrastrar las filas seleccionadas las reordena.
- **Reproducir.** Doble clic o <kbd>Intro</kbd>.
- **Menú contextual** (clic derecho): ver la pista en la ventana Info aunque no suene, información del fichero, editar etiquetas, copiar URL o
  ruta, quitar o recortar la selección, seleccionar todo, invertir la selección, ordenar por
  título o por ruta, invertir o mezclar la lista, añadir ficheros, carpeta o URL, y guardar o
  cargar la lista (M3U/M3U8).
- **Botones.** ADD, REM (incluye quitar las entradas cuyo fichero ya no existe), SEL, MISC
  (ordenar, información, opciones) y LIST (nueva, guardar, cargar).
- **Al arrancar.** Kinamp recuerda la lista y, con «Reanudar» activo (Preferencias →
  Reproducción), Play sigue la última pista donde se quedó.

**Transición entre pistas** (Preferencias → Reproducción): sin pausas (gapless, por defecto) o
fundido cruzado de 0,5 a 12 s. **Igualar el volumen** (Preferencias → Volumen), apagado por defecto: por canción o
por álbum (ReplayGain 2.0, EBU R128; mide las canciones que no traen el dato) o continuo, que
ajusta el volumen poco a poco mientras suena y sirve también para la radio. El modo continuo trae
tres ajustes (Suave, Normal y Noche) y uno personalizado.

## Ecualizador

El ecualizador es un filtro FIR calculado a partir de bandas paramétricas, de fase lineal o
mínima. Los 10 deslizadores de la ventana son un acceso rápido a esas bandas.

- **Deslizadores.** Arrastre para cambiar la ganancia; doble clic la devuelve a 0 dB; la rueda
  ajusta ±0,5 dB (con <kbd>Shift</kbd>, ±0,1 dB).
- **ON** activa el ecualizador. **AUTO** baja el preamplificador lo que sube el pico de la curva,
  para evitar recortes.
- **PRESETS.** Flat, Bass boost, Treble boost, Loudness, Rock, Pop, Classical, Vocal y Small
  speakers; puede guardar la curva actual como preset de usuario.

### Editor paramétrico

![Editor paramétrico del ecualizador](img/es/eq-editor.png)

Se abre con un clic en la curva, con clic derecho en un deslizador o desde el menú principal.

- Arrastre un punto para cambiar su frecuencia y su ganancia (con <kbd>Shift</kbd>, más fino).
- La rueda sobre la gráfica cambia el Q de la banda.
- La ventana se agranda desde la esquina inferior derecha y recuerda su tamaño: la gráfica
  crece, y con más sitio aparece una rejilla más fina. Sobre el espectro en vivo, una línea
  marca los picos recientes.
- Doble clic en un hueco crea una banda; clic derecho en un punto la borra.
- Tipo de banda: pico, shelves, paso bajo, paso alto, notch y paso banda.
- **Fase** lineal o mínima, y **taps** (longitud del filtro): más taps dan más precisión en
  graves a cambio de más latencia.

**Loudness** (Preferencias → Ecualizador): compensa graves y agudos a bajo volumen según los
contornos ISO 226:2003; puede seguir al control de volumen.

### Corrección de auriculares (AutoEq)

Preferencias → Ecualizador → «Corrección de auriculares (AutoEq)». Iguala la respuesta de sus
auriculares con las medidas de [AutoEq](https://github.com/jaakkopasanen/AutoEq), un proyecto
libre con miles de modelos.

1. Escriba la marca y el modelo y pulse «Buscar».
2. Pulse su modelo. La corrección pasa al ecualizador, que se activa, y queda también como preset
   de usuario. Si tenía una curva sin guardar, se conserva como preset «Antes de AutoEq».

«Desde fichero…» carga sin conexión un `ParametricEQ.txt` de AutoEq o de Equalizer APO. La lista y
las correcciones se descargan de GitHub solo al buscar y elegir.

## Efectos (DSP)

Preferencias → Efectos (DSP). Los módulos del plugin `dsp_koni` forman una cadena que actúa
después del ecualizador. Todos están apagados por defecto; se ordenan con «Subir» y «Bajar» y
los cambios se oyen al momento.

| Módulo | Para qué sirve |
|---|---|
| Crossfeed | mezcla parte de cada canal en el otro, para auriculares |
| Ancho estéreo | estrecha o ensancha la imagen estéreo |
| Compresor | reduce el rango dinámico, con anticipación (lookahead) |
| Reverberación | placa de estudio (la de [KoniSynth](https://konisynth.es/)), habitación, sala de conciertos o catedral |
| Realce de graves | refuerza los graves |
| Excitador | añade armónicos en agudos |
| Casete, vinilo y cinta | hace sonar la música como en un casete, un LP o una cinta de bobina |

Los efectos pueden subir el volumen: una catedral suma su cola y el realce de graves suma graves.
Solo vigila el resultado el **limitador final** (Preferencias → Volumen; activado, techo de
−0,3 dBFS), que frena únicamente los picos que el ecualizador o los efectos harían llegar
distorsionados a la salida; con el volumen bajo no suele haber nada que frenar. Puede cambiar el
techo o apagarlo.

**Casete, vinilo y cinta** sigue datos publicados de cada soporte: ruido, lloro (variación de la
velocidad), agudos y, en el vinilo, retumbo y crepitar. «Desgaste» va de nuevo a muy usado; con
0,5, «Ruido» y «Lloro» son los del soporte real, y con 0 desaparecen.

## Visualización AVS

![Cuatro efectos de la visualización AVS](img/avs-effects.jpg)

<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> abre una ventana acoplable con 28 efectos que
reaccionan a graves, medios, agudos, golpes y al tempo (BPM) de lo que suena. Se dibujan en la
GPU con Vulkan, en un proceso aparte (`vis_avs-render`): si ese proceso o el driver fallan, la
música sigue sonando y la ventana lo indica.

- **Efectos.** Espectro y osciloscopio, Estelas, Espectro radial, Túnel, Campo de estrellas,
  Plasma de graves, Caleidoscopio, Fuego, Marquesina de neón, Ondas de agua, Espiral hipnótica,
  Paisaje de espectro, Superscope, Canica de cristal, Torre en espiral, Jardín, Fondo marino y
  Carretera; y diez al estilo MilkDrop (realimentación del fotograma anterior con zoom, giro y
  deformación): Remolino, Espejo líquido, Nebulosa, Hipertúnel, Tinta, Explosión estelar,
  Fractal de Julia, Onda eléctrica, Mosaico de ecos y Aurora.
- **Título.** Muestra el artista y el título: nunca, al cambiar de tema o siempre.
- **Pantalla completa.** <kbd>F11</kbd> o doble clic; el puntero se oculta solo.

![Carretera: el colgante del toro en el retrovisor al atardecer](img/avs-road.jpg)

**Carretera** sigue la hora del equipo (la consulta una vez por minuto): amanecer, día, atardecer
y noche. De noche salen la luna y las estrellas, los faros alumbran la calzada y una luz interior
tenue ilumina el salpicadero. Del brazo del retrovisor cuelga un colgante con el toro y la
bandera de España que se balancea con las curvas y el ritmo, y el espejo refleja la carretera de
detrás según gira.

### Menú de la visualización

Clic derecho sobre la visualización (también en pantalla completa):

- Efecto siguiente, anterior o aleatorio, y **Favorito (♥)**.
- Submenús (se abren al lado del menú, en cascada, al pasar el puntero o pulsar la fila): **Efectos** (la lista de los 28),
  **Cambio de efecto** (**Solo favoritos**, **Efecto nuevo con cada canción** y **Cambio
  automático cada N s**), **Letra** (mostrar la letra, buscar en LRCLIB y ajustar el desfase) y
  **Título de lo que suena**.
- Pantalla completa, **Siempre encima** y **Suavizado FXAA**.
- **Configuración de la visualización…**: fotogramas por segundo (30 por defecto), resolución
  interna, monitor de la pantalla completa, caída de barras y picos, persistencia de las estelas,
  desenfoque de movimiento y velocidad de las animaciones.

## Ventana Info

![La ventana Info con la canción que pone una emisora, completada con Apple Music](img/info-card.png)

La flecha de arriba a la derecha pasa de la vista compacta a la ampliada y al revés. También puede
arrastrar la esquina inferior derecha hasta el tamaño que quiera. La compacta enseña portada, título,
artista, álbum y duración, y los iconos de los servicios si caben. La ampliada tiene tres pestañas:

- **Datos:** artista del álbum, fecha, pista, género, sello, ISRC, duración y formato, cada uno con
  su procedencia (etiquetas, fichero, emisora o servicio).
- **Letra:** la línea que suena queda resaltada y centrada. La rueda desplaza el texto; a los pocos
  segundos vuelve a seguir la canción. `−` y `+` la desplazan 0,5 s, y «Otra letra…» enseña las
  versiones que hay en LRCLIB. Si no hay letra, «Buscar letra» la busca una vez, aunque la búsqueda
  en línea esté desactivada. En la radio se muestra sin seguir la canción.
- **Artista:** en las pistas de Spotify y, con su clave, de SoundCloud: foto, biografía, lo más
  escuchado y artistas parecidos, cuando el servicio los da.

El **lápiz** (o un clic en la portada vacía) ofrece «Editar etiquetas…» para los ficheros locales, y
estas formas de completar los datos:

- **MusicBrainz:** autores, productor, sello, géneros y enlaces. Si no hay una coincidencia segura,
  enseña las parecidas para que elija. Necesita el plugin MusicBrainz, en Preferencias → Miscelánea.
- **Spotify:** busca la canción en su catálogo y le deja elegir. Hace falta haber iniciado sesión
  (RadioCast → Spotify).
- **SoundCloud:** lo mismo, con su propia clave.
- **Apple Music:** lo mismo, sin cuenta ni clave.
- **Enlace copiado:** copie el enlace de una canción de Spotify, SoundCloud o Apple Music y elija esta
  opción. Solo Spotify necesita la sesión iniciada.

Cuando la canción ya tiene datos, ese mismo menú dice «Volver a pedir los datos a»: elija otro servicio
y sus datos y su portada sustituyen a los anteriores. La portada que trae su fichero no se cambia.

Lo que elija se guarda en `info/` y se suma a lo que hubiera; sus ficheros no se modifican. Si el
fichero no tiene artista en sus etiquetas, se muestran el título, el artista y la portada encontrados.

Los iconos de abajo abren la pista en Spotify, YouTube Music, Apple Music, Amazon Music o SoundCloud
(«Escuchar en»), o enseñan su vídeo en YouTube y su ficha en MusicBrainz («Ver en»). Se abren en su
navegador (o en la aplicación de Spotify, si la tiene): la página exacta si se conoce y, si no, una
búsqueda. Al pulsar Apple Music se pregunta antes a su buscador por la página exacta. Amazon Music
abre siempre una búsqueda.

**En la radio**, por Internet o FM, la ventana muestra la canción que anuncia la emisora, y los iconos
y «Completar datos» funcionan con ella. Si la emisora no dice qué suena, identifíquela con «¿Qué
suena?» (<kbd>Ctrl</kbd>+<kbd>Mayús</kbd>+<kbd>I</kbd>): el resultado también aparece aquí.

Si Spotify niega el audio de una pista, la ventana lo dice y muestra igualmente sus datos y portada.

El fondo toma el color de la portada. Se quita con clic derecho, «Fondo con el color de la portada».

## Letras sincronizadas

Con la visualización abierta, Kinamp muestra sobre ella la letra de la canción, línea a línea y
a tiempo. Busca la letra, por este orden, en:

1. un fichero `.lrc` con el mismo nombre junto a la pista;
2. la letra incrustada en las etiquetas del fichero;
3. su caché (`letras/` en la carpeta de configuración);
4. [LRCLIB](https://lrclib.net), un servicio abierto y sin registro, solo si activa «Buscar
   letras en LRCLIB (Internet)» en el menú de la visualización o en Preferencias → Reproducción. Viene
   desactivado; al activarlo se envían el título, el artista, el álbum y la duración al cambiar de
   canción. Una petición sirve para la visualización y la ventana Info.

Las letras locales (`.lrc` y etiquetas) funcionan siempre, sin conexión.

Solo se muestran letras con marcas de tiempo. Si la letra va adelantada o retrasada, corríjalo
con <kbd>[</kbd> y <kbd>]</kbd> (0,5 s por pulsación); el ajuste se recuerda para esa canción.
No se buscan letras de emisoras en directo. Las dos opciones están en el menú de la visualización.

## Biblioteca de música

![La biblioteca en la ventana RadioCast: portadas de los álbumes y el álbum elegido](img/es/library.png)

La biblioteca está en la ventana RadioCast (<kbd>Alt</kbd>+<kbd>R</kbd>). Enseña la música de las carpetas que
elija, por **canción, álbum, artista, género o carpeta**. Solo lee los ficheros: no los mueve, ni los renombra,
ni los cambia, y no usa Internet.

- **Añadir carpetas.** Pulse **+** junto a «Biblioteca», o vaya a Preferencias → Biblioteca. La primera lectura
  se hace en segundo plano, sin parar la música. Después, Kinamp busca cambios la primera vez que abre la ventana
  en cada sesión, y solo lee lo nuevo o modificado. «Buscar cambios en las carpetas», con clic derecho en la
  biblioteca, lo hace en cualquier momento.
- **Buscar.** Escriba palabras del título, el artista, el álbum o el género, en cualquier orden y con o sin tildes.
- **Filas o portadas.** Los dos botones de arriba a la derecha cambian entre lista y cuadrícula de portadas.
- **Abrir y reproducir.** Doble clic en un álbum, artista, género o carpeta para abrirlo, y en una canción para
  reproducirla. <kbd>Retroceso</kbd> vuelve atrás. «Reproducir» con un álbum o varias canciones sustituye a la
  lista de reproducción; «Añadir a lista» las pone al final.
- **Las cabeceras** ordenan las canciones; otro clic invierte el orden y un tercero lo deja como estaba.
- **La ficha de la derecha** enseña la portada y los datos de lo que elija, o de la canción que suena.
- **Clic derecho** para más: ir al álbum o al artista, abrir su carpeta, copiar la ruta, editar las etiquetas o
  quitarla de la biblioteca (no borra nada del disco).
- **Discos desconectados.** Sus canciones siguen en la biblioteca, atenuadas, hasta que vuelva el disco o la
  carpeta de red.

### Buscar en todo

«Buscar en todo», arriba a la izquierda, busca el mismo texto en su música, Spotify, SoundCloud y el catálogo de
radio, y agrupa los resultados. Spotify participa si ha iniciado sesión, y SoundCloud si ha puesto su clave. Sin
ellos busca en su música y en la radio, sin conexión a Internet.

### Etiquetar álbumes enteros

![Etiquetar un álbum: qué pone cada fichero y cómo queda](img/es/tag-album.png)

Elija un álbum, o una de sus canciones, y pulse **Etiquetar álbum**. En «Carpetas», toma la carpeta como álbum:
sirve cuando los ficheros no llevan ninguna etiqueta. Kinamp pide el disco entero a MusicBrainz, Apple Music,
Spotify y SoundCloud (los que tenga disponibles) y compara el número de canciones, sus títulos y sus duraciones.

- **Si todo casa**, guarda los datos y la portada en todos los ficheros.
- **Si algo es dudoso**, no guarda nada: enseña qué pone cada fichero, cómo quedaría y la diferencia de duración.
  Desmarque las canciones que no quiera, elija otra coincidencia con las flechas, o corrija el álbum y el artista
  y pulse «Buscar de nuevo». Después, pulse «Guardar».
- **Qué escribe:** título, artista, artista del álbum, álbum, año, pista, disco (si hay varios) y portada. El
  género solo se rellena si está vacío, y la portada se respeta si todos los ficheros llevan ya la misma.
- **Deshacer** deja como estaban los ficheros de la última tanda. También está en el clic derecho de la
  biblioteca, incluso después de reiniciar Kinamp.
- Puede elegir varios álbumes (hasta 40): se hacen uno detrás de otro.

MusicBrainz necesita su plugin, que viene desactivado (Preferencias → Miscelánea).

## Radio por Internet

![Ventana RadioCast con el directorio de emisoras](img/radio.png)

<kbd>Alt</kbd>+<kbd>R</kbd> abre la ventana de radio, **RadioCast**. El **Directorio** busca en un catálogo
incluido en el programa: más de 62 000 emisoras de 234 países, tomadas de
[Radio Browser](https://www.radio-browser.info) y, para España, también de emisora.org.es. La
búsqueda no hace consultas a Internet.

- **Buscar.** Escriba un nombre o un género y pulse <kbd>Intro</kbd>. El campo «País/región»
  admite códigos («ES», «ES/Valencia», «UK») y nombres («Japón»). Vacío muestra todo el catálogo.
- **Filtros.** Códec, bitrate mínimo y «Ocultar caídas».
- **Orden.** Clic en la cabecera de una columna (nombre, códec, kbps, país, estado) ordena por
  ella; otro clic invierte el orden (▲/▼) y un tercero vuelve al natural (popularidad en el
  directorio, el suyo en favoritos). Listas y favoritos recuerdan cada uno su orden.
- **Desplazarse.** Rueda del ratón, arrastrar la barra de la derecha o clic en ella (una página).
- **Reproducir.** Doble clic, o «Reproducir». «Añadir a lista» la deja en la lista de reproducción.
  El clic derecho en una emisora abre un menú con estas y otras órdenes.
- **Favoritos.** La estrella marca una emisora; se guarda en la carpeta abierta o en una con
  su género. Las carpetas, bajo «Favoritos» a la izquierda, se pueden anidar: con clic derecho
  se crean, renombran (también con doble clic), mueven, suben, bajan o borran (sus emisoras
  pasan a la carpeta superior). Arrastre emisoras a una carpeta para moverlas, o dentro de la
  lista para cambiar su orden; arrastre una carpeta sobre otra para meterla o a su borde para
  colocarla antes o después. «Mover a…», «Subir» y «Bajar» hacen lo mismo sin arrastrar.
- **Comprobar.** Conecta con las emisoras marcadas (o con las primeras 300) e indica cuáles
  responden. «Quitar caídas» limpia los favoritos.
- **Sus emisoras.** Para añadir, corregir u ocultar emisoras, edite `emisoras.json` en la carpeta
  de configuración (mismo formato que el catálogo; `"hidden": true` oculta una).

Kinamp reproduce Icecast y SHOUTcast (con el título de la canción en vivo), HLS (`.m3u8`), listas
`.pls`/`.m3u` y ficheros remotos por HTTP(S); también `mms://` y `rtsp://` (en Linux y macOS
necesitan FFmpeg). Cualquier dirección se abre copiándola y pulsando <kbd>Ctrl</kbd>+<kbd>L</kbd>.

## Spotify

En la ventana RadioCast, **Spotify** enseña sus listas. La primera vez se abre el navegador para iniciar
sesión; después, doble clic en una lista para ver sus pistas y en una pista para escucharla. Escriba algo y
pulse «Buscar en Spotify» para buscar en todo su catálogo. También puede pegar un enlace de
open.spotify.com o un `spotify:…` con <kbd>Ctrl</kbd>+<kbd>L</kbd>. El audio pasa por el
ecualizador y los efectos de Kinamp.

- Hace falta una cuenta **Premium**.
- Kinamp usa librespot, un cliente **no oficial**: Spotify no lo respalda y puede dejar de funcionar.
- No hay Spotify Connect.
- Calidad (Preferencias → Plugins de entrada → Spotify): automática o Vorbis 320. «Cerrar sesión»
  borra las credenciales guardadas.

## SoundCloud

Kinamp muestra datos de SoundCloud, busca en su catálogo y enseña sus listas, pero **no lo reproduce**:
los temas se abren en la web de SoundCloud.

- **Sin clave:** pegue un enlace con <kbd>Ctrl</kbd>+<kbd>L</kbd> para ver su título, autor y portada.
- **Con su propia clave:** en RadioCast, **SoundCloud** enseña sus «me gusta», listas y álbumes.
  Escriba para buscar en el catálogo. Doble clic en una lista para ver sus temas, o en un tema para
  abrirlo.

SoundCloud solo da claves a los suscriptores de **Artist Pro**. Para configurarlo:

1. Cree una aplicación en [soundcloud.com/you/apps](https://soundcloud.com/you/apps) con la dirección
   de retorno (Redirect URI) `http://127.0.0.1:8897/callback`.
2. Copie su Client ID y su Client Secret en Preferencias → Plugins de entrada → SoundCloud.
3. Abra SoundCloud en RadioCast: la primera vez, el navegador le pide iniciar sesión.

> Este plugin está hecho con la documentación oficial de SoundCloud y probado contra un servidor
> simulado, **no con una cuenta real**. Si algo falla,
> [abra una incidencia](https://github.com/k0n1m4k1/Kinamp/issues).

## Radio FM con RTL-SDR

Con un dongle RTL-SDR (sintonizadores R820T, R820T2 o R828D; el E4000 no está soportado), el
**Sintonizador** de la ventana RadioCast sintoniza la FM comercial, en estéreo y con RDS.

![Sintonizador de FM clásico con dial, mando y memorias](img/es/tuner.png)

- **Barrer banda** recorre 87,5–108 MHz y lista las emisoras encontradas con su nombre RDS.
- **Dial.** Pulse o arrastre para sintonizar. Los puntos son las emisoras encontradas, y las luces indican si
  la emisora está sintonizada y en estéreo.
- **Mando.** A la izquierda baja 0,1 MHz y a la derecha lo sube; también con la rueda del ratón. «−0,1» y «+0,1»
  hacen lo mismo, y las flechas dobles saltan a la emisora encontrada anterior o siguiente.
- **Seis memorias.** Pulse una vacía para guardar la emisora que suena, y una guardada para sintonizarla. Con
  clic derecho se cambia o se vacía.
- También puede escribir una frecuencia (`98.4`) y pulsar <kbd>Intro</kbd>.
- Ajustes en Preferencias → Plugins de entrada → Radio FM: ganancia, corrección ppm, desénfasis
  (50 µs en Europa, 75 µs en América), ancho de filtro.

**Windows:** instale el controlador WinUSB con [Zadig](https://zadig.akeo.ie) sobre «Bulk-In,
Interface (Interface 0)». **Linux:** copie `rtl-sdr.rules` (viene en el zip) a
`/etc/udev/rules.d/` y ponga `dvb_usb_rtl28xxu` en la lista negra de módulos (ver `LEEME.txt`).

## Formatos de audio

Kinamp decodifica los formatos habituales sin instalar códecs aparte:

| Formato | Extensiones | Windows | Linux |
|---|---|---|---|
| MP3 | `.mp3` | sí | sí |
| FLAC | `.flac` | sí | sí |
| Ogg Vorbis y Opus | `.ogg`, `.oga`, `.opus` | sí | sí |
| WAV | `.wav`, `.wave` | sí | sí |
| AAC y ALAC | `.m4a`, `.m4b`, `.mp4`, `.aac` | sí | sí |
| WMA (Standard, Pro y Lossless) | `.wma`, `.asf` | sí | no |
| CD de audio | `cdda://`, `.cda` | sí | sí |
| MIDI | `.mid`, `.midi`, `.kar` | sí | sí |
| Módulos tracker | `.mod`, `.xm`, `.s3m`, `.it` | sí | sí |

WMA usa Media Foundation, que es parte de Windows; en las ediciones «N» hace falta el Media Feature
Pack. La versión de macOS abre WMA con el FFmpeg instalado en el Mac y lee los CD de audio del
disco que monta macOS (vea [macOS](#macos-experimental)). Para pasar estos formatos a FLAC
o WAV, vea [Grabación y conversión a disco](#grabación-y-conversión-a-disco).

## CD de audio, MIDI y módulos

- **CD de audio** (Windows y Linux): abra `cdda://` con <kbd>Ctrl</kbd>+<kbd>L</kbd> para cargar
  el disco entero, o `cdda://D/3` (Windows) o `cdda://sr0/3` (Linux) para una pista. Los títulos
  salen del CD-Text (en Windows) o quedan como «Pista N»; para pedirlos a gnudb (CDDB), active «Consultar CDDB (gnudb)» en la
  configuración del plugin (viene desactivado).
- **MIDI** (`.mid`, `.kar`): tres motores, en Preferencias → Plugins de entrada → MIDI: SoundFont
  `.sf2` (elija el fichero ahí mismo), GS Wavetable de Windows o un puerto MIDI del sistema.
- **Módulos** `.mod`, `.xm`, `.s3m`, `.it`.

## Grabación y conversión a disco

- **Grabar mientras suena** (<kbd>Ctrl</kbd>+<kbd>R</kbd>): sigue sonando y guarda una copia de
  cada pista. La ventana principal muestra «REC». Siempre arranca apagado.
- **Convertir sin sonar:** active «Guardar en fichero» en Preferencias → Plugins de salida. Kinamp
  escribe los ficheros más rápido que el tiempo real y muestra el porcentaje.

Formatos: FLAC de 16 o 24 bit y WAV de 16, 24 o 32 bit (coma flotante). Cada pista va a su
fichero «Artista - Título», con sus etiquetas y su portada; la radio, un fichero por emisión. La
carpeta por defecto es `Music/Kinamp`, dentro de su carpeta personal, y se cambia en la configuración de «Guardar en fichero».

## ¿Qué suena? (AudD)

<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> identifica la canción que suena, por ejemplo en una
emisora que no dice el título. Usa el servicio [AudD](https://audd.io): cree su cuenta, copie su
clave y péguela en Preferencias → Miscelánea → AudD → «Configurar…».

Kinamp guarda en memoria los últimos segundos de audio (10 por defecto) y **solo los envía
cuando usted lo pide**. El resultado aparece en un aviso y queda anotado en `identificadas.txt`
(«Ver historial»).

## Scrobbling: Last.fm y ListenBrainz

Dos plugins independientes (Preferencias → Miscelánea) registran lo que escucha: `misc_lastfm`
y `misc_listenbrainz`. Los dos vienen **desactivados**: actívelos y configúrelos por separado. Uno
desactivado o sin credenciales no hace ninguna petición.

- **Last.fm.** Active «Scrobbling: Last.fm», cree su propia clave de API en
  last.fm/api/account/create, escriba la clave y el secreto en la configuración del plugin y pulse
  «Autorizar…»: se abre el navegador para dar permiso. La sesión se guarda en `lastfm/`.
- **ListenBrainz.** Active «Scrobbling: ListenBrainz» y pegue su token de usuario.
- Cada plugin tiene sus propias opciones «Avisar de lo que suena» y «Registrar la radio».
- Si usaba el plugin anterior, `misc_scrobble`, sus claves, la sesión de Last.fm y los envíos
  pendientes pasan solos a los nuevos; cada servicio queda activo si lo estaba y tenía credenciales.
- Se registra una canción cuando dura más de 30 s y se ha escuchado la mitad o 4 minutos. La radio
  solo se registra si activa «Registrar la radio».
- Sin conexión, los registros se guardan y se envían más tarde.

## Editor de etiquetas

<kbd>Alt</kbd>+<kbd>3</kbd> o el menú de la lista. Edita título, artista, artista del álbum, álbum,
año, pista, disco, género, compositor, comentario y portada (JPEG o PNG) de ficheros MP3, FLAC, Ogg,
Opus, M4A y WAV. Solo cambia las etiquetas, nunca el audio.

- **Varias pistas a la vez**: seleccione varias en la lista antes de abrirlo. Los campos iguales en
  todas se muestran; los distintos aparecen vacíos con «(varios valores)». Al guardar solo se
  escriben los campos que haya cambiado, en todas las pistas.
- **La pista que suena** también se puede editar: Kinamp suelta el fichero, lo reescribe y lo
  vuelve a abrir en el mismo punto, sin cortar el sonido.
- **Cambios sin guardar**: si cierra el editor («Cerrar» o ×) con cambios, aparece un aviso en
  rojo y el botón «Cerrar» pasa a «Descartar y cerrar»; pulse «Guardar» o ese botón.
- **Buscar datos y portada**: pulse Apple Music, MusicBrainz, SoundCloud o Spotify para ver
  coincidencias; al elegir una se rellenan los campos y se descarga la portada. **Todos** pregunta a
  la vez a los servicios disponibles, ordena juntos los resultados y completa lo que falte en el que
  elija con lo que sepan los demás de la misma canción y el mismo disco. «Enlace copiado» hace lo
  mismo con el enlace de una canción que haya copiado. Con varias pistas solo se rellenan los datos del
  álbum. Un punto junto al nombre de un campo indica un cambio sin guardar; nada se escribe hasta
  pulsar «Guardar».
  - MusicBrainz necesita el plugin `misc_musicbrainz`, que viene **desactivado** (Preferencias →
    Miscelánea). Las portadas son de Cover Art Archive.
  - Spotify necesita la sesión iniciada, y SoundCloud, su propia clave. Apple Music no pide nada; su
    portada solo se usa si ningún otro servicio tiene la del mismo disco.
- **Lo que ya encontró Info** se aprovecha sin volver a pedirlo: rellena los campos vacíos y la portada
  que falte, y aparece el primero de la lista por si quiere aplicarlo entero.
- **Un álbum entero de una vez:** vea [Etiquetar álbumes enteros](#etiquetar-álbumes-enteros).
- La ventana se agranda desde la esquina inferior derecha (más sitio para las coincidencias).

## Plugins

![Preferencias: la lista de plugins misceláneos](img/es/preferences.png)

Todo lo que Kinamp sabe hacer con el audio está en plugins, que se cargan al arrancar desde la
carpeta `plugins/`. En Preferencias puede **desactivar** los que no use: un plugin desactivado no
se carga y no consume memoria ni CPU. Los menús y atajos que dependen de él desaparecen.

| Tipo | Plugins | Dónde se configuran |
|---|---|---|
| Entrada | MP3, FLAC, Ogg/Opus, WAV, M4A, WMA, MIDI, módulos, HTTP y radio, MMS, RTSP, Spotify, Radio FM, CD de audio | Preferencias → Plugins de entrada |
| Salida | Dispositivo de sonido, acceso directo (Linux), guardar en fichero, sin sonido | Preferencias → Plugins de salida |
| Efectos | Efectos de sonido | Preferencias → Efectos (DSP) |
| Visualización | AVS | Preferencias → Visualización |
| Misceláneos | AudD, Scrobbling: Last.fm, Scrobbling: ListenBrainz, MusicBrainz | Preferencias → Miscelánea (lista como Entrada y Salida: casilla para activar, doble clic para configurar) |

**Salidas.** «Dispositivo de sonido» es la normal: suena por sus altavoces o auriculares. En Windows
tiene tres modos (técnicamente, WASAPI): *Compartido* suena junto a los demás programas y sigue al
dispositivo predeterminado si cambia; *Respuesta rápida* reduce el retardo; *Exclusivo* entrega las
muestras **bit-perfect**, sin mezclar ni remuestrear, mientras los demás programas callan. Los dos
últimos se quedan en el dispositivo que abrieron. En Linux, la salida bit-perfect es «Dispositivo de
sonido, acceso directo» (ALSA). Siempre debe quedar una salida activa.

**Formato de salida** (Preferencias → Plugins de salida). «Canales» reproduce los ficheros de sonido
envolvente (5.1, 7.1…) con sus canales si el dispositivo los admite y, si no, los mezcla a
estéreo; «Estéreo» los mezcla siempre, por ejemplo si su tarjeta dice tener más altavoces de los
que hay. «Dither» añade un ruido mínimo que evita la distorsión cuando el sonido tiene que caber
en menos bits: automático (solo en salidas de 16 bits, y si el sonido ya no cabe exacto), siempre o
nunca.

## Idioma

Preferencias → General → «Idioma»: Automático, Español, English y los paquetes incluidos:
Català, Deutsch, Euskara, Français, Galego, Íslenska, Italiano, Latina, Nederlands, Norsk bokmål, Polski, Português, Română, Русский, Українська, العربية, עברית, हिन्दी, 简体中文 y 日本語. El cambio es inmediato. El chino y el japonés usan una fuente propia del sistema
(Microsoft YaHei / Yu Gothic en Windows, Noto Sans CJK en Linux), que solo se carga mientras ese
idioma está activo; el árabe y el hebreo se dibujan de derecha a izquierda; el hindi muestra los
conjuntos con la virama visible (aún sin motor de formas complejas). Las traducciones se han
hecho con ayuda automática: se agradecen correcciones. Se pueden añadir idiomas sin recompilar con un fichero `lang/<código>.toml` junto al ejecutable o en
la carpeta de configuración; el formato está en
[crates/kinamp-app/lang/README.md](../crates/kinamp-app/lang/README.md).

## Skins

![Kinamp con el skin clásico Ember](img/skin-ember.png)

Kinamp trae un skin propio, vectorial, que se ve nítido a cualquier escala, y admite los **skins
clásicos de Winamp 2** (`.wsz`): cópielos a la carpeta `skins/` (junto al ejecutable o en la de
configuración) y elíjalos en Preferencias → Skins. Hay miles más en el
[Winamp Skin Museum](https://skins.webamp.org/), enlazado desde esa misma página; los skins son
de sus autores (vea [NOTICE.md](../NOTICE.md)).

- **Zoom:** automático, 1×, 2×, 3× o 4×.
- **Suavizar skins clásicos:** escalado Scale2x/3x para pantallas de alta resolución.
- **Color del skin:** tono, saturación y brillo de un skin clásico, como los temas de color de Winamp 5.

## Línea de comandos

`kinamp-cli` reproduce y convierte sin interfaz gráfica:

```
kinamp-cli devices
kinamp-cli info <fichero>...
kinamp-cli play [--device NOMBRE] [--seconds S] [--eq] [--dsp K,K] [--rec] <fichero>...
kinamp-cli render [--format flac16|flac24|wav16|wav24|wavf32] [--dir D] [--eq] [--dsp K,K] <fichero>...
```

`render` convierte a disco tan rápido como decodifica. `--dsp` acepta módulos como
`dsp_koni/reverb,dsp_koni/compressor`. `kinamp` (la interfaz gráfica) acepta ficheros, carpetas y
listas como argumentos.

## Configuración y ficheros

Kinamp guarda su configuración en la primera de estas carpetas que exista o sirva:

1. la indicada en la variable `KINAMP_CONFIG_DIR`;
2. la carpeta del ejecutable, si se puede escribir en ella (modo **portable**);
3. `%APPDATA%\Kinamp` en Windows; `~/.config/kinamp` en Linux y macOS.

Preferencias → General muestra la ruta y tiene un botón para abrirla.

| Fichero o carpeta | Contenido |
|---|---|
| `config.toml` | toda la configuración, incluida la lista de reproducción |
| `radio.toml` | emisoras favoritas y sus carpetas |
| `emisoras.json` | sus emisoras, correcciones y resultados de «Comprobar» |
| `identificadas.txt` | historial de «¿Qué suena?» |
| `letras/` | caché de letras y desfases |
| `skins/`, `lang/` | sus skins y paquetes de idioma |
| `library/` | índice de la biblioteca, portadas en pequeño y la copia para deshacer el último etiquetado de álbumes |
| `info/` | datos completados desde la ventana Info, con sus portadas |
| `spotify/`, `soundcloud/` | sesiones de Spotify y SoundCloud |
| `lastfm/`, `listenbrainz/` | sesión de Last.fm y escuchas pendientes de enviar (`pendientes.tsv`) |
| `sdr/`, `cdaudio/` | emisoras FM encontradas y títulos de CD |
| `logs/` | registro de depuración, si está activado |

Para empezar de cero, cierre Kinamp y borre `config.toml`.

## Privacidad y conexiones

Kinamp no recopila datos. No lleva telemetría, métricas ni cookies, no tiene cuentas propias ni
servidor propio, y no se actualiza solo: las versiones nuevas se descargan a mano desde
[Releases](https://github.com/k0n1m4k1/Kinamp/releases).

Funciona sin conexión a Internet: los ficheros locales, el ecualizador, los efectos, las visualizaciones, los skins, la biblioteca, las letras `.lrc` y la búsqueda en el catálogo de más de 62 000 emisoras no necesitan red.

**Con la configuración de fábrica, Kinamp no hace ninguna petición que usted no haya pedido.**
Todo lo que consulta un servicio en línea viene desactivado. Estas son todas las conexiones que
existen y cuándo se producen:

| Cuándo | Con quién | Qué se envía | De fábrica |
|---|---|---|---|
| Al reproducir una URL, una emisora o una lista remota | solo el servidor de esa dirección | la petición del flujo | solo si usted la abre |
| Al pulsar «Comprobar» en RadioCast | las emisoras marcadas (o las 300 primeras) | una petición a cada una | solo si lo pulsa |
| Al pulsar «MusicBrainz» en el editor de etiquetas, y al elegir una coincidencia | [MusicBrainz](https://musicbrainz.org) y [Cover Art Archive](https://coverartarchive.org) | título, artista y álbum escritos en el editor (con varias pistas, solo artista y álbum); al elegir, el identificador del lanzamiento | **desactivado** (plugin `misc_musicbrainz`); después, solo al pulsar |
| Al cambiar de canción, también en la radio, si activó la búsqueda en línea y no hay `.lrc`, letra en las etiquetas ni copia en caché | [LRCLIB](https://lrclib.net) | título, artista, álbum y duración | **desactivado**; se activa en Preferencias → Reproducción o en el menú de la visualización → «Buscar letras en LRCLIB (Internet)» |
| Al cambiar de canción, también en la radio, si activó «Completar datos y portada con» y falta algo | el servicio elegido: Apple, MusicBrainz (y Cover Art Archive), SoundCloud o Spotify | título y artista; a MusicBrainz, también álbum, duración e ISRC; después, el identificador de la coincidencia | **desactivado**; se activa en Preferencias → Reproducción |
| Al abrir un CD de audio que no esté ya en caché, si activó la consulta | [gnudb](https://gnudb.org) (CDDB) | el identificador del disco | **desactivado**; se activa en Preferencias → Plugins de entrada → CD de audio → «Consultar CDDB (gnudb)» |
| Al pulsar «¿Qué suena?» | [AudD](https://audd.io), con su clave | los últimos segundos de audio (10 por defecto) | **inactivo** hasta que escriba su clave |
| Al escuchar un tema, si activó y autorizó el scrobbling en Last.fm | [Last.fm](https://www.last.fm), con su clave de API y su cuenta | artista, título, álbum, duración y hora | **desactivado**; se activa en Preferencias → Miscelánea → «Scrobbling: Last.fm» (y «Autorizar…») |
| Al escuchar un tema, si activó el scrobbling en ListenBrainz | [ListenBrainz](https://listenbrainz.org), con su token | artista, título, álbum, duración y hora | **desactivado**; se activa en Preferencias → Miscelánea → «Scrobbling: ListenBrainz» (y su token) |
| Al elegir Spotify o SoundCloud (o un enlace copiado) en el editor de etiquetas o en «Completar datos» | ese servicio, con su sesión o su clave | título y artista (con varias pistas, artista y álbum); al elegir, el identificador de la pista | **inactivo** hasta que inicie sesión o ponga su clave; los enlaces de SoundCloud no piden ninguna |
| Al elegir Apple Music (o «Todos») en el editor de etiquetas o en «Completar datos», o pulsar su icono en la ventana Info | Apple (itunes.apple.com y su servidor de imágenes) | título y artista; al elegir, el identificador de la canción | solo al pulsar |
| Al pulsar «Etiquetar álbum» o «Buscar de nuevo» en la biblioteca | [MusicBrainz](https://musicbrainz.org) y [Cover Art Archive](https://coverartarchive.org) (si su plugin está activo), Apple, y Spotify y SoundCloud (si ha iniciado sesión o puesto su clave) | álbum y artista; después, el identificador de las coincidencias | solo al pulsar |
| Al usar «Buscar en todo», o buscar en Spotify o SoundCloud | Spotify y SoundCloud, con su sesión o su clave | el texto que escriba | solo al pulsar, y solo si ha iniciado sesión o puesto su clave |
| Al elegir MusicBrainz en «Completar datos», en la ventana Info | [MusicBrainz](https://musicbrainz.org) y, si no hay portada, [Cover Art Archive](https://coverartarchive.org) | título, artista, álbum, duración e ISRC | **desactivado** (plugin `misc_musicbrainz`); después, solo al pulsar |
| Al pulsar «Buscar letra» u «Otra letra…» en la ventana Info | [LRCLIB](https://lrclib.net) | título, artista, álbum y duración | solo si lo pulsa |
| Al usar Spotify, también al abrir la pestaña Artista de una de sus pistas | Spotify, con su cuenta Premium | lo que requiere su servicio | **inactivo** hasta que inicie sesión |
| Al añadir un enlace de SoundCloud o usar su vista en RadioCast | [SoundCloud](https://soundcloud.com) | el enlace o el texto buscado y, si los configuró, su clave y su sesión | solo si lo usa |
| Al buscar unos auriculares en Preferencias → Ecualizador, y al elegir un modelo | GitHub (raw.githubusercontent.com), donde está AutoEq | la petición de la lista y la del fichero del modelo elegido; lo que escribe no se envía | solo si lo pulsa |
| Al pulsar un enlace (repositorio en «Acerca de», más skins en Preferencias → Skins) | se abre su navegador | nada desde Kinamp | solo si lo pulsa |

- **La biblioteca no usa Internet:** lee sus ficheros y guarda su índice en la carpeta de configuración.
- **Buscar emisoras no usa Internet:** el directorio de RadioCast busca en el catálogo incluido.
- Las letras y los títulos de CD se guardan en la carpeta de configuración y no se vuelven a pedir.
- Todas las peticiones se identifican como `Kinamp/<versión>`, un nombre genérico, sin
  identificadores suyos ni de su equipo. El servidor ve, como en cualquier conexión, su dirección IP.
- Un plugin desactivado no se carga, así que no puede conectarse a nada.
- La instancia única usa un puerto local (`127.0.0.1`), que no sale del equipo.
- El registro de depuración, si lo activa, se queda en `logs/`; nadie lo recibe si usted no lo envía.

## Variables de entorno

| Variable | Efecto |
|---|---|
| `KINAMP_CONFIG_DIR` | carpeta de configuración alternativa |
| `KINAMP_PLUGIN_DIR` | carpeta de plugins |
| `KINAMP_DATA_DIR` | carpeta `data/` del catálogo de emisoras |
| `KINAMP_LANG` | fuerza el idioma (`es`, `en` o un paquete) sin guardarlo |
| `KINAMP_SOUNDFONT` | SoundFont `.sf2` para MIDI |
| `KINAMP_FFMPEG` | ruta de FFmpeg para `mms://` y `rtsp://` |
| `KINAMP_NO_INTRO` | no reproduce la intro del primer arranque |

## Solución de problemas

**Windows avisa de que el programa no es de confianza.** Los ejecutables aún no llevan firma de
código, así que SmartScreen muestra «Windows protegió su PC» (pulse «Más información» → «Ejecutar
de todas formas») y Microsoft Defender puede dar un falso positivo. Descargue Kinamp solo desde
[Releases](https://github.com/k0n1m4k1/Kinamp/releases) y, si quiere comprobarlo, compare el zip
con `SHA256SUMS.txt` o verifique su procedencia con `gh attestation verify <zip> --repo k0n1m4k1/Kinamp`.

**«Plugin rechazado» o falta un formato.** Kinamp solo carga plugins compilados con su misma
versión y con el mismo compilador (comprobación de ABI). Use siempre los de la carpeta `plugins/`
del mismo zip; no mezcle plugins de versiones distintas.

**No suena nada.** Compruebe la salida activa y el dispositivo en Preferencias → Plugins de
salida. Si la salida activa es «Guardar en fichero», Kinamp convierte a disco y no suena. Un atajo que
responde «PLUGIN DESACTIVADO» indica que su plugin está desactivado en Preferencias. Si el
dispositivo falla mientras suena (auriculares desconectados, otro dispositivo o formato elegido en
el sistema), Kinamp vuelve a abrir la salida y sigue donde iba; si el dispositivo sigue sin
responder, muestra el error, y al pulsar Reproducir lo intenta de nuevo.

**La visualización dice que no está disponible.** Necesita Vulkan: actualice el driver de la GPU
(en Linux, `mesa-vulkan-drivers` o el driver del fabricante; en macOS, `brew install molten-vk`).
El audio no se ve afectado.

**Las emisoras HTTPS dan error en un equipo antiguo.** El cifrado necesita una CPU x86-64 con
AVX2, ADX y BMI2 (aproximadamente de 2014 en adelante) o ARM de 64 bit. Las emisoras HTTP funcionan.

**Linux: no pega la URL, o no abre `mms://`/`rtsp://`, o el MIDI no suena.** Instale
`wl-clipboard` o `xclip`, `ffmpeg` y un SoundFont (`fluid-soundfont-gm`), respectivamente.

**El RTL-SDR no se abre.** Windows: falta el controlador WinUSB (Zadig). Linux: falta la regla
udev o el módulo `dvb_usb_rtl28xxu` lo tiene ocupado. Ciérrelo en otros programas.

**Spotify no inicia sesión o no suena.** Solo funciona con cuentas Premium, y Spotify puede negar
el acceso a clientes no oficiales.

**Para informar de un fallo.** Active Preferencias → General → «Registro de depuración»,
reproduzca el problema y adjunte el fichero de `logs/` (la ruta de su carpeta personal aparece
sustituida por `~`) a una incidencia en [GitHub](https://github.com/k0n1m4k1/Kinamp/issues).
