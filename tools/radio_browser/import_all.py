#!/usr/bin/env python3
"""Vuelca Radio Browser entero (https://www.radio-browser.info, sin clave) al catálogo de la
distribución, un fichero por país: data/emisoras/<ISO 3166-1 alfa-2>.json (formato de
kinamp-stations). Kinamp no consulta Radio Browser en vivo: data/emisoras/*.json +
<config>/emisoras.json del usuario son la única fuente de emisoras.

Uso (desde la raíz del repositorio):
    PYTHONIOENCODING=utf-8 python -I tools/radio_browser/import_all.py [--offline]

--offline reconstruye desde la última descarga (tools/radio_browser/out/stations.jsonl.gz)
sin red.

Flujo:
1. Descarga /json/stations?hidebroken=true&order=changetimestamp en páginas de 10 000
   (≈ 7 peticiones de ≈ 12 MB) del primer servidor de all.api.radio-browser.info/json/servers
   que responda (solo *.api.radio-browser.info; si falla, réplicas de1/fi1/de2). User-Agent
   genérico «Kinamp/1.0», sin datos personales. Duplicados entre páginas por stationuuid.
   Guarda los campos usados en out/stations.jsonl.gz (para --offline).
2. Convierte a kinamp-stations::Entry y deduplica (ver Reglas).
3. España: no escribe ES.json; deja out/ES.jsonl (countrycode=ES + las de otro país cuya URL
   ya está en el recorrido de emisora.org.es) y ejecuta tools/radio_es/build.py, que fusiona
   recorrido (manda: ubicación más rica) + ES.jsonl en ES.json.
4. Resto: <CC>.json por país; sin país válido → XX.json (XX: código reservado por ISO 3166
   para uso propio, nunca asignado a un país; el filtro «XX» las muestra). Borra los
   <CC>.json de países que ya no aparezcan y el antiguo radio-browser.json.

Reglas:
- La respuesta es dato no confiable: tope de 32 MiB por página, solo URLs http(s) sin
  espacios ni caracteres de control, textos limpiados y acotados, números validados.
- url ← url (la que dio el usuario de Radio Browser: estable; in_http resuelve listas
  .pls/.m3u y redirecciones) o, si falta, url_resolved (lleva a veces parámetros por
  resolución, p. ej. laut.fm «?t302=…&uuid=…», que rompen la deduplicación).
- name; genre ← tags (≤ 5); country ← countrycode; codec; bitrate (> 0); community ← state;
  clicks ← clickcount (clics de las últimas 24 h: popularidad); check ← lastcheckok
  (1 = ok, 0 = offline) + lastchecktime_iso8601 en ISO UTC.
- Fuera: URLs con token de sesión (token=, sid=, session=: caducan).
- Duplicados por url_key (igual que kinamp_stations::url_key) de url y de url_resolved:
  gana la de más clics; contra el recorrido de España, la del recorrido.
- Orden dentro de cada fichero: clics descendente (luego nombre).
"""

import argparse
import gzip
import importlib.util
import json
import re
import ssl
import subprocess
import sys
import time
import urllib.request
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DIST = ROOT / "data" / "emisoras"
OUTDIR = ROOT / "tools" / "radio_browser" / "out"
RAW = OUTDIR / "stations.jsonl.gz"
ES_JSONL = OUTDIR / "ES.jsonl"
BUILD_ES = ROOT / "tools" / "radio_es" / "build.py"
UA = "Kinamp/1.0"
FALLBACK = ["de1.api.radio-browser.info", "fi1.api.radio-browser.info", "de2.api.radio-browser.info"]
PAGE = 10_000
MAX_BYTES = 32 << 20
MAX_PAGES = 30
SESSION_MARKERS = ("token=", "sid=", "session=")
HOST_RE = re.compile(r"^[a-z0-9-]+\.api\.radio-browser\.info$")
CTRL_RE = re.compile(r"[\x00-\x1f\x7f]")
CC_RE = re.compile(r"^[A-Z]{2}$")
NOCOUNTRY = "XX"
KEEP = ("stationuuid", "name", "url", "url_resolved", "tags", "countrycode", "state", "codec", "bitrate",
        "clickcount", "votes", "lastcheckok", "lastchecktime_iso8601")


def load_build():
    spec = importlib.util.spec_from_file_location("radio_es_build", BUILD_ES)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


build = load_build()
url_key = build.url_key


def get_json(host: str, path: str):
    req = urllib.request.Request(f"https://{host}{path}", headers={"User-Agent": UA, "Accept": "application/json"})
    with urllib.request.urlopen(req, timeout=60, context=ssl.create_default_context()) as r:
        body = r.read(MAX_BYTES + 1)
    if len(body) > MAX_BYTES:
        raise ValueError(f"{host}: respuesta > {MAX_BYTES} B")
    return json.loads(body.decode("utf-8"))


def servers() -> list[str]:
    names = []
    try:
        for s in get_json("all.api.radio-browser.info", "/json/servers"):
            n = str(s.get("name", "")).strip().lower() if isinstance(s, dict) else ""
            if HOST_RE.match(n) and n not in names:
                names.append(n)
    except Exception as e:  # noqa: BLE001 — sin lista: réplicas conocidas
        print(f"lista de servidores: {e}", file=sys.stderr)
    names.sort()
    return names + [h for h in FALLBACK if h not in names]


def download() -> tuple[list[dict], str, dict]:
    """Todas las páginas de un mismo servidor (las réplicas no están sincronizadas al segundo)."""
    errs = []
    for host in servers():
        try:
            stats = get_json(host, "/json/stats")
            seen, rows, t0 = set(), [], time.monotonic()
            for p in range(MAX_PAGES):
                page = get_json(host, f"/json/stations?hidebroken=true&order=changetimestamp&limit={PAGE}&offset={p * PAGE}")
                if not isinstance(page, list):
                    raise ValueError("página no es una lista")
                for s in page:
                    if not isinstance(s, dict):
                        continue
                    u = clean(s.get("stationuuid"), 40)
                    if u in seen:
                        continue
                    seen.add(u)
                    rows.append({k: s.get(k) for k in KEEP})
                print(f"  página {p + 1}: {len(page)} ({time.monotonic() - t0:.1f} s)", file=sys.stderr)
                if len(page) < PAGE:
                    break
                time.sleep(1.0)
            return rows, host, stats if isinstance(stats, dict) else {}
        except Exception as e:  # noqa: BLE001
            errs.append(f"{host}: {e}")
            print(f"{host}: {e}", file=sys.stderr)
    raise SystemExit("ningún servidor respondió:\n  " + "\n  ".join(errs))


def clean(v, maxlen: int = 200) -> str:
    if not isinstance(v, (str, int, float)) or isinstance(v, bool):
        return ""
    return " ".join(CTRL_RE.sub(" ", str(v)).split())[:maxlen]


def iso_utc(v) -> str:
    m = re.match(r"^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2}:\d{2})", clean(v, 40))
    return f"{m.group(1)}T{m.group(2)}Z" if m else ""


def good_url(u: str) -> bool:
    return bool(re.match(r"^https?://[^\s/?#]+", u, re.I)) and " " not in u


def num(v, lo: int, hi: int):
    return v if isinstance(v, int) and not isinstance(v, bool) and lo <= v < hi else None


def entry(s: dict):
    """(Entry, claves de URL) o None."""
    url, res = clean(s.get("url"), 2000), clean(s.get("url_resolved"), 2000)
    if not good_url(url):
        url = res
    name = clean(s.get("name"))
    if not name or not good_url(url):
        return None
    tags = [t for t in (clean(x, 40) for x in clean(s.get("tags"), 1000).split(",")) if t][:5]
    cc = clean(s.get("countrycode"), 2).upper()
    codec = clean(s.get("codec"), 16).upper()
    e = {
        "url": url,
        "name": name,
        "codec": codec if codec and codec != "UNKNOWN" else None,
        "bitrate": num(s.get("bitrate"), 1, 10_000),
        "genre": ", ".join(tags) or None,
        "country": cc if CC_RE.match(cc) else None,
        "community": clean(s.get("state"), 100) or None,
        "clicks": num(s.get("clickcount"), 0, 1 << 31),
    }
    ok, at = s.get("lastcheckok"), iso_utc(s.get("lastchecktime_iso8601"))
    if ok in (0, 1) and at:
        e["check"] = {"status": "ok" if ok == 1 else "offline", "at": at}
    keys = [url_key(url)] + ([url_key(res)] if good_url(res) and url_key(res) != url_key(url) else [])
    return {k: v for k, v in e.items() if v is not None}, keys


def order_key(e: dict):
    return (-e.get("clicks", 0), e["name"].lower())


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8")  # -I ignora PYTHONIOENCODING
    sys.stderr.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--offline", action="store_true", help="reconstruir desde out/stations.jsonl.gz")
    a = ap.parse_args()
    OUTDIR.mkdir(parents=True, exist_ok=True)
    if a.offline:
        with gzip.open(RAW, "rt", encoding="utf-8") as f:
            meta = json.loads(f.readline())
            raw = [json.loads(l) for l in f if l.strip()]
        host, api_stats, gen = meta["host"], meta.get("stats", {}), meta["generated"]
    else:
        raw, host, api_stats = download()
        gen = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        with gzip.open(RAW, "wt", encoding="utf-8", newline="\n") as f:
            f.write(json.dumps({"host": host, "generated": gen, "stats": api_stats}) + "\n")
            for s in raw:
                f.write(json.dumps(s, ensure_ascii=False, separators=(",", ":")) + "\n")
    st = Counter()
    st["leídas (únicas por stationuuid)"] = len(raw)
    conv = []
    for s in raw:
        r = entry(s)
        if r is None:
            st["sin URL/nombre válido"] += 1
            continue
        if any(m in r[0]["url"].lower() for m in SESSION_MARKERS):
            st["URL con token de sesión"] += 1
            continue
        conv.append(r)
    conv.sort(key=lambda r: order_key(r[0]))
    es_keys = set(build.recorrido().keys())
    seen: set[str] = set()
    es_rows, by_cc = [], defaultdict(list)
    for e, keys in conv:
        if any(k in seen for k in keys):
            st["duplicadas en Radio Browser (gana la de más clics)"] += 1
            continue
        seen.update(keys)
        if e.get("country") == "ES" or any(k in es_keys for k in keys):
            if e.get("country") != "ES":
                st[f"de otro país con URL del recorrido → ES.jsonl"] += 1
            es_rows.append({**e, "_keys": keys})
        else:
            by_cc[e.get("country", NOCOUNTRY)].append(e)
    with ES_JSONL.open("w", encoding="utf-8", newline="\n") as f:
        f.write(json.dumps({"_generated": gen}) + "\n")
        for e in es_rows:
            f.write(json.dumps(e, ensure_ascii=False, separators=(",", ":")) + "\n")
    st["→ ES.jsonl (para build.py)"] = len(es_rows)
    src = f"Radio Browser, /json/stations?hidebroken=true ({host})"
    written = set()
    for cc, rows in sorted(by_cc.items()):
        write = DIST / f"{cc}.json"
        rows = sorted(build.dedupe.dedupe(rows, st), key=order_key)
        build.write_catalog(write, src, gen, rows)
        written.add(write.name)
    st["→ ficheros de país (sin ES, antes de unir duplicados)"] = sum(len(v) for v in by_cc.values())
    removed = []
    for f in DIST.glob("*.json"):
        if f.name == "radio-browser.json" or (re.match(r"^[A-Z]{2}\.json$", f.name) and f.name != "ES.json" and f.name not in written):
            f.unlink()
            removed.append(f.name)
    print(f"servidor: {host}; API: {api_stats.get('stations')} emisoras, {api_stats.get('stations_broken')} rotas")
    for k, v in st.items():
        print(f"{k}: {v}")
    print(f"países: {len(by_cc) + (1 if es_rows else 0)} ficheros (XX = sin país); borrados: {removed or '-'}")
    print("top por país (sin ES):", [(c, len(v)) for c, v in sorted(by_cc.items(), key=lambda x: -len(x[1]))[:15]])
    print("--- tools/radio_es/build.py")
    sys.stdout.flush()
    return subprocess.call([sys.executable, "-I", str(BUILD_ES)])


if __name__ == "__main__":
    sys.exit(main())
