#!/usr/bin/env python3
"""Genera la web de Kinamp para GitHub Pages (solo biblioteca estándar).

    python tools/build_site.py [carpeta]                 # por defecto _site/
    python tools/build_site.py --check <carpeta> <url> [--tries=5] [--wait=30]

Qué monta en la carpeta de salida:
    index.html, es/index.html   portadas de site/ (inglés y castellano), con {{VERSION}} sustituida
    style.css                   de site/
    img/                        capturas de docs/img/
    intro.mp3                   de assets/ (mini reproductor de la portada, player.js)
    manual/index.html           docs/manual.md (inglés) convertido a HTML
    es/manual/index.html        docs/manual.es.md convertido a HTML

Los .md siguen siendo la fuente (se leen igual en GitHub). El conversor cubre el subconjunto de
Markdown que usan los manuales: títulos #–####, párrafos, tablas con |, listas - y 1. anidadas
por sangría, citas >, **negrita**, *cursiva*, `código`, bloques ```, enlaces, imágenes y <kbd>.

--check pide a la web publicada cada fichero de la carpeta y comprueba que llega con su tamaño
exacto (un despliegue de Pages puede dejar ficheros vacíos sin dar error); reintenta los que fallan.
"""

import html
import posixpath
import re
import shutil
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/k0n1m4k1/Kinamp"
# idioma -> (fuente, carpeta de salida relativa, prefijo hasta la raíz del sitio, textos)
MANUALS = {
    "en": ("docs/manual.md", "manual", "../", {"home": "Home", "toc": "Contents", "other": "Español", "other_url": "../es/manual/", "source": "Edit on GitHub", "download": "Download",
           "desc": "Kinamp user manual: installation, shortcuts, equalizer, visualizations, radio, Spotify, plugins, privacy and every setting of the free Winamp-style audio player."}),
    "es": ("docs/manual.es.md", "es/manual", "../../", {"home": "Inicio", "toc": "Contenido", "other": "English", "other_url": "../../manual/", "source": "Editar en GitHub", "download": "Descargar",
           "desc": "Manual de Kinamp: instalación, atajos, ecualizador, visualizaciones, radio, Spotify, plugins, privacidad y todos los ajustes del reproductor libre estilo Winamp."}),
}
SITE = "https://k0n1m4k1.github.io/Kinamp/"
MANUAL_FILES = {"manual.es.md": "es/manual/", "manual.md": "manual/"}


def version():
    m = re.search(r'^\[workspace\.package\][^\[]*?^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M | re.S)
    return m.group(1)


# ------------------------------------------------------------------ Markdown -> HTML


def slug(text, used):
    """Ancla de un título, como las de GitHub (minúsculas, sin puntuación, espacios -> guiones)."""
    t = re.sub(r"<[^>]+>", "", text)
    t = re.sub(r"[`*_]|\[([^\]]*)\]\([^)]*\)", lambda m: m.group(1) or "", t)
    s = re.sub(r"[^\w\- ]", "", t.strip().lower()).replace(" ", "-")
    base, n = s, 1
    while s in used:
        s = f"{base}-{n}"
        n += 1
    used.add(s)
    return s


class Md:
    def __init__(self, root_prefix):
        self.prefix = root_prefix
        self.used = set()
        self.toc = []  # (nivel, ancla, texto)
        self.title = ""

    def url(self, u):
        if re.match(r"^(https?:|mailto:|#)", u):
            return u
        path, _, frag = u.partition("#")
        frag = "#" + frag if frag else ""
        if path in MANUAL_FILES:
            return self.prefix + MANUAL_FILES[path] + frag
        if path.startswith("img/"):
            return self.prefix + path + frag
        return f"{REPO}/blob/HEAD/" + posixpath.normpath("docs/" + path) + frag

    def inline(self, s):
        keep = []

        def stash(h):
            keep.append(h)
            return f"\x00{len(keep) - 1}\x00"

        s = re.sub(r"`([^`]+)`", lambda m: stash("<code>" + html.escape(m.group(1)) + "</code>"), s)
        s = re.sub(r"</?kbd>|<br>", lambda m: stash(m.group(0)), s)
        s = html.escape(s, quote=False)
        s = re.sub(r"!\[([^\]]*)\]\(([^)\s]+)\)", lambda m: stash(f'<img src="{html.escape(self.url(m.group(2)))}" alt="{html.escape(m.group(1))}" loading="lazy">'), s)
        s = re.sub(r"\[([^\]]+)\]\(([^)\s]+)\)", lambda m: f'<a href="{html.escape(self.url(m.group(2)))}">{m.group(1)}</a>', s)
        s = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", s)
        s = re.sub(r"(?<![\w*])\*([^*\s][^*]*)\*(?![\w*])", r"<em>\1</em>", s)
        return re.sub(r"\x00(\d+)\x00", lambda m: keep[int(m.group(1))], s)

    def convert(self, text):
        lines = text.replace("\r\n", "\n").split("\n")
        out, i, n = [], 0, len(lines)
        while i < n:
            ln = lines[i]
            if not ln.strip():
                i += 1
            elif ln.startswith("```"):
                j = i + 1
                while j < n and not lines[j].startswith("```"):
                    j += 1
                out.append("<pre><code>" + html.escape("\n".join(lines[i + 1 : j])) + "</code></pre>")
                i = j + 1
            elif m := re.match(r"^(#{1,4}) +(.*?)\s*#*$", ln):
                lvl, txt = len(m.group(1)), m.group(2)
                if lvl == 1 and not self.title:
                    self.title = re.sub(r"[`*]", "", txt)
                a = slug(txt, self.used)
                if lvl in (2, 3):
                    self.toc.append((lvl, a, re.sub(r"[`*]", "", txt)))
                out.append(f'<h{lvl} id="{a}">{self.inline(txt)}</h{lvl}>')
                i += 1
            elif re.match(r"^(-{3,}|\*{3,})\s*$", ln):
                out.append("<hr>")
                i += 1
            elif ln.lstrip().startswith("|") and i + 1 < n and re.match(r"^\s*\|?[\s:|-]+\|[\s:|-]*$", lines[i + 1]):
                rows = []
                while i < n and lines[i].lstrip().startswith("|"):
                    rows.append([c.strip() for c in re.split(r"(?<!\\)\|", lines[i].strip().strip("|"))])
                    i += 1
                h = "".join(f"<th>{self.inline(c)}</th>" for c in rows[0])
                b = "".join("<tr>" + "".join(f"<td>{self.inline(c)}</td>" for c in r) + "</tr>" for r in rows[2:])
                out.append(f'<div class="tbl"><table><thead><tr>{h}</tr></thead><tbody>{b}</tbody></table></div>')
            elif ln.startswith(">"):
                q = []
                while i < n and lines[i].startswith(">"):
                    q.append(lines[i][1:].lstrip())
                    i += 1
                out.append("<blockquote>" + Md.convert(self, "\n".join(q)) + "</blockquote>")
            elif re.match(r"^\s*([-*]|\d+\.) +", ln):
                i = self.list(lines, i, out)
            else:
                p = []
                while i < n and lines[i].strip() and not re.match(r"^(#{1,4} |```|>|\s*([-*]|\d+\.) +|\s*\|)", lines[i]):
                    p.append(lines[i].strip())
                    i += 1
                if not p:  # línea suelta que empieza como tabla sin serlo
                    p.append(lines[i].strip())
                    i += 1
                out.append("<p>" + self.inline(" ".join(p)) + "</p>")
        return "\n".join(out)

    def list(self, lines, i, out):
        """Lista anidada por sangría; las líneas de continuación (sangradas) siguen al elemento."""
        item = re.compile(r"^(\s*)([-*]|\d+\.) +(.*)$")
        base = len(item.match(lines[i]).group(1))
        tag = "ol" if item.match(lines[i]).group(2)[0].isdigit() else "ul"
        out.append(f"<{tag}>")
        n = len(lines)
        while i < n:
            m = item.match(lines[i])
            if not m or len(m.group(1)) < base:
                break
            if len(m.group(1)) > base:
                i = self.list(lines, i, out)
                continue
            text = [m.group(3)]
            i += 1
            while i < n and lines[i].strip() and not item.match(lines[i]) and lines[i].startswith(" "):
                text.append(lines[i].strip())
                i += 1
            out.append("<li>" + self.inline(" ".join(text)))
            if i < n and (m2 := item.match(lines[i])) and len(m2.group(1)) > base:
                i = self.list(lines, i, out)
            out.append("</li>")
            # una línea en blanco entre elementos no corta la lista
            if i + 1 < n and not lines[i].strip() and (m3 := item.match(lines[i + 1])) and len(m3.group(1)) >= base:
                i += 1
        out.append(f"</{tag}>")
        return i


PAGE = """<!DOCTYPE html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} – Kinamp</title>
<meta name="description" content="{desc}">
<link rel="canonical" href="{site}{dest}/">
<link rel="alternate" hreflang="en" href="{site}manual/">
<link rel="alternate" hreflang="es" href="{site}es/manual/">
<link rel="alternate" hreflang="x-default" href="{site}manual/">
<meta property="og:type" content="article">
<meta property="og:title" content="{title} – Kinamp">
<meta property="og:description" content="{desc}">
<meta property="og:image" content="{site}img/hero.png">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" type="image/png" href="{prefix}img/logo.png">
<link rel="stylesheet" href="{prefix}style.css">
</head>
<body class="manual">
<header class="bar">
  <a class="brand" href="{home_url}"><img src="{prefix}img/logo.png" alt="" width="28" height="28"> Kinamp <span class="ver">{version}</span></a>
  <nav><a href="{home_url}">{home}</a> <a href="{repo}/releases/latest">{download}</a> <a href="{repo}">GitHub</a> <a href="{other_url}">{other}</a></nav>
</header>
<div class="wrap">
<aside><h2>{toc_title}</h2>
<ul>
{toc}
</ul>
<p class="src"><a href="{repo}/blob/HEAD/{source_path}">{source}</a></p>
</aside>
<main>
{body}
</main>
</div>
</body>
</html>
"""


def build(out):
    out = Path(out)
    if out.exists():
        shutil.rmtree(out)
    shutil.copytree(ROOT / "site", out)
    shutil.copytree(ROOT / "docs" / "img", out / "img")
    # Intro del mini reproductor de la portada (site/player.js).
    shutil.copy2(ROOT / "assets" / "intro.mp3", out / "intro.mp3")
    ver = version()
    for page in out.rglob("*.html"):
        page.write_text(page.read_text(encoding="utf-8").replace("{{VERSION}}", ver), encoding="utf-8", newline="\n")
    for lang, (src, dest, prefix, tx) in MANUALS.items():
        md = Md(prefix)
        body = md.convert((ROOT / src).read_text(encoding="utf-8"))
        toc = "\n".join(f'<li class="l{lvl}"><a href="#{a}">{html.escape(t)}</a></li>' for lvl, a, t in md.toc)
        home_url = prefix if lang == "en" else prefix + "es/"
        page = PAGE.format(lang=lang, title=html.escape(md.title), prefix=prefix, site=SITE, dest=dest, desc=html.escape(tx["desc"]), version=ver, repo=REPO, toc=toc, toc_title=tx["toc"], body=body,
                           home=tx["home"], home_url=home_url, other=tx["other"], other_url=tx["other_url"], source=tx["source"], download=tx["download"], source_path=src)
        d = out / dest
        d.mkdir(parents=True, exist_ok=True)
        (d / "index.html").write_text(page, encoding="utf-8", newline="\n")
    check_links(out)
    files = [f for f in out.rglob("*") if f.is_file()]
    print(f"{out}: {len(files)} ficheros, {sum(f.stat().st_size for f in files) / 1e6:.2f} MB")


def check_links(out):
    """Enlaces e imágenes relativos de cada página: el fichero (y el ancla, si es del mismo sitio) debe existir."""
    bad = []
    for page in out.rglob("*.html"):
        text = page.read_text(encoding="utf-8")
        ids = {p: set(re.findall(r'\bid="([^"]+)"', p.read_text(encoding="utf-8"))) for p in [page]}
        for u in re.findall(r'(?:href|src)="([^"]+)"', text):
            u = html.unescape(u)
            if re.match(r"^(https?:|mailto:)", u):
                continue
            path, _, frag = u.partition("#")
            target = page if not path else (page.parent / urllib.parse.unquote(path))
            if target.is_dir():
                target = target / "index.html"
            if not target.is_file():
                bad.append(f"{page.relative_to(out)}: {u}")
            elif frag and target.suffix == ".html":
                if target not in ids:
                    ids[target] = set(re.findall(r'\bid="([^"]+)"', target.read_text(encoding="utf-8")))
                if urllib.parse.unquote(frag) not in ids[target]:
                    bad.append(f"{page.relative_to(out)}: {u} (ancla)")
    if bad:
        sys.exit("enlaces rotos:\n  " + "\n  ".join(bad))


# ------------------------------------------------------------------ comprobación de la web publicada


def check(folder, base, tries, wait):
    root = Path(folder)
    sizes = {f.relative_to(root).as_posix(): f.stat().st_size for f in root.rglob("*") if f.is_file()}
    pending, bad = sorted(sizes), []
    print(f"ficheros del sitio: {len(sizes)}")
    for attempt in range(1, tries + 1):
        bad = []
        for rel in pending:
            req = urllib.request.Request(base.rstrip("/") + "/" + urllib.parse.quote(rel), headers={"User-Agent": "pages-check", "Cache-Control": "no-cache"})
            try:
                with urllib.request.urlopen(req, timeout=30) as r:
                    got = len(r.read())
                if got != sizes[rel]:
                    bad.append((rel, f"{got} bytes servidos, {sizes[rel]} en el sitio"))
            except Exception as e:  # 404, tiempo agotado…
                bad.append((rel, str(e)))
        print(f"intento {attempt}: {len(bad)} de {len(pending)} mal")
        if not bad:
            print("todo llega entero")
            return 0
        pending = [rel for rel, _ in bad]
        if attempt < tries:
            time.sleep(wait)
    for rel, why in bad:
        print(f"MAL {rel}: {why}")
    print(f"::error::{len(bad)} ficheros de la web publicada no llegan enteros: vuelve a lanzar el workflow Pages")
    return 1


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    opts = dict(a[2:].split("=", 1) for a in sys.argv[1:] if a.startswith("--") and "=" in a)
    if "--check" in sys.argv[1:]:
        if len(args) != 2:
            sys.exit(__doc__)
        sys.exit(check(args[0], args[1], int(opts.get("tries", 5)), float(opts.get("wait", 30))))
    build(args[0] if args else ROOT / "_site")


if __name__ == "__main__":
    main()
