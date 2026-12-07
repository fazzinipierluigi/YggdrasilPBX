#!/usr/bin/env python3
"""Si unisce a 224.0.1.75 con un socket su un'ALTRA porta (6999): l'host riceve
il gruppo e quindi anche il socket wildcard di Asterisk su 5060. joiner.py IP"""
import socket, sys, time
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("0.0.0.0", 6999))
s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton("224.0.1.75") + socket.inet_aton(sys.argv[1]))
print("unito", flush=True); time.sleep(600)
