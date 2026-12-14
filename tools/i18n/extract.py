#!/usr/bin/env python3
"""Claves de traducción de Kinamp: extracción, comprobación y plantillas.

Recorre el código Rust y reúne los textos traducibles (texto fuente en español):

* `crates/kinamp-app/src`: argumentos literales de `tr("…")`, `trf!("…", …)`, `n_("…")`.
** `crates/plugins/*/src`: textos que los plugins dan al host (`label:`, `help:`, `button:`,
  `unit:`, `name:`, `description:`, el cuerpo de `fn name`/`fn description` y las etiquetas
  y ayudas de `float(…)`/`boolean(…)` de dsp_koni). El host los traduce al mostrarlos, sin
  cambiar el ABI de plugins. Los que no siguen ese patrón (opciones de `Choice` en
  constantes, estados) se listan con `n_("…")` en `PLUGIN_KEYS` de `i18n.rs`.
* `crates/vis_avs_proto/src`: nombres de efectos (`EFFECTS`).

Las etiquetas de menú `Texto\\tAtajo` se traducen por partes: el texto y cada tecla del atajo
(`Ctrl+Mayús+K` → «Mayús»).

Uso (solo biblioteca estándar, Python ≥ 3.11):

    python tools/i18n/extract.py                 # informe: claves sin traducir y sobrantes
    python tools/i18n/extract.py --check         # igual, sale con 1 si falta alguna (CI)
    python tools/i18n/extract.py --update        # reescribe lang/en.toml con todas las claves
                                                 # (las nuevas con "", las sobrantes se quitan)
    python tools/i18n/extract.py --template fr   # plantilla lang/fr.toml (vacía, con el inglés
                                                 # en comentario); si existe, la completa
    python tools/i18n/extract.py --template fr --out ruta.toml
"""

import argparse
import json
import os
import re
import sys
import tomllib

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
APP_SRC = os.path.join(ROOT, "crates", "kinamp-app", "src")
EN_TOML = os.path.join(ROOT, "crates", "kinamp-app", "lang", "en.toml")
# Fichero cuyo módulo de pruebas no se recorre (sus cadenas son de ejemplo).
I18N_RS = os.path.join(APP_SRC, "i18n.rs")
PLUGIN_SLOTS = {"label", "help", "button", "unit", "name", "description"}
# Teclas que no se traducen en los atajos de menú.
KEEP_KEYS = re.compile(r"^(Ctrl|Alt|Shift|Cmd|Tab|Esc|F\d+|.)$")


def tokens(src):
    """Tokens de Rust simplificados: ('str', texto) para literales de cadena, ('id', nombre)
    e ('op', carácter). Sin comentarios."""
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c.isspace():
            i += 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            depth, i = 1, i + 2
            while i < n and depth:
                if src.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif src.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
        elif c == '"' or (c in "bc" and src.startswith('"', i + 1)):
            start = i + (1 if c == '"' else 2)
            j = start
            while j < n and src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            yield ("str" if c == '"' else "bytes", unescape(src[start:j]))
            i = j + 1
        elif re.match(r'(b|c)?r#*"', src[i:i + 40]):
            m = re.match(r'(b|c)?r(#*)"', src[i:])
            close = '"' + m.group(2)
            j = src.find(close, i + m.end())
            yield ("str" if not m.group(1) else "bytes", src[i + m.end():j])
            i = j + len(close)
        elif c == "'":
            # Carácter ('a', '\n', '\'') o lifetime ('static).
            m = re.match(r"'(\\(u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'", src[i:])
            if m:
                i += m.end()
            else:
                i += 1
                while i < n and (src[i].isalnum() or src[i] == "_"):
                    i += 1
        elif c.isalpha() or c == "_":
            j = i
            while j < n and (src[j].isalnum() or src[j] == "_"):
                j += 1
            yield ("id", src[i:j])
            i = j
        else:
            yield ("op", c)
            i += 1


def unescape(s):
    out, i = [], 0
    while i < len(s):
        c = s[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        e = s[i + 1] if i + 1 < len(s) else ""
        if e == "\n" or e == "\r":
            i += 2
            while i < len(s) and s[i] in " \t\r\n":
                i += 1
            continue
        simple = {"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}
        if e in simple:
            out.append(simple[e])
            i += 2
        elif e == "x":
            out.append(chr(int(s[i + 2:i + 4], 16)))
            i += 4
        elif e == "u":
            j = s.index("}", i)
            out.append(chr(int(s[i + 3:j], 16)))
            i = j + 1
        else:
            out.append(e)
            i += 2
    return "".join(out)


def split_menu(key):
    """Claves de una etiqueta: `Texto\\tCtrl+Mayús+K` → ['Texto', 'Mayús']."""
    if "\t" not in key:
        return [key]
    text, keys = key.split("\t", 1)
    return [text] + [k for k in keys.split("+") if not KEEP_KEYS.match(k)]


def rs_files(d):
    for dp, dn, fn in os.walk(d):
        dn[:] = sorted(x for x in dn if x not in ("target", "tests"))
        for f in sorted(fn):
            if f.endswith(".rs"):
                yield os.path.join(dp, f)


def app_keys(path):
    src = open(path, encoding="utf-8").read()
    if path == I18N_RS:
        src = src.split("#[cfg(test)]")[0]
    t = list(tokens(src))
    for i, (k, v) in enumerate(t):
        if k != "id" or v not in ("tr", "trf", "n_") or (i and t[i - 1] == ("op", ".")):
            continue
        j = i + 1
        if v == "trf":
            if t[j:j + 1] != [("op", "!")]:
                continue
            j += 1
        if t[j:j + 1] == [("op", "(")] and j + 1 < len(t) and t[j + 1][0] == "str":
            yield t[j + 1][1]


def plugin_keys(path):
    t = list(tokens(open(path, encoding="utf-8").read()))
    for i, (k, v) in enumerate(t):
        if k != "id":
            continue
        # campo: "texto"
        if v in PLUGIN_SLOTS and t[i + 1:i + 2] == [("op", ":")] and i + 2 < len(t) and t[i + 2][0] == "str":
            # `name: "x".into()` (datos) no; `name: "x",` sí.
            if t[i + 3:i + 4] != [("op", ".")]:
                yield t[i + 2][1]
        # dsp_koni: float("clave", "Etiqueta", "Ayuda", …) / boolean(…)
        if v in ("float", "boolean") and t[i + 1:i + 2] == [("op", "(")] and all(
            i + 2 + 2 * k < len(t) and t[i + 2 + 2 * k][0] == "str" for k in range(3)
        ):
            yield t[i + 4][1]
            yield t[i + 6][1]
        # fn name(&self) -> &'static str { "texto" }
        if v == "fn" and t[i + 1:i + 2] in ([("id", "name")], [("id", "description")]):
            j = i + 2
            while j < len(t) and t[j] != ("op", "{"):
                j += 1
            if j + 2 < len(t) and t[j + 1][0] == "str" and t[j + 2] == ("op", "}"):
                yield t[j + 1][1]
        # pub const EFFECTS: [&str; N] = [ "…", … ];
        if v == "EFFECTS" and i and t[i - 1] == ("id", "const"):
            j = i
            while t[j] != ("op", "="):
                j += 1
            depth = 0
            for k2, v2 in t[j + 1:]:
                if k2 == "op" and v2 == "[":
                    depth += 1
                elif k2 == "op" and v2 == "]":
                    depth -= 1
                    if depth == 0:
                        break
                elif k2 == "str" and depth == 1:
                    yield v2


def collect():
    """Claves en orden de aparición: {clave: [fichero relativo, …]}."""
    keys = {}

    def add(k, path):
        for part in split_menu(k):
            if part.strip():
                keys.setdefault(part, [])
                rel = os.path.relpath(path, ROOT).replace(os.sep, "/")
                if rel not in keys[part]:
                    keys[part].append(rel)

    for p in rs_files(APP_SRC):
        for k in app_keys(p):
            add(k, p)
    plug = os.path.join(ROOT, "crates", "plugins")
    for d in sorted(os.listdir(plug)):
        for p in rs_files(os.path.join(plug, d, "src")):
            for k in plugin_keys(p):
                add(k, p)
    for p in rs_files(os.path.join(ROOT, "crates", "vis_avs_proto", "src")):
        for k in plugin_keys(p):
            add(k, p)
    return keys


def q(s):
    """Cadena básica de TOML."""
    return json.dumps(s, ensure_ascii=False)


def load(path):
    if not os.path.exists(path):
        return {}, {}
    with open(path, "rb") as f:
        d = tomllib.load(f)
    return d.get("language", {}), d.get("strings", {})


def write_pack(path, head, keys, strings, comment_from=None):
    lines = [
        "# Paquete de idioma de Kinamp. Formato: lang/README.md. Generado y actualizado con",
        "# tools/i18n/extract.py: clave = texto original en español, valor = traducción",
        '# ("" = sin traducir: se usa el idioma de reserva o el español).',
        "",
        "[language]",
    ]
    for k in ("name", "fallback"):
        if k in head:
            lines.append(f"{k} = {q(head[k])}")
    lines += ["", "[strings]"]
    last = None
    for k, files in keys.items():
        if files[0] != last:
            lines += ["", f"# {files[0]}"]
            last = files[0]
        if comment_from is not None and comment_from.get(k):
            lines.append(f"# en: {q(comment_from[k])}")
        lines.append(f"{q(k)} = {q(strings.get(k, ''))}")
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines) + "\n")


def main():
    for s in (sys.stdout, sys.stderr):
        s.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--check", action="store_true", help="código de salida 1 si falta alguna traducción inglesa")
    ap.add_argument("--update", action="store_true", help="reescribe lang/en.toml con todas las claves")
    ap.add_argument("--template", metavar="CÓDIGO", help="plantilla de un idioma nuevo (o completa la existente)")
    ap.add_argument("--out", help="ruta de la plantilla (por defecto, crates/kinamp-app/lang/<código>.toml)")
    a = ap.parse_args()

    keys = collect()
    head, en = load(EN_TOML)
    missing = [k for k in keys if not en.get(k)]
    extra = [k for k in en if k not in keys]

    if a.template:
        out = a.out or os.path.join(os.path.dirname(EN_TOML), f"{a.template}.toml")
        th, ts = load(out)
        th.setdefault("name", a.template)
        th.setdefault("fallback", "en")
        write_pack(out, th, keys, ts, comment_from=en)
        done = sum(1 for k in keys if ts.get(k))
        print(f"{out}: {done}/{len(keys)} traducidas")
        return 0

    if a.update:
        head.setdefault("name", "English")
        write_pack(EN_TOML, head, keys, en)
        print(f"{EN_TOML}: {len(keys)} claves ({len(missing)} sin traducir, {len(extra)} sobrantes quitadas)")
        return 0

    print(f"{len(keys)} claves; en.toml: {len(missing)} sin traducir, {len(extra)} sobrantes")
    for k in missing:
        print(f"  falta: {q(k)}  ({', '.join(keys[k])})")
    for k in extra:
        print(f"  sobra: {q(k)}")
    return 1 if a.check and missing else 0


if __name__ == "__main__":
    sys.exit(main())
