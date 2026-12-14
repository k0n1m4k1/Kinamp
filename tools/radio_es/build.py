#!/usr/bin/env python3
"""Genera data/emisoras/ES.json (formato de kinamp-stations; se copia junto al ejecutable)
fusionando dos fuentes:

1. tools/radio_es/out/*.jsonl: recorrido de emisora.org.es (streams verificados con ffprobe;
   comunidad, provincia y ciudad). Manda en los duplicados: su ubicación es más rica.
2. tools/radio_browser/out/ES.jsonl (si existe): emisoras de Radio Browser con
   countrycode=ES, más las de otro país cuya URL ya está en el recorrido, ya convertidas a
   Entry por tools/radio_browser/import_all.py. De una duplicada solo se aprovechan los
   clics (popularidad) y los campos que al recorrido le falten (códec, bitrate, género).

Flujo: import_all.py descarga Radio Browser, escribe los demás países y ES.jsonl y llama a
este script; regenerar solo España (p. ej. tras un recorrido nuevo) es ejecutar este script,
que relee ES.jsonl: ninguno de los dos pisa lo del otro. El usuario amplía o corrige en
<config>/emisoras.json, que esto nunca toca.

Uso (desde la raíz del repositorio):  PYTHONIOENCODING=utf-8 python -I tools/radio_es/build.py

Reglas:
- Recorrido: solo status "ok" con stream_url; fuera las extranjeras ("foreign": true).
- Fuera las URLs con token de sesión (caducan: token=, sid=, session=).
- Duplicados por URL normalizada igual que kinamp_stations::url_key; entre zonas del
  recorrido se queda la ficha con más datos de ubicación.
- Duplicados entre fuentes y por nombre (dedupe.py): «Cope (Valencia)» y «COPE Valencia»
  de la misma comunidad son una emisora; manda la del recorrido y las demás URLs quedan en
  `alt` (el reproductor las prueba si la principal falla). Comunidades en otras lenguas o
  con provincia en su lugar pasan a un nombre único (Comunitat Valenciana, Cataluña…).
- Cada emisora lleva su comprobación (check: ffprobe del recorrido o la de Radio Browser).
- Orden de salida: clics de Radio Browser descendente; sin clics, por comunidad y nombre.
- Salida con una emisora por línea (JSON válido, ~25 % menos que con sangría).
"""

import json
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))  # -I no añade la carpeta del script
import dedupe  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "tools" / "radio_es" / "out"
RB_ES = ROOT / "tools" / "radio_browser" / "out" / "ES.jsonl"
DEST = ROOT / "data" / "emisoras" / "ES.json"
SESSION_MARKERS = ("token=", "sid=", "session=")


url_key = dedupe.url_key


def richness(d: dict) -> int:
    return sum(1 for k in ("community", "province", "city", "genre") if d.get(k))


def clean(v) -> str:
    if v is None:
        return ""
    return " ".join(str(v).replace("\t", " ").split())


def recorrido(stats: Counter | None = None) -> dict[str, dict]:
    """Fichas válidas del recorrido por url_key (lo usa también import_all.py)."""
    stats = Counter() if stats is None else stats
    rows: dict[str, dict] = {}
    for f in sorted(OUT.glob("*.jsonl")):
        for line in f.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            d = json.loads(line)
            stats["recorrido: leídas"] += 1
            url = d.get("stream_url") or ""
            if d.get("status") != "ok" or not url:
                stats["recorrido: no ok / sin stream"] += 1
                continue
            if d.get("foreign"):
                stats["recorrido: extranjeras"] += 1
                continue
            if any(m in url.lower() for m in SESSION_MARKERS):
                stats["recorrido: URL con token de sesión"] += 1
                continue
            k = url_key(url)
            if k in rows:
                stats["recorrido: duplicadas entre zonas"] += 1
                if richness(d) <= richness(rows[k]):
                    continue
            rows[k] = d
    return rows


def write_catalog(dest: Path, source: str, generated: str, stations: list[dict]) -> None:
    """Formato de kinamp-stations, una emisora por línea, LF."""
    head = json.dumps({"format": 1, "source": source, "generated": generated}, ensure_ascii=False)[:-1]
    body = ",\n".join(json.dumps(e, ensure_ascii=False, separators=(",", ":")) for e in stations)
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(".json.tmp")
    tmp.write_text(f'{head}, "stations": [\n{body}\n]}}\n', encoding="utf-8", newline="\n")
    tmp.replace(dest)


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8")  # -I ignora PYTHONIOENCODING
    sys.stderr.reconfigure(encoding="utf-8")
    stats = Counter()
    rows = recorrido(stats)
    stations: dict[str, dict] = {}
    for k, d in rows.items():
        def opt(v):
            v = clean(v)
            return v or None
        e = {"url": d["stream_url"].strip(), "name": clean(d.get("name")), "codec": opt((d.get("codec") or "").upper()),
             "bitrate": d.get("bitrate_kbps") or None, "genre": opt(d.get("genre")), "country": "ES",
             "community": opt(d.get("community")), "province": opt(d.get("province")), "city": opt(d.get("city")),
             "check": {"status": "ok", "at": d.get("checked_at") or ""}}
        stations[k] = {k2: v for k2, v in e.items() if v is not None} | {"_src": 0}
    stats["recorrido: en el catálogo"] = len(stations)
    rows_all = list(stations.values())
    rb_gen = ""
    if RB_ES.exists():
        for line in RB_ES.read_text(encoding="utf-8").splitlines():
            if not line.strip():
                continue
            e = json.loads(line)
            if e.get("_generated"):
                rb_gen = e["_generated"]
                continue
            stats["radio browser: leídas"] += 1
            e["_keys"] = [url_key(u) for u in e.pop("_keys", [e["url"]])]
            e["country"] = "ES"
            e["_src"] = 1
            rows_all.append(e)
    else:
        print(f"aviso: falta {RB_ES.relative_to(ROOT)}: ES.json solo con el recorrido", file=sys.stderr)
    out = sorted(dedupe.dedupe(rows_all, stats), key=lambda d: (-d.get("clicks", -1), clean(d.get("community")).lower(), clean(d.get("name")).lower()))
    gen = max([rb_gen] + [d.get("checked_at") or "" for d in rows.values()])
    src = "emisora.org.es (streams verificados con ffprobe) + Radio Browser (countrycode=ES)"
    write_catalog(DEST, src, gen, out)
    stats["en ES.json"] = len(out)
    for k, v in stats.items():
        print(f"{k}: {v}")
    print("por comunidad:", dict(Counter(clean(d.get("community")) or "(sin)" for d in out).most_common(12)))
    print(f"{DEST.relative_to(ROOT)}: {DEST.stat().st_size} B")
    return 0


if __name__ == "__main__":
    sys.exit(main())
