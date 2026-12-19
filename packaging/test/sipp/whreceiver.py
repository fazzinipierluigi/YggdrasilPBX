#!/usr/bin/env python3
"""Destinatario di prova dei webhook (sezione f4k di in-container-test.sh) e
CRM di prova delle sezioni f5b, f5c, f5d e f5e.

Uso:
  whreceiver.py <porta http> <porta https> <cert> <chiave> <file segreti> <file comando> <uscita jsonl> [file morosi]

Ascolta su tutte le interfacce in HTTP e, se <cert> non è «-», in HTTPS con il
certificato e la chiave dati. Solo libreria standard.

Ogni richiesta POST (o altro metodo) produce una riga JSON in <uscita jsonl>
(«-» è lo standard output), con: n (numero progressivo da 1), t (secondi Unix),
scheme, method, path (senza query), has_query (la query c'era), headers (nomi in
minuscolo), body (il testo), json (il corpo letto come JSON, o null), sig (per
ogni voce «v1,<firma>» di webhook-signature, l'elenco dei numeri di riga, da 1,
dei segreti del file per cui la firma è valida), ts_skew (secondi fra
webhook-timestamp e l'ora del destinatario, o null) e status (lo stato
risposto). Il segreto non esce mai.

File dei segreti: una riga `whsec_<base64>` per segreto, riletto a ogni
richiesta. File di comando, riletto a ogni richiesta (un comando nuovo, cioè
un contenuto o una data di modifica diversi, riparte da zero):
  ok                   200 a ogni richiesta (anche file assente o vuoto)
  fail <n> <stato>     le prossime <n> richieste con quello stato, poi 200
  fail-all <stato>     ogni richiesta con quello stato

Percorsi propri della sezione f5b (attuatori), che rispondono sempre allo stesso
modo (il file di comando non li tocca; ogni richiesta finisce comunque nel
registro, con tutte le intestazioni ricevute):
  /f5b/open      200 con {"status":"open"}
  /f5b/closed    200 con {"status":"closed"}
  /f5b/slow      risponde dopo 10 s con {"status":"open"} (la riga è scritta
                 all'arrivo della richiesta)
  /f5b/500       500
  /f5b/big       200 con un JSON di oltre 300 KiB
  /f5b/redirect  302 verso /f5b/open

Percorsi propri della sezione f5c (instradamento dinamico), con l'ottavo
argomento facoltativo <file morosi> (un numero per riga, riletto a ogni
richiesta; senza l'argomento, o con il file assente, nessuno è moroso):
  /f5c/crm/<numero>   200 con {"moroso": true} se <numero> è nel file,
                      {"moroso": false} altrimenti (ogni metodo)
  /f5c/slow/<numero>  risponde dopo 10 s con {"moroso": false} (la riga è
                      scritta all'arrivo della richiesta)

Percorsi propri della sezione f5d (script isolati), con lo stesso file dei
morosi facoltativo:
  /f5d/crm/<numero>   200 con {"fatture": […], "premium": false}: per un
                      moroso tre fatture scadute da oltre 30 giorni, per gli
                      altri una sola fattura non scaduta (ogni metodo)
  /f5d/echo           200 con {"authorization": <intestazione ricevuta>} e la
                      stessa intestazione rimandata in X-Echo (la prova della
                      maschera dei segreti)
  /f5d/slow           risponde dopo 10 s con {"ok": true} (la riga è scritta
                      all'arrivo della richiesta)
  /f5d/big            200 con un JSON di oltre 300 KiB

Percorsi propri della sezione f5e (script Python): le stesse risposte dei
percorsi /f5d/crm/<numero>, /f5d/echo e /f5d/slow, sotto /f5e/ (e con lo stesso
file dei morosi facoltativo):
  /f5e/crm/<numero>, /f5e/echo, /f5e/slow
"""

import base64
import hashlib
import hmac
import http.server
import json
import os
import ssl
import sys
import threading
import time

F5B_PATHS = {
    "/f5b/open": (200, b'{"status":"open"}', None, 0),
    "/f5b/closed": (200, b'{"status":"closed"}', None, 0),
    "/f5b/slow": (200, b'{"status":"open"}', None, 10),
    "/f5b/500": (500, b'{"status":"errore"}', None, 0),
    "/f5b/big": (200, b'{"status":"open","riempimento":"' + b"x" * 307200 + b'"}', None, 0),
    "/f5b/redirect": (302, b"", "/f5b/open", 0),
}

lock = threading.Lock()
counter = 0
command_key = None
command_state = ("ok", 0, 200)


def read_secrets(path):
    try:
        lines = open(path, encoding="utf-8").read().split("\n")
    except OSError:
        return []
    return [line.strip() for line in lines]


def verify(secrets, webhook_id, timestamp, body, header):
    """Per ogni voce v1 della firma, le righe dei segreti (da 1) che la validano."""
    result = []
    for entry in header.split():
        version, _, value = entry.partition(",")
        matches = []
        if version == "v1":
            for number, secret in enumerate(secrets, 1):
                if not secret.startswith("whsec_"):
                    continue
                try:
                    key = base64.b64decode(secret[len("whsec_"):], validate=True)
                except ValueError:
                    continue
                message = ("%s.%s." % (webhook_id, timestamp)).encode() + body
                expected = base64.b64encode(hmac.new(key, message, hashlib.sha256).digest()).decode()
                if hmac.compare_digest(expected, value):
                    matches.append(number)
        result.append(matches)
    return result


def next_status(command_path):
    """Lo stato da rispondere alla prossima richiesta (sotto il lock)."""
    global command_key, command_state
    try:
        info = os.stat(command_path)
        text = open(command_path, encoding="utf-8").read().strip()
        key = (text, info.st_mtime_ns)
    except OSError:
        text, key = "ok", None
    if key != command_key:
        command_key = key
        words = text.split()
        if len(words) == 3 and words[0] == "fail" and words[1].isdigit() and words[2].isdigit():
            command_state = ("fail", int(words[1]), int(words[2]))
        elif len(words) == 2 and words[0] == "fail-all" and words[1].isdigit():
            command_state = ("fail-all", 0, int(words[1]))
        else:
            command_state = ("ok", 0, 200)
    mode, left, status = command_state
    if mode == "fail-all":
        return status
    if mode == "fail" and left > 0:
        command_state = ("fail", left - 1, status)
        return status
    return 200


def read_debtors(path):
    """I numeri del file dei morosi (insieme vuoto senza file)."""
    if not path:
        return set()
    try:
        lines = open(path, encoding="utf-8").read().split("\n")
    except OSError:
        return set()
    return {line.strip() for line in lines if line.strip()}


def f5c_answer(path, debtors_path):
    """La risposta di un percorso /f5c/… (stato, corpo, Location, attesa), o None."""
    if path.startswith("/f5c/crm/"):
        moroso = path[len("/f5c/crm/"):] in read_debtors(debtors_path)
        return (200, json.dumps({"moroso": moroso}).encode(), None, 0)
    if path.startswith("/f5c/slow/"):
        return (200, b'{"moroso": false}', None, 10)
    return None


def f5d_answer(path, headers, debtors_path):
    """La risposta di un percorso /f5d/… (stato, corpo, Location, attesa,
    intestazioni in più), o None."""
    if path.startswith("/f5d/crm/"):
        if path[len("/f5d/crm/"):] in read_debtors(debtors_path):
            bills = [{"scaduta": True, "giorni": days} for days in (45, 60, 90)]
        else:
            bills = [{"scaduta": False, "giorni": 0}]
        return (200, json.dumps({"fatture": bills, "premium": False}).encode(), None, 0)
    if path == "/f5d/echo":
        auth = headers.get("authorization", "")
        return (200, json.dumps({"authorization": auth}).encode(), None, 0, {"X-Echo": auth})
    if path == "/f5d/slow":
        return (200, b'{"ok": true}', None, 10)
    if path == "/f5d/big":
        return (200, b'{"riempimento":"' + b"x" * 307200 + b'"}', None, 0)
    return None


def f5e_answer(path, headers, debtors_path):
    """La risposta di un percorso /f5e/{crm,echo,slow}…: quella del percorso
    /f5d/ corrispondente, o None."""
    if path.startswith("/f5e/") and path[len("/f5e/"):].split("/")[0] in ("crm", "echo", "slow"):
        return f5d_answer("/f5d/" + path[len("/f5e/"):], headers, debtors_path)
    return None


def make_handler(scheme, secrets_path, command_path, out, debtors_path=None):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        server_version = "whreceiver"

        def log_message(self, *args):
            pass

        def handle_any(self):
            global counter
            length = int(self.headers.get("content-length") or 0)
            body = self.rfile.read(length) if length > 0 else b""
            path, _, query = self.path.partition("?")
            headers = {k.lower(): v for k, v in self.headers.items()}
            secrets = read_secrets(secrets_path)
            sig = verify(secrets, headers.get("webhook-id", ""), headers.get("webhook-timestamp", ""),
                         body, headers.get("webhook-signature", ""))
            try:
                skew = abs(time.time() - int(headers["webhook-timestamp"]))
            except (KeyError, ValueError):
                skew = None
            try:
                parsed = json.loads(body.decode("utf-8"))
            except ValueError:
                parsed = None
            special = (F5B_PATHS.get(path) or f5c_answer(path, debtors_path)
                       or f5d_answer(path, headers, debtors_path)
                       or f5e_answer(path, headers, debtors_path))
            with lock:
                status = next_status(command_path) if special is None else special[0]
                counter += 1
                row = {
                    "n": counter, "t": time.time(), "scheme": scheme, "method": self.command,
                    "path": path, "has_query": bool(query), "headers": headers,
                    "body": body.decode("utf-8", "replace"), "json": parsed,
                    "sig": sig, "ts_skew": skew, "status": status,
                }
                line = json.dumps(row, ensure_ascii=False) + "\n"
                if out == "-":
                    sys.stdout.write(line)
                    sys.stdout.flush()
                else:
                    with open(out, "a", encoding="utf-8") as f:
                        f.write(line)
            payload = b"ok" if status == 200 else b"fail"
            content_type = "text/plain"
            location = None
            extra = {}
            if special is not None:
                _, payload, location, delay = special[:4]
                extra = special[4] if len(special) > 4 else {}
                content_type = "application/json"
                if delay:
                    time.sleep(delay)
            self.send_response(status)
            if location:
                self.send_header("Location", location)
            for name, value in extra.items():
                self.send_header(name, value)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        do_POST = do_PUT = do_PATCH = do_DELETE = do_GET = handle_any

    return Handler


def main():
    if len(sys.argv) not in (8, 9):
        print(__doc__, file=sys.stderr)
        return 2
    http_port, https_port, cert, key, secrets_path, command_path, out = sys.argv[1:8]
    debtors_path = sys.argv[8] if len(sys.argv) == 9 else None
    servers = [http.server.ThreadingHTTPServer(("0.0.0.0", int(http_port)),
                                               make_handler("http", secrets_path, command_path, out,
                                                            debtors_path))]
    if cert != "-":
        https = http.server.ThreadingHTTPServer(("0.0.0.0", int(https_port)),
                                                make_handler("https", secrets_path, command_path, out,
                                                             debtors_path))
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        https.socket = context.wrap_socket(https.socket, server_side=True)
        servers.append(https)
    for server in servers[1:]:
        threading.Thread(target=server.serve_forever, daemon=True).start()
    servers[0].serve_forever()
    return 0


if __name__ == "__main__":
    sys.exit(main())
