"""Prova WebRTC su Asterisk 22.11 (Fase 4, pezzo 12a, Task 1).

Sola libreria standard. Dentro il container di run.sh:
- due telefoni UDP (acme-166 su 5071, acme-167 su 5072) che rispondono da
  soli secondo la fase;
- un client WebSocket verso ws://127.0.0.1:8088/ws (sottoprotocollo `sip`)
  che si registra come `acme-166<suffisso>` con il digest, riceve e fa
  chiamate con un SDP WebRTC finto (nessun media);
- letture con `asterisk -rx` e con ARI.
Ogni fatto stampa PASS o FAIL; codice d'uscita 1 se c'è un FAIL.
"""

import base64
import hashlib
import json
import os
import queue
import random
import re
import shlex
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

SFX = os.environ.get("SPIKE_SUFFIX", ".web")
AST = shlex.split(os.environ.get("SPIKE_AST", "asterisk"))
WEB = "acme-166" + SFX
PASSWORD = "Spike0123456789abcdefABCDEF01234"
LOG = "/var/ast/log/full"
FAILS = []


def check(ok, what, detail=""):
    print(("PASS " if ok else "FAIL ") + what + (f" -- {detail}" if detail else ""))
    sys.stdout.flush()
    if not ok:
        FAILS.append(what)


def note(text):
    print("NOTE " + text)
    sys.stdout.flush()


def ast(cmd):
    out = subprocess.run(AST + ["-rx", cmd], capture_output=True, text=True, timeout=10)
    return out.stdout


def ari(path):
    req = urllib.request.Request("http://127.0.0.1:8088/ari" + path)
    token = base64.b64encode(b"spike:spike").decode()
    req.add_header("Authorization", "Basic " + token)
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, json.loads(resp.read() or b"null")
    except urllib.error.HTTPError as err:
        return err.code, None


def log_since(offset):
    with open(LOG, encoding="utf-8", errors="replace") as fh:
        fh.seek(offset)
        return fh.read()


def log_offset():
    return os.path.getsize(LOG)


def rnd(n=10):
    return "".join(random.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(n))


# --- SIP -----------------------------------------------------------------

COMPACT = {"f": "from", "t": "to", "i": "call-id", "m": "contact", "l": "content-length", "v": "via"}


class Msg:
    def __init__(self, raw):
        head, _, body = raw.partition("\r\n\r\n")
        lines = head.split("\r\n")
        self.start = lines[0]
        self.headers = []
        for line in lines[1:]:
            name, _, value = line.partition(":")
            name = name.strip().lower()
            self.headers.append((COMPACT.get(name, name), value.strip()))
        self.body = body
        self.raw = raw

    def h(self, name):
        for k, v in self.headers:
            if k == name:
                return v
        return None

    def all(self, name):
        return [v for k, v in self.headers if k == name]

    @property
    def is_request(self):
        return not self.start.startswith("SIP/2.0")

    @property
    def method(self):
        return self.start.split(" ", 1)[0] if self.is_request else self.h("cseq").split()[1]

    @property
    def status(self):
        return None if self.is_request else int(self.start.split()[1])


def build(start, headers, body=""):
    lines = [start] + [f"{k}: {v}" for k, v in headers]
    lines.append(f"Content-Length: {len(body.encode())}")
    return "\r\n".join(lines) + "\r\n\r\n" + body


def response(req, code, reason, to_tag=None, extra=(), body=""):
    headers = [("Via", v) for v in req.all("via")]
    to = req.h("to")
    if to_tag and ";tag=" not in to:
        to += ";tag=" + to_tag
    headers += [("From", req.h("from")), ("To", to), ("Call-ID", req.h("call-id")),
                ("CSeq", req.h("cseq"))]
    headers += list(extra)
    if body:
        headers.append(("Content-Type", "application/sdp"))
    return build(f"SIP/2.0 {code} {reason}", headers, body)


def plain_sdp(port):
    return (
        "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\n"
        f"m=audio {port} RTP/AVP 8 0\r\na=rtpmap:8 PCMA/8000\r\na=rtpmap:0 PCMU/8000\r\n"
        "a=sendrecv\r\n"
    )


def webrtc_sdp(setup):
    """SDP WebRTC finto (§25): DTLS, ICE, rtcp-mux, solo PCMA/PCMU."""
    fp = ":".join(f"{random.randrange(256):02X}" for _ in range(32))
    return (
        "v=0\r\no=- 4611731400430051336 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n"
        "a=group:BUNDLE 0\r\na=msid-semantic: WMS spike\r\n"
        "m=audio 9 UDP/TLS/RTP/SAVPF 8 0\r\nc=IN IP4 0.0.0.0\r\na=rtcp:9 IN IP4 0.0.0.0\r\n"
        "a=candidate:1 1 udp 2122260223 127.0.0.1 40000 typ host generation 0\r\n"
        f"a=ice-ufrag:{rnd(4)}\r\na=ice-pwd:{rnd(24)}\r\na=ice-options:trickle\r\n"
        f"a=fingerprint:sha-256 {fp}\r\na=setup:{setup}\r\na=mid:0\r\n"
        "a=sendrecv\r\na=rtcp-mux\r\na=rtpmap:8 PCMA/8000\r\na=rtpmap:0 PCMU/8000\r\n"
    )


# --- Telefoni UDP ----------------------------------------------------------

class Phone:
    """UA UDP minimo. mode: ring (180 e basta), busy (486), answer (200)."""

    def __init__(self, name, port):
        self.name, self.port = name, port
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", port))
        self.mode = "ring"
        self.got = queue.Queue()
        self.responses = queue.Queue()
        self.pending = {}
        threading.Thread(target=self.loop, daemon=True).start()

    def send(self, text, addr=("127.0.0.1", 5060)):
        self.sock.sendto(text.encode(), addr)

    def loop(self):
        while True:
            data, addr = self.sock.recvfrom(65535)
            msg = Msg(data.decode(errors="replace"))
            if not msg.is_request:
                self.responses.put(msg)
                continue
            self.got.put(msg.method)
            tag = "t" + self.name
            if msg.method == "INVITE":
                self.send(response(msg, 100, "Trying"), addr)
                if self.mode == "busy":
                    self.send(response(msg, 486, "Busy Here", tag), addr)
                elif self.mode == "answer":
                    contact = [("Contact", f"<sip:{self.name}@127.0.0.1:{self.port}>")]
                    self.send(response(msg, 200, "OK", tag, contact, plain_sdp(self.port + 1000)), addr)
                else:
                    self.send(response(msg, 180, "Ringing", tag), addr)
                    self.pending[msg.h("call-id")] = msg
            elif msg.method == "CANCEL":
                self.send(response(msg, 200, "OK", tag), addr)
                inv = self.pending.pop(msg.h("call-id"), None)
                if inv:
                    self.send(response(inv, 487, "Request Terminated", tag), addr)
            elif msg.method in ("BYE", "OPTIONS"):
                self.send(response(msg, 200, "OK", tag), addr)

    def call(self, target):
        """INVITE verso Asterisk; ritorna (call_id, tag, to) dopo la risposta finale."""
        call_id, tag, branch = rnd(16), rnd(8), "z9hG4bK" + rnd(10)
        uri = f"sip:{target}@127.0.0.1:5060"
        body = plain_sdp(self.port + 1000)
        msg = build(f"INVITE {uri} SIP/2.0", [
            ("Via", f"SIP/2.0/UDP 127.0.0.1:{self.port};branch={branch};rport"),
            ("Max-Forwards", "70"),
            ("From", f"<sip:{self.name}@127.0.0.1>;tag={tag}"),
            ("To", f"<{uri}>"),
            ("Call-ID", call_id), ("CSeq", "1 INVITE"),
            ("Contact", f"<sip:{self.name}@127.0.0.1:{self.port}>"),
            ("Content-Type", "application/sdp"),
        ], body)
        self.send(msg)
        self.dialog = {"call_id": call_id, "tag": tag, "uri": uri, "branch": branch}
        return call_id

    def wait_final(self, timeout=20):
        end = time.time() + timeout
        while time.time() < end:
            try:
                r = self.responses.get(timeout=end - time.time())
            except queue.Empty:
                break
            if r.method == "INVITE" and r.status >= 200:
                d = self.dialog
                to = r.h("to")
                ack_uri = d["uri"]
                m = re.search(r"<([^>]+)>", r.h("contact") or "")
                if m and r.status == 200:
                    ack_uri = m.group(1)
                branch = d["branch"] if r.status >= 300 else "z9hG4bK" + rnd(10)
                self.send(build(f"ACK {ack_uri if r.status == 200 else d['uri']} SIP/2.0", [
                    ("Via", f"SIP/2.0/UDP 127.0.0.1:{self.port};branch={branch};rport"),
                    ("Max-Forwards", "70"),
                    ("From", f"<sip:{self.name}@127.0.0.1>;tag={d['tag']}"),
                    ("To", to), ("Call-ID", d["call_id"]), ("CSeq", "1 ACK"),
                ]))
                d["to"], d["remote"] = to, ack_uri
                return r.status
        return None

    def bye(self):
        d = self.dialog
        self.send(build(f"BYE {d['remote']} SIP/2.0", [
            ("Via", f"SIP/2.0/UDP 127.0.0.1:{self.port};branch=z9hG4bK{rnd(10)};rport"),
            ("Max-Forwards", "70"),
            ("From", f"<sip:{self.name}@127.0.0.1>;tag={d['tag']}"),
            ("To", d["to"]), ("Call-ID", d["call_id"]), ("CSeq", "2 BYE"),
        ]))

    def drain(self):
        seen = []
        while not self.got.empty():
            seen.append(self.got.get())
        return seen


# --- WebSocket (RFC 6455) --------------------------------------------------

class Ws:
    def __init__(self, host="127.0.0.1", port=8088, path="/ws"):
        self.sock = socket.create_connection((host, port), timeout=5)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall((
            f"GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\n"
            f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: sip\r\n\r\n"
        ).encode())
        head = b""
        while b"\r\n\r\n" not in head:
            chunk = self.sock.recv(1)
            if not chunk:
                raise RuntimeError("handshake interrotto")
            head += chunk
        self.handshake = head.decode(errors="replace")
        self.sock.settimeout(None)
        self.inbox = queue.Queue()
        self.closed = threading.Event()
        threading.Thread(target=self.reader, daemon=True).start()

    def _frame(self, opcode, payload):
        header = bytes([0x80 | opcode])
        n = len(payload)
        if n < 126:
            header += bytes([0x80 | n])
        elif n < 65536:
            header += bytes([0x80 | 126]) + n.to_bytes(2, "big")
        else:
            header += bytes([0x80 | 127]) + n.to_bytes(8, "big")
        mask = os.urandom(4)
        return header + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload))

    def send(self, text):
        self.sock.sendall(self._frame(1, text.encode()))

    def _read(self, n):
        buf = b""
        while len(buf) < n:
            chunk = self.sock.recv(n - len(buf))
            if not chunk:
                raise EOFError
            buf += chunk
        return buf

    def reader(self):
        try:
            while True:
                b0, b1 = self._read(2)
                opcode, n = b0 & 0x0F, b1 & 0x7F
                if n == 126:
                    n = int.from_bytes(self._read(2), "big")
                elif n == 127:
                    n = int.from_bytes(self._read(8), "big")
                payload = self._read(n)
                if opcode == 1:
                    self.inbox.put(Msg(payload.decode(errors="replace")))
                elif opcode == 9:
                    self.sock.sendall(self._frame(10, payload))
                elif opcode == 8:
                    break
        except (EOFError, OSError):
            pass
        self.closed.set()

    def close(self):
        try:
            self.sock.sendall(self._frame(8, (1000).to_bytes(2, "big")))
        except OSError:
            pass
        self.sock.close()

    def expect(self, pred, timeout=10):
        end = time.time() + timeout
        while time.time() < end:
            try:
                msg = self.inbox.get(timeout=max(0.05, end - time.time()))
            except queue.Empty:
                break
            if msg.is_request and msg.method == "OPTIONS":
                self.send(response(msg, 200, "OK"))
                continue
            if pred(msg):
                return msg
            note(f"ws: ignorato {msg.start}")
        return None


def digest(method, uri, challenge, cnonce="0a4f113b"):
    fields = dict(re.findall(r'(\w+)="?([^",]+)"?', challenge))
    realm, nonce = fields["realm"], fields["nonce"]
    ha1 = hashlib.md5(f"{WEB}:{realm}:{PASSWORD}".encode()).hexdigest()
    ha2 = hashlib.md5(f"{method}:{uri}".encode()).hexdigest()
    nc = "00000001"
    resp = hashlib.md5(f"{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}".encode()).hexdigest()
    opaque = f', opaque="{fields["opaque"]}"' if "opaque" in fields else ""
    return (f'Digest username="{WEB}", realm="{realm}", nonce="{nonce}", uri="{uri}", '
            f'response="{resp}", algorithm=MD5, qop=auth, nc={nc}, cnonce="{cnonce}"{opaque}')


class Browser:
    def __init__(self):
        self.ws = Ws()
        self.host = "spike" + rnd(6) + ".invalid"
        self.contact = f"<sip:{rnd(8)}@{self.host};transport=ws>"
        self.tag = rnd(8)
        self.reg_call_id = rnd(16)
        self.cseq = 0

    def via(self):
        return f"SIP/2.0/WS {self.host};branch=z9hG4bK{rnd(10)}"

    def register(self, expires=120):
        uri = "sip:127.0.0.1"
        challenges = []

        def send(auth=None):
            self.cseq += 1
            headers = [
                ("Via", self.via()), ("Max-Forwards", "70"),
                ("To", f"<sip:{WEB}@127.0.0.1>"),
                ("From", f"<sip:{WEB}@127.0.0.1>;tag={self.tag}"),
                ("Call-ID", self.reg_call_id), ("CSeq", f"{self.cseq} REGISTER"),
                ("Contact", f"{self.contact};expires={expires}"), ("Expires", str(expires)),
            ]
            if auth:
                headers.append(("Authorization", auth))
            self.ws.send(build(f"REGISTER {uri} SIP/2.0", headers))
            return self.ws.expect(lambda m: not m.is_request and m.method == "REGISTER"
                                  and m.status >= 200)

        first = send()
        if first is None:
            return None, []
        if first.status == 401:
            challenges = first.all("www-authenticate")
            md5 = [c for c in challenges if "MD5" in c.upper() or "algorithm" not in c.lower()]
            final = send(digest("REGISTER", uri, md5[0] if md5 else challenges[0]))
            return final, challenges
        return first, challenges

    def invite(self, target, timeout=15):
        uri = f"sip:{target}@127.0.0.1"
        call_id, tag = rnd(16), rnd(8)
        sdp = webrtc_sdp("actpass")
        auth = None
        seen = []
        for attempt in range(2):
            self.cseq += 1
            headers = [
                ("Via", self.via()), ("Max-Forwards", "70"),
                ("To", f"<{uri}>"), ("From", f"<sip:{WEB}@127.0.0.1>;tag={tag}"),
                ("Call-ID", call_id), ("CSeq", f"{self.cseq} INVITE"),
                ("Contact", self.contact), ("Content-Type", "application/sdp"),
            ]
            if auth:
                headers.append(("Authorization", auth))
            self.ws.send(build(f"INVITE {uri} SIP/2.0", headers, sdp))
            while True:
                r = self.ws.expect(lambda m: not m.is_request and m.h("call-id") == call_id,
                                   timeout)
                if r is None:
                    return seen, None
                seen.append(r.status)
                if r.status >= 200:
                    break
            ack = build(f"ACK {uri} SIP/2.0", [
                ("Via", self.via()), ("Max-Forwards", "70"), ("To", r.h("to")),
                ("From", f"<sip:{WEB}@127.0.0.1>;tag={tag}"), ("Call-ID", call_id),
                ("CSeq", f"{self.cseq} ACK"),
            ])
            if r.status == 401 and attempt == 0:
                self.ws.send(ack)
                auth = digest("INVITE", uri, r.h("www-authenticate"))
                continue
            if r.status == 200:
                m = re.search(r"<([^>]+)>", r.h("contact") or "")
                remote = m.group(1) if m else uri
                self.ws.send(ack.replace(f"ACK {uri} ", f"ACK {remote} ", 1))
                self.dialog = (call_id, tag, r.h("to"), remote)
            return seen, r
        return seen, None

    def bye(self):
        call_id, tag, to, remote = self.dialog
        self.cseq += 1
        self.ws.send(build(f"BYE {remote} SIP/2.0", [
            ("Via", self.via()), ("Max-Forwards", "70"), ("To", to),
            ("From", f"<sip:{WEB}@127.0.0.1>;tag={tag}"), ("Call-ID", call_id),
            ("CSeq", f"{self.cseq} BYE"),
        ]))
        return self.ws.expect(lambda m: not m.is_request and m.h("call-id") == call_id)


# --- Prove -----------------------------------------------------------------

def hint_state(exten):
    out = ast(f"core show hint {exten}")
    m = re.search(r"State:(\S+)", out)
    return (m.group(1) if m else out.strip()), out.strip()


def web_contacts():
    return [line for line in ast("pjsip show contacts").splitlines() if WEB in line]


def ari_web_state():
    code, body = ari("/endpoints/PJSIP/" + urllib.parse.quote(WEB, safe=""))
    return code, (body or {}).get("state")


def dial_166_unregistered(phone166, phone167, label):
    phone166.mode = "busy"
    phone166.drain()
    off = log_offset()
    phone167.call("166")
    status = phone167.wait_final()
    time.sleep(0.5)
    log = log_since(off)
    check(status == 486, f"{label}: chiamata a 166 col browser non registrato finisce 486", str(status))
    check("SPIKE YGG_WEB=[]" in log, f"{label}: YGG_WEB vuoto senza registrazione")
    check("SPIKE DIALSTATUS=BUSY" in log, f"{label}: DIALSTATUS=BUSY (solo il telefono)")
    warns = [l for l in log.splitlines() if ("WARNING" in l or "ERROR" in l)]
    check(not any(WEB in l for l in warns), f"{label}: nessun avviso sul dispositivo nel log",
          " | ".join(warns[:3]))
    for line in warns:
        note(f"{label}: log {line.strip()}")
    for line in log.splitlines():
        if "Executing [166@" in line or "SPIKE" in line:
            note(f"{label}: {line.strip()}")


def main():
    note(f"suffisso {SFX!r}, endpoint {WEB}")
    random.seed()
    # Dubbio 4: modulo caricato.
    mod = ast("module show like transport_websocket")
    note("module show: " + " ".join(mod.split()))
    check("res_pjsip_transport_websocket.so" in mod and "Running" in mod,
          "Dubbio 4: res_pjsip_transport_websocket Running")
    ep = ast(f"pjsip show endpoint {WEB}")
    check(f"Endpoint:  {WEB}" in ep or f" {WEB} " in ep, "Dubbio 1: endpoint col suffisso caricato")
    for key in ("webrtc", "media_encryption", "dtls_setup", "ice_support", "use_avpf", "rtcp_mux",
                "dtls_auto_generate_cert", "dtls_verify"):
        m = re.search(rf"^\s*{key}\s*:\s*(\S+)", ep, re.M)
        note(f"endpoint {key} = {m.group(1) if m else '?'}")
    auth = ast(f"pjsip show auth {WEB}")
    for line in auth.splitlines():
        if re.search(r"algorithm|auth_type|realm", line):
            note("auth: " + line.strip())
    transports = ast("pjsip show transports")
    check("transport-ws" in transports, "transport-ws caricato", " ".join(transports.split())[-160:])

    phone166 = Phone("acme-166", 5071)
    phone167 = Phone("acme-167", 5072)
    time.sleep(0.3)

    # Hint e Dial col browser non registrato.
    state, raw = hint_state(166)
    note("hint 166 non registrato: " + " ".join(raw.split()))
    check(state in ("Idle", "NotInUse"), "hint unito con browser UNAVAILABLE vale NOT_INUSE", state)
    state168, raw168 = hint_state(168)
    note("hint 168 (solo browser): " + " ".join(raw168.split()))
    check(state168 == "Unavailable", "hint del solo browser non registrato: Unavailable", state168)
    dial_166_unregistered(phone166, phone167, "prima")

    # Registrazione via /ws (Dubbi 1 e 3).
    br = Browser()
    note("handshake: " + br.ws.handshake.split("\r\n")[0] + " / " +
         " ".join(l for l in br.ws.handshake.split("\r\n") if l.lower().startswith("sec-websocket-protocol")))
    final, challenges = br.register()
    note(f"sfide WWW-Authenticate: {len(challenges)}")
    for c in challenges:
        note("  sfida: " + re.sub(r'nonce="[^"]+"', 'nonce="…"', c))
    check(len(challenges) >= 1, "Dubbio 3: REGISTER senza credenziali sfidato con 401")
    algos = [(re.search(r"algorithm=\"?([\w-]+)", c, re.I) or [None, "assente"])[1] for c in challenges]
    check(all(a.upper() == "MD5" or a == "assente" for a in algos),
          "Dubbio 3: solo sfide MD5", ", ".join(algos))
    check(final is not None and final.status == 200, "Dubbio 1: REGISTER via /ws con digest -> 200",
          final.start if final else "nessuna risposta")
    time.sleep(0.5)
    contacts = web_contacts()
    for line in contacts:
        note("contatto: " + " ".join(line.split()))
    check(len(contacts) >= 1, "Dubbio 1: pjsip show contacts elenca il dispositivo")
    code, endpoints = ari("/endpoints/PJSIP")
    res = [e for e in (endpoints or []) if e.get("resource") == WEB]
    check(len(res) == 1 and res[0].get("state") == "online",
          "Dubbio 1: GET /ari/endpoints/PJSIP con resource " + WEB + " online", json.dumps(res))
    check(ari_web_state() == (200, "online"), "GET /ari/endpoints/PJSIP/<dispositivo> online",
          str(ari_web_state()))
    state, raw = hint_state(166)
    check(state in ("Idle", "NotInUse"), "hint unito col browser registrato: Idle", state)

    # Chiamata in entrata: squillano entrambi, risponde il browser.
    phone166.mode = "ring"
    phone166.drain()
    off = log_offset()
    phone167.call("166")
    inv = br.ws.expect(lambda m: m.is_request and m.method == "INVITE", 10)
    check(inv is not None, "Dubbio 1: INVITE al browser via WebSocket")
    if inv is not None:
        sdp = inv.body
        note("SDP verso il browser:\n    " + "\n    ".join(
            re.sub(r"(fingerprint:sha-256) \S+", r"\1 …", l) for l in sdp.split("\r\n") if l))
        check("UDP/TLS/RTP/SAVPF" in sdp, "SDP: profilo UDP/TLS/RTP/SAVPF")
        # Asterisk scrive l'algoritmo in maiuscolo (`SHA-256`): confronto senza
        # distinzione di maiuscole, come vuole RFC 8122.
        check("a=fingerprint:sha-256" in sdp.lower(), "SDP: a=fingerprint:sha-256 (SHA-256 maiuscolo)")
        check("a=setup:actpass" in sdp, "SDP: a=setup:actpass")
        check("a=ice-ufrag" in sdp, "SDP: a=ice-ufrag")
        check("a=rtcp-mux" in sdp, "SDP: a=rtcp-mux")
        codecs = re.findall(r"a=rtpmap:\d+ ([\w-]+)/", sdp)
        check(set(codecs) - {"telephone-event"} <= {"PCMA", "PCMU"}, "SDP: solo PCMA/PCMU",
              ",".join(codecs))
        check("m=video" not in sdp, "SDP: nessun video")
        time.sleep(0.5)
        _, chans = ari("/channels")
        names = [c["name"] for c in chans or []]
        note("canali: " + ", ".join(names))
        check(any(re.fullmatch(rf"PJSIP/{re.escape(WEB)}-[0-9a-f]{{8}}", n) for n in names),
              "Dubbio 1: canale PJSIP/" + WEB + "-xxxxxxxx")
        state, _ = hint_state(166)
        note("hint 166 mentre squilla: " + state)
        got = phone166.drain()
        check("INVITE" in got, "squilla anche il telefono", ",".join(got))
        br.ws.send(response(inv, 180, "Ringing", "w" + br.tag))
        time.sleep(0.3)
        contact = [("Contact", br.contact)]
        br.ws.send(response(inv, 200, "OK", "w" + br.tag, contact, webrtc_sdp("active")))
        ack = br.ws.expect(lambda m: m.is_request and m.method == "ACK", 5)
        check(ack is not None, "ACK di Asterisk al 200 del browser")
        status = phone167.wait_final()
        check(status == 200, "il chiamante riceve 200", str(status))
        time.sleep(1)
        got = phone166.drain()
        check("CANCEL" in got, "CANCEL al telefono dopo la risposta del browser", ",".join(got))
        state, _ = hint_state(166)
        note("hint 166 in conversazione: " + state)
        check(state == "InUse", "hint unito: InUse con il browser in chiamata", state)
        phone167.bye()
        bye = br.ws.expect(lambda m: m.is_request and m.method == "BYE", 5)
        check(bye is not None, "BYE al browser quando il chiamante riaggancia")
        if bye is not None:
            br.ws.send(response(bye, 200, "OK"))
    log = log_since(off)
    check(f"SPIKE YGG_WEB=[&PJSIP/{WEB}]" in log, "Dubbio 1: PJSIP_AOR(...,contact) non vuoto con la registrazione")
    for line in log.splitlines():
        if "SPIKE" in line or "WARNING" in line or "ERROR" in line:
            note("log: " + line.strip())
    time.sleep(1)

    # Dial diretto del dispositivo (Dubbio 1) con rifiuto 486.
    off = log_offset()
    phone167.call("168")
    inv = br.ws.expect(lambda m: m.is_request and m.method == "INVITE", 10)
    if inv is not None:
        br.ws.send(response(inv, 486, "Busy Here", "w" + br.tag))
        br.ws.expect(lambda m: m.is_request and m.method == "ACK", 5)
    status = phone167.wait_final()
    time.sleep(0.5)
    check(inv is not None and "SPIKE DIALSTATUS168=BUSY" in log_since(off),
          "Dubbio 1: Dial(PJSIP/" + WEB + ") diretto, 486 dal browser", str(status))

    # Chiamata in uscita dal browser con l'SDP finto.
    phone167.mode = "answer"
    off = log_offset()
    seen, final = br.invite("167")
    note(f"INVITE dal browser: risposte {seen}")
    check(401 in seen, "INVITE dal browser sfidato con 401")
    check(final is not None and final.status == 200, "INVITE dal browser con SDP finto -> 200",
          final.start if final else "nessuna risposta")
    log = log_since(off)
    check("SPIKE CALLER=166 CHANNEL=PJSIP/" + WEB + "-" in log, "set_var YGG_CALLER=166 sul canale del browser")
    if final is not None and final.status == 200:
        sdp = final.body
        note("SDP di risposta: " + " | ".join(
            l for l in sdp.split("\r\n") if l.startswith(("m=", "a=setup", "a=rtpmap"))))
        time.sleep(1)
        r = br.bye()
        check(r is not None and r.status == 200, "BYE dal browser -> 200")
    phone167.mode = "ring"
    for line in log.splitlines():
        if "WARNING" in line or "ERROR" in line:
            note("log uscita: " + line.strip())
    time.sleep(1)

    # Dubbio 2: chiusura del socket senza REGISTER Expires: 0.
    br.ws.close()
    t0 = time.time()
    gone = None
    while time.time() - t0 < 5:
        if not web_contacts() and ari_web_state()[1] == "offline":
            gone = time.time() - t0
            break
        time.sleep(0.2)
    check(gone is not None, "Dubbio 2: contatto tolto entro 5 s dalla chiusura del WebSocket",
          f"{gone:.1f} s" if gone is not None else f"contatti {web_contacts()} ari {ari_web_state()}")
    # Chiusura brusca (TCP senza frame di chiusura) di una seconda registrazione.
    br2 = Browser()
    final, _ = br2.register()
    check(final is not None and final.status == 200, "seconda registrazione -> 200")
    br2.ws.sock.shutdown(socket.SHUT_RDWR)
    br2.ws.sock.close()
    t0 = time.time()
    gone = None
    while time.time() - t0 < 5:
        if not web_contacts() and ari_web_state()[1] == "offline":
            gone = time.time() - t0
            break
        time.sleep(0.2)
    check(gone is not None, "Dubbio 2: contatto tolto entro 5 s da una chiusura TCP brusca",
          f"{gone:.1f} s" if gone is not None else f"contatti {web_contacts()}")

    state, _ = hint_state(166)
    check(state in ("Idle", "NotInUse"), "hint unito di nuovo Idle dopo la chiusura", state)
    dial_166_unregistered(phone166, phone167, "dopo")

    print(f"\nRIEPILOGO: {len(FAILS)} FAIL" + (": " + "; ".join(FAILS) if FAILS else ""))
    sys.exit(1 if FAILS else 0)


if __name__ == "__main__":
    main()
