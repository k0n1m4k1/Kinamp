#!/usr/bin/env python3
"""Comprueba los fotogramas que deja el test `effect_shots` de vis_avs y los pasa a PNG.

    KINAMP_AVS_SHOTS=<carpeta> cargo test --release -p vis_avs -- --ignored effect_shots
    python tools/check_avs_shots.py <carpeta> [--all] [--png <carpeta>]

Cada `fx<n>.bgra` es u32 ancho, u32 alto (little-endian) y los píxeles BGRA. Falla (código 1)
si no hay ninguno, si con `--all` falta el de algún efecto (uno por `shaders/fx/<n>_*.glsl`),
si un fichero está truncado o si un fotograma es de un solo color (el render no dibujó).
Sirve para probar el render sin ventana donde no se puede mirar: los runners de macOS de CI
(MoltenVK). Solo biblioteca estándar.
"""

import re
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FX = ROOT / "crates" / "vis_avs_render" / "shaders" / "fx"


def png(path, w, h, bgra):
    """PNG RGB de 8 bit (sin alfa: el del fotograma es memoria del efecto, no opacidad)."""
    rows = bytearray()
    for y in range(h):
        row = bgra[y * w * 4 : (y + 1) * w * 4]
        rgb = bytearray(w * 3)
        rgb[0::3], rgb[1::3], rgb[2::3] = row[2::4], row[1::4], row[0::4]
        rows += b"\x00" + rgb

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b""))


def main():
    args = sys.argv[1:]
    want_all = "--all" in args
    png_dir = Path(args[args.index("--png") + 1]) if "--png" in args else None
    pos = [a for i, a in enumerate(args) if not a.startswith("--") and (i == 0 or args[i - 1] != "--png")]
    if len(pos) != 1:
        sys.exit(__doc__)
    shots = Path(pos[0])
    files = {int(m.group(1)): f for f in shots.glob("fx*.bgra") if (m := re.fullmatch(r"fx(\d+)\.bgra", f.name))}
    if not files:
        sys.exit(f"{shots}: sin fotogramas (fx<n>.bgra)")
    bad = []
    if want_all:
        effects = sorted(int(m.group(1)) for f in FX.glob("*.glsl") if (m := re.match(r"(\d+)_", f.name)))
        bad += [f"fx{n}: falta el fotograma" for n in effects if n not in files]
    if png_dir:
        png_dir.mkdir(parents=True, exist_ok=True)
    for n, f in sorted(files.items()):
        data = f.read_bytes()
        w, h = struct.unpack_from("<II", data) if len(data) >= 8 else (0, 0)
        px = data[8:]
        if w == 0 or h == 0 or len(px) != w * h * 4:
            bad.append(f"fx{n}: fichero truncado ({w}x{h}, {len(px)} B)")
            continue
        # Colores distintos sin contar el alfa, sobre una muestra regular (≈ 16 000 píxeles).
        step = max(1, (w * h) // 16000)
        colors = {px[i * 4 : i * 4 + 3] for i in range(0, w * h, step)}
        lit = sum(1 for c in colors if max(c) > 16)
        print(f"fx{n}: {w}x{h}, {len(colors)} colores en la muestra ({lit} no negros)")
        if len(colors) < 2 or lit == 0:
            bad.append(f"fx{n}: fotograma vacío o de un solo color")
        if png_dir:
            png(png_dir / f"fx{n}.png", w, h, px)
    if bad:
        sys.exit("\n".join(bad))
    print(f"{len(files)} fotogramas correctos")


if __name__ == "__main__":
    main()
