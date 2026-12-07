#!/usr/bin/env python3
"""Collettore finto della prova della rubrica: come il collettore del registro
(ARI WebSocket con subscribeAll) registra in /tmp/ari.log, una riga JSON per
evento, i campi del chiamante (nome e numero) e il nome dei canali.
Uso: listen.py APP"""
import json, sys, time
import websocket

app = sys.argv[1]
ws = websocket.create_connection(
    f"ws://127.0.0.1:8088/ari/events?app={app}&subscribeAll=true&api_key=spike:spike")
while True:
    ev = json.loads(ws.recv())
    ch = ev.get("channel") or {}
    row = {"t": round(time.time(), 3), "type": ev.get("type"),
           "chan": ch.get("name"), "caller": ch.get("caller"),
           "connected": ch.get("connected")}
    if ev.get("type") == "Dial":
        row["peer"] = (ev.get("peer") or {}).get("name")
        row["caller"] = (ev.get("caller") or {}).get("caller")
    if ev.get("type") == "ChannelUserevent":
        row["user"] = ev.get("eventname")
    with open("/tmp/ari.log", "a") as f:
        f.write(json.dumps(row, ensure_ascii=False) + "\n")
