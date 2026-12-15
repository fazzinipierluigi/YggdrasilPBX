#!/usr/bin/env python3
"""Telefono python3 della prova end-to-end del SIP su TLS e SRTP (sezione 16r).

Derivato da spike-tls/spike.py, prova tolta dal repository e rimasta nella
storia di git (Task 1, vincolo 12 del documento della prova):
SIPp 3.6.1 non ha il TLS, quindi REGISTER e INVITE su TLS e l'SRTP si provano
con questo telefono (modulo ssl, pylibsrtp). Gira nei container SIPp con
`run.sh py` o `run.sh pystart`; la CA del test è /work/ca.pem (`run.sh
prov-ca`). Ogni risultato è una riga che il test legge con grep.

  tlsphone.py [--tcp|--tls] [--crypto] [--expires N] [--repeat N] PBX register UTENTE PASSWORD
  tlsphone.py [--tls] [--crypto] PBX invite UTENTE PASSWORD NUMERO
  tlsphone.py [--tls] [--crypto] PBX call UTENTE PASSWORD NUMERO SECONDI [--media]
  tlsphone.py [--tls] [--crypto] [--echo] PBX answer UTENTE PASSWORD SECONDI ATTESA
  tlsphone.py [--tls] [--crypto] PBX refer UTENTE PASSWORD NUMERO ATTESA
  tlsphone.py [--min 1.1|1.2|1.3] [--max 1.1|1.2|1.3] PBX handshake
  tlsphone.py uas PORTA:CERT:KEY …

Righe stampate: «RISPOSTE prima=… finale=… (dopo=…)», «SDP m=… crypto=…»,
«MEDIA mandati=… tornati=… decifrati=… chiaro=…», «CADUTA», «CONNESSIONE
CHIUSA», «INVITE_RICEVUTO m=… crypto=…», «REFER 202», «NOTIFY …»,
«HANDSHAKE ok versione=… seriale=… sha256=…» o «HANDSHAKE fallito …»,
«ECO ricevuti=… rimandati=… scartati=…». uas ascolta in TLS (una porta per
certificato) e risponde 603 agli INVITE (l'operatore di un trunk).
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
import warnings

warnings.simplefilter("ignore")
TIMEOUT = 4.0
CA = os.environ.get("PHONE_CA", "/work/ca.pem")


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
                ctx.verify_flags &= ~ssl.VERIFY_X509_STRICT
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
        self.call_crypto = crypto
        self.call_proto = None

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
            self.last_to_tag = to_tag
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

    def register(self, noauth=False, expires=300):
        call_id = rand(16)
        uri = f"sip:{self.pbx}"
        _, cseq = self.request("REGISTER", uri, call_id, extra=[f"Expires: {expires}"])
        first, final, headers, _ = self.wait_final(call_id, cseq)
        out = [first, final]
        if final == 401 and not noauth:
            auth = self.digest(hget(headers, "www-authenticate"), "REGISTER", uri)
            _, cseq = self.request("REGISTER", uri, call_id,
                                   extra=[f"Expires: {expires}", f"Authorization: {auth}"])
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
            if method == "INVITE":
                # re-INVITE di Asterisk (per esempio dopo un trasferimento):
                # si conferma con lo stesso tipo di media della chiamata.
                self.reply(headers, 200, "OK", body=self.sdp(self.call_crypto, self.call_proto))
            elif method in ("OPTIONS", "NOTIFY", "BYE", "UPDATE"):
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
        end = time.time() + 1.0
        self.media.sock.settimeout(0.1)
        while time.time() < end:
            try:
                data = self.media.sock.recv(2048)
            except socket.timeout:
                continue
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
    names = ("prima", "finale", "dopo")
    return " ".join(f"{n}={show(c)}" for n, c in zip(names, codes))


def echo_loop(ua, offer, stop, stats):
    """Rimanda i pacchetti RTP ricevuti (in SRTP se la risposta ha la crypto:
    decifra con la chiave dell'offerta, cifra con la propria)."""
    rx = tx = None
    if ua.crypto and offer["key"]:
        import pylibsrtp
        rx = pylibsrtp.Session(pylibsrtp.Policy(key=offer["key"],
                                                ssrc_type=pylibsrtp.Policy.SSRC_ANY_INBOUND))
        tx = pylibsrtp.Session(pylibsrtp.Policy(key=ua.media.key,
                                                ssrc_type=pylibsrtp.Policy.SSRC_ANY_OUTBOUND))
    ua.media.sock.settimeout(0.2)
    while not stop.is_set():
        try:
            data, addr = ua.media.sock.recvfrom(2048)
        except socket.timeout:
            continue
        stats["ricevuti"] += 1
        try:
            out = tx.protect(rx.unprotect(data)) if rx else data
        except Exception:
            stats["scartati"] += 1
            continue
        ua.media.sock.sendto(out, addr)
        stats["rimandati"] += 1


def dialog_request(ua, method, cseq, headers, extra=()):
    """Richiesta nel dialogo di un INVITE ricevuto: From = To dell'INVITE
    (con il tag scelto da noi), To = From dell'INVITE, Request-URI = Contact
    di Asterisk."""
    lines = [
        f"{method} {uri_of(hget(headers, 'contact'))} SIP/2.0",
        f"Via: SIP/2.0/{ua.t.name} {ua.t.me};branch=z9hG4bK{rand()};rport",
        "Max-Forwards: 70",
        f"From: {hget(headers, 'to')}",
        f"To: {hget(headers, 'from')}",
        f"Call-ID: {hget(headers, 'call-id')}",
        f"CSeq: {cseq} {method}",
        f"Contact: {ua.contact}",
        "User-Agent: ygg-16r-tls",
        *extra,
        "Content-Length: 0",
    ]
    ua.t.send("\r\n".join(lines) + "\r\n\r\n")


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


VERSIONS = {"1.1": ssl.TLSVersion.TLSv1_1, "1.2": ssl.TLSVersion.TLSv1_2,
            "1.3": ssl.TLSVersion.TLSv1_3}


def handshake(pbx, low, high):
    """Un handshake TLS verso 5061, verificato con la CA del test. Il livello
    di sicurezza 0 lascia al client la scelta del protocollo: un rifiuto di
    TLS 1.0 o 1.1 è del server, non del client."""
    ctx = ssl.create_default_context(cafile=CA)
    ctx.verify_flags &= ~ssl.VERIFY_X509_STRICT
    ctx.set_ciphers("DEFAULT:@SECLEVEL=0")
    ctx.minimum_version = VERSIONS[low]
    ctx.maximum_version = VERSIONS[high]
    try:
        with socket.create_connection((pbx, 5061), timeout=5) as raw:
            with ctx.wrap_socket(raw, server_hostname=pbx) as tls:
                cert = tls.getpeercert()
                der = tls.getpeercert(binary_form=True)
                print(f"HANDSHAKE ok versione={tls.version()} seriale={cert['serialNumber'].lower()} "
                      f"sha256={hashlib.sha256(der).hexdigest()}", flush=True)
                return 0
    except (ssl.SSLError, OSError) as err:
        print(f"HANDSHAKE fallito {type(err).__name__}: {err}", flush=True)
        return 1


def main():
    args = sys.argv[1:]
    if args and args[0] == "uas":
        uas(args[1:])
        return 0
    kind, crypto, echo, expires, repeat = "udp", False, False, 300, 1
    low, high = "1.2", "1.3"
    while args and args[0].startswith("--"):
        flag, args = args[0], args[1:]
        if flag == "--tcp":
            kind = "tcp"
        elif flag == "--tls":
            kind = "tls"
        elif flag == "--crypto":
            crypto = True
        elif flag == "--echo":
            echo = True
        elif flag == "--expires":
            expires, args = int(args[0]), args[1:]
        elif flag == "--repeat":
            repeat, args = int(args[0]), args[1:]
        elif flag == "--min":
            low, args = args[0], args[1:]
        elif flag == "--max":
            high, args = args[0], args[1:]
    if len(args) >= 2 and args[1] == "handshake":
        return handshake(args[0], low, high)
    pbx, cmd, user, password, rest = args[0], args[1], args[2], args[3], args[4:]
    noauth = "--noauth" in rest
    media = "--media" in rest
    rest = [a for a in rest if a not in ("--noauth", "--media")]
    try:
        ua = Ua(pbx, kind, user, password, crypto)
    except (ssl.SSLError, OSError) as err:
        print(f"CONNESSIONE fallita {kind.upper()} -> {pbx}: {type(err).__name__}: {err}", flush=True)
        return 3
    where = f"{ua.t.name} {ua.t.me} -> {ua.t.them}"
    if cmd == "register":
        codes = []
        for _ in range(repeat):
            codes = ua.register(noauth, expires)
            print(f"RISPOSTE {codes_text(codes)}", flush=True)
        return 0 if codes[-1] == 200 else 1
    if cmd in ("invite", "call"):
        codes, dialog, answer = ua.invite(rest[0], noauth)
        print(f"RISPOSTE {codes_text(codes)}", flush=True)
        if answer:
            print(f"SDP m={answer['m']} crypto={'si' if answer['suite'] else 'no'}", flush=True)
        if not dialog:
            return 1
        if cmd == "invite":
            ua.bye(dialog)
            return 0
        if media:
            back, ok, plain = ua.echo_media(answer)
            print(f"MEDIA mandati=50 tornati={back} decifrati={ok} chiaro={plain}", flush=True)
        if not ua.hold(dialog[1], float(rest[1])):
            print("CADUTA: Asterisk ha chiuso la chiamata", flush=True)
            return 1
        print(f"BYE {show(ua.bye(dialog))}", flush=True)
        return 0
    if cmd in ("answer", "refer"):
        codes = ua.register(False, expires)
        print(f"RISPOSTE {codes_text(codes)}", flush=True)
        deadline = time.time() + float(rest[1])
        try:
            while time.time() < deadline:
                msg = ua.pending.pop(0) if ua.pending else ua.t.recv(1.0)
                if msg is None:
                    if ua.t.closed:
                        print("CONNESSIONE CHIUSA: nessuna chiamata", flush=True)
                        return 1
                    continue
                start, headers, body = parse(msg)
                if start.startswith("INVITE"):
                    return in_call(ua, cmd, rest, start, headers, body, crypto, echo, pbx)
                if not start.startswith("SIP/2.0"):
                    ua.reply(headers, 200, "OK")
            print("NESSUN_INVITE", flush=True)
            return 0
        finally:
            if expires:
                try:
                    ua.register(False, 0)
                except Exception:
                    pass
    print(__doc__)
    return 2


def in_call(ua, cmd, rest, start, headers, body, crypto, echo, pbx):
    import threading
    offer = sdp_summary(body)
    print(f"INVITE_RICEVUTO m={offer['m']} crypto={'si' if offer['suite'] else 'no'}", flush=True)
    answer_crypto = bool(offer["suite"]) and crypto
    ua.call_crypto = answer_crypto
    ua.call_proto = offer["m"] if crypto else None
    ua.reply(headers, 200, "OK", body=ua.sdp(answer_crypto, offer["m"] if crypto else None),
             to_tag=rand())
    # Il To con il tag scelto qui è quello che serve al REFER.
    to_tagged = hget(headers, "to")
    if not tag_of(to_tagged):
        to_tagged += ";tag=" + ua.last_to_tag
    print("RISPOSTO", flush=True)
    stats = {"ricevuti": 0, "rimandati": 0, "scartati": 0}
    stop = threading.Event()
    worker = None
    if echo:
        worker = threading.Thread(target=echo_loop, args=(ua, offer, stop, stats), daemon=True)
        worker.start()
    call_id = hget(headers, "call-id")
    code = 0
    try:
        if cmd == "refer":
            time.sleep(2.0)
            headers_for_refer = [(k, v) for k, v in headers if k != "to"] + [("to", to_tagged)]
            dialog_request(ua, "REFER", 1, headers_for_refer,
                           [f"Refer-To: <sip:{rest[0]}@{pbx}>"])
            finished = False
            deadline = time.time() + 20
            sent_bye = False
            while time.time() < deadline and not finished:
                msg = ua.t.recv(1.0)
                if msg is None:
                    continue
                st, hd, bd = parse(msg)
                if st.startswith("SIP/2.0"):
                    if "REFER" in (hget(hd, "cseq") or ""):
                        print(f"REFER {st.split()[1]}", flush=True)
                    continue
                method = st.split()[0]
                if method == "NOTIFY":
                    state = hget(hd, "subscription-state") or ""
                    frag = bd.strip().splitlines()[0] if bd.strip() else ""
                    print(f"NOTIFY {state.split(';')[0]} {frag}", flush=True)
                    ua.reply(hd, 200, "OK")
                    finished = state.startswith("terminated")
                elif method == "BYE":
                    ua.reply(hd, 200, "OK")
                    print("BYE_RICEVUTO", flush=True)
                    sent_bye = True
                    finished = True
                else:
                    ua.reply(hd, 200, "OK")
            if not sent_bye:
                time.sleep(0.5)
                dialog_request(ua, "BYE", 2, headers_for_refer)
                ua.t.recv(2.0)
        else:
            if not ua.hold(call_id, float(rest[0])):
                print("CHIUSA_DALL_ALTRA_PARTE", flush=True)
            else:
                print("NESSUN_BYE", flush=True)
                code = 1
    finally:
        stop.set()
        if worker:
            worker.join(1)
            print(f"ECO ricevuti={stats['ricevuti']} rimandati={stats['rimandati']} "
                  f"scartati={stats['scartati']}", flush=True)
    return code


if __name__ == "__main__":
    sys.exit(main())
