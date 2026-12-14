"""Deduplicación del catálogo de emisoras (la usan build.py e import_all.py).

Una misma emisora aparece varias veces con servidores o espejos distintos y con el nombre o
la comunidad escritos de otra forma («Cope (Valencia)» / «COPE Valencia», «Comunitat
Valenciana» / «Comunidad Valenciana» / «País Valencià»). Se agrupan:

1. Por URL: `url_key` (igual que `kinamp_stations::url_key`: sin http/https ni puerto por
   defecto, espejos de zeno.fm, sin «/;» de SHOUTcast v1).
2. Por nombre: mismo país y mismo nombre normalizado (sin tildes, mayúsculas, espacios ni
   signos; «+» cuenta: «Cadena SER +» es otra emisora) y región compatible (la misma
   comunidad canónica, o una de las dos sin región). Si en el grupo hay varias regiones
   distintas, cada una es una emisora y las que no tienen región van con la principal.

De cada grupo queda una ficha: la principal es la de más prioridad (recorrido de
emisora.org.es, comprobada en línea, más clics, más bitrate); las demás URLs pasan a `alt`
(en ese orden, sin repetir, hasta MAX_ALT) y los campos que le falten se toman de las otras.
"""

import re
import unicodedata

MAX_ALT = 5


def _ascii_lower(s: str) -> str:
    return "".join(c.lower() if c.isascii() else c for c in s)


def url_key(u: str) -> str:
    """Igual que kinamp_stations::url_key (cambiar los dos a la vez)."""
    u = u.strip().split("#", 1)[0]
    i = u.find("://")
    if i < 0:
        return u.rstrip("/")
    scheme = _ascii_lower(u[:i])
    after = u[i + 3:]
    m = re.search(r"[/?]", after)
    host_end = m.start() if m else len(after)
    host = _ascii_lower(after[:host_end])
    rest = after[host_end:]
    if scheme in ("http", "https"):
        for p in (":80", ":443"):
            if host.endswith(p):
                host = host[: -len(p)]
        scheme = ""
    if host.endswith(".zeno.fm"):
        h = host[: -len(".zeno.fm")]
        if (h.startswith("stream-") or h.startswith("node-")) and "-" in h:
            n = h.split("-", 1)[1]
            if n and n.isascii() and n.isdigit():
                host = "stream.zeno.fm"
    q = rest.find("?")
    path, query = (rest[:q], rest[q:]) if q >= 0 else (rest, "")
    path = path.rstrip("/")
    for tail in ("/;stream.mp3", "/;"):
        if path.endswith(tail):
            path = path[: -len(tail)].rstrip("/")
    return f"{scheme}//{host}{path}{query}"


def fold(s: str | None) -> str:
    """Sin tildes, minúsculas, signos → espacio, espacios simples."""
    s = unicodedata.normalize("NFKD", s or "")
    s = "".join(c for c in s if unicodedata.category(c) != "Mn").lower()
    return " ".join("".join(c if c.isalnum() else " " for c in s).split())


def name_key(n: str | None) -> str:
    s = unicodedata.normalize("NFKD", n or "")
    return "".join(c for c in s if unicodedata.category(c) != "Mn" and (c.isalnum() or c == "+")).lower()


# Comunidades autónomas: variantes (otras lenguas, provincias, ciudades) → nombre canónico
# (el del recorrido de emisora.org.es). Claves ya pasadas por fold().
_ES_REGIONS = {
    "Comunitat Valenciana": "comunitat valenciana|comunidad valenciana|pais valencia|regne de valencia|valencia|alicante|alacant|castellon|castello|valencia castellon|sagunto|elche|elx",
    "Cataluña": "cataluna|catalunya|catalonia|catalunya cataluna|catalunya central|barcelona|girona|gerona|lleida|lerida|tarragona|camp de tarragona|terres de l ebre|penedes|parets del valles",
    "Madrid": "madrid|comunidad de madrid|madrid comunidad de",
    "Andalucía": "andalucia|malaga|sevilla|granada|almeria|huelva|jaen|cadiz|cordoba|marbella|costa del sol|jerez|alhama granada andalucia|alanis sevilla|alcala de guadaira",
    "Galicia": "galicia|galiza|a coruna|la coruna|coruna|ourense|orense|lugo|lugo galicia|pontevedra|vigo pontevedra|pontevedra galicia|santiago|vigo",
    "Illes Balears": "illes balears|islas baleares|baleares|balearic islands|balears|balearics|ibiza|eivissa|mallorca|menorca|formentera|palma de mallorca",
    "Canarias": "canarias|islas canarias|canary islands|tenerife|тенерифе|gran canaria|lanzarote|las palmas de gran canaria|santa cruz de tenerife|la gomera|islas canarias las palmas de gran canaria|stc tf",
    "País Vasco": "pais vasco|basque country|euskadi|euskal herria|bizkaia|vizcaya|gipuzkoa|gipuzcoa|guipuzcoa|araba|alava|bilbao",
    "Principado de Asturias": "asturias|principado de asturias|asturias principado de|aviles|oviedo|gijon",
    "Navarra": "navarra|comunidad foral de navarra|nafarroa",
    "Región de Murcia": "region de murcia|murcia|cieza|cartagena",
    "Castilla y León": "castilla y leon|burgos|salamanca|valladolid|soria|segovia|ponferrada|medina del campo|leon|zamora|palencia|avila",
    "Castilla-La Mancha": "castilla la mancha|toledo|cuenca|albacete|ciudad real|guadalajara",
    "Aragón": "aragon|zaragoza|huesca|teruel",
    "Cantabria": "cantabria|santander",
    "Extremadura": "extremadura|badajoz|caceres",
    "La Rioja": "la rioja|rioja|logrono",
    "Ceuta": "ceuta",
    "Melilla": "melilla",
}
ES_REGION = {v: canon for canon, vs in _ES_REGIONS.items() for v in vs.split("|")}
# Sin región útil (comodín al comparar).
_NO_REGION = {"", "nacional", "spain", "espana", "sp", "es", "world", "tokyo", "bavaria", "medellin", "international"}


def canon_region(country: str | None, community: str | None) -> str | None:
    """Comunidad canónica (España) o la original; None si no hay."""
    if not community:
        return None
    if country == "ES":
        return ES_REGION.get(fold(community), community)
    return community


def region_key(e: dict) -> str:
    """Clave de región para comparar ('' = comodín)."""
    k = fold(canon_region(e.get("country"), e.get("community")))
    return "" if k in _NO_REGION else k


def priority(e: dict):
    """Menor = mejor."""
    ok = (e.get("check") or {}).get("status") == "ok"
    return (e.get("_src", 1), not ok, -(e.get("clicks") or 0), -(e.get("bitrate") or 0))


FILL = ("codec", "bitrate", "genre", "country", "community", "province", "city")


def dedupe(rows: list[dict], stats) -> list[dict]:
    """Agrupa duplicados. Cada fila puede traer `_keys` (claves de URL extra, p. ej. la
    url_resolved de Radio Browser) y `_src` (0 = recorrido, 1 = Radio Browser); se quitan."""
    n = len(rows)
    parent = list(range(n))

    def find(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    def union(a, b):
        a, b = find(a), find(b)
        if a != b:
            parent[max(a, b)] = min(a, b)

    def keys(e):
        ks = [url_key(e["url"])] + [url_key(a) for a in e.get("alt", [])]
        return ks + [k for k in e.get("_keys", []) if k not in ks]

    by_url: dict[str, int] = {}
    url_merges = 0
    for i, e in enumerate(rows):
        for k in keys(e):
            if k in by_url:
                if find(by_url[k]) != find(i):
                    url_merges += 1
                union(by_url[k], i)
            else:
                by_url[k] = i
    # Por nombre: entre grupos ya formados, por (país, nombre) y región compatible.
    by_name: dict[tuple, list[int]] = {}
    for i, e in enumerate(rows):
        nk = name_key(e.get("name"))
        if nk:
            by_name.setdefault((e.get("country") or "", nk), []).append(i)
    name_merges = 0
    for idx in by_name.values():
        if len(idx) < 2:
            continue
        idx.sort(key=lambda i: priority(rows[i]))
        regions: dict[str, int] = {}
        loose = []
        for i in idx:
            r = region_key(rows[i])
            if not r:
                loose.append(i)
            elif r in regions:
                if find(regions[r]) != find(i):
                    name_merges += 1
                union(regions[r], i)
            else:
                regions[r] = i
        if loose:
            anchor = next(iter(regions.values()), loose[0])
            for i in loose:
                if find(anchor) != find(i):
                    name_merges += 1
                union(anchor, i)
    groups: dict[int, list[int]] = {}
    for i in range(n):
        groups.setdefault(find(i), []).append(i)
    out = []
    for g in groups.values():
        g.sort(key=lambda i: priority(rows[i]))
        best = {k: v for k, v in rows[g[0]].items() if not k.startswith("_") and k != "alt"}
        seen = {url_key(best["url"])}
        alt = []
        for i in g:
            e = rows[i]
            for u in [e["url"]] + e.get("alt", []):
                k = url_key(u)
                if k not in seen:
                    seen.add(k)
                    alt.append(u)
            if i == g[0]:
                continue
            for f in FILL:
                if f not in best and e.get(f) is not None:
                    best[f] = e[f]
            if e.get("clicks") is not None:
                best["clicks"] = max(best.get("clicks", 0), e["clicks"])
        if best.get("community"):
            best["community"] = canon_region(best.get("country"), best["community"])
        if alt:
            best["alt"] = alt[:MAX_ALT]
        out.append(best)
    stats["duplicadas por URL (→ alt)"] += url_merges
    stats["duplicadas por nombre y región (→ alt)"] += name_merges
    stats["con URLs alternativas"] += sum(1 for e in out if e.get("alt"))
    return out
