#!/usr/bin/env python3
"""Simula un Asterisk con altre opzioni di bind: tiene ADDR:5060 (predefinito 0.0.0.0) aperto con
le opzioni date (none|reuseaddr|reuseport|both) e resta in attesa."""
import socket, sys, time
o = sys.argv[1]
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
if o in ("reuseaddr", "both"): s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
if o in ("reuseport", "both"): s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
s.bind((sys.argv[2] if len(sys.argv) > 2 else "0.0.0.0", 5060)); print("holder", o, "pronto", flush=True); time.sleep(600)
