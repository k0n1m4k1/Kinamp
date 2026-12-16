#!/usr/bin/env python3
"""Genera la web de Kinamp para GitHub Pages (solo biblioteca estándar).

    python tools/build_site.py [carpeta]                 # por defecto _site/
    python tools/build_site.py --check <carpeta> <url> [--tries=5] [--wait=30]

Qué monta en la carpeta de salida:
    index.html, es/index.html   portadas de site/ (inglés y castellano), con {{VERSION}} sustituida
    style.css                   de site/
    img/                        capturas de docs/img/
    intro.mp3                   de assets/ (mini reproductor de la portada, player.js)
    privacy/, code-signing/…    políticas de docs/privacy*.md y docs/code-signing*.md, en los dos idiomas
    manual/, es/manual/         docs/manual.md y docs/manual.es.md convertidos a HTML: un índice y una
                                página por tema, según docs/manual-pages.json (título, descripción y
                                anclas de los ## que agrupa; mismo orden en los dos idiomas)
    sitemap.xml                 todas las páginas, con su pareja en el otro idioma

El pie (FOOTER) es el mismo en todas: las portadas lo piden con {{FOOTER}}.

Los .md siguen siendo la fuente (se leen igual en GitHub). El conversor cubre el subconjunto de
Markdown que usan los manuales: títulos #–####, párrafos, tablas con |, listas - y 1. anidadas
por sangría, citas >, **negrita**, *cursiva*, `código`, bloques ```, enlaces, imágenes y <kbd>.

--check pide a la web publicada cada fichero de la carpeta y comprueba que llega con su tamaño
exacto (un despliegue de Pages puede dejar ficheros vacíos sin dar error); reintenta los que fallan.
"""

import html
import json
import posixpath
import re
import shutil
import struct
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/k0n1m4k1/Kinamp"
# idioma -> (fuente, carpeta de salida relativa, prefijo hasta la raíz del sitio, textos)
MANUALS = {
    "en": ("docs/manual.md", "manual", "../", {"home": "Home", "toc": "Contents", "other": "Español", "source": "Edit on GitHub", "download": "Download",
           "title": "Kinamp manual: install, skins, Spotify, radio and formats",
           "desc": "Kinamp user manual: installation, shortcuts, equalizer, visualizations, radio, Spotify, plugins, privacy and every setting of the free Winamp-style audio player."}),
    "es": ("docs/manual.es.md", "es/manual", "../../", {"home": "Inicio", "toc": "Contenido", "other": "English", "source": "Editar en GitHub", "download": "Descargar",
           "title": "Manual de Kinamp: instalar, skins, Spotify, radio y formatos",
           "desc": "Manual de Kinamp: instalación, atajos, ecualizador, visualizaciones, radio, Spotify, plugins, privacidad y todos los ajustes del reproductor libre estilo Winamp."}),
}
SITE = "https://kinamp.es/"
# Políticas: (fuente, ruta de salida, título, descripción) por idioma; mismo orden en los dos.
POLICIES = {
    "en": [("docs/privacy.md", "privacy/", "Privacy policy – Kinamp", "Kinamp sends no data: no telemetry, no accounts and no network access unless you ask for it. Nor does this website track you."),
           ("docs/code-signing.md", "code-signing/", "Code signing policy – Kinamp", "How Kinamp releases are built, what is signed and how to verify a download: GitHub Actions from public source, SHA-256 and build attestations.")],
    "es": [("docs/privacy.es.md", "es/privacidad/", "Política de privacidad – Kinamp", "Kinamp no envía datos: sin telemetría, sin cuentas y sin conexiones que no pida usted. Esta web tampoco rastrea."),
           ("docs/code-signing.es.md", "es/firma-de-codigo/", "Política de firma de código – Kinamp", "Cómo se compilan las versiones de Kinamp, qué va firmado y cómo comprobar una descarga: GitHub Actions, SHA-256 y atestaciones.")],
}
# Pie de todas las páginas. {r} = raíz del sitio; {h} = portada del idioma; {repo} = GitHub.
FOOTER = {
    "en": """<footer><div class="foot">
  <div class="cols">
    <div><a class="brand" href="{h}"><img src="{r}img/logo.png" alt="" width="28" height="28"> KINAMP</a>
      <p>The classic player, rebuilt in Rust: skins, library, radio and hi-fi sound, with no telemetry. Free software, made in Spain by <a href="https://github.com/k0n1m4k1">@k0n1m4k1</a>.</p></div>
    <div><h2>Project</h2><ul>
      <li><a href="{repo}">Source code</a></li>
      <li><a href="{repo}/releases">Releases</a></li>
      <li><a href="{repo}/issues">Report an issue</a></li>
      <li><a href="https://konisynth.es/">KoniSynth, our synthesizer</a></li></ul></div>
    <div><h2>Documents</h2><ul>
      <li><a href="{r}manual/">Manual</a></li>
      <li><a href="{r}manual/troubleshooting/">Troubleshooting</a></li>
      <li><a href="{r}privacy/">Privacy policy</a></li>
      <li><a href="{r}code-signing/">Code signing policy</a></li></ul></div>
    <div><h2>Licenses</h2><ul>
      <li><a href="{repo}/blob/HEAD/LICENSE">AGPL-3.0</a></li>
      <li><a href="{repo}/blob/HEAD/NOTICE.md">Third-party notices and trademarks</a></li></ul></div>
  </div>
  <p class="legal">Kinamp is a tribute to Winamp and is not affiliated with Winamp, Nullsoft, Spotify, Apple, Google, Amazon, SoundCloud, Last.fm or any other brand mentioned. Names and trademarks belong to their owners and only describe compatibility. Album covers in the screenshots belong to their artists and labels.</p>
</div></footer>""",
    "es": """<footer><div class="foot">
  <div class="cols">
    <div><a class="brand" href="{h}"><img src="{r}img/logo.png" alt="" width="28" height="28"> KINAMP</a>
      <p>El reproductor clásico, rehecho en Rust: skins, biblioteca, radio y sonido de alta fidelidad, sin telemetría. Software libre hecho en España por <a href="https://github.com/k0n1m4k1">@k0n1m4k1</a>.</p></div>
    <div><h2>Proyecto</h2><ul>
      <li><a href="{repo}">Código fuente</a></li>
      <li><a href="{repo}/releases">Versiones</a></li>
      <li><a href="{repo}/issues">Avisar de un problema</a></li>
      <li><a href="https://konisynth.es/">KoniSynth, nuestro sintetizador</a></li></ul></div>
    <div><h2>Documentos</h2><ul>
      <li><a href="{r}es/manual/">Manual</a></li>
      <li><a href="{r}es/manual/solucion-de-problemas/">Solución de problemas</a></li>
      <li><a href="{r}es/privacidad/">Política de privacidad</a></li>
      <li><a href="{r}es/firma-de-codigo/">Política de firma de código</a></li></ul></div>
    <div><h2>Licencias</h2><ul>
      <li><a href="{repo}/blob/HEAD/LICENSE">AGPL-3.0</a></li>
      <li><a href="{repo}/blob/HEAD/NOTICE.md">Avisos de terceros y marcas</a></li></ul></div>
  </div>
  <p class="legal">Kinamp es un homenaje a Winamp y no está afiliado a Winamp, Nullsoft, Spotify, Apple, Google, Amazon, SoundCloud, Last.fm ni a ninguna otra marca citada. Los nombres y las marcas son de sus titulares y solo describen compatibilidad. Las portadas de discos de las capturas son de sus artistas y discográficas.</p>
</div></footer>""",
}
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
        if u.startswith(SITE):  # enlaces a la propia web: relativos, para que valgan también en local
            return self.prefix + u[len(SITE):]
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
<title>{title}</title>
<meta name="description" content="{desc}">
<meta name="robots" content="index,follow,max-image-preview:large">
<link rel="canonical" href="{site}{path}">
<link rel="alternate" hreflang="en" href="{site}{path_en}">
<link rel="alternate" hreflang="es" href="{site}{path_es}">
<link rel="alternate" hreflang="x-default" href="{site}{path_en}">
<meta property="og:type" content="article">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{desc}">
<meta property="og:url" content="{site}{path}">
<meta property="og:site_name" content="Kinamp">
<meta property="og:locale" content="{locale}">
<meta property="og:image" content="{site}{og_image}">
<meta name="twitter:card" content="summary_large_image">
<link rel="icon" type="image/png" href="{prefix}img/logo.png">
<link rel="stylesheet" href="{prefix}style.css">
<script type="application/ld+json">{jsonld}</script>
</head>
<body class="manual">
<header class="bar">
  <a class="brand" href="{home_url}"><img src="{prefix}img/logo.png" alt="" width="28" height="28"> Kinamp <span class="ver">{version}</span></a>
  <nav><a href="{home_url}">{home}</a> <a href="{repo}/releases/latest">{download}</a> <a href="{repo}">GitHub</a> <a href="{other_url}" lang="{other_lang}">{other}</a></nav>
</header>
<div class="wrap">
<aside><p class="toc-h">{toc_title}</p>
<ul>
{toc}
</ul>
<p class="src"><a href="{repo}/blob/HEAD/{source_path}">{source}</a></p>
</aside>
<main>
{crumbs}{body}
{pager}</main>
</div>
{footer}
{script}</body>
</html>
"""


def footer(lang, root):
    return FOOTER[lang].format(r=root, h=(root or "./") if lang == "en" else root + "es/", repo=REPO)


def manual_pages(lang, sections):
    """Páginas del manual de un idioma: [(ruta, entrada de manual-pages.json, html, script)]; la primera, el índice.

    El .md se convierte entero (así las anclas son las de GitHub) y se reparte por sus títulos ##.
    Los enlaces #ancla se reescriben a la página donde ha quedado esa ancla."""
    src, dest, prefix, _ = MANUALS[lang]
    text = (ROOT / src).read_text(encoding="utf-8")

    def split(root):
        parts = re.split(r'(?=<h2 id=")', Md(root).convert(text))
        return parts[0], {re.match(r'<h2 id="([^"]+)"', p).group(1): p for p in parts[1:]}

    intro, _ = split(prefix)
    _, parts = split(prefix + "../")
    used = [a for sec in sections for a in sec["h2"]]
    if sorted(used) != sorted(parts):
        sys.exit(f"{src}: docs/manual-pages.json no cuadra con los títulos ##: {sorted(set(used) ^ set(parts))}")
    where = {i: sec["slug"] for sec in sections for a in sec["h2"] for i in re.findall(r'\bid="([^"]+)"', parts[a])}

    def links(h, rel):
        def fix(m):
            slug_ = where.get(urllib.parse.unquote(m.group(1)))
            return f'href="{rel}{slug_}/#{m.group(1)}"' if slug_ else m.group(0)

        return re.sub(r'href="#([^"]+)"', fix, h)

    topics = "\n".join(f'<li><a href="{x["slug"]}/">{html.escape(x["h1"])}</a><br>{html.escape(x["desc"])}</li>' for x in sections)
    # Los enlaces antiguos a manual/#ancla llevan a la página que tiene ahora esa sección.
    script = (
        "<script>(function(){var m=" + json.dumps(where, ensure_ascii=False) + ",a=decodeURIComponent(location.hash.slice(1));"
        'if(Object.prototype.hasOwnProperty.call(m,a))location.replace(m[a]+"/#"+encodeURIComponent(a))})()</script>\n'
    )
    pages = [(f"{dest}/", None, links(intro, "") + f'\n<ul class="topics">\n{topics}\n</ul>', script)]
    for sec in sections:
        body = "\n".join(parts[a] for a in sec["h2"])
        h1 = html.escape(sec["h1"])
        if len(sec["h2"]) == 1:  # una sola sección: su título pasa a ser el de la página y suben los ###
            body = re.sub(r'^<h2 id="([^"]+)">.*?</h2>', lambda m: f'<h1 id="{m.group(1)}">{h1}</h1>', body, count=1, flags=re.S)
            body = re.sub(r"<(/?)h3\b", r"<\1h2", body)
        else:
            body = f"<h1>{h1}</h1>\n" + body
        pages.append((f'{dest}/{sec["slug"]}/', sec, links(body, "../"), ""))
    return pages


def build_manuals(out, ver):
    sections = json.loads((ROOT / "docs" / "manual-pages.json").read_text(encoding="utf-8"))
    built = {lang: manual_pages(lang, sections[lang]) for lang in MANUALS}
    for lang, pages in built.items():
        src, dest, root, tx = MANUALS[lang]
        other_lang = "es" if lang == "en" else "en"
        for n, (path, sec, body, script) in enumerate(pages):
            prefix, index = (root + "../", "../") if sec else (root, "")
            paths = {k: built[k][n][0] for k in built}
            info = sec or tx
            toc = []
            for x in sections[lang]:
                on = ' class="on"' if x is sec else ""
                toc.append(f'<li{on}><a href="{index}{x["slug"]}/">{html.escape(x["h1"])}</a></li>')
                if on:
                    toc += [f'<li class="l3"><a href="#{a}">{re.sub("<[^>]+>", "", t)}</a></li>' for a, t in re.findall(r'<h2 id="([^"]+)">(.*?)</h2>', body)]
            home_url = prefix if lang == "en" else prefix + "es/"
            trail = [("Kinamp", "" if lang == "en" else "es/"), ("Manual", f"{dest}/")]
            crumbs = pager = ""
            if sec:
                trail.append((sec["h1"], path))
                crumbs = f'<p class="crumbs"><a href="{home_url}">Kinamp</a> › <a href="../">Manual</a></p>\n'
                prev, nxt = pages[n - 1][1], pages[n + 1][1] if n + 1 < len(pages) else None
                pager = '<nav class="pager">'
                pager += f'<a href="../{prev["slug"]}/">← {html.escape(prev["h1"])}</a>' if prev else "<span></span>"
                pager += f'<a href="../{nxt["slug"]}/">{html.escape(nxt["h1"])} →</a>' if nxt else "<span></span>"
                pager += "</nav>\n"
            ld = {"@context": "https://schema.org", "@type": "BreadcrumbList", "itemListElement": [{"@type": "ListItem", "position": i, "name": t, "item": SITE + u} for i, (t, u) in enumerate(trail, 1)]}
            page = PAGE.format(
                lang=lang, title=html.escape(info["title"]), desc=html.escape(info["desc"]), site=SITE, path=path, path_en=paths["en"], path_es=paths["es"],
                locale="en_US" if lang == "en" else "es_ES", og_image="img/hero.png" if lang == "en" else "img/es/hero.png", prefix=prefix,
                jsonld=json.dumps(ld, ensure_ascii=False), home_url=home_url, version=ver, home=tx["home"], repo=REPO, download=tx["download"],
                other=tx["other"], other_lang=other_lang, other_url=prefix + paths[other_lang], toc_title=tx["toc"], toc="\n".join(toc),
                source_path=src, source=tx["source"], crumbs=crumbs, body=body, pager=pager, script=script, footer=footer(lang, prefix),
            )
            d = out / path
            d.mkdir(parents=True, exist_ok=True)
            (d / "index.html").write_text(page, encoding="utf-8", newline="\n")
    # Políticas: páginas sueltas con la misma plantilla; el índice lateral son sus propios títulos.
    for lang, items in POLICIES.items():
        tx, other_lang = MANUALS[lang][3], "es" if lang == "en" else "en"
        for n, (src, path, title, desc) in enumerate(items):
            prefix = "../" * path.count("/")
            md = Md(prefix)
            body = md.convert((ROOT / src).read_text(encoding="utf-8"))
            paths = {k: POLICIES[k][n][1] for k in POLICIES}
            home_url = prefix if lang == "en" else prefix + "es/"
            ld = {"@context": "https://schema.org", "@type": "WebPage", "name": title, "url": SITE + path, "inLanguage": lang}
            page = PAGE.format(
                lang=lang, title=html.escape(title), desc=html.escape(desc), site=SITE, path=path, path_en=paths["en"], path_es=paths["es"],
                locale="en_US" if lang == "en" else "es_ES", og_image="img/hero.png" if lang == "en" else "img/es/hero.png", prefix=prefix,
                jsonld=json.dumps(ld, ensure_ascii=False), home_url=home_url, version=ver, home=tx["home"], repo=REPO, download=tx["download"],
                other=tx["other"], other_lang=other_lang, other_url=prefix + paths[other_lang], toc_title=tx["toc"],
                toc="\n".join(f'<li><a href="#{a}">{html.escape(x)}</a></li>' for _, a, x in md.toc),
                source_path=src, source=tx["source"], crumbs=f'<p class="crumbs"><a href="{home_url}">Kinamp</a></p>\n', body=body, pager="", script="", footer=footer(lang, prefix),
            )
            (out / path).mkdir(parents=True, exist_ok=True)
            (out / path / "index.html").write_text(page, encoding="utf-8", newline="\n")
    # Mapa del sitio: las portadas, las políticas y cada página del manual, con su pareja en el otro idioma.
    x = ['<?xml version="1.0" encoding="UTF-8"?>', '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">']
    for en, es in [("", "es/")] + [(a[1], b[1]) for a, b in zip(POLICIES["en"], POLICIES["es"], strict=True)] + [(a[0], b[0]) for a, b in zip(built["en"], built["es"], strict=True)]:
        alt = "".join(f'\n    <xhtml:link rel="alternate" hreflang="{k}" href="{SITE}{u}"/>' for k, u in (("en", en), ("es", es), ("x-default", en)))
        x += [f"  <url><loc>{SITE}{u}</loc>{alt}\n  </url>" for u in (en, es)]
    (out / "sitemap.xml").write_text("\n".join(x + ["</urlset>", ""]), encoding="utf-8", newline="\n")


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
        lang, root = ("es", "../") if page.parent.name == "es" else ("en", "")
        page.write_text(page.read_text(encoding="utf-8").replace("{{VERSION}}", ver).replace("{{FOOTER}}", footer(lang, root)), encoding="utf-8", newline="\n")
    build_manuals(out, ver)
    for page in out.rglob("*.html"):
        page.write_text(optimize_images(page, page.read_text(encoding="utf-8")), encoding="utf-8", newline="\n")
    check_links(out)
    files = [f for f in out.rglob("*") if f.is_file()]
    print(f"{out}: {len(files)} ficheros, {sum(f.stat().st_size for f in files) / 1e6:.2f} MB")


def image_size(path):
    """(ancho, alto) de un PNG o JPEG leyendo solo su cabecera; None si no lo reconoce."""
    b = path.read_bytes()
    if b[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", b[16:24])
    if b[:2] == b"\xff\xd8":
        i = 2
        while i + 9 < len(b) and b[i] == 0xFF:
            if 0xC0 <= b[i + 1] <= 0xCF and b[i + 1] not in (0xC4, 0xC8, 0xCC):
                h, w = struct.unpack(">HH", b[i + 5:i + 9])
                return w, h
            i += 2 + struct.unpack(">H", b[i + 2:i + 4])[0]
    return None


def optimize_images(page, text):
    """En cada <img> local: añade width/height (sin saltos al cargar) y usa el .webp de al lado si existe.
    Las etiquetas og:image y los README siguen con el PNG."""

    def fix(m):
        tag = m.group(0)
        src = re.search(r'src="([^":]+)"', tag)
        f = page.parent / urllib.parse.unquote(html.unescape(src.group(1))) if src else None
        if not f or not f.is_file():
            return tag
        size = image_size(f)
        if size and "width=" not in tag:
            tag = tag[:-1] + f' width="{size[0]}" height="{size[1]}">'
        if f.suffix == ".png" and f.with_suffix(".webp").is_file():
            tag = tag.replace(src.group(1), src.group(1)[:-4] + ".webp")
        return tag

    return re.sub(r"<img [^>]*>", fix, text)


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
