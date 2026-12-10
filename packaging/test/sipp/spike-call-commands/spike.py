#!/usr/bin/env python3
"""Prova dei comandi sulle chiamate (Fase 4, pezzo 5, Task 1).

Telefoni del tenant «acme» (UA SIP minimo su UDP, come spike-stasis-calls):
A = acme-100 (5071), B = acme-101 (5072), C = acme-102 (5073); trunk «prov»
su 127.0.0.2:5074 (T). Il driver ARI fa la parte dell'applicazione
`yggdrasil-calls` della spec (chiamate del pezzo 4, click-to-call del §7.1,
comandi del §8) e registra, su un secondo WebSocket
`app=yggdrasil&subscribeAll=true` come `run_events`, gli eventi delle scene
delle fixture. Ogni telefono manda RTP con un byte suo: chi riceve sa chi
sente.

Prove: v1 … v8 (spec §17) e fx (le dieci fixture, V9).
"""
import base64
import json
import os
import queue
import random
import re
import socket
import struct
import sys
import threading
import time
import urllib.parse
import urllib.request

import websocket

ARI = "http://127.0.0.1:8088/ari"
AUTH = "Basic " + base64.b64encode(b"spike:spike").decode()
PBX = ("127.0.0.1", 5060)
T0 = time.time()
SLUG = "acme"
ARI_APP = "yggdrasil"
CALLS_APP = "yggdrasil-calls"
# Byte della voce di ogni telefono (payload A-law tutto uguale): chi riceve
# conta i pacchetti per byte e sa chi sente.
TAGS = {"acme-100": 0x9A, "acme-101": 0x9B, "acme-102": 0x9C, "acme-prov": 0x9D}


def half(tag):
    """Byte A-law della stessa ampiezza dimezzata (-6 dB)."""
    return ((tag ^ 0x55) - 0x10) ^ 0x55


def log(*parts):
    print(f"[{time.time() - T0:7.2f}] " + " ".join(str(p) for p in parts), flush=True)


# --------------------------------------------------------------------- ARI REST
def ari(method, path, _body=None, **params):
    query = urllib.parse.urlencode(params)
    url = f"{ARI}{path}" + (f"?{query}" if query else "")
    headers = {"Authorization": AUTH}
    if _body is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, method=method, headers=headers)
    if _body is not None:
        req.data = json.dumps(_body).encode()
    elif method == "POST":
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


def ari_log(method, path, _body=None, **params):
    status, data = ari(method, path, _body=_body, **params)
    extra = f" {json.dumps(_body)}" if _body is not None else ""
    log(f"ARI {method} {path} {params}{extra} -> {status}"
        + (f" {data}" if status >= 300 else ""))
    return status, data


def channels():
    status, data = ari("GET", "/channels")
    return {c["id"]: c for c in data} if status == 200 else {}


def chan_var(cid, name):
    status, data = ari("GET", f"/channels/{cid}/variable", variable=name)
    return status, (data.get("value") if isinstance(data, dict) else None)


def global_var(name):
    _, data = ari("GET", "/asterisk/variable", variable=name)
    return data.get("value", "") if isinstance(data, dict) else ""


def set_global(name, value):
    status, _ = ari("POST", "/asterisk/variable", variable=name, value=value)
    if status != 204:
        raise RuntimeError(f"globale {name} non scritta ({status})")


def bridge_members(bridge):
    status, data = ari("GET", f"/bridges/{bridge}")
    return data.get("channels", []) if status == 200 else None


def show_state(title):
    chans = channels()
    _, bridges = ari("GET", "/bridges")
    log(f"--- stato ({title})")
    for c in chans.values():
        d = c["dialplan"]
        log(f"    canale {c['name']} id={c['id']} state={c['state']} "
            f"dialplan={d['context']},{d['exten']},{d['priority']} app={d.get('app_name')}")
    for b in bridges if isinstance(bridges, list) else []:
        names = [chans.get(i, {}).get("name", i) for i in b["channels"]]
        log(f"    bridge {b['id']} type={b['bridge_type']} class={b['bridge_class']} canali={names}")
    return chans, bridges


# --------------------------------------------------------------- ARI eventi
def summarize(ev):
    kind = ev["type"]
    out = [kind]
    for key in ("channel", "peer", "caller"):
        if isinstance(ev.get(key), dict) and "name" in ev[key]:
            out.append(f"{key}={ev[key]['name']}({ev[key]['id']},{ev[key].get('state')})")
    if kind == "StasisStart":
        out.append(f"args={ev.get('args')}")
        if "replace_channel" in ev:
            out.append(f"replace_channel={ev['replace_channel']['name']}")
    if "bridge" in ev:
        out.append(f"bridge={ev['bridge']['id']}")
    for key in ("dialstatus", "dialstring", "variable", "value", "cause", "result",
                "destination_type", "eventname"):
        if key in ev:
            out.append(f"{key}={ev[key]}")
    for key in ("transferer_first_leg", "transferer_second_leg", "transferee",
                "transfer_target", "replace_channel", "transferer"):
        if isinstance(ev.get(key), dict) and kind != "StasisStart":
            out.append(f"{key}={ev[key].get('name')}")
    return " ".join(out)


class Events:
    """WebSocket di un'app ARI: registra gli eventi e chiama l'handler."""

    def __init__(self, app, handler=None, subscribe_all=False, quiet=False):
        self.app = app
        self.handler = handler
        self.subscribe_all = subscribe_all
        self.quiet = quiet
        self.events = []
        self.cond = threading.Condition()
        self.ws = None
        self.thread = None
        self.sink = None
        self.sink_lock = threading.Lock()

    def connect(self):
        url = f"ws://127.0.0.1:8088/ari/events?app={self.app}&api_key=spike:spike"
        if self.subscribe_all:
            url += "&subscribeAll=true"
        self.ws = websocket.create_connection(url, timeout=None)
        self.thread = threading.Thread(target=self._loop, args=(self.ws,), daemon=True)
        self.thread.start()
        log(f"WS {self.app} aperto")

    def close(self):
        ws, self.ws = self.ws, None
        ws.close()
        self.thread.join(5)
        log(f"WS {self.app} chiuso")

    def record(self, path):
        with self.sink_lock:
            if self.sink:
                self.sink.close()
            self.sink = open(path, "w") if path else None

    def _loop(self, ws):
        while True:
            try:
                raw = ws.recv()
            except Exception:  # noqa: BLE001
                return
            if not raw:
                return
            with self.sink_lock:
                if self.sink:
                    self.sink.write(raw.strip() + "\n")
                    self.sink.flush()
            ev = json.loads(raw)
            ev["_t"] = round(time.time() - T0, 2)
            if not self.quiet:
                log(f"EVENTO[{self.app}]", summarize(ev))
            with self.cond:
                self.events.append(ev)
                self.cond.notify_all()
            if self.handler:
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


# --------------------------------------------------------------- telefoni SIP
def rand(n=10):
    return "".join(random.choice("abcdef0123456789") for _ in range(n))


def parse(data):
    text = data.decode(errors="replace")
    head, _, body = text.partition("\r\n\r\n")
    lines = head.split("\r\n")
    start = lines[0]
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
    return start, headers, body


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
    host = re.search(r"c=IN IP4 (\S+)", body or "")
    port = re.search(r"m=audio (\d+)", body or "")
    return (host.group(1), int(port.group(1))) if host and port else None


class Dialog:
    def __init__(self, phone, call_id, local_tag, local_uri, remote_uri, uac):
        self.phone = phone
        self.call_id = call_id
        self.local_tag = local_tag
        self.remote_tag = None
        self.local_uri = local_uri
        self.remote_uri = remote_uri
        self.remote_target = None
        self.cseq = 1
        self.uac = uac
        self.ended = False
        self.ended_by = None
        self.notifies = []
        self.invite_headers = None
        self.remote_media = None
        self.provisional = []   # (codice, con SDP, istante)
        self.final = None       # (codice, motivo)
        self.answered = False
        self.from_hdr = None

    def __repr__(self):
        return f"{self.phone.user}:{self.call_id[:10]}"


class Phone:
    """UA minimo. `mode`: answer (180 poi 200), ring (solo 180), busy (486),
    early (183 con SDP e 2 s di RTP, poi 200)."""

    def __init__(self, user, port, host="127.0.0.1", number=None):
        self.user = user
        self.port = port
        self.host = host
        self.number = number or user
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind((host, port))
        self.dialogs = {}
        self.responses = {}
        self.inbox = queue.Queue()
        self.mode = "answer"
        self.answer_after = 0.5
        self.lock = threading.Lock()
        threading.Thread(target=self._loop, daemon=True).start()
        self.rtp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.rtp.bind((host, port + 1000))
        self.rtp_packets = 0
        self.rtp_from = {}
        self.early_seconds = 2.0
        self.tag = TAGS[user]
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    def _rtp_loop(self):
        while True:
            data, _ = self.rtp.recvfrom(2048)
            self.rtp_packets += 1
            payload = data[12:]
            self.last_rtp = data
            if payload:
                top = max(set(payload), key=payload.count)
                if payload.count(top) * 4 >= len(payload) * 3:
                    self.rtp_from[top] = self.rtp_from.get(top, 0) + 1

    def heard(self, other):
        """Pacchetti ricevuti con il byte di `other` (la sua voce), anche
        attenuata di 6 dB (un mixer: esponente A-law meno uno)."""
        return self.rtp_from.get(other.tag, 0) + self.rtp_from.get(half(other.tag), 0)

    def heard_exact(self, other):
        return self.rtp_from.get(other.tag, 0)

    def rtp_in(self, seconds):
        before = self.rtp_packets
        time.sleep(seconds)
        return self.rtp_packets - before

    def send_rtp(self, dest, seconds):
        def run():
            seq, ts, ssrc = random.randint(0, 1000), 0, random.randint(1, 2**31)
            end = time.time() + seconds
            while time.time() < end:
                pkt = struct.pack("!BBHII", 0x80, 8, seq & 0xFFFF, ts, ssrc) + bytes([self.tag]) * 160
                self.rtp.sendto(pkt, dest)
                seq += 1
                ts += 160
                time.sleep(0.02)
        threading.Thread(target=run, daemon=True).start()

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
            code = int(start.split()[1])
            cseq = hget(headers, "cseq")
            dlg = self.dialogs.get(call_id)
            if dlg is not None and cseq and cseq.endswith("INVITE") and code < 200:
                dlg.provisional.append((code, bool(body.strip()), time.time()))
            key = (call_id, cseq)
            with self.lock:
                q = self.responses.setdefault(key, queue.Queue())
            q.put((code, start, headers, body))
            return
        method = start.split()[0]
        dlg = self.dialogs.get(call_id)
        if method == "INVITE" and dlg is None:
            self._incoming_invite(headers, body, addr)
            return
        if method == "ACK":
            return
        if dlg is None:
            self.reply(headers, 481, "Call/Transaction Does Not Exist", addr=addr)
            return
        if method == "BYE":
            dlg.ended = True
            dlg.ended_by = "remote"
            log(f"telefono {self.user}: BYE ricevuto su {dlg}")
            self.reply(headers, 200, "OK", addr=addr)
        elif method == "CANCEL":
            self.reply(headers, 200, "OK", addr=addr)
            if dlg.invite_headers and not dlg.answered:
                self.reply(dlg.invite_headers, 487, "Request Terminated", dlg=dlg, addr=addr)
            dlg.ended = True
            dlg.ended_by = "cancel"
            log(f"telefono {self.user}: CANCEL ricevuto su {dlg}")
        elif method == "INVITE":
            contact = hget(headers, "contact")
            if contact:
                dlg.remote_target = uri_of(contact)
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
        elif method == "NOTIFY":
            state = hget(headers, "subscription-state")
            frag = body.strip().splitlines()[0] if body.strip() else ""
            dlg.notifies.append((state, frag))
            log(f"telefono {self.user}: NOTIFY su {dlg}: {frag!r} ({state})")
            self.reply(headers, 200, "OK", addr=addr)
        else:
            self.reply(headers, 200, "OK", addr=addr)

    def _incoming_invite(self, headers, body, addr):
        call_id = hget(headers, "call-id")
        dlg = Dialog(self, call_id, rand(), uri_of(hget(headers, "to")),
                     uri_of(hget(headers, "from")), uac=False)
        dlg.remote_tag = tag_of(hget(headers, "from"))
        dlg.remote_target = uri_of(hget(headers, "contact"))
        dlg.from_hdr = hget(headers, "from")
        dlg.invite_headers = headers
        dlg.remote_media = sdp_media(body)
        self.dialogs[call_id] = dlg
        self.inbox.put(dlg)
        log(f"telefono {self.user}: INVITE ricevuto da {dlg.from_hdr} ({dlg}, modo {self.mode})")
        mode = self.mode
        if mode == "busy":
            self.reply(headers, 486, "Busy Here", dlg=dlg, addr=addr)
            dlg.ended = True
            return
        if mode == "early":
            self.reply(headers, 183, "Session Progress", sdp=True, dlg=dlg, addr=addr)
            if dlg.remote_media:
                self.send_rtp(dlg.remote_media, self.early_seconds)
            threading.Timer(self.early_seconds + 0.5, self._answer, args=(dlg, addr)).start()
            return
        self.reply(headers, 180, "Ringing", dlg=dlg, addr=addr)
        if mode == "answer":
            threading.Timer(self.answer_after, self._answer, args=(dlg, addr)).start()

    def _answer(self, dlg, addr=PBX):
        if dlg.ended or dlg.answered:
            return
        dlg.answered = True
        self.reply(dlg.invite_headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)

    def sdp(self, direction="sendrecv"):
        return (f"v=0\r\no=ua 1 1 IN IP4 {self.host}\r\ns=-\r\nc=IN IP4 {self.host}\r\nt=0 0\r\n"
                f"m=audio {self.port + 1000} RTP/AVP 8\r\na=rtpmap:8 PCMA/8000\r\na={direction}\r\n")

    def reply(self, headers, code, reason, sdp=False, dlg=None, addr=PBX):
        lines = [f"SIP/2.0 {code} {reason}"]
        for via in hall(headers, "via"):
            lines.append(f"Via: {via}")
        lines.append(f"From: {hget(headers, 'from')}")
        to = hget(headers, "to")
        if dlg is not None and not tag_of(to):
            to = f"{to};tag={dlg.local_tag}"
        lines.append(f"To: {to}")
        lines.append(f"Call-ID: {hget(headers, 'call-id')}")
        lines.append(f"CSeq: {hget(headers, 'cseq')}")
        if dlg is not None:
            lines.append(f"Contact: <sip:{self.user}@{self.host}:{self.port}>")
        body = self.sdp() if sdp else ""
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body)}")
        self.send("\r\n".join(lines) + "\r\n\r\n" + body, addr)

    def _request(self, dlg, method, uri, extra=(), body="", ctype="application/sdp",
                 branch=None, cseq=None):
        branch = branch or "z9hG4bK" + rand()
        cseq = cseq if cseq is not None else dlg.cseq
        to = f"<{dlg.remote_uri}>" + (f";tag={dlg.remote_tag}" if dlg.remote_tag else "")
        lines = [f"{method} {uri} SIP/2.0",
                 f"Via: SIP/2.0/UDP {self.host}:{self.port};branch={branch};rport",
                 "Max-Forwards: 70",
                 f"From: <{dlg.local_uri}>;tag={dlg.local_tag}",
                 f"To: {to}",
                 f"Call-ID: {dlg.call_id}",
                 f"CSeq: {cseq} {method}",
                 f"Contact: <sip:{self.user}@{self.host}:{self.port}>"]
        lines += list(extra)
        if body:
            lines.append(f"Content-Type: {ctype}")
        lines.append(f"Content-Length: {len(body)}")
        key = (dlg.call_id, f"{cseq} {method}")
        with self.lock:
            q = self.responses.setdefault(key, queue.Queue())
        self.send("\r\n".join(lines) + "\r\n\r\n" + body)
        return q, branch

    def _final(self, q, timeout=10):
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                return None, None, None
            try:
                code, start, headers, body = q.get(timeout=left)
            except queue.Empty:
                return None, None, None
            if code >= 200:
                self.last_body = body
                return code, start, headers

    def call(self, exten, timeout=15, wait=True):
        """INVITE verso Asterisk. Con `wait`, aspetta la risposta finale e
        restituisce il dialogo (anche se rifiutato: `dlg.final`)."""
        dlg = Dialog(self, rand(16) + "@spike", rand(), f"sip:{self.number}@{self.host}",
                     f"sip:{exten}@127.0.0.1", uac=True)
        dlg.local_uri = f"sip:{self.number}@{self.host}"
        self.dialogs[dlg.call_id] = dlg
        uri = f"sip:{exten}@127.0.0.1:5060"
        dlg.t_invite = time.time()
        q, branch = self._request(dlg, "INVITE", uri, body=self.sdp())
        dlg.invite_q, dlg.invite_branch, dlg.invite_uri = q, branch, uri
        if wait:
            self.finish_call(dlg, timeout)
        return dlg

    def finish_call(self, dlg, timeout=15):
        code, start, headers = self._final(dlg.invite_q, timeout)
        if code is None:
            raise RuntimeError(f"{self.user} -> {dlg.remote_uri}: nessuna risposta finale")
        dlg.final = (code, start)
        dlg.t_final = time.time()
        dlg.remote_tag = tag_of(hget(headers, "to"))
        if code >= 300:
            self._request(dlg, "ACK", dlg.invite_uri, branch=dlg.invite_branch, cseq=1)
            dlg.ended = True
            log(f"telefono {self.user}: chiamata rifiutata: {start}")
            return dlg
        dlg.answered = True
        dlg.remote_target = uri_of(hget(headers, "contact"))
        dlg.remote_media = sdp_media(self.last_body)
        self._request(dlg, "ACK", dlg.remote_target, cseq=1)
        log(f"telefono {self.user}: chiamata confermata ({dlg}) {start}")
        return dlg

    def refer(self, dlg, refer_to):
        dlg.cseq += 1
        q, _ = self._request(dlg, "REFER", dlg.remote_target,
                             extra=[f"Refer-To: <{refer_to}>",
                                    f"Referred-By: <sip:{self.user}@{self.host}>"])
        code, _, _ = self._final(q)
        log(f"telefono {self.user}: REFER su {dlg} Refer-To <{refer_to}> -> {code}")
        return code

    def reinvite(self, dlg, direction):
        dlg.cseq += 1
        q, _ = self._request(dlg, "INVITE", dlg.remote_target, body=self.sdp(direction))
        code, _, _ = self._final(q)
        self._request(dlg, "ACK", dlg.remote_target, cseq=dlg.cseq)
        log(f"telefono {self.user}: re-INVITE {direction} su {dlg} -> {code}")
        return code

    def info_dtmf(self, dlg, digit):
        dlg.cseq += 1
        q, _ = self._request(dlg, "INFO", dlg.remote_target,
                             body=f"Signal={digit}\r\nDuration=250\r\n",
                             ctype="application/dtmf-relay")
        code, _, _ = self._final(q)
        log(f"telefono {self.user}: INFO {digit} -> {code}")
        return code

    def bye(self, dlg):
        if dlg.ended:
            return None
        dlg.cseq += 1
        q, _ = self._request(dlg, "BYE", dlg.remote_target)
        code, _, _ = self._final(q, 5)
        dlg.ended = True
        dlg.ended_by = "local"
        log(f"telefono {self.user}: BYE su {dlg} -> {code}")
        return code

    def cancel(self, dlg):
        lines = [f"CANCEL {dlg.invite_uri} SIP/2.0",
                 f"Via: SIP/2.0/UDP {self.host}:{self.port};branch={dlg.invite_branch};rport",
                 "Max-Forwards: 70",
                 f"From: <{dlg.local_uri}>;tag={dlg.local_tag}",
                 f"To: <{dlg.remote_uri}>",
                 f"Call-ID: {dlg.call_id}",
                 "CSeq: 1 CANCEL",
                 "Content-Length: 0"]
        self.send("\r\n".join(lines) + "\r\n\r\n")
        log(f"telefono {self.user}: CANCEL su {dlg}")

    def wait_incoming(self, timeout=10):
        try:
            return self.inbox.get(timeout=timeout)
        except queue.Empty:
            return None

    def wait_notify_final(self, dlg, timeout=10):
        deadline = time.time() + timeout
        while time.time() < deadline:
            for state, frag in dlg.notifies:
                if state and state.startswith("terminated"):
                    return frag
            time.sleep(0.1)
        return None

    def reset(self):
        self.dialogs.clear()
        self.rtp_from = {}
        self.early_seconds = 2.0
        self.mode = "answer"
        self.answer_after = 0.5
        while not self.inbox.empty():
            self.inbox.get()


A = Phone("acme-100", 5071)
B = Phone("acme-101", 5072)
C = Phone("acme-102", 5073)
T = Phone("acme-prov", 5074, host="127.0.0.2", number="0699887755")
PHONES = (A, B, C, T)
EXTERNAL = "0612345678"


# --------------------------------------------------- app yggdrasil-calls (driver)
# Il driver fa la parte del server della spec: sessioni del pezzo 4 (chi
# chiama in Stasis, bridge, gamba) e click-to-call (§7.1); i comandi (§8) li
# chiamano le prove una alla volta, con `manual` acceso: durante un comando
# la fine di un canale non chiude la chiamata.
APP = {"tone": True}   # ripiego di V2: tono sul lato risposto
TONES = {}         # gamba che squilla -> (canale col tono, playback)
OWN = {}           # id di un canale del server -> sessione
UP = set()         # canali passati a Up
LOCK = threading.RLock()


class Session:
    def __init__(self, uid, kind):
        self.uid = uid
        self.kind = kind                    # phone | c2c
        self.bridge = f"ygg-call-{uid}"
        self.hold = f"ygg-hold-{uid}"
        self.hold_made = False
        self.leg = f"ygg-leg-{uid}"
        self.sides = [uid, self.leg]        # lato di chi chiama, lato della gamba
        self.state = "guarding" if kind == "phone" else "c2c_ring"
        self.manual = False
        self.held = None
        self.consult = None
        self.j = 0
        self.to = None
        self.ext = None
        self.result = None
        self.gone = set()
        self.t_stasis = None


def bind(s, cid):
    with LOCK:
        OWN[cid] = s


def add_channel(bridge, cid):
    """`addChannel` riprovato sul 422: la gamba appena creata può non essere
    ancora in Stasis (come il runner del pezzo 4)."""
    for i in range(20):
        status, _ = ari("POST", f"/bridges/{bridge}/addChannel", channel=cid)
        if status != 422:
            log(f"ARI addChannel {bridge} {cid} -> {status} (tentativo {i + 1})")
            return status
        time.sleep(0.05)
    log(f"ARI addChannel {bridge} {cid} -> 422 dopo 20 tentativi")
    return 422


def marker(source, **variables):
    status, data = ari_log("POST", f"/events/user/YggStep", _body={"variables": variables},
                           application=ARI_APP, source=f"channel:{source}")
    return status


def calls_handler(ev):
    kind = ev["type"]
    ch = ev.get("channel") or {}
    cid = ch.get("id")
    if kind == "StasisStart":
        args = ev.get("args", [])
        if "replace_channel" in ev:
            rid = ev["replace_channel"]["id"]
            with LOCK:
                s = OWN.get(rid)
                if s:
                    OWN[cid] = s
                    log(f"app: {cid} sostituisce {rid} nella sessione {s.uid}")
            return
        if args[:1] == ["leg"]:
            return
        if args[:1] == ["c2c"]:
            threading.Thread(target=c2c_answered, args=(cid,), daemon=True).start()
            return
        if len(args) == 2 and args[0] == "dial":
            threading.Thread(target=start_session, args=(ch, args[1]), daemon=True).start()
            return
        log(f"app: argomenti sconosciuti {args}: continue")
        ari_log("POST", f"/channels/{cid}/continue")
    elif kind == "Dial" and ev.get("dialstatus") in ("PROGRESS", "ANSWER"):
        peer = (ev.get("peer") or {}).get("id")
        if peer in TONES:
            threading.Thread(target=tone_stop, args=(peer,), daemon=True).start()
    elif kind == "ChannelStateChange" and ch.get("state") == "Up":
        UP.add(cid)
        with LOCK:
            s = OWN.get(cid)
            go = s is not None and cid == s.leg and s.state == "ringing"
            if go:
                s.state = "talking"
        if go:
            if s.kind == "phone":
                ari_log("POST", f"/channels/{s.sides[0]}/answer")
            log(f"app: sessione {s.uid} in conversazione")
    elif kind in ("ChannelDestroyed", "StasisEnd"):
        threading.Thread(target=on_gone, args=(cid, kind), daemon=True).start()


def start_session(ch, slug):
    cid = ch["id"]
    status, _ = ari_log("POST", f"/channels/{cid}/variable", variable="TIMEOUT(absolute)", value="0")
    if status != 204:
        return
    s = Session(cid, "phone")
    bind(s, cid)
    bind(s, s.leg)
    s.state = "bridging"
    ari_log("POST", "/bridges", type="mixing", bridgeId=s.bridge)
    add_channel(s.bridge, cid)
    st, _ = ari_log("POST", "/channels/create",
                    endpoint=f"Local/{s.uid}@tenant-{slug}-sys_dleg/n",
                    app=CALLS_APP, appArgs=f"leg,{slug}",
                    channelId=s.leg, otherChannelId=f"{s.leg}-2", originator=cid)
    if st != 200:
        ari_log("DELETE", f"/bridges/{s.bridge}")
        ari_log("POST", f"/channels/{cid}/continue")
        return
    add_channel(s.bridge, s.leg)
    s.state = "ringing"
    ari_log("POST", f"/channels/{s.leg}/dial", caller=cid)


def start_c2c(ext, to, timeout=30, formats="alaw,ulaw"):
    """§7.1 passi 2 e 3: originate della gamba d'anello e marcatore."""
    k = "".join(random.choice("0123456789abcdef") for _ in range(16))
    uid = f"ygg-c2c-{k}"
    s = Session(uid, "c2c")
    s.to, s.ext = to, ext
    bind(s, uid)
    bind(s, f"{uid}-2")
    bind(s, s.leg)
    extra = {"formats": formats} if formats else {}
    st, data = ari_log("POST", "/channels", _body={"variables": {"_YGG_C2C_TO": to}}, **extra,
                       endpoint=f"Local/{ext}@tenant-{SLUG}-sys_c2cring/n",
                       app=CALLS_APP, appArgs=f"c2c,{SLUG}", channelId=uid,
                       otherChannelId=f"{uid}-2", callerId=to, timeout=str(timeout))
    s.originate = (st, data)
    s.marker_status = marker(uid, kind="click_to_call", extension=ext)
    return s


def c2c_answered(cid):
    """§7.1 passo 5: l'interno risponde, il `;1` entra in Stasis."""
    with LOCK:
        s = OWN.get(cid)
    if s is None:
        log(f"app: c2c senza sessione {cid}: hangup")
        ari_log("DELETE", f"/channels/{cid}")
        return
    s.t_stasis = time.time()
    s.state = "bridging"
    ari_log("POST", "/bridges", type="mixing", bridgeId=s.bridge)
    add_channel(s.bridge, cid)
    st, _ = ari_log("POST", "/channels/create",
                    endpoint=f"Local/{s.to}@tenant-{SLUG}-sys_cmdas_{s.ext}/n",
                    app=CALLS_APP, appArgs=f"leg,{SLUG}",
                    channelId=s.leg, otherChannelId=f"{s.leg}-2", originator=cid)
    if st != 200:
        ari_log("DELETE", f"/channels/{cid}")
        ari_log("DELETE", f"/bridges/{s.bridge}")
        s.state = "done"
        return
    add_channel(s.bridge, s.leg)
    s.state = "ringing"
    # Il tono parte prima del dial: un 183 immediato ferma il tono solo se
    # il tono c'è già quando arriva il PROGRESS.
    tone_start(cid, s.leg)
    ari_log("POST", f"/channels/{s.leg}/dial", caller=cid)


def close_session(s):
    for bridge in (s.bridge, s.hold):
        members = bridge_members(bridge) or []
        for other in members:
            ari_log("DELETE", f"/channels/{other}", reason="normal")
        if members or bridge == s.bridge or s.hold_made:
            ari_log("DELETE", f"/bridges/{bridge}")
    log(f"app: sessione {s.uid} chiusa")


RING_TONE = "425/1000,0/4000"   # squillo italiano (indications.conf di Asterisk, zona it)


def tone_start(chan, ringing):
    """Ripiego di V2: tono sul canale `chan` (risposto) finché la gamba
    `ringing` non manda PROGRESS o ANSWER o non sparisce."""
    if not APP["tone"]:
        return
    st, data = ari_log("POST", f"/channels/{chan}/play", media=f"tone:{RING_TONE}")
    if st == 201 and isinstance(data, dict):
        TONES[ringing] = (chan, data["id"])


def tone_stop(ringing):
    item = TONES.pop(ringing, None)
    if item:
        ari_log("DELETE", f"/playbacks/{item[1]}")


def on_gone(cid, kind):
    tone_stop(cid)
    with LOCK:
        s = OWN.get(cid)
        if s is None:
            return
        s.gone.add(cid)
        if s.manual or s.state == "done":
            return
        state = s.state
        if s.kind == "c2c" and state == "c2c_ring" and cid in (s.uid, f"{s.uid}-2"):
            s.state = "done"
            log(f"app: click-to-call {s.uid} finito senza risposta dell'interno ({kind})")
            return
        if state == "ringing" and cid == s.leg:
            s.state = "done"
        elif state in ("bridging", "ringing") and cid == s.sides[0]:
            s.state = "done"
        elif state != "talking":
            return
    if state == "ringing" and cid == s.leg:
        if s.kind == "c2c":
            # §7.1 passo 8: nessun continue, si chiude il ;1 (cioè l'interno).
            ari_log("DELETE", f"/channels/{s.uid}", reason="normal")
            ari_log("DELETE", f"/bridges/{s.bridge}")
            return
        ari_log("POST", f"/bridges/{s.bridge}/removeChannel", channel=s.sides[0])
        ari_log("DELETE", f"/bridges/{s.bridge}")
        st, raw = chan_var(s.sides[0], "SHARED(YGG_SC_RESULT)")
        s.result = raw
        status, cause = ("CHANUNAVAIL", "0")
        if raw and "," in raw:
            status, cause = raw.split(",", 1)
        ari_log("POST", f"/channels/{s.sides[0]}/variable", variable="DIALSTATUS", value=status)
        ari_log("POST", f"/channels/{s.sides[0]}/variable", variable="YGG_DIALCAUSE", value=cause)
        ari_log("POST", f"/channels/{s.sides[0]}/variable", variable="YGG_SC_HANDLED", value="1")
        ari_log("POST", f"/channels/{s.sides[0]}/continue")
        return
    if state in ("bridging", "ringing") and cid == s.sides[0]:
        ari_log("DELETE", f"/channels/{s.leg}", reason="normal")
        ari_log("DELETE", f"/bridges/{s.bridge}")
        return
    time.sleep(0.5)
    members = bridge_members(s.bridge)
    with LOCK:
        if s.manual or members is None or len(members) > 1 or s.state != "talking":
            return
        s.state = "done"
    close_session(s)


# ---------------------------------------------------------------- comandi (§8)
def ensure_hold_bridge(s):
    if not s.hold_made:
        ari_log("POST", "/bridges", type="holding", bridgeId=s.hold)
        s.hold_made = True


def cmd_hold(s, actor, party):
    """§8.2: il lato opposto ad `actor` va nel bridge d'attesa con la musica."""
    s.manual = True
    t = s.sides[1 - actor]
    ensure_hold_bridge(s)
    r1, _ = ari_log("POST", f"/bridges/{s.bridge}/removeChannel", channel=t)
    r2 = add_channel(s.hold, t)
    r3, _ = ari_log("POST", f"/bridges/{s.hold}/moh")
    s.held = t
    r4 = marker(s.sides[actor], kind="api_hold", party=party)
    s.manual = False
    return (r1, r2, r3, r4)


def back_from_hold(s):
    t = s.held
    # La musica si ferma prima di togliere T: con il bridge d'attesa vuoto
    # Asterisk l'ha già fermata e DELETE …/moh risponde 409.
    r3, _ = ari_log("DELETE", f"/bridges/{s.hold}/moh")
    r1, _ = ari_log("POST", f"/bridges/{s.hold}/removeChannel", channel=t)
    r2 = add_channel(s.bridge, t)
    s.held = None
    return (r1, r2, r3)


def cmd_resume(s, actor, party):
    s.manual = True
    rs = back_from_hold(s)
    r4 = marker(s.sides[actor], kind="api_resume", party=party)
    s.manual = False
    return rs + (r4,)


def new_consult(s, to, context_kind, ext, originator):
    s.j += 1
    cns = f"ygg-cns-{s.uid}-{s.j}"
    bind(s, cns)
    bind(s, f"{cns}-2")
    st, _ = ari_log("POST", "/channels/create",
                    endpoint=f"Local/{to}@tenant-{SLUG}-sys_{context_kind}_{ext}/n",
                    app=CALLS_APP, appArgs=f"leg,{SLUG}",
                    channelId=cns, otherChannelId=f"{cns}-2", originator=originator)
    return cns, st


def cmd_blind(s, actor, to, ext):
    """§8.3: chiude il lato di `actor`, nuova gamba verso `to` per conto di
    `ext` con chiamante il lato opposto."""
    s.manual = True
    t = s.sides[1 - actor]
    leaving = s.sides[actor]
    r1, _ = ari_log("DELETE", f"/channels/{leaving}", reason="normal")
    cns, r2 = new_consult(s, to, "cmdtr", ext, t)
    r3 = add_channel(s.bridge, cns)
    if s.held == t:
        back_from_hold(s)
    tone_start(t, cns)
    r4, _ = ari_log("POST", f"/channels/{cns}/dial", caller=t)
    s.sides[actor] = cns
    r5 = marker(t, kind="api_transfer", **{"from": ext}, mode="blind")
    s.manual = False
    return cns, (r1, r2, r3, r4, r5)


def cmd_attended(s, actor, to, ext):
    """§8.4 passo 1: attesa dell'altro lato, consultazione accanto ad `actor`."""
    cmd_hold(s, actor, ext)
    s.manual = True
    me = s.sides[actor]
    cns, r1 = new_consult(s, to, "cmdas", ext, me)
    r2 = add_channel(s.bridge, cns)
    tone_start(me, cns)
    r3, _ = ari_log("POST", f"/channels/{cns}/dial", caller=me)
    s.consult = cns
    s.manual = False
    return cns, (r1, r2, r3)


def cmd_complete(s, actor, ext):
    """§8.4 passo 2: chiude `actor`, riporta l'altro lato con la consultazione."""
    s.manual = True
    t = s.held
    r1, _ = ari_log("DELETE", f"/channels/{s.sides[actor]}", reason="normal")
    rs = back_from_hold(s)
    s.sides[actor] = s.consult
    s.consult = None
    r2 = marker(t, kind="api_resume", party=ext)
    r3 = marker(t, kind="api_transfer", **{"from": ext}, mode="attended")
    s.manual = False
    return (r1,) + rs + (r2, r3)


def cmd_cancel(s, actor, ext):
    """§8.4 passo 3: chiude la consultazione e riporta l'altro lato."""
    s.manual = True
    tone_stop(s.consult)
    r1, _ = ari_log("DELETE", f"/channels/{s.consult}", reason="normal")
    s.consult = None
    rs = back_from_hold(s)
    r2 = marker(s.sides[actor], kind="api_resume", party=ext)
    s.manual = False
    return (r1,) + rs + (r2,)


CALLS = Events(CALLS_APP, calls_handler)
REC = Events(ARI_APP, None, subscribe_all=True, quiet=True)


def cleanup():
    for cid in channels():
        ari("DELETE", f"/channels/{cid}")
    deadline = time.time() + 10
    while channels() and time.time() < deadline:
        time.sleep(0.2)
    _, bridges = ari("GET", "/bridges")
    for b in bridges if isinstance(bridges, list) else []:
        ari("DELETE", f"/bridges/{b['id']}")
    for p in PHONES:
        p.reset()
    with LOCK:
        OWN.clear()
        UP.clear()
        TONES.clear()
    APP["tone"] = True
    time.sleep(0.5)


# --------------------------------------------------------------- verifiche
RESULTS = []
CURRENT = {"name": "?"}


def check(desc, cond, detail=""):
    ok = bool(cond)
    RESULTS.append((CURRENT["name"], desc, ok))
    log(f"{'PASS' if ok else 'FAIL'} {CURRENT['name']}: {desc}" + (f" ({detail})" if detail else ""))
    return ok


def note(desc, detail):
    """Fatto osservato senza esito atteso (si annota e basta)."""
    RESULTS.append((CURRENT["name"], f"NOTA {desc}: {detail}", True))
    log(f"NOTA {CURRENT['name']}: {desc}: {detail}")


def wait_until(pred, seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if pred():
            return True
        time.sleep(0.05)
    return pred()


def by_prefix(prefix):
    return [c for c in channels().values() if c["name"].startswith(prefix)]


def session_of(cid_pred, timeout=6):
    found = []

    def look():
        with LOCK:
            for s in OWN.values():
                if cid_pred(s):
                    found.append(s)
                    return True
        return False
    wait_until(look, timeout)
    return found[0] if found else None


def phone_call(exten, callee):
    """Chiamata del pezzo 4 da A a `exten`, risposta da `callee`."""
    a = A.call(exten, wait=False)
    d = callee.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    s = session_of(lambda s: s.kind == "phone" and s.state == "talking")
    time.sleep(0.5)
    return a, d, s


def heard(rx, tx, tx_dlg, seconds=2.0):
    """Pacchetti con la voce di `tx` ricevuti da `rx` mentre `tx` parla."""
    before = rx.heard(tx)
    if tx_dlg is not None and tx_dlg.remote_media:
        tx.send_rtp(tx_dlg.remote_media, seconds)
    time.sleep(seconds + 0.3)
    return rx.heard(tx) - before


def any_rtp(rx, seconds=2.0):
    return rx.rtp_in(seconds)


def user_events(mark):
    return [e for e in REC.since(mark) if e["type"] == "ChannelUserevent"
            and e.get("eventname") == "YggStep"]


def bridgepeer(cid):
    return chan_var(cid, "BRIDGEPEER")


def twin2(name):
    """`;2` gemello di un `Local/…;1` cercato per nome in GET /channels."""
    want = name[:-2] + ";2"
    return next((c for c in channels().values() if c["name"] == want), None)


def resolve(cid, steps=4):
    """Risoluzione della parte di un lato (§6.1, regola 5): catena di
    `BRIDGEPEER` dai `;2` gemelli, al più `steps` passi."""
    chain = []
    chans = channels()
    name = chans.get(cid, {}).get("name", "")
    for _ in range(steps):
        chain.append(name)
        if not name.startswith("Local/") or "mob_" in name:
            return name, chain
        twin = twin2(name)
        if twin is None:
            return None, chain
        _, peer = bridgepeer(twin["id"])
        if not peer:
            return "", chain
        name = peer
    return None, chain


# --------------------------------------------------------------- prove
def v1_originate():
    log("=== v1: originate della gamba d'anello (Local verso l'app)")
    mark, rmark = CALLS.mark(), REC.mark()
    A.answer_after = 2.0
    B.mode = "ring"
    s = start_c2c("100", "101")
    check("POST /channels (originate) -> 200", s.originate[0] == 200, str(s.originate[0]))
    a = A.wait_incoming(timeout=5)
    t_invite = time.time()
    check("il telefono dell'interno squilla", a is not None)
    check("il telefono vede callerId = D nel From", a is not None and "sip:101@" in (a.from_hdr or ""),
          a and a.from_hdr)
    chans = channels()
    ring1, ring2 = chans.get(s.uid), chans.get(f"{s.uid}-2")
    check("id ygg-c2c-{k} e ygg-c2c-{k}-2", ring1 is not None and ring2 is not None,
          str([c["name"] for c in chans.values()]))
    note("nome del ;1", ring1 and ring1["name"])
    note("caller e connected del ;1", ring1 and (ring1["caller"], ring1["connected"]))
    note("caller e connected del ;2", ring2 and (ring2["caller"], ring2["connected"]))
    _, to2 = chan_var(f"{s.uid}-2", "YGG_C2C_TO")
    _, to1 = chan_var(s.uid, "YGG_C2C_TO")
    check("il ;2 legge YGG_C2C_TO", to2 == "101", repr(to2))
    note("YGG_C2C_TO sul ;1", repr(to1))
    lids = {c["name"]: c["channelvars"].get("CHANNEL(linkedid)") for c in chans.values()}
    check("linkedid = channelId su ;1, ;2 e telefono dell'interno",
          set(lids.values()) == {s.uid}, str(lids))
    early = CALLS.wait(lambda e: e["type"] == "StasisStart" and e["channel"]["id"] == s.uid,
                       mark=mark, timeout=0.5)
    check("nessun StasisStart del ;1 prima della risposta", early is None)
    st = CALLS.wait(lambda e: e["type"] == "StasisStart" and e["channel"]["id"] == s.uid,
                    mark=mark, timeout=6)
    wait_until(lambda: s.t_stasis is not None, 2)
    check("StasisStart del ;1 con args c2c,acme dopo la risposta",
          st is not None and st.get("args") == ["c2c", "acme"] and a.answered
          and s.t_stasis and s.t_stasis - t_invite >= 1.8,
          f"args={st and st.get('args')} dopo {(s.t_stasis or 0) - t_invite:.1f} s")
    note("stato del ;1 nello StasisStart", st and st["channel"]["state"])
    wait_until(lambda: s.state == "ringing", 3)
    b = B.wait_incoming(timeout=5)
    check("la gamba verso D squilla (B)", b is not None)
    leg = channels().get(s.leg)
    check("linkedid della gamba verso D = ygg-c2c-{k}",
          leg and leg["channelvars"].get("CHANNEL(linkedid)") == s.uid, leg and leg["channelvars"])
    check("From verso D con l'identità dell'interno (sys_cmdas)",
          b is not None and "Mario" in (b.from_hdr or "") and "sip:100@" in (b.from_hdr or ""),
          b and b.from_hdr)
    A.bye(a)
    time.sleep(1.5)
    check("riaggancio dell'interno: la sessione chiude la gamba, nessun canale rimasto",
          not channels(), str([c["name"] for c in channels().values()]))
    cleanup()

    log("=== v1b: l'interno non risponde entro 30 s")
    mark = CALLS.mark()
    A.mode = "ring"
    t0 = time.time()
    s = start_c2c("100", EXTERNAL)
    a = A.wait_incoming(timeout=5)
    gone = CALLS.wait(lambda e: e["type"] == "ChannelDestroyed" and e["channel"]["id"] == s.uid,
                      mark=mark, timeout=40)
    dt = time.time() - t0
    check("ChannelDestroyed del ;1 consegnato all'app", gone is not None,
          f"dopo {dt:.1f} s causa {gone and gone.get('cause')} {gone and gone.get('cause_txt')}")
    check("circa 30 s di squillo", 28 <= dt <= 34, f"{dt:.1f} s")
    st = [e for e in CALLS.since(mark) if e["type"] == "StasisStart"]
    check("nessun StasisStart", not st)
    kinds = sorted({e["type"] for e in CALLS.since(mark)})
    note("eventi dell'app per il ;1", str(kinds))
    time.sleep(0.5)
    check("il telefono riceve CANCEL", a is not None and a.ended, a and a.ended_by)
    check("nessun canale rimasto", not channels(), str([c["name"] for c in channels().values()]))
    cleanup()


def v4_user_event():
    log("=== v4: evento utente ARI YggStep")
    a, b, s = phone_call("101", B)
    check("chiamata del pezzo 4 in conversazione", s is not None)
    rmark, cmark = REC.mark(), CALLS.mark()
    st = marker(s.sides[0], kind="api_hold", party="101")
    check("POST /events/user/YggStep -> 204", st == 204, str(st))
    ev = REC.wait(lambda e: e["type"] == "ChannelUserevent", mark=rmark, timeout=3)
    check("ChannelUserevent sul WebSocket subscribeAll di yggdrasil", ev is not None)
    if ev:
        note("evento grezzo", json.dumps({k: v for k, v in ev.items() if k != "_t"}))
        check("eventname YggStep", ev.get("eventname") == "YggStep", ev.get("eventname"))
        check("variabili in userevent, con eventname come UserEvent() del dialplan",
              ev.get("userevent") == {"eventname": "YggStep", "kind": "api_hold", "party": "101"},
              json.dumps(ev.get("userevent")))
        check("istantanea del canale con il linkedid",
              ev["channel"]["id"] == s.sides[0]
              and ev["channel"]["channelvars"].get("CHANNEL(linkedid)") == s.uid,
              json.dumps(ev["channel"].get("channelvars")))
    time.sleep(0.5)
    other = [e for e in CALLS.since(cmark) if e["type"] == "ChannelUserevent"]
    note("ChannelUserevent anche all'app yggdrasil-calls", str(len(other)))
    st = marker("nessuno", kind="api_hold", party="101")
    note("source di un canale inesistente", str(st))
    # La gamba ;1 come source (lato che resta dopo un cieco di chi chiama).
    rmark = REC.mark()
    st = marker(s.leg, kind="api_resume", party="100")
    ev = REC.wait(lambda e: e["type"] == "ChannelUserevent", mark=rmark, timeout=3)
    check("source = ;1 della gamba: evento con il linkedid della chiamata",
          st == 204 and ev and ev["channel"]["channelvars"].get("CHANNEL(linkedid)") == s.uid,
          f"{st} {ev and ev['channel']['channelvars']}")
    A.bye(a)
    time.sleep(1)
    cleanup()


def v5_bridgepeer():
    log("=== v5: BRIDGEPEER del ;2 della gamba")
    # interno
    B.answer_after = 2.0
    a = A.call("101", wait=False)
    s = session_of(lambda s: s.kind == "phone" and s.state == "ringing")
    time.sleep(0.5)
    _, ringing = bridgepeer(f"{s.leg}-2") if s else (0, None)
    _, ringing1 = bridgepeer(s.leg) if s else (0, None)
    note("interno: BRIDGEPEER del ;2 mentre squilla (atteso vuoto)", repr(ringing))
    check("interno: mentre squilla il ;2 ha il BRIDGEPEER del ;1 (copiato dal Local alla chiamata)",
          ringing and ringing == ringing1 and ringing.startswith("PJSIP/acme-100-"),
          f"{ringing!r} / ;1 {ringing1!r}")
    A.finish_call(a, 10)
    time.sleep(0.5)
    _, peer = bridgepeer(f"{s.leg}-2")
    check("interno: BRIDGEPEER = PJSIP/acme-101-…", (peer or "").startswith("PJSIP/acme-101-"), repr(peer))
    who, chain = resolve(s.leg)
    check("interno: risoluzione dal ;1 della gamba", (who or "").startswith("PJSIP/acme-101-"), str(chain))
    _, peer1 = bridgepeer(s.leg)
    note("BRIDGEPEER del ;1 (nel bridge del server)", repr(peer1))
    _, peer_a = bridgepeer(s.sides[0])
    note("BRIDGEPEER di chi chiama (nel bridge del server)", repr(peer_a))
    A.bye(a)
    time.sleep(1)
    cleanup()
    # dopo un REFER cieco del chiamato: il ;2 rifà il dialplan e chiama C
    C.answer_after = 3.0
    a, b, s = phone_call("101", B)
    code = B.refer(b, "sip:102@127.0.0.1:5060")
    c = C.wait_incoming(timeout=5)
    B.bye(b)
    time.sleep(0.5)
    _, peer = bridgepeer(f"{s.leg}-2")
    names = {ch["name"] for ch in channels().values()}
    note("REFER del chiamato, C squilla: BRIDGEPEER del ;2", f"{peer!r} (canale vivo: {peer in names})")
    check("REFER, C squilla: BRIDGEPEER del ;2 non è un canale vivo (B è uscito) o è vuoto",
          not peer or peer not in names, repr(peer))
    wait_until(lambda: c is not None and c.answered, 5)
    time.sleep(0.5)
    _, peer = bridgepeer(f"{s.leg}-2")
    check("REFER, C risponde: BRIDGEPEER del ;2 = PJSIP/acme-102-…",
          (peer or "").startswith("PJSIP/acme-102-"), f"REFER {code}, {peer!r}")
    A.bye(a)
    time.sleep(1)
    cleanup()
    # ring group
    C.mode = "ring"
    B.answer_after = 1.5
    a = A.call("600", wait=False)
    s = session_of(lambda s: s.kind == "phone" and s.state == "ringing")
    A.finish_call(a, 10)
    time.sleep(0.5)
    _, peer = bridgepeer(f"{s.leg}-2")
    check("ring group: BRIDGEPEER = Local/m…@tenant-acme-rg_commerciale-…;1",
          (peer or "").startswith("Local/m") and "rg_commerciale" in peer and peer.endswith(";1"),
          repr(peer))
    who, chain = resolve(s.leg)
    check("ring group: catena fino a PJSIP/acme-101 in al più 4 passi",
          (who or "").startswith("PJSIP/acme-101-"), " -> ".join(chain))
    A.bye(a)
    time.sleep(1)
    cleanup()
    # cellulare dell'interno 101 (Local verso mob_101, risponde il trunk)
    B.mode = "ring"
    T.answer_after = 1.0
    a = A.call("610", wait=False)
    s = session_of(lambda s: s.kind == "phone" and s.state == "ringing")
    A.finish_call(a, 10)
    time.sleep(0.5)
    _, peer = bridgepeer(f"{s.leg}-2")
    check("cellulare: BRIDGEPEER = Local/…@tenant-acme-mob_101-…;1",
          "@tenant-acme-mob_101-" in (peer or "") and peer.endswith(";1"), repr(peer))
    who, chain = resolve(s.leg)
    check("cellulare: regola 4 (mob_101) al secondo passo", "mob_101" in (who or ""), " -> ".join(chain))
    A.bye(a)
    time.sleep(1)
    cleanup()
    # click-to-call: il ;2 della gamba d'anello
    s = start_c2c("100", "101")
    A.wait_incoming(timeout=5)
    wait_until(lambda: s.state == "talking", 8)
    _, peer = bridgepeer(f"{s.uid}-2")
    check("click-to-call: BRIDGEPEER del ;2 d'anello = PJSIP/acme-100-…",
          (peer or "").startswith("PJSIP/acme-100-"), repr(peer))
    _, peer = bridgepeer(f"{s.leg}-2")
    check("click-to-call: BRIDGEPEER del ;2 verso D = PJSIP/acme-101-…",
          (peer or "").startswith("PJSIP/acme-101-"), repr(peer))
    ari_log("DELETE", f"/channels/{s.uid}")
    time.sleep(1.5)
    cleanup()


def v8_route():
    log("=== v8: DIALPLAN_EXISTS con include e pattern, Hangup(1) del ;2 d'anello")
    cases = [("100", EXTERNAL, True, "rotta _0X. della classe (include tenant-acme)"),
             ("100", "102", True, "interno (include di sys_internal)"),
             ("100", "999", False, "numero senza strada"),
             ("101", EXTERNAL, False, "classe senza rotte in uscita (cos_interni)"),
             ("100", "abc", False, "vuoto dopo FILTER")]
    for ext, to, routed, desc in cases:
        mark = CALLS.mark()
        phone = A if ext == "100" else B
        phone.mode = "ring"
        s = start_c2c(ext, to)
        got = phone.wait_incoming(timeout=3)
        if routed:
            check(f"{desc}: il telefono di {ext} squilla", got is not None)
            ari_log("DELETE", f"/channels/{s.uid}")
        else:
            gone = CALLS.wait(lambda e: e["type"] == "ChannelDestroyed" and e["channel"]["id"] == s.uid,
                              mark=mark, timeout=3)
            check(f"{desc}: nessuno squillo, il ;1 sparisce", got is None and gone is not None,
                  f"causa {gone and gone.get('cause')} {gone and gone.get('cause_txt')}")
            note(f"{desc}: originate e marcatore", f"{s.originate[0]} / {s.marker_status}")
        time.sleep(1)
        cleanup()


def play_tone(cid, tone):
    st, data = ari_log("POST", f"/channels/{cid}/play", media=f"tone:{tone}")
    return st, (data.get("id") if isinstance(data, dict) else None)


def v2_ringback():
    log("=== v2: tono di chiamata verso il lato già risposto")
    # click-to-call verso un interno che squilla (180)
    B.mode = "ring"
    APP["tone"] = False
    s = start_c2c("100", "101")
    a = A.wait_incoming(timeout=5)
    wait_until(lambda: s.state == "ringing", 8)
    B.wait_incoming(timeout=5)
    time.sleep(0.5)
    show_state("click-to-call, D squilla")
    n = any_rtp(A, 2.0)
    check("V2 IRREALIZZABILE: nessun tono di Asterisk ad A mentre D squilla (< 5 pacchetti in 2 s)",
          n < 5, f"{n}; il prodotto non ha indications.conf")
    # ripiego: il server suona il tono sul canale del lato risposto (il ;1 d'anello)
    for tone in ("ring", RING_TONE):
        st, pid = play_tone(s.uid, tone)
        time.sleep(0.3)
        n = any_rtp(A, 2.0)
        if tone == "ring":
            check("tone:ring senza indications.conf: 201 ma nessun tono (< 5 pacchetti in 2 s)",
                  st == 201 and n < 5, f"{st} {n}")
        else:
            check(f"ripiego tone:{tone} sul ;1 d'anello: {st}, A riceve il tono (> 50 in 2 s)",
                  st == 201 and n > 50, f"{st} {n}")
        if pid:
            st, _ = ari_log("DELETE", f"/playbacks/{pid}")
        time.sleep(0.5)
    A.bye(a)
    time.sleep(1)
    cleanup()

    # click-to-call verso il trunk con 183 e audio: il tono si ferma al PROGRESS
    T.mode = "early"
    T.early_seconds = 4.0
    mark = CALLS.mark()
    APP["tone"] = False
    s = start_c2c("100", EXTERNAL, formats=None)
    a = A.wait_incoming(timeout=5)
    wait_until(lambda: s.state == "ringing", 8)
    st, pid = play_tone(s.uid, RING_TONE)
    t = T.wait_incoming(timeout=5)
    prog = CALLS.wait(lambda e: e["type"] == "Dial" and e.get("peer", {}).get("id") == s.leg
                      and e.get("dialstatus") == "PROGRESS", mark=mark, timeout=3)
    check("evento Dial PROGRESS della gamba sul WebSocket dell'app (il 183)", prog is not None,
          str(sorted({e.get('dialstatus') for e in CALLS.since(mark) if e['type'] == 'Dial'})))
    if pid:
        ari_log("DELETE", f"/playbacks/{pid}")
    time.sleep(0.3)
    before, total = A.heard(T), A.rtp_packets
    time.sleep(1.5)
    n, m = A.heard(T) - before, A.rtp_packets - total
    check("click-to-call: dopo lo stop del tono A sente l'audio del 183 (> 40 pacchetti in 1,5 s)",
          n > 40, f"voce di T {n}, pacchetti {m}")
    note("voce di T ad A durante il 183: intatta / attenuata di 6 dB",
         f"{A.heard_exact(T)} / {A.rtp_from.get(half(T.tag), 0)}")
    wait_until(lambda: s.state == "talking", 5)
    time.sleep(0.5)
    ea, ha = A.heard_exact(T), A.rtp_from.get(half(T.tag), 0)
    et, ht = T.heard_exact(A), T.rtp_from.get(half(A.tag), 0)
    n1 = heard(A, T, t)
    n2 = heard(T, A, a)
    note("dopo la risposta, voce intatta / attenuata",
         f"T->A {A.heard_exact(T) - ea} / {A.rtp_from.get(half(T.tag), 0) - ha}, "
         f"A->T {T.heard_exact(A) - et} / {T.rtp_from.get(half(A.tag), 0) - ht}")
    check("click-to-call verso il trunk: audio nei due sensi dopo la risposta",
          n1 > 40 and n2 > 40, f"T->A {n1}, A->T {n2}")
    _, fmt = chan_var(s.uid, "CHANNEL(audionativeformat)")
    note("formato del ;1 d'anello senza formats", repr(fmt))
    A.bye(a)
    time.sleep(1)
    cleanup()
    # la stessa chiamata con formats=alaw nell'originate
    s = start_c2c("100", EXTERNAL, formats="alaw")
    a = A.wait_incoming(timeout=5)
    t = T.wait_incoming(timeout=8)
    wait_until(lambda: s.state == "talking", 6)
    time.sleep(0.5)
    _, fmt = chan_var(s.uid, "CHANNEL(audionativeformat)")
    n1 = heard(A, T, t)
    n2 = heard(T, A, a)
    note("formats=alaw: formato del ;1 e voce intatta T->A / A->T",
         f"{fmt!r} {A.heard_exact(T)} / {T.heard_exact(A)} (con attenuata {n1} / {n2})")
    A.bye(a)
    time.sleep(1)
    cleanup()

    # cieco del chiamato: T = chi chiama (PJSIP nel bridge), destinazione che squilla
    C.answer_after = 4.0
    APP["tone"] = False
    a, b, s = phone_call("101", B)
    mark = CALLS.mark()
    cns, rs = cmd_blind(s, 1, "102", "101")
    c = C.wait_incoming(timeout=5)
    time.sleep(0.3)
    n = any_rtp(A, 1.5)
    check("V2 IRREALIZZABILE: nessun tono di Asterisk a T (chi chiama) mentre la destinazione squilla",
          n < 5, str(n))
    check("cieco: il ;1 di chi trasferisce è chiuso, B riceve BYE", b.ended, b.ended_by)
    st, pid = play_tone(s.sides[0], RING_TONE)
    time.sleep(0.3)
    n = any_rtp(A, 1.5)
    check(f"ripiego tone:{RING_TONE} su T (chi chiama, nel bridge): A riceve il tono (> 40 in 1,5 s)",
          st == 201 and n > 40, f"{st} {n}")
    ans = CALLS.wait(lambda e: e["type"] == "Dial" and e.get("peer", {}).get("id") == cns
                     and e.get("dialstatus") == "ANSWER", mark=mark, timeout=5)
    check("evento Dial ANSWER della consultazione", ans is not None)
    if pid:
        st, _ = ari_log("DELETE", f"/playbacks/{pid}")
        check("stop del tono alla risposta: 204", st == 204, str(st))
    time.sleep(0.5)
    n1 = heard(C, A, a)
    n2 = heard(A, C, c)
    check("dopo lo stop: A e C nei due sensi", n1 > 40 and n2 > 40, f"A->C {n1}, C->A {n2}")
    A.bye(a)
    time.sleep(1)
    cleanup()

    # ripiego nel driver: tono sul lato risposto fino a PROGRESS o ANSWER
    APP["tone"] = True
    B.mode = "ring"
    s = start_c2c("100", "101")
    a = A.wait_incoming(timeout=5)
    wait_until(lambda: s.state == "ringing", 8)
    B.wait_incoming(timeout=5)
    time.sleep(0.5)
    n = any_rtp(A, 1.5)
    check("driver con il ripiego: A sente il tono mentre D squilla (> 40 in 1,5 s)", n > 40, str(n))
    A.bye(a)
    time.sleep(1)
    cleanup()

    # cieco di chi chiama: T = ;1 della gamba, il trunk manda 183 con audio
    T.mode = "early"
    a, b, s = phone_call("101", B)
    cns, rs = cmd_blind(s, 0, EXTERNAL, "100")
    T.wait_incoming(timeout=5)
    time.sleep(0.3)
    before = B.heard(T)
    time.sleep(1.5)
    n = B.heard(T) - before
    check("cieco di chi chiama: audio del 183 a B attraverso ;1/;2 (> 40 in 1,5 s)", n > 40, str(n))
    check("cieco di chi chiama: A riceve BYE", a.ended, a.ended_by)
    time.sleep(2)
    B.bye(b)
    time.sleep(1)
    cleanup()


def v3_hold():
    log("=== v3: attesa fra il bridge mixing e un holding")
    # T = chi chiama (PJSIP): attesa per conto di 101
    a, b, s = phone_call("101", B)
    n = heard(B, A, a)
    check("prima: B sente A", n > 40, str(n))
    rs = cmd_hold(s, 1, "101")
    check("removeChannel, addChannel, moh, marcatore: 204", rs == (204, 204, 204, 204), str(rs))
    note("canali del bridge d'attesa", str(bridge_members(s.hold)))
    _, hb = ari("GET", f"/bridges/{s.hold}")
    note("bridge d'attesa", hb if isinstance(hb, str) else
         f"type={hb.get('bridge_type')} class={hb.get('bridge_class')} tech={hb.get('technology')}")
    n = any_rtp(A, 2.0)
    check("T=chi chiama: A riceve la musica (> 50 pacchetti in 2 s)", n > 50, str(n))
    n = heard(B, A, a)
    check("T=chi chiama: B non sente A", n < 5, str(n))
    n = heard(A, B, b)
    check("T=chi chiama: A non sente B", n < 5, str(n))
    rs = cmd_resume(s, 1, "101")
    check("ripresa: removeChannel, addChannel, stop moh, marcatore: 204", rs == (204, 204, 204, 204), str(rs))
    n1 = heard(B, A, a)
    n2 = heard(A, B, b)
    check("dopo la ripresa: audio nei due sensi", n1 > 40 and n2 > 40, f"A->B {n1}, B->A {n2}")
    A.bye(a)
    time.sleep(1)
    cleanup()
    # T = ;1 della gamba: attesa per conto di 100
    a, b, s = phone_call("101", B)
    rs = cmd_hold(s, 0, "100")
    check("T=gamba: comandi 204", rs == (204, 204, 204, 204), str(rs))
    n = any_rtp(B, 2.0)
    check("T=;1 della gamba: B riceve la musica attraverso ;1/;2 (> 50 in 2 s)", n > 50, str(n))
    n = heard(A, B, b)
    check("T=gamba: A non sente B", n < 5, str(n))
    n = heard(B, A, a)
    check("T=gamba: B non sente A", n < 5, str(n))
    n = any_rtp(A, 1.0)
    note("pacchetti ad A (solo nel bridge principale) in 1 s", str(n))
    rs = cmd_resume(s, 0, "100")
    n1 = heard(B, A, a)
    n2 = heard(A, B, b)
    check("T=gamba, dopo la ripresa: audio nei due sensi", n1 > 40 and n2 > 40, f"A->B {n1}, B->A {n2}")
    A.bye(a)
    time.sleep(1)
    check("nessun canale rimasto", not channels(), str([c["name"] for c in channels().values()]))
    cleanup()


def v6_attended():
    for outcome in ("complete", "cancel"):
        log(f"=== v6: assistito per conto di 101 ({outcome})")
        a, b, s = phone_call("101", B)
        C.answer_after = 1.0
        cns, rs = cmd_attended(s, 1, "102", "101")
        check(f"[{outcome}] create, addChannel e dial della consultazione", rs == (200, 204, 204), str(rs))
        c = C.wait_incoming(timeout=5)
        wait_until(lambda: cns in UP, 5)
        time.sleep(0.5)
        check(f"[{outcome}] C riceve la consultazione con From = l'interno 101",
              c is not None and "sip:101@" in (c.from_hdr or ""), c and c.from_hdr)
        members = bridge_members(s.bridge)
        check(f"[{outcome}] bridge principale: gamba di B e consultazione",
              sorted(members or []) == sorted([s.leg, cns]), str(members))
        n1 = heard(C, B, b)
        n2 = heard(B, C, c)
        check(f"[{outcome}] B parla con C nei due sensi", n1 > 40 and n2 > 40, f"B->C {n1}, C->B {n2}")
        n3 = heard(C, A, a)
        n4 = heard(B, A, a)
        check(f"[{outcome}] A in attesa non si sente", n3 < 5 and n4 < 5, f"A->C {n3}, A->B {n4}")
        if outcome == "complete":
            rs = cmd_complete(s, 1, "101")
            check("[complete] comandi 204", all(r == 204 for r in rs), str(rs))
            time.sleep(0.5)
            check("[complete] B riceve BYE", b.ended, b.ended_by)
            n1 = heard(C, A, a)
            n2 = heard(A, C, c)
            check("[complete] A e C nei due sensi", n1 > 40 and n2 > 40, f"A->C {n1}, C->A {n2}")
            A.bye(a)
        else:
            rs = cmd_cancel(s, 1, "101")
            check("[cancel] comandi 204", all(r == 204 for r in rs), str(rs))
            time.sleep(0.5)
            check("[cancel] C riceve BYE", c.ended, c.ended_by)
            n1 = heard(B, A, a)
            n2 = heard(A, B, b)
            check("[cancel] A e B nei due sensi", n1 > 40 and n2 > 40, f"A->B {n1}, B->A {n2}")
            A.bye(a)
        time.sleep(1.5)
        check(f"[{outcome}] nessun canale rimasto", not channels(),
              str([c_["name"] for c_ in channels().values()]))
        cleanup()


def v7_hangup_leg():
    log("=== v7: DELETE del ;1 della gamba con il chiamato in conversazione")
    a, b, s = phone_call("101", B)
    cmark = CALLS.mark()
    s.manual = True
    st, _ = ari_log("DELETE", f"/channels/{s.leg}", reason="normal")
    check("DELETE /channels/{;1} -> 204", st == 204, str(st))
    wait_until(lambda: b.ended, 3)
    check("il telefono del chiamato riceve BYE", b.ended and b.ended_by == "remote", b.ended_by)
    time.sleep(0.5)
    chans = channels()
    check("il ;2 è chiuso", f"{s.leg}-2" not in chans and s.leg not in chans,
          str([c["name"] for c in chans.values()]))
    members = bridge_members(s.bridge)
    check("chi chiama resta nel bridge", members == [s.sides[0]], str(members))
    caller = chans.get(s.sides[0])
    check("chi chiama ancora in Stasis", caller and caller["dialplan"].get("app_name") == "Stasis",
          caller and caller["dialplan"])
    ends = [e for e in CALLS.since(cmark) if e["type"] == "StasisEnd" and e["channel"]["id"] == s.sides[0]]
    check("nessun StasisEnd di chi chiama", not ends)
    check("A non riceve BYE", not a.ended)
    s.manual = False
    A.bye(a)
    time.sleep(1)
    cleanup()


# ------------------------------------------------------------ fixture (V9)
def scene_c2c_external_answered():
    T.answer_after = 1.0
    s = start_c2c("100", EXTERNAL)
    a = A.wait_incoming(timeout=5)
    t = T.wait_incoming(timeout=8)
    wait_until(lambda: s.state == "talking", 5)
    time.sleep(2)
    A.bye(a)
    return a is not None and t is not None and s.state in ("talking", "done")


def scene_c2c_internal_answered():
    B.answer_after = 1.0
    s = start_c2c("100", "101")
    a = A.wait_incoming(timeout=5)
    b = B.wait_incoming(timeout=8)
    wait_until(lambda: s.state == "talking", 5)
    time.sleep(2)
    A.bye(a)
    return a is not None and b is not None


def scene_c2c_extension_no_answer():
    A.mode = "ring"
    s = start_c2c("100", EXTERNAL)
    a = A.wait_incoming(timeout=5)
    wait_until(lambda: s.state == "done", 36)
    return a is not None and s.state == "done"


def scene_c2c_no_route():
    s = start_c2c("100", "999")
    got = A.wait_incoming(timeout=2)
    wait_until(lambda: s.state == "done", 3)
    return got is None


def scene_c2c_destination_busy():
    C.mode = "busy"
    s = start_c2c("100", "102")
    a = A.wait_incoming(timeout=5)
    wait_until(lambda: s.state == "done", 8)
    time.sleep(0.5)
    return a is not None and a.ended and s.state == "done"


def scene_api_hold_resume():
    a, b, s = phone_call("101", B)
    time.sleep(1)
    cmd_hold(s, 1, "101")
    time.sleep(2)
    cmd_resume(s, 1, "101")
    time.sleep(1)
    A.bye(a)
    return s is not None


def scene_api_blind_by_callee():
    C.answer_after = 1.0
    a, b, s = phone_call("101", B)
    time.sleep(1)
    cmd_blind(s, 1, "102", "101")
    c = C.wait_incoming(timeout=5)
    time.sleep(3)
    A.bye(a)
    return c is not None and b.ended


def scene_api_blind_by_caller():
    C.answer_after = 1.0
    a, b, s = phone_call("101", B)
    time.sleep(1)
    cmd_blind(s, 0, "102", "100")
    c = C.wait_incoming(timeout=5)
    time.sleep(3)
    B.bye(b)
    return c is not None and a.ended


def scene_api_attended(outcome):
    C.answer_after = 1.0
    a, b, s = phone_call("101", B)
    time.sleep(1)
    cns, _ = cmd_attended(s, 1, "102", "101")
    c = C.wait_incoming(timeout=5)
    wait_until(lambda: cns in UP, 5)
    time.sleep(1.5)
    if outcome == "complete":
        cmd_complete(s, 1, "101")
    else:
        cmd_cancel(s, 1, "101")
    time.sleep(2)
    A.bye(a)
    return c is not None and (b.ended if outcome == "complete" else c.ended)


SCENES = {
    "c2c_external_answered": scene_c2c_external_answered,
    "c2c_internal_answered": scene_c2c_internal_answered,
    "c2c_extension_no_answer": scene_c2c_extension_no_answer,
    "c2c_no_route": scene_c2c_no_route,
    "c2c_destination_busy": scene_c2c_destination_busy,
    "api_hold_resume": scene_api_hold_resume,
    "api_blind_by_callee": scene_api_blind_by_callee,
    "api_blind_by_caller": scene_api_blind_by_caller,
    "api_attended_complete": lambda: scene_api_attended("complete"),
    "api_attended_cancel": lambda: scene_api_attended("cancel"),
}


def run_scene(name):
    CURRENT["name"] = name
    log(f"=== scena {name}")
    time.sleep(0.3)
    REC.record(f"/out/fixtures/{name}.jsonl")
    ok = SCENES[name]()
    time.sleep(2)
    REC.record(None)
    check("scena riuscita", ok)
    with LOCK:
        open_sessions = sorted({s.uid for s in OWN.values() if s.state != "done"})
    check("nessuna sessione aperta a fine scena", not open_sessions, str(open_sessions))
    check("nessun canale rimasto a fine scena", not channels(),
          str([c["name"] for c in channels().values()]))
    _, bridges = ari("GET", "/bridges")
    check("nessun bridge rimasto a fine scena", not bridges, str(bridges))
    cleanup()


def fixtures():
    os.makedirs("/out/fixtures", exist_ok=True)
    for name in SCENES:
        run_scene(name)


TESTS = {
    "v1": v1_originate, "v4": v4_user_event, "v5": v5_bridgepeer, "v8": v8_route,
    "v2": v2_ringback, "v3": v3_hold, "v6": v6_attended, "v7": v7_hangup_leg,
    "fx": fixtures,
}


def main():
    wanted = sys.argv[1:] or list(TESTS)
    CALLS.connect()
    REC.connect()
    time.sleep(0.5)
    for name in wanted:
        CURRENT["name"] = name
        try:
            TESTS[name]()
        except Exception as err:  # noqa: BLE001
            import traceback
            traceback.print_exc()
            check(f"prova completata senza eccezioni ({err!r})", False)
            cleanup()
    failed = [r for r in RESULTS if not r[2]]
    log("=== riepilogo")
    for test, desc, ok in RESULTS:
        log(f"{'PASS' if ok else 'FAIL'} {test}: {desc}")
    log(f"fine: {len(RESULTS) - len(failed)} PASS, {len(failed)} FAIL")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
