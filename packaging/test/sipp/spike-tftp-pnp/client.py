#!/usr/bin/env python3
"""Client TFTP python3 della prova (RRQ): client.py HOST PORTA NOME [blksize]
Manda opzioni se blksize e dato, risponde a OACK, accetta il rollover."""
import socket, struct, sys, time
host, port, name = sys.argv[1], int(sys.argv[2]), sys.argv[3]
bs = sys.argv[4] if len(sys.argv) > 4 else None
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.settimeout(5)
req = struct.pack("!H", 1) + name.encode() + b"\0octet\0"
if bs: req += b"blksize\0" + bs.encode() + b"\0tsize\0" + b"0\0"
s.sendto(req, (host, port))
tot = 0; last = None; blocks = 0
while True:
    d, p = s.recvfrom(4096)
    op = struct.unpack("!H", d[:2])[0]
    if op == 5:
        print("ERROR", struct.unpack("!H", d[2:4])[0], d[4:-1].decode()); sys.exit(2)
    if op == 6:
        print("OACK", d[2:].split(b"\0")); s.sendto(struct.pack("!HH", 4, 0), p); continue
    n = struct.unpack("!H", d[2:4])[0]; blocks += 1; tot += len(d) - 4
    s.sendto(struct.pack("!HH", 4, n), p)
    if len(d) - 4 < (int(bs) if bs else 512): break
print("OK", tot, "byte", blocks, "blocchi, TID", p[1])
