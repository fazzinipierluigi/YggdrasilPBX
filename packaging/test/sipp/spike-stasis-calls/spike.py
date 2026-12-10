#!/usr/bin/env python3
"""Prova delle chiamate degli interni in Stasis (Fase 4, pezzo 4, Task 1).

Telefoni del tenant «acme» (UA SIP minimo su UDP, come spike-services):
A = acme-100 (5071), B = acme-101 (5072), C = acme-102 (5073); trunk «prov»
su 127.0.0.2:5074 (T). Il driver ARI fa la parte dell'applicazione
`yggdrasil-calls` della spec (§6.2, §8.2) e registra, su un secondo WebSocket
`app=yggdrasil&subscribeAll=true` come `run_events`, gli eventi delle scene
delle fixture.

Prove: v1 … v10 (spec §17) e fx (le nove coppie di fixture).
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


def log(*parts):
    print(f"[{time.time() - T0:7.2f}] " + " ".join(str(p) for p in parts), flush=True)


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
    log(f"ARI {method} {path} {params} -> {status}")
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
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    def _rtp_loop(self):
        while True:
            self.rtp.recvfrom(2048)
            self.rtp_packets += 1

    def rtp_in(self, seconds):
        before = self.rtp_packets
        time.sleep(seconds)
        return self.rtp_packets - before

    def send_rtp(self, dest, seconds):
        def run():
            seq, ts, ssrc = random.randint(0, 1000), 0, random.randint(1, 2**31)
            end = time.time() + seconds
            while time.time() < end:
                pkt = struct.pack("!BBHII", 0x80, 8, seq & 0xFFFF, ts, ssrc) + b"\xd5" * 160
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
                self.send_rtp(dlg.remote_media, 2.0)
            threading.Timer(2.5, self._answer, args=(dlg, addr)).start()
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
        self.mode = "answer"
        self.answer_after = 0.5
        while not self.inbox.empty():
            self.inbox.get()


A = Phone("acme-100", 5071)
B = Phone("acme-101", 5072)
C = Phone("acme-102", 5073)
T = Phone("acme-prov", 5074, host="127.0.0.2", number="0699887755")
PHONES = (A, B, C, T)


def replaces_uri(exten, dlg):
    rep = f"{dlg.call_id};to-tag={dlg.remote_tag};from-tag={dlg.local_tag}"
    return f"sip:{exten}@127.0.0.1:5060?Replaces={urllib.parse.quote(rep, safe='')}"


# --------------------------------------------------- app yggdrasil-calls (driver)
APP = {"mode": "normal", "delay": 0.0}   # normal | ignore | late
SESS = {}          # id di chi chiama -> sessione
LEGS = {}          # id della gamba ;1 -> sessione
GUARD = []         # (canale, stato HTTP della scrittura della guardia)
V5 = {}
LOCK = threading.RLock()


class Session:
    def __init__(self, caller, uniqueid):
        self.caller = caller
        self.uniqueid = uniqueid
        self.bridge = f"ygg-call-{uniqueid}"
        self.leg = f"ygg-leg-{uniqueid}"
        self.state = "guarding"
        self.result = None
        self.replaced = set()
        self.t_start = time.time()


def calls_handler(ev):
    kind = ev["type"]
    ch = ev.get("channel") or {}
    cid = ch.get("id")
    if kind == "StasisStart":
        args = ev.get("args", [])
        if "replace_channel" in ev:
            rid = ev["replace_channel"]["id"]
            with LOCK:
                for s in SESS.values():
                    if rid in (s.caller, s.leg) or rid in s.replaced:
                        s.replaced.update((rid, cid))
                        log(f"app: {cid} sostituisce {rid} nella sessione {s.uniqueid}")
            return
        if args[:1] == ["leg"]:
            return
        if args == ["v5"]:
            threading.Thread(target=v5_driver, args=(cid,), daemon=True).start()
            return
        if len(args) == 2 and args[0] == "dial":
            if APP["mode"] == "ignore":
                log(f"app: StasisStart di {cid} ignorato (prova della guardia)")
                return
            threading.Thread(target=start_session, args=(ch, args[1]), daemon=True).start()
            return
        log(f"app: argomenti sconosciuti {args}: continue")
        ari_log("POST", f"/channels/{cid}/continue")
    elif kind == "ChannelStateChange" and ch.get("state") == "Up":
        with LOCK:
            s = LEGS.get(cid)
        if s and s.state == "ringing":
            s.state = "talking"
            ari_log("POST", f"/channels/{s.caller}/answer")
            log(f"app: sessione {s.uniqueid} in conversazione")
    elif kind in ("ChannelDestroyed", "StasisEnd"):
        # Un canale uscito da Stasis non manda più eventi all'app: anche il
        # ChannelDestroyed di un sostituto (Local/_attended) può non arrivare.
        threading.Thread(target=on_destroyed, args=(cid,), daemon=True).start()


def start_session(ch, slug):
    cid = ch["id"]
    if APP["delay"]:
        time.sleep(APP["delay"])
    status, _ = ari_log("POST", f"/channels/{cid}/variable", variable="TIMEOUT(absolute)", value="0")
    GUARD.append((cid, status))
    if status != 204:
        log(f"app: guardia non annullata ({status}): abbandono")
        return
    if slug != SLUG:
        ari_log("POST", f"/channels/{cid}/continue")
        return
    s = Session(cid, cid)
    with LOCK:
        SESS[cid] = s
        LEGS[s.leg] = s
    s.state = "bridging"
    ari_log("POST", "/bridges", type="mixing", bridgeId=s.bridge)
    ari_log("POST", f"/bridges/{s.bridge}/addChannel", channel=cid)
    st, _ = ari_log("POST", "/channels/create",
                    endpoint=f"Local/{s.uniqueid}@tenant-{slug}-sys_dleg/n",
                    app="yggdrasil-calls", appArgs=f"leg,{slug}",
                    channelId=s.leg, otherChannelId=f"{s.leg}-2", originator=cid)
    if st != 200:
        ari_log("DELETE", f"/bridges/{s.bridge}")
        ari_log("POST", f"/channels/{cid}/continue")
        return
    ari_log("POST", f"/bridges/{s.bridge}/addChannel", channel=s.leg)
    s.state = "ringing"
    ari_log("POST", f"/channels/{s.leg}/dial", caller=cid)


def on_destroyed(cid):
    with LOCK:
        s = LEGS.get(cid) or SESS.get(cid)
        if s is None:
            for cand in SESS.values():
                if cid in cand.replaced:
                    s = cand
        if s is None:
            return
        state = s.state
        if state == "ringing" and cid == s.leg:
            s.state = "resulting"
        elif state in ("guarding", "bridging", "ringing") and cid == s.caller:
            s.state = "done"
        elif state != "talking":
            return
    if state == "ringing" and cid == s.leg:
        ari_log("POST", f"/bridges/{s.bridge}/removeChannel", channel=s.caller)
        ari_log("DELETE", f"/bridges/{s.bridge}")
        st, raw = chan_var(s.caller, "SHARED(YGG_SC_RESULT)")
        log(f"app: esito della gamba {raw!r} ({st})")
        s.result = raw
        status, cause = ("CHANUNAVAIL", "0")
        if raw and "," in raw:
            status, cause = raw.split(",", 1)
        ari_log("POST", f"/channels/{s.caller}/variable", variable="DIALSTATUS", value=status)
        ari_log("POST", f"/channels/{s.caller}/variable", variable="YGG_DIALCAUSE", value=cause)
        ari_log("POST", f"/channels/{s.caller}/variable", variable="YGG_SC_HANDLED", value="1")
        ari_log("POST", f"/channels/{s.caller}/continue")
        s.state = "done"
        return
    if state in ("guarding", "bridging", "ringing") and cid == s.caller:
        ari_log("DELETE", f"/channels/{s.leg}", reason="normal")
        ari_log("DELETE", f"/bridges/{s.bridge}")
        return
    time.sleep(0.5)
    members = bridge_members(s.bridge)
    with LOCK:
        if members is None or len(members) > 1 or s.state != "talking":
            return
        s.state = "done"
    for other in members:
        ari_log("DELETE", f"/channels/{other}", reason="normal")
    ari_log("DELETE", f"/bridges/{s.bridge}")
    log(f"app: sessione {s.uniqueid} chiusa")


def v5_driver(cid):
    s1, _ = ari_log("POST", f"/channels/{cid}/variable", variable="HANGUPCAUSE", value="17")
    s2, _ = ari_log("POST", f"/channels/{cid}/variable", variable="DIALSTATUS", value="BUSY")
    s3, _ = ari_log("POST", f"/channels/{cid}/variable", variable="YGG_DIALCAUSE", value="17")
    s4, after = chan_var(cid, "HANGUPCAUSE")
    V5.update(set_hangupcause=s1, set_dialstatus=s2, set_cause=s3, read=(s4, after))
    ari_log("POST", f"/channels/{cid}/continue")


CALLS = Events("yggdrasil-calls", calls_handler)
REC = Events("yggdrasil", None, subscribe_all=True, quiet=True)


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
        SESS.clear()
        LEGS.clear()
    APP.update(mode="normal", delay=0.0)
    set_global("SPIKE_PLAIN", "0")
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


def wait_session(timeout=5):
    wait_until(lambda: any(s.state in ("ringing", "talking") for s in SESS.values()), timeout)
    with LOCK:
        return next(iter(SESS.values()), None)


# --------------------------------------------------------------- prove
def v2_guard():
    log("=== v2: guardia T con il WebSocket aperto e l'app che non risponde")
    APP["mode"] = "ignore"
    mark = CALLS.mark()
    a = A.call("101", wait=False)
    b = B.wait_incoming(timeout=8)
    t_b = time.time() - a.t_invite
    A.finish_call(a, 10)
    check("dopo circa 3 s B squilla con il Dial classico", b is not None and 2.5 <= t_b <= 4.5,
          f"{t_b:.1f} s dall'INVITE")
    check("A riceve il 200 OK (chiamata collegata)", a.final and a.final[0] == 200, str(a.final))
    end = CALLS.wait(lambda e: e["type"] == "StasisEnd", mark=mark, timeout=1)
    check("StasisEnd di chi chiama con il WebSocket aperto", end is not None)
    st, handled = chan_var(by_prefix("PJSIP/acme-100")[0]["id"], "YGG_SC_HANDLED")
    check("YGG_SC_HANDLED vuota sulla strada classica", handled == "", repr(handled))
    time.sleep(1.5)
    check("dopo la guardia la chiamata resta in piedi (TIMEOUT azzerato da T)",
          not a.ended and not b.ended)
    A.bye(a)
    time.sleep(0.5)
    cleanup()

    log("=== v2b: server che annulla la guardia dopo la scadenza (StasisStart letto tardi)")
    APP["delay"] = 4.0
    GUARD.clear()
    a = A.call("101", wait=False)
    b = B.wait_incoming(timeout=8)
    A.finish_call(a, 10)
    wait_until(lambda: GUARD, 6)
    check("POST variable TIMEOUT(absolute)=0 tardivo rifiutato con 404 o 409",
          GUARD and GUARD[0][1] in (404, 409), str(GUARD))
    check("nessuna gamba creata", not by_prefix("Local/"), str([c["name"] for c in by_prefix("Local/")]))
    check("A collegato con il Dial classico", a.final and a.final[0] == 200 and b is not None)
    A.bye(a)
    time.sleep(0.5)
    cleanup()

    log("=== v2c: applicazione non connessa (WebSocket yggdrasil-calls chiuso)")
    CALLS.close()
    time.sleep(0.5)
    a = A.call("101", wait=False)
    b = B.wait_incoming(timeout=8)
    t_b = time.time() - a.t_invite
    A.finish_call(a, 10)
    chans = by_prefix("PJSIP/acme-100")
    st, status = chan_var(chans[0]["id"], "STASISSTATUS") if chans else (0, None)
    check("Stasis() torna subito: B squilla in meno di 1 s", b is not None and t_b < 1.0, f"{t_b:.2f} s")
    check("STASISSTATUS=FAILED", status == "FAILED", repr(status))
    A.bye(a)
    CALLS.connect()
    time.sleep(0.5)
    cleanup()


def v4_leg():
    log("=== v4: gamba con create e dial senza timeout; squillo oltre 60 s")
    C.mode = "ring"
    a = A.call("102", wait=False)
    c = C.wait_incoming(timeout=5)
    s = wait_session()
    time.sleep(0.5)
    chans, _ = show_state("gamba creata")
    caller = next(c_ for c_ in chans.values() if c_["name"].startswith("PJSIP/acme-100"))
    leg1, leg2 = chans.get(f"ygg-leg-{caller['id']}"), chans.get(f"ygg-leg-{caller['id']}-2")
    check("id della gamba ygg-leg-{uniqueid} e ygg-leg-{uniqueid}-2", leg1 and leg2)
    check("nome della gamba Local/{uniqueid}@tenant-acme-sys_dleg-…",
          leg1 and leg1["name"].startswith(f"Local/{caller['id']}@tenant-acme-sys_dleg-"),
          leg1["name"] if leg1 else "-")
    lid = caller["channelvars"].get("CHANNEL(linkedid)")
    ids = [x["channelvars"].get("CHANNEL(linkedid)") for x in (leg1, leg2) if x]
    callee = next((x for x in chans.values() if x["name"].startswith("PJSIP/acme-102")), None)
    check("linkedid di chi chiama sul ;1, sul ;2 e sul chiamato",
          ids == [lid, lid] and callee and callee["channelvars"].get("CHANNEL(linkedid)") == lid,
          f"{lid} {ids} {callee and callee['channelvars']}")
    check("bridge ygg-call-{uniqueid} mixing con chi chiama e la gamba",
          sorted(bridge_members(f"ygg-call-{caller['id']}") or []) == sorted([caller["id"], leg1["id"]]))
    check("chi chiama non ancora risposto", caller["state"] != "Up", caller["state"])
    time.sleep(64)
    check("squillo oltre 60 s senza interruzione", not a.ended and c and not c.ended
          and not a.final, f"a.final={a.final} c.ended={c and c.ended}")
    A.cancel(a)
    A.finish_call(a, 5)
    time.sleep(1)
    check("CANCEL di chi chiama: chiamato annullato, nessun canale rimasto",
          c.ended and not channels(), f"canali {[x['name'] for x in channels().values()]}")
    cleanup()


def v5_cause():
    log("=== v5: HANGUPCAUSE e DIALSTATUS scritti da ARI su chi chiama")
    set_global("V5_AFTER", "-")
    a = A.call("900", wait=False)
    wait_until(lambda: global_var("V5_AFTER") != "-", 5)
    after = global_var("V5_AFTER")
    note("risposte ARI", str(V5))
    status, hcause, ycause = (after.split("|") + ["", "", ""])[:3]
    check("DIALSTATUS scritta da ARI letta dal dialplan", status == "BUSY", after)
    check("HANGUPCAUSE scritta da ARI senza effetto sul dialplan", hcause != "17", after)
    check("YGG_DIALCAUSE scritta da ARI letta dal dialplan", ycause == "17", after)
    try:
        A.finish_call(a, 5)
    except RuntimeError:
        pass
    cleanup()


def answered_call(exten, callee, hold=None):
    a = A.call(exten, wait=False)
    d = callee.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    return a, d


def v1_early():
    log("=== v1: 180, 183 con audio e risposta attraverso bridge e gamba")
    for plain in (False, True):
        set_global("SPIKE_PLAIN", "1" if plain else "0")
        tag = "dial" if plain else "stasis"
        B.answer_after = 3.0
        a = A.call("101", wait=False)
        b = B.wait_incoming(timeout=6)
        time.sleep(1.5)
        chans = by_prefix("PJSIP/acme-100")
        before = chans[0]["state"] if chans else "-"
        A.finish_call(a, 10)
        codes = [p[0] for p in a.provisional]
        check(f"[{tag}] 180 a chi chiama prima della risposta", 180 in codes, str(codes))
        check(f"[{tag}] chi chiama non risposto durante lo squillo", before in ("Ring", "Ringing"), before)
        check(f"[{tag}] 200 OK dopo la risposta del chiamato", a.final and a.final[0] == 200
              and a.t_final - a.t_invite >= 2.5, f"{a.final} a {a.t_final - a.t_invite:.1f} s")
        A.bye(a)
        time.sleep(0.5)
        cleanup()
        set_global("SPIKE_PLAIN", "1" if plain else "0")
        T.mode = "early"
        a = A.call("0612345678", wait=False)
        t = T.wait_incoming(timeout=6)
        time.sleep(0.3)
        rtp = A.rtp_in(1.5)
        A.finish_call(a, 10)
        codes = [(p[0], p[1]) for p in a.provisional]
        check(f"[{tag}] 183 con SDP a chi chiama dal trunk", (183, True) in codes, str(codes))
        check(f"[{tag}] audio prima della risposta (> 40 pacchetti in 1,5 s)", rtp > 40, f"{rtp}")
        check(f"[{tag}] 200 OK alla risposta del trunk", a.final and a.final[0] == 200, str(a.final))
        A.bye(a)
        time.sleep(0.5)
        cleanup()


def v3_import():
    log("=== v3: IMPORT e SHARED per uniqueid")
    B.answer_after = 1.0
    a = A.call("101", wait=False)
    b = B.wait_incoming(timeout=6)
    s = wait_session()
    time.sleep(0.3)
    leg2 = f"{s.leg}-2" if s else "-"
    _, frm = chan_var(leg2, "YGG_SC_FROM")
    _, cid_all = chan_var(leg2, "CALLERID(all)")
    check("YGG_SC_FROM = uniqueid di chi chiama", s and frm == s.uniqueid, f"{frm}")
    check("CALLERID(all) importato sul ;2", cid_all == '"Mario" <100>', repr(cid_all))
    check("From dell'INVITE al chiamato con nome e numero di chi chiama",
          b and "Mario" in (b.from_hdr or "") and "100@" in (b.from_hdr or ""), b and b.from_hdr)
    A.finish_call(a, 10)
    A.bye(a)
    time.sleep(0.5)
    cleanup()
    C.mode = "busy"
    a = A.call("102", wait=False)
    s = wait_session()
    A.finish_call(a, 10)
    check("SHARED(YGG_SC_RESULT) letta da ARI su chi chiama", s and s.result == "BUSY,17", repr(s and s.result))
    check("486 a chi chiama", a.final and a.final[0] == 486, str(a.final))
    cleanup()


def v6_hold():
    log("=== v6: attesa del chiamato e di chi chiama")
    for plain in (False, True):
        tag = "dial" if plain else "stasis"
        set_global("SPIKE_PLAIN", "1" if plain else "0")
        mark = REC.mark()
        a, b = answered_call("101", B)
        time.sleep(1)
        B.reinvite(b, "sendonly")
        time.sleep(0.5)
        rtp = A.rtp_in(2)
        held = REC.wait(lambda e: e["type"] == "ChannelHold" and "acme-101" in e["channel"]["name"],
                        mark=mark, timeout=1)
        check(f"[{tag}] il chiamato mette in attesa: musica a chi chiama (> 50 pacchetti in 2 s)",
              rtp > 50, f"{rtp}")
        check(f"[{tag}] ChannelHold sul telefono del chiamato", held is not None)
        B.reinvite(b, "sendrecv")
        time.sleep(0.5)
        A.reinvite(a, "sendonly")
        time.sleep(0.5)
        rtp = B.rtp_in(2)
        held = REC.wait(lambda e: e["type"] == "ChannelHold" and "acme-100" in e["channel"]["name"],
                        mark=mark, timeout=1)
        check(f"[{tag}] chi chiama mette in attesa: musica al chiamato (> 50 pacchetti in 2 s)",
              rtp > 50, f"{rtp}")
        check(f"[{tag}] ChannelHold sul telefono di chi chiama", held is not None)
        A.reinvite(a, "sendrecv")
        A.bye(a)
        time.sleep(0.5)
        cleanup()


def v8_record():
    log("=== v8: tasto *1 di chi chiama attraverso bridge e gamba")
    mark = REC.mark()
    a, b = answered_call("111", B)
    time.sleep(1)
    A.info_dtmf(a, "*")
    time.sleep(0.15)
    A.info_dtmf(a, "1")
    time.sleep(3)
    chans, _ = show_state("dopo *1")
    mons = {}
    for c in chans.values():
        st, v = chan_var(c["id"], "TOUCH_MIXMONITOR_OUTPUT")
        mons[c["name"]] = v
    note("TOUCH_MIXMONITOR_OUTPUT dei canali", str(mons))
    check("il tratto registrato parte (TOUCH_MIXMONITOR_OUTPUT su un canale)", any(mons.values()), str(mons))
    A.bye(a)
    ev = REC.wait(lambda e: e["type"] == "ChannelUserevent"
                  and "on_demand" in json.dumps(e.get("userevent", {})), mark=mark, timeout=5)
    check("l'hangup handler di chi chiama emette il suo UserEvent", ev is not None,
          json.dumps(ev.get("userevent")) if ev else "nessuno")
    if ev:
        note("UserEvent recording", json.dumps(ev.get("userevent")))
    time.sleep(0.5)
    cleanup()


def v9_inherited():
    log("=== v9: variabili ereditate")
    C.answer_after = 1.0
    a = A.call("112", wait=False)
    c = C.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    time.sleep(0.3)
    callee = by_prefix("PJSIP/acme-102")
    cid = callee[0]["id"] if callee else "-"
    _, xclass = chan_var(cid, "YGG_XCLASS")
    _, trunk = chan_var(cid, "YGG_REC_TRUNK")
    check("YGG_XCLASS e YGG_REC_TRUNK arrivano al chiamato", xclass == "base" and trunk == "prov",
          f"{xclass!r} {trunk!r}")
    s = next(iter(SESS.values()), None)
    leg1 = s.leg if s else "-"
    _, l1 = chan_var(leg1, "SPIKE_NOT_IMPORTED")
    _, l2 = chan_var(f"{leg1}-2", "SPIKE_NOT_IMPORTED")
    _, cc = chan_var(cid, "SPIKE_NOT_IMPORTED")
    note("variabile __SPIKE_NOT_IMPORTED (non importata) su ;1, ;2, chiamato", f"{l1!r} {l2!r} {cc!r}")
    A.bye(a)
    time.sleep(0.5)
    cleanup()


def v10_codes():
    log("=== v10: codici verso chi chiama con le due strade")
    cases = [("102", "busy", "occupato, 486 dal telefono"),
             ("104", None, "Busy() del dialplan dopo CHANUNAVAIL"),
             ("103", None, "non registrato"),
             ("105", None, "Hangup() dopo CHANUNAVAIL"),
             ("106", None, "Hangup(${YGG_DIALCAUSE}) dopo CHANUNAVAIL"),
             ("0612345678", "tbusy", "trunk occupato, poi Hangup() della rotta"),
             ("101", "ring", "nessuna risposta verso la voicemail")]
    seen = {}
    for exten, cmode, desc in cases:
        for plain in (False, True):
            set_global("SPIKE_PLAIN", "1" if plain else "0")
            if cmode == "busy":
                C.mode = "busy"
            if cmode == "ring":
                B.mode = "ring"
            if cmode == "tbusy":
                T.mode = "busy"
            a = A.call(exten, wait=False)
            A.finish_call(a, 15)
            seen[(exten, plain)] = (a.final[1] if a.final else None,
                                    [p[0] for p in a.provisional])
            log(f"v10 {exten} {'dial' if plain else 'stasis'}: {seen[(exten, plain)]}")
            if a.final and a.final[0] == 200:
                time.sleep(2)
                A.bye(a)
            time.sleep(0.5)
            cleanup()
        same = seen[(exten, False)] == seen[(exten, True)]
        detail = f"stasis {seen[(exten, False)]} / dial {seen[(exten, True)]}"
        if desc.startswith("Hangup() dopo") or desc.startswith("trunk occupato"):
            # Hangup() senza causa: la causa del Dial non c'è sulla strada di Stasis
            # (V5), quindi il codice cambia; il generatore usa Hangup(${YGG_DIALCAUSE}).
            check(f"{desc}: codice diverso (causa assente, Ruling del Task 1)", not same, detail)
        else:
            check(f"{desc}: stessa risposta finale e stessi provvisori", same, detail)


# ------------------------------------------------------------ V7 e fixture
def refer_ok(phone, dlg, target):
    code = phone.refer(dlg, target)
    frag = phone.wait_notify_final(dlg)
    return code == 202 and frag == "SIP/2.0 200 OK", f"{code} {frag!r}"


def scene_internal_answered():
    a, b = answered_call("101", B)
    time.sleep(2)
    A.bye(a)
    return a.final and a.final[0] == 200


def scene_internal_no_answer_voicemail():
    B.mode = "ring"
    a = A.call("101", wait=False)
    A.finish_call(a, 15)
    time.sleep(3)
    A.bye(a)
    return a.final and a.final[0] == 200


def scene_busy():
    C.mode = "busy"
    a = A.call("102", wait=False)
    A.finish_call(a, 10)
    return a.final and a.final[0] == 486


def scene_outbound_answered():
    a, t = answered_call("0612345678", T)
    time.sleep(2)
    A.bye(a)
    return a.final and a.final[0] == 200 and t is not None


def scene_inbound_answered():
    a = T.call("0612000100", wait=False)
    b = B.wait_incoming(timeout=6)
    T.finish_call(a, 10)
    time.sleep(2)
    T.bye(a)
    return a.final and a.final[0] == 200 and b is not None


def scene_callee_blind_transfer():
    a, b = answered_call("101", B)
    time.sleep(1)
    ok, detail = refer_ok(B, b, "sip:102@127.0.0.1:5060")
    c = C.wait_incoming(timeout=6)
    B.bye(b)
    time.sleep(2)
    talking = not a.ended and c is not None and not c.ended
    check("chiamato trasferisce (cieco): REFER e NOTIFY 200, A e C in linea", ok and talking,
          f"{detail} a.ended={a.ended} c={c}")
    A.bye(a)
    return ok and talking


def scene_caller_blind_transfer():
    a, b = answered_call("101", B)
    time.sleep(1)
    ok, detail = refer_ok(A, a, "sip:102@127.0.0.1:5060")
    c = C.wait_incoming(timeout=6)
    A.bye(a)
    time.sleep(2)
    talking = not b.ended and c is not None and not c.ended
    check("chi chiama trasferisce (cieco): REFER e NOTIFY 200, B e C in linea", ok and talking,
          f"{detail} b.ended={b.ended} c={c}")
    show_state("dopo il cieco di chi chiama")
    B.bye(b)
    return ok and talking


def scene_callee_attended_transfer():
    a, b = answered_call("101", B)
    time.sleep(1)
    B.reinvite(b, "sendonly")
    consult = B.call("102", wait=False)
    c = C.wait_incoming(timeout=6)
    B.finish_call(consult, 10)
    time.sleep(1)
    show_state("B in consultazione con C")
    ok, detail = refer_ok(B, b, replaces_uri("102", consult))
    time.sleep(1)
    B.bye(b)
    B.bye(consult)
    time.sleep(2)
    talking = not a.ended and c is not None and not c.ended
    check("chiamato trasferisce (assistito): REFER e NOTIFY 200, A e C in linea", ok and talking,
          f"{detail} a.ended={a.ended} c.ended={c and c.ended}")
    show_state("dopo l'assistito del chiamato")
    A.bye(a)
    return ok and talking


def scene_caller_attended_transfer():
    a, b = answered_call("101", B)
    time.sleep(1)
    A.reinvite(a, "sendonly")
    consult = A.call("102", wait=False)
    c = C.wait_incoming(timeout=6)
    A.finish_call(consult, 10)
    time.sleep(1)
    ok, detail = refer_ok(A, a, replaces_uri("102", consult))
    time.sleep(1)
    A.bye(a)
    A.bye(consult)
    time.sleep(2)
    talking = not b.ended and c is not None and not c.ended
    check("chi chiama trasferisce (assistito): REFER e NOTIFY 200, B e C in linea", ok and talking,
          f"{detail} b.ended={b.ended} c.ended={c and c.ended}")
    show_state("dopo l'assistito di chi chiama")
    B.bye(b)
    return ok and talking


def scene_ring_group_all():
    C.mode = "ring"
    B.answer_after = 1.5
    a = A.call("600", wait=False)
    b = B.wait_incoming(timeout=6)
    c = C.wait_incoming(timeout=6)
    A.finish_call(a, 10)
    time.sleep(2)
    A.bye(a)
    return a.final and a.final[0] == 200 and b is not None and c is not None


SCENES = {
    "internal_answered": scene_internal_answered,
    "internal_no_answer_voicemail": scene_internal_no_answer_voicemail,
    "busy": scene_busy,
    "outbound_answered": scene_outbound_answered,
    "inbound_answered": scene_inbound_answered,
    "callee_blind_transfer": scene_callee_blind_transfer,
    "caller_blind_transfer": scene_caller_blind_transfer,
    "callee_attended_transfer": scene_callee_attended_transfer,
    "ring_group_all": scene_ring_group_all,
}


def run_scene(name, plain):
    variant = "dial" if plain else "stasis"
    CURRENT["name"] = f"{name}-{variant}"
    log(f"=== scena {name} ({variant})")
    set_global("SPIKE_PLAIN", "1" if plain else "0")
    time.sleep(0.3)
    REC.record(f"/out/fixtures/{name}-{variant}.jsonl")
    ok = SCENES[name]()
    time.sleep(1.5)
    REC.record(None)
    check("scena riuscita", ok)
    with LOCK:
        open_sessions = [s.uniqueid for s in SESS.values() if s.state not in ("done",)]
    if not plain:
        check("nessuna sessione aperta a fine scena", not open_sessions, str(open_sessions))
    check("nessun canale rimasto a fine scena", not channels(),
          str([c["name"] for c in channels().values()]))
    cleanup()


def v7_transfers():
    log("=== v7: quattro trasferimenti con la strada di Stasis")
    for fn in (scene_callee_blind_transfer, scene_caller_blind_transfer,
               scene_callee_attended_transfer, scene_caller_attended_transfer):
        mark = CALLS.mark()
        fn()
        time.sleep(1.5)
        for ev in CALLS.since(mark):
            if ev["type"] in ("StasisStart", "StasisEnd", "ChannelEnteredBridge", "ChannelLeftBridge",
                              "BridgeBlindTransfer", "BridgeAttendedTransfer"):
                log("    v7", summarize(ev))
        check("nessun canale rimasto dopo il trasferimento", not channels(),
              str([c["name"] for c in channels().values()]))
        cleanup()


def fixtures():
    os.makedirs("/out/fixtures", exist_ok=True)
    for name in SCENES:
        for plain in (False, True):
            run_scene(name, plain)


TESTS = {
    "v2": v2_guard, "v4": v4_leg, "v5": v5_cause, "v1": v1_early, "v3": v3_import,
    "v6": v6_hold, "v8": v8_record, "v9": v9_inherited, "v10": v10_codes,
    "v7": v7_transfers, "fx": fixtures,
}


def main():
    wanted = sys.argv[1:] or list(TESTS)
    CALLS.connect()
    REC.connect()
    time.sleep(0.5)
    set_global("SPIKE_PLAIN", "0")
    for name in wanted:
        CURRENT["name"] = name
        try:
            TESTS[name]()
        except Exception as err:  # noqa: BLE001
            import traceback
            traceback.print_exc()
            check(f"prova completata senza eccezioni ({err!r})", False)
            if CALLS.ws is None:
                CALLS.connect()
            cleanup()
    failed = [r for r in RESULTS if not r[2]]
    log("=== riepilogo")
    for test, desc, ok in RESULTS:
        log(f"{'PASS' if ok else 'FAIL'} {test}: {desc}")
    log(f"fine: {len(RESULTS) - len(failed)} PASS, {len(failed)} FAIL")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
