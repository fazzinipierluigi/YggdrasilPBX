#!/usr/bin/env python3
"""Prova ARI dei servizi di chiamata (Fase 2, pezzo 4, Task 1).

Telefoni: UA SIP minimo su UDP (A=100:5071, B=200:5072, C=300:5073), perché
il telefono che trasferisce in modo assistito deve tenere due dialoghi con
Call-ID diversi e scrivere nel Refer-To i tag scelti da Asterisk per il
secondo: uno scenario SIPp lega una chiamata a un solo Call-ID.
Driver ARI: REST con urllib, eventi con python3-websocket. App Stasis «spike».

Prove: a0 (cieco verso il lotto), a1 a2 a3 (assistito verso il lotto), b1 b2 (TIMEOUT(absolute)),
c1 c2 c3 (trasferimenti da un bridge mixing), d (WebSocket chiuso e riaperto).
"""
import base64
import json
import queue
import random
import re
import socket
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
    shown = {k: v for k, v in params.items()}
    log(f"ARI {method} {path} {shown} -> {status}")
    return status, data


def channels():
    return {c["id"]: c for c in ari("GET", "/channels")[1]}


def show_state(title):
    chans = channels()
    bridges = ari("GET", "/bridges")[1]
    app = ari("GET", "/applications/spike")[1]
    log(f"--- stato ({title})")
    for c in chans.values():
        log(f"    canale {c['name']} id={c['id']} state={c['state']} "
            f"dialplan={c['dialplan']['context']},{c['dialplan']['exten']},{c['dialplan']['priority']}"
            f" app={c['dialplan'].get('app_name')}")
    for b in bridges:
        names = [chans.get(i, {}).get("name", i) for i in b["channels"]]
        log(f"    bridge {b['id']} type={b['bridge_type']} tech={b['technology']} "
            f"class={b['bridge_class']} canali={names}")
    names = [chans.get(i, {}).get("name", i) for i in app.get("channel_ids", [])]
    log(f"    app spike: canali={names} bridge={app.get('bridge_ids')}")
    return chans, bridges, app


# --------------------------------------------------------------- ARI eventi
class Events:
    """WebSocket degli eventi dell'app; registra tutto e lancia l'handler."""

    def __init__(self, handler):
        self.handler = handler
        self.events = []
        self.cond = threading.Condition()
        self.ws = None
        self.thread = None
        self.dump = open("/out/events.jsonl", "a")

    def connect(self):
        url = "ws://127.0.0.1:8088/ari/events?app=spike&api_key=spike:spike"
        self.ws = websocket.create_connection(url, timeout=None)
        self.thread = threading.Thread(target=self._loop, args=(self.ws,), daemon=True)
        self.thread.start()
        log("WS aperto")

    def close(self):
        ws, self.ws = self.ws, None
        ws.close()
        self.thread.join(5)
        log("WS chiuso")

    def _loop(self, ws):
        while True:
            try:
                raw = ws.recv()
            except Exception:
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


def chan_name(obj):
    return obj["name"] if isinstance(obj, dict) and "name" in obj else None


def summarize(ev):
    kind = ev["type"]
    out = [kind]
    if "channel" in ev:
        out.append(f"channel={ev['channel']['name']}({ev['channel']['id']})")
    if kind == "StasisStart":
        out.append(f"args={ev.get('args')}")
        if "replace_channel" in ev:
            out.append(f"replace_channel={chan_name(ev['replace_channel'])}({ev['replace_channel']['id']})")
    if "bridge" in ev:
        out.append(f"bridge={ev['bridge']['id']}")
    if kind in ("BridgeAttendedTransfer", "BridgeBlindTransfer", "ChannelTransfer"):
        for key in ("result", "is_external", "context", "exten", "destination_type",
                    "destination_application", "destination_bridge",
                    "destination_link_first_leg", "destination_link_second_leg",
                    "destination_threeway_channel", "destination_threeway_bridge",
                    "state", "refer_to", "referred_by"):
            if key in ev:
                out.append(f"{key}={ev[key] if not isinstance(ev[key], dict) else chan_name(ev[key]) or ev[key]}")
        for key in ("transferer_first_leg", "transferer_second_leg", "transferer",
                    "transferee", "transfer_target", "replace_channel"):
            if key in ev:
                out.append(f"{key}={chan_name(ev[key])}")
        for key in ("transferer_first_leg_bridge", "transferer_second_leg_bridge"):
            if key in ev:
                out.append(f"{key}={ev[key]['id']}({ev[key]['bridge_type']})")
    if kind == "ChannelVarset":
        out.append(f"{ev.get('variable')}={ev.get('value')}")
    if kind in ("ChannelHangupRequest", "ChannelDestroyed"):
        out.append(f"cause={ev.get('cause')} {ev.get('cause_txt', '')}".strip())
    return " ".join(out)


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

    def __repr__(self):
        return f"{self.phone.user}:{self.call_id[:10]}"


class Phone:
    def __init__(self, user, port):
        self.user = user
        self.port = port
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("127.0.0.1", port))
        self.dialogs = {}
        self.responses = {}
        self.inbox = queue.Queue()
        self.auto_answer = True
        self.lock = threading.Lock()
        threading.Thread(target=self._loop, daemon=True).start()
        # RTP: si contano solo i pacchetti ricevuti (musica d'attesa sì o no).
        self.rtp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.rtp.bind(("127.0.0.1", port + 1000))
        self.rtp_packets = 0
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    def _rtp_loop(self):
        while True:
            self.rtp.recvfrom(2048)
            self.rtp_packets += 1

    def rtp_in(self, seconds):
        """Pacchetti RTP ricevuti in una finestra di `seconds` secondi."""
        before = self.rtp_packets
        time.sleep(seconds)
        return self.rtp_packets - before

    # -- rete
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
            key = (call_id, cseq)
            with self.lock:
                q = self.responses.setdefault(key, queue.Queue())
            q.put((code, headers, body))
            return
        method = start.split()[0]
        dlg = self.dialogs.get(call_id)
        if method == "INVITE" and dlg is None:
            self._incoming_invite(headers, addr)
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

    def _incoming_invite(self, headers, addr):
        call_id = hget(headers, "call-id")
        local_tag = rand()
        dlg = Dialog(self, call_id, local_tag, uri_of(hget(headers, "to")),
                     uri_of(hget(headers, "from")), uac=False)
        dlg.remote_tag = tag_of(hget(headers, "from"))
        dlg.remote_target = uri_of(hget(headers, "contact"))
        dlg.from_hdr = hget(headers, "from")
        dlg.to_hdr = hget(headers, "to")
        self.dialogs[call_id] = dlg
        self.inbox.put(dlg)
        log(f"telefono {self.user}: INVITE ricevuto da {dlg.from_hdr} ({dlg})")
        self.reply(headers, 180, "Ringing", dlg=dlg, addr=addr)
        if self.auto_answer:
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)

    def sdp(self):
        return ("v=0\r\no=ua 1 1 IN IP4 127.0.0.1\r\ns=-\r\nc=IN IP4 127.0.0.1\r\nt=0 0\r\n"
                f"m=audio {self.port + 1000} RTP/AVP 8\r\na=rtpmap:8 PCMA/8000\r\na=sendrecv\r\n")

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
            lines.append(f"Contact: <sip:{self.user}@127.0.0.1:{self.port}>")
        body = self.sdp() if sdp else ""
        if body:
            lines.append("Content-Type: application/sdp")
        lines.append(f"Content-Length: {len(body)}")
        self.send("\r\n".join(lines) + "\r\n\r\n" + body, addr)

    # -- richieste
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

    def _final(self, q, timeout=10):
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                return None, None
            try:
                code, headers, body = q.get(timeout=left)
            except queue.Empty:
                return None, None
            if code >= 200:
                return code, headers

    def call(self, exten, timeout=15):
        """INVITE verso Asterisk; ritorna il dialogo confermato."""
        dlg = Dialog(self, rand(16) + "@spike", rand(), f"sip:{self.user}@127.0.0.1",
                     f"sip:{exten}@127.0.0.1", uac=True)
        self.dialogs[dlg.call_id] = dlg
        uri = f"sip:{exten}@127.0.0.1:5060"
        q, branch = self._request(dlg, "INVITE", uri, sdp=True)
        code, headers = self._final(q, timeout)
        if code is None:
            raise RuntimeError(f"{self.user} -> {exten}: nessuna risposta finale")
        dlg.remote_tag = tag_of(hget(headers, "to"))
        if code >= 300:
            self._request(dlg, "ACK", uri, branch=branch, cseq=1)
            raise RuntimeError(f"{self.user} -> {exten}: {code}")
        dlg.remote_target = uri_of(hget(headers, "contact"))
        self._request(dlg, "ACK", dlg.remote_target, cseq=1)
        log(f"telefono {self.user}: chiamata a {exten} confermata ({dlg}, tag locale "
            f"{dlg.local_tag}, tag di Asterisk {dlg.remote_tag})")
        return dlg

    def refer(self, dlg, refer_to):
        dlg.cseq += 1
        q, _ = self._request(dlg, "REFER", dlg.remote_target,
                             extra=[f"Refer-To: <{refer_to}>",
                                    f"Referred-By: <sip:{self.user}@127.0.0.1>"])
        code, _ = self._final(q)
        log(f"telefono {self.user}: REFER su {dlg} Refer-To <{refer_to}> -> {code}")
        return code

    def bye(self, dlg):
        if dlg.ended:
            return None
        dlg.cseq += 1
        q, _ = self._request(dlg, "BYE", dlg.remote_target)
        code, _ = self._final(q, 5)
        dlg.ended = True
        dlg.ended_by = "local"
        log(f"telefono {self.user}: BYE su {dlg} -> {code}")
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
        while not self.inbox.empty():
            self.inbox.get()


A = Phone("100", 5071)
B = Phone("200", 5072)
C = Phone("300", 5073)


def replaces_uri(exten, dlg):
    """Refer-To con Replaces del dialogo di consultazione (visto da A, UAC)."""
    rep = f"{dlg.call_id};to-tag={dlg.remote_tag};from-tag={dlg.local_tag}"
    return f"sip:{exten}@127.0.0.1:5060?Replaces={urllib.parse.quote(rep, safe='')}"


# --------------------------------------------------------------- app Stasis
MODE = {"park": "alone"}
BRIDGES = {}


def handler(ev):
    kind = ev["type"]
    if kind != "StasisStart":
        return
    ch = ev["channel"]
    args = ev.get("args", [])
    if "replace_channel" in ev:
        return  # canale entrato per sostituzione: lo si guarda soltanto
    if args == ["park"]:
        ari_log("POST", f"/channels/{ch['id']}/answer")
        if MODE["park"] == "alone":
            ari_log("POST", f"/channels/{ch['id']}/moh")
        else:
            _, br = ari_log("POST", "/bridges", type="mixing", name="lot")
            BRIDGES["lot"] = br["id"]
            ari_log("POST", f"/bridges/{br['id']}/addChannel", channel=ch["id"])
            ari_log("POST", f"/bridges/{br['id']}/moh")
    elif args == ["abs"]:
        ari_log("POST", f"/channels/{ch['id']}/answer")
    elif args == ["bridge"]:
        ari_log("POST", f"/channels/{ch['id']}/answer")
        _, br = ari_log("POST", "/bridges", type="mixing", name="talk")
        BRIDGES["talk"] = br["id"]
        ari_log("POST", f"/bridges/{br['id']}/addChannel", channel=ch["id"])
        ari_log("POST", "/channels", endpoint="PJSIP/200", app="spike",
                appArgs=f"leg,{br['id']}", callerId="100", originator=ch["id"])
    elif len(args) == 2 and args[0] == "leg":
        ari_log("POST", f"/bridges/{args[1]}/addChannel", channel=ch["id"])


EV = Events(handler)


def cleanup():
    for cid in channels():
        ari("DELETE", f"/channels/{cid}")
    deadline = time.time() + 10
    while channels() and time.time() < deadline:
        time.sleep(0.2)
    for b in ari("GET", "/bridges")[1]:
        ari("DELETE", f"/bridges/{b['id']}")
    for p in (A, B, C):
        p.reset()
    BRIDGES.clear()
    time.sleep(0.5)


def by_name(prefix):
    return [c for c in channels().values() if c["name"].startswith(prefix)]


def types_since(mark):
    return [summarize(e) for e in EV.since(mark)]


# --------------------------------------------------------------- verifiche
RESULTS = []
CURRENT = {"name": "?"}


def check(desc, cond, detail=""):
    """Registra un fatto verificato: PASS o FAIL, con il dettaglio osservato."""
    ok = bool(cond)
    RESULTS.append((CURRENT["name"], desc, ok))
    log(f"{'PASS' if ok else 'FAIL'} {CURRENT['name']}: {desc}" + (f" ({detail})" if detail else ""))
    return ok


def reset_globals():
    """T_HIT e AFTER_701 a «-» all'inizio di ogni prova: niente valori rimasti da quella prima."""
    for var in ("T_HIT", "AFTER_701"):
        status, _ = ari("POST", "/asterisk/variable", variable=var, value="-")
        if status != 204 or global_var(var) != "-":
            raise RuntimeError(f"azzeramento di {var} fallito")


def global_var(name):
    status, data = ari("GET", "/asterisk/variable", variable=name)
    return data.get("value", "") if isinstance(data, dict) else ""


def find_event(mark, pred):
    for ev in EV.since(mark):
        if pred(ev):
            return ev
    return None


def wait_ended(dlg, seconds):
    deadline = time.time() + seconds
    while not dlg.ended and time.time() < deadline:
        time.sleep(0.05)
    return dlg.ended


def check_refer(code, frag):
    check("REFER accettato con 202", code == 202, f"codice {code}")
    check("NOTIFY finale «SIP/2.0 200 OK»", frag == "SIP/2.0 200 OK", repr(frag))


def ids_by_prefix(chans, prefix):
    return [i for i, c in chans.items() if c["name"].startswith(prefix)]


# --------------------------------------------------------------- prove
def attended_to_lot(mode, exten="700"):
    MODE["park"] = mode
    log(f"=== a ({mode}, {exten}): A parla con B, consulta {exten} (Stasis), REFER con Replaces")
    ab = A.call("200")
    b_dlg = B.wait_incoming()
    time.sleep(0.5)
    chans, _, _ = show_state("A-B in Dial nativo")
    b_id = ids_by_prefix(chans, "PJSIP/200")[0]
    mark = EV.mark()
    consult = A.call(exten)
    t_consult = time.time()
    ev = EV.wait(lambda e: e["type"] == "StasisStart", mark=mark)
    consult_id = ev["channel"]["id"]
    time.sleep(1)
    show_state("consultazione in Stasis")
    log("TIMEOUT(absolute) del canale di consultazione:",
        ari("GET", f"/channels/{consult_id}/variable", variable="TIMEOUT(absolute)"))
    mark = EV.mark()
    code = A.refer(ab, replaces_uri(exten, consult))
    frag = A.wait_notify_final(ab)
    check_refer(code, frag)
    time.sleep(2)
    log(f"dialoghi di A: A-B ended={ab.ended} by={ab.ended_by}; "
        f"consultazione ended={consult.ended} by={consult.ended_by}; B ended={b_dlg.ended}")
    A.bye(ab)
    A.bye(consult)
    time.sleep(1)
    chans, bridges, app = show_state("dopo il trasferimento")
    in_app = set(app.get("channel_ids", []))
    in_bridges = {i for b in bridges for i in b["channels"]}
    start = find_event(mark, lambda e: e["type"] == "StasisStart" and "replace_channel" in e)
    att = find_event(mark, lambda e: e["type"] == "BridgeAttendedTransfer")
    check("StasisStart con replace_channel = canale di consultazione",
          start and start["replace_channel"]["id"] == consult_id,
          summarize(start) if start else "nessuno")
    check("dialogo di B ancora aperto dopo il trasferimento", not b_dlg.ended)
    if mode == "alone":
        check("il canale che entra è quello di B", start and start["channel"]["id"] == b_id)
        check("StasisStart del canale sostituito con args=[]", start and start.get("args") == [])
        check("canale di B nell'app", b_id in in_app, f"app={sorted(in_app)}")
        check("canale di B in nessun bridge", b_id not in in_bridges)
        check("BridgeAttendedTransfer con destination_type=application",
              att and att.get("destination_type") == "application"
              and att["transferee"]["id"] == b_id,
              summarize(att) if att else "nessuno")
        t_after = time.time() - t_consult
        packets = B.rtp_in(2)
        check("B riceve musica d'attesa (> 50 pacchetti RTP in 2 s) senza nuovo POST moh",
              packets > 50, f"{packets} pacchetti, misurati da {t_after:.1f} a "
              f"{t_after + 2:.1f} s dall'ingresso della consultazione, circa 3 s dopo il REFER")
        if exten == "702":
            status, val = ari("GET", f"/channels/{b_id}/variable", variable="TIMEOUT(absolute)")
            residuo = float(val.get("value", "0")) if isinstance(val, dict) else 0.0
            check("TIMEOUT(absolute) passato al canale di B", residuo > 0, f"residuo {residuo} s")
            wait_ended(b_dlg, max(12 - (time.time() - t_consult), 0))
            elapsed = time.time() - t_consult
            check("B chiuso dal limite a circa 8 s dall'ingresso nel lotto",
                  b_dlg.ended and 7.0 <= elapsed <= 9.5, f"{elapsed:.1f} s, chiuso={b_dlg.ended}")
            hit = global_var("T_HIT")
            check("estensione T eseguita dal canale di B", hit.startswith(chans[b_id]["name"] + " "),
                  f"T_HIT={hit!r}")
    else:
        check("entra un Local/_attended, non il canale di B",
              start and start["channel"]["name"].startswith("Local/_attended@transfer"),
              summarize(start) if start else "nessuno")
        check("canale di B fuori dall'app", b_id not in in_app, f"app={sorted(in_app)}")
        check("nessun BridgeAttendedTransfer consegnato all'app", att is None)
    cleanup()


def blind_to_lot():
    log("=== a0: A parla con B (Dial nativo), REFER cieco verso 702 (TIMEOUT 8 s + Stasis)")
    MODE["park"] = "alone"
    ab = A.call("200")
    b_dlg = B.wait_incoming()
    time.sleep(0.5)
    chans, _, _ = show_state("A-B in Dial nativo")
    b_id = ids_by_prefix(chans, "PJSIP/200")[0]
    mark = EV.mark()
    t_refer = time.time()
    code = A.refer(ab, "sip:702@127.0.0.1:5060")
    frag = A.wait_notify_final(ab)
    check_refer(code, frag)
    ev = EV.wait(lambda e: e["type"] == "StasisStart", mark=mark)
    A.bye(ab)
    check("il canale di B entra in Stasis con args=[\"park\"] del dialplan",
          ev and ev["channel"]["id"] == b_id and ev.get("args") == ["park"],
          summarize(ev) if ev else "nessuno")
    time.sleep(1)
    show_state("dopo il cieco verso il lotto")
    wait_ended(b_dlg, max(t_refer + 12 - time.time(), 0))
    elapsed = time.time() - t_refer
    check("B chiuso dal limite a circa 8 s dal REFER", b_dlg.ended and 7.0 <= elapsed <= 9.5,
          f"{elapsed:.1f} s, chiuso={b_dlg.ended}")
    cleanup()


def absolute_timeout_ws_closed():
    log("=== b1: TIMEOUT(absolute)=6 dal dialplan, Stasis, WebSocket chiuso")
    t_start = time.time()
    mark = EV.mark()
    dlg = A.call("701")
    ev = EV.wait(lambda e: e["type"] == "StasisStart" and e.get("args") == ["abs"], mark=mark)
    name = ev["channel"]["name"]
    EV.close()
    t_closed = time.time()
    wait_ended(dlg, 15)
    elapsed = time.time() - t_start
    log(f"BYE ad A dopo {elapsed:.1f} s dall'INVITE ({time.time() - t_closed:.1f} s dalla "
        f"chiusura del WS): ended={dlg.ended}")
    check("A riceve BYE a circa 6 s con il WebSocket chiuso", dlg.ended and 5.5 <= elapsed <= 7.0,
          f"{elapsed:.1f} s")
    check("canale sparito da GET /channels", name not in [c["name"] for c in channels().values()])
    hit, after = global_var("T_HIT"), global_var("AFTER_701")
    check("estensione T eseguita da quel canale", hit.startswith(name + " "), f"T_HIT={hit!r}")
    check("priorità dopo Stasis() non eseguita", after == "-", f"AFTER_701={after!r}")
    EV.connect()
    cleanup()


def absolute_timeout_cancel():
    log("=== b2: TIMEOUT(absolute)=6, poi POST variable TIMEOUT(absolute)=0, poi =3")
    mark = EV.mark()
    dlg = A.call("701")
    ev = EV.wait(lambda e: e["type"] == "StasisStart" and e.get("args") == ["abs"], mark=mark)
    cid, name = ev["channel"]["id"], ev["channel"]["name"]
    # controllo per la prova a: canale in Stasis risposto, senza musica d'attesa
    packets = A.rtp_in(1.5)
    check("controllo: nessun RTP in Stasis senza musica d'attesa", packets == 0, f"{packets} pacchetti")
    time.sleep(0.5)
    status, _ = ari_log("POST", f"/channels/{cid}/variable", variable="TIMEOUT(absolute)", value="0")
    check("POST variable TIMEOUT(absolute)=0 accettato", status == 204, f"stato {status}")
    status, val = ari_log("GET", f"/channels/{cid}/variable", variable="TIMEOUT(absolute)")
    check("TIMEOUT(absolute) letto come 0", isinstance(val, dict) and val.get("value") == "0", str(val))
    time.sleep(10)
    check("A ancora in linea a 12 s dall'ingresso (limite di 6 s annullato)", not dlg.ended)
    t_set = time.time()
    ari_log("POST", f"/channels/{cid}/variable", variable="TIMEOUT(absolute)", value="3")
    wait_ended(dlg, 10)
    elapsed = time.time() - t_set
    check("rinnovo a 3 s: A chiuso a circa 3 s", dlg.ended and 2.5 <= elapsed <= 4.0, f"{elapsed:.1f} s")
    check("StasisEnd ricevuto con il WebSocket aperto",
          EV.wait(lambda e: e["type"] == "StasisEnd" and e["channel"]["id"] == cid, mark=mark, timeout=2))
    hit = global_var("T_HIT")
    check("estensione T eseguita da quel canale", hit.startswith(name + " "), f"T_HIT={hit!r}")
    cleanup()


def setup_bridge_call():
    mark = EV.mark()
    ab = A.call("800")
    b_dlg = B.wait_incoming()
    EV.wait(lambda e: e["type"] == "ChannelEnteredBridge" and "200" in e["channel"]["name"],
            mark=mark)
    time.sleep(1)
    chans, bridges, _ = show_state("A e B nel bridge mixing")
    a_id = ids_by_prefix(chans, "PJSIP/100")[0]
    b_id = ids_by_prefix(chans, "PJSIP/200")[0]
    bridge = bridges[0]["id"]
    check("A e B nello stesso bridge mixing dell'app",
          sorted(bridges[0]["channels"]) == sorted([a_id, b_id])
          and bridges[0]["bridge_class"] == "stasis")
    return ab, b_dlg, a_id, b_id, bridge


def bridge_members(bridge):
    for b in ari("GET", "/bridges")[1]:
        if b["id"] == bridge:
            return b["channels"]
    return []


def bridge_blind(who):
    log(f"=== c ({who} cieco): conversazione nel bridge mixing, {who} manda REFER cieco verso 300")
    ab, b_dlg, a_id, b_id, bridge = setup_bridge_call()
    phone, dlg, other = (A, ab, b_dlg) if who == "A" else (B, b_dlg, ab)
    xfer_id, other_id = (a_id, b_id) if who == "A" else (b_id, a_id)
    mark = EV.mark()
    code = phone.refer(dlg, "sip:300@127.0.0.1:5060")
    c_dlg = C.wait_incoming()
    frag = phone.wait_notify_final(dlg)
    check_refer(code, frag)
    check("C squilla e risponde", c_dlg is not None)
    time.sleep(2)
    phone.bye(dlg)
    time.sleep(1)
    chans, _, _ = show_state(f"dopo il cieco di {who}")
    start = find_event(mark, lambda e: e["type"] == "StasisStart" and "replace_channel" in e)
    blind = find_event(mark, lambda e: e["type"] == "BridgeBlindTransfer")
    check("StasisStart di Local/300@phones;1 con replace_channel = chi trasferisce",
          start and start["channel"]["name"].startswith("Local/300@phones-")
          and start["replace_channel"]["id"] == xfer_id, summarize(start) if start else "nessuno")
    check("BridgeBlindTransfer result=Success sul bridge dell'app",
          blind and blind.get("result") == "Success" and blind["bridge"]["id"] == bridge
          and blind["transferee"]["id"] == other_id, summarize(blind) if blind else "nessuno")
    members = bridge_members(bridge)
    check("bridge dell'app = altra parte + Local",
          start and sorted(members) == sorted([other_id, start["channel"]["id"]]),
          str([chans.get(i, {}).get("name", i) for i in members]))
    check("altra parte e C in linea", not other.ended and c_dlg is not None and not c_dlg.ended)
    cleanup()


def bridge_attended():
    log("=== c2 (A assistito): conversazione nel bridge mixing, A consulta 300, REFER con Replaces")
    ab, b_dlg, a_id, b_id, bridge = setup_bridge_call()
    consult = A.call("300")
    c_dlg = C.wait_incoming()
    time.sleep(1)
    show_state("A in consultazione con C (Dial nativo)")
    mark = EV.mark()
    code = A.refer(ab, replaces_uri("300", consult))
    frag = A.wait_notify_final(ab)
    check_refer(code, frag)
    time.sleep(2)
    A.bye(ab)
    A.bye(consult)
    time.sleep(1)
    chans, _, _ = show_state("dopo l'assistito")
    start = find_event(mark, lambda e: e["type"] == "StasisStart" and "replace_channel" in e)
    att = find_event(mark, lambda e: e["type"] == "BridgeAttendedTransfer")
    check("StasisStart di Local/_attended;1 con replace_channel = prima gamba di A",
          start and start["channel"]["name"].startswith("Local/_attended@transfer-")
          and start["replace_channel"]["id"] == a_id, summarize(start) if start else "nessuno")
    check("BridgeAttendedTransfer destination_type=link, transferee B",
          att and att.get("result") == "Success" and att.get("destination_type") == "link"
          and att["transferee"]["id"] == b_id, summarize(att) if att else "nessuno")
    members = bridge_members(bridge)
    check("bridge dell'app = B + Local",
          start and sorted(members) == sorted([b_id, start["channel"]["id"]]),
          str([chans.get(i, {}).get("name", i) for i in members]))
    check("B e C in linea", not b_dlg.ended and not c_dlg.ended)
    cleanup()


def ws_reconnect():
    log("=== d: bridge mixing A-B e canale da solo in Stasis (MOH), WebSocket chiuso 8 s")
    MODE["park"] = "alone"
    ab, b_dlg, a_id, b_id, bridge = setup_bridge_call()
    mark = EV.mark()
    lone = C.call("700")
    EV.wait(lambda e: e["type"] == "StasisStart" and e.get("args") == ["park"], mark=mark)
    time.sleep(1)
    before = show_state("prima della chiusura")
    EV.close()
    time.sleep(8)
    after = show_state("WebSocket chiuso da 8 s")
    check("nessun BYE ai telefoni con il WebSocket chiuso",
          not (ab.ended or b_dlg.ended or lone.ended))
    mark = EV.mark()
    EV.connect()
    time.sleep(1)
    again = show_state("dopo la riconnessione")
    lists = [sorted(s[0]) for s in (before, after, again)]
    check("stessi canali in GET /channels prima, durante e dopo", lists[0] == lists[1] == lists[2]
          and len(lists[0]) == 3, str(lists))
    blists = [sorted((b["id"], tuple(sorted(b["channels"]))) for b in s[1]) for s in (before, after, again)]
    check("stesso bridge con A e B in GET /bridges", blists[0] == blists[1] == blists[2]
          and blists[0] == [(bridge, tuple(sorted([a_id, b_id])))], str(blists[2]))
    apps = [sorted(s[2].get("channel_ids", [])) for s in (before, after, again)]
    check("GET /applications/spike conserva i canali", apps[0] == apps[1] == apps[2], str(apps))
    check("nessuno StasisStart ripetuto alla riconnessione",
          find_event(mark, lambda e: e["type"] == "StasisStart") is None)
    ari_log("DELETE", f"/channels/{b_id}")
    check("eventi ripresi sul WebSocket nuovo (StasisEnd di B dopo DELETE)",
          EV.wait(lambda e: e["type"] == "StasisEnd" and e["channel"]["id"] == b_id,
                  mark=mark, timeout=5))
    cleanup()


TESTS = {
    "a0": blind_to_lot,
    "a1": lambda: attended_to_lot("alone"),
    "a3": lambda: attended_to_lot("alone", "702"),
    "a2": lambda: attended_to_lot("bridge"),
    "b1": absolute_timeout_ws_closed,
    "b2": absolute_timeout_cancel,
    "c1": lambda: bridge_blind("A"),
    "c2": bridge_attended,
    "c3": lambda: bridge_blind("B"),
    "d": ws_reconnect,
}


def main():
    wanted = sys.argv[1:] or list(TESTS)
    EV.connect()
    time.sleep(0.5)
    for name in wanted:
        CURRENT["name"] = name
        reset_globals()
        try:
            TESTS[name]()
        except Exception as err:  # noqa: BLE001
            check(f"prova completata senza eccezioni ({err!r})", False)
            if EV.ws is None:
                EV.connect()
            cleanup()
    failed = [r for r in RESULTS if not r[2]]
    log("=== riepilogo")
    for test, desc, ok in RESULTS:
        log(f"{'PASS' if ok else 'FAIL'} {test}: {desc}")
    log(f"fine: {len(RESULTS) - len(failed)} PASS, {len(failed)} FAIL")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
