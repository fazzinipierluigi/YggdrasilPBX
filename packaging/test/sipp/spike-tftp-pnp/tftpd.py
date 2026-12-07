#!/usr/bin/env python3
"""Prototipo TFTP della prova (solo RRQ) che REGISTRA ogni pacchetto.

Un file «fN» ha N byte (contenuto ripetuto), «err» risponde con ERROR 1,
«big» ha 33600000 byte (oltre 65535 blocchi da 512). Risponde sempre da una
porta effimera nuova (TID), come dice la spec §8.
  tftpd.py PORTA LOG [--no-opts] [--bind IP]
--no-opts ignora le opzioni (risponde con DATA 1 senza OACK).
"""
import os, socket, struct, sys, time, json

port, logf = int(sys.argv[1]), sys.argv[2]
no_opts = "--no-opts" in sys.argv
bind = sys.argv[sys.argv.index("--bind") + 1] if "--bind" in sys.argv else "0.0.0.0"
log = open(logf, "a", buffering=1)

def rec(**kw):
    kw["t"] = round(time.time(), 3)
    log.write(json.dumps(kw) + "\n")

def parse_rrq(d):
    parts = d[2:].split(b"\0")
    return parts[0], parts[1], [(parts[i], parts[i + 1]) for i in range(2, len(parts) - 1, 2)]

def size_of(name):
    n = name.decode().rsplit("/", 1)[-1]
    if n == "big": return 33600000
    if n == "err": return None
    if n.startswith("f") and n[1:].isdigit(): return int(n[1:])
    return 1000

srv = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
srv.bind((bind, port))
rec(ev="listen", port=port, no_opts=no_opts)
while True:
    d, peer = srv.recvfrom(2048)
    if len(d) < 4 or struct.unpack("!H", d[:2])[0] != 1:
        rec(ev="non-rrq", peer=peer, hex=d[:32].hex()); continue
    if os.fork():
        continue
    name, mode, opts = parse_rrq(d)
    rec(ev="rrq", peer=list(peer), name=name.decode(errors="replace"), mode=mode.decode(),
        opts={k.decode(): v.decode() for k, v in opts})
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind((bind, 0))
    s.settimeout(3)
    rec(ev="tid", port=s.getsockname()[1])
    size = size_of(name)
    if size is None:
        s.sendto(struct.pack("!HH", 5, 1) + b"File not found\0", peer)
        rec(ev="sent-error"); os._exit(0)
    blk = 512
    start = 1
    if opts and not no_opts:
        o = {k.decode().lower(): v.decode() for k, v in opts}
        reply = b""
        if "blksize" in o:
            blk = min(int(o["blksize"]), 1428)
            reply += b"blksize\0" + str(blk).encode() + b"\0"
        if "tsize" in o:
            reply += b"tsize\0" + str(size).encode() + b"\0"
        if reply:
            s.sendto(struct.pack("!H", 6) + reply, peer)
            rec(ev="sent-oack", blksize=blk)
            try:
                a, p = s.recvfrom(2048)
                rec(ev="after-oack", op=struct.unpack("!H", a[:2])[0], blk=struct.unpack("!H", a[2:4])[0] if len(a) >= 4 else None, code=a[3] if a[:2] == b"\0\5" else None, msg=a[4:].decode(errors="replace") if a[:2] == b"\0\5" else None)
                if a[:2] == b"\0\5": os._exit(0)
            except socket.timeout:
                rec(ev="oack-timeout"); os._exit(0)
    total = size // blk + 1  # l'ultimo blocco puo essere vuoto (size multiplo)
    n = 0
    sent_blocks = 0
    maxnum = 0
    while n < total:
        n += 1
        num = n & 0xFFFF
        chunk = (b"0123456789abcdef" * (blk // 16 + 1))[: min(blk, size - (n - 1) * blk)]
        s.sendto(struct.pack("!HH", 3, num) + chunk, peer)
        try:
            a, p = s.recvfrom(2048)
        except socket.timeout:
            rec(ev="ack-timeout", n=n); os._exit(0)
        if p != peer or a[:2] != b"\0\4" or struct.unpack("!H", a[2:4])[0] != num:
            rec(ev="bad-ack", n=n, hex=a[:16].hex()); os._exit(0)
        if num == 0 and n > 1: rec(ev="rollover-acked", n=n)
    rec(ev="done", blocks=n, last_len=len(chunk), blksize=blk)
    os._exit(0)
