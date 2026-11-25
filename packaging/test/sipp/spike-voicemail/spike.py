#!/usr/bin/env python3
"""Prova di voicemail e conferenze (Fase 2, pezzo 5, Task 1).

Telefoni: UA SIP minimo su UDP (A=100:5071, B=200:5072, C=300:5073), come
nella prova dei servizi del pezzo 4, in più con RTP in uscita (tono o silenzio
in PCMA ogni 20 ms) e DTMF RFC 4733 sullo stesso flusso. A si registra e
riceve la MWI non sollecitata (NOTIFY fuori dialogo).
Driver ARI: REST con urllib, eventi con python3-websocket. App Stasis «spike».

Prove:
  mwi     messaggio lasciato da B, file cancellati a mano, NOTIFY «no» per poll
  txt     formato del .txt del messaggio lasciato da mwi (letto prima della
          cancellazione)
  pin     cambio del PIN da VoiceMailMain (*97) con DTMF: voicemail.conf
          riscritto (percorso dell'osservatore) ed externpassnotify, tenuto
          solo come prova che il PIN finisce in chiaro nella riga di comando
  stasis  PIN via ChannelDtmfReceived, bridge di attesa con musica, spostamento
          nel bridge mixing
"""
import base64
import json
import math
import os
import queue
import random
import re
import socket
import struct
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import warnings

with warnings.catch_warnings():
    warnings.simplefilter("ignore", DeprecationWarning)
    import audioop  # Python 3.11 di Debian 12: ancora presente

import websocket

ARI = "http://127.0.0.1:8088/ari"
AUTH = "Basic " + base64.b64encode(b"spike:spike").decode()
PBX = ("127.0.0.1", 5060)
CTX = "tenant-acme-1"
SPOOL = os.environ.get("AST_SPOOL", "/var/ast/spool")
INBOX = f"{SPOOL}/voicemail/{CTX}/100/INBOX"
VM_CONF = os.environ.get("AST_ETC", "/etc/ast") + "/voicemail.conf"
AST_LOG = os.environ.get("AST_LOG", "/var/ast/log/full")
T0 = time.time()


def log(*parts):
    print(f"[{time.time() - T0:7.2f}] " + " ".join(str(p) for p in parts), flush=True)


def cli(command):
    """Comando della CLI di Asterisk (asterisk -rx)."""
    res = subprocess.run([os.environ.get("AST_BIN", "asterisk"), "-C",
                          os.environ.get("AST_CONF", "/etc/ast/asterisk.conf"), "-rx", command],
                         capture_output=True, text=True, timeout=10)
    return res.stdout


def log_size():
    try:
        return os.path.getsize(AST_LOG)
    except OSError:
        return 0


def log_since(offset):
    with open(AST_LOG, errors="replace") as fh:
        fh.seek(offset)
        return fh.read()


# --------------------------------------------------------------------- ARI REST
def ari(method, path, **params):
    query = urllib.parse.urlencode(params)
    url = f"{ARI}{path}" + (f"?{query}" if query else "")
    req = urllib.request.Request(url, method=method, headers={"Authorization": AUTH})
    if method == "POST":
        req.data = b""
    try:
        with urllib.request.urlopen(req, timeout=5) as resp:
            body = resp.read()
            status = resp.status
    except urllib.error.HTTPError as err:
        body = err.read()
        status = err.code
    data = json.loads(body) if body and body[:1] in (b"{", b"[") else body.decode()
    return status, data


def ari_log(method, path, **params):
    status, data = ari(method, path, **params)
    log(f"ARI {method} {path} {params} -> {status}" + (f" {data}" if status >= 400 else ""))
    return status, data


def channels():
    return {c["id"]: c for c in ari("GET", "/channels")[1]}


def bridges():
    return {b["id"]: b for b in ari("GET", "/bridges")[1]}


class Events:
    """WebSocket degli eventi dell'app; registra tutto e lancia l'handler."""

    def __init__(self, handler):
        self.handler = handler
        self.events = []
        self.cond = threading.Condition()
        self.dump = open("/out/events.jsonl", "a")

    def connect(self):
        url = "ws://127.0.0.1:8088/ari/events?app=spike&api_key=spike:spike"
        ws = websocket.create_connection(url, timeout=None)
        threading.Thread(target=self._loop, args=(ws,), daemon=True).start()
        log("WS aperto")

    def _loop(self, ws):
        while True:
            try:
                raw = ws.recv()
            except Exception:  # noqa: BLE001
                return
            if not raw:
                return
            ev = json.loads(raw)
            ev["_t"] = round(time.time() - T0, 2)
            self.dump.write(json.dumps(ev) + "\n")
            self.dump.flush()
            log("EVENTO", summarize(ev))
            with self.cond:
                self.events.append(ev)
                self.cond.notify_all()
            try:
                self.handler(ev)
            except Exception as err:  # noqa: BLE001
                log("errore nell'handler:", repr(err))

    def mark(self):
        with self.cond:
            return len(self.events)

    def since(self, mark):
        with self.cond:
            return list(self.events[mark:])

    def wait(self, pred, timeout=10, mark=0):
        deadline = time.time() + timeout
        with self.cond:
            while True:
                for ev in self.events[mark:]:
                    if pred(ev):
                        return ev
                left = deadline - time.time()
                if left <= 0:
                    return None
                self.cond.wait(left)


def summarize(ev):
    out = [ev["type"]]
    if "channel" in ev:
        out.append(f"channel={ev['channel']['name']}({ev['channel']['id']})")
    if ev["type"] == "StasisStart":
        out.append(f"args={ev.get('args')}")
    if "bridge" in ev:
        out.append(f"bridge={ev['bridge']['id']}({ev['bridge'].get('bridge_type')})")
    if ev["type"] == "ChannelDtmfReceived":
        out.append(f"digit={ev.get('digit')} duration_ms={ev.get('duration_ms')}")
    if "playback" in ev:
        out.append(f"playback={ev['playback'].get('media_uri')} state={ev['playback'].get('state')}")
    return " ".join(out)


# --------------------------------------------------------------- telefoni SIP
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
    return lines[0], [(compact.get(n, n), v) for n, v in headers], body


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


def sdp_media(body):
    """Indirizzo RTP e payload type di telephone-event dall'SDP di Asterisk."""
    ip = re.search(r"^c=IN IP4 (\S+)", body, re.M).group(1)
    port = int(re.search(r"^m=audio (\d+)", body, re.M).group(1))
    m = re.search(r"^a=rtpmap:(\d+) telephone-event/8000", body, re.M)
    return (ip, port), int(m.group(1)) if m else None


def _tone_frames():
    """Un secondo di tono a 440 Hz in PCMA, a blocchi di 20 ms."""
    pcm = b"".join(struct.pack("<h", int(8000 * math.sin(2 * math.pi * 440 * n / 8000)))
                   for n in range(8000))
    alaw = audioop.lin2alaw(pcm, 2)
    return [alaw[i:i + 160] for i in range(0, 8000, 160)]


TONE = _tone_frames()
SILENCE = b"\xd5" * 160
DTMF_EVENTS = {d: i for i, d in enumerate("0123456789*#")}


class Rtp:
    """Flusso RTP in uscita: un pacchetto PCMA ogni 20 ms e DTMF RFC 4733
    con lo stesso SSRC e la stessa numerazione (così lo strict RTP di
    Asterisk impara la sorgente prima delle cifre)."""

    def __init__(self, sock, remote, te_pt, tone):
        self.sock, self.remote, self.te_pt = sock, remote, te_pt
        self.tone = tone
        self.ssrc = random.getrandbits(32)
        self.seq = random.getrandbits(16)
        self.ts = random.getrandbits(32)
        self.digits = queue.Queue()
        self.stopped = False
        threading.Thread(target=self._loop, daemon=True).start()

    def _send(self, pt, payload, marker=False, ts=None):
        head = struct.pack("!BBHII", 0x80, (0x80 if marker else 0) | pt, self.seq & 0xFFFF,
                           (self.ts if ts is None else ts) & 0xFFFFFFFF, self.ssrc)
        self.sock.sendto(head + payload, self.remote)
        self.seq += 1

    def _loop(self):
        n = 0
        nxt = time.time()
        while not self.stopped:
            try:
                digit = self.digits.get_nowait()
            except queue.Empty:
                digit = None
            if digit is not None:
                ev, start = DTMF_EVENTS[digit], self.ts
                for i in range(1, 9):  # 160 ms di evento
                    self._send(self.te_pt, struct.pack("!BBH", ev, 10, 160 * i), marker=(i == 1), ts=start)
                    self.ts += 160
                    nxt += 0.02
                    time.sleep(max(nxt - time.time(), 0))
                for _ in range(3):  # fine evento, ripetuta tre volte
                    self._send(self.te_pt, struct.pack("!BBH", ev, 0x80 | 10, 160 * 8), ts=start)
                continue
            self._send(8, TONE[n % len(TONE)] if self.tone else SILENCE)
            n += 1
            self.ts += 160
            nxt += 0.02
            time.sleep(max(nxt - time.time(), 0))

    def dtmf(self, digits, gap=0.3):
        for d in digits:
            self.digits.put(d)
            time.sleep(0.16 + gap)

    def stop(self):
        self.stopped = True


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
        self.rtp = None


class Phone:
    def __init__(self, user, port):
        self.user = user
        self.port = port
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", port))
        self.dialogs = {}
        self.responses = {}
        self.mwi = []  # (istante, corpo) di ogni NOTIFY message-summary
        self.lock = threading.Lock()
        threading.Thread(target=self._loop, daemon=True).start()
        self.rtp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.rtp.bind(("127.0.0.1", port + 1000))
        self.rtp_packets = 0
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    def _rtp_loop(self):
        while True:
            self.rtp.recvfrom(2048)
            self.rtp_packets += 1

    def rtp_in(self, seconds):
        before = self.rtp_packets
        time.sleep(seconds)
        return self.rtp_packets - before

    def send(self, text, addr=PBX):
        self.sock.sendto(text.encode(), addr)

    def _loop(self):
        while True:
            data, addr = self.sock.recvfrom(65535)
            try:
                self._handle(data, addr)
            except Exception as err:  # noqa: BLE001
                log(f"telefono {self.user}: errore {err!r}")

    def _handle(self, data, addr):
        start, headers, body = parse(data)
        call_id = hget(headers, "call-id")
        if start.startswith("SIP/2.0"):
            key = (call_id, hget(headers, "cseq"))
            with self.lock:
                q = self.responses.setdefault(key, queue.Queue())
            q.put((int(start.split()[1]), headers, body))
            return
        method = start.split()[0]
        dlg = self.dialogs.get(call_id)
        if method == "NOTIFY" and hget(headers, "event") == "message-summary":
            self.mwi.append((time.time(), body))
            flat = " | ".join(line for line in body.strip().splitlines())
            log(f"telefono {self.user}: NOTIFY message-summary "
                f"({'nel dialogo' if dlg else 'fuori dialogo'}): {flat}")
            self.reply(headers, 200, "OK", addr=addr)
            return
        if method == "ACK":
            return
        if dlg is None:
            self.reply(headers, 481, "Call/Transaction Does Not Exist", addr=addr)
            return
        if method == "BYE":
            dlg.ended = True
            if dlg.rtp:
                dlg.rtp.stop()
            log(f"telefono {self.user}: BYE ricevuto")
            self.reply(headers, 200, "OK", addr=addr)
        elif method == "INVITE":
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
        else:
            self.reply(headers, 200, "OK", addr=addr)

    def sdp(self):
        return ("v=0\r\no=ua 1 1 IN IP4 127.0.0.1\r\ns=-\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\n"
                f"m=audio {self.port + 1000} RTP/AVP 8 101\r\na=rtpmap:8 PCMA/8000\r\n"
                "a=rtpmap:101 telephone-event/8000\r\na=fmtp:101 0-16\r\na=ptime:20\r\n"
                "a=sendrecv\r\n")

    def reply(self, headers, code, reason, sdp=False, dlg=None, addr=PBX):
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
            lines.append(f"Contact: <sip:{self.user}@127.0.0.1:{self.port}>")
        body = self.sdp() if sdp else ""
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body)}")
        self.send("\r\n".join(lines) + "\r\n\r\n" + body, addr)

    def _request(self, dlg, method, uri, extra=(), sdp=False, branch=None, cseq=None):
        branch = branch or "z9hG4bK" + rand()
        cseq = cseq if cseq is not None else dlg.cseq
        to = f"<{dlg.remote_uri}>" + (f";tag={dlg.remote_tag}" if dlg.remote_tag else "")
        body = self.sdp() if sdp else ""
        lines = [f"{method} {uri} SIP/2.0",
                 f"Via: SIP/2.0/UDP 127.0.0.1:{self.port};branch={branch};rport",
                 "Max-Forwards: 70",
                 f"From: <{dlg.local_uri}>;tag={dlg.local_tag}",
                 f"To: {to}",
                 f"Call-ID: {dlg.call_id}",
                 f"CSeq: {cseq} {method}",
                 f"Contact: <sip:{self.user}@127.0.0.1:{self.port}>"]
        lines += list(extra)
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body)}")
        key = (dlg.call_id, f"{cseq} {method}")
        with self.lock:
            q = self.responses.setdefault(key, queue.Queue())
        self.send("\r\n".join(lines) + "\r\n\r\n" + body)
        return q, branch

    @staticmethod
    def _final(q, timeout=10):
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                return None, None, None
            try:
                code, headers, body = q.get(timeout=left)
            except queue.Empty:
                return None, None, None
            if code >= 200:
                return code, headers, body

    def register(self, expires=300):
        dlg = Dialog(rand(16) + "@spike", rand(), f"sip:{self.user}@127.0.0.1",
                     f"sip:{self.user}@127.0.0.1")
        q, _ = self._request(dlg, "REGISTER", "sip:127.0.0.1:5060", extra=[f"Expires: {expires}"])
        code, headers, _ = self._final(q)
        log(f"telefono {self.user}: REGISTER -> {code} (Contact: {hget(headers or [], 'contact')})")
        return code

    def call(self, exten, tone=False, timeout=15):
        """INVITE verso Asterisk; ritorna il dialogo confermato con l'RTP avviato."""
        dlg = Dialog(rand(16) + "@spike", rand(), f"sip:{self.user}@127.0.0.1",
                     f"sip:{exten}@127.0.0.1")
        self.dialogs[dlg.call_id] = dlg
        uri = f"sip:{exten}@127.0.0.1:5060"
        q, branch = self._request(dlg, "INVITE", uri, sdp=True)
        code, headers, body = self._final(q, timeout)
        if code is None:
            raise RuntimeError(f"{self.user} -> {exten}: nessuna risposta finale")
        dlg.remote_tag = tag_of(hget(headers, "to"))
        if code >= 300:
            self._request(dlg, "ACK", uri, branch=branch, cseq=1)
            raise RuntimeError(f"{self.user} -> {exten}: {code}")
        dlg.remote_target = uri_of(hget(headers, "contact"))
        self._request(dlg, "ACK", dlg.remote_target, cseq=1)
        remote, te_pt = sdp_media(body)
        dlg.rtp = Rtp(self.rtp, remote, te_pt, tone)
        log(f"telefono {self.user}: chiamata a {exten} confermata (RTP verso {remote}, "
            f"telephone-event pt {te_pt})")
        return dlg

    def bye(self, dlg):
        if dlg.rtp:
            dlg.rtp.stop()
        if dlg.ended:
            return None
        dlg.cseq += 1
        q, _ = self._request(dlg, "BYE", dlg.remote_target)
        code, _, _ = self._final(q, 5)
        dlg.ended = True
        log(f"telefono {self.user}: BYE -> {code}")
        return code


A = Phone("100", 5071)
B = Phone("200", 5072)
C = Phone("300", 5073)


# --------------------------------------------------------------- verifiche
RESULTS = []
CURRENT = {"name": "?"}
SHARED = {}


def check(desc, cond, detail=""):
    ok = bool(cond)
    RESULTS.append((CURRENT["name"], desc, ok))
    log(f"{'PASS' if ok else 'FAIL'} {CURRENT['name']}: {desc}" + (f" ({detail})" if detail else ""))
    return ok


def waiting(body):
    m = re.search(r"Messages-Waiting:\s*(\w+)", body or "")
    return m.group(1).lower() if m else None


def wait_mwi(phone, value, since, timeout):
    deadline = time.time() + timeout
    while time.time() < deadline:
        for t, body in list(phone.mwi):
            if t >= since and waiting(body) == value:
                return t, body
        time.sleep(0.05)
    return None, None


def inbox_files():
    try:
        return sorted(os.listdir(INBOX))
    except FileNotFoundError:
        return []


# --------------------------------------------------------------- prove
def test_mwi():
    log("=== mwi: A registrato con MWI; B lascia un messaggio; file cancellati a mano")
    t_reg = time.time()
    check("REGISTER di A accettato", A.register() == 200)
    t, body = wait_mwi(A, "no", t_reg, 5)
    check("NOTIFY iniziale con Messages-Waiting: no dopo il REGISTER", t, repr(body))
    log("voicemail show users:\n" + cli(f"voicemail show users for {CTX}"))

    dlg = B.call("100", tone=True)
    time.sleep(5)
    B.bye(dlg)
    t_bye = time.time()
    t, body = wait_mwi(A, "yes", t_bye - 5, 10)
    check("NOTIFY con Messages-Waiting: yes dopo il messaggio", t,
          f"{(t or 0) - t_bye:.1f} s dal BYE, corpo {body!r}")
    time.sleep(1)
    files = inbox_files()
    check("msg0000.txt e msg0000.wav nell'INBOX", {"msg0000.txt", "msg0000.wav"} <= set(files), str(files))
    with open(f"{INBOX}/msg0000.txt") as fh:
        SHARED["txt"] = fh.read()
    SHARED["txt_stat"] = os.stat(f"{INBOX}/msg0000.txt")
    log("voicemail show users:\n" + cli(f"voicemail show users for {CTX}"))

    for name in files:
        os.remove(f"{INBOX}/{name}")
    t_del = time.time()
    log(f"cancellati a mano: {files}; INBOX ora {inbox_files()}")
    t, body = wait_mwi(A, "no", t_del, 25)
    elapsed = (t or 0) - t_del
    check("NOTIFY con Messages-Waiting: no entro 20 s dalla cancellazione",
          t is not None and elapsed <= 20, f"{elapsed:.1f} s, corpo {body!r}")
    log("voicemail show users:\n" + cli(f"voicemail show users for {CTX}"))


def test_txt():
    log("=== txt: formato del .txt del messaggio (Asterisk 22.11)")
    text = SHARED.get("txt")
    if text is None:
        check("il .txt è stato letto dalla prova mwi", False)
        return
    st = SHARED["txt_stat"]
    log(f"msg0000.txt (modo {oct(st.st_mode & 0o777)}, {st.st_size} byte):\n{text}")
    keys = dict(line.split("=", 1) for line in text.splitlines() if "=" in line and not line.startswith(";"))
    for key in ("origtime", "callerid", "duration", "msg_id"):
        check(f"chiave {key} presente", key in keys, f"{key}={keys.get(key)!r}")
    check("origtime è un intero (epoch)", keys.get("origtime", "").isdigit())
    check("duration è un intero di secondi fra 3 e 6", keys.get("duration", "").isdigit()
          and 3 <= int(keys["duration"]) <= 6, keys.get("duration"))


def test_pin():
    log("=== pin: A chiama *97, PIN 1234, opzioni 0, cambio PIN 5 -> 5678")
    try:
        os.remove("/out/passnotify.log")
    except FileNotFoundError:
        pass
    before = open(VM_CONF).read()
    st_before = os.stat(VM_CONF)
    offset = log_size()
    dlg = A.call("*97")
    time.sleep(2)
    dlg.rtp.dtmf("1234#")
    time.sleep(3)
    dlg.rtp.dtmf("0")
    time.sleep(3)
    dlg.rtp.dtmf("5")
    time.sleep(3)
    dlg.rtp.dtmf("5678#")
    time.sleep(3)
    dlg.rtp.dtmf("5678#")
    time.sleep(4)
    A.bye(dlg)
    time.sleep(1)
    change_log = log_since(offset)
    played = re.findall(r"Playing '([^']+)'", change_log)
    log(f"prompt riprodotti: {played}")
    check("PIN 1234 accettato (nessun vm-incorrect)", not any("vm-incorrect" in p for p in played))
    check("vm-newpassword e vm-reenterpassword riprodotti",
          any("vm-newpassword" in p for p in played) and any("vm-reenterpassword" in p for p in played))
    check("vm-passchanged riprodotto", any("vm-passchanged" in p for p in played))
    try:
        notify = open("/out/passnotify.log").read()
    except FileNotFoundError:
        notify = ""
    log(f"passnotify.log:\n{notify}")
    check("externpassnotify chiamato con context, casella e nuovo PIN",
          f"arg1=[{CTX}]" in notify and "arg2=[100]" in notify and "arg3=[5678]" in notify, notify)
    cmdline = re.search(r"cmdline=\[([^\]]*)\]", notify)
    check("il PIN nuovo è in chiaro nella riga di comando del processo (/proc/<pid>/cmdline)",
          cmdline and re.search(r"(?<![0-9A-Za-z])5678(?![0-9A-Za-z])", cmdline.group(1)),
          cmdline.group(1) if cmdline else "cmdline assente")
    for pin in ("1234", "5678"):
        hits = [line for line in change_log.splitlines()
                if re.search(rf"(?<![0-9A-Za-z]){pin}(?![0-9A-Za-z])", line)]
        check(f"PIN {pin} assente da asterisk-full.log (verbose 4) durante il cambio", not hits,
              f"{len(hits)} righe: {hits[:3]}")

    # Percorso dell'osservatore: il PIN nuovo si legge da voicemail.conf riscritto.
    after = open(VM_CONF).read()
    log(f"voicemail.conf dopo il cambio:\n{after}")
    section, pins = None, {}
    for line in after.splitlines():
        line = line.split(";", 1)[0].strip()
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1]
        elif section == CTX and "=>" in line:
            box, _, rest = line.partition("=>")
            pins[box.strip()] = rest.split(",", 1)[0].strip()
    check("osservatore: in voicemail.conf riscritto la casella 100 ha il PIN 5678", pins.get("100") == "5678",
          f"PIN letti {sorted(pins)} (valori non mostrati)")
    check("osservatore: il PIN vecchio 1234 non c'è più in voicemail.conf",
          not re.search(r"(?<![0-9])1234(?![0-9])", after) and after != before)
    st = os.stat(VM_CONF)
    check("voicemail.conf riscritto sul posto: stesso inode, modo 0640",
          st.st_ino == st_before.st_ino and st.st_mode & 0o777 == 0o640,
          f"inode {st_before.st_ino} -> {st.st_ino}, modo {oct(st.st_mode & 0o777)}")
    check("app_voicemail aggiunge l'intestazione «;!» in testa", after.startswith(";!"))
    secret = f"{SPOOL}/voicemail/{CTX}/100/secret.conf"
    log(f"secret.conf nello spool: {'presente' if os.path.exists(secret) else 'assente'}")

    # Il PIN nuovo funziona, quello vecchio no.
    offset = log_size()
    dlg = A.call("*97")
    time.sleep(2)
    dlg.rtp.dtmf("5678#")
    time.sleep(3)
    A.bye(dlg)
    time.sleep(1)
    played = re.findall(r"Playing '([^']+)'", log_since(offset))
    log(f"prompt col PIN nuovo: {played}")
    check("accesso col PIN nuovo 5678 (nessun vm-incorrect)",
          not any("vm-incorrect" in p for p in played) and len(played) > 1)

    # La configurazione del design: niente externpassnotify. Si toglie la riga,
    # si ricarica il modulo via ARI (come farà yggdrasil) e si cambia di nuovo il PIN.
    text = open(VM_CONF).read()
    with open(VM_CONF, "w") as fh:
        fh.write("".join(line for line in text.splitlines(keepends=True)
                         if not line.startswith("externpassnotify")))
    st, _ = ari_log("PUT", "/asterisk/modules/app_voicemail.so")
    check("reload di app_voicemail via ARI senza externpassnotify", st == 204, f"{st}")
    os.remove("/out/passnotify.log")
    st_before = os.stat(VM_CONF)
    dlg = A.call("*97")
    time.sleep(2)
    for digits in ("5678#", "0", "5", "2468#", "2468#"):
        dlg.rtp.dtmf(digits)
        time.sleep(3)
    time.sleep(1)
    A.bye(dlg)
    time.sleep(1)
    after = open(VM_CONF).read()
    box = re.search(rf"^\s*100\s*=>\s*([0-9]+),", after, re.M)
    check("senza externpassnotify voicemail.conf è riscritto lo stesso con il PIN nuovo 2468",
          box and box.group(1) == "2468" and "5678" not in after, "valore non mostrato")
    check("senza externpassnotify nessun comando esterno chiamato",
          not os.path.exists("/out/passnotify.log"))
    st = os.stat(VM_CONF)
    check("riscrittura sul posto anche senza externpassnotify (stesso inode, modo 0640)",
          st.st_ino == st_before.st_ino and st.st_mode & 0o777 == 0o640,
          f"modo {oct(st.st_mode & 0o777)}")


# --------------------------------------------------------------- app Stasis
STATE = {"digits": {}, "mix": None}


def handler(ev):
    kind = ev["type"]
    if kind == "ChannelDtmfReceived":
        STATE["digits"].setdefault(ev["channel"]["id"], []).append(ev["digit"])
        return
    if kind != "StasisStart":
        return
    ch = ev["channel"]
    if ev.get("args") == ["conf"]:
        ari_log("POST", f"/channels/{ch['id']}/answer")
        ari_log("POST", f"/channels/{ch['id']}/play/pin-{ch['id']}", media="sound:conf-getpin")
    elif ev.get("args") == ["mix"]:
        ari_log("POST", f"/channels/{ch['id']}/answer")
        ari_log("POST", f"/bridges/{STATE['mix']}/addChannel", channel=ch["id"])


EV = Events(handler)


def collect_pin(cid, timeout=10):
    deadline = time.time() + timeout
    while time.time() < deadline:
        digits = STATE["digits"].get(cid, [])
        if "#" in digits:
            return "".join(digits[:digits.index("#")])
        time.sleep(0.05)
    return None


def members(bid):
    b = bridges().get(bid)
    return sorted(b["channels"]) if b else None


def test_stasis():
    log("=== stasis: PIN via DTMF, bridge di attesa con musica, spostamento nel bridge mixing")
    mix, wait = "ygg-conf-acme-1", "ygg-conf-acme-1-wait"
    STATE["mix"] = mix
    st, br = ari_log("POST", "/bridges", type="mixing", bridgeId=mix, name=mix)
    check("bridge mixing creato", st == 200 and br.get("technology") in ("simple_bridge", "softmix"),
          f"{st} {br.get('bridge_type') if isinstance(br, dict) else br}")

    mark = EV.mark()
    b_dlg = B.call("900")
    ev = EV.wait(lambda e: e["type"] == "StasisStart" and e.get("args") == ["conf"], mark=mark)
    b_id = ev["channel"]["id"]
    time.sleep(1.5)
    b_dlg.rtp.dtmf("1234#")
    pin = collect_pin(b_id)
    dtmf_evs = [e for e in EV.since(mark) if e["type"] == "ChannelDtmfReceived"]
    check("PIN 1234 raccolto da ChannelDtmfReceived fino a #", pin == "1234",
          f"cifre {[(e['digit'], e.get('duration_ms')) for e in dtmf_evs]}")
    pb = EV.wait(lambda e: e["type"] == "PlaybackFinished", mark=mark, timeout=3)
    first = dtmf_evs[0]["_t"] if dtmf_evs else None
    check("le cifre arrivano mentre conf-getpin è ancora in riproduzione",
          pb and first is not None and first < pb["_t"],
          f"prima cifra a {first}, PlaybackFinished a {pb['_t'] if pb else None}")
    after_finish = [e["digit"] for e in dtmf_evs if pb and e["_t"] > pb["_t"]]
    check("la riproduzione non si interrompe da sola con il DTMF (finisce dopo la prima cifra, "
          "altre cifre dopo la fine)", pb and after_finish, f"cifre dopo la fine: {after_finish}")

    st, br = ari_log("POST", "/bridges", type="holding", bridgeId=wait, name=wait)
    check("bridge holding creato", st == 200, f"{st} {br}")
    st, _ = ari_log("POST", f"/bridges/{wait}/addChannel", channel=b_id)
    check("canale di B nel bridge holding", st == 204 and members(wait) == [b_id], f"{st}")
    silent = B.rtp_in(1.5)
    st, _ = ari_log("POST", f"/bridges/{wait}/moh")
    check("POST /bridges/{id}/moh sul bridge holding accettato", st == 204, f"{st}")
    time.sleep(0.5)
    packets = B.rtp_in(2)
    check("B riceve musica nel bridge holding (> 50 pacchetti RTP in 2 s)", packets > 50,
          f"{packets} pacchetti con la musica, {silent} in 1,5 s prima della musica")
    log("stato dei bridge: " + json.dumps({k: (v["bridge_type"], v["technology"], v["channels"])
                                           for k, v in bridges().items()}))

    mark = EV.mark()
    c_dlg = C.call("901", tone=True)
    ev = EV.wait(lambda e: e["type"] == "ChannelEnteredBridge" and e["bridge"]["id"] == mix, mark=mark)
    c_id = ev["channel"]["id"] if ev else None
    check("C nel bridge mixing", c_id and members(mix) == [c_id])

    mark = EV.mark()
    st, data = ari_log("POST", f"/bridges/{mix}/addChannel", channel=b_id)
    check("addChannel diretto dal holding al mixing accettato (senza removeChannel)", st == 204,
          f"{st} {data}")
    if st != 204:
        ari_log("POST", f"/bridges/{wait}/removeChannel", channel=b_id)
        st, data = ari_log("POST", f"/bridges/{mix}/addChannel", channel=b_id)
        check("riserva: removeChannel poi addChannel", st == 204, f"{st} {data}")
    left = EV.wait(lambda e: e["type"] == "ChannelLeftBridge" and e["bridge"]["id"] == wait
                   and e["channel"]["id"] == b_id, mark=mark, timeout=3)
    entered = EV.wait(lambda e: e["type"] == "ChannelEnteredBridge" and e["bridge"]["id"] == mix
                      and e["channel"]["id"] == b_id, mark=mark, timeout=3)
    check("eventi ChannelLeftBridge (holding) e ChannelEnteredBridge (mixing)", left and entered,
          " ".join(summarize(e) for e in EV.since(mark) if "Bridge" in e["type"]))
    time.sleep(0.5)
    check("B e C nel bridge mixing, holding senza B",
          members(mix) == sorted([b_id, c_id]) and b_id not in (members(wait) or []),
          f"mixing={members(mix)} holding={members(wait)}")
    packets = B.rtp_in(2)
    check("B riceve l'audio di C nel mixing (> 50 pacchetti RTP in 2 s)", packets > 50, f"{packets}")
    to_c = C.rtp_in(2)
    check("C riceve l'audio di B nel mixing (> 50 pacchetti RTP in 2 s)", to_c > 50, f"{to_c}")

    mark = EV.mark()
    b_dlg.rtp.dtmf("1")
    ev = EV.wait(lambda e: e["type"] == "ChannelDtmfReceived" and e["channel"]["id"] == b_id,
                 mark=mark, timeout=3)
    tech = bridges()[mix]["technology"]
    check("bridge «mixing» semplice con due canali passato a native_rtp", tech == "native_rtp",
          f"tecnologia {tech}")
    check("nel bridge native_rtp il DTMF «1» di B NON arriva all'app", ev is None,
          summarize(ev) if ev else "nessun ChannelDtmfReceived in 3 s")

    # Bridge «mixing,dtmf_events»: niente bridge RTP nativo, DTMF letti da Asterisk.
    dtmf_mix = "ygg-conf-acme-1-dtmf"
    st, br = ari_log("POST", "/bridges", type="mixing,dtmf_events", bridgeId=dtmf_mix, name=dtmf_mix)
    check("bridge mixing,dtmf_events creato", st == 200, f"{st}")
    mark = EV.mark()
    for cid in (b_id, c_id):
        st, data = ari_log("POST", f"/bridges/{dtmf_mix}/addChannel", channel=cid)
        check("addChannel diretto da un mixing all'altro accettato", st == 204, f"{st} {data}")
    time.sleep(0.5)
    tech = bridges()[dtmf_mix]["technology"]
    check("B e C nel bridge mixing,dtmf_events, il primo vuoto",
          members(dtmf_mix) == sorted([b_id, c_id]) and members(mix) == [],
          f"tecnologia {tech}, nuovo={members(dtmf_mix)} vecchio={members(mix)}")
    check("bridge mixing,dtmf_events con due canali resta simple_bridge", tech == "simple_bridge",
          f"tecnologia {tech}")
    packets = B.rtp_in(2)
    check("B riceve l'audio di C nel mixing,dtmf_events (> 50 pacchetti RTP in 2 s)", packets > 50,
          f"{packets}")
    mark = EV.mark()
    b_dlg.rtp.dtmf("1*#")
    time.sleep(0.5)
    got = [e["digit"] for e in EV.since(mark)
           if e["type"] == "ChannelDtmfReceived" and e["channel"]["id"] == b_id]
    check("DTMF «1», «*», «#» nel bridge mixing,dtmf_events consegnati all'app",
          got == ["1", "*", "#"], f"cifre {got}, tecnologia {tech}")
    mix = dtmf_mix
    st, _ = ari_log("POST", f"/channels/{b_id}/mute", direction="in")
    check("POST /channels/{id}/mute?direction=in accettato", st == 204, f"{st}")
    time.sleep(0.5)
    to_c = C.rtp_in(2)
    check("con B silenziato C non riceve audio (< 5 pacchetti RTP in 2 s)", to_c < 5, f"{to_c}")
    st, _ = ari_log("DELETE", f"/channels/{b_id}/mute", direction="in")
    check("DELETE /channels/{id}/mute accettato", st == 204, f"{st}")
    time.sleep(0.5)
    to_c = C.rtp_in(2)
    check("dopo la riattivazione C riceve di nuovo l'audio di B (> 50 pacchetti RTP in 2 s)",
          to_c > 50, f"{to_c}")

    B.bye(b_dlg)
    C.bye(c_dlg)
    time.sleep(1)
    for bid in (wait, "ygg-conf-acme-1", mix):
        ari("DELETE", f"/bridges/{bid}")


TESTS = {"mwi": test_mwi, "txt": test_txt, "pin": test_pin, "stasis": test_stasis}


def main():
    wanted = sys.argv[1:] or list(TESTS)
    EV.connect()
    time.sleep(0.5)
    for name in wanted:
        CURRENT["name"] = name
        try:
            TESTS[name]()
        except Exception as err:  # noqa: BLE001
            check(f"prova completata senza eccezioni ({err!r})", False)
            for cid in channels():
                ari("DELETE", f"/channels/{cid}")
            time.sleep(1)
    failed = [r for r in RESULTS if not r[2]]
    log("=== riepilogo")
    for test, desc, ok in RESULTS:
        log(f"{'PASS' if ok else 'FAIL'} {test}: {desc}")
    log(f"fine: {len(RESULTS) - len(failed)} PASS, {len(failed)} FAIL")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
