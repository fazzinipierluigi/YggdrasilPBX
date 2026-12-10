#!/usr/bin/env python3
"""Prova della presenza e del non disturbare (Fase 4, pezzo 6, Task 1).

Telefoni del tenant «acme» (UA SIP minimo su UDP, come spike-call-commands):
A = acme-100 (5071), B = acme-101 (5072, con casella), C = acme-102 (5073),
D = acme-103 (5074, follow-me), E = acme-104 (5075), P = acme-190 (5076,
postazione); trunk «prov» su 127.0.0.2:5080 (T). SIPp fa il telefono della
V1 (acme-105, 5090). Il driver ARI fa la parte dell'applicazione
`yggdrasil-calls` (chiamate del pezzo 4: registra ogni `StasisStart`) e del
server (richieste al control context `ygg-dnd`), e registra, su un secondo
WebSocket `app=yggdrasil&subscribeAll=true` come `run_events`, gli eventi
delle scene delle fixture.

Prove: v1 … v8 (spec §17) e fx (le sei fixture, V9).
"""
import base64
import json
import os
import queue
import subprocess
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
TAGS = {"acme-100": 0x9A, "acme-101": 0x9B, "acme-102": 0x9C, "acme-103": 0x9E,
        "acme-104": 0x9F, "acme-190": 0xA0, "acme-prov": 0x9D, "acme-106": 0xA1}
AST = ["/opt/asterisk/asterisk", "-C", "/etc/ast/asterisk.conf", "-rx"]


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
        self.notify_bodies = []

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
            m = re.search(r"<state[^>]*>([^<]+)</state>", body or "")
            frag = m.group(1) if m else (body.strip().splitlines()[0] if body.strip() else "")
            dlg.notifies.append((state, frag))
            dlg.notify_bodies.append(body)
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

    def subscribe(self, exten, event="dialog", expires=120):
        """SUBSCRIBE `Event: dialog` (BLF) verso `exten`: restituisce il
        dialogo con il codice della risposta in `dlg.final`; i NOTIFY
        finiscono in `dlg.notifies` (stato del dialog-info, Subscription-State)."""
        dlg = Dialog(self, rand(16) + "@sub", rand(), f"sip:{self.number}@{self.host}",
                     f"sip:{exten}@127.0.0.1", uac=True)
        self.dialogs[dlg.call_id] = dlg
        q, _ = self._request(dlg, "SUBSCRIBE", f"sip:{exten}@127.0.0.1:5060",
                             extra=[f"Event: {event}", "Accept: application/dialog-info+xml",
                                    f"Expires: {expires}"])
        code, start, headers = self._final(q, 5)
        dlg.final = (code, start)
        if headers:
            dlg.remote_tag = tag_of(hget(headers, "to"))
            dlg.remote_target = uri_of(hget(headers, "contact") or "") or f"sip:{exten}@127.0.0.1:5060"
        log(f"telefono {self.user}: SUBSCRIBE {event} {exten} -> {code}")
        return dlg

    def unsubscribe(self, dlg, event="dialog"):
        dlg.cseq += 1
        q, _ = self._request(dlg, "SUBSCRIBE", dlg.remote_target,
                             extra=[f"Event: {event}", "Accept: application/dialog-info+xml",
                                    "Expires: 0"])
        code, _, _ = self._final(q, 5)
        log(f"telefono {self.user}: SUBSCRIBE Expires 0 su {dlg} -> {code}")
        return code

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
D = Phone("acme-103", 5074)
E = Phone("acme-104", 5075)
P = Phone("acme-190", 5076)
T = Phone("acme-prov", 5080, host="127.0.0.2", number="0699887755")
# Fix round 1 del Task 2: 106 non ha contatto (non registrato) ma chiama.
G = Phone("acme-106", 5091)
PHONES = (A, B, C, D, E, P, T, G)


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


# ------------------------------------------------- finto server: StasisStart
# Ogni `StasisStart` del pezzo 4 (args `dial`) si annota con il `YGG_SC_DIAL`
# e l'origine (`${CONTEXT},${EXTEN}` del Gosub): V4 controlla che nessuno
# porti i telefoni di un interno in non disturbare.
STASIS = []


def calls_rec_handler(ev):
    if ev["type"] == "StasisStart" and ev.get("args", [])[:1] == ["dial"]:
        cid = ev["channel"]["id"]
        _, dial = chan_var(cid, "YGG_SC_DIAL")
        _, origin = chan_var(cid, "YGG_SC_ORIGIN")
        STASIS.append((cid, dial, origin))
        log(f"app: StasisStart {cid} dial={dial} origin={origin}")
    calls_handler(ev)


CALLS = Events(CALLS_APP, calls_rec_handler)
REC = Events(ARI_APP, None, subscribe_all=True, quiet=True)


def cli(command):
    out = subprocess.run(AST + [command], capture_output=True, text=True, timeout=20)
    return out.stdout


def db_get(family, key):
    """Valore di AstDB, None se la chiave manca (CLI `database get`)."""
    out = cli(f"database get {family} {key}")
    m = re.search(r"Value:\s*(\S*)", out)
    return m.group(1) if m else None


def db_put(family, key, value):
    cli(f"database put {family} {key} {value}")


def db_del(family, key):
    cli(f"database del {family} {key}")


def dev_state(device):
    status, data = ari("GET", f"/deviceStates/{device}")
    return data.get("state") if status == 200 and isinstance(data, dict) else f"HTTP {status}"


def dnd_dev(n):
    return f"Custom:ygg-dnd-{SLUG}-{n}"


def fields(ev):
    raw = ev.get("userevent") or {}
    return {k: str(v).strip() for k, v in raw.items()}


def ygg_dnd(op, ext, src="api", slug=SLUG, timeout=5):
    """Richiesta al control context `ygg-dnd` come farà `AstDbClient::dnd`:
    canale `Local/answer@ygg-dnd` che esegue `run` con le variabili. Restituisce
    (codice HTTP, campi della risposta o None, nome del canale che l'ha mandata)."""
    req = "".join(random.choice("abcdef0123456789") for _ in range(16))
    mark = REC.mark()
    variables = {"YGG_REQ": req, "YGG_SLUG": slug, "YGG_EXT": ext, "YGG_OP": op, "YGG_SRC": src}
    status, data = ari("POST", "/channels", _body={"variables": variables},
                       endpoint="Local/answer@ygg-dnd", context="ygg-dnd", extension="run",
                       priority="1", timeout="5")
    ev = REC.wait(lambda e: e["type"] == "ChannelUserevent"
                  and e.get("eventname") in ("YggDnd", "YggDndDesk")
                  and fields(e).get("req") == req, timeout=timeout, mark=mark)
    reply = fields(ev) if ev else None
    if ev:
        reply["_event"] = ev["eventname"]
    chan = ev["channel"]["name"] if ev else None
    log(f"ygg-dnd {op} {ext} ({src}) -> HTTP {status}, {reply}, canale {chan}")
    return status, reply, chan


def code_call(phone, exten, digits=(), wait_end=12):
    """Chiamata a un codice: risposta, cifre in INFO, attesa del BYE."""
    dlg = phone.call(exten, timeout=10)
    if dlg.final and dlg.final[0] == 200:
        for d in digits:
            time.sleep(0.4)
            phone.info_dtmf(dlg, d)
        wait_until(lambda: dlg.ended, wait_end)
        if not dlg.ended:
            phone.bye(dlg)
    return dlg.final[0] if dlg.final else None


def notify_states(dlg):
    return [frag for _, frag in dlg.notifies]


def wait_notify(dlg, state, start, seconds=5):
    """Un NOTIFY con lo stato `state` arrivato dopo i primi `start`."""
    return wait_until(lambda: state in notify_states(dlg)[start:], seconds)


def steps_since(mark):
    return [fields(e) for e in REC.since(mark) if e["type"] == "ChannelUserevent"
            and e.get("eventname") == "YggStep"]


def reset_state():
    for n in ("100", "101", "102", "103", "104", "106", "190", "999"):
        ygg_dnd("clear", n, src="sync")
    cli("database deltree ygg/acme/hotdesk")
    cli("database deltree ygg/acme/at")
    cli("database deltree ygg/acme/followme")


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
    APP["tone"] = False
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


def full_log():
    try:
        with open("/var/ast/log/full", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


# --------------------------------------------------------------- prove
def v1_feature_event():
    log("=== v1: SUBSCRIBE as-feature-event (SIPp)")
    before = len(full_log())
    cmd = ["timeout", "-k", "5", "40", "sipp", "127.0.0.1:5060", "-sf",
           "/spike/subscribe-feature.xml", "-key", "user", "acme-105", "-i", "127.0.0.1",
           "-p", "5090", "-m", "1", "-nostdin", "-trace_msg",
           "-message_file", "/out/v1-sipp-messages.log", "-trace_err",
           "-error_file", "/out/v1-sipp-errors.log"]
    res = subprocess.run(cmd, capture_output=True, text=True, cwd="/out")
    with open("/out/v1-sipp-stdout.log", "w") as f:
        f.write(res.stdout + res.stderr)
    try:
        msgs = open("/out/v1-sipp-messages.log", errors="replace").read()
    except OSError:
        msgs = ""
    codes = re.findall(r"^SIP/2\.0 (\d{3}) ([^\r\n]*)\r?\n(?:[^\r\n]+\r?\n)*?CSeq: (\d+) SUBSCRIBE",
                       msgs, re.M)
    codes = sorted({(cseq, code, reason) for code, reason, cseq in codes})
    note("risposte ad as-feature-event", codes)
    check("SIPp: scenario riuscito (489 a entrambi i SUBSCRIBE)", res.returncode == 0,
          f"codice {res.returncode}")
    check("489 Bad Event a tutti e due i SUBSCRIBE (CSeq 1 e 2)",
          [(q, c) for q, c, _ in codes] == [("1", "489"), ("2", "489")], str(codes))
    check("nessuna risposta 2xx", not any(c.startswith("2") for _, c, _ in codes))
    time.sleep(1)
    subs = cli("pjsip show subscriptions inbound")
    check("nessuna sottoscrizione as-feature-event", "as-feature-event" not in subs,
          subs.strip().splitlines()[-1] if subs.strip() else "")
    new = full_log()[before:]
    warns = [line for line in new.splitlines()
             if ("WARNING" in line or "NOTICE" in line or "ERROR" in line)
             and ("as-feature-event" in line or "SUBSCRIBE" in line.upper() and "event" in line.lower())]
    note("righe d'avviso nel log", warns[:4])
    check("una riga d'avviso per SUBSCRIBE nel log", len(warns) >= 2, f"{len(warns)} righe")


def restart_asterisk():
    """`core restart now`; se Asterisk non torna, lo si riavvia a mano."""
    _, before = ari("GET", "/asterisk/info")
    started = before.get("status", {}).get("startup_time") if isinstance(before, dict) else None
    cli("core restart now")

    def restarted():
        if not _ari_up():
            return False
        _, info = ari("GET", "/asterisk/info")
        return isinstance(info, dict) and info.get("status", {}).get("startup_time") != started
    ok = wait_until(restarted, 60)
    how = "core restart now"
    if not ok:
        subprocess.Popen(["/opt/asterisk/asterisk", "-C", "/etc/ast/asterisk.conf", "-f"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        ok = wait_until(restarted, 60)
        how = "riavvio a mano"
    time.sleep(2)
    cli("pjsip set logger on")
    for ev in (CALLS, REC):
        try:
            ev.close()
        except Exception:  # noqa: BLE001
            pass
        ev.connect()
    time.sleep(0.5)
    return ok, how


def _ari_up():
    try:
        return ari("GET", "/asterisk/info")[0] == 200
    except Exception:  # noqa: BLE001
        return False


def v2_custom_hint():
    log("=== v2: hint *76{n} su Custom:, NOTIFY, riavvio")
    ygg_dnd("off", "101")
    sub = B.subscribe("*76101")
    check("SUBSCRIBE dialog su *76101 accettato", sub.final[0] in (200, 202), str(sub.final))
    check("primo NOTIFY con NOT_INUSE: terminated", wait_notify(sub, "terminated", 0),
          str(notify_states(sub)))
    n = len(sub.notifies)
    _, reply, _ = ygg_dnd("on", "101")
    check("on: NOTIFY confirmed", wait_notify(sub, "confirmed", n), str(notify_states(sub)))
    check("on: stato del device INUSE", dev_state(dnd_dev("101")) == "INUSE",
          dev_state(dnd_dev("101")))
    n = len(sub.notifies)
    code = code_call(B, "*79")
    check("*79 dal telefono: risposta 200", code == 200, str(code))
    check("*79: NOTIFY terminated", wait_notify(sub, "terminated", n), str(notify_states(sub)))
    check("*79: chiave 0", db_get("ygg/acme/dnd", "101") == "0", str(db_get("ygg/acme/dnd", "101")))
    n = len(sub.notifies)
    code = code_call(B, "*78")
    check("*78: NOTIFY confirmed", wait_notify(sub, "confirmed", n), str(notify_states(sub)))
    note("corpo dell'ultimo NOTIFY", sub.notify_bodies[-1].replace("\r\n", " ")[:400])
    ok, how = restart_asterisk()
    check("Asterisk di nuovo su dopo il riavvio", ok, how)
    check("dopo il riavvio la chiave resta 1", db_get("ygg/acme/dnd", "101") == "1",
          str(db_get("ygg/acme/dnd", "101")))
    st = dev_state(dnd_dev("101"))
    check("dopo il riavvio lo stato del device resta INUSE", st == "INUSE", st)
    note("CustomDevstate in AstDB", cli("database show CustomDevstate").strip().replace("\n", " | "))
    sub2 = B.subscribe("*76101")
    check("nuovo SUBSCRIBE dopo il riavvio accettato", sub2.final[0] in (200, 202), str(sub2.final))
    check("nuovo SUBSCRIBE: primo NOTIFY confirmed", wait_notify(sub2, "confirmed", 0),
          str(notify_states(sub2)))
    n = len(sub2.notifies)
    ygg_dnd("off", "101")
    check("off dopo il riavvio: NOTIFY terminated", wait_notify(sub2, "terminated", n),
          str(notify_states(sub2)))
    B.unsubscribe(sub2)


def v3_control():
    log("=== v3: control context ygg-dnd via ARI")
    st, r, chan = ygg_dnd("clear", "103")
    check("POST /channels accettato", st == 200, str(st))
    check("clear: risposta YggDndDesk status ok", r and r["_event"] == "YggDndDesk"
          and r.get("status") == "ok", str(r))
    check("risposta dal canale Local/answer@ygg-dnd-…;1", chan and chan.startswith("Local/answer@ygg-dnd-")
          and chan.endswith(";1"), str(chan))
    check("clear: chiave assente", db_get("ygg/acme/dnd", "103") is None)
    check("clear: spia NOT_INUSE", dev_state(dnd_dev("103")) == "NOT_INUSE", dev_state(dnd_dev("103")))
    _, r, _ = ygg_dnd("seed", "103", src="sync")
    check("seed a chiave assente: YggDnd dnd 1 prev 0 source sync",
          r and r["_event"] == "YggDnd" and (r.get("dnd"), r.get("prev"), r.get("source"))
          == ("1", "0", "sync"), str(r))
    check("seed: slug ed extension nell'evento", r and r.get("slug") == "acme"
          and r.get("extension") == "103", str(r))
    check("seed: chiave 1 e spia INUSE", db_get("ygg/acme/dnd", "103") == "1"
          and dev_state(dnd_dev("103")) == "INUSE")
    _, r, _ = ygg_dnd("off", "103", src="panel")
    check("off: dnd 0 prev 1 source panel", r and (r.get("dnd"), r.get("prev"), r.get("source"))
          == ("0", "1", "panel"), str(r))
    check("off: chiave 0 e spia NOT_INUSE", db_get("ygg/acme/dnd", "103") == "0"
          and dev_state(dnd_dev("103")) == "NOT_INUSE")
    _, r, _ = ygg_dnd("seed", "103", src="sync")
    check("seed a chiave 0: resta 0 (dnd 0 prev 0 source sync)", r and
          (r.get("dnd"), r.get("prev"), r.get("source")) == ("0", "0", "sync")
          and db_get("ygg/acme/dnd", "103") == "0", str(r))
    _, r, _ = ygg_dnd("on", "103", src="tui")
    check("on: dnd 1 prev 0 source tui", r and (r.get("dnd"), r.get("prev"), r.get("source"))
          == ("1", "0", "tui"), str(r))
    check("on: chiave 1 e spia INUSE", db_get("ygg/acme/dnd", "103") == "1"
          and dev_state(dnd_dev("103")) == "INUSE")
    _, r, _ = ygg_dnd("on", "103", src="api")
    check("on a valore uguale: scritto, prev 1", r and (r.get("dnd"), r.get("prev")) == ("1", "1"), str(r))
    # desk: postazione libera, poi occupata da 101 in non disturbare
    _, r, _ = ygg_dnd("desk", "190", src="sync")
    check("desk libera: YggDndDesk ok, spia NOT_INUSE", r and r["_event"] == "YggDndDesk"
          and r.get("status") == "ok" and dev_state(dnd_dev("190")) == "NOT_INUSE", str(r))
    ygg_dnd("on", "101")
    db_put("ygg/acme/hotdesk", "190", "101")
    db_put("ygg/acme/at", "101", "190")
    _, r, _ = ygg_dnd("desk", "190", src="sync")
    check("desk occupata da 101 in DND: spia INUSE", r and r.get("status") == "ok"
          and dev_state(dnd_dev("190")) == "INUSE", dev_state(dnd_dev("190")))
    db_put("ygg/acme/at", "101", "999")
    _, r, _ = ygg_dnd("desk", "190", src="sync")
    check("desk con at/101 diverso (non confermata): spia NOT_INUSE",
          dev_state(dnd_dev("190")) == "NOT_INUSE", dev_state(dnd_dev("190")))
    cli("database deltree ygg/acme/hotdesk")
    cli("database deltree ygg/acme/at")
    _, r, _ = ygg_dnd("desk", "101", src="sync")
    check("desk su un interno che non è una postazione: status error",
          r and r["_event"] == "YggDnd" and r.get("status") == "error", str(r))
    _, r, _ = ygg_dnd("on", "999")
    check("on su interno inesistente: YggDnd status error", r and r["_event"] == "YggDnd"
          and r.get("status") == "error", str(r))
    check("on su interno inesistente: nessuna chiave", db_get("ygg/acme/dnd", "999") is None)
    _, r, _ = ygg_dnd("zap", "103")
    check("operazione sconosciuta: status error", r and r.get("status") == "error", str(r))
    _, r, _ = ygg_dnd("on", "103", slug="acme;x")
    check("slug filtrato (acme;x -> acmex): status error", r and r.get("status") == "error", str(r))
    _, r, _ = ygg_dnd("clear", "999")
    check("clear su interno inesistente: ok (pulizia)", r and r.get("status") == "ok", str(r))
    _, r, _ = ygg_dnd("clear", "103")
    check("clear: chiave tolta, spia NOT_INUSE", db_get("ygg/acme/dnd", "103") is None
          and dev_state(dnd_dev("103")) == "NOT_INUSE")
    time.sleep(1)
    left = [c["name"] for c in channels().values()]
    check("nessun canale di controllo rimasto dopo 1 s", not left, str(left))


def no_invite(*phones, seconds=3.0):
    got = []
    for p in phones:
        d = p.wait_incoming(timeout=seconds if not got else 0.2)
        if d is not None:
            got.append(p.user)
    return got


def v4_direct():
    log("=== v4: chiamata a un interno in non disturbare")
    # 101 con casella e la postazione 190 occupata
    ygg_dnd("on", "101")
    db_put("ygg/acme/hotdesk", "190", "101")
    db_put("ygg/acme/at", "101", "190")
    mark, n0 = REC.mark(), len(STASIS)
    a = A.call("101", wait=False)
    A.finish_call(a, 10)
    got = no_invite(B, P)
    check("101 in DND: nessun INVITE a telefono e postazione", not got, str(got))
    check("101 in DND: la casella risponde (200 a chi chiama)", a.final and a.final[0] == 200,
          str(a.final))
    kinds = [(s.get("kind"), s.get("extension") or s.get("mailbox")) for s in steps_since(mark)]
    check("marcatore dnd poi casella", kinds[:2] == [("dnd", "101"), ("voicemail", "101")], str(kinds))
    time.sleep(1)
    A.bye(a)
    check("101 in DND: nessun StasisStart", len(STASIS) == n0, str(STASIS[n0:]))
    time.sleep(1)
    cleanup()
    # 102 senza casella: occupato
    ygg_dnd("on", "102")
    mark, n0 = REC.mark(), len(STASIS)
    a = A.call("102")
    check("102 in DND senza casella: 486 a chi chiama", a.final and a.final[0] == 486, str(a.final))
    check("102: nessun INVITE", not no_invite(C, seconds=1.5))
    check("102: nessun StasisStart", len(STASIS) == n0, str(STASIS[n0:]))
    destroyed = [e for e in REC.since(mark) if e["type"] == "ChannelDestroyed"
                 and e["channel"]["name"].startswith("PJSIP/acme-100")]
    check("102: causa 17 sul canale di chi chiama", destroyed and destroyed[0].get("cause") == 17,
          str([(e.get("cause"), e.get("cause_txt")) for e in destroyed]))
    t = T.call("0611111111")
    check("dal trunk verso 102 in DND: 486 al trunk", t.final and t.final[0] == 486, str(t.final))
    cleanup()
    # 103 con follow-me attivo e passo finale ring group 600 (102 e 104)
    ygg_dnd("off", "101")
    ygg_dnd("off", "102")
    ygg_dnd("on", "103")
    db_put("ygg/acme/followme", "103", "1")
    C.mode = "ring"
    E.answer_after = 1.0
    mark, n0 = REC.mark(), len(STASIS)
    a = A.call("103", wait=False)
    e = E.wait_incoming(timeout=6)
    c = C.wait_incoming(timeout=1)
    A.finish_call(a, 10)
    got = no_invite(D, B, seconds=1.5)
    check("103 in DND con follow-me: nessun INVITE ai suoi telefoni né ai passi", not got, str(got))
    check("103: squillano i membri del ring group del passo finale", e is not None and c is not None)
    check("103: chi chiama è connesso al membro che risponde", a.final and a.final[0] == 200,
          str(a.final))
    kinds = [(s.get("kind"), s.get("result")) for s in steps_since(mark)]
    check("103: marcatore dnd, poi ring group (nessun follow_me)",
          kinds[:2] == [("dnd", None), ("ring_group", "enter")]
          and not any(k == "follow_me" for k, _ in kinds), str(kinds))
    origins = [o for _, _, o in STASIS[n0:]]
    dials = [d for _, d, _ in STASIS[n0:]]
    check("103: StasisStart solo per il ring group, mai per PJSIP/acme-103",
          all("acme-103" not in (d or "") for d in dials)
          and all((o or "").startswith("tenant-acme-rg_commerciale") for o in origins),
          str(STASIS[n0:]))
    time.sleep(1.5)
    A.bye(a)
    time.sleep(1)
    cleanup()
    reset_state()


def v6_ring_group():
    log("=== v6: membro di ring group in non disturbare")
    ygg_dnd("on", "102")
    E.mode = "ring"
    mark = REC.mark()
    t0 = time.time()
    a = A.call("600", wait=False)
    e = E.wait_incoming(timeout=6)
    A.finish_call(a, 20)
    elapsed = a.t_final - t0
    check("102 in DND: nessun INVITE a C", not no_invite(C, seconds=0.5))
    check("104 squilla", e is not None)
    check("il ring group non finisce prima (squillo di 8 s)", elapsed >= 7.5, f"{elapsed:.1f} s")
    gone = [(ev["channel"]["name"], ev.get("cause")) for ev in REC.since(mark)
            if ev["type"] == "ChannelDestroyed" and ev["channel"]["name"].startswith(
                "Local/m1@tenant-acme-rg_commerciale")]
    check("la gamba Local/m1 chiude con la causa 17", gone and all(c == 17 for _, c in gone), str(gone))
    note("esito per chi chiama dopo lo squillo", f"{a.final} dopo {elapsed:.1f} s")
    time.sleep(1)
    cleanup()
    ygg_dnd("on", "102")
    E.answer_after = 1.0
    a = A.call("600", wait=False)
    e = E.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    check("102 in DND, 104 risponde: chi chiama connesso", a.final and a.final[0] == 200, str(a.final))
    time.sleep(1)
    A.bye(a)
    time.sleep(1)
    cleanup()
    ygg_dnd("on", "102")
    ygg_dnd("on", "104")
    t0 = time.time()
    a = A.call("600", wait=False)
    A.finish_call(a, 20)
    note("tutti i membri in DND: esito e tempo", f"{a.final} dopo {a.t_final - t0:.1f} s")
    check("tutti i membri in DND: nessun INVITE", not no_invite(C, E, seconds=0.5))
    cleanup()
    reset_state()


def queue_member_status(n):
    out = cli("queue show acme-500")
    line = next((x for x in out.splitlines() if f"Local/{n}@" in x), "")
    return line.strip()


def v5_queue():
    log("=== v5: operatore di coda in non disturbare")
    ygg_dnd("on", "102")
    time.sleep(0.5)
    st = queue_member_status("102")
    note("queue show: 102 in DND", st)
    check("102 in DND: la coda lo vede occupato (In use), non in pausa",
          "In use" in st and "paused" not in st.lower(), st)
    E.answer_after = 1.0
    mark = REC.mark()
    a = A.call("500", wait=False)
    e = E.wait_incoming(timeout=8)
    A.finish_call(a, 12)
    created = [ev["channel"]["name"] for ev in REC.since(mark) if ev["type"] == "ChannelCreated"]
    check("nessun canale Local/102@sys_agent (la coda non lo prova)",
          not any(n.startswith("Local/102@tenant-acme-sys_agent") for n in created),
          str([n for n in created if "sys_agent" in n]))
    check("102: nessun INVITE", not no_invite(C, seconds=0.5))
    check("104 squilla e risponde", e is not None and a.final and a.final[0] == 200, str(a.final))
    time.sleep(1)
    A.bye(a)
    time.sleep(1)
    st = queue_member_status("102")
    check("dopo la chiamata 102 resta non in pausa", "paused" not in st.lower(), st)
    cleanup()
    # tutti in DND, attesa massima 8 s
    ygg_dnd("on", "104")
    time.sleep(0.5)
    note("queue show: tutti in DND", cli("queue show acme-500").strip().replace("\n", " | "))
    mark = REC.mark()
    t0 = time.time()
    a = A.call("500", wait=False)
    ex = REC.wait(lambda ev: ev["type"] == "ChannelUserevent" and ev.get("eventname") == "YggStep"
                  and fields(ev).get("kind") == "queue_exit", timeout=20, mark=mark)
    elapsed = time.time() - t0
    check("tutti in DND: chi chiama esce a tempo (queue_exit reason timeout)",
          ex is not None and fields(ex).get("reason") == "timeout", str(fields(ex) if ex else None))
    check("uscita dopo circa 8 s", 7.0 <= elapsed <= 12.0, f"{elapsed:.1f} s")
    created = [ev["channel"]["name"] for ev in REC.since(mark) if ev["type"] == "ChannelCreated"]
    check("nessun operatore provato", not any("sys_agent" in n for n in created),
          str([n for n in created if "sys_agent" in n]))
    wait_until(lambda: a.final is not None or a.ended, 5)
    if not a.ended:
        try:
            A.finish_call(a, 5)
        except RuntimeError:
            pass
        A.bye(a)
    st = cli("queue show acme-500")
    check("nessun operatore in pausa", "paused" not in st.lower(), st.strip().replace("\n", " | "))
    cleanup()
    reset_state()


def hint_state(exten, context="tenant-acme-sys_agent"):
    """Stato dell'hint `exten@context` (CLI `core show hint`)."""
    out = cli(f"core show hint {exten}@{context}")
    m = re.search(r"State:(\S+)", out)
    return m.group(1) if m else out.strip()


def queue_try(q, caller=A, wait_status=12):
    """Chiama la coda `q` e restituisce (QUEUESTATUS, secondi, canali sys_agent)."""
    mark = REC.mark()
    t0 = time.time()
    a = caller.call(q, wait=False)
    ev = REC.wait(lambda e: e["type"] == "ChannelUserevent" and e.get("eventname") == "YggStep"
                  and fields(e).get("kind") == "queue_status" and fields(e).get("queue") == q,
                  timeout=wait_status, mark=mark)
    elapsed = time.time() - t0
    created = [e["channel"]["name"] for e in REC.since(mark) if e["type"] == "ChannelCreated"]
    agents = [n for n in created if "sys_agent" in n]
    status = fields(ev).get("status") if ev else None
    return a, status, elapsed, agents


def end_call(phone, dlg):
    wait_until(lambda: dlg.final is not None or dlg.ended, 5)
    if not dlg.ended:
        try:
            phone.finish_call(dlg, 5)
        except RuntimeError:
            pass
        if not dlg.ended:
            phone.bye(dlg)


def r1_queue_unavailable():
    """Fix round 1 del Task 2: l'hint di sys_agent unisce Custom:ygg-dndq-…
    (INUSE con il DND acceso, UNAVAILABLE spento), non la spia BLF."""
    log("=== r1: coda e operatori non registrati dopo il non disturbare")
    cleanup()
    reset_state()
    # (a00) device della coda mai scritto (nessun clear né DND): UNKNOWN.
    never = dev_state("Custom:ygg-dndq-acme-mai")
    never_hint = hint_state("9107", "spike-oldhint")
    note("device della coda mai scritto: stato / hint con PJSIP non registrato", f"{never} / {never_hint}")
    check("device mai scritto: l'hint resta Unavailable", never_hint.lower() == "unavailable", never_hint)
    # (a0) prima di ogni scrittura: device della coda mai impostato.
    note("106 prima di ogni DND: dndq / hint / queue show",
         f"{dev_state('Custom:ygg-dndq-acme-106')} / {hint_state('106')} / "
         + cli("queue show acme-501").strip().replace("\n", " | "))
    a, status, elapsed, agents = queue_try("501")
    end_call(A, a)
    note("106 mai toccato: QUEUESTATUS e tempo", f"{status}, {elapsed:.1f} s, {agents}")
    cleanup()
    # (a) 106 non registrato: *76 acceso e spento dal suo telefono.
    st_on = code_call(G, "*76")
    on_db = db_get("ygg/acme/dnd", "106")
    on_q = dev_state("Custom:ygg-dndq-acme-106")
    on_hint = hint_state("106")
    st_off = code_call(G, "*76")
    check("(a) 106: *76 due volte risposto, DND spento",
          st_on == 200 and st_off == 200 and on_db == "1" and db_get("ygg/acme/dnd", "106") == "0",
          f"{st_on} {st_off} acceso={on_db} ora={db_get('ygg/acme/dnd', '106')}")
    note("(a) 106 acceso: dndq / hint", f"{on_q} / {on_hint}")
    blf = dev_state("Custom:ygg-dnd-acme-106")
    dndq = dev_state("Custom:ygg-dndq-acme-106")
    hint = hint_state("106")
    pjsip = dev_state("PJSIP/acme-106")
    note("(a) 106 spento: PJSIP / spia BLF / dndq / hint di sys_agent",
         f"{pjsip} / {blf} / {dndq} / {hint}")
    check("(a) spia BLF *76106 spenta NOT_INUSE", blf == "NOT_INUSE", blf)
    check("(a) device della coda UNAVAILABLE", dndq == "UNAVAILABLE", dndq)
    check("(a) hint 106@sys_agent Unavailable", hint.lower() == "unavailable", hint)
    old = hint_state("9106", "spike-oldhint")
    note("(a) per confronto, hint con la spia BLF (vecchio Task 2)", old)
    qs = cli("queue show acme-501").strip().replace("\n", " | ")
    note("(a) queue show acme-501", qs)
    a, status, elapsed, agents = queue_try("501")
    end_call(A, a)
    check("(a) la coda 501 rifiuta subito (JOINUNAVAIL/JOINEMPTY)",
          status in ("JOINUNAVAIL", "JOINEMPTY") and elapsed < 3.0,
          f"{status}, {elapsed:.1f} s")
    check("(a) nessun operatore provato", not agents, str(agents))
    cleanup()
    # (b) 102 registrato, DND acceso e spento: la coda lo fa squillare.
    code_call(C, "*76")
    code_call(C, "*76")
    hint = hint_state("102")
    note("(b) 102 spento: PJSIP / dndq / hint",
         f"{dev_state('PJSIP/acme-102')} / {dev_state('Custom:ygg-dndq-acme-102')} / {hint}")
    check("(b) DND di 102 spento", db_get("ygg/acme/dnd", "102") == "0", db_get("ygg/acme/dnd", "102"))
    check("(b) hint 102@sys_agent Idle", hint.lower() == "idle", hint)
    C.answer_after = 1.0
    mark = REC.mark()
    a = A.call("502", wait=False)
    inc = C.wait_incoming(timeout=8)
    A.finish_call(a, 12)
    created = [e["channel"]["name"] for e in REC.since(mark) if e["type"] == "ChannelCreated"]
    check("(b) la coda 502 prova Local/102@sys_agent",
          any(n.startswith("Local/102@tenant-acme-sys_agent") for n in created),
          str([n for n in created if "sys_agent" in n]))
    check("(b) 102 squilla e risponde", inc is not None and a.final and a.final[0] == 200, str(a.final))
    time.sleep(1)
    A.bye(a)
    time.sleep(1)
    cleanup()
    # (c) 102 registrato, DND acceso: la coda non lo prova (V5).
    code_call(C, "*76")
    hint = hint_state("102")
    note("(c) 102 acceso: PJSIP / dndq / hint",
         f"{dev_state('PJSIP/acme-102')} / {dev_state('Custom:ygg-dndq-acme-102')} / {hint}")
    check("(c) DND di 102 acceso", db_get("ygg/acme/dnd", "102") == "1", db_get("ygg/acme/dnd", "102"))
    check("(c) hint 102@sys_agent InUse", hint.lower() == "inuse", hint)
    a, status, elapsed, agents = queue_try("502", wait_status=15)
    check("(c) nessun operatore provato", not agents, str(agents))
    check("(c) 102: nessun INVITE", not no_invite(C, seconds=0.5))
    note("(c) QUEUESTATUS e tempo", f"{status}, {elapsed:.1f} s")
    end_call(A, a)
    st = cli("queue show acme-502")
    check("(c) 102 non in pausa", "paused" not in st.lower(), st.strip().replace("\n", " | "))
    cleanup()
    # clear: il device della coda torna UNAVAILABLE.
    ygg_dnd("clear", "102", src="sync")
    check("clear: dndq-102 UNAVAILABLE e spia BLF NOT_INUSE",
          dev_state("Custom:ygg-dndq-acme-102") == "UNAVAILABLE"
          and dev_state("Custom:ygg-dnd-acme-102") == "NOT_INUSE",
          f"{dev_state('Custom:ygg-dndq-acme-102')} {dev_state('Custom:ygg-dnd-acme-102')}")
    reset_state()


def v7_desk():
    log("=== v7: postazione, *11 *12 *76 e le due spie")
    ygg_dnd("on", "101")
    sp = P.subscribe("*76190")
    sb = B.subscribe("*76101")
    check("sottoscrizioni accettate", sp.final[0] in (200, 202) and sb.final[0] in (200, 202))
    wait_until(lambda: sp.notifies and sb.notifies, 3)
    note("primi NOTIFY (postazione, 101)", (notify_states(sp), notify_states(sb)))
    # postazione libera: *76 rifiutato
    mark = REC.mark()
    code_call(P, "*76", wait_end=8)
    dnd_events = [e for e in REC.since(mark) if e.get("eventname") == "YggDnd"]
    check("postazione libera: *76 rifiutato, nessun YggDnd", not dnd_events
          and db_get("ygg/acme/dnd", "101") == "1")
    np_, nb = len(sp.notifies), len(sb.notifies)
    code = code_call(P, "*11", digits=["1", "0", "1", "#"])
    check("*11: accesso di 101", db_get("ygg/acme/hotdesk", "190") == "101", str(code))
    check("*11: la spia della postazione copia l'occupante (confirmed)",
          wait_notify(sp, "confirmed", np_), str(notify_states(sp)))
    check("*11: stato del device della postazione INUSE", dev_state(dnd_dev("190")) == "INUSE")
    np_, nb = len(sp.notifies), len(sb.notifies)
    mark = REC.mark()
    code_call(P, "*76")
    ev = [fields(e) for e in REC.since(mark) if e.get("eventname") == "YggDnd"]
    check("*76 dalla postazione agisce sull'occupante 101 (off)",
          db_get("ygg/acme/dnd", "101") == "0" and ev and ev[0].get("extension") == "101"
          and ev[0].get("source") == "phone", str(ev))
    check("*76: NOTIFY terminated su tutte e due le spie",
          wait_notify(sp, "terminated", np_) and wait_notify(sb, "terminated", nb),
          str((notify_states(sp), notify_states(sb))))
    np_, nb = len(sp.notifies), len(sb.notifies)
    code_call(P, "*76190")
    check("*76190 (tasto della postazione): 101 di nuovo on", db_get("ygg/acme/dnd", "101") == "1")
    check("*76190: NOTIFY confirmed su tutte e due",
          wait_notify(sp, "confirmed", np_) and wait_notify(sb, "confirmed", nb),
          str((notify_states(sp), notify_states(sb))))
    np_, nb = len(sp.notifies), len(sb.notifies)
    _, r, _ = ygg_dnd("off", "101", src="panel")
    check("off dal server con 101 alla postazione: NOTIFY terminated su tutte e due",
          wait_notify(sp, "terminated", np_) and wait_notify(sb, "terminated", nb))
    ygg_dnd("on", "101", src="panel")
    time.sleep(0.5)
    np_, nb = len(sp.notifies), len(sb.notifies)
    code_call(P, "*12")
    check("*12: uscita", db_get("ygg/acme/hotdesk", "190") is None)
    check("*12: la spia della postazione si spegne (terminated)", wait_notify(sp, "terminated", np_),
          str(notify_states(sp)))
    time.sleep(1)
    check("*12: la spia di 101 resta accesa", sb.notifies and sb.notifies[-1][1] == "confirmed"
          and dev_state(dnd_dev("101")) == "INUSE", str(notify_states(sb)))
    P.unsubscribe(sp)
    B.unsubscribe(sb)
    cleanup()
    reset_state()


def v8_sounds():
    log("=== v8: suoni do-not-disturb, activated, de-activated")
    for lang in ("it", "en"):
        for name in ("do-not-disturb", "activated", "de-activated"):
            files = [f for f in os.listdir(f"/opt/asterisk/data/sounds/{lang}")
                     if f.rsplit(".", 1)[0] == name]
            check(f"{lang}/{name} installato", files, str(sorted(files)))
    before = len(full_log())
    code_call(A, "*78")
    code_call(E, "*78")
    code_call(E, "*79")
    code_call(A, "*79")
    new = full_log()[before:]
    missing = [line for line in new.splitlines() if "does not exist" in line]
    check("nessun file mancante nel log durante *78/*79 (it ed en)", not missing, str(missing[:3]))
    played = re.findall(r"Playing '([^']+)' \(language '([a-z]+)'\)", new)
    note("riprodotti", played)
    check("riprodotti do-not-disturb, activated e de-activated in it ed en",
          {("do-not-disturb", "it"), ("activated", "it"), ("de-activated", "it"),
           ("do-not-disturb", "en"), ("activated", "en"), ("de-activated", "en")}
          <= {(p.rsplit(".", 1)[0], lang) for p, lang in played}, str(played))
    cleanup()
    reset_state()


# ------------------------------------------------------------ fixture (V9)
def scene_dnd_voicemail():
    a = A.call("101", wait=False)
    A.finish_call(a, 10)
    time.sleep(3)
    A.bye(a)
    return a.final and a.final[0] == 200


def scene_dnd_busy():
    a = A.call("102")
    return a.final and a.final[0] == 486


def scene_dnd_follow_me_final():
    C.mode = "ring"
    E.answer_after = 1.0
    a = A.call("103", wait=False)
    e = E.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    time.sleep(2)
    A.bye(a)
    return e is not None and a.final[0] == 200


def scene_dnd_ring_group_member():
    E.answer_after = 1.0
    a = A.call("600", wait=False)
    e = E.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    time.sleep(2)
    A.bye(a)
    return e is not None and a.final[0] == 200


def scene_dnd_queue_agent():
    E.answer_after = 1.0
    a = A.call("500", wait=False)
    e = E.wait_incoming(timeout=8)
    A.finish_call(a, 12)
    time.sleep(2)
    A.bye(a)
    return e is not None and a.final[0] == 200


def scene_dnd_toggle_code():
    code = code_call(A, "*76")
    return code == 200 and db_get("ygg/acme/dnd", "100") == "1"


SCENES = {
    "dnd_voicemail": (scene_dnd_voicemail, [("on", "101")], []),
    "dnd_busy": (scene_dnd_busy, [("on", "102")], []),
    "dnd_follow_me_final": (scene_dnd_follow_me_final, [("on", "103")], [("followme", "103", "1")]),
    "dnd_ring_group_member": (scene_dnd_ring_group_member, [("on", "102")], []),
    "dnd_queue_agent": (scene_dnd_queue_agent, [("on", "102")], []),
    "dnd_toggle_code": (scene_dnd_toggle_code, [], []),
}


def run_scene(name):
    CURRENT["name"] = name
    log(f"=== scena {name}")
    fn, dnd, db = SCENES[name]
    for op, ext in dnd:
        ygg_dnd(op, ext)
    for family, key, value in db:
        db_put(f"ygg/acme/{family}", key, value)
    time.sleep(0.5)
    REC.record(f"/out/fixtures/{name}.jsonl")
    ok = fn()
    time.sleep(2)
    REC.record(None)
    check("scena riuscita", ok)
    with LOCK:
        open_sessions = sorted({s.uid for s in OWN.values() if s.state != "done"})
    check("nessuna sessione aperta a fine scena", not open_sessions, str(open_sessions))
    check("nessun canale rimasto a fine scena", not channels(),
          str([c["name"] for c in channels().values()]))
    cleanup()
    reset_state()


def fixtures():
    os.makedirs("/out/fixtures", exist_ok=True)
    for name in SCENES:
        run_scene(name)


TESTS = {
    "v1": v1_feature_event, "v3": v3_control, "v4": v4_direct, "v6": v6_ring_group,
    "v5": v5_queue, "v7": v7_desk, "v8": v8_sounds, "fx": fixtures,
    "v2": v2_custom_hint, "r1": r1_queue_unavailable,
}


def main():
    wanted = sys.argv[1:] or list(TESTS)
    CALLS.connect()
    REC.connect()
    time.sleep(0.5)
    APP["tone"] = False
    reset_state()
    for name in wanted:
        CURRENT["name"] = name
        try:
            TESTS[name]()
        except Exception as err:  # noqa: BLE001
            import traceback
            traceback.print_exc()
            check(f"prova completata senza eccezioni ({err!r})", False)
            cleanup()
            reset_state()
    failed = [r for r in RESULTS if not r[2]]
    log("=== riepilogo")
    for test, desc, ok in RESULTS:
        log(f"{'PASS' if ok else 'FAIL'} {test}: {desc}")
    log(f"fine: {len(RESULTS) - len(failed)} PASS, {len(failed)} FAIL")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
