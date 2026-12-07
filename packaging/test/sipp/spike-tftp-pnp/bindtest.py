#!/usr/bin/env python3
"""Prova di bind accanto ad Asterisk (0.0.0.0:5060): bindtest.py OPZIONI
OPZIONI = reuseaddr, reuseport, both o none. Stampa CapEff, bind su
224.0.1.75:5060 e IP_ADD_MEMBERSHIP (senza capability) su IP_LOCALE."""
import socket, struct, sys, os
opt, local = sys.argv[1], sys.argv[2]
cap = [l.split()[1] for l in open("/proc/self/status") if l.startswith("CapEff")][0]
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
if opt in ("reuseaddr", "both"): s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
if opt in ("reuseport", "both"): s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
try:
    s.bind(("224.0.1.75", 5060)); r = "bind OK"
except OSError as e:
    r = f"bind ERRORE {e.errno} {e.strerror}"
m = "-"
if r.startswith("bind OK"):
    try:
        s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton("224.0.1.75") + socket.inet_aton(local)); m = "ADD_MEMBERSHIP OK"
    except OSError as e:
        m = f"ADD_MEMBERSHIP ERRORE {e.errno} {e.strerror}"
print(f"uid={os.getuid()} CapEff={cap} {opt:9} {r}; {m}")
