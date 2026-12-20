# Avisos: terceros, datos y marcas

*English summary: Kinamp's own code is licensed under the GNU AGPL, version 3 or later (see
[LICENSE](LICENSE)). This file credits the third-party code, skins and data that ship with it,
which keep their own licenses, and states the origin and ownership of the trademarks mentioned in
the documentation. Kinamp is a European, free and open-source project, not affiliated with any of
them. **WINAMP and NULLSOFT** (names and logos) are trademarks of their owner, currently the
Winamp group of Llama Group SA (Belgium); Kinamp is not Winamp, is not endorsed by its owners,
and only mentions Winamp to describe compatibility with its classic skins and plugins.*

Kinamp es un proyecto europeo (España), gratuito y de código abierto. Su código propio se
distribuye bajo la [GNU Affero General Public License](LICENSE), versión 3 o posterior
(`AGPL-3.0-or-later`). Lo que sigue no es código de Kinamp o no es obra de su autor: conserva su
propia licencia y sus propios derechos.

## Código de terceros

| Qué | Origen | Licencia |
|---|---|---|
| Bibliotecas de Rust (crates) | [crates.io](https://crates.io); la lista exacta de cada versión va en `THIRD-PARTY-LICENSES.txt`, dentro de cada zip (la genera `tools/dist.py` con `cargo tree`) | MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode-3.0 y similares |
| `third_party/opus-decoder` 0.1.1 | <https://github.com/TadeuszWolfGang/Rusopus>, copia modificada: cambios en su `KINAMP_PATCHES.md` | MIT o Apache-2.0 |
| `third_party/librespot-core` 0.8.0 | <https://github.com/librespot-org/librespot>, copia modificada: cambios en su `KINAMP_PATCHES.md` | MIT |
| `tools/spotify-probe/vendor/librespot-core` 0.8.0 | ídem (prototipo; no va en los zips) | MIT |
| MoltenVK (`libMoltenVK.dylib`; solo macOS, para la visualización AVS) | <https://github.com/KhronosGroup/MoltenVK>, © The Brenwill Workshop Ltd. y colaboradores. No está en el repositorio: se usa la instalada en el sistema o, si un zip de macOS la incluye, va sin modificar en `plugins/` con su licencia (`MoltenVK-LICENSE.txt`) | Apache-2.0 |

Las bibliotecas MPL-2.0 se usan sin modificar. Varios efectos son implementaciones propias de
algoritmos publicados por otros: crossfeed (Boris Mikhaylov), reverb de placa (Jon
Dattorro, 1997), escalado Scale2x (Andrea Mazzoleni), curvas ISO 226:2003 y medida EBU R128.
La reverb de placa y el efecto de casete, vinilo y cinta proceden de
[KoniSynth](https://konisynth.es/), del mismo autor y con la misma licencia.
Los efectos de la visualización AVS son originales, no adaptaciones de presets de AVS o MilkDrop.

## Skins

Los skins `.wsz` de la carpeta `skins/` **no están bajo la licencia de Kinamp**. Son obra de sus
autores, que conservan sus derechos; los créditos van dentro de cada fichero. Se incluyen como
muestra del formato clásico de Winamp 2, tal y como circulan desde hace años en archivos públicos.

- `base-2.91.wsz` es el skin por defecto de Winamp 2.91 (Nullsoft).
- `Ember.wsz` es original de este proyecto y se publica bajo CC0 1.0.
- Los nombres y logotipos de aparatos que reproducen algunos skins pertenecen a sus fabricantes.

Hay miles más en el [Winamp Skin Museum](https://skins.webamp.org/). Si es autor de uno de los
skins incluidos y prefiere que se retire, abra una incidencia en
<https://github.com/k0n1m4k1/Kinamp/issues>.

## Música de la intro

`assets/intro.mp3`, que suena en el primer arranque, es del autor de Kinamp, que tiene sus
derechos, y se distribuye junto al programa con su permiso. *The intro music
(`assets/intro.mp3`) belongs to Kinamp's author, who holds its rights, and ships with Kinamp
with their permission.*

## Datos

| Qué | Origen |
|---|---|
| Catálogo de emisoras (`data/emisoras/*.json`, `tools/radio_browser/out/`) | [Radio Browser](https://www.radio-browser.info), directorio comunitario y abierto de emisoras de radio |
| Emisoras de España (`data/emisoras/ES.json`, `tools/radio_es/out/`) | además, [emisora.org.es](https://emisora.org.es), con los flujos comprobados uno a uno |
| Correcciones de auriculares (no van en los zips: se descargan al buscarlas) | [AutoEq](https://github.com/jaakkopasanen/AutoEq), de Jaakko Pasanen y quienes hicieron las medidas; licencia MIT |

El catálogo contiene nombres, etiquetas y direcciones públicas de emisión. Kinamp no aloja ni
retransmite ninguna emisora: se conecta a la dirección que publica cada una. Los nombres, los
logotipos y los contenidos son de sus emisoras.

Servicios en línea que Kinamp puede consultar, cada uno con sus propias condiciones:
[LRCLIB](https://lrclib.net) (letras), [gnudb](https://gnudb.org) (títulos de CD),
[MusicBrainz](https://musicbrainz.org) y [Cover Art Archive](https://coverartarchive.org) (datos y
portadas), Apple Music (iTunes Search API), SoundCloud, Spotify, [AudD](https://audd.io),
[Last.fm](https://www.last.fm) y [ListenBrainz](https://listenbrainz.org). Los datos y las portadas que
devuelven son de sus titulares. El manual detalla [qué se envía y cuándo](docs/manual.es.md#privacidad-y-conexiones).

## Marcas

Las marcas se citan solo para describir compatibilidad o para comparar funciones. Kinamp no
está afiliado a ninguno de sus titulares, ni patrocinado o avalado por ellos. En particular,
**Kinamp no es Winamp ni un producto de Nullsoft**: es un homenaje sin ánimo de lucro (no se vende,
no lleva publicidad ni genera ingresos), no usa sus logotipos ni su código, y cita
Winamp para indicar que lee sus skins clásicos (`.wsz`) y sus formatos de visualización.

| Marca | Origen y titular |
|---|---|
| **WINAMP** (nombre y logotipos) | reproductor creado por Nullsoft (EE. UU., 1997); marca de Winamp Group SA, del grupo Llama Group (Bruselas, Bélgica) |
| **NULLSOFT** (nombre y logotipo) | empresa creadora de Winamp (1997), comprada por AOL en 1999; la marca pasó con Winamp a Radionomy (2014) y hoy es del grupo Llama Group |
| SHOUTcast | sistema de emisión por Internet creado por Nullsoft (1998); marca de su titular actual (shoutcast.com) |
| AVS, MilkDrop | visualizadores de Winamp, de Nullsoft; MilkDrop es obra de Ryan Geiss |
| Icecast, Ogg, Vorbis, Opus, FLAC | proyectos de la Xiph.Org Foundation (EE. UU.) |
| Spotify, Spotify Premium | Spotify AB (Suecia) |
| SoundCloud | SoundCloud Global Limited & Co. KG (Alemania) |
| YouTube, YouTube Music | Google LLC (EE. UU.) |
| Apple Music, iTunes | Apple Inc. (EE. UU.) |
| Amazon Music | Amazon.com, Inc. (EE. UU.) |
| Last.fm | Last.fm Ltd. (Reino Unido) |
| Libre.fm | proyecto GNU FM y su comunidad |
| ListenBrainz, MusicBrainz | MetaBrainz Foundation (EE. UU.) |
| Cover Art Archive | proyecto conjunto de MetaBrainz Foundation e Internet Archive (EE. UU.) |
| AudD | AudD, LLC (EE. UU.) |
| Pandora, Plex, Navidrome | sus respectivos titulares; solo se citan al comparar |
| LRCLIB, Radio Browser, gnudb, AutoEq, Equalizer APO, Butterchurn | proyectos de sus respectivas comunidades y autores |
| Windows, WASAPI, WinUSB, GS Wavetable Synth, Media Foundation, SmartScreen, Microsoft Defender, WMA | Microsoft Corporation (EE. UU.) |
| macOS, Mac, iOS, Core Audio, Metal, ALAC | Apple Inc. (EE. UU.) |
| Linux | Linus Torvalds |
| ALSA, PipeWire, Wayland, X.Org, Wine, FFmpeg, Zadig | sus respectivos proyectos y autores |
| Ubuntu | Canonical Ltd. (Reino Unido) |
| Vulkan, MoltenVK | The Khronos Group Inc. |
| Rust, Cargo | Rust Foundation |
| GitHub | GitHub, Inc. (EE. UU.) |
| Electron | OpenJS Foundation |
| Chromium, Android | Google LLC (EE. UU.) |
| Intel, Intel Core | Intel Corporation (EE. UU.) |
| foobar2000 | Peter Pawłowski |
| VLC | VideoLAN (Francia) |
| Audacious, AIMP, Soranix | sus respectivos autores |
| RTL-SDR | nombre de uso común para los receptores basados en el chip RTL2832U de Realtek Semiconductor Corp. (Taiwán) |

Los iconos de los servicios que se ven en el programa y en la web son dibujos propios que los
identifican, no sus logotipos oficiales; los colores recuerdan a los de cada marca.

Algunas capturas de la web y de la documentación muestran portadas de discos, títulos y nombres de
artistas reales, tal y como los enseña el programa al sonar una emisora o consultar un servicio. Son de
sus artistas y discográficas, y aparecen solo para ilustrar esa función; Kinamp no distribuye
portadas. *Album covers, titles and artist names shown in some screenshots belong to their artists
and labels.*

«RadioCast» es el nombre de la ventana de radio de Kinamp. Cualquier otra marca citada
pertenece a su titular. Si falta una atribución o alguna no es correcta, se corrige: abra una
incidencia en <https://github.com/k0n1m4k1/Kinamp/issues>.
