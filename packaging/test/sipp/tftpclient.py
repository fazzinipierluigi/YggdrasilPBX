#!/usr/bin/env python3
"""Client TFTP della sezione 16s del test di installazione (solo libreria standard).

Serve a quello che tftp-hpa, curl e busybox non sanno fare: opzioni a piacere
(anche sconosciute), una scrittura (WRQ) e un pacchetto da un TID sbagliato in
mezzo a un trasferimento. Lanciato con «run.sh py <secondi> tftpclient.py ...».

  get   HOST PORTA NOME [--blksize N] [--tsize] [--timeout N] [--opt K=V]...
                        [--mode octet|netascii] [--wait S] [--hold S]
  wrq   HOST PORTA NOME
  stray HOST PORTA NOME     RRQ senza opzioni; prima dell'ACK del blocco 1 un
                            pacchetto da un altro socket al TID del server

Output, una riga per fatto (il test le legge con grep):
  OACK k=v k=v      opzioni dell'OACK, nell'ordine ricevuto («OACK» da solo se vuoto)
  NOOACK            il server ha mandato subito DATA 1
  STRAY error=5     la risposta al pacchetto dal TID sbagliato («STRAY nessuna» se tace)
  ERROR <codice> <messaggio>      uscita 2
  TIMEOUT                         uscita 3
  OK bytes=N blocks=N sha256=H    uscita 0

I numeri di blocco si contano a 16 bit con il rollover a 0, come i client veri.
La prima risposta fissa il TID del server (indirizzo e porta): un pacchetto da
un'altra origine riceve ERROR 5 e non tocca il trasferimento.
"""

import hashlib
import socket
import struct
import sys
import time

RRQ, WRQ, DATA, ACK, ERROR, OACK = 1, 2, 3, 4, 5, 6


def request(opcode, name, mode, options):
    out = struct.pack("!H", opcode) + name.encode() + b"\0" + mode.encode() + b"\0"
    for key, value in options:
        out += key.encode() + b"\0" + value.encode() + b"\0"
    return out


def parse_options(payload):
    parts = payload.split(b"\0")
    if parts and parts[-1] == b"":
        parts.pop()
    return [(parts[i].decode(), parts[i + 1].decode()) for i in range(0, len(parts) - 1, 2)]


def parse_args(argv):
    positional, options = [], {"opts": [], "mode": "octet", "wait": 5.0, "hold": 0.0}
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--tsize":
            options["opts"].append(("tsize", "0"))
        elif arg in ("--blksize", "--timeout"):
            i += 1
            options["opts"].append((arg[2:], argv[i]))
        elif arg == "--opt":
            i += 1
            key, _, value = argv[i].partition("=")
            options["opts"].append((key, value))
        elif arg == "--mode":
            i += 1
            options["mode"] = argv[i]
        elif arg in ("--wait", "--hold"):
            i += 1
            options[arg[2:]] = float(argv[i])
        else:
            positional.append(arg)
        i += 1
    return positional, options


def get(host, port, name, options, stray=False):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(options["wait"])
    sock.sendto(request(RRQ, name, options["mode"], options["opts"]), (host, port))
    server = None
    blksize = 512
    expected = 1
    blocks = 0
    total = 0
    digest = hashlib.sha256()
    first = True
    while True:
        try:
            data, addr = sock.recvfrom(70000)
        except socket.timeout:
            print("TIMEOUT")
            return 3
        if server is None:
            server = addr
        elif addr != server:
            sock.sendto(struct.pack("!HH", ERROR, 5) + b"Unknown transfer ID\0", addr)
            continue
        opcode = struct.unpack("!H", data[:2])[0]
        if opcode == ERROR:
            print("ERROR %d %s" % (struct.unpack("!H", data[2:4])[0], data[4:].rstrip(b"\0").decode("utf-8", "replace")))
            return 2
        if opcode == OACK:
            pairs = parse_options(data[2:])
            print(" ".join(["OACK"] + ["%s=%s" % pair for pair in pairs]))
            for key, value in pairs:
                if key.lower() == "blksize":
                    blksize = int(value)
            first = False
            sock.sendto(struct.pack("!HH", ACK, 0), server)
            continue
        if opcode != DATA:
            continue
        number = struct.unpack("!H", data[2:4])[0]
        if first:
            print("NOOACK")
            first = False
        if number != expected & 0xFFFF:
            continue
        payload = data[4:]
        if stray and expected == 1:
            other = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            other.settimeout(3)
            other.sendto(struct.pack("!HH", ACK, 1), server)
            try:
                answer, _ = other.recvfrom(4096)
                code = struct.unpack("!H", answer[2:4])[0] if struct.unpack("!H", answer[:2])[0] == ERROR else -1
                print("STRAY error=%d" % code)
            except socket.timeout:
                print("STRAY nessuna")
            other.close()
        if options["hold"] and expected == 1:
            time.sleep(options["hold"])
        digest.update(payload)
        total += len(payload)
        blocks += 1
        sock.sendto(struct.pack("!HH", ACK, number), server)
        expected += 1
        if len(payload) < blksize:
            print("OK bytes=%d blocks=%d sha256=%s" % (total, blocks, digest.hexdigest()))
            return 0


def wrq(host, port, name, options):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(options["wait"])
    sock.sendto(request(WRQ, name, "octet", []), (host, port))
    try:
        data, _ = sock.recvfrom(4096)
    except socket.timeout:
        print("TIMEOUT")
        return 3
    if struct.unpack("!H", data[:2])[0] == ERROR:
        print("ERROR %d %s" % (struct.unpack("!H", data[2:4])[0], data[4:].rstrip(b"\0").decode("utf-8", "replace")))
        return 2
    print("ACCETTATO opcode=%d" % struct.unpack("!H", data[:2])[0])
    return 0


def main():
    if len(sys.argv) < 5:
        print(__doc__)
        return 64
    command = sys.argv[1]
    positional, options = parse_args(sys.argv[2:])
    host, port, name = positional[0], int(positional[1]), positional[2]
    if command == "get":
        return get(host, port, name, options)
    if command == "stray":
        return get(host, port, name, options, stray=True)
    if command == "wrq":
        return wrq(host, port, name, options)
    print("comando sconosciuto: %s" % command)
    return 64


sys.exit(main())
