# Kinamp manual

**English** · [Castellano](manual.es.md)

Kinamp is an audio player written in Rust, with the look and the skins of classic Winamp, a
precision parametric equalizer, GPU visualizations, a music library, Internet radio and a plugin system. This
manual covers version 1.1 for Windows and Linux; the macOS build is experimental. Kinamp is
native, with its own audio engine, and it collects no data: see
[Privacy and connections](#privacy-and-connections).

![Kinamp with the main window, the equalizer, the playlist and the AVS visualization](img/hero.png)

## Installation

Kinamp is **portable**: there is no installer and it needs no administrator rights, and
[uninstalling it](#uninstalling) is deleting its folder. Download the zip for your system from
[Releases](https://github.com/k0n1m4k1/Kinamp/releases/latest), unpack it anywhere (a USB stick
works too) and run `kinamp`.

| System | File | Executable |
|---|---|---|
| Windows 10/11 x64 | `Kinamp-<version>-win-x64.zip` | `Kinamp\kinamp.exe` |
| Linux x64 (Ubuntu 24.04 or similar) | `Kinamp-<version>-linux-x64.zip` | `Kinamp/kinamp` |
| macOS, Apple Silicon (experimental) | `Kinamp-<version>-macos-arm64.zip` | `Kinamp/kinamp` |
| macOS, Intel (experimental) | `Kinamp-<version>-macos-x64.zip` | `Kinamp/kinamp` |

The folder contains:

| Item | Contents |
|---|---|
| `kinamp` / `kinamp.exe` | the player |
| `kinamp-cli` | the command line (see [Command line](#command-line)) |
| `plugins/` | formats, outputs, effects, visualization and services |
| `skins/` | classic `.wsz` skins |
| `data/emisoras/` | the station catalog, one JSON file per country |
| `intro.mp3` | the first-run intro |
| `LEEME.txt` | release notes (in Spanish) |
| `LICENSE.txt`, `NOTICE.md`, `THIRD-PARTY-LICENSES.txt` | Kinamp's license (AGPL-3.0), third-party and trademark notices, and library licenses |

### Windows

Nothing else is needed. The executable is not code-signed yet: the first time, SmartScreen may
warn you ("Windows protected your PC"). See [Troubleshooting](#troubleshooting).

### Linux

System libraries it uses (Ubuntu 24.04 ships most of them):

```
sudo apt install libasound2t64 libssl3t64          # audio (ALSA/PipeWire) and Spotify
sudo apt install mesa-vulkan-drivers               # AVS visualization (or your GPU driver)
sudo apt install wl-clipboard xclip                # clipboard (Wayland / X11)
sudo apt install ffmpeg fluid-soundfont-gm         # optional: mms/rtsp and a SoundFont for MIDI
```

Kinamp uses X11 (through XWayland on Wayland), because docked windows need to be positioned on
screen. For the RTL-SDR dongle, see [FM radio](#fm-radio-with-rtl-sdr).

### macOS (experimental)

The macOS build is compiled on GitHub Actions and **has not been tested on a real Mac**. It is
ad hoc signed, not developer-signed: if macOS refuses to open it, remove the quarantine flag
from Terminal:

```
xattr -dr com.apple.quarantine /path/to/Kinamp
```

There is one zip for Apple Silicon and one for Intel, with the same program as on Windows and
Linux except the WASAPI and ALSA outputs, which belong to those systems:

- **AVS visualization.** It draws with Vulkan, which macOS provides through MoltenVK. The zip does
  not include it: install it with `brew install molten-vk` ([Homebrew](https://brew.sh)).
- **WMA** plays with the FFmpeg installed on the Mac (`brew install ffmpeg`).
- **Audio CDs** are read from the disc that macOS mounts when you insert it.

GitHub's tests check, without a screen, that the 28 effects draw on both kinds of Mac. Full
screen, audio CDs and WMA have not been tried on a real Mac yet.

### Uninstalling

Kinamp installs nothing in the system: it has no services and no scheduled tasks, and it never
asks for administrator rights. To remove it:

1. If you pressed "Register file types", press "Unregister" first, in Preferences → General.
   It is the only thing Kinamp writes outside its own folders, and only if you ask: a few keys
   in your user's registry on Windows (`HKEY_CURRENT_USER`), or `kinamp.desktop` and the icon in
   `~/.local/share` on Linux.
2. Delete the Kinamp folder. The settings go with it, because they are stored next to the
   executable.
3. Only if that folder was not writable (for example, inside "Program Files"), the settings are
   in `%APPDATA%\Kinamp` on Windows or `~/.config/kinamp` on Linux and macOS: delete that too.
   Preferences → General shows which one is in use.

Any recordings you made stay where you saved them (by default, `Music/Kinamp`).

## First run

- **Windows.** The first time they all open, snapped and aligned: main, equalizer and playlist;
  visualization and Info; and RadioCast, if it fits on the screen. From then on Kinamp remembers
  which ones you left open, where, and at what size.
- **Intro.** The first time (while `config.toml` does not exist yet), if you open no file,
  `intro.mp3` plays, like the Winamp demo. It never plays again.
- **Language.** Chosen from the system language (including the region: `pt-BR`, `zh-CN`…) among the
  included ones; English if there is no pack for it.
  Change it in Preferences → General → "Language".
- **Single instance.** If Kinamp is already open, opening another file ("Open with",
  double-click) sends it to the existing window.
- **File associations.** Kinamp does not register itself. Preferences → General → "Register file
  types" adds it to "Open with" and to the system's default apps list, without making itself the
  default. If you move the folder, register again.
- **Adding music.** Drag files or folders onto any window, press <kbd>L</kbd> or use the eject button.

## Windows

Kinamp has three main windows that dock to each other as in classic Winamp:

| Window | What it shows | Show or hide |
|---|---|---|
| Main | transport, time, title, spectrum, volume, balance, kbps, kHz, BPM | always |
| Equalizer | 10 sliders, the real filter curve, ON, AUTO and PRESETS | <kbd>Alt</kbd>+<kbd>G</kbd> |
| Playlist | the tracks and their length | <kbd>Alt</kbd>+<kbd>E</kbd> |

There are also: RadioCast / Library (<kbd>Alt</kbd>+<kbd>R</kbd>), AVS visualization
(<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd>), Preferences (<kbd>Ctrl</kbd>+<kbd>P</kbd>), the
parametric equalizer editor, the tag editor (<kbd>Alt</kbd>+<kbd>3</kbd>) and "About".

- **Moving and docking.** Dragging the main window moves the whole docked group. Windows snap
  together when brought close, and also while resizing: they adjust to the edges and sizes of the
  others.
- **Compact mode.** Double-click the title bar of the main window, the equalizer or the playlist
  to collapse it to a single bar.
- **Size.** The playlist, RadioCast, the visualization and Info resize from the bottom-right corner, marked
  with three lines.
  The overall zoom (1× to 4×, or automatic) is in Preferences → Skins.
- **Main menu.** The ☰ button, the "O" button or a right-click on the main window.
- **Small screens.** Menus and pop-up windows open inside the monitor's work area (without the
  taskbar); a menu that is too tall is split into columns. If Preferences or a plugin's settings
  (e.g. the visualization's) do not fit, they are shortened and their content scrolls with the
  wheel, the bar on the right or <kbd>Page Up</kbd>, <kbd>Page Down</kbd>, <kbd>Home</kbd> and
  <kbd>End</kbd>.
- **Main window.** The wheel changes the volume. Clicking the time toggles elapsed and remaining.
  Clicking the spectrum cycles spectrum, oscilloscope and off. The O-A-I-D-V side buttons open
  the menu, toggle "always on top", show or hide the "Info" window, and change the zoom and the
  visualizer mode.
- **"Info" window.** <kbd>Alt</kbd>+<kbd>I</kbd>, a double-click on the title in the display, the "I" button or
  "Info: now playing" in the main menu. It shows the cover
  (the embedded one or, if there is none, `cover.jpg`/`folder.jpg` from the folder), title, artist
  and album of what is playing; on the radio, the title on air. It docks like the playlist, grows
  from the bottom-right corner and remembers its position and size. Enlarged, it becomes a full
  track card: see [Info window](#info-window).
- **Track change notification.** A notification with the cover, title and artist appears when the
  track changes while Kinamp is not in the foreground. Configure it in Preferences → Playback.
- **Automatic details and cover.** Off by default. In Preferences → Playback, turn on "Complete
  details and cover from" and choose Apple Music, MusicBrainz, SoundCloud or Spotify. When the song
  changes, also on stations that announce it as "Artist - Title", Kinamp asks that service for what is
  missing and uses the first match with the same title and artist. One request serves the Info window,
  the notification and the tag editor. To ask another service, right-click the Info window.
- **Windows (the OS).** Previous, pause and next buttons on the taskbar thumbnail, progress on the
  taskbar button and, with "Minimize to the tray" or "Close to the tray" enabled in Preferences →
  General, an icon next to the clock with its own menu.
- **System media controls.** Media keys and the system panel (SMTC on Windows, MPRIS on Linux,
  Now Playing on macOS) control Kinamp.

## Keyboard shortcuts

Shortcuts work in every Kinamp window, except while you are typing in a text field.

### Playback

| Key | Action |
|---|---|
| <kbd>Z</kbd> | Previous track |
| <kbd>X</kbd> | Play |
| <kbd>C</kbd> or <kbd>Space</kbd> | Pause |
| <kbd>V</kbd> | Stop |
| <kbd>B</kbd> | Next track |
| <kbd>←</kbd> / <kbd>→</kbd> | Seek 5 s back or forward |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Volume ±2 % (in the playlist they move the selection) |
| <kbd>S</kbd> | Shuffle on/off |
| <kbd>R</kbd> | Repeat: off → list → track |

### Opening and windows

| Key | Action |
|---|---|
| <kbd>L</kbd> | Open files (replaces the playlist) |
| <kbd>Alt</kbd>+<kbd>L</kbd> | Open folder |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | Open the URL on the clipboard |
| <kbd>Alt</kbd>+<kbd>R</kbd> | RadioCast: library, services and radio |
| <kbd>Alt</kbd>+<kbd>G</kbd> | Show or hide the equalizer |
| <kbd>Alt</kbd>+<kbd>E</kbd> | Show or hide the playlist |
| <kbd>Alt</kbd>+<kbd>3</kbd> | Edit tags |
| <kbd>Alt</kbd>+<kbd>I</kbd> | Show or hide the Info window |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> | Preferences |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | Record while playing |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> | What's playing? (AudD) |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> | Show or hide the AVS visualization |
| <kbd>Esc</kbd> | Close the open menu, dialog or editor |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Exit |

### Playlist

| Key | Action |
|---|---|
| <kbd>↑</kbd> / <kbd>↓</kbd>, <kbd>PgUp</kbd> / <kbd>PgDn</kbd>, <kbd>Home</kbd> / <kbd>End</kbd> | Move the selection |
| <kbd>Enter</kbd> | Play the selected track |
| <kbd>Del</kbd> | Remove the selected tracks |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> | Select all |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copy the URL or path |

### AVS visualization (window and full screen)

| Key | Action |
|---|---|
| <kbd>Space</kbd> or <kbd>N</kbd> | Next effect (also <kbd>→</kbd> in full screen) |
| <kbd>Backspace</kbd> or <kbd>P</kbd> | Previous effect (also <kbd>←</kbd> in full screen) |
| <kbd>R</kbd> | Random effect |
| <kbd>F</kbd> | Mark or unmark the effect as a favorite |
| <kbd>[</kbd> / <kbd>]</kbd> | Shift the lyrics 0.5 s earlier or later |
| <kbd>F11</kbd> or double-click | Full screen (<kbd>Esc</kbd> also leaves it) |

### Other windows

| Where | Key | Action |
|---|---|---|
| Radio | <kbd>Enter</kbd> | Search (or tune, in the FM view) |
| Radio | <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copy the station URL |
| Tags | <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> | Next or previous field |
| Tags | <kbd>Enter</kbd> | Next field; on the last one, save |
| Text fields | <kbd>Ctrl</kbd>+<kbd>V</kbd>, <kbd>Ctrl</kbd>+<kbd>A</kbd> | Paste, select all |

## Playlist

- **Adding.** Drag files, folders or `.m3u`/`.m3u8` playlists; or use the ADD button (URL, folder,
  files). Dropping them on the playlist itself adds them without interrupting playback.
- **Selecting.** Click, <kbd>Ctrl</kbd>+click to toggle and <kbd>Shift</kbd>+click for a range.
  Dragging the selected rows reorders them.
- **Playing.** Double-click or <kbd>Enter</kbd>.
- **Context menu** (right-click): show the track in the Info window even if it is not playing, file
  info, edit tags, copy URL or path, remove or crop the
  selection, select all, invert selection, sort by title or by path, reverse or shuffle the list,
  add files, a folder or a URL, and save or load the playlist (M3U/M3U8).
- **Buttons.** ADD, REM (including removing entries whose file no longer exists), SEL, MISC
  (sort, info, options) and LIST (new, save, load).
- **On startup.** Kinamp remembers the playlist and, with "Resume" enabled (Preferences →
  Playback), Play continues the last track where it stopped.

**Track transitions** (Preferences → Playback): gapless (the default) or a crossfade of 0.5 to
12 s. **Match volume** (Preferences → Volume), off by default: per song or per album (ReplayGain
2.0, EBU R128; it measures songs that carry no value) or continuous, which adjusts the volume
little by little while playing and also works with radio. Continuous mode comes with three presets
(Gentle, Normal and Night) and a custom one.

## Equalizer

The equalizer is an FIR filter computed from parametric bands, with linear or minimum phase. The
10 sliders in the window are a quick way to reach those bands.

- **Sliders.** Drag to change the gain; double-click returns it to 0 dB; the wheel adjusts
  ±0.5 dB (±0.1 dB with <kbd>Shift</kbd>).
- **ON** enables the equalizer. **AUTO** lowers the preamp by the peak of the curve, to avoid clipping.
- **PRESETS.** Flat, Bass boost, Treble boost, Loudness, Rock, Pop, Classical, Vocal and Small
  speakers; you can save the current curve as a user preset.

### Parametric editor

![Parametric equalizer editor](img/eq-editor.png)

Open it by clicking the curve, right-clicking a slider or from the main menu.

- Drag a point to change its frequency and gain (finer with <kbd>Shift</kbd>).
- The wheel over the graph changes the band's Q.
- Resize the window from its bottom-right corner; it remembers its size. The graph grows, and
  with more room a finer grid appears. A line over the live spectrum marks recent peaks.
- Double-click an empty spot to create a band; right-click a point to delete it.
- Band types: peak, shelves, low-pass, high-pass, notch and band-pass.
- Linear or minimum **phase**, and **taps** (filter length): more taps give more precision in
  the bass at the cost of more latency.

**Loudness** (Preferences → Equalizer): compensates bass and treble at low volume following the
ISO 226:2003 contours; it can follow the volume control.

### Headphone correction (AutoEq)

Preferences → Equalizer → "Headphone correction (AutoEq)". Evens out the frequency response of
your headphones with the measurements of [AutoEq](https://github.com/jaakkopasanen/AutoEq), a free
project that covers thousands of models.

1. Type the brand and model and press "Search".
2. Click your model. Its correction goes to the equalizer, which is turned on, and is also kept
   as a user preset. If you had an unsaved curve, it is kept as the preset "Before AutoEq".

"From file…" loads an AutoEq or Equalizer APO `ParametricEQ.txt` file with no connection. The list
and the corrections are downloaded from GitHub only when you search and choose.

## Effects (DSP)

Preferences → Effects (DSP). The modules of the `dsp_koni` plugin form a chain that runs after
the equalizer. All are off by default; reorder them with "Up" and "Down" and hear changes at once.

| Module | What it is for |
|---|---|
| Crossfeed | mixes part of each channel into the other, for headphones |
| Stereo width | narrows or widens the stereo image |
| Compressor | reduces dynamic range, with lookahead |
| Reverb | studio plate (the one in [KoniSynth](https://konisynth.es/)), room, concert hall or cathedral |
| Bass enhancer | reinforces the bass |
| Exciter | adds treble harmonics |
| Cassette, vinyl and tape | makes music sound like a cassette, an LP or a reel-to-reel tape |

Effects are free to raise the volume: a cathedral adds its tail and the bass enhancer adds bass.
Only the **final limiter** (Preferences → Volume; on, ceiling −0.3 dBFS) watches the result, and it
only holds back the peaks that the equalizer or the effects would send distorted to the output; at a
low volume there is usually nothing to hold back. You can change the ceiling or turn it off.

**Cassette, vinyl and tape** follows published figures for each medium: noise, wow and flutter
(speed variation), treble and, on vinyl, rumble and crackle. "Wear" goes from new to worn out: at 0.5,
"Noise" and "Wow and flutter" are those of the real medium, and at 0 they disappear.

## AVS visualization

![Four effects of the AVS visualization](img/avs-effects.jpg)

<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> opens a dockable window with 28 effects that react
to bass, mids, treble, beats and the tempo (BPM) of what is playing. They are drawn on the GPU
with Vulkan, in a separate process (`vis_avs-render`): if that process or the driver fails, the
music keeps playing and the window says so.

- **Effects.** Spectrum and oscilloscope, Trails, Radial spectrum, Tunnel, Starfield, Bass plasma,
  Kaleidoscope, Fire, Neon marquee, Water ripples, Hypnotic spiral, Spectrum landscape,
  Superscope, Glass marble, Spiral tower, Garden, Seabed and Highway; and ten in the MilkDrop
  style (feedback of the previous frame with zoom, rotation and warp): Whirlpool, Liquid mirror,
  Nebula, Hypertunnel, Ink, Starburst, Julia fractal, Electric wave, Echo mosaic and Aurora.
- **Title.** Shows the artist and title: never, on song change or always.
- **Full screen.** <kbd>F11</kbd> or double-click; the pointer hides by itself.

![Highway: the Spanish bull pendant hanging from the mirror at sunset](img/avs-road.jpg)

**Highway** follows the computer's clock (checked once a minute): dawn, day, sunset and night.
At night the moon and stars come out, the headlights light up the road and a soft interior light
glows on the dashboard. A Spanish bull pendant hangs from the mirror arm and swings with the
curves and the beat, and the mirror reflects the road behind as it turns.

### Visualization menu

Right-click the visualization (also in full screen):

- Next, previous or random effect, and **Favorite (♥)**.
- Submenus (they open beside the menu, in cascade, when you hover or click the row): **Effects** (the list of the 28),
  **Effect switching** (**Favorites only**, **New effect on every song** and **Auto change every
  N s**), **Lyrics** (show lyrics, look them up on LRCLIB and adjust the offset) and
  **Now-playing title**.
- Full screen, **Always on top** and **FXAA smoothing**.
- **Visualization settings…**: frames per second (30 by default), internal resolution, monitor
  for full screen, bar and peak fall, trail persistence, motion blur and animation speed.

## Info window

![The Info window with the song a station is playing, completed from Apple Music](img/info-card.png)

The arrow at the top right switches between the compact and the expanded view. You can also drag the
bottom-right corner to any size. The compact view shows the cover, title, artist, album and length,
plus the service icons when they fit. The expanded view has three tabs:

- **Details:** album artist, release date, track, genre, label, ISRC, length and format, each with
  its source (tags, file, station or service).
- **Lyrics:** the current line stays highlighted and centered. The wheel scrolls the text; a few
  seconds later it follows the song again. `−` and `+` shift the lyrics by 0.5 s, and "Other
  lyrics…" lists the versions on LRCLIB. If there are none, "Search for lyrics" looks them up once,
  even with the online lookup turned off. On the radio, they are shown without following the song.
- **Artist:** for Spotify tracks and, with your key, SoundCloud: photo, biography, most played and
  similar artists, whenever the service provides them.

The **pencil** (or a click on an empty cover) offers "Edit tags…" for local files, and these ways to
complete the details:

- **MusicBrainz:** writers, producer, label, genres and links. If there is no certain match, it lists
  similar recordings for you to choose from. It needs the MusicBrainz plugin, under Preferences →
  Miscellaneous.
- **Spotify:** finds the song in its catalog and lets you choose. You must be signed in
  (RadioCast → Spotify).
- **SoundCloud:** the same, with your own key.
- **Apple Music:** the same, with no account or key.
- **Copied link:** copy the link of a song on Spotify, SoundCloud or Apple Music and choose this
  option. Only Spotify needs you to be signed in.

What you choose is kept in `info/` and adds to what was there; your files are not changed. If the file
has no artist tag, the title, artist and cover found are shown.

The icons at the bottom open the track on Spotify, YouTube Music, Apple Music, Amazon Music or
SoundCloud ("Listen on"), or show its video on YouTube and its entry on MusicBrainz ("View on"). They
open in your browser (or in the Spotify app, if installed): the exact page when known, a search
otherwise. Clicking Apple Music first asks its search for the exact page. Amazon Music always opens
a search.

Once a song has details, the same menu reads "Request details again from": choose another service and
its data and cover replace the previous ones. A cover that comes with your file is never replaced.

**On the radio**, over the Internet or FM, the window shows the song the station announces, and the
icons and "Complete details" work with it. If the station does not say what is playing, identify it
with "What's playing?" (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd>): the result appears here too.

If Spotify refuses the audio of a track, the window says so and still shows its details and cover.

The background takes its color from the cover. Turn this off with a right-click, "Tint background with
cover colour".

## Synced lyrics

With the visualization open, Kinamp shows the song's lyrics over it, line by line and in time.
It looks for the lyrics, in this order, in:

1. an `.lrc` file with the same name next to the track;
2. lyrics embedded in the file's tags;
3. its cache (`letras/` in the settings folder);
4. [LRCLIB](https://lrclib.net), an open service with no sign-up, only if you turn on "Look up
   lyrics on LRCLIB (Internet)" in the visualization menu or in Preferences → Playback. It is off by
   default; when on, the title, artist, album and length are sent when the song changes. One request
   serves the visualization and the Info window.

Local lyrics (`.lrc` and tags) always work, offline.

Only lyrics with timestamps are shown. If they run early or late, fix it with <kbd>[</kbd> and
<kbd>]</kbd> (0.5 s per press); the offset is remembered for that song. Lyrics are not looked up
for live stations. Both options are in the visualization menu.

## Music library

![The music library in the RadioCast window: album covers and the selected album](img/library.png)

The library lives in the RadioCast window (<kbd>Alt</kbd>+<kbd>R</kbd>). It shows the music in the folders you
choose, by **song, album, artist, genre or folder**. It only reads the files: it does not move, rename or
change them, and it makes no Internet requests.

- **Add folders.** Press **+** next to "Library", or use Preferences → Library. The first reading runs in the
  background while the music keeps playing. After that, Kinamp looks for changes the first time you open the
  window in each session, and reads only what is new or modified. "Look for changes", with a right-click on the
  library, does it at any time.
- **Search.** Type any words from the title, artist, album or genre, in any order and with or without accents.
- **Rows or covers.** The two buttons at the top right switch between a list and a grid of covers.
- **Open and play.** Double-click an album, artist, genre or folder to open it, and a song to play it.
  <kbd>Backspace</kbd> goes back. "Play" with an album or several songs replaces the playlist; "Add to list"
  adds them at the end.
- **Column headers** sort the songs; another click reverses the order and a third restores it.
- **The card on the right** shows the cover and details of what you select, or of the song that is playing.
- **Right-click** for more: go to the album or artist, open its folder, copy the path, edit tags, or remove it
  from the library (nothing is deleted from the disk).
- **Drives that are not connected.** Their songs stay in the library, dimmed, until the drive or network folder
  is back.

### Search everywhere

"Search everywhere", at the top left, looks for the same text in your music, Spotify, SoundCloud and the radio
catalog, and groups the results. Spotify takes part if you are signed in, and SoundCloud if you have set up your
key. Without them it searches your music and the radio, with no Internet connection.

### Tag whole albums

![Tagging an album: what each file says and what it will become](img/tag-album.png)

Select an album, or one of its songs, and press **Tag album**. In "Folders", it takes the folder as the album,
which helps when the files have no tags at all. Kinamp asks MusicBrainz, Apple Music, Spotify and SoundCloud
(those you have available) for the whole album, and compares the number of songs, their titles and their lengths.

- **If everything matches**, it saves the details and the cover in all the files.
- **If anything is doubtful**, it saves nothing: it shows what each file says, what it would become and the
  difference in length. Untick the songs you do not want, choose another match with the arrows, or correct the
  album and artist and press "Search again". Then press "Save".
- **What it writes:** title, artist, album artist, album, year, track, disc (on albums with several) and cover.
  It fills in the genre only if it is empty, and keeps the cover if all the files already share one.
- **Undo** puts the files of the last batch back as they were. It is also in the right-click menu of the library,
  even after restarting Kinamp.
- You can select several albums (up to 40) and they are done one after another.

MusicBrainz needs its plugin, which is off by default (Preferences → Miscellaneous).

## Internet radio

![The RadioCast window with the station directory](img/radio.png)

<kbd>Alt</kbd>+<kbd>R</kbd> opens the radio window, **RadioCast**. The **Directory** searches a catalog shipped
with the program: more than 62,000 stations from 234 countries, taken from
[Radio Browser](https://www.radio-browser.info) and, for Spain, also from emisora.org.es.
Searching makes no Internet queries.

- **Search.** Type a name or a genre and press <kbd>Enter</kbd>. The "Country/region" field takes
  codes ("ES", "US/Texas", "UK") and names. Empty shows the whole catalog.
- **Filters.** Codec, minimum bitrate and "Hide dead".
- **Sorting.** Click a column header (name, codec, kbps, country, status) to sort by it; another
  click reverses the order (▲/▼) and a third one restores the natural order (popularity in the
  directory, your own in favorites). Lists and favorites each remember their order.
- **Scrolling.** Mouse wheel, dragging the bar on the right or clicking it (one page).
- **Play.** Double-click, or "Play". "Add to list" puts it on the playlist. Right-clicking a
  station opens a menu with these and other commands.
- **Favorites.** The star marks a station; it goes into the open folder or into one named after
  its genre. Folders, under "Favorites" on the left, can be nested: right-click to create,
  rename (or double-click), move, move up or down, or delete them (their stations move to the
  parent folder). Drag stations onto a folder to move them, or within the list to reorder them;
  drag a folder onto another to put it inside, or onto its edge to place it before or after.
  "Move to…", "Up" and "Down" do the same without dragging.
- **Check.** Connects to the marked stations (or the first 300) and shows which ones answer.
  "Remove dead" cleans up your favorites.
- **Your own stations.** To add, fix or hide stations, edit `emisoras.json` in the settings folder
  (same format as the catalog; `"hidden": true` hides one).

Kinamp plays Icecast and SHOUTcast (with the live song title), HLS (`.m3u8`), `.pls`/`.m3u`
playlists and remote files over HTTP(S); also `mms://` and `rtsp://` (these need FFmpeg on Linux
and macOS). Open any address by copying it and pressing <kbd>Ctrl</kbd>+<kbd>L</kbd>.

## Spotify

In the RadioCast window, **Spotify** shows your playlists. The first time, the browser opens for you to sign
in; after that, double-click a playlist to see its tracks and a track to play it. Type something and press
"Search Spotify" to search its whole catalog. You can also paste an
open.spotify.com link or a `spotify:…` URI with <kbd>Ctrl</kbd>+<kbd>L</kbd>. The audio goes
through Kinamp's equalizer and effects.

- A **Premium** account is required.
- Kinamp uses librespot, an **unofficial** client: Spotify does not endorse it and it may stop working.
- There is no Spotify Connect.
- Quality (Preferences → Input plugins → Spotify): automatic or Vorbis 320. "Sign out" deletes
  the stored credentials.

## SoundCloud

Kinamp shows SoundCloud details, searches its catalog and lists your playlists, but **does not play
it**: tracks open on the SoundCloud website.

- **Without a key:** paste a link with <kbd>Ctrl</kbd>+<kbd>L</kbd> to see its title, author and cover.
- **With your own key:** in RadioCast, **SoundCloud** shows your likes, playlists and albums. Type to
  search the catalog. Double-click a playlist to see its tracks, or a track to open it.

SoundCloud only issues keys to **Artist Pro** subscribers. To set it up:

1. Create an app at [soundcloud.com/you/apps](https://soundcloud.com/you/apps) with the redirect
   address `http://127.0.0.1:8897/callback`.
2. Copy its Client ID and Client Secret into Preferences → Input plugins → SoundCloud.
3. Open SoundCloud in RadioCast: the browser asks you to sign in the first time.

> This plugin was built from SoundCloud's official documentation and tested against a simulated
> server, **not with a real account**. If something fails, please
> [open an issue](https://github.com/k0n1m4k1/Kinamp/issues).

## FM radio with RTL-SDR

With an RTL-SDR dongle (R820T, R820T2 or R828D tuners; the E4000 is not supported), the **Tuner**
in the RadioCast window tunes broadcast FM, in stereo and with RDS.

![Vintage FM tuner with dial, knob and presets](img/tuner.png)

- **Scan band** sweeps 87.5–108 MHz and lists the stations found with their RDS name.
- **Dial.** Click or drag to tune. The dots are the stations found, and the lights show when a station is
  tuned and in stereo.
- **Knob.** The left side goes down 0.1 MHz and the right side goes up; the mouse wheel works too. "−0.1" and
  "+0.1" do the same, and the double arrows jump to the previous or next station found.
- **Six presets.** Click an empty one to save the current station, and a saved one to tune it. Right-click to
  replace or clear it.
- You can also type a frequency (`98.4`) and press <kbd>Enter</kbd>.
- Settings in Preferences → Input plugins → FM radio: gain, ppm correction, de-emphasis (50 µs in
  Europe, 75 µs in the Americas), filter width.

**Windows:** install the WinUSB driver with [Zadig](https://zadig.akeo.ie) on "Bulk-In, Interface
(Interface 0)". **Linux:** copy `rtl-sdr.rules` (included in the zip) to `/etc/udev/rules.d/` and
blacklist the `dvb_usb_rtl28xxu` module (see `LEEME.txt`).

## Audio formats

Kinamp decodes the usual formats with no extra codecs to install:

| Format | Extensions | Windows | Linux |
|---|---|---|---|
| MP3 | `.mp3` | yes | yes |
| FLAC | `.flac` | yes | yes |
| Ogg Vorbis and Opus | `.ogg`, `.oga`, `.opus` | yes | yes |
| WAV | `.wav`, `.wave` | yes | yes |
| AAC and ALAC | `.m4a`, `.m4b`, `.mp4`, `.aac` | yes | yes |
| WMA (Standard, Pro and Lossless) | `.wma`, `.asf` | yes | no |
| Audio CD | `cdda://`, `.cda` | yes | yes |
| MIDI | `.mid`, `.midi`, `.kar` | yes | yes |
| Tracker modules | `.mod`, `.xm`, `.s3m`, `.it` | yes | yes |

WMA uses Media Foundation, which is part of Windows; "N" editions need the Media Feature Pack. The
macOS version plays WMA with the FFmpeg installed on the Mac and reads audio CDs from the disc
macOS mounts (see [macOS](#macos-experimental)). To turn these formats into FLAC or WAV,
see [Recording and converting to disk](#recording-and-converting-to-disk).

## Audio CD, MIDI and modules

- **Audio CD** (Windows and Linux): open `cdda://` with <kbd>Ctrl</kbd>+<kbd>L</kbd> to load the
  whole disc, or `cdda://D/3` (Windows) or `cdda://sr0/3` (Linux) for one track. Titles come
  from CD-Text (on Windows) or stay as "Track N"; to request them from gnudb (CDDB), turn on "Query CDDB (gnudb)" in the plugin
  settings (it is off by default).
- **MIDI** (`.mid`, `.kar`): three engines, in Preferences → Input plugins → MIDI: a `.sf2`
  SoundFont (pick the file right there), the Windows GS Wavetable or a system MIDI port.
- **Modules** `.mod`, `.xm`, `.s3m`, `.it`.

## Recording and converting to disk

- **Record while playing** (<kbd>Ctrl</kbd>+<kbd>R</kbd>): playback continues and a copy of each
  track is saved. The main window shows "REC". It always starts switched off.
- **Convert without playing:** enable "Save to file" in Preferences → Output plugins. Kinamp
  writes the files faster than real time and shows the percentage.

Formats: 16- or 24-bit FLAC and 16-, 24- or 32-bit (float) WAV. Each track goes to its own
"Artist - Title" file, with its tags and cover; radio, one file per stream. The default folder is
`Music/Kinamp` inside your home folder; change it in the "Save to file" settings.

## What's playing? (AudD)

<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> identifies the song that is playing, for example on
a station that does not announce the title. It uses the [AudD](https://audd.io) service: create
your account, copy your key and paste it in Preferences → Miscellaneous → AudD → "Configure…".

Kinamp keeps the last few seconds of audio in memory (10 by default) and **only sends them when
you ask**. The result appears in a notification and is logged in `identificadas.txt` ("View history").

## Scrobbling: Last.fm and ListenBrainz

Two independent plugins (Preferences → Miscellaneous) log what you listen to: `misc_lastfm` and
`misc_listenbrainz`. Both come **disabled**: enable and set up each one separately. A plugin that
is disabled or has no credentials makes no request.

- **Last.fm.** Enable "Scrobbling: Last.fm", create your own API key at
  last.fm/api/account/create, enter the key and the secret in the plugin settings and press
  "Authorize…": the browser opens for you to grant access. The session is stored in `lastfm/`.
- **ListenBrainz.** Enable "Scrobbling: ListenBrainz" and paste your user token.
- Each plugin has its own "Report what's playing" and "Scrobble radio" options.
- If you used the previous plugin, `misc_scrobble`, its keys, the Last.fm session and pending
  scrobbles move to the new ones by themselves; each service stays enabled if it was enabled and
  had credentials.
- A song is scrobbled when it is longer than 30 s and you have heard half of it or 4 minutes.
  Radio is only scrobbled if you enable "Scrobble radio".
- With no connection, scrobbles are stored and sent later.

## Tag editor

<kbd>Alt</kbd>+<kbd>3</kbd> or the playlist menu. It edits title, artist, album artist, album,
year, track, disc, genre, composer, comment and cover (JPEG or PNG) in MP3, FLAC, Ogg, Opus, M4A
and WAV files. It only changes the tags, never the audio.

- **Several tracks at once**: select several in the playlist before opening it. Fields that are
  the same in all of them are shown; different ones appear empty with "(multiple values)". Saving
  writes only the fields you changed, to every track.
- **The track that is playing** can be edited too: Kinamp lets go of the file, rewrites it and
  reopens it at the same point, without interrupting the sound.
- **Unsaved changes**: if you close the editor (Close or ×) with changes, a red warning appears
  and the Close button becomes "Discard and close"; press "Save" or that button.
- **Find data and cover**: press Apple Music, MusicBrainz, SoundCloud or Spotify to list matches; picking
  one fills in the fields and downloads the cover. **All** asks every available service at once, sorts
  the results together and completes what your pick is missing with what the others know about the
  same song and album. "Copied link" does the same with the link of a song you have copied. With several tracks only the album data is filled in. A dot next to a field
  name marks a change not saved yet; nothing is written until you press "Save".
  - MusicBrainz needs the `misc_musicbrainz` plugin, which is **off by default** (Preferences →
    Miscellaneous). Covers come from Cover Art Archive.
  - Spotify needs you to be signed in, and SoundCloud needs your own key. Apple Music needs neither; its
    cover is used only when no other service has one for the same album.
- **What Info already found** is reused without asking again: it fills the empty fields and the missing
  cover, and appears first in the list in case you want to apply all of it.
- **A whole album at once:** see [Tag whole albums](#tag-whole-albums).
- Drag the bottom-right corner to enlarge the window (more room for matches).

## Plugins

![Preferences: the Miscellaneous plugins list](img/preferences.png)

Everything Kinamp can do with audio lives in plugins, loaded at startup from the `plugins/`
folder. In Preferences you can **disable** the ones you do not use: a disabled plugin is not
loaded and uses no memory or CPU. The menus and shortcuts that depend on it disappear.

| Kind | Plugins | Where to configure |
|---|---|---|
| Input | MP3, FLAC, Ogg/Opus, WAV, M4A, WMA, MIDI, modules, HTTP and radio, MMS, RTSP, Spotify, FM radio, audio CD | Preferences → Input plugins |
| Output | Sound device, direct access (Linux), save to file, no sound | Preferences → Output plugins |
| Effects | Sound effects | Preferences → Effects (DSP) |
| Visualization | AVS | Preferences → Visualization |
| Miscellaneous | AudD, Scrobbling: Last.fm, Scrobbling: ListenBrainz, MusicBrainz | Preferences → Miscellaneous (a list like Input and Output: tick to enable, double-click to configure) |

**Outputs.** "Sound device" is the normal one: it plays through your speakers or headphones. On
Windows it has three modes (technically, WASAPI): *Shared* plays alongside other programs and
follows the system default device if it changes; *Fast response* reduces the delay; *Exclusive*
delivers the samples **bit-perfect**, without mixing or resampling, while other programs stay
silent. The last two stay on the device they opened. On Linux, the bit-perfect output is "Sound
device, direct access" (ALSA). One output must always stay enabled.

**Output format** (Preferences → Output plugins). "Channels" plays surround files (5.1, 7.1…)
with their own channels if the device supports them and, if not, mixes them down to stereo;
"Stereo" always mixes them down, for example if your card reports more speakers than you have.
"Dither" adds a tiny noise that avoids distortion when the sound has to fit in fewer bits:
automatic (only for 16-bit outputs, and only if the sound no longer fits exactly), always or never.

## Language

Preferences → General → "Language": Automatic, Español, English and the included packs:
Català, Deutsch, Euskara, Français, Galego, Íslenska, Italiano, Latina, Nederlands, Norsk bokmål, Polski, Português, Română, Русский, Українська, العربية, עברית, हिन्दी, 简体中文 and 日本語. The change is immediate. Chinese and Japanese use a system font of their own
(Microsoft YaHei / Yu Gothic on Windows, Noto Sans CJK on Linux), loaded only while that language
is active; Arabic and Hebrew are drawn right to left; Hindi shows conjuncts with a visible virama
(no complex-script shaping yet). The packs were machine-assisted: corrections are welcome. More
languages can be added without recompiling, with a `lang/<code>.toml` file next to the executable
or in the settings folder; the format is described in
[crates/kinamp-app/lang/README.md](../crates/kinamp-app/lang/README.md).

## Skins

![Kinamp with the classic Ember skin](img/skin-ember.png)

Kinamp ships its own vector skin, sharp at any scale, and accepts **classic Winamp 2 skins**
(`.wsz`): copy them to the `skins/` folder (next to the executable or in the settings folder) and
pick them in Preferences → Skins. There are thousands more at the
[Winamp Skin Museum](https://skins.webamp.org/), linked from that same page; skins belong to
their authors (see [NOTICE.md](../NOTICE.md)).

- **Zoom:** automatic, 1×, 2×, 3× or 4×.
- **Smooth classic skins:** Scale2x/3x scaling for high-resolution screens.
- **Skin colour:** hue, saturation and lightness of a classic skin, like the Winamp 5 colour themes.

## Command line

`kinamp-cli` plays and converts without a graphical interface:

```
kinamp-cli devices
kinamp-cli info <file>...
kinamp-cli play [--device NAME] [--seconds S] [--eq] [--dsp K,K] [--rec] <file>...
kinamp-cli render [--format flac16|flac24|wav16|wav24|wavf32] [--dir D] [--eq] [--dsp K,K] <file>...
```

`render` converts to disk as fast as it decodes. `--dsp` takes modules such as
`dsp_koni/reverb,dsp_koni/compressor`. `kinamp` (the graphical player) accepts files, folders and
playlists as arguments.

## Settings and files

Kinamp stores its settings in the first of these folders that exists or works:

1. the one given in the `KINAMP_CONFIG_DIR` variable;
2. the executable's folder, if it is writable (**portable** mode);
3. `%APPDATA%\Kinamp` on Windows; `~/.config/kinamp` on Linux and macOS.

Preferences → General shows the path and has a button to open it.

| File or folder | Contents |
|---|---|
| `config.toml` | all settings, including the playlist |
| `radio.toml` | favorite stations and their folders |
| `emisoras.json` | your stations, fixes and "Check" results |
| `identificadas.txt` | "What's playing?" history |
| `letras/` | lyrics cache and offsets |
| `skins/`, `lang/` | your skins and language packs |
| `library/` | library index, small covers and the copy used to undo the last album tagging |
| `info/` | details completed from the Info window, with their covers |
| `spotify/`, `soundcloud/` | Spotify and SoundCloud sessions |
| `lastfm/`, `listenbrainz/` | Last.fm session and scrobbles waiting to be sent (`pendientes.tsv`) |
| `sdr/`, `cdaudio/` | FM stations found and CD titles |
| `logs/` | debug log, if enabled |

To start from scratch, close Kinamp and delete `config.toml`.

## Privacy and connections

Kinamp collects no data. It has no telemetry, no metrics and no cookies, no accounts or server
of its own, and it does not update itself: new versions are downloaded by hand from
[Releases](https://github.com/k0n1m4k1/Kinamp/releases).

It works offline: local files, the equalizer, effects, visualizations, skins, the music library, `.lrc` lyrics and searching the bundled catalogue of over 62,000 stations need no network.

**With the factory settings, Kinamp makes no request you have not asked for.** Everything that
queries an online service is off by default. These are all the connections that exist and when
they happen:

| When | With whom | What is sent | Out of the box |
|---|---|---|---|
| When you play a URL, a station or a remote playlist | only the server at that address | the stream request | only if you open it |
| When you press "Check" in RadioCast | the marked stations (or the first 300) | one request to each | only if you press it |
| When you press "MusicBrainz" in the tag editor, and when you pick a match | [MusicBrainz](https://musicbrainz.org) and [Cover Art Archive](https://coverartarchive.org) | title, artist and album typed in the editor (with several tracks, only artist and album); on picking, the release ID | **off** (`misc_musicbrainz` plugin); then only when you press it |
| When the song changes, also on the radio, if you turned on the online lookup and there is no `.lrc`, no lyrics in the tags and no cached copy | [LRCLIB](https://lrclib.net) | title, artist, album and length | **off**; turn it on in Preferences → Playback or in the visualization menu → "Look up lyrics on LRCLIB (Internet)" |
| When the song changes, also on the radio, if you turned on "Complete details and cover from" and something is missing | the service you chose: Apple, MusicBrainz (and Cover Art Archive), SoundCloud or Spotify | title and artist; to MusicBrainz, also album, length and ISRC; then, the identifier of the match | **off**; turn it on in Preferences → Playback |
| When you open an audio CD that is not cached yet, if you turned on the query | [gnudb](https://gnudb.org) (CDDB) | the disc identifier | **off**; turn it on in Preferences → Input plugins → Audio CD → "Query CDDB (gnudb)" |
| When you press "What's playing?" | [AudD](https://audd.io), with your key | the last seconds of audio (10 by default) | **inactive** until you enter your key |
| When you listen to a track, if you enabled and authorized Last.fm scrobbling | [Last.fm](https://www.last.fm), with your API key and account | artist, title, album, length and time | **off**; turn it on in Preferences → Miscellaneous → "Scrobbling: Last.fm" (and "Authorize…") |
| When you listen to a track, if you enabled ListenBrainz scrobbling | [ListenBrainz](https://listenbrainz.org), with your token | artist, title, album, length and time | **off**; turn it on in Preferences → Miscellaneous → "Scrobbling: ListenBrainz" (and your token) |
| When you choose Spotify or SoundCloud (or a copied link) in the tag editor or in "Complete details" | that service, with your session or key | title and artist (with several tracks, artist and album); on picking, the track ID | **inactive** until you sign in or add your key; links to SoundCloud need neither |
| When you choose Apple Music (or "All") in the tag editor or in "Complete details", or click its icon in the Info window | Apple (itunes.apple.com and its image server) | title and artist; on picking, the track ID | only when you press it |
| When you press "Tag album" or "Search again" in the library | [MusicBrainz](https://musicbrainz.org) and [Cover Art Archive](https://coverartarchive.org) (if its plugin is on), Apple, and Spotify and SoundCloud (if you are signed in or have a key) | album and artist; then, the identifier of the matches | only when you press it |
| When you use "Search everywhere", or search on Spotify or SoundCloud | Spotify and SoundCloud, with your session or key | the text you typed | only when you press it, and only if you are signed in or have a key |
| When you choose MusicBrainz in "Complete details" in the Info window | [MusicBrainz](https://musicbrainz.org) and, if there is no cover, [Cover Art Archive](https://coverartarchive.org) | title, artist, album, length and ISRC | **off** (`misc_musicbrainz` plugin); then only when you press it |
| When you press "Search for lyrics" or "Other lyrics…" in the Info window | [LRCLIB](https://lrclib.net) | title, artist, album and length | only if you press it |
| When you use Spotify, including opening the Artist tab of one of its tracks | Spotify, with your Premium account | what its service requires | **inactive** until you sign in |
| When you add a SoundCloud link or use its view in RadioCast | [SoundCloud](https://soundcloud.com) | the link or the search text and, if you set them up, your key and session | only if you use it |
| When you search for headphones in Preferences → Equalizer, and when you pick a model | GitHub (raw.githubusercontent.com), where AutoEq is | the request for the list and for the file of the model you pick; what you type is not sent | only if you press it |
| When you click a link (the repository in "About", more skins in Preferences → Skins) | your browser opens | nothing from Kinamp | only if you click it |

- **The library does not use the Internet:** it reads your files and keeps its index in the settings folder.
- **Searching for stations does not use the Internet:** the RadioCast directory searches the
  built-in catalog.
- Lyrics and CD titles are stored in the settings folder and are not requested again.
- Every request identifies itself as `Kinamp/<version>`, a generic name, with no identifier of
  you or your computer. The server sees your IP address, as in any connection.
- A disabled plugin is not loaded, so it cannot connect to anything.
- The single-instance check uses a local port (`127.0.0.1`), which never leaves the computer.
- The debug log, if you enable it, stays in `logs/`; nobody receives it unless you send it.

## Environment variables

| Variable | Effect |
|---|---|
| `KINAMP_CONFIG_DIR` | alternative settings folder |
| `KINAMP_PLUGIN_DIR` | plugin folder |
| `KINAMP_DATA_DIR` | the `data/` folder of the station catalog |
| `KINAMP_LANG` | forces the language (`es`, `en` or a pack) without saving it |
| `KINAMP_SOUNDFONT` | `.sf2` SoundFont for MIDI |
| `KINAMP_FFMPEG` | path to FFmpeg for `mms://` and `rtsp://` |
| `KINAMP_NO_INTRO` | does not play the first-run intro |

## Troubleshooting

**Windows warns that the program is not trusted.** The executables are not code-signed yet, so
SmartScreen shows "Windows protected your PC" (click "More info" → "Run anyway") and Microsoft
Defender may raise a false positive. Download Kinamp only from
[Releases](https://github.com/k0n1m4k1/Kinamp/releases) and, to check it, compare the zip with
`SHA256SUMS.txt` or verify its provenance with `gh attestation verify <zip> --repo k0n1m4k1/Kinamp`.

**"Plugin rejected", or a format is missing.** Kinamp only loads plugins built with its own
version and the same compiler (an ABI check). Always use the ones in the `plugins/` folder of the
same zip; do not mix plugins from different versions.

**There is no sound.** Check the active output and the device in Preferences → Output plugins. If
the active output is "Save to file", Kinamp converts to disk and stays silent. A shortcut that
answers "PLUGIN DISABLED" means its plugin is disabled in Preferences. If the device fails while
playing (headphones unplugged, another default device or format chosen in the system), Kinamp opens
the output again and carries on where it was; if the device still does not answer, it shows the
error, and pressing Play tries again.

**The visualization says it is not available.** It needs Vulkan: update the GPU driver (on Linux,
`mesa-vulkan-drivers` or the vendor driver; on macOS, `brew install molten-vk`). Audio is not
affected.

**HTTPS stations fail on an old computer.** The encryption needs an x86-64 CPU with AVX2, ADX and
BMI2 (roughly 2014 onwards) or 64-bit ARM. HTTP stations work.

**Linux: the URL does not paste, `mms://`/`rtsp://` do not open, or MIDI is silent.** Install
`wl-clipboard` or `xclip`, `ffmpeg` and a SoundFont (`fluid-soundfont-gm`), respectively.

**The RTL-SDR does not open.** Windows: the WinUSB driver is missing (Zadig). Linux: the udev rule
is missing or the `dvb_usb_rtl28xxu` module holds the device. Close it in other programs.

**Spotify does not sign in or does not play.** It only works with Premium accounts, and Spotify
may deny access to unofficial clients.

**Reporting a bug.** Enable Preferences → General → "Debug log", reproduce the problem and attach
the file from `logs/` (your home folder path is replaced by `~`) to an issue on
[GitHub](https://github.com/k0n1m4k1/Kinamp/issues).
