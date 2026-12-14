#!/usr/bin/env python3
"""Telefono comandato di un interno, per la sezione 16k del test (voicemail e
conferenze).

Eseguito nel container SIPp dei telefoni con `run.sh pystart`. SIPp non sa
tenere viva una registrazione con la MWI fuori dialogo mentre fa altre
chiamate, né mandare DTMF RFC 4733 a tempo dentro un flusso RTP continuo:
questo telefono (come quelli della prova spike-voicemail, nella storia di git
e di attended.py) resta acceso per tutta la sezione e riceve i comandi uno
alla volta da `run.sh ctl`.

  vmphone.py --pbx IP:PORTA --user UTENTE --password PASSWORD --port PORTA
             --name NOME [--display NOME]

Con --display le chiamate in uscita portano quel nome nel From (per la
sezione 16l: un nome esterno che comincia come una formula).

Comandi: un file /work/NOME.cmd.ID con una riga «comando argomenti…»; la
risposta è /work/NOME.done.ID, «ok …» oppure «errore …». Ogni messaggio SIP
inviato o ricevuto e ogni evento (righe «EVENTO …») finiscono in
/work/NOME.msg, che `run.sh count` legge.

  reg                    REGISTER con l'autenticazione digest (Contact sulla
                         porta --port)
  mode ring|answer|busy  come rispondere alle chiamate in arrivo: squilla
                         senza rispondere (180 fino al CANCEL), risponde
                         (200 e RTP), occupato (486)
  answer                 risponde (200 e RTP) all'ultima chiamata in arrivo
                         che squilla nel modo ring
  call NUMERO [S]        INVITE autenticato; ok alla risposta 2xx entro S
                         secondi (predefinito 40), poi RTP in uscita
  tone on|off            tono a 440 Hz o silenzio nell'RTP in uscita
  dtmf CIFRE             DTMF RFC 4733 sul flusso RTP della chiamata
  bye                    chiude la chiamata
  refer NUMERO           trasferimento cieco della chiamata (REFER); ok
                         con la risposta 202 del PBX
  waitbye S              ok se il PBX chiude la chiamata entro S secondi
  incoming S             ok se arriva una chiamata entro S secondi
  waitcancel S           ok se la chiamata in arrivo è annullata entro S
  rtpin S MIN            ok se in S secondi arrivano almeno MIN pacchetti RTP
  mark                   da qui in poi contano solo le NOTIFY nuove
  mwi yes|no S           ok se dopo l'ultimo mark arriva una NOTIFY
                         message-summary con quel Messages-Waiting entro S
  sleep S                aspetta
  quit                   chiude tutto ed esce
"""
import argparse
import hashlib
import math
import os
import queue
import random
import re
import socket
import struct
import sys
import threading
import time
import warnings

with warnings.catch_warnings():
    warnings.simplefilter("ignore", DeprecationWarning)
    import audioop  # Python 3.11 di Debian 12: ancora presente

T0 = time.time()
WORK = "/work"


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
    """Indirizzo RTP e payload type di telephone-event dall'SDP del PBX."""
    ip = re.search(r"^c=IN IP4 (\S+)", body, re.M)
    port = re.search(r"^m=audio (\d+)", body, re.M)
    if not ip or not port:
        return None, None
    te = re.search(r"^a=rtpmap:(\d+) telephone-event/8000", body, re.M)
    return (ip.group(1), int(port.group(1))), (int(te.group(1)) if te else 101)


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
    """RTP in uscita: un pacchetto PCMA ogni 20 ms e i DTMF RFC 4733 con lo
    stesso SSRC e la stessa numerazione (lo strict RTP di Asterisk impara la
    sorgente prima delle cifre)."""

    def __init__(self, sock, remote, te_pt, phone):
        self.sock, self.remote, self.te_pt, self.phone = sock, remote, te_pt, phone
        self.ssrc = random.getrandbits(32)
        self.seq = random.getrandbits(16)
        self.ts = random.getrandbits(32)
        self.digits = queue.Queue()
        self.stopped = False
        threading.Thread(target=self._loop, daemon=True).start()

    def _send(self, pt, payload, marker=False, ts=None):
        head = struct.pack("!BBHII", 0x80, (0x80 if marker else 0) | pt, self.seq & 0xFFFF,
                           (self.ts if ts is None else ts) & 0xFFFFFFFF, self.ssrc)
        try:
            self.sock.sendto(head + payload, self.remote)
        except OSError:
            pass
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
            self._send(8, TONE[n % len(TONE)] if self.phone.tone else SILENCE)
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
        self.ended = threading.Event()
        self.cancelled = threading.Event()
        self.rtp = None
        self.invite_headers = None
        self.local_display = None


class Phone:
    def __init__(self, pbx, user, password, port, name, display=None):
        self.display = display
        self.pbx = pbx
        self.user = user
        self.password = password
        self.port = port
        self.name = name
        probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        probe.connect(pbx)
        self.ip = probe.getsockname()[0]
        probe.close()
        self.msg = open(f"{WORK}/{name}.msg", "a", buffering=1)
        self.msg_lock = threading.Lock()
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.sock.bind(("0.0.0.0", port))
        self.rtp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.rtp.bind(("0.0.0.0", 0))
        self.rtp_port = self.rtp.getsockname()[1]
        self.rtp_packets = 0
        self.tone = False
        self.mode = "ring"
        self.dialogs = {}
        self.current = None
        self.incoming = queue.Queue()
        self.responses = {}
        self.mwi = []  # (istante, valore di Messages-Waiting)
        self.mark_at = time.time()
        self.lock = threading.Lock()
        threading.Thread(target=self._loop, daemon=True).start()
        threading.Thread(target=self._rtp_loop, daemon=True).start()

    # ------------------------------------------------------------ traccia
    def trace(self, text):
        with self.msg_lock:
            self.msg.write(f"[{time.time() - T0:8.2f}] {text}\n")

    def event(self, text):
        self.trace(f"EVENTO {text}")

    # ------------------------------------------------------------ rete
    def _rtp_loop(self):
        while True:
            try:
                self.rtp.recvfrom(2048)
            except OSError:
                return
            self.rtp_packets += 1

    def send(self, text, addr=None):
        self.trace("----- inviato\n" + text)
        self.sock.sendto(text.encode(), addr or self.pbx)

    def _loop(self):
        while True:
            try:
                data, addr = self.sock.recvfrom(65535)
            except OSError:
                return
            try:
                self.trace("----- ricevuto\n" + data.decode(errors="replace"))
                self._handle(data, addr)
            except Exception as err:  # noqa: BLE001
                self.event(f"errore nella gestione di un messaggio: {err!r}")

    def contact(self):
        return f"<sip:{self.user}@{self.ip}:{self.port}>"

    def sdp(self):
        return (f"v=0\r\no=ua 1 1 IN IP4 {self.ip}\r\ns=-\r\nc=IN IP4 {self.ip}\r\nt=0 0\r\n"
                f"m=audio {self.rtp_port} RTP/AVP 8 101\r\na=rtpmap:8 PCMA/8000\r\n"
                "a=rtpmap:101 telephone-event/8000\r\na=fmtp:101 0-16\r\na=ptime:20\r\n"
                "a=sendrecv\r\n")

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
        if method == "NOTIFY" and (hget(headers, "event") or "").startswith("message-summary"):
            m = re.search(r"Messages-Waiting:\s*(\w+)", body or "")
            value = m.group(1).lower() if m else "?"
            self.mwi.append((time.time(), value))
            self.event(f"mwi {value}")
            self.reply(headers, 200, "OK", addr=addr)
            return
        if method == "ACK":
            return
        if method == "OPTIONS":
            self.reply(headers, 200, "OK", addr=addr)
            return
        if method == "INVITE" and dlg is None:
            self._incoming(headers, body, addr)
            return
        if method == "CANCEL":
            self.reply(headers, 200, "OK", addr=addr)
            if dlg is not None and dlg.invite_headers is not None and not dlg.ended.is_set():
                self.reply(dlg.invite_headers, 487, "Request Terminated", dlg=dlg, addr=addr)
                dlg.cancelled.set()
                dlg.ended.set()
                self.event("chiamata in arrivo annullata (CANCEL)")
            return
        if dlg is None:
            self.reply(headers, 481, "Call/Transaction Does Not Exist", addr=addr)
            return
        if method == "INVITE":
            # Re-INVITE: stessa risposta.
            contact = hget(headers, "contact")
            if contact:
                dlg.remote_target = uri_of(contact)
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
        elif method == "BYE":
            if dlg.rtp:
                dlg.rtp.stop()
            dlg.ended.set()
            self.event("BYE ricevuto")
            self.reply(headers, 200, "OK", addr=addr)
        else:
            self.reply(headers, 200, "OK", addr=addr)

    def _incoming(self, headers, body, addr):
        call_id = hget(headers, "call-id")
        dlg = Dialog(call_id, rand(), uri_of(hget(headers, "to")), uri_of(hget(headers, "from")))
        dlg.remote_tag = tag_of(hget(headers, "from"))
        dlg.remote_target = uri_of(hget(headers, "contact"))
        dlg.invite_headers = headers
        dlg.offer = body
        self.dialogs[call_id] = dlg
        mode = self.mode
        self.event(f"chiamata in arrivo (modo {mode})")
        self.incoming.put(dlg)
        if mode == "busy":
            self.reply(headers, 486, "Busy Here", dlg=dlg, addr=addr)
            dlg.ended.set()
            return
        self.reply(headers, 180, "Ringing", dlg=dlg, addr=addr)
        dlg.addr = addr
        self.ringing = dlg
        if mode == "answer":
            self.reply(headers, 200, "OK", sdp=True, dlg=dlg, addr=addr)
            dlg.invite_headers = None
            remote, te_pt = sdp_media(body)
            if remote:
                dlg.rtp = Rtp(self.rtp, remote, te_pt, self)
            self.current = dlg
            self.event("chiamata in arrivo risposta")

    def request(self, dlg, method, uri, extra=(), sdp=False, branch=None, cseq=None):
        branch = branch or "z9hG4bK" + rand()
        cseq = dlg.cseq if cseq is None else cseq
        to = f"<{dlg.remote_uri}>" + (f";tag={dlg.remote_tag}" if dlg.remote_tag else "")
        shown = ""
        if dlg.local_display:
            escaped = dlg.local_display.replace("\\", "\\\\").replace('"', '\\"')
            shown = f'"{escaped}" '
        body = self.sdp() if sdp else ""
        lines = [f"{method} {uri} SIP/2.0",
                 f"Via: SIP/2.0/UDP {self.ip}:{self.port};branch={branch};rport",
                 "Max-Forwards: 70",
                 f"From: {shown}<{dlg.local_uri}>;tag={dlg.local_tag}",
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
                return None, None, None
            try:
                code, headers, body = q.get(timeout=left)
            except queue.Empty:
                return None, None, None
            if code >= 200:
                return code, headers, body

    def authorization(self, challenge, method, uri, header="Authorization"):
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
        return f"{header}: Digest " + ", ".join(fields)

    # ------------------------------------------------------------ comandi
    def cmd_reg(self):
        uri = f"sip:{self.pbx[0]}:{self.pbx[1]}"
        dlg = Dialog(rand(16) + "@vmphone", rand(), f"sip:{self.user}@{self.pbx[0]}",
                     f"sip:{self.user}@{self.pbx[0]}")
        extra = ["Expires: 3600"]
        for _ in range(2):
            q, _ = self.request(dlg, "REGISTER", uri, extra=extra)
            code, headers, _ = self.final(q)
            if code == 401 and len(extra) == 1:
                extra = extra + [self.authorization(hget(headers, "www-authenticate") or "",
                                                    "REGISTER", uri)]
                dlg.cseq += 1
                continue
            break
        if code != 200:
            return f"errore REGISTER -> {code}"
        return "ok REGISTER -> 200"

    def cmd_mode(self, mode):
        if mode not in ("ring", "answer", "busy"):
            return f"errore modo sconosciuto {mode}"
        self.mode = mode
        return f"ok modo {mode}"

    def cmd_call(self, number, seconds="40"):
        if self.current is not None and not self.current.ended.is_set():
            return "errore c'è già una chiamata in corso"
        host = f"{self.pbx[0]}:{self.pbx[1]}"
        dlg = Dialog(rand(16) + "@vmphone", rand(), f"sip:{self.user}@{self.pbx[0]}",
                     f"sip:{number}@{self.pbx[0]}")
        dlg.local_display = self.display
        self.dialogs[dlg.call_id] = dlg
        uri = f"sip:{number}@{host}"
        extra = []
        for _ in range(2):
            q, branch = self.request(dlg, "INVITE", uri, extra=extra, sdp=True)
            code, headers, body = self.final(q, float(seconds))
            if code is None:
                return f"errore chiamata a {number}: nessuna risposta finale entro {seconds} s"
            dlg.remote_tag = tag_of(hget(headers, "to"))
            if code < 300:
                break
            self.request(dlg, "ACK", uri, branch=branch, cseq=dlg.cseq)
            challenge = hget(headers, "www-authenticate")
            if code != 401 or not challenge or extra:
                dlg.ended.set()
                self.event(f"chiamata a {number} rifiutata: {code}")
                return f"errore chiamata a {number}: {code}"
            extra = [self.authorization(challenge, "INVITE", uri)]
            dlg.remote_tag = None
            dlg.cseq += 1
        dlg.remote_target = uri_of(hget(headers, "contact"))
        self.request(dlg, "ACK", dlg.remote_target, cseq=dlg.cseq)
        remote, te_pt = sdp_media(body)
        if remote:
            dlg.rtp = Rtp(self.rtp, remote, te_pt, self)
        self.current = dlg
        self.event(f"chiamata a {number} risposta")
        return f"ok chiamata a {number} risposta"

    def cmd_answer(self):
        dlg = getattr(self, "ringing", None)
        if dlg is None or dlg.ended.is_set() or dlg.invite_headers is None:
            return "errore nessuna chiamata in arrivo che squilla"
        self.reply(dlg.invite_headers, 200, "OK", sdp=True, dlg=dlg, addr=dlg.addr)
        dlg.invite_headers = None
        remote, te_pt = sdp_media(dlg.offer)
        if remote:
            dlg.rtp = Rtp(self.rtp, remote, te_pt, self)
        self.current = dlg
        self.event("chiamata in arrivo risposta (answer)")
        return "ok chiamata in arrivo risposta"

    def cmd_tone(self, value):
        self.tone = value == "on"
        return f"ok tono {value}"

    def cmd_dtmf(self, digits):
        dlg = self.current
        if dlg is None or dlg.ended.is_set() or dlg.rtp is None:
            return "errore nessuna chiamata in corso"
        dlg.rtp.dtmf(digits)
        self.event(f"DTMF inviati: {len(digits)} cifre")
        return "ok DTMF inviati"

    def cmd_bye(self):
        dlg = self.current
        if dlg is None:
            return "errore nessuna chiamata"
        if dlg.rtp:
            dlg.rtp.stop()
        if dlg.ended.is_set():
            return "ok chiamata già chiusa dal PBX"
        dlg.cseq += 1
        q, _ = self.request(dlg, "BYE", dlg.remote_target)
        code, _, _ = self.final(q, 5)
        dlg.ended.set()
        return f"ok BYE -> {code}"

    def cmd_refer(self, number):
        dlg = self.current
        if dlg is None or dlg.ended.is_set():
            return "errore nessuna chiamata in corso"
        dlg.cseq += 1
        extra = [f"Refer-To: <sip:{number}@{self.pbx[0]}>", f"Referred-By: <{dlg.local_uri}>"]
        q, _ = self.request(dlg, "REFER", dlg.remote_target, extra=extra)
        code, _, _ = self.final(q, 10)
        if code not in (200, 202):
            return f"errore REFER -> {code}"
        self.event(f"REFER verso {number} accettato")
        return f"ok REFER -> {code}"

    def cmd_waitbye(self, seconds):
        dlg = self.current
        if dlg is None:
            return "errore nessuna chiamata"
        if dlg.ended.wait(float(seconds)):
            return "ok chiamata chiusa dal PBX"
        return f"errore nessun BYE entro {seconds} s"

    def cmd_incoming(self, seconds):
        try:
            dlg = self.incoming.get(timeout=float(seconds))
        except queue.Empty:
            return f"errore nessuna chiamata in arrivo entro {seconds} s"
        self._last_incoming = dlg
        return "ok chiamata in arrivo"

    def cmd_waitcancel(self, seconds):
        dlg = getattr(self, "_last_incoming", None)
        if dlg is None:
            return "errore nessuna chiamata in arrivo"
        if dlg.cancelled.wait(float(seconds)):
            return "ok chiamata in arrivo annullata"
        return f"errore nessun CANCEL entro {seconds} s"

    def cmd_rtpin(self, seconds, minimum):
        before = self.rtp_packets
        time.sleep(float(seconds))
        got = self.rtp_packets - before
        if got >= int(minimum):
            return f"ok {got} pacchetti RTP in {seconds} s"
        return f"errore {got} pacchetti RTP in {seconds} s (attesi almeno {minimum})"

    def cmd_mark(self):
        self.mark_at = time.time()
        # Anche le chiamate in arrivo già viste non contano più.
        while True:
            try:
                self.incoming.get_nowait()
            except queue.Empty:
                return "ok"

    def cmd_mwi(self, value, seconds):
        deadline = time.time() + float(seconds)
        while time.time() < deadline:
            for at, got in list(self.mwi):
                if at >= self.mark_at and got == value:
                    return f"ok NOTIFY Messages-Waiting: {value} dopo {at - self.mark_at:.1f} s"
            time.sleep(0.1)
        return f"errore nessuna NOTIFY Messages-Waiting: {value} entro {seconds} s"

    def cmd_sleep(self, seconds):
        time.sleep(float(seconds))
        return "ok"

    def run(self):
        self.event(f"in ascolto su {self.ip}:{self.port}")
        prefix = f"{self.name}.cmd."
        while True:
            names = sorted((n for n in os.listdir(WORK) if n.startswith(prefix)),
                           key=lambda n: int(n[len(prefix):]) if n[len(prefix):].isdigit() else -1)
            if not names:
                time.sleep(0.05)
                continue
            name = names[0]
            cmd_id = name[len(prefix):]
            path = f"{WORK}/{name}"
            with open(path) as fh:
                words = fh.read().split()
            os.remove(path)
            if not words:
                continue
            self.event(f"comando {cmd_id}: {words[0]}")
            if words[0] == "quit":
                self._done(cmd_id, "ok")
                return 0
            handler = getattr(self, f"cmd_{words[0]}", None)
            try:
                result = handler(*words[1:]) if handler else f"errore comando sconosciuto {words[0]}"
            except Exception as err:  # noqa: BLE001
                result = f"errore {err!r}"
            self.event(f"esito {cmd_id}: {result}")
            self._done(cmd_id, result)

    def _done(self, cmd_id, result):
        tmp = f"{WORK}/{self.name}.done.{cmd_id}.tmp"
        with open(tmp, "w") as fh:
            fh.write(result + "\n")
        os.rename(tmp, f"{WORK}/{self.name}.done.{cmd_id}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pbx", required=True)
    parser.add_argument("--user", required=True)
    parser.add_argument("--password", required=True)
    parser.add_argument("--port", type=int, required=True)
    parser.add_argument("--name", required=True)
    parser.add_argument("--display")
    args = parser.parse_args()
    if not re.fullmatch(r"[A-Za-z0-9-]+", args.name):
        print("nome non valido", file=sys.stderr)
        return 2
    host, _, port = args.pbx.partition(":")
    phone = Phone((host, int(port or 5060)), args.user, args.password, args.port, args.name,
                  args.display)
    return phone.run()


if __name__ == "__main__":
    sys.exit(main())
