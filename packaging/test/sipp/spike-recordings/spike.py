#!/usr/bin/env python3
"""Prova delle registrazioni (Fase 2, pezzo 6, Task 1).

Telefoni: UA SIP minimo su UDP (A=100:5071, B=200:5072, C=300:5073), come
nelle prove dei pezzi 4 e 5, in più:
- risponde alle chiamate di Asterisk (UAS), con un ritardo di risposta;
- ogni telefono manda un tono diverso (A 440 Hz, B 1000 Hz, C 1700 Hz), così
  dal WAV si capisce chi si sente;
- REFER per il trasferimento cieco e per quello assistito (Replaces).
Driver ARI: REST con urllib, eventi con python3-websocket (subscribeAll, per
ricevere anche i ChannelUserevent dei canali fuori da Stasis). App «spike».

Prove:
  rule        MixMonitor con b da regola, seconda regola, musica mentre squilla
  key         *1 con automixmon (Dial X/x, Queue X/x): file, nome, bip
  keyrule     tasto e regola sulla stessa chiamata
  announce    avviso con A() di Dial, prima del collegamento, in coda, bip
  transfer    trasferimento cieco e assistito con la regola attiva
  conference  POST /bridges/{id}/record, uscita dell'ultimo, riconnessione
  perms       proprietario e permessi dei file; yggdrasil legge e cancella
La scoperta dei file (hangup handler) si verifica dentro rule, key e keyrule.
"""
import base64
import glob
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
import wave

with warnings.catch_warnings():
    warnings.simplefilter("ignore", DeprecationWarning)
    import audioop  # Python 3.11 di Debian 12: ancora presente

import websocket

ARI = "http://127.0.0.1:8088/ari"
AUTH = "Basic " + base64.b64encode(b"spike:spike").decode()
PBX = ("127.0.0.1", 5060)
VAR = os.environ.get("AST_VAR", "/var/ast")
RECDIR = f"{VAR}/recordings/acme-1"
SPOOL_REC = f"{VAR}/spool/recording"
MONITOR = f"{VAR}/spool/monitor"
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


def played(text, sound):
    """Canali che hanno riprodotto <sound> nel tratto di log."""
    return sorted(set(re.findall(r"<(PJSIP/\d+)-[0-9a-f]+> Playing '" + re.escape(sound) + r"\.", text)))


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


QUIET = {"ChannelVarset", "ChannelDialplan", "ChannelStateChange", "ChannelConnectedLine",
         "ChannelCallerId", "ChannelHold", "ChannelUnhold", "ChannelTalkingStarted",
         "ChannelTalkingFinished", "ChannelDtmfReceived", "DeviceStateChanged",
         "PeerStatusChange", "ContactStatusChange", "EndpointStateChange", "Dial",
         "ChannelHangupRequest", "BridgeVideoSourceChanged"}


class Events:
    """WebSocket degli eventi (subscribeAll); registra tutto e lancia l'handler."""

    def __init__(self, handler):
        self.handler = handler
        self.events = []
        self.cond = threading.Condition()
        self.dump = open("/out/events.jsonl", "a")
        self.ws = None
        self.types = set()

    def connect(self):
        url = "ws://127.0.0.1:8088/ari/events?app=spike&subscribeAll=true&api_key=spike:spike"
        self.ws = websocket.create_connection(url, timeout=None)
        threading.Thread(target=self._loop, args=(self.ws,), daemon=True).start()
        log("WS aperto")

    def close(self):
        ws, self.ws = self.ws, None
        ws.close()
        log("WS chiuso")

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
            self.types.add(ev["type"])
            self.dump.write(json.dumps(ev) + "\n")
            self.dump.flush()
            if ev["type"] not in QUIET:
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


def linkedid(ch):
    return (ch.get("channelvars") or {}).get("CHANNEL(linkedid)")


def summarize(ev):
    out = [ev["type"]]
    if "channel" in ev and ev["channel"]:
        ch = ev["channel"]
        out.append(f"channel={ch['name']}({ch['id']}, linkedid={linkedid(ch)})")
    if ev["type"] == "ChannelUserevent":
        out.append(f"{ev.get('eventname')} {json.dumps(ev.get('userevent'), ensure_ascii=False)}")
    if ev["type"] == "StasisStart":
        out.append(f"args={ev.get('args')}")
    if "bridge" in ev:
        out.append(f"bridge={ev['bridge']['id']}({ev['bridge'].get('bridge_type')})")
    if "recording" in ev:
        out.append(f"recording={json.dumps(ev['recording'], ensure_ascii=False)}")
    if "playback" in ev:
        out.append(f"playback={ev['playback'].get('media_uri')} state={ev['playback'].get('state')}")
    if ev["type"] == "ChannelDestroyed":
        out.append(f"cause={ev.get('cause_txt')}")
    if ev["type"] in ("BridgeBlindTransfer", "BridgeAttendedTransfer"):
        out.append(f"result={ev.get('result')}")
    return " ".join(out)


def userevents(evs, kind=None):
    out = []
    for e in evs:
        if e["type"] == "ChannelUserevent" and e.get("eventname") == "YggStep":
            u = e.get("userevent") or {}
            if kind is None or u.get("kind") == kind:
                out.append(u)
    return out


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
    """Indirizzo RTP e payload type di telephone-event da un SDP di Asterisk."""
    ip = re.search(r"^c=IN IP4 (\S+)", body, re.M).group(1)
    port = int(re.search(r"^m=audio (\d+)", body, re.M).group(1))
    m = re.search(r"^a=rtpmap:(\d+) telephone-event/8000", body, re.M)
    return (ip, port), int(m.group(1)) if m else 101


def _tone_frames(freq):
    """Un secondo di tono a <freq> Hz in PCMA, a blocchi di 20 ms."""
    pcm = b"".join(struct.pack("<h", int(8000 * math.sin(2 * math.pi * freq * n / 8000)))
                   for n in range(8000))
    alaw = audioop.lin2alaw(pcm, 2)
    return [alaw[i:i + 160] for i in range(0, 8000, 160)]


SILENCE = b"\xd5" * 160
DTMF_EVENTS = {d: i for i, d in enumerate("0123456789*#")}
FREQ = {"100": 440, "200": 1000, "300": 1700}


class Rtp:
    """Flusso RTP in uscita: un pacchetto PCMA ogni 20 ms e DTMF RFC 4733
    con lo stesso SSRC e la stessa numerazione."""

    def __init__(self, sock, remote, te_pt, frames):
        self.sock, self.remote, self.te_pt = sock, remote, te_pt
        self.frames = frames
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
            self._send(8, self.frames[n % len(self.frames)] if self.frames else SILENCE)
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
        self.answered_at = None
        self.notifies = []


class Phone:
    def __init__(self, user, port):
        self.user = user
        self.port = port
        self.frames = _tone_frames(FREQ[user])
        self.answer_delay = 0.0
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", port))
        self.dialogs = {}
        self.incoming = queue.Queue()  # dialoghi in entrata confermati
        self.responses = {}
        self.lock = threading.Lock()
        threading.Thread(target=self._loop, daemon=True).start()
        self.rtp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.rtp.bind(("127.0.0.1", port + 1000))
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    def _rtp_loop(self):
        while True:
            self.rtp.recvfrom(2048)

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
        if method == "ACK":
            return
        if dlg is None:
            if method == "INVITE":
                self._incoming(headers, body, addr)
                return
            self.reply(headers, 481, "Call/Transaction Does Not Exist", addr=addr)
            return
        if method == "BYE":
            dlg.ended = True
            if dlg.rtp:
                dlg.rtp.stop()
            log(f"telefono {self.user}: BYE ricevuto ({dlg.call_id[:8]})")
            self.reply(headers, 200, "OK", addr=addr)
        elif method == "INVITE":
            if body and dlg.rtp:
                dlg.rtp.remote, dlg.rtp.te_pt = sdp_media(body)
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
        elif method == "NOTIFY":
            dlg.notifies.append(body.strip())
            log(f"telefono {self.user}: NOTIFY {hget(headers, 'event')}: {body.strip()}")
            self.reply(headers, 200, "OK", addr=addr)
        else:
            self.reply(headers, 200, "OK", addr=addr)

    def _incoming(self, headers, body, addr):
        call_id = hget(headers, "call-id")
        dlg = Dialog(call_id, rand(), uri_of(hget(headers, "to")), uri_of(hget(headers, "from")))
        dlg.remote_tag = tag_of(hget(headers, "from"))
        dlg.remote_target = uri_of(hget(headers, "contact"))
        dlg.cseq = 100
        self.dialogs[call_id] = dlg
        self.reply(headers, 100, "Trying", addr=addr)
        self.reply(headers, 180, "Ringing", dlg=dlg, addr=addr)
        remote, te_pt = sdp_media(body)

        def answer():
            time.sleep(self.answer_delay)
            if dlg.ended:
                return
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
            dlg.rtp = Rtp(self.rtp, remote, te_pt, self.frames)
            dlg.answered_at = time.time()
            log(f"telefono {self.user}: risponde a {hget(headers, 'from')} ({call_id[:8]})")
            self.incoming.put(dlg)

        threading.Thread(target=answer, daemon=True).start()

    def answered(self, timeout=15):
        try:
            return self.incoming.get(timeout=timeout)
        except queue.Empty:
            raise RuntimeError(f"telefono {self.user}: nessuna chiamata in entrata")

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

    def call(self, exten, timeout=20):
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
        dlg.rtp = Rtp(self.rtp, remote, te_pt, self.frames)
        dlg.answered_at = time.time()
        log(f"telefono {self.user}: chiamata a {exten} confermata ({dlg.call_id[:8]})")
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

    def refer(self, dlg, target, replaces=None):
        """REFER nel dialogo: cieco verso <target>, assistito con Replaces del
        dialogo <replaces> (questo telefono è UAC o UAS di quel dialogo)."""
        refer_to = f"sip:{target}@127.0.0.1"
        if replaces is not None:
            rep = (f"{replaces.call_id};to-tag={replaces.remote_tag};"
                   f"from-tag={replaces.local_tag}")
            refer_to += "?Replaces=" + urllib.parse.quote(rep, safe="")
        dlg.cseq += 1
        q, _ = self._request(dlg, "REFER", dlg.remote_target,
                             extra=[f"Refer-To: <{refer_to}>",
                                    f"Referred-By: <sip:{self.user}@127.0.0.1>"])
        code, _, _ = self._final(q, 5)
        log(f"telefono {self.user}: REFER verso {target}" +
            (" con Replaces" if replaces else "") + f" -> {code}")
        return code


A = Phone("100", 5071)
B = Phone("200", 5072)
C = Phone("300", 5073)
PHONES = (A, B, C)


# --------------------------------------------------------------- WAV
def wav_info(path):
    """Formato, durata, e coerenza dell'intestazione (dimensione dei dati
    scritta = dimensione reale: file chiuso da MixMonitor)."""
    with open(path, "rb") as fh:
        raw = fh.read()
    info = {"size": len(raw), "mtime": int(os.stat(path).st_mtime)}
    try:
        with wave.open(path, "rb") as w:
            info.update(channels=w.getnchannels(), rate=w.getframerate(),
                        width=w.getsampwidth(), frames=w.getnframes())
            info["seconds"] = round(info["frames"] / info["rate"], 2)
    except Exception as err:  # noqa: BLE001
        info["error"] = repr(err)
    pos = raw.find(b"data")
    if pos >= 0:
        declared = struct.unpack("<I", raw[pos + 4:pos + 8])[0]
        info["header_ok"] = declared == len(raw) - pos - 8
    return info


def goertzel(samples, freq, rate=8000):
    k = 2 * math.cos(2 * math.pi * freq / rate)
    s1 = s2 = 0.0
    for x in samples:
        s1, s2 = x + k * s1 - s2, s1
    return s1 * s1 + s2 * s2 - k * s1 * s2


def wav_tones(path, window=1.0):
    """Per ogni finestra, i toni presenti fra A (440), B (1000), C (1700):
    potenza del tono oltre il 5% dell'energia della finestra."""
    with wave.open(path, "rb") as w:
        rate, n = w.getframerate(), w.getnframes()
        data = w.readframes(n)
    samples = struct.unpack(f"<{len(data) // 2}h", data)
    step = int(rate * window)
    out = []
    for i in range(0, len(samples) - step + 1, step):
        win = samples[i:i + step]
        energy = sum(x * x for x in win) * len(win) / 2 or 1
        heard = "".join(name for name, f in (("A", 440), ("B", 1000), ("C", 1700))
                        if goertzel(win, f, rate) / energy > 0.05)
        out.append(heard or "-")
    return out


def recordings(pattern="*"):
    return sorted(glob.glob(f"{RECDIR}/*/*/*/{pattern}"))


def describe(path):
    info = wav_info(path)
    tones = wav_tones(path) if "error" not in info else []
    log(f"file {path}: {info} toni per secondo {tones}")
    return info, tones


# --------------------------------------------------------------- verifiche
RESULTS = []
CURRENT = {"name": "?"}
STATE = {"mix": None, "conf_joined": queue.Queue()}


def check(desc, cond, detail=""):
    ok = bool(cond)
    RESULTS.append((CURRENT["name"], desc, ok))
    log(f"{'PASS' if ok else 'FAIL'} {CURRENT['name']}: {desc}" + (f" ({detail})" if detail else ""))
    return ok


def note(desc, detail):
    """Fatto da registrare, senza esito atteso."""
    log(f"NOTA {CURRENT['name']}: {desc}: {detail}")


def hangup_all():
    for phone in PHONES:
        for dlg in list(phone.dialogs.values()):
            if not dlg.ended and dlg.remote_tag:
                phone.bye(dlg)
    time.sleep(1)
    for cid in channels():
        ari("DELETE", f"/channels/{cid}")
    time.sleep(0.5)


def wait_quiet(mark, timeout=10):
    """Attende che tutti i canali creati dopo <mark> siano distrutti."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        evs = EV.since(mark)
        created = {e["channel"]["id"] for e in evs if e["type"] == "ChannelCreated"}
        gone = {e["channel"]["id"] for e in evs if e["type"] == "ChannelDestroyed"}
        if created and created <= gone and not channels():
            return evs
        time.sleep(0.1)
    return EV.since(mark)


def linkedids(evs):
    out = {}
    for e in evs:
        if e["type"] == "ChannelCreated":
            out[e["channel"]["name"]] = linkedid(e["channel"])
    return out


# --------------------------------------------------------------- prove
def test_rule():
    log("=== rule: MixMonitor(b) da regola, seconda regola, musica mentre squilla B (3 s)")
    before = set(recordings())
    B.answer_delay = 3
    mark, off = EV.mark(), log_size()
    t0 = time.time()
    a = A.call("601")
    b = B.answered()
    time.sleep(4)
    A.bye(a)
    t_end = time.time()
    evs = wait_quiet(mark)
    time.sleep(0.5)
    B.answer_delay = 0
    new = sorted(set(recordings()) - before)
    check("una chiamata con due regole produce un solo file", len(new) == 1, f"{new}")
    starts = userevents(evs, "recording_start")
    skips = userevents(evs, "recording_skip")
    check("la seconda regola trova YGG_REC e non avvia nulla",
          len(starts) == 1 and len(skips) == 1 and skips[0].get("origin") == "extension",
          f"start={starts} skip={skips}")
    text = log_since(off)
    check("A sente la musica mentre squilla (Dial con m)", "Started music on hold" in text
          or "MOH" in text or "musiconhold" in text.lower(),
          next((line for line in text.splitlines() if "music" in line.lower()), "nessuna riga"))
    if not new:
        return
    info, tones = describe(new[0])
    check("WAV mono 8 kHz 16 bit", (info.get("channels"), info.get("rate"), info.get("width")) == (1, 8000, 2),
          f"{info}")
    talk = t_end - b.answered_at
    total = t_end - t0
    check("durata del file = tempo collegato (niente musica dello squillo)",
          abs(info.get("seconds", 0) - talk) < 1.0,
          f"file {info.get('seconds')} s, collegati {talk:.1f} s, chiamata {total:.1f} s")
    both = sum(1 for t in tones if t == "AB")
    check("nel file si sentono entrambe le parti (A 440 Hz e B 1000 Hz)", both >= 2, f"{tones}")
    check("intestazione del WAV coerente (file chiuso)", info.get("header_ok"))
    rec = userevents(evs, "recording")
    check("hangup handler: un passo «recording» con file, inizio e fine",
          len(rec) == 1 and rec[0].get("file") == new[0] and rec[0].get("start") and rec[0].get("end"),
          f"{rec}")
    if rec:
        note("UserEvent del passo", json.dumps(rec[0], ensure_ascii=False))
        note("durata da start/end", f"{int(rec[0]['end']) - int(rec[0]['start'])} s "
             f"(da inizio regola a riaggancio, squillo compreso)")
    note("nome del file", os.path.relpath(new[0], RECDIR))
    lids = linkedids(evs)
    note("linkedid dei canali", lids)
    check("il nome del file contiene il linkedid della chiamata",
          any(lid and lid in os.path.basename(new[0]) for lid in lids.values()), f"{lids}")


def allrec():
    return recordings() + od_files()


def od_files():
    return sorted(glob.glob(f"{MONITOR}/*"))


def test_key():
    log("=== key: *1 con automixmon, Dial(...,Xx): A avvia, ferma, riavvia, ferma; poi B (x)")
    before = set(od_files())
    mark, off = EV.mark(), log_size()
    a = A.call("610")
    b = B.answered()
    time.sleep(1.5)
    a.rtp.dtmf("*1")
    time.sleep(3)
    files = sorted(set(od_files()) - before)
    check("il primo *1 di A avvia un file", len(files) == 1, f"{files}")
    a.rtp.dtmf("*1")
    time.sleep(1.5)
    if files:
        info1 = wav_info(files[0])
        check("il secondo *1 ferma: il primo tratto è chiuso a metà chiamata (intestazione coerente)",
              info1.get("header_ok"), f"{info1}")
        check("il primo tratto non cresce più dopo il secondo *1", not growing(files[0]))
    a.rtp.dtmf("*1")
    time.sleep(2.5)
    a.rtp.dtmf("*1")
    time.sleep(1.5)
    files2 = sorted(set(od_files()) - before)
    check("il terzo *1 (A) avvia un secondo tratto, un file nuovo", len(files2) == 2, f"{files2}")
    if len(files2) == 2:
        check("il quarto *1 (A) lo ferma", not growing(files2[1]) and wav_info(files2[1]).get("header_ok"))
    b.rtp.dtmf("*1")  # x: B ha il tasto anche lui
    time.sleep(2.5)
    files3 = sorted(set(od_files()) - before)
    note("*1 di B (opzione x) con nessun tratto attivo", f"file nuovi {files3[len(files2):]}")
    b.rtp.dtmf("*1")
    time.sleep(1.5)
    text = log_since(off)
    beeps = re.findall(r"<(PJSIP/\d+)-[0-9a-f]+> Playing 'beep\.", text)
    check("bip a entrambe le parti a ogni avvio e arresto (TOUCH_MIXMONITOR_MESSAGE_START/STOP)",
          beeps.count("PJSIP/100") >= 6 and beeps.count("PJSIP/200") >= 6,
          f"riproduzioni di beep per canale: A={beeps.count('PJSIP/100')} B={beeps.count('PJSIP/200')}")
    for line in text.splitlines():
        if "AutoMixMonitor" in line or "MixMonitor" in line:
            note("log", line.strip())
    A.bye(a)
    evs = wait_quiet(mark)
    time.sleep(0.5)
    files = sorted(set(od_files()) - before)
    for f in files:
        info, tones = describe(f)
        check(f"tratto {os.path.basename(f)}: WAV mono 8 kHz 16 bit con A e B",
              (info.get("channels"), info.get("rate"), info.get("width")) == (1, 8000, 2)
              and any(t == "AB" for t in tones), f"{tones}")
    lids = linkedids(evs)
    note("linkedid", lids)
    names = [os.path.basename(f) for f in files]
    note("nomi dei file del tasto", names)
    pattern = re.compile(r"^[0-9.]+-\d{10}-od\.wav$")
    check("nome = <TOUCH_MIXMONITOR_PREFIX>-<epoch>-<TOUCH_MIXMONITOR>.<FORMAT> in spool/monitor",
          names and all(pattern.match(n) for n in names), f"{names}")
    od = userevents(evs, "recording_ondemand")
    note("UserEvent recording_ondemand", od)
    prefix = od[0].get("prefix") if od else None
    found = sorted(glob.glob(f"{MONITOR}/{prefix}-*")) if prefix else []
    check("scoperta: l'hangup handler dà il prefisso (linkedid), i tratti si trovano con "
          "spool/monitor/<prefisso>-*", found and found == files, f"prefisso {prefix}, trovati {found}")
    check("i tratti sono tutti chiusi quando arriva il passo dell'hangup handler",
          all(wav_info(f).get("header_ok") for f in found))
    note("TOUCH_MIXMONITOR_OUTPUT nell'hangup handler", od[0].get("last") if od else None)

    log("=== key: Queue(acme-1-q,Xx), *1 di A due volte")
    before = set(od_files())
    mark, off = EV.mark(), log_size()
    a = A.call("611")
    b = B.answered()
    time.sleep(1.5)
    a.rtp.dtmf("*1")
    time.sleep(2.5)
    qfiles = sorted(set(od_files()) - before)
    check("Queue X: *1 di A avvia un file", len(qfiles) == 1, f"{qfiles}")
    a.rtp.dtmf("*1")
    time.sleep(1.5)
    if qfiles:
        check("Queue X: il secondo *1 di A lo ferma", not growing(qfiles[0]))
    text = log_since(off)
    note("bip nella coda", f"A={len(re.findall(r'<PJSIP/100-[0-9a-f]+> Playing .beep', text))} "
         f"B={len(re.findall(r'<PJSIP/200-[0-9a-f]+> Playing .beep', text))}")
    A.bye(a)
    evs = wait_quiet(mark)
    od = userevents(evs, "recording_ondemand")
    check("Queue: anche qui l'hangup handler dà il prefisso", od and od[0].get("prefix"), f"{od}")
    for f in qfiles:
        describe(f)


def growing(path, wait=2.5):
    s0 = wav_info(path)["size"]
    time.sleep(wait)
    return wav_info(path)["size"] > s0


def test_keyrule():
    log("=== keyrule 620: regola su A + automixmon nativo, senza ygg_recdeny")
    before = set(allrec())
    mark, off = EV.mark(), log_size()
    a = A.call("620")
    b = B.answered()
    time.sleep(1.5)
    rule = sorted(set(allrec()) - before)
    a.rtp.dtmf("*1")
    time.sleep(2)
    after_a = sorted(set(allrec()) - before)
    note("620, dopo *1 di A", f"file {after_a}; il file della regola cresce: "
         f"{growing(rule[0]) if rule else None}")
    b.rtp.dtmf("*1")
    time.sleep(2)
    after_b = sorted(set(allrec()) - before)
    note("620, dopo *1 di B", f"file {after_b}; il file della regola cresce: "
         f"{growing(rule[0]) if rule else None}")
    text = log_since(off)
    for line in text.splitlines():
        if "MixMonitor" in line or "beep" in line:
            note("log", line.strip())
    check("automixmon nativo NON rispetta YGG_REC (atteso: un secondo file o la regola fermata)",
          len(after_b) > 1 or (rule and not growing(rule[0])),
          f"{len(after_b)} file")
    A.bye(a)
    wait_quiet(mark)

    log("=== keyrule 621: regola + automixmon nativo + ygg_recdeny sullo stesso *1")
    before = set(allrec())
    mark, off = EV.mark(), log_size()
    a = A.call("621")
    b = B.answered()
    time.sleep(1.5)
    rule = sorted(set(allrec()) - before)
    a.rtp.dtmf("*1")
    time.sleep(2)
    b.rtp.dtmf("*1")
    time.sleep(2)
    files = sorted(set(allrec()) - before)
    text = log_since(off)
    note("621", f"file {files}; beeperr a {played(text, 'beeperr')}; beep a {played(text, 'beep')}; "
         f"regola cresce: {growing(rule[0]) if rule else None}")
    A.bye(a)
    wait_quiet(mark)

    log("=== keyrule 622: regola + X/x tolte quando YGG_REC=1 + ygg_recdeny")
    before = set(allrec())
    mark, off = EV.mark(), log_size()
    a = A.call("622")
    b = B.answered()
    time.sleep(1.5)
    rule = sorted(set(allrec()) - before)
    a.rtp.dtmf("*1")
    time.sleep(2)
    b.rtp.dtmf("*1")
    time.sleep(2)
    files = sorted(set(allrec()) - before)
    text = log_since(off)
    check("622: con YGG_REC=1 il *1 non avvia né ferma nulla", files == rule and rule
          and growing(rule[0]), f"{files}")
    check("622: *1 dà il bip d'errore (beeperr) a chi lo preme, A e B",
          played(text, "beeperr") == ["PJSIP/100", "PJSIP/200"], f"{played(text, 'beeperr')}")
    check("622: l'altra parte non sente il bip d'errore (solo chi preme)",
          len(re.findall(r"Playing 'beeperr\.", text)) == 2, "")
    A.bye(a)
    evs = wait_quiet(mark)
    time.sleep(0.5)
    if rule:
        info, tones = describe(rule[0])
        note("622 toni nel file della regola (la pausa del bip d'errore)", tones)

    log("=== keyrule 610→623: tratto a richiesta attivo, poi trasferimento in una regola")
    before = set(allrec())
    mark, off = EV.mark(), log_size()
    a = A.call("610")
    b = B.answered()
    time.sleep(1.5)
    a.rtp.dtmf("*1")
    time.sleep(2)
    od = sorted(set(allrec()) - before)
    check("tratto a richiesta avviato da A (sul canale di B)", len(od) == 1, f"{od}")
    A.refer(a, "623")  # A trasferisce B alla cieca verso 623 (regola, poi C)
    c = C.answered()
    time.sleep(0.5)
    if a.remote_tag and not a.ended:
        A.bye(a)
    time.sleep(2.5)
    files = sorted(set(allrec()) - before)
    rule = [f for f in files if f.endswith("-r.wav")]
    check("la regola chiude il tratto a richiesta (file chiuso, non cresce)",
          od and wav_info(od[0]).get("header_ok") and not growing(od[0]), f"{od}")
    check("la regola avvia il suo file", len(rule) == 1 and growing(rule[0]), f"{files}")
    mark2, off2 = EV.mark(), log_size()
    b.rtp.dtmf("*1")
    time.sleep(2)
    c.rtp.dtmf("*1")
    time.sleep(2)
    text = log_since(off2)
    files2 = sorted(set(allrec()) - before)
    check("dopo la regola *1 non avvia nulla", files2 == files, f"{files2}")
    note("bip d'errore dopo la regola", f"beeperr a {played(text, 'beeperr')}")
    B.bye(b)
    evs = wait_quiet(mark)
    time.sleep(0.5)
    for f in files:
        describe(f)
    note("passi", [u for u in userevents(evs)])
    note("linkedid", linkedids(evs))


def test_announce():
    for exten, desc in (("650", "Dial A(conf-now-recording:beep), regola sul chiamante"),
                        ("654", "Dial A(conf-now-recording:beep)U(ygg-rec-callee^…), regola sul chiamato")):
        log(f"=== announce {exten}: {desc}")
        off = log_size()
        before = set(recordings())
        mark = EV.mark()
        a = A.call(exten)
        b = B.answered()
        t_a = time.time()
        time.sleep(5)
        text = log_since(off)
        check(f"{exten}: il chiamato (B) sente conf-now-recording",
              "PJSIP/200" in played(text, "conf-now-recording"), f"{played(text, 'conf-now-recording')}")
        check(f"{exten}: il chiamante (A) sente il bip", "PJSIP/100" in played(text, "beep"),
              f"{played(text, 'beep')}")
        A.bye(a)
        t_end = time.time()
        wait_quiet(mark)
        time.sleep(0.5)
        files = sorted(set(recordings()) - before)
        check(f"{exten}: un file", len(files) == 1, f"{files}")
        for f in files:
            info, tones = describe(f)
            check(f"{exten}: il file comincia dopo l'avviso (durata = tempo dalla risposta ad A)",
                  abs(info.get("seconds", 0) - (t_end - t_a)) < 1.0 and all(t == "AB" for t in tones),
                  f"file {info.get('seconds')} s, A collegato {t_end - t_a:.1f} s, "
                  f"B ha risposto {t_a - b.answered_at:.1f} s prima di A")
    for exten, sound, who in (("651", "conf-now-recording", "rotta in entrata"),
                              ("652", "conf-now-recording", "coda"),
                              ("653", "beep", "rotta in entrata senza audio")):
        log(f"=== announce {exten}: {who}")
        off = log_size()
        before = set(recordings())
        mark = EV.mark()
        t0 = time.time()
        a = A.call(exten)
        b = B.answered()
        t_b = time.time()
        time.sleep(3)
        text = log_since(off)
        lines = [line for line in text.splitlines() if "Playing" in line or "Dial" in line
                 or "Queue" in line or "MixMonitor" in line]
        check(f"{exten}: A sente {sound} prima del collegamento ({who})",
              played(text, sound) == ["PJSIP/100"], f"{played(text, sound)}")
        note(f"{exten}: B risponde dopo", f"{t_b - t0:.1f} s")
        for line in lines[:8]:
            note(exten, line.strip())
        A.bye(a)
        wait_quiet(mark)
        time.sleep(0.5)
        for f in sorted(set(recordings()) - before):
            info, tones = describe(f)


def test_transfer():
    cases = [
        ("660", "cieco", "B trasferisce A (regola su A, il chiamante) verso C"),
        ("660", "assistito", "B consulta C e trasferisce A (regola su A)"),
        ("661", "cieco", "A trasferisce B (regola su B, il chiamato) verso C"),
        ("661", "assistito", "A consulta C e trasferisce B (regola su B)"),
        ("660", "uscente", "A, che porta la registrazione, trasferisce B verso C"),
    ]
    for exten, kind, desc in cases:
        log(f"=== transfer {exten} {kind}: {desc}")
        before = set(recordings())
        mark = EV.mark()
        a = A.call(exten)
        b = B.answered()
        time.sleep(2)
        if exten == "660" and kind != "uscente":
            xfer_phone, xfer_dlg = B, b
        else:
            xfer_phone, xfer_dlg = A, a
        if kind == "cieco" or kind == "uscente":
            xfer_phone.refer(xfer_dlg, "300")
            c = C.answered()
        else:
            consult = xfer_phone.call("300")
            c = C.answered()
            time.sleep(1.5)
            xfer_phone.refer(xfer_dlg, "300", replaces=consult)
        time.sleep(1)
        for d in list(xfer_phone.dialogs.values()):
            if not d.ended and d.remote_tag:
                xfer_phone.bye(d)
        time.sleep(3)
        files = sorted(set(recordings()) - before)
        remaining = [d for p in PHONES for d in p.dialogs.values() if not d.ended and d.remote_tag]
        note("dialoghi ancora aperti", [(d.local_uri, d.call_id[:8]) for d in remaining])
        for p in PHONES:
            for d in list(p.dialogs.values()):
                if not d.ended and d.remote_tag:
                    p.bye(d)
        evs = wait_quiet(mark)
        time.sleep(0.5)
        tones_all = []
        for f in files:
            info, tones = describe(f)
            tones_all.append(tones)
        steps = userevents(evs, "recording")
        xfer = [summarize(e) for e in evs if e["type"] in ("BridgeBlindTransfer", "BridgeAttendedTransfer")]
        note(f"{exten} {kind} trasferimento", xfer)
        note(f"{exten} {kind} linkedid", linkedids(evs))
        note(f"{exten} {kind} passi recording", steps)
        if kind == "uscente":
            check(f"{exten} uscente: il tratto finisce quando esce il canale registrato "
                  "(niente C nel file)", len(files) == 1 and not any("C" in t for t in tones_all[0]),
                  f"{tones_all}")
        else:
            check(f"{exten} {kind}: un solo file, la registrazione continua dopo il trasferimento "
                  "(nel file si sente C)",
                  len(files) == 1 and any("C" in t for t in tones_all[0]), f"{files} {tones_all}")
        check(f"{exten} {kind}: un solo passo recording", len(steps) == 1, f"{steps}")
        hangup_all()


def handler(ev):
    kind = ev["type"]
    if kind != "StasisStart":
        return
    ch = ev["channel"]
    if ev.get("args") == ["conf"]:
        ari("POST", f"/channels/{ch['id']}/answer")
        ari("POST", f"/channels/{ch['id']}/play", media="sound:conf-now-recording")
        STATE["conf_joined"].put(ch["id"])


EV = Events(handler)


def members(bid):
    b = bridges().get(bid)
    return sorted(b["channels"]) if b else None


def test_conference():
    log("=== conference: bridge mixing registrato, uscita dell'ultimo, riconnessione ARI")
    mix = "ygg-conf-acme-1"
    st, br = ari_log("POST", "/bridges", type="mixing,dtmf_events", bridgeId=mix, name=mix)
    day = time.strftime("%Y/%m/%d", time.gmtime())
    name1 = f"acme-1/{day}/conf-1-{int(time.time())}"

    mark = EV.mark()
    st, data = ari_log("POST", f"/bridges/{mix}/record", name="/var/ast/recordings/x", format="wav")
    fin = EV.wait(lambda e: e["type"] == "RecordingFinished", mark=mark, timeout=5)
    check("un nome assoluto resta dentro spool/recording (la / iniziale si perde)",
          st == 201 and os.path.isfile(f"{SPOOL_REC}/var/ast/recordings/x.wav")
          and not os.path.exists(f"{VAR}/recordings/x.wav"), f"{st} {data}")
    check("su un bridge vuoto la registrazione finisce da sola, senza audio (durata 0)",
          fin and fin["recording"].get("duration") == 0,
          (summarize(fin) + f" dopo {fin['_t'] - EV.since(mark)[0]['_t']:.2f} s") if fin else "")
    st, data = ari_log("POST", f"/bridges/{mix}/record", name="../../recordings/x", format="wav")
    check("un nome con .. è rifiutato", st >= 400, f"{st} {data}")

    mark = EV.mark()
    b = B.call("900")
    bid = STATE["conf_joined"].get(timeout=5)
    ari_log("POST", f"/bridges/{mix}/addChannel", channel=bid)
    st, data = ari_log("POST", f"/bridges/{mix}/record", name=name1, format="wav", ifExists="fail")
    check("POST /bridges/{id}/record con un nome a sottocartelle accettato", st == 201, f"{st} {data}")
    started = EV.wait(lambda e: e["type"] == "RecordingStarted", mark=mark, timeout=3)
    check("RecordingStarted ricevuto", started, summarize(started) if started else "")
    c = C.call("900")
    cid = STATE["conf_joined"].get(timeout=5)
    ari_log("POST", f"/bridges/{mix}/addChannel", channel=cid)
    time.sleep(4)
    B.bye(b)
    time.sleep(1)
    st, live = ari("GET", f"/recordings/live/{urllib.parse.quote(name1, safe='')}")
    fin = EV.wait(lambda e: e["type"] == "RecordingFinished" and e["recording"]["name"] == name1,
                  mark=mark, timeout=0.1)
    check("con un partecipante ancora dentro la registrazione continua",
          st == 200 and not fin, f"{st} {live}")
    C.bye(c)
    fin = EV.wait(lambda e: e["type"] == "RecordingFinished" and e["recording"]["name"] == name1,
                  mark=mark, timeout=3)
    check("all'uscita dell'ultimo la registrazione finisce da sola (RecordingFinished)", fin,
          summarize(fin) if fin else "")
    st, live = ari("GET", f"/recordings/live/{urllib.parse.quote(name1, safe='')}")
    note("dopo l'uscita dell'ultimo", f"live -> {st}; membri {members(mix)}; "
         f"il bridge esiste ancora: {mix in bridges()}")
    dup = [e for e in EV.since(mark) if e["type"] == "RecordingFinished" and e["recording"]["name"] == name1]
    note("RecordingFinished ricevuti per lo stesso file (subscribeAll + bridge dell'app)", len(dup))
    path1 = f"{SPOOL_REC}/{name1}.wav"
    check("il file è in spool/recording/<nome>.wav, cartelle create", os.path.isfile(path1), path1)
    if os.path.isfile(path1):
        info, tones = describe(path1)
        check("WAV mono 8 kHz 16 bit con B e C", (info.get("channels"), info.get("rate"), info.get("width"))
              == (1, 8000, 2) and any("B" in t and "C" in t for t in tones), f"{tones}")
    st, stored = ari("GET", "/recordings/stored")
    note("GET /recordings/stored", [s.get("name") for s in stored] if isinstance(stored, list) else stored)

    log("=== conference: sala riaperta (stesso bridge) con un solo partecipante")
    name2 = f"acme-1/{day}/conf-2-{int(time.time())}"
    mark = EV.mark()
    b = B.call("900")
    bid = STATE["conf_joined"].get(timeout=5)
    ari_log("POST", f"/bridges/{mix}/addChannel", channel=bid)
    ari_log("POST", f"/bridges/{mix}/record", name=name2, format="wav", ifExists="fail")
    time.sleep(2)
    B.bye(b)
    fin = EV.wait(lambda e: e["type"] == "RecordingFinished" and e["recording"]["name"] == name2,
                  mark=mark, timeout=3)
    check("sala riaperta: file nuovo, chiuso all'uscita dell'unico partecipante", fin,
          summarize(fin) if fin else "")
    ari_log("DELETE", f"/bridges/{mix}")
    p2 = f"{SPOOL_REC}/{name2}.wav"
    if os.path.isfile(p2):
        describe(p2)

    log("=== conference: riconnessione ARI con la sala registrata")
    ari_log("POST", "/bridges", type="mixing,dtmf_events", bridgeId=mix, name=mix)
    name3 = f"acme-1/{day}/conf-3-{int(time.time())}"
    b = B.call("900")
    bid = STATE["conf_joined"].get(timeout=5)
    ari_log("POST", f"/bridges/{mix}/addChannel", channel=bid)
    ari_log("POST", f"/bridges/{mix}/record", name=name3, format="wav", ifExists="fail")
    time.sleep(2)
    EV.close()
    time.sleep(3)
    q3 = urllib.parse.quote(name3, safe="")
    st_off, live_off = ari("GET", f"/recordings/live/{q3}")
    note("senza WebSocket", f"live -> {st_off} {live_off}; bridge {members(mix)}; "
         f"canali {[c['name'] for c in channels().values()]}")
    EV.connect()
    time.sleep(1)
    mark = EV.mark()
    st_on, live_on = ari("GET", f"/recordings/live/{q3}")
    note("dopo la riconnessione", f"live -> {st_on} {live_on}; bridge {members(mix)}")
    if st_on == 200:
        check("dopo la riconnessione la registrazione è ancora viva (nessun file nuovo necessario)",
              live_on.get("state") == "recording", f"{live_on}")
    # Riconciliazione come la prevede la spec: chiudere l'eventuale registrazione
    # rimasta e riprendere in un file nuovo.
    ari_log("POST", f"/recordings/live/{q3}/stop")
    name4 = f"acme-1/{day}/conf-4-{int(time.time())}"
    st, data = ari_log("POST", f"/bridges/{mix}/record", name=name4, format="wav", ifExists="fail")
    check("ripresa in un file nuovo dopo la riconnessione", st == 201, f"{st} {data}")
    time.sleep(2)
    # L'ultimo esce mentre l'app è scollegata: RecordingFinished va perso.
    EV.close()
    B.bye(b)
    time.sleep(1.5)
    EV.connect()
    time.sleep(0.5)
    q4 = urllib.parse.quote(name4, safe="")
    st_live, _ = ari("GET", f"/recordings/live/{q4}")
    st_stored, stored = ari("GET", f"/recordings/stored/{q4}")
    check("uscita dell'ultimo a WebSocket chiuso: dopo la riconnessione la registrazione non è "
          "più live (404) ed è fra le stored (200)", st_live == 404 and st_stored == 200,
          f"live {st_live}, stored {st_stored} {stored}")
    for n in (name3, name4):
        p = f"{SPOOL_REC}/{n}.wav"
        if os.path.isfile(p):
            describe(p)
        else:
            note("file assente", p)
    ari("DELETE", f"/bridges/{mix}")


def as_yggdrasil(*cmd):
    res = subprocess.run(["runuser", "-u", "yggdrasil", "--", *cmd], capture_output=True, text=True)
    return res.returncode, (res.stdout + res.stderr).strip()


def as_nobody(*cmd):
    res = subprocess.run(["runuser", "-u", "nobody", "--", *cmd], capture_output=True, text=True)
    return res.returncode, (res.stdout + res.stderr).strip()


def test_perms():
    log("=== perms: Asterisk non root; yggdrasil legge e cancella")
    proc = [p for p in os.listdir("/proc") if p.isdigit()]
    users = set()
    for p in proc:
        try:
            # il wrapper avvia asterisk.bin attraverso il loader (comm «ld-linux-x86-64»)
            if b"asterisk.bin" in open(f"/proc/{p}/cmdline", "rb").read():
                users.add(os.stat(f"/proc/{p}").st_uid)
        except OSError:
            pass
    import pwd
    check("Asterisk gira come yggdrasil", users == {pwd.getpwnam("yggdrasil").pw_uid},
          f"uid {users}")
    tree = subprocess.run(["find", f"{VAR}/recordings", SPOOL_REC, "-printf", r"%M %u:%g %p\n"],
                          capture_output=True, text=True).stdout
    for line in tree.splitlines():
        log("albero", line)
    files = recordings() + sorted(glob.glob(f"{SPOOL_REC}/acme-1/*/*/*/*.wav"))
    owners = {(oct(os.stat(f).st_mode & 0o777), pwd.getpwuid(os.stat(f).st_uid).pw_name) for f in files}
    check("i file sono di yggdrasil", files and all(o == "yggdrasil" for _, o in owners), f"{owners}")
    dirs = {os.path.dirname(f) for f in files}
    dmodes = {(d, oct(os.stat(d).st_mode & 0o777)) for d in dirs}
    note("permessi delle cartelle", sorted(dmodes))
    if not files:
        return
    rc, out = as_yggdrasil("python3", "-c", f"print(len(open({files[0]!r},'rb').read()))")
    check("yggdrasil legge un file", rc == 0, out)
    rc, out = as_nobody("python3", "-c", f"print(len(open({files[0]!r},'rb').read()))")
    note("un altro utente (nobody) legge il file?", f"rc={rc} {out[-120:]}")
    rc, out = as_yggdrasil("rm", files[0])
    check("yggdrasil cancella un file", rc == 0 and not os.path.exists(files[0]), out)
    confs = sorted(glob.glob(f"{SPOOL_REC}/acme-1/*/*/*/*.wav"))
    if confs:
        dst_dir = os.path.join(RECDIR, os.path.relpath(os.path.dirname(confs[0]), f"{SPOOL_REC}/acme-1"))
        rc, out = as_yggdrasil("sh", "-c", f"mkdir -p '{dst_dir}' && mv '{confs[0]}' '{dst_dir}/'")
        check("yggdrasil sposta un file di conferenza da spool/recording a recordings (rename)",
              rc == 0, f"{confs[0]} -> {dst_dir} {out}")
    rc, out = as_yggdrasil("sh", "-c", f"rm -r '{RECDIR}' && echo ok")
    check("yggdrasil cancella l'intera cartella del tenant", rc == 0, out)


TESTS = {"rule": test_rule, "key": test_key, "keyrule": test_keyrule, "announce": test_announce,
         "transfer": test_transfer, "conference": test_conference, "perms": test_perms}


def main():
    wanted = sys.argv[1:] or list(TESTS)
    EV.connect()
    time.sleep(0.5)
    for name in wanted:
        CURRENT["name"] = name
        try:
            TESTS[name]()
        except Exception as err:  # noqa: BLE001
            import traceback
            traceback.print_exc()
            check(f"prova completata senza eccezioni ({err!r})", False)
            hangup_all()
        time.sleep(1)
    failed = [r for r in RESULTS if not r[2]]
    log("=== riepilogo")
    for test, desc, ok in RESULTS:
        log(f"{'PASS' if ok else 'FAIL'} {test}: {desc}")
    log(f"fine: {len(RESULTS) - len(failed)} PASS, {len(failed)} FAIL")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
