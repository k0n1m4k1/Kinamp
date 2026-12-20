#!/usr/bin/env python3
"""Empaqueta Kinamp para distribución en dist/Kinamp-<ver>-<os>-<arq>.zip, con <os> = win,
linux o macos y <arq> = x64 o arm64 (los del equipo que compila).

Uso (desde la raíz del repositorio):
    python tools/dist.py            # plataforma actual
Variables: CARGO (ruta de cargo), CARGO_TARGET_DIR (se respeta; en WSL conviene uno en ~),
KINAMP_MOLTENVK (solo macOS: ruta de libMoltenVK.dylib para llevarla en el zip; ver más abajo).

Compila con el perfil `dist` (release sin símbolos), copia ejecutables, plugins, skins y
documentación (LEEME, LICENSE, NOTICE), genera THIRD-PARTY-LICENSES.txt con `cargo tree` y crea
el zip (con permisos de ejecución en Linux y macOS). No incluye config.toml: se crea en el
equipo destino.
macOS (arm64 o x64, según el equipo): sin probar en un Mac real (solo en CI); los binarios
llevan firma ad hoc. La visualización AVS dibuja con Vulkan, que en macOS es MoltenVK (Apache-2.0,
https://github.com/KhronosGroup/MoltenVK): si KINAMP_MOLTENVK apunta a libMoltenVK.dylib, se copia
tal cual a plugins/ junto a vis_avs-render, con su licencia (MoltenVK-LICENSE.txt: el fichero
LICENSE de las carpetas superiores a la biblioteca, o el de KINAMP_MOLTENVK_LICENSE). Sin esa
variable el zip no lleva MoltenVK y el LEEME explica cómo instalarla (Homebrew).
"""

import datetime
import os
import platform
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WIN = sys.platform == "win32"
MAC = sys.platform == "darwin"
LINUX = not WIN and not MAC
OS = "win" if WIN else "macos" if MAC else "linux"
OS_NAME = "Windows" if WIN else "macOS" if MAC else "Linux"
ARCH = {"amd64": "x64", "x86_64": "x64", "arm64": "arm64", "aarch64": "arm64"}.get(platform.machine().lower(), platform.machine().lower())
CARGO = os.environ.get("CARGO") or shutil.which("cargo") or str(Path.home() / ".cargo" / "bin" / ("cargo.exe" if WIN else "cargo"))
# Plugins que no van en el zip: el ejemplo y los que en ese SO no funcionan (salidas de otro
# sistema; in_wma en Linux, donde no existe). En macOS, in_cdaudio lee el volumen que monta el
# sistema (cddafs), vis_avs dibuja con MoltenVK e in_wma decodifica con el FFmpeg del usuario:
# los tres van, sin probar en un Mac.
EXCLUDE = {"ext_tone"} | ({"out_alsa", "out_cpal"} if WIN else {"out_wasapi", "in_wma"} if LINUX else {"out_wasapi", "out_alsa"})
# Nombre del fichero de un plugin (cdylib) en cada SO.
LIB = "{}.dll" if WIN else "lib{}.dylib" if MAC else "lib{}.so"


def run(args, **kw):
    print("$", " ".join(str(a) for a in args), flush=True)
    return subprocess.run(args, cwd=ROOT, check=True, **kw)


def triple():
    """Triple del equipo que compila (`host:` de `cargo -vV`), para `cargo tree --target`."""
    out = subprocess.run([CARGO, "-vV"], capture_output=True, text=True, check=True).stdout
    return re.search(r"^host: (\S+)", out, re.M).group(1)


def version():
    m = re.search(r'^\[workspace\.package\][^\[]*?^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M | re.S)
    return m.group(1)


def target_dir():
    return Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")


def plugin_crates():
    members = re.findall(r'"crates/plugins/([a-z0-9_]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    # Solo plugins (cdylib): in_symphonia_common y mf_common son bibliotecas internas.
    def is_plugin(m):
        return "cdylib" in (ROOT / "crates" / "plugins" / m / "Cargo.toml").read_text(encoding="utf-8")

    return [m for m in members if re.match(r"(in|out|dsp|vis|misc)_", m) and m not in EXCLUDE and is_plugin(m)]


# Ejecutables auxiliares de plugins: (paquete, binario). Van en plugins/ junto a su plugin.
HELPERS = [("vis_avs_render", "vis_avs-render")]


def moltenvk():
    """(biblioteca, licencia) de MoltenVK para el zip de macOS, o None si no se pide
    (KINAMP_MOLTENVK). Sin su licencia no se empaqueta: se aborta."""
    lib = os.environ.get("KINAMP_MOLTENVK")
    if not (MAC and lib):
        return None
    lib = Path(lib).resolve()  # Homebrew enlaza lib/libMoltenVK.dylib a su Cellar
    if not lib.is_file():
        sys.exit(f"KINAMP_MOLTENVK: no existe {lib}")
    lic = os.environ.get("KINAMP_MOLTENVK_LICENSE")
    cands = [Path(lic)] if lic else [d / "LICENSE" for d in list(lib.parents)[:8]]
    lic = next((c for c in cands if c.is_file() and "Apache License" in c.read_text(encoding="utf-8", errors="replace")[:400]), None)
    if lic is None:
        sys.exit("KINAMP_MOLTENVK: no se encuentra la licencia (Apache-2.0) de MoltenVK; indíquela con KINAMP_MOLTENVK_LICENSE")
    return lib, lic


def licenses(pkgs):
    args = [CARGO, "tree", "-e", "normal", "--prefix", "none", "--format", "{p}|{l}", "--target", triple()]
    for p in ["kinamp-app"] + pkgs + [h[0] for h in HELPERS]:
        args += ["-p", p]
    out = run(args, capture_output=True, text=True).stdout
    rows = {}
    for line in out.splitlines():
        if "|" not in line or "(" in line.split("|")[0]:  # crates del propio workspace (ruta local)
            continue
        name_ver, lic = line.split("|", 1)
        name_ver = name_ver.replace(" (*)", "").strip()
        rows[name_ver] = lic.strip() or "(sin campo license)"
    lines = sorted(rows.items(), key=lambda kv: kv[0].lower())
    mpl = sorted({nv.split(" ")[0] for nv, lic in lines if "MPL" in lic})
    head = [
        f"Bibliotecas de terceros incluidas en Kinamp {version()} ({OS_NAME} {ARCH})",
        "Fuente de cada una: https://crates.io/crates/<nombre>/<versión>",
        "Bibliotecas MPL-2.0 usadas sin modificar (su código fuente está en crates.io): " + ", ".join(mpl) + ".",
        "opus-decoder 0.1.1 (MIT OR Apache-2.0) y librespot-core 0.8.0 (MIT) van modificados: cambios en",
        "third_party/<nombre>/KINAMP_PATCHES.md del repositorio (https://github.com/k0n1m4k1/Kinamp).",
        "",
    ]
    w = max(len(nv) for nv, _ in lines) + 2
    return "\n".join(head + [f"{nv:<{w}}{lic}" for nv, lic in lines]) + "\n"


LEEME = """Kinamp {ver} — reproductor de audio ({plat})
=====================================================
© 2026 k0n1m4k1 · https://github.com/k0n1m4k1/Kinamp
Software libre bajo la licencia GNU AGPL, versión 3 o posterior (LICENSE.txt). El código fuente
de esta versión está en el repositorio, en la etiqueta v{ver}.

Portable: todo vive en esta carpeta (se puede copiar a un USB). La configuración se crea al
cerrar en config.toml junto al ejecutable si la carpeta admite escritura; si no, en {cfg}.

  {exe}       reproductor
  {cli}   línea de comandos (devices | info | play | render)
  plugins{sep}       formatos, salidas, efectos, visualización y misceláneos (se cargan al arrancar; Preferencias > Plugins)
  skins{sep}         skins .wsz (clásicos) o carpetas
  data{sep}emisoras{sep}  catálogo de emisoras (un JSON por país, XX.json sin país; se sustituye al actualizar)

Emisoras: Radio por Internet muestra y busca solo en data{sep}emisoras{sep}*.json (≈ 62 000
emisoras de 234 países: Radio Browser completo + recorrido de emisora.org.es para España;
sin consultas en vivo) y en emisoras.json. País: código («DE», «JP»; «UK» = GB; «XX» = sin
país) o nombre («Japón», «Reino Unido»). Para
añadir, corregir u ocultar emisoras edite emisoras.json en la carpeta de configuración
(mismo formato; cada entrada se identifica por "url"; "hidden": true la oculta). Ahí se
guarda también el resultado de «Comprobar» (estado, ms y fecha UTC). Los cambios se ven al
volver a buscar, sin reiniciar.

Formatos: MP3, FLAC, Ogg Vorbis, Opus, WAV, M4A/MP4 (AAC-LC, ALAC), AAC (ADTS), {wma}MIDI (SoundFont
.sf2{gmdls}), módulos MOD/XM/S3M/IT. Radio por Internet (http/https/icy, HLS .m3u8, mms/rtsp{ff}),
Spotify Premium (in_spotify, cliente no oficial) y radio FM con RTL-SDR (in_sdr).

Salidas: {outs}; escritura a disco WAV/FLAC (directa o mientras suena; un fichero por pista con
etiquetas y portada).

Uso rápido
  Arrastrar ficheros o carpetas a cualquier ventana.
  Ctrl+P preferencias · L abrir · Z X C V B anterior/play/pausa/stop/siguiente
  Flechas: ±5 s / volumen · Alt+G ecualizador · Alt+E playlist · Alt+R radio
  Clic derecho en un slider del EQ: editor paramétrico. Efectos: menú ☰ > Efectos (DSP).
  Acerca de: logo de la esquina inferior derecha o menú ☰.

{avs}

¿Qué suena? (plugin misc_audd, servicio AudD)
  Preferencias > Miscelánea > AudD > Configurar…: escriba o pegue su clave de audd.io.
  Ctrl+Shift+I o menú ☰ > «¿Qué suena?»: envía los últimos segundos a AudD y muestra el tema;
  queda apuntado en identificadas.txt (carpeta de configuración; botón «Ver historial» en
  Preferencias > Miscelánea).

Radio FM con RTL-SDR (NESDR SMArt y otros con R820T/R820T2/R828D; el E4000 no está soportado)
{sdr}
  En Kinamp: Alt+R > «Radio FM (SDR)» > «Barrer banda»; o escriba la frecuencia (98.4) y
  «Sintonizar». «« −0,1» / «+0,1 »» pasan al canal vecino. Ajustes: Preferencias > Plugins de
  entrada > Radio FM (dispositivo, ganancia, ancho de filtro…).

Depuración: Preferencias > General > «Log de depuración»; los ficheros quedan en
<configuración>/logs (botón «Abrir carpeta de logs»).

Los skins incluidos son de terceros (base-2.91: skin por defecto de Winamp 2.91;
Winamp5 Classified v5.5 y el resto de .wsz de la carpeta skins, cada uno con los
créditos de su autor en su propio paquete) y conservan los derechos de sus autores;
Ember es original (CC0). Más skins: https://skins.webamp.org/
Atribuciones de datos, skins y marcas: NOTICE.md. Licencias de las bibliotecas usadas:
THIRD-PARTY-LICENSES.txt.
Generado: {date}
"""

AVS = """Visualización AVS (plugin vis_avs)
  Ctrl+Shift+K o menú ☰ > «Visualización (AVS)»: ventana acoplable; se redimensiona desde la
  esquina inferior derecha. Efectos propios que siguen el tempo (BPM) y muestran artista y
  título. Espacio / Retroceso: efecto siguiente / anterior; R: aleatorio; clic derecho: menú.
  Doble clic o F11: pantalla completa (doble clic, F11 o Esc vuelve).
  El dibujo lo hace plugins{sep}{render} con Vulkan, en otro proceso: si falla o no hay
  Vulkan{vk}, la ventana lo indica y Kinamp sigue sonando. Ajustes: Preferencias > Visualización."""

AVS_MAC = """
  macOS (sin probar en un Mac): Vulkan lo pone MoltenVK (Vulkan sobre Metal). {mvk}
  También vale KINAMP_VULKAN_LIB=<ruta de la biblioteca>. Comprobar: plugins/vis_avs-render --probe"""

MVK_BUNDLED = """Va incluida en
  plugins/libMoltenVK.dylib (© The Brenwill Workshop Ltd. y colaboradores, licencia Apache 2.0:
  plugins/MoltenVK-LICENSE.txt), sin modificar."""

MVK_MISSING = """Este paquete no la
  incluye: instálela con Homebrew («brew install molten-vk») o copie libMoltenVK.dylib a
  plugins/. Sin ella, la ventana de la visualización lo indica y Kinamp sigue sonando."""

FF_MAC = """
FFmpeg (WMA, mms:// y rtsp://): Kinamp usa el del sistema, sin incluirlo. Se busca en el PATH y
  en /opt/homebrew/bin, /usr/local/bin y /opt/local/bin («brew install ffmpeg»); o indique la
  ruta de ffmpeg en la variable KINAMP_FFMPEG."""

CD_MAC = """
CD de audio (plugin in_cdaudio, sin probar en un Mac): lee el disco que macOS monta en
  /Volumes («Audio CD»). Direcciones: cdda:// = el disco entero; cdda://disk4/3 = la pista 3 del disco
  disk4 (el nombre que le da la Utilidad de Discos; la lista está en Preferencias > Plugins de
  entrada > CD de audio)."""

SDR_WIN = """  Windows: instale el controlador WinUSB con Zadig (https://zadig.akeo.ie): Options > List All
  Devices, elija «Bulk-In, Interface (Interface 0)» del dongle, WinUSB, «Replace Driver».
  (Si lo usaba con SDR# ya lo tiene.) Sin WinUSB, Kinamp lo indica al sintonizar."""

SDR_LINUX = """  Linux (una vez):
    sudo cp rtl-sdr.rules /etc/udev/rules.d/ && sudo udevadm control --reload
    echo 'blacklist dvb_usb_rtl28xxu' | sudo tee /etc/modprobe.d/blacklist-rtl-sdr.conf
    sudo modprobe -r dvb_usb_rtl28xxu     (o reinicie) y vuelva a conectar el dongle"""

SDR_MAC = """  macOS: sin probar. El dongle no debería necesitar controlador (acceso USB directo con IOKit)."""

MAC_NOTE = """
macOS: versión sin probar en un Mac real y sin firma de desarrollador (solo firma ad hoc).
Si macOS impide abrirla por venir de Internet, quite la cuarentena desde Terminal:
    xattr -dr com.apple.quarantine /ruta/a/Kinamp
"""

UDEV = """# RTL2832U (RTL-SDR): acceso sin root para el grupo plugdev y la sesión local (Kinamp in_sdr).
SUBSYSTEMS=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2838", MODE:="0666", TAG+="uaccess"
SUBSYSTEMS=="usb", ATTRS{idVendor}=="0bda", ATTRS{idProduct}=="2832", MODE:="0666", TAG+="uaccess"
"""

DESKTOP = """[Desktop Entry]
Type=Application
Name=Kinamp
Comment=Reproductor de audio
Exec=sh -c 'cd "$(dirname "$(readlink -f "%k")")" && ./kinamp %F'
Icon=kinamp
Terminal=false
Categories=AudioVideo;Audio;Player;
MimeType=audio/mpeg;audio/flac;audio/ogg;audio/x-wav;audio/mp4;audio/x-mod;audio/midi;
"""


def leak_needles():
    """Lo que no debe aparecer en el zip: la carpeta personal del equipo que compila (con / y
    con \\) y, en local, el nombre de usuario suelto. En CI el usuario es genérico («runner»,
    «runneradmin») y su nombre suelto sale en textos legítimos: allí solo se buscan las rutas."""
    home = Path.home()
    forms = {str(home), home.as_posix(), str(home).replace("\\", "\\\\")}
    if not (os.environ.get("CI") or os.environ.get("GITHUB_ACTIONS")):
        forms.add(home.name)
    return [f.encode() for f in forms if len(f) >= 4]


def main():
    ver = version()
    pkgs = plugin_crates()
    args = [CARGO, "build", "--profile", "dist", "-p", "kinamp-app"]
    for p in pkgs + [h[0] for h in HELPERS]:
        args += ["-p", p]
    # Sin rutas del equipo de compilación en los binarios (mensajes de pánico con la ruta
    # del registro de cargo: delatarían el nombre de usuario).
    env = dict(os.environ)
    remap = f"--remap-path-prefix={Path.home()}=~ --remap-path-prefix={ROOT}=kinamp"
    env["RUSTFLAGS"] = (env.get("RUSTFLAGS", "") + " " + remap).strip()
    run(args, env=env)
    out_dir = target_dir() / "dist"
    name = f"Kinamp-{ver}-{OS}-{ARCH}"
    # Montaje aparte: la carpeta dist/<nombre> puede estar en uso (Kinamp abierto desde ahí).
    stage = ROOT / "dist" / "_stage" / name
    app = stage / "Kinamp"
    if stage.exists():
        shutil.rmtree(stage)
    (app / "plugins").mkdir(parents=True)
    exe = ".exe" if WIN else ""
    for b in ["kinamp", "kinamp-cli"]:
        shutil.copy2(out_dir / f"{b}{exe}", app / f"{b}{exe}")
    for p in pkgs:
        f = out_dir / LIB.format(p)
        shutil.copy2(f, app / "plugins" / f.name)
    for _, b in HELPERS:
        shutil.copy2(out_dir / f"{b}{exe}", app / "plugins" / f"{b}{exe}")
    # MoltenVK (macOS, opcional): tal cual, junto al render, que la busca ahí primero.
    mvk = moltenvk()
    if mvk:
        shutil.copy2(mvk[0], app / "plugins" / "libMoltenVK.dylib")
        shutil.copy2(mvk[1], app / "plugins" / "MoltenVK-LICENSE.txt")
    shutil.copytree(ROOT / "skins", app / "skins")
    shutil.copytree(ROOT / "data", app / "data")
    # Paquetes de idioma externos (el inglés va incrustado en el ejecutable).
    (app / "lang").mkdir()
    for f in sorted((ROOT / "crates" / "kinamp-app" / "lang").glob("*.toml")):
        if f.name != "en.toml":
            shutil.copy2(f, app / "lang" / f.name)
    lic = licenses(pkgs)
    if mvk:
        lic += "\nMoltenVK (plugins/libMoltenVK.dylib, sin modificar): Apache-2.0, https://github.com/KhronosGroup/MoltenVK\n(texto en plugins/MoltenVK-LICENSE.txt).\n"
    nl = "\r\n" if WIN else "\n"
    (app / "THIRD-PARTY-LICENSES.txt").write_text(lic.replace("\n", nl), encoding="utf-8-sig" if WIN else "utf-8")
    leeme = LEEME.format(
        ver=ver,
        plat="Windows 10/11 x64" if WIN else f"macOS {ARCH}" if MAC else f"Linux {ARCH} (Ubuntu 24.04 o similar)",
        cfg=r"%APPDATA%\Kinamp" if WIN else "~/.config/kinamp",
        exe="kinamp.exe" if WIN else "kinamp    ",
        cli="kinamp-cli.exe" if WIN else "kinamp-cli    ",
        sep="\\" if WIN else "/",
        wma="WMA (Media Foundation), " if WIN else "WMA (con FFmpeg instalado), " if MAC else "",
        gmdls=", GS Wavetable de Windows o puerto MIDI" if WIN else " o puerto MIDI",
        ff="" if WIN else ": requieren ffmpeg",
        outs="WASAPI compartido o exclusivo (bit-perfect; «CABLE Input» para VB-Audio Cable)" if WIN else "CoreAudio (cpal)" if MAC else "PipeWire/ALSA (cpal) o ALSA hw: directo (bit-perfect)",
        sdr=SDR_WIN if WIN else SDR_MAC if MAC else SDR_LINUX,
        avs=AVS.format(
            sep="\\" if WIN else "/",
            render="vis_avs-render.exe" if WIN else "vis_avs-render",
            vk="" if WIN else " (MoltenVK)" if MAC else " (paquete mesa-vulkan-drivers o el driver de la GPU)",
        )
        + (AVS_MAC.format(mvk=MVK_BUNDLED if mvk else MVK_MISSING) + "\n" + CD_MAC + "\n" + FF_MAC if MAC else ""),
        date=datetime.date.today().isoformat(),
    )
    if MAC:
        leeme += MAC_NOTE
    (app / "LEEME.txt").write_text(leeme.replace("\n", nl), encoding="utf-8-sig" if WIN else "utf-8")
    if LINUX:
        (app / "rtl-sdr.rules").write_text(UDEV, encoding="utf-8")
        (app / "kinamp.desktop").write_text(DESKTOP, encoding="utf-8")
        shutil.copy2(ROOT / "assets" / "kinamp.png", app / "kinamp.png")
    # Intro del primer arranque (como la demo de Winamp): junto al ejecutable.
    shutil.copy2(ROOT / "assets" / "intro.mp3", app / "intro.mp3")
    # Licencia (AGPL: el texto acompaña a los binarios) y atribuciones de terceros, datos y marcas.
    (app / "LICENSE.txt").write_text((ROOT / "LICENSE").read_text(encoding="utf-8").replace("\n", nl), encoding="utf-8")
    (app / "NOTICE.md").write_text((ROOT / "NOTICE.md").read_text(encoding="utf-8").replace("\n", nl), encoding="utf-8")
    if MAC:
        # Firma ad hoc: quitar los símbolos invalida la que pone el enlazador, y en Apple
        # silicon un binario sin firma válida no arranca.
        # MoltenVK no es nuestra: se deja como viene, con su propia firma.
        dylibs = sorted(d for d in (app / "plugins").glob("*.dylib") if d.name != "libMoltenVK.dylib")
        # El enlazador puede dejar como nombre de instalación la ruta absoluta de compilación.
        for d in dylibs:
            run(["install_name_tool", "-id", f"@rpath/{d.name}", d])
        signed = [app / b for b in ["kinamp", "kinamp-cli"]] + [app / "plugins" / h[1] for h in HELPERS] + dylibs
        run(["codesign", "--force", "--sign", "-", *signed])
    leaks = sorted({f.name for f in app.rglob("*") if f.is_file() and any(n in f.read_bytes() for n in leak_needles())})
    if leaks:
        sys.exit(f"ruta o nombre del usuario del equipo de compilación en: {', '.join(leaks)}")
    zpath = ROOT / "dist" / f"{name}.zip"
    if zpath.exists():
        zpath.unlink()
    n = 0
    with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in sorted(app.rglob("*")):
            if f.is_dir():
                continue
            arc = f.relative_to(stage).as_posix()
            zi = zipfile.ZipInfo.from_file(f, arc)
            zi.compress_type = zipfile.ZIP_DEFLATED
            execu = (not WIN) and (f.name in ("kinamp", "kinamp-cli", *(h[1] for h in HELPERS)) or f.suffix in (".so", ".dylib"))
            zi.external_attr = ((0o755 if execu else 0o644) | 0o100000) << 16
            z.writestr(zi, f.read_bytes(), compresslevel=9)
            n += 1
    print(f"{zpath} ({zpath.stat().st_size / 1e6:.1f} MB, {n} ficheros)")


if __name__ == "__main__":
    main()
