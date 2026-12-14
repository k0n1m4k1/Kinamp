"""Compila los shaders de vis_avs a SPIR-V con naga-cli 31 (`cargo install naga-cli`).

fx/<n>_<nombre>.glsl  → fx/<n>_<nombre>.spv  (con fx/common.glsl delante)
copy.frag, fxaa.frag → *.frag.spv (con lyric.glsl en lugar de `// @lyric`) ; fullscreen.vert → fullscreen.vert.spv

Uso: python build_fx.py   (desde cualquier carpeta)
"""
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent

# `main` real de cada efecto: el suyo (renombrado a `fx_main`) y el desenfoque de movimiento común.
EPILOGUE = """
void main() {
    fx_main();
    if (a.cfg.y > 0.0 && !fb_done) {
        color.rgb = mix(color.rgb, prev(uv), a.cfg.y);
    }
}
"""


def naga(src: pathlib.Path, dst: pathlib.Path, stage: str) -> None:
    r = subprocess.run(["naga", "--input-kind", "glsl", "--shader-stage", stage, "--keep-coordinate-space", str(src), str(dst)],
                       capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit(f"{src.name}:\n{r.stdout}{r.stderr}")


def main() -> None:
    common = (HERE / "fx" / "common.glsl").read_text(encoding="utf-8")
    pre_lines = common.count("\n")
    with tempfile.TemporaryDirectory() as tmp:
        for fx in sorted((HERE / "fx").glob("[0-9]*_*.glsl")):
            src = pathlib.Path(tmp) / (fx.stem + ".frag")
            body = fx.read_text(encoding="utf-8")
            if body.count("void main()") != 1:
                sys.exit(f"{fx.name}: debe tener un único `void main()`")
            body = body.replace("void main()", "void fx_main()") + EPILOGUE
            src.write_text(common + "\n" + body, encoding="utf-8")
            try:
                naga(src, fx.with_suffix(".spv"), "frag")
            except SystemExit as e:
                sys.exit(f"{e}\n(las líneas del efecto empiezan en la {pre_lines + 2})")
            print("ok", fx.name)
    lyric = (HERE / "lyric.glsl").read_text(encoding="utf-8")
    with tempfile.TemporaryDirectory() as tmp:
        for f in ["copy.frag", "fxaa.frag"]:
            body = (HERE / f).read_text(encoding="utf-8")
            if body.count("// @lyric") != 1:
                sys.exit(f"{f}: falta la línea `// @lyric`")
            src = pathlib.Path(tmp) / f
            src.write_text(body.replace("// @lyric", lyric), encoding="utf-8")
            naga(src, HERE / (f + ".spv"), "frag")
            print("ok", f)
    naga(HERE / "fullscreen.vert", HERE / "fullscreen.vert.spv", "vert")
    print("ok fullscreen.vert")


if __name__ == "__main__":
    main()
