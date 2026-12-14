#!/usr/bin/env python3
"""Telefono di un interno che parcheggia con un trasferimento assistito.

Eseguito nel container SIPp dei telefoni con `run.sh pystart`. SIPp lega una
chiamata a un solo Call-ID: il trasferimento assistito richiede invece due
dialoghi e, nel Refer-To, i tag del secondo scelti da Asterisk (come il
telefono della prova spike-services, tolta dal repository: resta nella
storia di git).

Il telefono è già registrato (register.xml, Contact sulla porta --port):
  1. aspetta una chiamata in arrivo e risponde (dialogo 1);
  2. chiama il numero del lotto con l'autenticazione digest (dialogo 2, la
     consultazione: Asterisk annuncia lo slot prenotato);
  3. dopo --consult secondi manda sul dialogo 1 un REFER con Refer-To verso
     il lotto e Replaces del dialogo 2;
  4. si aspetta 202 e una NOTIFY finale «SIP/2.0 200», poi chiude i dialoghi
     rimasti aperti.
Esce con 0 se tutto è andato come atteso, con 1 altrimenti (il motivo è
nell'ultima riga dell'output).

  attended.py --pbx IP:PORTA --user UTENTE --password PASSWORD --port PORTA
              --target NUMERO [--consult SECONDI] [--wait SECONDI]
"""
import argparse
import hashlib
import queue
import random
import re
import socket
import sys
import threading
import time
import urllib.parse

T0 = time.time()


def log(*parts):
    print(f"[{time.time() - T0:7.2f}] " + " ".join(str(p) for p in parts), flush=True)


def rand(n=10):
    return "".join(random.choice("abcdef0123456789") for _ in range(n))


def parse(data):
    text = data.decode(errors="replace")
    head, _, body = text.partition("\r\n\r\n")
    lines = head.split("\r\n")
    headers = []
    for line in lines[1:]:
        if line[:1] in (" ", "\t") and headers:
            headers[-1] = (headers[-1][0], headers[-1][1] + " " + line.strip())
            continue
        name, _, value = line.partition(":")
        headers.append((name.strip().lower(), value.strip()))
    compact = {"i": "call-id", "f": "from", "t": "to", "v": "via", "m": "contact",
               "l": "content-length", "c": "content-type"}
    headers = [(compact.get(n, n), v) for n, v in headers]
    return lines[0], headers, body


def hget(headers, name):
    for n, v in headers:
        if n == name:
            return v
    return None


def hall(headers, name):
    return [v for n, v in headers if n == name]


def tag_of(value):
    m = re.search(r";\s*tag=([^;>\s]+)", value or "")
    return m.group(1) if m else None


def uri_of(value):
    m = re.search(r"<([^>]+)>", value or "")
    return m.group(1) if m else (value or "").split(";")[0].strip()


class Dialog:
    def __init__(self, call_id, local_tag, local_uri, remote_uri):
        self.call_id = call_id
        self.local_tag = local_tag
        self.remote_tag = None
        self.local_uri = local_uri
        self.remote_uri = remote_uri
        self.remote_target = None
        self.cseq = 1
        self.ended = False
        self.notifies = []


class Phone:
    def __init__(self, pbx, user, password, port):
        self.pbx = pbx
        self.user = user
        self.password = password
        self.port = port
        probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        probe.connect(pbx)
        self.ip = probe.getsockname()[0]
        probe.close()
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("0.0.0.0", port))
        # RTP: ricevuto e scartato (nessun ICMP verso Asterisk).
        self.rtp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.rtp.bind(("0.0.0.0", 0))
        self.rtp_port = self.rtp.getsockname()[1]
        self.dialogs = {}
        self.responses = {}
        self.incoming = queue.Queue()
        self.lock = threading.Lock()
        threading.Thread(target=self._loop, daemon=True).start()
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    def _rtp_loop(self):
        while True:
            self.rtp.recvfrom(2048)

    def send(self, text, addr=None):
        self.sock.sendto(text.encode(), addr or self.pbx)

    def _loop(self):
        while True:
            data, addr = self.sock.recvfrom(65535)
            try:
                self._handle(data, addr)
            except Exception as err:  # noqa: BLE001
                log(f"errore: {err!r}")

    def _handle(self, data, addr):
        start, headers, body = parse(data)
        call_id = hget(headers, "call-id")
        if start.startswith("SIP/2.0"):
            code = int(start.split()[1])
            key = (call_id, hget(headers, "cseq"))
            with self.lock:
                q = self.responses.setdefault(key, queue.Queue())
            q.put((code, headers))
            return
        method = start.split()[0]
        dlg = self.dialogs.get(call_id)
        log(f"ricevuto {method} ({call_id[:12]})")
        if method == "ACK":
            return
        if method == "INVITE" and dlg is None:
            dlg = Dialog(call_id, rand(), uri_of(hget(headers, "to")), uri_of(hget(headers, "from")))
            dlg.remote_tag = tag_of(hget(headers, "from"))
            dlg.remote_target = uri_of(hget(headers, "contact"))
            self.dialogs[call_id] = dlg
            self.reply(headers, 180, "Ringing", dlg=dlg, addr=addr)
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
            self.incoming.put(dlg)
            return
        if dlg is None:
            self.reply(headers, 481, "Call/Transaction Does Not Exist", addr=addr)
            return
        if method == "INVITE":
            # Re-INVITE (o ritrasmissione): stessa risposta.
            contact = hget(headers, "contact")
            if contact:
                dlg.remote_target = uri_of(contact)
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
        elif method == "BYE":
            dlg.ended = True
            self.reply(headers, 200, "OK", addr=addr)
        elif method == "NOTIFY":
            state = hget(headers, "subscription-state") or ""
            frag = body.strip().splitlines()[0] if body.strip() else ""
            dlg.notifies.append((state, frag))
            self.reply(headers, 200, "OK", addr=addr)
        else:
            self.reply(headers, 200, "OK", addr=addr)

    def contact(self):
        return f"<sip:{self.user}@{self.ip}:{self.port}>"

    def sdp(self):
        return (f"v=0\r\no=ua 1 1 IN IP4 {self.ip}\r\ns=-\r\nc=IN IP4 {self.ip}\r\nt=0 0\r\n"
                f"m=audio {self.rtp_port} RTP/AVP 8\r\na=rtpmap:8 PCMA/8000\r\na=sendrecv\r\n")

    def reply(self, headers, code, reason, sdp=False, dlg=None, addr=None):
        lines = [f"SIP/2.0 {code} {reason}"]
        lines += [f"Via: {via}" for via in hall(headers, "via")]
        lines.append(f"From: {hget(headers, 'from')}")
        to = hget(headers, "to")
        if dlg is not None and not tag_of(to):
            to = f"{to};tag={dlg.local_tag}"
        lines.append(f"To: {to}")
        lines.append(f"Call-ID: {hget(headers, 'call-id')}")
        lines.append(f"CSeq: {hget(headers, 'cseq')}")
        if dlg is not None:
            lines.append(f"Contact: {self.contact()}")
        body = self.sdp() if sdp else ""
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body)}")
        self.send("\r\n".join(lines) + "\r\n\r\n" + body, addr)

    def request(self, dlg, method, uri, extra=(), sdp=False, branch=None, cseq=None):
        branch = branch or "z9hG4bK" + rand()
        cseq = dlg.cseq if cseq is None else cseq
        to = f"<{dlg.remote_uri}>" + (f";tag={dlg.remote_tag}" if dlg.remote_tag else "")
        body = self.sdp() if sdp else ""
        lines = [f"{method} {uri} SIP/2.0",
                 f"Via: SIP/2.0/UDP {self.ip}:{self.port};branch={branch};rport",
                 "Max-Forwards: 70",
                 f"From: <{dlg.local_uri}>;tag={dlg.local_tag}",
                 f"To: {to}",
                 f"Call-ID: {dlg.call_id}",
                 f"CSeq: {cseq} {method}",
                 f"Contact: {self.contact()}"]
        lines += list(extra)
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body)}")
        with self.lock:
            q = self.responses.setdefault((dlg.call_id, f"{cseq} {method}"), queue.Queue())
        self.send("\r\n".join(lines) + "\r\n\r\n" + body)
        return q, branch

    @staticmethod
    def final(q, timeout=10):
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                return None, None
            try:
                code, headers = q.get(timeout=left)
            except queue.Empty:
                return None, None
            if code >= 200:
                return code, headers

    def authorization(self, challenge, method, uri):
        params = dict(re.findall(r'(\w+)="?([^",]*)"?', challenge))
        realm, nonce = params.get("realm", ""), params.get("nonce", "")
        ha1 = hashlib.md5(f"{self.user}:{realm}:{self.password}".encode()).hexdigest()
        ha2 = hashlib.md5(f"{method}:{uri}".encode()).hexdigest()
        fields = [f'username="{self.user}"', f'realm="{realm}"', f'nonce="{nonce}"',
                  f'uri="{uri}"', "algorithm=MD5"]
        if "auth" in params.get("qop", "").split(","):
            cnonce, nc = rand(16), "00000001"
            response = hashlib.md5(f"{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}".encode()).hexdigest()
            fields += ["qop=auth", f"nc={nc}", f'cnonce="{cnonce}"']
        else:
            response = hashlib.md5(f"{ha1}:{nonce}:{ha2}".encode()).hexdigest()
        fields.append(f'response="{response}"')
        if "opaque" in params:
            fields.append(f'opaque="{params["opaque"]}"')
        return "Authorization: Digest " + ", ".join(fields)

    def call(self, exten):
        """INVITE autenticato verso Asterisk; il dialogo confermato."""
        host = f"{self.pbx[0]}:{self.pbx[1]}"
        dlg = Dialog(rand(16) + "@attended", rand(), f"sip:{self.user}@{self.pbx[0]}",
                     f"sip:{exten}@{self.pbx[0]}")
        self.dialogs[dlg.call_id] = dlg
        uri = f"sip:{exten}@{host}"
        extra = []
        for _ in range(2):
            q, branch = self.request(dlg, "INVITE", uri, extra=extra, sdp=True)
            code, headers = self.final(q, 15)
            if code is None:
                raise RuntimeError(f"chiamata a {exten}: nessuna risposta finale")
            dlg.remote_tag = tag_of(hget(headers, "to"))
            if code < 300:
                break
            self.request(dlg, "ACK", uri, branch=branch, cseq=dlg.cseq)
            challenge = hget(headers, "www-authenticate")
            if code != 401 or not challenge or extra:
                raise RuntimeError(f"chiamata a {exten}: {code}")
            extra = [self.authorization(challenge, "INVITE", uri)]
            dlg.remote_tag = None
            dlg.cseq += 1
        dlg.remote_target = uri_of(hget(headers, "contact"))
        self.request(dlg, "ACK", dlg.remote_target, cseq=dlg.cseq)
        log(f"chiamata a {exten} confermata")
        return dlg

    def refer(self, dlg, refer_to):
        dlg.cseq += 1
        q, _ = self.request(dlg, "REFER", dlg.remote_target,
                            extra=[f"Refer-To: <{refer_to}>",
                                   f"Referred-By: <sip:{self.user}@{self.pbx[0]}>"])
        code, _ = self.final(q)
        return code

    def bye(self, dlg):
        if dlg.ended:
            return
        dlg.cseq += 1
        q, _ = self.request(dlg, "BYE", dlg.remote_target)
        code, _ = self.final(q, 5)
        dlg.ended = True
        log(f"BYE -> {code}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pbx", required=True)
    parser.add_argument("--user", required=True)
    parser.add_argument("--password", required=True)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--target", required=True)
    parser.add_argument("--consult", type=float, default=3.0)
    parser.add_argument("--wait", type=float, default=60.0)
    args = parser.parse_args()
    host, _, port = args.pbx.partition(":")
    phone = Phone((host, int(port or 5060)), args.user, args.password, args.port)
    log(f"in ascolto su {phone.ip}:{args.port}")
    try:
        first = phone.incoming.get(timeout=args.wait)
    except queue.Empty:
        log("ESITO: nessuna chiamata in arrivo")
        return 1
    log("chiamata in arrivo risposta")
    time.sleep(1)
    consult = phone.call(args.target)
    time.sleep(args.consult)
    replaces = f"{consult.call_id};to-tag={consult.remote_tag};from-tag={consult.local_tag}"
    refer_to = (f"sip:{args.target}@{host}:{port or 5060}"
                f"?Replaces={urllib.parse.quote(replaces, safe='')}")
    code = phone.refer(first, refer_to)
    log(f"REFER -> {code}")
    if code != 202:
        log(f"ESITO: REFER rifiutato ({code})")
        return 1
    final = None
    deadline = time.time() + 10
    while time.time() < deadline and final is None:
        for state, frag in first.notifies:
            if state.startswith("terminated"):
                final = frag
        time.sleep(0.1)
    log(f"NOTIFY finale: {final!r}")
    # Asterisk può chiudere da sé i due dialoghi di chi trasferisce; quelli
    # rimasti li chiude il telefono, come in RFC 5589.
    time.sleep(2)
    for dlg in (first, consult):
        phone.bye(dlg)
    if not final or "200" not in final:
        log("ESITO: trasferimento non riuscito")
        return 1
    log("ESITO: trasferimento assistito riuscito")
    return 0


if __name__ == "__main__":
    sys.exit(main())
