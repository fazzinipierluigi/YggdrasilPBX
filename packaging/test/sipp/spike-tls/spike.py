#!/usr/bin/env python3
"""UA SIP minimo della prova del SIP su TLS e SRTP (Fase 3, pezzo 4, Task 1).

Riprende spike.py della prova della sicurezza (parse, hget, digest, dialoghi)
con in più il trasporto TLS (modulo ssl, verifica del certificato con la CA
della prova in SPIKE_CA), l'offerta SDES (a=crypto) e i media SRTP con
pylibsrtp, più un UAS TLS minimo che fa da operatore. Gira dentro i container
dei telefoni; run.sh lo lancia con docker exec.

  spike.py [--tcp|--tls] [--crypto] PBX register UTENTE PASSWORD [--noauth]
  spike.py [--tcp|--tls] [--crypto] PBX invite   UTENTE PASSWORD NUMERO [--noauth]
  spike.py [--tcp|--tls] [--crypto] PBX call     UTENTE PASSWORD NUMERO SECONDI [--media]
  spike.py [--tcp|--tls] [--crypto] PBX answer   UTENTE PASSWORD SECONDI ATTESA
  spike.py uas PORTA:CERT:KEY …

--crypto offre RTP/SAVP con a=crypto (AES_CM_128_HMAC_SHA1_80); in answer
risponde con la crypto se l'offerta la porta (altrimenti in chiaro).
register e invite stampano la prima risposta e la finale; invite stampa
anche la riga m= e la presenza di a=crypto della risposta. call collega,
con --media manda 50 pacchetti SRTP (o RTP) a un Echo() e conta quanti
tornano e si decifrano con la chiave della risposta; poi tiene la chiamata
SECONDI e riaggancia. answer si registra e aspetta una chiamata per ATTESA
secondi, stampa l'offerta ricevuta, risponde e tiene SECONDI. Tutti
stampano «CADUTA» se Asterisk chiude la chiamata prima del tempo e
«CONNESSIONE CHIUSA» se il server chiude il TCP/TLS. uas ascolta in TLS su
una o più porte, ognuna col suo certificato, registra l'handshake e la
prima richiesta e risponde 603 agli INVITE.
"""
import base64
import hashlib
import os
import random
import re
import select
import socket
import ssl
import struct
import sys
import time

TIMEOUT = 4.0
CA = os.environ.get("SPIKE_CA", "/spike/out/certs/ca1.crt")


def rand(n=10):
    return "".join(random.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(n))


def log(*parts):
    print(f"[{time.strftime('%H:%M:%S')}]", *parts, flush=True)


def parse(data):
    head, _, body = data.partition("\r\n\r\n")
    lines = head.split("\r\n")
    headers = []
    for line in lines[1:]:
        name, _, value = line.partition(":")
        headers.append((name.strip().lower(), value.strip()))
    return lines[0], headers, body


def hget(headers, name):
    for key, value in headers:
        if key == name:
            return value
    return None


def tag_of(value):
    found = re.search(r";tag=([^;>\s]+)", value or "")
    return found.group(1) if found else None


def uri_of(value):
    found = re.search(r"<([^>]+)>", value or "")
    return found.group(1) if found else (value or "").split(";")[0]


def sdp_summary(body):
    m = re.search(r"(?m)^m=audio (\d+) (\S+)", body or "")
    crypto = re.search(r"(?m)^a=crypto:\S+ (\S+) inline:([A-Za-z0-9+/=]+)", body or "")
    conn = re.search(r"(?m)^c=IN IP4 (\S+)", body or "")
    return {
        "m": f"{m.group(2)}" if m else "nessuna",
        "port": int(m.group(1)) if m else 0,
        "ip": conn.group(1) if conn else None,
        "suite": crypto.group(1) if crypto else None,
        "key": base64.b64decode(crypto.group(2)) if crypto else None,
    }


class Transport:
    """Un socket verso Asterisk, UDP, TCP o TLS (solo IPv4 in questa prova)."""

    def __init__(self, pbx, kind):
        self.kind = kind
        port = 5061 if kind == "tls" else 5060
        self.pbx = (pbx, port)
        self.closed = False
        if kind == "udp":
            self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            self.sock.bind(("0.0.0.0", 0))
            self.sock.connect(self.pbx)
        else:
            raw = socket.create_connection(self.pbx, timeout=5)
            if kind == "tls":
                ctx = ssl.create_default_context(cafile=CA)
                # Il certificato della prova ha solo la SAN IP del PBX.
                self.sock = ctx.wrap_socket(raw, server_hostname=pbx)
                log(f"TLS {self.sock.version()} {self.sock.cipher()[0]}, seriale del PBX "
                    f"{self.sock.getpeercert()['serialNumber']}")
            else:
                self.sock = raw
        self.local = self.sock.getsockname()[:2]
        self.buf = b""
        self.name = kind.upper()

    @property
    def me(self):
        return f"{self.local[0]}:{self.local[1]}"

    @property
    def them(self):
        return f"{self.pbx[0]}:{self.pbx[1]}"

    def send(self, text):
        self.sock.sendall(text.encode())

    def recv(self, timeout):
        """Un messaggio SIP intero o None alla scadenza (o a connessione chiusa)."""
        deadline = time.time() + timeout
        while True:
            if self.kind == "udp":
                left = deadline - time.time()
                if left <= 0:
                    return None
                self.sock.settimeout(left)
                try:
                    data = self.sock.recv(65535)
                except socket.timeout:
                    return None
                if data.strip():
                    return data.decode(errors="replace")
                continue
            msg = self._frame()
            if msg is not None:
                return msg
            if self.closed:
                time.sleep(min(0.2, max(0, deadline - time.time())))
                return None
            left = deadline - time.time()
            if left <= 0:
                return None
            self.sock.settimeout(left)
            try:
                data = self.sock.recv(65535)
            except (socket.timeout, ssl.SSLWantReadError):
                return None
            except (ConnectionError, ssl.SSLError) as err:
                log(f"CONNESSIONE CHIUSA dal server ({err})")
                self.closed = True
                return None
            if not data:
                log("CONNESSIONE CHIUSA dal server")
                self.closed = True
                return None
            self.buf += data

    def _frame(self):
        self.buf = self.buf.lstrip(b"\r\n")
        end = self.buf.find(b"\r\n\r\n")
        if end < 0:
            return None
        found = re.search(rb"(?im)^(content-length|l)\s*:\s*(\d+)", self.buf[:end])
        length = int(found.group(2)) if found else 0
        total = end + 4 + length
        if len(self.buf) < total:
            return None
        msg, self.buf = self.buf[:total], self.buf[total:]
        return msg.decode(errors="replace")


class Media:
    """Socket RTP e, con la crypto, la chiave locale per a=crypto."""

    def __init__(self, crypto):
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("0.0.0.0", 0))
        self.port = self.sock.getsockname()[1]
        self.key = os.urandom(30) if crypto else None


class Ua:
    def __init__(self, pbx, kind, user, password, crypto):
        self.t = Transport(pbx, kind)
        self.pbx = pbx
        self.user = user
        self.password = password
        self.crypto = crypto
        self.media = Media(crypto)
        self.tag = rand()
        self.aor = f"sip:{user}@{pbx}"
        self.contact = f"<sip:{user}@{self.t.me};transport={kind}>"
        self.cseq = 0
        self.pending = []

    def request(self, method, uri, call_id, extra=(), body="", to=None, cseq=None, branch=None):
        if cseq is None:
            self.cseq += 1
            cseq = self.cseq
        branch = branch or "z9hG4bK" + rand()
        lines = [
            f"{method} {uri} SIP/2.0",
            f"Via: SIP/2.0/{self.t.name} {self.t.me};branch={branch};rport",
            "Max-Forwards: 70",
            f"From: <{self.aor}>;tag={self.tag}",
            f"To: {to or '<' + (self.aor if method == 'REGISTER' else uri) + '>'}",
            f"Call-ID: {call_id}",
            f"CSeq: {cseq} {method}",
            f"Contact: {self.contact}",
            "User-Agent: ygg-spike-tls",
            *extra,
        ]
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body.encode())}")
        self.t.send("\r\n".join(lines) + "\r\n\r\n" + body)
        return branch, cseq

    def reply(self, headers, code, reason, body="", to_tag=None):
        to = hget(headers, "to")
        if to_tag and not tag_of(to):
            to += f";tag={to_tag}"
        lines = [f"SIP/2.0 {code} {reason}"]
        lines += [f"Via: {v}" for k, v in headers if k == "via"]
        lines += [
            f"From: {hget(headers, 'from')}",
            f"To: {to}",
            f"Call-ID: {hget(headers, 'call-id')}",
            f"CSeq: {hget(headers, 'cseq')}",
            f"Contact: {self.contact}",
        ]
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body.encode())}")
        self.t.send("\r\n".join(lines) + "\r\n\r\n" + body)

    def digest(self, challenge, method, uri):
        params = dict(re.findall(r'(\w+)="?([^",]*)"?', challenge))
        realm, nonce = params.get("realm", ""), params.get("nonce", "")
        ha1 = hashlib.md5(f"{self.user}:{realm}:{self.password}".encode()).hexdigest()
        ha2 = hashlib.md5(f"{method}:{uri}".encode()).hexdigest()
        value = (f'Digest username="{self.user}", realm="{realm}", nonce="{nonce}", '
                 f'uri="{uri}", algorithm=MD5')
        if "auth" in params.get("qop", ""):
            cnonce, nc = rand(8), "00000001"
            resp = hashlib.md5(f"{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}".encode()).hexdigest()
            value += f', response="{resp}", qop=auth, nc={nc}, cnonce="{cnonce}"'
        else:
            resp = hashlib.md5(f"{ha1}:{nonce}:{ha2}".encode()).hexdigest()
            value += f', response="{resp}"'
        if "opaque" in params:
            value += f', opaque="{params["opaque"]}"'
        return value

    def wait_final(self, call_id, cseq, timeout=TIMEOUT):
        first = None
        deadline = time.time() + timeout
        while time.time() < deadline:
            msg = self.t.recv(deadline - time.time())
            if msg is None:
                if self.t.closed:
                    break
                continue
            start, headers, body = parse(msg)
            if not start.startswith("SIP/2.0"):
                self.pending.append(msg)
                continue
            if hget(headers, "call-id") != call_id or not (hget(headers, "cseq") or "").startswith(f"{cseq} "):
                continue
            code = int(start.split()[1])
            first = first or code
            if code >= 200:
                return first, code, headers, body
        return first, None, None, None

    def ack(self, uri, call_id, cseq, to, branch):
        self.request("ACK", uri, call_id, to=to, cseq=cseq, branch=branch)

    def register(self, noauth=False):
        call_id = rand(16)
        uri = f"sip:{self.pbx}"
        _, cseq = self.request("REGISTER", uri, call_id, extra=["Expires: 300"])
        first, final, headers, _ = self.wait_final(call_id, cseq)
        out = [first, final]
        if final == 401 and not noauth:
            auth = self.digest(hget(headers, "www-authenticate"), "REGISTER", uri)
            _, cseq = self.request("REGISTER", uri, call_id,
                                   extra=["Expires: 300", f"Authorization: {auth}"])
            _, final, _, _ = self.wait_final(call_id, cseq)
            out.append(final)
        return out

    def invite(self, exten, noauth=False):
        call_id = rand(16)
        uri = f"sip:{exten}@{self.pbx}"
        body = self.sdp(self.crypto)
        branch, cseq = self.request("INVITE", uri, call_id, body=body)
        first, final, headers, rbody = self.wait_final(call_id, cseq, timeout=20)
        codes = [first, final]
        if final and final >= 300:
            self.ack(uri, call_id, cseq, hget(headers, "to"), branch)
        if final == 401 and not noauth:
            auth = self.digest(hget(headers, "www-authenticate"), "INVITE", uri)
            branch, cseq = self.request("INVITE", uri, call_id, body=body,
                                        extra=[f"Authorization: {auth}"])
            _, final, headers, rbody = self.wait_final(call_id, cseq, timeout=20)
            codes.append(final)
            if final and final >= 300:
                self.ack(uri, call_id, cseq, hget(headers, "to"), branch)
        dialog = None
        answer = None
        if final == 200:
            target = uri_of(hget(headers, "contact")) or uri
            to = hget(headers, "to")
            self.request("ACK", target, call_id, to=to, cseq=cseq)
            dialog = (target, call_id, to)
            answer = sdp_summary(rbody)
        return codes, dialog, answer

    def sdp(self, crypto, proto=None):
        ip = self.t.local[0]
        proto = proto or ("RTP/SAVP" if crypto else "RTP/AVP")
        text = (f"v=0\r\no=- 1 1 IN IP4 {ip}\r\ns=-\r\nc=IN IP4 {ip}\r\nt=0 0\r\n"
                f"m=audio {self.media.port} {proto} 8 0\r\na=rtpmap:8 PCMA/8000\r\n"
                f"a=rtpmap:0 PCMU/8000\r\n")
        if crypto:
            key = base64.b64encode(self.media.key).decode()
            text += f"a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:{key}\r\n"
        return text + "a=sendrecv\r\n"

    def hold(self, call_id, seconds):
        deadline = time.time() + seconds
        while time.time() < deadline:
            msg = self.pending.pop(0) if self.pending else self.t.recv(min(1.0, deadline - time.time()))
            if msg is None:
                if self.t.closed:
                    return False
                continue
            start, headers, _ = parse(msg)
            if start.startswith("SIP/2.0"):
                continue
            method = start.split()[0]
            if method == "BYE" and hget(headers, "call-id") == call_id:
                self.reply(headers, 200, "OK")
                return False
            if method in ("OPTIONS", "NOTIFY", "BYE"):
                self.reply(headers, 200, "OK")
        return True

    def bye(self, dialog):
        target, call_id, to = dialog
        _, cseq = self.request("BYE", target, call_id, to=to)
        _, final, _, _ = self.wait_final(call_id, cseq)
        return final

    def echo_media(self, answer, count=50):
        """Manda COUNT pacchetti a un Echo(): SRTP con la chiave locale se c'è la
        crypto, e prova a decifrare quelli che tornano con la chiave di Asterisk.
        Restituisce (tornati, decifrati, in chiaro leggibili)."""
        import pylibsrtp
        dest = (answer["ip"] or self.pbx, answer["port"])
        tx = rx = None
        if self.media.key and answer["key"]:
            tx = pylibsrtp.Session(pylibsrtp.Policy(key=self.media.key,
                                                    ssrc_type=pylibsrtp.Policy.SSRC_ANY_OUTBOUND))
            rx = pylibsrtp.Session(pylibsrtp.Policy(key=answer["key"],
                                                    ssrc_type=pylibsrtp.Policy.SSRC_ANY_INBOUND))
        ssrc = random.getrandbits(32)
        payload = bytes([0xD5]) * 160  # silenzio PCMA
        back = ok = plain = 0
        self.media.sock.settimeout(0.02)
        for seq in range(count):
            rtp = struct.pack("!BBHII", 0x80, 8, seq, seq * 160, ssrc) + payload
            self.media.sock.sendto(tx.protect(rtp) if tx else rtp, dest)
            end = time.time() + 0.02
            while time.time() < end:
                try:
                    data = self.media.sock.recv(2048)
                except socket.timeout:
                    break
                back += 1
                if rx:
                    try:
                        rx.unprotect(data)
                        ok += 1
                    except Exception:
                        pass
                elif len(data) == 12 + 160 and data[1] & 0x7F in (0, 8):
                    plain += 1
        return back, ok, plain


def show(code):
    return "nessuna" if code is None else str(code)


def codes_text(codes):
    names = ("prima", "finale", "dopo l'autenticazione")
    return ", ".join(f"{n} {show(c)}" for n, c in zip(names, codes))


def uas(specs):
    """Operatore TLS: una porta per certificato, registra handshake e richiesta."""
    servers = {}
    for spec in specs:
        port, cert, key = spec.split(":")
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(cert, key)
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.bind(("0.0.0.0", int(port)))
        s.listen(8)
        servers[s] = (port, ctx, os.path.basename(cert))
        log(f"uas: ascolto TLS su {port} con {os.path.basename(cert)}")
    while True:
        ready, _, _ = select.select(list(servers), [], [], 1.0)
        for s in ready:
            port, ctx, cert = servers[s]
            conn, addr = s.accept()
            conn.settimeout(5)
            try:
                tls = ctx.wrap_socket(conn, server_side=True)
            except (ssl.SSLError, OSError) as err:
                log(f"uas {port} ({cert}): handshake FALLITO da {addr[0]}: {err}")
                conn.close()
                continue
            log(f"uas {port} ({cert}): handshake riuscito da {addr[0]} ({tls.version()})")
            try:
                data = tls.recv(65535).decode(errors="replace")
            except (ssl.SSLError, OSError) as err:
                log(f"uas {port}: nessuna richiesta, connessione chiusa ({err})")
                tls.close()
                continue
            start, headers, _ = parse(data)
            log(f"uas {port}: ricevuto «{start}»")
            if start.startswith("INVITE"):
                to = hget(headers, "to") + ";tag=" + rand()
                lines = ["SIP/2.0 603 Decline"] + [f"Via: {v}" for k, v in headers if k == "via"]
                lines += [f"From: {hget(headers, 'from')}", f"To: {to}",
                          f"Call-ID: {hget(headers, 'call-id')}", f"CSeq: {hget(headers, 'cseq')}",
                          "Content-Length: 0"]
                tls.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
                time.sleep(0.5)
            tls.close()


def main():
    args = sys.argv[1:]
    if args and args[0] == "uas":
        uas(args[1:])
        return 0
    kind, crypto = "udp", False
    while args and args[0].startswith("--"):
        flag, args = args[0], args[1:]
        if flag == "--tcp":
            kind = "tcp"
        elif flag == "--tls":
            kind = "tls"
        elif flag == "--crypto":
            crypto = True
    pbx, cmd, user, password, rest = args[0], args[1], args[2], args[3], args[4:]
    noauth = "--noauth" in rest
    media = "--media" in rest
    rest = [a for a in rest if a not in ("--noauth", "--media")]
    try:
        ua = Ua(pbx, kind, user, password, crypto)
    except (ssl.SSLError, OSError) as err:
        log(f"{kind.upper()} -> {pbx}: connessione FALLITA: {err}")
        return 3
    where = f"{ua.t.name} {ua.t.me} -> {ua.t.them}"
    if cmd == "register":
        codes = ua.register(noauth)
        log(f"REGISTER {where}: risposte: {codes_text(codes)}")
        return 0 if codes[-1] == 200 else 1
    if cmd in ("invite", "call"):
        codes, dialog, answer = ua.invite(rest[0], noauth)
        log(f"INVITE {where} crypto={'sì' if crypto else 'no'}: risposte: {codes_text(codes)}")
        if answer:
            log(f"risposta SDP: m={answer['m']} crypto={answer['suite'] or 'no'}")
        if not dialog:
            return 1
        if cmd == "invite":
            ua.bye(dialog)
            return 0
        if media:
            back, ok, plain = ua.echo_media(answer)
            log(f"media: 50 mandati, {back} tornati, {ok} decifrati SRTP, {plain} RTP in chiaro")
        if not ua.hold(dialog[1], float(rest[1])):
            log("CADUTA: Asterisk ha chiuso la chiamata")
            return 1
        log(f"rimasta su {rest[1]} s, BYE -> {show(ua.bye(dialog))}")
        return 0
    if cmd == "answer":
        codes = ua.register()
        log(f"REGISTER {where}: risposte: {codes_text(codes)}")
        deadline = time.time() + float(rest[1])
        while time.time() < deadline:
            msg = ua.pending.pop(0) if ua.pending else ua.t.recv(1.0)
            if msg is None:
                if ua.t.closed:
                    log("nessuna chiamata: connessione chiusa")
                    return 1
                continue
            start, headers, body = parse(msg)
            if start.startswith("INVITE"):
                offer = sdp_summary(body)
                log(f"INVITE ricevuto su {ua.t.name}: offerta m={offer['m']} "
                    f"crypto={offer['suite'] or 'no'}")
                ua.reply(headers, 200, "OK", body=ua.sdp(bool(offer["suite"]) and crypto,
                                                       offer["m"] if crypto else None),
                         to_tag=rand())
                log("risposto")
                if not ua.hold(hget(headers, "call-id"), float(rest[0])):
                    log("chiusa dall'altra parte")
                    return 0
                log("CADUTA? nessun BYE entro il tempo")
                return 1
            if not start.startswith("SIP/2.0"):
                ua.reply(headers, 200, "OK")
        log("nessuna chiamata arrivata")
        return 1
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
