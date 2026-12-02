#!/usr/bin/env python3
"""UA SIP minimo della prova della sicurezza (Fase 2, pezzo 7, Task 1).

Riprende il telefono di spike.py del pezzo 6 (parse, hget, dialoghi), ridotto
a quello che serve qui e con in più UDP e TCP, IPv4 e IPv6 e l'autenticazione
digest. Per la prova dell'iniezione nel log: SPIKE_RESPONSE sostituisce la
response calcolata (fra virgolette), SPIKE_RESPONSE_RAW la scrive senza
virgolette, SPIKE_NONCE_RAW scrive così il nonce, SPIKE_CALL_ID fissa il
Call-ID. Gira dentro i container dei telefoni, ognuno col suo IP sulla rete
della prova; run.sh lo lancia con docker exec.

  spike.py [--tcp] PBX register UTENTE PASSWORD [--noauth]
  spike.py [--tcp] PBX invite   UTENTE PASSWORD NUMERO [--noauth]
  spike.py [--tcp] PBX call     UTENTE PASSWORD NUMERO SECONDI
  spike.py [--tcp] PBX answer   UTENTE PASSWORD SECONDI

register e invite stampano la prima risposta e la finale («nessuna» se in
4 s non arriva niente). --noauth non risponde alla sfida: serve a vedere
cosa risponde Asterisk prima dell'autenticazione. call collega una chiamata
e la tiene SECONDI, poi riaggancia; answer si registra e risponde alla prima
chiamata. Entrambi stampano «CADUTA» se Asterisk chiude prima del tempo.
Il codice d'uscita è 0 se l'esito è quello normale del comando.
"""
import hashlib
import os
import random
import re
import socket
import sys
import time

TIMEOUT = 4.0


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


class Transport:
    """Un socket verso Asterisk, UDP o TCP, IPv4 o IPv6."""

    def __init__(self, pbx, tcp):
        family = socket.AF_INET6 if ":" in pbx else socket.AF_INET
        self.tcp = tcp
        self.pbx = (pbx, 5060)
        kind = socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM
        self.sock = socket.socket(family, kind)
        self.sock.bind(("::" if family == socket.AF_INET6 else "0.0.0.0", 0))
        self.sock.connect(self.pbx)
        self.local = self.sock.getsockname()[:2]
        self.buf = b""
        self.name = "TCP" if tcp else "UDP"

    def host(self, addr):
        return f"[{addr}]" if ":" in addr else addr

    @property
    def me(self):
        return f"{self.host(self.local[0])}:{self.local[1]}"

    @property
    def them(self):
        return f"{self.host(self.pbx[0])}:5060"

    def send(self, text):
        self.sock.sendall(text.encode())

    def recv(self, timeout):
        """Un messaggio SIP intero o None alla scadenza."""
        deadline = time.time() + timeout
        while True:
            if not self.tcp:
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
            left = deadline - time.time()
            if left <= 0:
                return None
            self.sock.settimeout(left)
            try:
                data = self.sock.recv(65535)
            except socket.timeout:
                return None
            if not data:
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


class Ua:
    def __init__(self, pbx, tcp, user, password):
        self.t = Transport(pbx, tcp)
        self.pbx = pbx
        self.user = user
        self.password = password
        self.tag = rand()
        self.aor = f"sip:{user}@{self.t.host(pbx)}"
        self.contact = f"<sip:{user}@{self.t.me};transport={self.t.name.lower()}>"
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
            "User-Agent: ygg-spike-sec",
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
        # SPIKE_NONCE_RAW: nonce senza virgolette e scelto dal client.
        shown_nonce = os.environ.get("SPIKE_NONCE_RAW")
        shown_nonce = f'"{nonce}"' if shown_nonce is None else shown_nonce
        value = (f'Digest username="{self.user}", realm="{realm}", nonce={shown_nonce}, '
                 f'uri="{uri}", algorithm=MD5')
        if "auth" in params.get("qop", ""):
            cnonce, nc = rand(8), "00000001"
            resp = hashlib.md5(f"{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}".encode()).hexdigest()
            value += f', response={quoted_response(resp)}, qop=auth, nc={nc}, cnonce="{cnonce}"'
        else:
            resp = hashlib.md5(f"{ha1}:{nonce}:{ha2}".encode()).hexdigest()
            value += f', response={quoted_response(resp)}'
        if "opaque" in params:
            value += f', opaque="{params["opaque"]}"'
        return value

    def wait_final(self, call_id, cseq, timeout=TIMEOUT):
        """Prima risposta e risposta finale alla transazione (CSeq)."""
        first = None
        deadline = time.time() + timeout
        while time.time() < deadline:
            msg = self.t.recv(deadline - time.time())
            if msg is None:
                break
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
        call_id = os.environ.get("SPIKE_CALL_ID", rand(16))
        uri = f"sip:{self.t.host(self.pbx)}"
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
        call_id = os.environ.get("SPIKE_CALL_ID", rand(16))
        uri = f"sip:{exten}@{self.t.host(self.pbx)}"
        body = self.sdp()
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
        if final == 200:
            target = uri_of(hget(headers, "contact")) or uri
            to = hget(headers, "to")
            self.request("ACK", target, call_id, to=to, cseq=cseq)
            dialog = (target, call_id, to)
        return codes, dialog

    def sdp(self):
        ip = self.t.local[0]
        fam = "IP6" if ":" in ip else "IP4"
        return (f"v=0\r\no=- 1 1 IN {fam} {ip}\r\ns=-\r\nc=IN {fam} {ip}\r\nt=0 0\r\n"
                f"m=audio 40000 RTP/AVP 8 0\r\na=rtpmap:8 PCMA/8000\r\n"
                f"a=rtpmap:0 PCMU/8000\r\na=sendrecv\r\n")

    def hold(self, call_id, seconds):
        """Tiene la chiamata: True se resta su per tutti i SECONDI."""
        deadline = time.time() + seconds
        while time.time() < deadline:
            msg = self.pending.pop(0) if self.pending else self.t.recv(min(1.0, deadline - time.time()))
            if msg is None:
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


def quoted_response(resp):
    """La response del digest: fra virgolette, o quella di SPIKE_RESPONSE (fra
    virgolette) o di SPIKE_RESPONSE_RAW (senza virgolette, così com'è)."""
    if "SPIKE_RESPONSE_RAW" in os.environ:
        return os.environ["SPIKE_RESPONSE_RAW"]
    return '"' + os.environ.get("SPIKE_RESPONSE", resp) + '"'


def show(code):
    return "nessuna" if code is None else str(code)


def codes_text(codes):
    """prima risposta, finale e, se c'è stata la sfida, finale dopo l'autenticazione."""
    names = ("prima", "finale", "dopo l'autenticazione")
    return ", ".join(f"{n} {show(c)}" for n, c in zip(names, codes))


def main():
    args = sys.argv[1:]
    tcp = False
    if args and args[0] == "--tcp":
        tcp, args = True, args[1:]
    pbx, cmd, user, password, rest = args[0], args[1], args[2], args[3], args[4:]
    noauth = "--noauth" in rest
    rest = [a for a in rest if a != "--noauth"]
    ua = Ua(pbx, tcp, user, password)
    where = f"{ua.t.name} {ua.t.me} -> {ua.t.them}"
    if cmd == "register":
        codes = ua.register(noauth)
        log(f"REGISTER {where}: risposte: {codes_text(codes)}")
        return 0 if codes[-1] == 200 else 1
    if cmd == "invite":
        codes, dialog = ua.invite(rest[0], noauth)
        log(f"INVITE {where}: risposte: {codes_text(codes)}")
        if dialog:
            ua.bye(dialog)
        return 0 if dialog else 1
    if cmd == "call":
        codes, dialog = ua.invite(rest[0])
        log(f"INVITE {where}: risposte: {codes_text(codes)}")
        if not dialog:
            log("chiamata non collegata")
            return 1
        log("collegata")
        if not ua.hold(dialog[1], float(rest[1])):
            log("CADUTA: Asterisk ha chiuso la chiamata")
            return 1
        log(f"rimasta su {rest[1]} s, BYE -> {show(ua.bye(dialog))}")
        return 0
    if cmd == "answer":
        codes = ua.register()
        log(f"REGISTER {where}: risposte: {codes_text(codes)}")
        deadline = time.time() + 30
        while time.time() < deadline:
            msg = ua.pending.pop(0) if ua.pending else ua.t.recv(1.0)
            if msg is None:
                continue
            start, headers, _ = parse(msg)
            if start.startswith("INVITE"):
                ua.reply(headers, 200, "OK", body=ua.sdp(), to_tag=rand())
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
