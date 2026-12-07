#!/usr/bin/env python3
"""Riassunto del collettore finto: per tipo di evento, il nome del chiamante
visto da ARI (/tmp/ari.log) e quante volte. Uso: summarize.py"""
import json, collections
c = collections.OrderedDict()
for line in open("/tmp/ari.log"):
    r = json.loads(line)
    n = (r["caller"] or {}).get("name")
    c[(r["type"], n)] = c.get((r["type"], n), 0) + 1
for (t, n), v in c.items():
    print(f"{t:22} nome={n!r} x{v}")
