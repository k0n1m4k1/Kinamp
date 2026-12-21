# Kinamp

[![CI](https://github.com/k0n1m4k1/Kinamp/actions/workflows/ci.yml/badge.svg)](https://github.com/k0n1m4k1/Kinamp/actions/workflows/ci.yml)
[![Release](https://github.com/k0n1m4k1/Kinamp/actions/workflows/release.yml/badge.svg)](https://github.com/k0n1m4k1/Kinamp/actions/workflows/release.yml)
[![Pages](https://github.com/k0n1m4k1/Kinamp/actions/workflows/pages.yml/badge.svg)](https://kinamp.es/)
[![Latest release](https://img.shields.io/github/v/release/k0n1m4k1/Kinamp?label=release)](https://github.com/k0n1m4k1/Kinamp/releases/latest)
[![License](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue)](#license)

**English** · [Castellano](README.es.md)

**[Website](https://kinamp.es/)** · **[Manual](docs/manual.md)** ·
**[Downloads](https://github.com/k0n1m4k1/Kinamp/releases/latest)** ·
[Technical notes (Spanish)](docs/tecnico.md) · [Notices and trademarks (Spanish)](NOTICE.md)

**A native audio player written in Rust, with the look and the skins of classic Winamp.** A
parametric FIR equalizer, GPU visualizations, synced lyrics, a music library that tags whole albums
for you, Internet radio with more than 62,000 stations, Spotify, FM radio with an RTL-SDR dongle, and a plugin system where what you do not use
is not loaded. Free software, for **Windows** and **Linux**; **macOS** is experimental.

![Kinamp: main window, equalizer, playlist and AVS visualization](docs/img/hero.png)

> **A tribute to Winamp.** Kinamp exists because of [Winamp](https://www.winamp.com), the player
> Nullsoft released in 1997 that defined how a generation listened to music on the PC through the
> late '90s and the 2000s: skins, the equalizer, the playlist, AVS and MilkDrop, SHOUTcast. Kinamp
> pays homage to that design and keeps its classic skins alive, with a new engine written from
> scratch. It is an independent, non-commercial project, made out of love for that player: free
> software, with no ads, no paid tiers and no revenue of any kind. It contains no Winamp code or
> logos and is not affiliated
> with or endorsed by its owners. **WINAMP** and **NULLSOFT** are trademarks of their owner, today
> the Winamp group of Llama Group SA (Belgium); see [NOTICE.md](NOTICE.md#marcas).

## Native, private and no installation

**A native player with its own audio engine.** Kinamp is not an interface that runs a browser
behind the scenes (Electron/Chromium) to play music. It has its own engine and its own sound
chain (decoding, FIR equalizer, effects and limiter), written in Rust and compiled to native
code. That choice shows in what it uses: while playing, with its windows on screen, it takes
about **53 MB of memory** and less than **4 % of one core** ([measured figures](#resource-use)).

**Private by design.** Kinamp collects no data. It has no telemetry, no metrics and no cookies,
and it does not update itself. Out of the box it makes no request you have not asked for: it only
connects when you play an address or a station, click a link or turn on an online feature. The
ones that query a service (lyrics on LRCLIB, automatic details and covers, CD titles on gnudb, identifying a song, scrobbling)
are off by default, and no request carries an identifier of you or your computer. It works offline: local files, the equalizer, effects, visualizations, skins, the music library, `.lrc` lyrics and searching the bundled catalogue of over 62,000 stations need no network. The manual
lists [every connection, what it sends and how it is enabled](docs/manual.md#privacy-and-connections).

**No installation.** Kinamp is portable: unzip it and run it, from a USB stick too, with no
administrator rights, no services and no scheduled tasks. It keeps its settings in its own
folder (or in the user's settings folder, if its own is not writable) and does not touch the
Windows registry unless you ask it to associate itself with audio files, which the same button
undoes. Uninstalling it is deleting the folder:
[details in the manual](docs/manual.md#uninstalling).

## Why Kinamp

- **The Winamp you remember.** It loads classic Winamp 2 `.wsz` skins, with docking windows,
  compact mode and the Z X C V B keys. It also ships its own vector skin, sharp at any zoom.
- **Careful, measured sound.** Without the equalizer the path is bit-exact. The equalizer is a
  linear- or minimum-phase FIR with up to 131,071 taps (with 65,535, 0.012 dB error against the
  analog prototype); there are bit-perfect outputs (WASAPI exclusive, ALSA direct), gapless
  playback, crossfade and volume matching (ReplayGain 2.0, or continuous for radio). The figures come from the tests:
  [technical notes](docs/tecnico.md).
- **Everything is a plugin, and disabled ones cost nothing.** Formats, outputs, effects,
  visualization and services are libraries loaded at startup. A plugin disabled in Preferences is
  not loaded: no memory, no CPU.
- **The visualization cannot take the music down.** The 28 AVS effects are drawn with Vulkan in a
  separate process; if the driver fails, audio keeps playing.
- **In your language.** 22 languages, from Catalan, Basque and Galician to Icelandic, Ukrainian,
  Hindi, Japanese and even Latin, with Arabic and Hebrew drawn right to left. The change is
  instant, and a new language is a text file: no recompiling.
- **Free software.** Open source under the AGPL: you can read it, build it and change it.

## Features

| | |
|---|---|
| **Formats** | MP3, FLAC, Ogg Vorbis, Opus, WAV, M4A/MP4 (AAC, ALAC), AAC, WMA (Windows), MIDI (SoundFont, GS Wavetable or a MIDI port), MOD/XM/S3M/IT modules and audio CDs |
| **Skins** | classic Winamp 2 (`.wsz`) and its own vector skin; 1×–4× zoom, Scale2x/3x smoothing and colour tint. Thousands more at the [Winamp Skin Museum](https://skins.webamp.org/) |
| **Equalizer** | 10 quick bands and a parametric editor (peak, shelves, high/low-pass, notch, band-pass), linear or minimum phase, presets, ISO 226 loudness and headphone correction with [AutoEq](https://github.com/jaakkopasanen/AutoEq) measurements |
| **Effects (DSP)** | crossfeed, stereo width, compressor, plate and hall reverb, bass enhancer, exciter and cassette, vinyl or tape sound, in a reorderable chain with a configurable final limiter |
| **AVS visualization** | 28 GPU effects (Vulkan) that follow the tempo, ten of them in the MilkDrop style; dockable window and full screen |
| **Synced lyrics** | over the visualization, from `.lrc` files or tags, offline; optionally from [LRCLIB](https://lrclib.net) |
| **Music library** | your folders by song, album, artist, genre or folder, as rows or a grid of covers; searches every word in any order, keeps drives that are offline and never changes your files |
| **Album tagging** | finds the whole album on MusicBrainz, Apple Music, Spotify and SoundCloud, compares titles and lengths and fills in every song and the cover; anything doubtful is shown first, and it can be undone |
| **Search everywhere** | one search through your music, Spotify, SoundCloud and the radio |
| **Internet radio** | the RadioCast window, with a built-in catalog of 62,094 stations from 234 countries ([Radio Browser](https://www.radio-browser.info)), offline search, favorites and checking; Icecast, SHOUTcast, HLS, MMS and RTSP |
| **Spotify** | your playlists, catalog search and links with a Premium account (librespot, an unofficial client), through the equalizer and effects |
| **SoundCloud** | details, search and your playlists with your own API key (Artist Pro); tracks open on its website |
| **Info window** | cover, full details with their source, synced lyrics and artist; on request, or automatically on song change if you turn it on (radio included), completes them from Apple Music, MusicBrainz, SoundCloud or Spotify; opens the song on Spotify, YouTube Music, Apple Music, Amazon Music, SoundCloud or YouTube |
| **FM radio** | a vintage tuner with a dial, knob and six presets for an RTL-SDR dongle: stereo, RDS and band scan |
| **Recording** | records what is playing or converts to disk as FLAC or WAV, one file per track with tags and cover |
| **What's playing?** | identifies the song on a station with [AudD](https://audd.io) (with your key) |
| **Scrobbling** | Last.fm and ListenBrainz, with an offline queue |
| **Also** | tag and cover editor, BPM detection, system media controls (SMTC, MPRIS), track change notification, tray and taskbar integration on Windows, `kinamp-cli` |
| **Languages** | 22: Spanish, English, Catalan, Basque, Galician, French, German, Italian, Portuguese, Dutch, Polish, Romanian, Norwegian, Icelandic, Latin, Russian, Ukrainian, Arabic, Hebrew, Hindi, Chinese and Japanese; more as packs, without recompiling |

Everything is explained in the **[manual](docs/manual.md)**.

## Screenshots

| | |
|---|---|
| ![Music library: album covers](docs/img/library.png) | ![Tagging a whole album](docs/img/tag-album.png) |
| Music library: albums, with the details of the one selected | Tagging a whole album: what each file says and what it will become |
| ![Player, equalizer, playlist, Info and AVS windows](docs/img/info.png) | ![Radio station directory](docs/img/radio.png) |
| The Info window completes the song a station is playing, with its cover | Internet radio: the built-in catalog, with the song on air |
| ![Vintage FM tuner](docs/img/tuner.png) | ![Four effects of the AVS visualization](docs/img/avs-effects.jpg) |
| FM tuner for an RTL-SDR dongle | AVS visualization: Highway, Nebula, Glass marble and Seabed |
| ![Parametric equalizer editor](docs/img/eq-editor.png) | ![Classic Ember skin](docs/img/skin-ember.png) |
| Parametric equalizer editor | A classic `.wsz` skin (Ember, included, CC0) |
| ![Highway visualization with the bull pendant](docs/img/avs-road.jpg) | ![Preferences: plugins list](docs/img/preferences.png) |
| Highway: day, sunset and night from the system clock, with the bull pendant | Preferences: every plugin can be turned off |

## Comparison

What each player offers according to its official website or README, checked on 2026-12-16.
**"—" means the page consulted does not mention it, not that the program lacks it**: several of
them add features through components or plugins. The Kinamp column comes from this repository.

| | Kinamp | [foobar2000](https://www.foobar2000.org) | [VLC](https://www.videolan.org/vlc/features.html) | [Audacious](https://audacious-media-player.org) | [AIMP](https://www.aimp.ru/?do=features) | [Soranix](https://github.com/mixooo/Soranix) |
|---|---|---|---|---|---|---|
| License | open source (AGPL-3.0) | freeware | open source | open source | free | open source (MIT) |
| Technology | native (Rust), own audio engine | — | — | — | — | Electron (Chromium) |
| Systems | Windows, Linux; macOS experimental | Windows, macOS, Android, iOS | Windows, macOS, Linux, Android, iOS | Linux, BSD, macOS, Windows | Windows (Linux through Wine) | Windows; macOS and Linux as test builds |
| Classic Winamp skins (`.wsz`) | yes | — | own skins (`.vlt`; not on macOS) | yes | own skins | yes |
| Gapless and ReplayGain | yes | yes | — | — | — | — |
| Equalizer | parametric FIR, linear or minimum phase | — | — | — | 20 bands | 10 bands |
| Internet radio | built-in catalog of 62,094 stations, offline search | — | network streams (HTTP, MMS…) | Internet streams | yes, and capture to file | Radio Browser, online search |
| Lyrics | synced (`.lrc`, tags, LRCLIB) | — | — | yes (plugin) | — | synced (`.lrc`, LRCLIB) |
| Music library | by song, album, artist, genre or folder, offline | — | — | yes | yes | by song, album, artist or folder |
| Tag editing | yes, with online lookup; whole albums at once, with undo | yes | — | — | yes, from the file name | — |
| Song details from online services | Apple Music, MusicBrainz, Spotify and SoundCloud, also for songs on the radio | — | — | — | — | artist page (MusicBrainz, Wikipedia) |
| One search across your library, services and radio | yes | — | — | — | — | — |
| Sound effects | plate and room reverb, cassette, vinyl, tape, crossfeed, compressor… | yes | audio filters | yes | reverb, flanger, chorus, echo, pitch… | — |
| Headphone correction (AutoEq) | yes | — | — | — | — | — |
| Recording and converting | records what plays; converts to FLAC or WAV | rips CDs and converts | — | — | captures radio, rips CDs and converts | downloads to M4A or MP3 |
| Audio CD, MIDI and tracker modules | yes | audio CD | yes | audio CD | yes | — |
| Interface languages | 14 | — | yes | yes | several | 5 |
| Scrobbling | Last.fm, ListenBrainz | — | — | — | Last.fm, Libre.fm, ListenBrainz | Last.fm |
| Plugins | yes; disabled ones are not loaded | yes (components) | yes (extensions) | yes | yes | — |
| Visualization | 28 GPU effects (Vulkan), in a separate process | — | — | — | — | MilkDrop (Butterchurn) and 17 looks |
| Spotify | yes, Premium account (unofficial client) | — | — | — | — | yes, Premium or free |
| Other online music services | SoundCloud: search and your playlists with your own key; it plays on its website | — | — | — | — | YouTube Music, SoundCloud, Pandora, Plex, Navidrome |
| FM radio with RTL-SDR | yes | — | — | — | — | — |
| Telemetry and updates | no telemetry, no automatic updates | no telemetry | — | — | — | no server of its own; checks for updates twice a day and asks before installing |

What Kinamp does **not** do: it does not play video, it does not play YouTube Music or SoundCloud
(it opens them on their websites), it has no personal servers such as Plex or Navidrome, there is
no mobile version, and the macOS build has not been tested on a real Mac.

### Resource use

Measured by us on the same machine (Windows 11, Intel Core Ultra 9 288V), playing a local file
for 20 s per scenario. CPU is the percentage of **one** core.

| Playing | Kinamp 1.0.0 | Soranix 1.0.347 |
|---|---|---|
| With its windows visible | **3.89 %** · **52.7 MB** | 21.0 % · 514 MB |
| Minimized | **2.03 %** · **52.7 MB** | 6.8 % · 440 MB |

To read the table fairly:

- **The method is not identical.** Kinamp was measured on 2026-12-14 with the null audio output
  (`out_null`), that is, without delivering sound to the device; Soranix around 2026-12-12, in
  portable mode and actually sounding. The null output spares Kinamp some work we did not
  measure, so take the figures as an order of magnitude, not to the decimal.
- **What is added up.** For Kinamp, the CPU of the `kinamp` process plus its visualization
  process, and the private memory of `kinamp`. For Soranix, all of its processes, with the
  private working set.
- **What Soranix states.** Its README gives about 0.5 % of one core when minimized and about
  260 MB with local files. Our measurement of its main process alone, minimized, was 0.9 %; the
  rest belongs to the other processes of the embedded browser.
- **They are different kinds of program.** Soranix brings together online music services that
  Kinamp does not have, and delivers them on an embedded browser. Kinamp is a native player: the
  difference comes from design, not from care.

Other Kinamp figures from the same session: paused, 0.78 %; stopped, 0.08 % and 43.1 MB; with
the AVS visualization, 6.39 % and 57.6 MB playing and 0.31 % paused; with a 500-track playlist
with a 650 KB cover, 55.6 MB. No other player in the comparison was measured.

## Download

The zips for each version are in **[Releases](https://github.com/k0n1m4k1/Kinamp/releases/latest)**:

| System | File |
|---|---|
| Windows 10/11 x64 | `Kinamp-<version>-win-x64.zip` |
| Linux x64 (Ubuntu 24.04 or similar) | `Kinamp-<version>-linux-x64.zip` |
| macOS, Apple Silicon (experimental, untested) | `Kinamp-<version>-macos-arm64.zip` |
| macOS, Intel (experimental, untested) | `Kinamp-<version>-macos-x64.zip` |

Unzip and run `kinamp`. The binaries are not code-signed: on Windows, SmartScreen may warn the
first time ("More info" → "Run anyway"). Each release includes `SHA256SUMS.txt` and a provenance
attestation (`gh attestation verify <zip> --repo k0n1m4k1/Kinamp`). The macOS build does not
include the AVS visualization or audio CDs. More details in the
[manual](docs/manual.md#installation).

## Building

You need **Rust 1.85 or later** (edition 2024); it is tested with Rust 1.100.1. The executable
and the plugins must be built together, with the same compiler (they share an ABI).

**Windows 10/11**

1. [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the "Desktop
   development with C++" workload (MSVC and the Windows SDK).
2. [rustup](https://rustup.rs) with the `stable-msvc` toolchain.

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

**Commands**

```bash
cargo build --workspace --release     # executable and plugins in target/release
cargo test --workspace --release      # tests
python tools/dist.py                  # distribution zip in dist/ (python3 on Linux and macOS)
python tools/build_site.py _site      # the Pages site (landing page and manual as HTML)
```

`target/release/kinamp` loads the plugins from its own folder. Some tests read files from
`testdata/gen`, which is not in the repository: locally they fail without that folder, and
continuous integration skips them (the list is in
[`.github/workflows/ci.yml`](.github/workflows/ci.yml)).

## Contributing

| Branch | Purpose |
|---|---|
| `develop` | day-to-day work. Pull requests target `develop` |
| `main` | what is published. It receives `develop` when changes are ready; the website is built from it |

- Continuous integration builds and tests on Windows, Linux and macOS on every push and pull
  request to `develop` and `main`.
- Releases are published by hand by the maintainer: a `v<version>` tag on `main` (the same
  version as `Cargo.toml`) makes GitHub Actions build the zips and attach them to the Release.
- Contributions are accepted under the project's license (AGPL-3.0-or-later).

## Documentation

- [User manual](docs/manual.md) ([Castellano](docs/manual.es.md)): installation, shortcuts,
  windows, library, radio, visualization, plugins, privacy and troubleshooting.
- [Technical notes](docs/tecnico.md) (Spanish): architecture, audio chain with measured figures
  and known limitations.
- [Notices](NOTICE.md) (Spanish): third-party code and data, skins and trademarks.
- [Language packs](crates/kinamp-app/lang/README.md) · [Roadmap](ROADMAP.md) (Spanish)

## License

Kinamp is free software under the [GNU Affero General Public License](LICENSE), version 3 or
later (`AGPL-3.0-or-later`). You may use, study, modify and redistribute it; if you distribute a
modified version, or offer it as a network service, you must publish its source under the same
license. It comes with no warranty.

Third-party code, the `.wsz` skins, the station catalog and the trademarks mentioned keep their
own licenses and owners: see [NOTICE.md](NOTICE.md). Kinamp is not affiliated with Winamp,
Spotify, Last.fm or any of the brands mentioned.

Made in Spain by [@k0n1m4k1](https://github.com/k0n1m4k1) 🇪🇸
